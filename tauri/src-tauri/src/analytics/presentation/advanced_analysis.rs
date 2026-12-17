//! Calendar-period facts for bounded advanced analyses. The source scope
//! determines the only report type admitted by the validated workspace.
use super::analysis_presentation;
use super::contributions::{
    observed_contribution_delta, observed_contribution_metrics, observed_contribution_rows,
    partial_contributions, percent_of,
};
use super::*;

#[path = "advanced_pattern_rows.rs"]
mod pattern_rows;
use pattern_rows::{regularity_row, usual_row};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnifiedPatternOptions {
    /// Mean of whole intervals of the same length as the selected interval.
    #[serde(default)]
    pub range_window: bool,
    /// Exact comparison interval for frequency, including non-adjacent periods.
    pub baseline: Option<RangeQuery>,
    pub search: String,
    pub status: String,
}

/// Filtered and ordered pattern rows are still in the active read transaction.
pub(super) struct PatternExport<'a> {
    pub term: &'a str,
    pub order: &'a str,
    pub used: i64,
    pub previous: i64,
    pub current_complete: bool,
    pub current_amount_incomplete: bool,
    pub base_kind: &'a str,
    pub base_from: &'a str,
    pub base_to: &'a str,
}
type PatternWriter<'a> = dyn Fn(&Connection, PatternExport<'_>) -> Result<(), String> + 'a;

#[derive(Serialize)]
pub struct AdvancedChangesPage {
    pub rows: Vec<ChangeValue>,
    pub next: Option<ChangeCursor>,
    pub summary: ChangesSummary,
    pub missing_examples: Vec<ChangePair>,
    pub first_base: Option<String>,
    pub last_current: Option<String>,
}

fn step(kind: &str, start: NaiveDate, n: i32) -> Result<NaiveDate, String> {
    if kind == "year" {
        shift("month", start, 12 * n)
    } else {
        shift(kind, start, n)
    }
}

struct Calendar {
    first: NaiveDate,
    last: NaiveDate,
    kind: String,
    bucket: &'static str,
}

impl Calendar {
    fn new(s: &AnalysisScope, q: &ChangeQuery, grouping: Option<&str>) -> Result<Self, String> {
        thresholds(q)?;
        let r = RangeQuery {
            from: q.from.clone(),
            to: q.to.clone(),
        };
        let (first, stop) = range_bounds(&s.report_type, &r)?;
        if (stop - first).num_days() > 3660 {
            return Err("Select up to ten years".into());
        }
        let kind = grouping.unwrap_or(&s.report_type);
        if grouping.is_some() {
            timeline_grouping(s, &r, grouping, 0, false)?;
        }
        let (last, bucket) = match grouping {
            Some("week") => (stop - Duration::days(6), sql_week_start!("start")),
            Some("month") => (
                stop.with_day(1).ok_or("Invalid month")?,
                "substr(start,1,7)||'-01'",
            ),
            Some("year") => (
                stop.with_ordinal(1).ok_or("Invalid year")?,
                "substr(start,1,4)||'-01-01'",
            ),
            _ => (stop, "start"),
        };
        Ok(Self {
            first,
            last,
            kind: kind.into(),
            bucket,
        })
    }

    fn current_bounds(&self, only_latest: bool) -> (NaiveDate, NaiveDate) {
        (if only_latest { self.last } else { self.first }, self.last)
    }

    fn prepare_change_facts(
        &self,
        c: &Connection,
        s: &AnalysisScope,
        q: &ChangeQuery,
    ) -> Result<(), String> {
        let lower = if q.method == "previous" {
            step(&self.kind, self.last, -1)?
        } else {
            self.first
        };
        self.facts(c, s, Some((lower.to_string(), &q.to)))
    }

    fn fill_change_periods(&self, c: &Connection, previous: bool) -> Result<(), String> {
        let first_current = if previous {
            self.last
        } else {
            step(&self.kind, self.first, 1)?
        };
        self.for_each_bucket(first_current, |current| {
            let base = step(&self.kind, current, -1)?;
            c.execute(
                "INSERT INTO an_currents VALUES(?1,?2)",
                params![current.to_string(), base.to_string()],
            )
            .map_err(err)?;
            Ok(())
        })
    }

    fn for_each_bucket(
        &self,
        mut current: NaiveDate,
        mut visit: impl FnMut(NaiveDate) -> Result<(), String>,
    ) -> Result<(), String> {
        while current <= self.last {
            visit(current)?;
            if current == self.last {
                break;
            }
            current = step(&self.kind, current, 1)?;
        }
        Ok(())
    }

