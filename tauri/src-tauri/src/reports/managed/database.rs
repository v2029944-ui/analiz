use super::{digest, encoded, err, registry::{id, valid_id}, Edit, Registry, Result};
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{fs, io::Read, path::Path, time::Duration};

pub(super) const APPLICATION_ID: i32 = 0x41524E31; // ARN1
pub(super) const FORMAT: i32 = 1;

// Reserve files are read-only inputs. Never accept one as a live catalog
// or a replica, even if a caller supplies it as the cache path by mistake.
#[derive(Clone, Copy)]
#[repr(i32)]
pub(super) enum FileKind {
    Live = APPLICATION_ID,
    Reserve = 0x41524231, // ARB1
}
pub(super) const INCOMPATIBLE: &str =
    "Формат базы не поддерживается или повреждён. Создайте отдельную новую базу.";
pub(super) const STALE: &str =
    "База изменилась. Обновите данные и повторите проверку перед записью.";
pub(super) const MAX_REGISTRY: usize = 8 * 1024 * 1024;
pub(super) const MAX_BODY: usize = 32 * 1024 * 1024;

const SCHEMA: &str = "
    CREATE TABLE state (
        slot INTEGER PRIMARY KEY CHECK(slot=1),
        database_id TEXT NOT NULL, epoch TEXT NOT NULL,
        revision INTEGER NOT NULL CHECK(revision BETWEEN 0 AND 9007199254740991),
        head TEXT NOT NULL, registry BLOB NOT NULL, checksum TEXT NOT NULL
    ) STRICT;
    CREATE TABLE contributions (
        id TEXT PRIMARY KEY, view_id TEXT NOT NULL, source_id TEXT NOT NULL,
        first_day TEXT NOT NULL, last_day TEXT NOT NULL,
        definition INTEGER NOT NULL CHECK(definition>0),
        file_hash TEXT NOT NULL, fact_hash TEXT NOT NULL,
        checksum TEXT NOT NULL, parts_hash TEXT NOT NULL, body BLOB NOT NULL,
        UNIQUE(view_id,source_id,first_day,last_day)
    ) STRICT;
    CREATE INDEX coverage ON contributions(view_id,first_day,last_day,source_id);
    CREATE INDEX by_file ON contributions(file_hash);
    CREATE INDEX by_facts ON contributions(fact_hash);
    CREATE TABLE active_marks (
        mark TEXT NOT NULL CHECK(length(mark)=64),
        document TEXT NOT NULL REFERENCES contributions(id),
        occurrences INTEGER NOT NULL CHECK(occurrences BETWEEN 1 AND 10000),
        PRIMARY KEY(mark, document)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX marks_by_document ON active_marks(document);
    CREATE TABLE replica (
        slot INTEGER PRIMARY KEY CHECK(slot=1),
        generation TEXT NOT NULL, seal TEXT NOT NULL
    ) STRICT;
    CREATE TABLE pending (
        slot INTEGER PRIMARY KEY CHECK(slot=1),
        base TEXT NOT NULL, nonce TEXT NOT NULL, request TEXT NOT NULL, checksum TEXT NOT NULL
    ) STRICT;";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub database: String,
    pub epoch: String,
    pub revision: i64,
    pub head: String,
}

impl Stamp {
    pub(super) fn validate(&self) -> Result<()> {
        if !valid_id(&self.database) || !valid_id(&self.epoch) || !valid_id(&self.head)
            || !(0..=9_007_199_254_740_991).contains(&self.revision) {
            return Err(INCOMPATIBLE.into());
        }
        Ok(())
    }

