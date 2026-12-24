//! Manual workbook review and publication for an activated shared F-32 folder.
use super::super::{read_model, recovery};
use super::*;
use analiz_import_core::{
    LegacyOptions, Limits, PreparedImport, QualityCounts, StageArea, WideOptions,
};
use rusqlite::Connection;
use rusqlite::Transaction;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    sync::{atomic::AtomicBool, Arc},
};

#[path = "personal_parts_import.rs"]
mod personal_parts_import;

// Match the limit enforced by verification of the serialized snapshot.
struct QualityJson(Vec<u8>);

impl Write for QualityJson {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > report_parts::MAX_PART_QUALITY_BYTES - self.0.len() {
            return Err(std::io::Error::other(
                "Слишком большой список замечаний к дневному отчёту.",
            ));
        }
        self.0.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct WorkbookInput<'a> {
    pub workspace: &'a str,
    pub source: &'a str,
    pub options: &'a PartsWorkbook,
    pub source_id: &'a str,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PartsWorkbook {
    Legacy { options: LegacyOptions },
    Wide { options: WideOptions },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartsImportConfirmation {
    pub replace_part: bool,
    pub accept_other_source: bool,
    pub accept_quality: bool,
    #[serde(default)]
    pub accept_updated_clients: bool,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LegacyReplacementChoice {
    WithoutBackup,
    WithBackup { destination: String },
}

#[derive(Clone, Copy)]
pub enum PersonalLegacyReplacement<'a> {
    None,
    Preview,
    Apply(&'a LegacyReplacementChoice),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyReplacementReview {
    pub report_id: String,
    pub day: String,
    pub previous_amount: Option<f64>,
    pub active_amount: Option<f64>,
    pub missing_source: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncompletePreviewAmount {
    pub known_amount: Option<f64>,
}

fn incomplete_amount(full: Option<f64>, known: Option<f64>) -> Option<IncompletePreviewAmount> {
    full.is_none().then_some(IncompletePreviewAmount {
        known_amount: known.filter(|amount| amount.is_finite()),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartsDayReview {
    pub day: String,
    pub replaces: bool,
    pub previous_amount: Option<f64>,
    pub source_amount: Option<f64>,
    pub combined_amount: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_incomplete_amount: Option<IncompletePreviewAmount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_incomplete_amount: Option<IncompletePreviewAmount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub combined_incomplete_amount: Option<IncompletePreviewAmount>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartsJointDay {
    pub manual_columns: bool,
    pub matching_file_or_data: bool,
    pub replaces: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartsImportReview {
    // Native session guard only. Never send these fingerprints to the UI or wire.
    #[serde(skip)]
    pub watch_layout: std::collections::BTreeSet<[u8; 32]>,
    pub requires_updated_clients: bool,
    pub review_token: String,
    pub revision: i64,
    pub source: PartsSource,
    pub source_name: String,
    pub report_count: u64,
    pub changed_count: u64,
    pub replacement_count: u64,
    pub other_source_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other_source: Option<PartsSource>,
    pub joint_days: BTreeMap<String, PartsJointDay>,
    pub quality: QualityCounts,
    pub sample_days: Vec<PartsDayReview>,
    // Replacement day -> organization -> work -> [previous rows, remaining rows].
    pub work_reductions: BTreeMap<String, BTreeMap<String, BTreeMap<String, [u64; 2]>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy_replacement: Option<LegacyReplacementReview>,
    // Presentation metadata stays outside the legacy replacement token payload.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy_previous_incomplete_amount: Option<IncompletePreviewAmount>,
}

// Exact labels within one day and one source. Counts are row multiplicities,
// independent of the quantities and amounts in those rows.
type WorkCounts = BTreeMap<String, BTreeMap<String, [u64; 2]>>;

const REDUCTIONS_TOO_LARGE: &str = "Слишком много данных для полного списка изменений работ. Сохранение остановлено. Проверьте меньше дней за один раз.";
const MAX_REDUCTION_BYTES: usize = 4 * 1024 * 1024;

// Account for JSON escaping without building a second copy of the response.
struct ReductionBudget(usize);

impl Write for ReductionBudget {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.checked_sub(bytes.len())
            .ok_or_else(|| std::io::Error::other(REDUCTIONS_TOO_LARGE))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn previous_work_counts(
    conn: &Connection,
    day: &str,
    source: &str,
    cancel: &AtomicBool,
) -> Result<Option<WorkCounts>, String> {
    let mut counts = WorkCounts::new();
    // Bound scratch space to one source-day. Defer an overflow error until we
    // know this is a replacement, so a large unchanged repeat remains a no-op.
    let mut remaining = 16 * 1024 * 1024usize;
    let mut statement = conn
        .prepare_cached(
            "SELECT organization, work, count(*) FROM daily_report_part_rows
             WHERE day=?1 AND source_id=?2 GROUP BY organization, work",
        )
        .map_err(err)?;
    let mut rows = statement.query([day, source]).map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        super::super::ensure_import_active(cancel)?;
        let org: String = row.get(0).map_err(err)?;
        let work: String = row.get(1).map_err(err)?;
        let Some(left) = remaining.checked_sub(org.len() + work.len() + 64) else {
            return Ok(None);
        };
        remaining = left;
        counts
            .entry(org)
            .or_default()
            .insert(work, [row.get(2).map_err(err)?, 0]);
    }
    Ok(Some(counts))
}

fn reduced_works(
    conn: &Connection,
    day: &str,
    source: &str,
    cancel: &AtomicBool,
    mut counts: WorkCounts,
    budget: &mut ReductionBudget,
) -> Result<WorkCounts, String> {
    // Read the staged result once. The workbook visitor can run multiple times.
    let mut statement = conn
        .prepare_cached(
            "SELECT organization, work FROM daily_report_part_rows WHERE day=?1 AND source_id=?2",
        )
        .map_err(err)?;
    let mut rows = statement.query([day, source]).map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        super::super::ensure_import_active(cancel)?;
        let org = row.get_ref(0).map_err(err)?.as_str().map_err(err)?;
        let work = row.get_ref(1).map_err(err)?.as_str().map_err(err)?;
        if let Some(pair) = counts.get_mut(org).and_then(|works| works.get_mut(work)) {
            pair[1] += 1;
        }
    }
    counts.retain(|_, works| {
        works.retain(|_, pair| pair[0] > pair[1]);
        !works.is_empty()
    });
    // Include even a replacement with no losses. Missing days must never
    // be interpreted by the renderer as a complete, empty comparison.
    budget.0 = budget.0.checked_sub(day.len() + 4).ok_or(REDUCTIONS_TOO_LARGE)?;
    serde_json::to_writer(budget, &counts).map_err(err)?;
    Ok(counts)
}

fn replacement_review(
    conn: &Connection,
    day: &str,
    selected_id: &str,
) -> Result<(LegacyReplacementReview, Option<IncompletePreviewAmount>), String> {
    let mut rows = conn.prepare(
        "SELECT id, EXISTS(SELECT 1 FROM report_source_diagnostic_links l WHERE l.anchor_id=r.id OR l.report_id=r.id)
            OR json_type(CAST(r.json AS TEXT),'$.sourceDiagnosticsReport') IS NOT NULL
            OR json_type(CAST(r.json AS TEXT),'$.sourceDiagnostics') IS NOT NULL
            OR json_type(CAST(r.json AS TEXT),'$.sourceIssues') IS NOT NULL
            OR EXISTS(SELECT 1 FROM reports other WHERE other.id<>r.id
                AND json_extract(CAST(other.json AS TEXT),'$.sourceDiagnosticsReport')=r.id)
         FROM reports r WHERE report_type='day' AND period_start=?1 AND period_end=?1
           AND NOT EXISTS(SELECT 1 FROM composed_report_days WHERE day=?1) LIMIT 2",
    ).map_err(err)?;
    let reports = rows
        .query_map([day], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
        })
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    let [(report_id, linked)] = reports.as_slice() else {
        return Err(
            "Замена возможна только для одного существующего отчёта без источника за эту дату."
                .into(),
        );
    };
    if *linked {
        return Err("Прежний отчёт связан с общими замечаниями Excel. Замена остановлена, чтобы сохранить замечания других дней.".into());
    }
    read_model::index_raw_report_in(conn, report_id, || {})?;
    let (previous_amount, known): (Option<f64>, Option<f64>) = conn.query_row(
        "SELECT CASE WHEN count(*)=0 THEN 0.0 WHEN count(amount)=count(*) THEN sum(amount) END, sum(amount)
         FROM report_rows WHERE report_id=?1", [report_id], |r| Ok((r.get(0)?, r.get(1)?)),
    ).map_err(err)?;
    let previous_amount = previous_amount.filter(|value| value.is_finite());
    let missing_source = conn
        .query_row(
            "SELECT name FROM report_data_sources WHERE id<>?1",
            [selected_id],
            |r| r.get(0),
        )
        .map_err(err)?;
    Ok((
        LegacyReplacementReview {
            report_id: report_id.clone(),
            day: day.into(),
            previous_amount,
            active_amount: None,
            missing_source,
        },
        incomplete_amount(previous_amount, known),
    ))
}

fn report_digest(
    conn: &Connection,
    replacement: &LegacyReplacementReview,
) -> Result<[u8; 32], String> {
    let rowid = conn.query_row(
        "SELECT rowid FROM reports WHERE id=?1 AND report_type='day' AND period_start=?2 AND period_end=?2",
        rusqlite::params![replacement.report_id, replacement.day], |row| row.get(0),
    ).map_err(err)?;
    let mut blob = conn
        .blob_open("main", "reports", "json", rowid, true)
        .map_err(err)?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 8192];
    loop {
        let bytes = blob.read(&mut buffer).map_err(err)?;
        if bytes == 0 {
            return Ok(digest.finalize().into());
        }
        digest.update(&buffer[..bytes]);
    }
}

fn with_workbook<T>(
    area: &StageArea,
    source: &str,
    options: &PartsWorkbook,
    cancel: Arc<AtomicBool>,
    action: impl FnOnce(&PreparedImport<'_>, &[u8], &AtomicBool) -> Result<T, String>,
) -> Result<T, String> {
    let path = Path::new(source);
    validate_book_path(path, source, options)?;
    let stage = area.ingest(path, Limits::default(), &cancel, |_| {}).map_err(err)?;
    let prepared = convert_book(stage, options, &cancel)?;
    action(&prepared, &options_key(options)?, &cancel)
}

fn validate_book_path(path: &Path, source: &str, options: &PartsWorkbook) -> Result<(), String> {
    if source.len() > 32767
        || !path.is_absolute()
        || !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("xlsx"))
    {
        return Err("Выберите файл .xlsx с абсолютным путём.".into());
    }
    let kind = match options {
        PartsWorkbook::Legacy { options } => &options.kind,
        PartsWorkbook::Wide { options } => &options.kind,
    };
    if kind != "day" {
        return Err("Для источника F-32 можно выбрать только дневные отчёты.".into());
    }
    Ok(())
}

fn options_key(options: &PartsWorkbook) -> Result<Vec<u8>, String> {
    match options {
        PartsWorkbook::Legacy { options } => serde_json::to_vec(&("legacy", options)),
        PartsWorkbook::Wide { options } => serde_json::to_vec(&("wide", options)),
    }.map_err(err)
}

fn convert_book<'a>(mut stage: analiz_import_core::Stage<'a>, options: &PartsWorkbook,
    cancel: &Arc<AtomicBool>) -> Result<PreparedImport<'a>, String> {
    stage.retain_amount_without_quantity();
    match options {
        PartsWorkbook::Legacy { options } => stage.convert_legacy(options, cancel, |_| {}).map_err(err)?,
        PartsWorkbook::Wide { options } => stage.convert_wide(options, cancel.clone(), |_| {}).map_err(err)?,
    };
    stage.prepare(cancel, |_| {}).map_err(err)
}

fn part_amount(
    conn: &Connection,
    day: &str,
    source_id: &str,
) -> Result<(Option<f64>, Option<IncompletePreviewAmount>), String> {
    let (full, known) = conn
        .query_row(
            "SELECT CASE WHEN count(*)=count(amount) THEN total(amount) END, sum(amount)
         FROM daily_report_part_rows WHERE day=?1 AND source_id=?2",
            [day, source_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(err)?;
    Ok((full, incomplete_amount(full, known)))
}

struct WorkbookReview<'a> {
    workspace: &'a str,
    source: &'a str,
    selected_id: &'a str,
    options: &'a PartsWorkbook,
    replace_legacy: bool,
}

enum WorkbookTarget<'a> {
    Shared(&'a Checkout, &'a mut Connection),
    Incremental(&'a Checkout, &'a Transaction<'a>),
    Personal(&'a Path, &'a Transaction<'a>),
}

impl WorkbookTarget<'_> {
    fn connection(&self) -> &Connection {
        match self {
            Self::Shared(_, conn) => conn,
            Self::Personal(_, tx) | Self::Incremental(_, tx) => tx,
        }
    }

    fn apply_day(
        &mut self,
        revision: i64,
        part: &DayPart<'_>,
        issues: &str,
        replace_id: Option<&str>,
        rows: impl Fn(&mut dyn FnMut(PartRow<'_>) -> Result<(), String>) -> Result<(), String>,
    ) -> Result<PartChange, String> {
        match self {
            Self::Shared(_, conn) => report_parts::apply_day_part_with_rows(
                conn,
                revision,
                part,
                true,
                Some(issues),
                replace_id,
                rows,
            ),
            Self::Incremental(_, tx) => report_parts::apply_checked_part(
                tx, part, true, Some(issues), replace_id, true, rows,
            ),
            Self::Personal(_, tx) => report_parts::apply_day_part_in_transaction(
                tx,
                part,
                true,
                Some(issues),
                replace_id,
                rows,
            ),
        }
    }
}

fn work_refusal(code: &str) -> &'static str {
    match code {
        "work-path" => "Название работы похоже на путь или имя файла. Проверьте указанную ячейку.",
        "work-link" => "В названии работы обнаружены признаки ссылки. Проверьте указанную ячейку.",
        "work-secret" => "Возможны закрытые данные в названии работы. Проверьте ячейку, не пересылая её содержимое.",
        "work-control" => "Недопустимый управляющий символ в названии работы. Проверьте указанную ячейку.",
        "work-length" => "Название работы превышает лимит 64 КиБ с учётом кодирования. Проверьте указанную ячейку.",
        _ => "Проверьте название работы в указанной ячейке.",
    }
}

impl WorkbookReview<'_> {
    fn inspect(
        &self,
        mut target: WorkbookTarget<'_>,
        prepared: &PreparedImport<'_>,
        options_key: &[u8],
        expected: Option<(&str, &PartsImportConfirmation)>,
        cancel: &AtomicBool,
        reason: &mut &'static str,
    ) -> Result<PartsImportReview, String> {
        *reason = "review";
        let incremental = matches!(target, WorkbookTarget::Incremental(..));
        let preflight = expected.is_none() && incremental;
        let conn = target.connection();
        let revision = super::super::read_model::revision(conn)?;
        let source = conn
            .query_row(
                "SELECT id,name FROM report_data_sources WHERE id=?1",
                [self.selected_id],
                |row| {
                    Ok(PartsSource {
                        id: row.get(0)?,
                        name: row.get(1)?,
                    })
                },
            )
            .map_err(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => {
                    "Выбранный источник F-32 отсутствует.".into()
                }
                _ => err(error),
            })?;
        let mut hash = Sha256::new();
        match &target {
            WorkbookTarget::Shared(checkout, _) | WorkbookTarget::Incremental(checkout, _) => {
                hash.update(b"f32-manual-workbook-review-v1\0");
                serde_json::to_writer(
                    &mut hash,
                    &(
                        self.workspace,
                        checkout.snapshot.generation(),
                        checkout.snapshot.verified_digest(),
                        revision,
                        &source.id,
                        self.source,
                        prepared.source_hash(),
                        options_key,
                        self.replace_legacy,
                    ),
                )
                .map_err(err)?;
            }
            WorkbookTarget::Personal(profile, _) => {
                hash.update(b"f32-personal-workbook-review-v1\0");
                serde_json::to_writer(
                    &mut hash,
                    &(
                        self.workspace,
                        profile.as_os_str().as_encoded_bytes(),
                        revision,
                        &source.id,
                        self.source,
                        prepared.source_hash(),
                        options_key,
                        self.replace_legacy,
                    ),
                )
                .map_err(err)?;
            }
        }
        let base_token = format!("{:x}", hash.finalize());
        if expected.is_some_and(|(token, _)| !token.starts_with(&base_token)) {
            *reason = "stale";
            return Err(
                "Файл, параметры, источник или ревизия изменились. Повторите предпросмотр.".into(),
            );
        }
        let mut review = PartsImportReview {
            watch_layout: Default::default(),
            requires_updated_clients: false,
            review_token: String::new(),
            revision,
            source,
            source_name: prepared.source_name().to_owned(),
            report_count: prepared.report_count(),
            changed_count: 0,
            replacement_count: 0,
            other_source_count: 0,
            other_source: None,
            joint_days: BTreeMap::new(),
            quality: prepared.quality().clone(),
            sample_days: Vec::new(),
            work_reductions: BTreeMap::new(),
            legacy_replacement: None,
            legacy_previous_incomplete_amount: None,
        };
        if review.report_count == 0 {
            return Err("В файле нет дневных отчётов.".into());
        }
        if self.replace_legacy && review.report_count != 1 {
            return Err("Для замены выберите Excel только за один конфликтный день.".into());
        }
        let mut file_hash = [0; 32];
        let sha = prepared.source_hash();
        if sha.len() != 64 || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("Некорректная контрольная сумма Excel.".into());
        }
        for (index, byte) in file_hash.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&sha[2 * index..2 * index + 2], 16).map_err(err)?;
        }
        let mut after = 0;
        let mut contents = Sha256::new();
        serde_json::to_writer(
            &mut contents,
            &(prepared.quality(), prepared.source_diagnostics()),
        )
        .map_err(err)?;
        let mut reduction_budget = ReductionBudget(MAX_REDUCTION_BYTES - 2);
        while let Some(report) = prepared.next_report(after).map_err(err)? {
            super::super::ensure_import_active(cancel)?;
            let conn = target.connection();
            after = report.ordinal;
            if report.kind != "day" || report.start != report.end {
                return Err("F-32 принимает только отчёты за отдельные дни.".into());
            }
            let day = report.start.as_str();
            if self.replace_legacy {
                let (legacy, incomplete) = replacement_review(conn, day, self.selected_id)?;
                if matches!(target, WorkbookTarget::Personal(..)) {
                    contents.update(report_digest(conn, &legacy)?);
                }
                review.legacy_replacement = Some(legacy);
                review.legacy_previous_incomplete_amount = incomplete;
            }
            let replaces: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM daily_report_parts WHERE day=?1 AND source_id=?2)",
                    [day, self.selected_id],
                    |row| row.get(0),
                )
                .map_err(err)?;
            let sampled = review.sample_days.len() < 12;
            let (previous_amount, previous_incomplete_amount) = if sampled && replaces {
                part_amount(conn, day, self.selected_id)?
            } else {
                (None, None)
            };
            let organizations = prepared.organizations(&report).map_err(err)?;
            let names: Vec<_> = organizations
                .iter()
                .map(|row| row.organization.as_str())
                .collect();
            if matches!(self.options, PartsWorkbook::Wide { .. }) {
                // Compare actual sheet components and coverage, including auto-selected
                // sheets. Dates and their column pairs may grow with each new day.
                let mut layout = Sha256::new();
                serde_json::to_writer(
                    &mut layout,
                    &(
                        &report.info.sheet,
                        &report.sheet_name,
                        report.info.mapping.header_row,
                        report.info.mapping.work_col,
                        &names,
                    ),
                )
                .map_err(err)?;
                review.watch_layout.insert(layout.finalize().into());
            }
            let part = DayPart {
                day,
                source_id: self.selected_id,
                file_sha256: file_hash,
                organizations: &names,
                rows: &[],
            };
            let current_revision = super::super::read_model::revision(conn)?;
            let mut issues = QualityJson(vec![b'[']);
            let mut issue_after = 0;
            loop {
                super::super::ensure_import_active(cancel)?;
                let page = prepared.issues(&report, issue_after, 50).map_err(err)?;
                if page.is_empty() {
                    break;
                }
                for issue in page {
                    if issue_after != 0 {
                        issues.write_all(b",").map_err(err)?;
                    }
                    issue_after = issue.sequence;
                    if matches!(target, WorkbookTarget::Incremental(..)) {
                        // ReportIssue also emits derived aliases for JS. Keep the
                        // native provenance on disk so older peers can validate it.
                        // Any new field still has to pass check_quality.
                        let mut native = serde_json::to_value(&issue).map_err(err)?;
                        let fields = native.as_object_mut().ok_or("invalid issue")?;
                        for key in ["type", "row", "cells", "expected", "actual"] {
                            fields.remove(key);
                        }
                        serde_json::to_writer(&mut issues, &native).map_err(err)?;
                    } else {
                        serde_json::to_writer(&mut issues, &issue).map_err(err)?;
                    }
                }
            }
            issues.write_all(b"]").map_err(err)?;
            let issues = String::from_utf8(issues.0).map_err(err)?;
            if preflight {
                live::check_import_header(&names, &issues).map_err(|code| {
                    let field = if code == "XLSX-ORG" { "названия подразделений" } else { "замечания к данным" };
                    format!("[{code}] {day}. Проверьте {field} в копии книги перед загрузкой в общую базу.")
                })?;
            }
            serde_json::to_writer(&mut contents, &issues).map_err(err)?;
            let replace_id = review
                .legacy_replacement
                .as_ref()
                .map(|replacement| replacement.report_id.as_str());
            let previous = if replaces {
                previous_work_counts(conn, day, self.selected_id, cancel)?
            } else {
                None
            };
            // compare_part and insertion may visit the same rows more than once.
            // Validate during the first traversal, without an extra workbook pass.
            // Apply still validates the sealed book and the actual fragment intent.
            let check_rows = std::cell::Cell::new(preflight);
            let needs_update = std::cell::Cell::new(false);
            let change = target
                .apply_day(current_revision, &part, &issues, replace_id, |visit| {
                    let check_work = check_rows.replace(false);
                    let mut after = 0;
                    loop {
                        super::super::ensure_import_active(cancel)?;
                        let rows = prepared.rows(&report, after).map_err(err)?;
                        if rows.is_empty() {
                            return Ok(());
                        }
                        for row in rows {
                            after = row.row_index;
                            if incremental && row.work.contains('\\') {
                                needs_update.set(true);
                            }
                            let invalid = check_work.then(|| live::check_import_work(&row.work).err()).flatten();
                            if let Some(reason) = invalid {
                                let sheet = prepared.sheet_position(&report)
                                    .map(|n| format!("лист {n}, ")).unwrap_or_default();
                                // Only a validated address, never a raw label, path or sheet name.
                                let cell = &row.work_cell;
                                let column = cell.trim_end_matches(|c: char| c.is_ascii_digit());
                                let location = if (1..=3).contains(&column.len())
                                    && column.bytes().all(|c| c.is_ascii_uppercase())
                                    && cell[column.len()..] == row.source_row.to_string()
                                {
                                    format!("ячейка {cell}")
                                } else {
                                    format!("строка {}", row.source_row)
                                };
                                return Err(format!("[XLSX-WORK] {sheet}{location}. {}", work_refusal(&reason)));
                            }
                            visit(PartRow {
                                organization: &row.organization,
                                work: &row.work,
                                count: row.count,
                                amount: row.amount,
                            })?;
                        }
                    }
                })
                .map_err(|error| format!("{day}: {error}"))?;
            if change == PartChange::Published && needs_update.get() {
                review.requires_updated_clients = true;
            }
            let conn = target.connection();
            let payload: Vec<u8> = conn
                .query_row(
                    "SELECT content_sha256 FROM daily_report_parts WHERE day=?1 AND source_id=?2",
                    [day, self.selected_id],
                    |row| row.get(0),
                )
                .map_err(err)?;
            if change == PartChange::Published {
                // Compare the staged facts on both preview and apply, before committing.
                if let Some((other, matching_file_or_data)) =
                    report_parts::other_source_for_day(conn, &part, &payload)?
                {
                    // Use the effective columns, including restored rules. A wide
                    // workbook may mix mapped and automatically detected sheets.
                    let manual_columns = match self.options {
                        PartsWorkbook::Legacy { options } => options.mappings.is_some(),
                        PartsWorkbook::Wide { options } => {
                            let sheet = report
                                .sheet_name
                                .as_ref()
                                .ok_or("Не определён лист дня.")?;
                            options.mappings.contains_key(sheet)
                        }
                    };
                    if matching_file_or_data || manual_columns {
                        review.other_source = Some(other);
                        review.joint_days.insert(
                            day.to_owned(),
                            PartsJointDay {
                                manual_columns,
                                matching_file_or_data,
                                replaces,
                            },
                        );
                    }
                }
                if replaces {
                    let reduced = reduced_works(
                        conn,
                        day,
                        self.selected_id,
                        cancel,
                        previous.ok_or(REDUCTIONS_TOO_LARGE)?,
                        &mut reduction_budget,
                    )?;
                    if review
                        .work_reductions
                        .insert(day.to_owned(), reduced)
                        .is_some()
                    {
                        return Err("Повтор даты в списке замен. Проверьте даты отчётов.".into());
                    }
                }
                review.changed_count += 1;
                review.replacement_count += u64::from(replaces);
            }
            serde_json::to_writer(&mut contents, &(day, payload)).map_err(err)?;
            if sampled {
                let combined_amount: Option<f64> = conn.query_row(
                    "SELECT json_extract(CAST(r.json AS TEXT),'$.amount') FROM composed_report_days c
                     JOIN reports r ON r.id=c.report_id WHERE c.day=?1", [day], |row| row.get(0),
                ).map_err(err)?;
                if let Some(replacement) = &mut review.legacy_replacement {
                    replacement.active_amount = combined_amount;
                }
                let combined_incomplete_amount = if combined_amount.is_none() {
                    let known = conn
                        .query_row(
                            "SELECT sum(amount) FROM daily_report_part_rows WHERE day=?1",
                            [day],
                            |row| row.get(0),
                        )
                        .map_err(err)?;
                    incomplete_amount(combined_amount, known)
                } else {
                    None
                };
                let (source_amount, source_incomplete_amount) =
                    part_amount(conn, day, self.selected_id)?;
                review.sample_days.push(PartsDayReview {
                    day: day.to_owned(),
                    replaces,
                    previous_amount,
                    source_amount,
                    combined_amount,
                    previous_incomplete_amount,
                    source_incomplete_amount,
                    combined_incomplete_amount,
                });
            }
        }
        if let Some(replacement) = &review.legacy_replacement {
            serde_json::to_writer(&mut contents, replacement).map_err(err)?;
        }
        review.other_source_count = review.joint_days.len() as u64;
        if !review.joint_days.is_empty() {
            serde_json::to_writer(&mut contents, &(&review.other_source, &review.joint_days))
                .map_err(err)?;
        }
        review.review_token = format!("{base_token}{:x}", contents.finalize());
        if let Some((token, confirmation)) = expected {
            if token != review.review_token {
                *reason = "stale";
                return Err("Содержимое предпросмотра изменилось. Повторите предпросмотр.".into());
            }
            *reason = "consent";
            if review.requires_updated_clients && !confirmation.accept_updated_clients {
                return Err("До записи обновите все компьютеры общей базы до Preview 13 или новее.".into());
            }
            if review.replacement_count != 0 && !confirmation.replace_part {
                return Err("Подтвердите замену части выбранного источника.".into());
            }
            if review.other_source_count != 0 && !confirmation.accept_other_source {
                if review
                    .joint_days
                    .values()
                    .any(|day| day.manual_columns && !day.matching_file_or_data)
                {
                    return Err(
                        "Подтвердите совместный учёт вкладов обоих источников за указанные даты."
                            .into(),
                    );
                }
                return Err(
                    "Подтвердите повтор файла или данных для другого источника.".into(),
                );
            }
            if review.quality.requires_acknowledgment() && !confirmation.accept_quality {
                return Err("Подтвердите замечания к данным Excel.".into());
            }
        }
        if matches!(target, WorkbookTarget::Shared(..) | WorkbookTarget::Incremental(..)) {
            *reason = "snapshot";
            prepared.validate(cancel).map_err(err)?;
        }
        Ok(review)
    }
}

