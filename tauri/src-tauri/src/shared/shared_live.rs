//! Desktop A/B transport. An old publisher and the cutover use the same
//! publication lock. The final directory name is deliberately invalid as a
//! Preview 8 generation. One no-replace rename both fences and activates.
use super::*;
pub(in crate::storage) use super::parts::{check_import_header, check_import_work};
use crate::storage::StartupPhase;

type Progress<'a> = &'a dyn Fn(StartupPhase);

#[cfg(test)]
thread_local! {
    static BREAK: Cell<&'static str> = const { Cell::new("") };
    static LAST: RefCell<Option<Counts>> = const { RefCell::new(None) };
}

#[cfg(test)]
pub(in crate::storage) fn interrupt(point: &'static str) {
    BREAK.set(point);
}

#[cfg(test)]
pub(super) fn counts() -> Counts {
    LAST.take().expect("no desktop receiver")
}

#[cfg(test)]
fn stop(point: &str) -> Result<()> {
    if BREAK.get() == point {
        BREAK.set("");
        return Err(format!("interrupted at {point}"));
    }
    Ok(())
}

const ENTRY: &str = "analiz-generation-live.snapshot";
const FLOOR: &str = "analiz-generation-bound.snapshot";
const SEAL: &str = "activation";
const BACKUP: &str = "preview8-original.snapshot";
const DATA: &str = "store";
const CACHE: &str = "local-parts-v9";
pub(in crate::storage) const EMPTY_BOUND_FOLDER: &str = "Общая папка пуста. Если вы очистили её намеренно, нажмите «Выбрать другую общую папку», выберите эту же папку и подтвердите сброс привязки. Если файлы пропали случайно, восстановите их из резервной копии.";
pub(in crate::storage) const LABEL_ERROR: &str = "Не удалось открыть общую базу А/Б. Проверьте формат названий и данных источников. Не удаляйте исходную базу и копии. После проверки названий повторите подключение.";
pub(in crate::storage) const LEGACY_READER_ERROR: &str = "Автоматический переход общей базы приостановлен. Старые версии могут не прочитать названия работ в отчётах или справочнике. Исходная база сохранена. Согласуйте переход всех компьютеров на совместимую версию.";
const RECOVER: &str = "Переход общей базы А/Б не подтверждён. Проверьте связь, права на папку и свободное место. Закройте старые клиенты и повторите подключение. Не удаляйте оригинал, резервную копию или файлы перехода.";

#[derive(Serialize, Deserialize, PartialEq)]
struct Binding {
    old: u64,
    original: Option<Hash>,
    backup: Option<Hash>,
    business: Hash,
    initial: Commit,
}

impl Binding {
    fn number(&self, tip: &Commit) -> Result<u64> {
        tip.number.checked_add(self.old.saturating_sub(1)).ok_or("generation overflow".into())
    }
}

fn fixed_dir(parent: &Path, name: &str) -> Result<PathBuf> {
    let path = parent.join(name);
    check(directory(&path)? == path, "перенаправление папки недопустимо")?;
    Ok(path)
}

fn bytes(path: &Path) -> Result<Vec<u8>> {
    read_bytes(open_regular(path)?)
}

fn read_bytes(file: File) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut data).map_err(err)?;
    check(data.len() <= LIMIT, "повреждена контрольная запись")?;
    Ok(data)
}

fn move_once(from: &Path, to: &Path) -> Result<()> {
    check(!to.try_exists().map_err(err)?, "папка назначения уже существует")?;
    #[cfg(windows)]
    move_write_through(from, to).map_err(err)?;
    #[cfg(not(windows))]
    fs::rename(from, to).map_err(err)?;
    files::sync_directory(to.parent().ok_or("не найдена папка")?)
}

fn integrity(db: &Connection) -> Result<()> {
    let result: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(err)?;
    check(result == "ok", "не прошла проверка SQLite")
}

// The raw transport file is inert. Restore it into a newly initialized,
// private local schema. Never open SQLite directly on the share.
fn restore(file: &Path, header: PartsHeader, cache: &Path, progress: Progress<'_>) -> Result<Hash> {
    let mut input = open_regular(file)?;
    check(PartsHeader::read(&mut input)? == header, "заголовок копии отличается")?;
    let work = tempfile::tempdir_in(cache).map_err(err)?;
    let mut payload = NamedTempFile::new_in(work.path()).map_err(err)?;
    header.verify_payload(&mut input, payload.as_file_mut())?;
    payload.as_file().sync_all().map_err(err)?;
    let mut storage = Storage::new(work.path().to_owned())?;
    report_parts_snapshot::import_parts_with_progress(
        &mut storage, &payload.into_temp_path(), Some(&counter(progress, StartupPhase::RestoredDays)),
    )?;
    progress(StartupPhase::RestoreIntegrity);
    let db = storage.connect()?;
    integrity(&db)?;
    migration::business(&db, true)
}

fn reserve(folder: &Path, cache: &Path, size: u64) -> Result<()> {
    // Conservative preflight. Actual writes and flushes still must succeed.
    let need = size.saturating_mul(12).saturating_add(16 * 1024 * 1024);
    check_space(folder, need)?;
    check_space(cache, need)
}

