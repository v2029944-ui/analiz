//! F-32 schema and projection for verified private checkouts.
//! Shared updates enter through the dedicated runtime command.
use super::{default_settings, err, labels, read_model, valid_date, Storage};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub(super) const PARTS_SCHEMA_VERSION: i64 = 6;
pub(super) const MAX_PART_QUALITY_BYTES: usize = 16 * 1024 * 1024;

const PART_ROWS_SCHEMA: &str = "CREATE TABLE daily_report_part_rows (
            day TEXT NOT NULL,
            source_id TEXT NOT NULL,
            row_no INTEGER NOT NULL CHECK(row_no>=0),
            organization TEXT NOT NULL,
            work TEXT NOT NULL,
            count REAL,
            amount REAL,
            PRIMARY KEY(day,source_id,row_no),
            FOREIGN KEY(day,source_id,organization)
                REFERENCES daily_report_part_organizations(day,source_id,organization) ON DELETE CASCADE
        ) WITHOUT ROWID;";

pub(super) fn check_personal_excel_schema(conn: &Connection) -> Result<(), String> {
    // The transition already verifies data and recomposes its copy. Check the
    // live contract here without walking the reports or rebuilding projections.
    let table_count: i64 = conn
        .query_row(
            "SELECT count(*) FROM main.sqlite_schema WHERE type='table' AND name IN
         ('reports','kv','storage_revision','report_data_sources','composed_report_days',
          'daily_report_parts','daily_report_part_organizations','daily_report_part_rows',
          'daily_report_part_quality','import_receipts','import_generation',
          'report_source_ownership','report_source_diagnostic_links')",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    if table_count != 13 {
        return Err("Схема личной базы F-32 неполна.".into());
    }
    for sql in [
        "SELECT day,report_id FROM main.composed_report_days LIMIT 0",
        "SELECT day,source_id,file_sha256,content_sha256 FROM main.daily_report_parts LIMIT 0",
        "SELECT day,source_id,organization FROM main.daily_report_part_organizations LIMIT 0",
        "SELECT day,source_id,row_no,organization,work,count,amount FROM main.daily_report_part_rows LIMIT 0",
        "SELECT day,source_id,issues FROM main.daily_report_part_quality LIMIT 0",
    ] {
        conn.prepare(sql).map_err(err)?;
    }
    let mut query = conn
        .prepare("SELECT slot,id,name,name_key FROM main.report_data_sources ORDER BY slot LIMIT 3")
        .map_err(err)?;
    let mut rows = query.query([]).map_err(err)?;
    let mut ids = std::collections::HashSet::new();
    let mut keys = std::collections::HashSet::new();
    for slot in 1..=2 {
        let row = rows
            .next()
            .map_err(err)?
            .ok_or("В личной v6 отсутствует источник отчётов.")?;
        let id: String = row.get(1).map_err(err)?;
        let name: String = row.get(2).map_err(err)?;
        let key: String = row.get(3).map_err(err)?;
        let (display, expected_key) = source_name(&name)?;
        if row.get::<_, i64>(0).map_err(err)? != slot
            || id.len() != 32
            || !id.bytes().all(|c| c.is_ascii_hexdigit())
            || !ids.insert(id)
            || display != name
            || expected_key != key
            || !keys.insert(key)
        {
            return Err("Некорректный источник отчётов в личной v6.".into());
        }
    }
    if rows.next().map_err(err)?.is_some() {
        return Err("В личной v6 ожидаются два источника отчётов.".into());
    }
    read_model::revision(conn)?;
    Ok(())
}

