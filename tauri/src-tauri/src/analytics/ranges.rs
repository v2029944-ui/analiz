//! Range summaries, ranking and paged report evidence.
use super::*;

#[derive(Debug, Serialize)]
pub struct RangeSummary {
    pub metric_status: MetricStatus,
    pub single_missing: Option<MissingPeriod>,
    pub complete: bool,
    pub periods: i64,
    pub organizations: i64,
    pub missing: i64,
    pub values: i64,
    /// Complete totals: always null when any required report is missing.
    pub total: AnalysisTotals,
    /// Reports actually observed inside the requested range and scope.
    pub available_reports: i64,
    /// Observed-only totals, never an estimate for missing reports; null if no reports.
    pub available_total: AnalysisTotals,
    pub amount_missing_rows: bool,
    pub quantity_missing_rows: bool,
    pub report_rows: i64,
    pub priced_rows: i64,
    pub invalid_reports: i64,
    pub duplicate_issues: i64,
    pub overlap_issues: i64,
    pub import_warning_reports: i64,
}

#[derive(Debug, Serialize)]
pub struct RankingSummary {
    pub complete: bool,
    pub rows: Vec<RangeValue>,
}
#[derive(Debug, Serialize)]
pub struct RangeValue {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub count: Option<f64>,
    pub amount: Option<f64>,
    pub average: Option<f64>,
    pub active: bool,
}
#[derive(Debug, Serialize)]
pub struct MissingPeriod {
    pub org: String,
    pub start: String,
}
#[derive(Debug, Serialize)]
pub struct OrganizationDifferences {
    pub amount: [Option<f64>; 2],
    pub count: [Option<f64>; 2],
    pub average: [Option<f64>; 2],
}

#[derive(Debug, Serialize)]
pub struct OrganizationSummary {
    pub metric_status: MetricStatus,
    pub available_reports: i64,
    pub org: String,
    pub amount_share: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub differences: Option<OrganizationDifferences>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub average_source_work: Option<String>,
    pub complete: bool,
    pub missing: i64,
    pub amount_missing_rows: bool,
    pub quantity_missing_rows: bool,
    pub total: AnalysisTotals,
    pub available_total: AnalysisTotals,
}

impl OrganizationSummary {
    // Shared row layout in the division dashboard, the per-work table and CSV.
    // Only the identity columns preceding the seven aggregates differ.
    pub(super) fn from_row(
        row: &rusqlite::Row<'_>,
        offset: usize,
        org: String,
        missing: i64,
        available_reports: i64,
    ) -> Result<Self, String> {
        let count = row.get(offset).map_err(err)?;
        let amount: Option<f64> = row.get(offset + 1).map_err(err)?;
        let known = row.get(offset + 2).map_err(err)?;
        let paired = (
            row.get(offset + 3).map_err(err)?,
            row.get(offset + 5).map_err(err)?,
        );
        let quantity_missing_rows = row.get(offset + 6).map_err(err)?;
        let complete = missing == 0 && available_reports > 0;
        let total = totals(
            if quantity_missing_rows { None } else { count },
            amount,
            complete,
        )?;
        let available_total = paired_quantity_totals(
            count,
            amount,
            known,
            paired,
            quantity_missing_rows,
            available_reports > 0,
        )?;
        Ok(Self {
            org,
            amount_share: None,
            differences: None,
            average_source_work: row.get(offset + 4).map_err(err)?,
            complete,
            missing,
            available_reports,
            amount_missing_rows: amount.is_none(),
            quantity_missing_rows,
            metric_status: MetricStatus::new(&total, &available_total, available_reports > 0),
            total,
            available_total,
        })
    }

