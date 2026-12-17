//! Additive, revision-checked SQLite read model. See storage-core/README.md.
use super::*;
use rusqlite::{types::Value as SqlValue, OptionalExtension};
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::borrow::Cow;
use std::io::{self, BufReader, Read};

pub const MAX_PAGE_ROWS: usize = 500;
const MAX_TOKEN_BYTES: usize = 64 * 1024;
const OVERSIZED_HEADER: &str =
    "Report metadata exceeds 64 KiB; selective reads require bounded headers.";

// NOT INDEXED forces a table-header scan rather than traversing an index with
// potentially huge keys. octet_length sets OP_Column's BYTELENARG flag, allowing
// SQLite to use record sizes without loading TEXT overflow payloads.
pub(super) const OVERSIZED_METADATA_SQL: &str =
    "SELECT EXISTS(SELECT 1 FROM reports NOT INDEXED WHERE
    octet_length(id)>65536 OR octet_length(report_type)>65536 OR
    octet_length(period_start)>65536 OR octet_length(period_end)>65536 OR
    octet_length(source_name)>65536)";

#[cfg(test)]
thread_local! {
    pub(super) static METADATA_SCANS: std::cell::Cell<usize> = std::cell::Cell::default();
}

fn metadata_is_oversized(conn: &Connection) -> Result<bool, String> {
    #[cfg(test)]
    METADATA_SCANS.with(|count| count.set(count.get() + 1));
    conn.query_row(OVERSIZED_METADATA_SQL, [], |r| r.get(0))
        .map_err(err)
}
pub(super) fn check_metadata_bounds(conn: &Connection) -> Result<(), String> {
    if metadata_is_oversized(conn)? {
        return Err(OVERSIZED_HEADER.into());
    }
    Ok(())
}

// Legacy metadata can prevent initialization from creating this optional index.
#[derive(Clone, Copy)]
pub(super) struct ReportPeriodIndex(bool);

impl ReportPeriodIndex {
    pub(super) fn detect(conn: &Connection) -> Result<Self, String> {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema
             WHERE type='index' AND name='reports_by_period' AND tbl_name='reports')
             AND NOT EXISTS(SELECT 1 FROM temp.sqlite_schema WHERE name='reports')",
            [],
            |row| row.get(0),
        )
        .map(Self)
        .map_err(err)
    }

    // Only trusted SQL constants use this hint. Preserve the indexed plan for
    // ordinary databases and keep the same predicates on legacy databases.
    pub(super) fn sql(self, indexed_sql: &str) -> Cow<'_, str> {
        if self.0 {
            Cow::Borrowed(indexed_sql)
        } else {
            // Source-scoped reports and organizations may both be TEMP views.
            Cow::Owned(
                indexed_sql
                    .replace(" INDEXED BY reports_by_period", "")
                    .replace(" INDEXED BY analysis_org_lookup", ""),
            )
        }
    }
}

pub(super) fn allow_missing_amount(conn: &Connection) -> Result<(), String> {
    rebuild_rows(conn, "REAL NOT NULL")
}

pub(super) fn allow_missing_quantity(conn: &Connection) -> Result<(), String> {
    rebuild_rows(conn, "REAL")?;
    initialize(conn)
}

