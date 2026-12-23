//! F-32 snapshot codec. Initial activation remains a test fixture.
#[cfg(test)]
use super::{
    directory, head, lock_publication, open_regular, path, separate, snapshot_header, Checkout,
};
use super::{err, remaining, wire, Storage};
use crate::storage::{analytics, labels, report_parts, valid_date};
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
#[cfg(test)]
use std::io::{self, Seek};
use std::io::{Read, Write};
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
use tempfile::NamedTempFile;

pub(super) const MAGIC: &[u8; 8] = b"ANALIZ04";
#[cfg(test)]
const RETRY: &str = "Поколение общей базы изменилось. Перечитайте его и повторите подтверждение.";
pub(super) const PART_TABLES: &[(&str, &str)] = &[
    ("report_data_sources", "id,slot,name,name_key"),
    ("composed_report_days", "day,report_id"),
    (
        "daily_report_parts",
        "day,source_id,file_sha256,content_sha256",
    ),
    (
        "daily_report_part_organizations",
        "day,source_id,organization",
    ),
    (
        "daily_report_part_rows",
        "day,source_id,row_no,organization,work,count,amount",
    ),
    ("daily_report_part_quality", "day,source_id,issues"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(test)]
enum Format {
    Legacy,
    Parts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(test)]
struct Generation {
    number: u64,
    digest: [u8; 32],
    format: Format,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PartsHeader {
    pub(super) digest: [u8; 32],
    base: u64,
    base_digest: [u8; 32],
}

impl PartsHeader {
    pub(super) fn new(base: u64, base_digest: [u8; 32], digest: [u8; 32]) -> Self {
        Self {
            digest,
            base,
            base_digest,
        }
    }
    pub(super) fn number(self) -> Result<u64, String> {
        self.base
            .checked_add(1)
            .filter(|_| self.base != 0)
            .ok_or_else(|| "Некорректное базовое поколение снимка F-32.".into())
    }

    pub(super) fn base_digest(self) -> [u8; 32] {
        self.base_digest
    }

    #[cfg(test)]
    fn generation(self) -> Result<Generation, String> {
        Ok(Generation {
            number: self.number()?,
            digest: self.digest,
            format: Format::Parts,
        })
    }

    pub(super) fn read(input: &mut File) -> Result<Self, String> {
        let mut magic = [0; 8];
        input.read_exact(&mut magic).map_err(err)?;
        if &magic != MAGIC {
            return Err("Ожидался снимок F-32.".into());
        }
        Self::read_after_magic(input)
    }

    pub(super) fn read_after_magic(input: &mut File) -> Result<Self, String> {
        let (mut digest, mut base, mut base_digest) = ([0; 32], [0; 8], [0; 32]);
        input.read_exact(&mut digest).map_err(err)?;
        input.read_exact(&mut base).map_err(err)?;
        input.read_exact(&mut base_digest).map_err(err)?;
        let header = Self {
            digest,
            base: u64::from_le_bytes(base),
            base_digest,
        };
        header.number()?;
        Ok(header)
    }

    pub(super) fn write(self, output: &mut File) -> Result<(), String> {
        output.write_all(MAGIC).map_err(err)?;
        output.write_all(&self.digest).map_err(err)?;
        output.write_all(&self.base.to_le_bytes()).map_err(err)?;
        output.write_all(&self.base_digest).map_err(err)
    }

    pub(super) fn copy_payload(
        self,
        input: &mut File,
        output: &mut impl Write,
    ) -> Result<[u8; 32], String> {
        let mut hash = Sha256::new();
        hash.update(MAGIC);
        hash.update(self.base.to_le_bytes());
        hash.update(self.base_digest);
        let length = remaining(input)?;
        let mut reader = input.take(length);
        let mut buffer = [0; 64 * 1024];
        while reader.limit() != 0 {
            let count = reader.read(&mut buffer).map_err(err)?;
            if count == 0 {
                return Err("Неполный снимок F-32.".into());
            }
            hash.update(&buffer[..count]);
            output.write_all(&buffer[..count]).map_err(err)?;
        }
        if remaining(reader.into_inner())? != 0 {
            return Err("Размер снимка F-32 изменился.".into());
        }
        Ok(hash.finalize().into())
    }

    pub(super) fn verify_payload(
        self,
        input: &mut File,
        output: &mut impl Write,
    ) -> Result<(), String> {
        if self.copy_payload(input, output)? != self.digest {
            return Err("Контрольная сумма снимка F-32 не совпала.".into());
        }
        Ok(())
    }
}

#[cfg(test)]
fn read_head(folder: &Path) -> Result<Option<Generation>, String> {
    let number = head(folder)?;
    if number == 0 {
        return Ok(None);
    }
    let mut input = open_regular(&path(folder, number))?;
    let header = super::SharedHeader::read(&mut input, number)?;
    let format = match header {
        super::SharedHeader::Legacy { .. } => Format::Legacy,
        super::SharedHeader::Parts(_) => Format::Parts,
    };
    Ok(Some(Generation {
        number,
        digest: header.digest(),
        format,
    }))
}

#[cfg(test)]
fn check_reviewed(folder: &Path, reviewed: Generation) -> Result<(), String> {
    if read_head(folder)? != Some(reviewed) {
        return Err(RETRY.into());
    }
    Ok(())
}

pub(super) fn validate_parts(conn: &Connection) -> Result<(), String> {
    let broken: bool = conn.query_row(
        "SELECT (SELECT count(*) FROM report_data_sources)<>2
         OR EXISTS(SELECT 1 FROM pragma_foreign_key_check)
         OR EXISTS(SELECT 1 FROM composed_report_days c JOIN reports r ON r.id=c.report_id
             WHERE r.report_type<>'day' OR r.period_start<>c.day OR r.period_end<>c.day
                OR EXISTS(SELECT 1 FROM reports other
                    WHERE other.report_type='day' AND other.period_start=c.day AND other.id<>c.report_id)
                OR NOT EXISTS(SELECT 1 FROM daily_report_parts p WHERE p.day=c.day))
         OR EXISTS(SELECT 1 FROM daily_report_parts p
             WHERE typeof(p.file_sha256)<>'blob' OR typeof(p.content_sha256)<>'blob'
                 OR NOT EXISTS(SELECT 1 FROM daily_report_part_organizations o
                     WHERE o.day=p.day AND o.source_id=p.source_id))
         OR EXISTS(SELECT 1 FROM daily_report_part_rows
             WHERE (count IS NOT NULL AND (typeof(count)<>'real' OR abs(count)>?1))
                OR (count IS NULL AND amount IS NULL)
                OR (amount IS NOT NULL AND (typeof(amount)<>'real' OR abs(amount)>?1)))
         OR EXISTS(SELECT 1 FROM daily_report_part_quality
             WHERE octet_length(issues)>?2 OR NOT json_valid(issues) OR json_type(issues)<>'array')
         OR EXISTS(SELECT 1 FROM daily_report_part_quality q, json_each(q.issues) j
             WHERE j.type<>'object')",
        rusqlite::params![f64::MAX, report_parts::MAX_PART_QUALITY_BYTES], |row| row.get(0),
    ).map_err(err)?;
    if broken {
        return Err("Не сходятся источники, части и дневные отчёты в снимке F-32.".into());
    }
    let mut sources = conn
        .prepare("SELECT id,name,name_key FROM report_data_sources")
        .map_err(err)?;
    let mut sources = sources.query([]).map_err(err)?;
    while let Some(row) = sources.next().map_err(err)? {
        let id: String = row.get(0).map_err(err)?;
        let name: String = row.get(1).map_err(err)?;
        let key: String = row.get(2).map_err(err)?;
        if id.len() != 32
            || !id.bytes().all(|ch| ch.is_ascii_hexdigit())
            || key.is_empty()
            || name.chars().any(char::is_control)
            || labels::unified_normalized(&name) != key
        {
            return Err("Некорректный источник в снимке F-32.".into());
        }
        labels::label(&name)?;
    }
    let mut documents = conn
        .prepare(
            "SELECT c.day,c.report_id,CAST(r.json AS TEXT)
         FROM composed_report_days c JOIN reports r ON r.id=c.report_id ORDER BY c.day",
        )
        .map_err(err)?;
    let mut documents = documents.query([]).map_err(err)?;
    while let Some(row) = documents.next().map_err(err)? {
        let day: String = row.get(0).map_err(err)?;
        let id: String = row.get(1).map_err(err)?;
        let json: String = row.get(2).map_err(err)?;
        if !valid_date(&day)
            || day.starts_with("0000-")
            || report_parts::daily_report_json(conn, &day, &id)? != json
        {
            return Err("Итоговый отчёт не соответствует частям снимка F-32.".into());
        }
    }
    Ok(())
}

impl Storage {
    /// Prepare an independent copy of SQLite v4 or the unreleased v5 format.
    /// This does not register a profile, modify the source, or publish a snapshot.
    pub fn prepare_report_parts_v6_copy(source: &Path, destination: &Path) -> Result<i64, String> {
        if !source.is_absolute()
            || !destination.is_absolute()
            || !fs::symlink_metadata(source).map_err(err)?.is_file()
        {
            return Err(
                "Выберите обычный файл SQLite и отдельный абсолютный путь для копии.".into(),
            );
        }
        if fs::symlink_metadata(destination).is_ok() {
            return Err("Файл назначения уже существует.".into());
        }
        let parent = destination
            .parent()
            .ok_or("Нет каталога для проверенной копии.")?;
        let original =
            Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?;
        original.execute_batch("BEGIN").map_err(err)?;
        let version = original
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .map_err(err)?;
        if !matches!(version, 4 | 5) {
            return Err("Для переноса нужна SQLite v4 или экспериментальная v5.".into());
        }
        let revision = crate::storage::read_model::revision(&original)?;
        let staging = NamedTempFile::new_in(parent).map_err(err)?;
        let mut copy = Connection::open(staging.path()).map_err(err)?;
        {
            let backup = rusqlite::backup::Backup::new(&original, &mut copy).map_err(err)?;
            backup
                .run_to_completion(64, std::time::Duration::from_millis(10), None)
                .map_err(err)?;
        }
        drop(original);
        // Publish one self-contained SQLite file, even if the source uses WAL.
        let mode: String = copy
            .query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))
            .map_err(err)?;
        if !mode.eq_ignore_ascii_case("delete") {
            return Err("Не удалось собрать отдельный файл SQLite без журнала WAL.".into());
        }
        copy.pragma_update(None, "foreign_keys", true)
            .map_err(err)?;
        if version == 4 {
            report_parts::migrate_v4(&mut copy)?;
        }
        let tx = copy.transaction().map_err(err)?;
        if version == 5 {
            report_parts::migrate_v5_copy(&tx)?;
        }
        validate_parts(&tx)?;
        if crate::storage::read_model::revision(&tx)? != revision
            || tx
                .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                .map_err(err)?
                != "ok"
        {
            return Err("Проверка независимой копии SQLite v6 не пройдена.".into());
        }
        tx.commit().map_err(err)?;
        copy.close().map_err(|(_, error)| err(error))?;
        staging.as_file().sync_all().map_err(err)?;
        fs::hard_link(staging.path(), destination).map_err(err)?;
        Ok(revision)
    }
}