pub(super) fn migrate_v4(conn: &mut Connection) -> Result<(), String> {
    conn.pragma_update(None, "foreign_keys", true)
        .map_err(err)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    if tx
        .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
        .map_err(err)?
        != 4
    {
        return Err("Expected the v4 database for the report-parts migration".into());
    }
    read_model::revision(&tx)?;
    tx.execute_batch(
        "CREATE TABLE report_data_sources (
            id TEXT PRIMARY KEY NOT NULL,
            slot INTEGER NOT NULL UNIQUE CHECK(slot IN (1,2)),
            name TEXT NOT NULL,
            name_key TEXT NOT NULL UNIQUE
        ) WITHOUT ROWID;
        CREATE TABLE composed_report_days (
            day TEXT PRIMARY KEY NOT NULL,
            report_id TEXT NOT NULL UNIQUE REFERENCES reports(id) DEFERRABLE INITIALLY DEFERRED
        ) WITHOUT ROWID;
        CREATE TABLE daily_report_parts (
            day TEXT NOT NULL REFERENCES composed_report_days(day),
            source_id TEXT NOT NULL REFERENCES report_data_sources(id),
            file_sha256 BLOB NOT NULL CHECK(length(file_sha256)=32),
            content_sha256 BLOB NOT NULL CHECK(length(content_sha256)=32),
            PRIMARY KEY(day,source_id)
        ) WITHOUT ROWID;
        CREATE TABLE daily_report_part_organizations (
            day TEXT NOT NULL,
            source_id TEXT NOT NULL,
            organization TEXT NOT NULL,
            PRIMARY KEY(day,source_id,organization),
            FOREIGN KEY(day,source_id) REFERENCES daily_report_parts(day,source_id) ON DELETE CASCADE
        ) WITHOUT ROWID;",
    ).map_err(err)?;
    tx.execute_batch(PART_ROWS_SCHEMA).map_err(err)?;
    read_model::allow_missing_quantity(&tx)?;
    for (slot, name) in [(1, "Источник А"), (2, "Источник Б")] {
        tx.execute(
            "INSERT INTO report_data_sources VALUES(lower(hex(randomblob(16))),?1,?2,?3)",
            params![slot, name, labels::unified_normalized(name)],
        )
        .map_err(err)?;
    }
    create_quality_table(&tx)?;
    tx.commit().map_err(err)
}

pub(super) fn migrate_v5_copy(tx: &Transaction<'_>) -> Result<(), String> {
    tx.execute_batch("ALTER TABLE daily_report_part_rows RENAME TO daily_report_part_rows_v5;")
        .map_err(err)?;
    tx.execute_batch(PART_ROWS_SCHEMA).map_err(err)?;
    tx.execute_batch(
        "INSERT INTO daily_report_part_rows SELECT * FROM daily_report_part_rows_v5;
        DROP TABLE daily_report_part_rows_v5;",
    )
    .map_err(err)?;
    read_model::allow_missing_quantity(tx)?;
    create_quality_table(tx)
}

fn create_quality_table(tx: &Transaction<'_>) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE daily_report_part_quality (
            day TEXT NOT NULL,
            source_id TEXT NOT NULL,
            issues TEXT NOT NULL CHECK(json_valid(issues) AND json_type(issues)='array'),
            PRIMARY KEY(day,source_id),
            FOREIGN KEY(day,source_id) REFERENCES daily_report_parts(day,source_id) ON DELETE CASCADE
        ) WITHOUT ROWID;",
    ).map_err(err)?;
    tx.pragma_update(None, "user_version", PARTS_SCHEMA_VERSION)
        .map_err(err)
}

pub(super) fn begin_write(conn: &mut Connection, revision: i64) -> Result<Transaction<'_>, String> {
    // Foreign-key enforcement is connection-local, including after restart.
    conn.pragma_update(None, "foreign_keys", true)
        .map_err(err)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    if tx
        .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
        .map_err(err)?
        != PARTS_SCHEMA_VERSION
    {
        return Err("Report parts require the migrated database".into());
    }
    read_model::check_revision(&tx, revision)?;
    Ok(tx)
}

pub(super) fn rename_source(
    conn: &mut Connection,
    revision: i64,
    source_id: &str,
    name: &str,
) -> Result<(), String> {
    let (name, key) = source_name(name)?;
    let tx = begin_write(conn, revision)?;
    update_source_name(&tx, source_id, name, &key)?;
    tx.commit().map_err(err)
}

pub(super) fn rename_source_in(
    tx: &Transaction<'_>,
    revision: i64,
    source_id: &str,
    name: &str,
) -> Result<(), String> {
    read_model::check_revision(tx, revision)?;
    let (name, key) = source_name(name)?;
    update_source_name(tx, source_id, name, &key)
}

fn source_name(name: &str) -> Result<(&str, String), String> {
    let name = name.trim();
    let key = labels::unified_normalized(name);
    if key.is_empty() || name.chars().any(char::is_control) {
        return Err("Введите непустое название источника отчётов.".into());
    }
    labels::label(name)?;
    Ok((name, key))
}

fn update_source_name(
    tx: &Transaction<'_>,
    source_id: &str,
    name: &str,
    key: &str,
) -> Result<(), String> {
    let current: String = tx
        .query_row(
            "SELECT name FROM report_data_sources WHERE id=?1",
            [source_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(err)?
        .ok_or("Источник отчётов не найден.")?;
    if current != name {
        let duplicate: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM report_data_sources WHERE name_key=?1 AND id<>?2)",
                params![key, source_id],
                |row| row.get(0),
            )
            .map_err(err)?;
        if duplicate {
            return Err("Источник отчётов с таким названием уже существует.".into());
        }
        tx.execute(
            "UPDATE report_data_sources SET name=?1,name_key=?2 WHERE id=?3",
            params![name, key, source_id],
        )
        .map_err(err)?;
        tx.execute(
            "UPDATE storage_revision SET revision=revision+1 WHERE singleton=1",
            [],
        )
        .map_err(err)?;
    }
    Ok(())
}

