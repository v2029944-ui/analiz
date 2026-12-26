//! Semantic addresses, independent of menu order and the size of a neighbour.
//! Registry descriptions, version bodies and document fragments travel separately.
use super::{
    database::{INCOMPATIBLE, MAX_BODY, MAX_REGISTRY},
    digest, document::{valid_hash, Document, Row}, encoded, registry::valid_id,
    Binding, Profile, Registry, Result, View,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::BTreeMap;

pub(super) type Descriptions = BTreeMap<String, Vec<u8>>;
pub(super) const BLOCK_ROWS: usize = 32;
pub(super) const MAX_BLOCK: usize = 3 * 1024 * 1024;

fn add<T: Serialize + ?Sized>(parts: &mut Descriptions, key: String, value: &T) -> Result<()> {
    let bytes = encoded(&value, MAX_REGISTRY)?;
    if parts.insert(key, bytes).is_some() {
        return Err(INCOMPATIBLE.into());
    }
    Ok(())
}

pub(super) fn describe(registry: &Registry) -> Result<Descriptions> {
    let mut parts = Descriptions::new();
    let mut order = Vec::new();
    for division in &registry.divisions {
        order.push(&division.id);
        add(&mut parts, format!("division/{}", division.id), division)?;
    }
    add(&mut parts, "divisions".into(), &order)?;
    order.clear();
    for source in &registry.sources {
        order.push(&source.id);
        add(&mut parts, format!("source/{}", source.id), source)?;
    }
    add(&mut parts, "sources".into(), &order)?;
    order.clear();
    for view in &registry.views {
        order.push(&view.id);
        let mut info = view.clone();
        info.versions.clear();
        add(&mut parts, format!("view/{}", view.id), &info)?;
        for (i, definition) in view.versions.iter().enumerate() {
            add(&mut parts, format!("definition/{}/{}", view.id, i + 1), definition)?;
        }
    }
    add(&mut parts, "views".into(), &order)?;
    order.clear();
    for profile in &registry.profiles {
        order.push(&profile.id);
        let mut info = profile.clone();
        info.versions.clear();
        add(&mut parts, format!("profile/{}", profile.id), &info)?;
        for (i, mapping) in profile.versions.iter().enumerate() {
            add(&mut parts, format!("mapping/{}/{}", profile.id, i + 1), mapping)?;
        }
    }
    add(&mut parts, "profiles".into(), &order)?;
    Ok(parts)
}

fn read<T: DeserializeOwned>(parts: &Descriptions, key: &str) -> Result<T> {
    let bytes = parts.get(key).ok_or(INCOMPATIBLE)?;
    serde_json::from_slice(bytes).map_err(|_| INCOMPATIBLE.into())
}

fn versions<T: DeserializeOwned>(parts: &Descriptions, prefix: &str, id: &str) -> Result<Vec<T>> {
    let mut items = Vec::new();
    for number in 1..=parts.len() {
        let key = format!("{prefix}/{id}/{number}");
        if !parts.contains_key(&key) { break; }
        items.push(read(parts, &key)?);
    }
    Ok(items)
}

pub(super) fn reconstruct(parts: &Descriptions) -> Result<Registry> {
    let mut divisions = Vec::new();
    for id in read::<[String; 4]>(parts, "divisions")? {
        divisions.push(read(parts, &format!("division/{id}"))?);
    }
    let mut sources = Vec::new();
    for id in read::<Vec<String>>(parts, "sources")? {
        sources.push(read(parts, &format!("source/{id}"))?);
    }
    let mut views = Vec::new();
    for id in read::<Vec<String>>(parts, "views")? {
        let mut view: View = read(parts, &format!("view/{id}"))?;
        view.versions = versions(parts, "definition", &id)?;
        views.push(view);
    }
    let mut profiles = Vec::new();
    for id in read::<Vec<String>>(parts, "profiles")? {
        let mut profile: Profile = read(parts, &format!("profile/{id}"))?;
        profile.versions = versions(parts, "mapping", &id)?;
        profiles.push(profile);
    }
    let registry = Registry {
        divisions: divisions.try_into().map_err(|_| INCOMPATIBLE)?,
        sources,
        views,
        profiles,
    };
    registry.validate()?;
    // Also rejects surplus objects, holes, alias keys and non-canonical bodies.
    if describe(&registry)? != *parts { return Err(INCOMPATIBLE.into()); }
    Ok(registry)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Block {
    document: String,
    ordinal: usize,
    rows: Vec<Row>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub id: String,
    pub binding: Binding,
    pub file_hash: String,
    pub fact_hash: String,
    pub content: String,
    /// This length and the exact ordered list replace the full previous list.
    /// A shorter list discards the tail, including cached blocks.
    pub length: usize,
    pub blocks: Vec<String>,
}

impl Manifest {
    pub fn split(id: &str, doc: &Document) -> Result<(Self, Vec<Vec<u8>>)> {
        let mut parts = Vec::new();
        let mut blocks = Vec::new();
        for (ordinal, rows) in doc.rows.chunks(BLOCK_ROWS).enumerate() {
            let block = Block { document: id.into(), ordinal, rows: rows.to_vec() };
            let bytes = encoded(&block, MAX_BLOCK)?;
            blocks.push(digest(&bytes));
            parts.push(bytes);
        }
        let manifest = Self {
            id: id.into(),
            binding: doc.binding.clone(),
            file_hash: doc.file_hash.clone(),
            fact_hash: doc.fact_hash.clone(),
            content: digest(&doc.bytes()?),
            length: doc.rows.len(),
            blocks,
        };
        manifest.validate(id)?;
        Ok((manifest, parts))
    }

    pub fn validate(&self, id: &str) -> Result<()> {
        if !valid_id(id) || self.id != id || !(1..=10_000).contains(&self.length)
            || self.blocks.len() != self.length.div_ceil(BLOCK_ROWS)
            || !self.blocks.iter().all(|address| valid_hash(address))
            || !valid_hash(&self.content) || !valid_hash(&self.file_hash) || !valid_hash(&self.fact_hash) {
            return Err(INCOMPATIBLE.into());
        }
        Ok(())
    }

    pub fn require_definition(&self, registry: &Registry) -> Result<()> {
        self.binding.resolve(registry, false).map(|_| ())
    }

    /// Both directions use the same ordered delta. Never reuse the tail
    /// of a longer previous revision or a block from a different ordinal.
    pub fn delta<'a>(&'a self, prior: Option<&'a Self>)
        -> impl ExactSizeIterator<Item = (&'a str, bool)> + 'a {
        self.blocks.iter().enumerate().map(move |(i, address)| {
            let unchanged = prior.and_then(|p| p.blocks.get(i)) == Some(address);
            (address.as_str(), unchanged)
        })
    }

    pub fn bytes(&self) -> Result<Vec<u8>> {
        encoded(self, 64 * 1024)
    }

    pub fn assemble(&self, id: &str, parts: &[Vec<u8>], registry: &Registry) -> Result<Document> {
        self.validate(id)?;
        self.require_definition(registry)?;
        if parts.len() != self.blocks.len() { return Err(INCOMPATIBLE.into()); }
        let mut rows = Vec::with_capacity(self.length);
        let mut total = 0;
        for (i, part) in parts.iter().enumerate() {
            total += part.len();
            if total > MAX_BODY + 128 * 1024 || part.len() > MAX_BLOCK || digest(part) != self.blocks[i] {
                return Err(INCOMPATIBLE.into());
            }
            let block: Block = serde_json::from_slice(part).map_err(|_| INCOMPATIBLE)?;
            if block.document != id || block.ordinal != i
                || block.rows.len() != (self.length - rows.len()).min(BLOCK_ROWS) {
                return Err(INCOMPATIBLE.into());
            }
            rows.extend(block.rows);
        }
        let doc = Document {
            binding: self.binding.clone(), file_hash: self.file_hash.clone(), fact_hash: self.fact_hash.clone(), rows,
        };
        let body = doc.bytes()?;
        if digest(&body) != self.content { return Err(INCOMPATIBLE.into()); }
        Document::checked(&body, registry)
    }
}
