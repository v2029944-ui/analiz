//! Prepare an independent v6 database from a reviewed personal reserve.
use super::*;
use rusqlite::{
    backup::{Backup, StepResult},
    OpenFlags,
};
use std::{io::Read, time::Duration};

pub(super) fn require_no_journal(path: &Path) -> Result<(), String> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        match fs::symlink_metadata(sidecar) {
            Ok(_) => {
                return Err(
                    "Копия занята или рядом остался журнал SQLite. Выберите завершённую копию."
                        .into(),
                )
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(err(error)),
        }
    }
    Ok(())
}

pub(super) fn open_parts_snapshot(path: &Path) -> Result<Connection, String> {
    inspect_parts_snapshot(path, |_| Ok(())).map(|(conn, ())| conn)
}

fn inspect_parts_snapshot<T>(
    path: &Path,
    inspect: impl FnOnce(&Connection) -> Result<T, String>,
) -> Result<(Connection, T), String> {
    // Reject legacy files before SQLite can create WAL sidecars. Recheck the
    // actual version and both sources in the same read transaction.
    let legacy = "Анализ работ 2.0 открывает только базы и копии A/B (v6). Для прежнего формата используйте версию 1.x.";
    let mut header = [0; 64];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(err)?;
    if &header[..16] != b"SQLite format 3\0"
        || header[60..64] != (report_parts::PARTS_SCHEMA_VERSION as i32).to_be_bytes()
    {
        return Err(legacy.into());
    }
    let mut conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(err)?;
    let tx = conn.transaction().map_err(err)?;
    let version: i64 = tx
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(err)?;
    if version != report_parts::PARTS_SCHEMA_VERSION {
        return Err(legacy.into());
    }
    report_parts::check_personal_excel_schema(&tx)?;
    // Integrity and the verification digest must see the same schema and rows.
    let result = inspect(&tx)?;
    tx.commit().map_err(err)?;
    Ok((conn, result))
}

pub(super) fn open_sealed_snapshot(path: &Path) -> Result<Connection, String> {
    require_no_journal(path)?;
    // Reject a WAL-mode file before SQLite can open or create its sidecars.
    // The recovery rehearsal can seal an Online Backup output in DELETE mode.
    let mut header = [0; 20];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(err)?;
    if &header[..16] != b"SQLite format 3\0" {
        return Err("Исходный файл не является копией SQLite.".into());
    }
    if header[18..20] != [1, 1] {
        return Err("Нужна завершённая копия SQLite без WAL. Проверьте и восстановите резерв в отдельный файл.".into());
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(err)?;
    conn.busy_timeout(Duration::ZERO).map_err(err)?;
    conn.execute_batch("BEGIN").map_err(err)?;
    Ok(conn)
}

impl Storage {
    pub fn parts_backup_preview(&self, source: &Path) -> Result<RestorePreview, String> {
        let source = recovery::validate_backup(&self.db_path(), source)?;
        inspect_parts_snapshot(&source, |conn| {
            recovery::check_snapshot_connection(conn, true)
        })
        .map(|(_, preview)| preview)
    }

    /// Copy the reviewed, sealed reserve into private staging. Publish the new
    /// v6 file only after migration and verification. This creates no restore
    /// request and never opens the live personal database.
    pub fn prepare_personal_parts_candidate(
        &self,
        source: &Path,
        expected: &str,
        destination: &Path,
    ) -> Result<RestorePreview, String> {
        if self.parts_checkout {
            return Err("Подготовка личной копии не применяется к общей базе.".into());
        }
        if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Повторите проверку выбранного личного резерва.".into());
        }
        if !destination.is_absolute()
            || !destination
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("sqlite3"))
        {
            return Err("Укажите новый файл с расширением .sqlite3.".into());
        }
        let source = recovery::validate_backup(&self.db_path(), source)?;
        let parent = fs::canonicalize(destination.parent().ok_or("Не найдена папка назначения.")?)
            .map_err(err)?;
        let output = parent.join(destination.file_name().ok_or("Недопустимое имя файла.")?);
        let live = fs::canonicalize(&self.root)
            .map_err(err)?
            .join("reports.sqlite3");
        if output == live || fs::symlink_metadata(&output).is_ok() {
            return Err(
                "Выберите новый файл. Рабочая база и существующие копии сохраняются.".into(),
            );
        }
        require_no_journal(&output)?;

        let source_conn = open_sealed_snapshot(&source)?;
        let version: i64 = source_conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(err)?;
        if !matches!(version, 4 | 5) {
            return Err(
                "Для подготовки личной базы F-32 нужна проверенная копия v4 или v5.".into(),
            );
        }
        let reviewed = recovery::check_snapshot_connection(&source_conn, true)?;
        if reviewed.verification != expected {
            return Err("Резервная копия изменилась после проверки. Проверьте её заново.".into());
        }
        let source_revision = read_model::revision(&source_conn)?;
        let required = reviewed
            .bytes
            .saturating_mul(2)
            .saturating_add(16 * 1024 * 1024);
        if fs2::available_space(&parent).map_err(err)? < required {
            return Err("Недостаточно свободного места для подготовки кандидата F-32.".into());
        }
        let staging = tempfile::Builder::new()
            .prefix(".analiz-personal-parts-")
            .tempdir_in(&parent)
            .map_err(err)?;
        let source_copy = staging.path().join("reviewed.sqlite3");
        {
            let mut target = Connection::open(&source_copy).map_err(err)?;
            // Pin the same SQLite snapshot for the digest and the Online Backup.
            let copy = Backup::new(&source_conn, &mut target).map_err(err)?;
            loop {
                match copy.step(64).map_err(err)? {
                    StepResult::Done => break,
                    StepResult::More => {}
                    _ => return Err("Копирование SQLite остановлено: база занята.".into()),
                }
            }
        }
        let copied = recovery::check_snapshot(&source_copy)?;
        if copied.verification != reviewed.verification {
            return Err("Подготовленная копия расходится с проверенным резервом.".into());
        }
        drop(source_conn);
        // Convert the private copy of the pinned snapshot. The v6 helper
        // verifies integrity, source parts, and the resulting revision.
        let candidate = staging.path().join("candidate.sqlite3");
        let revision = Self::prepare_report_parts_v6_copy(&source_copy, &candidate)?;
        if revision != source_revision {
            return Err("Кандидат v6 расходится с ревизией проверенного резерва.".into());
        }
        let verified = recovery::check_snapshot(&candidate)?;
        require_no_journal(&candidate)?;
        fs::OpenOptions::new()
            .write(true)
            .open(&candidate)
            .map_err(err)?
            .sync_all()
            .map_err(err)?;
        require_no_journal(&output)?;
        fs::hard_link(&candidate, &output).map_err(err)?;
        Ok(verified)
    }
}

#[cfg(test)]
#[path = "tests/personal_parts_tests.rs"]
mod tests;
