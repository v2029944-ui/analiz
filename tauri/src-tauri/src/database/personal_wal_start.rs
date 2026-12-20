//! Pre-Runtime startup for an explicitly reviewed personal database.
use super::*;
use rusqlite::{config::DbConfig, OpenFlags};
use std::{io::Read, time::Duration};

const RESERVE_PREFIX: &str = ".analiz-personal-reviewed-";

fn profile_prefix(root: &Path) -> String {
    format!("{:x}-", Sha256::digest(root.as_os_str().as_encoded_bytes()))
}

fn reserve_for(root: &Path, request: &Request) -> Result<PathBuf, String> {
    request.paths(root)?;
    let profile = profile_prefix(root);
    let suffix = request
        .incoming_file
        .strip_prefix(CANDIDATE_PREFIX)
        .filter(|suffix| suffix.starts_with(&profile))
        .ok_or("Запрос переключения относится к другому профилю.")?;
    if request.retained_file.strip_prefix(RETAINED_PREFIX) != Some(suffix) {
        return Err("Защитная копия не относится к этому запросу переключения.".into());
    }
    leaf(root, &format!("{RESERVE_PREFIX}{suffix}"), RESERVE_PREFIX)
}

/// An opaque review of both sealed snapshots, bound to the profile in the
/// request filenames. There is no IPC or serialized review interface.
pub struct PersonalSwitchReview(Request);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalSwitchStatus {
    pub schema: i64,
    pub pending_version: Option<i64>,
    pub target_schema: Option<i64>,
    pub can_cancel: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archive_choice_required: Option<bool>,
}

pub struct VerifiedPersonalArchive {
    name: String,
    witness: Witness,
    sha256: [u8; 32],
}

impl VerifiedPersonalArchive {
    fn from_path(root: &Path, path: &Path, schema: i64) -> Result<VerifiedPersonalArchive, String> {
        let denied = format!("Выберите сохранённую копию v{schema} в папке этой личной базы.");
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| denied.clone())?;
        let expected = root.join(name);
        let exact = path.as_os_str() == expected.as_os_str();
        #[cfg(windows)]
        let exact = exact || matches_personal_archive_dos_path(path, &expected);
        if !exact {
            return Err(denied);
        }
        Self::from_name(root, name, schema)
    }

    fn from_name(root: &Path, name: &str, schema: i64) -> Result<VerifiedPersonalArchive, String> {
        let (archive, _handle) = Self::open(root, name)?;
        if archive.witness.schema != schema {
            return Err(format!("Выберите сохранённую копию личной базы v{schema}."));
        }
        Ok(archive)
    }

    fn open(root: &Path, name: &str) -> Result<(VerifiedPersonalArchive, fs::File), String> {
        let path = leaf(
            root,
            name,
            &format!("{RETAINED_PREFIX}{}", profile_prefix(root)),
        )?;
        let (handle, sha256) = read_personal_archive(&path)?;
        let witness = inspect(&path)?;
        Ok((
            VerifiedPersonalArchive {
                name: name.into(),
                witness,
                sha256,
            },
            handle,
        ))
    }

    fn stage_reopen(&self, root: &Path, incoming: &Path) -> Result<Witness, String> {
        let (current, _handle) = Self::open(root, &self.name)?;
        current.require_same(self)?;
        let archive = leaf(
            root,
            &self.name,
            &format!("{RETAINED_PREFIX}{}", profile_prefix(root)),
        )?;
        let prepared = staged_copy(root, &archive, &current.witness)?;
        let conn = personal_parts::open_sealed_snapshot(prepared.path())?;
        report_parts::check_personal_excel_schema(&conn)?;
        drop(conn);
        publish(prepared, incoming, false)?;
        Ok(current.witness)
    }

    fn confirm(&self, root: &Path, request: &Request) -> Result<(), String> {
        let (current, _handle) = Self::open(root, &self.name)?;
        current.require_same(self)?;
        require_match(&request.incoming, &self.witness)?;
        publish_request(root, request)
    }

    // More than one archive requires an explicit choice by the user.
    fn single_v4(root: &Path) -> Result<Option<(String, String)>, String> {
        let prefix = format!("{RETAINED_PREFIX}{}", profile_prefix(root));
        let mut previous = None;
        for entry in fs::read_dir(root).map_err(err)? {
            let entry = entry.map_err(err)?;
            let file = entry.file_name();
            let Some(name) = file
                .to_str()
                .filter(|name| name.starts_with(&prefix) && name.ends_with(".sqlite3"))
            else {
                continue;
            };
            let reviewed = inspect(&entry.path())?;
            if reviewed.schema == 4
                && previous
                    .replace((name.to_owned(), reviewed.digest))
                    .is_some()
            {
                return Ok(None);
            }
        }
        Ok(Some(
            previous.ok_or("В личном профиле нет сохранённой v4.")?,
        ))
    }

    fn require_same(&self, selected: &Self) -> Result<(), String> {
        if self.sha256 != selected.sha256 || self.witness != selected.witness {
            return Err(format!(
                "Выбранная копия v{} изменилась. Проверьте её заново.",
                selected.witness.schema
            ));
        }
        Ok(())
    }
}

fn check_switch_id(confirmation: &str) -> Result<(), String> {
    if confirmation.is_empty()
        || confirmation.len() > 20
        || !confirmation
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err("Некорректный идентификатор подтверждения переключения.".into());
    }
    Ok(())
}

fn read_personal_archive(path: &Path) -> Result<(fs::File, [u8; 32]), String> {
    ensure_regular(path)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Open the leaf itself and permit only readers while hashing and inspecting.
        options.custom_flags(0x00200000).share_mode(1);
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0o4000); // Do not block on a substituted FIFO.
    }
    let mut file = options.open(path).map_err(err)?;
    let metadata = file.metadata().map_err(err)?;
    #[cfg(windows)]
    let single_local_link = has_single_local_link(&file).map_err(err)?;
    #[cfg(unix)]
    let single_local_link = {
        use std::os::unix::fs::MetadataExt;
        metadata.nlink() == 1
    };
    #[cfg(not(any(unix, windows)))]
    let single_local_link = false;
    if !single_local_link || !metadata.is_file() || opened_file_path(&file)? != path {
        return Err("Архив должен быть обычным локальным файлом этого профиля.".into());
    }
    let mut bytes = [0; 65536];
    let mut hash = Sha256::new();
    loop {
        let count = file.read(&mut bytes).map_err(err)?;
        if count == 0 {
            return Ok((file, hash.finalize().into()));
        }
        hash.update(&bytes[..count]);
    }
}