    pub(super) fn set_amount_shares(
        rows: &mut [Self],
        full_amount: Option<f64>,
    ) -> Result<(), String> {
        let total = full_amount.unwrap_or_else(|| {
            rows.iter()
                .filter_map(|row| row.available_total.amount)
                .sum()
        });
        finite(total)?;
        for row in rows {
            row.amount_share = row
                .available_total
                .amount
                .filter(|_| total > 0.)
                .map(|amount| finite(percentage(amount, total)))
                .transpose()?;
        }
        Ok(())
    }

    pub(super) fn compare_within(
        rows: &mut [Self],
        base: &str,
        index: usize,
    ) -> Result<(), String> {
        let baseline = rows
            .get(index)
            .filter(|row| row.org == base)
            .ok_or("Organization order changed")?;
        let differences = rows
            .iter()
            .map(|row| row.differences_from(baseline))
            .collect::<Result<Vec<_>, _>>()?;
        for (row, metrics) in rows.iter_mut().zip(differences) {
            row.differences = Some(metrics);
        }
        Ok(())
    }

    pub(super) fn difference(
        &self,
        baseline: &Self,
        metric: &str,
    ) -> Result<[Option<f64>; 2], String> {
        let (base, current) = (&baseline.available_total, &self.available_total);
        let pair = match metric {
            "count" => base.count.zip(current.count),
            "amount" => base.amount.zip(current.amount),
            "average" => {
                let same_work = baseline
                    .average_source_work
                    .as_ref()
                    .zip(self.average_source_work.as_ref())
                    .is_some_and(|(b, a)| b == a);
                comparable_averages(base, current, same_work)
            }
            _ => return Err("Unknown comparison metric".into()),
        };
        let Some((before, after)) = pair else {
            return Ok([None, None]);
        };
        let change = super::changes::measure(before, after, 0., 0.)?;
        Ok([Some(change.delta), change.percent])
    }

    fn differences_from(&self, baseline: &Self) -> Result<OrganizationDifferences, String> {
        Ok(OrganizationDifferences {
            amount: self.difference(baseline, "amount")?,
            count: self.difference(baseline, "count")?,
            average: self.difference(baseline, "average")?,
        })
    }
}
#[derive(Debug, Serialize)]
pub struct AnalysisIssue {
    pub reason_code: Option<String>,
    pub report_id: String,
    pub org: String,
    pub kind: String,
    pub other_report_id: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueCursor {
    pub report_id: String,
    pub org: String,
    pub kind: String,
    pub other_report_id: String,
}
impl AnalysisIssue {
    pub fn cursor(&self) -> IssueCursor {
        IssueCursor {
            report_id: self.report_id.clone(),
            org: self.org.clone(),
            kind: self.kind.clone(),
            other_report_id: self.other_report_id.clone(),
        }
    }
}

pub(super) fn range_summary(
    c: &Connection,
    s: &AnalysisScope,
    slot: i64,
) -> Result<RangeSummary, String> {
    let organizations: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM analysis_filter_items WHERE id=?1",
            [&s.organizations],
            |r| r.get(0),
        )
        .map_err(err)?;
    let missing: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM temp.an_missing WHERE slot=?1",
            [slot],
            |r| r.get(0),
        )
        .map_err(err)?;
    let periods: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM temp.an_periods WHERE slot=?1",
            [slot],
            |r| r.get(0),
        )
        .map_err(err)?;
    type RangeAggregates = (
        i64,
        Option<f64>,
        Option<f64>,
        Option<f64>,
        Option<f64>,
        i64,
        i64,
        i64,
        Option<f64>,
    );
    let (values,count,amount,known_amount,paired_count,report_rows,priced_rows,quantified_rows,paired_amount):
        RangeAggregates = c.query_row(
        "SELECT COUNT(*),CASE WHEN COUNT(*)=0 THEN 0.0 ELSE SUM(count) END,
                CASE WHEN COUNT(*)=0 THEN 0 WHEN COUNT(amount)=COUNT(*) THEN SUM(amount) END,
                SUM(known_amount),SUM(paired_count),COALESCE(SUM(report_rows),0),COALESCE(SUM(priced_rows),0),COALESCE(SUM(quantified_rows),0),SUM(paired_amount)
         FROM temp.an_combined WHERE slot=?1",
        [slot], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?)),
    ).map_err(err)?;
    let complete = periods > 0 && organizations > 0 && missing == 0;
    let available_reports: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM temp.an_valid v
         JOIN temp.an_periods p ON p.slot=?1 AND p.start=v.start",
            [slot],
            |r| r.get(0),
        )
        .map_err(err)?;
    let single_missing = if missing == 1 {
        Some(
            c.query_row(
                "SELECT org,start FROM temp.an_missing WHERE slot=?1",
                [slot],
                |r| {
                    Ok(MissingPeriod {
                        org: r.get(0)?,
                        start: r.get(1)?,
                    })
                },
            )
            .map_err(err)?,
        )
    } else {
        None
    };
    let total = totals(
        if quantified_rows == report_rows {
            count
        } else {
            None
        },
        amount,
        complete,
    )?;
    let available_total = paired_quantity_totals(
        count,
        amount,
        known_amount,
        (paired_count, paired_amount),
        quantified_rows < report_rows,
        available_reports > 0,
    )?;
    Ok(RangeSummary {
        metric_status: MetricStatus::new(&total, &available_total, available_reports > 0),
        single_missing,
        complete,
        periods,
        organizations,
        missing,
        values,
        total,
        available_reports,
        available_total,
        quantity_missing_rows: quantified_rows < report_rows,
        amount_missing_rows: amount.is_none(),
        report_rows,
        priced_rows,
        invalid_reports: count_sql(
            c,
            "SELECT COUNT(*) FROM temp.an_issues WHERE kind='invalid'",
        )?,
        duplicate_issues: count_sql(
            c,
            "SELECT COUNT(*) FROM temp.an_issues WHERE kind='duplicate'",
        )?,
        overlap_issues: count_sql(
            c,
            "SELECT COUNT(*) FROM temp.an_issues WHERE kind='overlap'",
        )?,
        import_warning_reports: count_sql(
            c,
            "SELECT COUNT(DISTINCT report_id) FROM temp.an_candidates WHERE warned<>0",
        )?,
    })
}