// One bounded statement per group amortizes SQLite statement journals.
// Keep the transaction, foreign keys, triggers and row order intact. Only
// constant placeholders are repeated. All incoming values remain bound.
const GROUP_ROWS: usize = 64;
const FIELDS: usize = 5;
pub(super) struct DayRows<'a> {
    db: &'a Connection,
    keys: Vec<rusqlite::types::Value>,
    values: Vec<rusqlite::types::Value>,
    changed: usize,
}

impl<'a> DayRows<'a> {
    fn part(db: &'a Connection, part: &DayPart<'_>) -> Self {
        Self {
            db,
            keys: vec![part.day.to_owned().into(), part.source_id.to_owned().into()],
            values: Vec::new(),
            changed: 0,
        }
    }

    pub(super) fn index(db: &'a Connection, id: &str) -> Self {
        Self { db, keys: vec![id.to_owned().into()], values: Vec::new(), changed: 0 }
    }

    pub(super) fn push(&mut self, n: i64, org: String, work: String, count: Option<f64>,
        amount: Option<f64>) -> Result<(), String> {
        self.values.extend([n.into(), org.into(), work.into(), count.into(), amount.into()]);
        if self.values.len() == FIELDS * GROUP_ROWS {
            self.flush()?;
        }
        Ok(())
    }

    pub(super) fn flush(&mut self) -> Result<usize, String> {
        if !self.values.is_empty() {
            let rows = self.values.len() / FIELDS;
            let (prefix, tuple, suffix) = if self.keys.len() == 2 {
                ("INSERT INTO daily_report_part_rows VALUES", "(?1,?2,?,?,?,?,?)", "")
            } else {
                ("INSERT INTO report_rows(report_id,row_index,organization,work,count,amount) VALUES",
                 "(?1,?,?,?,?,?)",
                 " ON CONFLICT(report_id,row_index) DO UPDATE SET
                  organization=excluded.organization,work=excluded.work,
                  count=excluded.count,amount=excluded.amount
                  WHERE organization<>excluded.organization OR work<>excluded.work
                     OR count IS NOT excluded.count OR amount IS NOT excluded.amount")
            };
            let sql = format!("{prefix}{}{suffix}", vec![tuple; rows].join(","));
            self.changed += self.db.prepare_cached(&sql).map_err(err)?
                .execute(rusqlite::params_from_iter(self.keys.iter().chain(&self.values)))
                .map_err(err)?;
            self.values.clear();
        }
        Ok(self.changed)
    }
}

#[derive(Clone, Copy, Serialize)]
pub struct PartRow<'a> {
    pub organization: &'a str,
    pub work: &'a str,
    pub count: Option<f64>,
    pub amount: Option<f64>,
}

pub struct DayPart<'a> {
    pub day: &'a str,
    pub source_id: &'a str,
    pub file_sha256: [u8; 32],
    // Only explicitly covered organizations, even when a covered organization has zero rows.
    pub organizations: &'a [&'a str],
    pub rows: &'a [PartRow<'a>],
}

#[derive(Debug, PartialEq, Eq)]
pub enum PartChange {
    Unchanged,
    Published,
}

pub(super) fn apply_day_part(
    conn: &mut Connection,
    revision: i64,
    part: &DayPart<'_>,
    confirm_other_source: bool,
) -> Result<PartChange, String> {
    apply_day_part_with_rows(
        conn,
        revision,
        part,
        confirm_other_source,
        None,
        None,
        |visit| part.rows.iter().copied().try_for_each(visit),
    )
}

