//! Native-only mount for an explicitly provisioned, synthetic D/U store.
//! Nothing here is deserialized from settings or exposed as an IPC command.
use super::*;
use crate::storage::{check_local_cache, part_sources::PartsSource, read_model, report_parts::DayPart, ReadFilter};

#[derive(Clone)]
pub struct IsolatedProfile {
    pub folder: PathBuf,
    pub database: [u8; 16],
    pub epoch: u64,
    pub initial: String,
    pub profile: u64,
    pub principal: u64,
    pub policy_revision: u64,
    pub writable: bool,
}

pub enum IsolatedEdit<'a> {
    Replace(DayPart<'a>, Option<&'a str>),
    Remove(&'a str, &'a str),
    Amount { day: &'a str, source: &'a str, ordinal: usize, value: f64, file: [u8; 32] },
    Document(&'a str, &'a str),
    Cell(&'a str, usize, &'a str, f64),
    Settings(&'a str),
}

#[derive(Clone, Copy, Default)]
pub struct IsolatedDecision {
    pub replace: bool,
    pub other: bool,
    pub quality: bool,
    pub ambiguous: bool,
    pub remove: bool,
}

pub struct IsolatedReview {
    pub ticket: String,
    pub operation: String,
    pub generation: u64,
    pub subject: String,
    pub sources: [String; 2],
    pub selected: Option<String>,
    pub matches: [bool; 2],
    pub required: IsolatedDecision,
    pub approved: bool,
    pub changes: Vec<u8>,
}

pub(super) fn check_checkpoint(store: &Store, pin: &str, tip: &Commit) -> Result<()> {
    let initial: Commit = unseal(b'A', &store.read(&store.folder.join(migration::ACTIVE), false)?)?;
    initial.validate(store.identity)?;
    check(initial.number == 2 && initial.root.is_some() && initial.id()? == pin
        && tip.number >= 2 && (tip.number != 2 || tip == &initial), "wrong activation")?;
    let forward = store.folder.join(migration::FORWARD);
    if tip.number > 2 || forward.try_exists().map_err(err)? {
        let id: Identity = unseal(b'W', &store.read(&forward, false)?)?;
        check(id == store.identity && tip.number > 2, "uncertain first publication")?;
    }
    store.writable()
}

pub(in crate::storage) struct Mount {
    pub folder: PathBuf,
    projection: PathBuf,
    pin: Hash,
    workbook_seal: Option<Hash>,
    access: author::Access,
    store: Option<Store>,
    current: Option<(Storage, Client)>,
    pub connected: bool,
    pub pending: bool,
    pub generation: Option<u64>,
    pub error: Option<String>,
    _lease: File,
    pub scratch: tempfile::TempDir,
}

impl Mount {
    pub fn new(path: &Path, grant: IsolatedProfile, create: bool) -> Result<Self> {
        let root = directory(path)?;
        let temp = directory(&std::env::temp_dir())?;
        check(root != temp && root.starts_with(temp) && grant.profile != 0
            && grant.principal != 0 && grant.policy_revision != 0 && valid_hash(&grant.initial),
            "invalid isolated profile")?;
        check_local_cache(&root)?;
        let id = Identity { database: grant.database, epoch: grant.epoch };
        let mut store = migration::store(&grant.folder, id)?;
        separate(&root, &store.folder)?;
        store.activation = Some(grant.initial.clone());
        let folder = store.folder.clone();
        let pin = hash(&encode(b'i', &(id, grant.profile, grant.principal,
            &grant.initial, folder.to_str().ok_or("invalid folder")?))?);
        if create {
            check(fs::read_dir(&root).map_err(err)?.next().is_none(), "new empty profile required")?;
        }
        let lease = lock_publication(&root)?;
        let projection = root.join("projection");
        if create {
            fs::create_dir(&projection).map_err(err)?;
        }
        check(directory(&projection)? == projection, "redirected projection")?;
        let mut mount = Self {
            access: author::Access {
                profile: grant.profile, principal: grant.principal, policy_revision: grant.policy_revision,
                rights: if grant.writable { 15 } else { 0 },
            },
            folder, projection, pin, store: Some(store), current: None, connected: false,
            workbook_seal: None, pending: false, generation: None, error: None, _lease: lease,
            scratch: tempfile::tempdir_in(&root).map_err(err)?,
        };
        if !create {
            mount.open(false)?;
            mount.refresh()?;
        }
        Ok(mount)
    }

