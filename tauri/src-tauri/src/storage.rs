use chrono::NaiveDate;
use rusqlite::{params, Connection, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::UNIX_EPOCH,
};

#[path = "management/work_group_hierarchy.rs"]
mod work_group_hierarchy;

#[path = "management/management.rs"]
mod management;
pub use management::*;
#[path = "management/management_job.rs"]
mod management_job;
pub use management_job::ManagementJob;
#[path = "management/labels.rs"]
mod labels;

#[path = "analytics/read_error.rs"]
mod analysis_read_error;
pub use analysis_read_error::AnalysisReadError;

#[path = "analytics/analytics.rs"]
mod analytics;
pub use analytics::*;
#[path = "reports/report_calendar.rs"]
mod report_calendar;
pub use report_calendar::ReportCalendar;
#[path = "reports/report_quality.rs"]
mod report_quality;
pub use report_quality::{QualityScope, ReportQualityPage};
#[path = "reports/unified_reports.rs"]
mod unified_reports;
pub use unified_reports::{UnifiedCalendar, UnifiedQualityFilter, UnifiedQualityPage};

#[path = "reports/part_sources.rs"]
mod part_sources;
#[path = "reports/report_parts.rs"]
mod report_parts;
#[path = "reports/managed/mod.rs"]
pub mod managed;

/// Synchronous notifications for the startup window only. No filenames, SQL
/// values or operation handles cross the UI thread boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupPhase {
    Starting,
    Local,
    Shared,
    Backup,
    CopiedBytes(u64, u64),
    CheckCopy,
    RestoreCheck,
    RestoredDays(usize, usize),
    RestoreIntegrity,
    Convert,
    PreparedDays(usize, usize),
    Publish,
    SavedParts(usize, usize),
    Verify,
    VerifiedTables(usize, usize),
    Activate,
    LocalCopy,
    Synchronize,
    Interface,
    WaitingForBrowser,
    ConnectionProblem,
}

#[path = "shared/shared_runtime.rs"]
pub mod shared_runtime;

#[path = "shared/shared_folder.rs"]
pub mod shared_folder;

#[path = "database/local_volume.rs"]
mod local_volume;
pub use local_volume::check_local_cache;
#[path = "database/backup.rs"]
mod backup;
#[path = "database/csv_export.rs"]
mod csv_export;
#[path = "database/file_publish.rs"]
mod file_publish;
#[path = "database/scheduled_backup.rs"]
mod scheduled_backup;
pub use scheduled_backup::ScheduledBackupStatus;
#[path = "shared/report_transfer.rs"]
mod report_transfer;
pub use report_transfer::{
    TransferDirection, TransferPeriod, TransferPreview, TransferReceipt, TransferRow,
    TransferSelection,
};
#[path = "database/recovery.rs"]
mod recovery;
pub use recovery::RestorePreview;
#[path = "database/activation.rs"]
mod activation;
#[path = "database/personal_parts.rs"]
mod personal_parts;
pub use activation::{
    apply_pending_restore_or_open_original, AppRestoreLock, RestoreLaunchInfo, RestoreLaunchResult,
    ScheduledRestore,
};
pub use activation::{PersonalSwitchReview, PersonalSwitchStatus};
#[path = "reports/metric_reports.rs"]
mod metric_reports;
use metric_reports::xlsx as metric_xlsx;
pub use metric_reports::{
    kinds as metric_kinds, MetricImport, MetricKind, MetricReceipt, MetricReview, MetricSummary,
};
pub use metric_xlsx::{profiles as metric_xlsx_profiles, MetricXlsxProfile};

#[path = "import/import_job.rs"]
mod import_job;
#[path = "import/import_source.rs"]
mod import_source;
#[path = "database/read_model.rs"]
mod read_model;
pub use import_job::ImportJob;
#[path = "import/import_apply.rs"]
mod import_apply;
pub use import_apply::{
    ImportConfirmation, ImportCounts, ImportPreview, ImportProgress, ImportReceipt, PeriodApproval,
};
pub use read_model::{Aggregate, IndexedRow, ReadFilter, ReportHeader, MAX_PAGE_ROWS};

const MAX_EXCEL_BYTES: u64 = 30 * 1024 * 1024;
const MAX_PAYLOAD_BYTES: usize = 200 * 1024 * 1024;
// Keep synchronized with REPORT_TYPES in tauri/browser-app.js.
const REPORT_TYPES: [&str; 3] = ["week", "month", "day"];

#[derive(Debug, Serialize)]
pub struct SqlPage<T> {
    pub rows: Vec<T>,
    pub total_rows: i64,
}

