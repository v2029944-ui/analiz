//! Independent current/baseline intervals over real work × organization facts.
use super::*;

const REFERENCE_CHANGES_PAGE_SIZE: i64 = 50;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReferenceChangesRequest {
    pub revision: i64,
    pub report_type: String,
    pub from: String,
    pub to: String,
    pub base_from: String,
    pub base_to: String,
    pub organizations: Vec<String>,
    pub metric: String,
    pub percent: f64,
    pub min_count: f64,
    pub min_amount: f64,
    pub kind: String,
    pub search: String,
    pub sort: String,
    pub page: u32,
}
/// One captured day-only input for the reference changes table and CSV.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailyChangesRequest {
    pub scope: DailySummaryRequest,
    pub metric: String,
    pub percent: f64,
    pub min_count: f64,
    pub min_amount: f64,
    pub kind: String,
    pub search: String,
    pub sort: String,
    pub page: u32,
}

impl DailyChangesRequest {
    fn validated_query(
        &self,
    ) -> Result<(&DailySummaryRequest, ReferenceChangesRequest), AnalysisReadError> {
        let query = ReferenceChangesRequest {
            revision: self.scope.revision,
            report_type: "day".into(),
            from: self.scope.current.from.clone(),
            to: self.scope.current.to.clone(),
            base_from: self.scope.base.from.clone(),
            base_to: self.scope.base.to.clone(),
            organizations: self.scope.organizations.clone(),
            metric: self.metric.clone(),
            percent: self.percent,
            min_count: self.min_count,
            min_amount: self.min_amount,
            kind: self.kind.clone(),
            search: self.search.clone(),
            sort: self.sort.clone(),
            page: self.page,
        };
        query.validate()?;
        Ok((&self.scope, query))
    }
}

