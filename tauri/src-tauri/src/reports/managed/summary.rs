//! One read transaction, explicit source set, four fixed division identities and
//! a separately accumulated total. Rounding belongs to presentation.
use super::{
    database::{snapshot, verify_schema, INCOMPATIBLE},
    contributions::{Entry, OVERLAP, SELECT}, document::{Document, Row},
    err, sum::{Sum, RANGE}, Catalog, Definition, Formula, Period, Registry, Result, Snapshot, Stamp,
};
use chrono::{Datelike, Days};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Selection {
    All,
    Only { ids: Vec<String> },
}

impl Selection {
    fn checked<'a>(&'a self, registry: &Registry) -> Result<Option<HashSet<&'a str>>> {
        let Self::Only { ids } = self else { return Ok(None) };
        let selected: HashSet<_> = ids.iter().map(String::as_str).collect();
        if ids.is_empty() || selected.len() != ids.len() {
            return Err("Выберите источники без повторов или укажите «Все».".into());
        }
        for id in ids { registry.source(id)?; }
        Ok(Some(selected))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Window {
    Fixed { period: Period },
    LastDay,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub view: String,
    pub definition: usize,
    pub sources: Selection,
    pub window: Window,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Metrics {
    pub rows: usize,
    pub known: Vec<usize>,
    pub sums: Vec<Option<f64>>,
    pub result: Option<f64>,
    pub paired_sum: Option<f64>,
    pub paired_quantity: Option<f64>,
    pub known_per_quantity: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DivisionResult {
    pub id: String,
    pub metrics: Metrics,
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub stamp: Stamp,
    pub period: Option<Period>,
    pub documents: usize,
    pub days: usize,
    pub divisions: Vec<DivisionResult>,
    pub total: Metrics,
    pub excluded_versions: Vec<usize>,
    pub partial: Vec<Period>,
}

fn ratio(a: Option<f64>, b: Option<f64>, factor: f64) -> Result<Option<f64>> {
    let (Some(n), Some(d)) = (a, b) else { return Ok(None) };
    if d <= 0.0 { return Ok(None); }
    let result = (n / d) * factor;
    if !result.is_finite() || result == 0.0 && n != 0.0 { return Err(RANGE.into()); }
    Ok(Some(result))
}

struct Totals<'a> {
    spec: &'a Definition,
    classic: bool,
    rows: usize,
    sums: Vec<Sum>,
    amount: Sum,
    quantity: Sum,
}

impl<'a> Totals<'a> {
    pub fn new(spec: &'a Definition, classic: bool) -> Self {
        Self {
            spec, classic, rows: 0, sums: vec![Sum::default(); spec.input_count()],
            amount: Sum::default(), quantity: Sum::default(),
        }
    }

    pub(super) fn row(&mut self, row: &Row) -> Result<()> {
        if row.values.len() != self.sums.len() { return Err(INCOMPATIBLE.into()); }
        self.rows += 1;
        for (acc, value) in self.sums.iter_mut().zip(&row.values) {
            if let Some(n) = value { acc.push(*n)?; }
        }
        if self.classic {
            if let (Some(a), Some(q)) = (row.values[0], row.values[1]) {
                self.amount.push(a)?;
                self.quantity.push(q)?;
            }
        }
        Ok(())
    }

    pub fn finish(self) -> Result<Metrics> {
        self.finish_with(ratio)
    }

    /// One row can overflow even when the ratio of the sums is finite.
    /// Preserve its input fields and flag the result cell. Group and
    /// grand totals retain the strict range check in finish().
    fn detail(self) -> Result<(Metrics, bool)> {
        let mut out_of_range = false;
        let metrics = self.finish_with(|a, b, factor| match ratio(a, b, factor) {
            Err(reason) if reason == RANGE => {
                out_of_range = true;
                Ok(None)
            }
            result => result,
        })?;
        Ok((metrics, out_of_range))
    }

    fn finish_with(
        self, mut divide: impl FnMut(Option<f64>, Option<f64>, f64) -> Result<Option<f64>>,
    ) -> Result<Metrics> {
        let paired_sum = self.amount.total()?;
        let paired_quantity = self.quantity.total()?;
        let sums = self.sums.iter().map(Sum::total).collect::<Result<Vec<_>>>()?;
        let known = self.sums.iter().map(|s| s.count).collect::<Vec<_>>();
        let (result, known_per_quantity) = if self.classic {
            (divide(paired_sum, paired_quantity, 1.0)?, divide(sums[0], sums[1], 1.0)?)
        } else {
            let value = match self.spec.formula {
                Formula::Sum { field } => sums[field],
                Formula::Ratio { numerator, denominator, factor } => {
                    // For a custom ratio, missing optional operands cannot
                    // silently change the population on one side.
                    if known[numerator] != self.rows || known[denominator] != self.rows {
                        None
                    } else {
                        divide(sums[numerator], sums[denominator], factor)?
                    }
                }
            };
            (value, None)
        };
        Ok(Metrics {
            rows: self.rows, known, sums, result, paired_sum, paired_quantity, known_per_quantity,
        })
    }
}

/// Apply the same range checks to each division and the grand total in
/// preview, confirmation, and the selected report.
pub(super) struct Groups<'a> {
    registry: &'a Registry,
    divisions: [Totals<'a>; 4],
    total: Totals<'a>,
}

impl<'a> Groups<'a> {
    pub fn new(registry: &'a Registry, spec: &'a Definition, classic: bool) -> Self {
        Self {
            registry,
            divisions: registry.divisions.each_ref().map(|_| Totals::new(spec, classic)),
            total: Totals::new(spec, classic),
        }
    }

    pub fn add(&mut self, doc: &Document) -> Result<()> {
        for row in &doc.rows {
            let i = self.registry.divisions.iter().position(|d| d.id == row.division).ok_or(INCOMPATIBLE)?;
            self.divisions[i].row(row)?;
            self.total.row(row)?;
        }
        Ok(())
    }

    pub fn finish(self) -> Result<(Metrics, Vec<DivisionResult>)> {
        let divisions = self.registry.divisions.iter().zip(self.divisions).map(|(d, group)| {
            let metrics = group.finish().map_err(|reason| format!("Подразделение «{}». {reason}", d.name))?;
            Ok(DivisionResult { id: d.id.clone(), metrics })
        }).collect::<Result<_>>()?;
        Ok((self.total.finish()?, divisions))
    }
}

fn selected(set: &Option<HashSet<&str>>, id: &str) -> bool {
    set.as_ref().is_none_or(|ids| ids.contains(id))
}

fn window(db: &Connection, query: &Query, set: &Option<HashSet<&str>>) -> Result<Option<Period>> {
    if let Window::Fixed { period } = &query.window {
        period.range()?;
        return Ok(Some(period.clone()));
    }
    let mut stmt = db.prepare(
        "SELECT source_id,first_day FROM contributions WHERE view_id=?1
         AND definition=?2 AND first_day=last_day ORDER BY first_day DESC",
    ).map_err(err)?;
    let mut rows = stmt.query(params![query.view,query.definition]).map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        let id: String = row.get(0).map_err(err)?;
        if selected(set, &id) {
            let first: String = row.get(1).map_err(err)?;
            let period = Period { last: first.clone(), first };
            period.validate()?;
            return Ok(Some(period));
        }
    }
    Ok(None)
}


