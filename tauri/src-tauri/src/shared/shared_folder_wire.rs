//! SQLite schema and validation for immutable shared snapshots.
use super::super::work_group_hierarchy;
use super::{err, Storage};
use rusqlite::Connection;
use std::path::Path;

// Clients without support for tree settings reject this additional table.
const TREE_FORMAT_TABLE: &str = "work_group_tree_v2";
const TREE_FORMAT_COLUMNS: &str = "marker INTEGER";

// Columns and SQL are compiled constants. The transport has ordinary,
// unconstrained data tables only. Indexes, triggers, views, derived caches,
// folder/replace grants and local config are never part of the exchange.
pub(super) const TABLES: &[(&str, &str)] = &[
    (
        "reports",
        "id,report_type,period_start,period_end,source_name,json",
    ),
    ("kv", "name,json"),
    ("report_source_diagnostic_links", "report_id,anchor_id"),
    (
        "metric_report_docs",
        "id,kind,start,end,source_name,row_count",
    ),
    (
        "metric_report_values",
        "report_id,row_no,organization,dimension,metric,value",
    ),
    (
        "import_receipts",
        "operation_id,revision,reports,rows,replaced",
    ),
    ("import_generation", "singleton,generation"),
    ("metric_catalog_revision", "singleton,revision"),
    // Restored last: inserts into the fresh application schema run local revision triggers.
    ("storage_revision", "singleton,revision"),
];

pub(super) fn attach_wire(conn: &Connection, wire: &Path, read_only: bool) -> Result<(), String> {
    use rusqlite::config::DbConfig;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .map_err(err)?;
    conn.execute_batch("PRAGMA trusted_schema=OFF")
        .map_err(err)?;
    let path = wire.to_str().ok_or("Некорректный путь локальной копии.")?;
    let name = if read_only {
        // SQLite URI metacharacters in a local path (including the Windows
        // verbatim prefix) are filename bytes, never URI options.
        let mut uri = String::from("file:");
        for byte in path.bytes() {
            if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
                uri.push(char::from(byte));
            } else {
                use std::fmt::Write;
                write!(&mut uri, "%{byte:02X}").map_err(err)?;
            }
        }
        uri.push_str("?mode=ro&immutable=1");
        uri
    } else {
        path.to_owned()
    };
    conn.execute("ATTACH DATABASE ?1 AS wire", [name])
        .map_err(err)?;
    if read_only && !conn.is_readonly("wire").map_err(err)? {
        return Err("Не удалось открыть общую копию только для чтения.".into());
    }
    Ok(())
}

fn wire_has_group_tree(conn: &Connection) -> Result<bool, String> {
    let path = format!("$.{}", work_group_hierarchy::GROUP_PARENTS_FIELD);
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM wire.kv WHERE name='settings'
         AND json_type(CAST(json AS TEXT),?1) IS NOT NULL)",
        [path],
        |row| row.get(0),
    )
    .map_err(err)
}

#[cfg(test)]
pub(super) fn wire_schema(conn: &Connection) -> Result<(), String> {
    wire_schema_with(conn, &[])
}

fn wire_schema_with(conn: &Connection, additional: &[(&str, &str)]) -> Result<(), String> {
    let count: i64 = conn
        .query_row("SELECT count(*) FROM wire.sqlite_schema", [], |r| r.get(0))
        .map_err(err)?;
    let expected_tree = format!("CREATE TABLE {TREE_FORMAT_TABLE}({TREE_FORMAT_COLUMNS})");
    let tree_marker: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM wire.sqlite_schema
         WHERE type='table' AND name=?1 AND tbl_name=?1 AND sql=?2)",
            rusqlite::params![TREE_FORMAT_TABLE, expected_tree],
            |row| row.get(0),
        )
        .map_err(err)?;
    if count != (TABLES.len() + additional.len()) as i64 + i64::from(tree_marker) {
        return Err("Недопустимая структура общей базы.".into());
    }
    for &(name, columns) in TABLES.iter().chain(additional) {
        let expected = format!("CREATE TABLE {name}({columns})");
        let valid:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM wire.sqlite_schema WHERE type='table' AND name=?1 AND tbl_name=?1 AND sql=?2)",[name,expected.as_str()],|r|r.get(0)).map_err(err)?;
        if !valid {
            return Err("Недопустимая таблица в общей базе.".into());
        }
    }
    let integrity: String = conn
        .query_row("PRAGMA wire.quick_check(1)", [], |r| r.get(0))
        .map_err(err)?;
    if integrity != "ok" {
        return Err("Нарушена целостность общей базы.".into());
    }
    let invalid: bool = conn
        .query_row(
            "
        SELECT EXISTS(SELECT 1 FROM wire.kv WHERE name IS NOT 'settings')
        OR EXISTS(SELECT 1 FROM wire.reports r,json_each(CAST(r.json AS TEXT)) f
          WHERE f.key='desktopFolder')
        OR (SELECT count(*) FROM wire.storage_revision)<>1
        OR (SELECT count(*) FROM wire.import_generation)<>1
        OR (SELECT count(*) FROM wire.metric_catalog_revision)<>1",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    if invalid {
        return Err("Общая копия содержит недопустимые параметры компьютера или версии.".into());
    }
    if tree_marker != wire_has_group_tree(conn)? {
        return Err("Формат общей копии не соответствует настройкам дерева групп.".into());
    }
    if tree_marker
        && conn
            .query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM wire.{TREE_FORMAT_TABLE})"),
                [],
                |row| row.get::<_, bool>(0),
            )
            .map_err(err)?
    {
        return Err("Недопустимые данные в метке формата дерева групп.".into());
    }
    Ok(())
}

