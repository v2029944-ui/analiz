//! Offline-only database activation. A restore request is prepared in the
//! running app; the next application launch performs the swap before Storage
//! opens SQLite. Keep original and verified safety copies on disk.
use super::*;
use fs2::FileExt;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

// Only startup can consume a confirmed personal switch. No IPC arms it.
#[allow(dead_code)]
#[path = "personal_switch.rs"]
mod personal_switch;
pub use personal_switch::wal_start::{PersonalSwitchReview, PersonalSwitchStatus};

const REQUEST: &str = ".analiz-restore-pending.json";

fn matches_restore_table_constraints(
    conn: &Connection,
    standard: &Connection,
    name: &str,
    sql: Option<&str>,
    known: Option<&str>,
    legacy: bool,
) -> Result<bool, String> {
    type SchemaColumn = ((String, String, i64, i64), bool);
    let columns =
        |db: &Connection| -> Result<Vec<SchemaColumn>, String> {
            let mut statement = db.prepare(
            "SELECT name,type,pk,hidden,\"notnull\" FROM pragma_table_xinfo(?1) ORDER BY name",
        ).map_err(err)?;
            let rows = statement
                .query_map([name], |r| {
                    Ok(((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?), r.get(4)?))
                })
                .map_err(err)?;
            rows.collect::<rusqlite::Result<_>>().map_err(err)
        };
    let actual = columns(conn)?;
    let expected = columns(standard)?;
    let allowed = if legacy {
        // Historical schemas can omit newer columns or require a previously
        // mandatory amount, but may not drop a still-required NOT NULL.
        actual.iter().all(|(column, not_null)| {
            expected
                .iter()
                .any(|(other, required)| column == other && (!required || *not_null))
        })
    } else {
        actual == expected
    };
    if !allowed {
        return Ok(false);
    }
    let foreign_keys = |db: &Connection| -> Result<String, String> {
        db.query_row(
            "SELECT json_group_array(json_array(id,seq,\"table\",\"from\",\"to\",on_update,on_delete,\"match\") ORDER BY id,seq)
             FROM pragma_foreign_key_list(?1)", [name], |row| row.get(0),
        ).map_err(err)
    };
    if foreign_keys(conn)? != foreign_keys(standard)? {
        return Ok(false);
    }
    // SQLite does not expose CHECK constraints in pragma_table_xinfo.
    // Definitions of tables with CHECK are stable on the supported versions.
    if [sql, known]
        .into_iter()
        .flatten()
        .any(|definition| definition.to_ascii_uppercase().contains("CHECK"))
    {
        return Ok(sql.zip(known).is_some_and(|(actual, expected)| {
            actual
                .split_ascii_whitespace()
                .eq(expected.split_ascii_whitespace())
        }));
    }
    Ok(true)
}

