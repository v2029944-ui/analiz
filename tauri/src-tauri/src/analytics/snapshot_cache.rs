//! One revision-checked disk-backed workspace per local database.
use super::*;
use sha2::{Digest, Sha256};

const MAX_CACHED_CELLS: i64 = 500_000;
pub(super) const RANGE_KEYS: &str = "SELECT COUNT(DISTINCT key) FROM temp.an_combined";
const RANGE_PERIODS: &str = "SELECT COUNT(*) FROM temp.an_periods";

#[derive(Clone, Copy)]
pub(super) struct SnapshotSize<'a> {
    pub periods: &'static str,
    pub works: &'static str,
    pub range_slots: bool,
    pub report_range: Option<&'a RangeQuery>,
}

impl<'a> SnapshotSize<'a> {
    pub fn range(works: &'static str) -> Self {
        Self {
            periods: RANGE_PERIODS,
            works,
            range_slots: false,
            report_range: None,
        }
    }

    pub fn bounded_to(mut self, range: &'a RangeQuery) -> Self {
        self.report_range = Some(range);
        self
    }

    pub fn filled_ranges(works: &'static str) -> Self {
        Self {
            range_slots: true,
            ..Self::range(works)
        }
    }
}

fn clear_preparation(
    connection: &Connection,
    retain_scope: bool,
    retain_ranges: bool,
) -> Result<(), String> {
    let keep = [
        "an_candidates",
        "an_issues",
        "an_valid",
        "an_scope_nodes",
        "an_scope_groups",
        "an_scope_selections",
        "an_periods",
        "an_missing",
        "an_values",
        "an_combined",
    ];
    let mut statement = connection
        .prepare(
            "SELECT type,name FROM sqlite_temp_schema WHERE type IN ('table','view')
                  AND substr(name,1,7)<>'sqlite_' ORDER BY type DESC",
        )
        .map_err(err)?;
    let objects = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    drop(statement);
    for (kind, name) in objects {
        if matches!(name.as_str(), "analysis_filters" | "analysis_filter_items")
            || super::temporary_filters::group_exclusion_object(&name)
            || super::daily_scope::lease_object(&name)
        {
            continue;
        }
        if retain_scope && keep.contains(&name.as_str()) {
            continue;
        }
        if retain_ranges && name == "an_snapshot_ranges" {
            continue;
        }
        let name = name.replace('"', "\"\"");
        connection
            .execute_batch(&format!("DROP {kind} temp.\"{name}\""))
            .map_err(err)?;
    }
    if retain_scope && !retain_ranges {
        connection
            .execute_batch(
                "DELETE FROM temp.an_periods; DELETE FROM temp.an_missing;
             DELETE FROM temp.an_values; DELETE FROM temp.an_combined;",
            )
            .map_err(err)?;
    }
    Ok(())
}

pub(super) fn fill_cached_range(
    c: &Connection,
    scope: &AnalysisScope,
    range: &RangeQuery,
    slot: i64,
) -> Result<(), String> {
    let unchanged: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM temp.an_snapshot_ranges WHERE slot=?1 AND first=?2 AND last=?3)",
        params![slot, range.from, range.to],
        |row| row.get(0),
    ).map_err(err)?;
    if unchanged {
        return Ok(());
    }
    clear_range_slot(c, slot)?;
    fill_range(c, scope, range, slot)?;
    c.execute(
        "INSERT INTO temp.an_snapshot_ranges VALUES(?1,?2,?3)",
        params![slot, range.from, range.to],
    )
    .map_err(err)?;
    Ok(())
}

fn clear_range_slot(c: &Connection, slot: i64) -> Result<(), String> {
    for table in [
        "an_periods",
        "an_missing",
        "an_values",
        "an_combined",
        "an_snapshot_ranges",
    ] {
        c.execute(&format!("DELETE FROM temp.{table} WHERE slot=?1"), [slot])
            .map_err(err)?;
    }
    Ok(())
}

fn within_budget(
    connection: &Connection,
    scope: &AnalysisScope,
    size: SnapshotSize<'_>,
) -> Result<bool, String> {
    let periods = count_sql(connection, size.periods)?;
    let organizations = selected_organization_count(connection, scope)?;
    let works = count_sql(connection, size.works)?;
    let candidates = count_sql(connection, "SELECT COUNT(*) FROM temp.an_candidates")?;
    let issues = count_sql(connection, "SELECT COUNT(*) FROM temp.an_issues")?;
    Ok(candidates <= MAX_CACHED_CELLS
        && issues <= MAX_CACHED_CELLS
        && periods
            .saturating_mul(organizations)
            .saturating_mul(works.max(1))
            <= MAX_CACHED_CELLS)
}