pub(crate) fn direct_page_offset(index: usize, size: usize, total: i64) -> Result<i64, String> {
    if size == 0 || total < 0 {
        return Err("Invalid page size or row count".into());
    }
    let offset = index
        .checked_mul(size)
        .and_then(|value| i64::try_from(value).ok())
        .ok_or("Page offset exceeds SQLite bounds")?;
    if offset > 0 && offset >= total {
        return Err("Page lies outside the result".into());
    }
    Ok(offset)
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

// An omitted option is valid; an explicit null is a malformed import option.
fn present_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SheetMapping {
    pub work_col: u32,
    pub header_row: u32,
    pub first_day_col: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_count_col: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_amount_col: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Rule {
    #[serde(rename = "type")]
    pub kind: String,
    pub start: String,
    #[serde(default)]
    pub sheet: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_option"
    )]
    pub format: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_option"
    )]
    pub year: Option<u16>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_option"
    )]
    pub sheets: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_option"
    )]
    pub mappings: Option<HashMap<String, SheetMapping>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Config {
    version: u8,
    folder: Option<String>,
    #[serde(default)]
    rules: HashMap<String, Rule>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            folder: None,
            rules: HashMap::new(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExcelFile {
    name: String,
    size: u64,
    signature: String,
    native_signature: String,
    too_large: bool,
    /// Independent from the old browser 30-MiB limit.
    native_too_large: bool,
}

#[derive(Serialize)]
struct Listing {
    folder: Option<String>,
    revision: i64,
    files: Vec<ExcelFile>,
    rules: HashMap<String, Rule>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadExcel {
    bytes: Vec<u8>,
    signature: String,
    sha256: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderImportRequest {
    pub session: String,
    pub folder: String,
    pub revision: i64,
    pub name: String,
    pub signature: String,
}

struct FolderImportSession {
    token: String,
    owner: String,
    active: Option<Arc<ImportJob>>,
}

// The window can cancel the selected import without taking the database lock.
pub(super) struct FolderImportCancellation(Arc<Mutex<Option<FolderImportSession>>>);

impl FolderImportCancellation {
    pub(super) fn stop(&self) -> Result<(), String> {
        cancel_folder_import(&mut *self.0.lock().map_err(err)?);
        Ok(())
    }

    pub(super) fn close_window(&self, owner: &str) {
        if let Ok(mut session) = self.0.lock() {
            if session
                .as_ref()
                .is_some_and(|current| current.owner == owner)
            {
                cancel_folder_import(&mut session);
            }
        }
    }
}

fn ensure_import_active(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("Import cancelled before commit.".into())
    } else {
        Ok(())
    }
}

fn cancel_folder_import(session: &mut Option<FolderImportSession>) {
    if let Some(active) = session.take().and_then(|previous| previous.active) {
        active.cancel();
    }
}

struct FolderImportOperation<'a> {
    sessions: &'a Mutex<Option<FolderImportSession>>,
    job: Arc<ImportJob>,
}

impl FolderImportOperation<'_> {
    fn run<T>(self, action: impl FnOnce(&ImportJob) -> Result<T, String>) -> Result<T, String> {
        action(&self.job)
    }
}

impl Drop for FolderImportOperation<'_> {
    fn drop(&mut self) {
        if let Ok(mut session) = self.sessions.lock() {
            if let Some(session) = session.as_mut() {
                if session
                    .active
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &self.job))
                {
                    session.active = None;
                }
            }
        }
    }
}

pub struct Storage {
    folder_import: Arc<Mutex<Option<FolderImportSession>>>,
    folder_import_serial: AtomicU64,
    root: PathBuf,
    gate: Mutex<()>,
    startup_cursor: Mutex<Option<startup_page::CheckedCursor>>,
    local_connections: Arc<analysis_connection::LocalConnections>,
    parts_checkout: bool,
    #[cfg(windows)]
    verified_preset_binding: Option<[u8; 32]>,
    // In-memory capability only for a publication fork of the incremental V2 runtime.
    // Legacy F-32 also marks parts_checkout, but has no V2 Records readers.
    publishing_v2_records: bool,
    personal_parts_read_only: bool,
}

#[path = "database/analysis_connection.rs"]
mod analysis_connection;
#[path = "database/personal_projection.rs"]
mod personal_projection;
#[path = "management/report_preset_scope.rs"]
mod report_preset_scope;
#[path = "database/startup_indexes.rs"]
mod startup_indexes;
#[path = "management/startup_page.rs"]
mod startup_page;
pub use analysis_connection::{AnalysisCacheDiagnostics, AnalysisReadControl};

fn valid_date(input: &str) -> bool {
    input.len() == 10
        && input.as_bytes().get(4) == Some(&b'-')
        && input.as_bytes().get(7) == Some(&b'-')
        && NaiveDate::parse_from_str(input, "%Y-%m-%d").is_ok()
}

fn safe_excel_name(name: &str) -> bool {
    !name.is_empty()
        && name.encode_utf16().count() <= 240
        && name.to_ascii_lowercase().ends_with(".xlsx")
        && !name.starts_with("~$")
        && !name.chars().any(|c| c == '/' || c == '\\' || c == ':')
        && !name.chars().any(|c| c.is_control())
        && name != "."
        && name != ".."
        && Path::new(name).file_name().and_then(|x| x.to_str()) == Some(name)
}

impl Rule {
    fn validate(&self) -> Result<(), String> {
        if !REPORT_TYPES.contains(&self.kind.as_str()) {
            return Err("Тип отчёта должен быть «Дни», «Недели» или «Месяцы».".into());
        }
        let wide = matches!(self.format.as_deref(), Some("daily-wide" | "period-pairs"));
        if (self.format.is_some()
            && !matches!(
                self.format.as_deref(),
                Some("auto" | "legacy" | "daily-wide" | "period-pairs")
            ))
            || (self.format.as_deref() == Some("daily-wide") && self.kind != "day")
        {
            return Err("Некорректный формат импорта.".into());
        }
        if !(wide && self.start.is_empty())
            && (!valid_date(&self.start) || (self.kind == "month" && !self.start.ends_with("-01")))
        {
            return Err("Некорректная дата первого периода.".into());
        }
        if self.sheet.encode_utf16().count() > 120 {
            return Err("Название листа Excel слишком длинное.".into());
        }
        if (!wide && (self.year.is_some() || self.sheets.is_some() || self.mappings.is_some()))
            || self.year.is_some_and(|year| !(1900..=9999).contains(&year))
        {
            return Err("Некорректные параметры годового импорта.".into());
        }
        let valid_sheet =
            |name: &str| !name.trim().is_empty() && name.encode_utf16().count() <= 120;
        if let Some(sheets) = &self.sheets {
            if sheets.len() > 12 || sheets.iter().any(|name| !valid_sheet(name)) {
                return Err("Некорректный список листов Excel.".into());
            }
        }
        if let Some(mappings) = &self.mappings {
            for (name, mapping) in mappings {
                if !valid_sheet(name)
                    || mapping.work_col > 2047
                    || mapping.first_day_col > 2047
                    || mapping.header_row > 59999
                    || mapping.total_count_col.is_some_and(|col| col > 2047)
                    || mapping.total_amount_col.is_some_and(|col| col > 2047)
                {
                    return Err("Некорректное сопоставление столбцов Excel.".into());
                }
            }
        }
        Ok(())
    }
}