pub(super) fn organization_rows(
    tx: &Connection,
    scope: &AnalysisScope,
    slot: i64,
    after: Option<&str>,
    limit: i64,
    selection_order: bool,
) -> Result<Vec<OrganizationSummary>, AnalysisReadError> {
    let mut statement = tx.prepare(
        "SELECT f.item,(SELECT COUNT(*) FROM temp.an_missing m WHERE slot=?4 AND m.org=f.item),
                CASE WHEN COUNT(v.key)=0 THEN 0.0 ELSE SUM(v.count) END,CASE WHEN COUNT(v.key)=0 THEN 0 WHEN COUNT(v.amount)=COUNT(v.key) THEN SUM(v.amount) END,
                SUM(v.known_amount),SUM(v.paired_count),
                CASE WHEN COUNT(v.source_work)=COUNT(v.paired_count) AND MIN(v.source_work)=MAX(v.source_work)
                     THEN MIN(v.source_work) END,
                SUM(v.paired_amount),COALESCE(SUM(v.quantified_rows)<SUM(v.report_rows),0)
         FROM analysis_filter_items f LEFT JOIN temp.an_values v ON v.slot=?4 AND v.org=f.item
         WHERE f.id=?1 AND (?2 IS NULL OR f.item>?2) GROUP BY f.item
         ORDER BY CASE WHEN ?5 THEN f.ordinal END, f.item LIMIT ?3",
    )?;
    let periods: i64 = tx.query_row(
        "SELECT COUNT(*) FROM temp.an_periods WHERE slot=?1",
        [slot],
        |row| row.get(0),
    )?;
    let mut rows = statement.query(params![
        scope.organizations,
        after,
        limit,
        slot,
        selection_order
    ])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let missing: i64 = row.get(1)?;
        result.push(OrganizationSummary::from_row(
            row,
            2,
            row.get(0)?,
            missing,
            periods - missing,
        )?);
    }
    // The denominator includes every selected division, even on later pages.
    let total: f64 = tx.query_row(
        "SELECT COALESCE(SUM(known_amount),0) FROM temp.an_combined WHERE slot=?1",
        [slot],
        |row| row.get(0),
    )?;
    OrganizationSummary::set_amount_shares(&mut result, Some(total))?;
    Ok(result)
}

