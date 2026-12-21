//! Bounded original-interface report quality and calendar read models.
use super::csv_export::{csv_record, export, Cell};
use super::{err, read_model, QualityScope, Storage};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::{io::Write, path::Path};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UnifiedQualityFilter {
    pub from: Option<String>,
    pub to: Option<String>,
    pub organization: Option<String>,
    pub kind: Option<String>,
    pub search: Option<String>,
    pub source: Option<String>,
    pub report_type: Option<String>,
    pub report_id: Option<String>,
    pub sort: Option<String>,
    pub periods_after: Option<String>,
}
#[derive(Debug, Default, Serialize)]
pub struct UnifiedQualityPage {
    pub revision: i64,
    pub issues: Vec<Value>,
    pub next_offset: Option<u32>,
    pub total: u64,
    pub counts: BTreeMap<String, u64>,
    pub periods: BTreeMap<String, u32>,
    pub next_period: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct UnifiedCalendar {
    pub revision: i64,
    pub year: i32,
    pub days: Vec<Value>,
}

fn checked_filter(f: &UnifiedQualityFilter) -> Result<(), String> {
    for text in [
        &f.from,
        &f.to,
        &f.organization,
        &f.kind,
        &f.search,
        &f.source,
        &f.report_type,
        &f.report_id,
        &f.periods_after,
    ]
    .into_iter()
    .flatten()
    {
        if text.len() > 1024 || text.contains('\0') {
            return Err("Invalid quality filter".into());
        }
    }
    for date in [&f.from, &f.to].into_iter().flatten() {
        if chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err() {
            return Err("Invalid quality date".into());
        }
    }
    if matches!((&f.from,&f.to),(Some(a),Some(b)) if a>b) {
        return Err("Invalid quality range".into());
    }
    if f.report_type
        .as_deref()
        .is_some_and(|v| !["day", "week", "month"].contains(&v))
    {
        return Err("Invalid quality report type".into());
    }
    Ok(())
}
fn category(issue: &Value) -> &str {
    match issue["kind"].as_str().unwrap_or("warning") {
        kind @ ("invalid" | "skipped" | "mismatch" | "warning" | "missing" | "duplicate"
        | "overlap" | "empty-name" | "import" | "missing-day" | "missing-period") => kind,
        _ => "other",
    }
}

fn selected_kind(issue: &Value, kind: Option<&str>) -> bool {
    kind.is_none_or(|k| {
        category(issue) == k || issue["kind"].as_str() == Some(k)
            || (k == "skipped" && issue["skipped"].as_bool() == Some(true))
    })
}

fn matches_issue(v: &Value, f: &UnifiedQualityFilter) -> bool {
    f.organization
        .as_deref()
        .is_none_or(|o| v["organization"].as_str() == Some(o))
        && selected_kind(v, f.kind.as_deref())
        && f.search
            .as_deref()
            .is_none_or(|s| v.to_string().to_lowercase().contains(&s.to_lowercase()))
}
// Keep the unsorted path streaming. Only explicit sorts use an anonymous,
// disposable SQLite file, separate from every application database. The
// original traversal ordinal breaks ties across pages and in CSV.
type Consumer<'a> = dyn FnMut(Value) -> Result<(), String> + 'a;

fn ordered(
    sort: Option<&str>,
    read: impl FnOnce(&mut Consumer<'_>) -> Result<(), String>,
    mut emit: impl FnMut(Value) -> Result<(), String>,
) -> Result<(), String> {
    let Some(sort) = sort else {
        return read(&mut emit);
    };
    let (field, direction) = sort.split_once('-').ok_or("Invalid quality sort")?;
    let sql = match direction {
        "asc" => "SELECT payload FROM ranked ORDER BY key ASC, ordinal",
        "desc" => "SELECT payload FROM ranked ORDER BY key DESC, ordinal",
        _ => return Err("Invalid quality sort".into()),
    };
    if !matches!(field, "date" | "organization" | "kind") {
        return Err("Invalid quality sort".into());
    }
    let db = rusqlite::Connection::open("").map_err(err)?;
    db.execute_batch(
        "PRAGMA cache_size=-512;
         PRAGMA temp_store=FILE;
         CREATE TABLE ranked(key TEXT NOT NULL, ordinal INTEGER PRIMARY KEY, payload BLOB NOT NULL);
         BEGIN;",
    ).map_err(err)?;
    let mut insert = db.prepare("INSERT INTO ranked(key,payload) VALUES(?1,?2)").map_err(err)?;
    read(&mut |issue| {
        let key = match field {
            "date" => issue["date"].as_str()
                .or_else(|| issue["period_start"].as_str()).unwrap_or_default(),
            "organization" => issue["organization"].as_str().unwrap_or_default(),
            _ => category(&issue),
        };
        let payload = serde_json::to_vec(&issue).map_err(err)?;
        insert.execute(params![key.to_lowercase(), payload]).map_err(err)?;
        Ok(())
    })?;
    drop(insert);
    let mut stmt = db.prepare(sql).map_err(err)?;
    let mut rows = stmt.query([]).map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        let data: Vec<u8> = row.get(0).map_err(err)?;
        emit(serde_json::from_slice(&data).map_err(err)?)?;
    }
    Ok(())
}

fn quality_window(
    revision: i64,
    filter: &UnifiedQualityFilter,
    offset: u32,
    limit: usize,
    read: impl FnOnce(&UnifiedQualityFilter, &mut Consumer<'_>) -> Result<(), String>,
) -> Result<UnifiedQualityPage, String> {
    checked_filter(filter)?;
    let mut result = UnifiedQualityPage { revision, ..Default::default() };
    // Category buttons show counts for the other active filters. The current
    // category restricts the page and export, not the alternatives on the bar.
    let mut conditions = filter.clone();
    let selected = conditions.kind.take();
    let mut counts = BTreeMap::new();
    ordered(
        filter.sort.as_deref(),
        |push| read(&conditions, &mut |issue| {
            let kind = category(&issue);
            *counts.entry(kind.to_owned()).or_default() += 1;
            if kind != "skipped" && issue["skipped"].as_bool() == Some(true) {
                *counts.entry("skipped".to_owned()).or_default() += 1;
            }
            if selected_kind(&issue, selected.as_deref()) {
                push(issue)?;
            }
            Ok(())
        }),
        |issue| {
            if result.total >= u64::from(offset) && result.issues.len() < limit {
                result.issues.push(issue);
            }
            result.total += 1;
            Ok(())
        },
    )?;
    result.counts = counts;
    result.finish(offset, limit)?;
    Ok(result)
}

impl UnifiedQualityPage {
    fn finish(&mut self, offset: u32, limit: usize) -> Result<(), String> {
        if self.total > u64::from(offset) + self.issues.len() as u64 {
            self.next_offset = Some(
                offset
                    .checked_add(limit as u32)
                    .ok_or("Quality offset overflow")?,
            );
        }
        Ok(())
    }
}

fn write_quality_export(
    destination: &Path,
    write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> Result<(), String>,
) -> Result<(), String> {
    if !destination.is_absolute()
        || destination.as_os_str().len() > 32767
        || !destination
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("csv"))
    {
        return Err("Choose an absolute CSV file path".into());
    }
    export(destination, |writer| {
        let names = [
            "Дата",
            "Период с",
            "Период до",
            "Файл",
            "Тип",
            "Подразделение",
            "Причина",
            "Лист",
            "Строка Excel",
            "Ячейки",
            "Отчёт хранения",
            "Связанный файл",
            "Область",
            "Значения при чтении",
            "Итог Excel",
            "Факт",
        ];
        csv_record(writer, &names.map(Cell::Text))?;
        write(writer)
    })
}

fn write_quality_row(w: &mut impl Write, issue: &Value) -> Result<(), String> {
    let text = |key: &str| issue[key].as_str().unwrap_or("");
    let mut cells = Vec::new();
    if let Some(values) = issue["cells"].as_array() {
        cells.extend(values.iter().filter_map(Value::as_str));
    }
    for x in ["work_cell", "count_cell", "amount_cell"] {
        if let Some(c) = issue[x].as_str() {
            if !cells.contains(&c) {
                cells.push(c);
            }
        }
    }
    let cells = cells.join(" · ");
    let row = issue["source_row"]
        .as_u64()
        .or_else(|| issue["row"].as_u64())
        .map(|n| n.to_string())
        .unwrap_or_default();
    let detail = |key: &str| {
        if issue[key].is_null() {
            String::new()
        } else {
            issue[key].to_string()
        }
    };
    let (raw, expected, actual) = (detail("raw"), detail("expected"), detail("actual"));
    csv_record(
        w,
        &[
            text("date"),
            text("period_start"),
            text("period_end"),
            text("source_name"),
            text("kind"),
            text("organization"),
            text("reason"),
            text("sheet"),
            &row,
            &cells,
            text("source_anchor"),
            text("other_source_name"),
            issue["scope"].as_str().unwrap_or(text("diagnostic_scope")),
            &raw,
            &expected,
            &actual,
        ]
        .map(Cell::Text),
    )
}
impl Storage {
    /// Presence is deliberately independent of completeness; analytics daily
    /// rollups are the only source of confirmed daily/monthly/yearly totals.
    pub fn unified_calendar(&self, revision: i64, year: i32) -> Result<UnifiedCalendar, String> {
        if !(1..=9998).contains(&year) {
            return Err("Invalid calendar year".into());
        }
        let c = self.connect()?;
        let tx = c.unchecked_transaction().map_err(err)?;
        read_model::check_revision(&tx, revision)?;
        read_model::check_metadata_bounds(&tx)?;
        let days = self
            .saved_calendar_days(&tx, year)?
            .into_iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(UnifiedCalendar {
            revision,
            year,
            days,
        })
    }
    /// Filtering and pagination are applied after streaming every selected saved
    /// diagnostic, never to the currently visible report page. Only 50 issues
    /// and a fixed number of counters are retained in memory.
    pub fn unified_quality_page(
        &self,
        revision: i64,
        filter: &UnifiedQualityFilter,
        offset: u32,
        limit: usize,
    ) -> Result<UnifiedQualityPage, String> {
        if !(1..=50).contains(&limit) {
            return Err("Quality page must contain 1..=50 rows".into());
        }
        let mut page = if filter.periods_after.as_deref().is_some_and(|s| !s.is_empty()) {
            checked_filter(filter)?;
            UnifiedQualityPage { revision, ..Default::default() }
        } else {
            quality_window(revision, filter, offset, limit, |conditions, visit| {
                self.visit_saved_quality(revision, conditions, visit)
            })?
        };
        // Return a bounded set of month masks independently of the visible report window.
        if let Some(cursor) = &filter.periods_after {
            let conn = self.connect()?;
            read_model::check_revision(&conn, revision)?;
            read_model::check_metadata_bounds(&conn)?;
            let mut stmt = conn.prepare(
                "SELECT report_type||':'||substr(period_start,1,7) AS k,
                        SUM(DISTINCT (1 << (CAST(substr(period_start,9,2) AS INTEGER)-1)))
                 FROM reports WHERE report_type IN ('day','week','month')
                 AND report_type||':'||substr(period_start,1,7) > ?1
                 AND CAST(substr(period_start,9,2) AS INTEGER) BETWEEN 1 AND 31
                 GROUP BY k ORDER BY k LIMIT 50"
            ).map_err(err)?;
            for entry in stmt.query_map([cursor], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)? {
                let (key, mask) = entry.map_err(err)?;
                page.periods.insert(key,mask);
            }
            if page.periods.len() == 50 {
                page.next_period = page.periods.keys().next_back().cloned();
            }
            read_model::check_revision(&conn, revision)?;
        }
        if filter.sort.is_some() {
            read_model::check_revision(&self.connect()?, revision)?;
        }
        Ok(page)
    }