#[derive(Debug, Serialize)]
pub struct ReferenceChangeRow {
    pub name: String,
    pub org: String,
    pub before: Option<f64>,
    pub after: Option<f64>,
    pub delta: Option<f64>,
    pub percent: Option<f64>,
}
#[derive(Debug, Serialize)]
pub struct ReferenceChangeCounts {
    pub up: i64,
    pub down: i64,
    pub new: i64,
    pub gone: i64,
}
#[derive(Debug, Serialize)]
pub struct ReferenceChangesPage {
    pub rows: Vec<ReferenceChangeRow>,
    pub total: i64,
    pub searched: i64,
    pub significant: i64,
    pub default_total: i64,
    pub searched_up: i64,
    pub searched_down: i64,
    pub counts: ReferenceChangeCounts,
    pub leader: Option<ReferenceChangeRow>,
    pub comparable: Vec<String>,
    pub partial_fallback: bool,
}
impl ReferenceChangesRequest {
    fn validate(&self) -> Result<(), String> {
        if !(1..=100).contains(&self.organizations.len())
            || self.organizations.iter().collect::<BTreeSet<_>>().len() != self.organizations.len()
            || self
                .organizations
                .iter()
                .any(|v| v.is_empty() || v.len() > BOUND)
            || !matches!(self.metric.as_str(), "count" | "amount")
            || !matches!(
                self.kind.as_str(),
                "significant" | "all" | "up" | "down" | "new" | "gone"
            )
            || !matches!(self.sort.as_str(), "delta" | "percent" | "name")
            || self.search.len() > 512
            || i64::from(self.page) * REFERENCE_CHANGES_PAGE_SIZE > i64::from(i32::MAX)
            || [self.percent, self.min_count, self.min_amount]
                .iter()
                .any(|n| !n.is_finite() || *n < 0.)
        {
            return Err("Invalid reference changes query".into());
        }
        for query in [self.current(), self.baseline()] {
            let (first, last) = range_bounds(&self.report_type, &query)?;
            if (last - first).num_days() > 3660 {
                return Err("Select up to ten years per interval".into());
            }
        }
        Ok(())
    }
    fn current(&self) -> RangeQuery {
        RangeQuery {
            from: self.from.clone(),
            to: self.to.clone(),
        }
    }
    fn baseline(&self) -> RangeQuery {
        RangeQuery {
            from: self.base_from.clone(),
            to: self.base_to.clone(),
        }
    }
}
fn periods(c: &Connection, s: &AnalysisScope, q: &RangeQuery, slot: i64) -> Result<(), String> {
    let (mut current, last) = range_bounds(&s.report_type, q)?;
    loop {
        c.execute(
            "INSERT INTO an_periods VALUES(?1,?2)",
            params![slot, current.to_string()],
        )
        .map_err(err)?;
        if current == last {
            break;
        }
        current = shift(&s.report_type, current, 1)?;
    }
    c.execute("INSERT INTO an_missing SELECT ?1,f.item,p.start FROM analysis_filter_items f CROSS JOIN an_periods p LEFT JOIN an_valid v ON v.org=f.item AND v.start=p.start WHERE f.id=?2 AND p.slot=?1 AND v.report_id IS NULL",params![slot,s.organizations]).map_err(err)?;
    Ok(())
}
fn prepare_reference_values(
    c: &Connection,
    q: &ReferenceChangesRequest,
    s: &AnalysisScope,
) -> Result<(), String> {
    analysis_presentation::presentation_functions(c)?;
    periods(c, s, &q.baseline(), 1)?;
    periods(c, s, &q.current(), 2)?;
    c.execute_batch("CREATE TEMP TABLE ref_orgs(org TEXT PRIMARY KEY) WITHOUT ROWID;
        CREATE TEMP TABLE ref_values(slot INTEGER,org TEXT,name TEXT,count REAL,amount REAL,known_amount REAL,paired_count REAL,paired_amount REAL,quantity_incomplete INTEGER,PRIMARY KEY(slot,org,name)) WITHOUT ROWID;").map_err(err)?;
    c.execute("INSERT INTO ref_orgs SELECT f.item FROM analysis_filter_items f WHERE f.id=?1 AND NOT EXISTS(SELECT 1 FROM an_missing m WHERE m.org=f.item)",[&s.organizations]).map_err(err)?;
    c.execute_batch("INSERT INTO ref_values SELECT p.slot,v.org,x.work,sum(x.count),CASE WHEN COUNT(x.amount)=COUNT(*) THEN SUM(x.amount) END,SUM(x.amount),SUM(x.count) FILTER (WHERE x.amount IS NOT NULL),
        SUM(x.amount) FILTER (WHERE x.count IS NOT NULL),COUNT(x.count)<COUNT(*)
        FROM an_valid v JOIN an_periods p ON p.start=v.start
        JOIN report_rows x ON x.report_id=v.report_id AND x.organization=v.org GROUP BY p.slot,v.org,x.work;").map_err(err)?;
    validate_numbers(c, "SELECT count,amount FROM ref_values")?;
    validate_numbers(c, "SELECT count,known_amount FROM ref_values")
}
fn prepare_reference(
    c: &Connection,
    q: &ReferenceChangesRequest,
    s: &AnalysisScope,
) -> Result<(), String> {
    prepare_reference_values(c, q, s)?;
    c.execute_batch("CREATE TEMP TABLE ref_changes(name TEXT,org TEXT,before REAL,after REAL,delta REAL,percent REAL,kind TEXT,PRIMARY KEY(name,org)) WITHOUT ROWID;").map_err(err)?;
    let mut statement=c.prepare("WITH keys AS (SELECT DISTINCT org,name FROM ref_values),
        coverage AS (
            SELECT p.slot,v.org,NOT EXISTS(
                SELECT 1 FROM an_missing m WHERE m.slot=p.slot AND m.org=v.org
            ) AS complete
            FROM an_valid v JOIN an_periods p ON v.start=p.start GROUP BY p.slot,v.org
        )
        SELECT k.name,k.org,CASE WHEN b.name IS NULL THEN 0.0 ELSE b.count END,CASE WHEN b.name IS NULL THEN 0 ELSE b.amount END,
               CASE WHEN a.name IS NULL THEN 0.0 ELSE a.count END,CASE WHEN a.name IS NULL THEN 0 ELSE a.amount END,
               b.known_amount,a.known_amount,b.name IS NOT NULL OR coalesce(bp.complete,0),
               a.name IS NOT NULL OR coalesce(ap.complete,0),coalesce(bp.complete,0),coalesce(ap.complete,0)
        FROM keys k LEFT JOIN ref_values b ON b.org=k.org AND b.name=k.name AND b.slot=1
        LEFT JOIN ref_values a ON a.org=k.org AND a.name=k.name AND a.slot=2
        LEFT JOIN coverage bp ON bp.org=k.org AND bp.slot=1
        LEFT JOIN coverage ap ON ap.org=k.org AND ap.slot=2").map_err(err)?;
    let mut rows = statement.query([]).map_err(err)?;
    let mut put = c
        .prepare("INSERT INTO ref_changes VALUES(?1,?2,?3,?4,?5,?6,?7)")
        .map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        let name: String = row.get(0).map_err(err)?;
        let org: String = row.get(1).map_err(err)?;
        let bc: Option<f64> = row.get(2).map_err(err)?;
        let ba: Option<f64> = row.get(3).map_err(err)?;
        let ac: Option<f64> = row.get(4).map_err(err)?;
        let aa: Option<f64> = row.get(5).map_err(err)?;
        let before = observed_totals(bc, ba, row.get(6).map_err(err)?, row.get(8).map_err(err)?)?;
        let after = observed_totals(ac, aa, row.get(7).map_err(err)?, row.get(9).map_err(err)?)?;
        let before_complete: bool = row.get(10).map_err(err)?;
        let after_complete: bool = row.get(11).map_err(err)?;
        let (old, new, available_pair, minimum) = if q.metric == "count" {
            (
                before.count,
                after.count,
                before.count.zip(after.count),
                q.min_count,
            )
        } else {
            (
                before.amount,
                after.amount,
                before.amount.zip(after.amount),
                q.min_amount,
            )
        };
        // A zero can only demonstrate absence on a side with observed reports.
        let both_observed =
            row.get::<_, bool>(8).map_err(err)? && row.get::<_, bool>(9).map_err(err)?;
        let status = bc
            .zip(ac)
            .map(|(bc, ac)| {
                status_with_observed_amounts(bc, ba, ac, aa, before.amount, after.amount)
            })
            .unwrap_or("");
        let lifecycle = if both_observed && matches!(status, "new" | "gone") {
            status
        } else {
            ""
        };
        let Some((b, a)) = available_pair.filter(|_| both_observed) else {
            put.execute(params![
                name,
                org,
                old,
                new,
                None::<f64>,
                None::<f64>,
                lifecycle
            ])
            .map_err(err)?;
            continue;
        };
        let value = measure(b, a, minimum, q.percent)?;
        let kind = if !lifecycle.is_empty() {
            lifecycle
        } else if (b != 0. || q.percent == 0. || !(before_complete && after_complete))
            && value.significant
        {
            if value.delta > 0. {
                "up"
            } else {
                "down"
            }
        } else {
            ""
        };
        put.execute(params![
            name,
            org,
            old,
            new,
            value.delta,
            value.percent,
            kind
        ])
        .map_err(err)?;
    }
    Ok(())
}
fn order(q: &ReferenceChangesRequest) -> &'static str {
    match q.sort.as_str() {
        "percent"=>"(percent IS NULL),abs(percent) DESC,abs(delta) DESC,name COLLATE classic_ru,org COLLATE classic_ru,name,org",
        "name"=>"name COLLATE classic_ru,org COLLATE classic_ru,name,org",
        _=>"abs(delta) DESC,name COLLATE classic_ru,org COLLATE classic_ru,name,org",
    }
}
// The default view also shows observations for which a delta cannot be computed.
// Keep the counters, paged table, CSV and print on the same predicate.
const DEFAULT_CHANGE_FILTER: &str =
    "(kind<>'' OR (delta IS NULL AND (before IS NOT NULL OR after IS NOT NULL)))";
fn change_kind_filter() -> String {
    format!("(?1='all' OR (?1='significant' AND {DEFAULT_CHANGE_FILTER}) OR kind=?1)")
}
fn change_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ReferenceChangeRow> {
    Ok(ReferenceChangeRow {
        name: row.get(0)?,
        org: row.get(1)?,
        before: row.get(2)?,
        after: row.get(3)?,
        delta: row.get(4)?,
        percent: row.get(5)?,
    })
}
fn comparable_organizations(c: &Connection, scope: &AnalysisScope) -> Result<Vec<String>, String> {
    let mut stmt = c.prepare("SELECT f.item FROM analysis_filter_items f JOIN ref_orgs o ON o.org=f.item WHERE f.id=?1 ORDER BY f.ordinal").map_err(err)?;
    let rows = stmt
        .query_map([&scope.organizations], |row| row.get(0))
        .map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn filtered_rows_sql(q: &ReferenceChangesRequest) -> String {
    format!("SELECT name,org,before,after,delta,percent FROM ref_changes WHERE {} AND (?2='' OR instr(classic_normalized(name),?2)>0) ORDER BY {}", change_kind_filter(), order(q))
}

const PAIRED_AVERAGE: &str = "Среднее по заполненным строкам";
const KNOWN_RATIO: &str = "Известная сумма / всё количество";

fn known_ratio(totals: &AnalysisTotals) -> Option<f64> {
    totals
        .amount
        .zip(totals.count.filter(|count| *count > 0.))
        .map(|(amount, count)| amount / count)
        .filter(|value| value.is_finite())
}

fn comparison_csv_context(
    writer: &mut impl Write,
    c: &Connection,
    q: &ReferenceChangesRequest,
    s: &AnalysisScope,
    title: &str,
    daily_data: Option<&DailyDataScope>,
) -> Result<(AnalysisTotals, AnalysisTotals), String> {
    write_comparison_context(writer, c, q, s, title, daily_data, false)
}

fn write_comparison_context(
    writer: &mut impl Write,
    c: &Connection,
    q: &ReferenceChangesRequest,
    s: &AnalysisScope,
    title: &str,
    daily_data: Option<&DailyDataScope>,
    paired_averages: bool,
) -> Result<(AnalysisTotals, AnalysisTotals), String> {
    use Cell::{Number, Text};
    let current_end = end(&q.report_type, date(&q.to)?)?.to_string();
    let baseline_end = end(&q.report_type, date(&q.base_to)?)?.to_string();
    csv_record(writer, &[Text(title), Text(&q.from), Text(&current_end)])?;
    csv_record(
        writer,
        &[
            Text("База сравнения"),
            Text(&q.base_from),
            Text(&baseline_end),
        ],
    )?;
    csv_record(
        writer,
        &[Text("Тип исходных отчётов"), Text(&q.report_type)],
    )?;
    super::csv::source_context(writer, c, daily_data.map(|data| (data, q.revision)))?;
    csv_record(writer, &[Text("Область работ"), Text("Все работы")])?;
    csv_record(
        writer,
        &[
            Text("Выбранные подразделения"),
            Text(&q.organizations.join(", ")),
        ],
    )?;
    let members = c
        .prepare(
            "SELECT f.item,
        NOT EXISTS(SELECT 1 FROM an_missing m WHERE m.org=f.item AND m.slot=1),
        NOT EXISTS(SELECT 1 FROM an_missing m WHERE m.org=f.item AND m.slot=2)
        FROM analysis_filter_items f WHERE f.id=?1 ORDER BY f.ordinal",
        )
        .map_err(err)?
        .query_map([&s.organizations], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, bool>(1)?,
                row.get::<_, bool>(2)?,
            ))
        })
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    let included: Vec<_> = members
        .iter()
        .filter(|(_, before, after)| *before && *after)
        .map(|(org, _, _)| org.as_str())
        .collect();
    csv_record(
        writer,
        &[
            Text("Подразделения с полными отчётами"),
            Number(Some(included.len() as f64)),
            Number(Some(members.len() as f64)),
            Text(&included.join(", ")),
        ],
    )?;
    csv_record(writer,&[Text("Выборка сравнения"),Text("Сводные итоги учитывают доступные отчёты выбранных подразделений. Пропуск не означает ноль.")])?;
    for (org, before, after) in &members {
        let reason = match (*before, *after) {
            (true, true) => "полные отчёты за оба интервала",
            (false, false) => "неполные базовый и анализируемый интервалы",
            (false, true) => "неполный базовый интервал",
            (true, false) => "неполный анализируемый интервал",
        };
        csv_record(writer, &[Text("Состав сравнения"), Text(org), Text(reason)])?;
    }
    let observed = |slot| -> Result<(AnalysisTotals, bool), String> {
        let (count, amount, known_amount, paired_count, paired_amount, incomplete) = c.query_row("SELECT CASE WHEN COUNT(*)=0 THEN 0.0 ELSE SUM(count) END,
            CASE WHEN COUNT(*)=0 THEN 0 WHEN COUNT(amount)=COUNT(*) THEN SUM(amount) END,
            SUM(known_amount), SUM(paired_count),SUM(paired_amount),COALESCE(MAX(quantity_incomplete),0) FROM ref_values WHERE slot=?1", [slot],
            |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?))).map_err(err)?;
        let has_reports = observed_reports(c, slot, None)?;
        let totals = paired_quantity_totals(
            count,
            amount,
            known_amount,
            (paired_count, paired_amount),
            incomplete,
            has_reports,
        )?;
        Ok((totals, has_reports && amount.is_none()))
    };
    let (before, missing_before) = observed(1)?;
    let (after, missing_after) = observed(2)?;
    if (missing_before || missing_after) && before.amount.is_some() && after.amount.is_some() {
        csv_record(
            writer,
            &[
                Text("Качество данных"),
                Text("Сравниваются известные суммы. На разницу могут влиять пропуски в Excel."),
            ],
        )?;
    }
    for (label, totals) in [("База", &before), ("Анализ", &after)] {
        if let Some(paired) = totals.partial_average_quantity {
            csv_record(
                writer,
                &[
                    Text(label),
                    Text("Количество для среднего по сопоставимым строкам"),
                    Number(Some(paired)),
                    Text("Всего известно"),
                    Number(totals.count),
                ],
            )?;
        }
    }
    let average_pair = if daily_data.is_some() {
        // Apply the existing single-work rule to partial means. The CSV
        // total spans organizations, so require the same priced sample there.
        let same_sample = same_priced_sample(
            c,
            "SELECT slot,org,name FROM temp.ref_values WHERE paired_count IS NOT NULL",
        )
        .map_err(err)?;
        comparable_averages(&before, &after, same_sample)
            .filter(|_| same_sample || members.iter().all(|(_, before, after)| *before && *after))
    } else {
        before.average.zip(after.average)
    };
    csv_record(
        writer,
        &[Text("Сравнение по доступным отчётам · все работы")],
    )?;
    csv_record(
        writer,
        &[
            Text("Показатель"),
            Text("Было"),
            Text("Стало"),
            Text("Изменение"),
            Text("Изменение, %"),
        ],
    )?;
    for (label, before, after, pair) in [
        (
            "Сумма",
            before.amount,
            after.amount,
            before.amount.zip(after.amount),
        ),
        (
            "Количество",
            before.count,
            after.count,
            before.count.zip(after.count),
        ),
        (
            if paired_averages { PAIRED_AVERAGE } else { "Сумма / количество" },
            before.average,
            after.average,
            average_pair,
        ),
    ] {
        let change = pair
            .map(|(before, after)| measure(before, after, 0., 0.))
            .transpose()?;
        csv_record(
            writer,
            &[
                Text(label),
                Number(before),
                Number(after),
                Number(change.as_ref().map(|value| value.delta)),
                Number(change.and_then(|value| value.percent)),
            ],
        )?;
    }
    if paired_averages {
        csv_record(
            writer,
            &[
                Text(KNOWN_RATIO),
                Number(None),
                Number(known_ratio(&after)),
                Number(None),
                Number(None),
            ],
        )?;
    }
    csv_record(writer, &[])?;
    Ok((before, after))
}
impl Analytics<'_> {
    pub fn reference_changes(
        &self,
        q: &ReferenceChangesRequest,
        scope: &AnalysisScope,
    ) -> Result<ReferenceChangesPage, AnalysisReadError> {
        self.with_cached_snapshot(
            q.revision, scope,
            json!(["reference-changes", q.from, q.to, q.base_from, q.base_to,
                q.metric, q.percent, q.min_count, q.min_amount]),
            super::snapshot_cache::SnapshotSize::range("SELECT COUNT(DISTINCT name) FROM temp.ref_values"),
            |tx| prepare_reference(tx, q, scope),
            |tx| {
                let counts=tx.query_row("SELECT coalesce(sum(kind='up'),0),coalesce(sum(kind='down'),0),coalesce(sum(kind='new'),0),coalesce(sum(kind='gone'),0) FROM ref_changes",[],|r|Ok(ReferenceChangeCounts {up:r.get(0)?,down:r.get(1)?,new:r.get(2)?,gone:r.get(3)?}))?;
                let leader=tx.query_row("SELECT name,org,before,after,delta,percent FROM ref_changes WHERE delta IS NOT NULL ORDER BY abs(delta) DESC,name COLLATE classic_ru,org COLLATE classic_ru,name,org LIMIT 1",[],change_row).optional()?;
                let comparable=comparable_organizations(tx,scope)?;
                let search=analysis_presentation::normalized(&q.search);
                let (total,searched,significant,default_total,searched_up,searched_down)=tx.query_row(
                    &format!("SELECT count(*) FILTER (WHERE {}),
                            count(*), count(*) FILTER (WHERE kind<>''),
                            count(*) FILTER (WHERE {DEFAULT_CHANGE_FILTER}),
                            count(*) FILTER (WHERE kind='up'), count(*) FILTER (WHERE kind='down')
                     FROM ref_changes WHERE ?2='' OR instr(classic_normalized(name),?2)>0", change_kind_filter()),
                    params![q.kind,search],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))
                )?;
                let rows=tx.prepare(&(filtered_rows_sql(q)+" LIMIT ?3 OFFSET ?4"))?.query_map(params![q.kind,search,REFERENCE_CHANGES_PAGE_SIZE,i64::from(q.page)*REFERENCE_CHANGES_PAGE_SIZE],change_row)?.collect::<Result<Vec<_>,_>>()?;
                Ok(ReferenceChangesPage {rows,total,searched,significant,default_total,searched_up,searched_down,counts,leader,comparable,partial_fallback:q.kind=="significant"&&total>significant})
            },
        )
    }
    pub fn reference_changes_print(
        &self,
        q: &ReferenceChangesRequest,
        scope: &AnalysisScope,
        control: &AnalysisReadControl,
        mut send: impl FnMut(Vec<ReferenceChangeRow>) -> Result<(), String>,
    ) -> Result<Vec<String>, AnalysisReadError> {
        const BATCH_SIZE: usize = 128;
        control.check()?;
        self.with_read_control(Some(control))
            .with_snapshot(q.revision, scope, |tx| {
                prepare_reference(tx, q, scope)?;
                let mut stmt = tx.prepare(&filtered_rows_sql(q))?;
                let mut rows = stmt.query(params![
                    q.kind,
                    analysis_presentation::normalized(&q.search)
                ])?;
                let mut batch = Vec::with_capacity(BATCH_SIZE);
                while let Some(row) = rows.next()? {
                    control.check()?;
                    batch.push(change_row(row)?);
                    if batch.len() == BATCH_SIZE {
                        send(std::mem::replace(
                            &mut batch,
                            Vec::with_capacity(BATCH_SIZE),
                        ))?;
                    }
                }
                control.check()?;
                if !batch.is_empty() {
                    send(batch)?;
                }
                Ok(comparable_organizations(tx, scope)?)
            })
    }

    pub fn reference_changes_csv(
        &self,
        q: &ReferenceChangesRequest,
        scope: &AnalysisScope,
        destination: &Path,
    ) -> Result<(), AnalysisReadError> {
        if !destination.is_absolute()
            || destination.as_os_str().len() > 32767
            || !destination
                .extension()
                .and_then(|v| v.to_str())
                .is_some_and(|v| v.eq_ignore_ascii_case("csv"))
        {
            return Err("Choose an absolute CSV file path".into());
        }
        self.with_snapshot(q.revision, scope, |tx| {
            prepare_reference(tx, q, scope)?;
            crate::storage::csv_export::export_checked(destination, |writer| {
                comparison_csv_context(writer, tx, q, scope, "Анализируемый период", self.daily_data)?;
                csv_record(writer,&[Cell::Text("Качество данных"),Cell::Text("Изменения в таблице рассчитываются по доступным отчётам, если данные есть за оба интервала. Пропуски не считаются нулём.")])?;
                csv_record(writer,&[Cell::Text("Показатель строк"),Cell::Text(if q.metric=="amount"{"Сумма"}else{"Количество"})])?;
                csv_record(writer,&[Cell::Text("Фильтр позиций"),Cell::Text(&q.kind)])?;
                csv_record(writer,&[Cell::Text("Поиск работ"),Cell::Text(&q.search)])?;
                csv_record(writer,&[Cell::Text("Сортировка"),Cell::Text(&q.sort)])?;
                csv_record(writer,&[Cell::Text("Порог изменения, %"),Cell::Number(Some(q.percent))])?;
                csv_record(writer,&[Cell::Text("Минимальное количество"),Cell::Number(Some(q.min_count))])?;
                csv_record(writer,&[Cell::Text("Минимальная сумма"),Cell::Number(Some(q.min_amount))])?;
                csv_record(writer,&[])?;
                csv_record(writer,&[Cell::Text("Работа"),Cell::Text("Подразделение"),Cell::Text("Было"),Cell::Text("Стало"),Cell::Text("Изменение"),Cell::Text("%")])?;
                let mut stmt=tx.prepare(&filtered_rows_sql(q)).map_err(err)?;
                let mut rows=stmt.query(params![q.kind,analysis_presentation::normalized(&q.search)]).map_err(err)?;
                while let Some(row) = rows.next()? {
                    self.check_read_control()?;
                    let value = change_row(row)?;
                    csv_record(writer,&[Cell::Text(&value.name),Cell::Text(&value.org),Cell::Number(value.before),Cell::Number(value.after),Cell::Number(value.delta),Cell::Number(value.percent)])?;
                }
                Ok(())
            }, || self.check_read_control())
        })
    }
    pub fn reference_summary_csv(
        &self,
        q: &ReferenceChangesRequest,
        scope: &AnalysisScope,
        destination: &Path,
    ) -> Result<(), AnalysisReadError> {
        self.reference_summary_csv_with_averages(q, scope, destination, false)
    }

    pub fn reference_summary_csv_with_averages(
        &self,
        q: &ReferenceChangesRequest,
        scope: &AnalysisScope,
        destination: &Path,
        paired_averages: bool,
    ) -> Result<(), AnalysisReadError> {
        if !destination.is_absolute()
            || destination.as_os_str().len() > 32767
            || !destination
                .extension()
                .and_then(|v| v.to_str())
                .is_some_and(|v| v.eq_ignore_ascii_case("csv"))
        {
            return Err("Choose an absolute CSV file path".into());
        }
        self.with_snapshot(q.revision, scope, |tx| {
            prepare_reference_values(tx,q,scope)?;
            let order = if self.daily_data.is_some() {
                "f.ordinal"
            } else {
                "(coalesce(o.amount,o.known_amount) IS NULL),coalesce(o.amount,o.known_amount) DESC,f.item COLLATE classic_ru,f.item"
            };
            crate::storage::csv_export::export_checked(destination, |writer| {
                let (before, after) = write_comparison_context(
                    writer, tx, q, scope, "Сводка доступных данных", self.daily_data, paired_averages,
                )?;
                let average_label = if paired_averages { PAIRED_AVERAGE } else { "Сумма / количество" };
                csv_record(writer,&[Cell::Text("Наблюдаемые итоги анализируемого интервала"),Cell::Text("Все выбранные подразделения"),Cell::Text("Доли от суммы заполненных ячеек")])?;
                csv_record(writer,&[Cell::Text("Подразделение"),Cell::Text("Сумма"),Cell::Text("Количество"),Cell::Text("Доля суммы, %"),Cell::Text(average_label),Cell::Text("Состояние"),Cell::Text(if q.metric=="count" {"Изменение · Количество"} else {"Изменение · Сумма"})])?;
                let mut statement=tx.prepare(&format!("WITH observed AS (
                    SELECT p.slot,v.org,count(DISTINCT v.report_id) reports,CASE WHEN COUNT(x.row_index)=0 THEN 0.0 ELSE SUM(x.count) END count,CASE WHEN COUNT(x.row_index)=0 THEN 0 WHEN COUNT(x.amount)=COUNT(x.row_index) THEN SUM(x.amount) END amount,SUM(x.amount) known_amount,
                           SUM(x.count) FILTER (WHERE x.amount IS NOT NULL) paired_count,
                           SUM(x.amount) FILTER (WHERE x.count IS NOT NULL) paired_amount,
                           COUNT(x.count)<COUNT(x.row_index) quantity_incomplete
                    FROM an_valid v JOIN an_periods p ON p.start=v.start
                    LEFT JOIN report_rows x ON x.report_id=v.report_id AND x.organization=v.org GROUP BY p.slot,v.org)
                    SELECT f.item,coalesce(o.reports,0),o.count,o.amount,
                    NOT EXISTS(SELECT 1 FROM an_missing m WHERE m.slot=2 AND m.org=f.item),
                    (SELECT SUM(coalesce(amount,known_amount)) FROM observed WHERE slot=2),o.known_amount,o.paired_count,
                    CASE WHEN ?2='count' THEN o.count-b.count
                         ELSE coalesce(o.amount,o.known_amount)-coalesce(b.amount,b.known_amount) END,
                    o.paired_amount,COALESCE(o.quantity_incomplete,0)
                    FROM analysis_filter_items f LEFT JOIN observed o ON o.org=f.item AND o.slot=2
                    LEFT JOIN observed b ON b.org=f.item AND b.slot=1 WHERE f.id=?1
                    ORDER BY {order}"))?;
                let mut rows=statement.query(params![scope.organizations,q.metric]).map_err(err)?;
                while let Some(row)=rows.next().map_err(err)? {
                    self.check_read_control()?;
                    let org:String=row.get(0).map_err(err)?;let available:i64=row.get(1).map_err(err)?;
                    let strict_amount:Option<f64>=row.get(3).map_err(err)?;
                    let quantity_incomplete:bool=row.get(10).map_err(err)?;
                    let totals=paired_quantity_totals(row.get(2).map_err(err)?,strict_amount,row.get(6).map_err(err)?,
                        (row.get(7).map_err(err)?,row.get(9).map_err(err)?),quantity_incomplete,available>0)?;
                    let total=row.get::<_,Option<f64>>(5).map_err(err)?.map(finite).transpose()?;
                    let share=match (totals.amount,total) {(Some(a),Some(t)) if t>0.=>Some(finite(percentage(a,t))?),_=>None};
                    let complete:bool=row.get(4).map_err(err)?;
                    let state=if available==0 {"нет данных"} else if quantity_incomplete && strict_amount.is_none() {"частичные данные, есть строки без количества и без суммы"} else if quantity_incomplete {"частичные данные, есть строки без количества"} else if strict_amount.is_none() {"частичные данные, есть строки без суммы"} else if complete {"полные периоды"} else {"частичные данные"};
                    csv_record(writer,&[Cell::Text(&org),Cell::Number(totals.amount),Cell::Number(totals.count),Cell::Number(share),Cell::Number(totals.average),Cell::Text(state),Cell::Number(row.get::<_,Option<f64>>(8).map_err(err)?.map(finite).transpose()?)])?;
                }
                let (old,new)=if q.metric=="count" {(before.count,after.count)} else {(before.amount,after.amount)};
                let delta=old.zip(new).map(|(b,a)|finite(a-b)).transpose()?;
                let average = if paired_averages { after.average } else { known_ratio(&after) };
                let average_basis = match (paired_averages, average) {
                    (_, None) => "",
                    (true, Some(_)) => "По заполненным строкам",
                    (false, Some(_)) => "По доступным данным",
                };
                csv_record(writer,&[Cell::Text("Итого"),Cell::Number(after.amount),Cell::Number(after.count),
                    Cell::Number(after.amount.filter(|a|*a>0.).map(|_|100.)),Cell::Number(average),Cell::Text(average_basis),Cell::Number(delta)])?;
                Ok(())
            }, || self.check_read_control())
        })
    }
}