pub(super) fn org_check(
    c: &Connection,
    s: &AnalysisScope,
    org: Option<&str>,
) -> Result<(), String> {
    if let Some(o) = org {
        bounded(o)?;
        let ok: bool = c
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM analysis_filter_items WHERE id=?1 AND item=?2)",
                params![s.organizations, o],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !ok {
            return Err("Organization is outside analysis scope".into());
        }
    }
    Ok(())
}
fn range_rows(
    c: &Connection,
    slot: i64,
    org: Option<&str>,
    after: Option<&str>,
    n: i64,
) -> Result<Vec<RangeValue>, String> {
    if let Some(k) = after {
        key_bound(k)?;
    }
    let available = complete(c, slot, org)?;
    let sql = if org.is_some() {
        "SELECT key,name,kind,count,amount,active FROM temp.an_values WHERE slot=?1 AND org=?2 AND (?3 IS NULL OR key>?3) ORDER BY key LIMIT ?4"
    } else {
        "SELECT key,name,kind,count,amount,active FROM temp.an_combined WHERE slot=?1 AND ?2 IS NULL AND (?3 IS NULL OR key>?3) ORDER BY key LIMIT ?4"
    };
    let mut stmt = c.prepare(sql).map_err(err)?;
    let mut rows = stmt.query(params![slot, org, after, n]).map_err(err)?;
    let mut out = Vec::new();
    while let Some(r) = rows.next().map_err(err)? {
        let t = totals(r.get(3).map_err(err)?, r.get(4).map_err(err)?, available)?;
        out.push(RangeValue {
            key: r.get(0).map_err(err)?,
            name: r.get(1).map_err(err)?,
            kind: r.get(2).map_err(err)?,
            count: t.count,
            amount: t.amount,
            average: t.average,
            active: r.get(5).map_err(err)?,
        })
    }
    Ok(out)
}