pub(super) fn export_parts(conn: Connection, wire_file: &Path) -> Result<(), String> {
    // The verified checkout opens without SQLITE_OPEN_CREATE. SQLite's
    // attached database inherits that restriction.
    drop(
        File::options()
            .write(true)
            .create_new(true)
            .open(wire_file)
            .map_err(err)?,
    );
    wire::export_tables(conn, wire_file, PART_TABLES, validate_parts)
}

// Restores into a fresh private directory. Only the composed indexes are built
// here. Ordinary reports follow the existing startup indexing path.
pub(super) fn import_parts(storage: &mut Storage, wire_copy: &Path) -> Result<(), String> {
    import_parts_with_progress(storage, wire_copy, None)
}

pub(super) fn import_parts_with_progress(
    storage: &mut Storage, wire_copy: &Path, progress: Option<&dyn Fn(usize, usize)>,
) -> Result<(), String> {
    let mut conn = storage.connect()?;
    report_parts::migrate_v4(&mut conn)?;
    // The target is newly initialized. Preserve the sender's IDs and labels.
    conn.execute("DELETE FROM report_data_sources", [])
        .map_err(err)?;
    wire::import_tables(conn, wire_copy, PART_TABLES, |tx| {
        validate_parts(tx)?;
        let total: usize = if let Some(notify) = progress {
            let total = tx.query_row("SELECT count(*) FROM composed_report_days", [], |r| r.get(0))
                .map_err(err)?;
            notify(0, total);
            total
        } else { 0 };
        let mut done = 0;
        let mut reports = tx
            .prepare("SELECT report_id FROM composed_report_days")
            .map_err(err)?;
        let mut reports = reports.query([]).map_err(err)?;
        while let Some(row) = reports.next().map_err(err)? {
            let id: String = row.get(0).map_err(err)?;
            if !analytics::index_analysis_report_in(tx, &id, || Ok(()))? {
                return Err("Не удалось восстановить индекс отчёта F-32.".into());
            }
            // Restored days must be ready for the same management operations
            // as a day received incrementally, including confirmed deletion.
            crate::storage::management::index_management_report_in(
                tx, &id, &crate::storage::ManagementJob::new(),
            )?;
            if let Some(notify) = progress {
                done += 1;
                notify(done, total);
            }
        }
        Ok(())
    })?;
    storage.mark_parts_checkout()
}