    fn open(&mut self, create: bool) -> Result<()> {
        let store = self.store.take().ok_or("incomplete first connection, use a new profile")?;
        let (storage, client) = parts::open(store, self.access.profile, &self.projection, create)?;
        if create {
            let tx = client.db.unchecked_transaction().map_err(err)?;
            tx.execute_batch("CREATE TABLE runtime_binding(id INTEGER PRIMARY KEY CHECK(id=1),pin TEXT NOT NULL) STRICT").map_err(err)?;
            tx.execute("INSERT INTO runtime_binding VALUES(1,?1)", [&self.pin]).map_err(err)?;
            tx.commit().map_err(err)?;
        } else {
            client.local()?;
        }
        self.current = Some((storage, client));
        self.checked()?;
        Ok(())
    }

    fn checked(&self) -> Result<&(Storage, Client)> {
        let pair = self.current.as_ref().ok_or("not connected")?;
        check(directory(&self.projection)? == self.projection, "profile moved")?;
        // SQLite already owns a writable handle. The transport's deny-write
        // open_regular is used before opening the database, never over it.
        let path = pair.0.db_path();
        check(fs::symlink_metadata(&path).map_err(err)?.is_file()
            && fs::canonicalize(&path).map_err(err)? == path, "redirected local database")?;
        let saved: String = pair.1.db.query_row("SELECT pin FROM runtime_binding WHERE id=1", [], |r| r.get(0)).map_err(err)?;
        check(saved == self.pin, "profile identity changed")?;
        Ok(pair)
    }

    fn refresh(&mut self) -> Result<()> {
        let client = &self.checked()?.1;
        let base = client.local()?;
        let active = author::active(&client.db)?;
        if active {
            author::inspect(client, self.access)?;
        } else {
            check(pending(&client.db, &client.store)?.is_none(), "orphan operation")?;
        }
        self.generation = Some(base.number);
        self.pending = active;
        if !active {
            self.workbook_seal = None;
        }
        Ok(())
    }

    // A rejected flag or a typo does not invalidate a sound copy. A
    // changed parent, failed lock or damaged journal must revoke readiness.
    pub fn verify_after_failure(&mut self) {
        if self.error.is_some() { return; }
        let verified = (|| {
            self.refresh()?;
            let c = &self.checked()?.1;
            let _guard = lock_publication(&self.folder)?;
            check(c.local()? == c.store.tip()?, "Общая база изменилась.")
        })();
        if let Err(e) = verified { self.error = Some(e); }
    }

    fn fetch(&mut self) -> Result<()> {
        check(directory(&self.folder)? == self.folder, "store moved")?;
        let _publication = lock_publication(&self.folder)?;
        if let Some(number) = self.generation {
            check(self.checked()?.1.local()?.number == number, "lost confirmed local generation")?;
        }
        if self.current.is_none() {
            let store = self.store.as_ref().ok_or("incomplete profile")?;
            let initial = store.commit(store.activation.as_ref().ok_or("no activation")?)?;
            store.successor(&initial, &store.tip()?)?;
            self.open(true)?;
        }
        self.checked()?;
        let client = &mut self.current.as_mut().ok_or("missing client")?.1;
        if author::active(&client.db)? {
            let (p, _, _) = author::inspect(client, self.access)?;
            client.store.successor(&p.base, &client.store.tip()?)?;
            return Err("Проверьте сохранённую операцию перед синхронизацией.".into());
        }
        let tip = client.receive(None)?;
        check(client.store.tip()? == tip && client.local()? == tip, "changed during open")
    }

    pub fn sync(&mut self) -> Result<()> {
        self.connected = true;
        let result = self.fetch();
        self.finish(result)
    }

    pub fn finish<T>(&mut self, result: Result<T>) -> Result<T> {
        let checked = self.refresh();
        let result = result.and_then(|value| checked.map(|_| value));
        self.error = result.as_ref().err().cloned();
        result
    }

    pub fn sources(&self) -> Result<Vec<PartsSource>> {
        // The legacy list cannot carry a stale marker.
        check(self.error.is_none(), "Обновите подключение перед выбором источника.")?;
        let c = &self.checked()?.1;
        c.local()?;
        PartsSource::list(&c.db).map_err(err)
    }

