//! Immutable fragments for the desktop A/B transport and the isolated protocol tests.
//! A hard upper bound on leaf size keeps a row change independent of history.
use super::*;

#[path = "shared_folder_v2_parts.rs"]
mod parts;
pub(in crate::storage) use parts::Review as ChangeReview;
use parts::{author, records};
#[path = "shared_folder_v2_migration.rs"]
mod migration;
#[path = "shared_live.rs"]
pub(in crate::storage) mod live;
#[path = "shared_workbook_files.rs"]
mod workbook_files;
#[path = "shared_runtime_v2.rs"]
pub(in crate::storage) mod mounted;
#[cfg(test)]
#[path = "tests/shared_folder_v2_parts_tests.rs"]
mod parts_tests;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::de::DeserializeOwned;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, String>;
type Hash = String;
type Links = BTreeMap<u8, Hash>;
const MAGIC_V2: &[u8] = b"ANLZV2\x00\x01";
const GUARD: &str = "analiz-generation-v2.snapshot";
const HEAD: &str = "analiz-generation-root.snapshot";
const OBJECTS: &str = "analiz-v2";
const FREEZE: &str = "analiz-generation-frozen.snapshot";
const LIMIT: usize = 128 * 1024;
const MAX_EDITS: usize = 1_100_000;
const MAX_INTENT: usize = 192 * 1024 * 1024;

// Called from the shared-folder suite, including its separate UNC run.
#[cfg(test)]
pub(super) fn check_immutable_publication(folder: &Path) {
    let id = Identity { database: [7; 16], epoch: 1 };
    let store = Store::create(folder, id).unwrap();
    let before = store.tip().unwrap();
    let object = store.put(b'P', b"original").unwrap();
    let file = store.object(b'P', &object).unwrap();
    assert!(store.write(&file, b"other", true, false).is_err());
    assert_eq!(store.get(b'P', &object).unwrap(), b"original");
    let marker = store.folder.join("test-read-after-publish");
    store.write(&marker, b"first", false, false).unwrap();
    store.write(&marker, b"next", false, true).unwrap();
    assert_eq!(store.read(&marker, false).unwrap(), b"next");
    assert_eq!(store.tip().unwrap(), before);
}

fn check(ok: bool, reason: &str) -> Result<()> {
    if ok { Ok(()) } else { Err(reason.to_owned()) }
}

fn hash(bytes: &[u8]) -> Hash {
    format!("{:x}", Sha256::digest(bytes))
}

fn valid_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

// The role participates in the content address. No user-controlled path components.
fn encode<T: Serialize>(role: u8, value: &T) -> Result<Vec<u8>> {
    let mut bytes = MAGIC_V2.to_vec();
    bytes.push(role);
    serde_json::to_writer(&mut bytes, value).map_err(err)?;
    Ok(bytes)
}

fn decode<T: Serialize + DeserializeOwned>(role: u8, bytes: &[u8]) -> Result<T> {
    check(bytes.starts_with(MAGIC_V2) && bytes.get(MAGIC_V2.len()) == Some(&role),
          "unsupported format or role")?;
    let value: T = serde_json::from_slice(&bytes[MAGIC_V2.len() + 1..]).map_err(err)?;
    check(encode(role, &value)? == bytes, "noncanonical object")?;
    Ok(value)
}

fn seal<T: Serialize>(role: u8, value: &T) -> Result<Vec<u8>> {
    let mut bytes = encode(role, value)?;
    bytes.extend_from_slice(&Sha256::digest(&bytes));
    Ok(bytes)
}

fn unseal<T: Serialize + DeserializeOwned>(role: u8, bytes: &[u8]) -> Result<T> {
    let end = bytes.len().checked_sub(32).ok_or("truncated seal")?;
    check(Sha256::digest(&bytes[..end])[..] == bytes[end..], "invalid seal")?;
    decode(role, &bytes[..end])
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq)]
struct Identity {
    database: [u8; 16],
    epoch: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
struct Commit {
    identity: Identity,
    number: u64,
    parent: Option<Hash>,
    root: Option<Hash>,
    operation: Hash,
}

impl Commit {
    fn id(&self) -> Result<Hash> {
        Ok(hash(&encode(b'C', self)?))
    }