    fn facts(
        &self,
        c: &Connection,
        s: &AnalysisScope,
        range: Option<(String, &str)>,
    ) -> Result<(), String> {
        let bucket = self.bucket;
        c.execute(&format!("CREATE TEMP TABLE adv_reports AS
            SELECT org,start,{bucket} label,report_id,warned FROM temp.an_valid WHERE (?1 IS NULL OR start>=?1) AND (?2 IS NULL OR start<=?2)"),
            params![range.as_ref().map(|r|&r.0),range.as_ref().map(|r|r.1)]).map_err(err)?;
        c.execute_batch("CREATE INDEX temp.adv_label_org ON adv_reports(label,org);
            CREATE TEMP TABLE adv_coverage(label TEXT,org TEXT,warned INTEGER,complete INTEGER,PRIMARY KEY(label,org)) WITHOUT ROWID;").map_err(err)?;
        let expected = match self.kind.as_str() {
            "week" if s.report_type == "day" => "7",
            "month" if s.report_type == "day" => "julianday(label,'+1 month')-julianday(label)",
            "year" if s.report_type == "day" => "julianday(label,'+1 year')-julianday(label)",
            _ => "1",
        };
        c.execute_batch(&format!("INSERT INTO adv_coverage SELECT label,org,max(warned),count(*)={expected} FROM adv_reports GROUP BY label,org;
            CREATE TEMP TABLE adv_facts(label TEXT,org TEXT,key TEXT,name TEXT,kind TEXT,count REAL,amount REAL,known_amount REAL,active INTEGER,paired_count REAL,source_work TEXT,paired_amount REAL,quantity_incomplete INTEGER,PRIMARY KEY(label,org,key)) WITHOUT ROWID;")).map_err(err)?;
        c.execute("INSERT INTO adv_facts SELECT v.label,v.org,coalesce(g.key,'work:'||x.work),coalesce(g.name,x.work),
            CASE WHEN g.key IS NULL THEN 'work' ELSE 'group' END,sum(x.count),CASE WHEN COUNT(x.amount)=COUNT(*) THEN SUM(x.amount) END,SUM(x.amount),max(x.count IS NULL OR x.count<>0 OR x.amount IS NULL OR x.amount<>0),
            SUM(x.count) FILTER (WHERE x.amount IS NOT NULL),CASE WHEN MIN(x.work) FILTER (WHERE x.amount IS NOT NULL AND x.count IS NOT NULL)=MAX(x.work) FILTER (WHERE x.amount IS NOT NULL AND x.count IS NOT NULL) THEN MIN(x.work) FILTER (WHERE x.amount IS NOT NULL AND x.count IS NOT NULL) END,
            SUM(x.amount) FILTER (WHERE x.count IS NOT NULL),COUNT(x.count)<COUNT(*)
            FROM adv_reports v JOIN report_rows x ON x.report_id=v.report_id AND x.organization=v.org LEFT JOIN an_scope_groups g ON g.work=x.work
            WHERE (?1 IS NULL OR COALESCE(g.selected, EXISTS(SELECT 1 FROM analysis_filter_items f WHERE f.id=?1 AND f.item=coalesce(g.name,x.work))))
            GROUP BY v.label,v.org,coalesce(g.key,'work:'||x.work)",[&s.names]).map_err(err)?;
        validate_numbers(c, "SELECT count,known_amount FROM adv_facts")
    }
}

pub(super) fn prepare_changes(
    c: &Connection,
    s: &AnalysisScope,
    q: &ChangeQuery,
    grouping: Option<&str>,
) -> Result<(), String> {
    prepare_calendar_changes(c, s, q, grouping, false)
}

pub(super) fn prepare_calendar_changes(
    c: &Connection,
    s: &AnalysisScope,
    q: &ChangeQuery,
    grouping: Option<&str>,
    source_scoped: bool,
) -> Result<(), String> {
    let calendar = Calendar::new(s, q, grouping)?;
    if !source_scoped && (grouping.is_none() || grouping == Some("day")) {
        return fill_changes(c, s, q);
    }
    calendar.prepare_change_facts(c, s, q)?;
    c.execute_batch("CREATE TEMP TABLE an_currents(start TEXT PRIMARY KEY,base TEXT) WITHOUT ROWID;
        CREATE TEMP TABLE an_pairs(start TEXT,base TEXT,org TEXT,base_id TEXT,current_id TEXT,warned INTEGER,partial INTEGER,base_complete INTEGER,current_complete INTEGER,PRIMARY KEY(start,org)) WITHOUT ROWID;
        CREATE TEMP TABLE an_period_values(start TEXT,org TEXT,key TEXT,name TEXT,kind TEXT,count REAL,amount REAL,known_amount REAL,paired_count REAL,source_work TEXT,paired_amount REAL,quantity_incomplete INTEGER,PRIMARY KEY(start,org,key)) WITHOUT ROWID;
        CREATE TEMP TABLE an_changes(start TEXT,base TEXT,org TEXT,key TEXT,name TEXT,kind TEXT,bc REAL,ba REAL,cc REAL,ca REAL,b_known REAL,a_known REAL,b_paired REAL,a_paired REAL,same_source_work INTEGER,base_observed INTEGER,current_observed INTEGER,b_paired_amount REAL,a_paired_amount REAL,b_incomplete INTEGER,a_incomplete INTEGER,PRIMARY KEY(start,org,key)) WITHOUT ROWID;").map_err(err)?;
    calendar.fill_change_periods(c, q.method == "previous")?;
    c.execute("INSERT INTO an_pairs SELECT p.start,p.base,f.item,b.label,v.label,coalesce(b.warned,0) OR coalesce(v.warned,0),
        b.label IS NOT NULL AND v.label IS NOT NULL AND (NOT b.complete OR NOT v.complete),
        coalesce(b.complete,0),coalesce(v.complete,0)
        FROM an_currents p CROSS JOIN analysis_filter_items f LEFT JOIN adv_coverage b ON b.label=p.base AND b.org=f.item
        LEFT JOIN adv_coverage v ON v.label=p.start AND v.org=f.item WHERE f.id=?1",[&s.organizations]).map_err(err)?;
    c.execute_batch("INSERT INTO an_period_values SELECT label,org,key,name,kind,count,amount,known_amount,paired_count,source_work,paired_amount,quantity_incomplete FROM adv_facts WHERE label IN (SELECT start FROM an_currents UNION SELECT base FROM an_currents)").map_err(err)?;
    finish_changes(c, source_scoped)
}

impl Analytics<'_> {
    pub fn advanced_changes_page(
        &self,
        revision: i64,
        s: &AnalysisScope,
        q: &ChangeQuery,
        grouping: Option<&str>,
        after: Option<&ChangeCursor>,
    ) -> Result<AdvancedChangesPage, String> {
        let mut conn = self.database.connect()?;
        let tx = conn.transaction().map_err(err)?;
        workspace(&tx, revision, s)?;
        prepare_changes(&tx, s, q, grouping)?;
        let summary = changes_summary(&tx, q)?;
        let mut stmt = tx
            .prepare(
                "SELECT start,base,org,key,name,kind,bc,ba,cc,ca,base_observed,current_observed,b_incomplete,a_incomplete FROM an_changes
            WHERE ?1 IS NULL OR (start,org,key)>(?1,?2,?3) ORDER BY start,org,key LIMIT 51",
            )
            .map_err(err)?;
        if let Some(a) = after {
            bounded(&a.org)?;
            key_bound(&a.key)?;
            date(&a.current_start)?;
        }
        let mut result = stmt
            .query(params![
                after.map(|a| &a.current_start),
                after.map(|a| &a.org),
                after.map(|a| &a.key)
            ])
            .map_err(err)?;
        let mut rows = Vec::new();
        while let Some(r) = result.next().map_err(err)? {
            rows.push(change_value(r, q)?);
        }
        let next = if rows.len() > 50 {
            rows.pop();
            rows.last().map(ChangeValue::cursor)
        } else {
            None
        };
        let (first_base, last_current) = tx
            .query_row("SELECT min(base),max(start) FROM an_currents", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map_err(err)?;
        let mut pairs = tx
            .prepare(
                "SELECT start,base,org,base_id IS NULL,current_id IS NULL,warned<>0
            FROM an_pairs WHERE base_id IS NULL OR current_id IS NULL ORDER BY start,org LIMIT 5",
            )
            .map_err(err)?;
        let missing_examples = pairs
            .query_map([], |r| {
                Ok(ChangePair {
                    current_start: r.get(0)?,
                    base_start: r.get(1)?,
                    org: r.get(2)?,
                    missing_base: r.get(3)?,
                    missing_current: r.get(4)?,
                    import_warning: r.get(5)?,
                })
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(AdvancedChangesPage {
            missing_examples,
            rows,
            next,
            summary,
            first_base,
            last_current,
        })
    }

    pub fn advanced_changes_csv(
        &self,
        revision: i64,
        s: &AnalysisScope,
        q: &ChangeQuery,
        grouping: Option<&str>,
        path: &Path,
    ) -> Result<(), String> {
        let mut conn = self.database.connect()?;
        let tx = conn.transaction().map_err(err)?;
        workspace(&tx, revision, s)?;
        prepare_changes(&tx, s, q, grouping)?;
        let coverage = changes_summary(&tx, q)?;
        export(path, |w| {
            use Cell::{Number, Text};
            let source = if grouping.is_some() {
                "daily"
            } else {
                "imported"
            };
            for (label, value) in [
                ("source", source),
                ("displayPeriod", grouping.unwrap_or(&s.report_type)),
                ("reportType", s.report_type.as_str()),
                ("from", q.from.as_str()),
                ("to", q.to.as_str()),
                ("method", q.method.as_str()),
                (
                    "nameSelection",
                    if s.names.is_some() { "selected" } else { "all" },
                ),
                ("countUnit", "Количество в единицах исходных отчётов"),
                ("amountUnit", "Сумма в единицах исходных отчётов"),
                ("averageUnit", "Сумма / количество"),
            ] {
                csv_record(w, &[Text(label), Text(value)])?;
            }
            for (label, value) in [
                ("revision", revision),
                ("comparableRows", coverage.rows),
                ("missingPairs", coverage.missing_pairs),
                ("partialPairs", coverage.partial_pairs),
                ("importWarningPairs", coverage.import_warning_pairs),
                ("invalidReports", coverage.invalid_reports),
                ("duplicateIssues", coverage.duplicate_issues),
                ("overlapIssues", coverage.overlap_issues),
            ] {
                csv_record(w, &[Text(label), Text(&value.to_string())])?;
            }
            for (label, value) in [
                ("percentThreshold", q.percent),
                ("minCount", q.min_count),
                ("minAmount", q.min_amount),
            ] {
                csv_record(w, &[Text(label), Number(Some(value))])?;
            }
            for (label, id) in [
                ("organization", Some(&s.organizations)),
                ("selectedName", s.names.as_ref()),
            ] {
                let mut stmt = tx
                    .prepare("SELECT item FROM analysis_filter_items WHERE id=?1 ORDER BY ordinal")
                    .map_err(err)?;
                let mut items = stmt.query([id]).map_err(err)?;
                while let Some(row) = items.next().map_err(err)? {
                    let value: String = row.get(0).map_err(err)?;
                    csv_record(w, &[Text(label), Text(&value)])?;
                }
            }
            let (base, last): (Option<String>, Option<String>) = tx
                .query_row("SELECT min(base),max(start) FROM an_currents", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .map_err(err)?;
            for (label, value) in [("firstBase", base), ("lastCurrent", last)] {
                csv_record(w, &[Text(label), Text(value.as_deref().unwrap_or(""))])?;
            }
            write_changes_rows(&tx, q, w)
        })
    }
}

impl Storage {
    pub fn advanced_changes_page(
        &self,
        revision: i64,
        s: &AnalysisScope,
        q: &ChangeQuery,
        grouping: Option<&str>,
        after: Option<&ChangeCursor>,
    ) -> Result<AdvancedChangesPage, String> {
        self.analysis()
            .advanced_changes_page(revision, s, q, grouping, after)
    }

    pub fn advanced_changes_csv(
        &self,
        revision: i64,
        s: &AnalysisScope,
        q: &ChangeQuery,
        grouping: Option<&str>,
        path: &Path,
    ) -> Result<(), String> {
        self.analysis()
            .advanced_changes_csv(revision, s, q, grouping, path)
    }
}

#[derive(Serialize)]
pub struct PatternPage {
    pub total_rows: i64,
    pub rows: Vec<Value>,
    pub next: Option<String>,
    pub used: i64,
    pub expected: i64,
    pub previous_used: i64,
    pub baseline_from: String,
    pub baseline_to: String,
    pub current_from: String,
    pub current_to: String,
    pub current_complete: bool,
    pub current_amount_incomplete: bool,
}

pub struct PatternQuery<'a> {
    pub revision: i64,
    pub scope: &'a AnalysisScope,
    pub selection: &'a ChangeQuery,
    pub grouping: Option<&'a str>,
    pub mode: &'a str,
    pub window: i32,
}

impl Analytics<'_> {
    pub fn advanced_patterns(
        &self,
        query: PatternQuery<'_>,
        after: Option<&str>,
    ) -> Result<PatternPage, String> {
        self.pattern_rows(query, after, None, None, None)
    }

    pub fn unified_pattern_page(
        &self,
        query: PatternQuery<'_>,
        options: &UnifiedPatternOptions,
        after: Option<&str>,
    ) -> Result<PatternPage, String> {
        self.pattern_rows(query, after, Some(options), None, None)
    }

    pub(super) fn export_pattern_rows(
        &self,
        query: PatternQuery<'_>,
        options: &UnifiedPatternOptions,
        write: &PatternWriter<'_>,
    ) -> Result<(), String> {
        self.pattern_rows(query, None, Some(options), Some(write), None)?;
        Ok(())
    }

    pub fn unified_pattern_page_at_page(
        &self,
        query: PatternQuery<'_>,
        options: &UnifiedPatternOptions,
        page_index: usize,
    ) -> Result<PatternPage, String> {
        self.pattern_rows(query, None, Some(options), None, Some(page_index))
    }

    fn pattern_rows(
        &self,
        query: PatternQuery<'_>,
        after: Option<&str>,
        options: Option<&UnifiedPatternOptions>,
        write: Option<&PatternWriter<'_>>,
        page_index: Option<usize>,
    ) -> Result<PatternPage, String> {
        if let Some(options) = options {
            validate_pattern_options(query.mode, options)?;
        }
        let calendar = query.calendar(after.filter(|_| options.is_none()))?;
        // Pattern queries prepare their own TEMP tables. Keep them on the
        // ordinary connection so retained range snapshots are left intact.
        let mut conn = self.database.connect_with_control(self.control)?;
        let tx = conn.transaction().map_err(err)?;
        self.prepare_read_scope(&tx, query.revision, query.scope)
            .map_err(err)?;
        query.execute(
            tx,
            calendar,
            PatternOutput {
                after,
                options,
                write,
                page_index,
            },
            self.control,
            self.daily_data,
        )
    }
}

struct PatternOutput<'a> {
    after: Option<&'a str>,
    options: Option<&'a UnifiedPatternOptions>,
    write: Option<&'a PatternWriter<'a>>,
    page_index: Option<usize>,
}

impl PatternQuery<'_> {
    fn calendar(&self, cursor: Option<&str>) -> Result<Calendar, String> {
        if !matches!(self.mode, "usual" | "regularity") {
            return Err("Invalid pattern mode".into());
        }
        if !(1..=120).contains(&self.window) {
            return Err("Pattern window must be between 1 and 120 periods".into());
        }
        if let Some(key) = cursor {
            key_bound(key)?;
        }
        Calendar::new(self.scope, self.selection, self.grouping)
    }

    fn execute(
        self,
        tx: rusqlite::Transaction<'_>,
        calendar: Calendar,
        output: PatternOutput<'_>,
        control: Option<&AnalysisReadControl>,
        daily_data: Option<&DailyDataScope>,
    ) -> Result<PatternPage, String> {
        let PatternQuery {
            revision,
            scope: s,
            selection: q,
            grouping,
            mode,
            window,
        } = self;
        let PatternOutput {
            after,
            options,
            write,
            page_index,
        } = output;
        let fingerprint = if let Some(options) = options {
            analysis_presentation::presentation_functions(&tx)?;
            let input = json!([q, grouping, mode, window, options]);
            let input = match daily_data {
                Some(data) => json!([input, data]),
                None => input,
            };
            Some(analysis_presentation::fingerprint(&tx, revision, s, input)?)
        } else {
            None
        };
        let cursor_offset = if let Some(fingerprint) = fingerprint.as_deref() {
            analysis_presentation::page_offset(after, fingerprint)?
        } else {
            0
        };
        let usual = mode == "usual";
        calendar.facts(&tx, s, None)?;
        tx.execute_batch("CREATE TEMP TABLE adv_complete(label TEXT PRIMARY KEY) WITHOUT ROWID;
          CREATE TEMP TABLE adv_dates(label TEXT,slot INTEGER,batch INTEGER,observed INTEGER,PRIMARY KEY(label,slot)) WITHOUT ROWID;
          CREATE TEMP TABLE adv_tail(label TEXT PRIMARY KEY,distance INTEGER) WITHOUT ROWID;
          CREATE TEMP TABLE adv_keys(key TEXT PRIMARY KEY,name TEXT,kind TEXT) WITHOUT ROWID;
          INSERT INTO adv_keys SELECT key,name,kind FROM adv_facts GROUP BY key;").map_err(err)?;
        if usual {
            tx.execute_batch("CREATE TEMP TABLE adv_combined(key TEXT,label TEXT,count REAL,amount REAL,known_amount REAL,active INTEGER,paired_count REAL,source_work TEXT,paired_amount REAL,quantity_incomplete INTEGER,PRIMARY KEY(key,label)) WITHOUT ROWID;
                INSERT INTO adv_combined SELECT key,label,sum(count),CASE WHEN COUNT(amount)=COUNT(*) THEN SUM(amount) END,SUM(known_amount),max(active),SUM(paired_count),
                    CASE WHEN COUNT(source_work)=COUNT(paired_count) AND MIN(source_work)=MAX(source_work) THEN MIN(source_work) END,SUM(paired_amount),MAX(quantity_incomplete) FROM adv_facts GROUP BY key,label;").map_err(err)?;
        } else {
            tx.execute_batch("CREATE TEMP TABLE adv_combined(key TEXT,label TEXT,active INTEGER,PRIMARY KEY(key,label)) WITHOUT ROWID;
                INSERT INTO adv_combined SELECT key,label,max(active) FROM adv_facts GROUP BY key,label;").map_err(err)?;
        }
        tx.execute("INSERT INTO adv_complete SELECT label FROM adv_coverage WHERE complete GROUP BY label HAVING count(*)=(SELECT count(*) FROM analysis_filter_items WHERE id=?1)",[&s.organizations]).map_err(err)?;
        if super::workspace::tree_indexed(&tx)? {
            tx.execute_batch(
                "INSERT INTO adv_keys
                SELECT s.key,s.name,s.kind FROM an_scope_selections s
                WHERE NOT EXISTS(SELECT 1 FROM adv_keys k WHERE k.key=s.key)",
            )
            .map_err(err)?;
        } else {
            tx.execute("INSERT INTO adv_keys SELECT coalesce(g.key,'work:'||f.item),f.item,CASE WHEN g.key IS NULL THEN 'work' ELSE 'group' END FROM analysis_filter_items f
            LEFT JOIN analysis_group_names g ON g.name=f.item WHERE f.id=?1 AND NOT EXISTS(SELECT 1 FROM adv_keys k WHERE k.name=f.item)",[&s.names]).map_err(err)?;
        }
        let available = options.is_some();
        // Unified calculations accept any valid report in a period.
        let coverage_table = if available {
            "adv_reports"
        } else {
            "adv_complete"
        };
        let mut insert_date = tx
            .prepare(&format!(
                "INSERT INTO adv_dates VALUES(?1,?2,?3,
            EXISTS(SELECT 1 FROM {coverage_table} WHERE label=?1))"
            ))
            .map_err(err)?;
        let range_window = options.is_some_and(|o| o.range_window);
        let (first, last) = calendar.current_bounds(usual && !range_window);
        let mut count = 0;
        calendar.for_each_bucket(first, |d| {
            insert_date
                .execute(params![d.to_string(), 1, 0])
                .map_err(err)?;
            count += 1;
            Ok(())
        })?;
        let sample_length = if range_window { count } else { 1 };
        let exact_baseline = options.and_then(|o| o.baseline.as_ref());
        let clipped_baseline =
            exact_baseline.is_some() && matches!(grouping, Some("week" | "month" | "year"));
        let (baseline_from, baseline_to) = if let Some(base) = exact_baseline {
            let selected = ChangeQuery {
                from: base.from.clone(),
                to: base.to.clone(),
                ..q.clone()
            };
            let baseline = Calendar::new(s, &selected, None)?;
            baseline.current_bounds(false)
        } else {
            let base_count = if usual {
                window * sample_length
            } else if available {
                window
            } else {
                count
            };
            if base_count > 3660 {
                return Err("Pattern history exceeds 3660 calendar buckets. Shorten the analysis range or reduce the number of historical windows.".into());
            }
            (
                step(&calendar.kind, first, -base_count)?,
                step(&calendar.kind, first, -1)?,
            )
        };
        if clipped_baseline {
            tx.execute(
                "INSERT INTO adv_dates SELECT label,0,row_number() OVER (ORDER BY label),1
                FROM (SELECT DISTINCT label FROM adv_reports WHERE start BETWEEN ?1 AND ?2)",
                params![baseline_from.to_string(), baseline_to.to_string()],
            )
            .map_err(err)?;
        } else {
            let mut day = baseline_from;
            let mut index = 0;
            loop {
                insert_date
                    .execute(params![day.to_string(), 0, index / sample_length])
                    .map_err(err)?;
                if day == baseline_to {
                    break;
                }
                day = step(&calendar.kind, day, 1)?;
                index += 1;
            }
        }
        drop(insert_date);
        let previous = count_sql(
            &tx,
            "SELECT count(DISTINCT batch) FROM adv_dates WHERE slot=0 AND observed",
        )?;
        let used = count_sql(
            &tx,
            "SELECT count(*) FROM adv_dates WHERE slot=1 AND observed",
        )?;
        let current_complete = count_sql(
            &tx,
            "SELECT count(*) FROM adv_dates JOIN adv_complete USING(label) WHERE slot=1",
        )? == i64::from(count);
        let current_amount_incomplete = usual && available && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM adv_dates JOIN adv_facts USING(label) WHERE slot=1 AND amount IS NULL)",
            [], |r| r.get::<_, bool>(0),
        ).map_err(err)?;
        let mut trailing_periods = None;
        if usual {
            tx.execute_batch("INSERT INTO adv_keys VALUES('','Итого по выбранным работам','total');
                INSERT INTO adv_combined SELECT '',label,sum(count),CASE WHEN COUNT(amount)=COUNT(*) THEN SUM(amount) END,SUM(known_amount),max(active),SUM(paired_count),
                   CASE WHEN COUNT(source_work)=COUNT(paired_count) AND MIN(source_work)=MAX(source_work) THEN MIN(source_work) END,SUM(paired_amount),MAX(quantity_incomplete) FROM adv_combined GROUP BY label;").map_err(err)?;
        } else {
            tx.execute_batch("CREATE TEMP TABLE adv_baseline_active(key TEXT,label TEXT,PRIMARY KEY(key,label)) WITHOUT ROWID").map_err(err)?;
            if clipped_baseline {
                // Group activity only after clipping the reports to the exact
                // baseline dates, so a boundary bucket never adds outside rows.
                tx.execute(
                    "INSERT INTO adv_baseline_active
                    SELECT DISTINCT k.key,v.label FROM adv_reports v
                    JOIN report_rows x ON x.report_id=v.report_id AND x.organization=v.org
                    LEFT JOIN an_scope_groups g ON g.work=x.work
                    JOIN adv_keys k ON k.key=coalesce(g.key,'work:'||x.work)
                    WHERE v.start BETWEEN ?1 AND ?2
                    AND (x.count IS NULL OR x.count<>0 OR x.amount IS NULL OR x.amount<>0)",
                    params![baseline_from.to_string(), baseline_to.to_string()],
                )
                .map_err(err)?;
            } else {
                tx.execute_batch(
                    "INSERT INTO adv_baseline_active SELECT key,label FROM adv_combined
                    JOIN adv_dates USING(label) WHERE slot=0 AND observed AND active",
                )
                .map_err(err)?;
            }
            let mut d = last;
            let mut distance = 0;
            let mut add_period = tx.prepare(&format!(
                "INSERT INTO adv_tail SELECT ?1,?2 WHERE EXISTS(SELECT 1 FROM {coverage_table} WHERE label=?1)"
            )).map_err(err)?;
            while add_period
                .execute(params![d.to_string(), distance])
                .map_err(err)?
                != 0
            {
                distance += 1;
                let Ok(prev) = step(&calendar.kind, d, -1) else {
                    break;
                };
                d = prev;
            }
            trailing_periods = (!available || distance > 0).then_some(distance);
        }
        let term = options.map_or_else(String::new, |options| {
            analysis_presentation::normalized(&options.search)
        });
        let order = if term.is_empty() {
            "key"
        } else {
            "(instr(classic_normalized(name),?1)<>1),name COLLATE classic_ru,key"
        };
        // Status depends on the computed values. Name search and ordering
        // only need the keys, so an unfiltered page can calculate those rows alone.
        let materialize = options.is_some_and(|options| options.status != "all" || write.is_some());
        let mut offset = cursor_offset;
        let mut total_rows = count_sql(&tx, "SELECT count(*) FROM adv_keys")?;
        let name_filter = "WHERE ?1='' OR instr(classic_normalized(name),?1)>0";
        let sql = match options {
            None => "SELECT key,name,kind FROM adv_keys WHERE ?1 IS NULL OR key>?1 ORDER BY key LIMIT 51".into(),
            Some(_) if materialize => {
                tx.execute_batch("CREATE TEMP TABLE unified_patterns(key TEXT PRIMARY KEY,name TEXT,data TEXT) WITHOUT ROWID").map_err(err)?;
                format!("SELECT key,name,kind FROM adv_keys {name_filter} ORDER BY key")
            }
            Some(_) => {
                if !term.is_empty() {
                    total_rows = tx.query_row(&format!("SELECT count(*) FROM adv_keys {name_filter}"), [&term], |row| row.get(0)).map_err(err)?;
                }
                if let Some(index) = page_index {
                    offset = crate::storage::direct_page_offset(index, 50, total_rows)?;
                }
                format!("SELECT key,name,kind FROM adv_keys {name_filter} ORDER BY {order} LIMIT 51 OFFSET ?2")
            }
        };
        let mut stmt = tx.prepare(&sql).map_err(err)?;
        let mut iterator = match options {
            None => stmt.query([after]),
            Some(_) if materialize => stmt.query([&term]),
            Some(_) => stmt.query(params![term, offset]),
        }
        .map_err(err)?;
        let mut rows = Vec::new();
        let mut next = None;
        let mut last_key = None;
        let period = pattern_rows::RegularityPeriod {
            from: &first.to_string(),
            to: &last.to_string(),
            used,
            can_classify_absence: current_complete || (available && used > 0),
            previous,
            gap: i64::from(window),
            trailing_periods,
        };
        while let Some(entry) = iterator.next().map_err(err)? {
            if let Some(control) = control {
                control.check().map_err(err)?;
            }
            let key: String = entry.get(0).map_err(err)?;
            let name: String = entry.get(1).map_err(err)?;
            let kind: String = entry.get(2).map_err(err)?;
            if !materialize && rows.len() == 50 {
                next = match &fingerprint {
                    Some(fingerprint) => Some(analysis_presentation::next_cursor(
                        fingerprint,
                        offset + 50,
                    )?),
                    None => last_key,
                };
                break;
            }
            let mut row = if usual {
                usual_row(&tx, &key, previous, used > 0, available, q.percent)?
            } else {
                regularity_row(&tx, &key, period)?
            };
            row["key"] = if key.is_empty() {
                Value::Null
            } else {
                json!(key)
            };
            row["name"] = json!(name);
            row["kind"] = json!(kind);
            if materialize {
                tx.execute(
                    "INSERT INTO unified_patterns VALUES(?1,?2,?3)",
                    params![key, name, serde_json::to_string(&row).map_err(err)?],
                )
                .map_err(err)?;
            } else if options.is_some() {
                // Preserve the same JSON numeric decoding as the filtered TEMP table.
                let encoded = serde_json::to_string(&row).map_err(err)?;
                rows.push(serde_json::from_str(&encoded).map_err(err)?);
            } else {
                rows.push(row);
                if rows.len() == 50 {
                    last_key = Some(key);
                }
            }
        }
        if let Some(options) = options.filter(|_| materialize) {
            if options.status != "all" {
                tx.execute("DELETE FROM unified_patterns WHERE NOT EXISTS(SELECT 1 FROM json_each(json_extract(data,'$.statuses')) WHERE value=?1)",[&options.status]).map_err(err)?;
            }
            total_rows = count_sql(&tx, "SELECT count(*) FROM unified_patterns")?;
            let offset = match page_index {
                Some(index) => crate::storage::direct_page_offset(index, 50, total_rows)?,
                None => cursor_offset,
            };
            if let Some(write) = write {
                write(
                    &tx,
                    PatternExport {
                        term: &term,
                        order,
                        used,
                        previous,
                        current_complete,
                        current_amount_incomplete,
                        base_kind: &calendar.kind,
                        base_from: &baseline_from.to_string(),
                        base_to: &baseline_to.to_string(),
                    },
                )?;
            } else {
                let mut query=tx.prepare(&format!("SELECT data FROM unified_patterns WHERE ?1 IS NOT NULL ORDER BY {order} LIMIT 51 OFFSET ?2")).map_err(err)?;
                let mut result = query.query(params![term, offset]).map_err(err)?;
                while let Some(r) = result.next().map_err(err)? {
                    rows.push(
                        serde_json::from_str(&r.get::<_, String>(0).map_err(err)?).map_err(err)?,
                    );
                }
                next = if rows.len() > 50 {
                    rows.pop();
                    Some(analysis_presentation::next_cursor(
                        fingerprint.as_deref().unwrap(),
                        offset + 50,
                    )?)
                } else {
                    None
                };
            }
        }
        Ok(PatternPage {
            total_rows,
            rows,
            next,
            used: if usual { previous } else { used },
            expected: i64::from(if usual { window } else { count }),
            previous_used: previous,
            baseline_from: baseline_from.to_string(),
            baseline_to: baseline_to.to_string(),
            current_from: first.to_string(),
            current_to: last.to_string(),
            current_complete,
            current_amount_incomplete,
        })
    }
}

impl Storage {
    pub fn advanced_patterns(
        &self,
        query: PatternQuery<'_>,
        after: Option<&str>,
    ) -> Result<PatternPage, String> {
        self.analysis().advanced_patterns(query, after)
    }

    pub fn unified_pattern_page(
        &self,
        query: PatternQuery<'_>,
        options: &UnifiedPatternOptions,
        after: Option<&str>,
    ) -> Result<PatternPage, String> {
        self.analysis().unified_pattern_page(query, options, after)
    }

    pub fn unified_pattern_page_at_page(
        &self,
        query: PatternQuery<'_>,
        options: &UnifiedPatternOptions,
        page_index: usize,
    ) -> Result<PatternPage, String> {
        self.analysis()
            .unified_pattern_page_at_page(query, options, page_index)
    }
}

#[derive(Deserialize)]
pub struct ContributionCursor {
    magnitude: f64,
    key: String,
}

pub struct CompositionQuery<'a> {
    pub revision: i64,
    pub scope: &'a AnalysisScope,
    pub selection: &'a ChangeQuery,
    pub grouping: Option<&'a str>,
    pub before: &'a RangeQuery,
    pub mode: &'a str,
    pub metric: &'a str,
}

impl Analytics<'_> {
    pub(super) fn advanced_composition(
        &self,
        query: CompositionQuery<'_>,
        after: Option<&ContributionCursor>,
    ) -> Result<Value, String> {
        self.advanced_composition_limit(query, after, 12)
    }

    pub fn advanced_composition_limit(
        &self,
        query: CompositionQuery<'_>,
        after: Option<&ContributionCursor>,
        structure_limit: usize,
    ) -> Result<Value, String> {
        self.composition_window(query, after, structure_limit, None)
    }
    pub fn advanced_composition_at_page(
        &self,
        query: CompositionQuery<'_>,
        structure_limit: usize,
        page_index: usize,
    ) -> Result<Value, String> {
        if query.mode != "contributions" {
            return Err("Direct pages require contribution rows".into());
        }
        self.composition_window(query, None, structure_limit, Some(page_index))
    }
    fn composition_window(
        &self,
        query: CompositionQuery<'_>,
        after: Option<&ContributionCursor>,
        structure_limit: usize,
        page_index: Option<usize>,
    ) -> Result<Value, String> {
        let CompositionQuery {
            revision,
            scope: s,
            selection,
            grouping,
            before,
            mode,
            ..
        } = query;
        if !matches!(structure_limit, 10 | 12 | 20) {
            return Err("Structure limit must be 10 or 20".into());
        }
        let mut base = selection.clone();
        base.from = before.from.clone();
        base.to = before.to.clone();
        Calendar::new(s, &base, grouping)?;
        Calendar::new(s, selection, grouping)?;
        if !matches!(mode, "structure" | "contributions") {
            return Err("Unknown composition analysis".into());
        }
        let q = ComparisonQuery {
            before: before.clone(),
            after: RangeQuery {
                from: selection.from.clone(),
                to: selection.to.clone(),
            },
            min_amount: 0.,
            min_count: 0.,
            percent: 0.,
        };
        self.with_snapshot(revision, s, |tx| {
            query.rows(tx, &q, after, structure_limit, page_index)
        })
    }
}

impl CompositionQuery<'_> {
    fn rows(
        &self,
        tx: &Connection,
        q: &ComparisonQuery,
        after: Option<&ContributionCursor>,
        structure_limit: usize,
        page_index: Option<usize>,
    ) -> Result<Value, String> {
        let (s, mode, metric) = (self.scope, self.mode, self.metric);
        let (b, a) = match metric {
            "count" => ("bc", "cc"),
            "amount" => ("ba", "ca"),
            _ => return Err("Select amount or count".into()),
        };
        let (base_complete, mut current_complete) = comparison(tx, s, q, None)?;
        let mut result = json!({"baseComplete":base_complete,"currentComplete":current_complete,"total_rows":0,"rows":[],"next":null});
        let base_observed = observed_reports(tx, 1, None)?;
        let current_observed = observed_reports(tx, 2, None)?;
        if mode == "structure" && !current_observed {
            return Ok(result);
        }
        // Explicitly selected names absent in both ranges are added by the
        // generic comparison screen. Structure/contributions use observed keys.
        tx.execute_batch("DELETE FROM an_comparison WHERE key LIKE 'absent:%'")
            .map_err(err)?;
        let (bt, at): (Option<f64>, Option<f64>) = tx
            .query_row(
                &format!("SELECT CASE WHEN COUNT(*)=0 THEN 0 WHEN COUNT({b})=COUNT(*) THEN SUM({b}) END,CASE WHEN COUNT(*)=0 THEN 0 WHEN COUNT({a})=COUNT(*) THEN SUM({a}) END FROM an_comparison"),
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(err)?;
        current_complete &= at.is_some();
        result["currentComplete"] = json!(current_complete);
        let base_complete = base_complete && bt.is_some();
        result["baseComplete"] = json!(base_complete);
        if mode == "contributions" && partial_contributions(tx, metric)? {
            if let Some(cursor) = after {
                finite(cursor.magnitude)?;
                key_bound(&cursor.key)?;
            }
            let source = observed_contribution_rows(metric)?;
            let total = count_sql(tx, &format!("SELECT count(*) FROM ({source})"))?;
            let offset = page_index
                .map(|index| crate::storage::direct_page_offset(index, 50, total))
                .transpose()?
                .unwrap_or(0);
            let compared_delta = observed_contribution_delta(tx, &source)?;
            let mut stmt = tx.prepare(&format!("SELECT * FROM ({source}) WHERE (?1 IS NULL OR key>?1) ORDER BY key LIMIT 51 OFFSET ?2")).map_err(err)?;
            let mut data = stmt
                .query(params![after.map(|cursor| &cursor.key), offset])
                .map_err(err)?;
            let mut rows = Vec::<Value>::new();
            while let Some(row) = data.next().map_err(err)? {
                if rows.len() == 50 {
                    result["next"] = json!({"key":rows[49]["key"],"magnitude":0.});
                    break;
                }
                let base = row
                    .get::<_, Option<f64>>(3)
                    .map_err(err)?
                    .map(finite)
                    .transpose()?;
                let current = row
                    .get::<_, Option<f64>>(4)
                    .map_err(err)?
                    .map(finite)
                    .transpose()?;
                let delta = row
                    .get::<_, Option<f64>>(5)
                    .map_err(err)?
                    .map(finite)
                    .transpose()?;
                let (percent, contribution) =
                    observed_contribution_metrics(row.get(6).map_err(err)?, delta, compared_delta)?;
                rows.push(json!({"key":row.get::<_,String>(0).map_err(err)?,
                    "name":row.get::<_,String>(1).map_err(err)?,"kind":row.get::<_,String>(2).map_err(err)?,
                    "base":base,"current":current,"delta":delta,"percent":percent,"contribution":contribution}));
            }
            result["rows"] = json!(rows);
            result["total_rows"] = json!(total);
            return Ok(result);
        }
        // Use the same observed values for the displayed amounts and their shares.
        let a = if mode == "structure" && metric == "amount" {
            "coalesce(ca,a_known)"
        } else {
            a
        };
        let available_total = |slot| -> Result<Option<f64>, String> {
            let total = range_summary(tx, s, slot)?.available_total;
            Ok(if metric == "count" {
                total.count
            } else {
                total.amount
            })
        };
        let current_total = if mode == "structure" && at.is_none() {
            available_total(2)?
        } else {
            at
        };
        let Some(at) = current_total else {
            return Ok(result);
        };
        let b = if mode == "structure" && metric == "amount" {
            "coalesce(ba,b_known)"
        } else {
            b
        };
        let bt = if mode == "structure" && base_observed && bt.is_none() {
            available_total(1)?
        } else {
            bt.filter(|_| base_observed)
        };
        if mode == "structure" {
            result["currentAvailable"] = json!(true);
            result["baseAvailable"] = json!(bt.is_some());
        }
        let bt = bt.map(finite).transpose()?;
        finite(at)?;
        let mut rows = Vec::new();
        if mode == "structure" {
            let (bv,av):(bool,bool)=tx.query_row(&format!("SELECT NOT EXISTS(SELECT 1 FROM an_comparison WHERE {b}<0),NOT EXISTS(SELECT 1 FROM an_comparison WHERE {a}<0)"),[],|r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
            let valid = av && at > 0.;
            let base_valid = bv && bt.is_some_and(|n| n > 0.);
            let locale: icu_provider::DataLocale = "ru".parse().map_err(err)?;
            let collator =
                icu_collator::Collator::try_new(&locale, Default::default()).map_err(err)?;
            tx.create_collation("classic_ru", move |a, b| collator.compare(a, b))
                .map_err(err)?;
            // The classic stable sort retains the first encounter when names
            // compare equal (including canonically equivalent spellings).
            // Current range precedes baseline; then selected org, period and row.
            tx.execute(
                "CREATE TEMP TABLE adv_encounter AS SELECT c.key,
                min(printf('%d/%020d/%s/%020d',2-p.slot,f.ordinal,p.start,x.row_index)) AS encounter
                FROM an_periods p JOIN an_valid v ON v.start=p.start
                JOIN analysis_filter_items f ON f.id=?1 AND f.item=v.org
                JOIN report_rows x ON x.report_id=v.report_id AND x.organization=v.org
                LEFT JOIN an_scope_groups g ON g.work=x.work
                JOIN an_comparison c ON c.key=coalesce(g.key,'work:'||x.work) GROUP BY c.key",
                [&s.organizations],
            )
            .map_err(err)?;
            let mut stmt=tx.prepare(&format!("WITH ranked AS (SELECT key,name,kind,{b} base,{a} current,row_number() OVER(ORDER BY abs({a}) DESC,name COLLATE classic_ru,encounter) n FROM an_comparison JOIN adv_encounter USING(key))
                SELECT key,name,kind,base,current,n,0 FROM ranked WHERE n<={structure_limit} UNION ALL
                SELECT NULL,'Остальные услуги ('||count(*)||')',NULL,sum(base),sum(current),{others},1 FROM ranked WHERE n>{structure_limit} HAVING count(*)>0 ORDER BY 6",others=structure_limit+1)).map_err(err)?;
            let mut data = stmt.query([]).map_err(err)?;
            let mut cumulative = 0.;
            while let Some(r) = data.next().map_err(err)? {
                let key: Option<String> = r.get(0).map_err(err)?;
                let name: String = r.get(1).map_err(err)?;
                let kind: Option<String> = r.get(2).map_err(err)?;
                let base: Option<f64> = r.get(3).map_err(err)?;
                let current: Option<f64> = r.get(4).map_err(err)?;
                if let Some(value) = current {
                    cumulative = finite(cumulative + value)?;
                }
                let share = current
                    .map(|value| percent_of(value, at, valid))
                    .transpose()?
                    .flatten();
                let base_share = base
                    .zip(bt)
                    .map(|(base, bt)| percent_of(base, bt, base_valid))
                    .transpose()?
                    .flatten();
                let cumulative_share = current
                    .map(|_| percent_of(cumulative, at, valid))
                    .transpose()?
                    .flatten();
                let share_change = share.zip(base_share).map(|(a, b)| a - b);
                let mut row = json!({"key":key,"name":name,"base":base.filter(|_|bt.is_some()),"current":current,"share":share,"baseShare":base_share,"cumulative":cumulative_share,"shareChange":share_change});
                if kind.is_some() {
                    row["kind"] = json!(kind);
                } else {
                    row["other"] = json!(true);
                }
                rows.push(row);
            }
            result["sharesValid"] = json!(valid);
            result["baseSharesValid"] = json!(base_valid);
            result["total"] = json!(at);
        } else {
            if let Some(c) = after {
                finite(c.magnitude)?;
                key_bound(&c.key)?;
            }
            result["total_rows"] = json!(count_sql(
                tx,
                &format!("SELECT count(*) FROM an_comparison WHERE {a}<>{b}")
            )?);
            let offset = match page_index {
                Some(index) => crate::storage::direct_page_offset(
                    index,
                    50,
                    result["total_rows"]
                        .as_i64()
                        .ok_or("Invalid contribution count")?,
                )?,
                None => 0,
            };
            let bt = bt.ok_or("Missing baseline total")?;
            let delta = finite(at - bt)?;
            let sum: f64 = tx
                .query_row(
                    &format!("SELECT coalesce(sum({a}-{b}),0) FROM an_comparison"),
                    [],
                    |r| r.get(0),
                )
                .map_err(err)?;
            let residual = finite(delta - sum)?;
            let tolerance = (if metric == "amount" {
                0.01_f64
            } else {
                1e-6_f64
            })
            .max(f64::EPSILON * (bt.abs() + at.abs()) * 16.);
            result["check"] = json!({"delta":delta,"sum":sum,"residual":residual,"reconciled":residual.abs()<=tolerance});
            for (field, predicate, order) in [("increases", ">", "DESC"), ("decreases", "<", "ASC")]
            {
                let mut ranked=tx.prepare(&format!("SELECT name,{a}-{b} AS delta FROM an_comparison WHERE {a}{predicate}{b} ORDER BY delta {order},key LIMIT 3")).map_err(err)?;
                let top = ranked
                    .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)))
                    .map_err(err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err)?;
                result[field] = json!(top);
            }
            let mut stmt = tx
                .prepare(&format!(
                    "SELECT key,name,kind,{b},{a},abs({a}-{b}) m FROM an_comparison WHERE {a}<>{b}
                 AND (?1 IS NULL OR m<?1 OR (m=?1 AND key>?2)) ORDER BY m DESC,key LIMIT 51 OFFSET ?3"
                ))
                .map_err(err)?;
            let mut data = stmt
                .query(params![
                    after.map(|c| c.magnitude),
                    after.map(|c| &c.key),
                    offset
                ])
                .map_err(err)?;
            let mut cursor = Value::Null;
            while let Some(r) = data.next().map_err(err)? {
                if rows.len() == 50 {
                    result["next"] = cursor;
                    break;
                }
                let key: String = r.get(0).map_err(err)?;
                let name: String = r.get(1).map_err(err)?;
                let kind: String = r.get(2).map_err(err)?;
                let v = measure(r.get(3).map_err(err)?, r.get(4).map_err(err)?, 0., 0.)?;
                cursor = json!({"key":key,"magnitude":v.delta.abs()});
                rows.push(json!({"key":key,"name":name,"kind":kind,"base":v.base,"current":v.current,"delta":v.delta,"percent":v.percent,"contribution":percent_of(v.delta,delta,true)?}));
            }
        }
        if mode == "structure" {
            result["total_rows"] = json!(rows.len());
        }
        result["rows"] = json!(rows);
        Ok(result)
    }
}

impl Storage {
    pub fn advanced_composition(
        &self,
        query: CompositionQuery<'_>,
        after: Option<&ContributionCursor>,
    ) -> Result<Value, String> {
        self.analysis().advanced_composition(query, after)
    }

    pub fn advanced_composition_limit(
        &self,
        query: CompositionQuery<'_>,
        after: Option<&ContributionCursor>,
        structure_limit: usize,
    ) -> Result<Value, String> {
        self.analysis()
            .advanced_composition_limit(query, after, structure_limit)
    }

    pub fn advanced_composition_at_page(
        &self,
        query: CompositionQuery<'_>,
        structure_limit: usize,
        page_index: usize,
    ) -> Result<Value, String> {
        self.analysis()
            .advanced_composition_at_page(query, structure_limit, page_index)
    }
}

fn validate_pattern_options(mode: &str, options: &UnifiedPatternOptions) -> Result<(), String> {
    if options.search.len() > 512
        || !matches!(
            options.status.as_str(),
            "all" | "frequent" | "rare" | "rarer" | "disappeared" | "new" | "dormant"
        )
        || (mode == "usual" && (options.status != "all" || options.baseline.is_some()))
        || (mode != "usual" && options.range_window)
    {
        return Err("Invalid pattern filters".into());
    }
    Ok(())
}
