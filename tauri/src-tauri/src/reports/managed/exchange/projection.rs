//! A bounded root points to independent directories. Only changed directories
//! are read on sync. The local index comes from SQLite metadata, not from
//! decoding the facts of every report.
use super::{
    wire::{decode, Commit, Store, MAX_INDEX},
    Result, Snapshot,
};
use crate::storage::managed::{
    database::{INCOMPATIBLE, MAX_BODY, MAX_REGISTRY},
    digest,
    contributions::{entries, Entry}, document::valid_hash,
    encoded,
    parts::{describe, reconstruct, Descriptions, Manifest, MAX_BLOCK},
    registry::valid_id,
    Registry,
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

type Index = BTreeMap<String, String>;
type Buckets = BTreeMap<u8, Index>;

// Bind the SQLite lookup fields to the same generation as the manifest.
// This also catches a valid but different source or date in the local index
// without scanning unchanged row bodies.
fn document_address(entry: &Entry) -> Result<String> {
    Ok(format!("{}:{}", entry.parts_hash, digest(&encoded(entry, 1024)?)))
}

fn manifest_hash(address: &str) -> Result<&str> {
    let (hash, seal) = address.split_once(':').ok_or(INCOMPATIBLE)?;
    if !valid_hash(hash) || !valid_hash(seal) { return Err(INCOMPATIBLE.into()); }
    Ok(hash)
}

fn bucket(key: &str) -> u8 {
    Sha256::digest(key.as_bytes())[0]
}

pub(super) struct Projection {
    descriptions: Descriptions,
    documents: BTreeMap<String, Entry>,
    index: Buckets,
}

impl Projection {
    pub fn local(db: &Connection, registry: &Registry) -> Result<Self> {
        let descriptions = describe(registry)?;
        let mut documents = BTreeMap::new();
        let mut index = Buckets::new();
        for (key, bytes) in &descriptions {
            index.entry(bucket(key)).or_default().insert(key.clone(), digest(bytes));
        }
        for item in entries(db)? {
            if !valid_id(&item.id) || !valid_hash(&item.parts_hash) {
                return Err(INCOMPATIBLE.into());
            }
            let key = format!("document/{}", item.id);
            registry.view(&item.view)?.definition(item.definition)?;
            registry.source(&item.source)?;
            item.period.validate()?;
            index.entry(bucket(&key)).or_default().insert(key, document_address(&item)?);
            documents.insert(item.id.clone(), item);
        }
        Ok(Self { descriptions, documents, index })
    }

    pub fn verify(&self, commit: &Commit) -> Result<()> {
        if self.index.len() != commit.buckets.len() { return Err(INCOMPATIBLE.into()); }
        for (slot, index) in &self.index {
            if Some(&digest(&encoded(index, MAX_INDEX)?)) != commit.buckets.get(slot) {
                return Err(INCOMPATIBLE.into());
            }
        }
        Ok(())
    }

    pub fn upload(&self, store: &Store, db: &Connection, state: &Snapshot, old: Option<&Self>)
        -> Result<BTreeMap<u8, String>> {
        let mut hashes = BTreeMap::new();
        for (slot, index) in &self.index {
            let prior = old.and_then(|p| p.index.get(slot));
            let bytes = encoded(index, MAX_INDEX)?;
            if prior == Some(index) {
                hashes.insert(*slot, digest(&bytes));
                continue;
            }
            for (key, hash) in index {
                let previous = prior.and_then(|m| m.get(key));
                if previous == Some(hash) { continue; }
                let written = if let Some(id) = key.strip_prefix("document/") {
                    let entry = self.documents.get(id).ok_or(INCOMPATIBLE)?;
                    let doc = entry.load(db, &state.registry)?;
                    let (manifest, parts) = Manifest::split(id, &doc)?;
                    let old_manifest = previous.map(|address| {
                        read_manifest(store, id, manifest_hash(address)?)
                    }).transpose()?;
                    for ((address, reuse), part) in manifest.delta(old_manifest.as_ref()).zip(&parts) {
                        if reuse {
                            store.require_block(address, part.len())?;
                        } else if store.put('b', part)? != address {
                            return Err(INCOMPATIBLE.into());
                        }
                    }
                    if store.put('d', &manifest.bytes()?)? != entry.parts_hash {
                        return Err(INCOMPATIBLE.into());
                    }
                    document_address(entry)?
                } else {
                    store.put('r', self.descriptions.get(key).ok_or(INCOMPATIBLE)?)?
                };
                if &written != hash { return Err(INCOMPATIBLE.into()); }
            }
            hashes.insert(*slot, store.put('i', &bytes)?);
        }
        Ok(hashes)
    }

    pub fn receive(store: &Store, db: &Connection, old: Option<(&Self, &Snapshot)>, tip: &Commit)
        -> Result<Snapshot> {
        let mut descriptions = old.map(|(p,_)| p.descriptions.clone()).unwrap_or_default();
        let mut size: usize = descriptions.values().map(Vec::len).sum();
        let mut changed = Vec::new();
        if let Some((previous, _)) = old {
            if previous.index.keys().any(|k| !tip.buckets.contains_key(k)) {
                return Err(INCOMPATIBLE.into());
            }
        }
        for (slot, hash) in &tip.buckets {
            let prior = old.and_then(|(p,_)| p.index.get(slot));
            if let Some(previous) = prior {
                if digest(&encoded(previous, MAX_INDEX)?) == *hash { continue; }
            }
            let index: Index = decode(&store.get('i', hash, MAX_INDEX)?)?;
            // This version has no deletion of sources or contributions.
            // A shorter document has an explicit shorter list of blocks.
            if index.is_empty() || prior.is_some_and(|m| m.keys().any(|k| !index.contains_key(k))) {
                return Err(INCOMPATIBLE.into());
            }
            for (key, address) in index {
                if key.len() > 80 || bucket(&key) != *slot {
                    return Err(INCOMPATIBLE.into());
                }
                if prior.and_then(|m| m.get(&key)) == Some(&address) { continue; }
                if let Some(id) = key.strip_prefix("document/") {
                    if !valid_id(id) { return Err(INCOMPATIBLE.into()); }
                    manifest_hash(&address)?;
                    changed.push((id.to_owned(), address));
                } else {
                    let bytes = store.get('r', &address, MAX_REGISTRY)?;
                    size -= descriptions.get(&key).map_or(0, Vec::len);
                    size += bytes.len();
                    if size > MAX_REGISTRY * 2 { return Err(INCOMPATIBLE.into()); }
                    descriptions.insert(key, bytes);
                }
            }
        }
        let registry = reconstruct(&descriptions)?;
        if let Some((_, previous)) = old { registry.extends(&previous.registry)?; }
        for (id, address) in changed {
            let manifest = read_manifest(store, &id, manifest_hash(&address)?)?;
            manifest.require_definition(&registry)?;
            let cached = if let Some((projection, previous)) = old {
                projection.documents.get(&id).map(|entry| {
                    let doc = entry.load(db, &previous.registry)?;
                    Manifest::split(&id, &doc)
                }).transpose()?
            } else { None };
            let delta = manifest.delta(cached.as_ref().map(|(prior, _)| prior));
            let mut blocks = Vec::with_capacity(delta.len());
            let mut total = 0usize;
            for (i, (address, reuse)) in delta.enumerate() {
                let bytes = if reuse {
                    let bytes = cached.as_ref().and_then(|(_, parts)| parts.get(i)).ok_or(INCOMPATIBLE)?;
                    store.require_block(address, bytes.len())?;
                    bytes.clone()
                } else {
                    store.get('b', address, MAX_BLOCK)?
                };
                total += bytes.len();
                if total > MAX_BODY + 128 * 1024 { return Err(INCOMPATIBLE.into()); }
                blocks.push(bytes);
            }
            let doc = manifest.assemble(&id, &blocks, &registry)?;
            let entry = Entry::put(db, &id, &doc)?;
            if document_address(&entry)? != address { return Err(INCOMPATIBLE.into()); }
        }
        let result = Snapshot { stamp: tip.stamp.clone(), registry };
        result.save(db)?;
        Self::local(db, &result.registry)?.verify(tip)?;
        Ok(result)
    }
}

fn read_manifest(store: &Store, id: &str, hash: &str) -> Result<Manifest> {
    let manifest: Manifest = decode(&store.get('d', hash, 64 * 1024)?)?;
    manifest.validate(id)?;
    Ok(manifest)
}