    pub fn read(&self, filter: &ReadFilter, stale: bool) -> Result<serde_json::Value> {
        let (storage, c) = self.checked()?;
        let base = c.local()?;
        let offline = self.error.is_some();
        check(!offline || stale, "Доступна только последняя проверенная копия.")?;
        let rev = read_model::revision(&c.db)?;
        let aggregate = storage.aggregate(rev, filter)?;
        let reports = storage.report_page(rev, filter, None, 50)?;
        let rows = storage.row_page(rev, filter, None, 50)?;
        check(c.local()? == base, "local state changed")?;
        Ok(serde_json::json!({"stale":offline,"revision":rev,"generation":base.number,
            "digest":base.id()?,"aggregate":aggregate,"reports":reports,"rows":rows}))
    }

    #[cfg(feature = "ci-webview2")]
    pub fn diagnostic_snapshot(&self) -> Result<serde_json::Value> {
        let amount = |day: &str| -> Result<serde_json::Value> {
            if self.error.is_some() { return Ok(serde_json::Value::Null); }
            let filter = ReadFilter { report_type: Some("day".into()), start: Some(day.into()),
                end: Some(day.into()), ..Default::default() };
            Ok(self.read(&filter, false)?["aggregate"]["amount"].clone())
        };
        let day = amount("2024-01-06")?;
        let next = amount("2024-01-07")?;
        let client = &self.checked()?.1;
        Ok(serde_json::json!({"day":day,"next":next,
            "counts":&*client.store.counters.borrow(), "databaseChanges":client.db.total_changes()}))
    }

    fn client(&mut self) -> Result<&mut Client> {
        self.checked()?.1.local()?;
        Ok(&mut self.current.as_mut().ok_or("not connected")?.1)
    }

    pub fn prepare(&mut self, edit: IsolatedEdit<'_>) -> Result<()> {
        check(self.error.is_none() && !self.pending, "Сначала обновите общую базу.")?;
        let access = self.access;
        let c = self.client()?;
        let row;
        let request = match edit {
            IsolatedEdit::Replace(part, issues) => author::Request::Replace(part, issues),
            IsolatedEdit::Remove(day, id) => author::Request::Remove(day, id),
            IsolatedEdit::Document(id, text) => author::Request::Document(id, text),
            IsolatedEdit::Settings(raw) => author::Request::Settings(raw),
            IsolatedEdit::Cell(id, index, key, value) => author::Request::Cell(id, index, key, value),
            IsolatedEdit::Amount {day, source, ordinal, value, file} => {
                row = author::read_row(c, access, day, source, ordinal)?;
                author::Request::Amount(&row, value, file)
            }
        };
        author::prepare(c, access, request)?;
        self.refresh()
    }

    fn ticket(workspace: &str, p: &author::Preview) -> Result<Hash> {
        Ok(hash(&encode(b't', &(workspace, p.proof()?))?))
    }

    pub fn inspect(&self, workspace: &str) -> Result<IsolatedReview> {
        let (p, approved, changes) = author::inspect(&self.checked()?.1, self.access)?;
        let r = p.required;
        Ok(IsolatedReview {
            ticket: Self::ticket(workspace, &p)?, operation: p.operation, generation: p.base.number,
            subject: p.subject, sources: p.sources, selected: p.selected, matches: p.matches,
            required: IsolatedDecision { other:r.other, quality:r.quality, replace:r.replace,
                remove:r.remove, ambiguous:r.ambiguous }, approved, changes,
        })
    }

    fn reviewed(&self, workspace: &str, ticket: &str) -> Result<author::Preview> {
        let (p, _, _) = author::inspect(&self.checked()?.1, self.access)?;
        check(Self::ticket(workspace, &p)? == ticket, "Предпросмотр изменился.")?;
        Ok(p)
    }

    pub fn confirm(&mut self, workspace: &str, ticket: &str, yes: IsolatedDecision, choice: Option<&str>) -> Result<()> {
        let p = self.reviewed(workspace, ticket)?;
        let access = self.access;
        author::confirm(self.client()?, access, &p, parts::Review {
            other: yes.other, quality: yes.quality, ambiguous: yes.ambiguous,
            remove: yes.remove, replace: yes.replace, period_exchange: false,
        }, choice)
    }

    pub fn resolve(&mut self, workspace: &str, ticket: &str, cancel: bool) -> Result<()> {
        let p = self.reviewed(workspace, ticket)?;
        let access = self.access;
        let c = self.client()?;
        let result = if cancel {
            author::cancel(c, access, &p)
        } else {
            author::resume(c, access, &p).map(|_| ())
        };
        self.finish(result)?;
        self.sync()
    }
}