impl Analytics<'_> {
    pub fn analysis_ranking(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        org: Option<&str>,
        metric: &str,
        category: &str,
    ) -> Result<RankingSummary, String> {
        if !(matches!(metric, "amount" | "count")
            || (metric == "average" && matches!(category, "chart" | "selectable")))
        {
            return Err("Unknown ranking metric".into());
        }
        if !matches!(category, "all" | "work" | "group" | "selectable" | "chart") {
            return Err("Unknown ranking category".into());
        }
        self.with_range_snapshot(expected, s, q, |tx| {
            org_check(tx, s, org)?;
            let complete = complete(tx, 1, org)?;
            // The manual work filter accepts unique names of at most 512 UTF-8 bytes.
            // Apply the appropriate catalog before limiting the manual filter or the chart’s top-level series.
            let names_filter = if matches!(category, "selectable" | "chart") {
                create_name_catalog(tx, category == "chart")?;
                "AND key IN (SELECT key FROM unified_names)"
            } else {
                ""
            };
            let (table, division) = if org.is_some() {
                ("temp.an_values", "org=?3")
            } else {
                ("temp.an_combined", "?3 IS NULL")
            };
            let value = "CASE ?2
                WHEN 'count' THEN count
                WHEN 'average' THEN CASE
                    WHEN amount IS NOT NULL AND quantified_rows=report_rows AND count>0 THEN amount/count
                    WHEN source_work IS NOT NULL AND paired_count>0 THEN paired_amount/paired_count
                END
                ELSE coalesce(amount,known_amount) END";
            let (rank, limit, nonzero) = if category == "chart" {
                (value.to_string(), 10, format!("AND ({value}) <> 0"))
            } else {
                (format!("ABS({value})"), 12, String::new())
            };
            let sql = format!(
                "SELECT key,name,kind,count,amount,active,known_amount,
                        CASE WHEN source_work IS NOT NULL THEN paired_count END,paired_amount,quantified_rows<report_rows
                 FROM {table} WHERE slot=1 AND {division} AND (?1 IN ('all','selectable','chart') OR kind=?1) {names_filter}
                   AND (?1<>'selectable' OR ?2<>'count' OR count IS NOT NULL)
                   AND (?2='count' OR coalesce(amount,known_amount) IS NOT NULL) AND (?2<>'average' OR ({value}) IS NOT NULL) {nonzero}
                 ORDER BY {rank} DESC, key ASC LIMIT {limit}"
            );
            let mut stmt = tx.prepare(&sql).map_err(err)?;
            let mut cursor = stmt.query(params![category, metric, org]).map_err(err)?;
            let mut rows = Vec::new();
            while let Some(r) = cursor.next().map_err(err)? {
                let t = paired_quantity_totals(r.get(3).map_err(err)?, r.get(4).map_err(err)?,
                    r.get(6).map_err(err)?, (r.get(7).map_err(err)?, r.get(8).map_err(err)?), r.get(9).map_err(err)?, true)?;
                rows.push(RangeValue {
                    key: r.get(0).map_err(err)?,
                    name: r.get(1).map_err(err)?,
                    kind: r.get(2).map_err(err)?,
                    count: t.count,
                    amount: t.amount,
                    average: t.average,
                    active: r.get(5).map_err(err)?,
                });
            }
            Ok(RankingSummary { complete, rows })
        })
    }
    pub fn analysis_range_summary(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
    ) -> Result<RangeSummary, AnalysisReadError> {
        self.with_range_snapshot(expected, s, q, |tx| Ok(range_summary(tx, s, 1)?))
    }
    pub fn analysis_range_page(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        org: Option<&str>,
        after: Option<&str>,
        size: usize,
    ) -> Result<Vec<RangeValue>, String> {
        let n = cap(size)?;
        self.with_range_snapshot(expected, s, q, |tx| {
            org_check(tx, s, org)?;
            range_rows(tx, 1, org, after, n)
        })
    }
    pub(super) fn analysis_missing_page(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        after: Option<(&str, &str)>,
        size: usize,
    ) -> Result<Vec<MissingPeriod>, String> {
        let n = cap(size)?;
        let (org, start) = after.unwrap_or(("", ""));
        bounded(org)?;
        bounded(start)?;
        self.with_range_snapshot(expected, s, q, |tx| {
            let mut stmt=tx.prepare("SELECT org,start FROM temp.an_missing WHERE slot=1 AND (org,start)>(?1,?2) ORDER BY org,start LIMIT ?3").map_err(err)?;
            let result = stmt
                .query_map(params![org, start, n], |r| {
                    Ok(MissingPeriod {
                        org: r.get(0)?,
                        start: r.get(1)?,
                    })
                })
                .map_err(err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)?;
            Ok(result)
        })
    }
    pub fn analysis_organization_page(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        after: Option<&str>,
        size: usize,
    ) -> Result<Vec<OrganizationSummary>, AnalysisReadError> {
        let n = cap(size)?;
        if let Some(a) = after {
            bounded(a)?;
        }
        self.with_range_snapshot(expected, s, q, |tx| {
            organization_rows(tx, s, 1, after, n, false)
        })
    }
    pub(super) fn analysis_issue_page(
        &self,
        expected: i64,
        s: &AnalysisScope,
        after: Option<&IssueCursor>,
        size: usize,
    ) -> Result<Vec<AnalysisIssue>, String> {
        let n = cap(size)?;
        let empty = IssueCursor {
            report_id: "".into(),
            org: "".into(),
            kind: "".into(),
            other_report_id: "".into(),
        };
        let a = after.unwrap_or(&empty);
        for k in [&a.report_id, &a.org, &a.kind, &a.other_report_id] {
            bounded(k)?;
        }
        let mut c = self.database.connect()?;
        let tx = c.transaction().map_err(err)?;
        workspace(&tx, expected, s)?;
        let mut stmt=tx.prepare("SELECT report_id,org,kind,other_report_id,(SELECT issue FROM analysis_reports a WHERE a.report_id=an_issues.report_id) FROM temp.an_issues WHERE (?1=0 OR (report_id,org,kind,other_report_id)>(?2,?3,?4,?5)) ORDER BY report_id,org,kind,other_report_id LIMIT ?6").map_err(err)?;
        let out = stmt
            .query_map(
                params![
                    after.is_some(),
                    a.report_id,
                    a.org,
                    a.kind,
                    a.other_report_id,
                    n
                ],
                |r| {
                    Ok(AnalysisIssue {
                        reason_code: r.get(4)?,
                        report_id: r.get(0)?,
                        org: r.get(1)?,
                        kind: r.get(2)?,
                        other_report_id: r.get(3)?,
                    })
                },
            )
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(out)
    }
}

