//! Immutable content and one atomically replaced pointer. Use the same
//! publication lock as the existing clients. Never open SQLite in this folder.
use super::{Io, Result, Stamp, HEAD};
use crate::storage::{
    managed::{
        database::{local_parent, INCOMPATIBLE}, digest, document::valid_hash, encoded, err,
    },
    opened_file_path, shared_folder::{files, lock_publication, open_regular},
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

// Non-numeric names in the existing generation namespace deliberately make
// the old scanner fail closed, including during incomplete initialization.
const GUARD: &str = "analiz-generation-managed.snapshot";
const PARTS: &str = "analiz-managed";
const LOCK: &str = ".analiz-publication.lock";
const VERSION: u32 = 1;
const MAX_COMMIT: usize = 32 * 1024;
pub(super) const MAX_INDEX: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Domain {
    family: String,
    reader: u32,
    writer: u32,
    database: String,
    epoch: String,
}

impl Domain {
    fn for_stamp(stamp: &Stamp) -> Self {
        Self {
            family: "analiz-managed".into(),
            reader: VERSION,
            writer: VERSION,
            database: stamp.database.clone(),
            epoch: stamp.epoch.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Commit {
    pub stamp: Stamp,
    pub previous: Option<String>,
    pub operation: String,
    pub buckets: BTreeMap<u8, String>,
}

impl Commit {
    pub fn bytes(&self) -> Result<Vec<u8>> {
        self.stamp.validate()?;
        if self.previous.is_none() != (self.stamp.revision == 0)
            || self.previous.as_ref().is_some_and(|v| !valid_hash(v))
            || !valid_hash(&self.operation) || self.buckets.is_empty()
            || self.buckets.values().any(|v| !valid_hash(v)) {
            return Err(INCOMPATIBLE.into());
        }
        encoded(self, MAX_COMMIT)
    }

    pub fn hash(&self) -> Result<String> {
        Ok(digest(&self.bytes()?))
    }
}

pub(super) fn decode<T: DeserializeOwned + Serialize>(bytes: &[u8]) -> Result<T> {
    let value: T = serde_json::from_slice(bytes).map_err(|_| INCOMPATIBLE)?;
    if encoded(&value, bytes.len())? != bytes { return Err(INCOMPATIBLE.into()); }
    Ok(value)
}

pub(super) struct Store {
    root: PathBuf,
    domain: Domain,
    io: RefCell<Io>,
}

fn root_and_cache(folder: &Path, local: &Path) -> Result<PathBuf> {
    let parent = local_parent(local)?;
    local_parent(&folder.join(GUARD))?;
    let root = fs::canonicalize(folder).map_err(err)?;
    let cache = fs::canonicalize(parent).map_err(err)?;
    if root.starts_with(&cache) || cache.starts_with(&root) {
        return Err("Выберите разные каталоги публикации и локальной копии.".into());
    }
    Ok(root)
}

fn safe_file(path: &Path) -> Result<File> {
    let file = open_regular(path)?;
    #[cfg(windows)]
    if !crate::storage::has_single_local_link(&file).map_err(err)? { return Err(INCOMPATIBLE.into()); }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file.metadata().map_err(err)?.nlink() != 1 { return Err(INCOMPATIBLE.into()); }
    }
    Ok(file)
}

fn read_bytes(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    safe_file(path)?.take((limit + 1) as u64).read_to_end(&mut bytes).map_err(err)?;
    if bytes.len() > limit { return Err(INCOMPATIBLE.into()); }
    Ok(bytes)
}

fn ensure_empty(root: &Path, locked: bool) -> Result<()> {
    for file in fs::read_dir(root).map_err(err)? {
        let name = file.map_err(err)?.file_name();
        if !locked || name != LOCK {
            return Err("Для новой публикации нужна отдельная пустая папка.".into());
        }
    }
    Ok(())
}

impl Store {
    pub fn counters(&self) -> Io {
        self.io.borrow().clone()
    }

    pub fn reset_counters(&self) {
        self.io.take();
    }

    pub fn record_local_write(&self) {
        self.io.borrow_mut().local_writes += 1;
    }

    pub fn prepare(folder: &Path, local: &Path, stamp: &Stamp) -> Result<(Self, File)> {
        stamp.validate()?;
        let root = root_and_cache(folder, local)?;
        ensure_empty(&root, false)?;
        let lock = lock_publication(&root)?;
        ensure_empty(&root, true)?;
        let store = Self { root, domain: Domain::for_stamp(stamp), io: RefCell::default() };
        store.write(&store.root.join(GUARD), &encoded(&store.domain, 512)?, false, false)?;
        // A user may select the fragment directory itself in a previous
        // client. Expose it only with its own incompatible generation marker.
        let staging = tempfile::tempdir_in(&store.root).map_err(err)?;
        let fragment_floor = encoded(&("managed-fragments", &store.domain), 512)?;
        store.write(&staging.path().join(GUARD), &fragment_floor, false, false)?;
        let destination = store.root.join(PARTS);
        fs::rename(staging.path(), &destination).map_err(err)?;
        let _ = staging.keep();
        files::sync_directory(&store.root)?;
        store.check_floor()?;
        Ok((store, lock))
    }

    pub fn existing(folder: &Path, local: &Path) -> Result<Self> {
        let root = root_and_cache(folder, local)?;
        // No lock file is created on an unrecognized or incomplete share.
        let initial = read_bytes(&root.join(GUARD), 512).map_err(|_| INCOMPATIBLE)?;
        let domain: Domain = decode(&initial)?;
        let io = Io { meta_in: initial.len() as u64, ..Io::default() };
        let store = Self { root, domain, io: RefCell::new(io) };
        store.check_floor()?;
        Ok(store)
    }

    fn check_floor(&self) -> Result<()> {
        let guard = self.read(&self.root.join(GUARD), 512, false)?;
        if decode::<Domain>(&guard)? != self.domain || self.domain.reader != VERSION
            || self.domain.writer != VERSION || self.domain.family != "analiz-managed" {
            return Err(INCOMPATIBLE.into());
        }
        let parts = self.root.join(PARTS);
        if fs::canonicalize(&parts).map_err(err)? != parts || !parts.is_dir() {
            return Err(INCOMPATIBLE.into());
        }
        let fragment_floor = self.read(&parts.join(GUARD), 512, false)?;
        if fragment_floor != encoded(&("managed-fragments", &self.domain), 512)? {
            return Err(INCOMPATIBLE.into());
        }
        for file in fs::read_dir(&self.root).map_err(err)? {
            let file = file.map_err(err)?;
            let name = file.file_name();
            let entry = name.to_str().ok_or(INCOMPATIBLE)?;
            let lower = entry.to_ascii_lowercase();
            if lower == "analiz-v2"
                || (lower.starts_with("analiz-generation-") && entry != GUARD && entry != HEAD) {
                return Err(INCOMPATIBLE.into());
            }
        }
        Ok(())
    }

    pub fn require_separate(&self, local: &Path) -> Result<()> {
        root_and_cache(&self.root, local).map(|_| ())
    }

    pub fn lock(&self) -> Result<File> {
        self.check_floor()?;
        // Require the same regular lock file created at initialization.
        let lock_path = self.root.join(LOCK);
        let lock = fs::symlink_metadata(&lock_path).map_err(err)?;
        if !lock.is_file() || lock.is_symlink() { return Err(INCOMPATIBLE.into()); }
        let pin = lock_publication(&self.root)?;
        self.check_floor()?;
        Ok(pin)
    }

    fn read(&self, path: &Path, limit: usize, data: bool) -> Result<Vec<u8>> {
        let bytes = read_bytes(path, limit)?;
        let mut io = self.io.borrow_mut();
        if data {
            io.received += 1;
            io.incoming += bytes.len() as u64;
        } else {
            io.meta_in += bytes.len() as u64;
        }
        Ok(bytes)
    }

    fn write(&self, path: &Path, bytes: &[u8], data: bool, replace: bool) -> Result<()> {
        let parent = path.parent().ok_or(INCOMPATIBLE)?;
        if fs::canonicalize(parent).map_err(err)? != parent { return Err(INCOMPATIBLE.into()); }
        let mut tmp = NamedTempFile::new_in(parent).map_err(err)?;
        if opened_file_path(tmp.as_file())? != tmp.path() { return Err(INCOMPATIBLE.into()); }
        tmp.write_all(bytes).map_err(err)?;
        tmp.as_file().sync_all().map_err(err)?;
        if replace {
            files::publish_file(tmp, path)?;
        } else {
            #[cfg(windows)]
            {
                let staged = tmp.into_temp_path();
                crate::storage::shared_folder::move_write_through(&staged, path).map_err(err)?;
            }
            #[cfg(not(windows))]
            {
                tmp.persist_noclobber(path).map_err(|e| err(e.error))?;
                files::sync_directory(parent)?;
            }
        }
        let mut io = self.io.borrow_mut();
        if data {
            io.sent += 1;
            io.outgoing += bytes.len() as u64;
        } else {
            io.meta_out += bytes.len() as u64;
        }
        if read_bytes(path, bytes.len())? != bytes { return Err(INCOMPATIBLE.into()); }
        io.verified += bytes.len() as u64;
        Ok(())
    }


    pub fn path(&self, kind: char, hash: &str) -> Result<PathBuf> {
        if !valid_hash(hash) || !matches!(kind, 'c' | 'i' | 'd' | 'b' | 'r') {
            return Err(INCOMPATIBLE.into());
        }
        Ok(self.root.join(PARTS).join(format!("{kind}-{hash}")))
    }

    pub fn require_block(&self, hash: &str, length: usize) -> Result<()> {
        // No payload transfer. Never publish a new manifest referencing a
        // missing or truncated block, even if this client has the old bytes.
        let path = self.path('b', hash)?;
        let file = safe_file(&path).map_err(|_| INCOMPATIBLE)?;
        if file.metadata().map_err(err)?.len() != length as u64 {
            return Err(INCOMPATIBLE.into());
        }
        self.io.borrow_mut().reuse_checks += 1;
        Ok(())
    }

    pub fn put(&self, kind: char, bytes: &[u8]) -> Result<String> {
        let hash = digest(bytes);
        let path = self.path(kind, &hash)?;
        if path.try_exists().map_err(err)? {
            if read_bytes(&path, bytes.len())? != bytes { return Err(INCOMPATIBLE.into()); }
            self.io.borrow_mut().verified += bytes.len() as u64;
        } else {
            self.write(&path, bytes, matches!(kind, 'd' | 'b' | 'r'), false)?;
        }
        Ok(hash)
    }

    pub fn get(&self, kind: char, hash: &str, limit: usize) -> Result<Vec<u8>> {
        let bytes = self.read(&self.path(kind, hash)?, limit, matches!(kind, 'd' | 'b' | 'r'))?;
        if digest(&bytes) != hash { return Err(INCOMPATIBLE.into()); }
        Ok(bytes)
    }

    pub fn commit(&self, hash: &str) -> Result<Commit> {
        let commit: Commit = decode(&self.get('c', hash, MAX_COMMIT)?)?;
        if commit.hash()? != hash || Domain::for_stamp(&commit.stamp) != self.domain {
            return Err(INCOMPATIBLE.into());
        }
        Ok(commit)
    }

    pub fn tip(&self) -> Result<Commit> {
        self.check_floor()?;
        let hash: String = decode(&self.read(&self.root.join(HEAD), 80, false)?)?;
        self.commit(&hash)
    }

    pub fn advance(&self, target: &Commit) -> Result<()> {
        if Domain::for_stamp(&target.stamp) != self.domain { return Err(INCOMPATIBLE.into()); }
        let hash = self.put('c', &target.bytes()?)?;
        let path = self.root.join(HEAD);
        self.check_floor()?;
        if let Some(previous) = &target.previous {
            let tip = self.tip()?;
            if tip.hash()? != *previous || tip.stamp.revision + 1 != target.stamp.revision {
                return Err(super::STALE.into());
            }
        }
        self.write(&path, &encoded(&hash, 80)?, false, target.previous.is_some())
    }

    // Resolve a lost reply using the first successor of the pinned parent.
    // Equal values or the last author's ID cannot prove who committed first.
    pub fn successor(&self, base: &Commit, tip: &Commit) -> Result<Option<String>> {
        let mut cursor = tip.clone();
        while cursor.stamp.revision > base.stamp.revision {
            let parent = cursor.previous.as_ref().ok_or(INCOMPATIBLE)?;
            if cursor.stamp.revision == base.stamp.revision + 1 {
                if *parent != base.hash()? { return Err(INCOMPATIBLE.into()); }
                return Ok(Some(cursor.operation));
            }
            let prev = self.commit(parent)?;
            if prev.stamp.revision + 1 != cursor.stamp.revision { return Err(INCOMPATIBLE.into()); }
            cursor = prev;
        }
        if &cursor != base { return Err(INCOMPATIBLE.into()); }
        Ok(None)
    }
}