impl Storage {
    fn with_daily_reference_changes<T>(
        &self,
        request: &DailyChangesRequest,
        control: Option<&AnalysisReadControl>,
        read: impl FnOnce(
            &Analytics<'_>,
            &AnalysisScope,
            &ReferenceChangesRequest,
        ) -> Result<T, AnalysisReadError>,
    ) -> Result<T, AnalysisReadError> {
        let (scope, q) = request.validated_query()?;
        self.with_daily_analysis_scope(
            DailyRead {
                revision: scope.revision,
                data: &scope.data,
                organizations: &scope.organizations,
                ranges: &[&scope.base, &scope.current],
            },
            (&[], &[]),
            control,
            |analysis, scope| read(analysis, scope, &q),
        )
    }

    pub fn analysis_daily_changes(
        &self,
        request: &DailyChangesRequest,
        control: Option<&AnalysisReadControl>,
    ) -> Result<ReferenceChangesPage, AnalysisReadError> {
        self.with_daily_reference_changes(request, control, |analysis, scope, query| {
            analysis.reference_changes(query, scope)
        })
    }

    pub fn analysis_daily_changes_csv(
        &self,
        request: &DailyChangesRequest,
        destination: &Path,
        control: Option<&AnalysisReadControl>,
    ) -> Result<(), AnalysisReadError> {
        self.with_daily_reference_changes(request, control, |analysis, scope, query| {
            analysis.reference_changes_csv(query, scope, destination)
        })
    }

