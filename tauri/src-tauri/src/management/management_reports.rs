use super::super::management_job::JobRead;
use super::*;
use rusqlite::{params_from_iter, types::Value as SqlValue};
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
#[derive(serde::Serialize)]
pub struct ReportSourceBreakdown {
    pub source_id: String,
    pub name: String,
    pub present: bool,
    pub organizations: i64,
    pub rows: i64,
    pub rows_without_amount: i64,
    pub known_amount: Option<f64>,
}

#[derive(serde::Serialize)]
pub struct ReportRowsDetails {
    #[serde(flatten)]
    pub page: SqlPage<crate::storage::IndexedRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub source_breakdown: Vec<ReportSourceBreakdown>,
}

struct List<'a> {
    c: &'a Connection,
    organizations: bool,
    job: &'a ManagementJob,
}
impl<'de> DeserializeSeed<'de> for List<'_> {
    type Value = i64;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<i64, D::Error> {
        struct V<'a>(List<'a>);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = i64;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("report metadata array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<i64, A::Error> {
                use serde::de::Error;
                let mut n = 0i64;
                if self.0.organizations {
                    while let Some(s) = a.next_element::<String>()? {
                        self.0.job.check().map_err(A::Error::custom)?;
                        label(&s).map_err(A::Error::custom)?;
                        self.0
                            .c
                            .execute(
                                "INSERT INTO temp.management_org_stage VALUES(?1,?2)",
                                params![n, s],
                            )
                            .map_err(A::Error::custom)?;
                        n = n
                            .checked_add(1)
                            .ok_or_else(|| A::Error::custom("Too many organizations"))?;
                    }
                } else {
                    while a.next_element::<IgnoredAny>()?.is_some() {
                        self.0.job.check().map_err(A::Error::custom)?;
                        n = n
                            .checked_add(1)
                            .ok_or_else(|| A::Error::custom("Too many warnings"))?;
                    }
                }
                Ok(n)
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<i64, E> {
                Ok(0)
            }
        }
        d.deserialize_any(V(self))
    }
}
struct Meta<'a> {
    c: &'a Connection,
    job: &'a ManagementJob,
}
impl<'de> DeserializeSeed<'de> for Meta<'_> {
    type Value = (Option<f64>, i64, bool);
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        struct V<'a>(Meta<'a>);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = (Option<f64>, i64, bool);
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("report object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Self::Value, A::Error> {
                use serde::de::Error;
                let mut seen = [false; 3];
                let mut amount = None;
                let mut warnings = 0;
                let mut shared = false;
                while let Some(k) = a.next_key::<String>()? {
                    self.0.job.check().map_err(A::Error::custom)?;
                    if let Some(i) = ["amount", "organizations", "warnings"]
                        .iter()
                        .position(|x| *x == k)
                    {
                        if seen[i] {
                            return Err(A::Error::custom("Duplicate report metadata"));
                        }
                        seen[i] = true;
                        match i {
                            0 => {
                                amount = a.next_value::<Option<f64>>()?;
                                if amount.is_some_and(|n| !n.is_finite()) {
                                    return Err(A::Error::custom("Invalid saved amount"));
                                }
                            }
                            1 => {
                                a.next_value_seed(List {
                                    c: self.0.c,
                                    organizations: true,
                                    job: self.0.job,
                                })?;
                            }
                            _ => {
                                warnings = a.next_value_seed(List {
                                    c: self.0.c,
                                    organizations: false,
                                    job: self.0.job,
                                })?
                            }
                        }
                    } else {
                        if matches!(
                            k.as_str(),
                            "sourceDiagnosticsReport" | "sourceDiagnostics" | "sourceIssues"
                        ) {
                            shared = true;
                        }
                        a.next_value::<IgnoredAny>()?;
                    }
                }
                Ok((amount, warnings, shared))
            }
        }
        d.deserialize_map(V(self))
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ManagementReportFilter {
    pub report_type: Option<String>,
    pub organization: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagementReportCursor {
    pub start: String,
    pub id: String,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManagementReportRowsCursor {
    After(i64),
    Before(i64),
}

#[derive(Debug, Serialize)]
pub struct ManagementReport {
    pub shared_source_artifact: bool,
    pub id: String,
    pub report_type: String,
    pub start: String,
    pub end: String,
    pub source_name: Option<String>,
    pub rows: i64,
    pub amount: Option<f64>,
    pub saved_amount: Option<f64>,
    pub warnings: i64,
    pub organizations: i64,
}
impl ManagementReport {
    pub fn cursor(&self) -> ManagementReportCursor {
        ManagementReportCursor {
            start: self.start.clone(),
            id: self.id.clone(),
        }
    }
}
#[derive(Debug, Serialize)]
pub struct ManagementReportSummary {
    pub reports: i64,
    pub rows: i64,
    pub amount: Option<f64>,
    pub warnings: i64,
    pub first: Option<String>,
    pub latest: Option<String>,
    pub periods: i64,
}
#[derive(Debug, Serialize)]
pub struct ManagementPeriod {
    pub start: String,
    pub end: String,
    pub reports: i64,
}
fn valid_filter(f: &ManagementReportFilter) -> Result<(), String> {
    if f.report_type
        .as_deref()
        .is_some_and(|s| !REPORT_TYPES.contains(&s))
        || f.from.as_deref().is_some_and(|s| !valid_date(s))
        || f.to.as_deref().is_some_and(|s| !valid_date(s))
        || matches!((&f.from,&f.to),(Some(a),Some(b))if a>b)
    {
        return Err("Invalid management report filter".into());
    }
    if let Some(o) = &f.organization {
        label(o)?;
    }
    Ok(())
}
const REPORT_TABLES: &str = "FROM reports r JOIN management_report_meta m ON m.report_id=r.id JOIN report_row_index i ON i.report_id=r.id";
const ORGANIZATION_FILTER: &str =
    "EXISTS(SELECT 1 FROM management_report_orgs o WHERE o.report_id=r.id AND o.org=?)";

// Keep absent filters out of SQL so SQLite can constrain the existing
// report_type/period_start index. Values remain bound separately.
fn report_filters(f: &ManagementReportFilter) -> (String, Vec<SqlValue>) {
    let mut predicates = vec!["1"];
    let mut values = Vec::new();
    for (predicate, value) in [
        ("r.report_type=?", &f.report_type),
        ("r.period_start>=?", &f.from),
        ("r.period_start<=?", &f.to),
        (ORGANIZATION_FILTER, &f.organization),
    ] {
        if let Some(value) = value {
            predicates.push(predicate);
            values.push(value.clone().into());
        }
    }
    (predicates.join(" AND "), values)
}

fn report_rows_query(
    filter: &ManagementReportFilter,
    after: Option<&ManagementReportCursor>,
    size: usize,
    offset: i64,
) -> (String, Vec<SqlValue>) {
    let (mut predicate, mut values) = report_filters(filter);
    if let Some(cursor) = after {
        // The separate upper bound lets the index seek to the cursor date.
        // Within that date, IDs still sort ascending.
        predicate.push_str(" AND r.period_start<=? AND (r.period_start<? OR r.id>?)");
        values.extend([
            cursor.start.clone().into(),
            cursor.start.clone().into(),
            cursor.id.clone().into(),
        ]);
    }
    values.extend([SqlValue::from(size as i64), offset.into()]);
    let sql = format!(
        "SELECT r.id,r.report_type,r.period_start,r.period_end,r.source_name,i.row_count,
                m.amount,m.saved_amount,m.warnings,
                (SELECT COUNT(*) FROM management_report_orgs o WHERE o.report_id=r.id),
                m.shared_source_artifact
         {REPORT_TABLES} WHERE {predicate} ORDER BY r.period_start DESC,r.id LIMIT ? OFFSET ?"
    );
    (sql, values)
}

fn ready(
    pool: &analysis_connection::LocalConnections,
    c: &Connection,
    rev: i64,
    f: &ManagementReportFilter,
) -> Result<(), String> {
    check_revision(c, rev)?;
    valid_filter(f)?;
    // Pin the main read above. Index-only writes do not change the report
    // revision, but change this connection's SQLite data version.
    let data_version = c
        .pragma_query_value(Some("main"), "data_version", |r| r.get(0))
        .map_err(err)?;
    pool.check_report_readiness(rev, data_version, f.report_type.as_deref(), || {
        check_metadata_bounds(c)?;
        // The readiness check still covers reports outside the page filters.
        let report_type = if f.report_type.is_some() {
            "r.report_type=? AND "
        } else {
            ""
        };
        let missing: bool = c
            .query_row(
                &format!(
                    "SELECT EXISTS(SELECT 1 FROM reports r
                 LEFT JOIN management_report_meta m ON m.report_id=r.id
                 LEFT JOIN report_row_index i ON i.report_id=r.id
                 WHERE {report_type}(m.report_id IS NULL OR i.report_id IS NULL))"
                ),
                params_from_iter(f.report_type.iter()),
                |row| row.get(0),
            )
            .map_err(err)?;
        if missing {
            return Err("Report summaries contain unindexed history".into());
        }
        Ok(())
    })
}
pub(in crate::storage) fn index_management_report_in(c: &Connection, id: &str, job: &ManagementJob) -> Result<(), String> {
    label(id)?;
    job.check()?;
    c.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS management_org_stage(ordinal INTEGER PRIMARY KEY,org TEXT);
         DELETE FROM temp.management_org_stage;",
    ).map_err(err)?;
    let indexed: bool = c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM report_row_index WHERE report_id=?1)",
            [id],
            |r| r.get(0),
        )
        .map_err(err)?;
    if !indexed {
        return Err("Raw report index missing; run index_report before metadata indexing".into());
    }
    let rowid: i64 = c
        .query_row("SELECT rowid FROM reports WHERE id=?1", [id], |r| r.get(0))
        .map_err(err)?;
    let (saved, warnings, shared) = {
        let raw = c
            .blob_open("main", "reports", "json", rowid, true)
            .map_err(err)?;
        let bounded = read_model::TokenBounded::new(JobRead { inner: raw, job });
        let mut deserialize =
            serde_json::Deserializer::from_reader(BufReader::with_capacity(8192, bounded));
        let result = Meta { c, job }.deserialize(&mut deserialize).map_err(err)?;
        deserialize.end().map_err(err)?;
        result
    };
    let amount: Option<f64> = c
        .query_row(
            "SELECT CASE WHEN COUNT(*)=0 THEN 0 WHEN COUNT(amount)=COUNT(*) THEN SUM(amount) END
         FROM report_rows WHERE report_id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(err)?;
    let amount = amount.map(num).transpose()?;
    c.execute(
        "DELETE FROM management_report_orgs WHERE report_id=?1",
        [id],
    )
    .map_err(err)?;
    c.execute(
        "INSERT INTO management_report_orgs SELECT ?1,ordinal,org FROM temp.management_org_stage",
        [id],
    )
    .map_err(err)?;
    c.execute(
        "INSERT INTO management_report_meta VALUES(?1,?2,?3,?4,?5) ON CONFLICT(report_id)
         DO UPDATE SET amount=excluded.amount,saved_amount=excluded.saved_amount,
         warnings=excluded.warnings,shared_source_artifact=excluded.shared_source_artifact",
        params![id, amount, saved, warnings, shared],
    )
    .map_err(err)?;
    Ok(())
}