fn rebuild_rows(conn: &Connection, quantity_type: &str) -> Result<(), String> {
    conn.execute_batch(&format!("
        DROP TRIGGER read_model_report_insert;
        DROP TRIGGER read_model_report_update;
        DROP TRIGGER read_model_report_delete;
        CREATE TABLE report_rows_v2 (
          report_id TEXT NOT NULL, row_index INTEGER NOT NULL,
          organization TEXT NOT NULL, work TEXT NOT NULL,
          count {quantity_type}, amount REAL,
          PRIMARY KEY(report_id,row_index)) WITHOUT ROWID;
        INSERT INTO report_rows_v2 SELECT report_id,row_index,organization,work,count,amount FROM report_rows;
        DROP TABLE report_rows;
        ALTER TABLE report_rows_v2 RENAME TO report_rows;
    ")).map_err(err)
}

pub(super) fn initialize(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS storage_revision (
          singleton INTEGER PRIMARY KEY CHECK(singleton=1),
          revision INTEGER NOT NULL CHECK(typeof(revision)='integer' AND revision>=0));
        INSERT OR IGNORE INTO storage_revision VALUES(1,0);
        CREATE TABLE IF NOT EXISTS report_row_index (
          report_id TEXT PRIMARY KEY, row_count INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS report_rows (
          report_id TEXT NOT NULL, row_index INTEGER NOT NULL,
          organization TEXT NOT NULL, work TEXT NOT NULL,
          count REAL NOT NULL, amount REAL,
          PRIMARY KEY(report_id,row_index)) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS report_rows_by_work ON report_rows(work,organization,report_id);
        CREATE TRIGGER IF NOT EXISTS read_model_report_insert AFTER INSERT ON reports BEGIN
          UPDATE storage_revision SET revision=revision+1 WHERE singleton=1;
          DELETE FROM report_row_index WHERE report_id=NEW.id;
          DELETE FROM report_rows WHERE report_id=NEW.id;
        END;
        CREATE TRIGGER IF NOT EXISTS read_model_report_update AFTER UPDATE ON reports BEGIN
          UPDATE storage_revision SET revision=revision+1 WHERE singleton=1;
          DELETE FROM report_row_index WHERE report_id IN (OLD.id,NEW.id);
          DELETE FROM report_rows WHERE report_id IN (OLD.id,NEW.id);
        END;
        CREATE TRIGGER IF NOT EXISTS read_model_report_delete AFTER DELETE ON reports BEGIN
          UPDATE storage_revision SET revision=revision+1 WHERE singleton=1;
          DELETE FROM report_row_index WHERE report_id=OLD.id;
          DELETE FROM report_rows WHERE report_id=OLD.id;
        END;
        CREATE TRIGGER IF NOT EXISTS read_model_kv_insert AFTER INSERT ON kv BEGIN
          UPDATE storage_revision SET revision=revision+1 WHERE singleton=1;
        END;
        CREATE TRIGGER IF NOT EXISTS read_model_kv_update AFTER UPDATE ON kv BEGIN
          UPDATE storage_revision SET revision=revision+1 WHERE singleton=1;
        END;
        CREATE TRIGGER IF NOT EXISTS read_model_kv_delete AFTER DELETE ON kv BEGIN
          UPDATE storage_revision SET revision=revision+1 WHERE singleton=1;
        END;",
    )
    .map_err(err)?;
    // These lookup indexes are optional for correctness. Never build a
    // missing index over oversized legacy keys during a supposedly bounded read.
    // Keep existing indexes and original definitions unchanged, and avoid adding
    // newer SQL functions to persisted schema needed by older external writers.
    // The caller holds the schema initialization writer transaction, keeping
    // the size check and optional index build in the same protected snapshot.
    if !metadata_is_oversized(conn)? {
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS reports_by_period ON reports(report_type, period_start);
            CREATE INDEX IF NOT EXISTS reports_by_source ON reports(source_name);
            CREATE INDEX IF NOT EXISTS reports_by_list_date ON reports(period_start DESC, id);",
        )
        .map_err(err)?;
    }
    Ok(())
}

/// All types/dates/organizations/works by default. Dates require full period containment.
/// Organization/work lists are exact, case-sensitive OR matches; both lists combine with AND.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReadFilter {
    pub report_type: Option<String>,
    pub start: Option<String>,
    pub end: Option<String>,
    #[serde(default)]
    pub organizations: Vec<String>,
    #[serde(default)]
    pub works: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct ReportHeader {
    pub id: String,
    pub report_type: String,
    pub period_start: String,
    pub period_end: String,
    pub source_name: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct IndexedRow {
    pub report_id: String,
    pub row_index: i64,
    pub organization: String,
    pub work: String,
    pub count: Option<f64>,
    pub amount: Option<f64>,
}
#[derive(Debug, Serialize)]
pub struct Aggregate {
    pub rows: i64,
    pub count: Option<f64>,
    pub amount: Option<f64>,
    /// SUM(amount) / SUM(count) when both columns are known and count is nonzero.
    pub weighted_average: Option<f64>,
}

fn read_revision(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT revision FROM storage_revision WHERE singleton=1",
        [],
        |row| row.get(0),
    )
}

pub(super) fn revision(conn: &Connection) -> Result<i64, String> {
    read_revision(conn).map_err(err)
}

pub(super) fn check_analysis_revision(
    conn: &Connection,
    expected: i64,
) -> Result<(), AnalysisReadError> {
    if read_revision(conn)? != expected {
        return Err(AnalysisReadError::StaleRevision);
    }
    Ok(())
}

pub(super) fn check_revision(conn: &Connection, expected: i64) -> Result<(), String> {
    check_analysis_revision(conn, expected).map_err(Into::into)
}
fn limit(limit: usize) -> Result<i64, String> {
    if !(1..=MAX_PAGE_ROWS).contains(&limit) {
        return Err("Page limit must be 1..=500.".into());
    }
    Ok(limit as i64)
}
fn filters(filter: &ReadFilter) -> Result<(String, Vec<SqlValue>), String> {
    if filter
        .report_type
        .as_deref()
        .is_some_and(|t| !REPORT_TYPES.contains(&t))
        || filter.start.as_deref().is_some_and(|d| !valid_date(d))
        || filter.end.as_deref().is_some_and(|d| !valid_date(d))
        || matches!((&filter.start,&filter.end),(Some(a),Some(b)) if a>b)
        || filter.organizations.len() > 100
        || filter.works.len() > 100
    {
        return Err("Invalid read filter (maximum 100 organizations/works).".into());
    }
    let mut clauses = vec!["1=1".to_string()];
    let mut values = Vec::new();
    for (column, value, operator) in [
        ("r.report_type", &filter.report_type, "="),
        ("r.period_start", &filter.start, ">="),
        ("r.period_end", &filter.end, "<="),
    ] {
        if let Some(value) = value {
            clauses.push(format!("{column}{operator}?"));
            values.push(value.clone().into());
        }
    }
    for (column, items) in [
        ("organization", &filter.organizations),
        ("work", &filter.works),
    ] {
        if !items.is_empty() {
            if items.iter().any(|v| v.len() > MAX_TOKEN_BYTES) {
                return Err("Filter string exceeds 64 KiB.".into());
            }
            clauses.push(format!(
                "x.{column} IN ({})",
                vec!["?"; items.len()].join(",")
            ));
            values.extend(items.iter().cloned().map(SqlValue::from));
        }
    }
    Ok((clauses.join(" AND "), values))
}
// Check validity for every selected report, including empty reports and reports with
// no matching organization/work. An absent manifest must never silently mean zero.
fn check_index(conn: &Connection, filter: &ReadFilter) -> Result<(), String> {
    let metadata = ReadFilter {
        organizations: vec![],
        works: vec![],
        ..filter.clone()
    };
    let (predicate, values) = filters(&metadata)?;
    let missing: bool = conn.query_row(&format!("SELECT EXISTS(SELECT 1 FROM reports r
        LEFT JOIN report_row_index i ON i.report_id=r.id WHERE {predicate} AND i.report_id IS NULL)"),
        rusqlite::params_from_iter(values), |r| r.get(0)).map_err(err)?;
    if missing {
        return Err("Selection contains unindexed reports; backfill before querying rows.".into());
    }
    Ok(())
}

#[derive(Deserialize)]
struct IndexInputRow {
    organization: String,
    work: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    count: Option<f64>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    amount: Option<f64>,
}
impl IndexInputRow {
    fn validate(&self) -> Result<(), String> {
        if self.organization.len() > MAX_TOKEN_BYTES
            || self.work.len() > MAX_TOKEN_BYTES
            || self.count.is_some_and(|n| !n.is_finite())
            || (self.count.is_none() && self.amount.is_none())
            || self.amount.is_some_and(|n| !n.is_finite())
        {
            return Err("Invalid index row: finite numbers and <=64 KiB labels required.".into());
        }
        Ok(())
    }
}
// Limits raw JSON tokens before serde_json can grow its scratch buffer. This also
// protects IgnoredAny metadata (including huge unknown strings/numeric literals).
pub(super) struct TokenBounded<R> {
    inner: R,
    string: bool,
    escape: bool,
    token: usize,
    depth: Option<usize>,
}
impl<R> TokenBounded<R> {
    pub(super) fn new(inner: R) -> Self {
        Self {
            inner,
            string: false,
            escape: false,
            token: 0,
            depth: None,
        }
    }
    pub(super) fn limit_depth(mut self) -> Self {
        self.depth = Some(0);
        self
    }
}
impl<R: Read> Read for TokenBounded<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        for &b in &buf[..n] {
            if self.string {
                self.token += 1;
                if self.escape {
                    self.escape = false;
                } else if b == b'\\' {
                    self.escape = true;
                } else if b == b'"' {
                    self.string = false;
                    self.token = 0;
                }
            } else if b == b'"' {
                self.string = true;
                self.token = 0;
            } else if matches!(
                b,
                b' ' | b'\n' | b'\r' | b'\t' | b',' | b':' | b'[' | b']' | b'{' | b'}'
            ) {
                self.token = 0;
            } else {
                self.token += 1;
            }
            if !self.string {
                if let Some(depth) = &mut self.depth {
                    match b {
                        b'[' | b'{' => *depth += 1,
                        b']' | b'}' => *depth = depth.saturating_sub(1),
                        _ => {}
                    }
                    if *depth > 128 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "JSON nesting exceeds 128 levels",
                        ));
                    }
                }
            }
            if self.token > MAX_TOKEN_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "JSON token exceeds 64 KiB",
                ));
            }
        }
        Ok(n)
    }
}
struct ReportSeed<'a> {
    conn: &'a Connection,
    metadata: [&'a str; 4],
}
struct RowsSeed<'a> {
    conn: &'a Connection,
}
impl<'de> DeserializeSeed<'de> for RowsSeed<'_> {
    type Value = i64;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<i64, D::Error> {
        struct RowsVisitor<'a>(&'a Connection);
        impl<'de> Visitor<'de> for RowsVisitor<'_> {
            type Value = i64;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a report row array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<i64, A::Error> {
                use serde::de::Error;
                let mut stmt = self
                    .0
                    .prepare("INSERT INTO temp.row_stage VALUES(?1,?2,?3,?4,?5)")
                    .map_err(A::Error::custom)?;
                let mut count: i64 = 0;
                while let Some(row) = seq.next_element::<IndexInputRow>()? {
                    row.validate().map_err(A::Error::custom)?;
                    stmt.execute(params![
                        count,
                        row.organization,
                        row.work,
                        row.count,
                        row.amount
                    ])
                    .map_err(A::Error::custom)?;
                    count = count
                        .checked_add(1)
                        .ok_or_else(|| A::Error::custom("Too many rows"))?;
                }
                Ok(count)
            }
        }
        d.deserialize_seq(RowsVisitor(self.conn))
    }
}
impl<'de> DeserializeSeed<'de> for ReportSeed<'_> {
    type Value = i64;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<i64, D::Error> {
        struct ReportVisitor<'a> {
            conn: &'a Connection,
            metadata: [&'a str; 4],
        }
        impl<'de> Visitor<'de> for ReportVisitor<'_> {
            type Value = i64;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a report object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<i64, A::Error> {
                use serde::de::Error;
                let mut rows = None;
                let mut seen = [false; 4];
                while let Some(key) = map.next_key::<String>()? {
                    if key == "rows" {
                        if rows.is_some() {
                            return Err(A::Error::custom("Duplicate rows field"));
                        }
                        rows = Some(map.next_value_seed(RowsSeed { conn: self.conn })?);
                    } else if let Some(n) = ["id", "type", "start", "end"]
                        .iter()
                        .position(|k| *k == key)
                    {
                        if seen[n] {
                            return Err(A::Error::custom("Duplicate report metadata"));
                        }
                        seen[n] = true;
                        let value = map.next_value::<String>()?;
                        if value != self.metadata[n] {
                            return Err(A::Error::custom(
                                "JSON metadata differs from report columns",
                            ));
                        }
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                if seen.iter().any(|v| !v) {
                    return Err(A::Error::custom("Missing report metadata"));
                }
                rows.ok_or_else(|| A::Error::custom("Missing rows field"))
            }
        }
        d.deserialize_map(ReportVisitor {
            conn: self.conn,
            metadata: self.metadata,
        })
    }
}