impl Mount {
    pub fn publish_part(&mut self, workspace: &str, revision: i64, part: &DayPart<'_>,
        other: bool) -> Result<()>
    {
        let p = self.inspect(workspace)?;
        check(p.approved && (!p.required.other || other), "Требуется подтверждение предпросмотра.")?;
        let c = &self.checked()?.1;
        check(read_model::revision(&c.db)? == revision, "revision changed")?;
        author::same_part(c, self.access, part)?;
        self.resolve(workspace, &p.ticket, false)
    }

    // Recovery on the workbook command surface is receive-only. A crash
    // between approval and apply is not permission to publish on restart.
    pub fn recover_workbook(&mut self, workspace: &str, ticket: &str) -> Result<()> {
        let p = self.reviewed(workspace, ticket)?;
        let result = {
            let _guard = lock_publication(&self.folder)?;
            self.client()?.receive(Some(&p.operation))
        };
        self.finish(result)?;
        self.sync()
    }

    // A workbook may be replayed only in the mount that reviewed it. Recovery
    // across sessions uses the durable typed operation, never this transient seal.
    fn workbook_seal(input: &str, ticket: &str, token: &str) -> Result<Hash> {
        Ok(hash(&encode(b'x', &(input, ticket, token))?))
    }

    pub fn check_workbook(
        &self,
        workspace: &str,
        path: &str,
        options: &crate::storage::shared_runtime::PartsWorkbook,
        source: &str,
        expected: Option<&str>,
    ) -> Result<Hash> {
        check(self.access.rights & author::PART != 0 && self.error.is_none()
            && expected.is_some() == self.pending, "Проверьте права и сохранённый предпросмотр.")?;
        let input = hash(&encode(b'f', &(workspace, path, options, source))?);
        if let Some(token) = expected {
            let p = self.inspect(workspace)?;
            check(valid_hash(token) && p.selected.as_deref() == Some(source)
                && self.workbook_seal.as_ref() == Some(&Self::workbook_seal(&input, &p.ticket, token)?),
                "Предпросмотр файла не относится к этой операции.")?;
        }
        // Reject a known stale base before staging or touching the projection.
        // Do not hold this lock across parsing. Publication checks the parent again.
        let client = &self.checked()?.1;
        let _guard = lock_publication(&self.folder)?;
        check(client.local()? == client.store.tip()?, "Общая база изменилась.")?;
        Ok(input)
    }

    pub fn workbook(&mut self, workspace: &str, source: &str, input: &str,
        expected: Option<(&str, IsolatedDecision)>,
        inspect: impl FnOnce(&Path, &Transaction<'_>) -> Result<crate::storage::shared_runtime::PartsImportReview>)
        -> Result<crate::storage::shared_runtime::PartsImportReview>
    {
        let c = &self.checked()?.1;
        let tx = c.db.unchecked_transaction().map_err(err)?;
        c.local()?;
        let mut review = inspect(&self.projection, &tx)?;
        check(review.report_count == 1 && review.sample_days.len() == 1
            && review.legacy_replacement.is_none() && review.source.id == source,
            "Поддержан один день без замены прежнего формата.")?;
        if review.changed_count == 0 {
            check(expected.is_none(), "Файл больше не изменяет вклад.")?;
            tx.rollback().map_err(err)?;
            return Ok(review);
        }
        let part = author::Contribution::read(&tx, &review.sample_days[0].day, source)?;
        tx.rollback().map_err(err)?;
        let access = self.access;
        if expected.is_none() {
            part.prepare(self.client()?, access)?;
            self.refresh()?;
        } else {
            part.matches(self.client()?, access)?;
        }
        let p = self.inspect(workspace)?;
        review.review_token = hash(&encode(b'w', &(&p.ticket, &review.review_token))?);
        if let Some((token, yes)) = expected {
            check(token == review.review_token
                && (review.replacement_count == 0 || yes.replace)
                && (review.other_source_count == 0 || yes.other)
                && (!review.quality.requires_acknowledgment() || yes.quality),
                "Повторите подтверждение файла и источника.")?;
            // Existing import flags cannot express a resolution of ambiguity.
            if !p.approved {
                self.confirm(workspace, &p.ticket, yes, Some(source))?;
            }
            self.resolve(workspace, &p.ticket, false)?;
        } else {
            self.workbook_seal = Some(Self::workbook_seal(input, &p.ticket, &review.review_token)?);
        }
        Ok(review)
    }

    #[cfg(test)]
    pub(super) fn pair(&self) -> &(Storage, Client) {
        self.checked().unwrap()
    }
}