    pub(super) fn check(&self, expected: &Self) -> Result<()> {
        if self != expected { return Err(STALE.into()); }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Snapshot {
    pub stamp: Stamp,
    pub registry: Registry,
}

impl Snapshot {
    pub(super) fn next(&self, db: &Connection, registry: Registry) -> Result<Self> {
        let stamp = Stamp { revision:self.stamp.revision + 1, head:id(db)?, ..self.stamp.clone() };
        let next = Self { stamp, registry };
        next.save(db)?;
        Ok(next)
    }

    fn checksum(&self, bytes: &[u8]) -> Result<String> {
        let mut meta = encoded(&self.stamp, 512)?;
        meta.extend_from_slice(bytes);
        Ok(digest(&meta))
    }

    pub(super) fn save(&self, db: &Connection) -> Result<()> {
        self.stamp.validate()?;
        self.registry.validate()?;
        let blob = encoded(&self.registry, MAX_REGISTRY)?;
        let checksum = self.checksum(&blob)?;
        db.execute(
            "INSERT INTO state VALUES (1,?1,?2,?3,?4,?5,?6) ON CONFLICT(slot) DO UPDATE SET
             database_id=excluded.database_id,epoch=excluded.epoch,revision=excluded.revision,
             head=excluded.head,registry=excluded.registry,checksum=excluded.checksum",
            params![self.stamp.database,self.stamp.epoch,self.stamp.revision,self.stamp.head,blob,checksum],
        ).map_err(err)?;
        Ok(())
    }
}

pub(super) fn snapshot(db: &Connection) -> Result<Snapshot> {
    let (stamp, blob, expected) = db.query_row(
        "SELECT database_id,epoch,revision,head,registry,checksum FROM state
         WHERE slot=1 AND length(registry)<=?1 AND length(checksum)=64
         AND length(database_id)=32 AND length(epoch)=32 AND length(head)=32",
        [MAX_REGISTRY], |r| Ok((
            Stamp { database:r.get(0)?,epoch:r.get(1)?,revision:r.get(2)?,head:r.get(3)? },
            r.get::<_, Vec<u8>>(4)?,r.get::<_,String>(5)?,
        )),
    ).map_err(|_| INCOMPATIBLE)?;
    stamp.validate()?;
    let registry:Registry = serde_json::from_slice(&blob).map_err(|_| INCOMPATIBLE)?;
    let result = Snapshot { stamp, registry };
    if result.checksum(&blob)? != expected { return Err(INCOMPATIBLE.into()); }
    result.registry.validate()?;
    Ok(result)
}

fn columns(db: &Connection) -> Result<Vec<(String,String,String)>> {
    let mut stmt = db.prepare("SELECT type,name,coalesce(sql,'') FROM sqlite_schema ORDER BY type,name")
        .map_err(err)?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(err)
}

fn expected_schema() -> Result<Vec<(String,String,String)>> {
    let template = Connection::open_in_memory().map_err(err)?;
    template.execute_batch(SCHEMA).map_err(err)?;
    columns(&template)
}

pub(super) fn verify_schema(db: &Connection) -> Result<()> {
    verify_kind(db, FileKind::Live)
}

pub(super) fn verify_kind(db: &Connection, kind: FileKind) -> Result<()> {
    let version = |sql| db.query_row(sql, [], |r| r.get::<_, i32>(0)).map_err(|_| INCOMPATIBLE);
    if version("PRAGMA application_id")? != kind as i32 || version("PRAGMA user_version")? != FORMAT
        || columns(db).map_err(|_| INCOMPATIBLE)? != expected_schema()? {
        return Err(INCOMPATIBLE.into());
    }
    Ok(())
}

pub(super) fn configure(db: &Connection) -> Result<()> {
    db.busy_timeout(Duration::from_secs(3)).map_err(err)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON;
        PRAGMA synchronous=FULL; PRAGMA temp_store=FILE; PRAGMA cache_size=-2048;").map_err(err)
}


// Storage lives under a private local root. The network protocol never opens a remote SQLite file.
pub(super) fn local_parent(path: &Path) -> Result<&Path> {
    let parent = path.parent().filter(|p| p.is_absolute()).ok_or(INCOMPATIBLE)?;
    if path.file_name().is_none() { return Err(INCOMPATIBLE.into()); }
    #[cfg(windows)]
    if !matches!(parent.components().next(), Some(std::path::Component::Prefix(prefix))
        if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))) {
        return Err("Выберите локальное хранилище.".into());
    }
    for dir in parent.ancestors() {
        let meta = fs::symlink_metadata(dir).map_err(err)?;
        if !meta.is_dir() || meta.is_symlink() { return Err(INCOMPATIBLE.into()); }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 { return Err(INCOMPATIBLE.into()); }
        }
    }
    Ok(parent)
}

