//! Source-scoped calendar coverage and bounded filter choices for F-32.
use super::analysis_presentation::{normalized, presentation_functions};
use super::snapshot_cache::SnapshotSize;
use super::workspace::{create_daily_identity_catalog, fill_periods};
use super::*;
use crate::storage::part_sources::PartsSource;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailyFilterScope {
    pub revision: i64,
    pub data: DailyDataScope,
    pub organizations: Vec<String>,
    pub range: RangeQuery,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailyFilterContextRequest {
    pub scope: DailyFilterScope,
    pub search: String,
    pub page_index: usize,
    pub limit: usize,
    pub selected_keys: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailyBoundsRequest {
    pub revision: i64,
    pub data: DailyDataScope,
    pub organizations: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct DailyBounds {
    pub revision: i64,
    pub data: DailyDataScope,
    pub sources: Vec<PartsSource>,
    pub first_day: Option<String>,
    pub last_day: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DailyFilterDay {
    pub day: String,
    pub covered_organizations: i64,
    pub missing_organizations: i64,
}

#[derive(Debug, Serialize)]
pub struct DailyFilterOrganization {
    pub name: String,
    pub covered_days: i64,
}

#[derive(Debug, Serialize)]
pub struct DailyFilterName {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct DailyFilterContext {
    pub revision: i64,
    pub data: DailyDataScope,
    pub sources: Vec<PartsSource>,
    /// Bounds of valid daily reports for the selected source and organizations.
    pub first_day: Option<String>,
    pub last_day: Option<String>,
    /// Coverage for the requested calendar window, including absent days.
    pub days: Vec<DailyFilterDay>,
    pub organizations: Vec<DailyFilterOrganization>,
    pub candidates: Vec<DailyFilterName>,
    pub candidate_count: i64,
    /// Selected daily identities are kept even when unavailable in this window.
    pub selected: Vec<DailyFilterName>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailySourceRollupRequest {
    pub scope: DailyFilterScope,
    pub grouping: String,
    pub after: Option<String>,
    pub limit: usize,
}

fn prepare_context(
    tx: &Connection,
    scope: &AnalysisScope,
    range: &RangeQuery,
) -> Result<(), String> {
    fill_periods(tx, scope, range, 1)?;
    tx.execute_batch(
        "CREATE TEMP TABLE an_filter_works(work TEXT PRIMARY KEY) WITHOUT ROWID;
         INSERT OR IGNORE INTO an_filter_works
           SELECT x.work FROM temp.an_periods p JOIN temp.an_valid v ON v.start=p.start
           JOIN report_rows x ON x.report_id=v.report_id AND x.organization=v.org WHERE p.slot=1;
         CREATE TEMP TABLE an_filter_keys(key TEXT PRIMARY KEY) WITHOUT ROWID;
         INSERT OR IGNORE INTO an_filter_keys
           SELECT 'work:'||work FROM an_filter_works
           UNION ALL SELECT g.key FROM an_filter_works w JOIN analysis_groups g USING(work)
           UNION ALL SELECT a.ancestor_key FROM an_filter_works w JOIN analysis_groups g USING(work)
                     JOIN analysis_group_ancestors a ON a.descendant_key=g.key;",
    )
    .map_err(err)?;
    let unindexed_identity: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.reports r LEFT JOIN main.analysis_reports a ON a.report_id=r.id
            WHERE r.report_type='day' AND a.report_id IS NULL)",
        [], |r| r.get(0),
    ).map_err(err)?;
    if unindexed_identity {
        return Err("Daily work catalog contains unindexed history".into());
    }
    create_daily_identity_catalog(tx)?;
    tx.execute_batch("CREATE INDEX temp.an_filter_names_key ON unified_names(key);")
        .map_err(err)?;
    presentation_functions(tx)
}

fn context(
    tx: &Connection,
    scope: &AnalysisScope,
    request: &DailyFilterContextRequest,
) -> Result<DailyFilterContext, AnalysisReadError> {
    let (first_day, last_day) =
        tx.query_row("SELECT min(start),max(start) FROM temp.an_valid", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    let mut statement = tx.prepare(
        "WITH covered AS (
           SELECT v.start,count(*) n FROM temp.an_valid v
           JOIN temp.an_periods p ON p.slot=1 AND p.start=v.start GROUP BY v.start
         ) SELECT p.start,coalesce(c.n,0),?1-coalesce(c.n,0) FROM temp.an_periods p
         LEFT JOIN covered c USING(start) WHERE p.slot=1 ORDER BY p.start",
    )?;
    let organization_count = selected_organization_count(tx, scope)?;
    let days = statement
        .query_map([organization_count], |r| {
            Ok(DailyFilterDay {
                day: r.get(0)?,
                covered_organizations: r.get(1)?,
                missing_organizations: r.get(2)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut statement = tx.prepare(
        "WITH covered AS (
           SELECT v.org,count(*) n FROM temp.an_valid v
           JOIN temp.an_periods p ON p.slot=1 AND p.start=v.start GROUP BY v.org
         ) SELECT f.item,coalesce(c.n,0) FROM analysis_filter_items f
         LEFT JOIN covered c ON c.org=f.item WHERE f.id=?1 ORDER BY f.ordinal",
    )?;
    let organizations = statement
        .query_map([&scope.organizations], |r| {
            Ok(DailyFilterOrganization {
                name: r.get(0)?,
                covered_days: r.get(1)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    // Preserve the legacy picker rules for name collisions, label size and
    // identity. The source/range evidence alone marks a candidate as available.
    let term = normalized(&request.search);
    let candidate_count = tx.query_row(
        "SELECT count(*) FROM temp.an_filter_keys a CROSS JOIN temp.unified_names n USING(key)
         WHERE instr(classic_normalized(n.name),?1)>0",
        [&term],
        |r| r.get(0),
    )?;
    let offset = direct_page_offset(request.page_index, request.limit, candidate_count)?;
    let mut statement = tx.prepare(
        "SELECT n.key,n.label,n.kind,1 FROM temp.an_filter_keys a CROSS JOIN temp.unified_names n USING(key)
         WHERE instr(classic_normalized(n.name),?1)>0
         ORDER BY (instr(classic_normalized(n.name),?1)<>1),n.name COLLATE classic_ru,n.key LIMIT ?2 OFFSET ?3",
    )?;
    let candidates = statement
        .query_map(params![term, request.limit as i64, offset], filter_name)?
        .collect::<Result<Vec<_>, _>>()?;
    let keys = serde_json::to_string(&request.selected_keys).map_err(err)?;
    let mut statement = tx.prepare(
        "WITH selections AS (SELECT value,min(key) ordinal FROM json_each(?1) GROUP BY value)
         SELECT n.key,n.label,n.kind,a.key IS NOT NULL FROM selections s
         JOIN temp.unified_names n ON n.key=s.value
         LEFT JOIN temp.an_filter_keys a ON a.key=n.key ORDER BY s.ordinal",
    )?;
    let selected = statement
        .query_map([keys], filter_name)?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(DailyFilterContext {
        revision: request.scope.revision,
        data: request.scope.data.clone(),
        sources: PartsSource::list(tx)?,
        first_day,
        last_day,
        days,
        organizations,
        candidates,
        candidate_count,
        selected,
    })
}

fn filter_name(row: &rusqlite::Row<'_>) -> rusqlite::Result<DailyFilterName> {
    Ok(DailyFilterName {
        key: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        available: row.get(3)?,
    })
}

impl Storage {
    /// Daily intervals are one day long. Two valid reports conflict exactly
    /// when their organization and date match. Match workspace::CONFLICT_SQL
    /// without building work identities, hierarchy or calendar cells.
    pub fn analysis_daily_bounds(
        &self,
        request: &DailyBoundsRequest,
        control: Option<&AnalysisReadControl>,
    ) -> Result<DailyBounds, AnalysisReadError> {
        self.with_daily_analysis_scope(
            DailyRead {
                revision: request.revision,
                data: &request.data,
                organizations: &request.organizations,
                ranges: &[],
            },
            (&[], &[]),
            control,
            |analysis, scope| {
                let mut connection = analysis.database.connect_with_control(control)?;
                let tx = connection.transaction()?;
                super::super::read_model::check_analysis_revision(&tx, request.revision)?;
                request.data.install(&tx)?;
                super::workspace::check_workspace_inputs(&tx, request.revision, scope)?;
                let (first_day, last_day) = tx.query_row(
                    "SELECT min(day), max(day) FROM (
                       SELECT r.period_start AS day FROM reports r
                       JOIN analysis_reports a ON a.report_id=r.id AND a.valid=1
                       JOIN analysis_orgs o ON o.report_id=r.id
                       JOIN analysis_filter_items f ON f.id=?1 AND f.item=o.org
                       WHERE r.report_type='day'
                       GROUP BY o.org,r.period_start HAVING count(*)=1
                     )",
                    [&scope.organizations],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                let sources = PartsSource::list(&tx)?;
                analysis.check_read_control()?;
                Ok(DailyBounds {
                    revision: request.revision,
                    data: request.data.clone(),
                    sources,
                    first_day,
                    last_day,
                })
            },
        )
    }

    pub fn analysis_daily_filter_context(
        &self,
        request: &DailyFilterContextRequest,
        control: Option<&AnalysisReadControl>,
    ) -> Result<DailyFilterContext, AnalysisReadError> {
        let input = &request.scope;
        let (first, last) = range_bounds("day", &input.range)?;
        if (last - first).num_days() >= 366
            || !(1..=50).contains(&request.limit)
            || request.selected_keys.len() > 50
            || request.selected_keys.iter().any(String::is_empty)
            || request.search.len() > 512
        {
            return Err("Invalid daily filter context bounds".into());
        }
        for key in &request.selected_keys {
            key_bound(key)?;
        }
        self.with_daily_analysis_scope(
            DailyRead {
                revision: input.revision,
                data: &input.data,
                organizations: &input.organizations,
                ranges: &[&input.range],
            },
            (&[], &[]),
            control,
            |analysis, scope| {
                analysis.with_cached_snapshot(
                    input.revision,
                    scope,
                    json!(["daily-filter-context", input.range]),
                    SnapshotSize::range("SELECT count(*) FROM temp.an_filter_works"),
                    |tx| prepare_context(tx, scope, &input.range),
                    |tx| context(tx, scope, request),
                )
            },
        )
    }

    pub fn analysis_daily_source_rollup(
        &self,
        request: &DailySourceRollupRequest,
        selection: (&[String], &[String]),
        control: Option<&AnalysisReadControl>,
    ) -> Result<DailyRollupPage, AnalysisReadError> {
        let input = &request.scope;
        self.with_daily_analysis_scope(
            DailyRead {
                revision: input.revision,
                data: &input.data,
                organizations: &input.organizations,
                ranges: &[&input.range],
            },
            selection,
            control,
            |analysis, scope| {
                analysis.analysis_daily_rollup(
                    input.revision,
                    scope,
                    &input.range,
                    &request.grouping,
                    request.after.as_deref(),
                    request.limit,
                )
            },
        )
    }
}