// Emit at most one notification per whole percentage point. Work never
// waits for the window to repaint, even for a large number of small objects.
fn counter(progress: Progress<'_>, event: fn(usize, usize) -> StartupPhase)
    -> impl Fn(usize, usize) + '_
{
    let last = std::cell::Cell::new(None);
    move |done, total| {
        if total != 0 {
            let percent = done as u128 * 100 / total as u128;
            if last.replace(Some(percent)) != Some(percent) {
                progress(event(done, total));
            }
        }
    }
}

fn copy_backup(input: &mut impl std::io::Read, out: &mut impl std::io::Write,
               size: u64, progress: Progress<'_>) -> Result<()> {
    use std::io::Read;
    let mut written = 0;
    let block = size.div_ceil(100).max(512 * 1024);
    while written < size {
        let count = block.min(size - written);
        let n = std::io::copy(&mut input.by_ref().take(count), out).map_err(err)?;
        check(n == count, "неполная резервная копия")?;
        written += n;
        if written < size {
            progress(StartupPhase::CopiedBytes(written, size));
        }
    }
    check(input.read(&mut [0u8]).map_err(err)? == 0, "изменился размер оригинала")
}

fn backup(folder: &Path, stage: &Path, cache: &Path, old: u64, progress: Progress<'_>) -> Result<(Hash, Hash, Hash)> {
    let control = checkpoint::read(folder)?.ok_or("нет контрольной записи А/Б")?;
    check(!control.has_pin(), "завершите предыдущую публикацию в исходном профиле")?;
    let src = path(folder, old);
    let mut input = open_regular(&src)?;
    let header = PartsHeader::read(&mut input)?;
    check(header.number()? == old, "неверное поколение оригинала")?;
    check_parts_lineage(folder, header)?;
    input.rewind().map_err(err)?;
    let size = input.metadata().map_err(err)?.len();
    reserve(folder, cache, size)?;
    progress(StartupPhase::Backup);
    let file = stage.join(BACKUP);
    let mut out = OpenOptions::new().write(true).create_new(true).open(&file).map_err(err)?;
    copy_backup(&mut input, &mut out, size, progress)?;
    out.sync_all().map_err(err)?;
    drop(out);
    files::sync_directory(stage)?;
    progress(StartupPhase::CheckCopy);
    let digest = migration::digest(&file)?;
    check(migration::digest(&src)? == digest, "копия не совпала с оригиналом")?;
    #[cfg(test)]
    if BREAK.get() == "damaged" {
        BREAK.set("");
        fs::write(&file, b"damaged").map_err(err)?;
    }
    progress(StartupPhase::RestoreCheck);
    let proof = restore(&file, header, cache, progress)?;
    Ok((hex_digest(header.digest), digest, proof))
}

fn random_id() -> Result<[u8; 16]> {
    Connection::open_in_memory().map_err(err)?
        .query_row("SELECT randomblob(16)", [], |r| r.get(0)).map_err(err)
}

// The one-time, automatic conversion of a legacy database has no Excel
// confirmation step. Only activate a staged copy that old peers can read.
// The verified projection already contains both composed days and periods.
fn check_legacy_readers(db: &Connection) -> Result<()> {
    let mut stmt = db.prepare(
        "SELECT w.value FROM kv k, json_each(CAST(k.json AS TEXT),'$.groups') g, json_each(g.value,'$.works') w
         WHERE k.name='settings'
         UNION ALL
         SELECT json_extract(c.value,'$.work') FROM kv k, json_each(CAST(k.json AS TEXT),'$.catalog') c
         WHERE k.name='settings'
         UNION ALL
         SELECT work FROM report_rows"
    ).map_err(err)?;
    let mut rows = stmt.query([]).map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        let work = row.get_ref(0).map_err(err)?.as_str().map_err(err)?;
        check(!analiz_import_core::shared_work_needs_updated_clients(work), "legacy-reader")?;
    }
    Ok(())
}

fn seed(stage: &Path, cache: &Path, db: Connection, old: u64,
        saved: Option<(Hash, Hash, Hash)>, progress: Progress<'_>) -> Result<Binding> {
    integrity(&db)?;
    let proof = migration::business(&db, true)?;
    if let Some((_, _, expected)) = &saved {
        check(&proof == expected, "восстановленные данные отличаются от исходных")?;
    }
    let identity = Identity { database: random_id()?, epoch: 2 };
    fs::create_dir(stage.join(DATA)).map_err(err)?;
    let dir = fixed_dir(stage, DATA)?;
    let writer = tempfile::tempdir_in(cache).map_err(err)?;
    let (_, mut client) = parts::open(records::store(&dir, identity)?.initialize()?,
        1, writer.path(), true)?;
    client.sync()?;
    let plan = parts::Input::start(db, &client)?.plan_with_progress(
        &client, parts::Review::default(), Some(&counter(progress, StartupPhase::PreparedDays)),
    )?
        .ok_or("не удалось сформировать начальное поколение")?;
    progress(StartupPhase::Publish);
    let initial = client.submit_with_mode(&plan, SubmitMode::Startup(&counter(progress, StartupPhase::SavedParts)))?;
    check(initial.number == 2 && initial.root.is_some(), "неполное начальное поколение")?;
    progress(StartupPhase::Verify);
    let fresh = tempfile::tempdir_in(cache).map_err(err)?;
    let (_, mut other) = parts::open(records::store(&dir, identity)?, 2, fresh.path(), true)?;
    check(other.sync()? == initial, "версия изменилась при проверке")?;
    integrity(&other.db)?;
    check(migration::business_with_progress(&other.db, false,
        Some(&counter(progress, StartupPhase::VerifiedTables)))? == proof,
        "не совпали источники, отчёты, периоды или настройки после переноса")?;
    if saved.is_some() { check_legacy_readers(&other.db)?; }
    let binding = Binding {
        old, original: saved.as_ref().map(|s| s.0.clone()),
        backup: saved.map(|s| s.1), business: proof, initial,
    };
    client.store.write(&stage.join(SEAL), &seal(b'9', &binding)?, false, false)?;
    Ok(binding)
}

fn empty(cache: &Path) -> Result<(TempDir, Connection)> {
    let temp = tempfile::tempdir_in(cache).map_err(err)?;
    let storage = Storage::new(temp.path().to_owned())?;
    let mut db = storage.connect()?;
    crate::storage::report_parts::migrate_v4(&mut db)?;
    Ok((temp, db))
}