pub(super) fn apply_day_part_with_rows(
    conn: &mut Connection,
    revision: i64,
    part: &DayPart<'_>,
    confirm_other_source: bool,
    issues: Option<&str>,
    replace_legacy: Option<&str>,
    visit_rows: impl Fn(&mut dyn FnMut(PartRow<'_>) -> Result<(), String>) -> Result<(), String>,
) -> Result<PartChange, String> {
    let tx = begin_write(conn, revision)?;
    let change = apply_day_part_in_transaction(
        &tx,
        part,
        confirm_other_source,
        issues,
        replace_legacy,
        visit_rows,
    )?;
    if change == PartChange::Published {
        tx.commit().map_err(err)?;
    }
    Ok(change)
}

pub(super) fn part_content_hash(
    organizations: &BTreeSet<&str>,
    visit_rows: impl FnOnce(&mut dyn FnMut(PartRow<'_>) -> Result<(), String>) -> Result<(), String>,
) -> Result<[u8; 32], String> {
    // Match the existing fingerprint of (organizations, rows) while streaming
    // the rows of a prepared Excel report from disk.
    let mut digest = Sha256::new();
    digest.update(b"[");
    serde_json::to_writer(&mut digest, &organizations).map_err(err)?;
    digest.update(b",[");
    let mut first = true;
    visit_rows(&mut |row| {
        labels::label(row.work)?;
        if row.work.trim().is_empty()
            || !organizations.contains(row.organization)
            || row.count.is_some_and(|count| !count.is_finite())
            || (row.count.is_none() && row.amount.is_none())
            || row.amount.is_some_and(|amount| !amount.is_finite())
        {
            return Err("Некорректная исходная строка части отчёта.".into());
        }
        if !first {
            digest.update(b",");
        }
        first = false;
        serde_json::to_writer(&mut digest, &row).map_err(err)
    })?;
    digest.update(b"]]");
    Ok(digest.finalize().into())
}

// Keep the same-file safeguard even when different mappings produce different rows.
// A repacked copy can also match the other source by its converted facts alone.
pub(super) fn other_source_for_day(
    conn: &Connection,
    part: &DayPart<'_>,
    content_sha256: &[u8],
) -> Result<Option<(super::part_sources::PartsSource, bool)>, String> {
    // F-32 has exactly two permanent slots. A date alone is not a file match.
    conn.query_row(
        "SELECT s.id,s.name,p.file_sha256=?3 OR p.content_sha256=?4
         FROM daily_report_parts p JOIN report_data_sources s ON s.id=p.source_id
         WHERE p.day=?1 AND p.source_id<>?2",
        params![part.day, part.source_id, &part.file_sha256, content_sha256],
        |row| {
            let source = super::part_sources::PartsSource {
                id: row.get(0)?,
                name: row.get(1)?,
            };
            Ok((source, row.get(2)?))
        },
    )
    .optional()
    .map_err(err)
}

/// Apply one day inside the workbook owner's write transaction.
pub(super) fn apply_day_part_in_transaction(
    tx: &Transaction<'_>,
    part: &DayPart<'_>,
    confirm_other_source: bool,
    issues: Option<&str>,
    replace_legacy: Option<&str>,
    visit_rows: impl Fn(&mut dyn FnMut(PartRow<'_>) -> Result<(), String>) -> Result<(), String>,
) -> Result<PartChange, String> {
    apply_checked_part(tx, part, confirm_other_source, issues, replace_legacy, false, visit_rows)
}

// Capture only a small set of edits while the incoming rows are hashed.
// A structural replacement always follows the normal rebuild path.
struct NumericPatch {
    positions: Vec<(usize, Option<f64>, Option<f64>)>,
}

fn compare_part(
    tx: &Transaction<'_>, part: &DayPart<'_>, orgs: &BTreeSet<&str>,
    visit_rows: impl Fn(&mut dyn FnMut(PartRow<'_>) -> Result<(), String>) -> Result<(), String>,
) -> Result<([u8; 32], Option<NumericPatch>), String> {
    let mut stmt = tx.prepare_cached(
        "SELECT row_no,organization,work,count,amount FROM daily_report_part_rows
         WHERE day=?1 AND source_id=?2 ORDER BY row_no",
    ).map_err(err)?;
    let mut current = stmt.query(params![part.day, part.source_id]).map_err(err)?;
    let mut patch = NumericPatch { positions: Vec::new() };
    let mut same_shape = true;
    let mut ordinal = 0usize;
    let hash = part_content_hash(orgs, |visit| {
        visit_rows(&mut |row| {
            visit(row)?;
            if same_shape {
                if let Some(old) = current.next().map_err(err)? {
                    let count: Option<f64> = old.get(3).map_err(err)?;
                    let amount: Option<f64> = old.get(4).map_err(err)?;
                    same_shape = old.get::<_, usize>(0).map_err(err)? == ordinal
                        && old.get_ref(1).map_err(err)?.as_str().map_err(err)? == row.organization
                        && old.get_ref(2).map_err(err)?.as_str().map_err(err)? == row.work
                        && count.is_some() == row.count.is_some()
                        && amount.is_some() == row.amount.is_some();
                    if same_shape && (count != row.count || amount != row.amount) {
                        patch.positions.push((ordinal, row.count, row.amount));
                        same_shape = patch.positions.len() <= 64;
                    }
                } else {
                    same_shape = false;
                }
            }
            ordinal += 1;
            Ok(())
        })
    })?;
    let numeric = same_shape && !patch.positions.is_empty() && current.next().map_err(err)?.is_none();
    Ok((hash, numeric.then_some(patch)))
}

impl NumericPatch {
    fn apply(
        self, tx: &Transaction<'_>, part: &DayPart<'_>, digest: &[u8; 32],
        id: &str, staged: bool,
    ) -> Result<(), String> {
        let key = params![part.day, part.source_id];
        if tx.execute("UPDATE daily_report_parts SET file_sha256=?3,content_sha256=?4
                       WHERE day=?1 AND source_id=?2",
                      params![part.day, part.source_id, part.file_sha256, digest]).map_err(err)? != 1 {
            return Err("Missing numeric contribution".into());
        }
        let mut update = tx.prepare_cached("UPDATE daily_report_part_rows SET count=?4,amount=?5
            WHERE day=?1 AND source_id=?2 AND row_no=?3").map_err(err)?;
        for (n, count, amount) in &self.positions {
            if update.execute(params![part.day, part.source_id, n, count, amount]).map_err(err)? != 1 {
                return Err("Missing numeric position".into());
            }
        }
        if !staged {
            return rebuild_daily_report(tx, part.day, id);
        }
        // The incremental checkout has a guarded update trigger. This is
        // restricted to a rollback-only reviewed workbook transaction.
        let offset: usize = tx.query_row(
            "SELECT count(*) FROM daily_report_part_rows r
             INNER JOIN report_data_sources s ON r.source_id=s.id
             WHERE r.day=?1 AND s.slot<(SELECT slot FROM report_data_sources WHERE id=?2)",
            key, |r| r.get(0),
        ).map_err(err)?;
        let json = checked_day_json(tx, part.day, id)?;
        tx.execute("INSERT INTO v2_document_write VALUES(1,?1)", [id]).map_err(err)?;
        if tx.execute("UPDATE reports SET json=?1 WHERE id=?2 AND report_type='day'
            AND period_start=?3 AND period_end=?3 AND source_name IS NULL",
            params![json.as_bytes(), id, part.day]).map_err(err)? != 1
            || tx.execute("DELETE FROM v2_document_write WHERE report_id=?1", [id]).map_err(err)? != 1
            || tx.execute("UPDATE storage_revision SET revision=revision+1 WHERE singleton=1", []).map_err(err)? != 1
        {
            return Err("Missing checked report".into());
        }
        let (_, examined, _) = Storage::index_composed_day(tx, id, part.day, &json, |n| {
            n >= offset && self.positions.binary_search_by_key(&(n - offset), |p| p.0).is_ok()
        })?;
        if examined != self.positions.len() {
            return Err("Missing numeric index position".into());
        }
        Ok(())
    }
}

pub(super) fn apply_checked_part(
    tx: &Transaction<'_>,
    part: &DayPart<'_>,
    confirm_other_source: bool,
    issues: Option<&str>,
    replace_legacy: Option<&str>,
    staged: bool,
    visit_rows: impl Fn(&mut dyn FnMut(PartRow<'_>) -> Result<(), String>) -> Result<(), String>,
) -> Result<PartChange, String> {
    if !valid_date(part.day) || part.day.starts_with("0000-") {
        return Err("Укажите точную дату дневного отчёта.".into());
    }
    let organizations: BTreeSet<_> = part.organizations.iter().copied().collect();
    if organizations.is_empty() || organizations.len() != part.organizations.len() {
        return Err("Некорректное покрытие подразделений в части отчёта.".into());
    }
    let (content_sha256, patch) = compare_part(tx, part, &organizations, &visit_rows)?;

    let source: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM report_data_sources WHERE id=?1)",
            [part.source_id],
            |row| row.get(0),
        )
        .map_err(err)?;
    if !source {
        return Err("Источник отчётов не найден.".into());
    }
    let defaults = default_settings()["orgNames"].to_string();
    for org in &organizations {
        labels::label(org)?;
        let known: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM json_each(COALESCE(
                (SELECT json_extract(CAST(json AS TEXT),'$.orgNames') FROM kv WHERE name='settings'),
                ?1)) WHERE value=?2)",
            params![defaults, org], |row| row.get(0),
        ).map_err(err)?;
        if !known {
            return Err("Подразделение части отсутствует в настройках базы.".into());
        }
    }

    let report_id: Option<String> = tx
        .query_row(
            "SELECT report_id FROM composed_report_days WHERE day=?1",
            [part.day],
            |row| row.get(0),
        )
        .optional()
        .map_err(err)?;
    if let Some(id) = replace_legacy {
        if report_id.is_some() || tx.execute(
            "DELETE FROM reports WHERE id=?1 AND report_type='day' AND period_start=?2 AND period_end=?2",
            params![id, part.day],
        ).map_err(err)? != 1 {
            return Err("Прежний отчёт изменился. Повторите проверку Excel.".into());
        }
    }
    let legacy_conflict: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM reports WHERE report_type='day' AND period_start=?1 AND id IS NOT ?2)",
        params![part.day, report_id], |row| row.get(0),
    ).map_err(err)?;
    if legacy_conflict {
        return Err("За эту дату уже есть дневной отчёт без источника.".into());
    }

    // The workbook digest binds the review, but repacking alone is not a change.
    let unchanged: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM daily_report_parts
             WHERE day=?1 AND source_id=?2 AND content_sha256=?3)
             AND (SELECT issues FROM daily_report_part_quality
                  WHERE day=?1 AND source_id=?2) IS ?4",
            params![part.day, part.source_id, &content_sha256, issues],
            |row| row.get(0),
        )
        .map_err(err)?;
    if unchanged {
        return Ok(PartChange::Unchanged);
    }
    if !confirm_other_source
        && other_source_for_day(tx, part, &content_sha256)?.is_some_and(|(_, matched)| matched)
    {
        return Err(
            "Этот файл или эти данные уже загружены для другого источника за эту дату.".into(),
        );
    }

    let report_id = match report_id {
        Some(id) => id,
        None => tx.query_row(
            "INSERT INTO composed_report_days VALUES(?1,'composed-'||lower(hex(randomblob(16))))
             RETURNING report_id", [part.day], |row| row.get(0),
        ).map_err(err)?,
    };
    if let Some(patch) = patch {
        let mut scope = tx.prepare_cached(
            "SELECT organization FROM daily_report_part_organizations
             WHERE day=?1 AND source_id=?2 ORDER BY organization",
        ).map_err(err)?;
        let prior = scope.query_map(params![part.day, part.source_id], |r| r.get::<_, String>(0))
            .map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
        let same_quality: bool = tx.query_row(
            "SELECT (SELECT issues FROM daily_report_part_quality
                     WHERE day=?1 AND source_id=?2) IS ?3",
            params![part.day, part.source_id, issues], |r| r.get(0),
        ).map_err(err)?;
        if same_quality && prior.iter().map(String::as_str).eq(organizations.iter().copied()) {
            patch.apply(tx, part, &content_sha256, &report_id, staged)?;
            return Ok(PartChange::Published);
        }
    }
    tx.execute(
        "DELETE FROM daily_report_parts WHERE day=?1 AND source_id=?2",
        params![part.day, part.source_id],
    )
    .map_err(err)?;
    tx.execute(
        "INSERT INTO daily_report_parts VALUES(?1,?2,?3,?4)",
        params![part.day, part.source_id, &part.file_sha256, &content_sha256],
    )
    .map_err(err)?;
    if let Some(issues) = issues {
        tx.execute(
            "INSERT INTO daily_report_part_quality VALUES(?1,?2,?3)",
            params![part.day, part.source_id, issues],
        )
        .map_err(err)?;
    }
    for org in &organizations {
        tx.execute(
            "INSERT INTO daily_report_part_organizations VALUES(?1,?2,?3)",
            params![part.day, part.source_id, org],
        )
        .map_err(err)?;
    }
    let mut rows = DayRows::part(tx, part);
    let mut row_no = 0;
    visit_rows(&mut |row| {
        rows.push(row_no, row.organization.into(), row.work.into(), row.count, row.amount)?;
        row_no += 1;
        Ok(())
    })?;
    rows.flush()?;
    rebuild_daily_report(tx, part.day, &report_id)?;
    Ok(PartChange::Published)
}

/// Remap the exact organization keys using the administration transaction's
/// temporary map. Stage only one day at a time, so swaps do not collide with
/// the old coverage keys and both sources are recomposed together.
pub(super) fn rename_part_organizations(
    tx: &Transaction<'_>,
    job: &super::ManagementJob,
) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TEMP TABLE renamed_part_coverage(
            source_id TEXT NOT NULL, organization TEXT NOT NULL,
            PRIMARY KEY(source_id,organization)
         ) WITHOUT ROWID;
         CREATE TEMP TABLE renamed_part_rows(
            source_id TEXT NOT NULL, row_no INTEGER NOT NULL, organization TEXT NOT NULL,
            work TEXT NOT NULL, count REAL, amount REAL, PRIMARY KEY(source_id,row_no)
         ) WITHOUT ROWID;",
    )
    .map_err(err)?;
    let mut after = String::new();
    while let Some((day, report_id)) = tx
        .query_row(
            "SELECT day,report_id FROM composed_report_days WHERE day>?1 ORDER BY day LIMIT 1",
            [&after],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(err)?
    {
        job.check()?;
        tx.execute("INSERT INTO temp.renamed_part_coverage
            SELECT source_id,COALESCE(m.new,o.organization)
            FROM daily_report_part_organizations o LEFT JOIN temp.admin_org_map m ON m.old=o.organization
            WHERE day=?1", [&day]).map_err(|error| {
                if error.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
                    "Новое название объединит разные подразделения в одной части отчёта.".into()
                } else { err(error) }
            })?;
        tx.execute(
            "INSERT INTO temp.renamed_part_rows
            SELECT source_id,row_no,COALESCE(m.new,r.organization),work,count,amount
            FROM daily_report_part_rows r LEFT JOIN temp.admin_org_map m ON m.old=r.organization
            WHERE day=?1",
            [&day],
        )
        .map_err(err)?;
        // Preserve original part rows, including filenames/hashes, and issue
        // provenance. Rewrite only the typed organization field of issues.
        tx.execute(
            "DELETE FROM daily_report_part_organizations WHERE day=?1",
            [&day],
        )
        .map_err(err)?;
        tx.execute(
            "INSERT INTO daily_report_part_organizations
            SELECT ?1,source_id,organization FROM temp.renamed_part_coverage",
            [&day],
        )
        .map_err(err)?;
        tx.execute(
            "INSERT INTO daily_report_part_rows
            SELECT ?1,source_id,row_no,organization,work,count,amount FROM temp.renamed_part_rows",
            [&day],
        )
        .map_err(err)?;
        tx.execute(
            "UPDATE daily_report_part_quality AS q SET issues=(
                SELECT json_group_array(json(CASE WHEN m.old IS NULL THEN i.value
                    ELSE json_set(i.value,'$.organization',m.new) END) ORDER BY CAST(i.key AS INTEGER))
                FROM json_each(q.issues) i LEFT JOIN temp.admin_org_map m
                    ON m.old=json_extract(i.value,'$.organization') AND m.old<>m.new
             ) WHERE day=?1 AND EXISTS(SELECT 1 FROM json_each(q.issues) i JOIN temp.admin_org_map m
                 ON m.old=json_extract(i.value,'$.organization') AND m.old<>m.new)",
            [&day],
        ).map_err(err)?;
        let too_large: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM daily_report_part_quality WHERE day=?1 AND octet_length(issues)>?2)",
            params![day, MAX_PART_QUALITY_BYTES], |row| row.get(0),
        ).map_err(err)?;
        if too_large {
            return Err("Замечания части превышают допустимый размер.".into());
        }
        let mut parts = tx
            .prepare("SELECT source_id FROM daily_report_parts WHERE day=?1")
            .map_err(err)?;
        let sources = parts
            .query_map([&day], |row| row.get::<_, String>(0))
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        for source in sources {
            let mut coverage = tx
                .prepare("SELECT organization FROM temp.renamed_part_coverage WHERE source_id=?1")
                .map_err(err)?;
            let coverage = coverage
                .query_map([&source], |row| row.get::<_, String>(0))
                .map_err(err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)?;
            let organizations = coverage.iter().map(String::as_str).collect();
            let hash = part_content_hash(&organizations, |visit| {
                let mut rows = tx
                    .prepare(
                        "SELECT organization,work,count,amount
                    FROM temp.renamed_part_rows WHERE source_id=?1 ORDER BY row_no",
                    )
                    .map_err(err)?;
                let mut rows = rows.query([&source]).map_err(err)?;
                while let Some(row) = rows.next().map_err(err)? {
                    job.check()?;
                    visit(PartRow {
                        organization: row.get_ref(0).map_err(err)?.as_str().map_err(err)?,
                        work: row.get_ref(1).map_err(err)?.as_str().map_err(err)?,
                        count: row.get(2).map_err(err)?,
                        amount: row.get(3).map_err(err)?,
                    })?;
                }
                Ok(())
            })?;
            tx.execute(
                "UPDATE daily_report_parts SET content_sha256=?3 WHERE day=?1 AND source_id=?2",
                params![day, source, hash.as_slice()],
            )
            .map_err(err)?;
        }
        rebuild_daily_report(tx, &day, &report_id)?;
        tx.execute_batch(
            "DELETE FROM temp.renamed_part_coverage; DELETE FROM temp.renamed_part_rows;",
        )
        .map_err(err)?;
        job.record();
        after = day;
    }
    Ok(())
}

