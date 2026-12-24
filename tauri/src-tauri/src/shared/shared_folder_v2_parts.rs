//! F-32 projection of the fragment protocol. The source is an offline, private
//! checkout. The published format never includes an SQLite database or filenames.
use super::*;
use crate::storage::{labels, report_parts, valid_date};
use std::collections::VecDeque;

#[path = "shared_folder_v2_records.rs"]
pub(super) mod records;

#[path = "shared_folder_v2_author.rs"]
pub(super) mod author;

const WIDTH: u32 = 64;
const HEADER: u64 = 0;
const VALUES: u64 = 1 << 24;
const ORDER: u64 = 2 << 24;
const QUALITY: u64 = 3 << 24;
// JSON may expand a control character into six bytes.
const QUALITY_BLOCK: usize = LIMIT / 8;
const SLOT: u64 = 1 << 28;

#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
pub(super) struct Operations {
    pub source_rows: u64,
    pub source_document_rows: u64,
    pub source_documents: u64,
    pub compared_rows: u64,
    pub local_leaf_bytes: u64,
    pub part_rows: u64,
    pub document_rows: u64,
    pub json_bytes: u64,
    pub index_examined: u64,
    pub index_writes: u64,
    pub documents: u64,
    pub documents_removed: u64,
    pub changes: u64,
    pub full_checks: u64,
}