pub(super) fn index_value(tx: &Transaction<'_>, id: &str, report: &Value) -> Result<(), String> {
    let rows = report["rows"].as_array().ok_or("Missing rows")?;
    // Original saves permit arbitrarily long labels within the existing payload
    // budget. Preserve that compatibility: keep their JSON and omit the manifest,
    // so bounded queries fail explicitly rather than reject or truncate the save.
    if id.len() > MAX_TOKEN_BYTES
        || rows.iter().any(|row| {
            row["organization"]
                .as_str()
                .is_some_and(|v| v.len() > MAX_TOKEN_BYTES)
                || row["work"]
                    .as_str()
                    .is_some_and(|v| v.len() > MAX_TOKEN_BYTES)
        })
    {
        return Ok(());
    }
    let mut stmt = tx
        .prepare("INSERT INTO report_rows VALUES(?1,?2,?3,?4,?5,?6)")
        .map_err(err)?;
    for (n, value) in rows.iter().enumerate() {
        let row = IndexInputRow {
            organization: value["organization"]
                .as_str()
                .ok_or("Missing organization")?
                .into(),
            work: value["work"].as_str().ok_or("Missing work")?.into(),
            count: match value.get("count") {
                Some(Value::Null) => None,
                Some(count) => Some(count.as_f64().ok_or("Invalid count")?),
                None => return Err("Missing count".into()),
            },
            amount: match value.get("amount") {
                Some(Value::Null) => None,
                Some(amount) => Some(amount.as_f64().ok_or("Invalid amount")?),
                None => return Err("Missing amount".into()),
            },
        };
        row.validate()?;
        stmt.execute(params![
            id,
            n as i64,
            row.organization,
            row.work,
            row.count,
            row.amount
        ])
        .map_err(err)?;
    }
    tx.execute(
        "INSERT INTO report_row_index VALUES(?1,?2)",
        params![id, rows.len() as i64],
    )
    .map_err(err)?;
    Ok(())
}