    pub fn unified_quality_csv(
        &self,
        revision: i64,
        filter: &UnifiedQualityFilter,
        destination: &Path,
    ) -> Result<(), String> {
        write_quality_export(destination, |writer| {
            ordered(
                filter.sort.as_deref(),
                |visit| self.visit_saved_quality(revision, filter, visit),
                |issue| write_quality_row(writer, &issue),
            )?;
            read_model::check_revision(&self.connect()?, revision)
        })
    }

    fn visit_saved_quality(
        &self,
        revision: i64,
        filter: &UnifiedQualityFilter,
        mut visit: impl FnMut(Value) -> Result<(), String>,
    ) -> Result<(), String> {
        checked_filter(filter)?;
        let c = self.connect()?;
        read_model::check_revision(&c, revision)?;
        read_model::check_metadata_bounds(&c)?;
        let mut accept = |mut issue: Value,
                          id: &str,
                          start: &str,
                          end: &str,
                          source: &Option<String>,
                          anchor: Value| {
            issue["report_id"] = json!(id);
            issue["period_start"] = json!(start);
            issue["period_end"] = json!(end);
            issue["source_name"] = json!(source);
            issue["source_anchor"] = anchor;
            if matches_issue(&issue, filter) {
                visit(issue)?;
            }
            Ok::<(), String>(())
        };
        let mut cursor: Option<(String, String)> = None;
        loop {
            let headers = {
                let mut s=c.prepare("SELECT id,period_start,period_end,source_name FROM reports r WHERE (?1 IS NULL OR period_start>=?1) AND (?2 IS NULL OR period_start<=?2) AND (?3 IS NULL OR report_type=?3) AND (?4 IS NULL OR instr(lower(COALESCE(source_name,'')),lower(?4))>0) AND (?5 IS NULL OR period_start<?5 OR (period_start=?5 AND id>?6)) AND (?7 IS NULL OR r.id=?7) ORDER BY period_start DESC,id LIMIT 50").map_err(err)?;
                let rows = s
                    .query_map(
                        params![
                            filter.from,
                            filter.to,
                            filter.report_type,
                            filter.source,
                            cursor.as_ref().map(|x| &x.0),
                            cursor.as_ref().map(|x| &x.1),
                            filter.report_id
                        ],
                        |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, String>(2)?,
                                r.get::<_, Option<String>>(3)?,
                            ))
                        },
                    )
                    .map_err(err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err)?;
                rows
            };
            if headers.is_empty() {
                break;
            }
            for (id, start, end, source) in &headers {
                let mut page_offset = 0;
                loop {
                    let page = serde_json::to_value(self.report_quality_page(
                        revision,
                        id,
                        QualityScope::Report,
                        page_offset,
                        50,
                    )?)
                    .map_err(err)?;
                    for issue in page["issues"].as_array().ok_or("Invalid diagnostic page")? {
                        accept(
                            issue.clone(),
                            id,
                            start,
                            end,
                            source,
                            page["source_anchor"].clone(),
                        )?;
                    }
                    if page_offset == 0 && page["invalid_entries"].as_u64().unwrap_or(0) > 0 {
                        accept(
                            json!({"kind":"invalid","reason":format!("Сохранены замечания неподдерживаемого формата: {}. Полнота не подтверждена.",page["invalid_entries"])}),
                            id,
                            start,
                            end,
                            source,
                            page["source_anchor"].clone(),
                        )?;
                    }
                    let source_anchor = page["source_anchor"].as_str();
                    let source_first = if page_offset == 0 {
                        if let Some(anchor) = source_anchor {
                            filter.report_id.is_some() || !c.query_row("SELECT EXISTS(SELECT 1 FROM reports r WHERE (r.id=?1 OR EXISTS(SELECT 1 FROM report_source_diagnostic_links l WHERE l.report_id=r.id AND l.anchor_id=?1)) AND (?2 IS NULL OR r.period_start>=?2) AND (?3 IS NULL OR r.period_start<=?3) AND (?4 IS NULL OR r.report_type=?4) AND (?5 IS NULL OR instr(lower(COALESCE(r.source_name,'')),lower(?5))>0) AND (r.period_start>?6 OR (r.period_start=?6 AND r.id<?7)))",params![anchor,filter.from,filter.to,filter.report_type,filter.source,start,id],|r|r.get::<_,bool>(0)).map_err(err)?
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if let Some(anchor) = source_anchor.filter(|_| source_first) {
                        let source_exists: bool = c
                            .query_row(
                                "SELECT EXISTS(SELECT 1 FROM reports WHERE id=?1)",
                                [anchor],
                                |r| r.get(0),
                            )
                            .map_err(err)?;
                        if source_exists {
                            let mut source_offset = 0;
                            loop {
                                let page = self.report_quality_page(
                                    revision,
                                    id,
                                    QualityScope::Source,
                                    source_offset,
                                    50,
                                )?;
                                let page = serde_json::to_value(page).map_err(err)?;
                                for issue in page["issues"]
                                    .as_array()
                                    .ok_or("Invalid source diagnostic page")?
                                {
                                    let mut issue = issue.clone();
                                    issue["diagnostic_scope"] = json!("source");
                                    accept(issue, id, start, end, source, json!(anchor))?;
                                }
                                let Some(next) = page["next_offset"].as_u64() else {
                                    break;
                                };
                                source_offset = u32::try_from(next).map_err(err)?;
                            }
                        } else {
                            accept(
                                json!({
                                    "kind": "warning",
                                    "diagnostic_scope": "source",
                                    "reason": "Исходный документ замечаний отсутствует. Полнота замечаний не подтверждена."
                                }),
                                id,
                                start,
                                end,
                                source,
                                json!(anchor),
                            )?;
                        }
                    }
                    match page["next_offset"].as_u64() {
                        Some(n) => page_offset = u32::try_from(n).map_err(err)?,
                        None => break,
                    }
                }
                let invalid_reason:Option<String>=c.query_row("SELECT MAX(CASE WHEN valid=0 THEN COALESCE(issue,'Некорректный сохранённый отчёт') END) FROM analysis_reports WHERE report_id=?1",[id],|r|r.get(0)).map_err(err)?;
                if let Some(reason) = invalid_reason {
                    accept(
                        json!({"kind":"invalid","reason":reason}),
                        id,
                        start,
                        end,
                        source,
                        Value::Null,
                    )?;
                }
                // Select either relevant member before canonical pair deduplication:
                // a lexically larger selected report still exposes its conflict
                // when its partner falls outside the period/source filters.
                // Partner metadata also makes global text search symmetric.
                // Conflicts come from the same SQL organization index as analytics.
                let mut conflicts=c.prepare("SELECT b.id,o.org,CASE WHEN a.period_start=b.period_start AND a.period_end=b.period_end THEN 'duplicate' ELSE 'overlap' END,b.source_name,b.period_start,b.period_end FROM reports a JOIN analysis_reports va ON va.report_id=a.id AND va.valid=1 JOIN analysis_orgs o ON o.report_id=a.id JOIN analysis_orgs p ON p.org=o.org JOIN reports b ON b.id=p.report_id AND b.report_type=a.report_type JOIN analysis_reports vb ON vb.report_id=b.id AND vb.valid=1 WHERE a.id=?1 AND a.id<>b.id AND a.period_start<=b.period_end AND a.period_end>=b.period_start AND (?6 IS NOT NULL OR a.id<b.id OR NOT ((?2 IS NULL OR b.period_start>=?2) AND (?3 IS NULL OR b.period_start<=?3) AND (?4 IS NULL OR b.report_type=?4) AND (?5 IS NULL OR instr(lower(COALESCE(b.source_name,'')),lower(?5))>0))) ORDER BY b.id,o.org").map_err(err)?;
                let mut rows = conflicts
                    .query(params![
                        id,
                        filter.from,
                        filter.to,
                        filter.report_type,
                        filter.source,
                        filter.report_id
                    ])
                    .map_err(err)?;
                while let Some(row) = rows.next().map_err(err)? {
                    let kind: String = row.get(2).map_err(err)?;
                    accept(
                        json!({"kind":kind,"organization":row.get::<_,String>(1).map_err(err)?,"other_report_id":row.get::<_,String>(0).map_err(err)?,"other_source_name":row.get::<_,Option<String>>(3).map_err(err)?,"other_period_start":row.get::<_,String>(4).map_err(err)?,"other_period_end":row.get::<_,String>(5).map_err(err)?,"reason":if kind=="duplicate"{"Повторный период"}else{"Пересечение периодов"}}),
                        id,
                        start,
                        end,
                        source,
                        Value::Null,
                    )?;
                }
            }
            cursor = headers.last().map(|h| (h.1.clone(), h.0.clone()));
        }
        if filter.report_id.is_some() {
            return read_model::check_revision(&c, revision);
        }
        // Infer gaps only inside one identifiable source/organization/type span.
        // Weekly and monthly totals are never expanded into daily observations.
        let mut gaps = c
            .prepare(
                "WITH RECURSIVE spans AS (
                SELECT o.org, r.report_type AS kind, r.source_name AS source, owner.folder,
                       MIN(r.period_start) AS first, MAX(r.period_start) AS last,
                       CASE r.report_type WHEN 'day' THEN '+1 day'
                            WHEN 'week' THEN '+7 days' ELSE '+1 month' END AS step
                FROM reports r
                JOIN analysis_orgs o ON o.report_id=r.id
                JOIN analysis_reports a ON a.report_id=r.id AND a.valid=1
                JOIN report_source_ownership owner
                    ON owner.report_id=r.id AND owner.source_name=r.source_name AND owner.folder<>''
                WHERE r.source_name<>'' AND (?1 IS NULL OR r.report_type=?1)
                  AND (?2 IS NULL OR instr(lower(r.source_name),lower(?2))>0)
                GROUP BY o.org, r.report_type, r.source_name, owner.folder
            ), expected(org,kind,source,folder,d,last,step) AS (
                SELECT org,kind,source,folder,first,last,step FROM spans
                UNION ALL
                SELECT org,kind,source,folder,date(d,step),last,step FROM expected
                WHERE date(d,step)<=last
            )
            SELECT org,kind,source,d,
                   ROW_NUMBER() OVER (same_name ORDER BY folder),
                   COUNT(*) OVER same_name
            FROM expected e
            WHERE (?3 IS NULL OR d>=?3) AND (?4 IS NULL OR d<=?4)
              AND NOT EXISTS(
                  SELECT 1 FROM reports r
                  JOIN analysis_orgs o ON o.report_id=r.id
                  JOIN report_source_ownership owner
                      ON owner.report_id=r.id AND owner.source_name=r.source_name
                  WHERE o.org=e.org AND r.report_type=e.kind AND r.period_start=e.d
                    AND r.source_name=e.source AND owner.folder=e.folder
              )
            WINDOW same_name AS (PARTITION BY org,kind,source,d)
            ORDER BY d DESC,org,kind,source,folder",
            )
            .map_err(err)?;
        let mut rows = gaps
            .query(params![
                filter.report_type,
                filter.source,
                filter.from,
                filter.to
            ])
            .map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            let date: String = row.get(3).map_err(err)?;
            let source: Option<String> = row.get(2).map_err(err)?;
            let position: i64 = row.get(4).map_err(err)?;
            let sources: i64 = row.get(5).map_err(err)?;
            let mut reason =
                "Пропущен период внутри сохранённого источника. Это не нулевой показатель."
                    .to_owned();
            if sources > 1 {
                reason.push_str(&format!(" Одноимённый источник {position} из {sources}."));
            }
            accept(
                json!({
                    "kind": "missing",
                    "organization": row.get::<_,String>(0).map_err(err)?,
                    "report_type": row.get::<_,String>(1).map_err(err)?,
                    "date": date,
                    "reason": reason
                }),
                "",
                &date,
                &date,
                &source,
                Value::Null,
            )?;
        }
        drop(accept);
        // The revision recheck also rejects writes between independently opened
        // streaming report snapshots rather than presenting mixed results.
        read_model::check_revision(&c, revision)?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quality_filters_are_global_and_bounded() {
        let d = tempfile::tempdir().unwrap();
        let s = Storage::new(d.path().into()).unwrap();
        let c = s.connect().unwrap();
        for n in 0..65 {
            let id = format!("r{n:03}");
            let doc = json!({"issues":[{"type":"invalid","reason":format!("needle {n}"),"organization":"A"}]});
            c.execute(
                "INSERT INTO reports VALUES(?1,'day','2024-01-01','2024-01-01','file.xlsx',?2)",
                params![id, serde_json::to_vec(&doc).unwrap()],
            )
            .unwrap();
        }
        let rev = s.revision().unwrap();
        let f = UnifiedQualityFilter {
            search: Some("needle 64".into()),
            ..Default::default()
        };
        let p = s.unified_quality_page(rev, &f, 0, 50).unwrap();
        assert_eq!(p.total, 1);
        assert_eq!(p.issues[0]["report_id"], "r064");
        let selected = UnifiedQualityFilter {
            report_id: Some("r020".into()),
            ..Default::default()
        };
        let exact = s.unified_quality_page(rev, &selected, 0, 50).unwrap();
        assert_eq!(exact.total, 1);
        assert_eq!(exact.issues[0]["report_id"], "r020");
        assert!(s.unified_quality_page(rev - 1, &f, 0, 50).is_err());
        assert!(s.unified_quality_page(rev, &f, 0, 51).is_err());
    }
    #[test]
    fn periods_include_reports_outside_the_current_page_and_search() {
        let root = tempfile::tempdir().unwrap();
        let store = Storage::new(root.path().to_owned()).unwrap();
        let c = store.connect().unwrap();
        for i in 0..52 {
            let day = format!("{}-01-31", 2000 + i);
            c.execute("INSERT INTO reports VALUES(?1,'day',?2,?2,'month.xlsx','{}')", params![i.to_string(), day]).unwrap();
        }
        let mut f = UnifiedQualityFilter { periods_after: Some(String::new()), search: Some("no hits".into()), ..Default::default() };
        let rev = store.revision().unwrap();
        let first = store.unified_quality_page(rev, &f, 0, 1).unwrap();
        assert_eq!(first.periods.len(), 50);
        assert!(first.issues.is_empty());
        f.periods_after = first.next_period;
        let last = store.unified_quality_page(rev, &f, 0, 1).unwrap();
        assert_eq!(last.periods.len(), 2);
        assert_eq!(last.periods["day:2051-01"], 1 << 30);
        assert!(last.next_period.is_none());
        assert!(store.unified_quality_page(rev + 1, &f, 0, 1).is_err());
    }

    #[test]
    fn globally_sorted_quality_pages_break_ties_before_paging_and_count_all_categories() {
        let input = (0..103).map(|n|json!({"date": format!("2024-02-{:02}", 1 + n%27), "organization": if n%2 == 0{"Б"} else {"а"}, "kind": if n%4 == 0{"warning"} else {"invalid"}, "n": n})).collect::<Vec<_>>();
        for key in ["date", "organization", "kind"] {
            for dir in ["asc", "desc"] {
                let mut expected = input.clone();
                expected.sort_by_key(|v|v[key].as_str().unwrap().to_lowercase());
                if dir == "desc"{expected.sort_by(|a, b|b[key].as_str().unwrap().to_lowercase().cmp(&a[key].as_str().unwrap().to_lowercase()));}
                let filter = UnifiedQualityFilter{sort: Some(format!("{key}-{dir}")), ..Default::default()};
                for start in [0, 50, 100] {
                    let page = quality_window(1, &filter, start, 50, |_, send|input.iter().cloned().try_for_each(send)).unwrap();
                    assert_eq!(page.issues, expected[start as usize..(start as usize + 50).min(103)]);
                    assert_eq!(page.total, 103);
                    assert_eq!(page.next_offset, if start<100{Some(start + 50)} else {None});
                }
            }
        }
        let f = UnifiedQualityFilter{kind: Some("other".into()), ..Default::default()};
        let p = quality_window(1, &f, 0, 1, |_, send| {
            send(json!({"kind": "invalid", "skipped": true}))?;
            send(json!({"kind": "unknown"}))
        }).unwrap();
        assert_eq!(p.total, 1);assert_eq!(p.counts["skipped"], 1);assert_eq!(p.counts["invalid"], 1);
        assert_eq!(p.counts["other"], 1);
        for invalid in ["x", "invalid-asc", "date-abc"] {
            assert!(ordered(Some(invalid), |_|Ok(()), |_|Ok(())).is_err());
        }
    }

    #[test]
    fn calendar_presence_does_not_claim_completeness() {
        let d = tempfile::tempdir().unwrap();
        let s = Storage::new(d.path().into()).unwrap();
        let c = s.connect().unwrap();
        c.execute(
            "INSERT INTO reports VALUES('a','day','2024-02-29','2024-02-29',NULL,x'FF')",
            [],
        )
        .unwrap();
        let v = s.unified_calendar(s.revision().unwrap(), 2024).unwrap();
        assert_eq!(v.days.len(), 1);
        assert!(v.days[0]["complete"].is_null());
    }
    #[test]
    fn calendar_keeps_legacy_mismatch_and_invalid_source_separate() {
        let directory = tempfile::tempdir().unwrap();
        let store = Storage::new(directory.path().into()).unwrap();
        let connection = store.connect().unwrap();
        for (id, kind, start, end, mismatch) in [
            ("legacy", "day", "2024-01-05", "2024-01-05", true),
            ("invalid", "day", "2024-02-05", "2024-02-06", false),
            ("weekly", "week", "2024-03-04", "2024-03-10", true),
        ] {
            let document = json!({"id":id,"type":kind,"start":start,"end":end,
             "organizations":["A"],"rows":[{"organization":"A","work":"Работа","count":2,"amount":5}],
             "warnings":[],"hasMismatch":mismatch});
            connection
                .execute(
                    "INSERT INTO reports VALUES(?1,?2,?3,?4,'source.xlsx',?5)",
                    params![id, kind, start, end, serde_json::to_vec(&document).unwrap()],
                )
                .unwrap();
            store
                .analysis_index_report(id, store.revision().unwrap())
                .unwrap();
        }
        let calendar = store
            .unified_calendar(store.revision().unwrap(), 2024)
            .unwrap();
        let [legacy, invalid, weekly] = calendar.days.as_slice() else {
            panic!("Expected three saved dates");
        };
        assert_eq!(legacy["warnings"], 0);
        assert_eq!(legacy["warned"], true);
        assert_eq!(legacy["day_warned"], true);
        assert_eq!(legacy["day_invalid_reports"], 0);
        assert_eq!(invalid["invalid_reports"], 1);
        assert_eq!(invalid["day_invalid_reports"], 1);
        assert_eq!(weekly["warned"], true);
        assert_eq!(weekly["day_warned"], false);
    }
    #[test]
    fn saved_quality_retains_copies_when_a_source_document_is_missing() {
        let root = tempfile::tempdir().unwrap();
        let store = Storage::new(root.path().join("db")).unwrap();
        let conn = store.connect().unwrap();
        for (id, source, document) in [
            (
                "lost-a",
                "lost.xlsx",
                json!({"issues":[
                    {"kind":"invalid","reason":"Saved copy A","source_issue_sequence":1}
                ]}),
            ),
            (
                "lost-b",
                "lost.xlsx",
                json!({"issues":[
                    {"kind":"invalid","reason":"Saved copy B","source_issue_sequence":2}
                ]}),
            ),
            (
                "linked",
                "available.xlsx",
                json!({"issues":[
                    {"kind":"warning","reason":"Source issue","source_issue_sequence":1}
                ]}),
            ),
            (
                "live",
                "available.xlsx",
                json!({"sourceIssues":[
                    {"kind":"warning","reason":"Source issue"}
                ]}),
            ),
        ] {
            conn.execute(
                "INSERT INTO reports VALUES(?1,'day','2024-01-01','2024-01-01',?2,?3)",
                params![id, source, serde_json::to_vec(&document).unwrap()],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO report_source_diagnostic_links VALUES
        ('lost-a','gone'),('lost-b','gone'),('linked','live'),('live','live')",
            [],
        )
        .unwrap();

        let revision = store.revision().unwrap();
        let all = UnifiedQualityFilter::default();
        let page = store.unified_quality_page(revision, &all, 0, 50).unwrap();
        let reasons: Vec<_> = page
            .issues
            .iter()
            .map(|issue| issue["reason"].as_str().unwrap())
            .collect();
        assert_eq!(page.total, 4);
        assert_eq!(
            reasons
                .iter()
                .filter(|reason| **reason == "Source issue")
                .count(),
            1
        );
        assert!(reasons.contains(&"Saved copy A"));
        assert!(reasons.contains(&"Saved copy B"));
        let missing = page
            .issues
            .iter()
            .find(|issue| issue["source_anchor"] == "gone" && issue["diagnostic_scope"] == "source")
            .unwrap();
        let notice = "Исходный документ замечаний отсутствует. Полнота замечаний не подтверждена.";
        assert_eq!(missing["reason"], notice);
        assert_eq!(missing["kind"], "warning");

        let selected = UnifiedQualityFilter {
            report_id: Some("lost-b".into()),
            ..Default::default()
        };
        let page = store
            .unified_quality_page(revision, &selected, 0, 50)
            .unwrap();
        assert_eq!(page.total, 2);
        assert!(page
            .issues
            .iter()
            .any(|issue| issue["reason"] == "Saved copy B"));
        assert!(page.issues.iter().any(|issue| issue["reason"] == notice));

        let export = root.path().join("saved-quality.csv");
        store.unified_quality_csv(revision, &all, &export).unwrap();
        let csv = std::fs::read_to_string(&export).unwrap();
        assert_eq!(csv.matches(notice).count(), 1);
        assert_eq!(csv.matches("Source issue").count(), 1);
        assert!(csv.contains("Saved copy A") && csv.contains("Saved copy B"));
        assert_eq!(store.revision().unwrap(), revision);

        conn.execute(
            "INSERT INTO reports VALUES('bad','day','2024-01-01','2024-01-01','bad.xlsx',x'FF')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE report_source_diagnostic_links SET anchor_id='bad' WHERE report_id='linked'",
            [],
        )
        .unwrap();
        let selected = UnifiedQualityFilter {
            report_id: Some("linked".into()),
            ..Default::default()
        };
        assert!(store
            .unified_quality_page(store.revision().unwrap(), &selected, 0, 50)
            .is_err());
    }
    #[test]
    fn saved_quality_csv_streams_all_matching_rows_and_refuses_stale_or_existing_files() {
        let root = tempfile::tempdir().unwrap();
        let store = Storage::new(root.path().join("db")).unwrap();
        let conn = store.connect().unwrap();
        let issues=(0..64).map(|n|json!({"type":"invalid","reason":format!("=needle {n}"),"organization":"A","skipped":true,"cells":["B7"],"expected":{"count":null,"amount":-2.5},"actual":{"count":1,"amount":0},"raw":["bad",null,-2.5]})).collect::<Vec<_>>();
        let doc = serde_json::to_vec(&json!({"issues":issues})).unwrap();
        for (id, file) in [("filtered", "selected.xlsx"), ("other", "other.xlsx")] {
            conn.execute(
                "INSERT INTO reports VALUES(?1,'day','2024-01-01','2024-01-01',?2,?3)",
                params![id, file, &doc],
            )
            .unwrap();
        }
        let rev = store.revision().unwrap();
        let filter = UnifiedQualityFilter {
            source: Some("selected".into()),
            kind: Some("skipped".into()),
            ..Default::default()
        };
        let page = store.unified_quality_page(rev, &filter, 50, 50).unwrap();
        assert_eq!(page.issues.len(), 14);
        assert_eq!(
            page.issues[0]["expected"],
            json!({"count":null,"amount":-2.5})
        );
        assert_eq!(page.issues[0]["raw"], json!(["bad", null, -2.5]));
        let target = root.path().join("issues.csv");
        store.unified_quality_csv(rev, &filter, &target).unwrap();
        let content = std::fs::read_to_string(&target).unwrap();
        assert!(content.starts_with('\u{feff}'));
        assert_eq!(content.lines().count(), 65);
        assert!(content.contains("'=needle 63"));
        assert!(!content.contains("other.xlsx"));
        assert!(content.contains("-2.5"));
        assert!(content.contains("bad"));
        assert!(store.unified_quality_csv(rev, &filter, &target).is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), content);
        let stale = root.path().join("stale.csv");
        assert!(store.unified_quality_csv(rev + 1, &filter, &stale).is_err());
        assert!(!stale.exists());
        assert!(store
            .unified_quality_csv(rev, &filter, &root.path().join("not-csv.sqlite3"))
            .is_err());
        assert_eq!(store.revision().unwrap(), rev);
    }
    #[test]
    fn quality_reports_missing_duplicate_and_offset_across_history() {
        let d = tempfile::tempdir().unwrap();
        let s = Storage::new(d.path().into()).unwrap();
        let c = s.connect().unwrap();
        for (id, date) in [
            ("a", "2024-01-01"),
            ("b", "2024-01-03"),
            ("c", "2024-01-03"),
        ] {
            c.execute(
                "INSERT INTO reports VALUES(?1,'day',?2,?2,'daily.xlsx',?3)",
                params![id, date, b"{}".as_slice()],
            )
            .unwrap();
            c.execute(
                "INSERT INTO report_source_ownership VALUES(?1,'daily.xlsx','folder','manual')",
                [id],
            )
            .unwrap();
            c.execute("INSERT INTO analysis_reports VALUES(?1,1,NULL,0)", [id])
                .unwrap();
            c.execute("INSERT INTO analysis_orgs VALUES(?1,'A')", [id])
                .unwrap();
        }
        let rev = s.revision().unwrap();
        let all = s
            .unified_quality_page(rev, &UnifiedQualityFilter::default(), 0, 1)
            .unwrap();
        assert_eq!(all.total, 2);
        assert_eq!(all.next_offset, Some(1));
        assert_eq!(all.counts["missing"], 1);
        assert_eq!(all.counts["duplicate"], 1);
        let missing = s
            .unified_quality_page(
                rev,
                &UnifiedQualityFilter {
                    kind: Some("missing".into()),
                    organization: Some("A".into()),
                    ..Default::default()
                },
                0,
                50,
            )
            .unwrap();
        assert_eq!(missing.issues[0]["date"], "2024-01-02");
        assert!(s
            .unified_quality_page(
                rev,
                &UnifiedQualityFilter {
                    organization: Some("B".into()),
                    ..Default::default()
                },
                0,
                50
            )
            .unwrap()
            .issues
            .is_empty());
    }

    #[test]
    fn quality_gaps_require_a_confirmed_source_and_do_not_extend_past_its_last_date() {
        let root = tempfile::tempdir().unwrap();
        let store = Storage::new(root.path().into()).unwrap();
        let conn = store.connect().unwrap();
        for (id, kind, date, end, name, folder) in [
            (
                "a",
                "day",
                "2024-01-01",
                "2024-01-01",
                "same.xlsx",
                Some("first"),
            ),
            (
                "b",
                "day",
                "2024-01-03",
                "2024-01-03",
                "same.xlsx",
                Some("second"),
            ),
            (
                "c",
                "day",
                "2024-01-10",
                "2024-01-10",
                "real.xlsx",
                Some("first"),
            ),
            (
                "d",
                "day",
                "2024-01-12",
                "2024-01-12",
                "real.xlsx",
                Some("first"),
            ),
            (
                "e",
                "day",
                "2024-01-11",
                "2024-01-11",
                "real.xlsx",
                Some("second"),
            ),
            (
                "undated-a",
                "day",
                "2024-01-14",
                "2024-01-14",
                "old.xlsx",
                None,
            ),
            (
                "undated-b",
                "day",
                "2024-01-16",
                "2024-01-16",
                "old.xlsx",
                None,
            ),
            (
                "w1",
                "week",
                "2024-02-01",
                "2024-02-07",
                "short.xlsx",
                Some("first"),
            ),
            (
                "w2",
                "week",
                "2024-02-03",
                "2024-02-09",
                "short.xlsx",
                Some("first"),
            ),
            (
                "w3",
                "week",
                "2024-03-04",
                "2024-03-10",
                "weekly.xlsx",
                Some("first"),
            ),
            (
                "w4",
                "week",
                "2024-03-18",
                "2024-03-24",
                "weekly.xlsx",
                Some("first"),
            ),
            (
                "z1",
                "day",
                "2024-04-01",
                "2024-04-01",
                "zero.xlsx",
                Some("first"),
            ),
            (
                "z2",
                "day",
                "2024-04-02",
                "2024-04-02",
                "zero.xlsx",
                Some("first"),
            ),
            (
                "z3",
                "day",
                "2024-04-03",
                "2024-04-03",
                "zero.xlsx",
                Some("first"),
            ),
            (
                "u1",
                "day",
                "2024-05-01",
                "2024-05-01",
                "unknown.xlsx",
                Some("first"),
            ),
            (
                "u2",
                "day",
                "2024-05-02",
                "2024-05-02",
                "unknown.xlsx",
                Some("first"),
            ),
            (
                "u3",
                "day",
                "2024-05-03",
                "2024-05-03",
                "unknown.xlsx",
                Some("first"),
            ),
            (
                "collision-a1",
                "day",
                "2024-06-01",
                "2024-06-01",
                "similar.xlsx",
                Some("first"),
            ),
            (
                "collision-a2",
                "day",
                "2024-06-03",
                "2024-06-03",
                "similar.xlsx",
                Some("first"),
            ),
            (
                "collision-b1",
                "day",
                "2024-05-31",
                "2024-05-31",
                "similar.xlsx",
                Some("second"),
            ),
            (
                "collision-b2",
                "day",
                "2024-06-04",
                "2024-06-04",
                "similar.xlsx",
                Some("second"),
            ),
        ] {
            let (count, amount) = match id {
                "z2" => (0, Some(0)),
                "u2" => (1, None),
                _ => (1, Some(7)),
            };
            let doc = json!({"id":id,"type":kind,"start":date,"end":end,"organizations":["A"],
            "rows":[{"organization":"A","work":"Работа","count":count,"amount":amount}]});
            conn.execute(
                "INSERT INTO reports VALUES(?1,?2,?3,?4,?5,?6)",
                params![id, kind, date, end, name, serde_json::to_vec(&doc).unwrap()],
            )
            .unwrap();
            store
                .analysis_index_report(id, store.revision().unwrap())
                .unwrap();
            if let Some(folder) = folder {
                conn.execute(
                    "INSERT INTO report_source_ownership VALUES(?1,?2,?3,'manual')",
                    params![id, name, folder],
                )
                .unwrap();
            }
        }
        let revision = store.revision().unwrap();
        let filter = UnifiedQualityFilter {
            kind: Some("missing".into()),
            ..Default::default()
        };
        let page = store
            .unified_quality_page(revision, &filter, 0, 50)
            .unwrap();
        let gaps: Vec<_> = page
            .issues
            .iter()
            .map(|issue| {
                (
                    issue["source_name"].as_str().unwrap(),
                    issue["date"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            gaps,
            [
                ("similar.xlsx", "2024-06-03"),
                ("similar.xlsx", "2024-06-02"),
                ("similar.xlsx", "2024-06-02"),
                ("similar.xlsx", "2024-06-01"),
                ("weekly.xlsx", "2024-03-11"),
                ("real.xlsx", "2024-01-11"),
            ]
        );
        for (row, suffix) in [
            (1, "Одноимённый источник 1 из 2."),
            (2, "Одноимённый источник 2 из 2."),
        ] {
            assert!(page.issues[row]["reason"]
                .as_str()
                .unwrap()
                .ends_with(suffix));
        }
        assert!(!page.issues[0]["reason"]
            .as_str()
            .unwrap()
            .contains("Одноимённый источник"));
    }
    #[test]
    fn conflict_pairs_survive_either_member_date_and_source_filters() {
        let d = tempfile::tempdir().unwrap();
        let s = Storage::new(d.path().into()).unwrap();
        let c = s.connect().unwrap();
        for (id, kind, start, end, source) in [
            ("a", "week", "2024-11-01", "2024-11-07", "alpha.xlsx"),
            ("b", "week", "2024-11-02", "2024-11-08", "beta.xlsx"),
            ("c", "month", "2024-11-01", "2024-11-30", "gamma.xlsx"),
            ("d", "month", "2024-11-01", "2024-11-30", "delta.xlsx"),
        ] {
            c.execute(
                "INSERT INTO reports VALUES(?1,?2,?3,?4,?5,?6)",
                params![id, kind, start, end, source, b"{}".as_slice()],
            )
            .unwrap();
            c.execute("INSERT INTO analysis_reports VALUES(?1,1,NULL,0)", [id])
                .unwrap();
            c.execute("INSERT INTO analysis_orgs VALUES(?1,'A')", [id])
                .unwrap();
        }
        let rev = s.revision().unwrap();
        for (kind, report_type, date, source, id) in [
            ("overlap", "week", "2024-11-01", "alpha.xlsx", "a"),
            ("overlap", "week", "2024-11-02", "beta.xlsx", "b"),
            ("duplicate", "month", "2024-11-01", "gamma.xlsx", "c"),
            ("duplicate", "month", "2024-11-01", "delta.xlsx", "d"),
        ] {
            for filtered_source in [None, Some(source.to_string())] {
                let f = UnifiedQualityFilter {
                    from: Some(date.into()),
                    to: Some(date.into()),
                    source: filtered_source,
                    report_type: Some(report_type.into()),
                    kind: Some(kind.into()),
                    ..Default::default()
                };
                let p = s.unified_quality_page(rev, &f, 0, 50).unwrap();
                assert_eq!(p.total, 1, "{id} {source}");
                if f.source.is_some() || report_type == "week" {
                    assert_eq!(p.issues[0]["report_id"], id);
                }
            }
        }
        let f = UnifiedQualityFilter {
            kind: Some("overlap".into()),
            search: Some("beta.xlsx".into()),
            ..Default::default()
        };
        let p = s.unified_quality_page(rev, &f, 0, 50).unwrap();
        assert_eq!(p.total, 1);
        assert_eq!(p.issues[0]["other_source_name"], "beta.xlsx");
        let all = s
            .unified_quality_page(rev, &UnifiedQualityFilter::default(), 0, 50)
            .unwrap();
        assert_eq!(all.total, 2);
        assert_eq!(all.counts["overlap"], 1);
        assert_eq!(all.counts["duplicate"], 1);
    }
    #[test]
    fn arbitrary_saved_kinds_do_not_expand_summary_counter_memory() {
        let d = tempfile::tempdir().unwrap();
        let s = Storage::new(d.path().into()).unwrap();
        let c = s.connect().unwrap();
        let issues = (0..80)
            .map(|i| json!({"type":format!("custom-{i}"),"reason":"Saved detail"}))
            .collect::<Vec<_>>();
        let doc = serde_json::to_vec(&json!({"issues":issues})).unwrap();
        c.execute(
            "INSERT INTO reports VALUES('a','day','2024-11-01','2024-11-01','source.xlsx',?1)",
            [doc],
        )
        .unwrap();
        let p = s
            .unified_quality_page(
                s.revision().unwrap(),
                &UnifiedQualityFilter::default(),
                0,
                1,
            )
            .unwrap();
        assert_eq!(p.total, 80);
        assert_eq!(p.issues.len(), 1);
        assert_eq!(p.issues[0]["kind"], "custom-0");
        assert_eq!(p.counts.len(), 1);
        assert_eq!(p.counts["other"], 80);
        assert_eq!(p.next_offset, Some(1));
    }
}

impl super::Rule {
    /// Persisted browser coordinates are zero based. Native XLSX conversion
    /// accepts one based coordinates; names remain workbook display names.
    pub fn native_wide_options(
        &self,
        organizations: [String; 4],
    ) -> Result<analiz_import_core::WideOptions, String> {
        self.validate()?;
        let mut mappings = BTreeMap::new();
        for (name, m) in self.mappings.as_ref().into_iter().flatten() {
            if mappings.len() >= 12 {
                return Err("Не более 12 ручных листов за импорт.".into());
            }
            let inc = |v: u32| {
                v.checked_add(1)
                    .ok_or_else(|| "Excel coordinate overflow".to_string())
            };
            mappings.insert(
                name.clone(),
                analiz_import_core::WideMapping {
                    work_col: inc(m.work_col)?,
                    header_row: inc(m.header_row)?,
                    first_day_col: inc(m.first_day_col)?,
                    total_count_col: m.total_count_col.map(inc).transpose()?,
                    total_amount_col: m.total_amount_col.map(inc).transpose()?,
                },
            );
        }
        Ok(analiz_import_core::WideOptions {
            kind: self.kind.clone(),
            start: (!self.start.is_empty()).then(|| self.start.clone()),
            year: self.year.map(i32::from),
            sheets: self.sheets.clone().unwrap_or_default(),
            mappings,
            organizations,
            sequential_periods: BTreeMap::new(),
        })
    }
    pub fn native_legacy_sheet(&self, book: &[(String, String)]) -> Result<String, String> {
        if !self.sheet.is_empty() {
            return book
                .iter()
                .find(|(name, _)| name == &self.sheet)
                .map(|(_, component)| component.clone())
                .ok_or_else(|| "Выбранный лист Excel не найден.".into());
        }
        match book {
            [(_, component)] => Ok(component.clone()),
            _ => Err("Несколько листов Excel требуют ручного выбора.".into()),
        }
    }
}
#[cfg(test)]
mod folder_rule_tests {
    use super::*;
    #[test]
    fn advanced_rule_coordinates_translate_once_and_preserve_names() {
        let rule:super::super::Rule=serde_json::from_value(json!({"format":"daily-wide","type":"day","start":"","sheet":"","year":2024,"sheets":["Дневные"],"mappings":{"Дневные":{"workCol":0,"headerRow":1,"firstDayCol":1,"totalCountCol":5,"totalAmountCol":6}}})).unwrap();
        let options = rule
            .native_wide_options(["A".into(), "B".into(), "C".into(), "D".into()])
            .unwrap();
        let m = &options.mappings["Дневные"];
        assert_eq!(options.sheets, vec!["Дневные"]);
        assert_eq!(m.work_col, 1);
        assert_eq!(m.header_row, 2);
        assert_eq!(m.first_day_col, 2);
        assert_eq!(m.total_count_col, Some(6));
        assert_eq!(m.total_amount_col, Some(7));
        assert_eq!(options.year, Some(2024));
    }
    #[test]
    fn folder_legacy_resolves_actual_relationship_and_rejects_ambiguity() {
        let mut rule = super::super::Rule {
            kind: "day".into(),
            start: "2024-01-01".into(),
            ..Default::default()
        };
        let book = vec![
            ("Другой".into(), "xl/worksheets/custom.xml".into()),
            ("Отчёт".into(), "xl/worksheets/sheet7.xml".into()),
        ];
        assert!(rule.native_legacy_sheet(&book).is_err());
        rule.sheet = "Отчёт".into();
        assert_eq!(
            rule.native_legacy_sheet(&book).unwrap(),
            "xl/worksheets/sheet7.xml"
        );
        rule.sheet = "Нет".into();
        assert!(rule.native_legacy_sheet(&book).is_err());
    }
    #[test]
    fn malformed_advanced_coordinates_are_rejected() {
        let mut rule:super::super::Rule=serde_json::from_value(json!({"format":"daily-wide","type":"day","start":"","sheet":"","mappings":{"Data":{"workCol":2048,"headerRow":0,"firstDayCol":1}}})).unwrap();
        assert!(rule
            .native_wide_options(["A".into(), "B".into(), "C".into(), "D".into()])
            .is_err());
        rule.mappings = None;
        let options = rule
            .native_wide_options(["A".into(), "B".into(), "C".into(), "D".into()])
            .unwrap();
        assert!(options.mappings.is_empty());
    }
    #[test]
    fn saved_auto_rule_uses_native_detector_for_daily_and_ordinary_books() {
        use std::{
            io::Write,
            sync::{atomic::AtomicBool, Arc},
        };
        let daily = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Работа</t></is></c><c r="B1" t="inlineStr"><is><t>2024-01-01</t></is></c><c r="D1" t="inlineStr"><is><t>2024-01-02</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Работа</t></is></c><c r="B2" t="inlineStr"><is><t>Количество</t></is></c><c r="C2" t="inlineStr"><is><t>Сумма</t></is></c><c r="D2" t="inlineStr"><is><t>Количество</t></is></c><c r="E2" t="inlineStr"><is><t>Сумма</t></is></c></row>"#;
        let ordinary = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Работа</t></is></c><c r="B1" t="inlineStr"><is><t>Количество</t></is></c><c r="C1" t="inlineStr"><is><t>Сумма</t></is></c><c r="D1" t="inlineStr"><is><t>Работа</t></is></c><c r="E1" t="inlineStr"><is><t>Количество</t></is></c><c r="F1" t="inlineStr"><is><t>Сумма</t></is></c></row>"#;
        for (header, expected) in [(daily, true), (ordinary, false)] {
            let d = tempfile::tempdir().unwrap();
            let source = d.path().join("auto.xlsx");
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&source).unwrap());
            zip.start_file(
                "xl/worksheets/custom.xml",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            write!(zip,"<worksheet><sheetData>{header}<row r=\"3\"><c r=\"A3\" t=\"inlineStr\"><is><t>A</t></is></c></row><row r=\"4\"><c r=\"A4\" t=\"inlineStr\"><is><t>Service</t></is></c><c r=\"B4\"><v>2</v></c><c r=\"C4\"><v>20</v></c></row></sheetData></worksheet>").unwrap();
            for (name, xml) in [
                (
                    "xl/workbook.xml",
                    r#"<workbook xmlns:r="r"><sheets><sheet name="Second" r:id="r7"/></sheets></workbook>"#,
                ),
                (
                    "xl/_rels/workbook.xml.rels",
                    r#"<Relationships><Relationship Id="r7" Target="/xl/worksheets/custom.xml" Type="worksheet"/></Relationships>"#,
                ),
            ] {
                zip.start_file(name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(xml.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
            let rule: super::super::Rule = serde_json::from_value(
                json!({"format":"auto","type":"week","start":"2024-02-05","sheet":"Second"}),
            )
            .unwrap();
            let options = rule
                .native_wide_options(["A".into(), "B".into(), "C".into(), "D".into()])
                .unwrap();
            let area = analiz_import_core::StageArea::open(d.path().join("stage")).unwrap();
            let cancel = Arc::new(AtomicBool::new(false));
            let mut stage = area
                .ingest(
                    &source,
                    analiz_import_core::Limits::default(),
                    &cancel,
                    |_| {},
                )
                .unwrap();
            let found = stage.detect_wide(&options, cancel).unwrap();
            assert_eq!(!found.is_empty(), expected);
            assert_eq!(
                rule.native_legacy_sheet(&stage.sheet_names().unwrap())
                    .unwrap(),
                "xl/worksheets/custom.xml"
            );
            if expected {
                assert_eq!(found[0].name, "Second");
            }
        }
    }
    #[test]
    fn translated_saved_mapping_converts_real_xlsx_with_display_sheet_name() {
        use std::{
            io::Write,
            sync::{atomic::AtomicBool, Arc},
        };
        let d = tempfile::tempdir().unwrap();
        let source = d.path().join("advanced.xlsx");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&source).unwrap());
        let worksheet = r#"<worksheet><sheetData><row r="1"><c r="B1" t="inlineStr"><is><t>2024-01-01</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Работа</t></is></c><c r="B2" t="inlineStr"><is><t>Количество</t></is></c><c r="C2" t="inlineStr"><is><t>Сумма</t></is></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>A</t></is></c></row><row r="4"><c r="A4" t="inlineStr"><is><t>Service</t></is></c><c r="B4"><v>2</v></c><c r="C4"><v>20</v></c></row></sheetData></worksheet>"#;
        for (name, xml) in [
            ("xl/worksheets/custom.xml", worksheet),
            (
                "xl/workbook.xml",
                r#"<workbook xmlns:r="r"><sheets><sheet name="Отчёт" r:id="r7"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="r7" Target="/xl/worksheets/custom.xml" Type="worksheet"/></Relationships>"#,
            ),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        let rule:super::super::Rule=serde_json::from_value(json!({"format":"daily-wide","type":"day","start":"","sheet":"","year":2024,"sheets":["Отчёт"],"mappings":{"Отчёт":{"workCol":0,"headerRow":1,"firstDayCol":1}}})).unwrap();
        let options = rule
            .native_wide_options(["A".into(), "B".into(), "C".into(), "D".into()])
            .unwrap();
        let area = analiz_import_core::StageArea::open(d.path().join("stage")).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut stage = area
            .ingest(
                &source,
                analiz_import_core::Limits::default(),
                &cancel,
                |_| {},
            )
            .unwrap();
        assert_eq!(
            rule.native_legacy_sheet(&stage.sheet_names().unwrap())
                .unwrap(),
            "xl/worksheets/custom.xml"
        );
        let detected = stage.detect_wide(&options, cancel.clone()).unwrap();
        assert_eq!(detected[0].name, "Отчёт");
        stage.convert_wide(&options, cancel, |_| {}).unwrap();
        let reports = stage.report_page(0, 50).unwrap();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].start, "2024-01-01");
        assert_eq!(reports[0].count, Some(2.));
        assert_eq!(reports[0].amount, Some(20.));
    }
}

#[path = "prepared_quality.rs"]
mod prepared_quality;
