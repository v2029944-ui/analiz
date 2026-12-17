//! Bounded analysis API; no GUI commands. See storage-core/ANALYTICS.md.
use super::analysis_connection::AnalysisConnection;
use super::csv_export::{csv_record, export, Cell};
use super::read_model::{check_metadata_bounds, check_revision, ReportPeriodIndex};
use super::*;
use chrono::{Datelike, Duration, Months};
use rusqlite::OptionalExtension;
use std::io::Write;

// SQLite counts Sunday as zero. Subtract the offset from Monday while
// preserving NULL. Compose with fixed column names at compile time so the
// report queries keep their ordinary SQLite date expressions.
macro_rules! sql_week_start {
    ($column:literal) => {
        concat!(
            "date(",
            $column,
            ", '-' || ((CAST(strftime('%w',",
            $column,
            ") AS INTEGER)+6)%7) || ' days')"
        )
    };
}

macro_rules! sql_timeline_bucket {
    ($column:literal) => {
        concat!(
            "CASE ?1 WHEN 1 THEN substr(",
            $column,
            ",1,7) WHEN 2 THEN ",
            sql_week_start!($column),
            " WHEN 3 THEN substr(",
            $column,
            ",1,4)||'-01-01' ELSE ",
            $column,
            " END"
        )
    };
}

#[path = "presentation/advanced_analysis.rs"]
mod advanced_analysis;
#[path = "presentation/contributions.rs"]
mod contributions;
pub use advanced_analysis::*;
#[path = "presentation/analysis_presentation.rs"]
mod analysis_presentation;
#[path = "presentation/reference_trend_csv.rs"]
mod reference_trend_csv;
pub use reference_trend_csv::*;
#[path = "presentation/reference_changes.rs"]
mod reference_changes;
pub use reference_changes::*;
#[path = "presentation/unified_analytics.rs"]
mod unified_analytics;
pub use unified_analytics::*;
#[path = "presentation/reference_detail_csv.rs"]
mod reference_detail_csv;
pub use reference_detail_csv::*;
#[path = "presentation/unified_group_audit.rs"]
mod unified_group_audit;
pub use unified_group_audit::*;
#[path = "presentation/analysis_coverage.rs"]
mod analysis_coverage;
pub use analysis_coverage::*;
const BOUND: usize = 65536;
#[path = "index.rs"]
mod index;
pub(super) use index::{index_analysis_report_in, rebuild_settings_index};
#[path = "calendar/mod.rs"]
mod calendar_plan;
#[path = "calendar/year.rs"]
mod calendar_year;
#[path = "snapshot_cache.rs"]
mod snapshot_cache;
#[cfg(test)]
#[path = "tests/snapshot_cache.rs"]
mod snapshot_cache_tests;
#[path = "temporary_filters.rs"]
mod temporary_filters;
#[path = "workspace.rs"]
mod workspace;
pub use calendar_plan::{
    ChartPeriod, DynamicsGrid, DynamicsGridRequest, FilterPeriodRequest, FilterPeriods, PeriodSpan,
    PeriodSpanRequest,
};
pub use calendar_year::{CalendarRequest, ReportYear};
#[path = "daily/daily_filter_context.rs"]
mod daily_filter_context;
pub use daily_filter_context::*;
#[path = "daily/daily_scope.rs"]
mod daily_scope;
pub use daily_scope::DailyDataScope;
#[path = "daily/daily_source.rs"]
mod daily_source;
pub use daily_source::{
    DailyRead, DailySummary, DailySummaryRequest, DailyTrendRequest, DailyTrendResult,
    DailyTrendTarget,
};
#[path = "changes.rs"]
mod changes;
#[path = "comparison.rs"]
mod comparison;
#[path = "csv.rs"]
mod csv;
#[path = "ranges.rs"]
mod ranges;
#[path = "trends.rs"]
mod trends;

