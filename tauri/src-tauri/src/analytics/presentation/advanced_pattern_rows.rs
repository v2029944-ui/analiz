//! Statistical values and row formatting for frequency and deviation tables.
//! Reuse each row query on the SQLite connection when exporting many works.
use super::*;

fn usual_metric(
    base: Option<f64>,
    current: Option<f64>,
    observed_current: Option<f64>,
    used: i64,
    percent: f64,
) -> Result<Value, String> {
    let mut change = average_change(base, current, percent)?;
    // Decimal sums can differ by a few floating-point steps after aggregation.
    // Compare the threshold in the original units to avoid rounding the percent twice.
    let rounding_margin = base
        .zip(current)
        .map_or(0., |(b, a)| 4. * f64::EPSILON * b.abs().max(a.abs()));
    if change.delta.is_some_and(|d| d.abs() <= rounding_margin) {
        change.delta = Some(0.);
        change.percent = change.percent.map(|_| 0.);
    }
    let status = match (base, change.delta) {
        (Some(b), Some(d)) if used >= 2 => {
            let threshold_delta = b.abs() * (percent / 100.);
            if d != 0. && threshold_delta - d.abs() <= rounding_margin {
                if d > 0. {
                    "high"
                } else {
                    "low"
                }
            } else {
                "normal"
            }
        }
        _ => "insufficient",
    };
    Ok(
        json!({"base":base,"current":observed_current,"delta":change.delta,"percent":change.percent,"status":status}),
    )
}

pub(super) fn usual_row(
    tx: &Connection,
    key: &str,
    previous: i64,
    current_observed: bool,
    available: bool,
    percent: f64,
) -> Result<Value, String> {
    // The total follows the summary's ratio of sums of priced rows over the selection.
    // Individual rows still require a matching original work for partial averages.
    let selection_total = available && key.is_empty();
    type PatternAggregates = (
        Option<f64>,
        f64,
        f64,
        i64,
        Option<f64>,
        Option<f64>,
        Option<String>,
        i64,
        Option<f64>,
        Option<f64>,
        Option<f64>,
        Option<f64>,
        Option<String>,
        Option<f64>,
        bool,
        Option<f64>,
        bool,
    );
    let (
        base_count_sum, strict_priced_count, strict_amount, strict_samples, base_known_amount,
        base_paired_count, base_work, known_samples, current_count, current_amount,
        current_known_amount, current_paired_count, current_work,
        base_paired_amount, base_quantity_incomplete, current_paired_amount, current_quantity_incomplete,
    ): PatternAggregates = tx.prepare_cached(
        "WITH historical AS (
            SELECT batch, SUM(count) AS quantity,
                CASE WHEN COUNT(amount)=COUNT(*) THEN SUM(amount) END AS amount,
                SUM(known_amount) AS known_amount, SUM(paired_count) AS paired_count,
                SUM(paired_amount) AS paired_amount,MAX(quantity_incomplete) AS quantity_incomplete,
                CASE WHEN COUNT(source_work)=COUNT(paired_count) AND MIN(source_work)=MAX(source_work) THEN MIN(source_work) END AS source_work,
                SUM(paired_amount) AS paired_amount,COALESCE(MAX(quantity_incomplete),0) AS quantity_incomplete
            FROM adv_combined JOIN adv_dates USING(label)
            WHERE key=?1 AND slot=0 AND observed GROUP BY batch
         ), baseline AS (
            SELECT CASE WHEN COUNT(*)=0 THEN 0.0 ELSE SUM(quantity) END AS count,
                coalesce(SUM(quantity) FILTER(WHERE amount IS NOT NULL),0) AS strict_count,
                coalesce(SUM(amount),0) AS strict_amount,
                ?2-COUNT(*) FILTER(WHERE amount IS NULL) AS strict_samples,
                CASE WHEN COUNT(*)<?2 THEN COALESCE(SUM(known_amount),0) ELSE SUM(known_amount) END AS known_amount,
                CASE WHEN ?3 OR (COUNT(source_work)=COUNT(paired_count) AND MIN(source_work)=MAX(source_work)) THEN SUM(paired_count) END AS paired_count,
                CASE WHEN COUNT(source_work)=COUNT(paired_count) AND MIN(source_work)=MAX(source_work) THEN MIN(source_work) END AS source_work,
                ?2-COUNT(*) FILTER(WHERE known_amount IS NULL) AS known_samples,
                SUM(paired_amount) AS paired_amount,COALESCE(MAX(quantity_incomplete),0) AS quantity_incomplete
            FROM historical
         ), current AS (
            SELECT CASE WHEN COUNT(*)=0 THEN 0.0 ELSE SUM(count) END AS count,
                CASE WHEN COUNT(*)=0 THEN 0 WHEN COUNT(amount)=COUNT(*) THEN SUM(amount) END AS amount,
                SUM(known_amount) AS known_amount,
                CASE WHEN ?3 OR (COUNT(source_work)=COUNT(paired_count) AND MIN(source_work)=MAX(source_work)) THEN SUM(paired_count) END AS paired_count,
                CASE WHEN COUNT(source_work)=COUNT(paired_count) AND MIN(source_work)=MAX(source_work) THEN MIN(source_work) END AS source_work,
                SUM(paired_amount) AS paired_amount,COALESCE(MAX(quantity_incomplete),0) AS quantity_incomplete
            FROM adv_combined JOIN adv_dates USING(label) WHERE key=?1 AND slot=1 AND observed
         ) SELECT baseline.count,baseline.strict_count,baseline.strict_amount,baseline.strict_samples,
            baseline.known_amount,baseline.paired_count,baseline.source_work,baseline.known_samples,
            current.count,current.amount,current.known_amount,current.paired_count,current.source_work,
            baseline.paired_amount,baseline.quantity_incomplete,current.paired_amount,current.quantity_incomplete
            FROM baseline CROSS JOIN current",
    ).map_err(err)?.query_row(
        params![key, previous, selection_total],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,
                 r.get(8)?,r.get(9)?,r.get(10)?,r.get(11)?,r.get(12)?,r.get(13)?,r.get(14)?,r.get(15)?,r.get(16)?)),
    ).map_err(err)?;
    let base_count = base_count_sum
        .filter(|_| previous > 0)
        .map(|count| finite(count / previous as f64))
        .transpose()?;
    let strict_baseline = strict_samples > 0 && strict_samples == previous;
    let base_money = if available {
        paired_quantity_totals(
            base_count_sum,
            strict_baseline.then_some(strict_amount),
            base_known_amount,
            (base_paired_count, base_paired_amount),
            base_quantity_incomplete,
            known_samples > 0,
        )?
    } else {
        totals(
            (!base_quantity_incomplete).then_some(strict_priced_count),
            strict_baseline.then_some(strict_amount),
            strict_baseline,
        )?
    };
    let samples = if available {
        known_samples
    } else {
        strict_samples
    };
    let base_amount = base_money.amount.map(|v| v / samples as f64);
    let current = if available {
        paired_quantity_totals(
            current_count,
            current_amount,
            current_known_amount,
            (current_paired_count, current_paired_amount),
            current_quantity_incomplete,
            current_observed,
        )?
    } else {
        totals(
            if current_quantity_incomplete {
                None
            } else {
                current_count
            },
            current_amount,
            current_observed,
        )?
    };
    let enough = |n| !available || n >= 2;
    let same_work = base_work
        .as_ref()
        .zip(current_work.as_ref())
        .is_some_and(|(b, a)| b == a);
    let comparable_average =
        comparable_averages(&base_money, &current, selection_total || same_work)
            .map(|(_, value)| value)
            .filter(|_| enough(samples));
    Ok(json!({
        "count": usual_metric(base_count, current.count.filter(|_| enough(previous)), current.count, previous, percent)?,
        "amount": usual_metric(base_amount, current.amount.filter(|_| enough(samples)), current.amount, samples, percent)?,
        "average": usual_metric(base_money.average, comparable_average, current.average, samples, percent)?
    }))
}

