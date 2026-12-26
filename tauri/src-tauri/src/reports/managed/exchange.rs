//! Local, isolated publisher and clients. No IPC accepts a grant or transport
//! path. These checks constrain operations and do not confer filesystem rights.
mod projection;
mod wire;

use super::{
    database::{build_file, initialize, snapshot, verify_schema, INCOMPATIBLE, STALE},
    digest, contributions::Entry, document::{valid_hash, Document}, encoded, err, registry::{id, valid_id},
    Catalog, Edit, Registry, Result, Snapshot, Stamp,
};
use projection::Projection;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use std::path::Path;
use wire::{Commit, Store};

pub(super) const HEAD: &str = "analiz-generation-managed-head.snapshot";
const PENDING: &str = "Нужно проверить результат предыдущей записи. Обновите общую копию.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Grant {
    Reader,
    Editor,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    None,
    Published,
    NotPublished,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct Io {
    pub sent: usize,
    pub received: usize,
    pub local_writes: usize,
    pub outgoing: u64,
    pub incoming: u64,
    pub meta_in: u64,
    pub meta_out: u64,
    pub verified: u64,
    /// File type and length checks for unchanged blocks of a replaced document.
    pub reuse_checks: usize,
}

#[derive(Debug, Serialize)]
pub struct Update {
    pub state: Snapshot,
    pub outcome: Outcome,
    pub io: Io,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fail {
    AfterIntent,
    BeforeHead,
    AfterHead,
    BeforeLocalCommit,
}

pub struct Client {
    local: Catalog,
    store: Store,
    grant: Grant,
    #[cfg(test)]
    failure: std::cell::Cell<Option<Fail>>,
    #[cfg(test)]
    exit_on_failure: bool,
}

fn seal(stamp: &Stamp, generation: &str) -> Result<String> {
    Ok(digest(&encoded(&(stamp, generation), 512)?))
}

fn mark(db: &Connection, commit: &Commit) -> Result<()> {
    let hash = commit.hash()?;
    let proof = seal(&commit.stamp, &hash)?;
    db.execute(
        "INSERT INTO replica VALUES (1,?1,?2) ON CONFLICT(slot) DO UPDATE
         SET generation=excluded.generation,seal=excluded.seal",
        params![hash,proof],
    ).map_err(err)?;
    Ok(())
}

fn base(store: &Store, db: &Connection, state: &Snapshot) -> Result<Commit> {
    let (hash, proof): (String,String) = db.query_row(
        "SELECT generation,seal FROM replica WHERE slot=1 AND length(generation)=64 AND length(seal)=64",
        [], |r| Ok((r.get(0)?,r.get(1)?)),
    ).map_err(|_| INCOMPATIBLE)?;
    if seal(&state.stamp, &hash)? != proof { return Err(INCOMPATIBLE.into()); }
    let pinned = store.commit(&hash)?;
    state.stamp.check(&pinned.stamp)?;
    Ok(pinned)
}

fn operation(parent: &str, nonce: &str, request: &str) -> Result<String> {
    if !valid_hash(parent) || !valid_id(nonce) || !valid_hash(request) {
        return Err(INCOMPATIBLE.into());
    }
    Ok(digest(&encoded(&(parent, nonce, request), 512)?))
}

fn pending(db: &Connection, pinned: &Commit) -> Result<Option<String>> {
    let item: Option<(String, String, String, String)> = db.query_row(
        "SELECT base,nonce,request,checksum FROM pending WHERE slot=1",
        [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    ).optional().map_err(err)?;
    let Some((parent, nonce, request, checksum)) = item else { return Ok(None) };
    if parent != pinned.hash()? || operation(&parent, &nonce, &request)? != checksum {
        return Err(INCOMPATIBLE.into());
    }
    Ok(Some(checksum))
}

pub(super) enum Change {
    None,
    Registry(Registry),
    Contribution(String, Document),
}

impl Change {
    fn request(&self) -> Result<String> {
        match self {
            Self::Registry(r) => Ok(digest(&encoded(r, super::database::MAX_REGISTRY)?)),
            Self::Contribution(key, doc) => Ok(digest(&encoded(&(key, digest(&doc.bytes()?)), 512)?)),
            Self::None => Err(INCOMPATIBLE.into()),
        }
    }

    pub(super) fn apply(self, db: &Connection, state: &Snapshot) -> Result<Snapshot> {
        match self {
            Self::Registry(new) => state.next(db, new),
            Self::Contribution(key, doc) => {
                Entry::put(db, &key, &doc)?;
                state.next(db, state.registry.clone())
            }
            Self::None => Ok(state.clone()),
        }
    }
}

impl Client {
    fn attach(local: Catalog, store: Store, grant: Grant) -> Self {
        Self {
            local, store, grant,
            #[cfg(test)]
            failure: std::cell::Cell::new(None),
            #[cfg(test)]
            exit_on_failure: false,
        }
    }

    fn stop(&self, _point: Fail) -> Result<()> {
        #[cfg(test)]
        if self.failure.get() == Some(_point) {
            if self.exit_on_failure {
                self.local.db.cache_flush().map_err(err)?;
                eprintln!("injected process exit after SQLite page flush at {_point:?}");
                std::process::exit(75);
            }
            self.failure.set(None);
            return Err(format!("injected {_point:?}"));
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn fail(&self, point: Fail) {
        self.failure.set(Some(point));
    }

    #[cfg(test)]
    pub(super) fn crash(&mut self, point: Fail) {
        self.fail(point);
        self.exit_on_failure = true;
    }

    pub fn create(folder: &Path, cache: &Path, divisions: [String;4]) -> Result<Self> {
        Self::start(folder, cache, |db| {
            initialize(db)?;
            let stamp = Stamp { database: id(db)?, epoch: id(db)?, revision: 0, head: id(db)? };
            Snapshot { stamp, registry: Registry::new(db, divisions)? }.save(db)
        })
    }

    /// An explicit, full check for reserve creation only. Never part of a
    /// normal open, change or sync. Reconstruct independently of local blocks.
    pub fn backup(&self, destination: &Path, expected: &Stamp) -> Result<super::Receipt> {
        if self.grant != Grant::Editor { return Err("Недостаточно прав для создания резерва.".into()); }
        self.store.require_separate(destination)?;
        let _lock = self.store.lock()?;
        let tip = self.store.tip()?;
        tip.stamp.check(expected)?;
        let local = self.snapshot()?;
        if base(&self.store, &self.local.db, &local)? != tip { return Err(STALE.into()); }
        if pending(&self.local.db, &tip)?.is_some() { return Err(PENDING.into()); }
        Projection::local(&self.local.db, &local.registry)?.verify(&tip)?;
        let directory = super::database::local_parent(destination)?;
        let scratch = tempfile::NamedTempFile::new_in(directory).map_err(err)?;
        let check = Connection::open(scratch.path()).map_err(err)?;
        super::database::configure(&check)?;
        initialize(&check)?;
        let tx = check.unchecked_transaction().map_err(err)?;
        let remote = Projection::receive(&self.store, &tx, None, &tip)?;
        if remote != local || super::recovery::audit(&tx)?.0 != remote {
            return Err(INCOMPATIBLE.into());
        }
        tx.rollback().map_err(err)?;
        if self.store.tip()? != tip { return Err(STALE.into()); }
        self.local.backup(destination, expected)
    }

    /// Restore to an empty publication and a new local projection only.
    /// Catalog::restore_into changes the epoch before the first publication.
    pub fn restore(path: &Path, receipt: &super::Receipt, folder: &Path, cache: &Path) -> Result<Self> {
        Self::start(folder, cache, |db| Catalog::restore_into(path, receipt, db))
    }

    fn start(folder: &Path, cache: &Path, make: impl FnOnce(&mut Connection) -> Result<()>) -> Result<Self> {
        let mut prepared = None;
        build_file(cache, |db| {
            make(db)?;
            let state = snapshot(db)?;
            let (store, _lock) = Store::prepare(folder, cache, &state.stamp)?;
            let index = Projection::local(db, &state.registry)?;
            let buckets = index.upload(&store, db, &state, None)?;
            let commit = Commit {
                operation: digest(&encoded(&state.stamp, 512)?),
                stamp: state.stamp, previous: None, buckets,
            };
            store.advance(&commit)?;
            mark(db, &commit)?;
            prepared = Some(store);
            Ok(())
        })?;
        Ok(Self::attach(Catalog::open(cache)?, prepared.ok_or(INCOMPATIBLE)?, Grant::Editor))
    }

    pub fn open(folder: &Path, cache: &Path, grant: Grant) -> Result<Self> {
        let store = Store::existing(folder, cache)?;
        let _lock = store.lock()?;
        let tip = store.tip()?;
        if !cache.try_exists().map_err(err)? {
            build_file(cache, |db| {
                initialize(db)?;
                Projection::receive(&store, db, None, &tip)?;
                mark(db, &tip)?;
                store.record_local_write();
                Ok(())
            })?;
        }
        let local = Catalog::open(cache)?;
        let state = local.snapshot()?;
        let pinned = base(&store, &local.db, &state)?;
        store.successor(&pinned, &tip)?;
        pending(&local.db, &pinned)?;
        Ok(Self::attach(local, store, grant))
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        self.local.snapshot()
    }

    pub fn io(&self) -> Io {
        self.store.counters()
    }

    pub fn sync(&mut self) -> Result<Update> {
        self.store.reset_counters();
        let _lock = self.store.lock()?;
        let tip = self.store.tip()?;
        let db = &self.local.db;
        let tx = db.unchecked_transaction().map_err(err)?;
        verify_schema(&tx)?;
        let state = snapshot(&tx)?;
        let pinned = base(&self.store, &tx, &state)?;
        let successor = self.store.successor(&pinned, &tip)?;
        let outcome = match pending(&tx, &pinned)? {
            None => Outcome::None,
            Some(op) if Some(&op) == successor.as_ref() => Outcome::Published,
            Some(_) => Outcome::NotPublished,
        };
        let next = if pinned == tip {
            state
        } else {
            let old = Projection::local(&tx, &state.registry)?;
            old.verify(&pinned)?;
            let received = Projection::receive(&self.store, &tx, Some((&old, &state)), &tip)?;
            mark(&tx, &tip)?;
            received
        };
        if outcome != Outcome::None {
            tx.execute("DELETE FROM pending WHERE slot=1", []).map_err(err)?;
        }
        if pinned != tip || outcome != Outcome::None {
            self.stop(Fail::BeforeLocalCommit)?;
            self.store.record_local_write();
        }
        tx.commit().map_err(err)?;
        Ok(Update { state: next, outcome, io: self.io() })
    }


    pub fn edit(&mut self, expected: &Stamp, command: Edit) -> Result<Update> {
        self.change(expected, |db, state| {
            let edited = state.registry.edited(db, command)?;
            Ok(if edited == state.registry { Change::None } else { Change::Registry(edited) })
        })
    }

    // Keep this guard until a staged file has become visible. A second
    // client may have advanced the store without refreshing this cache.
    pub(super) fn guard_output(&self, expected: &Stamp) -> Result<std::fs::File> {
        let guard = self.store.lock()?;
        let db = &self.local.db;
        let state = snapshot(db)?;
        state.stamp.check(expected)?;
        let pinned = base(&self.store, db, &state)?;
        if pinned != self.store.tip()? || pending(db, &pinned)?.is_some() {
            return Err(STALE.into());
        }
        Ok(guard)
    }

    pub(super) fn require_import(&self) -> Result<()> {
        if self.grant != Grant::Editor {
            return Err("Импорт недоступен в режиме чтения.".into());
        }
        Ok(())
    }

    pub(super) fn ticket(&self) -> Result<String> {
        id(&self.local.db)
    }

    pub(super) fn catalog(&self) -> &Catalog {
        &self.local
    }

    pub(super) fn change(&mut self, expected: &Stamp,
        plan: impl FnOnce(&Connection, &Snapshot) -> Result<Change>) -> Result<Update> {
        if self.grant != Grant::Editor {
            return Err("У вас есть доступ только для чтения.".into());
        }
        self.store.reset_counters();
        let _lock = self.store.lock()?;
        let begin = || rusqlite::Transaction::new_unchecked(
            &self.local.db, TransactionBehavior::Immediate,
        ).map_err(err);
        let tx = begin()?;
        verify_schema(&tx)?;
        let state = snapshot(&tx)?;
        state.stamp.check(expected)?;
        let pinned = base(&self.store, &tx, &state)?;
        if pending(&tx, &pinned)?.is_some() { return Err(PENDING.into()); }
        if self.store.tip()? != pinned { return Err(STALE.into()); }
        let change = plan(&tx, &state)?;
        if matches!(change, Change::None) {
            tx.commit().map_err(err)?;
            return Ok(Update { state, outcome: Outcome::None, io: self.io() });
        }
        let prior = Projection::local(&tx, &state.registry)?;
        prior.verify(&pinned)?;
        let parent = pinned.hash()?;
        let nonce = id(&tx)?;
        let request = change.request()?;
        let op = operation(&parent, &nonce, &request)?;
        tx.execute("INSERT INTO pending VALUES(1,?1,?2,?3,?4)",
            params![parent,nonce,request,op]).map_err(err)?;
        tx.commit().map_err(err)?;
        self.store.record_local_write();
        self.stop(Fail::AfterIntent)?;

        // From this point, every error leaves a durable intent. Only sync can
        // resolve it. Do not guess at success, auto-retry or roll back the head.
        let tx = begin()?;
        verify_schema(&tx)?;
        snapshot(&tx)?.stamp.check(expected)?;
        if pending(&tx, &pinned)?.as_ref() != Some(&op) { return Err(PENDING.into()); }
        let next = change.apply(&tx, &state)?;
        let projection = Projection::local(&tx, &next.registry)?;
        let buckets = projection.upload(&self.store, &tx, &next, Some(&prior))?;
        let target = Commit {
            stamp: next.stamp.clone(), previous: Some(parent), operation: op, buckets,
        };
        self.stop(Fail::BeforeHead)?;
        self.store.advance(&target)?;
        self.stop(Fail::AfterHead)?;
        mark(&tx, &target)?;
        tx.execute("DELETE FROM pending WHERE slot=1", []).map_err(err)?;
        self.stop(Fail::BeforeLocalCommit)?;
        tx.commit().map_err(err)?;
        self.store.record_local_write();
        Ok(Update { state: next, outcome: Outcome::Published, io: self.io() })
    }
}
