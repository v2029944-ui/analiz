use super::*;

const ORGANIZATIONS: &str = "temporary-organizations";
const NAMES: &str = "temporary-names";
pub(super) const EXCLUDED_GROUPS: &str = "temporary-excluded-groups";

pub(super) fn group_exclusion_object(name: &str) -> bool {
    matches!(
        name,
        "an_exclusion_keys"
            | "an_excluded_groups"
            | "an_excluded_works"
            | "report_rows"
            | "analysis_groups"
            | "analysis_group_nodes"
            | "analysis_group_ancestors"
    )
}

/// Scope the analysis inputs on this read lease. Report headers and coverage
/// stay visible, and every aggregate and catalog uses the same group members.
pub(super) fn install_group_exclusions(c: &Connection, keys: &[String]) -> Result<(), String> {
    c.execute_batch("CREATE TEMP TABLE an_exclusion_keys(key TEXT PRIMARY KEY) WITHOUT ROWID;")
        .map_err(err)?;
    let keys = serde_json::to_string(keys).map_err(err)?;
    c.execute(
        "INSERT OR IGNORE INTO temp.an_exclusion_keys SELECT value FROM json_each(?1)",
        [keys],
    )
    .map_err(err)?;
    // Resolve ancestry inside the same read snapshot as the report facts.
    c.execute_batch("CREATE TEMP VIEW an_excluded_groups AS
        SELECT key FROM temp.an_exclusion_keys
        UNION SELECT a.descendant_key FROM temp.an_exclusion_keys k
            JOIN main.analysis_group_ancestors a ON a.ancestor_key=k.key;
        CREATE TEMP VIEW an_excluded_works AS
        SELECT work FROM main.analysis_groups WHERE key IN (SELECT key FROM temp.an_excluded_groups);
        CREATE TEMP VIEW report_rows AS SELECT * FROM main.report_rows
            WHERE work NOT IN (SELECT work FROM temp.an_excluded_works);
        CREATE TEMP VIEW analysis_groups AS SELECT * FROM main.analysis_groups
            WHERE work NOT IN (SELECT work FROM temp.an_excluded_works);
        CREATE TEMP VIEW analysis_group_nodes AS SELECT * FROM main.analysis_group_nodes
            WHERE key NOT IN (SELECT key FROM temp.an_excluded_groups);
        CREATE TEMP VIEW analysis_group_ancestors AS SELECT * FROM main.analysis_group_ancestors
            WHERE descendant_key NOT IN (SELECT key FROM temp.an_excluded_groups);").map_err(err)
}

pub(super) fn excluded_group_labels(c: &Connection) -> Result<Option<String>, String> {
    c.query_row(
        "SELECT group_concat(label, ', ') FROM (
        SELECT coalesce(
            (SELECT name FROM main.analysis_group_nodes g WHERE g.key=f.item),
            (SELECT name FROM main.analysis_groups g WHERE g.key=f.item LIMIT 1), f.item
        ) label FROM analysis_filter_items f WHERE f.id=?1 ORDER BY f.ordinal
    )",
        [EXCLUDED_GROUPS],
        |row| row.get(0),
    )
    .map_err(err)
}

struct TemporarySelection<'a> {
    store: &'a dyn AnalysisDatabase,
    revision: i64,
    organizations: &'a [String],
    names: &'a [String],
    excluded_groups: &'a [String],
}

impl AnalysisDatabase for TemporarySelection<'_> {
    fn connect_with_control(
        &self,
        control: Option<&AnalysisReadControl>,
    ) -> Result<AnalysisConnection<'_>, String> {
        let connection = self.store.connect_with_control(control)?;
        self.install_filters(connection)
    }

    fn connect_snapshot(
        &self,
        control: Option<&AnalysisReadControl>,
    ) -> Result<AnalysisConnection<'_>, AnalysisReadError> {
        let connection = self.store.connect_snapshot(control)?;
        Ok(self.install_filters(connection)?)
    }
}

impl TemporarySelection<'_> {
    fn install_filters<'a>(
        &self,
        mut connection: AnalysisConnection<'a>,
    ) -> Result<AnalysisConnection<'a>, String> {
        let tx = connection.transaction().map_err(err)?;
        tx.execute_batch(
            "CREATE TEMP TABLE analysis_filters(
                 id TEXT PRIMARY KEY, revision INTEGER NOT NULL, kind TEXT NOT NULL, sealed INTEGER NOT NULL
             );
             CREATE TEMP TABLE analysis_filter_items(
                 id TEXT NOT NULL, item TEXT NOT NULL, ordinal INTEGER NOT NULL,
                 PRIMARY KEY(id,item)
             ) WITHOUT ROWID;",
        )
        .map_err(err)?;
        insert_filter(
            &tx,
            ORGANIZATIONS,
            self.revision,
            "organizations",
            self.organizations,
        )?;
        if !self.names.is_empty() {
            insert_filter(&tx, NAMES, self.revision, "names", self.names)?;
        }
        if !self.excluded_groups.is_empty() {
            insert_filter(
                &tx,
                EXCLUDED_GROUPS,
                self.revision,
                "excluded-groups",
                self.excluded_groups,
            )?;
            install_group_exclusions(&tx, self.excluded_groups)?;
        }
        tx.commit().map_err(err)?;
        Ok(connection)
    }
}

fn insert_filter(
    c: &Connection,
    id: &str,
    revision: i64,
    kind: &str,
    items: &[String],
) -> Result<(), String> {
    c.execute(
        "INSERT INTO temp.analysis_filters VALUES(?1,?2,?3,1)",
        params![id, revision, kind],
    )
    .map_err(err)?;
    let mut insert = c
        .prepare("INSERT OR IGNORE INTO temp.analysis_filter_items VALUES(?1,?2,?3)")
        .map_err(err)?;
    for (ordinal, item) in items.iter().enumerate() {
        insert.execute(params![id, item, ordinal]).map_err(err)?;
    }
    Ok(())
}

impl Storage {
    pub(crate) fn with_temporary_analysis_scope<T, E: From<String>>(
        &self,
        revision: i64,
        report_type: &str,
        organizations: &[String],
        names: &[String],
        action: impl FnOnce(&Analytics<'_>, &AnalysisScope) -> Result<T, E>,
    ) -> Result<T, E> {
        self.with_analysis_work_selection(revision, report_type, organizations, names, &[], action)
    }

    pub fn with_analysis_work_selection<T, E: From<String>>(
        &self,
        revision: i64,
        report_type: &str,
        organizations: &[String],
        names: &[String],
        excluded_groups: &[String],
        action: impl FnOnce(&Analytics<'_>, &AnalysisScope) -> Result<T, E>,
    ) -> Result<T, E> {
        if !excluded_groups.is_empty() && (!names.is_empty() || excluded_groups.len() > 50) {
            return Err("Invalid group exclusions".to_owned().into());
        }
        for key in excluded_groups {
            key_bound(key)?;
        }
        cap(organizations.len())?;
        if !names.is_empty() {
            cap(names.len())?;
        }
        for item in organizations.iter().chain(names) {
            bounded(item)?;
        }
        let selection = TemporarySelection {
            store: self,
            revision,
            organizations,
            names,
            excluded_groups,
        };
        let analysis = Analytics {
            database: &selection,
            control: None,
            daily_data: None,
        };
        let scope = AnalysisScope {
            report_type: report_type.into(),
            organizations: ORGANIZATIONS.into(),
            names: (!names.is_empty()).then(|| NAMES.into()),
        };
        action(&analysis, &scope)
    }
}

#[cfg(test)]
#[path = "tests/temporary_filters.rs"]
mod tests;
