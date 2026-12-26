//! Manual file and folder selections share the same confirmation path.
//! The caller retains a scoped read grant. A Preview is produced only here,
//! never deserialized from the webview or restored from personal settings.
use super::{
    database::{snapshot, verify_schema, INCOMPATIBLE},
    digest, contributions::{Entry, SELECT}, document::Document, encoded, err,
    exchange::{Change, Client, Update}, registry::id, summary::Groups, workbook,
    Binding, Catalog, DivisionResult, Metrics, RawRow, Result, Snapshot, Stamp, Workbook,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{fs::File, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Add,
    Replace,
    Unchanged,
}

#[derive(Clone, Debug, Serialize)]
pub struct Peer {
    pub binding: Binding,
    pub archived: bool,
    pub same_file: bool,
    pub same_facts: bool,
    pub common_rows: usize,
    pub metrics: Metrics,
}

#[derive(Clone, Debug, Serialize)]
pub struct Preview {
    pub stamp: Stamp,
    pub binding: Binding,
    pub action: Action,
    pub needs_together: bool,
    pub previous: Option<Metrics>,
    pub previous_version: Option<usize>,
    pub previous_divisions: Vec<DivisionResult>,
    pub incoming_divisions: Vec<DivisionResult>,
    pub before: Metrics,
    pub incoming: Metrics,
    pub after: Metrics,
    pub sample: Vec<RawRow>,
    pub peers: Vec<Peer>,
    #[serde(skip)]
    owner: Option<String>,
    #[serde(skip)]
    proof: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approvals {
    pub replace: bool,
    pub together: bool,
}

fn metrics(state: &Snapshot, doc: &Document) -> Result<(Metrics, Vec<DivisionResult>)> {
    let view = state.registry.view(&doc.binding.view)?;
    let mut values = Groups::new(&state.registry, view.definition(doc.binding.definition)?, view.classic);
    values.add(doc)?;
    values.finish()
}

// Retrieve candidates by current content fingerprints, including peers outside
// the selected day, other profiles, archived sources and partial row overlap.
// Repeated equal rows contribute min(old_count, new_count) to the overlap.
fn candidates(db: &Connection, doc: &Document) -> Result<Vec<(Entry,usize)>> {
    let b = &doc.binding;
    let marks = serde_json::to_string(&doc.marks()?).map_err(err)?;
    let mut stmt = db.prepare(&format!(
        "WITH shared AS (
            SELECT m.document AS doc_id, SUM(min(m.occurrences, incoming.value)) AS common_rows
            FROM json_each(?6) AS incoming CROSS JOIN active_marks m ON m.mark=incoming.key
            GROUP BY m.document
         ), matches AS (
            SELECT id FROM contributions WHERE view_id=?1 AND last_day>=?2 AND first_day<=?3
            UNION SELECT id FROM contributions WHERE file_hash=?4
            UNION SELECT id FROM contributions WHERE fact_hash=?5
            UNION SELECT doc_id FROM shared
         )
         SELECT c.*,coalesce(s.common_rows,0) FROM ({SELECT} WHERE id IN (SELECT id FROM matches)) c
         LEFT JOIN shared s ON c.id=s.doc_id ORDER BY c.first_day,c.last_day,c.source_id,c.id"
    )).map_err(err)?;
    let rows = stmt.query_map(
        params![b.view,b.period.first,b.period.last,doc.file_hash,doc.fact_hash,marks],
        |row| Ok((Entry::read(row)?,row.get(10)?)),
    ).map_err(err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(err)
}

fn review(db: &Connection, state: &Snapshot, binding: Binding, book: Workbook)
    -> Result<(Preview, Document)> {
    let sample = book.rows.iter().take(5).cloned().collect();
    let registry = &state.registry;
    let doc = Document::prepare(registry,binding.clone(),book)?;
    let view = registry.view(&binding.view)?;
    let definition = view.definition(binding.definition)?;
    let mut before = Groups::new(registry, definition, view.classic);
    let mut after = Groups::new(registry, definition, view.classic);
    let mut previous = None;
    let mut previous_version = None;
    let mut previous_divisions = Vec::new();
    let mut owner = None;
    let mut peers = Vec::new();
    let mut action = Action::Add;
    let mut dependencies = Vec::new();
    for (item,common_rows) in candidates(db, &doc)? {
        let same_area = item.same_period(&binding)?;
        let old = item.load(db, registry)?;
        old.verify_marks(db, &item.id)?;
        dependencies.push((item.id.clone(), item.checksum.clone()));
        let compatible = same_area && item.definition == binding.definition;
        if compatible { before.add(&old)?; }
        if item.matches(&binding) {
            if owner.is_some() { return Err(INCOMPATIBLE.into()); }
            owner = Some(item.id);
            previous_version = Some(item.definition);
            let (old_total, old_divisions) = metrics(state, &old)?;
            previous = Some(old_total);
            previous_divisions = old_divisions;
            action = if compatible && item.fact_hash == doc.fact_hash {
                Action::Unchanged
            } else { Action::Replace };
        } else {
            if compatible { after.add(&old)?; }
            peers.push(Peer {
                archived: registry.source(&item.source)?.archived,
                same_file: item.file_hash == doc.file_hash,
                same_facts: item.fact_hash == doc.fact_hash,
                common_rows, metrics: metrics(state, &old)?.0, binding: old.binding,
            });
        }
    }
    after.add(&doc)?;
    let (incoming, incoming_divisions) = metrics(state, &doc)?;
    let mut preview = Preview {
        stamp: state.stamp.clone(), binding, action,
        needs_together: action != Action::Unchanged && !peers.is_empty(),
        previous, previous_version, previous_divisions, incoming_divisions,
        before: before.finish()?.0, incoming, after: after.finish()?.0, sample, peers, owner, proof: String::new(),
    };
    preview.proof = digest(&encoded(
        &(&preview, &doc.file_hash, &doc.fact_hash, &dependencies),
        4 * 1024 * 1024,
    )?);
    Ok((preview,doc))
}

fn checked_change(db: &Connection, state: &Snapshot, expected: &Preview, answers: Approvals, book: Workbook)
    -> Result<Change> {
    state.stamp.check(&expected.stamp)?;
    let (actual,doc) = review(db, state, expected.binding.clone(), book)?;
    if actual.proof != expected.proof {
        return Err("Книга или результаты проверки изменились. Повторите предпросмотр.".into());
    }
    if actual.action == Action::Unchanged { return Ok(Change::None); }
    if actual.action == Action::Replace && !answers.replace {
        return Err("Подтвердите замену прежнего вклада этого источника.".into());
    }
    if actual.needs_together && !answers.together {
        return Err("Отдельно подтвердите совместный учёт с указанными вкладами.".into());
    }
    let key = match actual.owner {
        Some(key) => key,
        None => id(db)?,
    };
    Ok(Change::Contribution(key, doc))
}

impl Catalog {
    fn read(&self, expected: &Stamp, binding: &Binding, file: &File, stage: &Path) -> Result<Workbook> {
        let state = self.snapshot()?;
        state.stamp.check(expected)?;
        let (_,mapping) = binding.resolve(&state.registry,true)?;
        workbook::read(file, stage, &mapping.layout)
    }

    pub(super) fn preview_book(&self, expected: &Stamp, binding: Binding, book: Workbook) -> Result<Preview> {
        let tx = self.db.unchecked_transaction().map_err(err)?;
        verify_schema(&tx)?;
        let state = snapshot(&tx)?;
        state.stamp.check(expected)?;
        let result = review(&tx, &state, binding, book)?.0;
        tx.commit().map_err(err)?;
        Ok(result)
    }

    pub fn preview(&self, expected: &Stamp, binding: Binding, file: &File, stage: &Path) -> Result<Preview> {
        let book = self.read(expected, &binding, file, stage)?;
        self.preview_book(expected, binding, book)
    }

    pub(super) fn apply_book(&mut self, preview: &Preview, answers: Approvals, book: Workbook) -> Result<Snapshot> {
        self.change(&preview.stamp, |db, state| {
            checked_change(db, &state, preview, answers, book)?.apply(db, &state)
        })
    }

    pub fn apply(&mut self, preview: &Preview, answers: Approvals, file: &File, stage: &Path) -> Result<Snapshot> {
        let book = self.read(&preview.stamp, &preview.binding, file, stage)?;
        self.apply_book(preview, answers, book)
    }
}

impl Client {
    pub fn preview(&self, expected: &Stamp, binding: Binding, file: &File, stage: &Path) -> Result<Preview> {
        self.require_import()?;
        self.catalog().preview(expected, binding, file, stage)
    }

    pub(super) fn apply_book(&mut self, preview: &Preview, answers: Approvals, book: Workbook) -> Result<Update> {
        self.change(&preview.stamp, |db, state| checked_change(db, state, preview, answers, book))
    }

    pub fn apply(&mut self, preview: &Preview, answers: Approvals, file: &File, stage: &Path) -> Result<Update> {
        self.require_import()?;
        let book = self.catalog().read(&preview.stamp, &preview.binding, file, stage)?;
        self.apply_book(preview, answers, book)
    }
}
