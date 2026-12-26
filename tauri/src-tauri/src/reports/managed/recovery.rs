//! One pinned SQLite snapshot. Verify a backup before making it visible.
//! Restoration is always a new file and a new epoch. There is no in-place reset.
use super::{
    database::{
        build_file, build_kind, header, initialize, local_parent, open_checked, regular_file,
        snapshot, verify_kind, verify_schema, FileKind, INCOMPATIBLE,
    },
    contributions::{entries, OVERLAP}, document::valid_hash, err, registry::id, Catalog, Registry, Result, Snapshot, Stamp,
};
use rusqlite::{backup::Backup, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{io, path::Path, time::Duration};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub stamp: Stamp,
    pub documents: usize,
    pub rows: usize,
    pub bytes: u64,
    pub sha256: String,
}

pub(super) fn audit(db:&Connection) -> Result<(Snapshot,usize,usize)> {
    audit_kind(db, FileKind::Live)
}

fn audit_kind(db: &Connection, kind: FileKind) -> Result<(Snapshot, usize, usize)> {
    verify_kind(db, kind)?;
    let ok:String=db.query_row("PRAGMA integrity_check(1)",[],|r|r.get(0)).map_err(err)?;
    if ok!="ok" { return Err(INCOMPATIBLE.into()); }
    let broken: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",[],|r|r.get(0))
        .map_err(err)?;
    if broken { return Err(INCOMPATIBLE.into()); }
    let state=snapshot(db)?;
    let mut data=entries(db)?;
    data.sort_unstable_by(|a,b|(&a.view,&a.period).cmp(&(&b.view,&b.period)));
    for pair in data.windows(2) {
        let (a,b)=(&pair[0],&pair[1]);
        if a.view==b.view && a.period!=b.period && a.period.overlaps(&b.period) {
            return Err(OVERLAP.into());
        }
    }
    let mut rows=0usize;
    for item in &data {
        let doc=item.load(db,&state.registry)?;
        doc.verify_marks(db, &item.id)?;
        let n=doc.rows.len();
        rows=rows.checked_add(n).ok_or(INCOMPATIBLE)?;
    }
    Ok((state,data.len(),rows))
}

fn hash_file(path:&Path) -> Result<(u64,String)> {
    local_parent(path)?;
    let mut handle=regular_file(path)?;
    let mut hash=Sha256::new();
    let count=io::copy(&mut handle,&mut hash).map_err(err)?;
    Ok((count,format!("{:x}",hash.finalize())))
}

fn copy(source:&Connection, dest:&mut Connection) -> Result<()> {
    Backup::new(source,dest).map_err(err)?
        .run_to_completion(256,Duration::from_millis(1),None).map_err(err)
}

impl Catalog {
    pub fn create(path: &Path, divisions: [String;4]) -> Result<Self> {
        build_file(path, |db| {
            let tx = db.transaction().map_err(err)?;
            initialize(&tx)?;
            let stamp = Stamp { database:id(&tx)?,epoch:id(&tx)?,revision:0,head:id(&tx)? };
            Snapshot { stamp,registry:Registry::new(&tx,divisions)? }.save(&tx)?;
            tx.commit().map_err(err)
        })?;
        Self::open(path)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let _hold = header(path, FileKind::Live)?;
        let recovered = preflight(path)?;
        let db = open_checked(path, FileKind::Live)?;
        if let Some(expected) = recovered {
            snapshot(&db)?.stamp.check(&expected)?;
        }
        Ok(Self { db })
    }

    pub fn backup(&self, path:&Path, expected:&Stamp) -> Result<Receipt> {
        let pinned=self.db.unchecked_transaction().map_err(err)?;
        snapshot(&pinned)?.stamp.check(expected)?;
        let pending:bool=pinned.query_row("SELECT EXISTS(SELECT 1 FROM pending)",[],|r|r.get(0)).map_err(err)?;
        if pending { return Err("Сначала проверьте результат незавершённой записи.".into()); }
        let (state,documents,rows)=audit(&pinned)?;
        build_kind(path, FileKind::Reserve, |dest| {
            copy(&pinned, dest)?;
            dest.execute("DELETE FROM replica", []).map_err(err)?;
            dest.pragma_update(None, "application_id", FileKind::Reserve as i32).map_err(err)?;
            let (copied, count, total) = audit_kind(dest, FileKind::Reserve)?;
            if copied!=state || (count,total)!=(documents,rows) { return Err(INCOMPATIBLE.into()); }
            Ok(())
        })?;
        pinned.commit().map_err(err)?;
        let (bytes,sha256)=hash_file(path)?;
        Ok(Receipt { stamp:state.stamp,documents,rows,bytes,sha256 })
    }

    pub fn restore(path:&Path, receipt:&Receipt, target:&Path) -> Result<Self> {
        build_file(target, |dest| Self::restore_into(path, receipt, dest))?;
        Self::open(target)
    }

