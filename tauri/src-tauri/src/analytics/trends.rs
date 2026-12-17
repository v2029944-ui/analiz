//! Calendar bucket queries for timelines and daily rollups.
use super::snapshot_cache::{SnapshotSize, RANGE_KEYS};
use super::workspace::range_workspace;
use super::*;

#[derive(Debug, Serialize)]
pub struct DailyRollupPoint {
    pub start: String,
    pub days: i64,
    pub missing: i64,
    pub available_reports: i64,
    pub complete: bool,
    pub total: AnalysisTotals,
    pub available_total: AnalysisTotals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_quality: Option<String>,
    pub quantity_missing_rows: bool,
    pub amount_missing_rows: bool,
}
#[derive(Debug, Serialize)]
pub struct DailyRollupPage {
    pub granularity: String,
    pub points: Vec<DailyRollupPoint>,
    pub next_cursor: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct TimelinePoint {
    pub interval: ChartPeriod,
    pub metric_status: MetricStatus,
    pub first_start: String,
    pub last_start: String,
    pub has_activity: bool,
    pub start: String,
    pub periods: i64,
    pub missing: i64,
    pub total: AnalysisTotals,
    pub available_total: AnalysisTotals,
}
#[derive(Debug, Serialize)]
pub struct TimelineSummary {
    pub granularity: String,
    pub points: Vec<TimelinePoint>,
    pub zero_buckets_with_nonzero_works: Vec<String>,
    pub buckets_with_reports: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct WorkTrendSummary {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub granularity: String,
    pub points: Vec<TimelinePoint>,
}
impl TimelinePoint {
    // The total, work and organization queries select the same twelve columns.
    fn from_row(
        row: &rusqlite::Row<'_>,
        report_type: &str,
        grouping: &str,
        organizations: i64,
    ) -> Result<Self, AnalysisReadError> {
        let start: String = row.get(0)?;
        let periods: i64 = row.get(1)?;
        let missing: i64 = row.get(2)?;
        let count = row.get(3)?;
        let amount = row.get(4)?;
        let first_start: String = row.get(6)?;
        let last_start: String = row.get(7)?;
        let incomplete: bool = row.get(11)?;
        let has_reports = missing < periods * organizations;
        let total = totals(if incomplete { None } else { count }, amount, missing == 0)?;
        let available_total = paired_quantity_totals(
            count,
            amount,
            row.get(8)?,
            (row.get(9)?, row.get(10)?),
            incomplete,
            has_reports,
        )?;
        Ok(Self {
            interval: ChartPeriod::from_bucket(
                &start,
                &first_start,
                &last_start,
                report_type,
                grouping,
            )?,
            metric_status: MetricStatus::new(&total, &available_total, has_reports),
            start,
            first_start,
            last_start,
            has_activity: row.get(5)?,
            periods,
            missing,
            total,
            available_total,
        })
    }
}
#[derive(Debug, Serialize)]
pub struct OrganizationTrendSeries {
    pub organization: String,
    pub points: Vec<TimelinePoint>,
}
#[derive(Debug, Serialize)]
pub struct OrganizationTrends {
    pub granularity: String,
    pub selected_organizations: i64,
    pub series: Vec<OrganizationTrendSeries>,
    pub buckets_with_reports: Vec<String>,
}

const MAX_TIMELINE_POINTS: usize = 124;
const MAX_DAILY_TIMELINE_POINTS: usize = 366;
const MAX_TREND_ORGANIZATIONS: usize = 8;

pub(super) fn timeline_point_limit(mode: i64, grouping: Option<&str>) -> usize {
    if mode == 0 && grouping == Some("day") {
        MAX_DAILY_TIMELINE_POINTS
    } else {
        MAX_TIMELINE_POINTS
    }
}

pub(super) fn timeline_grouping(
    s: &AnalysisScope,
    q: &RangeQuery,
    grouping: Option<&str>,
    periods: i64,
    allow_partial: bool,
) -> Result<(i64, &'static str), String> {
    let Some(grouping) = grouping else {
        return Ok(if periods > 120 {
            (1, "month")
        } else {
            (0, "period")
        });
    };
    if s.report_type != "day" {
        return Err("Calendar grouping requires daily sources".into());
    }
    let (from, to) = range_bounds("day", q)?;
    match grouping {
        "day" => Ok(if periods > MAX_DAILY_TIMELINE_POINTS as i64 {
            (1, "month")
        } else {
            (0, "period")
        }),
        "week"
            if allow_partial
                || (from.weekday() == chrono::Weekday::Mon
                    && to.weekday() == chrono::Weekday::Sun) =>
        {
            let weeks = (periods + i64::from(from.weekday().num_days_from_monday()) + 6) / 7;
            Ok(if weeks > MAX_TIMELINE_POINTS as i64 {
                (1, "month")
            } else {
                (2, "week")
            })
        }
        "month"
            if allow_partial
                || (from.day() == 1 && to.succ_opt().is_some_and(|d| d.day() == 1)) =>
        {
            Ok((1, "month"))
        }
        "year" if from.month() == 1 && from.day() == 1 && to.month() == 12 && to.day() == 31 => {
            Ok((3, "year"))
        }
        _ => Err("Select aligned full calendar periods for daily grouping".into()),
    }
}

// A missing analytic value may still have a stored report. Keep incomplete,
// duplicate and overlapping reports visible, even if none can supply a value.
// Invalid reports have no trusted organization index, so keep their dates for
// every organization selection. Weekly reports can overlap within six days.
pub(super) fn fill_timeline_report_buckets(
    c: &Connection,
    mode: i64,
    s: &AnalysisScope,
) -> Result<(), String> {
    c.execute_batch(
        "CREATE TEMP TABLE timeline_report_buckets(label TEXT PRIMARY KEY) WITHOUT ROWID;",
    )
    .map_err(err)?;
    let period_index = ReportPeriodIndex::detect(c)?;
    c.execute(&period_index.sql(concat!(r#"
        WITH bounds AS (
            SELECT "#, sql_timeline_bucket!("start"), r#" AS label,
                   CASE WHEN ?2='week' THEN date(start,'-6 days') ELSE start END AS first_start,
                   CASE WHEN ?2='week' THEN date(start,'+6 days') ELSE start END AS last_start
            FROM temp.an_periods WHERE slot=1
        )
        INSERT INTO temp.timeline_report_buckets
        SELECT DISTINCT b.label FROM bounds b
        WHERE EXISTS (
            SELECT 1 FROM analysis_filter_items f CROSS JOIN temp.an_candidates a
            WHERE f.id=?3 AND a.org=f.item AND a.start BETWEEN b.first_start AND b.last_start
        ) OR EXISTS (
            SELECT 1 FROM reports r INDEXED BY reports_by_period JOIN analysis_reports a ON a.report_id=r.id
            WHERE r.report_type=?2 AND r.period_start BETWEEN b.first_start AND b.last_start AND a.valid=0
        )"#)), params![mode, &s.report_type, &s.organizations]).map_err(err)?;
    Ok(())
}

fn timeline_report_buckets(
    c: &Connection,
    mode: i64,
    s: &AnalysisScope,
) -> Result<Vec<String>, String> {
    fill_timeline_report_buckets(c, mode, s)?;
    let mut stmt = c
        .prepare("SELECT label FROM temp.timeline_report_buckets ORDER BY label")
        .map_err(err)?;
    let rows = stmt.query_map([], |row| row.get(0)).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

// Aggregate missing evidence separately to avoid multiplying amounts by detail rows.
pub(super) const TIMELINE_BUCKET_TOTALS: &str = concat!(
    r#"
            WITH buckets AS (
                SELECT "#,
    sql_timeline_bucket!("start"),
    r#" AS label,
                       COUNT(*) AS periods, MIN(start) AS first_start, MAX(start) AS last_start
                FROM temp.an_periods WHERE slot=1 GROUP BY label
            ), missing AS (
                SELECT "#,
    sql_timeline_bucket!("start"),
    r#" AS label,
                       COUNT(*) AS missing
                FROM temp.an_missing WHERE slot=1 GROUP BY label
            ), values_by_bucket AS (
                SELECT "#,
    sql_timeline_bucket!("p.start"),
    r#" AS label,
                       SUM(x.count) AS count, CASE WHEN COUNT(x.amount)=COUNT(*) THEN SUM(x.amount) END AS amount, MAX(x.count IS NULL OR x.count<>0 OR x.amount IS NULL OR x.amount<>0) AS active, SUM(x.amount) AS known_amount, CASE WHEN MIN(x.work) FILTER (WHERE x.amount IS NOT NULL AND x.count IS NOT NULL)=MAX(x.work) FILTER (WHERE x.amount IS NOT NULL AND x.count IS NOT NULL) THEN SUM(x.count) FILTER (WHERE x.amount IS NOT NULL) END AS paired_count, SUM(x.amount) FILTER (WHERE x.count IS NOT NULL) AS paired_amount, COUNT(x.count)<COUNT(*) AS quantity_incomplete
                FROM temp.an_periods p
                JOIN temp.an_valid v ON v.start=p.start
                JOIN analysis_filter_items f ON f.id=?2 AND f.item=v.org
                JOIN report_rows x ON x.report_id=v.report_id AND x.organization=v.org
                LEFT JOIN an_scope_groups g ON g.work=x.work
                WHERE p.slot=1 AND (?3 IS NULL OR COALESCE(g.selected, EXISTS(
                    SELECT 1 FROM analysis_filter_items names
                    WHERE names.id=?3 AND names.item=COALESCE(g.name,x.work))))
                GROUP BY label
            )
            SELECT b.label,b.periods,COALESCE(m.missing,0),
                   CASE WHEN v.label IS NULL THEN 0.0 ELSE v.count END,CASE WHEN v.label IS NULL THEN 0 ELSE v.amount END, COALESCE(v.active,0), b.first_start, b.last_start, v.known_amount, v.paired_count, v.paired_amount,COALESCE(v.quantity_incomplete,0)
            FROM buckets b
            LEFT JOIN missing m ON m.label=b.label
            LEFT JOIN values_by_bucket v ON v.label=b.label
            ORDER BY b.label
        "#
);

// A nonzero work on another page keeps the period visible even when the
// selected works offset one another in the overall total.
fn zero_buckets_with_nonzero_works(
    conn: &Connection,
    mode: i64,
    scope: &AnalysisScope,
    points: &[TimelinePoint],
) -> Result<Vec<String>, String> {
    let candidates: Vec<_> = points
        .iter()
        .filter(|point| {
            point.missing == 0
                && point.has_activity
                && point.total.count == Some(0.)
                && point.total.amount == Some(0.)
        })
        .map(|point| point.start.as_str())
        .collect();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    conn.execute_batch(
        "CREATE TEMP TABLE trend_zero_buckets(label TEXT PRIMARY KEY) WITHOUT ROWID;",
    )
    .map_err(err)?;
    let mut insert = conn
        .prepare("INSERT INTO trend_zero_buckets VALUES(?1)")
        .map_err(err)?;
    for label in candidates {
        insert.execute([label]).map_err(err)?;
    }
    let mut stmt = conn
        .prepare(concat!(
            "WITH dates AS (
            SELECT start, ",
            sql_timeline_bucket!("start"),
            " AS label
            FROM an_periods WHERE slot=1
         ), nonzero AS (
            SELECT d.label FROM dates d JOIN trend_zero_buckets z USING(label)
            JOIN an_valid v ON v.start=d.start
            JOIN analysis_filter_items f ON f.id=?2 AND f.item=v.org
            JOIN report_rows x ON x.report_id=v.report_id AND x.organization=v.org
            LEFT JOIN an_scope_groups g ON g.work=x.work
            WHERE ?3 IS NULL OR COALESCE(g.selected, EXISTS(SELECT 1 FROM analysis_filter_items n
                WHERE n.id=?3 AND n.item=COALESCE(g.name,x.work)))
            GROUP BY d.label,CASE WHEN g.selected IS NULL THEN COALESCE(g.key,'work:'||x.work)
                ELSE 'work:'||x.work END
            HAVING SUM(x.count)<>0 OR SUM(x.amount)<>0
         ) SELECT DISTINCT label FROM nonzero ORDER BY label"
        ))
        .map_err(err)?;
    let rows = stmt
        .query_map(params![mode, &scope.organizations, &scope.names], |row| {
            row.get(0)
        })
        .map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

impl Analytics<'_> {
    pub(super) fn analysis_timeline(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
    ) -> Result<TimelineSummary, String> {
        self.analysis_timeline_grouped(expected, s, q, None)
            .map_err(Into::into)
    }
    pub fn analysis_timeline_grouped(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        grouping: Option<&str>,
    ) -> Result<TimelineSummary, AnalysisReadError> {
        self.with_cached_snapshot(
            expected,
            s,
            json!(["timeline", q]),
            SnapshotSize::range(RANGE_KEYS).bounded_to(q),
            |tx| fill_range(tx, s, q, 1),
            |tx| {
                let period_count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM temp.an_periods WHERE slot=1",
                    [],
                    |r| r.get(0),
                )?;
                let (mode, granularity) = timeline_grouping(s, q, grouping, period_count, true)?;
                let point_limit = timeline_point_limit(mode, grouping);
                let organizations = selected_organization_count(tx, s)?;
                let mut stmt = tx.prepare(TIMELINE_BUCKET_TOTALS)?;
                let mut rows = stmt.query(params![mode, &s.organizations, &s.names])?;
                let mut points = Vec::new();
                while let Some(row) = rows.next()? {
                    if points.len() >= point_limit {
                        return Err(
                            format!("Analysis timeline exceeds {point_limit} points").into()
                        );
                    }
                    points.push(TimelinePoint::from_row(
                        row,
                        &s.report_type,
                        granularity,
                        organizations,
                    )?);
                }
                let zero_buckets_with_nonzero_works =
                    zero_buckets_with_nonzero_works(tx, mode, s, &points)?;
                Ok(TimelineSummary {
                    granularity: granularity.into(),
                    points,
                    zero_buckets_with_nonzero_works,
                    buckets_with_reports: timeline_report_buckets(tx, mode, s)?,
                })
            },
        )
    }
    pub(super) fn analysis_organization_trends(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
    ) -> Result<OrganizationTrends, String> {
        self.analysis_organization_trends_grouped(expected, s, q, None)
            .map_err(Into::into)
    }
    pub fn analysis_organization_trends_grouped(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        grouping: Option<&str>,
    ) -> Result<OrganizationTrends, AnalysisReadError> {
        let mut c = self.database.connect_with_control(self.control)?;
        let tx = c.transaction()?;
        if let Some(data) = self.daily_data {
            super::super::read_model::check_analysis_revision(&tx, expected)?;
            data.install(&tx)?;
        }
        range_workspace(&tx, expected, s, q)?;
        let selected_organizations: i64 = tx.query_row(
            "SELECT COUNT(*) FROM analysis_filter_items WHERE id=?1",
            [&s.organizations],
            |r| r.get(0),
        )?;
        if selected_organizations > 8 {
            fill_range(&tx, s, q, 1)?;
        } else {
            super::workspace::fill_periods(&tx, s, q, 1)?;
        }
        let periods: i64 = tx.query_row(
            "SELECT COUNT(*) FROM temp.an_periods WHERE slot=1",
            [],
            |r| r.get(0),
        )?;
        let (mode, granularity) = timeline_grouping(s, q, grouping, periods, true)?;
        let point_limit = timeline_point_limit(mode, grouping);
        let total_limit = MAX_TREND_ORGANIZATIONS * point_limit;
        // Missing evidence and values are aggregated separately, otherwise
        // a join on detail rows duplicates both missing counts and amounts.
        let sql = concat!(
            r#"
            WITH selected AS (
                SELECT item AS org,ordinal FROM analysis_filter_items
                WHERE id=?2 ORDER BY ordinal LIMIT ?4
            ), buckets AS (
                SELECT "#,
            sql_timeline_bucket!("start"),
            r#" AS label,
                       COUNT(*) AS periods, MIN(start) AS first_start, MAX(start) AS last_start
                FROM temp.an_periods WHERE slot=1 GROUP BY label
            ), missing AS (
                SELECT org,
                       "#,
            sql_timeline_bucket!("start"),
            r#" AS label,
                       COUNT(*) AS missing
                FROM temp.an_missing WHERE slot=1
                GROUP BY org,label
            ), values_by_bucket AS (
                SELECT v.org,
                       "#,
            sql_timeline_bucket!("p.start"),
            r#" AS label,
                       SUM(x.count) AS count,CASE WHEN COUNT(x.amount)=COUNT(*) THEN SUM(x.amount) END AS amount, MAX(x.count IS NULL OR x.count<>0 OR x.amount IS NULL OR x.amount<>0) AS active, SUM(x.amount) AS known_amount, CASE WHEN MIN(x.work) FILTER (WHERE x.amount IS NOT NULL AND x.count IS NOT NULL)=MAX(x.work) FILTER (WHERE x.amount IS NOT NULL AND x.count IS NOT NULL) THEN SUM(x.count) FILTER (WHERE x.amount IS NOT NULL) END AS paired_count,
                       SUM(x.amount) FILTER (WHERE x.count IS NOT NULL) AS paired_amount,
                       COUNT(x.count)<COUNT(*) AS quantity_incomplete,
                       TOTAL(ABS(x.count)) AS absolute_count, TOTAL(ABS(x.amount)) AS absolute_amount
                FROM temp.an_periods p
                JOIN temp.an_valid v ON v.start=p.start
                JOIN selected s ON s.org=v.org
                JOIN report_rows x ON x.report_id=v.report_id AND x.organization=v.org
                LEFT JOIN an_scope_groups g ON g.work=x.work
                WHERE p.slot=1 AND (?3 IS NULL OR COALESCE(g.selected, EXISTS(
                    SELECT 1 FROM analysis_filter_items names
                    WHERE names.id=?3 AND names.item=COALESCE(g.name,x.work))))
                GROUP BY v.org,label
            )
            SELECT b.label,b.periods,COALESCE(m.missing,0),
                   CASE WHEN v.label IS NULL THEN 0.0 ELSE v.count END,CASE WHEN v.label IS NULL THEN 0 ELSE v.amount END, COALESCE(v.active,0), b.first_start, b.last_start, v.known_amount, v.paired_count,
                   v.paired_amount,COALESCE(v.quantity_incomplete,0),
                   s.org,COALESCE(v.absolute_count,0),COALESCE(v.absolute_amount,0)
            FROM selected s CROSS JOIN buckets b
            LEFT JOIN missing m ON m.org=s.org AND m.label=b.label
            LEFT JOIN values_by_bucket v ON v.org=s.org AND v.label=b.label
            ORDER BY s.ordinal,b.label
        "#
        );
        let mut stmt = tx.prepare(sql)?;
        let mut rows = stmt.query(params![
            mode,
            &s.organizations,
            &s.names,
            MAX_TREND_ORGANIZATIONS
        ])?;
        let mut series: Vec<OrganizationTrendSeries> = Vec::new();
        let mut count = 0_usize;
        let mut absolute_count = 0.0;
        let mut absolute_amount = 0.0;
        while let Some(row) = rows.next()? {
            absolute_count += row.get::<_, f64>(13)?;
            absolute_amount += row.get::<_, f64>(14)?;
            count += 1;
            if count > total_limit {
                return Err(format!("Organization timeline exceeds {total_limit} points").into());
            }
            let org: String = row.get(12)?;
            if series.last().is_none_or(|s| s.organization != org) {
                if series.len() >= MAX_TREND_ORGANIZATIONS {
                    return Err("Too many organization series".into());
                }
                series.push(OrganizationTrendSeries {
                    organization: org.clone(),
                    points: Vec::new(),
                });
            }
            let current = series.last_mut().ok_or("Missing organization series")?;
            if current.points.len() >= point_limit {
                return Err(format!("Organization series exceeds {point_limit} points").into());
            }
            current.points.push(TimelinePoint::from_row(
                row,
                &s.report_type,
                granularity,
                1,
            )?);
        }
        drop(rows);
        drop(stmt);
        // Absolute totals bound any subtotal. Keep the existing per-work and
        // range-wide overflow checks when the bound is close to the float limit.
        if selected_organizations <= 8
            && (absolute_count >= f64::MAX / 2.0 || absolute_amount >= f64::MAX / 2.0)
        {
            super::workspace::fill_range_values(&tx, s, 1)?;
        }
        Ok(OrganizationTrends {
            granularity: granularity.into(),
            selected_organizations,
            series,
            buckets_with_reports: timeline_report_buckets(&tx, mode, s)?,
        })
    }
    pub fn analysis_daily_rollup(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        granularity: &str,
        after: Option<&str>,
        page_size: usize,
    ) -> Result<DailyRollupPage, AnalysisReadError> {
        if s.report_type != "day" {
            return Err("Daily rollup requires indexed day reports".into());
        }
        if !matches!(granularity, "day" | "week" | "month" | "year") {
            return Err("Unknown daily rollup granularity".into());
        }
        if !(1..=60).contains(&page_size) {
            return Err("Daily rollup page must contain 1..=60 periods".into());
        }
        let (from, to) = range_bounds("day", q)?;
        match granularity {
            "week"
                if from.weekday() != chrono::Weekday::Mon
                    || to.weekday() != chrono::Weekday::Sun =>
            {
                return Err("Select complete Monday-through-Sunday weeks".into())
            }
            "month" if from.day() != 1 || to.succ_opt().is_none_or(|d| d.day() != 1) => {
                return Err("Select complete calendar months".into())
            }
            "year"
                if from.month() != 1 || from.day() != 1 || to.month() != 12 || to.day() != 31 =>
            {
                return Err("Select complete calendar years".into())
            }
            _ => {}
        }
        if let Some(cursor) = after {
            if !date(cursor).is_ok() || cursor < q.from.as_str() || cursor > q.to.as_str() {
                return Err("Invalid daily rollup cursor".into());
            }
        }
        self.with_snapshot(expected, s, |tx| {
            fill_range(tx, s, q, 1)?;
            self.daily_buckets(tx, s, granularity, after, page_size)
        })
    }

    // The calendar reads at most one year. Its daily, monthly and annual
    // projections share the same validated reports and transaction.
    pub(super) fn daily_buckets(
        &self,
        tx: &Connection,
        s: &AnalysisScope,
        granularity: &str,
        after: Option<&str>,
        page_size: usize,
    ) -> Result<DailyRollupPage, AnalysisReadError> {
        self.check_read_control()?;
        // The only dynamic SQL below is a fixed fragment selected by an enum.
        let bucket = match granularity {
            "day" => "start",
            "week" => sql_week_start!("start"),
            "month" => "substr(start,1,7)||'-01'",
            "year" => "substr(start,1,4)||'-01-01'",
            _ => return Err("Unknown daily rollup granularity".into()),
        };
        let bucket_valid = bucket.replace("start", "v.start");
        let source_quality = if granularity == "day"
            && self.daily_data.is_some_and(|d| d.source_id.is_some())
        {
            "(SELECT CASE WHEN q.issues IS NULL THEN 'unknown'
                         WHEN json_array_length(q.issues)>0 THEN 'warned' ELSE 'reviewed' END
             FROM temp.an_daily_source s JOIN main.daily_report_parts p ON p.source_id=s.id AND p.day=b.label
             LEFT JOIN main.daily_report_part_quality q ON q.day=p.day AND q.source_id=p.source_id)"
        } else {
            "NULL"
        };
        let sql = format!(
            "WITH buckets AS (
                SELECT {bucket} AS label, COUNT(*) AS days
                FROM temp.an_periods WHERE slot=1 GROUP BY label
            ), missing AS (
                SELECT {bucket} AS label, COUNT(*) AS absent
                FROM temp.an_missing WHERE slot=1 GROUP BY label
            ), observed AS (
                SELECT {bucket_valid} AS label, COUNT(*) AS reports
                FROM temp.an_valid v JOIN temp.an_periods p ON p.slot=1 AND p.start=v.start
                GROUP BY label
            ), sums AS (
                SELECT {bucket_valid} AS label,
                       CASE WHEN COUNT(x.row_index)=0 THEN 0.0 ELSE SUM(x.count) END AS total_count,
                       CASE WHEN COUNT(x.row_index)=0 THEN 0 WHEN COUNT(x.amount)=COUNT(x.row_index) THEN SUM(x.amount) END AS total_amount,
                       SUM(x.amount) AS known_amount,
                       CASE WHEN MIN(x.work) FILTER (WHERE x.amount IS NOT NULL AND x.count IS NOT NULL)=MAX(x.work) FILTER (WHERE x.amount IS NOT NULL AND x.count IS NOT NULL)
                            THEN SUM(x.count) FILTER (WHERE x.amount IS NOT NULL) END AS paired_count,
                       SUM(x.amount) FILTER (WHERE x.count IS NOT NULL) AS paired_amount,
                       COUNT(x.count)<COUNT(x.row_index) AS quantity_incomplete
                FROM temp.an_valid v
                JOIN temp.an_periods p ON p.slot=1 AND p.start=v.start
                LEFT JOIN report_rows x ON x.report_id=v.report_id AND x.organization=v.org
                AND (?3 IS NULL OR COALESCE(
                    (SELECT g.selected FROM an_scope_groups g WHERE g.work=x.work),
                    EXISTS(SELECT 1 FROM analysis_filter_items names
                        LEFT JOIN an_scope_groups g ON g.work=x.work
                        WHERE names.id=?3 AND names.item=COALESCE(g.name,x.work))))
                GROUP BY label
            )
            SELECT b.label,b.days,COALESCE(m.absent,0),COALESCE(o.reports,0),
                   CASE WHEN t.label IS NULL THEN 0.0 ELSE t.total_count END,
                   CASE WHEN t.label IS NULL THEN 0 ELSE t.total_amount END,t.known_amount,t.paired_count,
                   {source_quality},t.paired_amount,COALESCE(t.quantity_incomplete,0)
            FROM buckets b
            LEFT JOIN missing m ON m.label=b.label
            LEFT JOIN observed o ON o.label=b.label
            LEFT JOIN sums t ON t.label=b.label
            WHERE (?1 IS NULL OR b.label>?1)
            ORDER BY b.label LIMIT ?2"
        );
        let mut stmt = tx.prepare(&sql)?;
        let mut rows = stmt.query(params![after, (page_size + 1) as i64, &s.names])?;
        let mut points = Vec::new();
        while let Some(row) = rows.next()? {
            if points.len() > page_size {
                return Err("Daily rollup result exceeds page limit".into());
            }
            let missing: i64 = row.get(2)?;
            let available_reports: i64 = row.get(3)?;
            let amount: Option<f64> = row.get(5)?;
            let count: Option<f64> = row.get(4)?;
            let quantity_incomplete: bool = row.get(10)?;
            points.push(DailyRollupPoint {
                start: row.get(0)?,
                days: row.get(1)?,
                missing,
                available_reports,
                complete: missing == 0 && available_reports > 0,
                total: totals(
                    if quantity_incomplete { None } else { count },
                    amount,
                    missing == 0 && available_reports > 0,
                )?,
                available_total: paired_quantity_totals(
                    count,
                    amount,
                    row.get(6)?,
                    (row.get(7)?, row.get(9)?),
                    quantity_incomplete,
                    available_reports > 0,
                )?,
                source_quality: row.get(8)?,
                quantity_missing_rows: quantity_incomplete,
                amount_missing_rows: available_reports > 0 && amount.is_none(),
            });
        }
        let next_cursor = if points.len() > page_size {
            points.pop();
            points.last().map(|p| p.start.clone())
        } else {
            None
        };
        Ok(DailyRollupPage {
            granularity: granularity.into(),
            points,
            next_cursor,
        })
    }

    pub(super) fn analysis_work_timeline(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        organization: Option<&str>,
        key: &str,
    ) -> Result<WorkTrendSummary, String> {
        self.analysis_work_timeline_grouped(expected, s, q, organization, key, None)
    }
    pub(crate) fn analysis_work_timeline_grouped(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        organization: Option<&str>,
        key: &str,
        grouping: Option<&str>,
    ) -> Result<WorkTrendSummary, String> {
        key_bound(key)?;
        self.with_work_timelines(expected, s, q, organization, grouping, |read| {
            read.timeline(key)
        })
        .map_err(Into::into)
    }

    pub fn analysis_work_timelines_grouped(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        organization: Option<&str>,
        keys: &[String],
        grouping: Option<&str>,
    ) -> Result<Vec<WorkTrendSummary>, AnalysisReadError> {
        if !(1..=50).contains(&keys.len()) {
            return Err("Select 1..=50 works or groups for timelines".into());
        }
        for key in keys {
            key_bound(key)?;
        }
        self.check_read_control()?;
        self.with_work_timelines(expected, s, q, organization, grouping, |read| {
            keys.iter()
                .map(|key| {
                    self.check_read_control()?;
                    read.timeline(key)
                })
                .collect()
        })
    }

    fn with_work_timelines<T>(
        &self,
        expected: i64,
        scope: &AnalysisScope,
        range: &RangeQuery,
        organization: Option<&str>,
        grouping: Option<&str>,
        read: impl FnOnce(&WorkTimelineQuery<'_>) -> Result<T, AnalysisReadError>,
    ) -> Result<T, AnalysisReadError> {
        self.with_cached_snapshot(
            expected,
            scope,
            json!(["work-timeline-periods", range]),
            SnapshotSize::range("SELECT 1").bounded_to(range),
            |connection| super::workspace::fill_periods(connection, scope, range, 1),
            |connection| {
                org_check(connection, scope, organization)?;
                let hierarchy = connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM analysis_group_nodes)",
                    [],
                    |row| row.get(0),
                )?;
                let periods = connection.query_row(
                    "SELECT COUNT(*) FROM temp.an_periods WHERE slot=1",
                    [],
                    |row| row.get(0),
                )?;
                let (mode, granularity) = timeline_grouping(scope, range, grouping, periods, true)?;
                let organizations = if organization.is_some() {
                    1
                } else {
                    selected_organization_count(connection, scope)?
                };
                read(&WorkTimelineQuery {
                    connection,
                    names: scope.names.as_deref(),
                    organization,
                    organizations,
                    hierarchy,
                    daily_scope: self.daily_data.is_some(),
                    mode,
                    granularity,
                    report_type: &scope.report_type,
                    point_limit: timeline_point_limit(mode, grouping),
                })
            },
        )
    }
}

struct WorkTimelineQuery<'a> {
    connection: &'a Connection,
    report_type: &'a str,
    names: Option<&'a str>,
    organization: Option<&'a str>,
    organizations: i64,
    hierarchy: bool,
    daily_scope: bool,
    mode: i64,
    granularity: &'static str,
    point_limit: usize,
}