pub(super) fn index_raw_report_in(
    tx: &Connection,
    id: &str,
    before_publish: impl FnOnce(),
) -> Result<i64, String> {
    if id.len() > MAX_TOKEN_BYTES {
        return Err("Report id exceeds 64 KiB".into());
    }
    tx.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS row_stage(
            row_index INTEGER PRIMARY KEY, organization TEXT NOT NULL, work TEXT NOT NULL,
            count REAL, amount REAL
         ); DELETE FROM temp.row_stage;",
    )
    .map_err(err)?;
    let (rowid, kind, start, end): (i64, String, String, String) = tx
        .query_row(
            "SELECT rowid,report_type,period_start,period_end FROM reports WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(err)?
        .ok_or("Report not found")?;
    if !REPORT_TYPES.contains(&kind.as_str()) || !valid_date(&start) || !valid_date(&end) {
        return Err("Invalid report metadata".into());
    }
    let count = {
        let blob = tx
            .blob_open("main", "reports", "json", rowid, true)
            .map_err(err)?;
        let bounded = TokenBounded::new(blob);
        let mut de = serde_json::Deserializer::from_reader(BufReader::with_capacity(8192, bounded));
        let count = ReportSeed {
            conn: tx,
            metadata: [id, &kind, &start, &end],
        }
        .deserialize(&mut de)
        .map_err(err)?;
        de.end().map_err(err)?;
        count
    };
    before_publish();
    // Upgrading a WAL snapshot after an external write fails SQLITE_BUSY_SNAPSHOT;
    // the transaction rolls back rather than publishing rows for old JSON.
    tx.execute("DELETE FROM report_rows WHERE report_id=?1", [id])
        .map_err(err)?;
    tx.execute("INSERT INTO report_rows SELECT ?1,row_index,organization,work,count,amount FROM temp.row_stage",[id]).map_err(err)?;
    tx.execute("INSERT INTO report_row_index VALUES(?1,?2) ON CONFLICT(report_id) DO UPDATE SET row_count=excluded.row_count",params![id,count]).map_err(err)?;
    Ok(count)
}