impl Runtime {
    fn active_parts_checkout(state: &State) -> Result<&Checkout, String> {
        state
            .checkout
            .as_ref()
            .filter(|checkout| state.available && checkout.storage.parts_checkout)
            .ok_or_else(|| {
                "Для импорта по источнику требуется уже активированная общая база F-32.".into()
            })
    }

    pub fn parts_import_sources(&self, workspace: &str) -> Result<Vec<PartsSource>, String> {
        if self.uses_isolated()? {
            return self.isolated(workspace, |m| m.sources());
        }
        self.execute(Some(workspace), Access::Read, |store| {
            if !store.parts_checkout {
                return Err(
                    "Для импорта по источнику требуется уже активированная общая база F-32.".into(),
                );
            }
            let conn = store.connect()?;
            PartsSource::list(&conn).map_err(err)
        })
    }

    pub fn rename_parts_source(
        &self,
        workspace: &str,
        generation: u64,
        source_id: &str,
        name: &str,
    ) -> Result<WorkspaceStatus, String> {
        let _action = WorkspaceAction::enter(&self.state)?;
        let mut state = self.state.write().map_err(err)?;
        Self::checked_workspace(&state, Some(workspace))?;
        self.latest(&mut state)?;
        let checkout = Self::active_parts_checkout(&state)?;
        if checkout.snapshot.generation() != generation {
            return Err("Снимок изменился. Обновите список источников.".into());
        }
        if state.selection.incremental() {
            let (_, plan) = live::stage_change(checkout, |tx| {
                let revision = read_model::revision(tx)?;
                report_parts::rename_source_in(tx, revision, source_id, name)?;
                let changed = read_model::revision(tx)? != revision;
                Ok(((), changed.then(ChangeReview::default)))
            })?;
            if let Some(change) = plan {
                self.publish_live(&mut state, None, None, ChangeReview::default(), Some(change))?;
                state.token = token();
            } else {
                self.latest(&mut state)?;
            }
            return Ok(Self::snapshot(&state));
        }
        let candidate = self.fork_for_change(&state, checkout)?;
        let mut conn = candidate.storage.connect()?;
        let revision = super::super::read_model::revision(&conn)?;
        report_parts::rename_source(&mut conn, revision, source_id, name)?;
        let changed = super::super::read_model::revision(&conn)? != revision;
        drop(conn);
        if changed {
            self.publish_candidate(&mut state, candidate)?;
            state.token = token();
        }
        Ok(Self::snapshot(&state))
    }