const STARTUP_BATCH_SIZE: usize = 256;

// Only the internal stream can choose write order. Public pages retain their
// (period_start, id) cursor. The caller pins the revision and checks metadata
// bounds on this connection before reading any headers.
fn startup_headers(
    db: &Connection,
    filter: &ReadFilter,
    after: Option<(&str, &str)>,
    size: usize,
) -> Result<Vec<ReportHeader>, String> {
    let Some(kind) = filter.report_type.as_deref() else {
        return read_model::read_report_page_in(db, filter, after, size, true);
    };
    // Keep the date index for warm starts, small repairs and short batches.
    if size != STARTUP_BATCH_SIZE || after.is_none() {
        let page = read_model::read_report_page_in(db, filter, after, size, true)?;
        if size != STARTUP_BATCH_SIZE || page.len() < size {
            return Ok(page);
        }
    }

    // Projection keys start with report_id. Walking opaque IDs in key order
    // avoids rewriting scattered B-tree pages at every commit. Unary + keeps
    // SQLite from picking reports_by_period and sorting all remaining rows.
    let id = after.map(|(_, id)| id);
    let seek = if id.is_some() { "AND r.id > ?" } else { "" };
    let mut stmt = db
        .prepare_cached(&format!(
            "SELECT r.id,r.report_type,r.period_start,r.period_end,r.source_name
             FROM reports r WHERE +r.report_type=? {seek} AND (
                NOT EXISTS(SELECT 1 FROM analysis_reports WHERE report_id=r.id)
                OR NOT EXISTS(SELECT 1 FROM report_row_index WHERE report_id=r.id)
                OR NOT EXISTS(SELECT 1 FROM management_report_meta WHERE report_id=r.id)
             ) ORDER BY r.id LIMIT {STARTUP_BATCH_SIZE}"
        ))
        .map_err(err)?;
    let rows = stmt
        .query_map(params_from_iter(std::iter::once(kind).chain(id)), |row| {
            Ok(ReportHeader {
                id: row.get(0)?,
                report_type: row.get(1)?,
                period_start: row.get(2)?,
                period_end: row.get(3)?,
                source_name: row.get(4)?,
            })
        })
        .map_err(err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(err)
}

pub(in crate::storage) fn index_startup_batches_in(
    db: &Connection,
    revision: i64,
    filter: &ReadFilter,
    job: &ManagementJob,
    mut progress: impl FnMut(usize) -> Result<(), String>,
) -> Result<usize, String> {
    job.run(db, || {
        let mut validated_version: Option<i64> = None;
        let mut processed = 0;
        let mut cursor: Option<(String, String)> = None;
        // A bounded existence probe keeps the original short commits for small profiles.
        let large: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM reports LIMIT 1 OFFSET ?1)",
                [STARTUP_BATCH_SIZE - 1],
                |row| row.get(0),
            )
            .map_err(err)?;
        let batch_size = if large { STARTUP_BATCH_SIZE } else { 20 };
        loop {
            job.check()?;
            let tx = db.unchecked_transaction().map_err(err)?;
            // Pin this snapshot before checking data_version. The value is only
            // comparable on this connection and ignores our own index commits.
            check_revision(&tx, revision)?;
            let version = tx
                .pragma_query_value(Some("main"), "data_version", |r| r.get(0))
                .map_err(err)?;
            if validated_version != Some(version) {
                check_metadata_bounds(&tx)?;
                // Another connection can invalidate projections for an earlier
                // date without changing the logical report revision. The query
                // already excludes ready reports, so revisit all missing rows.
                cursor = None;
                validated_version = Some(version);
            }
            let after = cursor
                .as_ref()
                .map(|(start, id)| (start.as_str(), id.as_str()));
            let headers = startup_headers(&tx, filter, after, batch_size)?;
            for header in &headers {
                index_startup_report_in(&tx, header, job).map_err(|error| {
                    format!(
                        "Пакет индексации не сохранён (отчёт {}): {error}",
                        header.id
                    )
                })?;
            }
            let done = headers.len() < batch_size;
            job.finish_batch(tx, done)?;
            processed += headers.len();
            if done {
                return Ok(processed);
            }
            cursor = headers.into_iter().last().map(|h| (h.period_start, h.id));
            progress(processed)?;
        }
    })
}

