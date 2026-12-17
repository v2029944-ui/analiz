//! Calendar calculations shared by the desktop filters and chart requests.
//! Dates are local calendar labels, independent of system time and time zone.
use super::*;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FilterPeriodRequest {
    pub kind: String,
    pub current: RangeQuery,
    pub rule: String,
    pub custom: Option<String>,
    pub custom_end: Option<String>,
    pub bounds: Option<RangeQuery>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterPeriods {
    pub base: RangeQuery,
    pub previous: Option<RangeQuery>,
    pub next: Option<RangeQuery>,
    pub days: i64,
    pub base_days: i64,
    pub months: i32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DynamicsGridRequest {
    pub source: String,
    pub step: String,
    pub before: RangeQuery,
    pub after: RangeQuery,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartPeriod {
    pub start: String,
    pub actual_start: String,
    pub end: String,
    pub days: i64,
    pub partial: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicsGrid {
    pub before: Vec<ChartPeriod>,
    pub after: Vec<ChartPeriod>,
    pub chunk_size: usize,
    pub before_days: i64,
    pub after_days: i64,
}

const CALENDAR: &str = "Период за пределами поддерживаемого календаря.";
const TOO_LONG: &str = "Диапазон анализа не должен превышать десяти лет.";

fn supported(value: NaiveDate) -> Result<NaiveDate, String> {
    (1..=9999)
        .contains(&value.year())
        .then_some(value)
        .ok_or_else(|| CALENDAR.into())
}

fn checked_day(value: &str) -> Result<NaiveDate, String> {
    supported(date(value).map_err(|_| CALENDAR)?)
}

fn checked_days(a: NaiveDate, b: NaiveDate) -> Result<i64, String> {
    let days = (b - a).num_days();
    if days < 0 {
        return Err(CALENDAR.into());
    }
    if days > 3660 {
        return Err(TOO_LONG.into());
    }
    Ok(days + 1)
}

fn edges(day: NaiveDate, unit: &str) -> Result<(NaiveDate, NaiveDate), String> {
    let from = match unit {
        "day" => day,
        "week" => day - Duration::days(i64::from(day.weekday().num_days_from_monday())),
        "month" => day.with_day(1).ok_or(CALENDAR)?,
        "year" => day.with_ordinal(1).ok_or(CALENDAR)?,
        _ => return Err("Неизвестный шаг календаря.".into()),
    };
    let to = match unit {
        "week" => from + Duration::days(6),
        "month" => from + Months::new(1) - Duration::days(1),
        "year" => NaiveDate::from_ymd_opt(day.year(), 12, 31).ok_or(CALENDAR)?,
        _ => from,
    };
    Ok((supported(from)?, supported(to)?))
}

fn range(from: NaiveDate, to: NaiveDate) -> RangeQuery {
    RangeQuery {
        from: from.to_string(),
        to: to.to_string(),
    }
}

impl FilterPeriodRequest {
    fn base(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        days: i64,
    ) -> Result<(NaiveDate, NaiveDate), String> {
        match self.rule.as_str() {
            "custom" => {
                let start = checked_day(self.custom.as_deref().ok_or(CALENDAR)?)?;
                let end = match &self.custom_end {
                    Some(value) => checked_day(value)?,
                    None => supported(start + Duration::days(days - 1))?,
                };
                Ok((start, end))
            }
            "year" => {
                // Chrono clamps 29 February to the last day of February.
                let start = supported(from - Months::new(12))?;
                let last = supported(to - Months::new(12))?;
                Ok((
                    start,
                    if self.kind == "month" {
                        edges(last, "month")?.1
                    } else {
                        last
                    },
                ))
            }
            "prevWeek" | "prevMonth" => {
                let unit = if self.rule == "prevWeek" {
                    "week"
                } else {
                    "month"
                };
                let previous = edges(from, unit)?.0 - Duration::days(1);
                edges(previous, unit)
            }
            "prev" => Ok((
                supported(from - Duration::days(days))?,
                supported(from - Duration::days(1))?,
            )),
            _ => Err("Неизвестный способ сравнения периодов.".into()),
        }
    }

    pub fn resolve(&self) -> Result<FilterPeriods, String> {
        let from = checked_day(&self.current.from)?;
        let to = checked_day(&self.current.to)?;
        let days = checked_days(from, to)?;
        let months = (to.year() - from.year()) * 12 + to.month() as i32 - from.month() as i32 + 1;
        let unit = self.kind.as_str();
        let bounds = self
            .bounds
            .as_ref()
            .map(|limits| {
                let low = edges(checked_day(&limits.from)?, unit)?.0;
                let high = edges(checked_day(&limits.to)?, unit)?.1;
                if low > high {
                    return Err(CALENDAR.to_owned());
                }
                Ok((low, high))
            })
            .transpose()?;
        let adjacent = |direction: i32| -> Option<RangeQuery> {
            let (first, last) = if matches!(unit, "month" | "year") {
                let start = shift("month", from, months * direction).ok()?;
                let end = shift("month", to, months * direction).ok()?;
                (edges(start, unit).ok()?.0, edges(end, unit).ok()?.1)
            } else {
                let delta = Duration::days(i64::from(direction) * days);
                (supported(from + delta).ok()?, supported(to + delta).ok()?)
            };
            if bounds.is_some_and(|(lo, hi)| first < lo || last > hi) {
                return None;
            }
            Some(range(first, last))
        };
        if !matches!(unit, "day" | "week" | "month" | "year") {
            return Err("Неизвестная единица периода.".into());
        }
        let (start, end) = if self.rule == "units" {
            // Comparison in the detail editor spans the same number of whole
            // calendar units. A calendar month need not contain the same days.
            let start = if let Some(custom) = &self.custom {
                let day = checked_day(custom)?;
                if edges(day, unit)?.0 != day {
                    return Err(CALENDAR.into());
                }
                day
            } else if matches!(unit, "month" | "year") {
                shift("month", from, -months)?
            } else {
                supported(from - Duration::days(days))?
            };
            let end = if matches!(unit, "month" | "year") {
                edges(shift("month", start, months - 1)?, unit)?.1
            } else {
                supported(start + Duration::days(days - 1))?
            };
            (start, end)
        } else {
            self.base(from, to, days)?
        };
        Ok(FilterPeriods {
            base: range(start, end),
            previous: adjacent(-1),
            next: adjacent(1),
            days,
            base_days: checked_days(start, end)?,
            months,
        })
    }
}

/// Daily filters give exact dates. An imported endpoint instead denotes the
/// beginning of the last saved report, including non-Monday weekly reports.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PeriodSpanRequest {
    pub source: String,
    pub display_type: String,
    pub range: RangeQuery,
    pub base: Option<RangeQuery>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodSpan {
    pub days: i64,
    pub base_days: Option<i64>,
    pub history_grouping: Option<String>,
    pub change_method: String,
}

impl PeriodSpanRequest {
    fn bounds(&self, range: &RangeQuery) -> Result<(NaiveDate, NaiveDate), String> {
        let unit = self.display_type.as_str();
        let report_type = match self.source.as_str() {
            "daily" if matches!(unit, "day" | "week" | "month" | "year") => "day",
            "imported" if matches!(unit, "day" | "week" | "month") => unit,
            _ => return Err("Неизвестный источник или шаг периода.".into()),
        };
        let (first, last) = range_bounds(report_type, range).map_err(|_| CALENDAR)?;
        supported(first)?;
        supported(last)?;
        checked_days(first, last)?;
        Ok((first, report_end(last, report_type)?))
    }

    pub fn resolve(&self) -> Result<PeriodSpan, String> {
        let unit = self.display_type.as_str();
        let (start, end) = self.bounds(&self.range)?;
        let days = (end - start).num_days() + 1;
        let base_days = self
            .base
            .as_ref()
            .map(|range| self.bounds(range).map(|(a, b)| (b - a).num_days() + 1))
            .transpose()?;
        // Partial months/weeks in a combined baseline and current history
        // must not expand the selection to dates outside the two intervals.
        let history_grouping = (self.source == "daily").then(|| {
            let aligned = edges(start, unit).is_ok_and(|(a, _)| a == start)
                && edges(end, unit).is_ok_and(|(_, b)| b == end);
            if aligned { unit } else { "day" }.to_owned()
        });
        let single = match unit {
            "week" => days <= 7,
            "month" => start.year() == end.year() && start.month() == end.month(),
            "year" => start.year() == end.year(),
            _ => days == 1,
        };
        Ok(PeriodSpan {
            days,
            base_days,
            history_grouping,
            change_method: if single { "previous" } else { "range" }.to_owned(),
        })
    }
}

fn report_end(day: NaiveDate, report_type: &str) -> Result<NaiveDate, String> {
    if report_type == "week" {
        supported(day + Duration::days(6))
    } else {
        edges(day, report_type).map(|(_, end)| end)
    }
}

impl ChartPeriod {
    fn new(start: NaiveDate, last: NaiveDate, first: NaiveDate, stop: NaiveDate) -> Self {
        Self {
            start: start.to_string(),
            actual_start: first.to_string(),
            end: stop.to_string(),
            days: (stop - first).num_days() + 1,
            partial: first != start || last != stop,
        }
    }

    /// SQL labels months as YYYY-MM and records the *starts* of the actual
    /// source reports. Imported weeks may start on any day of the week.
    pub(super) fn from_bucket(
        label: &str,
        first: &str,
        last: &str,
        report_type: &str,
        grouping: &str,
    ) -> Result<Self, String> {
        let start = if label.len() == 7 {
            checked_day(&format!("{label}-01"))?
        } else {
            checked_day(label)?
        };
        let end = if grouping == "period" {
            report_end(start, report_type)?
        } else {
            edges(start, grouping)?.1
        };
        Ok(Self::new(
            start,
            end,
            checked_day(first)?,
            report_end(checked_day(last)?, report_type)?,
        ))
    }
}

impl DynamicsGridRequest {
    fn periods(&self, input: &RangeQuery) -> Result<Vec<ChartPeriod>, String> {
        let from = checked_day(&input.from)?;
        let to = checked_day(&input.to)?;
        checked_days(from, to)?;
        let daily = self.source == "daily";
        let step = self.step.as_str();
        if !daily {
            range_bounds(step, input).map_err(|_| {
                "Границы импортированного интервала должны соответствовать одному типу отчёта."
            })?;
        }
        let mut start = if daily { edges(from, step)?.0 } else { from };
        let mut periods = Vec::new();
        while start <= to {
            let last = if step == "week" && !daily {
                supported(start + Duration::days(6))?
            } else {
                edges(start, step)?.1
            };
            let first = start.max(from);
            let stop = if daily { last.min(to) } else { last };
            periods.push(ChartPeriod::new(start, last, first, stop));
            start = last + Duration::days(1);
        }
        Ok(periods)
    }

    pub fn resolve(&self) -> Result<DynamicsGrid, String> {
        if !matches!(self.source.as_str(), "daily" | "imported")
            || !matches!(self.step.as_str(), "day" | "week" | "month")
        {
            return Err("Недопустимый тип отчёта или шаг динамики.".into());
        }
        let before = self.periods(&self.before)?;
        let after = self.periods(&self.after)?;
        Ok(DynamicsGrid {
            before_days: before.iter().map(|p| p.days).sum(),
            after_days: after.iter().map(|p| p.days).sum(),
            before,
            after,
            chunk_size: if self.source == "daily" && self.step == "day" {
                366
            } else {
                120
            },
        })
    }
}

#[cfg(test)]
mod tests;