pub(in crate::storage::activation) struct PersonalConfirmation {
    request: Request,
    writer_reservation: Connection,
}

impl AppRestoreLock {
    pub(in crate::storage) fn bind_personal_excel(&self, store: &Storage) -> Result<(), String> {
        self.with_personal_parts_operation(
            store,
            "Личная база не совпадает с профилем приложения.",
            || {
                check_local_cache(&self.root)?;
                let live = self.root.join(LIVE);
                ensure_regular(&live)?;
                check_wal_sidecars(&live)?;
                let mut options = fs::OpenOptions::new();
                options.read(true);
                #[cfg(windows)]
                {
                    use std::os::windows::fs::OpenOptionsExt;
                    // Metadata only. SQLite may read/write; the live file cannot
                    // be renamed out from under this running profile.
                    options
                        .access_mode(0)
                        .custom_flags(0x00200000)
                        .share_mode(3);
                }
                #[cfg(target_os = "linux")]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.custom_flags(0o4000);
                }
                let file = options.open(&live).map_err(err)?;
                verify_personal_excel_path(&file, &live)?;
                let conn = store.connect()?;
                store.check_schema_version(&conn)?;
                report_parts::check_personal_excel_schema(&conn)?;
                verify_personal_excel_path(&file, &live)?;
                *self.personal_excel_file.lock().map_err(err)? = Some(file);
                Ok(())
            },
        )
    }

    pub fn check_personal_excel(&self, store: &Storage) -> Result<(), String> {
        self.with_personal_parts_operation(
            store,
            "Для импорта Excel требуется открытая личная v6.",
            || {
                self.verify_personal_excel_file(store)?;
                check_wal_sidecars(&self.root.join(LIVE))?;
                store.check_schema_version(&store.connect()?)
            },
        )
    }

    pub fn verify_personal_excel_file(&self, store: &Storage) -> Result<(), String> {
        if store.parts_checkout
            || !store.personal_parts_read_only
            || fs::canonicalize(store.root()).map_err(err)? != self.root
        {
            return Err("Личная база не совпадает с профилем приложения.".into());
        }
        let live = self.root.join(LIVE);
        let bound = self.personal_excel_file.lock().map_err(err)?;
        let file = bound.as_ref().ok_or(
            "Личная v6 не проверена при запуске. Проверьте базу и перезапустите приложение.",
        )?;
        // During Apply SQLite can own a rollback journal here. The writer
        // checks sidecars before opening the transaction.
        verify_personal_excel_path(file, &live)
    }

    pub fn check_personal_daily_filters(&self, store: &Storage) -> Result<(), String> {
        if store.personal_parts_read_only {
            self.check_personal_excel(store)?;
        }
        Ok(())
    }

    pub(in crate::storage) fn with_personal_excel_transaction<T>(
        &self,
        store: &Storage,
        commit: bool,
        job: &crate::storage::ImportJob,
        run: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_personal_write_transaction(
            store,
            "Для записи Excel нужна подтверждённая личная v6.",
            |tx| {
                let value = run(&tx)?;
                if commit {
                    job.commit(tx)?;
                } else {
                    tx.rollback().map_err(err)?;
                }
                Ok(value)
            },
        )
    }

    pub(in crate::storage) fn rename_personal_source(
        &self,
        store: &Storage,
        revision: i64,
        source_id: &str,
        name: &str,
    ) -> Result<part_sources::PersonalSourceRenameReceipt, String> {
        self.with_personal_write_transaction(
            store,
            "Для переименования источника нужна подтверждённая личная v6.",
            |tx| {
                self.verify_personal_excel_file(store)?;
                report_parts::rename_source_in(&tx, revision, source_id, name)?;
                self.verify_personal_excel_file(store)?;
                let receipt = part_sources::PersonalSourceRenameReceipt {
                    revision: read_model::revision(&tx)?,
                    sources: part_sources::PartsSource::list(&tx).map_err(err)?,
                };
                tx.commit().map_err(err)?;
                Ok(receipt)
            },
        )
    }

    pub(in crate::storage) fn apply_personal_metric_import(
        &self,
        store: &Storage,
        input: MetricImport<'_>,
        token: &str,
        workspace: Option<&str>,
    ) -> Result<MetricReceipt, String> {
        self.with_personal_write_connection(
            store,
            "Для импорта метрик нужна подтверждённая личная v6.",
            |conn| {
                self.verify_personal_excel_file(store)?;
                store.apply_metric_import_using(
                    input,
                    token,
                    workspace,
                    || Ok(conn),
                    || self.verify_personal_excel_file(store),
                )
            },
        )
    }

    pub(in crate::storage) fn delete_personal_reports(
        &self,
        store: &Storage,
        revision: i64,
        scope: &UnifiedReportDeletion,
        count: i64,
        job: &ManagementJob,
    ) -> Result<ManagementReceipt, String> {
        self.with_personal_write_connection(
            store,
            "Для удаления отчёта нужна подтверждённая личная v6.",
            |conn| {
                self.verify_personal_excel_file(store)?;
                store.delete_reports_using(revision, scope, count, job, conn, || {
                    self.verify_personal_excel_file(store)
                })
            },
        )
    }

    pub(in crate::storage) fn delete_personal_flat_group(
        &self,
        store: &Storage,
        revision: i64,
        handle: i64,
    ) -> Result<ManagementReceipt, String> {
        self.with_personal_write_connection(
            store,
            "Для удаления групп нужна подтверждённая личная v6.",
            |conn| {
                self.verify_personal_excel_file(store)?;
                let mut editor = store.management_begin_settings(
                    revision,
                    256 * 1024 * 1024,
                    std::sync::Arc::new(ManagementJob::new()),
                )?;
                editor.delete_group(handle)?;
                self.verify_personal_excel_file(store)?;
                store.management_commit_personal_settings(editor, conn)
            },
        )
    }

    pub(in crate::storage) fn delete_personal_group_tree(
        &self,
        store: &Storage,
        revision: i64,
        edit: GroupTreeEdit,
        backup: Option<&Path>,
    ) -> Result<ManagementReceipt, String> {
        if !matches!(edit, GroupTreeEdit::Delete { .. }) {
            return Err("Для этой операции требуется запрос удаления группы.".into());
        }
        self.with_personal_write_connection(
            store,
            "Для удаления дерева нужна подтверждённая личная v6.",
            |conn| {
                self.verify_personal_excel_file(store)?;
                store.edit_group_tree_using(revision, edit, backup, |editor, _| {
                    self.verify_personal_excel_file(store)?;
                    store.management_commit_personal_settings(editor, conn)
                })
            },
        )
    }

    pub(in crate::storage) fn delete_personal_groups(
        &self,
        store: &Storage,
        revision: i64,
        handles: Option<&[i64]>,
        count: usize,
        backup: Option<&Path>,
        confirmed: bool,
    ) -> Result<ManagementReceipt, String> {
        self.with_personal_write_connection(
            store,
            "Для удаления групп нужна подтверждённая личная v6.",
            |conn| {
                self.verify_personal_excel_file(store)?;
                store.delete_groups_using(
                    revision,
                    handles,
                    count,
                    backup,
                    confirmed,
                    |editor, _| {
                        self.verify_personal_excel_file(store)?;
                        store.management_commit_personal_settings(editor, conn)
                    },
                )
            },
        )
    }

    pub(in crate::storage) fn import_personal_groups(
        &self,
        store: &Storage,
        revision: i64,
        source: &Path,
        hash: &str,
        confirmed: bool,
        recovery: Option<&Path>,
    ) -> Result<(ManagementReceipt, Option<PathBuf>), String> {
        self.with_personal_write_connection(
            store,
            "Для замены групп нужна подтверждённая личная v6.",
            |conn| {
                self.verify_personal_excel_file(store)?;
                store
                    .import_groups_using(revision, source, hash, confirmed, recovery, |editor| {
                        self.verify_personal_excel_file(store)?;
                        store.management_commit_personal_settings(editor, conn)
                    })
                    .map(|(receipt, backup)| (receipt, backup.map(|(path, _)| path)))
            },
        )
    }

    pub(in crate::storage) fn clear_personal_reports(
        &self,
        store: &Storage,
        revision: i64,
        job: &ManagementJob,
    ) -> Result<ManagementReceipt, String> {
        self.with_personal_write_connection(
            store,
            "Для очистки отчётов нужна подтверждённая личная v6.",
            |conn| {
                self.verify_personal_excel_file(store)?;
                store.clear_reports_using(revision, job, conn, || {
                    self.verify_personal_excel_file(store)
                })
            },
        )
    }

    fn with_personal_write_transaction<T>(
        &self,
        store: &Storage,
        unavailable: &str,
        run: impl FnOnce(rusqlite::Transaction<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_personal_write_connection(store, unavailable, |mut conn| {
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(err)?;
            store.check_schema_version(&tx)?;
            run(tx)
        })
    }

    pub(in crate::storage) fn edit_personal_settings(
        &self,
        store: &Storage,
        revision: i64,
        edit: management::ReportIndependentEdit,
        validate: impl FnOnce(&Storage) -> Result<(), String>,
    ) -> Result<ManagementReceipt, String> {
        self.with_personal_write_connection(
            store,
            "Для записи настроек нужна подтверждённая личная v6.",
            |conn| {
                validate(store)?;
                self.verify_personal_excel_file(store)?;
                let editor = edit.stage_settings(store, revision)?;
                self.verify_personal_excel_file(store)?;
                store.management_commit_personal_settings(editor, conn)
            },
        )
    }

    pub(in crate::storage) fn rename_personal_ab_organizations(
        &self,
        store: &Storage,
        expected: i64,
        names: &[String],
        destination: &Path,
        job: &ManagementJob,
    ) -> Result<ManagementReceipt, String> {
        self.with_personal_write_connection(
            store,
            "Для переименования подразделений нужна подтверждённая личная v6.",
            |connection| {
                self.verify_personal_excel_file(store)?;
                store.rename_personal_ab_organizations(
                    expected,
                    names,
                    destination,
                    job,
                    connection,
                    || self.verify_personal_excel_file(store),
                )
            },
        )
    }

    fn with_personal_write_connection<T>(
        &self,
        store: &Storage,
        unavailable: &str,
        run: impl FnOnce(Connection) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_personal_parts_operation(store, unavailable, || {
            run(self.open_personal_parts_writer(store)?)
        })
    }

    pub(in crate::storage) fn transfer_ordinary_reports(
        &self,
        personal: &Storage,
        shared: &Storage,
        selection: &TransferSelection,
        backup_dir: &Path,
        direction: TransferDirection,
    ) -> Result<TransferReceipt, String> {
        self.with_personal_parts_operation(
            personal,
            "Блокировка переноса относится к другому личному профилю.",
            || match direction {
                TransferDirection::ToPersonal => personal.import_selected_reports(
                    shared,
                    selection,
                    backup_dir,
                    direction,
                    || self.open_personal_parts_writer(personal),
                ),
                TransferDirection::ToShared => shared.import_selected_reports(
                    personal,
                    selection,
                    backup_dir,
                    direction,
                    || shared.connect(),
                ),
            },
        )
    }

    fn with_personal_parts_operation<T>(
        &self,
        store: &Storage,
        unavailable: &str,
        run: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        if store.parts_checkout
            || !store.personal_parts_read_only
            || fs::canonicalize(store.root()).map_err(err)? != self.root
        {
            return Err(unavailable.into());
        }
        let _operation = self.lock_install_or_restore()?;
        let intent = self.personal_confirmation.lock().map_err(err)?;
        if intent.is_some() {
            return Err("Завершите или отмените подтверждённое переключение личной базы.".into());
        }
        require_no_pending(&self.root)?;
        run()
    }

    fn open_personal_parts_writer(&self, store: &Storage) -> Result<Connection, String> {
        let live = self.root.join(LIVE);
        ensure_regular(&live)?;
        check_wal_sidecars(&live)?;
        let conn = Connection::open_with_flags(
            &live,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(err)?;
        conn.busy_timeout(Duration::ZERO).map_err(err)?;
        conn.execute_batch(
            "PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA temp_store=FILE;",
        )
        .map_err(err)?;
        store.check_schema_version(&conn)?;
        Ok(conn)
    }

    #[cfg(any(test, feature = "ci-webview2"))]
    pub fn review_smoke_personal_switch(
        &self,
        store: &Storage,
        confirmation: &str,
        rollback: bool,
    ) -> Result<PersonalSwitchReview, String> {
        self.prepare_personal_transition(store, confirmation, rollback, None)?
            .ok_or_else(|| "В диагностическом профиле больше одной исходной v4.".into())
    }

    #[cfg(any(test, feature = "ci-webview2"))]
    pub fn verify_personal_v4_archive(
        &self,
        name: &str,
    ) -> Result<VerifiedPersonalArchive, String> {
        VerifiedPersonalArchive::from_name(&self.root, name, 4)
    }

    pub fn verify_personal_v4_archive_path(
        &self,
        path: &Path,
    ) -> Result<VerifiedPersonalArchive, String> {
        VerifiedPersonalArchive::from_path(&self.root, path, 4)
    }

    pub fn verify_personal_v6_archive_path(
        &self,
        path: &Path,
    ) -> Result<VerifiedPersonalArchive, String> {
        VerifiedPersonalArchive::from_path(&self.root, path, report_parts::PARTS_SCHEMA_VERSION)
    }

    fn check_personal_switch_store(&self, store: &Storage) -> Result<(), String> {
        if store.parts_checkout || fs::canonicalize(store.root()).map_err(err)? != self.root {
            return Err("База не совпадает с заблокированным личным профилем.".into());
        }
        Ok(())
    }

    fn reserve_personal_switch(
        &self,
        store: &Storage,
        confirmation: &str,
        incoming_digest: Option<&str>,
    ) -> Result<String, String> {
        self.check_personal_switch_store(store)?;
        check_switch_id(confirmation)?;
        require_no_pending(&self.root)?;
        let scratch = tempfile::tempdir_in(&self.root).map_err(err)?;
        let snapshot = scratch.path().join("online.sqlite3");
        store.backup_sqlite_verified(&snapshot)?;
        let verification = store.restore_preview(&snapshot)?.verification;
        if incoming_digest == Some(verification.as_str()) {
            return Err("Эта копия уже совпадает с личной базой. Замена не требуется.".into());
        }
        let reserve = self.root.join(format!(
            "{RESERVE_PREFIX}{}{confirmation}.sqlite3",
            profile_prefix(&self.root)
        ));
        store.restore_verified_copy(&snapshot, &verification, &reserve)?;
        Ok(verification)
    }

    pub fn schedule_parts_restore(
        &self,
        store: &Storage,
        source: &Path,
        digest: &str,
        revision: i64,
    ) -> Result<ScheduledRestore, String> {
        self.check_personal_excel(store)?;
        if store.revision()? != revision {
            return Err("Личная база изменилась. Проверьте копию ещё раз.".into());
        }
        let preview = store.parts_backup_preview(source)?;
        if preview.verification != digest {
            return Err("Копия A/B изменилась после проверки.".into());
        }
        let live = self.root.join(LIVE);
        let bytes = fs::metadata(&live).map_err(err)?.len();
        let needed = bytes
            .saturating_add(preview.bytes)
            .saturating_mul(2)
            .saturating_add(16 * 1024 * 1024);
        if fs2::available_space(&self.root).map_err(err)? < needed {
            return Err("Недостаточно места для проверенной и страховочной копий.".into());
        }
        let id = format!(
            "{:x}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(err)?
                .as_nanos()
        );
        let original = self.reserve_personal_switch(store, &id, Some(digest))?;
        let review = self.review_personal_switch(
            &id,
            &[report_parts::PARTS_SCHEMA_VERSION],
            &original,
            |_, _, incoming| {
                store.restore_verified_copy(source, digest, incoming)?;
                let conn = personal_parts::open_sealed_snapshot(incoming)?;
                report_parts::check_personal_excel_schema(&conn)?;
                witness(&conn)
            },
        )?;
        if review.0.outgoing.revision != revision || review.0.incoming.digest != digest {
            return Err("Личная база или копия изменилась. Повторите проверку.".into());
        }
        self.verify_personal_excel_file(store)?;
        self.confirm_personal_switch(&review)?;
        Ok(ScheduledRestore {
            report_count: preview.report_count,
            restart_required: true,
        })
    }

    fn pending_parts_review(
        &self,
        store: &Storage,
    ) -> Result<Option<PersonalSwitchReview>, String> {
        self.verify_personal_excel_file(store)?;
        let pending = self.personal_confirmation.lock().map_err(err)?;
        match (read_request(&self.root)?, pending.as_ref()) {
            (Some(request), Some(owned))
                if request.is_parts_restore() && owned.request == request =>
            {
                Ok(Some(PersonalSwitchReview(request)))
            }
            (None, None) if !present(&request_file(&self.root))? => Ok(None),
            _ => Err(
                "Не удалось подтвердить запрос восстановления A/B. Перезапустите приложение."
                    .into(),
            ),
        }
    }

    pub fn parts_restore_pending(&self, store: &Storage) -> Result<bool, String> {
        Ok(self.pending_parts_review(store)?.is_some())
    }

    pub fn cancel_parts_restore(&self, store: &Storage) -> Result<bool, String> {
        let Some(review) = self.pending_parts_review(store)? else {
            return Ok(false);
        };
        self.cancel_owned_personal_switch(&review)
    }

    pub fn prepare_personal_v6_reopen(
        &self,
        store: &Storage,
        confirmation: &str,
        selected: &VerifiedPersonalArchive,
    ) -> Result<PersonalSwitchReview, String> {
        self.check_personal_switch_store(store)?;
        let schema = report_parts::PARTS_SCHEMA_VERSION;
        if store.personal_parts_read_only || selected.witness.schema != schema {
            return Err("Сохранённую личную v6 можно открыть из действующей v4.".into());
        }
        let verification = self.reserve_personal_switch(store, confirmation, None)?;
        self.review_personal_switch(confirmation, &[4], &verification, |root, _, incoming| {
            selected.stage_reopen(root, incoming)
        })
    }

    pub fn prepare_personal_transition(
        &self,
        store: &Storage,
        confirmation: &str,
        rollback: bool,
        selected: Option<&VerifiedPersonalArchive>,
    ) -> Result<Option<PersonalSwitchReview>, String> {
        let root = &self.root;
        self.check_personal_switch_store(store)?;
        let previous_v4 = if let Some(archive) = selected {
            if !rollback {
                return Err("Архив v4 можно выбрать только для возврата из v6.".into());
            }
            Some((archive.name.clone(), archive.witness.digest.clone()))
        } else if rollback {
            let Some(previous) = VerifiedPersonalArchive::single_v4(root)? else {
                return Ok(None);
            };
            Some(previous)
        } else {
            None
        };
        let verification = self.reserve_personal_switch(store, confirmation, None)?;
        if let Some((file, digest)) = previous_v4 {
            self.review_personal_rollback(confirmation, &verification, &file, &digest)
                .map(Some)
        } else {
            self.review_personal_activation(confirmation, &verification)
                .map(Some)
        }
    }

    pub fn confirm_personal_archive_switch(
        &self,
        review: &PersonalSwitchReview,
        selected: &VerifiedPersonalArchive,
    ) -> Result<(), String> {
        self.confirm_personal_switch_with(review, |root, request| selected.confirm(root, request))
    }

    fn review_personal_activation(
        &self,
        confirmation: &str,
        reviewed_digest: &str,
    ) -> Result<PersonalSwitchReview, String> {
        self.review_personal_switch(
            confirmation,
            &[4, 5],
            reviewed_digest,
            |root, reserve, incoming| {
                let storage = Storage::new(root.to_path_buf())?;
                let prepared =
                    storage.prepare_personal_parts_candidate(reserve, reviewed_digest, incoming)?;
                let snapshot = inspect(incoming)?;
                if snapshot.schema != report_parts::PARTS_SCHEMA_VERSION
                    || snapshot.digest != prepared.verification
                {
                    return Err("Кандидат личной v6 изменился до записи запроса.".into());
                }
                Ok(snapshot)
            },
        )
    }

    /// Review the earlier v4 and a separate reserve of the current v6. Startup
    /// will also retain the current live v6 before replacing it.
    fn review_personal_rollback(
        &self,
        confirmation: &str,
        reviewed_v6: &str,
        retained_v4: &str,
        reviewed_v4: &str,
    ) -> Result<PersonalSwitchReview, String> {
        self.review_personal_switch(
            confirmation,
            &[report_parts::PARTS_SCHEMA_VERSION],
            reviewed_v6,
            |root, _, incoming| {
                let prefix = format!("{RETAINED_PREFIX}{}", profile_prefix(root));
                let previous = leaf(root, retained_v4, &prefix)?;
                let snapshot = inspect(&previous)?;
                if snapshot.schema != 4 || snapshot.digest != reviewed_v4 {
                    return Err("Проверенная копия для возврата к v4 изменилась.".into());
                }
                publish(staged_copy(root, &previous, &snapshot)?, incoming, false)?;
                Ok(snapshot)
            },
        )
    }

    fn review_personal_switch(
        &self,
        confirmation: &str,
        outgoing_schemas: &[i64],
        reviewed_digest: &str,
        prepare: impl FnOnce(&Path, &Path, &Path) -> Result<Witness, String>,
    ) -> Result<PersonalSwitchReview, String> {
        let root = &self.root;
        check_local_cache(root)?;
        let _intent = self.personal_confirmation.lock().map_err(err)?;
        PersonalSwitchReview::prepare(
            root,
            confirmation,
            outgoing_schemas,
            reviewed_digest,
            prepare,
        )
    }

    pub fn confirm_personal_switch(&self, review: &PersonalSwitchReview) -> Result<(), String> {
        self.confirm_personal_switch_with(review, publish_request)
    }

    fn confirm_personal_switch_with(
        &self,
        review: &PersonalSwitchReview,
        publish_marker: impl FnOnce(&Path, &Request) -> Result<(), String>,
    ) -> Result<(), String> {
        let _operation = self.lock_install_or_restore()?;
        let root = &self.root;
        check_local_cache(root)?;
        let mut intent = self.personal_confirmation.lock().map_err(err)?;
        PersonalConfirmation::confirm(root, &mut intent, review, publish_marker)
    }

    pub fn personal_switch_status(
        &self,
        store: &Storage,
        revision: i64,
        owned: Option<&PersonalSwitchReview>,
    ) -> Result<PersonalSwitchStatus, String> {
        if store.parts_checkout || fs::canonicalize(store.root()).map_err(err)? != self.root {
            return Err("База не совпадает с заблокированным личным профилем.".into());
        }
        PersonalSwitchStatus::read(&self.root, revision, owned, &self.personal_confirmation)
    }

    pub fn cancel_owned_personal_switch(
        &self,
        owned: &PersonalSwitchReview,
    ) -> Result<bool, String> {
        self.cancel_personal_switch_matching(Some(owned))
    }

    /// Remove only the marker of a verified, unstarted switch. A valid newer
    /// live snapshot of the outgoing schema is safe to keep after a failed
    /// restart, even though it cannot be used to complete the old intent.
    #[cfg(test)]
    fn cancel_personal_switch(&self) -> Result<bool, String> {
        self.cancel_personal_switch_matching(None)
    }

    fn cancel_personal_switch_matching(
        &self,
        owned: Option<&PersonalSwitchReview>,
    ) -> Result<bool, String> {
        let _operation = self.lock_install_or_restore()?;
        let root = &self.root;
        check_local_cache(root)?;
        let mut intent = self.personal_confirmation.lock().map_err(err)?;
        PersonalConfirmation::cancel(root, &mut intent, owned)
    }
}

impl PersonalSwitchReview {
    fn prepare(
        root: &Path,
        confirmation: &str,
        outgoing_schemas: &[i64],
        reviewed_digest: &str,
        prepare: impl FnOnce(&Path, &Path, &Path) -> Result<Witness, String>,
    ) -> Result<Self, String> {
        check_switch_id(confirmation)?;
        require_no_pending(root)?;
        ensure_regular(&root.join(LIVE))?;
        let suffix = format!("{}{confirmation}.sqlite3", profile_prefix(root));
        let reserve = root.join(format!("{RESERVE_PREFIX}{suffix}"));
        let outgoing = inspect(&reserve)?;
        if !outgoing_schemas.contains(&outgoing.schema) || outgoing.digest != reviewed_digest {
            return Err(
                "Проверенный резерв личной базы изменился. Повторите подтверждение.".into(),
            );
        }
        let incoming_file = format!("{CANDIDATE_PREFIX}{suffix}");
        let retained_file = format!("{RETAINED_PREFIX}{suffix}");
        let incoming = root.join(&incoming_file);
        let retained = root.join(&retained_file);
        if present(&retained)? || present(&incoming)? {
            return Err("Имя подготовленной или защитной копии уже занято.".into());
        }
        personal_parts::require_no_journal(&retained)?;
        personal_parts::require_no_journal(&incoming)?;
        let incoming = prepare(root, &reserve, &incoming)?;
        Ok(Self(Request {
            version: VERSION,
            incoming_file,
            retained_file,
            outgoing,
            incoming,
        }))
    }
}

impl PersonalSwitchStatus {
    fn read(
        root: &Path,
        revision: i64,
        owned: Option<&PersonalSwitchReview>,
        confirmation: &std::sync::Mutex<Option<PersonalConfirmation>>,
    ) -> Result<Self, String> {
        let live = root.join(LIVE);
        ensure_regular(&live)?;
        check_wal_sidecars(&live)?;
        let conn = Connection::open_with_flags(
            live,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(err)?;
        if read_model::revision(&conn)? != revision {
            return Err("Личная база изменилась. Повторите проверку.".into());
        }
        let schema = read_schema_version(&conn)?;
        let request = read_request(root)?;
        let legacy = request.is_none() && load_request(root)?.is_some();
        let intent = confirmation.lock().map_err(err)?;
        Ok(Self {
            schema,
            pending_version: if request.is_some() {
                Some(i64::from(VERSION))
            } else {
                legacy.then_some(1)
            },
            target_schema: request.as_ref().map(|request| request.incoming.schema),
            archive_choice_required: None,
            can_cancel: owned.is_some_and(|review| {
                request.as_ref() == Some(&review.0)
                    && intent.as_ref().is_some_and(|held| held.request == review.0)
            }),
        })
    }
}

impl PersonalConfirmation {
    fn confirm(
        root: &Path,
        intent: &mut Option<Self>,
        review: &PersonalSwitchReview,
        publish_marker: impl FnOnce(&Path, &Request) -> Result<(), String>,
    ) -> Result<(), String> {
        if intent.is_some() {
            return Err(
                "Переключение уже подтверждено. Перезапустите приложение или отмените запрос."
                    .into(),
            );
        }
        require_no_pending(root)?;
        let request = &review.0;
        verify_unstarted_switch(root, request)?;
        let writer = reserve_sqlite_writer(&root.join(LIVE))?;
        require_match(&witness(&writer)?, &request.outgoing)?;
        let published = publish_marker(root, request);
        // Atomic publication can fail after the rename, for example while
        // syncing the directory. Keep the writer reserved on an uncertain
        // outcome until cancellation is durable or this process exits.
        if published.is_ok() || !matches!(present(&request_file(root)), Ok(false)) {
            *intent = Some(PersonalConfirmation {
                request: request.clone(),
                writer_reservation: writer,
            });
        }
        published
    }

    fn cancel(
        root: &Path,
        intent: &mut Option<Self>,
        owned: Option<&PersonalSwitchReview>,
    ) -> Result<bool, String> {
        let request = read_request(root)?;
        if let Some(review) = owned {
            if request.as_ref() != Some(&review.0)
                || !intent.as_ref().is_some_and(|held| held.request == review.0)
            {
                return Err("Нет подтверждённого переключения этого окна. Файлы сохранены.".into());
            }
        }
        let Some(request) = request else {
            if intent.is_some() {
                if present(&request_file(root))? {
                    return Err("Запрос переключения изменился после подтверждения.".into());
                }
                sync_directory(root)?;
                *intent = None;
            }
            return Ok(false);
        };
        if intent.as_ref().is_some_and(|held| held.request != request) {
            return Err("Запрос переключения изменился после подтверждения.".into());
        }
        verify_unstarted_switch(root, &request)?;
        let _temporary_writer = if let Some(held) = intent.as_ref() {
            if held.writer_reservation.is_autocommit() {
                return Err(
                    "Резервирование записи прервано. Закройте приложение и проверьте копии.".into(),
                );
            }
            // The confirmed snapshot has remained pinned. Do not run more
            // SQLite statements on the held reservation during cancellation.
            None
        } else {
            let writer = reserve_sqlite_writer(&root.join(LIVE))?;
            let current = witness(&writer)?;
            if current.schema != request.outgoing.schema
                || current.revision < request.outgoing.revision
            {
                return Err(
                    "Текущая база не соответствует исходной версии переключения. Копии сохранены."
                        .into(),
                );
            }
            Some(writer)
        };
        fs::remove_file(request_file(root)).map_err(err)?;
        sync_directory(root)?;
        *intent = None;
        Ok(true)
    }
}

#[cfg(windows)]
fn matches_personal_archive_dos_path(path: &Path, expected: &Path) -> bool {
    use std::{
        os::windows::fs::MetadataExt,
        path::{Component, Prefix},
    };

    // A picker can return an ordinary DOS path, including a short directory
    // name. Only resolve that spelling, without accepting a redirected path.
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
        && !path
            .components()
            .any(|component| component == Component::ParentDir)
        && path.ancestors().all(|entry| {
            fs::symlink_metadata(entry)
                .is_ok_and(|metadata| metadata.file_attributes() & 0x400 == 0)
        })
        && fs::canonicalize(path)
            .is_ok_and(|canonical| canonical.as_os_str() == expected.as_os_str())
}

fn verify_personal_excel_path(file: &fs::File, live: &Path) -> Result<(), String> {
    let expected = fs::symlink_metadata(live).map_err(err)?;
    let opened = file.metadata().map_err(err)?;
    #[cfg(windows)]
    let same_file = has_single_local_link(file).map_err(err)?;
    #[cfg(unix)]
    let same_file = {
        use std::os::unix::fs::MetadataExt;
        (opened.dev(), opened.ino()) == (expected.dev(), expected.ino()) && opened.nlink() == 1
    };
    #[cfg(not(any(unix, windows)))]
    let same_file = false;
    if !expected.is_file() || !opened.is_file() || !same_file || opened_file_path(file)? != live {
        return Err(
            "Файл личной базы изменился. Проверьте базу и перезапустите приложение.".into(),
        );
    }
    Ok(())
}

fn require_no_pending(root: &Path) -> Result<(), String> {
    if present(&request_file(root))? {
        return Err("Уже существует запрос восстановления или переключения.".into());
    }
    Ok(())
}

fn verify_unstarted_switch(root: &Path, request: &Request) -> Result<(), String> {
    let reserve = reserve_for(root, request)?;
    let (incoming, retained) = request.paths(root)?;
    if present(&retained)? {
        return Err(
            "Переключение уже началось. Сохраните копии и завершите восстановление.".into(),
        );
    }
    personal_parts::require_no_journal(&retained)?;
    require_match(&inspect(&reserve)?, &request.outgoing)?;
    require_match(&inspect(&incoming)?, &request.incoming)
}

fn reserve_sqlite_writer(live: &Path) -> Result<Connection, String> {
    ensure_regular(live)?;
    check_wal_sidecars(live)?;
    let writer = Connection::open_with_flags(
        live,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(err)?;
    writer.busy_timeout(Duration::ZERO).map_err(err)?;
    writer
        .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .map_err(err)?;
    // Reserve SQLite's only writer without issuing DML or changing journal
    // mode. This also covers index writers that bypass the workspace adapter.
    writer.execute_batch("BEGIN IMMEDIATE").map_err(err)?;
    Ok(writer)
}

// These offline fixtures can arrange a marker without a resident writer so
// earlier process-death tests can still model external changes and lost WAL.
#[cfg(test)]
fn arm_activation(root: &Path, confirmation: &str, reviewed_digest: &str) -> Result<(), String> {
    let lease = AppRestoreLock::acquire(root)?;
    let review = lease.review_personal_activation(confirmation, reviewed_digest)?;
    publish_request(&lease.root, &review.0)
}

#[cfg(test)]
fn arm_rollback(
    root: &Path,
    confirmation: &str,
    reviewed_v6: &str,
    retained_v4: &str,
    reviewed_v4: &str,
) -> Result<(), String> {
    let lease = AppRestoreLock::acquire(root)?;
    let review =
        lease.review_personal_rollback(confirmation, reviewed_v6, retained_v4, reviewed_v4)?;
    publish_request(&lease.root, &review.0)
}

#[cfg(test)]
fn cancel_reviewed_switch(root: &Path) -> Result<bool, String> {
    AppRestoreLock::acquire(root)?.cancel_personal_switch()
}

#[cfg(test)]
#[derive(Debug)]
enum Startup {
    Legacy(Option<RestoreLaunchResult>),
    PersonalReady(i64),
}

#[cfg(test)]
fn startup(root: &Path) -> Result<(AppRestoreLock, Startup), String> {
    startup_with_boundary(root, |_| {})
}

#[cfg(test)]
fn startup_with_boundary(
    root: &Path,
    boundary: impl Fn(Boundary),
) -> Result<(AppRestoreLock, Startup), String> {
    let lease = AppRestoreLock::acquire(root)?;
    let result = match apply_pending(root, boundary)? {
        Some(schema) => Startup::PersonalReady(schema),
        None => Startup::Legacy(apply_pending_restore_or_open_original(root)?),
    };
    Ok((lease, result))
}

impl AppRestoreLock {
    /// Open the dedicated A/B profile without running legacy restore or JSON import.
    #[cfg(test)]
    pub fn acquire_parts_only(root: &Path) -> Result<Self, String> {
        Self::acquire_for_parts_startup(root).map(|(lease, _)| lease)
    }

    pub fn acquire_for_parts_startup(
        root: &Path,
    ) -> Result<(Self, Option<RestoreLaunchResult>), String> {
        let lease = Self::acquire(root)?;
        let restored = open_parts_profile(&lease.root)?;
        Ok((lease, restored))
    }

    pub(in crate::storage::activation) fn apply_reviewed_switch(
        &self,
        root: &Path,
    ) -> Result<Option<i64>, String> {
        if fs::canonicalize(root).map_err(err)? != self.root {
            return Err("Блокировка относится к другому личному профилю.".into());
        }
        apply_pending(&self.root, |_| {})
    }
}

// Process a pending, verified replacement before opening any normal connection.
// In particular, a missing live database must not mask a failed restore.
fn open_parts_profile(root: &Path) -> Result<Option<RestoreLaunchResult>, String> {
    check_local_cache(root)?;
    let restored = restore_pending_parts(root)?;
    require_no_pending(root)?;
    let live = root.join(LIVE);
    if present(&live)? {
        ensure_regular(&live)?;
        check_wal_sidecars(&live)?;
        open_active_parts_database(&live)?;
    } else {
        require_unused_profile(root, &live)?;
        initialize_parts_profile(root, &live)?;
    }
    Ok(restored)
}

fn open_active_parts_database(live: &Path) -> Result<(), String> {
    let snapshot = personal_parts::open_parts_snapshot(live)?;
    let mode: String = snapshot
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .map_err(err)?;
    if mode.eq_ignore_ascii_case("wal") {
        return Ok(());
    }
    drop(snapshot);

    // finish() needs sealed files until the request is cleared. Only the
    // verified live file returns to WAL, also on retry after a failed open.
    personal_parts::require_no_journal(live)?;
    let mut options = fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(3); // Allow SQLite readers/writers, but no rename.
    }
    let file = options.read(true).open(live).map_err(err)?;
    verify_personal_excel_path(&file, live)?;
    let conn = Connection::open_with_flags(
        live,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(err)?;
    conn.busy_timeout(Duration::ZERO).map_err(err)?;
    if read_schema_version(&conn)? != report_parts::PARTS_SCHEMA_VERSION {
        return Err("Изменилась версия личной базы A/B.".into());
    }
    report_parts::check_personal_excel_schema(&conn)?;
    configure_connection(&conn)?;
    verify_personal_excel_path(&file, live)
}

fn restore_pending_parts(root: &Path) -> Result<Option<RestoreLaunchResult>, String> {
    if !present(&request_file(root))? {
        return Ok(None);
    }
    let request = read_request(root)?
        .filter(Request::is_parts_restore)
        .ok_or("Обнаружен запрос восстановления другого формата. Файлы сохранены.")?;
    let (candidate, retained) = request.paths(root)?;
    {
        let conn = personal_parts::open_sealed_snapshot(&candidate)?;
        report_parts::check_personal_excel_schema(&conn)?;
    }
    apply_request(root, &request, |_| {})?;
    Ok(Some(RestoreLaunchResult {
        restored: true,
        message: format!(
            "Личная база A/B восстановлена. Предыдущая база сохранена в {}.",
            retained.display()
        ),
    }))
}

fn require_unused_profile(root: &Path, live: &Path) -> Result<(), String> {
    personal_parts::require_no_journal(live)?;
    for entry in fs::read_dir(root).map_err(err)? {
        let name = entry
            .map_err(err)?
            .file_name()
            .to_string_lossy()
            .to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "reports.json" | "desktop-config.json" | "scheduled-backups"
        ) || name.ends_with(".sqlite3")
        {
            return Err(
                "В профиле остались данные без основной базы. Создание новой базы A/B остановлено."
                    .into(),
            );
        }
    }
    Ok(())
}

fn initialize_parts_profile(root: &Path, live: &Path) -> Result<(), String> {
    // Build the common tables and the two sources in a private file.
    // Only a complete v6 database may appear at the live path.
    let staged = NamedTempFile::new_in(root).map_err(err)?;
    let mut conn = Connection::open(staged.path()).map_err(err)?;
    configure_connection(&conn)?;
    let tx = conn.transaction().map_err(err)?;
    initialize_storage_schema(&tx, 0)?;
    insert_key(&tx, "migration_v1", "\"complete\"")?;
    tx.commit().map_err(err)?;
    report_parts::migrate_v4(&mut conn)?;
    report_parts::check_personal_excel_schema(&conn)?;
    conn.close().map_err(|(_, error)| err(error))?;
    personal_parts::require_no_journal(staged.path())?;
    publish(staged, live, false)
}

fn apply_pending(root: &Path, boundary: impl Fn(Boundary)) -> Result<Option<i64>, String> {
    let root = fs::canonicalize(root).map_err(err)?;
    let Some(request) = read_request(&root)? else {
        return Ok(None);
    };
    if request.is_parts_restore() {
        return Err("Для завершения восстановления A/B запустите Анализ работ 2.0.".into());
    }
    apply_request(&root, &request, boundary)?;
    Ok(Some(request.incoming.schema))
}

fn apply_request(
    root: &Path,
    request: &Request,
    boundary: impl Fn(Boundary),
) -> Result<(), String> {
    check_local_cache(root)?;
    let reserve = reserve_for(root, request)?;
    require_match(&inspect(&reserve)?, &request.outgoing)?;
    let (incoming, retained) = request.paths(root)?;
    require_match(&inspect(&incoming)?, &request.incoming)?;
    if present(&retained)? {
        require_match(&inspect(&retained)?, &request.outgoing)?;
    }

    let live = root.join(LIVE);
    ensure_regular(&live)?;
    let mut header = [0; 20];
    fs::File::open(&live)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(err)?;
    if &header[..16] == b"SQLite format 3\0" && header[18..20] == [2, 2] {
        seal_reviewed_wal(&live, &request.outgoing, &boundary)?;
    }
    // A pending v2 error never enters the legacy fallback or ordinary open.
    finish(root, request, boundary)
}

fn check_wal_sidecars(path: &Path) -> Result<(), String> {
    let mut sidecar = path.as_os_str().to_os_string();
    sidecar.push("-journal");
    if present(Path::new(&sidecar))? {
        return Err("Обнаружен незавершённый журнал SQLite. Переключение остановлено.".into());
    }
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        let sidecar = Path::new(&sidecar);
        if present(sidecar)? {
            ensure_regular(sidecar)?;
        }
    }
    Ok(())
}

fn seal_reviewed_wal(
    path: &Path,
    expected: &Witness,
    boundary: &impl Fn(Boundary),
) -> Result<(), String> {
    check_wal_sidecars(path)?;
    {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(err)?;
        conn.busy_timeout(Duration::ZERO).map_err(err)?;
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .map_err(err)?;
        conn.pragma_update(None, "synchronous", "FULL")
            .map_err(err)?;
        // Join SQLite's existing WAL bookkeeping before taking the exclusive
        // lock. Otherwise SQLite can leave the old -shm after changing mode.
        read_model::revision(&conn)?;
        conn.pragma_update(None, "locking_mode", "EXCLUSIVE")
            .map_err(err)?;
        conn.execute_batch("BEGIN EXCLUSIVE").map_err(err)?;
        require_match(&witness(&conn)?, expected)?;
        conn.execute_batch("COMMIT").map_err(err)?;

        let (busy, _, _): (i64, i64, i64) = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(err)?;
        if busy != 0 {
            return Err(
                "SQLite ещё используется другим процессом. Переключение остановлено.".into(),
            );
        }
        boundary(Boundary::WalCheckpointed);
        let mode: String = conn
            .query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))
            .map_err(err)?;
        if mode != "delete" {
            return Err("SQLite не завершила журнал WAL. Переключение остановлено.".into());
        }
    }
    require_match(&inspect(path)?, expected)?;
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| file.sync_all())
        .map_err(err)?;
    boundary(Boundary::WalSealed);
    Ok(())
}

#[cfg(test)]
#[path = "tests/personal_wal_start_tests.rs"]
mod tests;