pub(super) fn read_report_page_in(
    tx: &Connection,
    filter: &ReadFilter,
    after: Option<(&str, &str)>,
    page_size: usize,
    missing_projections_only: bool,
) -> Result<Vec<ReportHeader>, String> {
    let cap = limit(page_size)?;
    let (predicate, mut values) = filters(filter)?;
    let mut predicate =
        format!("EXISTS(SELECT 1 FROM report_rows x WHERE x.report_id=r.id AND {predicate})");
    // Include valid empty reports when no row predicates were requested.
    if filter.organizations.is_empty() && filter.works.is_empty() {
        let f = filters(filter)?;
        predicate = f.0;
        values = f.1;
    }
    if missing_projections_only {
        predicate.push_str(
            " AND (
            NOT EXISTS(SELECT 1 FROM analysis_reports WHERE report_id=r.id)
            OR NOT EXISTS(SELECT 1 FROM report_row_index WHERE report_id=r.id)
            OR NOT EXISTS(SELECT 1 FROM management_report_meta WHERE report_id=r.id)
        )",
        );
    }
    if let Some((date, id)) = after {
        if date.len() > MAX_TOKEN_BYTES || id.len() > MAX_TOKEN_BYTES {
            return Err("Cursor exceeds 64 KiB".into());
        }
        predicate.push_str(" AND (r.period_start,r.id)>(?,?)");
        values.extend([date.to_string().into(), id.to_string().into()]);
    }
    values.push(cap.into());
    // Headers without row predicates are available before backfilling.
    if !filter.organizations.is_empty() || !filter.works.is_empty() {
        check_index(tx, filter)?;
    }
    let mut stmt = tx
        .prepare(&format!(
            "SELECT r.id,r.report_type,r.period_start,r.period_end,r.source_name
      FROM reports r WHERE {predicate} ORDER BY r.period_start,r.id LIMIT ?"
        ))
        .map_err(err)?;
    let result = stmt
        .query_map(rusqlite::params_from_iter(values), |r| {
            // A page cursor can outlive an external write that restored the
            // revision. Check borrowed fields before copying them into Rust.
            if missing_projections_only {
                use rusqlite::types::ValueRef;
                for index in 0..5 {
                    let field = r.get_ref(index)?;
                    if matches!(
                        field,
                        ValueRef::Text(v) | ValueRef::Blob(v) if v.len() > MAX_TOKEN_BYTES
                    ) {
                        return Ok(None);
                    }
                }
            }
            Ok(Some(ReportHeader {
                id: r.get(0)?,
                report_type: r.get(1)?,
                period_start: r.get(2)?,
                period_end: r.get(3)?,
                source_name: r.get(4)?,
            }))
        })
        .map_err(err)?
        .collect::<Result<Option<Vec<_>>, _>>()
        .map_err(err)?;
    result.ok_or_else(|| OVERSIZED_HEADER.into())
}