fn check_empty_target(folder: &Path, stage: Option<&Path>) -> Result<()> {
    for item in fs::read_dir(folder).map_err(err)? {
        let entry = item.map_err(err)?;
        check(entry.file_name() == ".analiz-publication.lock"
            || stage.is_some_and(|ours| entry.path() == ours),
            "Папка изменилась. Для создания базы выберите пустую папку.")?;
    }
    Ok(())
}

// A local receipt bridges the one-way activation rename and the later
// workspace save. It authorizes neither an automatic reset nor another share.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recreation {
    previous: String,
    lock_created: Option<std::time::SystemTime>,
    initial: Option<Hash>,
}

impl Recreation {
    const FILE: &'static str = "recreate-v9.pending";

    fn save(&self, cache: &Path) -> Result<()> {
        let mut file = NamedTempFile::new_in(cache).map_err(err)?;
        file.write_all(&seal(b'R', self)?).map_err(err)?;
        file.as_file().sync_all().map_err(err)?;
        files::publish_file(file, &cache.join(Self::FILE))?;
        files::sync_directory(cache)
    }

    fn read(cache: &Path) -> Option<Self> {
        if directory(cache).ok()?.as_path() != cache { return None; }
        unseal(b'R', &bytes(&cache.join(Self::FILE)).ok()?).ok()
    }

    fn owns_lock(&self, metadata: &fs::Metadata, pin: Option<&str>) -> bool {
        metadata.len() == 0 && self.lock_created.is_some()
            && metadata.created().ok() == self.lock_created
            && pin.is_none_or(|old| old == self.previous)
    }
}

// The lock is never removed. Only this profile's interrupted operation may
// reuse it, after another native prompt and a full recheck under the lock.
pub(in crate::storage) fn creation_target(folder: &Path, cache: &Path, pin: Option<&str>) -> Result<bool> {
    let mut items = fs::read_dir(folder).map_err(err)?;
    let Some(first) = items.next() else { return Ok(true); };
    if first.map_err(err)?.file_name() != ".analiz-publication.lock" || items.next().is_some() {
        return Ok(false);
    }
    let Some(receipt) = Recreation::read(cache) else { return Ok(false); };
    let guard = read_guard(folder)?;
    let metadata = guard.metadata().map_err(err)?;
    Ok(receipt.owns_lock(&metadata, pin))
}

pub(in crate::storage) fn resumed_pin(folder: &Path, cache: &Path, previous: &str) -> Option<String> {
    let receipt = Recreation::read(cache)?;
    if receipt.previous != previous { return None; }
    let initial = receipt.initial.filter(|id| valid_hash(id))?;
    let pin = format!("p9:{initial}");
    // A freshly seeded A/B share starts at generation 2. Verify the exact
    // commit and its ancestry again when mounting, never just its generation.
    current(folder, 2, &pin).ok()?;
    Some(pin)
}

fn transition(folder: &Path, cache: &Path, create: bool, recreation: Option<Recreation>,
              progress: Progress<'_>, before: impl FnOnce() -> Result<()>) -> Result<()> {
    let (old, parts) = head_with_format(folder)?;
    if create {
        check(old == 0 && !parts, "выберите пустую папку")?;
        check_empty_target(folder, None)?;
    } else {
        check(parts && old >= 2, "для перехода нужна проверенная общая база А/Б")?;
        before()?;
    }
    #[cfg(test)]
    if BREAK.get() == "space" {
        BREAK.set("");
        reserve(folder, cache, u64::MAX)?;
    }
    reserve(folder, cache, 0)?;
    let stage = tempfile::Builder::new().prefix(".stage-ab-").tempdir_in(folder).map_err(err)?;
    let staged = directory(stage.path())?;
    let binding = if create {
        let (_temp, db) = empty(cache)?;
        seed(&staged, cache, db, 0, None, progress)?
    } else {
        let saved = backup(folder, &staged, cache, old, progress)?;
        #[cfg(test)]
        stop("verified")?;
        progress(StartupPhase::Convert);
        let source = Checkout::open(folder, cache)?;
        check(source.snapshot.generation == old, "изменился источник")?;
        seed(&staged, cache, source.storage.connect()?, old, Some(saved), progress)?
    };
    check(unseal::<Binding>(b'9', &bytes(&staged.join(SEAL))?)? == binding,
          "не прошла проверка активации")?;
    if let Some(expected) = &binding.backup {
        check(migration::digest(&staged.join(BACKUP))? == *expected
            && migration::digest(&path(folder, old))? == *expected
            && !checkpoint::read(folder)?.ok_or("пропала контрольная запись")?.has_pin(),
            "копия или исходная база изменилась")?;
    }
    check(head_with_format(folder)? == (old, parts), "изменилась исходная версия")?;
    files::sync_directory(&staged)?;
    #[cfg(test)]
    stop("ready")?;
    progress(StartupPhase::Activate);
    if let Some(mut receipt) = recreation {
        receipt.initial = Some(binding.initial.id()?);
        receipt.save(cache)?;
    }
    if create {
        check_empty_target(folder, Some(&staged))?;
    }
    move_once(&staged, &folder.join(ENTRY))?;
    // No cleanup after an uncertain rename, especially no fallback to old.
    let _ = stage.keep();
    #[cfg(test)]
    stop("renamed")?;
    Ok(())
}

struct Open {
    binding: Binding,
    store: Store,
    tip: Commit,
}

impl Open {
    // The second, external monotone witness also prevents an old process
    // from writing to the legacy history if the active directory vanishes.
    fn witness(&self, folder: &Path, tip: &Commit) -> Result<()> {
        let path = folder.join(FLOOR);
        let pin = hash(&seal(b'9', &self.binding)?);
        let exists = path.try_exists().map_err(err)?;
        if exists {
            let (expected, previous): (Hash, Commit) = unseal(b'F', &bytes(&path)?)?;
            check(expected == pin, "подмена базы или её контрольной записи")?;
            previous.validate(tip.identity)?;
            self.store.successor(&previous, tip)?;
            if previous == *tip { return Ok(()); }
        } else {
            check(tip == &self.binding.initial, "утрачена контрольная запись общей базы")?;
        }
        self.store.write(&path, &seal(b'F', &(pin, tip))?, false, exists)
    }