impl Storage {
    /// A small, sorted ranking of groups and works computed wholly in SQLite.
    /// Never show partial sums as a complete ranking; negative values remain
    /// distinguishable and ties have deterministic order.
    pub fn analysis_ranking(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        org: Option<&str>,
        metric: &str,
        category: &str,
    ) -> Result<RankingSummary, String> {
        self.analysis()
            .analysis_ranking(expected, s, q, org, metric, category)
    }

    pub fn analysis_range_summary(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
    ) -> Result<RangeSummary, String> {
        self.analysis()
            .analysis_range_summary(expected, s, q)
            .map_err(Into::into)
    }

    pub fn analysis_range_page(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        org: Option<&str>,
        after: Option<&str>,
        size: usize,
    ) -> Result<Vec<RangeValue>, String> {
        self.analysis()
            .analysis_range_page(expected, s, q, org, after, size)
    }

    pub fn analysis_missing_page(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        after: Option<(&str, &str)>,
        size: usize,
    ) -> Result<Vec<MissingPeriod>, String> {
        self.analysis()
            .analysis_missing_page(expected, s, q, after, size)
    }

    pub fn analysis_organization_page(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        after: Option<&str>,
        size: usize,
    ) -> Result<Vec<OrganizationSummary>, String> {
        self.analysis()
            .analysis_organization_page(expected, s, q, after, size)
            .map_err(Into::into)
    }

    pub fn analysis_issue_page(
        &self,
        expected: i64,
        s: &AnalysisScope,
        after: Option<&IssueCursor>,
        size: usize,
    ) -> Result<Vec<AnalysisIssue>, String> {
        self.analysis()
            .analysis_issue_page(expected, s, after, size)
    }
}

#[cfg(test)]
#[test]
fn empty_metrics_remain_unknown_in_a_present_report_and_missing_in_an_absent_one() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let mut stmt = conn
        .prepare("SELECT NULL, NULL, NULL, NULL, NULL, NULL, 1")
        .unwrap();
    let mut rows = stmt.query([]).unwrap();
    let row = rows.next().unwrap().unwrap();
    for (missing, reports, expected) in [(0, 1, "unknown"), (1, 0, "missing")] {
        let org = OrganizationSummary::from_row(row, 0, "A".into(), missing, reports).unwrap();
        let states = org.metric_status;
        assert_eq!(
            (states.count, states.amount, states.average),
            (expected, expected, expected)
        );
        assert_eq!(org.available_total.count, None);
        assert_eq!(org.available_total.amount, None);
        assert_eq!(org.complete, reports == 1);
    }
}