    pub fn preview_parts_import(
        &self,
        workspace: &str,
        source: &str,
        options: &PartsWorkbook,
        selected_id: &str,
    ) -> Result<PartsImportReview, String> {
        self.review_parts_import(
            WorkbookInput {
                workspace,
                source,
                options,
                source_id: selected_id,
            },
            false,
            None,
            None,
        )
    }

    pub fn apply_parts_import(
        &self,
        workspace: &str,
        source: &str,
        options: &PartsWorkbook,
        selected_id: &str,
        review_token: &str,
        confirmation: &PartsImportConfirmation,
    ) -> Result<PartsImportReview, String> {
        self.review_parts_import(
            WorkbookInput {
                workspace,
                source,
                options,
                source_id: selected_id,
            },
            false,
            Some((review_token, confirmation)),
            None,
        )
    }

    pub fn preview_legacy_replacement(
        &self,
        workspace: &str,
        source: &str,
        options: &PartsWorkbook,
        selected_id: &str,
    ) -> Result<PartsImportReview, String> {
        self.review_parts_import(
            WorkbookInput {
                workspace,
                source,
                options,
                source_id: selected_id,
            },
            true,
            None,
            None,
        )
    }

    pub fn apply_legacy_replacement(
        &self,
        input: WorkbookInput<'_>,
        review_token: &str,
        confirmation: &PartsImportConfirmation,
        choice: &LegacyReplacementChoice,
    ) -> Result<PartsImportReview, String> {
        self.review_parts_import(
            input,
            true,
            Some((review_token, confirmation)),
            Some(choice),
        )
    }

