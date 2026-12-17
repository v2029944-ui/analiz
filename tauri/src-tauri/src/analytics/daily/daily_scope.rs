//! Temporary views on one daily-source read lease.
use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailyDataScope {
    /// Null or omitted selects the material daily reports, including unassigned legacy days.
    pub source_id: Option<String>,
}

impl DailyDataScope {
    pub(super) fn label(&self, tx: &Connection) -> Result<String, String> {
        match &self.source_id {
            Some(id) => tx
                .query_row(
                    "SELECT name FROM main.report_data_sources WHERE id=?1",
                    [id],
                    |row| row.get(0),
                )
                .map_err(err),
            None => Ok("Общий итог".into()),
        }
    }

    pub(super) fn install(&self, tx: &Connection) -> Result<(), AnalysisReadError> {
        let Some(id) = &self.source_id else {
            return Ok(());
        };
        let known = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM main.report_data_sources WHERE id=?1)",
            [id],
            |row| row.get::<_, bool>(0),
        )?;
        if !known {
            return Err("Источник отчётов не найден.".into());
        }

        // Shadow only the three report inputs to the existing daily coverage and
        // range SQL. A source part has the parent report's identity, its own
        // coverage and its own original rows. These are views on a read lease.
        tx.execute_batch(
            "CREATE TEMP TABLE an_daily_source(id TEXT PRIMARY KEY) WITHOUT ROWID;
             CREATE TEMP VIEW reports AS
                SELECT r.* FROM main.reports r
                JOIN main.composed_report_days d ON d.report_id=r.id
                JOIN main.daily_report_parts p ON p.day=d.day
                JOIN temp.an_daily_source s ON s.id=p.source_id;
             CREATE TEMP VIEW analysis_reports AS
                SELECT a.report_id,a.valid,a.issue,COALESCE(json_array_length(q.issues)>0,0) AS warned
                FROM main.analysis_reports a
                JOIN main.composed_report_days d ON d.report_id=a.report_id
                CROSS JOIN temp.an_daily_source s
                LEFT JOIN main.daily_report_part_quality q ON q.day=d.day AND q.source_id=s.id;
             CREATE TEMP VIEW analysis_orgs AS
                SELECT d.report_id,o.organization AS org FROM main.composed_report_days d
                JOIN main.daily_report_part_organizations o ON o.day=d.day
                JOIN temp.an_daily_source s ON s.id=o.source_id;
             CREATE TEMP VIEW an_daily_rows AS
                SELECT d.report_id,x.row_no AS row_index,x.organization,x.work,x.count,x.amount
                FROM main.composed_report_days d
                JOIN main.daily_report_part_rows x ON x.day=d.day
                JOIN temp.an_daily_source s ON s.id=x.source_id;",
        )?;
        tx.execute("INSERT INTO temp.an_daily_source VALUES(?1)", [id])?;
        let excludes_groups: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_temp_schema WHERE name='an_excluded_works')",
            [],
            |row| row.get(0),
        )?;
        if excludes_groups {
            tx.execute_batch(
                "DROP VIEW temp.report_rows;
                 CREATE TEMP VIEW report_rows AS SELECT * FROM temp.an_daily_rows
                     WHERE work NOT IN (SELECT work FROM temp.an_excluded_works);",
            )?;
        } else {
            tx.execute_batch("CREATE TEMP VIEW report_rows AS SELECT * FROM temp.an_daily_rows;")?;
        }
        Ok(())
    }
}

pub(super) fn lease_object(name: &str) -> bool {
    matches!(
        name,
        "reports" | "analysis_reports" | "analysis_orgs" | "an_daily_rows" | "an_daily_source"
    )
}
