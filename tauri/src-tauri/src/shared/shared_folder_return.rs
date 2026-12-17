//! Authorized return from a shared F-32 folder into a separate legacy folder.
//! The calling native route owns consent, folder grants and the private operation
//! directory. This module never changes the selected workspace.
use super::*;
use crate::storage::{
    check_local_cache, read_model, report_parts::PARTS_SCHEMA_VERSION, STORAGE_SCHEMA_VERSION,
};
use rusqlite::{Connection, OpenFlags};

const LOCK: &str = ".analiz-publication.lock";
const READY: &str = "prepared";
const REVIEW: &str = "review.json";
const V6: &str = "latest-v6.sqlite3";
const ATTEMPT: &str = "publishing";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedReturnReview {
    pub(crate) source: PathBuf,
    pub(crate) destination: PathBuf,
    pub(crate) activation_backup: PathBuf,
    pub(crate) activation_verification: String,
    pub(crate) generation: u64,
    #[serde(rename = "revision")]
    pub(crate) local_revision: i64,
    pub(crate) digest: String,
}

#[derive(Serialize, Deserialize)]
struct Prepared {
    review: SharedReturnReview,
    v6_verification: String,
    legacy_revision: i64,
    legacy_digest: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct SharedReturnReceipt {
    pub generation: u64,
    pub revision: i64,
    pub digest: String,
    pub v6_backup: PathBuf,
    pub v6_verification: String,
}

impl SharedReturnReview {
    pub fn source(&self) -> &Path {
        &self.source
    }
    pub fn destination(&self) -> &Path {
        &self.destination
    }
    pub fn activation_backup(&self) -> &Path {
        &self.activation_backup
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn local_revision(&self) -> i64 {
        self.local_revision
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }

    pub(crate) fn from_managed(
        source: &Path,
        destination: &Path,
        activation_backup: &Path,
        generation: u64,
        local_revision: i64,
        digest: String,
        verifier: &Storage,
    ) -> Result<Self, String> {
        let source = directory(source)?;
        let destination = directory(destination)?;
        let activation_backup = fs::canonicalize(activation_backup).map_err(err)?;
        check_local_cache(
            activation_backup
                .parent()
                .ok_or("Не найдена папка резерва v4.")?,
        )?;
        separate(&source, &destination)?;
        separate(&source, &activation_backup)?;
        separate(&destination, &activation_backup)?;
        let activation_verification = checkpoint::return_reserve(&source)?
            .ok_or("Для этой активации нет контрольной записи возврата.")?;
        let review = Self {
            source,
            destination,
            activation_backup,
            activation_verification,
            generation,
            local_revision,
            digest,
        };
        review.check_source()?;
        review.check_activation_backup(verifier)?;
        Ok(review)
    }

    fn checked_paths(&self, operation: &Path) -> Result<(), String> {
        // Require the canonical paths captured by the trusted native review.
        if directory(&self.source)? != self.source
            || directory(&self.destination)? != self.destination
            || !fs::symlink_metadata(&self.activation_backup)
                .map_err(err)?
                .file_type()
                .is_file()
            || fs::canonicalize(&self.activation_backup).map_err(err)? != self.activation_backup
        {
            return Err("Путь подтверждённой папки или резерва изменился.".into());
        }
        separate(&self.source, &self.destination)?;
        separate(&self.source, operation)?;
        separate(&self.destination, operation)?;
        separate(&self.source, &self.activation_backup)?;
        separate(&self.destination, &self.activation_backup)
    }

    fn check_source(&self) -> Result<(), String> {
        if head_with_format(&self.source)? != (self.generation, true) {
            return Err("Исходное поколение F-32 изменилось.".into());
        }
        let mut file = open_regular(&path(&self.source, self.generation))?;
        let SharedHeader::Parts(header) = SharedHeader::read(&mut file, self.generation)? else {
            return Err("Исходный снимок не относится к F-32.".into());
        };
        if hex_digest(header.digest) != self.digest {
            return Err("Контрольная сумма исходного снимка F-32 изменилась.".into());
        }
        check_parts_lineage(&self.source, header)?;
        header.verify_payload(&mut file, &mut std::io::sink())
    }

    fn check_activation_backup(&self, verifier: &Storage) -> Result<(), String> {
        if verifier
            .restore_preview(&self.activation_backup)?
            .verification
            != self.activation_verification
            || schema_version(&self.activation_backup)? != STORAGE_SCHEMA_VERSION
        {
            return Err("Проверенный резерв v4 изменился.".into());
        }
        Ok(())
    }
}

fn schema_version(file: &Path) -> Result<i64, String> {
    Connection::open_with_flags(
        file,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .and_then(|conn| conn.pragma_query_value(None, "user_version", |row| row.get(0)))
    .map_err(err)
}

fn only_lock(folder: &Path) -> Result<bool, String> {
    for entry in fs::read_dir(folder).map_err(err)? {
        let entry = entry.map_err(err)?;
        if entry.file_name() != LOCK || !entry.file_type().map_err(err)?.is_file() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(err(e)),
    }
}

fn save_prepared(
    review: &SharedReturnReview,
    operation: &Path,
    verifier: &Storage,
) -> Result<(), String> {
    if !only_lock(&review.destination)? {
        return Err("Выберите новую пустую общую папку.".into());
    }
    review.check_activation_backup(verifier)?;
    let staging = tempfile::tempdir_in(operation).map_err(err)?;
    let source = Checkout::open(&review.source, staging.path())?;
    if source.snapshot.generation() != review.generation
        || source.snapshot.verified_digest().as_deref() != Some(review.digest.as_str())
    {
        return Err("Исходный снимок F-32 изменился.".into());
    }

    // The fresh checkout contains the published data without this client's
    // local preferences. Archive the revision of that verified generation.
    let published_revision = source.storage.revision()?;
    let archive = staging.path().join(V6);
    if source.storage.backup_sqlite_verified(&archive)? != published_revision
        || schema_version(&archive)? != PARTS_SCHEMA_VERSION
    {
        return Err("Не удалось проверить копию актуальной базы F-32.".into());
    }
    let v6_verification = verifier.restore_preview(&archive)?.verification;
    let legacy = Checkout::empty_successor(&review.destination, staging.path(), 0, None, false)?;
    verifier.restore_verified_copy(
        &review.activation_backup,
        &review.activation_verification,
        &legacy.storage.db_path(),
    )?;

    // A valid but unrelated v4 backup must not be used for this activation.
    // The full reserve may include local config changes since the last v4
    // publication. Read that publication's revision from its verified payload.
    let floor = read_format_floor(&review.source)?.ok_or("Нет маркера активации F-32.")?;
    let base = floor.number()? - 1;
    let mut preceding = open_regular(&path(&review.source, base))?;
    let (digest, reset) = snapshot_header(&mut preceding, base)?;
    let mismatch = "Резерв v4 не совпадает с подтверждённым снимком до активации.";
    if digest != floor.base_digest() {
        return Err(mismatch.into());
    }
    let legacy_revision = {
        check_space(staging.path(), remaining(&mut preceding)?)?;
        let mut payload = NamedTempFile::new_in(staging.path()).map_err(err)?;
        if transfer_snapshot(&mut preceding, payload.as_file_mut(), reset)? != digest {
            return Err(mismatch.into());
        }
        let payload = payload.into_temp_path();
        let wire = Connection::open_with_flags(
            &payload,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(err)?;
        read_model::revision(&wire)?
    };

    // Only the private restored copy takes the published revision. Verify its
    // entire wire projection with the original digest before publishing it.
    let changed = legacy
        .storage
        .connect()?
        .execute(
            "UPDATE storage_revision SET revision=?1 WHERE singleton=1",
            [legacy_revision],
        )
        .map_err(err)?;
    if changed != 1 {
        return Err(mismatch.into());
    }
    let publication = legacy.snapshot.prepare_publication(&legacy.storage)?;
    if transfer_snapshot(
        &mut open_regular(&publication.source)?,
        &mut std::io::sink(),
        reset,
    )? != digest
    {
        return Err(mismatch.into());
    }

    publication.persist(staging.path())?;
    let legacy_digest = publication.digest();
    drop(publication);
    drop(legacy);
    drop(source);
    let record = Prepared {
        review: review.clone(),
        v6_verification,
        legacy_revision,
        legacy_digest,
    };
    crate::storage::file_publish::write_new_file_before(
        &staging.path().join(REVIEW),
        |file| serde_json::to_writer(file, &record).map_err(err),
        || {},
    )?;
    // The private directory is serialized by the operation lock. Retain the
    // exact same publication and v6 backup for retries, also across restart.
    let ready = operation.join(READY);
    #[cfg(unix)]
    File::open(staging.path())
        .and_then(|f| f.sync_all())
        .map_err(err)?;
    #[cfg(not(windows))]
    fs::rename(staging.path(), &ready).map_err(err)?;
    #[cfg(windows)]
    move_write_through(staging.path(), &ready).map_err(err)?;
    #[cfg(unix)]
    File::open(operation)
        .and_then(|f| f.sync_all())
        .map_err(err)?;
    Ok(())
}

fn mark_attempt(parent: &Path, attempt: &Path) -> Result<(), String> {
    let staging = NamedTempFile::new_in(parent).map_err(err)?;
    staging.as_file().sync_all().map_err(err)?;
    let staging = staging.into_temp_path();
    #[cfg(not(windows))]
    staging
        .persist_noclobber(attempt)
        .map_err(|e| err(e.error))?;
    #[cfg(windows)]
    move_write_through(&staging, attempt).map_err(err)?;
    #[cfg(unix)]
    File::open(parent).and_then(|f| f.sync_all()).map_err(err)?;
    Ok(())
}

/// Run only after native confirmation. Keep the private operation directory as
/// long as the v6 reserve or retry receipt is needed. A different reviewed
/// request requires its own directory. Do not expose the directory via IPC.
pub(crate) fn publish_shared_return(
    review: &SharedReturnReview,
    operation: &Path,
    current_local_revision: i64,
) -> Result<SharedReturnReceipt, String> {
    publish_return_with(
        review,
        operation,
        current_local_revision,
        || Ok(()),
        || Ok(()),
    )
}

fn publish_return_with(
    review: &SharedReturnReview,
    operation: &Path,
    current_local_revision: i64,
    before_publish: impl FnOnce() -> Result<(), String>,
    after_publish: impl FnOnce() -> Result<(), String>,
) -> Result<SharedReturnReceipt, String> {
    if review.local_revision != current_local_revision {
        return Err("Ревизия исходной базы F-32 изменилась.".into());
    }
    let operation = directory(operation)?;
    check_local_cache(&operation)?;
    review.checked_paths(&operation)?;
    let _operation_lock = lock_publication(&operation)?;
    let scratch = tempfile::tempdir_in(&operation).map_err(err)?;
    let verifier = Storage::new(scratch.path().join("verify"))?;

    // This handle is read-only and opens an existing lock. It cannot create
    // anything in the source share. All supported writers serialize here.
    let source_lock = open_regular(&review.source.join(LOCK))?;
    fs2::FileExt::try_lock_exclusive(&source_lock).map_err(err)?;
    let activation_verification = checkpoint::return_reserve(&review.source)?
        .ok_or("Контрольная запись возврата отсутствует. Общая база сохранена.")?;
    if activation_verification != review.activation_verification {
        return Err(
            "Проверенный резерв v4 изменился или не соответствует снимку до активации.".into(),
        );
    }
    review.check_source()?;
    let ready = operation.join(READY);
    if !exists(&ready)? {
        save_prepared(review, &operation, &verifier)?;
    }
    if directory(&ready)? != ready {
        return Err("Папка подготовленного возврата изменилась.".into());
    }
    let prepared: Prepared =
        serde_json::from_reader(open_regular(&ready.join(REVIEW))?).map_err(err)?;
    if prepared.review != *review {
        return Err("Подготовленный возврат относится к другому подтверждению.".into());
    }
    review.check_activation_backup(&verifier)?;
    let archive = ready.join(V6);
    if verifier.restore_preview(&archive)?.verification != prepared.v6_verification
        || schema_version(&archive)? != PARTS_SCHEMA_VERSION
    {
        return Err("Проверенная копия актуальной базы F-32 изменилась.".into());
    }
    let publication = Publication::resume(&review.destination, &ready)?;
    if publication.digest() != prepared.legacy_digest
        || publication.generation() != 1
        || publication.is_parts()
        || publication.base.is_some()
        || publication.reset.is_some()
    {
        return Err("Ожидалась публикация первого снимка прежнего формата.".into());
    }

    let target = path(&review.destination, 1);
    let attempt = ready.join(ATTEMPT);
    if !exists(&attempt)? && !only_lock(&review.destination)? {
        return Err("Выберите новую пустую общую папку.".into());
    }
    let _destination_lock = lock_publication(&review.destination)?;
    if !exists(&attempt)? || !publication.confirmed(&target)? {
        if !only_lock(&review.destination)? {
            return Err("Выберите новую пустую общую папку.".into());
        }
        // Publication::publish would reacquire this same lock. Use the normal
        // staging, base check and no-clobber finisher under the held lock.
        let staged = publication.stage_snapshot()?;
        publication.check_base()?;
        if !exists(&attempt)? {
            mark_attempt(&ready, &attempt)?;
        }
        before_publish()?;
        publication.finish_publication(staged, &target)?;
        after_publish()?;
    }
    if head_with_format(&review.destination)? != (1, false) {
        return Err("Папка возврата уже обновилась. Проверьте её перед подключением.".into());
    }
    let restored = Checkout::open(&review.destination, scratch.path())?;
    if restored.snapshot.verified_digest().as_deref() != Some(publication.digest().as_str())
        || restored.storage.revision()? != prepared.legacy_revision
    {
        return Err("Не удалось перечитать точный опубликованный снимок возврата.".into());
    }
    Ok(SharedReturnReceipt {
        generation: 1,
        revision: prepared.legacy_revision,
        digest: publication.digest(),
        v6_backup: archive,
        v6_verification: prepared.v6_verification,
    })
}

#[cfg(test)]
#[path = "tests/shared_folder_return_tests.rs"]
mod tests;