    fn review_parts_import(
        &self,
        input: WorkbookInput<'_>,
        replace_legacy: bool,
        expected: Option<(&str, &PartsImportConfirmation)>,
        choice: Option<&LegacyReplacementChoice>,
    ) -> Result<PartsImportReview, String> {
        self.observed_import(input, replace_legacy, expected, choice, &mut Observation::new())
    }

    fn observed_import(
        &self,
        input: WorkbookInput<'_>,
        replace_legacy: bool,
        expected: Option<(&str, &PartsImportConfirmation)>,
        choice: Option<&LegacyReplacementChoice>,
        seen: &mut Observation,
    ) -> Result<PartsImportReview, String> {
        let WorkbookInput {
            workspace,
            source,
            options,
            source_id: selected_id,
        } = input;
        if self.uses_isolated()? {
            if replace_legacy || choice.is_some() {
                return Err(ISOLATED_ONLY.into());
            }
            return self.isolated(workspace, |mount| {
                let expected = expected.map(|(token, flags)| (token, IsolatedDecision {
                    replace: flags.replace_part, other: flags.accept_other_source,
                    quality: flags.accept_quality, ..Default::default()
                }));
                let binding = mount.check_workbook(
                    workspace, source, options, selected_id, expected.map(|(token, _)| token),
                )?;
                let area = StageArea::open(self.root.join("parts-manual-import")).map_err(err)?;
                let cancel = Arc::new(AtomicBool::new(false));
                with_workbook(&area, source, options, cancel, |prepared, options_key, cancel| {
                    if prepared.report_count() != 1 {
                        return Err("Для изолированной базы выберите один день.".into());
                    }
                    mount.workbook(workspace, selected_id, &binding, expected, |profile, tx| {
                        let review = WorkbookReview {
                            workspace, source, selected_id, options, replace_legacy: false,
                        }.inspect(WorkbookTarget::Personal(profile, tx), prepared, options_key, None, cancel, &mut seen.reason)?;
                        prepared.validate(cancel).map_err(err)?;
                        Ok(review)
                    })
                })
            });
        }
        let _action = WorkspaceAction::enter(&self.state)?;
        let mut state = self.state.write().map_err(err)?;
        Self::checked_workspace(&state, Some(workspace))?;
        if let Err(error) = self.latest(&mut state) {
            // latest rotates the token both on a successful pull and on loss
            // of access. Only an available new checkout proves a stale review.
            if state.available && state.token != workspace {
                seen.reason = "stale";
            }
            return Err(error);
        }
        let checkout = Self::active_parts_checkout(&state)?;
        let cache = self.cache_dir(&state)?;
        let directory = cache.join("parts-manual-import");
        let live = state.selection.incremental();
        let candidate = if live { None } else { Some(self.fork_for_change(&state, checkout)?) };
        let cancel = Arc::new(AtomicBool::new(false));
        seen.reason = "snapshot";
        let (review, book) = self.manual_workbook(
            directory, workspace, source, options, expected.map(|(token, _)| token), cancel, |prepared, options_key, cancel| {
                let request = WorkbookReview { workspace, source, selected_id, options, replace_legacy };
                if let Some(fork) = &candidate {
                    let result = request.inspect(
                        WorkbookTarget::Shared(checkout, &mut fork.storage.connect()?),
                        prepared, options_key, expected, cancel, &mut seen.reason)?;
                    return Ok((result, None));
                }
                seen.reason = "workspace";
                live::stage_change(checkout, |tx| {
                    let review = request.inspect(WorkbookTarget::Incremental(checkout, tx),
                        prepared, options_key, expected, cancel, &mut seen.reason)?;
                    seen.reason = "prepare";
                    // inspect just re-read the workbook, validated the token,
                    // and enforced acknowledgments for this exact selection.
                    let approved = expected.filter(|_| review.changed_count != 0).map(|(_, flags)| {
                        ChangeReview {
                            replace: flags.replace_part,
                            remove: replace_legacy && choice.is_some(),
                            other: review.other_source_count == 0 || flags.accept_other_source,
                            quality: !review.quality.requires_acknowledgment() || flags.accept_quality,
                            // Full replacement was reviewed against this exact
                            // book and base. Unmatched duplicates get fresh IDs.
                            ambiguous: flags.replace_part, period_exchange: false,
                        }
                    });
                    Ok((review, approved))
                })
            },
        )?;
        if expected.is_some() && review.changed_count != 0 {
            seen.reason = "backup";
            let reserve = if let Some(LegacyReplacementChoice::WithBackup { destination }) = choice
            {
                let replacement = review
                    .legacy_replacement
                    .as_ref()
                    .ok_or("Замена прежнего отчёта не подтверждена.")?;
                let destination = Path::new(destination);
                if !destination.is_absolute() || destination.as_os_str().len() > 32767 {
                    return Err("Выберите абсолютный путь к новой резервной копии.".into());
                }
                let parent = destination
                    .parent()
                    .ok_or("У копии нет папки.")?
                    .canonicalize()
                    .map_err(err)?;
                let path = parent.join(destination.file_name().ok_or("Выберите имя файла копии.")?);
                let folder = state
                    .selection
                    .folder
                    .as_ref()
                    .ok_or("Общая папка не выбрана.")?
                    .canonicalize()
                    .map_err(err)?;
                if parent.starts_with(folder)
                    || parent.starts_with(self.root.canonicalize().map_err(err)?)
                {
                    return Err(
                        "Сохраните копию отдельно от общей базы и хранилища приложения.".into(),
                    );
                }
                let original = checkout.storage.connect()?;
                let original_digest = report_digest(&original, replacement)?;
                if checkout.storage.backup_sqlite_verified(&path)? != review.revision {
                    return Err("Ревизия резервной копии не соответствует предпросмотру.".into());
                }
                let path = recovery::validate_backup(&checkout.storage.db_path(), &path)?;
                let copy =
                    Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                        .map_err(err)?;
                copy.execute_batch("BEGIN").map_err(err)?;
                let verified = recovery::check_snapshot_connection(&copy, true)?;
                if read_model::revision(&copy)? != review.revision
                    || report_digest(&copy, replacement)? != original_digest
                {
                    return Err("В копии нет точного прежнего отчёта. Замена остановлена.".into());
                }
                Some(PendingReserve::Replacement(
                    shared_folder::ReplacementBackup {
                        path,
                        verification: verified.verification,
                    },
                ))
            } else {
                None
            };
            seen.reason = "publish";
            if let Some(fork) = candidate {
                seen.phase.set(live::ExcelPhase::Submitting);
                self.publish_candidate_with_reserve(&mut state, fork, reserve, ChangeReview::default())?;
            } else {
                let mut plan = book.ok_or("Не удалось подтвердить изменения книги.")?;
                plan.1 = Some(seen.phase.clone());
                if let Err(error) = self.publish_live(&mut state, None, reserve, ChangeReview::default(), Some(plan)) {
                    if seen.phase.get() == live::ExcelPhase::Published {
                        seen.receipt = serde_json::to_value(&review).ok();
                    }
                    return Err(error);
                }
            }
        } else if live {
            seen.reason = "workspace";
            self.latest(&mut state)?;
        }
        Ok(review)
    }
}