#[derive(Clone, Copy)]
pub(super) struct RegularityPeriod<'a> {
    pub from: &'a str,
    pub to: &'a str,
    pub used: i64,
    pub can_classify_absence: bool,
    pub previous: i64,
    pub gap: i64,
    pub trailing_periods: Option<i64>,
}

pub(super) fn regularity_row(
    tx: &Connection,
    key: &str,
    period: RegularityPeriod<'_>,
) -> Result<Value, String> {
    let RegularityPeriod {
        from,
        to,
        used,
        can_classify_absence,
        previous,
        gap,
        trailing_periods,
    } = period;
    let (first, last, hits, old_hits, last_index): (
        Option<String>,
        Option<String>,
        i64,
        i64,
        Option<i64>,
    ) = tx
        .prepare_cached(
            "SELECT min(f.label),max(f.label),count(CASE WHEN d.observed THEN 1 END),
            (SELECT count(*) FROM adv_baseline_active WHERE key=?1),min(t.distance)
         FROM adv_combined f LEFT JOIN adv_dates d ON d.label=f.label AND d.slot=1
         LEFT JOIN adv_tail t ON t.label=f.label WHERE f.key=?1 AND f.active AND f.label<=?2",
        )
        .map_err(err)?
        .query_row(params![key, to], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .map_err(err)?;
    let trailing = last
        .as_ref()
        .and(trailing_periods)
        .map(|n| last_index.unwrap_or(n));
    let frequency = (used > 0).then(|| percentage(hits as f64, used as f64));
    let old_frequency = (previous > 0).then(|| percentage(old_hits as f64, previous as f64));
    let mut statuses = Vec::new();
    if used >= 2 && frequency >= Some(75.) {
        statuses.push("frequent");
    }
    if used >= 4 && hits > 0 && frequency <= Some(25.) {
        statuses.push("rare");
    }
    if used >= 2
        && previous >= 2
        && old_hits >= 2
        && hits > 0
        && frequency <= old_frequency.map(|x| x / 2.)
    {
        statuses.push("rarer");
    }
    if hits == 0 && can_classify_absence && old_hits > 0 {
        statuses.push("disappeared");
    }
    if hits > 0 && first.as_deref().is_some_and(|d| d >= from) {
        statuses.push("new");
    }
    if trailing.is_some_and(|n| n >= gap) {
        statuses.push("dormant");
    }
    if statuses.is_empty() {
        statuses.push(if used == 0 {
            "unknown"
        } else if hits > 0 {
            "occasional"
        } else if !can_classify_absence {
            "uncertain"
        } else {
            "absent"
        });
    }
    Ok(
        json!({"first":first,"last":last,"hits":hits,"previousHits":old_hits,"frequency":frequency,"previousFrequency":old_frequency,"trailing":trailing,"statuses":statuses}),
    )
}