fn validate_data(data: &Value) -> Result<(), String> {
    let reports = data
        .get("reports")
        .and_then(Value::as_array)
        .ok_or("Отсутствует массив отчётов.")?;
    let settings = data.get("settings").ok_or("Нет настроек.")?;
    if settings
        .get("orgNames")
        .and_then(Value::as_array)
        .map(Vec::len)
        != Some(4)
        || !settings.get("groups").is_some_and(Value::is_array)
        || !settings.get("catalog").is_some_and(Value::is_array)
    {
        return Err("Настройки подразделений, групп или справочника некорректны.".into());
    }
    for report in reports {
        if !report.get("id").is_some_and(Value::is_string)
            || !report
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|x| REPORT_TYPES.contains(&x))
            || !report
                .get("start")
                .and_then(Value::as_str)
                .is_some_and(valid_date)
            || !report
                .get("end")
                .and_then(Value::as_str)
                .is_some_and(valid_date)
        {
            return Err("У отчёта неверный идентификатор, тип или дата.".into());
        }
        let rows = report
            .get("rows")
            .and_then(Value::as_array)
            .ok_or("В отчёте отсутствуют строки работ.")?;
        for row in rows {
            if !row.get("work").is_some_and(Value::is_string)
                || !row.get("organization").is_some_and(Value::is_string)
                || !row.get("count").is_some_and(Value::is_number)
                || !row
                    .get("amount")
                    .is_some_and(|v| v.is_number() || v.is_null())
            {
                return Err("В отчёте некорректная строка количества или суммы.".into());
            }
        }
    }
    if serde_json::to_vec(data).map_err(err)?.len() > MAX_PAYLOAD_BYTES {
        return Err("Размер операции превышает лимит 200 МБ.".into());
    }
    Ok(())
}

// Increment when persisted schema definitions change. Connection-local settings
// belong outside initialization: ready WAL readers must never acquire a writer.
const STORAGE_SCHEMA_VERSION: i64 = 4;
fn new_connection(path: &Path) -> Result<Connection, String> {
    let mut conn = Connection::open(path).map_err(err)?;
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(err)?;
    if version > STORAGE_SCHEMA_VERSION {
        return Err("Версия схемы SQLite новее поддерживаемой программой.".into());
    }
    configure_connection(&conn)?;
    if version == STORAGE_SCHEMA_VERSION {
        return Ok(conn);
    }
    // A second opener may have initialized while we waited for the writer.
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let version: i64 = tx
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(err)?;
    if version > STORAGE_SCHEMA_VERSION {
        return Err("Версия схемы SQLite новее поддерживаемой программой.".into());
    }
    if version < STORAGE_SCHEMA_VERSION {
        initialize_storage_schema(&tx, version)?;
    }
    tx.commit().map_err(err)?;
    Ok(conn)
}

fn initialize_storage_schema(conn: &Connection, version: i64) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS reports (
       id TEXT PRIMARY KEY, report_type TEXT NOT NULL,
       period_start TEXT NOT NULL, period_end TEXT NOT NULL,
       source_name TEXT, json TEXT NOT NULL);
     CREATE TABLE IF NOT EXISTS kv (name TEXT PRIMARY KEY, json TEXT NOT NULL);",
    )
    .map_err(err)?;
    if version == 1 {
        read_model::allow_missing_amount(conn)?;
        management::allow_missing_amount(conn)?;
    }
    read_model::initialize(conn)?;
    metric_reports::initialize(conn)?;
    analytics::initialize(conn)?;
    if version == 2 {
        // The previous marker does not certify the new hierarchy indexes.
        conn.execute("DELETE FROM analysis_settings", [])
            .map_err(err)?;
    }
    management::initialize(conn)?;
    import_apply::initialize(conn)?;
    conn.pragma_update(None, "user_version", STORAGE_SCHEMA_VERSION)
        .map_err(err)
}

fn configure_connection(conn: &Connection) -> Result<(), String> {
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .map_err(err)?;
    if !mode.eq_ignore_ascii_case("wal") {
        let mode: String = conn
            .query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
            .map_err(err)?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err("Не удалось включить WAL для SQLite.".into());
        }
    }
    conn.execute_batch("PRAGMA synchronous=FULL; PRAGMA temp_store=FILE; PRAGMA cache_size=-2048; PRAGMA temp.cache_size=-2048;").map_err(err)
}

fn default_settings() -> Value {
    json!({
        "orgNames":["СМУ16","АВТО","ТРАК","ЦЕНТР"],
        "groups":[],
        "catalog":[]
    })
}

fn read_key(conn: &Connection, key: &str) -> Result<Option<String>, String> {
    let mut stmt = conn
        .prepare("SELECT json FROM kv WHERE name=?1")
        .map_err(err)?;
    let mut rows = stmt.query([key]).map_err(err)?;
    match rows.next().map_err(err)? {
        Some(row) => match row.get_ref(0).map_err(err)? {
            rusqlite::types::ValueRef::Text(bytes) | rusqlite::types::ValueRef::Blob(bytes) => {
                String::from_utf8(bytes.to_vec()).map(Some).map_err(err)
            }
            _ => Err("Invalid stored kv JSON type".into()),
        },
        None => Ok(None),
    }
}

