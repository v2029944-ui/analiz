//! Comparison summaries and pages over two independent ranges.
use super::snapshot_cache::{fill_cached_range, SnapshotSize};
use super::*;

const COMPARISON_KEYS: &str = "SELECT MAX(
    (SELECT COUNT(DISTINCT key) FROM temp.an_combined),
    (SELECT COUNT(*) FROM temp.an_comparison))";

#[derive(Debug, Serialize)]
pub struct ComparisonValue {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub status: Option<String>,
    pub count: Option<ChangeMeasure>,
    pub amount: Option<ChangeMeasure>,
    pub average: AverageChange,
    /// Exact values of the sole usable side when a delta cannot be computed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available: Option<AnalysisTotals>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_before: Option<AnalysisTotals>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_after: Option<AnalysisTotals>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComparisonQuery {
    pub before: RangeQuery,
    pub after: RangeQuery,
    pub percent: f64,
    pub min_count: f64,
    pub min_amount: f64,
}
#[derive(Debug, Serialize)]
pub struct ComparisonSummary {
    pub before: RangeSummary,
    pub after: RangeSummary,
    pub values: i64,
    pub summary_average: AverageChange,
    pub count: Option<ChangeMeasure>,
    pub amount: Option<ChangeMeasure>,
    pub average: AverageChange,
}
#[derive(Debug, Serialize)]
pub struct DivisionPeriodChange {
    pub organization: String,
    pub before: AnalysisTotals,
    pub after: AnalysisTotals,
    pub before_complete: bool,
    pub after_complete: bool,
    pub before_observed: bool,
    pub after_observed: bool,
    pub count: Option<ChangeMeasure>,
    pub amount: Option<ChangeMeasure>,
}
#[derive(Debug, Serialize)]
pub struct WorkLeader {
    pub name: String,
    pub delta: f64,
    pub percent: Option<f64>,
    pub is_new: bool,
}
#[derive(Debug, Default, Serialize)]
pub struct WorkLeaders {
    pub up: Vec<WorkLeader>,
    pub down: Vec<WorkLeader>,
}
#[derive(Debug, Serialize)]
pub struct OrganizationComparisonRanges {
    pub before: Vec<OrganizationSummary>,
    pub after: Vec<OrganizationSummary>,
}

#[derive(Debug, Serialize)]
pub struct ComparisonDashboard {
    pub summary: ComparisonSummary,
    pub divisions: Vec<DivisionPeriodChange>,
    pub organization_ranges: OrganizationComparisonRanges,
    pub top_amount: Vec<ComparisonValue>,
    pub top_count: Vec<ComparisonValue>,
    pub amount_leaders: WorkLeaders,
    pub count_leaders: WorkLeaders,
    pub top_average: Vec<ComparisonValue>,
}

impl OrganizationSummary {
    fn by_name(&self, other: &Self) -> std::cmp::Ordering {
        self.org.cmp(&other.org)
    }

    fn compare_period(
        &mut self,
        base: &Self,
        query: &ComparisonQuery,
    ) -> Result<DivisionPeriodChange, String> {
        if base.org != self.org {
            return Err("Organization order changed".into());
        }
        let (old, new) = (&base.available_total, &self.available_total);
        let count = old
            .count
            .zip(new.count)
            .map(|(b, a)| measure(b, a, query.min_count, query.percent))
            .transpose()?;
        let amount = old
            .amount
            .zip(new.amount)
            .map(|(b, a)| measure(b, a, query.min_amount, query.percent))
            .transpose()?;
        let values = |change: &Option<ChangeMeasure>| {
            change
                .as_ref()
                .map_or([None, None], |m| [Some(m.delta), m.percent])
        };
        self.differences = Some(OrganizationDifferences {
            amount: values(&amount),
            count: values(&count),
            average: self.difference(base, "average")?,
        });
        Ok(DivisionPeriodChange {
            organization: base.org.clone(),
            before: base.total.clone(),
            after: self.total.clone(),
            before_complete: base.complete,
            after_complete: self.complete,
            before_observed: base.available_reports > 0,
            after_observed: self.available_reports > 0,
            count,
            amount,
        })
    }
}