    pub(super) fn restore_into(path: &Path, receipt: &Receipt, dest: &mut Connection) -> Result<()> {
        let verify=|| {
            let (size,sha)=hash_file(path)?;
            if !valid_hash(&receipt.sha256) || size!=receipt.bytes || sha!=receipt.sha256 {
                return Err(String::from("Резерв не совпадает с контрольной суммой."));
            }
            Ok(())
        };
        verify()?;
        let source=open_checked(path, FileKind::Reserve)?;
        let pinned=source.unchecked_transaction().map_err(err)?;
        let (state, documents, rows) = audit_kind(&pinned, FileKind::Reserve)?;
        state.stamp.check(&receipt.stamp)?;
        if documents!=receipt.documents || rows!=receipt.rows { return Err(INCOMPATIBLE.into()); }
        let unresolved: bool = pinned.query_row(
            "SELECT EXISTS(SELECT 1 FROM pending) OR EXISTS(SELECT 1 FROM replica)", [], |row| row.get(0),
        ).map_err(err)?;
        if unresolved { return Err(INCOMPATIBLE.into()); }
        copy(&pinned,dest)?;
        verify()?;
        let tx=dest.transaction().map_err(err)?;
        tx.pragma_update(None, "application_id", FileKind::Live as i32).map_err(err)?;
        let mut restored=state.clone();
        restored.stamp.epoch=id(&tx)?;
        restored.stamp.head=id(&tx)?;
        restored.stamp.revision=0;
        restored.save(&tx)?;
        if audit(&tx)?!=(restored,documents,rows) { return Err(INCOMPATIBLE.into()); }
        tx.commit().map_err(err)
    }
}

// A hard process loss can leave a hot rollback journal. A read-only
// connection reports SQLITE_READONLY_ROLLBACK before it can read the schema.
// This is the only exceptional route to a writable open. Rehearse SQLite's
// own recovery on private files first, with both original inputs pinned.
fn preflight(path: &Path) -> Result<Option<Stamp>> {
    use rusqlite::{ffi, OpenFlags};
    let db = Connection::open_with_flags(path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW).map_err(err)?;
    db.execute_batch("PRAGMA trusted_schema=OFF").map_err(err)?;
    let probe = db.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get::<_,i64>(0));
    match probe {
        Ok(_) => {
            verify_schema(&db)?;
            snapshot(&db)?;
            Ok(None)
        }
        Err(rusqlite::Error::SqliteFailure(code, _))
            if code.extended_code == ffi::SQLITE_READONLY_ROLLBACK => {
            drop(db);
            rehearse(path).map(Some)
        }
        Err(_) => Err(INCOMPATIBLE.into()),
    }
}

fn journal(path: &Path) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push("-journal");
    name.into()
}

fn rehearse(path: &Path) -> Result<Stamp> {
    use crate::storage::shared_folder::open_regular;
    use rusqlite::OpenFlags;
    use std::{fs::{self, File}, io::{Read, Seek, SeekFrom}};
    let parent = fs::canonicalize(local_parent(path)?).map_err(err)?;
    let original = parent.join(path.file_name().ok_or(INCOMPATIBLE)?);
    let sidecar = journal(&original);
    let mut main = open_regular(&original)?;
    let mut log = open_regular(&sidecar)?;
    let _one_link = regular_file(&sidecar)?;
    // The catalog never attaches a second db. Refuse a super-journal
    // trailer before asking SQLite to read paths outside the scratch pair.
    const MAGIC: [u8;8] = [0xd9,0xd5,0x05,0xf9,0x20,0xa1,0x63,0xd7];
    let mut sample = [0u8;8];
    log.read_exact(&mut sample).map_err(err)?;
    if sample != MAGIC { return Err(INCOMPATIBLE.into()); }
    log.seek(SeekFrom::End(-8)).map_err(err)?;
    log.read_exact(&mut sample).map_err(err)?;
    if sample == MAGIC { return Err(INCOMPATIBLE.into()); }
    log.rewind().map_err(err)?;
    let temporary = tempfile::tempdir_in(&parent).map_err(err)?;
    let copy = temporary.path().join("trial.sqlite3");
    io::copy(&mut main, &mut File::create_new(&copy).map_err(err)?).map_err(err)?;
    {
        let before = Connection::open_with_flags(&copy,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW).map_err(err)?;
        before.execute_batch("PRAGMA trusted_schema=OFF").map_err(err)?;
        verify_schema(&before)?;
    }
    io::copy(&mut log, &mut File::create_new(journal(&copy)).map_err(err)?).map_err(err)?;
    let recovered = open_checked(&copy, FileKind::Live)?;
    let (state,_,_) = audit(&recovered)?;
    Ok(state.stamp)
}