    // Callers hold the outer publication lock. Reject a missing marker,
    // another database at this path, or even an equal-numbered fork.
    fn load(folder: &Path, previous: u64, digest: Option<&str>) -> Result<Self> {
        Self::load_observing(folder, previous, digest, |_| {})
    }

    // Observe the same immutable activation handle as the ordinary trust
    // check. Do not open another share file or store UI data on the share.
    #[cfg(windows)]
    fn with_report_binding(folder: &Path, previous: u64, digest: Option<&str>)
        -> Result<(Self, Option<[u8; 32]>)>
    {
        let mut activation = None;
        let open = Self::load_observing(folder, previous, digest, |file| {
            activation = crate::storage::report_preset_scope::physical_handle(file, false);
        })?;
        let binding = activation.map(|words| {
            let mut digest = Sha256::new();
            digest.update(open.tip.identity.database);
            digest.update(open.tip.identity.epoch.to_le_bytes());
            for word in words {
                digest.update(word.to_le_bytes());
            }
            digest.update(folder.as_os_str().as_encoded_bytes());
            digest.finalize().into()
        });
        Ok((open, binding))
    }

    fn load_observing(folder: &Path, previous: u64, digest: Option<&str>,
                      inspect: impl FnOnce(&File)) -> Result<Self> {
        let root = fixed_dir(folder, ENTRY)?;
        let activation = open_regular(&root.join(SEAL))?;
        inspect(&activation);
        let binding: Binding = unseal(b'9', &read_bytes(activation)?)?;
        let initial = &binding.initial;
        let store = records::store(&fixed_dir(&root, DATA)?, initial.identity)?;
        let tip = store.tip()?;
        check(initial.number == 2 && initial.root.is_some()
            && store.commit(&initial.id()?)? == *initial
            && valid_hash(&binding.business)
            && (binding.old == 0 || (binding.old >= 2
                && binding.original.as_deref().is_some_and(valid_hash)
                && binding.backup.as_deref().is_some_and(valid_hash))),
            "неверное начальное поколение")?;
        if let Some(id) = digest.and_then(|s| s.strip_prefix("p9:")) {
            let base = store.commit(id)?;
            check(binding.number(&base)? == previous, "номер поколения не совпадает")?;
            store.successor(&base, &tip)?;
        } else {
            check(previous <= binding.old, "подтверждённая версия не найдена")?;
            if previous != 0 {
                let known = if previous == binding.old {
                    binding.original.clone()
                } else if let Some(h) = checkpoint::read(folder)?.and_then(|c| c.archived(previous)) {
                    Some(hex_digest(h.digest))
                } else {
                    generation_digest(folder, previous)?
                };
                check(known.is_some() && known.as_deref() == digest, "исходная база изменилась")?;
            }
            store.successor(initial, &tip)?;
        }
        let open = Self { binding, store, tip };
        open.witness(folder, &open.tip)?;
        Ok(open)
    }
}

// Retry only an occupied lock, before reading the head or changing state.
// Never replay a transition, an import or a publication after an I/O error.
fn read_guard(folder: &Path) -> Result<File> {
    lock_existing(folder, std::thread::sleep)
}

// Keep the six-second contention budget. A brief overlapping check should
// not force a three-second wait. No retries for network or permission errors.
pub(super) fn lock_existing(folder: &Path, mut sleep: impl FnMut(std::time::Duration)) -> Result<File> {
    let busy = fs2::lock_contended_error().raw_os_error();
    let mut waits = [50, 100, 200, 400, 750, 1000, 1500, 2000].into_iter();
    loop {
        let file = open_verified_file(&folder.join(".analiz-publication.lock"), true)?;
        match fs2::FileExt::try_lock_exclusive(&file) {
            Ok(()) => return Ok(file),
            Err(error) if busy.is_some() && error.raw_os_error() == busy => {
                let Some(ms) = waits.next() else { return Err(err(error)); };
                drop(file);
                sleep(std::time::Duration::from_millis(ms));
            }
            Err(error) => return Err(err(error)),
        }
    }
}

fn bound_guard(folder: &Path) -> Result<File> {
    read_guard(folder).map_err(|error| {
        if fs::read_dir(folder).is_ok_and(|mut entries| entries.next().is_none()) {
            EMPTY_BOUND_FOLDER.to_owned()
        } else {
            error
        }
    })
}

pub(in crate::storage) fn current(folder: &Path, previous: u64, digest: &str) -> Result<u64> {
    let _guard = bound_guard(folder)?;
    let active = Open::load(folder, previous, Some(digest))?;
    active.binding.number(&active.tip)
}

#[cfg(windows)]
pub(in crate::storage) fn current_for_checkout(
    folder: &Path, previous: u64, digest: &str, checkout: &Checkout,
) -> Result<(u64, bool)> {
    let _guard = bound_guard(folder)?;
    let (active, binding) = Open::with_report_binding(folder, previous, Some(digest))?;
    let replaced = !checkout.storage.matches_report_binding(binding);
    Ok((active.binding.number(&active.tip)?, replaced))
}

fn profile(cache: &Path) -> u64 {
    let digest = Sha256::digest(cache.as_os_str().as_encoded_bytes());
    u64::from_le_bytes(digest[..8].try_into().unwrap()).max(1)
}

pub(in crate::storage) enum OpenMode<'a> {
    Connect,
    Create,
    Recreate(&'a str),
    Resume(&'a str),
}

pub(in crate::storage) fn has_local_copy(cache: &Path) -> Result<bool> {
    match fs::symlink_metadata(cache.join(CACHE)) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(err(e)),
    }
}