pub(super) fn regular_file(path: &Path) -> Result<fs::File> {
    if !fs::symlink_metadata(path).map_err(err)?.is_file() { return Err(INCOMPATIBLE.into()); }
    let mut options=fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(3).custom_flags(0x00200000);
    }
    let file=options.open(path).map_err(err)?;
    #[cfg(windows)]
    if !crate::storage::has_single_local_link(&file).map_err(err)? {
        return Err(INCOMPATIBLE.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file.metadata().map_err(err)?.nlink()!=1 { return Err(INCOMPATIBLE.into()); }
    }
    Ok(file)
}

pub(super) fn header(path: &Path, kind: FileKind) -> Result<fs::File> {
    local_parent(path)?;
    let mut handle = regular_file(path)?;
    let mut header = [0u8;72];
    handle.read_exact(&mut header).map_err(|_| INCOMPATIBLE)?;
    if &header[..16]!=b"SQLite format 3\0" || header[18..20]!=[1,1]
        || header[60..64]!=FORMAT.to_be_bytes() || header[68..72]!=(kind as i32).to_be_bytes() {
        return Err(INCOMPATIBLE.into());
    }
    Ok(handle)
}

pub(super) fn open_checked(path: &Path, kind: FileKind) -> Result<Connection> {
    let _handle = header(path, kind)?;
    let mode = match kind {
        FileKind::Live => OpenFlags::SQLITE_OPEN_READ_WRITE,
        FileKind::Reserve => OpenFlags::SQLITE_OPEN_READ_ONLY,
    };
    let db = Connection::open_with_flags(path, mode | OpenFlags::SQLITE_OPEN_NOFOLLOW).map_err(err)?;
    configure(&db)?;
    verify_kind(&db, kind)?;
    snapshot(&db)?;
    Ok(db)
}

pub(super) fn build_file(path: &Path, create: impl FnOnce(&mut Connection) -> Result<()>) -> Result<()> {
    build_kind(path, FileKind::Live, create)
}

pub(super) fn build_kind(path: &Path, kind: FileKind,
    create: impl FnOnce(&mut Connection) -> Result<()>) -> Result<()> {
    let parent = local_parent(path)?;
    if fs::symlink_metadata(path).is_ok() {
        return Err("Файл уже существует. Выберите другое имя для новой базы.".into());
    }
    let tmp = tempfile::NamedTempFile::new_in(parent).map_err(err)?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let mut db = Connection::open_with_flags(tmp.path(), flags).map_err(err)?;
    configure(&db)?;
    create(&mut db)?;
    verify_kind(&db, kind)?;
    snapshot(&db)?;
    db.close().map_err(|(_,e)|err(e))?;
    tmp.as_file().sync_all().map_err(err)?;
    tmp.persist_noclobber(path).map_err(|e|err(e.error))?;
    Ok(())
}

pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.pragma_update(None,"application_id",APPLICATION_ID).map_err(err)?;
    db.pragma_update(None,"user_version",FORMAT).map_err(err)?;
    db.execute_batch(SCHEMA).map_err(err)
}

pub struct Catalog {
    pub(super) db: Connection,
}

impl Catalog {
    pub fn snapshot(&self) -> Result<Snapshot> {
        snapshot(&self.db)
    }

    pub(super) fn change<T>(&mut self, expected: &Stamp,
        mutate: impl FnOnce(&Connection, Snapshot) -> Result<T>) -> Result<T> {
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
        verify_schema(&tx)?;
        let now = snapshot(&tx)?;
        now.stamp.check(expected)?;
        let linked:bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM replica)", [], |r|r.get(0)).map_err(err)?;
        if linked {
            return Err("Локальная копия доступна для записи только через общий протокол.".into());
        }
        let result = mutate(&tx, now)?;
        tx.commit().map_err(err)?;
        Ok(result)
    }

    pub fn edit(&mut self, expected: &Stamp, command: Edit) -> Result<Snapshot> {
        self.change(expected, |db, now| apply_edit(db, now, command))
    }
}

pub(super) fn apply_edit(db: &Connection, now: Snapshot, command: Edit) -> Result<Snapshot> {
    let updated = now.registry.edited(db,command)?;
    if now.registry == updated { return Ok(now); }
    now.next(db,updated)
}