pub use changes::{
    AverageChange, AverageFlags, ChangeCursor, ChangeMeasure, ChangePair, ChangePairCursor,
    ChangeQuery, ChangeValue, ChangesSummary,
};
pub use comparison::{
    ComparisonDashboard, ComparisonQuery, ComparisonSummary, ComparisonValue, DivisionPeriodChange,
    OrganizationComparisonRanges,
};
pub use index::{AnalysisNameOption, AnalysisNameOptions};
pub use ranges::{
    AnalysisIssue, IssueCursor, MissingPeriod, OrganizationDifferences, OrganizationSummary,
    RangeSummary, RangeValue, RankingSummary,
};
pub use trends::{
    DailyRollupPage, DailyRollupPoint, OrganizationTrendSeries, OrganizationTrends, TimelinePoint,
    TimelineSummary, WorkTrendSummary,
};

use changes::{
    average_change, change_value, changes_summary, fill_changes, finish_changes, measure, status,
    status_with_observed_amounts, thresholds,
};
use comparison::{comparison, comparison_value};
use csv::{change_csv, changes_csv_header, write_changes_rows};
use index::filter_check;
pub(super) use index::initialize;
use ranges::{org_check, range_summary};
use trends::{
    fill_timeline_report_buckets, timeline_grouping, timeline_point_limit, TIMELINE_BUCKET_TOTALS,
};
#[cfg(test)]
pub(super) use workspace::CONFLICT_SQL;
use workspace::{
    complete, count_sql, create_name_catalog, fill_range, observed_reports,
    selected_organization_count, validate_numbers, workspace,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisScope {
    pub report_type: String,
    pub organizations: String,
    pub names: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RangeQuery {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnalysisTotals {
    pub count: Option<f64>,
    pub amount: Option<f64>,
    pub average: Option<f64>,
    /// Known amount over all observed quantity for the summary card. This
    /// differs from the paired average used for work-to-work comparisons.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary_average: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partial_average_quantity: Option<f64>,
}

/// Availability is metric-specific. A report may contain a quantity and no
/// price, or a valid zero with no meaningful average.
#[derive(Debug, Serialize)]
pub struct MetricStatus {
    pub count: &'static str,
    pub amount: &'static str,
    pub average: &'static str,
}

impl MetricStatus {
    fn new(total: &AnalysisTotals, available: &AnalysisTotals, has_reports: bool) -> Self {
        let state = |complete: Option<f64>, observed: Option<f64>| {
            if !has_reports {
                "missing"
            } else if observed.is_none() {
                "unknown"
            } else if complete.is_none() {
                "partial"
            } else {
                "complete"
            }
        };
        Self {
            count: state(total.count, available.count),
            amount: state(total.amount, available.amount),
            average: state(total.average, available.average),
        }
    }
}

impl AnalysisTotals {
    fn known_average(&self) -> Option<f64> {
        self.summary_average.or(self
            .average
            .filter(|_| self.partial_average_quantity.is_none()))
    }
}

/// Runs analytical reads against the storage's revision and filter handles.
pub struct Analytics<'a> {
    database: &'a dyn AnalysisDatabase,
    control: Option<&'a AnalysisReadControl>,
    daily_data: Option<&'a DailyDataScope>,
}

trait AnalysisDatabase {
    fn connect(&self) -> Result<AnalysisConnection<'_>, String> {
        self.connect_with_control(None)
    }

    fn connect_with_control(
        &self,
        control: Option<&AnalysisReadControl>,
    ) -> Result<AnalysisConnection<'_>, String>;
    fn connect_snapshot(
        &self,
        control: Option<&AnalysisReadControl>,
    ) -> Result<AnalysisConnection<'_>, AnalysisReadError>;
}

impl AnalysisDatabase for Storage {
    fn connect_with_control(
        &self,
        control: Option<&AnalysisReadControl>,
    ) -> Result<AnalysisConnection<'_>, String> {
        self.connect_analysis_with(control, || self.connect())
    }

    fn connect_snapshot(
        &self,
        control: Option<&AnalysisReadControl>,
    ) -> Result<AnalysisConnection<'_>, AnalysisReadError> {
        self.connect_analysis_snapshot(control)
    }
}