pub(in crate::storage) fn index_startup_report_in(
    c: &Connection,
    header: &ReportHeader,
    job: &ManagementJob,
) -> Result<(), String> {
    job.check()?;
    let raw_eligible =
        crate::storage::analytics::index_analysis_report_in(c, &header.id, || job.check())?;
    let indexed: bool = c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM report_row_index WHERE report_id=?1)",
            [&header.id],
            |r| r.get(0),
        )
        .map_err(err)?;
    if !indexed {
        // Preserve the distinction between an analysis quality finding and
        // a complete raw index for browsing the restored report.
        if !raw_eligible || !valid_date(&header.period_start) || !valid_date(&header.period_end) {
            return Ok(());
        }
        read_model::index_raw_report_in(c, &header.id, || {})?;
    }
    index_management_report_in(c, &header.id, job)
}

impl Storage {
    pub fn index_unified_startup_report(
        &self,
        header: &ReportHeader,
        revision: i64,
        job: &ManagementJob,
    ) -> Result<(), String> {
        let _guard = self.gate.lock().map_err(err)?;
        let c = self.connect()?;
        job.run(&c, || {
            let tx = c.unchecked_transaction().map_err(err)?;
            check_revision(&tx, revision)?;
            check_metadata_bounds(&tx)?;
            index_startup_report_in(&tx, header, job)?;
            job.finish(tx)
        })
    }