// Only the latest manual attempt can be recovered after an IPC transport failure.
// The opaque request ID is a correlation key, never evidence of publication.
pub(super) struct ManualReceipt {
    workspace: String,
    token: String,
    attempt: String,
    outcome: serde_json::Value,
}

struct Observation {
    phase: live::ExcelProgress,
    reason: &'static str,
    receipt: Option<serde_json::Value>,
}

impl Observation {
    fn new() -> Self {
        Self {
            phase: std::rc::Rc::new(std::cell::Cell::new(live::ExcelPhase::Checking)),
            reason: "workspace",
            receipt: None,
        }
    }
}

impl Runtime {
    pub fn manual_excel_outcome(
        &self,
        workspace: &str,
        review: &str,
        attempt: &str,
    ) -> Result<serde_json::Value, String> {
        let last = self.manual_receipt.try_lock().map_err(|_| "Сверка пока недоступна.")?;
        let entry = last.as_ref().filter(|r| {
            r.workspace == workspace && r.token == review && r.attempt == attempt
        }).ok_or("Нет подтверждения этой операции.")?;
        Ok(entry.outcome.clone())
    }

    fn start_manual_attempt(&self, review: &str, attempt: &str, token_len: usize)
        -> Result<std::sync::MutexGuard<'_, Option<ManualReceipt>>, String> {
        if attempt.len() != 32 || !attempt.bytes().all(|b| b.is_ascii_hexdigit())
            || review.len() != token_len || !review.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("Проверьте Excel заново.".into());
        }
        let last = self.manual_receipt.try_lock().map_err(|_| "Дождитесь завершения записи.")?;
        if last.as_ref().is_some_and(|r| r.attempt == attempt) {
            return Err("Повторная отправка запрещена. Сверьте результат.".into());
        }
        Ok(last)
    }

    pub fn execute_excel<T: Serialize>(&self, token: Option<&str>, access: Access,
        review: &str, attempt: Option<&str>, action: impl FnOnce(&Storage) -> Result<T, String>,
    ) -> Result<T, String> {
        let (Some(attempt), Some(workspace), Access::ManualPeriodWrite) = (attempt, token, access) else {
            return self.execute(token, access, action);
        };
        let status = self.status()?;
        if status.mode != "shared" || status.workspace_token != workspace || !status.report_parts {
            return Err("База изменилась. Повторите проверку.".into());
        }
        let mut last = self.start_manual_attempt(review, attempt, 64)?;
        // execute rechecks the workspace under lock. The period action only
        // writes a private candidate. Publication can start after it returns.
        let mut staged = false;
        let result = self.execute(token, access, |store| {
            let value = action(store)?;
            staged = true;
            Ok(value)
        });
        let state = match &result {
            Ok(_) => "confirmed",
            Err(_) if staged => "unknown",
            Err(_) => "rejected",
        };
        *last = Some(ManualReceipt {
            workspace: workspace.into(), token: review.into(), attempt: attempt.into(),
            outcome: serde_json::json!({
                "attemptId": attempt, "reviewToken": review, "reason": "review", "status": state,
                "receipt": result.as_ref().ok().and_then(|r| serde_json::to_value(r).ok())
            }),
        });
        result
    }

    pub fn apply_manual_excel(
        &self,
        input: WorkbookInput<'_>,
        review: &str,
        confirmation: &PartsImportConfirmation,
        choice: Option<&LegacyReplacementChoice>,
        attempt: &str,
    ) -> Result<PartsImportReview, String> {
        let mut last = self.start_manual_attempt(review, attempt, 128)?;
        let workspace = input.workspace.to_owned();
        let mut seen = Observation::new();
        let result = self.observed_import(input, choice.is_some(), Some((review, confirmation)), choice, &mut seen);
        let status = match &result {
            Ok(receipt) => {
                seen.receipt = serde_json::to_value(receipt).ok();
                "confirmed"
            }
            Err(_) => match seen.phase.get() {
                live::ExcelPhase::Checking => "rejected",
                live::ExcelPhase::Submitting => "unknown",
                live::ExcelPhase::Published => "refresh",
            },
        };
        *last = Some(ManualReceipt {
            workspace,
            token: review.into(),
            attempt: attempt.into(),
            outcome: serde_json::json!({
                "attemptId": attempt, "reviewToken": review, "status": status, "reason": seen.reason, "receipt": seen.receipt
            }),
        });
        result
    }
}