impl Analytics<'_> {
    pub(super) fn with_range_snapshot<T, E: From<AnalysisReadError> + From<String>>(
        &self,
        revision: i64,
        scope: &AnalysisScope,
        range: &RangeQuery,
        read: impl FnOnce(&Connection) -> Result<T, E>,
    ) -> Result<T, E> {
        self.with_cached_snapshot(
            revision,
            scope,
            json!(["range", range]),
            SnapshotSize::filled_ranges(RANGE_KEYS),
            |tx| {
                clear_range_slot(tx, 2)?;
                fill_cached_range(tx, scope, range, 1)
            },
            read,
        )
    }

    pub(super) fn with_cached_snapshot<T, E: From<AnalysisReadError> + From<String>>(
        &self,
        revision: i64,
        scope: &AnalysisScope,
        parameters: Value,
        size: SnapshotSize<'_>,
        prepare: impl FnOnce(&Connection) -> Result<(), String>,
        read: impl FnOnce(&Connection) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut connection = self.database.connect_snapshot(self.control)?;
        let metrics = connection.metrics();
        let mut tx = connection.transaction().map_err(AnalysisReadError::from)?;
        // Pin the main SQLite read before reading data_version and filter rows.
        super::super::read_model::check_analysis_revision(&tx, revision)?;
        filter_check(&tx, &scope.organizations, revision, "organizations")?;
        if let Some(id) = &scope.names {
            filter_check(&tx, id, revision, "names")?;
        }
        let schema: i64 = tx
            .pragma_query_value(Some("main"), "user_version", |row| row.get(0))
            .map_err(AnalysisReadError::from)?;
        let version: i64 = tx
            .pragma_query_value(Some("main"), "data_version", |row| row.get(0))
            .map_err(AnalysisReadError::from)?;
        if let Some(data) = self.daily_data {
            data.install(&tx)?;
        }
        let identity = analysis_presentation::fingerprint(
            &tx,
            revision,
            scope,
            json!([schema, version, self.daily_data, size.report_range]),
        )?;
        let preparation = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&parameters).map_err(err)?)
        );
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_temp_schema WHERE name='an_snapshot_memo')",
                [],
                |row| row.get(0),
            )
            .map_err(AnalysisReadError::from)?;
        let previous: Option<(String, String, bool)> = if exists {
            tx.query_row(
                "SELECT scope,preparation,range_slots FROM temp.an_snapshot_memo",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(AnalysisReadError::from)?
        } else {
            None
        };
        let same_scope = previous
            .as_ref()
            .is_some_and(|(key, _, _)| key == &identity);
        let ready = same_scope
            && previous
                .as_ref()
                .is_some_and(|(_, key, _)| key == &preparation);
        if ready {
            metrics.record_hit();
        } else {
            metrics.record_miss();
            let retain_ranges = same_scope
                && size.range_slots
                && previous.as_ref().is_some_and(|(_, _, permits)| *permits);
            clear_preparation(&tx, same_scope, retain_ranges)?;
            if !same_scope {
                if let Some(range) = size.report_range {
                    super::workspace::range_workspace(&tx, revision, scope, range)?;
                } else {
                    workspace(&tx, revision, scope)?;
                }
            }
            if size.range_slots && !retain_ranges {
                tx.execute_batch("CREATE TEMP TABLE an_snapshot_ranges(slot INTEGER PRIMARY KEY, first TEXT NOT NULL, last TEXT NOT NULL);").map_err(AnalysisReadError::from)?;
            }
            prepare(&tx)?;
        }
        if !ready && !within_budget(&tx, scope, size)? {
            // Return the computed result and restore the previous snapshot.
            metrics.record_budget_rejection();
            return read(&tx);
        }
        // The read phase may use extra TEMP tables. Roll those back so only
        // the validated preparation becomes visible to subsequent requests.
        let result = {
            let stage = tx.savepoint().map_err(AnalysisReadError::from)?;
            let value = read(&stage)?;
            stage.finish().map_err(AnalysisReadError::from)?;
            value
        };
        if ready {
            tx.commit().map_err(AnalysisReadError::from)?;
        } else {
            tx.execute_batch("CREATE TEMP TABLE an_snapshot_memo(scope TEXT NOT NULL,preparation TEXT NOT NULL,range_slots INTEGER NOT NULL);")
                .map_err(AnalysisReadError::from)?;
            tx.execute(
                "INSERT INTO temp.an_snapshot_memo VALUES(?1,?2,?3)",
                params![identity, preparation, size.range_slots],
            )
            .map_err(AnalysisReadError::from)?;
            metrics.finish_preparation(tx)?;
        }
        Ok(result)
    }
}