#[cfg(test)]
fn restore_parts(input: &Path, expected: Generation, scratch: &Path) -> Result<Connection, String> {
    let mut input = open_regular(input)?;
    let header = PartsHeader::read(&mut input)?;
    if header.generation()? != expected {
        return Err(RETRY.into());
    }
    let mut wire_copy = NamedTempFile::new_in(scratch).map_err(err)?;
    header.verify_payload(&mut input, wire_copy.as_file_mut())?;
    wire_copy.as_file().sync_all().map_err(err)?;
    let wire_copy = wire_copy.into_temp_path();
    let target = scratch.join("data");
    fs::create_dir(&target).map_err(err)?;
    let mut storage = Storage::new(target)?;
    import_parts(&mut storage, &wire_copy)?;
    Connection::open(storage.db_path()).map_err(err)
}

#[cfg(test)]
fn pending_path(folder: &Path, journal: &Path) -> PathBuf {
    let hash = Sha256::digest(folder.to_string_lossy().as_bytes());
    journal.join(format!("f32-{hash:x}.pending"))
}

#[cfg(test)]
struct PendingParts {
    folder: PathBuf,
    file: PathBuf,
}

#[cfg(test)]
impl PendingParts {
    fn prepare_activation(
        folder: &Path,
        journal: &Path,
        reviewed: Generation,
        backup: &Path,
    ) -> Result<Self, String> {
        let (folder, journal) = (directory(folder)?, directory(journal)?);
        separate(&folder, &journal)?;
        check_reviewed(&folder, reviewed)?;
        if reviewed.format != Format::Legacy {
            return Err("F-32 уже активирован.".into());
        }
        let scratch = tempfile::tempdir_in(&journal).map_err(err)?;
        let checkout = Checkout::open(&folder, scratch.path())?;
        if checkout.snapshot.generation() != reviewed.number
            || checkout.snapshot.verified_digest() != Some(super::hex_digest(reviewed.digest))
        {
            return Err(RETRY.into());
        }
        checkout.storage.backup_sqlite_verified(backup)?;
        let mut conn = checkout.storage.connect()?;
        report_parts::migrate_v4(&mut conn)?;
        Self::prepare(folder, &journal, reviewed, conn)
    }