// There is no server when the user has emptied the share. Check the original
// private journal without migrating, repairing or creating a database.
pub(in crate::storage) fn check_recreation(folder: &Path, cache: &Path, pin: &str) -> Result<()> {
    use rusqlite::OpenFlags;
    check(directory(cache)? == cache, "Путь локальной копии изменился.")?;
    separate(folder, cache)?;
    crate::storage::check_local_cache(cache)?;
    let local = fixed_dir(cache, CACHE)?;
    let path = Storage::new(local)?.db_path();
    let _file = open_verified_file(&path, true)?;
    let db = Connection::open_with_flags(&path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW).map_err(err)?;
    let tx = db.unchecked_transaction().map_err(err)?;
    let (clean, raw): (bool, Vec<u8>) = tx.query_row(
        "SELECT pending IS NULL, marker FROM state WHERE singleton=1 AND length(marker)<=?1",
        [LIMIT], |row| Ok((row.get(0)?, row.get(1)?)),
    ).map_err(err)?;
    check(clean, "Есть неподтверждённая запись. Сброс привязки запрещён.")?;
    // Store::marker_role for the desktop record format. There is deliberately
    // no remote Store to open or initialize while a choice is being reviewed.
    let stamp: Marker = unseal(b'Q', &raw)?;
    let last = stamp.version.ok_or("Не найдена подтверждённая версия локальной базы.")?;
    last.validate(stamp.identity)?;
    records::check_base(&tx)?;
    check(stamp.profile == profile(cache) && pin == format!("p9:{}", last.id()?)
        && stamp.revision == Some(crate::storage::read_model::revision(&tx)?),
        "Локальная копия изменилась. Сброс привязки запрещён.")
}

fn committed(client: &mut Client, tip: &Commit) -> Result<Commit> {
    // A lost reply is not permission to repeat an import. Reconcile the
    // original operation ID before clearing a private journal.
    if let Some(intent) = pending(&client.db, &client.store)? {
        let base = client.local()?;
        intent.validate(&base)?;
        let id = intent.id()?;
        if client.store.successor(&base, tip)?.as_deref() == Some(&id) {
            return client.receive(Some(&id));
        }
        let n = client.db.execute("UPDATE state SET pending=NULL WHERE singleton=1 AND pending=?1",
            [seal(b'J', &intent)?]).map_err(err)?;
        check(n == 1, "изменился журнал клиента")?;
        return Err("Предыдущая операция не опубликована. Обновите данные и заново проверьте изменения перед записью.".into());
    }
    client.receive(None)
}

// Only in a brand-new local projection. The private config is not a
// shared fact. Installing it must neither advance nor roll back the
// shared revision. A key rename in either direction still counts.
fn private_config(db: &Connection) -> Result<()> {
    let tx = db.unchecked_transaction().map_err(err)?;
    for (action, guard) in [
        ("insert", "NEW.name<>'config'"),
        ("update", "OLD.name<>'config' OR NEW.name<>'config'"),
        ("delete", "OLD.name<>'config'"),
    ] {
        tx.execute_batch(&format!(
            "DROP TRIGGER read_model_kv_{action};
             CREATE TRIGGER read_model_kv_{action} AFTER {action} ON kv
             WHEN {guard} BEGIN
               UPDATE storage_revision SET revision=revision+1 WHERE singleton=1;
             END;"
        )).map_err(err)?;
    }
    tx.commit().map_err(err)
}

pub(in crate::storage) const REBUILD: &str = "Не удалось проверить локальную копию А/Б. Выберите эту общую папку повторно для восстановления.";

