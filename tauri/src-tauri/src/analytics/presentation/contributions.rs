//! Common contribution calculations for paginated reports and CSV exports.
use super::*;

pub(super) fn percent_of(value: f64, total: f64, valid: bool) -> Result<Option<f64>, String> {
    if valid && total != 0. {
        Ok(Some(finite(percentage(value, total))?))
    } else {
        Ok(None)
    }
}

pub(super) fn partial_contributions(c: &Connection, metric: &str) -> Result<bool, String> {
    let value = match metric {
        "count" => "count",
        "amount" => "amount",
        _ => return Err("Select amount or count".into()),
    };
    if !observed_reports(c, 1, None)? || !observed_reports(c, 2, None)? {
        return Ok(true);
    }
    c.query_row(
        &format!(
            "SELECT EXISTS(
        SELECT 1 FROM an_values v WHERE v.{value} IS NULL OR (
            EXISTS(SELECT 1 FROM an_missing m WHERE m.slot=3-v.slot AND m.org=v.org)
            AND NOT EXISTS(SELECT 1 FROM an_values other
                WHERE other.slot=3-v.slot AND other.org=v.org AND other.key=v.key)
        ))"
        ),
        [],
        |r| r.get(0),
    )
    .map_err(err)
}

pub(super) fn observed_contribution_rows(metric: &str) -> Result<String, String> {
    let value = match metric {
        "count" => "count",
        "amount" => "known_amount",
        _ => return Err("Select amount or count".into()),
    };
    // The same work can have comparable data in one organization and a
    // missing report in another. Establish pairs before aggregating by work.
    Ok(format!("WITH keys AS (SELECT DISTINCT org,key FROM an_values),
        pairs AS (
            SELECT k.key,
                CASE WHEN b.key IS NOT NULL THEN b.{value}
                     WHEN NOT EXISTS(SELECT 1 FROM an_missing m WHERE m.slot=1 AND m.org=k.org) THEN 0 END base,
                CASE WHEN a.key IS NOT NULL THEN a.{value}
                     WHEN NOT EXISTS(SELECT 1 FROM an_missing m WHERE m.slot=2 AND m.org=k.org) THEN 0 END current
            FROM keys k
            LEFT JOIN an_values b ON b.slot=1 AND b.org=k.org AND b.key=k.key
            LEFT JOIN an_values a ON a.slot=2 AND a.org=k.org AND a.key=k.key
        ), totals AS (
            SELECT key,SUM(base) base,SUM(current) current,SUM(current-base) delta,
                SUM(base) FILTER (WHERE current IS NOT NULL) compared_base
            FROM pairs GROUP BY key
        )
        SELECT t.key,c.name,c.kind,t.base,t.current,t.delta,t.compared_base
        FROM totals t JOIN an_comparison c USING(key)
        WHERE t.base IS NOT NULL OR t.current IS NOT NULL"))
}

pub(super) fn observed_contribution_delta(
    c: &Connection,
    source: &str,
) -> Result<Option<f64>, String> {
    c.query_row(&format!("SELECT SUM(delta) FROM ({source})"), [], |r| {
        r.get::<_, Option<f64>>(0)
    })
    .map_err(err)?
    .map(finite)
    .transpose()
}

pub(super) fn observed_contribution_metrics(
    base: Option<f64>,
    delta: Option<f64>,
    total: Option<f64>,
) -> Result<(Option<f64>, Option<f64>), String> {
    let percent = delta
        .zip(base)
        .map(|(change, value)| percent_of(change, value.abs(), true))
        .transpose()?
        .flatten();
    let contribution = delta
        .zip(total)
        .map(|(change, total)| percent_of(change, total, true))
        .transpose()?
        .flatten();
    Ok((percent, contribution))
}