fn insert_key(tx: &Transaction<'_>, key: &str, value: &str) -> Result<(), String> {
    tx.execute(
        "INSERT INTO kv(name, json) VALUES(?1, ?2)
         ON CONFLICT(name) DO UPDATE SET json=excluded.json",
        params![key, value],
    )
    .map_err(err)?;
    Ok(())
}

fn write_data(tx: &Transaction<'_>, data: &Value) -> Result<(), String> {
    validate_data(data)?;
    // The legacy full-snapshot writer cannot rebuild wide source-diagnostic
    // links. Refuse the entire transaction instead of silently orphaning days.
    let protected: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM report_source_diagnostic_links)",
            [],
            |row| row.get(0),
        )
        .map_err(err)?;
    if protected {
        return Err("Legacy full-history save cannot preserve shared source diagnostics; use prepared or bounded management operations.".into());
    }
    tx.execute("DELETE FROM reports", []).map_err(err)?;
    let mut stmt = tx
        .prepare(
            "INSERT INTO reports(id, report_type, period_start, period_end, source_name, json)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .map_err(err)?;
    for report in data["reports"].as_array().ok_or("Нет массива отчётов.")? {
        stmt.execute(params![
            report["id"].as_str().ok_or("Отсутствует id.")?,
            report["type"].as_str().ok_or("Отсутствует тип.")?,
            report["start"].as_str().ok_or("Отсутствует начало.")?,
            report["end"].as_str().ok_or("Отсутствует окончание.")?,
            report["desktopSource"].as_str(),
            report.to_string(),
        ])
        .map_err(err)?;
        read_model::index_value(tx, report["id"].as_str().ok_or("Missing id")?, report)?;
    }
    drop(stmt);
    insert_key(tx, "settings", &data["settings"].to_string())?;
    Ok(())
}

// Classic folder reports persist this signature in desktopSignature.
fn file_signature(meta: &fs::Metadata) -> Result<String, String> {
    let millis = |time: Result<std::time::SystemTime, std::io::Error>| {
        time.ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|x| x.as_millis())
            .unwrap_or(0)
    };
    Ok(format!(
        "{}:{}:{}",
        meta.len(),
        millis(meta.modified()),
        millis(meta.created())
    ))
}

fn native_file_signature(meta: &fs::Metadata) -> String {
    let nanos = |time: Result<std::time::SystemTime, std::io::Error>| {
        time.ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|x| x.as_nanos())
            .unwrap_or(0)
    };
    let signature = format!(
        "v1:{}:{}:{}",
        meta.len(),
        nanos(meta.modified()),
        nanos(meta.created())
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!(
            "{signature}:{}:{}:{}:{}",
            meta.dev(),
            meta.ino(),
            meta.ctime(),
            meta.ctime_nsec()
        )
    }
    #[cfg(not(unix))]
    signature
}

pub const EXCEL_BUSY: &str = "Файл Excel занят другой программой.";

pub fn open_checked_folder_excel(
    path: &Path,
    expected_signature: &str,
) -> Result<fs::File, String> {
    let changed = "Файл Excel изменился или недоступен. Обновите список файлов.";
    let matches = |meta: &fs::Metadata| {
        meta.is_file()
            && meta.len() <= analiz_import_core::NATIVE_XLSX_ARCHIVE_LIMIT
            && native_file_signature(meta) == expected_signature
    };
    if !matches(&fs::symlink_metadata(path).map_err(err)?) {
        return Err(changed.into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NONBLOCK avoids blocking if a substituted entry is a FIFO.
        options.custom_flags(0o4000);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT, and share read access only.
        options.custom_flags(0x00200000).share_mode(1);
    }
    let file = options.open(path).map_err(|error| {
        #[cfg(windows)]
        // ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION are transient.
        if matches!(error.raw_os_error(), Some(32 | 33)) {
            return EXCEL_BUSY.into();
        }
        err(error)
    })?;
    let metadata = file.metadata().map_err(err)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(changed.into());
        }
    }
    // Check the actual opened handle. A lexical path or pre-open canonicalize
    // alone cannot catch a substituted link or a redirected parent directory.
    if !matches(&metadata)
        || opened_file_path(&file)? != path
        || !matches(&fs::symlink_metadata(path).map_err(err)?)
    {
        return Err(changed.into());
    }
    Ok(file)
}

#[cfg(target_os = "linux")]
fn opened_file_path(file: &fs::File) -> Result<PathBuf, String> {
    use std::os::fd::AsRawFd;
    fs::read_link(Path::new("/proc/self/fd").join(file.as_raw_fd().to_string())).map_err(err)
}

#[cfg(windows)]
#[repr(C)]
struct HandleInformation {
    attributes: u32,
    times: [u32; 6],
    volume: u32,
    size: [u32; 2],
    links: u32,
    index: [u32; 2],
}

#[cfg(windows)]
fn handle_information(file: &fs::File) -> std::io::Result<HandleInformation> {
    use std::os::windows::io::{AsRawHandle, RawHandle};
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(handle: RawHandle, info: *mut HandleInformation) -> i32;
    }
    let mut info = std::mem::MaybeUninit::<HandleInformation>::uninit();
    // Read the identity of this open file before trusting the archive path.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { info.assume_init() })
}

#[cfg(windows)]
pub fn has_single_local_link(file: &fs::File) -> std::io::Result<bool> {
    let info = handle_information(file)?;
    Ok(info.links == 1 && info.attributes & 0x400 == 0)
}