fn mount(folder: &Path, cache: &Path, previous: u64, digest: Option<&str>,
         mode: OpenMode<'_>, progress: Progress<'_>, before: impl FnOnce() -> Result<()>) -> Result<Checkout> {
    let create = matches!(mode, OpenMode::Create | OpenMode::Recreate(_));
    let replacing = matches!(mode, OpenMode::Recreate(_) | OpenMode::Resume(_));
    let mut retry = false;
    if create {
        check(directory(folder)? == folder && directory(cache)? == cache, "Путь к папке изменился.")?;
        retry = fs::read_dir(folder).map_err(err)?.next().is_some();
        if retry {
            let OpenMode::Recreate(pin) = mode else { return Err("Выберите пустую папку.".into()); };
            check(creation_target(folder, cache, Some(pin))?, "Выберите пустую папку.")?;
        }
        check(previous == 0 && digest.is_none(), "Обычное подключение не разрешает сброс.")?;
        check(replacing || !has_local_copy(cache)?, "Для этой папки уже есть локальная копия.")?;
    }
    let folder = directory(folder)?;
    let cache = directory(cache)?;
    separate(&folder, &cache)?;
    crate::storage::check_local_cache(&cache)?;
    let bound = digest.is_some_and(|s| s.starts_with("p9:"));
    if !create && !folder.join(ENTRY).try_exists().map_err(err)? {
        if bound && fs::read_dir(&folder).is_ok_and(|mut entries| entries.next().is_none()) {
            return Err(EMPTY_BOUND_FOLDER.into());
        }
        check(!folder.join(FLOOR).try_exists().map_err(err)?, "пропала действующая общая база")?;
        check(head_with_format(&folder)?.1, "для подключения нужна база А/Б")?;
    }
    // Verify the private journal and reserve the previous binding before
    // writing anything in the selected share, including its publication lock.
    let previous_copy = if let OpenMode::Recreate(pin) | OpenMode::Resume(pin) = mode {
        check_recreation(&folder, &cache, pin)?;
        let saved = tempfile::Builder::new().prefix("preserved-ab-").tempdir_in(&cache).map_err(err)?;
        let mut original = open_regular(&cache.join("workspace.json"))?;
        crate::storage::file_publish::write_new_file_before(
            &saved.path().join("workspace.json"),
            |file| std::io::copy(&mut original, file).map(|_| ()).map_err(err),
            || {},
        )?;
        Some(saved)
    } else {
        None
    };
    let _guard = if create { lock_publication(&folder)? } else { read_guard(&folder)? };
    if !folder.join(ENTRY).try_exists().map_err(err)? {
        check(!bound && !folder.join(FLOOR).try_exists().map_err(err)?,
            "активная общая база недоступна, возврат к прежней версии запрещён")?;
        let recreation = if let OpenMode::Recreate(pin) = mode {
            let metadata = _guard.metadata().map_err(err)?;
            check(metadata.len() == 0 && (!retry || Recreation::read(&cache)
                .is_some_and(|r| r.owns_lock(&metadata, Some(pin)))),
                "Файл блокировки изменился. Повторите выбор папки.")?;
            let receipt = Recreation {
                previous: pin.to_owned(), lock_created: metadata.created().ok(), initial: None,
            };
            receipt.save(&cache)?;
            Some(receipt)
        } else {
            None
        };
        transition(&folder, &cache, create, recreation, progress, before)?;
    } else {
        check(!create, "в этой папке уже есть общая база")?;
    }
    #[cfg(windows)]
    let (open, binding) = Open::with_report_binding(&folder, previous, digest)?;
    #[cfg(not(windows))]
    let open = Open::load(&folder, previous, digest)?;
    let target = cache.join(CACHE);
    let profile = profile(&cache);
    if replacing || !target.try_exists().map_err(err)? {
        check(!bound || matches!(mode, OpenMode::Resume(_)), REBUILD)?;
        progress(StartupPhase::LocalCopy);
        let temp = tempfile::tempdir_in(&cache).map_err(err)?;
        let store = records::store(&open.store.folder, open.store.identity)?;
        let (_, mut receiver) = parts::open(store, profile, temp.path(), true)?;
        private_config(&receiver.db)?;
        check(receiver.receive(None)? == open.tip, "база изменилась при подключении")?;
        integrity(&receiver.db)?;
        if open.tip == open.binding.initial {
            check(migration::business(&receiver.db, false)? == open.binding.business,
                  "не совпали данные проверенной копии")?;
        }
        drop(receiver);
        if let Some(saved) = previous_copy {
            // Never place a user's database inside a disposable TempDir.
            // Retire it only after verifying the replacement projection.
            let saved = saved.keep();
            move_once(&target, &saved.join("original"))?;
        }
        move_once(temp.path(), &target)?;
        let _ = temp.keep();
    }
    let local = cache::LocalDirectory::persistent(fixed_dir(&cache, CACHE)?);
    let (storage, mut client) = parts::open(open.store, profile, local.path(), false)
        .map_err(|reason| format!("{REBUILD} {reason}"))?;
    #[cfg(test)]
    if BREAK.get() == "receive" {
        BREAK.set("");
        client.store.fault.set(Fault::BeforeLocalCommit);
    }
    progress(StartupPhase::Synchronize);
    let tip = committed(&mut client, &open.tip)?;
    #[cfg(test)]
    LAST.replace(Some(client.store.take_counts()));
    let digest = Sha256::digest(encode(b'C', &tip)?).into();
    let generation = open.binding.number(&tip)?;
    #[cfg(windows)]
    let storage = storage.bind_report_presets(binding);
    Ok(Checkout {
        storage,
        snapshot: LocalSnapshot { folder, local, generation, digest: Some(digest), reset_missing: false },
    })
}