impl Operations {
    pub(super) fn empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Source {
    id: String,
    slot: u8,
    name: String,
    key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Catalog {
    sources: Vec<Source>,
    settings: Option<String>,
    revision: i64,
    generation: String,
    metric_revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Header {
    date: String,
    source: String,
    file: [u8; 32],
    content: [u8; 32],
    coverage: Vec<String>,
    issues: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quality_hash: Option<Hash>,
    next: u32,
}

// JSON integer bit patterns round-trip all finite SQLite REAL values exactly,
// even without serde_json's optional float_roundtrip feature.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Row {
    org: String,
    work: String,
    count: Option<u64>,
    amount: Option<u64>,
}

impl Row {
    fn view(&self) -> report_parts::PartRow<'_> {
        report_parts::PartRow {
            organization: &self.org, work: &self.work,
            count: self.count.map(f64::from_bits), amount: self.amount.map(f64::from_bits),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Item {
    Record(records::Fragment),
    Revision(i64),
    Source(Source),
    Settings(Option<String>),
    ImportGeneration(String),
    MetricRevision(i64),
    Day(String, String),
    Part(Header),
    Quality(String),
    Values(BTreeMap<u32, Row>),
    ValueBlock(String),
    Order(BTreeMap<u32, Option<u32>>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Change(pub(super) u64, Option<Item>);

fn day(date: &str) -> Result<u64> {
    check(valid_date(date) && !date.starts_with("0000-"), "bad date")?;
    let number = date.replace('-', "").parse::<u32>().map_err(err)?;
    Ok(u64::from(number) << 32)
}

fn date(k: u64) -> Result<String> {
    let x = k >> 32;
    let s = format!("{:04}-{:02}-{:02}", x / 10000, x / 100 % 100, x % 100);
    check(day(&s)? == x << 32, "invalid address date")?;
    Ok(s)
}

fn slot(k: u64) -> u8 {
    ((k >> 28) & 15) as u8
}

fn address(d: &str, s: u8) -> Result<u64> {
    check((1..=2).contains(&s), "bad slot")?;
    Ok(day(d)? | (u64::from(s) * SLOT))
}

fn safe_text(s: &str) -> Result<()> {
    labels::label(s)?;
    let folded = s.to_lowercase();
    check(!s.trim().is_empty() && !s.chars().any(char::is_control)
        && !["\\", ":/", "://", ".xls", ".csv", ".pdf", "token=", "password=", "bearer "]
            .iter().any(|p| folded.contains(p)) && !s.starts_with('/'), "unsafe label")
}

// Old fragments don't carry a writer version. Keep both Preview 12
// validation contracts for their original domain, including wrapped labels.
// Only a literal backslash proves that this is outside that domain.
fn stored_work(s: &str, previous: fn(&str) -> Result<()>) -> Result<()> {
    if s.contains('\\') { return check_import_work(s); }
    const BREAKS: [char; 3] = ['\r', '\n', '\t'];
    if !s.contains(BREAKS) { return previous(s); }
    labels::label(s)?;
    check(!s.split(BREAKS).any(|line| line.trim_start().starts_with('/')), "unsafe label")?;
    previous(&s.replace(BREAKS, " "))
}

// Work descriptions are typed data. The views below are only for inspection:
// the original bytes (including whitespace and separator direction) are stored.
fn work_path(line: &str) -> bool {
    let line = line.trim();
    if line.starts_with('/') || line.contains(":/") {
        return true;
    }
    if line.contains('/') && line.split('/').any(|part| matches!(part.trim(), "." | ".." | "~")) {
        return true;
    }
    // Roots after a delimiter, embedded parent traversals and drive-relative
    // paths. A spaced separator in "монтаж / демонтаж" is punctuation.
    for token in line.split(|c: char| c.is_whitespace() || "\"'()[]{}<>,;=".contains(c)) {
        if token.starts_with('/') && token[1..].contains('/')
            || token.starts_with("./") || token.starts_with("../") || token.starts_with("~/")
            || token.starts_with('%') && token.contains("%/")
            || token.starts_with('$') && token.contains('/')
            || token.as_bytes().get(1) == Some(&b':')
                && token.as_bytes()[0].is_ascii_alphabetic() && token.len() > 2
        {
            return true;
        }
    }
    false
}

fn organizations(meta: &Catalog) -> Result<[String; 4]> {
    let settings: serde_json::Value = match &meta.settings {
        Some(s) => serde_json::from_str(s).map_err(err)?,
        None => crate::storage::default_settings(),
    };
    let names: [String; 4] = serde_json::from_value(settings["orgNames"].clone()).map_err(err)?;
    check(settings == serde_json::json!({"orgNames":names,"groups":[],"catalog":[]}),
          "unsupported settings")?;
    for s in &names {
        safe_text(s)?;
    }
    check(names.iter().map(|s| labels::unified_normalized(s)).collect::<BTreeSet<_>>().len() == 4,
          "ambiguous organization")?;
    Ok(names)
}

fn check_catalog(meta: &Catalog) -> Result<()> {
    check(meta.sources.len() == 2 && meta.revision >= 0 && valid_hash(&meta.generation)
        && meta.metric_revision >= 0, "invalid catalog")?;
    organizations(meta)?;
    for (i, s) in meta.sources.iter().enumerate() {
        safe_text(&s.name)?;
        check(s.slot as usize == i+1 && s.id.len() == 32 && s.id.bytes().all(|b| b.is_ascii_hexdigit())
            && !s.key.is_empty() && labels::unified_normalized(&s.name) == s.key, "invalid source")?;
    }
    check(meta.sources[0].id != meta.sources[1].id && meta.sources[0].key != meta.sources[1].key,
          "duplicate source")
}

fn check_quality(text: &str) -> Result<()> {
    check(text.len() <= report_parts::MAX_PART_QUALITY_BYTES, "oversize part diagnostics")?;
    let list: Vec<serde_json::Value> = serde_json::from_str(text).map_err(err)?;
    for issue in list {
        let fields = issue.as_object().ok_or("quality object")?;
        for (name, value) in fields {
            match name.as_str() {
                "kind" | "scope" | "organization" | "date" | "work_cell" | "count_cell"
                | "amount_cell" | "reason" => {
                    if !value.is_null() {
                        safe_text(value.as_str().ok_or("invalid issue text")?)?;
                    }
                }
                "sequence" | "source_issue_sequence" | "source_row" | "expected_count"
                | "expected_amount" | "actual_count" | "actual_amount" => {
                    check(value.is_null() || value.is_number(), "invalid issue number")?;
                }
                "skipped" => check(value.is_null() || value.is_boolean(), "invalid issue flag")?,
                _ => return Err("unsupported issue field".into()),
            }
        }
    }
    Ok(())
}

// The review and the fragment encoder must agree on what can be published.
// Preserve the text verbatim, including permitted Excel line breaks.
pub(in crate::storage) fn check_import_work(work: &str) -> Result<()> {
    labels::label(work).map_err(|_| "work-length")?;
    check(!work.trim().is_empty(), "work-empty")?;
    const BREAKS: [char; 3] = ['\r', '\n', '\t'];
    check(!work.chars().any(|c| c.is_control() && !BREAKS.contains(&c)), "work-control")?;
    let lower = work.to_lowercase();
    // Normalize only the inspection view. Check line starts separately so a
    // wrapped absolute path cannot turn into an ordinary mid-label slash.
    let view = lower.replace('\\', "/");
    check(!["://", "www.", "mailto:", "file:", "data:", "javascript:"]
        .iter().any(|p| view.contains(p)), "work-link")?;
    check(!lower.split(BREAKS).any(|line| line.split_whitespace().any(|s| s.starts_with('\\') && s.len() > 1))
        && !view.split(BREAKS).any(work_path)
        && ![".xls", ".csv", ".pdf", ".json", ".zip", ".txt", ".db", ".sqlite"]
            .iter().any(|p| view.contains(p)), "work-path")?;
    let credential = ["secret", "api-key", "apikey", "пароль", "токен"].iter().any(|key|
        lower.match_indices(*key).any(|(pos, _)| lower[pos + key.len()..].trim_start().starts_with(['=', ':'])));
    check(!credential && !["password", "bearer", "token", "api_key"]
        .iter().any(|p| lower.contains(p)), "work-secret")?;
    Ok(())
}

pub(in crate::storage) fn check_import_header(names: &[&str], issues: &str) -> Result<()> {
    for name in names {
        safe_text(name).map_err(|_| "XLSX-ORG")?;
    }
    if issues != "[]" {
        check_quality(issues).map_err(|_| "XLSX-QUALITY")?;
    }
    Ok(())
}

fn check_item(k: u64, item: &Item) -> Result<()> {
    if k >= records::BASE { return records::check_leaf(k, item); }
    if k < 6 {
        return check(match (k,item) {
            (0,Item::Revision(n)) | (5,Item::MetricRevision(n)) => *n >= 0,
            (1 | 2,Item::Source(s)) => s.slot as u64 == k,
            (3,Item::Settings(_)) => true,
            (4,Item::ImportGeneration(value)) => valid_hash(value),
            _ => false,
        }, "misplaced metadata");
    }
    let d = date(k)?;
    if let Item::Day(value, id) = item {
        let suffix = id.strip_prefix("composed-").ok_or("unsupported report id")?;
        return check(k == day(&d)? && *value == d && suffix.len() == 32
            && suffix.bytes().all(|c| c.is_ascii_hexdigit()), "bad day identity");
    }
    let base = address(&d, slot(k))?;
    let valid_id = |id: &u32, role| *id > 0 && base | role | u64::from(*id / WIDTH) == k;
    match item {
        Item::Part(h) => {
            check(k == base && h.date == d && h.next > 0 && !h.coverage.is_empty()
                && h.coverage.windows(2).all(|p| p[0] < p[1]), "bad part")?;
            for name in &h.coverage {
                safe_text(name)?;
            }
            if let Some(issues) = &h.issues {
                check_quality(issues)?;
            }
            if let Some(digest) = &h.quality_hash {
                check(h.issues.is_none() && valid_hash(digest), "invalid quality reference")?;
            }
        }
        Item::Quality(text) => {
            let limit = report_parts::MAX_PART_QUALITY_BYTES.div_ceil(QUALITY_BLOCK - 3);
            check(((base | QUALITY)..(base | QUALITY) + limit as u64).contains(&k)
                && !text.is_empty() && text.len() <= QUALITY_BLOCK, "invalid quality block")?;
        }
        Item::ValueBlock(text) => {
            check(((base | OVERFLOW)..base + SLOT).contains(&k)
                && !text.is_empty() && text.len() <= BLOCK_BYTES, "invalid value block")?;
        }
        Item::Values(rows) => {
            check(!rows.is_empty() && rows.keys().all(|id| valid_id(id, VALUES)), "bad rows")?;
            let mut prior: Option<&Row> = None;
            for r in rows.values() {
                if prior.is_none_or(|p| p.org != r.org) { safe_text(&r.org)?; }
                if prior.is_none_or(|p| p.work != r.work) { stored_work(&r.work, safe_text)?; }
                prior = Some(r);
                let row = r.view();
                check(row.count.is_none_or(f64::is_finite) && row.amount.is_none_or(f64::is_finite)
                    && (row.count.is_some() || row.amount.is_some()), "invalid number")?;
            }
        }
        Item::Order(ids) => {
            check(!ids.is_empty() && ids.keys().all(|id| valid_id(id, ORDER)), "bad order")?;
        }
        _ => return Err("invalid role".into()),
    }
    Ok(())
}

pub(super) fn validate_changes(batch: &[Change]) -> Result<()> {
    check(batch.windows(2).all(|pair| pair[0].0 < pair[1].0), "duplicate or unordered change")?;
    for Change(k, value) in batch {
        if let Some(item) = value {
            check_item(*k, item)?;
            check(encode(b'P', &(*k, item))?.len() <= LIMIT, "oversize typed leaf")?;
        }
    }
    Ok(())
}

pub(super) fn decode_leaf(k: u64, bytes: &[u8]) -> Result<()> {
    let (bound, item): (u64, Item) = decode(b'P', bytes)?;
    check(bound == k, "leaf address mismatch")?;
    check_item(k, &item)
}

pub(super) fn store(folder: &Path, identity: Identity) -> Result<Store> {
    let mut store = Store::new(folder, identity)?;
    store.typed = true;
    Ok(store)
}

// Only installed while creating a new, empty projection. Ordinary F-32 and
// existing databases keep their unconditional invalidation triggers. The
// permit exists only inside the same IMMEDIATE transaction as the patch.
// It is scoped to one document and cannot cover an ID or period change.
fn create_projection_triggers(tx: &Transaction<'_>, records: bool) -> Result<()> {
    check(!tx.query_row("SELECT EXISTS(SELECT 1 FROM reports)", [], |r| r.get::<_,bool>(0))
        .map_err(err)?, "nonempty document store")?;
    let type_guard = if records {
        "OLD.report_type<>NEW.report_type OR NEW.report_type NOT IN ('day','week','month')"
    } else {
        "OLD.report_type<>'day' OR NEW.report_type<>'day'"
    };
    tx.execute_batch(&format!(
        "CREATE TABLE v2_document_write(
            singleton INTEGER PRIMARY KEY CHECK(singleton=1), report_id TEXT NOT NULL
         ) STRICT;
         DROP TRIGGER read_model_report_update;
         CREATE TRIGGER read_model_report_update AFTER UPDATE ON reports
         WHEN OLD.id<>NEW.id OR OLD.period_start<>NEW.period_start OR OLD.period_end<>NEW.period_end
           OR {type_guard}
           OR OLD.source_name IS NOT NEW.source_name
           OR NOT EXISTS(SELECT 1 FROM v2_document_write WHERE report_id=NEW.id)
         BEGIN
           UPDATE storage_revision SET revision=revision+1 WHERE singleton=1;
           DELETE FROM report_row_index WHERE report_id IN (OLD.id,NEW.id);
           DELETE FROM report_rows WHERE report_id IN (OLD.id,NEW.id);
         END;
         DROP TRIGGER analysis_report_update;
         CREATE TRIGGER analysis_report_update AFTER UPDATE ON reports
         WHEN OLD.id<>NEW.id OR OLD.period_start<>NEW.period_start OR OLD.period_end<>NEW.period_end
           OR {type_guard}
           OR OLD.source_name IS NOT NEW.source_name
           OR NOT EXISTS(SELECT 1 FROM v2_document_write WHERE report_id=NEW.id)
         BEGIN
           DELETE FROM analysis_reports WHERE report_id IN(OLD.id,NEW.id);
           DELETE FROM analysis_orgs WHERE report_id IN(OLD.id,NEW.id);
         END;",
    )).map_err(err)
}

pub(super) fn open(store: Store, profile: u64, local: &Path, create: bool) -> Result<(Storage, Client)> {
    check(store.typed && profile > 0, "invalid F32 profile")?;
    let root = directory(local)?;
    separate(&root, &store.folder)?;
    crate::storage::check_local_cache(&root)?;
    let mut storage = Storage::new(root.clone())?;
    if create {
        check(fs::read_dir(&root).map_err(err)?.next().is_none(), "nonempty profile")?;
        let mut db = storage.connect()?;
        report_parts::migrate_v4(&mut db)?;
        let tx = db.transaction().map_err(err)?;
        tx.execute_batch(
            "DELETE FROM report_data_sources;
             CREATE TABLE state(singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                marker BLOB NOT NULL, pending BLOB) STRICT;
             CREATE TABLE nodes(depth INTEGER NOT NULL,prefix INTEGER NOT NULL,value BLOB NOT NULL,
                PRIMARY KEY(depth,prefix)) STRICT, WITHOUT ROWID;
             CREATE TABLE v2_chunks(k INTEGER PRIMARY KEY,value BLOB NOT NULL) STRICT;"
        ).map_err(err)?;
        create_projection_triggers(&tx,store.records)?;
        if store.records { records::initialize(&tx)?; }
        if store.durable { author::initialize(&tx)?; }
        let data = seal(store.marker_role(), &Marker { profile, identity: store.identity, version: None, revision: None })?;
        tx.execute("INSERT INTO state VALUES(1,?1,NULL)", [&data]).map_err(err)?;
        store.counters.borrow_mut().local_writes += data.len() as u64;
        tx.commit().map_err(err)?;
    } else {
        drop(open_verified_file(&storage.db_path(), true)?);
    }
    storage.mark_parts_checkout()?;
    let db = storage.connect_initialized()?;
    check(db.is_autocommit() && db.query_row("PRAGMA foreign_keys", [], |r| r.get::<_,bool>(0)).map_err(err)?,
          "dependencies disabled")?;
    db.execute_batch("CREATE TEMP TABLE changed_parts(k INTEGER PRIMARY KEY)").map_err(err)?;
    check(db.query_row("SELECT NOT EXISTS(SELECT 1 FROM v2_document_write)", [],
        |r| r.get(0)).map_err(err)?, "unfinished document guard")?;
    marker(&db, &store, profile)?;
    Ok((storage, Client { store, db, profile }))
}

pub(super) fn stage(db: &Connection, store: &Store, k: u64, old: Option<&str>,
                    delta: Delta<'_>) -> Result<Option<Hash>> {
    check(k < records::BASE || store.records, "record in F32-only format")?;
    let prior: Option<Vec<u8>> = db.query_row("SELECT value FROM v2_chunks WHERE k=?1", [k],
        |r| r.get(0)).optional().map_err(err)?;
    check(prior.as_ref().map(|data| hash(data)).as_deref() == old, "local chunk damaged")?;
    if let Some(data) = &prior {
        store.counters.borrow_mut().local_reads += data.len() as u64;
    }
    let bytes = match delta {
        Delta::Receive(Some(id)) => Some(store.get(b'P', id)?),
        Delta::Receive(None) => None,
        Delta::Publish(Batch::Parts([Change(bound, value)])) if *bound == k => {
            value.as_ref().map(|v| encode(b'P', &(k,v))).transpose()?
        }
        _ => return Err("misplaced typed batch".into()),
    };
    if prior == bytes {
        return Ok(old.map(str::to_owned));
    }
    let next = if let Some(data) = bytes {
        decode_leaf(k, &data)?;
        let id = if !store.records && matches!(delta, Delta::Publish(_)) {
            store.put(b'P', &data)?
        } else {
            hash(&data)
        };
        db.execute("INSERT OR REPLACE INTO v2_chunks VALUES(?1,?2)", params![k,data]).map_err(err)?;
        store.counters.borrow_mut().local_writes += data.len() as u64;
        Some(id)
    } else {
        db.execute("DELETE FROM v2_chunks WHERE k=?1", [k]).map_err(err)?;
        None
    };
    let scope = if k >= records::BASE {
        records::touch(db,k,prior.as_deref())?
    } else if k < 6 { k } else { k & !(SLOT - 1) };
    db.execute("INSERT OR IGNORE INTO changed_parts VALUES(?1)", [scope]).map_err(err)?;
    let mut c = store.counters.borrow_mut();
    c.changed.insert(k);
    c.pages += 1;
    store.stop(Fault::MidApply)?;
    Ok(next)
}

pub(super) fn publish_checked(store: &Store, changes: &[Change],
                              progress: Option<&dyn Fn(usize, usize)>) -> Result<()> {
    if let Some(notify) = progress { notify(0, changes.len()); }
    for (index, Change(k,value)) in changes.iter().enumerate() {
        if let Some(item) = value {
            store.put(b'P', &encode(b'P', &(*k,item))?)?;
        }
        if let Some(notify) = progress { notify(index + 1, changes.len()); }
    }
    Ok(())
}

fn catalog(db: &Connection, full: bool, reuse: Option<&Catalog>) -> Result<Catalog> {
    let mut stmt = db.prepare("SELECT id,slot,name,name_key FROM report_data_sources ORDER BY slot")
        .map_err(err)?;
    let sources = stmt.query_map([], |r| Ok(Source {
        id: r.get(0)?, slot: r.get(1)?, name: r.get(2)?, key: r.get(3)?,
    })).map_err(err)?.collect::<rusqlite::Result<_>>().map_err(err)?;
    let settings = if let Some(previous) = reuse {
        previous.settings.clone()
    } else {
        let raw = db.query_row("SELECT CAST(json AS TEXT) FROM kv WHERE name='settings'",
            [], |r| r.get(0)).optional().map_err(err)?;
        if full { records::core_settings(raw)? } else { raw }
    };
    let (revision,generation,metric_revision) = db.query_row(
        "SELECT s.revision,i.generation,m.revision FROM storage_revision s,import_generation i,
         metric_catalog_revision m WHERE s.singleton=1 AND i.singleton=1 AND m.singleton=1",
        [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(err)?;
    let meta = Catalog { sources, settings, revision, generation, metric_revision };
    check_catalog(&meta)?;
    Ok(meta)
}

fn local_item(db: &Connection, store: &Store, k: u64) -> Result<Option<Item>> {
    let bytes: Option<Vec<u8>> = db.query_row("SELECT value FROM v2_chunks WHERE k=?1",
        [k], |r| r.get(0)).optional().map_err(err)?;
    bytes.map(|b| {
        store.counters.borrow_mut().local_reads += b.len() as u64;
        let (bound, item): (u64, Item) = decode(b'P', &b)?;
        check(k == bound, "bad local address")?;
        check_item(k, &item)?;
        Ok(item)
    }).transpose()
}

// Counters and settings must not re-send the opposite source's identity.
fn catalog_items(meta: &Catalog) -> [Item;6] {
    [Item::Revision(meta.revision),Item::Source(meta.sources[0].clone()),
     Item::Source(meta.sources[1].clone()),Item::Settings(meta.settings.clone()),
     Item::ImportGeneration(meta.generation.clone()),Item::MetricRevision(meta.metric_revision)]
}

fn installed_catalog(db: &Connection, store: &Store) -> Result<Catalog> {
    let get = |k| local_item(db,store,k)?.ok_or_else(|| "missing metadata".to_string());
    let (Item::Revision(revision),Item::Source(a),Item::Source(b),Item::Settings(settings),
         Item::ImportGeneration(generation),Item::MetricRevision(metric_revision)) =
         (get(0)?,get(1)?,get(2)?,get(3)?,get(4)?,get(5)?) else {
        return Err("wrong catalog layout".into());
    };
    let result = Catalog { sources:vec![a,b], settings, revision, generation, metric_revision };
    check_catalog(&result)?;
    Ok(result)
}

fn read_group(db: &Connection, store: &Store, prefix: u64) -> Result<BTreeMap<u64, Item>> {
    let mut stmt = db.prepare_cached("SELECT k,value FROM v2_chunks WHERE k>=?1 AND k<?2 ORDER BY k")
        .map_err(err)?;
    let mut result = BTreeMap::new();
    let mut rows = stmt.query(params![prefix,prefix+if prefix>=records::BASE { records::SPAN } else { SLOT }]).map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        let key: u64 = row.get(0).map_err(err)?;
        let bytes: Vec<u8> = row.get(1).map_err(err)?;
        store.counters.borrow_mut().storage.local_leaf_bytes += bytes.len() as u64;
        let (bound, item): (u64, Item) = decode(b'P', &bytes)?;
        check(key == bound, "wrong chunk")?;
        check_item(key, &item)?;
        result.insert(key, item);
    }
    Ok(result)
}


// Keep ordinary pages byte-for-byte. Long labels may overflow a 64-row page.
// Each group owns a disjoint range, so changing it never renumbers another
// group's blocks. A JSON string escapes at most quotes and backslashes here.
const OVERFLOW: u64 = 4 << 24;
const BLOCKS: u64 = 256;
const BLOCK_BYTES: usize = 48 * 1024;

fn split_values(prefix: u64, pages: &mut BTreeMap<u64, Item>) -> Result<()> {
    let mut large = Vec::new();
    for (&key, item) in pages.range((prefix | VALUES)..(prefix | ORDER)) {
        let Item::Values(rows) = item else { return Err("wrong value group".into()) };
        // Even with six-byte escapes and full-width numbers this page fits.
        let text_len: usize = rows.values().map(|r| r.org.len() + r.work.len()).sum();
        if text_len <= (LIMIT - 256 * (WIDTH as usize + 1)) / 6 {
            continue;
        }
        if encode(b'P', &(key, item))?.len() > LIMIT {
            // Splitting replaces typed rows with opaque blocks. Apply the same
            // checks here that join_values runs on a receiving client.
            check_item(key, item)?;
            large.push(key);
        }
    }
    for key in large {
        let Some(Item::Values(rows)) = pages.remove(&key) else { return Err("missing page".into()) };
        let text = serde_json::to_string(&rows).map_err(err)?;
        let start = OVERFLOW + (key - (prefix | VALUES)) * BLOCKS;
        check(start + BLOCKS <= SLOT, "value group address exhausted")?;
        let mut rest = text.as_str();
        for i in 0..BLOCKS {
            if rest.is_empty() { break; }
            let mut end = rest.len().min(BLOCK_BYTES);
            while !rest.is_char_boundary(end) { end -= 1; }
            let block = Item::ValueBlock(rest[..end].to_owned());
            check(pages.insert(prefix | (start + i), block).is_none(), "duplicate value block")?;
            rest = &rest[end..];
        }
        check(rest.is_empty(), "value group too large")?;
    }
    Ok(())
}

fn join_values(prefix: u64, items: &BTreeMap<u64, Item>) -> Result<BTreeMap<u64, Item>> {
    let first = prefix | OVERFLOW;
    let mut blocks = items.range(first..).peekable();
    let mut pages = BTreeMap::new();
    while let Some(&(&start, _)) = blocks.peek() {
        let group = (start - first) / BLOCKS;
        check(start == first + group * BLOCKS && start < prefix + SLOT, "missing first block")?;
        let key = prefix | VALUES | group;
        check(!items.contains_key(&key), "repeated value group")?;
        let mut text = String::new();
        for next in start..start + BLOCKS {
            let Some(&(&k, Item::ValueBlock(block))) = blocks.peek() else { break };
            if k != next { break; }
            text.push_str(block);
            blocks.next();
        }
        let rows: BTreeMap<u32, Row> = serde_json::from_str(&text).map_err(err)?;
        check(serde_json::to_string(&rows).map_err(err)? == text, "noncanonical value group")?;
        let item = Item::Values(rows);
        check_item(key, &item)?;
        check(encode(b'P', &(key, &item))?.len() > LIMIT, "unnecessary value blocks")?;
        pages.insert(key, item);
    }
    Ok(pages)
}

fn unpack(items: &BTreeMap<u64,Item>, prefix: u64) -> Result<(Header, Vec<(u32,Row)>)> {
    let Some(Item::Part(h)) = items.get(&prefix) else { return Err("missing part header".into()) };
    let mut h = h.clone();
    let mut issues = String::new();
    let mut expected = prefix | QUALITY;
    let mut rows = Vec::new();
    let mut edges = Vec::new();
    let expanded = join_values(prefix, items)?;
    for (&k, item) in items.iter().chain(&expanded) {
        match item {
            Item::ValueBlock(_) => {}
            Item::Part(_) if k == prefix => {}
            Item::Quality(block) => {
                check(h.quality_hash.is_some() && k == expected
                    && issues.len() + block.len() <= report_parts::MAX_PART_QUALITY_BYTES,
                    "unexpected quality block")?;
                issues.push_str(block);
                expected += 1;
            }
            Item::Values(values) => rows.extend(values.iter().map(|(&i,r)| (i,r))),
            Item::Order(order) => edges.extend(order.iter().map(|(&id, &prior)| (id, prior))),
            _ => return Err("foreign child".into()),
        }
    }
    if let Some(digest) = h.quality_hash.take() {
        check(h.issues.is_none() && hash(issues.as_bytes()) == digest, "incomplete diagnostics")?;
        check_quality(&issues)?;
        h.issues = Some(issues);
    }
    // Sequential identities are common even with duplicate labels. Prove
    // every edge, not just the row count, before skipping the two tree maps.
    check(rows.len() == edges.len(), "incomplete order")?;
    let sequential = rows.iter().zip(&edges).enumerate().all(|(n, ((id, _), (key, prev)))| {
        (*id as usize) == n + 1 && id == key && *id < h.next
            && *prev == (n != 0).then_some(n as u32)
    });
    let mut ordered = Vec::with_capacity(rows.len());
    if sequential {
        ordered.extend(rows.into_iter().map(|(id, row)| (id, row.clone())));
    } else {
        let mut rows: BTreeMap<_,_> = rows.into_iter().collect();
        let mut next = BTreeMap::new();
        for (id, previous) in edges {
            check(next.insert(previous, id).is_none(), "duplicate successor")?;
        }
        let mut previous = None;
        while let Some(id) = next.remove(&previous) {
            check(id < h.next, "unallocated id")?;
            let row = rows.remove(&id).ok_or("unresolved row")?;
            ordered.push((id,row.clone()));
            previous = Some(id);
        }
        check(rows.is_empty() && next.is_empty(), "missing order or cycle")?;
    }
    let orgs = h.coverage.iter().map(String::as_str).collect();
    let digest = report_parts::part_content_hash(&orgs, |visit| {
        ordered.iter().try_for_each(|(_,r)| visit(r.view()))
    })?;
    check(digest == h.content, "F-32 content hash mismatch")?;
    Ok((h, ordered))
}

fn read_part(db: &Connection, d: &str, source: &str) -> Result<Option<(Header,Vec<Row>)>> {
    let Some((file,content,issues)) = db.query_row(
        "SELECT file_sha256,content_sha256,issues FROM daily_report_parts
         LEFT JOIN daily_report_part_quality USING(day,source_id) WHERE day=?1 AND source_id=?2",
        params![d,source], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))
    ).optional().map_err(err)? else { return Ok(None) };
    let mut query = db.prepare_cached(
        "SELECT organization FROM daily_report_part_organizations WHERE day=?1 AND source_id=?2
         ORDER BY organization").map_err(err)?;
    let coverage = query.query_map(params![d,source], |r| r.get(0)).map_err(err)?
        .collect::<rusqlite::Result<_>>().map_err(err)?;
    let mut stmt = db.prepare_cached(
        "SELECT row_no,organization,work,count,amount FROM daily_report_part_rows
         WHERE day=?1 AND source_id=?2 ORDER BY row_no").map_err(err)?;
    let mut values = stmt.query(params![d,source]).map_err(err)?;
    let mut rows = Vec::new();
    while let Some(r) = values.next().map_err(err)? {
        check(r.get::<_,usize>(0).map_err(err)? == rows.len(), "non-contiguous F32 order")?;
        rows.push(Row {
            org: r.get(1).map_err(err)?, work: r.get(2).map_err(err)?,
            count: r.get::<_,Option<f64>>(3).map_err(err)?.map(f64::to_bits),
            amount: r.get::<_,Option<f64>>(4).map_err(err)?.map(f64::to_bits),
        });
    }
    Ok(Some((Header { date:d.to_owned(), source:source.to_owned(), file, content,
                      coverage, issues, quality_hash:None, next:1 }, rows)))
}

// The caller has verified both content hashes. With one changed position
// and identical keys there is exactly one unmatched occurrence. Reuse its
// page and all order edges. Long, split pages keep the general path.
fn one_value(
    prefix: u64, h: &Header, rows: &[Row], prior: &Header, previous: &[(u32,Row)],
    old: &BTreeMap<u64, Item>, delta: &mut Vec<Change>,
) -> Result<bool> {
    if rows.len() != previous.len() || prior.coverage != h.coverage || h.issues != prior.issues {
        return Ok(false);
    }
    let mut different = previous.iter().zip(rows).filter(|((_, a), b)| a != *b);
    let Some(((id, a), b)) = different.next() else { return Ok(false) };
    if a.org != b.org || a.work != b.work || different.next().is_some() {
        return Ok(false);
    }
    let leaf = prefix | VALUES | u64::from(*id / WIDTH);
    let Some(Item::Values(values)) = old.get(&leaf) else { return Ok(false) };
    let mut values = values.clone();
    check(values.insert(*id, b.clone()).as_ref() == Some(a), "changed data")?;
    let page = Item::Values(values);
    let header = Item::Part(h.clone());
    if encode(b'P', &(leaf, &page))?.len() > LIMIT
        || encode(b'P', &(prefix, &header))?.len() > LIMIT {
        return Ok(false);
    }
    delta.push(Change(prefix, Some(header)));
    delta.push(Change(leaf, Some(page)));
    Ok(true)
}

// First reuse exact values by occurrence. Then reuse an unambiguous unmatched
// business key. A new id is monotonic within the lifetime of a contribution.
// Order edges are stored independently so a front insertion changes one old edge.
fn pack(prefix: u64, mut h: Header, rows: Vec<Row>, old: &BTreeMap<u64, Item>,
        confirmed: bool) -> Result<BTreeMap<u64, Item>> {
    let previous = if old.is_empty() {
        Vec::new()
    } else {
        let (prior, values) = unpack(old, prefix)?;
        check(prior.source == h.source, "source rebound")?;
        h.next = prior.next;
        values
    };
    pack_rows(prefix, h, rows, previous, confirmed)
}

fn pack_rows(prefix: u64, mut h: Header, rows: Vec<Row>, previous: Vec<(u32,Row)>,
             confirmed: bool) -> Result<BTreeMap<u64, Item>> {
    // Keep the common suffix as well as the prefix before assigning duplicate
    // occurrences. FIFO alone would shift every later duplicate on one deletion.
    let left = previous.iter().zip(&rows).take_while(|((_,a),b)| a == *b).count();
    let right = previous[left..].iter().rev().zip(rows[left..].iter().rev())
        .take_while(|((_,a),b)| a == *b).count();
    let mut matches = vec![None;rows.len()];
    let mut exact: BTreeMap<&Row, VecDeque<u32>> = BTreeMap::new();
    for (i,(id,row)) in previous.iter().enumerate() {
        if i < left || (previous.len() == rows.len() && rows[i] == *row) {
            matches[i] = Some(*id);
        } else if i >= previous.len()-right {
            matches[rows.len()-(previous.len()-i)] = Some(*id);
        } else {
            exact.entry(row).or_default().push_back(*id);
        }
    }
    for (row,id) in rows.iter().zip(&mut matches) {
        if id.is_none() {
            *id = exact.get_mut(row).and_then(VecDeque::pop_front);
        }
    }
    let mut rest = BTreeMap::new();
    for (row,ids) in exact {
        if !ids.is_empty() {
            rest.entry((&row.org,&row.work)).or_insert_with(VecDeque::new).extend(ids);
        }
    }
    let mut incoming = BTreeMap::new();
    for (row,id) in rows.iter().zip(&matches) {
        if id.is_none() {
            *incoming.entry((&row.org,&row.work)).or_insert(0usize) += 1;
        }
    }
    for (row,id) in rows.iter().zip(&mut matches) {
        if id.is_some() {
            continue;
        }
        let key = (&row.org, &row.work);
        if let Some(ids) = rest.get_mut(&key) {
            if ids.len() == 1 && incoming[&key] == 1 {
                *id = ids.pop_front();
            } else {
                // Never bind a different occurrence to an old identity by
                // arbitrary FIFO order. Allocate new IDs below after approval.
                check(confirmed, "ambiguous row identity")?;
            }
        }
        if id.is_none() {
            *id = Some(h.next);
            h.next = h.next.checked_add(1).ok_or("row id exhausted")?;
        }
    }
    let mut result = BTreeMap::new();
    let mut last = None;
    for (row, id) in rows.into_iter().zip(matches) {
        let id = id.ok_or("missing identity")?;
        let group = u64::from(id / WIDTH);
        check(group < VALUES, "row range")?;
        let Item::Values(values) = result.entry(prefix | VALUES | group)
            .or_insert_with(|| Item::Values(BTreeMap::new())) else { return Err("key collision".into()) };
        check(values.insert(id, row).is_none(), "duplicate row id")?;
        let Item::Order(order) = result.entry(prefix | ORDER | group)
            .or_insert_with(|| Item::Order(BTreeMap::new())) else { return Err("role collision".into()) };
        order.insert(id, last);
        last = Some(id);
    }
    split_values(prefix, &mut result)?;
    if h.issues.is_some() && encode(b'P', &(prefix, Item::Part(h.clone())))?.len() > LIMIT {
        let issues = h.issues.take().ok_or("missing diagnostics")?;
        check_quality(&issues)?;
        h.quality_hash = Some(hash(issues.as_bytes()));
        let mut rest = issues.as_str();
        let mut key = prefix | QUALITY;
        while !rest.is_empty() {
            let mut end = rest.len().min(QUALITY_BLOCK);
            while !rest.is_char_boundary(end) { end -= 1; }
            result.insert(key, Item::Quality(rest[..end].to_owned()));
            key += 1;
            rest = &rest[end..];
        }
    }
    result.insert(prefix | HEADER, Item::Part(h));
    Ok(result)
}

fn supported(db: &Connection, full: bool) -> Result<()> {
    report_parts_snapshot::validate_parts(db)?;
    if !full {
        let unsupported: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM reports r WHERE r.report_type<>'day' OR r.source_name IS NOT NULL
               OR NOT EXISTS(SELECT 1 FROM composed_report_days d WHERE d.day=r.period_start AND d.report_id=r.id))
              OR EXISTS(SELECT 1 FROM metric_report_docs) OR EXISTS(SELECT 1 FROM metric_report_values)
              OR EXISTS(SELECT 1 FROM report_source_diagnostic_links)
              OR EXISTS(SELECT 1 FROM import_receipts)", [], |r| r.get(0)).map_err(err)?;
        check(!unsupported, "unsupported F32 projection")?;
    } else { records::schema(db)?; }
    check(report_parts_snapshot::PART_TABLES == [
        ("report_data_sources","id,slot,name,name_key"), ("composed_report_days","day,report_id"),
        ("daily_report_parts","day,source_id,file_sha256,content_sha256"),
        ("daily_report_part_organizations","day,source_id,organization"),
        ("daily_report_part_rows","day,source_id,row_no,organization,work,count,amount"),
        ("daily_report_part_quality","day,source_id,issues"),
    ], "unmapped F32 table or field")?;
    check(wire::TABLES.iter().map(|x| x.0).eq([
        "reports", "kv", "report_source_diagnostic_links", "metric_report_docs",
        "metric_report_values", "import_receipts", "import_generation",
        "metric_catalog_revision", "storage_revision",
    ]), "unknown wire table")?;
    // Ordinary private metadata is deliberately excluded. Unknown shared
    // settings cannot silently disappear at the boundary.
    let unknown: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM kv WHERE name NOT IN ('settings','config','migration_v1'))",
        [], |r| r.get(0)).map_err(err)?;
    check(!unknown, "unsupported metadata")?;
    catalog(db,full,None)?;
    Ok(())
}

// Explicit choices belong to the caller's reviewed operation, never the wire.
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(in crate::storage) struct Review {
    pub replace: bool,
    pub other: bool,
    pub quality: bool,
    pub ambiguous: bool,
    pub remove: bool,
    // Authority comes only from the in-process manual import, never from IPC.
    #[serde(skip)]
    pub period_exchange: bool,
}

// The tracked connection is private. An unobserved write from a different
// connection invalidates the journal. No live source is opened by this code.
pub(super) struct Input {
    pub db: Connection,
    data_version: i64,
    base: Hash,
    initial: bool,
}

fn version(db: &Connection) -> Result<i64> {
    db.query_row("PRAGMA data_version", [], |r| r.get(0)).map_err(err)
}

impl Input {
    // Only the disposable writer fork spans multiple Storage connections.
    // The persistent checkout and the wire never receive these triggers.
    pub(super) fn watch(db: &Connection, records: bool, initial: bool, temporary: bool) -> Result<()> {
        let scope = if temporary { "TEMP" } else { "" };
        db.execute_batch(&format!("CREATE {scope} TABLE edits(d TEXT NOT NULL,src TEXT NOT NULL,
            PRIMARY KEY(d,src)) WITHOUT ROWID;")).map_err(err)?;
        if initial {
            db.execute("INSERT INTO edits SELECT day,source_id FROM daily_report_parts",[]).map_err(err)?;
        }
        for action in ["INSERT","UPDATE","DELETE"] {
            let row = if action == "DELETE" { "old" } else { "new" };
            db.execute_batch(&format!(
                "CREATE {scope} TRIGGER gate_kv_{action} BEFORE {action} ON main.kv
                 WHEN {row}.name NOT IN ('settings','config','migration_v1')
                 BEGIN SELECT RAISE(ABORT,'unsupported metadata'); END;"
            )).map_err(err)?;
        }
        for table in ["daily_report_parts", "daily_report_part_quality",
                      "daily_report_part_organizations", "daily_report_part_rows",
                      "reports", "composed_report_days"] {
            if records && table=="reports" {
                // Ordinary reports may begin on the very same date as a composed day.
                records::watch_composed(db, scope)?;
                continue;
            }
            let (date, source) = match table {
                "reports" => ("period_start","''"),
                "composed_report_days" => ("day","''"),
                _ => ("day","source_id"),
            };
            for (action, row) in [("INSERT","new"),("DELETE","old"),("UPDATE","old"),("UPDATE","new")] {
                let id = if source == "''" { "''".to_owned() } else { format!("{row}.{source}") };
                db.execute_batch(&format!(
                    "CREATE {scope} TRIGGER log_{table}_{action}_{row} AFTER {action} ON main.{table}
                     BEGIN INSERT INTO edits VALUES({row}.{date},{id}) ON CONFLICT DO NOTHING; END;"
                )).map_err(err)?;
            }
        }
        if records {
            records::track(db, initial, scope)?;
        } else {
            for table in ["report_source_diagnostic_links", "metric_report_docs",
                          "metric_report_values", "import_receipts"] {
                for action in ["INSERT", "UPDATE", "DELETE"] {
                    db.execute_batch(&format!(
                        "CREATE {scope} TRIGGER block_{table}_{action} BEFORE {action} ON main.{table}
                        BEGIN SELECT RAISE(ABORT,'unsupported projection'); END;"
                    )).map_err(err)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn reviewed(db: Connection, base: &Commit) -> Result<Self> {
        let data_version = version(&db)?;
        Ok(Self { db, data_version, base: base.id()?, initial: false })
    }

    pub(super) fn start(db: Connection, client: &Client) -> Result<Self> {
        let base = client.local()?;
        check(client.store.typed && base.number == 1 && base.root.is_none(), "require empty cutover")?;
        let data_version = version(&db)?;
        supported(&db,client.store.records)?;
        client.store.counters.borrow_mut().storage.full_checks += 1;
        Self::watch(&db, client.store.records, true, true)?;
        check(version(&db)? == data_version, "changed offline input")?;
        Ok(Self { db, data_version, base:base.id()?, initial:true })
    }

    pub(super) fn plan(&self, client: &Client, review: Review) -> Result<Option<Intent>> {
        self.plan_with_progress(client, review, None)
    }

    pub(super) fn plan_with_progress(&self, client: &Client, review: Review,
                                    progress: Option<&dyn Fn(usize, usize)>) -> Result<Option<Intent>> {
        let base = client.local()?;
        check(base.id()? == self.base && version(&self.db)? == self.data_version, "stale input")?;
        let tx = self.db.unchecked_transaction().map_err(err)?;
        let result = Self::changes(&tx, client, &base, review, self.initial, progress)?;
        tx.commit().map_err(err)?;
        check(version(&self.db)? == self.data_version, "changed input")?;
        Ok(result)
    }

    pub(super) fn changes(tx: &Transaction<'_>, client: &Client, base: &Commit,
                          review: Review, initial: bool, progress: Option<&dyn Fn(usize, usize)>)
        -> Result<Option<Intent>>
    {
        let mut delta = Vec::new();
        let store = &client.store;
        let previous = if initial { None } else { Some(installed_catalog(&client.db,store)?) };
        let reuse = store.records && !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM record_edits WHERE kind=3)",[],|r|r.get::<_,bool>(0)).map_err(err)?;
        let meta = catalog(tx,store.records,previous.as_ref().filter(|_|reuse))?;
        let prior = if let Some(old) = previous {
            check(old.sources.iter().zip(&meta.sources).all(|(a,b)| a.id == b.id),
                  "source identity changed")?;
            Some(catalog_items(&old))
        } else { None };
        for (i,item) in catalog_items(&meta).into_iter().enumerate() {
            if prior.as_ref().is_none_or(|p| p[i] != item) {
                delta.push(Change(i as u64,Some(item)));
            }
        }
        let mut dates = BTreeSet::new();
        let mut stmt = tx.prepare("SELECT d,src FROM edits ORDER BY d,src").map_err(err)?;
        let mut changes = stmt.query([]).map_err(err)?;
        while let Some(r) = changes.next().map_err(err)? {
            let d: String = r.get(0).map_err(err)?;
            let id: String = r.get(1).map_err(err)?;
            dates.insert(d.clone());
            if id.is_empty() {
                continue;
            }
            let src = meta.sources.iter().find(|s| s.id == id).ok_or("foreign source")?;
            let prefix = address(&d, src.slot)?;
            let old = read_group(&client.db,store,prefix)?;
            let new = if let Some((h,rows)) = read_part(tx,&d,&id)? {
                store.counters.borrow_mut().storage.source_rows += rows.len() as u64;
                if !initial {
                    let other: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM daily_report_parts WHERE day=?1 AND source_id<>?2)",
                        params![d,id], |r| r.get(0)).map_err(err)?;
                    check(!other || review.other, "review other source")?;
                    check(old.is_empty() || review.replace, "review replacement")?;
                    check(h.issues.is_none() || review.quality, "review quality")?;
                }
                let orgs = h.coverage.iter().map(String::as_str).collect();
                let digest = report_parts::part_content_hash(&orgs, |visit| {
                    rows.iter().try_for_each(|r| visit(r.view()))
                })?;
                check(h.content == digest, "unverified input content")?;
                if old.is_empty() {
                    pack(prefix, h, rows, &old, review.ambiguous)?
                } else {
                    let (prior, previous) = unpack(&old, prefix)?;
                    check(prior.source == h.source, "source rebound")?;
                    let mut h = h;
                    h.next = prior.next;
                    if one_value(prefix, &h, &rows, &prior, &previous, &old, &mut delta)? {
                        continue;
                    }
                    pack_rows(prefix, h, rows, previous, review.ambiguous)?
                }
            } else {
                check(review.remove, "unconfirmed removal")?;
                BTreeMap::new()
            };
            for k in old.keys().filter(|k| !new.contains_key(k)) {
                delta.push(Change(*k,None));
            }
            for (k,item) in new {
                if old.get(&k) != Some(&item) {
                    delta.push(Change(k,Some(item)));
                }
            }
        }
        let total = dates.len();
        if let Some(notify) = progress { notify(0, total); }
        for (index, d) in dates.into_iter().enumerate() {
            let key = day(&d)?;
            let id: Option<String> = tx.query_row(
                "SELECT report_id FROM composed_report_days WHERE day=?1", [&d], |r| r.get(0)
            ).optional().map_err(err)?;
            if !store.records {
                let docs: i64 = tx.query_row("SELECT count(*) FROM reports WHERE period_start=?1",
                    [&d], |r| r.get(0)).map_err(err)?;
                check(docs == i64::from(id.is_some()), "unsupported report")?;
            }
            if let Some(rid) = &id {
                let count: u64 = tx.query_row("SELECT count(*) FROM daily_report_part_rows WHERE day=?1",
                    [&d], |r| r.get(0)).map_err(err)?;
                store.counters.borrow_mut().storage.source_document_rows += count;
                store.counters.borrow_mut().storage.source_documents += 1;
                let json: String = tx.query_row(
                    "SELECT CAST(json AS TEXT) FROM reports WHERE id=?1 AND report_type='day'
                     AND period_start=?2 AND period_end=?2 AND source_name IS NULL",
                    params![rid,d], |r| r.get(0)).map_err(err)?;
                check(json == report_parts::daily_report_json(tx,&d,rid)?, "input document diverged")?;
            }
            let value = id.map(|s| Item::Day(d,s));
            if value != local_item(&client.db, store, key)? {
                delta.push(Change(key,value));
            }
            if let Some(notify) = progress { notify(index + 1, total); }
        }
        if store.records { records::plan(tx,client,review,initial,&mut delta)?; }
        drop(changes);
        drop(stmt);
        if delta.is_empty() {
            return Ok(None);
        }
        delta.sort_unstable_by_key(|c| c.0);
        let intent = Intent {
            identity:base.identity, base:base.id()?, edits:Vec::new(), chunks:delta,
            nonce:client.db.query_row("SELECT randomblob(16)", [], |r| r.get(0)).map_err(err)?,
        };
        intent.validate(base)?;
        Ok(Some(intent))
    }

    #[cfg(test)]
    pub(super) fn send(&mut self, client: &mut Client, review: Review) -> Result<Commit> {
        let next = match self.plan(client,review)? {
            Some(plan) => client.submit(&plan)?,
            None => {
                let current = client.sync()?;
                check(current.id()? == self.base, "reconcile input after concurrent publication")?;
                current
            }
        };
        self.db.execute("DELETE FROM edits", []).map_err(err)?;
        if client.store.records { self.db.execute("DELETE FROM record_edits", []).map_err(err)?; }
        self.base = next.id()?;
        self.initial = false;
        Ok(next)
    }
}

fn install_catalog(tx: &Transaction<'_>, meta: &Catalog, full: bool) -> Result<()> {
    let count: usize = tx.query_row("SELECT count(*) FROM report_data_sources", [], |r| r.get(0))
        .map_err(err)?;
    check(matches!(count,0|2), "missing source")?;
    for src in &meta.sources {
        if count == 0 {
            tx.execute("INSERT INTO report_data_sources VALUES(?1,?2,?3,?4)",
                params![src.id,src.slot,src.name,src.key]).map_err(err)?;
        } else {
            let n = tx.execute("UPDATE report_data_sources SET name=?3,name_key=?4
                WHERE id=?1 AND slot=?2 AND (name<>?3 OR name_key<>?4)",
                params![src.id,src.slot,src.name,src.key]).map_err(err)?;
            if n == 0 {
                let present: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM report_data_sources WHERE id=?1 AND slot=?2)",
                    params![src.id,src.slot], |r| r.get(0)).map_err(err)?;
                check(present, "source changed")?;
            }
        }
    }
    if full { return Ok(()); }
    if let Some(s) = &meta.settings {
        tx.execute("INSERT INTO kv VALUES('settings',?1) ON CONFLICT(name) DO UPDATE SET json=?1
                    WHERE CAST(json AS TEXT)<>?1", [s]).map_err(err)?;
    } else {
        tx.execute("DELETE FROM kv WHERE name='settings'", []).map_err(err)?;
    }
    Ok(())
}

// Slot order is the order in daily_report_json. Updating a value does not
// shift later positions. A length change can also move the following source.
#[derive(Default)]
struct DayDelta {
    changed: BTreeSet<usize>,
    shifted: Option<usize>,
}

impl DayDelta {
    fn shift(&mut self, start: usize) {
        self.shifted = Some(self.shifted.map_or(start, |old| old.min(start)));
    }

    fn selected(&self, position: usize) -> bool {
        self.shifted.is_some_and(|start| position >= start) || self.changed.contains(&position)
    }
}

// The last position in each source is an indexed lookup. Do not count or
// scan an unchanged day just to determine a source boundary.
fn length(tx: &Connection, d: &str, source: &str) -> Result<usize> {
    tx.query_row(
        "SELECT coalesce((SELECT row_no+1 FROM daily_report_part_rows
           WHERE day=?1 AND source_id=?2 ORDER BY row_no DESC LIMIT 1),0)",
        params![d,source], |r|r.get(0),
    ).map_err(err)
}

fn verify_day_base(tx: &Transaction<'_>, meta: &Catalog, d: &str) -> Result<()> {
    let state: Option<(bool,Option<usize>,bool)> = tx.query_row(
        "SELECT r.report_type='day' AND r.period_start=?1 AND r.period_end=?1
            AND r.source_name IS NULL, i.row_count, coalesce(a.valid,0)
         FROM composed_report_days d LEFT JOIN reports r ON r.id=d.report_id
         LEFT JOIN report_row_index i ON i.report_id=d.report_id
         LEFT JOIN analysis_reports a ON a.report_id=d.report_id WHERE d.day=?1",
        [d], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
    ).optional().map_err(err)?;
    if let Some((matches, rows, valid)) = state {
        let expected = length(tx,d,&meta.sources[0].id)? + length(tx,d,&meta.sources[1].id)?;
        check(matches && valid && rows == Some(expected), "invalid base document")?;
    }
    Ok(())
}

fn write_day(tx: &Transaction<'_>, store: &Store, d: &str, id: &str,
             delta: DayDelta) -> Result<()> {
    let json = report_parts::checked_day_json(tx, d, id)?;
    let existing: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM reports WHERE id=?1 AND period_start=?2
          AND period_end=?2 AND report_type='day' AND source_name IS NULL)",
        params![id,d], |r|r.get(0),
    ).map_err(err)?;
    if existing {
        tx.execute("INSERT INTO v2_document_write VALUES(1,?1)",[id]).map_err(err)?;
        check(tx.execute("UPDATE reports SET json=?1 WHERE id=?2",
            params![json.as_bytes(),id]).map_err(err)? == 1, "missing day")?;
        check(tx.execute("DELETE FROM v2_document_write WHERE report_id=?1",
            [id]).map_err(err)? == 1, "lost document guard")?;
    } else {
        tx.execute("INSERT INTO reports(id,report_type,period_start,period_end,json)
                    VALUES(?1,'day',?2,?2,?3)",params![id,d,json.as_bytes()]).map_err(err)?;
    }
    let (rows, inspected, written) = Storage::index_composed_day(
        tx, id, d, &json, |n| !existing || delta.selected(n),
    )?;
    // The normal reports trigger invalidates this metadata even for a
    // numeric patch. Recreate it for this day in the same transaction.
    if store.records {
        use crate::storage::{management, ManagementJob};
        management::index_management_report_in(tx, id, &ManagementJob::new())?;
    }
    let mut c = store.counters.borrow_mut();
    c.storage.documents += 1;
    c.storage.document_rows += rows as u64;
    c.storage.json_bytes += json.len() as u64;
    c.storage.index_examined += inspected as u64;
    c.storage.index_writes += written as u64;
    c.day_indexes += 1;
    c.indexed.insert((day(d)? >> 32) as u32);
    Ok(())
}

fn install_part(tx: &Transaction<'_>, store: &Store, meta: &Catalog, k: u64,
                delta: &mut DayDelta) -> Result<()> {
    let d = date(k)?;
    let s = slot(k);
    let id = &meta.sources.get(usize::from(s)-1).ok_or("source missing")?.id;
    // Sorted keys guarantee A has its new length before B is processed.
    let offset: usize = if s == 1 { 0 } else {
        length(tx,&d,&meta.sources[0].id)?
    };
    let chunks = read_group(tx,store,k)?;
    if chunks.is_empty() {
        let n: usize = tx.query_row("SELECT count(*) FROM daily_report_part_rows
            WHERE day=?1 AND source_id=?2", params![d,id], |r|r.get(0)).map_err(err)?;
        if n != 0 {
            delta.shift(offset);
        }
        store.counters.borrow_mut().rows_removed += n;
        tx.execute("DELETE FROM daily_report_parts WHERE day=?1 AND source_id=?2",
            params![d,id]).map_err(err)?;
        return Ok(());
    }
    let (h, rows) = unpack(&chunks,k)?;
    let names = organizations(meta)?;
    check(h.source == *id && h.coverage.iter().all(|name| names.contains(name)), "foreign scope")?;
    tx.execute("INSERT INTO daily_report_parts VALUES(?1,?2,?3,?4)
         ON CONFLICT(day,source_id) DO UPDATE SET file_sha256=?3,content_sha256=?4",
         params![d,id,h.file,h.content]).map_err(err)?;
    for name in &h.coverage {
        tx.execute("INSERT OR IGNORE INTO daily_report_part_organizations VALUES(?1,?2,?3)",
            params![d,id,name]).map_err(err)?;
    }
    let current = read_part(tx,&d,id)?.ok_or("missing materialized part")?;
    let mut c = store.counters.borrow_mut();
    if current.1.len() != rows.len() {
        delta.shift(offset + current.1.len().min(rows.len()));
    }
    c.storage.compared_rows += current.1.len() as u64;
    c.storage.part_rows += rows.len() as u64;
    c.rows_read += current.1.len();
    c.rows_removed += tx.execute("DELETE FROM daily_report_part_rows
        WHERE day=?1 AND source_id=?2 AND row_no>=?3", params![d,id,rows.len()]).map_err(err)?;
    let mut upsert = tx.prepare_cached(
        "INSERT INTO daily_report_part_rows VALUES(?1,?2,?3,?4,?5,?6,?7)
         ON CONFLICT(day,source_id,row_no) DO UPDATE SET organization=?4,work=?5,count=?6,amount=?7"
    ).map_err(err)?;
    for (i,(_,row)) in rows.iter().enumerate() {
        if current.1.get(i) != Some(row) {
            if !delta.selected(offset + i) {
                delta.changed.insert(offset + i);
            }
            let r = row.view();
            c.rows_written += upsert.execute(params![d,id,i,r.organization,r.work,r.count,r.amount])
                .map_err(err)?;
        }
    }
    for name in &current.0.coverage {
        if !h.coverage.contains(name) {
            tx.execute("DELETE FROM daily_report_part_organizations
                WHERE day=?1 AND source_id=?2 AND organization=?3", params![d,id,name]).map_err(err)?;
        }
    }
    if current.0.issues != h.issues {
        tx.execute("DELETE FROM daily_report_part_quality WHERE day=?1 AND source_id=?2",
            params![d,id]).map_err(err)?;
        if let Some(quality) = h.issues {
            tx.execute("INSERT INTO daily_report_part_quality VALUES(?1,?2,?3)",
                params![d,id,quality]).map_err(err)?;
        }
    }
    Ok(())
}

pub(super) fn complete(tx: &Transaction<'_>, store: &Store, root: Option<&str>) -> Result<()> {
    if root.is_none() {
        check(tx.query_row("SELECT NOT EXISTS(SELECT 1 FROM v2_chunks)
            AND NOT EXISTS(SELECT 1 FROM report_data_sources)", [], |r| r.get(0)).map_err(err)?,
            "missing catalog")?;
        return Ok(());
    }
    let before = tx.total_changes();
    let meta = installed_catalog(tx,store)?;
    let keys = tx.prepare("SELECT k FROM changed_parts ORDER BY k").map_err(err)?
        .query_map([], |r| r.get::<_,u64>(0)).map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
    if store.records && tx.query_row("SELECT EXISTS(SELECT 1 FROM report_data_sources)",
            [], |r|r.get::<_,bool>(0)).map_err(err)? {
        let (revision,metric):(i64,i64)=tx.query_row(
            "SELECT s.revision,m.revision FROM storage_revision s,metric_catalog_revision m",
            [],|r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
        check(meta.revision>=revision && meta.metric_revision>=metric,"revision rollback")?;
    }
    if keys.iter().any(|k| (1..=3).contains(k)) {
        let settings: Option<String> = tx.query_row("SELECT CAST(json AS TEXT) FROM kv WHERE name='settings'", [], |r|r.get(0)).optional().map_err(err)?;
        install_catalog(tx,&meta,store.records)?;
        if settings != meta.settings {
            let allowed = organizations(&meta)?;
            let unknown: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM daily_report_part_organizations o
                 JOIN report_data_sources s ON s.id=o.source_id
                 WHERE o.organization NOT IN (?1,?2,?3,?4)
                 AND NOT EXISTS(SELECT 1 FROM changed_parts c
                  WHERE c.k=(CAST(replace(o.day,'-','') AS INTEGER)<<32 | (s.slot<<28))))",
                params![allowed[0],allowed[1],allowed[2],allowed[3]],|r|r.get(0)).map_err(err)?;
            check(!unknown,"organization dependency missing")?;
        }
    }
    let mut dates = BTreeMap::new();
    if store.records { records::apply(tx,store,&keys)?; }
    for k in keys.iter().copied().filter(|k| (6..records::BASE).contains(k)) {
        let d = date(k)?;
        if !dates.contains_key(&d) {
            verify_day_base(tx,&meta,&d)?;
        }
        let delta = dates.entry(d.clone()).or_default();
        if slot(k) > 0 {
            if let Some(Item::Day(_,id)) = local_item(tx, store, day(&d)?)? {
                tx.execute("INSERT OR IGNORE INTO composed_report_days VALUES(?1,?2)",
                    params![d,id]).map_err(err)?;
            }
            install_part(tx,store,&meta,k,delta)?;
        }
    }
    for (d,delta) in dates {
        let k = day(&d)?;
        let parts: usize = tx.query_row("SELECT count(*) FROM daily_report_parts WHERE day=?1",
            [&d], |r| r.get(0)).map_err(err)?;
        let id: String = tx.query_row("SELECT report_id FROM composed_report_days WHERE day=?1",
            [&d], |r| r.get(0)).map_err(err)?;
        let target = local_item(tx, store, k)?;
        store.stop(Fault::BeforeIndex)?;
        if parts == 0 {
            check(target.is_none(), "orphan day")?;
            check(tx.execute("DELETE FROM composed_report_days WHERE day=?1 AND report_id=?2",
                params![d,id]).map_err(err)? == 1, "lost day binding")?;
            check(tx.execute("DELETE FROM reports WHERE id=?1 AND report_type='day' AND period_start=?2",
                params![id,d]).map_err(err)? == 1, "lost document")?;
            let mut c = store.counters.borrow_mut();
            c.storage.documents_removed += 1;
            c.indexed.insert((k >> 32) as u32);
            continue;
        }
        check(target == Some(Item::Day(d.clone(),id.clone())), "missing or replaced report")?;
        write_day(tx,store,&d,&id,delta)?;
    }
    for (sql,value) in [
        ("UPDATE storage_revision SET revision=?1 WHERE singleton=1 AND revision<>?1", meta.revision),
        ("UPDATE metric_catalog_revision SET revision=?1 WHERE singleton=1 AND revision<>?1", meta.metric_revision),
    ] {
        tx.execute(sql,[value]).map_err(err)?;
    }
    tx.execute("UPDATE import_generation SET generation=?1 WHERE singleton=1 AND generation<>?1",
        [&meta.generation]).map_err(err)?;
    if store.records { records::finish(tx,store,&keys)?; }
    let reuse = store.records && !keys.iter().any(|&k| k==3 || k/records::BASE==3);
    check(catalog(tx,store.records,reuse.then_some(&meta))? == meta, "catalog mismatch")?;
    tx.execute("DELETE FROM changed_parts", []).map_err(err)?;
    store.counters.borrow_mut().storage.changes += tx.total_changes() - before;
    Ok(())
}

// Full read only from an independent, just-verified frozen projection.
#[cfg(test)]
pub(super) fn reverse_plan(db:&Connection,base:&Commit)->Result<Intent> {
    let mut stmt=db.prepare("SELECT k,value FROM v2_chunks ORDER BY k").map_err(err)?;
    let mut rows=stmt.query([]).map_err(err)?;
    let mut chunks=Vec::new();
    while let Some(r)=rows.next().map_err(err)? {
        let key:u64=r.get(0).map_err(err)?;
        let bytes:Vec<u8>=r.get(1).map_err(err)?;
        decode_leaf(key,&bytes)?;
        let (_,item):(u64,Item)=decode(b'P',&bytes)?;
        chunks.push(Change(key,Some(item)));
    }
    let plan=Intent { identity:base.identity,base:base.id()?,edits:vec![],chunks,
        nonce:db.query_row("SELECT randomblob(16)",[],|r|r.get(0)).map_err(err)? };
    plan.validate(base)?;
    Ok(plan)
}

#[cfg(test)]
#[test]
fn preview9_quality_fragments_require_order_and_complete_digest() {
    let day = "2024-01-08";
    let key = address(day, 1).unwrap();
    let output = vec!["СМУ16".to_string()];
    let content = report_parts::part_content_hash(&output.iter().map(String::as_str).collect(), |_| Ok(())).unwrap();
    let entries = vec![serde_json::json!({"reason":"Контроль/東京"}); 6000];
    let issues = serde_json::to_string(&entries).unwrap();
    let header = Header { date:day.into(), source:"1".repeat(32), file:[2;32], content,
        coverage:output, issues:Some(issues.clone()), quality_hash:None, next:1 };
    let mut fragments = pack(key,header,vec![],&BTreeMap::new(),false).unwrap();
    assert_eq!(unpack(&fragments,key).unwrap().0.issues,Some(issues));
    let part = (key | QUALITY) + 1;
    assert!(fragments.remove(&part).is_some());
    assert!(unpack(&fragments,key).is_err());
    fragments.insert(part, Item::Quality("another block".into()));
    assert!(unpack(&fragments,key).is_err());
}