// Both sides and the strict division totals must come from the same snapshot.
// Read each range once, in selection order, instead of querying per division.
fn comparison_organizations(
    tx: &Connection,
    scope: &AnalysisScope,
    query: &ComparisonQuery,
) -> Result<(Vec<DivisionPeriodChange>, OrganizationComparisonRanges), AnalysisReadError> {
    let mut before = super::ranges::organization_rows(tx, scope, 1, None, 101, true)?;
    if before.len() > 100 {
        return Err("Comparison exceeds 100 divisions".into());
    }
    let mut after = super::ranges::organization_rows(tx, scope, 2, None, 101, true)?;
    if before.len() != after.len() {
        return Err("Organization list changed".into());
    }
    let mut divisions = Vec::with_capacity(before.len());
    for (base, current) in before.iter().zip(&mut after) {
        divisions.push(current.compare_period(base, query)?);
    }
    // Division cards follow the selection. Paged range tables use SQLite BINARY order.
    before.sort_unstable_by(OrganizationSummary::by_name);
    after.sort_unstable_by(OrganizationSummary::by_name);
    Ok((divisions, OrganizationComparisonRanges { before, after }))
}

/// Rank individual source works even when the usual dashboard groups them.
fn dashboard_work_leaders(c: &Connection) -> Result<(WorkLeaders, WorkLeaders), String> {
    c.execute_batch("CREATE TEMP TABLE an_work_deltas AS
        WITH observed AS (
            SELECT selected.slot,v.org,x.work,SUM(x.count) quantity,SUM(x.amount) amount
            FROM (SELECT DISTINCT p.slot,v.start,v.report_id FROM an_periods p JOIN an_valid v ON v.start=p.start) selected
            CROSS JOIN report_rows x ON x.report_id=selected.report_id
            CROSS JOIN an_valid v ON v.org=x.organization AND v.start=selected.start AND v.report_id=selected.report_id
            GROUP BY selected.slot,v.org,x.work
        ), pairs AS (
            SELECT org,work,
                MAX(quantity) FILTER (WHERE slot=1) bq,MAX(quantity) FILTER (WHERE slot=2) aq,
                MAX(amount) FILTER (WHERE slot=1) ba,MAX(amount) FILTER (WHERE slot=2) aa,
                MAX(slot=1) has_base,MAX(slot=2) has_current
            FROM observed GROUP BY org,work
        ), comparable AS (
            SELECT work,has_base,
                CASE WHEN has_base THEN bq ELSE 0 END base_quantity,
                (CASE WHEN has_current THEN aq ELSE 0 END) -
                (CASE WHEN has_base THEN bq ELSE 0 END) quantity,
                CASE WHEN has_base THEN ba ELSE 0 END base_amount,
                (CASE WHEN has_current THEN aa ELSE 0 END) -
                (CASE WHEN has_base THEN ba ELSE 0 END) amount
            FROM pairs w
            WHERE (has_base OR NOT EXISTS (SELECT 1 FROM an_missing m WHERE m.slot=1 AND m.org=w.org))
              AND (has_current OR NOT EXISTS (SELECT 1 FROM an_missing m WHERE m.slot=2 AND m.org=w.org))
        )
        SELECT work,SUM(quantity) quantity,SUM(amount) amount,
            SUM(base_quantity) FILTER (WHERE quantity IS NOT NULL) base_quantity,
            SUM(base_amount) FILTER (WHERE amount IS NOT NULL) base_amount,
            MAX(has_base)=0 is_new FROM comparable GROUP BY work").map_err(err)?;
    let rank = |metric: &str| -> Result<WorkLeaders, String> {
        let mut leaders = WorkLeaders::default();
        for (condition, order, destination) in [
            (">", "DESC", &mut leaders.up),
            ("<", "ASC", &mut leaders.down),
        ] {
            let sql = format!("SELECT work,{metric},base_{metric},is_new FROM an_work_deltas WHERE {metric} {condition} 0
                ORDER BY {metric} {order},work LIMIT 5");
            let mut stmt = c.prepare(&sql).map_err(err)?;
            let mut rows = stmt.query([]).map_err(err)?;
            while let Some(row) = rows.next().map_err(err)? {
                let delta = finite(row.get(1).map_err(err)?)?;
                let base = row.get::<_, Option<f64>>(2).map_err(err)?;
                let percent = base
                    .filter(|value| value.is_finite() && *value != 0.)
                    .map(|value| percentage(delta, value.abs()))
                    .filter(|value| value.is_finite());
                destination.push(WorkLeader {
                    name: row.get(0).map_err(err)?,
                    delta,
                    percent,
                    is_new: row.get(3).map_err(err)?,
                });
            }
        }
        Ok(leaders)
    };
    Ok((rank("amount")?, rank("quantity")?))
}

pub(super) fn comparison(
    c: &Connection,
    s: &AnalysisScope,
    q: &ComparisonQuery,
    org: Option<&str>,
) -> Result<(bool, bool), String> {
    prepare_comparison(c, s, q, org, fill_range)?;
    Ok((complete(c, 1, org)?, complete(c, 2, org)?))
}

fn prepare_comparison(
    c: &Connection,
    s: &AnalysisScope,
    q: &ComparisonQuery,
    org: Option<&str>,
    fill: fn(&Connection, &AnalysisScope, &RangeQuery, i64) -> Result<(), String>,
) -> Result<(), String> {
    if [q.percent, q.min_count, q.min_amount]
        .iter()
        .any(|x| !x.is_finite() || *x < 0.)
    {
        return Err("Invalid comparison thresholds".into());
    }
    org_check(c, s, org)?;
    fill(c, s, &q.before, 1)?;
    fill(c, s, &q.after, 2)?;
    c.execute_batch("CREATE TEMP TABLE an_comparison(key TEXT PRIMARY KEY,name TEXT,kind TEXT,bc REAL,ba REAL,cc REAL,ca REAL,b_known REAL,a_known REAL,b_paired REAL,a_paired REAL,same_source_work INTEGER,b_paired_amount REAL,a_paired_amount REAL,b_incomplete INTEGER,a_incomplete INTEGER) WITHOUT ROWID;").map_err(err)?;
    let table = if org.is_some() {
        "temp.an_values"
    } else {
        "temp.an_combined"
    };
    let predicate = if org.is_some() {
        "AND org=?1"
    } else {
        "AND ?1 IS NULL"
    };
    // Group values use all priced pairs. Source identity still gates partial deltas.
    // An absent work is zero only when all divisions that reported that work
    // on the other side have their reports for this interval.
    c.execute(&format!("INSERT INTO temp.an_comparison
        WITH b AS (SELECT * FROM {table} WHERE slot=1 {predicate}),
             a AS (SELECT * FROM {table} WHERE slot=2 {predicate}),
             keys AS (SELECT key FROM b UNION SELECT key FROM a),
             gaps AS (
                 SELECT v.key,MAX(m.slot=1) before_missing,MAX(m.slot=2) after_missing
                 FROM (SELECT DISTINCT slot,org FROM temp.an_missing WHERE ?1 IS NULL OR org=?1) m
                 JOIN temp.an_values v ON v.slot=3-m.slot AND v.org=m.org
                 GROUP BY v.key
             )
        SELECT keys.key,COALESCE(b.name,a.name),COALESCE(b.kind,a.kind),
            CASE WHEN b.key IS NOT NULL THEN b.count WHEN NOT COALESCE(g.before_missing,0) THEN 0.0 END,
            CASE WHEN b.key IS NOT NULL THEN b.amount WHEN NOT COALESCE(g.before_missing,0) THEN 0.0 END,
            CASE WHEN a.key IS NOT NULL THEN a.count WHEN NOT COALESCE(g.after_missing,0) THEN 0.0 END,
            CASE WHEN a.key IS NOT NULL THEN a.amount WHEN NOT COALESCE(g.after_missing,0) THEN 0.0 END,
            b.known_amount,a.known_amount,
            CASE WHEN b.kind='group' OR b.source_work IS NOT NULL THEN b.paired_count END,
            CASE WHEN a.kind='group' OR a.source_work IS NOT NULL THEN a.paired_count END,
            b.source_work IS NOT NULL AND b.source_work=a.source_work,b.paired_amount,a.paired_amount,
            COALESCE(b.quantified_rows<b.report_rows,0),COALESCE(a.quantified_rows<a.report_rows,0)
        FROM keys LEFT JOIN b USING(key) LEFT JOIN a USING(key) LEFT JOIN gaps g USING(key)"),[org]).map_err(err)?;
    let before_zero = complete(c, 1, org)?.then_some(0.0);
    let after_zero = complete(c, 2, org)?.then_some(0.0);
    if super::workspace::tree_indexed(c)? {
        c.execute("INSERT INTO temp.an_comparison
            SELECT s.key,s.name,s.kind,?1,?1,?2,?2,NULL,NULL,NULL,NULL,0,NULL,NULL,0,0 FROM an_scope_selections s
            WHERE NOT EXISTS(SELECT 1 FROM an_comparison a WHERE a.key=s.key)",params![before_zero,after_zero]).map_err(err)?;
    } else {
        c.execute("INSERT INTO temp.an_comparison
            SELECT 'absent:'||f.item,f.item,'work',?2,?2,?3,?3,NULL,NULL,NULL,NULL,0,NULL,NULL,0,0
            FROM analysis_filter_items f WHERE f.id=?1 AND NOT EXISTS(SELECT 1 FROM temp.an_comparison a WHERE a.name=f.item)",
            params![s.names,before_zero,after_zero]).map_err(err)?;
    }
    Ok(())
}
pub(super) fn comparison_value(
    r: &rusqlite::Row<'_>,
    q: &ComparisonQuery,
    b: bool,
    a: bool,
) -> Result<ComparisonValue, String> {
    let bc: Option<f64> = r.get(3).map_err(err)?;
    let ba: Option<f64> = r.get(4).map_err(err)?;
    let cc: Option<f64> = r.get(5).map_err(err)?;
    let ca: Option<f64> = r.get(6).map_err(err)?;
    let bt = totals(
        if r.get::<_, bool>("b_incomplete").map_err(err)? {
            None
        } else {
            bc
        },
        ba,
        b,
    )?;
    let at = totals(
        if r.get::<_, bool>("a_incomplete").map_err(err)? {
            None
        } else {
            cc
        },
        ca,
        a,
    )?;
    Ok(ComparisonValue {
        key: r.get(0).map_err(err)?,
        name: r.get(1).map_err(err)?,
        kind: r.get(2).map_err(err)?,
        status: if b && a {
            bc.zip(cc).map(|(b, c)| status(b, ba, c, ca))
        } else {
            None
        },
        count: if b && a {
            bc.zip(cc)
                .map(|(b, c)| measure(b, c, q.min_count, q.percent))
                .transpose()?
        } else {
            None
        },
        amount: if b && a {
            ba.zip(ca)
                .map(|(b, a)| measure(b, a, q.min_amount, q.percent))
                .transpose()?
        } else {
            None
        },
        average: average_change(bt.average, at.average, q.percent)?,
        observed_before: None,
        observed_after: None,
        available: match (b, a) {
            (true, false) => Some(bt),
            (false, true) => Some(at),
            _ => None,
        },
    })
}
pub(super) const COMPARISON_COLUMNS: &str =
    "key,name,kind,bc,ba,cc,ca,b_known,a_known,b_paired,a_paired,same_source_work,b_paired_amount,a_paired_amount,b_incomplete,a_incomplete";

fn observed_comparison_value(
    row: &rusqlite::Row<'_>,
    q: &ComparisonQuery,
    before_observed: bool,
    after_observed: bool,
) -> Result<ComparisonValue, String> {
    let mut value = comparison_value(row, q, before_observed, after_observed)?;
    let base = paired_quantity_totals(
        row.get(3).map_err(err)?,
        row.get(4).map_err(err)?,
        row.get(7).map_err(err)?,
        (row.get(9).map_err(err)?, row.get(12).map_err(err)?),
        row.get(14).map_err(err)?,
        before_observed,
    )?;
    let current = paired_quantity_totals(
        row.get(5).map_err(err)?,
        row.get(6).map_err(err)?,
        row.get(8).map_err(err)?,
        (row.get(10).map_err(err)?, row.get(13).map_err(err)?),
        row.get(15).map_err(err)?,
        after_observed,
    )?;
    if let (Some(bc), Some(cc)) = (base.count, current.count) {
        value.status = Some(
            status_with_observed_amounts(
                bc,
                row.get(4).map_err(err)?,
                cc,
                row.get(6).map_err(err)?,
                base.amount,
                current.amount,
            )
            .into(),
        );
    }
    value.amount = base
        .amount
        .zip(current.amount)
        .map(|(b, a)| measure(b, a, q.min_amount, q.percent))
        .transpose()?;
    let same_work = row
        .get::<_, Option<bool>>(11)
        .map_err(err)?
        .unwrap_or(false);
    value.average = match comparable_averages(&base, &current, same_work) {
        Some((before, after)) => average_change(Some(before), Some(after), q.percent)?,
        None => AverageChange {
            base: base.average,
            current: current.average,
            delta: None,
            percent: None,
            flags: None,
        },
    };
    value.observed_before = Some(base);
    value.observed_after = Some(current);
    Ok(value)
}

impl Analytics<'_> {
    pub(super) fn analysis_comparison_summary(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &ComparisonQuery,
    ) -> Result<ComparisonSummary, String> {
        self.with_cached_snapshot(
            expected,
            s,
            json!(["comparison", q, None::<&str>]),
            SnapshotSize::filled_ranges(COMPARISON_KEYS),
            |tx| prepare_comparison(tx, s, q, None, fill_cached_range),
            |tx| {
                let b = range_summary(tx, s, 1)?;
                let a = range_summary(tx, s, 2)?;
                let count = if let (Some(b), Some(a)) = (b.total.count, a.total.count) {
                    Some(measure(b, a, q.min_count, q.percent)?)
                } else {
                    None
                };
                let amount = if let (Some(b), Some(a)) = (b.total.amount, a.total.amount) {
                    Some(measure(b, a, q.min_amount, q.percent)?)
                } else {
                    None
                };
                let average = average_change(b.total.average, a.total.average, q.percent)?;
                Ok(ComparisonSummary {
                    summary_average: average_change(
                        b.total.known_average(),
                        a.total.known_average(),
                        q.percent,
                    )?,
                    before: b,
                    after: a,
                    values: count_sql(tx, "SELECT COUNT(*) FROM temp.an_comparison")?,
                    count,
                    amount,
                    average,
                })
            },
        )
    }
    pub fn analysis_comparison_dashboard(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &ComparisonQuery,
        include_work_leaders: bool,
    ) -> Result<ComparisonDashboard, AnalysisReadError> {
        self.with_cached_snapshot(
            expected, s, json!(["comparison", q, None::<&str>]),
            SnapshotSize::filled_ranges(COMPARISON_KEYS),
            |tx| prepare_comparison(tx, s, q, None, fill_cached_range),
            |tx| {
                let (before_complete, after_complete) = (complete(tx, 1, None)?, complete(tx, 2, None)?);
                let before = range_summary(tx, s, 1)?;
                let after = range_summary(tx, s, 2)?;
                let count = if let (Some(b), Some(a)) = (before.available_total.count, after.available_total.count) {
                    Some(measure(b, a, q.min_count, q.percent)?)
                } else { None };
                let amount = if let (Some(b), Some(a)) = (before.available_total.amount, after.available_total.amount) {
                    Some(measure(b, a, q.min_amount, q.percent)?)
                } else { None };
                let base_totals = &before.available_total;
                let current_totals = &after.available_total;
                let partial = !before.complete || !after.complete
                    || base_totals.partial_average_quantity.is_some() || current_totals.partial_average_quantity.is_some();
                let average = if self.daily_data.is_some() && partial
                    && !same_priced_sample(tx, "SELECT slot,org,source_work name FROM temp.an_values WHERE paired_count IS NOT NULL")?
                {
                    AverageChange {
                        base: base_totals.average, current: current_totals.average,
                        delta: None, percent: None, flags: None,
                    }
                } else {
                    observed_average_change(&before, &after, q.percent)?
                };
                let summary = ComparisonSummary {
                    summary_average: average_change(base_totals.known_average(), current_totals.known_average(), q.percent)?,
                    before, after,
                    values: count_sql(tx, "SELECT COUNT(*) FROM temp.an_comparison")?,
                    count, amount, average,
                };
                let (divisions, organization_ranges) = comparison_organizations(tx, s, q)?;
                let mut top_amount=Vec::new();
                let mut top_count=Vec::new();
                let mut top_average=Vec::new();
                if summary.before.available_reports > 0 && summary.after.available_reports > 0 {
                    for metric in ["amount","count"] {
                        let sql = format!("SELECT {COMPARISON_COLUMNS} FROM temp.an_comparison
                            WHERE (?1='count' AND bc IS NOT NULL AND cc IS NOT NULL)
                               OR (?1='amount' AND coalesce(ba,b_known) IS NOT NULL AND coalesce(ca,a_known) IS NOT NULL)
                            ORDER BY ABS(CASE WHEN ?1='amount' THEN coalesce(ca,a_known)-coalesce(ba,b_known)
                                              ELSE cc-bc END) DESC, key ASC LIMIT 12");
                        let mut ranking = tx.prepare(&sql)?;
                        let mut values=ranking.query([metric])?;
                        while let Some(row)=values.next()? {
                            let mut item=observed_comparison_value(row,q,true,true)?;
                            if !(before_complete && after_complete) {
                                item.status = None;
                            }
                            if metric=="amount" {top_amount.push(item);}
                            else {top_count.push(item);}
                        }
                    }
                    let sql = format!("WITH averages AS (
                        SELECT {COMPARISON_COLUMNS},
                               CASE WHEN ba IS NOT NULL AND b_incomplete=0 AND bc>0 THEN ba/bc
                                    WHEN b_paired>0 THEN b_paired_amount/b_paired END AS before_average,
                               CASE WHEN ca IS NOT NULL AND a_incomplete=0 AND cc>0 THEN ca/cc
                                    WHEN a_paired>0 THEN a_paired_amount/a_paired END AS after_average
                        FROM temp.an_comparison
                    )
                    SELECT {COMPARISON_COLUMNS} FROM averages
                    WHERE ((ba IS NOT NULL AND ca IS NOT NULL AND b_incomplete=0 AND a_incomplete=0) OR same_source_work)
                      AND before_average<>after_average
                    ORDER BY abs(after_average-before_average) DESC,key LIMIT 12");
                    let mut ranking = tx.prepare(&sql)?;
                    let mut rows = ranking.query([])?;
                    while let Some(row) = rows.next()? {
                        let mut item = observed_comparison_value(row, q, true, true)?;
                        if !(before_complete && after_complete) {
                            item.status = None;
                        }
                        top_average.push(item);
                    }
                }
                let (amount_leaders, count_leaders) = if include_work_leaders && s.names.is_none() && summary.before.available_reports > 0 && summary.after.available_reports > 0 {
                    dashboard_work_leaders(tx)?
                } else {
                    (WorkLeaders::default(), WorkLeaders::default())
                };
                Ok(ComparisonDashboard {
                    summary, divisions, organization_ranges, top_amount, top_count,
                    top_average, amount_leaders, count_leaders,
                })
            },
        )
    }
    pub fn analysis_comparison_window(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &ComparisonQuery,
        org: Option<&str>,
        page_index: usize,
        size: usize,
    ) -> Result<SqlPage<ComparisonValue>, AnalysisReadError> {
        let limit = cap(size)?;
        self.with_cached_snapshot(
            expected, s, json!(["comparison", q, org]),
            SnapshotSize::filled_ranges(COMPARISON_KEYS),
            |tx| prepare_comparison(tx, s, q, org, fill_cached_range),
            |tx| {
                let (before, after) = (complete(tx, 1, org)?, complete(tx, 2, org)?);
                let total_rows=count_sql(tx,"SELECT count(*) FROM temp.an_comparison")?;
                let offset=crate::storage::direct_page_offset(page_index,size,total_rows)?;
                let b_observed = observed_reports(tx,1,org)?;
                let a_observed = observed_reports(tx,2,org)?;
                let mut statement=tx.prepare(&format!("SELECT {COMPARISON_COLUMNS} FROM temp.an_comparison ORDER BY key LIMIT ?1 OFFSET ?2"))?;
                let mut result=statement.query(params![limit,offset])?;
                let mut rows=Vec::new();
                while let Some(row)=result.next()? {
                    let mut value = observed_comparison_value(row,q,b_observed,a_observed)?;
                    if !(before && after) {
                        value.status = None;
                    }
                    rows.push(value);
                }
                Ok(SqlPage {rows,total_rows})
            },
        )
    }
    pub fn analysis_comparison_page(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &ComparisonQuery,
        org: Option<&str>,
        after: Option<&str>,
        size: usize,
    ) -> Result<Vec<ComparisonValue>, String> {
        let n = cap(size)?;
        if let Some(a) = after {
            key_bound(a)?;
        }
        self.with_cached_snapshot(
            expected, s, json!(["comparison", q, org]),
            SnapshotSize::filled_ranges(COMPARISON_KEYS),
            |tx| prepare_comparison(tx, s, q, org, fill_cached_range),
            |tx| {
                let (b, a) = (complete(tx, 1, org)?, complete(tx, 2, org)?);
                let mut stmt=tx.prepare("SELECT key,name,kind,bc,ba,cc,ca,b_incomplete,a_incomplete FROM temp.an_comparison WHERE (?1 IS NULL OR key>?1) ORDER BY key LIMIT ?2").map_err(err)?;
                let mut rows = stmt.query(params![after, n]).map_err(err)?;
                let mut out = Vec::new();
                while let Some(r) = rows.next().map_err(err)? {
                    out.push(comparison_value(r, q, b, a)?);
                }
                Ok(out)
            },
        )
    }
}

impl Storage {
    pub fn analysis_comparison_summary(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &ComparisonQuery,
    ) -> Result<ComparisonSummary, String> {
        self.analysis().analysis_comparison_summary(expected, s, q)
    }

    /// One bounded, revision-consistent comparison of two exact date ranges.
    /// Totals and work rankings compare observed reports in both ranges.
    /// Division comparisons still require complete coverage for that division.
    pub fn analysis_comparison_dashboard(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &ComparisonQuery,
    ) -> Result<ComparisonDashboard, String> {
        self.analysis_comparison_dashboard_with_leaders(expected, s, q, false)
    }

    pub fn analysis_comparison_dashboard_with_leaders(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &ComparisonQuery,
        include_work_leaders: bool,
    ) -> Result<ComparisonDashboard, String> {
        self.analysis()
            .analysis_comparison_dashboard(expected, s, q, include_work_leaders)
            .map_err(Into::into)
    }

    pub fn analysis_comparison_window(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &ComparisonQuery,
        org: Option<&str>,
        page_index: usize,
        size: usize,
    ) -> Result<SqlPage<ComparisonValue>, String> {
        self.analysis()
            .analysis_comparison_window(expected, s, q, org, page_index, size)
            .map_err(Into::into)
    }

    pub fn analysis_comparison_page(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &ComparisonQuery,
        org: Option<&str>,
        after: Option<&str>,
        size: usize,
    ) -> Result<Vec<ComparisonValue>, String> {
        self.analysis()
            .analysis_comparison_page(expected, s, q, org, after, size)
    }
}