pub(super) fn rebuild_daily_report(tx: &Transaction<'_>, day: &str, report_id: &str) -> Result<(), String> {
    let json = checked_day_json(tx, day, report_id)?;
    // The streaming indexer used to compare JSON metadata with the persisted
    // header. Preserve that check even when parsing the generated string directly.
    let saved = tx.execute(
        "INSERT INTO reports(id,report_type,period_start,period_end,json)
         VALUES(?1,'day',?2,?2,?3) ON CONFLICT(id) DO UPDATE SET json=excluded.json
         WHERE reports.report_type=excluded.report_type
           AND reports.period_start=excluded.period_start AND reports.period_end=excluded.period_end",
        params![report_id, day, json.as_bytes()],
    )
    .map_err(err)?;
    if saved != 1 {
        return Err("JSON metadata differs from columns".into());
    }
    Storage::index_composed_day(tx, report_id, day, &json, |_| true)?;
    Ok(())
}

pub(super) fn checked_day_json(
    tx: &Transaction<'_>, day: &str, report_id: &str,
) -> Result<String, String> {
    // Check both the full total and each covered organization's total for overflow.
    let mut totals = tx
        .prepare(
            "SELECT sum(count),count(count),sum(amount),count(amount)
         FROM daily_report_part_rows WHERE day=?1
         UNION ALL
         SELECT sum(count),count(count),sum(amount),count(amount)
         FROM daily_report_part_rows WHERE day=?1 GROUP BY organization",
        )
        .map_err(err)?;
    let mut totals = totals.query([day]).map_err(err)?;
    while let Some(row) = totals.next().map_err(err)? {
        let count: Option<f64> = row.get(0).map_err(err)?;
        let quantified: i64 = row.get(1).map_err(err)?;
        let amount: Option<f64> = row.get(2).map_err(err)?;
        let priced: i64 = row.get(3).map_err(err)?;
        if (quantified > 0 && !count.is_some_and(f64::is_finite))
            || (priced > 0 && !amount.is_some_and(f64::is_finite))
        {
            return Err("Итоги частей отчёта выходят за допустимый диапазон.".into());
        }
    }
    // Preserve row multiplicity and each amount/count pair. The ordinary
    // analytical index then applies the same grouping and partial-amount rules.
    daily_report_json(tx, day, report_id)
}