impl WorkTimelineQuery<'_> {
    fn timeline(&self, key: &str) -> Result<WorkTrendSummary, AnalysisReadError> {
        let Self {
            connection: tx,
            report_type,
            names,
            organization,
            organizations,
            hierarchy,
            daily_scope,
            mode,
            granularity,
            point_limit,
        } = *self;
        // The paged picker covers globally known identities, including works
        // absent throughout this range. Resolve identity independently of its
        // activity; coverage below decides whether absence is zero or unknown.
        // For source-scoped day reads the work can be known from another part.
        // Look up only the label in the daily catalog; facts still use report_rows.
        // A fabricated key and a key outside an explicit name selection still
        // fail instead of becoming a made-up zero-valued service.
        let raw_work = key.strip_prefix("work:");
        let descriptor: Option<(String, String)> = if let Some(work) = raw_work {
            tx.query_row(
                "SELECT ?1,'work' WHERE
                    (?2 AND EXISTS(SELECT 1 FROM analysis_groups WHERE work=?1))
                    OR (NOT ?3 AND EXISTS(SELECT 1 FROM report_rows WHERE work=?1)
                        AND NOT EXISTS(SELECT 1 FROM analysis_groups WHERE work=?1))
                    OR (?3 AND NOT EXISTS(SELECT 1 FROM main.analysis_groups WHERE work=?1)
                        AND EXISTS(SELECT 1 FROM main.report_rows x
                            JOIN main.reports r ON r.id=x.report_id
                            WHERE x.work=?1 AND r.report_type='day'))",
                params![work, hierarchy, daily_scope],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
        } else if key.starts_with("group:") && hierarchy {
            tx.query_row(
                "SELECT name,'group' FROM analysis_group_nodes WHERE key=?1",
                [key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
        } else if key.starts_with("group:") {
            tx.query_row(
                "SELECT name,'group' FROM analysis_groups WHERE key=?1 GROUP BY name LIMIT 1",
                [key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
        } else {
            None
        };
        let (name, kind) = descriptor.ok_or("Selected work/group not found in analysis scope")?;
        if let Some(filter) = names {
            let selected: bool = tx.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM analysis_filter_items f WHERE f.id=?1 AND
                    ((f.item=?2 AND (NOT ?3 OR ?4 IS NULL OR NOT EXISTS(
                        SELECT 1 FROM analysis_group_names g WHERE g.name=f.item
                    ))) OR (?3 AND EXISTS(
                        SELECT 1 FROM analysis_group_ancestors a
                        JOIN analysis_group_nodes n ON n.key=a.ancestor_key
                        WHERE n.name=f.item AND a.descendant_key=(
                            CASE WHEN ?4 IS NULL THEN ?5 ELSE (SELECT key FROM analysis_groups WHERE work=?4) END
                        )
                    )))
                )",
                params![filter,name,hierarchy,raw_work,key], |row| row.get(0),
            )?;
            if !selected {
                return Err("Selected work/group not found in analysis scope".into());
            }
        }
        let sql = concat!(
            r#"
            WITH buckets AS (
                SELECT "#,
            sql_timeline_bucket!("start"),
            r#" AS label,
                       COUNT(*) AS periods, MIN(start) AS first_start, MAX(start) AS last_start
                FROM temp.an_periods WHERE slot=1 GROUP BY label
            ), missing AS (
                SELECT "#,
            sql_timeline_bucket!("start"),
            r#" AS label,
                       COUNT(*) AS missing
                FROM temp.an_missing
                WHERE slot=1 AND (?2 IS NULL OR org=?2) GROUP BY label
            ), aggregates AS (
                SELECT "#,
            sql_timeline_bucket!("p.start"),
            r#" AS label,
                       SUM(x.count) AS count,CASE WHEN COUNT(x.amount)=COUNT(*) THEN SUM(x.amount) END AS amount, MAX(x.count IS NULL OR x.count<>0 OR x.amount IS NULL OR x.amount<>0) AS active, SUM(x.amount) AS known_amount, SUM(x.count) FILTER (WHERE x.amount IS NOT NULL) AS paired_count, SUM(x.amount) FILTER (WHERE x.count IS NOT NULL) AS paired_amount, COUNT(x.count)<COUNT(*) AS quantity_incomplete
                FROM temp.an_periods p
                JOIN temp.an_valid v ON v.start=p.start
                JOIN report_rows x ON x.report_id=v.report_id AND x.organization=v.org
                LEFT JOIN analysis_groups g ON g.work=x.work
                WHERE p.slot=1 AND (?2 IS NULL OR v.org=?2)
                  AND (
                      (NOT ?4 AND COALESCE(g.key,'work:'||x.work)=?3)
                      OR (?4 AND (?5=x.work OR (?5 IS NULL AND EXISTS(
                          SELECT 1 FROM analysis_group_ancestors a
                          WHERE a.descendant_key=g.key AND a.ancestor_key=?3
                      ))))
                  )
                GROUP BY label
            )
            SELECT b.label,b.periods,COALESCE(m.missing,0),
                   CASE WHEN a.label IS NULL THEN 0.0 ELSE a.count END,CASE WHEN a.label IS NULL THEN 0 ELSE a.amount END, COALESCE(a.active,0), b.first_start, b.last_start, a.known_amount, a.paired_count,a.paired_amount,COALESCE(a.quantity_incomplete,0)
            FROM buckets b
            LEFT JOIN missing m ON m.label=b.label
            LEFT JOIN aggregates a ON a.label=b.label
            ORDER BY b.label
        "#
        );
        let mut stmt = tx.prepare_cached(sql)?;
        let mut rows = stmt.query(params![mode, organization, key, hierarchy, raw_work])?;
        let mut points = Vec::new();
        while let Some(row) = rows.next()? {
            if points.len() >= point_limit {
                return Err(format!("Work timeline exceeds {point_limit} points").into());
            }
            points.push(TimelinePoint::from_row(
                row,
                report_type,
                granularity,
                organizations,
            )?);
        }
        Ok(WorkTrendSummary {
            key: key.to_string(),
            name,
            kind,
            granularity: granularity.into(),
            points,
        })
    }
}

impl Storage {
    /// Bounded data for the graphical timeline, with missing periods as nulls.
    /// Up to 120 source periods remain individual; longer selections are
    /// grouped by calendar month (at most 121 months in a 10-year UI range).
    pub fn analysis_timeline(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
    ) -> Result<TimelineSummary, String> {
        self.analysis().analysis_timeline(expected, s, q)
    }

    pub fn analysis_timeline_grouped(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        grouping: Option<&str>,
    ) -> Result<TimelineSummary, String> {
        self.analysis()
            .analysis_timeline_grouped(expected, s, q, grouping)
            .map_err(Into::into)
    }

    /// Up to eight individually verified organization series, with up to 366
    /// points each for explicit daily grouping. Incomplete buckets are
    /// null, even if some reports inside the bucket are valid.
    pub fn analysis_organization_trends(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
    ) -> Result<OrganizationTrends, String> {
        self.analysis().analysis_organization_trends(expected, s, q)
    }

    pub fn analysis_organization_trends_grouped(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        grouping: Option<&str>,
    ) -> Result<OrganizationTrends, String> {
        self.analysis()
            .analysis_organization_trends_grouped(expected, s, q, grouping)
            .map_err(Into::into)
    }

    /// Day-source only calendar rollups. A report from a different source
    /// type is never counted, so uploaded week/month sources cannot double
    /// the same daily values. Keyset pagination bounds IPC to <=61 rows.
    pub fn analysis_daily_rollup(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        granularity: &str,
        after: Option<&str>,
        page_size: usize,
    ) -> Result<DailyRollupPage, String> {
        self.analysis()
            .analysis_daily_rollup(expected, s, q, granularity, after, page_size)
            .map_err(Into::into)
    }

    /// One selected work/group from the SQL detail view. An absent work in
    /// an otherwise complete period is an actual zero; a missing report
    /// invalidates its entire bucket. No full report history leaves SQLite.
    pub fn analysis_work_timeline(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        organization: Option<&str>,
        key: &str,
    ) -> Result<WorkTrendSummary, String> {
        self.analysis()
            .analysis_work_timeline(expected, s, q, organization, key)
    }

    pub fn analysis_work_timeline_grouped(
        &self,
        expected: i64,
        s: &AnalysisScope,
        q: &RangeQuery,
        organization: Option<&str>,
        key: &str,
        grouping: Option<&str>,
    ) -> Result<WorkTrendSummary, String> {
        self.analysis()
            .analysis_work_timeline_grouped(expected, s, q, organization, key, grouping)
    }

    /// Read up to 50 series for the same range and revision in request order.
    pub fn analysis_work_timelines_grouped(
        &self,
        expected: i64,
        scope: &AnalysisScope,
        range: &RangeQuery,
        organization: Option<&str>,
        keys: &[String],
        grouping: Option<&str>,
    ) -> Result<Vec<WorkTrendSummary>, String> {
        self.analysis()
            .analysis_work_timelines_grouped(expected, scope, range, organization, keys, grouping)
            .map_err(Into::into)
    }

    /// Cancel obsolete work before the next row or while SQLite is executing.
    pub fn analysis_work_timelines_cancellable(
        &self,
        expected: i64,
        scope: &AnalysisScope,
        range: &RangeQuery,
        (organization, keys): (Option<&str>, &[String]),
        grouping: Option<&str>,
        control: &AnalysisReadControl,
    ) -> Result<Vec<WorkTrendSummary>, AnalysisReadError> {
        self.analysis()
            .with_read_control(Some(control))
            .analysis_work_timelines_grouped(expected, scope, range, organization, keys, grouping)
    }
}
