//! Calendar read model. Amounts reflect the chosen organizations.
//! Header warnings reflect the entire database or the selected source.
use super::*;
use crate::storage::report_calendar::SavedCalendarDay;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalendarRequest {
    pub revision: i64,
    pub year: i32,
    pub data: Option<DailyDataScope>,
    pub organizations: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ReportYear {
    pub months: Vec<ReportMonth>,
    pub annual: DailyRollupPoint,
    pub known_quality: bool,
}

#[derive(Debug, Serialize)]
pub struct ReportDay {
    pub point: DailyRollupPoint,
    pub status: String,
    pub warned: bool,
    pub unknown_quality: bool,
    pub outside_selection: bool,
    pub zero: bool,
}

#[derive(Debug, Serialize)]
pub struct ReportMonth {
    pub days: Vec<ReportDay>,
    pub point: DailyRollupPoint,
    pub status: String,
    pub loaded: i64,
    pub reports: i64,
    pub warnings: i64,
    pub sources: Vec<String>,
    pub warned: bool,
    pub unknown_quality: bool,
}

fn status(stored: bool, error: bool, complete: bool, warned: bool, unknown: bool) -> String {
    match () {
        _ if !stored => "missing",
        _ if error => "error",
        _ if complete && !warned && !unknown => "complete",
        _ => "warn",
    }
    .into()
}

#[derive(Default)]
struct Month {
    days: Vec<ReportDay>,
    loaded: i64,
    reports: i64,
    warnings: i64,
    warned: bool,
    unknown: bool,
    error: bool,
    daily: bool,
    weekly: bool,
    monthly: bool,
}

impl Month {
    fn push(
        &mut self,
        point: DailyRollupPoint,
        header: &SavedCalendarDay,
        data: Option<&DailyDataScope>,
    ) {
        let named = data.is_some_and(|s| s.source_id.is_some());
        let combined = data.is_some() && !named;
        let exists = point.available_reports > 0;
        let stored = exists || header.day_reports > 0;
        let error = !named
            && (header.day_invalid_reports > 0 || (!combined && header.day_reports > 0 && !exists));
        let warned = header.day_warned;
        let unknown = data.is_some() && header.day_quality_unknown;
        self.error |= error;
        self.unknown |= unknown;
        self.daily |= header.day_reports > 0;
        self.reports += header.day_reports;
        if data.is_some() {
            self.warned |= warned;
            self.loaded += i64::from(exists);
        } else {
            self.loaded += i64::from(header.day_reports > 0);
            self.warned |= header.warned || header.warnings > 0;
            self.warnings += header.warnings;
            self.error |= header.invalid_reports > 0;
            self.weekly |= header.week_reports > 0;
            self.monthly |= header.month_reports > 0;
            self.reports += header.week_reports + header.month_reports;
        }
        let status = status(stored, error, point.complete, warned, unknown);
        let zero = (combined || !error)
            && point.complete
            && point.available_total.count == Some(0.)
            && point.available_total.amount == Some(0.);
        self.days.push(ReportDay {
            point,
            status,
            warned,
            unknown_quality: unknown,
            outside_selection: data.is_some() && stored && !exists,
            zero,
        });
    }

    fn finish(self, point: DailyRollupPoint) -> ReportMonth {
        let sources = [
            ("day", self.daily),
            ("week", self.weekly),
            ("month", self.monthly),
        ]
        .into_iter()
        .filter(|(_, present)| *present)
        .map(|(kind, _)| kind.to_owned())
        .collect();
        let status = status(
            self.loaded > 0 || self.reports > 0,
            self.error,
            point.complete,
            self.warned,
            self.unknown,
        );
        ReportMonth {
            days: self.days,
            point,
            status,
            loaded: self.loaded,
            reports: self.reports,
            warnings: self.warnings,
            sources,
            warned: self.warned,
            unknown_quality: self.unknown,
        }
    }
}

fn prepare_year(
    tx: &Connection,
    scope: &AnalysisScope,
    range: &RangeQuery,
) -> Result<(), AnalysisReadError> {
    workspace::fill_periods(tx, scope, range, 1)?;
    // Calendar buckets read report_rows directly. Each subtotal uses a subset
    // of these rows, with at most one group per work. Include even unselected
    // organizations and sum magnitudes so opposite signs cannot hide overflow.
    let (count, amount): (Option<f64>, Option<f64>) = tx.query_row(
        "SELECT TOTAL(ABS(x.count)), TOTAL(ABS(x.amount))
         FROM (
             SELECT DISTINCT v.report_id,v.start
             FROM temp.an_valid v
             JOIN temp.an_periods p ON p.slot=1 AND p.start=v.start
         ) selected
         CROSS JOIN report_rows x ON x.report_id=selected.report_id",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    // Keep the original overflow checks near the float limit or without a bound.
    let safe = |total: Option<f64>| total.is_some_and(|n| n.is_finite() && n < f64::MAX / 2.0);
    if !safe(count) || !safe(amount) {
        workspace::fill_range_values(tx, scope, 1)?;
    }
    Ok(())
}

impl Storage {
    pub fn analysis_report_year(
        &self,
        request: &CalendarRequest,
        control: Option<&AnalysisReadControl>,
    ) -> Result<ReportYear, AnalysisReadError> {
        let CalendarRequest {
            year,
            revision,
            organizations,
            data,
        } = request;
        if !(1..=9998).contains(year) || !(1..=100).contains(&organizations.len()) {
            return Err("Выберите год и подразделения.".into());
        }
        let range = RangeQuery {
            from: format!("{year:04}-01-01"),
            to: format!("{year:04}-12-31"),
        };
        let read = |analysis: &Analytics<'_>, scope: &AnalysisScope| {
            analysis.with_snapshot(*revision, scope, |tx| {
                let named = data.as_ref().is_some_and(|d| d.source_id.is_some());
                let mut headers: BTreeMap<_, _> = if named {
                    BTreeMap::new()
                } else {
                    self.saved_calendar_days(tx, *year)?
                        .into_iter()
                        .map(|row| (row.date.clone(), row))
                        .collect()
                };
                prepare_year(tx, scope, &range)?;
                let daily = analysis.daily_buckets(tx, scope, "day", None, 366)?.points;
                let monthly = analysis.daily_buckets(tx, scope, "month", None, 12)?.points;
                let annual = analysis
                    .daily_buckets(tx, scope, "year", None, 1)?
                    .points
                    .pop()
                    .ok_or("Нет календарных итогов за год.")?;
                if monthly.len() != 12 || daily.len() != annual.days as usize {
                    return Err("Некорректное число периодов календаря.".into());
                }
                let mut stats: [Month; 12] = Default::default();
                let mut known_quality = false;
                for point in daily {
                    let header = if named {
                        let quality = point.source_quality.as_deref();
                        known_quality |= matches!(quality, Some("warned" | "reviewed"));
                        SavedCalendarDay {
                            day_reports: i64::from(
                                quality.is_some() || point.available_reports > 0,
                            ),
                            day_warned: quality == Some("warned"),
                            day_quality_unknown: quality == Some("unknown")
                                || (quality.is_none() && point.available_reports > 0),
                            ..Default::default()
                        }
                    } else {
                        headers.remove(&point.start).unwrap_or_default()
                    };
                    let month = date(&point.start)?.month0() as usize;
                    stats[month].push(point, &header, data.as_ref());
                }
                let months = stats
                    .into_iter()
                    .zip(monthly)
                    .map(|(m, p)| m.finish(p))
                    .collect();
                Ok(ReportYear {
                    months,
                    annual,
                    known_quality,
                })
            })
        };
        if let Some(data) = data {
            self.with_daily_analysis_scope(
                DailyRead {
                    revision: *revision,
                    data,
                    organizations,
                    ranges: &[&range],
                },
                (&[], &[]),
                control,
                read,
            )
        } else {
            self.with_analysis_work_selection(
                *revision,
                "day",
                organizations,
                &[],
                &[],
                |analysis, scope| read(&analysis.with_read_control(control), scope),
            )
        }
    }
}