pub(super) fn export_wire(storage: &Storage, wire: &Path) -> Result<(), String> {
    if storage.parts_checkout {
        return Err(super::PARTS_READ_ONLY.into());
    }
    export_tables(storage.connect()?, wire, &[], |_| Ok(()))
}

pub(super) fn export_tables(
    mut conn: Connection,
    wire: &Path,
    additional: &[(&str, &str)],
    validate: impl FnOnce(&Connection) -> Result<(), String>,
) -> Result<(), String> {
    attach_wire(&conn, wire, false)?;
    let tx = conn.transaction().map_err(err)?;
    validate(&tx)?;
    for &(name, columns) in TABLES.iter().chain(additional) {
        tx.execute_batch(&format!("CREATE TABLE wire.{name}({columns})"))
            .map_err(err)?;
        let projection = match name {
            "kv" => "SELECT name,json FROM main.kv WHERE name='settings'".to_owned(),
            // Folder ownership only belongs to the machine that inspected this
            // workbook. Preserve source filenames, decisions, diagnostics and numeric JSON.
            "reports" => "SELECT id,report_type,period_start,period_end,source_name,
                CASE WHEN json_type(CAST(json AS TEXT),'$.desktopFolder') IS NOT NULL
                THEN CAST(json_remove(CAST(json AS TEXT),'$.desktopFolder') AS BLOB)
                ELSE json END FROM main.reports"
                .to_owned(),
            _ => format!("SELECT {columns} FROM main.{name}"),
        };
        tx.execute_batch(&format!("INSERT INTO wire.{name}({columns}) {projection}"))
            .map_err(err)?;
    }
    if wire_has_group_tree(&tx)? {
        tx.execute_batch(&format!(
            "CREATE TABLE wire.{TREE_FORMAT_TABLE}({TREE_FORMAT_COLUMNS})"
        ))
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    wire_schema_with(&conn, additional)
}

pub(super) fn import_wire(storage: &Storage, wire: &Path) -> Result<(), String> {
    import_tables(storage.connect()?, wire, &[], |_| Ok(()))
}

pub(super) fn import_tables(
    mut conn: Connection,
    wire: &Path,
    additional: &[(&str, &str)],
    validate: impl FnOnce(&Connection) -> Result<(), String>,
) -> Result<(), String> {
    // 'wire' is a verified byte copy in this new private directory. Neither
    // its schema nor any statements from it are copied into the live database.
    attach_wire(&conn, wire, true)?;
    let tx = conn.transaction().map_err(err)?;
    wire_schema_with(&tx, additional)?;
    for &(name, columns) in TABLES.iter().chain(additional) {
        if matches!(
            name,
            "storage_revision" | "import_generation" | "metric_catalog_revision"
        ) {
            tx.execute_batch(&format!("DELETE FROM main.{name}"))
                .map_err(err)?;
        }
        tx.execute_batch(&format!(
            "INSERT INTO main.{name}({columns}) SELECT {columns} FROM wire.{name}"
        ))
        .map_err(err)?;
    }
    // Validate the logical links against locally created primary-key indexes.
    // Rebuilding the working caches must not silently lose a diagnostic owner
    // or expose totals for a metric document that is absent from the dataset.
    let broken:bool=tx.query_row("
        SELECT EXISTS(SELECT 1 FROM main.report_source_diagnostic_links l
            WHERE NOT EXISTS(SELECT 1 FROM main.reports r WHERE r.id=l.report_id)
            OR NOT EXISTS(SELECT 1 FROM main.reports r WHERE r.id=l.anchor_id))
        OR EXISTS(SELECT 1 FROM main.metric_report_values v
            WHERE NOT EXISTS(SELECT 1 FROM main.metric_report_docs d WHERE d.id=v.report_id))
        OR EXISTS(SELECT 1 FROM main.reports r WHERE r.id IS NOT json_extract(CAST(r.json AS TEXT),'$.id')
            OR r.report_type IS NOT json_extract(CAST(r.json AS TEXT),'$.type')
            OR r.period_start IS NOT json_extract(CAST(r.json AS TEXT),'$.start')
            OR r.period_end IS NOT json_extract(CAST(r.json AS TEXT),'$.end')
            OR json_type(CAST(r.json AS TEXT),'$.rows') IS NOT 'array')",[],|r|r.get(0)).map_err(err)?;
    if broken {
        return Err("Нарушена связь строк, периодов или замечаний общей базы.".into());
    }
    // Preserve how the workbook was imported, but grant no machine-local
    // replacement authority for any remotely supplied report. In source_plan
    // the 'manual' ownership class never resolves or adopts a filesystem path.
    tx.execute_batch(
        "INSERT INTO main.report_source_ownership(report_id,source_name,folder,mode)
        SELECT id,source_name,'','manual' FROM main.reports WHERE source_name IS NOT NULL",
    )
    .map_err(err)?;
    validate(&tx)?;
    tx.commit().map_err(err)
}