    fn prepare_update(
        folder: &Path,
        journal: &Path,
        reviewed: Generation,
        mutate: impl FnOnce(&mut Connection) -> Result<(), String>,
    ) -> Result<Self, String> {
        let (folder, journal) = (directory(folder)?, directory(journal)?);
        separate(&folder, &journal)?;
        check_reviewed(&folder, reviewed)?;
        if reviewed.format != Format::Parts {
            return Err("Для записи частей активируйте формат F-32.".into());
        }
        let scratch = tempfile::tempdir_in(&journal).map_err(err)?;
        let mut conn = restore_parts(&path(&folder, reviewed.number), reviewed, scratch.path())?;
        mutate(&mut conn)?;
        Self::prepare(folder, &journal, reviewed, conn)
    }

    fn prepare(
        folder: PathBuf,
        journal: &Path,
        reviewed: Generation,
        conn: Connection,
    ) -> Result<Self, String> {
        let scratch = tempfile::tempdir_in(journal).map_err(err)?;
        let wire_file = scratch.path().join("wire.sqlite3");
        export_parts(conn, &wire_file)?;
        let mut payload = open_regular(&wire_file)?;
        let mut header = PartsHeader {
            digest: [0; 32],
            base: reviewed.number,
            base_digest: reviewed.digest,
        };
        header.number()?;
        let mut staging = NamedTempFile::new_in(journal).map_err(err)?;
        header.write(staging.as_file_mut())?;
        header.digest = header.copy_payload(&mut payload, staging.as_file_mut())?;
        staging.as_file_mut().rewind().map_err(err)?;
        header.write(staging.as_file_mut())?;
        staging.as_file().sync_all().map_err(err)?;
        let file = pending_path(&folder, journal);
        staging
            .into_temp_path()
            .persist_noclobber(&file)
            .map_err(err)?;
        #[cfg(unix)]
        File::open(journal)
            .and_then(|dir| dir.sync_all())
            .map_err(err)?;
        Ok(Self { folder, file })
    }