    pub fn management_index_report(
        &self,
        id: &str,
        rev: i64,
        job: &ManagementJob,
    ) -> Result<(), String> {
        label(id)?;
        job.check()?;
        let c = self.management_connect()?;
        job.run(&c, || {
            let tx = c.unchecked_transaction().map_err(err)?;
            check_revision(&tx, rev)?;
            check_metadata_bounds(&tx)?;
            index_management_report_in(&tx, id, job)?;
            job.finish(tx)
        })
    }

    pub fn management_report_summary(
        &self,
        rev: i64,
        f: &ManagementReportFilter,
    ) -> Result<ManagementReportSummary, String> {
        let mut c = self.management_read_connection()?;
        let tx = c.transaction().map_err(err)?;
        ready(&self.local_connections, &tx, rev, f)?;
        let (predicate, values) = report_filters(f);
        let sql = format!(
            "SELECT COUNT(*),COALESCE(SUM(i.row_count),0),
                    CASE WHEN COUNT(*)=0 THEN 0 WHEN COUNT(m.amount)=COUNT(*) THEN SUM(m.amount) END,
                    COALESCE(SUM(m.warnings),0),MIN(r.period_start),MAX(r.period_start),
                    COUNT(DISTINCT r.period_start)
             {REPORT_TABLES} WHERE {predicate}"
        );
        let out = tx
            .query_row(&sql, params_from_iter(values), |r| {
                Ok(ManagementReportSummary {
                    reports: r.get(0)?,
                    rows: r.get(1)?,
                    amount: r.get(2)?,
                    warnings: r.get(3)?,
                    first: r.get(4)?,
                    latest: r.get(5)?,
                    periods: r.get(6)?,
                })
            })
            .map_err(err)?;
        out.amount.map(num).transpose()?;
        Ok(out)
    }
    pub fn management_report_page(
        &self,
        rev: i64,
        f: &ManagementReportFilter,
        after: Option<&ManagementReportCursor>,
        size: usize,
    ) -> Result<Vec<ManagementReport>, String> {
        batch(size)?;
        if let Some(a) = after {
            label(&a.id)?;
            if !valid_date(&a.start) {
                return Err("Invalid report cursor".into());
            }
        }
        let mut c = self.management_read_connection()?;
        let tx = c.transaction().map_err(err)?;
        ready(&self.local_connections, &tx, rev, f)?;
        Self::report_rows(&tx, f, after, size, 0)
    }