// One private, single-use artifact per runtime. It contains neither an
// authorization nor a checkout. Recompute the review inside a fresh transaction.
pub(super) enum ManualBook {
    Sheets(String, String, Box<analiz_import_core::Stage<'static>>, String),
    Checked(String, String, Box<PreparedImport<'static>>, Vec<u8>, String),
}

impl Runtime {
    pub fn manual_sheet_area(&self, storage: &Storage) -> Result<Option<StageArea>, String> {
        if !self.incremental || !storage.parts_checkout {
            return Ok(None);
        }
        self.manual_book.lock().map_err(err)?.take();
        StageArea::open(self.root.join("manual-sheet-cache")).map(Some).map_err(err)
    }

    pub fn keep_manual_sheets(&self, workspace: &str, source: &str,
        stage: analiz_import_core::Stage<'_>, cancel: &AtomicBool) -> Result<(), String> {
        #[cfg(feature = "ci-webview2")]
        eprintln!("MANUAL_DISCOVERY read={} stored={} strings={} retained={}",
            stage.stats().cells, stage.stats().stored_cells,
            stage.stats().strings, stage.stats().stored_strings);
        let digest = stage.stage_fingerprint(cancel).map_err(err)?;
        *self.manual_book.lock().map_err(err)? = Some(ManualBook::Sheets(
            workspace.into(), source.into(), Box::new(stage.retain()), digest,
        ));
        Ok(())
    }

    fn select_manual_book(stage: analiz_import_core::Stage<'static>, options: &PartsWorkbook,
        cancel: &Arc<AtomicBool>) -> Result<PreparedImport<'static>, String> {
        let fields = match options {
            PartsWorkbook::Legacy { options } => Some(options),
            PartsWorkbook::Wide { .. } => None,
        };
        let selected = stage.select_manual(fields, cancel).map_err(err)?;
        #[cfg(feature = "ci-webview2")]
        eprintln!("MANUAL_SELECTED read={} stored={} strings={} retained={}",
            selected.stats().cells, selected.stats().stored_cells,
            selected.stats().strings, selected.stats().stored_strings);
        convert_book(selected, options, cancel)
    }

    fn manual_workbook<T>(&self, directory: PathBuf, workspace: &str, source: &str,
        options: &PartsWorkbook, expected: Option<&str>, cancel: Arc<AtomicBool>,
        action: impl FnOnce(&PreparedImport<'_>, &[u8], &AtomicBool) -> Result<(PartsImportReview, T), String>,
    ) -> Result<(PartsImportReview, T), String> {
        if !self.incremental {
            let area = StageArea::open(directory).map_err(err)?;
            return with_workbook(&area, source, options, cancel, action);
        }
        let path = Path::new(source);
        validate_book_path(path, source, options)?;
        let key = options_key(options)?;
        // Consume the slot in this expression. Even an unmatched entry must
        // release its recovery lock before opening a replacement stage below.
        let cached = match self.manual_book.lock().map_err(err)?.take() {
            Some(ManualBook::Sheets(session, file, raw, digest))
                if expected.is_none() && session == workspace && file == source => {
                if raw.source_unchanged(path, &cancel).map_err(err)?
                    && raw.stage_fingerprint(&cancel).map_err(err)? == digest
                {
                    Some(Self::select_manual_book(*raw, options, &cancel)?)
                } else {
                    return Err("Содержимое Excel изменилось. Выберите файл заново.".into());
                }
            }
            Some(ManualBook::Checked(session, file, prepared, cached_key, token))
                if session == workspace && file == source && cached_key == key
                    && Some(token.as_str()) == expected => {
                if !prepared.matches_source_path(path).map_err(err)? {
                    return Err("Изменился выбранный файл Excel.".into());
                }
                // Validate the source, temporary SQLite and every report before
                // reading any cached rows. inspect validates them again at exit.
                prepared.validate(&cancel).map_err(err)?;
                Some(*prepared)
            }
            _ => None,
        };
        let prepared = match cached {
            Some(book) => book,
            None => {
                let area = StageArea::open(directory).map_err(err)?;
                let stage = area.discover_manual(path, Limits::shared_manual(), &cancel, |_| {}).map_err(err)?;
                Self::select_manual_book(stage.retain(), options, &cancel)?
            }
        };
        let result = action(&prepared, &key, &cancel)?;
        if expected.is_none() {
            *self.manual_book.lock().map_err(err)? = Some(ManualBook::Checked(
                workspace.into(), source.into(), Box::new(prepared), key, result.0.review_token.clone(),
            ));
        }
        Ok(result)
    }
}