impl Storage {
    fn analysis(&self) -> Analytics<'_> {
        Analytics {
            database: self,
            control: None,
            daily_data: None,
        }
    }
}

impl Analytics<'_> {
    pub fn with_read_control<'a>(
        &'a self,
        control: Option<&'a AnalysisReadControl>,
    ) -> Analytics<'a> {
        Analytics {
            database: self.database,
            control,
            daily_data: self.daily_data,
        }
    }

    fn check_read_control(&self) -> Result<(), AnalysisReadError> {
        self.control.map_or(Ok(()), AnalysisReadControl::check)
    }

    fn with_snapshot<T, E: From<AnalysisReadError> + From<String>>(
        &self,
        revision: i64,
        scope: &AnalysisScope,
        read: impl FnOnce(&Connection) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut connection = self.database.connect_with_control(self.control)?;
        let transaction = connection.transaction().map_err(AnalysisReadError::from)?;
        self.prepare_read_scope(&transaction, revision, scope)?;
        read(&transaction)
    }

    fn prepare_read_scope(
        &self,
        transaction: &Connection,
        revision: i64,
        scope: &AnalysisScope,
    ) -> Result<(), AnalysisReadError> {
        if let Some(data) = self.daily_data {
            super::read_model::check_analysis_revision(transaction, revision)?;
            data.install(transaction)?;
        }
        workspace(transaction, revision, scope)?;
        Ok(())
    }
}

fn bounded(s: &str) -> Result<(), String> {
    if s.len() > BOUND {
        Err("Analysis label/cursor exceeds 64 KiB".into())
    } else {
        Ok(())
    }
}
fn key_bound(s: &str) -> Result<(), String> {
    if s.len() > BOUND + 7 {
        Err("Analysis key cursor exceeds 64 KiB plus generated prefix".into())
    } else {
        Ok(())
    }
}
fn cap(n: usize) -> Result<i64, String> {
    if (1..=500).contains(&n) {
        Ok(n as i64)
    } else {
        Err("Analysis page/batch limit must be 1..=500".into())
    }
}
fn finite(n: f64) -> Result<f64, String> {
    if n.is_finite() {
        Ok(n)
    } else {
        Err("Analysis numeric overflow".into())
    }
}
// Keep fractional results bit-for-bit compatible with the original JS.
// Correct an integer boundary (29/100 * 100, for example) only if the
// original operands confirm it. No tolerance is applied to nearby values.
fn percentage(value: f64, total: f64) -> f64 {
    let result = value / total * 100.;
    let integer = result.round();
    if integer != result {
        let scaled = value * 100.;
        if scaled.is_finite() && scaled == integer * total {
            return integer;
        }
    }
    result
}
// Report coverage and monetary completeness are independent. An absent work in
// a covered report is zero, while a present row can have an unknown amount.
fn totals(
    count: Option<f64>,
    amount: Option<f64>,
    complete: bool,
) -> Result<AnalysisTotals, String> {
    count.map(finite).transpose()?;
    amount.map(finite).transpose()?;
    let (count, amount) = if complete {
        (count, amount)
    } else {
        (None, None)
    };
    let average = count
        .filter(|count| *count > 0.)
        .zip(amount)
        .map(|(count, amount)| finite(amount / count))
        .transpose()?;
    Ok(AnalysisTotals {
        count,
        amount,
        average,
        partial_average_quantity: None,
        summary_average: None,
    })
}
fn observed_totals(
    count: Option<f64>,
    amount: Option<f64>,
    known_amount: Option<f64>,
    observed: bool,
) -> Result<AnalysisTotals, String> {
    let mut result = totals(count, amount, observed)?;
    if observed && amount.is_none() {
        result.amount = known_amount.map(finite).transpose()?;
        result.summary_average = count
            .filter(|n| *n > 0.)
            .zip(result.amount)
            .map(|(n, sum)| finite(sum / n))
            .transpose()?;
    }
    Ok(result)
}