    pub fn management_report_window(
        &self,
        rev: i64,
        f: &ManagementReportFilter,
        page_index: usize,
        size: usize,
    ) -> Result<SqlPage<ManagementReport>, String> {
        batch(size)?;
        let mut c = self.management_read_connection()?;
        let tx = c.transaction().map_err(err)?;
        ready(&self.local_connections, &tx, rev, f)?;
        let (predicate, values) = report_filters(f);
        let count = format!("SELECT COUNT(*) {REPORT_TABLES} WHERE {predicate}");
        let total_rows = tx
            .query_row(&count, params_from_iter(values), |r| r.get(0))
            .map_err(err)?;
        let offset = direct_page_offset(page_index, size, total_rows)?;
        let rows = Self::report_rows(&tx, f, None, size, offset)?;
        Ok(SqlPage { rows, total_rows })
    }

    fn report_rows(
        tx: &Transaction<'_>,
        f: &ManagementReportFilter,
        after: Option<&ManagementReportCursor>,
        size: usize,
        offset: i64,
    ) -> Result<Vec<ManagementReport>, String> {
        let (sql, values) = report_rows_query(f, after, size, offset);
        let mut stmt = tx.prepare(&sql).map_err(err)?;
        let out = stmt
            .query_map(params_from_iter(values), |r| {
                Ok(ManagementReport {
                    shared_source_artifact: r.get(10)?,
                    id: r.get(0)?,
                    report_type: r.get(1)?,
                    start: r.get(2)?,
                    end: r.get(3)?,
                    source_name: r.get(4)?,
                    rows: r.get(5)?,
                    amount: r.get(6)?,
                    saved_amount: r.get(7)?,
                    warnings: r.get(8)?,
                    organizations: r.get(9)?,
                })
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(out)
    }
    pub fn management_period_page(
        &self,
        rev: i64,
        f: &ManagementReportFilter,
        after: Option<&str>,
        size: usize,
    ) -> Result<Vec<ManagementPeriod>, String> {
        batch(size)?;
        if f.report_type.is_none() {
            return Err("Period navigation requires one report type".into());
        }
        if after.is_some_and(|s| !valid_date(s)) {
            return Err("Invalid period cursor".into());
        }
        let mut c = self.management_read_connection()?;
        let tx = c.transaction().map_err(err)?;
        ready(&self.local_connections, &tx, rev, f)?;
        let (mut predicate, mut values) = report_filters(f);
        if let Some(after) = after {
            predicate.push_str(" AND r.period_start<?");
            values.push(after.to_owned().into());
        }
        values.push((size as i64).into());
        let sql = format!(
            "SELECT r.period_start,MAX(r.period_end),COUNT(*)
             FROM reports r WHERE {predicate} GROUP BY r.period_start
             ORDER BY r.period_start DESC LIMIT ?"
        );
        let mut stmt = tx.prepare(&sql).map_err(err)?;
        let out = stmt
            .query_map(params_from_iter(values), |r| {
                Ok(ManagementPeriod {
                    start: r.get(0)?,
                    end: r.get(1)?,
                    reports: r.get(2)?,
                })
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(out)
    }
    pub fn management_report_org_page(
        &self,
        rev: i64,
        id: &str,
        after: Option<i64>,
        size: usize,
    ) -> Result<Vec<(i64, String)>, String> {
        batch(size)?;
        label(id)?;
        let mut c = self.management_read_connection()?;
        let tx = c.transaction().map_err(err)?;
        check_revision(&tx, rev)?;
        Self::check_report_org_index(&tx, id)?;
        Self::report_org_rows(&tx, id, after, size, 0)
    }

    pub fn management_report_org_window(
        &self,
        rev: i64,
        id: &str,
        page_index: usize,
        size: usize,
    ) -> Result<SqlPage<(i64, String)>, String> {
        batch(size)?;
        label(id)?;
        let mut c = self.management_read_connection()?;
        let tx = c.transaction().map_err(err)?;
        check_revision(&tx, rev)?;
        Self::check_report_org_index(&tx, id)?;
        let total_rows = tx
            .query_row(
                "SELECT COUNT(*) FROM management_report_orgs WHERE report_id=?1",
                [id],
                |r| r.get(0),
            )
            .map_err(err)?;
        let offset = direct_page_offset(page_index, size, total_rows)?;
        let rows = Self::report_org_rows(&tx, id, None, size, offset)?;
        Ok(SqlPage { rows, total_rows })
    }

    pub fn management_report_rows_window(
        &self,
        rev: i64,
        id: &str,
        page_index: usize,
        size: usize,
    ) -> Result<SqlPage<crate::storage::IndexedRow>, String> {
        self.management_report_rows_window_with_cursor(rev, id, page_index, size, None)
    }

    /// Relative navigation receives the first or last row of the adjacent page
    /// in the same report and revision. Direct jumps still use an exact offset.
    pub fn management_report_rows_window_with_cursor(
        &self,
        rev: i64,
        id: &str,
        page_index: usize,
        size: usize,
        cursor: Option<ManagementReportRowsCursor>,
    ) -> Result<SqlPage<crate::storage::IndexedRow>, String> {
        self.report_rows_details(rev, id, page_index, size, cursor, false)
            .map(|details| details.page)
    }

    pub fn management_report_rows_details(
        &self,
        rev: i64,
        id: &str,
        page_index: usize,
        size: usize,
        cursor: Option<ManagementReportRowsCursor>,
    ) -> Result<ReportRowsDetails, String> {
        self.report_rows_details(rev, id, page_index, size, cursor, page_index == 0)
    }

    fn report_rows_details(
        &self,
        rev: i64,
        id: &str,
        page_index: usize,
        size: usize,
        cursor: Option<ManagementReportRowsCursor>,
        include_sources: bool,
    ) -> Result<ReportRowsDetails, String> {
        batch(size)?;
        label(id)?;
        let mut conn = self.management_read_connection()?;
        let tx = conn.transaction().map_err(err)?;
        check_revision(&tx, rev)?;
        let total_rows = tx
            .query_row(
                "SELECT row_count FROM report_row_index WHERE report_id=?1",
                [id],
                |row| row.get(0),
            )
            .map_err(err)?;
        let offset = direct_page_offset(page_index, size, total_rows)?;
        let (sql, position) = match cursor {
            Some(ManagementReportRowsCursor::After(row)) => (
                "SELECT row_index,organization,work,count,amount FROM report_rows
                 WHERE report_id=?1 AND row_index>?2 ORDER BY row_index LIMIT ?3",
                row,
            ),
            Some(ManagementReportRowsCursor::Before(row)) => (
                "SELECT row_index,organization,work,count,amount FROM report_rows
                 WHERE report_id=?1 AND row_index<?2 ORDER BY row_index DESC LIMIT ?3",
                row,
            ),
            None => (
                "SELECT row_index,organization,work,count,amount FROM report_rows
                 WHERE report_id=?1 ORDER BY row_index LIMIT ?3 OFFSET ?2",
                offset,
            ),
        };
        let mut stmt = tx.prepare(sql).map_err(err)?;
        let mut rows = stmt
            .query_map(params![id, position, size as i64], |row| {
                Ok(crate::storage::IndexedRow {
                    report_id: id.to_owned(),
                    row_index: row.get(0)?,
                    organization: row.get(1)?,
                    work: row.get(2)?,
                    count: row.get(3)?,
                    amount: row.get(4)?,
                })
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        if matches!(cursor, Some(ManagementReportRowsCursor::Before(_))) {
            rows.reverse();
        }
        let source_breakdown = if include_sources && self.parts_checkout {
            let mut summary = tx
                .prepare(
                    "SELECT s.id,s.name,p.day IS NOT NULL,
                    (SELECT count(*) FROM daily_report_part_organizations o
                     WHERE o.day=p.day AND o.source_id=p.source_id),
                    count(r.row_no),count(r.row_no)-count(r.amount),sum(r.amount)
                 FROM composed_report_days d CROSS JOIN report_data_sources s
                 LEFT JOIN daily_report_parts p ON p.day=d.day AND p.source_id=s.id
                 LEFT JOIN daily_report_part_rows r ON r.day=p.day AND r.source_id=p.source_id
                 WHERE d.report_id=?1
                 GROUP BY s.slot,s.id,s.name,p.day,p.source_id ORDER BY s.slot",
                )
                .map_err(err)?;
            let sources = summary
                .query_map([id], |row| {
                    Ok(ReportSourceBreakdown {
                        source_id: row.get(0)?,
                        name: row.get(1)?,
                        present: row.get(2)?,
                        organizations: row.get(3)?,
                        rows: row.get(4)?,
                        rows_without_amount: row.get(5)?,
                        known_amount: row.get(6)?,
                    })
                })
                .map_err(err)?;
            sources.collect::<Result<Vec<_>, _>>().map_err(err)?
        } else {
            Vec::new()
        };
        Ok(ReportRowsDetails {
            page: SqlPage { rows, total_rows },
            source_breakdown,
        })
    }

    fn check_report_org_index(tx: &Transaction<'_>, id: &str) -> Result<(), String> {
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM management_report_meta WHERE report_id=?1)",
                [id],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !exists {
            return Err("Report organization index absent".into());
        }
        Ok(())
    }

    fn report_org_rows(
        tx: &Transaction<'_>,
        id: &str,
        after: Option<i64>,
        size: usize,
        offset: i64,
    ) -> Result<Vec<(i64, String)>, String> {
        let mut stmt=tx.prepare("SELECT ordinal,org FROM management_report_orgs WHERE report_id=?1 AND (?2 IS NULL OR ordinal>?2) ORDER BY ordinal LIMIT ?3 OFFSET ?4").map_err(err)?;
        let out = stmt
            .query_map(params![id, after, size as i64, offset], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(out)
    }
}

#[cfg(test)]
mod query_plan_tests {
    use super::*;

    #[test]
    fn existing_reports_gain_an_ordered_list_index_without_changing_their_revision() {
        let dir = tempfile::tempdir().unwrap();
        let store = Storage::new(dir.path().into()).unwrap();
        let conn = store.management_connect().unwrap();
        conn.execute_batch(
            "DROP INDEX reports_by_list_date;
             PRAGMA user_version=3;
             INSERT INTO reports VALUES
               ('c', 'week', '2025-01-06', '2025-01-12', NULL, '{}'),
               ('b', 'day', '2025-01-06', '2025-01-06', NULL, '{}'),
               ('a', 'day', '2025-01-05', '2025-01-05', NULL, '{}');
             INSERT INTO management_report_meta SELECT id, 0, 0, 0, 0 FROM reports;
             INSERT INTO report_row_index SELECT id, 0 FROM reports;",
        )
        .unwrap();
        let revision: i64 = conn
            .query_row(
                "SELECT revision FROM storage_revision WHERE singleton=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        drop(conn);
        drop(store);

        let store = Storage::new(dir.path().into()).unwrap();
        assert_eq!(store.revision().unwrap(), revision);
        let filter = ManagementReportFilter::default();
        let first = store
            .management_report_window(revision, &filter, 0, 2)
            .unwrap();
        assert_eq!(first.total_rows, 3);
        assert_eq!(
            first
                .rows
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["b", "c"]
        );
        let last = store
            .management_report_window(revision, &filter, 1, 2)
            .unwrap();
        assert_eq!(last.rows[0].id, "a");

        let conn = store.management_connect().unwrap();
        let (sql, values) = report_rows_query(&filter, None, 2, 0);
        let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let plan = statement
            .query_map(params_from_iter(values), |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(
            plan.iter()
                .any(|step| step.contains("reports_by_list_date")),
            "{plan:?}"
        );
        assert!(
            !plan.iter().any(|step| step.contains("TEMP B-TREE")),
            "{plan:?}"
        );
        let integrity: String = conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(integrity, "ok");
    }

    #[test]
    fn filtered_report_windows_search_the_existing_period_index() {
        let dir = tempfile::tempdir().unwrap();
        let store = Storage::new(dir.path().into()).unwrap();
        let conn = store.management_connect().unwrap();
        conn.execute_batch(
            "WITH RECURSIVE days(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM days WHERE n<1999)
             INSERT INTO reports
             SELECT printf('report-%04d', n), 'day',
                    date('2020-01-01','+'||n||' days'), date('2020-01-01','+'||n||' days'),
                    NULL, '{}' FROM days;
             INSERT INTO management_report_meta SELECT id, 0, 0, 0, 0 FROM reports;
             INSERT INTO report_row_index SELECT id, 0 FROM reports;
             INSERT INTO management_report_orgs SELECT id, 0, 'A' FROM reports;",
        )
        .unwrap();
        let filter = ManagementReportFilter {
            report_type: Some("day".into()),
            organization: Some("A".into()),
            from: Some("2024-01-01".into()),
            to: Some("2024-01-15".into()),
        };
        let cursor = ManagementReportCursor {
            start: "2024-01-10".into(),
            id: "report-0000".into(),
        };
        for after in [None, Some(&cursor)] {
            let (sql, values) = report_rows_query(&filter, after, 5, 1);
            let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let plan = statement
                .query_map(params_from_iter(values), |row| row.get::<_, String>(3))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert!(
                plan.iter().any(|step| {
                    step.starts_with("SEARCH r USING INDEX reports_by_period")
                        && step.contains("report_type=?")
                        && step.contains("period_start>")
                        && step.contains("period_start<")
                }),
                "{plan:?}"
            );
        }
    }
}

#[cfg(test)]
#[path = "unified_startup_tests.rs"]
mod unified_startup_tests;

#[cfg(test)]
#[path = "startup_stream_tests.rs"]
mod startup_stream_tests;