    fn validate(&self, identity: Identity) -> Result<()> {
        check(self.identity == identity && self.number > 0, "wrong database or epoch")?;
        check((self.number == 1) == self.parent.is_none()
            && self.parent.as_deref().is_none_or(valid_hash)
            && self.root.as_deref().is_none_or(valid_hash)
            && valid_hash(&self.operation), "invalid commit")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Node {
    depth: u8,
    prefix: u64,
    children: Links,
}

impl Node {
    fn at(&self, depth: u8, prefix: u64) -> Result<()> {
        check(self.depth == depth && self.prefix == prefix && depth < 8
            && !self.children.is_empty()
            && self.children.values().all(|v| valid_hash(v)), "invalid branch")
    }
}

// Fixed-scale synthetic values. Rank is not an identity. Duplicate facts
// have distinct row IDs. None and Some(0) are distinct in both projections.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Fact {
    rank: i64,
    org: u8,
    work: u32,
    qty: Option<i64>,
    amount: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Key {
    day: u32,
    source: u8,
    row: u32,
}

impl Key {
    fn leaf(self) -> u64 {
        (u64::from(self.day) << 32) | (u64::from(self.source) << 24) | u64::from(self.row >> 8)
    }

    fn validate(self, value: Option<&Fact>) -> Result<()> {
        check((1..=3_652_059).contains(&self.day) && matches!(self.source, 1 | 2),
              "invalid day/source")?;
        if let Some(f) = value {
            check((1..=4).contains(&f.org) && f.work != 0, "invalid fact")?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Page {
    key: u64,
    rows: BTreeMap<u32, Fact>,
}

impl Page {
    fn validate(&self, key: u64) -> Result<()> {
        check(self.key == key && !self.rows.is_empty() && self.rows.len() <= 256, "invalid leaf")?;
        for (&row, fact) in &self.rows {
            let id = Key { day: (key >> 32) as u32, source: (key >> 24) as u8, row };
            id.validate(Some(fact))?;
            check(id.leaf() == key, "row outside leaf")?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Edit(Key, Option<Fact>);

#[derive(Debug, Serialize, Deserialize)]
struct Intent {
    nonce: [u8; 16],
    identity: Identity,
    base: Hash,
    edits: Vec<Edit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    chunks: Vec<parts::Change>,
}

impl Intent {
    #[cfg(test)]
    fn prepare(base: &Commit, nonce: [u8; 16], mut edits: Vec<Edit>) -> Result<Self> {
        check(!edits.is_empty() && edits.len() <= MAX_EDITS, "batch size")?;
        edits.sort_unstable_by_key(|e| e.0);
        let result = Self { nonce, identity: base.identity, base: base.id()?, edits, chunks: Vec::new() };
        result.validate(base)?;
        Ok(result)
    }

    fn validate(&self, base: &Commit) -> Result<()> {
        check(self.identity == base.identity && self.base == base.id()?, "wrong intent base")?;
        if !self.chunks.is_empty() {
            check(self.edits.is_empty() && self.chunks.len() <= MAX_EDITS, "mixed batch")?;
            return parts::validate_changes(&self.chunks);
        }
        check(!self.edits.is_empty() && self.edits.len() <= MAX_EDITS, "invalid intent size")?;
        let mut previous = None;
        for Edit(key, value) in &self.edits {
            key.validate(value.as_ref())?;
            check(previous.is_none_or(|p| p < *key), "duplicate or unordered key")?;
            previous = Some(*key);
        }
        Ok(())
    }

    fn id(&self) -> Result<Hash> {
        Ok(hash(&encode(b'I', self)?))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fault {
    None,
    BeforeDraft,
    BeforeConfirm,
    AfterIntent,
    BeforePointer,
    LostAck,
    MidApply,
    BeforeIndex,
    BeforeLocalCommit,
    AfterLocalCommit,
}

#[derive(Default, Debug, Serialize, Deserialize)]
struct Counts {
    #[cfg(test)]
    #[serde(skip)]
    payload_log: Option<Vec<(&'static str, Hash, u64)>>,
    data_read: u64,
    data_written: u64,
    meta_read: u64,
    meta_written: u64,
    data_files_read: usize,
    data_files_written: usize,
    service_files_read: usize,
    service_files_written: usize,
    local_reads: u64,
    local_writes: u64,
    rows_read: usize,
    rows_written: usize,
    rows_removed: usize,
    branches: usize,
    pages: usize,
    day_indexes: usize,
    root_commits: usize,
    local_commits: usize,
    journal_commits: usize,
    first_imports: usize,
    visited: BTreeSet<u64>,
    changed: BTreeSet<u64>,
    indexed: BTreeSet<u32>,
    #[serde(default, skip_serializing_if = "parts::Operations::empty")]
    storage: parts::Operations,
    #[serde(default, skip_serializing_if = "records::Costs::empty")]
    records: records::Costs,
}

struct Store {
    folder: PathBuf,
    identity: Identity,
    counters: RefCell<Counts>,
    fault: Cell<Fault>,
    exit_on_fault: bool,
    typed: bool,
    records: bool,
    durable: bool,
    preview: Cell<bool>,
    bootstrap: Option<Hash>,
    activation: Option<Hash>,
}

impl Store {
    fn new(folder: &Path, identity: Identity) -> Result<Self> {
        check(identity.database != [0; 16] && identity.epoch != 0, "invalid identity")?;
        Ok(Self {
            folder: directory(folder)?,
            identity,
            counters: RefCell::default(),
            fault: Cell::new(Fault::None),
            exit_on_fault: false,
            typed: false,
            records: false,
            durable: false,
            preview: Cell::new(false),
            bootstrap: None,
            activation: None,
        })
    }

    fn guard_role(&self) -> u8 {
        if self.durable { b'D' } else if self.records { b'R' } else if self.typed { b'T' } else { b'G' }
    }

    fn marker_role(&self) -> u8 {
        if self.durable { b'U' } else if self.records { b'Q' } else if self.typed { b'L' } else { b'M' }
    }

    fn stop(&self, point: Fault) -> Result<()> {
        if self.fault.get() == point {
            if self.exit_on_fault {
                std::process::exit(75);
            }
            self.fault.set(Fault::None);
            return Err(format!("injected {point:?}"));
        }
        Ok(())
    }

    #[cfg(test)]
    fn take_counts(&self) -> Counts {
        self.counters.take()
    }

    fn read(&self, path: &Path, data: bool) -> Result<Vec<u8>> {
        let file = open_regular(path)?;
        let mut bytes = Vec::new();
        let result = file.take((LIMIT + 1) as u64).read_to_end(&mut bytes);
        let mut c = self.counters.borrow_mut();
        if data {
            c.data_read += bytes.len() as u64;
            c.data_files_read += 1;
        } else {
            c.meta_read += bytes.len() as u64;
            c.service_files_read += 1;
        }
        result.map_err(err)?;
        check(bytes.len() <= LIMIT, "oversize object")?;
        Ok(bytes)
    }

    fn write(&self, path: &Path, bytes: &[u8], data: bool, replace: bool) -> Result<()> {
        check(bytes.len() <= LIMIT, "object too big")?;
        let parent = path.parent().ok_or("no parent")?;
        check(directory(parent)? == parent, "redirected parent")?;
        let mut tmp = NamedTempFile::new_in(parent).map_err(err)?;
        check(opened_file_path(tmp.as_file())? == tmp.path(), "redirected stage")?;
        let mut done = 0;
        while done < bytes.len() {
            let n = tmp.write(&bytes[done..]).map_err(err)?;
            check(n > 0, "short write")?;
            let mut c = self.counters.borrow_mut();
            if data { c.data_written += n as u64; } else { c.meta_written += n as u64; }
            done += n;
        }
        tmp.as_file().sync_all().map_err(err)?;
        if replace {
            files::publish_file(tmp, path)?;
        } else {
            // Do not rename a live file handle across SMB. Flush above, close
            // the writer, move on the same volume without REPLACE_EXISTING
            // and read the published object back below, as for Parts.
            #[cfg(windows)]
            {
                let staged = tmp.into_temp_path();
                move_write_through(&staged, path)
                    .map_err(|e| format!("immutable object publication: {e}"))?;
            }
            #[cfg(not(windows))]
            {
                let file = tmp.persist_noclobber(path).map_err(err)?;
                file.sync_all().map_err(err)?;
                drop(file);
                files::sync_directory(parent)?;
            }
        }
        if data {
            self.counters.borrow_mut().data_files_written += 1;
        } else {
            self.counters.borrow_mut().service_files_written += 1;
        }
        check(self.read(path, data)? == bytes, "write verification failed")
    }

    fn object(&self, role: u8, id: &str) -> Result<PathBuf> {
        check(valid_hash(id), "invalid address")?;
        Ok(self.folder.join(OBJECTS).join(format!("{}-{id}", role as char)))
    }

    fn put(&self, role: u8, bytes: &[u8]) -> Result<Hash> {
        let id = hash(bytes);
        if self.preview.get() { return Ok(id); }
        let path = self.object(role, &id)?;
        if path.try_exists().map_err(err)? {
            check(self.read(&path, role == b'P')? == bytes, "damaged immutable object")?;
            #[cfg(test)]
            self.audit_payload(role, "reused", &id, bytes.len());
        } else {
            self.write(&path, bytes, role == b'P', false)?;
            #[cfg(test)]
            self.audit_payload(role, "new", &id, bytes.len());
        }
        Ok(id)
    }

    fn get(&self, role: u8, id: &str) -> Result<Vec<u8>> {
        let bytes = self.read(&self.object(role, id)?, role == b'P')?;
        check(hash(&bytes) == id, "object digest mismatch")?;
        #[cfg(test)]
        self.audit_payload(role, "read", id, bytes.len());
        Ok(bytes)
    }

    fn commit(&self, id: &str) -> Result<Commit> {
        let c: Commit = decode(b'C', &self.get(b'C', id)?)?;
        c.validate(self.identity)?;
        Ok(c)
    }

    fn tip(&self) -> Result<Commit> {
        let bound: Identity = unseal(self.guard_role(), &self.read(&self.folder.join(GUARD), false)?)?;
        check(bound == self.identity, "foreign store")?;
        let objects = self.folder.join(OBJECTS);
        check(directory(&objects)? == objects, "redirected objects")?;
        let id: Hash = unseal(b'H', &self.read(&self.folder.join(HEAD), false)?)?;
        let tip = self.commit(&id)?;
        if let Some(pin) = &self.activation {
            mounted::check_checkpoint(self, pin, &tip)?;
        }
        Ok(tip)
    }

    fn advance(&self, commit: &Commit) -> Result<()> {
        commit.validate(self.identity)?;
        let id = self.put(b'C', &encode(b'C', commit)?)?;
        self.stop(Fault::BeforePointer)?;
        if self.durable && commit.number>2 { migration::protect(self)?; }
        self.write(&self.folder.join(HEAD), &seal(b'H', &id)?, false, true)?;
        self.counters.borrow_mut().root_commits += 1;
        self.stop(Fault::LostAck)
    }

    #[cfg(test)]
    fn create(folder: &Path, identity: Identity) -> Result<Self> {
        Self::new(folder, identity)?.initialize()
    }

    fn initialize(self) -> Result<Self> {
        let store = self;
        let identity = store.identity;
        check(fs::read_dir(&store.folder).map_err(err)?.next().is_none(), "not empty")?;
        let _guard = lock_publication(&store.folder)?;
        for item in fs::read_dir(&store.folder).map_err(err)? {
            check(item.map_err(err)?.file_name() == ".analiz-publication.lock", "busy store")?;
        }
        store.write(&store.folder.join(GUARD), &seal(store.guard_role(), &identity)?, false, false)?;
        fs::create_dir(store.folder.join(OBJECTS)).map_err(err)?;
        files::sync_directory(&store.folder)?;
        store.advance(&Commit {
            identity,
            number: 1,
            parent: None,
            root: None,
            operation: hash(&encode(store.guard_role(), &identity)?),
        })?;
        Ok(store)
    }

    // Return the first operation after the pinned base, not an unlinked
    // staged commit and not a guess from equality of the projected values.
    fn successor(&self, base: &Commit, current: &Commit) -> Result<Option<Hash>> {
        check(current.number >= base.number, "generation rollback")?;
        let mut cursor = current.clone();
        let mut op = None;
        while cursor.number > base.number {
            let parent = cursor.parent.as_ref().ok_or("missing parent")?;
            op = Some(cursor.operation.clone());
            if cursor.number == base.number + 1 {
                check(*parent == base.id()?, "wrong ancestor")?;
                return Ok(op);
            }
            let previous = self.commit(parent)?;
            check(previous.number == cursor.number - 1, "broken generation chain")?;
            cursor = previous;
        }
        check(cursor == *base, "replaced generation")?;
        Ok(op)
    }

    // Explicit maintenance only. Readers, publishers and GC use the same
    // cross-process lock. No time-based eviction of a live pin.
    #[cfg(test)]
    fn mark(&self, live: &mut BTreeSet<PathBuf>, id: &str, d: u8, prefix: u64) -> Result<()> {
        let role = if d == 8 { b'P' } else { b'N' };
        let path = self.object(role, id)?;
        live.insert(path);
        if d == 8 {
            let bytes = self.get(role, id)?;
            if self.typed {
                parts::decode_leaf(prefix, &bytes)?;
            } else {
                let page: Page = decode(role, &bytes)?;
                page.validate(prefix)?;
            }
        } else {
            let node: Node = decode(role, &self.get(role, id)?)?;
            node.at(d, prefix)?;
            for (key, child) in node.children {
                self.mark(live, &child, d + 1, prefix << 8 | u64::from(key))?;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    fn collect(&self) -> Result<usize> {
        let _guard = lock_publication(&self.folder)?;
        let tip = self.tip()?;
        self.writable()?;
        let mut live = BTreeSet::new();
        if let Some(root) = &tip.root {
            self.mark(&mut live, root, 0, 0)?;
        }
        if let Some(parent) = &tip.parent {
            let previous = self.commit(parent)?;
            check(previous.number == tip.number - 1, "invalid reserve")?;
            if let Some(root) = previous.root {
                self.mark(&mut live, &root, 0, 0)?;
            }
        }
        let dir = self.folder.join(OBJECTS);
        let mut garbage = Vec::new();
        for file in fs::read_dir(&dir).map_err(err)? {
            let file = file.map_err(err)?;
            let name = file.file_name().into_string().map_err(|_| "invalid object name")?;
            // Retain the receipt chain permanently in this pilot. A local
            // pending batch never depends on a staged shared object for retry.
            if let Some(h) = name.strip_prefix("P-").or_else(|| name.strip_prefix("N-")) {
                check(valid_hash(h) && file.file_type().map_err(err)?.is_file(), "unsafe object")?;
                if !live.contains(&file.path()) {
                    garbage.push(file.path());
                }
            }
        }
        check(self.tip()? == tip, "head changed during maintenance")?;
        for path in &garbage {
            fs::remove_file(path).map_err(err)?;
        }
        files::sync_directory(&dir)?;
        Ok(garbage.len())
    }

    fn writable(&self) -> Result<()> {
        if self.durable && self.bootstrap.is_none() { migration::enabled(self)?; }
        match fs::symlink_metadata(self.folder.join(FREEZE)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            _ => Err("store frozen".into()),
        }
    }

    #[cfg(test)]
    fn freeze(&self, expected: &Commit) -> Result<()> {
        let _guard = lock_publication(&self.folder)?;
        check(self.tip()? == *expected, "source changed")?;
        self.write(&self.folder.join(FREEZE), &seal(b'F', &expected.id()?)?, false, false)
    }
}

#[derive(Serialize, Deserialize)]
struct Marker {
    profile: u64,
    identity: Identity,
    version: Option<Commit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision: Option<i64>,
}

// Totals carry independent known counts. A zero total with no observations
// is not interchangeable with an observed zero.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
struct Totals {
    rows: i64,
    quantities: i64,
    amounts: i64,
    qty: i64,
    amount: i64,
}

impl Totals {
    fn change(&mut self, f: &Fact, sign: i64) -> Result<()> {
        self.rows += sign;
        let adjust = |a: i64, b: i64| {
            (if sign > 0 { a.checked_add(b) } else { a.checked_sub(b) })
                .ok_or_else(|| "total overflow".to_string())
        };
        if let Some(value) = f.qty {
            self.quantities += sign;
            self.qty = adjust(self.qty, value)?;
        }
        if let Some(value) = f.amount {
            self.amounts += sign;
            self.amount = adjust(self.amount, value)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Batch<'a> {
    Pilot(&'a [Edit]),
    Parts(&'a [parts::Change]),
}

impl<'a> Batch<'a> {
    fn split(self, shift: u8) -> Option<(u8, Self, Self)> {
        match self {
            Self::Pilot(edits) => {
                let slot = (edits.first()?.0.leaf() >> shift) as u8;
                let n = edits.partition_point(|e| (e.0.leaf() >> shift) as u8 == slot);
                Some((slot, Self::Pilot(&edits[..n]), Self::Pilot(&edits[n..])))
            }
            Self::Parts(changes) => {
                let slot = (changes.first()?.0 >> shift) as u8;
                let n = changes.partition_point(|c| (c.0 >> shift) as u8 == slot);
                Some((slot, Self::Parts(&changes[..n]), Self::Parts(&changes[n..])))
            }
        }
    }
}

enum Delta<'a> {
    Publish(Batch<'a>),
    Receive(Option<&'a str>),
}

struct Apply<'a> {
    store: &'a Store,
    db: &'a Connection,
    days: BTreeMap<u32, Totals>,
}

fn day_total(db: &Connection, day: u32, store: &Store, expected: Option<&str>) -> Result<Totals> {
    let b: Option<Vec<u8>> = db.query_row(
        "SELECT value FROM days WHERE day=?1", [day], |r| r.get(0),
    ).optional().map_err(err)?;
    let Some(b) = b else {
        check(expected.is_none(), "missing day index")?;
        return Ok(Totals::default());
    };
    store.counters.borrow_mut().local_reads += b.len() as u64;
    let (bound, digest, value): (u32, Hash, Totals) = unseal(b'D', &b)?;
    check(bound == day && Some(digest.as_str()) == expected && value.rows > 0, "invalid day index")?;
    Ok(value)
}

impl Apply<'_> {
    fn rows(&self, k: u64, expected: Option<&str>) -> Result<Page> {
        let mut query = self.db.prepare_cached(
            "SELECT id,rank,org,work,qty,amount FROM facts WHERE k=?1 ORDER BY id",
        ).map_err(err)?;
        let iter = query.query_map([k], |r| {
            Ok((r.get(0)?, Fact {
                rank: r.get(1)?, org: r.get(2)?, work: r.get(3)?,
                qty: r.get(4)?, amount: r.get(5)?,
            }))
        }).map_err(err)?;
        let mut page = Page { key: k, rows: BTreeMap::new() };
        for row in iter {
            let (id, value) = row.map_err(err)?;
            page.rows.insert(id, value);
            check(page.rows.len() <= 256, "local page overflow")?;
        }
        self.store.counters.borrow_mut().rows_read += page.rows.len();
        if let Some(id) = expected {
            page.validate(k)?;
            check(hash(&encode(b'P', &page)?) == id, "local page damaged")?;
        } else {
            check(page.rows.is_empty(), "orphan local rows")?;
        }
        Ok(page)
    }

    fn install_page(&mut self, old: &Page, new: &Page) -> Result<()> {
        let k = old.key;
        let day = (k >> 32) as u32;
        let total = self.days.get_mut(&day).ok_or("missing day index")?;
        let mut c = self.store.counters.borrow_mut();
        c.changed.insert(k);
        c.pages += 1;
        let mut remove = self.db.prepare_cached(
            "DELETE FROM facts WHERE k=?1 AND id=?2",
        ).map_err(err)?;
        let mut insert = self.db.prepare_cached(
            "INSERT INTO facts(k,id,rank,org,work,qty,amount) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        ).map_err(err)?;
        for (id, f) in &old.rows {
            if new.rows.get(id) != Some(f) {
                total.change(f, -1)?;
                c.rows_removed += remove.execute(params![k,id]).map_err(err)?;
            }
        }
        for (id, f) in &new.rows {
            if old.rows.get(id) != Some(f) {
                total.change(f, 1)?;
                c.rows_written += insert.execute(
                    params![k,id,f.rank,f.org,f.work,f.qty,f.amount],
                ).map_err(err)?;
            }
        }
        Ok(())
    }

    fn leaf(&mut self, k: u64, old: Option<&str>, delta: Delta<'_>) -> Result<Option<Hash>> {
        self.store.counters.borrow_mut().visited.insert(k);
        if self.store.typed {
            return parts::stage(self.db, self.store, k, old, delta);
        }
        let before = self.rows(k, old)?;
        let (page, id) = match delta {
            Delta::Receive(None) => (Page { key: k, rows: BTreeMap::new() }, None),
            Delta::Receive(Some(id)) => {
                let page: Page = decode(b'P', &self.store.get(b'P', id)?)?;
                page.validate(k)?;
                (page, Some(id.to_owned()))
            }
            Delta::Publish(Batch::Parts(_)) => return Err("wrong projection".into()),
            Delta::Publish(Batch::Pilot(batch)) => {
                let mut page = before.clone();
                for Edit(key, value) in batch {
                    check(key.leaf() == k, "wrong edit path")?;
                    if let Some(f) = value {
                        page.rows.insert(key.row, f.clone());
                    } else {
                        page.rows.remove(&key.row);
                    }
                }
                if before == page {
                    return Ok(old.map(str::to_owned));
                }
                let id = if page.rows.is_empty() {
                    None
                } else {
                    page.validate(k)?;
                    Some(self.store.put(b'P', &encode(b'P', &page)?)?)
                };
                (page, id)
            }
        };
        self.install_page(&before, &page)?;
        self.store.stop(Fault::MidApply)?;
        Ok(id)
    }

    fn load_node(&self, d: u8, prefix: u64, old: Option<&str>) -> Result<Links> {
        let blob: Option<Vec<u8>> = self.db.query_row(
            "SELECT value FROM nodes WHERE depth=?1 AND prefix=?2",
            params![d,prefix], |r| r.get(0),
        ).optional().map_err(err)?;
        match (old, blob) {
            (None, None) => Ok(Links::new()),
            (Some(id), Some(b)) => {
                self.store.counters.borrow_mut().local_reads += b.len() as u64;
                check(hash(&b) == id, "local branch damaged")?;
                let n: Node = decode(b'N', &b)?;
                n.at(d, prefix)?;
                Ok(n.children)
            }
            _ => Err("inconsistent local branch".into()),
        }
    }

    fn walk(&mut self, d: u8, prefix: u64, old: Option<&str>, delta: Delta<'_>) -> Result<Option<Hash>> {
        let store = self.store;
        self.walk_nodes(d, prefix, old, delta, &mut |bytes| store.put(b'N', &bytes))
    }

    fn walk_nodes(
        &mut self, d: u8, prefix: u64, old: Option<&str>, delta: Delta<'_>,
        put: &mut dyn FnMut(Vec<u8>) -> Result<Hash>,
    ) -> Result<Option<Hash>> {
        if let Delta::Receive(next) = &delta {
            if old == *next {
                return Ok(old.map(str::to_owned));
            }
        }
        if d == 8 {
            return self.leaf(prefix, old, delta);
        }
        let mut links = self.load_node(d, prefix, old)?;
        if !self.store.typed && d == 4 {
            let day = prefix as u32;
            let total = day_total(self.db, day, self.store, old)?;
            self.days.insert(day, total);
        }
        let id = match delta {
            Delta::Publish(mut edits) => {
                while let Some((key, group, rest)) = edits.split(56 - 8 * d) {
                    let next = self.walk_nodes(d + 1, prefix << 8 | u64::from(key),
                        links.get(&key).map(String::as_str), Delta::Publish(group), put)?;
                    if let Some(next) = next {
                        links.insert(key, next);
                    } else {
                        links.remove(&key);
                    }
                    edits = rest;
                }
                if links.is_empty() {
                    None
                } else {
                    let bytes = encode(b'N', &Node { depth: d, prefix, children: links.clone() })?;
                    if old == Some(hash(&bytes).as_str()) {
                        return Ok(old.map(str::to_owned));
                    }
                    Some(put(bytes)?)
                }
            }
            Delta::Receive(next) => {
                let new = if let Some(id) = next {
                    let n: Node = decode(b'N', &self.store.get(b'N', id)?)?;
                    n.at(d, prefix)?;
                    n.children
                } else {
                    Links::new()
                };
                let keys: BTreeSet<_> = links.keys().chain(new.keys()).copied().collect();
                for key in keys {
                    if links.get(&key) != new.get(&key) {
                        self.walk_nodes(d + 1, prefix << 8 | u64::from(key),
                            links.get(&key).map(String::as_str),
                            Delta::Receive(new.get(&key).map(String::as_str)), put)?;
                    }
                }
                links = new;
                next.map(str::to_owned)
            }
        };
        if !self.store.typed && d == 4 {
            let day = prefix as u32;
            let total = self.days.remove(&day).ok_or("missing day index")?;
            if old != id.as_deref() {
                self.index_day(day, total, id.as_deref())?;
            }
        }
        if old == id.as_deref() {
            return Ok(id);
        }
        if id.is_some() {
            let b = encode(b'N', &Node { depth: d, prefix, children: links })?;
            self.db.execute("INSERT OR REPLACE INTO nodes VALUES(?1,?2,?3)",
                            params![d,prefix,b]).map_err(err)?;
            self.store.counters.borrow_mut().local_writes += b.len() as u64;
        } else {
            self.db.execute("DELETE FROM nodes WHERE depth=?1 AND prefix=?2",
                            params![d,prefix]).map_err(err)?;
        }
        self.store.counters.borrow_mut().branches += 1;
        Ok(id)
    }

    fn index_day(&self, day: u32, total: Totals, id: Option<&str>) -> Result<()> {
        self.store.stop(Fault::BeforeIndex)?;
        check((total.rows == 0) == id.is_none(), "day root mismatch")?;
        let mut c = self.store.counters.borrow_mut();
        check(total.rows >= 0 && (0..=total.rows).contains(&total.quantities)
            && (0..=total.rows).contains(&total.amounts), "bad day counts")?;
        if total.rows == 0 {
            check(total == Totals::default(), "nonempty day")?;
            self.db.execute("DELETE FROM days WHERE day=?1", [day]).map_err(err)?;
        } else {
            let b = seal(b'D', &(day, id.ok_or("missing day hash")?, total))?;
            self.db.execute("INSERT OR REPLACE INTO days VALUES(?1,?2)",
                            params![day,b]).map_err(err)?;
            c.local_writes += b.len() as u64;
        }
        c.indexed.insert(day);
        c.day_indexes += 1;
        Ok(())
    }
}

struct Client {
    store: Store,
    db: Connection,
    profile: u64,
}

fn marker(db: &Connection, store: &Store, profile: u64) -> Result<Marker> {
    let blob: Vec<u8> = db.query_row(
        "SELECT marker FROM state WHERE singleton=1 AND length(marker)<=?1",
        [LIMIT], |r| r.get(0),
    ).map_err(err)?;
    store.counters.borrow_mut().local_reads += blob.len() as u64;
    let state: Marker = unseal(store.marker_role(), &blob)?;
    check(state.profile == profile && state.identity == store.identity, "wrong local binding")?;
    if store.records { records::check_base(db)?; }
    if let Some(version) = &state.version {
        version.validate(store.identity)?;
        if store.typed {
            check(state.revision == Some(crate::storage::read_model::revision(db)?),
                  "uncommitted local Storage revision")?;
        }
        let apply = Apply { store, db, days: BTreeMap::new() };
        apply.load_node(0, 0, version.root.as_deref())?;
    }
    Ok(state)
}

fn pending(db: &Connection, store: &Store) -> Result<Option<Intent>> {
    let blob: Option<Vec<u8>> = db.query_row(
        "SELECT pending FROM state WHERE singleton=1 AND coalesce(length(pending),0)<=?1",
        [MAX_INTENT], |r| r.get(0),
    ).map_err(err)?;
    if let Some(b) = blob {
        store.counters.borrow_mut().local_reads += b.len() as u64;
        return unseal(b'J', &b).map(Some);
    }
    Ok(None)
}

fn activate(tx: Transaction<'_>, store: &Store, profile: u64, next: Commit) -> Result<Commit> {
    check(store.tip()? == next, "head changed during apply")?;
    author::finish(&tx,store,profile,&next)?;
    if store.records { records::seal_base(&tx)?; }
    let revision = if store.typed {
        Some(crate::storage::read_model::revision(&tx)?)
    } else {
        None
    };
    let state = Marker { profile, identity: store.identity, version: Some(next.clone()), revision };
    let blob = seal(store.marker_role(), &state)?;
    check(tx.execute("UPDATE state SET marker=?1,pending=NULL WHERE singleton=1",
        [&blob]).map_err(err)? == 1, "lost marker")?;
    store.counters.borrow_mut().local_writes += blob.len() as u64;
    store.stop(Fault::BeforeLocalCommit)?;
    tx.commit().map_err(err)?;
    store.counters.borrow_mut().local_commits += 1;
    store.stop(Fault::AfterLocalCommit)?;
    Ok(next)
}

enum SubmitMode<'a> {
    Serial,
    ManualExcel,
    Startup(&'a dyn Fn(usize, usize)),
}

impl Client {
    #[cfg(test)]
    fn open(store: Store, profile: u64, local: &Path, create: bool) -> Result<Self> {
        check(!store.typed && profile != 0, "invalid pilot profile")?;
        let root = directory(local)?;
        separate(&root, &store.folder)?;
        super::super::check_local_cache(&root)?;
        let file = root.join("projection.db");
        if create {
            check(fs::read_dir(&root).map_err(err)?.next().is_none(), "not a new profile")?;
            OpenOptions::new().create_new(true).write(true).open(&file).map_err(err)?;
        } else {
            drop(open_regular(&file)?);
        }
        let mut db = Connection::open_with_flags(&file, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(err)?;
        db.pragma_update(None, "trusted_schema", false).map_err(err)?;
        db.pragma_update(None, "synchronous", "FULL").map_err(err)?;
        if create {
            let mode: String = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0)).map_err(err)?;
            check(mode == "wal", "WAL unavailable")?;
            let tx = db.transaction().map_err(err)?;
            tx.execute_batch(
                "CREATE TABLE state(singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                   marker BLOB NOT NULL, pending BLOB) STRICT;
                 CREATE TABLE facts(k INTEGER NOT NULL, id INTEGER NOT NULL, rank INTEGER NOT NULL,
                   org INTEGER NOT NULL, work INTEGER NOT NULL, qty INTEGER, amount INTEGER,
                   PRIMARY KEY(k,id)) STRICT, WITHOUT ROWID;
                 CREATE TABLE nodes(depth INTEGER NOT NULL,prefix INTEGER NOT NULL,value BLOB NOT NULL,
                   PRIMARY KEY(depth,prefix)) STRICT, WITHOUT ROWID;
                 CREATE TABLE days(day INTEGER PRIMARY KEY,value BLOB NOT NULL) STRICT;"
            ).map_err(err)?;
            let value = seal(b'M', &Marker { profile, identity: store.identity, version: None, revision: None })?;
            tx.execute("INSERT INTO state VALUES(1,?1,NULL)", [&value]).map_err(err)?;
            store.counters.borrow_mut().local_writes += value.len() as u64;
            tx.commit().map_err(err)?;
        }
        marker(&db, &store, profile)?;
        Ok(Self { store, db, profile })
    }

    fn local(&self) -> Result<Commit> {
        marker(&self.db, &self.store, self.profile)?.version.ok_or_else(|| "not initialized".into())
    }

    #[cfg(test)]
    fn plan(&self, edits: Vec<Edit>) -> Result<Intent> {
        let nonce = self.db.query_row("SELECT randomblob(16)", [], |row| row.get(0)).map_err(err)?;
        Intent::prepare(&self.local()?, nonce, edits)
    }

    #[cfg(test)]
    fn total(&self, day: u32) -> Result<Totals> {
        let tx = self.db.unchecked_transaction().map_err(err)?;
        let mut id = marker(&tx, &self.store, self.profile)?.version.ok_or("not initialized")?.root;
        let apply = Apply { store: &self.store, db: &tx, days: BTreeMap::new() };
        let mut prefix = 0u64;
        for (d, key) in day.to_be_bytes().into_iter().enumerate() {
            let links = apply.load_node(d as u8, prefix, id.as_deref())?;
            id = links.get(&key).cloned();
            prefix = (prefix << 8) | u64::from(key);
        }
        day_total(&tx, day, &self.store, id.as_deref())
    }

    // Explicit repair only. Prove the whole path and day index before replacing
    // a damaged leaf. Never adjust a total from an untrusted old row.
    #[cfg(test)]
    fn repair(&mut self, key: Key) -> Result<bool> {
        key.validate(None)?;
        let store = &self.store;
        let _guard = lock_publication(&store.folder)?;
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
        let base = marker(&tx, store, self.profile)?.version.ok_or("not initialized")?;
        check(store.tip()? == base && pending(&tx, store)?.is_none(), "unsafe repair")?;
        let apply = Apply { store, db: &tx, days: BTreeMap::new() };
        let mut id = base.root.as_deref().ok_or("missing root")?.to_owned();
        let k = key.leaf();
        let mut prefix = 0u64;
        for (d, slot) in k.to_be_bytes().into_iter().enumerate() {
            if d == 4 {
                day_total(&tx, key.day, store, Some(&id))?;
            }
            let mut links = apply.load_node(d as u8, prefix, Some(&id))?;
            id = links.remove(&slot).ok_or("missing reference")?;
            prefix = prefix << 8 | u64::from(slot);
        }
        if apply.rows(k, Some(&id)).is_ok() {
            return Ok(false);
        }
        let page: Page = decode(b'P', &store.get(b'P', &id)?)?;
        page.validate(k)?;
        {
            let mut c = store.counters.borrow_mut();
            c.visited.insert(k);
            c.changed.insert(k);
            c.pages += 1;
            c.rows_removed += tx.execute("DELETE FROM facts WHERE k=?1", [k]).map_err(err)?;
            for (row, f) in page.rows {
                c.rows_written += tx.execute("INSERT INTO facts VALUES(?1,?2,?3,?4,?5,?6,?7)",
                    params![k,row,f.rank,f.org,f.work,f.qty,f.amount]).map_err(err)?;
            }
        }
        apply.rows(k, Some(&id))?;
        activate(tx, store, self.profile, base)?;
        Ok(true)
    }

    fn sync(&mut self) -> Result<Commit> {
        let _guard = lock_publication(&self.store.folder)?;
        self.receive(None)
    }

    // Lock held from head lookup through activation: a reader pins the objects
    // it is about to install, including during concurrent maintenance.
    fn receive(&mut self, confirmed: Option<&str>) -> Result<Commit> {
        let store = &self.store;
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
        let state = marker(&tx, store, self.profile)?;
        author::guard_read(&tx,store,self.profile,confirmed)?;
        let journal = pending(&tx, store)?;
        check(journal.as_ref().map(Intent::id).transpose()?.as_deref() == confirmed, "pending operation")?;
        let tip = store.tip()?;
        let previous = if let Some(base) = &state.version {
            let proof = store.successor(base, &tip)?;
            if let Some(op) = confirmed {
                check(proof.as_deref() == Some(op), "unconfirmed publication")?;
            }
            if proof.is_none() {
                return Ok(tip);
            }
            base.root.as_deref()
        } else {
            check(confirmed.is_none(), "no pending base")?;
            store.counters.borrow_mut().first_imports += 1;
            None
        };
        let mut apply = Apply { db: &tx, store, days: BTreeMap::new() };
        apply.walk(0, 0, previous, Delta::Receive(tip.root.as_deref()))?;
        if store.typed {
            parts::complete(&tx, store, tip.root.as_deref())?;
        }
        activate(tx, store, self.profile, tip)
    }

    fn submit(&mut self, intent: &Intent) -> Result<Commit> {
        self.submit_with_mode(intent, SubmitMode::Serial)
    }

    fn submit_with_mode(&mut self, intent: &Intent, mode: SubmitMode<'_>)
        -> Result<Commit>
    {
        if self.store.durable {
            check(self.store.bootstrap.as_ref()==Some(&intent.id()?) && self.local()?.number==1,"use author journal")?;
        }
        check(self.store.typed != intent.chunks.is_empty(), "wrong batch format")?;
        let _guard = lock_publication(&self.store.folder)?;
        self.store.writable()?;
        let base = self.local()?;
        let tip = self.store.tip()?;
        check(pending(&self.db, &self.store)?.is_none(), "pending operation")?;
        if intent.base != base.id()? || tip != base {
            let original = self.store.commit(&intent.base)?;
            intent.validate(&original)?;
            let receipt = self.store.successor(&original, &tip)?;
            check(receipt == Some(intent.id()?), "stale parent")?;
            return self.receive(None);
        }
        intent.validate(&base)?;
        let bytes = seal(b'J', intent)?;
        check(bytes.len() <= MAX_INTENT, "intent too large")?;
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
        check(marker(&tx, &self.store, self.profile)?.version.as_ref() == Some(&base), "local conflict")?;
        check(tx.execute("UPDATE state SET pending=?1 WHERE singleton=1 AND pending IS NULL",
            [&bytes]).map_err(err)? == 1, "pending conflict")?;
        tx.commit().map_err(err)?;
        self.store.counters.borrow_mut().journal_commits += 1;
        self.store.counters.borrow_mut().local_writes += bytes.len() as u64;
        self.store.stop(Fault::AfterIntent)?;
        self.publish_with_mode(&base, intent, mode)
    }

    #[cfg(test)]
    fn retry(&mut self) -> Result<Commit> {
        check(!self.store.durable,"use confirmed resume")?;
        let _guard = lock_publication(&self.store.folder)?;
        let intent = pending(&self.db, &self.store)?.ok_or("no pending operation")?;
        let base = self.local()?;
        check(self.store.typed != intent.chunks.is_empty(), "wrong pending format")?;
        intent.validate(&base)?;
        let tip = self.store.tip()?;
        if tip == base {
            self.store.writable()?;
            return self.publish(&base, &intent);
        }
        self.receive(Some(&intent.id()?))
    }

    fn publish(&mut self, base: &Commit, intent: &Intent) -> Result<Commit> {
        self.publish_with_mode(base, intent, SubmitMode::Serial)
    }

    fn publish_with_mode(&mut self, base: &Commit, intent: &Intent,
                         mode: SubmitMode<'_>) -> Result<Commit> {
        let store = &self.store;
        // Only the reviewed desktop Excel path can overlap file I/O. Startup,
        // recovery, ordinary edits and small changes keep their serial path.
        let parallel = matches!(mode, SubmitMode::ManualExcel)
            && store.records && intent.chunks.len() >= workbook_files::MIN_CHUNKS;
        let progress = match mode {
            SubmitMode::Startup(callback) => Some(callback),
            _ => None,
        };
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
        if store.records {
            check(marker(&tx,store,self.profile)?.version.as_ref()==Some(base),"changed local parent")?;
        }
        let mut apply = Apply { db: &tx, store, days: BTreeMap::new() };
        let changes = if store.typed {
            Batch::Parts(&intent.chunks)
        } else {
            Batch::Pilot(&intent.edits)
        };
        let root = store.put_objects(b'N', parallel, |put| {
            apply.walk_nodes(0, 0, base.root.as_deref(), Delta::Publish(changes), put)
        })?;
        if store.typed {
            parts::complete(&tx, store, root.as_deref())?;
        }
        if store.records {
            if store.durable && store.bootstrap.is_none() {
                author::check_root(&tx,store,self.profile,intent,root.as_deref())?;
            }
            // Only validated payloads can escape the private transaction.
            store.put_objects(b'P', parallel, |put| {
                parts::publish_checked(put, &intent.chunks, progress)
            })?;
        }
        check(store.tip()? == *base, "stale before publication")?;
        store.writable()?;
        let next = if root == base.root {
            base.clone()
        } else {
            let next = Commit {
                identity: store.identity,
                number: base.number.checked_add(1).ok_or("generation limit")?,
                parent: Some(base.id()?),
                root,
                operation: intent.id()?,
            };
            store.advance(&next)?;
            next
        };
        activate(tx, store, self.profile, next)
    }
}

#[cfg(test)]
#[path = "tests/shared_folder_v2_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/shared_folder_v2_records_tests.rs"]
mod records_tests;

#[cfg(test)]
#[path = "tests/shared_folder_v2_author_tests.rs"]
mod author_tests;
#[cfg(test)]
#[path = "tests/shared_folder_v2_migration_tests.rs"]
mod migration_tests;

#[cfg(test)]
#[path = "tests/shared_live_tests.rs"]
mod live_tests;

#[cfg(test)]
#[path = "tests/shared_runtime_v2_tests.rs"]
mod runtime_tests;