impl Catalog {
    pub fn summary(&self, expected: &Stamp, query: &Query) -> Result<Summary> {
        let db = self.db.unchecked_transaction().map_err(err)?;
        verify_schema(&db)?;
        let state = snapshot(&db)?;
        state.stamp.check(expected)?;
        let result = Self::scan(&db, &state, query, |_, _| Ok(()))?;
        db.commit().map_err(err)?;
        Ok(result)
    }

    // The optional blocks see only the complete documents accepted here.
    // Neither the second period nor the detail page can broaden this selection.
    fn scan(
        db: &Connection, state: &Snapshot, query: &Query,
        mut accept: impl FnMut(&Entry, &[Row]) -> Result<()>,
    ) -> Result<Summary> {
        let registry = &state.registry;
        let sources = query.sources.checked(registry)?;
        let view = registry.view(&query.view)?;
        let definition = view.definition(query.definition)?;
        let period = window(db, query, &sources)?;
        let mut groups = Groups::new(registry, definition, view.classic);
        let mut partial = BTreeSet::new();
        let mut other = BTreeSet::new();
        let mut documents = 0;
        let mut days = 0;
        let mut previous: Option<Period> = None;
        if let Some(bounds) = &period {
            let mut stmt = db.prepare(&format!("{SELECT} WHERE view_id=?1 AND first_day<=?3 AND last_day>=?2
                ORDER BY first_day,last_day,source_id")).map_err(err)?;
            let found = stmt.query_map(params![query.view,bounds.first,bounds.last], Entry::read).map_err(err)?;
            for result in found {
                let item = result.map_err(err)?;
                if !selected(&sources, &item.source) { continue; }
                registry.source(&item.source)?;
                view.definition(item.definition)?;
                item.period.validate()?;
                if item.definition != query.definition {
                    other.insert(item.definition);
                    continue;
                }
                if item.period.first < bounds.first || item.period.last > bounds.last {
                    partial.insert(item.period);
                    continue;
                }
                if previous.as_ref() != Some(&item.period) {
                    if previous.as_ref().is_some_and(|p| p.overlaps(&item.period)) {
                        return Err(OVERLAP.into());
                    }
                    let (first,last) = item.period.range()?;
                    days += (last - first).num_days() as usize + 1;
                    previous = Some(item.period.clone());
                }
                let doc = item.load(db, registry)?;
                documents += 1;
                groups.add(&doc)?;
                accept(&item, &doc.rows)?;
            }
        }
        let (total, divisions) = groups.finish()?;
        Ok(Summary {
            stamp: state.stamp.clone(), period, documents, days, divisions, total,
            excluded_versions: other.into_iter().collect(),
            partial: partial.into_iter().collect(),
        })
    }
}

impl super::exchange::Client {
    pub fn summary(&self, expected: &Stamp, query: &Query) -> Result<Summary> {
        self.catalog().summary(expected, query)
    }

    pub fn analyze(&self, expected: &Stamp, query: &Query, options: &AnalysisOptions) -> Result<ReportAnalysis> {
        self.catalog().analyze(expected, query, options)
    }
}

// Optional projections of the selected report. The ordinary table does not
// pay for a second date range, a time series or any individual row payload.
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ComparisonRule {
    Off {},
    Previous {},
    PreviousMonth {},
    Fixed { period: Period },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DetailPage {
    pub offset: usize,
    pub limit: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalysisOptions {
    pub trend: bool,
    pub comparison: ComparisonRule,
    pub detail: Option<DetailPage>,
}

#[derive(Debug, Serialize)]
pub struct ReportInterval {
    pub period: Period,
    pub documents: usize,
    pub metrics: Metrics,
}

#[derive(Debug, Serialize)]
pub struct ReportLine {
    pub source: String,
    pub period: Period,
    pub division: String,
    pub work: String,
    pub metrics: Metrics,
    pub out_of_range: bool,
}

#[derive(Debug, Serialize)]
pub struct ReportAnalysis {
    pub summary: Summary,
    pub baseline: Option<Summary>,
    pub trend: Vec<ReportInterval>,
    pub detail: Vec<ReportLine>,
}

const DATE_RANGE: &str = "Для такого периода нет предыдущих дат. Укажите даты сравнения.";
const SMALLER: &str = "Слишком много данных для одного ответа. Сократите период или выберите источники.";

impl ComparisonRule {
    fn resolve(&self, current: Option<&Period>) -> Result<Option<Period>> {
        if let Self::Fixed { period } = self {
            period.range()?;
        }
        let Some(period) = current else { return Ok(None) };
        let (start, end) = period.range()?;
        let (first, last) = match self {
            Self::Off {} => return Ok(None),
            Self::Fixed { period } => return Ok(Some(period.clone())),
            Self::Previous {} => {
                let days = (end - start).num_days() as u64 + 1;
                (start.checked_sub_days(Days::new(days)).ok_or(DATE_RANGE)?, start.pred_opt().ok_or(DATE_RANGE)?)
            }
            Self::PreviousMonth {} => {
                let last = start.with_day(1).and_then(|d| d.pred_opt()).ok_or(DATE_RANGE)?;
                (last.with_day(1).ok_or(DATE_RANGE)?, last)
            }
        };
        if first.year() < 1 { return Err(DATE_RANGE.into()); }
        Ok(Some(Period { first: first.to_string(), last: last.to_string() }))
    }
}

struct Blocks<'a> {
    spec: &'a Definition,
    classic: bool,
    options: &'a AnalysisOptions,
    current: Option<(Period, usize, Totals<'a>)>,
    trend: Vec<ReportInterval>,
    detail: Vec<ReportLine>,
    seen: usize,
    text_bytes: usize,
}

impl<'a> Blocks<'a> {
    fn finish_period(&mut self) -> Result<()> {
        if let Some((period, documents, totals)) = self.current.take() {
            if self.trend.len() >= 10_000 { return Err(SMALLER.into()); }
            self.trend.push(ReportInterval { period, documents, metrics: totals.finish()? });
        }
        Ok(())
    }

    fn accept(&mut self, input: &Entry, rows: &[Row]) -> Result<()> {
        if self.options.trend {
            // The scan is ordered by (first, last, source ID). Never divide
            // a weekly or monthly contribution among fictional daily points.
            if self.current.as_ref().is_some_and(|(p, ..)| p != &input.period) {
                self.finish_period()?;
            }
            let (_, count, totals) = self.current.get_or_insert_with(||
                (input.period.clone(), 0, Totals::new(self.spec, self.classic)));
            *count += 1;
            for row in rows { totals.row(row)?; }
        }
        if let Some(page) = &self.options.detail {
            let skip = page.offset.saturating_sub(self.seen);
            self.seen += rows.len();
            for row in rows.iter().skip(skip).take(page.limit - self.detail.len()) {
                self.text_bytes += row.work.len();
                if self.text_bytes > 8 * 1024 * 1024 { return Err(SMALLER.into()); }
                let mut totals = Totals::new(self.spec, self.classic);
                totals.row(row)?;
                let (metrics, out_of_range) = totals.detail()?;
                self.detail.push(ReportLine {
                    source: input.source.clone(), period: input.period.clone(),
                    division: row.division.clone(), work: row.work.clone(), metrics, out_of_range,
                });
            }
        }
        Ok(())
    }
}

impl Catalog {
    pub fn analyze(&self, expected: &Stamp, query: &Query, options: &AnalysisOptions) -> Result<ReportAnalysis> {
        if let Some(page) = &options.detail {
            if !(1..=1000).contains(&page.limit) || page.offset.checked_add(page.limit).is_none() {
                return Err("Недопустимые границы детализации.".into());
            }
        }
        let db = self.db.unchecked_transaction().map_err(err)?;
        verify_schema(&db)?;
        let state = snapshot(&db)?;
        state.stamp.check(expected)?;
        let view = state.registry.view(&query.view)?;
        let mut blocks = Blocks {
            spec: view.definition(query.definition)?, classic: view.classic, options,
            current: None, trend: Vec::new(), detail: Vec::new(), seen: 0, text_bytes: 0,
        };
        let summary = Self::scan(&db, &state, query, |entry, rows| blocks.accept(entry, rows))?;
        blocks.finish_period()?;
        let baseline = options.comparison.resolve(summary.period.as_ref())?.map(|period| {
            let previous = Query { window: Window::Fixed { period }, ..query.clone() };
            Self::scan(&db, &state, &previous, |_, _| Ok(()))
        }).transpose()?;
        db.commit().map_err(err)?;
        Ok(ReportAnalysis { summary, baseline, trend: blocks.trend, detail: blocks.detail })
    }
}