// Observation totals include all known cells. Comparisons may only divide
// values taken from the same rows with both quantity and amount present.
fn paired_quantity_totals(
    count: Option<f64>,
    amount: Option<f64>,
    known_amount: Option<f64>,
    pair: (Option<f64>, Option<f64>),
    quantity_incomplete: bool,
    observed: bool,
) -> Result<AnalysisTotals, String> {
    let mut result = observed_totals(count, amount, known_amount, observed)?;
    if observed && (amount.is_none() || quantity_incomplete) {
        result.summary_average = result.summary_average.or(result.average);
        result.average = None;
        let denominator = pair.0.map(finite).transpose()?.filter(|count| *count > 0.);
        if let Some((sum, quantity)) = pair.1.map(finite).transpose()?.zip(denominator) {
            result.average = Some(finite(sum / quantity)?);
            result.partial_average_quantity = Some(quantity);
        }
    }
    Ok(result)
}
fn comparable_averages(
    base: &AnalysisTotals,
    current: &AnalysisTotals,
    same_work: bool,
) -> Option<(f64, f64)> {
    let partial =
        base.partial_average_quantity.is_some() || current.partial_average_quantity.is_some();
    base.average
        .zip(current.average)
        .filter(|_| !partial || same_work)
}

fn same_priced_sample(c: &Connection, rows_sql: &str) -> rusqlite::Result<bool> {
    // Each caller supplies trusted SQL for the priced (slot,org,name) rows.
    c.query_row(
        &format!("WITH priced AS ({rows_sql})
         SELECT count(DISTINCT name)=1 AND count(name)=count(*) AND NOT EXISTS (
             SELECT 1 FROM priced a LEFT JOIN priced b ON a.slot<>b.slot AND a.org=b.org AND a.name=b.name
             WHERE b.slot IS NULL
         ) FROM priced"),
        [], |row| row.get(0),
    )
}

fn observed_average_change(
    before: &RangeSummary,
    after: &RangeSummary,
    threshold: f64,
) -> Result<AverageChange, String> {
    let base = &before.available_total;
    let current = &after.available_total;
    average_change(base.average, current.average, threshold)
}
fn date(s: &str) -> Result<NaiveDate, String> {
    if !valid_date(s) {
        return Err("Invalid analysis date".into());
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(err)
}
fn shift(kind: &str, d: NaiveDate, n: i32) -> Result<NaiveDate, String> {
    let out = if kind == "month" {
        if n >= 0 {
            d.checked_add_months(Months::new(n as u32))
        } else {
            d.checked_sub_months(Months::new(n.unsigned_abs()))
        }
    } else {
        d.checked_add_signed(Duration::days(
            i64::from(n) * if kind == "week" { 7 } else { 1 },
        ))
    };
    out.filter(|d| (0..=9999).contains(&d.year()))
        .ok_or_else(|| "Analysis period exceeds supported calendar".into())
}
fn end(kind: &str, start: NaiveDate) -> Result<NaiveDate, String> {
    if kind == "month" {
        shift(kind, start, 1)?
            .checked_sub_signed(Duration::days(1))
            .ok_or("Invalid period end".into())
    } else {
        start
            .checked_add_signed(Duration::days(if kind == "week" { 6 } else { 0 }))
            .ok_or("Invalid period end".into())
    }
}
fn valid_bounds(kind: &str, start: &str, stop: &str) -> bool {
    date(start)
        .and_then(|d| {
            if kind == "month" && d.day() != 1 {
                return Err("month start".into());
            }
            Ok(end(kind, d)?.to_string() == stop)
        })
        .unwrap_or(false)
}
fn range_bounds(kind: &str, q: &RangeQuery) -> Result<(NaiveDate, NaiveDate), String> {
    let a = date(&q.from)?;
    let b = date(&q.to)?;
    if a > b
        || !REPORT_TYPES.contains(&kind)
        || (kind == "month" && (a.day() != 1 || b.day() != 1))
        || (kind == "week" && (b - a).num_days() % 7 != 0)
    {
        return Err(
            "Invalid analysis range: endpoints must be period starts in one exact sequence".into(),
        );
    }
    Ok((a, b))
}