impl Storage {
    pub fn supports_nullable_daily_quantity(&self) -> Result<bool, String> {
        let conn = self.connect()?;
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('report_rows') WHERE name='count' AND [notnull]=0)",
            [], |row| row.get(0),
        ).map_err(err)
    }

    pub fn revision(&self) -> Result<i64, String> {
        let _guard = self.gate.lock().map_err(err)?;
        let connection = self.connect_analysis()?;
        revision(&connection)
    }
    /// Backfill ONE report, with an 8 KiB reader, <=64 KiB tokens, one row at a
    /// time, and a FILE temp table. No main-table writes occur before validation.
    pub fn index_report(&self, id: &str, expected_revision: i64) -> Result<i64, String> {
        self.index_report_before_publish(id, expected_revision, || {})
    }
    pub(super) fn index_report_before_publish(
        &self,
        id: &str,
        expected_revision: i64,
        before_publish: impl FnOnce(),
    ) -> Result<i64, String> {
        let _guard = self.gate.lock().map_err(err)?;
        let mut conn = self.connect()?;
        let tx = conn.transaction().map_err(err)?;
        check_revision(&tx, expected_revision)?;
        check_metadata_bounds(&tx)?;
        let count = index_raw_report_in(&tx, id, before_publish)?;
        tx.commit().map_err(err)?;
        Ok(count)
    }
    /// Keyset order: (report_id BINARY,row_index). Caller carries the revision.
    pub fn row_page(
        &self,
        expected_revision: i64,
        filter: &ReadFilter,
        after: Option<(&str, i64)>,
        page_size: usize,
    ) -> Result<Vec<IndexedRow>, String> {
        let cap = limit(page_size)?;
        let (mut predicate, mut values) = filters(filter)?;
        if let Some((id, n)) = after {
            if id.len() > MAX_TOKEN_BYTES {
                return Err("Cursor exceeds 64 KiB".into());
            }
            predicate.push_str(" AND (x.report_id,x.row_index)>(?,?)");
            values.extend([SqlValue::from(id.to_string()), n.into()]);
        }
        values.push(cap.into());
        let _guard = self.gate.lock().map_err(err)?;
        let mut conn = self.connect_analysis()?;
        let tx = conn.transaction().map_err(err)?;
        check_revision(&tx, expected_revision)?;
        check_metadata_bounds(&tx)?;
        check_index(&tx, filter)?;
        let mut stmt=tx.prepare(&format!("SELECT x.report_id,x.row_index,x.organization,x.work,x.count,x.amount FROM report_rows x JOIN reports r ON r.id=x.report_id WHERE {predicate} ORDER BY x.report_id,x.row_index LIMIT ?")).map_err(err)?;
        let result = stmt
            .query_map(rusqlite::params_from_iter(values), |r| {
                Ok(IndexedRow {
                    report_id: r.get(0)?,
                    row_index: r.get(1)?,
                    organization: r.get(2)?,
                    work: r.get(3)?,
                    count: r.get(4)?,
                    amount: r.get(5)?,
                })
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(result)
    }
    /// Report metadata only. Organization/work filters select reports having a matching row.
    pub fn report_page(
        &self,
        expected_revision: i64,
        filter: &ReadFilter,
        after: Option<(&str, &str)>,
        page_size: usize,
    ) -> Result<Vec<ReportHeader>, String> {
        self.read_report_page(expected_revision, filter, after, page_size, false)
    }

    /// Report changes invalidate these projections in the same transaction.
    pub fn startup_report_page(
        &self,
        expected_revision: i64,
        report_type: String,
        after: Option<(&str, &str)>,
        page_size: usize,
    ) -> Result<Vec<ReportHeader>, String> {
        let filter = ReadFilter {
            report_type: Some(report_type),
            ..Default::default()
        };
        self.read_report_page(expected_revision, &filter, after, page_size, true)
    }

    fn read_report_page(
        &self,
        expected_revision: i64,
        filter: &ReadFilter,
        after: Option<(&str, &str)>,
        page_size: usize,
        missing_projections_only: bool,
    ) -> Result<Vec<ReportHeader>, String> {
        let _guard = self.gate.lock().map_err(err)?;
        let mut conn = self.connect_analysis()?;
        let tx = conn.transaction().map_err(err)?;
        check_revision(&tx, expected_revision)?;
        check_metadata_bounds(&tx)?;
        read_report_page_in(&tx, filter, after, page_size, missing_projections_only)
    }
    pub fn aggregate(
        &self,
        expected_revision: i64,
        filter: &ReadFilter,
    ) -> Result<Aggregate, String> {
        let (predicate, values) = filters(filter)?;
        let _guard = self.gate.lock().map_err(err)?;
        let mut conn = self.connect_analysis()?;
        let tx = conn.transaction().map_err(err)?;
        check_revision(&tx, expected_revision)?;
        check_metadata_bounds(&tx)?;
        check_index(&tx, filter)?;
        let (rows,count,amount,quantified):(i64,Option<f64>,Option<f64>,i64)=tx.query_row(&format!("SELECT COUNT(*),CASE WHEN COUNT(*)=0 THEN 0.0 ELSE SUM(x.count) END,CASE WHEN COUNT(*)=0 THEN 0 WHEN COUNT(x.amount)=COUNT(*) THEN SUM(x.amount) END,COUNT(x.count) FROM report_rows x JOIN reports r ON r.id=x.report_id WHERE {predicate}"),rusqlite::params_from_iter(values),|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(err)?;
        let average = count
            .filter(|count| rows == quantified && *count != 0.0)
            .zip(amount)
            .map(|(count, amount)| amount / count);
        if (quantified > 0 && count.is_none_or(|n| !n.is_finite()))
            || amount.is_some_and(|n| !n.is_finite())
            || average.is_some_and(|n| !n.is_finite())
        {
            return Err("Aggregate numeric overflow".into());
        }
        Ok(Aggregate {
            rows,
            count,
            amount,
            weighted_average: average,
        })
    }
    /// Complete, consistent SQLite backup, including unindexed reports and all kv.
    /// Destination must not exist. Backs up 64 pages per step; no whole-history Values.
    pub fn backup_sqlite(&self, destination: &Path) -> Result<(), String> {
        let _guard = self.gate.lock().map_err(err)?;
        let source = self.connect()?;
        if fs::symlink_metadata(destination).is_ok() {
            return Err("Backup destination already exists".into());
        }
        let parent = destination
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let stamp = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(err)?
            .as_nanos();
        let mut temporary = None;
        for attempt in 0..100 {
            let path = parent.join(format!(
                ".analiz-backup-{}-{stamp}-{attempt}.sqlite3",
                std::process::id()
            ));
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => {
                    drop(file);
                    temporary = Some(path);
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(err(e)),
            }
        }
        let temporary = temporary.ok_or("Unable to reserve a backup staging file")?;
        let result = (|| {
            {
                let mut target = Connection::open(&temporary).map_err(err)?;
                let backup = rusqlite::backup::Backup::new(&source, &mut target).map_err(err)?;
                backup
                    .run_to_completion(64, std::time::Duration::from_millis(10), None)
                    .map_err(err)?;
                drop(backup);
                // Online Backup can copy the WAL header. Seal only the private
                // destination so read-only verification creates no sidecars.
                let mode: String = target
                    .query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))
                    .map_err(err)?;
                if !mode.eq_ignore_ascii_case("delete") {
                    return Err("Не удалось завершить автономную копию SQLite.".into());
                }
                target.close().map_err(|(_, error)| err(error))?;
            }
            // Atomic no-clobber publication also protects a destination created
            // by another process while the backup was running.
            fs::hard_link(&temporary, destination).map_err(err)
        })();
        let _ = fs::remove_file(&temporary);
        result
    }
}