fn check_personal_restore_schema(path: &Path) -> Result<(), String> {
    let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(err)?;
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(err)?;
    if version > STORAGE_SCHEMA_VERSION {
        return Err("Формат резервной копии пока не поддерживается для замены личной базы. Проверьте резерв, восстановив его в отдельный файл.".into());
    }
    let standard = Connection::open_in_memory().map_err(err)?;
    initialize_storage_schema(&standard, 0)?;
    let invalid =
        || "В резервной копии есть неподдерживаемые объекты схемы личной базы.".to_string();
    let mut objects = conn.prepare(
        "SELECT type,name,tbl_name,sql FROM main.sqlite_schema WHERE substr(name,1,7)<>'sqlite_'",
    ).map_err(err)?;
    let mut objects = objects.query([]).map_err(err)?;
    while let Some(obj) = objects.next().map_err(err)? {
        let kind: String = obj.get(0).map_err(err)?;
        let name: String = obj.get(1).map_err(err)?;
        let table: String = obj.get(2).map_err(err)?;
        let sql: Option<String> = obj.get(3).map_err(err)?;
        let known: Option<String> = standard
            .query_row(
                "SELECT sql FROM sqlite_schema WHERE type=?1 AND name=?2 AND tbl_name=?3",
                params![kind, name, table],
                |row| row.get(0),
            )
            .optional()
            .map_err(err)?
            .ok_or_else(invalid)?;
        if kind == "table" {
            let physical: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_list WHERE schema='main' AND name=?1 AND type='table')",
                [&name], |row| row.get(0),
            ).map_err(err)?;
            if !physical
                || !matches_restore_table_constraints(
                    &conn,
                    &standard,
                    &name,
                    sql.as_deref(),
                    known.as_deref(),
                    version < STORAGE_SCHEMA_VERSION,
                )?
            {
                return Err(invalid());
            }
        } else if sql != known {
            return Err(invalid());
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreLaunchResult {
    pub restored: bool,
    pub message: String,
}
pub struct RestoreLaunchInfo(pub Option<RestoreLaunchResult>);

pub struct AppRestoreLock {
    root: PathBuf,
    install_or_restore: Mutex<()>,
    // Drop the SQLite reservation before the process releases the profile.
    personal_confirmation: Mutex<Option<personal_switch::wal_start::PersonalConfirmation>>,
    personal_excel_file: Mutex<Option<fs::File>>,
    _file: fs::File,
}
impl AppRestoreLock {
    /// The caller retains the one startup lease for the application's lifetime.
    pub fn acquire_for_startup(root: &Path) -> Result<(Self, Option<RestoreLaunchResult>), String> {
        let lease = Self::acquire(root)?;
        let restored = match lease.apply_reviewed_switch(root)? {
            Some(version @ (5 | 6)) => Some(RestoreLaunchResult {
                restored: true,
                message: format!(
                    "Проверенная личная база v{version} открыта. Прежняя база сохранена отдельно."
                ),
            }),
            Some(4) => Some(RestoreLaunchResult {
                restored: true,
                message: "Личная база v4 возвращена. Составная база сохранена отдельно.".into(),
            }),
            Some(_) => return Err("Неподдерживаемая версия личной базы.".into()),
            None => apply_pending_restore_or_open_original(root)?,
        };
        Ok((lease, restored))
    }

    pub fn acquire(root: &Path) -> Result<Self, String> {
        fs::create_dir_all(root).map_err(err)?;
        let root = fs::canonicalize(root).map_err(err)?;
        let path = root.join(".analiz-app-running.lock");
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(err)?;
        file.try_lock_exclusive().map_err(|_| {
            "Другой экземпляр приложения уже использует данные. Закройте его перед запуском."
                .to_string()
        })?;
        Ok(Self {
            root,
            install_or_restore: Mutex::new(()),
            personal_confirmation: Mutex::new(None),
            personal_excel_file: Mutex::new(None),
            _file: file,
        })
    }

    // Never wait for an installer while holding the workspace lock.
    fn lock_install_or_restore(&self) -> Result<std::sync::MutexGuard<'_, ()>, String> {
        self.install_or_restore.try_lock().map_err(|error| match error {
            std::sync::TryLockError::WouldBlock =>
                "Дождитесь завершения установки обновления или операции с личной базой.".into(),
            std::sync::TryLockError::Poisoned(_) =>
                "Не удалось подтвердить состояние обновления и личной базы. Перезапустите приложение.".into(),
        })
    }

    pub fn install_update<T>(
        &self,
        install: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let _operation = self.lock_install_or_restore()?;
        let pending = personal_switch::present(&request_file(&self.root))?;
        // The in-memory reservation also covers an uncertain marker removal.
        let confirmed = self
            .personal_confirmation
            .try_lock()
            .map_err(err)?
            .is_some();
        if pending || confirmed {
            return Err("Завершите или отмените восстановление или переключение личной базы перед обновлением.".into());
        }
        install()
    }

    pub fn schedule_legacy_restore(
        &self,
        store: &Storage,
        source: &Path,
        digest: &str,
    ) -> Result<ScheduledRestore, String> {
        let _operation = self.lock_install_or_restore()?;
        self.check_legacy_restore_target(store)?;
        store.schedule_restore(source, digest)
    }

    pub fn cancel_legacy_restore(&self, store: &Storage) -> Result<bool, String> {
        let _operation = self.lock_install_or_restore()?;
        self.check_legacy_restore_target(store)?;
        store.cancel_scheduled_restore()
    }

    fn check_legacy_restore_target(&self, store: &Storage) -> Result<(), String> {
        if fs::canonicalize(store.root()).map_err(err)? != self.root {
            return Err("Блокировка относится к другому личному профилю.".into());
        }
        if self
            .personal_confirmation
            .try_lock()
            .map_err(err)?
            .is_some()
        {
            return Err("Завершите или отмените подтверждённое переключение личной базы.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreRequest {
    version: u8,
    stage: String,
    previous: String,
    safety: String,
    digest: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledRestore {
    pub report_count: i64,
    pub restart_required: bool,
}

fn leaf(root: &Path, name: &str, prefix: &str) -> Result<PathBuf, String> {
    if !name.starts_with(prefix)
        || !name.ends_with(".sqlite3")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        || name.contains("..")
    {
        return Err("Неправильный файл служебного восстановления.".into());
    }
    Ok(root.join(name))
}
fn request_file(root: &Path) -> PathBuf {
    root.join(REQUEST)
}

fn load_request(root: &Path) -> Result<Option<RestoreRequest>, String> {
    let p = request_file(root);
    if !p.exists() {
        return Ok(None);
    }
    let meta = fs::symlink_metadata(&p).map_err(err)?;
    if !meta.file_type().is_file() || meta.len() > 4096 {
        return Err("Повреждён запрос на восстановление. Рабочая база не изменена.".into());
    }
    let req: RestoreRequest =
        serde_json::from_slice(&fs::read(&p).map_err(err)?).map_err(|_| {
            "Не удалось прочитать запрос восстановления. Рабочая база не изменена.".to_string()
        })?;
    if req.version != 1
        || req.digest.len() != 64
        || !req.digest.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("Некорректный запрос восстановления. Рабочая база не изменена.".into());
    }
    for (name, prefix) in [
        (&req.stage[..], ".analiz-restore-stage-"),
        (&req.previous[..], ".analiz-restore-previous-"),
        (&req.safety[..], ".analiz-restore-safety-"),
    ] {
        leaf(root, name, prefix)?;
    }
    Ok(Some(req))
}

fn ensure_no_wal(path: &Path) -> Result<(), String> {
    if path.exists() {
        // A previous process might have stopped with committed WAL pages.
        // Checkpoint a live file before attempting to move it.
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(err)?;
        let (busy, _, _): (i64, i64, i64) = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(err)?;
        if busy != 0 {
            return Err(
                "База используется другим процессом. Закройте другие экземпляры программы.".into(),
            );
        }
    }
    for extension in ["-wal", "-shm"] {
        let mut name = path.as_os_str().to_os_string();
        name.push(extension);
        if fs::symlink_metadata(PathBuf::from(name)).is_ok() {
            return Err(
                "У базы остались WAL-файлы. Восстановление остановлено, чтобы не повредить данные."
                    .into(),
            );
        }
    }
    Ok(())
}

fn finalize_safety_backup(path: &Path) -> Result<(), String> {
    ensure_regular(path)?;
    {
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(err)?;
        let (busy, _, _): (i64, i64, i64) = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(err)?;
        if busy != 0 {
            return Err("Защитная копия SQLite занята, восстановление отменено.".into());
        }
        let mode: String = conn
            .query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))
            .map_err(err)?;
        if mode != "delete" {
            return Err("Не удалось завершить защитную копию SQLite без WAL.".into());
        }
    }
    ensure_no_wal(path)
}

fn ensure_regular(path: &Path) -> Result<(), String> {
    if !fs::symlink_metadata(path)
        .map_err(err)?
        .file_type()
        .is_file()
    {
        return Err("Файл восстановления не является обычным файлом.".into());
    }
    Ok(())
}

impl Storage {
    /// Create the candidate in the app data directory. This command never
    /// renames, removes or writes to the active reports.sqlite3.
    pub fn schedule_restore(
        &self,
        source: &Path,
        digest: &str,
    ) -> Result<ScheduledRestore, String> {
        self.schedule_restore_with(source, digest, |out, request| {
            serde_json::to_writer(out, request).map_err(err)
        })
    }

    fn schedule_restore_with(
        &self,
        source: &Path,
        digest: &str,
        write_request: impl FnOnce(&mut dyn Write, &RestoreRequest) -> Result<(), String>,
    ) -> Result<ScheduledRestore, String> {
        self.ensure_personal_writable()?;
        let root = fs::canonicalize(&self.root).map_err(err)?;
        if fs::symlink_metadata(request_file(&root)).is_ok() {
            return Err(
                "Восстановление уже запланировано. Перезапустите программу перед новым запросом."
                    .into(),
            );
        }
        // Independent copies support F-32, but the personal database still opens v4.
        let source = recovery::validate_backup(&self.db_path(), source)?;
        check_personal_restore_schema(&source)?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(err)?
            .as_nanos();
        let tag = format!("{}-{stamp}", std::process::id());
        let req = RestoreRequest {
            version: 1,
            stage: format!(".analiz-restore-stage-{tag}.sqlite3"),
            previous: format!(".analiz-restore-previous-{tag}.sqlite3"),
            safety: format!(".analiz-restore-safety-{tag}.sqlite3"),
            digest: digest.to_owned(),
        };
        let candidate = leaf(&root, &req.stage, ".analiz-restore-stage-")?;
        let copied = self.restore_verified_copy(&source, digest, &candidate)?;
        check_personal_restore_schema(&candidate)?;
        // Publish only a complete, synced request. The verified candidate
        // remains available for recovery if publication fails.
        super::file_publish::write_new_file_before(
            &request_file(&root),
            |out| write_request(out, &req),
            || {},
        )?;
        Ok(ScheduledRestore {
            report_count: copied.report_count,
            restart_required: true,
        })
    }
}

impl Storage {
    pub fn restore_is_pending(&self) -> Result<bool, String> {
        Ok(load_request(&self.root)?.is_some())
    }

    /// A cancellation never modifies the live SQLite file; the staged copy is
    /// retained as an independent recovery artifact.
    pub fn cancel_scheduled_restore(&self) -> Result<bool, String> {
        let root = fs::canonicalize(&self.root).map_err(err)?;
        let Some(req) = load_request(&root)? else {
            return Ok(false);
        };
        let previous = leaf(&root, &req.previous, ".analiz-restore-previous-")?;
        if previous.exists() {
            return Err(
                "Восстановление уже началось. Перезапустите приложение для безопасного отката."
                    .into(),
            );
        }
        fs::remove_file(request_file(&root)).map_err(err)?;
        Ok(true)
    }
}

/// Only permit normal startup after a failed preflight if we can prove the
/// original live database has not been moved. If a rename was started, fail
/// closed and preserve recovery artifacts.
pub fn apply_pending_restore_or_open_original(
    root: &Path,
) -> Result<Option<RestoreLaunchResult>, String> {
    match apply_pending_restore(root) {
        Ok(outcome) => Ok(outcome),
        Err(problem) => {
            let live = root.join("reports.sqlite3");
            let original_is_still_present = match load_request(root) {
                Ok(Some(req)) => {
                    let previous = leaf(root, &req.previous, ".analiz-restore-previous-")?;
                    !previous.exists()
                }
                // A completed rollback deletes the pending request.
                Ok(None) => true,
                Err(_) => false,
            };
            if original_is_still_present
                && ensure_regular(&live).is_ok()
                && recovery::check_original_snapshot(&live).is_ok()
            {
                return Ok(Some(RestoreLaunchResult {
                    restored: false,
                    message: format!(
                        "Отложенное восстановление не выполнено: {problem}. Текущая база сохранена. Проверьте копию или отмените запрос."
                    ),
                }));
            }
            Err(problem)
        }
    }
}

/// The process lock must already be held. Do not run when any Storage
/// connection from this application is open.
pub fn apply_pending_restore(root: &Path) -> Result<Option<RestoreLaunchResult>, String> {
    let Some(req) = load_request(root)? else {
        return Ok(None);
    };
    let live = root.join("reports.sqlite3");
    let candidate = leaf(root, &req.stage, ".analiz-restore-stage-")?;
    let previous = leaf(root, &req.previous, ".analiz-restore-previous-")?;
    let safety = leaf(root, &req.safety, ".analiz-restore-safety-")?;

    // Interrupted activation: restore the original without opening or changing
    // the recovered file, and never overwrite the original backup.
    if previous.exists() {
        ensure_regular(&previous)?;
        ensure_no_wal(&live)?;
        if live.exists() {
            ensure_regular(&live)?;
            let orphan = root.join(
                req.stage
                    .replace(".analiz-restore-stage-", ".analiz-restore-interrupted-"),
            );
            if orphan.exists() {
                return Err("Обнаружены файлы незавершённого восстановления. Восстановление остановлено без перезаписи.".into());
            }
            fs::rename(&live, &orphan).map_err(err)?;
        }
        fs::rename(&previous, &live).map_err(err)?;
        fs::remove_file(request_file(root)).map_err(err)?;
        return Ok(Some(RestoreLaunchResult {
            restored: false,
            message: "Предыдущая попытка восстановления была прервана. Исходная база возвращена; защитная копия сохранена.".into(),
        }));
    }

    ensure_regular(&candidate)?;
    check_personal_restore_schema(&candidate)?;
    let target = recovery::check_snapshot(&candidate)?;
    if target.verification != req.digest {
        return Err(
            "Подготовленная копия изменилась или повреждена. Рабочая база не затронута.".into(),
        );
    }
    ensure_regular(&live)?;
    let current = recovery::check_original_snapshot(&live)?;
    let space = fs2::available_space(root).map_err(err)?;
    if space < current.bytes.saturating_add(16 * 1024 * 1024) {
        return Err("Для создания защитной копии текущей базы недостаточно места. Восстановление не выполнено.".into());
    }
    if safety.exists() {
        ensure_regular(&safety)?;
        if recovery::check_original_snapshot(&safety)?.verification != current.verification {
            return Err("Ранее созданная защитная копия отличается от рабочей базы. Переключение остановлено.".into());
        }
    } else {
        let storage = Storage::new(root.to_path_buf())?;
        storage.backup_sqlite_verified(&safety)?;
    }
    // An offline safety backup must be self-contained; a lone .sqlite3 file
    // has to remain recoverable even if WAL/SHM sidecars are lost.
    finalize_safety_backup(&safety)?;
    if recovery::check_original_snapshot(&safety)?.verification != current.verification {
        return Err(
            "Защитная копия рабочей базы не прошла сравнение. Восстановление остановлено.".into(),
        );
    }
    // Refuse to move the live file with pending WAL pages or any remaining
    // SQLite readers. A previous app version may not honor our process lock.
    ensure_no_wal(&live)?;
    // An older application may not honor our process lock. Abort if the
    // source changed after the verified safety backup was made.
    if recovery::check_original_snapshot(&live)?.verification != current.verification {
        return Err(
            "Рабочая база изменилась во время подготовки восстановления. Повторите действие."
                .into(),
        );
    }
    ensure_no_wal(&live)?;
    fs::rename(&live, &previous).map_err(err)?;
    let attempt = (|| {
        // A second process that does not use our lock must not create a new
        // live database between the two renames.
        if fs::symlink_metadata(&live).is_ok() {
            return Err("База снова открыта другим процессом. Восстановление отменено.".into());
        }
        fs::rename(&candidate, &live).map_err(err)?;
        let restored = recovery::check_snapshot(&live)?;
        if restored.verification != req.digest {
            return Err("Восстановленная база не совпала с проверенной копией.".into());
        }
        // Confirm current Rust schema can be opened before committing swap.
        let storage = Storage::new(root.to_path_buf())?;
        storage.revision()?;
        // Initialization must not silently import/migrate a different data set.
        if recovery::check_snapshot(&live)?.verification != req.digest {
            return Err(
                "Структура или данные изменились при открытии восстановленной базы.".into(),
            );
        }
        fs::remove_file(request_file(root)).map_err(err)?;
        Ok(RestoreLaunchResult {
            restored: true,
            message: format!(
                "Восстановление выполнено: {} отчётов. Предыдущая база сохранена в папке данных.",
                restored.report_count
            ),
        })
    })();
    if attempt.is_err() {
        // Never remove the previous database. If either rename fails, stop
        // startup rather than start an application with ambiguous data.
        ensure_no_wal(&live)?;
        if live.exists() {
            let orphan = root.join(
                req.stage
                    .replace(".analiz-restore-stage-", ".analiz-restore-interrupted-"),
            );
            fs::rename(&live, &orphan).map_err(err)?;
        }
        fs::rename(&previous, &live).map_err(err)?;
        let _ = fs::remove_file(request_file(root));
    }
    attempt.map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    fn data(amount: f64) -> Value {
        json!({"reports":[{"id":"day-a","type":"day","start":"2024-01-01","end":"2024-01-01",
            "rows":[{"work":"Ремонт","organization":"СМУ16","count":1,"amount":amount}]}],
            "settings":{"orgNames":["СМУ16","АВТО","ТРАК","ЦЕНТР"],"groups":[],"catalog":[]}})
    }

    #[test]
    fn partial_pending_request_write_keeps_original_database_openable() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("live");
        let store = Storage::new(root.clone()).unwrap();
        store.save(data(10.0)).unwrap();
        let backup = dir.path().join("source.sqlite3");
        store.backup_sqlite_verified(&backup).unwrap();
        let digest = store.restore_preview(&backup).unwrap().verification;
        store.save(data(20.0)).unwrap();

        let result = store.schedule_restore_with(&backup, &digest, |out, request| {
            out.write_all(br#"{"version":1,"stage":"#).map_err(err)?;
            out.flush().map_err(err)?;
            assert!(!request_file(&root).exists());
            assert_eq!(
                recovery::check_snapshot(&root.join(&request.stage))?.verification,
                digest
            );
            Err("injected partial request write failure".into())
        });
        assert_eq!(
            result.unwrap_err(),
            "injected partial request write failure"
        );
        assert!(!store.restore_is_pending().unwrap());
        drop(store);

        let _lock = AppRestoreLock::acquire(&root).unwrap();
        assert!(apply_pending_restore_or_open_original(&root)
            .unwrap()
            .is_none());
        assert_eq!(Storage::new(root).unwrap().load().unwrap(), data(20.0));
    }

    #[test]
    fn pending_request_publication_preserves_another_request_created_during_write() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("live");
        let store = Storage::new(root.clone()).unwrap();
        store.save(data(10.0)).unwrap();
        let backup = dir.path().join("source.sqlite3");
        store.backup_sqlite_verified(&backup).unwrap();
        let digest = store.restore_preview(&backup).unwrap().verification;
        store.save(data(20.0)).unwrap();

        let mut winning_marker = Vec::new();
        let result = store.schedule_restore_with(&backup, &digest, |out, request| {
            assert!(!request_file(&root).exists());
            store.schedule_restore(&backup, &digest)?;
            let winner = load_request(&root)?.unwrap();
            assert_ne!(winner.stage, request.stage);
            winning_marker = fs::read(request_file(&root)).map_err(err)?;
            serde_json::to_writer(out, request).map_err(err)
        });
        assert!(result.is_err());
        assert!(!winning_marker.is_empty());
        assert_eq!(fs::read(request_file(&root)).unwrap(), winning_marker);
        assert!(store.restore_is_pending().unwrap());
        assert_eq!(store.load().unwrap(), data(20.0));
    }

    #[test]
    fn refuses_unknown_restore_schema_before_scheduling_a_swap() {
        let dir = tempdir().unwrap();
        let store = Storage::new(dir.path().join("live")).unwrap();
        store.save(data(10.0)).unwrap();
        let backup = dir.path().join("source.sqlite3");
        store.backup_sqlite_verified(&backup).unwrap();
        Connection::open(&backup)
            .unwrap()
            .execute_batch("CREATE TABLE unsupported_copy_metadata(value TEXT)")
            .unwrap();
        let digest = store.restore_preview(&backup).unwrap().verification;
        let error = store.schedule_restore(&backup, &digest).unwrap_err();
        assert!(error.contains("неподдерживаемые объекты"), "{error}");
        assert!(!store.restore_is_pending().unwrap());
        assert_eq!(store.load().unwrap(), data(10.0));
    }

    #[test]
    fn restore_checks_required_table_constraints() {
        const STANDARD: &str = "CREATE TABLE sample(
            id INTEGER PRIMARY KEY, label TEXT NOT NULL CHECK(length(label)>0),
            parent INTEGER REFERENCES parent_sample(id))";
        let sample = |ddl: &str| {
            let conn = Connection::open_in_memory().unwrap();
            conn.execute_batch("CREATE TABLE parent_sample (id INTEGER PRIMARY KEY);")
                .unwrap();
            conn.execute_batch(ddl).unwrap();
            conn
        };
        let expected = sample(STANDARD);
        assert!(matches_restore_table_constraints(
            &sample(STANDARD),
            &expected,
            "sample",
            Some(STANDARD),
            Some(STANDARD),
            false,
        )
        .unwrap());
        for constraint in [
            " NOT NULL",
            " CHECK(length(label)>0)",
            " REFERENCES parent_sample(id)",
        ] {
            let variant = STANDARD.replace(constraint, "");
            let actual = sample(&variant);
            for legacy in [false, true] {
                assert!(
                    !matches_restore_table_constraints(
                        &actual,
                        &expected,
                        "sample",
                        Some(&variant),
                        Some(STANDARD),
                        legacy,
                    )
                    .unwrap(),
                    "missing {constraint}, legacy={legacy}"
                );
            }
        }
        let unchecked = STANDARD.replace(" CHECK(length(label)>0)", "");
        assert!(!matches_restore_table_constraints(
            &expected,
            &sample(&unchecked),
            "sample",
            Some(STANDARD),
            Some(&unchecked),
            false,
        )
        .unwrap());
    }

    #[test]
    fn migrated_restore_tables_keep_supported_constraints() {
        let directory = tempdir().unwrap();
        let store = Storage::new(directory.path().join("live")).unwrap();
        let db = store.connect().unwrap();
        // Exercise the existing v1-to-current table rebuilds on an empty fixture.
        db.pragma_update(None, "user_version", 1).unwrap();
        drop(db);
        let db = store.connect().unwrap();
        assert_eq!(
            db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            STORAGE_SCHEMA_VERSION
        );
        drop(db);
        check_personal_restore_schema(&store.db_path()).unwrap();
    }

    #[test]
    fn schedules_and_restores_on_next_launch_with_rollback_files() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("live");
        let store = Storage::new(root.clone()).unwrap();
        store.save(data(10.0)).unwrap();
        let backup = dir.path().join("source.sqlite3");
        store.backup_sqlite_verified(&backup).unwrap();
        let digest = store.restore_preview(&backup).unwrap().verification;
        let scheduled = store.schedule_restore(&backup, &digest).unwrap();
        assert!(scheduled.restart_required);
        assert_eq!(scheduled.report_count, 1);
        store.save(data(20.0)).unwrap();
        assert_eq!(
            store.load().unwrap(),
            data(20.0),
            "scheduling never changes the live db"
        );
        drop(store);
        let _lock = AppRestoreLock::acquire(&root).unwrap();
        let info = apply_pending_restore(&root).unwrap().unwrap();
        assert!(info.restored);
        assert_eq!(
            Storage::new(root.clone()).unwrap().load().unwrap(),
            data(10.0)
        );
        assert!(load_request(&root).unwrap().is_none());
        // SQLite may leave a WAL/SHM sidecar next to the verified backup.
        // Count only the durable .sqlite3 backup, not its sidecars.
        assert_eq!(
            fs::read_dir(&root)
                .unwrap()
                .filter_map(Result::ok)
                .filter(
                    |p| p.file_name().to_string_lossy().contains("restore-safety-")
                        && p.path().extension().and_then(|x| x.to_str()) == Some("sqlite3")
                )
                .count(),
            1
        );
        let safety = fs::read_dir(&root)
            .unwrap()
            .filter_map(Result::ok)
            .find(|p| {
                p.file_name().to_string_lossy().contains("restore-safety-")
                    && p.path().extension().and_then(|x| x.to_str()) == Some("sqlite3")
            })
            .unwrap()
            .path();
        // Rehearse recovering the safety file by itself, without WAL/SHM.
        let independent = dir.path().join("safety-independent.sqlite3");
        fs::copy(&safety, &independent).unwrap();
        assert_eq!(
            recovery::check_snapshot(&independent).unwrap().report_count,
            1
        );
        assert_ne!(
            recovery::check_snapshot(&independent).unwrap().verification,
            recovery::check_snapshot(&root.join("reports.sqlite3"))
                .unwrap()
                .verification
        );
    }

    #[test]
    fn replacement_preserves_original_with_unlinked_derived_rows() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("live");
        let store = Storage::new(root.clone()).unwrap();
        store.save(data(10.0)).unwrap();
        let backup = dir.path().join("source.sqlite3");
        store.backup_sqlite_verified(&backup).unwrap();
        let digest = store.restore_preview(&backup).unwrap().verification;
        store.schedule_restore(&backup, &digest).unwrap();
        let request = load_request(&root).unwrap().unwrap();

        store.save(data(20.0)).unwrap();
        let conn = store.connect().unwrap();
        conn.execute(
            "INSERT INTO report_rows VALUES('missing-report',0,'СМУ16','Ремонт',2,NULL)",
            [],
        )
        .unwrap();
        drop(conn);
        drop(store);

        let _lock = AppRestoreLock::acquire(&root).unwrap();
        let outcome = apply_pending_restore(&root).unwrap().unwrap();
        assert!(outcome.restored);
        assert_eq!(
            Storage::new(root.clone()).unwrap().load().unwrap(),
            data(10.0)
        );
        let previous = rusqlite::Connection::open_with_flags(
            root.join(request.previous),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let indexed_rows: i64 = previous
            .query_row(
                "SELECT count(*) FROM report_rows WHERE report_id='missing-report'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(indexed_rows, 1);
    }

    #[test]
    fn second_instance_cannot_acquire_data_directory_while_lock_is_held() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("live");
        let lease = AppRestoreLock::acquire(&root).unwrap();
        assert!(AppRestoreLock::acquire(&root).is_err());
        drop(lease);
        assert!(AppRestoreLock::acquire(&root).is_ok());
    }

    #[test]
    fn corrupted_candidate_blocks_swap_and_keeps_live_database() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("live");
        let store = Storage::new(root.clone()).unwrap();
        store.save(data(10.0)).unwrap();
        let backup = dir.path().join("source.sqlite3");
        store.backup_sqlite_verified(&backup).unwrap();
        let digest = store.restore_preview(&backup).unwrap().verification;
        store.schedule_restore(&backup, &digest).unwrap();
        let req = load_request(&root).unwrap().unwrap();
        fs::write(root.join(req.stage), b"corrupted candidate").unwrap();
        drop(store);
        let _lock = AppRestoreLock::acquire(&root).unwrap();
        assert!(apply_pending_restore(&root).is_err());
        assert_eq!(Storage::new(root).unwrap().load().unwrap(), data(10.0));
    }

    #[test]
    fn interrupted_move_restores_original_before_app_starts() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("live");
        let store = Storage::new(root.clone()).unwrap();
        store.save(data(20.0)).unwrap();
        let backup = dir.path().join("source.sqlite3");
        store.backup_sqlite_verified(&backup).unwrap();
        let digest = store.restore_preview(&backup).unwrap().verification;
        store.schedule_restore(&backup, &digest).unwrap();
        let req = load_request(&root).unwrap().unwrap();
        // Activation simulates an interrupted startup before Storage opens.
        drop(store);
        fs::rename(root.join("reports.sqlite3"), root.join(&req.previous)).unwrap();
        let _lock = AppRestoreLock::acquire(&root).unwrap();
        let result = apply_pending_restore(&root).unwrap().unwrap();
        assert!(!result.restored);
        assert_eq!(Storage::new(root).unwrap().load().unwrap(), data(20.0));
    }

    #[test]
    fn failed_preflight_keeps_app_usable_and_allows_user_cancellation() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("live");
        let store = Storage::new(root.clone()).unwrap();
        store.save(data(42.0)).unwrap();
        let backup = dir.path().join("source.sqlite3");
        store.backup_sqlite_verified(&backup).unwrap();
        let digest = store.restore_preview(&backup).unwrap().verification;
        store.schedule_restore(&backup, &digest).unwrap();
        let req = load_request(&root).unwrap().unwrap();
        fs::write(root.join(req.stage), b"damaged").unwrap();
        drop(store);
        let _lock = AppRestoreLock::acquire(&root).unwrap();
        let warning = apply_pending_restore_or_open_original(&root)
            .unwrap()
            .unwrap();
        assert!(!warning.restored);
        assert!(warning.message.contains("не выполнено"));
        let reopened = Storage::new(root.clone()).unwrap();
        assert_eq!(reopened.load().unwrap(), data(42.0));
        assert!(reopened.restore_is_pending().unwrap());
        assert!(reopened.cancel_scheduled_restore().unwrap());
        assert!(!reopened.restore_is_pending().unwrap());
        assert!(load_request(&root).unwrap().is_none());
        assert_eq!(reopened.load().unwrap(), data(42.0));
    }

    #[test]
    fn crash_after_candidate_is_placed_restores_old_db_before_next_launch() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("live");
        let store = Storage::new(root.clone()).unwrap();
        store.save(data(64.0)).unwrap();
        let backup = dir.path().join("source.sqlite3");
        store.backup_sqlite_verified(&backup).unwrap();
        store.save(data(88.0)).unwrap();
        let digest = store.restore_preview(&backup).unwrap().verification;
        store.schedule_restore(&backup, &digest).unwrap();
        let req = load_request(&root).unwrap().unwrap();
        drop(store);
        fs::rename(root.join("reports.sqlite3"), root.join(&req.previous)).unwrap();
        fs::rename(root.join(&req.stage), root.join("reports.sqlite3")).unwrap();
        let _lock = AppRestoreLock::acquire(&root).unwrap();
        let result = apply_pending_restore(&root).unwrap().unwrap();
        assert!(!result.restored);
        assert_eq!(
            Storage::new(root.clone()).unwrap().load().unwrap(),
            data(88.0)
        );
        assert!(load_request(&root).unwrap().is_none());
        let interrupted = req
            .stage
            .replace(".analiz-restore-stage-", ".analiz-restore-interrupted-");
        assert!(
            root.join(interrupted).exists(),
            "interrupted candidate is not overwritten"
        );
    }

    #[test]
    fn invalid_request_path_never_touches_live_database() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("live");
        let store = Storage::new(root.clone()).unwrap();
        store.save(data(2.0)).unwrap();
        fs::write(request_file(&root),
            br#"{"version":1,"stage":"../../evil.sqlite3","previous":"safe.sqlite3","safety":"x.sqlite3","digest":"0000000000000000000000000000000000000000000000000000000000000000"}"#).unwrap();
        drop(store);
        let _lock = AppRestoreLock::acquire(&root).unwrap();
        assert!(apply_pending_restore(&root).is_err());
        assert_eq!(Storage::new(root).unwrap().load().unwrap(), data(2.0));
    }
}