    fn resume(folder: &Path, journal: &Path) -> Result<Self, String> {
        let (folder, journal) = (directory(folder)?, directory(journal)?);
        separate(&folder, &journal)?;
        let file = pending_path(&folder, &journal);
        let mut input = open_regular(&file)?;
        PartsHeader::read(&mut input)?.verify_payload(&mut input, &mut io::sink())?;
        Ok(Self { folder, file })
    }

    fn publish(&self) -> Result<Generation, String> {
        let _lock = lock_publication(&self.folder)?;
        let mut input = open_regular(&self.file)?;
        let header = PartsHeader::read(&mut input)?;
        let generation = header.generation()?;
        let target = path(&self.folder, generation.number);
        match fs::symlink_metadata(&target) {
            Ok(_) => {
                let mut file = open_regular(&target)?;
                let existing = PartsHeader::read(&mut file).map_err(|_| RETRY.to_owned())?;
                if existing.generation()? != generation {
                    return Err(RETRY.into());
                }
                existing.verify_payload(&mut file, &mut io::sink())?;
                return Ok(generation);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(err(error)),
        }
        if !read_head(&self.folder)?
            .is_some_and(|head| head.number == header.base && head.digest == header.base_digest)
        {
            return Err(RETRY.into());
        }
        let mut staged = NamedTempFile::new_in(&self.folder).map_err(err)?;
        header.write(staged.as_file_mut())?;
        header.verify_payload(&mut input, staged.as_file_mut())?;
        staged.as_file().sync_all().map_err(err)?;
        let Some(base) = read_head(&self.folder)? else {
            return Err(RETRY.into());
        };
        if base.number != header.base || base.digest != header.base_digest {
            return Err(RETRY.into());
        }
        if base.format == Format::Legacy {
            super::publish_format_floor(&self.folder, header)?;
        }
        staged
            .into_temp_path()
            .persist_noclobber(&target)
            .map_err(err)?;
        #[cfg(unix)]
        File::open(&self.folder)
            .and_then(|dir| dir.sync_all())
            .map_err(err)?;
        Ok(generation)
    }
}

#[cfg(test)]
#[path = "tests/report_parts_snapshot_tests.rs"]
pub(super) mod tests;