    pub fn analysis_daily_summary_csv(
        &self,
        request: &DailyChangesRequest,
        destination: &Path,
        control: Option<&AnalysisReadControl>,
    ) -> Result<(), AnalysisReadError> {
        self.analysis_daily_summary_csv_with_averages(request, destination, control, false)
    }

    pub fn analysis_daily_summary_csv_with_averages(
        &self,
        request: &DailyChangesRequest,
        destination: &Path,
        control: Option<&AnalysisReadControl>,
        paired_averages: bool,
    ) -> Result<(), AnalysisReadError> {
        self.with_daily_reference_changes(request, control, |analysis, scope, query| {
            analysis.reference_summary_csv_with_averages(query, scope, destination, paired_averages)
        })
    }

    pub fn analysis_daily_changes_print(
        &self,
        request: &DailyChangesRequest,
        control: &AnalysisReadControl,
        send: impl FnMut(Vec<ReferenceChangeRow>) -> Result<(), String>,
    ) -> Result<Vec<String>, AnalysisReadError> {
        self.with_daily_reference_changes(request, Some(control), |analysis, scope, query| {
            analysis.reference_changes_print(query, scope, control, send)
        })
    }

    pub fn with_reference_analysis<T, E: From<String>>(
        &self,
        q: &ReferenceChangesRequest,
        run: impl FnOnce(&Analytics<'_>, &AnalysisScope) -> Result<T, E>,
    ) -> Result<T, E> {
        q.validate()?;
        self.with_temporary_analysis_scope(q.revision, &q.report_type, &q.organizations, &[], run)
    }

    fn with_persistent_reference_scope<T>(
        &self,
        q: &ReferenceChangesRequest,
        run: impl FnOnce(&AnalysisScope) -> Result<T, String>,
    ) -> Result<T, String> {
        q.validate()?;
        let id = self.analysis_filter_create(q.revision, "organizations")?;
        let result = (|| {
            self.analysis_filter_append(q.revision, &id, &q.organizations)?;
            self.analysis_filter_seal(q.revision, &id)?;
            run(&AnalysisScope {
                report_type: q.report_type.clone(),
                organizations: id.clone(),
                names: None,
            })
        })();
        let cleanup = self.analysis_filter_delete(&id);
        match (result, cleanup) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(error), _) | (_, Err(error)) => Err(error),
        }
    }

    pub fn reference_changes(
        &self,
        q: &ReferenceChangesRequest,
    ) -> Result<ReferenceChangesPage, String> {
        self.with_persistent_reference_scope(q, |scope| {
            Ok(self.analysis().reference_changes(q, scope)?)
        })
    }

    /// Print all matching rows from one snapshot without sending an unbounded IPC response.
    pub fn reference_changes_print(
        &self,
        q: &ReferenceChangesRequest,
        control: &AnalysisReadControl,
        send: impl FnMut(Vec<ReferenceChangeRow>) -> Result<(), String>,
    ) -> Result<Vec<String>, String> {
        self.with_persistent_reference_scope(q, |scope| {
            self.analysis()
                .reference_changes_print(q, scope, control, send)
                .map_err(|error| {
                    if error == AnalysisReadError::Cancelled {
                        "Печать отменена.".into()
                    } else {
                        error.into()
                    }
                })
        })
    }

    pub fn reference_changes_csv(
        &self,
        q: &ReferenceChangesRequest,
        destination: &Path,
    ) -> Result<(), String> {
        self.with_persistent_reference_scope(q, |scope| {
            self.analysis()
                .reference_changes_csv(q, scope, destination)
                .map_err(Into::into)
        })
    }

    pub fn reference_summary_csv(
        &self,
        q: &ReferenceChangesRequest,
        destination: &Path,
    ) -> Result<(), String> {
        self.with_persistent_reference_scope(q, |scope| {
            self.analysis()
                .reference_summary_csv(q, scope, destination)
                .map_err(Into::into)
        })
    }
}
#[cfg(test)]
#[path = "../tests/reference_changes_tests.rs"]
mod tests;