// A session-local substitution check, never a durable workbook or database ID.
#[derive(PartialEq, Eq)]
pub struct WatchIdentity {
    directory: (u64, u64),
    file: (u64, u64),
}

pub fn watch_identity(file: &fs::File, folder: &Path) -> Result<WatchIdentity, String> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let identity = |handle: &fs::File| {
            let info = handle_information(handle).map_err(err)?;
            if info.index == [0, 0] || info.attributes & 0x400 != 0 {
                return Err("Не удалось проверить привязку файла или папки.".to_owned());
            }
            let index = (u64::from(info.index[0]) << 32) | u64::from(info.index[1]);
            Ok((u64::from(info.volume), index))
        };
        // Read attributes only, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT.
        let directory = fs::OpenOptions::new()
            .access_mode(0)
            .custom_flags(0x02000000 | 0x00200000)
            .open(folder)
            .map_err(err)?;
        Ok(WatchIdentity {
            directory: identity(&directory)?,
            file: identity(file)?,
        })
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let directory = fs::symlink_metadata(folder).map_err(err)?;
        let file = file.metadata().map_err(err)?;
        Ok(WatchIdentity {
            directory: (directory.dev(), directory.ino()),
            file: (file.dev(), file.ino()),
        })
    }
    #[cfg(not(any(windows, unix)))]
    Err("Невозможно проверить привязку файла на этой платформе.".into())
}

#[cfg(windows)]
fn opened_file_path(file: &fs::File) -> Result<PathBuf, String> {
    use std::ffi::{c_void, OsString};
    use std::os::windows::{ffi::OsStringExt, io::AsRawHandle};
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFinalPathNameByHandleW(
            file: *mut c_void,
            path: *mut u16,
            size: u32,
            flags: u32,
        ) -> u32;
    }
    let mut path = vec![0u16; 32768];
    // The handle is valid for this call and the API receives the exact buffer length.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            path.as_mut_ptr(),
            path.len() as u32,
            0,
        )
    } as usize;
    if length == 0 {
        return Err(err(std::io::Error::last_os_error()));
    }
    if length >= path.len() {
        return Err("Excel path is too long.".into());
    }
    Ok(PathBuf::from(OsString::from_wide(&path[..length])))
}

#[cfg(not(any(target_os = "linux", windows)))]
fn opened_file_path(_file: &fs::File) -> Result<PathBuf, String> {
    Err("Проверяемый автоматический импорт недоступен на этой платформе.".into())
}