pub(super) fn daily_report_json(
    conn: &Connection,
    day: &str,
    report_id: &str,
) -> Result<String, String> {
    conn.query_row(
        "WITH coverage AS (
            SELECT DISTINCT organization FROM daily_report_part_organizations WHERE day=?1
        ), facts AS (
            SELECT r.organization,r.work,r.count,r.amount,s.slot,r.row_no
            FROM daily_report_part_rows r JOIN report_data_sources s ON s.id=r.source_id
            WHERE r.day=?1
        ), org_totals AS (
            SELECT c.organization,
                CASE WHEN count(f.row_no)=0 THEN 0.0 ELSE sum(f.count) END AS count,
                CASE WHEN count(f.row_no)=0 THEN 0.0
                     WHEN count(f.row_no)=count(f.amount) THEN sum(f.amount) END AS amount
            FROM coverage c LEFT JOIN facts f USING(organization) GROUP BY c.organization
        ), part_issues AS (
            SELECT s.slot, j.key AS seq, json_set(j.value,'$.source_id',q.source_id) AS issue
            FROM daily_report_part_quality q
            JOIN report_data_sources s ON s.id=q.source_id
            JOIN json_each(q.issues) j
            WHERE q.day=?1
        ), document AS (
        SELECT json_object(
            'id',?2,'type','day','start',?1,'end',?1,
            'count',CASE WHEN count(*)=0 THEN 0.0 ELSE sum(count) END,
            'amount',CASE WHEN count(*)=0 THEN 0.0 WHEN count(*)=count(amount) THEN sum(amount) END,
            'organizations',json((SELECT json_group_array(organization ORDER BY organization) FROM coverage)),
            'organizationTotals',json((SELECT json_group_array(json_object(
                'organization',organization,'count',count,'amount',amount) ORDER BY organization) FROM org_totals)),
            'rows',json_group_array(json_object('organization',organization,'work',work,
                'count',count,'amount',amount) ORDER BY slot,row_no)
        ) AS payload FROM facts
        )
        SELECT CASE WHEN EXISTS(SELECT 1 FROM part_issues) THEN json_set(payload,
            '$.issues',json((SELECT json_group_array(json(issue) ORDER BY slot,seq) FROM part_issues)),
            '$.warnings',json((SELECT json_group_array(json_extract(issue,'$.reason') ORDER BY slot,seq) FROM part_issues))
        ) ELSE payload END FROM document",
        params![day, report_id], |row| row.get(0),
    ).map_err(err)
}

#[cfg(test)]
#[path = "report_parts_tests.rs"]
mod tests;