pub(in crate::storage) fn open(folder: &Path, cache: &Path, previous: u64, digest: Option<&str>,
    mode: OpenMode<'_>, progress: Progress<'_>, before: impl FnOnce() -> Result<()>) -> Result<Checkout> {
    mount(folder, cache, previous, digest, mode, progress, before)
        .map_err(|e| match e.as_str() {
            EMPTY_BOUND_FOLDER => e,
            "legacy-reader" => LEGACY_READER_ERROR.to_owned(),
            "unsafe label" | "invalid business label" | "private value" | "local source path"
            | "work-length" | "work-control" | "work-empty" =>
                LABEL_ERROR.to_owned(),
            msg if msg.starts_with(REBUILD) => e,
            _ => format!("{RECOVER} Причина: {e}"),
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::storage) enum ExcelPhase {
    Checking,
    Submitting,
    Published,
}

pub(in crate::storage) type ExcelProgress = std::rc::Rc<std::cell::Cell<ExcelPhase>>;
pub(in crate::storage) struct Reviewed(Intent, pub(in crate::storage) Option<ExcelProgress>);

// Never copy the entire projection for a preview, a no-op, or an Excel
// replacement. Use the normal importer in a rollback-only transaction.
// A second connection sees the committed projection used for comparison.
pub(in crate::storage) fn stage_change<T>(checkout: &Checkout,
    inspect: impl FnOnce(&Transaction<'_>) -> Result<(T, Option<ChangeReview>)>)
    -> Result<(T, Option<Reviewed>)> {
    let snapshot = &checkout.snapshot;
    let folder = &snapshot.folder;
    let cache = snapshot.local.path().parent().ok_or("нет профиля клиента")?;
    let expected = snapshot.verified_digest().ok_or("нет исходного поколения")?;
    let active = {
        let _guard = read_guard(folder)?;
        Open::load(folder, snapshot.generation, Some(&format!("p9:{expected}")))?
    };
    check(active.tip.id()? == expected, "Общая база изменилась. Повторите проверку.")?;
    let (_, base) = parts::open(active.store, profile(cache), snapshot.local.path(), false)?;
    check(base.local()? == active.tip && pending(&base.db, &base.store)?.is_none(),
          "нет проверенной исходной версии")?;
    let mut db = checkout.storage.connect()?;
    // This connection is private to a single rollback-only review. Keep dirty
    // pages of a large replacement resident instead of spilling them repeatedly.
    db.pragma_update(None, "cache_size", -16384).map_err(err)?;
    let revision = crate::storage::read_model::revision(&db)?;
    let tx = crate::storage::report_parts::begin_write(&mut db, revision)?;
    check(marker(&tx, &base.store, base.profile)?.version.as_ref() == Some(&active.tip),
        "локальная версия изменилась")?;
    parts::Input::watch(&tx, true, false, true)?;
    let (review, approve) = inspect(&tx)?;
    let changes = if let Some(flags) = approve {
        #[cfg(test)]
        stop("prepare_excel")?;
        let intent = parts::Input::changes(&tx, &base, &active.tip, flags, false, None)?
            .ok_or("проверенные изменения не найдены")?;
        Some(Reviewed(intent, None))
    } else {
        None
    };
    tx.rollback().map_err(err)?;
    Ok((review, changes))
}

// Only a private candidate prepared by Runtime may cross this boundary. Its
// business operations have already passed their domain-specific checks,
// including replacement, removal and cross-source approval. Revalidate
// the pinned generation, reserve and dependencies under the writer lock.
pub(in crate::storage) fn publish(candidate: &Checkout, previous: u64, saved: &str,
    reserve: Option<&ReplacementBackup>, approved: ChangeReview, book: Option<Reviewed>) -> Result<()> {
    let snapshot = &candidate.snapshot;
    let folder = &snapshot.folder;
    let _guard = lock_publication(folder)?;
    let active = Open::load(folder, previous, Some(saved))?;
    check(snapshot.generation == previous && active.binding.number(&active.tip)? == previous
        && snapshot.verified_digest().as_deref() == Some(active.tip.id()?.as_str()),
        "Общая база изменилась. Обновите данные и повторите проверку.")?;
    snapshot.check_local_storage(&candidate.storage)?;
    let cache = snapshot.local.path().parent().ok_or("нет локального профиля")?;
    let (_, mut writer) = parts::open(records::store(&active.store.folder, active.store.identity)?,
        profile(cache), &fixed_dir(cache, CACHE)?, false)?;
    check(writer.local()? == active.tip && pending(&writer.db, &writer.store)?.is_none(),
        "не завершена предыдущая операция")?;
    let progress = book.as_ref().and_then(|review| review.1.clone());
    let changes = match book {
        Some(Reviewed(intent, _)) => {
            intent.validate(&active.tip)?;
            Some(intent)
        }
        None => parts::Input::reviewed(candidate.storage.connect()?, &active.tip)?.plan(&writer, approved)?,
    };
    if let Some(intent) = changes {
        if let Some(backup) = reserve { backup.verify()?; }
        #[cfg(test)]
        match BREAK.get() {
            "lost" | "before" => writer.store.fault.set(if BREAK.take() == "lost" {
                Fault::LostAck
            } else {
                Fault::BeforePointer
            }),
            _ => {}
        }
        let next = if let Some(phase) = progress {
            // Bound the cache only for the lifetime of this writer connection.
            writer.db.pragma_update(None, "cache_size", -16384).map_err(err)?;
            // The intent binds a random nonce, the verified parent and the exact edits.
            // Keep the same publication lock. Never resubmit after a lost acknowledgement.
            let operation = intent.id()?;
            phase.set(ExcelPhase::Submitting);
            let next = match writer.submit_with_mode(&intent, SubmitMode::ManualExcel) {
                Ok(next) => next,
                Err(error) => {
                    let tip = writer.store.tip()?;
                    if writer.store.successor(&active.tip, &tip)?.as_ref() != Some(&operation)
                        || pending(&writer.db, &writer.store)?.as_ref()
                            .map(Intent::id).transpose()?.as_ref() != Some(&operation)
                    {
                        return Err(error);
                    }
                    phase.set(ExcelPhase::Published);
                    writer.receive(Some(&operation))?
                }
            };
            check(next.operation == operation && next.parent.as_ref() == Some(&intent.base),
                  "Не удалось подтвердить операцию Excel.")?;
            phase.set(ExcelPhase::Published);
            next
        } else {
            writer.submit(&intent)?
        };
        #[cfg(test)]
        stop("after_excel")?;
        active.witness(folder, &next)?;
    }
    Ok(())
}

pub(in crate::storage) fn watch(storage: &Storage) -> Result<()> {
    parts::Input::watch(&storage.connect()?, true, false, false)
}

// An explicit, backed-up reset publishes tombstones in the same chain.
// Never replace the active directory or reuse a previous revision.
pub(in crate::storage) fn reset_changes(old: &Storage, empty: &Storage) -> Result<()> {
    let source = old.connect()?;
    let mut target = empty.connect()?;
    let tx = target.transaction().map_err(err)?;
    parts::Input::watch(&source, true, true, true)?;
    parts::Input::watch(&tx, true, false, false)?;
    for table in ["edits", "record_edits"] {
        let mut query = source.prepare(&format!("SELECT * FROM temp.{table}")).map_err(err)?;
        let mut rows = query.query([]).map_err(err)?;
        let mut append = tx.prepare(&format!("INSERT INTO {table} VALUES(?1,?2)")).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            let key: rusqlite::types::Value = row.get(0).map_err(err)?;
            let id: String = row.get(1).map_err(err)?;
            append.execute(params![key, id]).map_err(err)?;
        }
    }
    for table in ["storage_revision", "metric_catalog_revision"] {
        let sql = format!("SELECT revision FROM {table} WHERE singleton=1");
        let revision: i64 = source.query_row(&sql, [], |r| r.get(0)).map_err(err)?;
        let next = revision.checked_add(1).ok_or("переполнение ревизии")?;
        tx.execute(&format!("UPDATE {table} SET revision=?1 WHERE singleton=1"), [next]).map_err(err)?;
    }
    tx.commit().map_err(err)
}

// Explicit recovery after a native confirmation. A corrupt *branch* can be
// repaired from the authenticated root without fetching a single data page.
// If the facts themselves can no longer be trusted, keep the original files
// and validate a separate local projection before replacing the directory.
pub(in crate::storage) fn recover(folder: &Path, cache: &Path, previous: u64, pin: &str) -> Result<()> {
    let cache = directory(cache)?;
    separate(folder, &cache)?;
    crate::storage::check_local_cache(&cache)?;
    let _guard = lock_publication(folder)?;
    let open = Open::load(folder, previous, Some(pin))?;
    let local = cache.join(CACHE);
    let user = profile(&cache);
    let mut keep = None;
    if local.try_exists().map_err(err)? {
        let old = fixed_dir(&cache, CACHE)?;
        let mut storage = Storage::new(old.clone())?;
        storage.mark_parts_checkout()?;
        if storage.db_path().try_exists().map_err(err)? {
            drop(open_verified_file(&storage.db_path(), true)?);
            let mut db = storage.connect_initialized()?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
            check(pending(&tx, &open.store)?.is_none(),
                  "Есть неподтверждённая запись. Локальная база не заменена.")?;
            let raw: Vec<u8> = tx.query_row(
                "SELECT marker FROM state WHERE singleton=1 AND length(marker)<=?1",
                [LIMIT], |r| r.get(0)).map_err(err)?;
            if let Ok(state) = unseal::<Marker>(open.store.marker_role(), &raw) {
                check(state.profile == user && state.identity == open.store.identity,
                      "Найден другой профиль. Замена запрещена.")?;
                if let Some(last) = state.version {
                    open.store.successor(&last, &open.tip)?;
                    if records::check_base(&tx).is_ok()
                        && state.revision == Some(crate::storage::read_model::revision(&tx)?) {
                        let root = last.root.as_deref().ok_or("Нет отметки состава базы.")?;
                        let data = open.store.get(b'N', root)?;
                        decode::<Node>(b'N', &data)?.at(0, 0)?;
                        // Only try to repair locally after the identity, journal,
                        // ancestry and remote root checks above have succeeded.
                        let repair = || -> Result<()> {
                            tx.execute("INSERT INTO nodes VALUES(0,0,?1)
                                ON CONFLICT(depth,prefix) DO UPDATE SET value=excluded.value",
                                [data]).map_err(err)?;
                            marker(&tx, &open.store, user)?;
                            integrity(&tx)
                        };
                        if repair().is_ok() {
                            return tx.commit().map_err(err);
                        }
                        tx.rollback().map_err(err)?;
                        // Preserve the damaged projection before rebuilding it.
                    }
                }
            }
        }
        keep = Some(tempfile::Builder::new().prefix("preserved-ab-")
            .tempdir_in(&cache).map_err(err)?.keep());
    }
    let staging = tempfile::tempdir_in(&cache).map_err(err)?;
    let (_, mut fresh) = parts::open(open.store, user, staging.path(), true)?;
    private_config(&fresh.db)?;
    check(fresh.receive(None)? == open.tip, "изменение версии во время восстановления")?;
    integrity(&fresh.db)?;
    migration::business(&fresh.db, false)?;
    drop(fresh);
    if let Some(directory) = keep {
        move_once(&local, &directory.join("original"))?;
    }
    move_once(staging.path(), &local)?;
    let _ = staging.keep();
    Ok(())
}

#[test]
fn creation_does_not_activate_over_an_unrelated_file_added_while_seeding() {
    let root = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir_in(root.path()).unwrap();
    let local = tempfile::tempdir_in(root.path()).unwrap();
    let folder = directory(shared.path()).unwrap();
    let cache = directory(local.path()).unwrap();
    let other = folder.join("unrelated.txt");
    let result = open(&folder, &cache, 0, None, OpenMode::Create, &|phase| {
        if matches!(phase, StartupPhase::Activate) {
            fs::write(&other, b"keep").unwrap();
        }
    }, || panic!("no migration"));
    assert!(result.is_err());
    assert_eq!(fs::read(other).unwrap(), b"keep");
    assert!(!folder.join(ENTRY).exists());
    assert!(!cache.join(CACHE).exists());
}

#[test]
fn backup_progress_counts_written_bytes_and_detects_truncation_or_growth() {
    const BLOCK: usize = 512 * 1024;
    let bytes = vec![0x57; BLOCK * 2 + 3];
    let size = bytes.len() as u64;
    let events = std::cell::RefCell::new(Vec::new());
    let mut target = Vec::new();
    copy_backup(&mut bytes.as_slice(), &mut target, size,
        &|event| events.borrow_mut().push(event)).unwrap();
    assert_eq!(target, bytes);
    assert_eq!(events.into_inner(), [
        StartupPhase::CopiedBytes(BLOCK as u64, size),
        StartupPhase::CopiedBytes(2 * BLOCK as u64, size),
    ]);
    for advertised in [size - 1, size + 1] {
        assert!(copy_backup(&mut bytes.as_slice(), &mut Vec::new(), advertised, &|_| {}).is_err());
    }
    let mut short = [0u8; 32];
    assert!(copy_backup(&mut bytes.as_slice(), &mut short.as_mut_slice(), size,
        &|_| panic!("failed write was counted")).is_err());
}

#[test]
fn startup_counter_is_bounded_for_large_transfers() {
    let events = std::cell::RefCell::new(Vec::new());
    let report = |e| events.borrow_mut().push(e);
    let notify = counter(&report, StartupPhase::SavedParts);
    notify(0, 0);
    for i in 0..=50000 { notify(i, 50000); }
    assert_eq!(events.borrow().len(), 101);
    assert_eq!(events.borrow().last(), Some(&StartupPhase::SavedParts(50000, 50000)));
}