impl Storage {
    pub fn new(root: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&root).map_err(err)?;
        let local_connections = analysis_connection::for_database(&root)?;
        Ok(Self {
            root,
            gate: Mutex::new(()),
            startup_cursor: Mutex::new(None),
            local_connections,
            folder_import: Arc::new(Mutex::new(None)),
            folder_import_serial: AtomicU64::new(0),
            parts_checkout: false,
            #[cfg(windows)]
            verified_preset_binding: None,
            publishing_v2_records: false,
            personal_parts_read_only: false,
        })
    }

    fn new_personal(root: PathBuf) -> Result<Self, String> {
        use rusqlite::OpenFlags;

        let mut store = Self::new(root)?;
        let path = store.db_path();
        if fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_file())
            && check_local_cache(&store.root).is_ok()
        {
            // Inspect an existing local file without CREATE. Leave ordinary
            // initialization and storage errors to the existing legacy open.
            store.personal_parts_read_only = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
            )
            .and_then(|conn| {
                conn.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            })
            .is_ok_and(|version| version == report_parts::PARTS_SCHEMA_VERSION);
        }
        Ok(store)
    }

    // Only a verified private checkout may use the shared parts writer.
    fn mark_parts_checkout(&mut self) -> Result<(), String> {
        self.ensure_personal_writable()?;
        self.parts_checkout = true;
        Ok(())
    }

    fn ensure_personal_writable(&self) -> Result<(), String> {
        if self.personal_parts_read_only {
            return Err("Личная база F-32 открыта только для чтения.".into());
        }
        Ok(())
    }

    fn db_path(&self) -> PathBuf {
        self.root.join("reports.sqlite3")
    }

    fn connect(&self) -> Result<Connection, String> {
        let mut conn = self.connect_initialized()?;
        if !self.personal_parts_read_only {
            self.local_connections
                .migrate_once(|| self.migrate_legacy(&mut conn))?;
        }
        Ok(conn)
    }

    fn check_schema_version(&self, conn: &Connection) -> Result<(), String> {
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(err)?;
        if self.parts_checkout || self.personal_parts_read_only {
            if version != report_parts::PARTS_SCHEMA_VERSION {
                return Err("Некорректная схема рабочей копии F-32.".into());
            }
        } else if version > STORAGE_SCHEMA_VERSION {
            return Err("Версия схемы SQLite новее поддерживаемой программой.".into());
        }
        Ok(())
    }

    fn connect_initialized(&self) -> Result<Connection, String> {
        if self.personal_parts_read_only {
            let conn = Connection::open_with_flags(
                self.db_path(),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
            )
            .map_err(err)?;
            self.check_schema_version(&conn)?;
            return Ok(conn);
        }
        if !self.parts_checkout {
            return new_connection(&self.db_path());
        }
        // Only a verified private shared checkout can enter this branch.
        // Local preferences and derived indexes still use the usual SQLite paths.
        let conn = Connection::open_with_flags(
            self.db_path(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        )
        .map_err(err)?;
        self.check_schema_version(&conn)?;
        configure_connection(&conn)?;
        conn.pragma_update(None, "foreign_keys", true)
            .map_err(err)?;
        Ok(conn)
    }

    fn migrate_legacy(&self, conn: &mut Connection) -> Result<(), String> {
        if read_key(conn, "migration_v1")?.is_some() {
            return Ok(());
        }
        // Copy the old Electron files only once; do not rename, delete or mutate them.
        let old_data = self.root.join("reports.json");
        let old_config = self.root.join("desktop-config.json");
        let reports_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM reports", [], |r| r.get(0))
            .map_err(err)?;
        let data: Option<Value> = if reports_count == 0 && old_data.exists() {
            let bytes = fs::read(&old_data).map_err(err)?;
            if bytes.len() > MAX_PAYLOAD_BYTES {
                return Err("Прежняя база JSON слишком велика для миграции.".into());
            }
            let parsed: Value = serde_json::from_slice(&bytes).map_err(err)?;
            validate_data(&parsed)?;
            Some(parsed)
        } else {
            None
        };
        let config: Option<Config> = if old_config.exists() && read_key(conn, "config")?.is_none() {
            let text = fs::read_to_string(&old_config).map_err(err)?;
            let parsed: Config = serde_json::from_str(&text).map_err(err)?;
            if parsed.version != 1 {
                return Err("Неизвестная версия прежней конфигурации.".into());
            }
            for (name, rule) in &parsed.rules {
                if !safe_excel_name(name) {
                    return Err("Небезопасное имя файла в прежней конфигурации.".into());
                }
                rule.validate()?;
            }
            Some(parsed)
        } else {
            None
        };
        let tx = conn.transaction().map_err(err)?;
        if let Some(data) = data {
            write_data(&tx, &data)?;
        }
        if let Some(config) = config {
            insert_key(&tx, "config", &serde_json::to_string(&config).map_err(err)?)?;
        }
        insert_key(&tx, "migration_v1", "\"complete\"")?;
        tx.commit().map_err(err)?;
        Ok(())
    }

    pub fn load(&self) -> Result<Value, String> {
        let _guard = self.gate.lock().map_err(err)?;
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT json FROM reports ORDER BY period_start,id")
            .map_err(err)?;
        let mut rows = stmt.query([]).map_err(err)?;
        let mut reports = Vec::new();
        while let Some(row) = rows.next().map_err(err)? {
            let raw = row.get_ref(0).map_err(err)?;
            let bytes = match raw {
                rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) => b,
                _ => return Err("Invalid stored report JSON type.".into()),
            };
            reports.push(serde_json::from_slice::<Value>(bytes).map_err(err)?);
        }
        let settings = match read_key(&conn, "settings")? {
            Some(text) => serde_json::from_str::<Value>(&text).map_err(err)?,
            None => default_settings(),
        };
        Ok(json!({ "reports":reports, "settings":settings }))
    }

    pub fn save(&self, data: Value) -> Result<Value, String> {
        validate_data(&data)?;
        let _guard = self.gate.lock().map_err(err)?;
        let mut conn = self.connect()?;
        let tx = conn.transaction().map_err(err)?;
        write_data(&tx, &data)?;
        tx.commit().map_err(err)?;
        Ok(json!({ "ok":true,"dataFile":self.db_path() }))
    }

    fn config(&self, conn: &Connection) -> Result<Config, String> {
        match read_key(conn, "config")? {
            Some(text) => {
                let config: Config = serde_json::from_str(&text).map_err(err)?;
                if config.version != 1 {
                    return Err("Неизвестная версия конфигурации.".into());
                }
                Ok(config)
            }
            None => Ok(Config::default()),
        }
    }

    pub fn info(&self) -> Result<Value, String> {
        let _guard = self.gate.lock().map_err(err)?;
        let conn = self.connect()?;
        let config = self.config(&conn)?;
        Ok(json!({
            "folder":config.folder,
            "rules":config.rules,
            "dataFile":self.db_path(),
            "configFile":self.db_path()
        }))
    }

    pub fn set_folder(&self, folder: String) -> Result<Value, String> {
        let resolved = fs::canonicalize(&folder).map_err(err)?;
        if !resolved.is_dir() {
            return Err("Выбранный путь не является папкой.".into());
        }
        let _guard = self.gate.lock().map_err(err)?;
        let mut conn = self.connect()?;
        let mut config = self.config(&conn)?;
        let new_folder = resolved.to_string_lossy().to_string();
        if config.folder.as_deref() != Some(&new_folder) {
            config.rules.clear();
        }
        config.folder = Some(new_folder.clone());
        let tx = conn.transaction().map_err(err)?;
        insert_key(&tx, "config", &serde_json::to_string(&config).map_err(err)?)?;
        tx.commit().map_err(err)?;
        Ok(json!({
            "folder":new_folder, "rules":config.rules,
            "dataFile":self.db_path(),"configFile":self.db_path()
        }))
    }

    pub fn set_rule(&self, name: String, rule: Rule) -> Result<Rule, String> {
        if !safe_excel_name(&name) {
            return Err("Некорректное имя файла XLSX.".into());
        }
        rule.validate()?;
        let _guard = self.gate.lock().map_err(err)?;
        let mut conn = self.connect()?;
        let mut config = self.config(&conn)?;
        if config.folder.is_none() {
            return Err("Сначала выберите папку Excel.".into());
        }
        config.rules.insert(name, rule.clone());
        let tx = conn.transaction().map_err(err)?;
        insert_key(&tx, "config", &serde_json::to_string(&config).map_err(err)?)?;
        tx.commit().map_err(err)?;
        Ok(rule)
    }

    /// Update an Excel import rule only for the exact folder, file metadata
    /// and database revision presented to the SQL-only frontend.
    /// This edits config metadata, NEVER imports XLSX bytes or report rows.
    pub fn set_rule_checked(
        &self,
        name: String,
        rule: Rule,
        expected_revision: i64,
        expected_folder: String,
        expected_signature: String,
    ) -> Result<i64, String> {
        if !safe_excel_name(&name) {
            return Err("Некорректное имя файла XLSX.".into());
        }
        rule.validate()?;
        if expected_folder.is_empty()
            || expected_folder.len() > 32767
            || expected_signature.is_empty()
            || expected_signature.len() > 256
        {
            return Err("Некорректные данные исходной папки или XLSX.".into());
        }
        let _guard = self.gate.lock().map_err(err)?;
        let mut conn = self.connect()?;
        let mut config = self.config(&conn)?;
        let folder = config
            .folder
            .as_deref()
            .ok_or("Сначала выберите папку Excel.")?;
        if folder != expected_folder {
            return Err("Папка Excel изменилась. Обновите список файлов.".into());
        }
        let path = Path::new(folder).join(&name);
        let meta = fs::symlink_metadata(&path).map_err(err)?;
        if !meta.file_type().is_file()
            || meta.len() > analiz_import_core::NATIVE_XLSX_ARCHIVE_LIMIT
            || native_file_signature(&meta) != expected_signature
        {
            return Err("Файл Excel изменился или недоступен. Обновите список файлов.".into());
        }
        let tx = conn.transaction().map_err(err)?;
        read_model::check_revision(&tx, expected_revision)?;
        config.rules.insert(name, rule);
        insert_key(&tx, "config", &serde_json::to_string(&config).map_err(err)?)?;
        tx.commit().map_err(err)?;
        read_model::revision(&conn)
    }

    pub(super) fn folder_import_cancellation(&self) -> FolderImportCancellation {
        FolderImportCancellation(Arc::clone(&self.folder_import))
    }

    pub(super) fn inherit_folder_import(&mut self, source: &Self) {
        self.folder_import = Arc::clone(&source.folder_import);
        self.folder_import_serial.store(
            source.folder_import_serial.load(Ordering::SeqCst),
            Ordering::SeqCst,
        );
    }

    pub fn with_folder_import<T>(
        &self,
        owner: &str,
        request: &FolderImportRequest,
        action: impl FnOnce(&ImportJob) -> Result<T, String>,
    ) -> Result<T, String> {
        self.begin_folder_import(owner, request)?.run(action)
    }

    pub fn set_folder_import_session(
        &self,
        owner: &str,
        enabled: bool,
    ) -> Result<Option<String>, String> {
        if enabled {
            self.ensure_personal_writable()?;
        }
        if enabled && self.parts_checkout {
            return Err(
                "Автоимпорт недоступен для общей базы с источниками. Загрузите Excel вручную."
                    .into(),
            );
        }
        let mut session = self.folder_import.lock().map_err(err)?;
        if session
            .as_ref()
            .is_some_and(|current| current.owner != owner)
        {
            return Err("Auto import is controlled by another window.".into());
        }
        cancel_folder_import(&mut session);
        if !enabled {
            return Ok(None);
        }
        let token = self
            .folder_import_serial
            .fetch_add(1, Ordering::Relaxed)
            .to_string();
        *session = Some(FolderImportSession {
            token: token.clone(),
            owner: owner.into(),
            active: None,
        });
        Ok(Some(token))
    }

    fn begin_folder_import(
        &self,
        owner: &str,
        request: &FolderImportRequest,
    ) -> Result<FolderImportOperation<'_>, String> {
        if !safe_excel_name(&request.name)
            || request.folder.is_empty()
            || request.folder.len() > 32767
            || request.revision < 0
            || request.signature.is_empty()
            || request.signature.len() > 256
        {
            return Err("Некорректные данные исходной папки или XLSX.".into());
        }
        let mut session = self.folder_import.lock().map_err(err)?;
        let session = session
            .as_mut()
            .filter(|s| s.owner == owner && s.token == request.session)
            .ok_or("Автоматический импорт выключен.")?;
        if session.active.is_some() {
            return Err("Автоматический импорт уже выполняется.".into());
        }
        let path = Path::new(&request.folder).join(&request.name);
        let signature = request.signature.clone();
        let job = Arc::new(ImportJob::for_checked_source(move || {
            open_checked_folder_excel(&path, &signature).map(|_| ())
        }));
        session.active = Some(job.clone());
        Ok(FolderImportOperation {
            sessions: &self.folder_import,
            job,
        })
    }

    pub fn checked_folder_import(
        &self,
        request: &FolderImportRequest,
    ) -> Result<(Rule, PathBuf, fs::File), String> {
        let _guard = self.gate.lock().map_err(err)?;
        let conn = self.connect()?;
        let tx = conn.unchecked_transaction().map_err(err)?;
        read_model::check_revision(&tx, request.revision)?;
        let config = self.config(&tx)?;
        if config.folder.as_deref() != Some(&request.folder) {
            return Err("Папка Excel изменилась. Обновите список файлов.".into());
        }
        let rule = config
            .rules
            .get(&request.name)
            .ok_or("Для файла Excel нет сохранённого правила.")?;
        rule.validate()?;
        let path = Path::new(&request.folder).join(&request.name);
        let handle = open_checked_folder_excel(&path, &request.signature)?;
        Ok((rule.clone(), path, handle))
    }

    pub fn folder_import_organizations(&self, revision: i64) -> Result<[String; 4], String> {
        let indexed: bool = {
            let _guard = self.gate.lock().map_err(err)?;
            let conn = self.connect()?;
            let tx = conn.unchecked_transaction().map_err(err)?;
            read_model::check_revision(&tx, revision)?;
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM management_settings)",
                [],
                |r| r.get(0),
            )
            .map_err(err)?
        };
        if !indexed {
            self.management_index_settings(revision, &ManagementJob::new())?;
        }
        self.management_bootstrap(revision)?
            .org_names
            .try_into()
            .map_err(|_| "Для Excel требуются четыре организации.".into())
    }

    /// Resolve only the book selected by the user. The connected folder can be offline.
    pub fn import_folder_context(&self, source: &Path) -> Result<Option<Value>, String> {
        let (config, revision) = self.excel_listing_source()?;
        Self::resolve_excel_context(source, config, revision)
    }

    fn resolve_excel_context(
        source: &Path,
        config: Config,
        revision: i64,
    ) -> Result<Option<Value>, String> {
        if !source.is_absolute()
            || !source
                .extension()
                .and_then(|v| v.to_str())
                .is_some_and(|v| v.eq_ignore_ascii_case("xlsx"))
        {
            return Err("Выберите файл XLSX с полным путём.".into());
        }
        let Some(folder) = config.folder else {
            return Ok(None);
        };

        let meta = fs::symlink_metadata(source).map_err(err)?;
        if !meta.is_file() {
            return Ok(None);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Ok(None);
            }
        }
        // set_folder stores the OS canonical name. Resolve the picker result in
        // the same way, preserving case-sensitive directories and UNC paths.
        let path = fs::canonicalize(source).map_err(err)?;
        if path.parent() != Some(Path::new(&folder)) {
            return Ok(None);
        }
        let Some(name) = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| safe_excel_name(s))
        else {
            return Ok(None);
        };
        let signature = native_file_signature(&meta);
        Ok(Some(
            json!({"folder":folder,"revision":revision,"name":name,
            "nativeSignature":signature,"rule":config.rules.get(name)}),
        ))
    }

    pub fn list_excel(&self) -> Result<Value, String> {
        let (config, revision) = self.excel_listing_source()?;
        Self::scan_excel_listing(config, revision)
    }

    fn excel_listing_source(&self) -> Result<(Config, i64), String> {
        let _guard = self.gate.lock().map_err(err)?;
        let conn = self.connect()?;
        // The configuration and revision must describe the same snapshot.
        let snapshot = conn.unchecked_transaction().map_err(err)?;
        let config = self.config(&snapshot)?;
        let current_revision = read_model::revision(&snapshot)?;
        snapshot.commit().map_err(err)?;
        Ok((config, current_revision))
    }

    fn scan_excel_listing(config: Config, current_revision: i64) -> Result<Value, String> {
        let mut files = Vec::new();
        if let Some(ref folder) = config.folder {
            for entry in fs::read_dir(folder).map_err(err)? {
                let entry = entry.map_err(err)?;
                if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                    continue;
                }
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if !safe_excel_name(&name) {
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if !meta.is_file() {
                    continue;
                }
                files.push(ExcelFile {
                    name,
                    size: meta.len(),
                    signature: file_signature(&meta)?,
                    native_signature: native_file_signature(&meta),
                    too_large: meta.len() > MAX_EXCEL_BYTES,
                    native_too_large: meta.len() > analiz_import_core::NATIVE_XLSX_ARCHIVE_LIMIT,
                });
            }
            files.sort_by_key(|a| a.name.to_lowercase());
        }
        serde_json::to_value(Listing {
            folder: config.folder,
            revision: current_revision,
            files,
            rules: config.rules,
        })
        .map_err(err)
    }

    fn source_path(&self, conn: &Connection, name: &str) -> Result<PathBuf, String> {
        if !safe_excel_name(name) {
            return Err("Небезопасное имя XLSX.".into());
        }
        let config = self.config(conn)?;
        let folder = config.folder.ok_or("Сначала выберите папку Excel.")?;
        Ok(Path::new(&folder).join(name))
    }

    pub fn read_excel(&self, name: String) -> Result<ReadExcel, String> {
        let _guard = self.gate.lock().map_err(err)?;
        let conn = self.connect()?;
        let filename = self.source_path(&conn, &name)?;
        let before = fs::symlink_metadata(&filename).map_err(err)?;
        if !before.file_type().is_file() {
            return Err("Разрешён только обычный XLSX-файл.".into());
        }
        if before.len() > MAX_EXCEL_BYTES {
            return Err("Excel превышает 30 МБ.".into());
        }
        let bytes = fs::read(&filename).map_err(err)?;
        let after = fs::symlink_metadata(&filename).map_err(err)?;
        let signature = file_signature(&after)?;
        if !after.file_type().is_file()
            || file_signature(&before)? != signature
            || bytes.len() as u64 != after.len()
        {
            return Err("Excel менялся при чтении: повторите после копирования.".into());
        }
        let sha256 = format!("{:x}", Sha256::digest(&bytes));
        Ok(ReadExcel {
            bytes,
            signature,
            sha256,
        })
    }

    pub fn check_excel(&self, name: String, signature: String) -> bool {
        let Ok(_guard) = self.gate.lock() else {
            return false;
        };
        let Ok(conn) = self.connect() else {
            return false;
        };
        let Ok(filename) = self.source_path(&conn, &name) else {
            return false;
        };
        let Ok(meta) = fs::symlink_metadata(filename) else {
            return false;
        };
        meta.file_type().is_file() && file_signature(&meta).is_ok_and(|s| s == signature)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
#[path = "database/tests/storage_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "database/tests/read_model_tests.rs"]
mod read_model_tests;

#[cfg(test)]
#[path = "import/import_apply_tests.rs"]
mod import_apply_tests;

#[cfg(test)]
#[path = "analytics/tests/analytics_tests.rs"]
mod analytics_tests;
#[cfg(test)]
#[path = "import/import_wide_apply_tests.rs"]
mod import_wide_apply_tests;
#[cfg(test)]
#[path = "management/management_tests.rs"]
mod management_tests;
