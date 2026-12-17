//! Short-lived SQLite writers for the three personal v5 startup projections.
use super::*;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::OpenFlags;

enum Projection<'a> {
    Reports,
    AnalysisSettings,
    ManagementSettings(&'a Path),
}

fn authorize(context: AuthContext<'_>, tables: &[&str]) -> Authorization {
    use AuthAction::*;
    let allowed = match context.action {
        Read { .. } | Select | Transaction { .. } | Recursive => true,
        Pragma {
            pragma_name: "data_version",
            pragma_value: None,
        } => true,
        Function { function_name } => !function_name.eq_ignore_ascii_case("load_extension"),
        CreateTempTable { .. } | CreateTempIndex { .. } => true,
        Insert { table_name } | Delete { table_name } | Update { table_name, .. } => {
            context.database_name == Some("temp")
                || (context.database_name == Some("main")
                    && context.accessor.is_none()
                    && tables.contains(&table_name))
        }
        _ => false,
    };
    if allowed {
        Authorization::Allow
    } else {
        Authorization::Deny
    }
}

impl Storage {
    fn personal_projection_writer(&self, kind: Projection<'_>) -> Result<Connection, String> {
        if !self.personal_parts_read_only {
            return Err("Подготовка личных проекций требует личную базу F-32.".into());
        }
        let mut connection = Connection::open_with_flags(
            self.db_path(),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(err)?;
        self.check_schema_version(&connection)?;
        connection
            .execute_batch(
                "PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA temp_store=FILE;
             PRAGMA cache_size=-32768; PRAGMA temp.cache_size=-2048;",
            )
            .map_err(err)?;

        let tables: &'static [&'static str] = match kind {
            Projection::Reports => &[
                "analysis_reports",
                "analysis_orgs",
                "report_rows",
                "report_row_index",
                "management_report_meta",
                "management_report_orgs",
            ],
            Projection::AnalysisSettings => &[
                "analysis_settings",
                "analysis_groups",
                "analysis_group_names",
                "analysis_group_nodes",
                "analysis_group_ancestors",
            ],
            Projection::ManagementSettings(stage) => {
                // Only the owned management stage is attached. Once the
                // authorizer is installed, all ATTACH and stage writes fail.
                connection
                    .execute(
                        "ATTACH DATABASE ?1 AS management_stage",
                        [stage
                            .to_str()
                            .ok_or("Недопустимый путь проекций настроек.")?],
                    )
                    .map_err(err)?;
                &[
                    "management_settings",
                    "management_nodes",
                    "management_groups",
                    "management_members",
                    "management_catalog",
                    "management_orgs",
                ]
            }
        };
        connection
            .authorizer(Some(move |context: AuthContext<'_>| {
                authorize(context, tables)
            }))
            .map_err(err)?;
        #[cfg(test)]
        WRITER_OPENS.with(|counts| {
            let mut value = counts.get();
            let slot = match kind {
                Projection::Reports => 0,
                Projection::AnalysisSettings => 1,
                Projection::ManagementSettings(_) => 2,
            };
            value[slot] += 1;
            counts.set(value);
        });
        Ok(connection)
    }
}

#[cfg(test)]
thread_local! {
    static WRITER_OPENS: std::cell::Cell<[usize; 3]> = std::cell::Cell::default();
}

#[cfg(test)]
pub(super) fn writer_opens() -> [usize; 3] {
    WRITER_OPENS.with(std::cell::Cell::get)
}

impl Storage {
    /// This module is the sole owner of the writable handles. SQLite's authorizer
    /// guards SQL, not the incremental BLOB API. The fixed index routines below
    /// read source documents with read-only BLOB handles.
    pub(super) fn index_personal_report_type(
        &self,
        revision: i64,
        filter: &ReadFilter,
        job: &ManagementJob,
        progress: impl FnMut(usize) -> Result<(), String>,
    ) -> Result<usize, String> {
        let writer = self.personal_projection_writer(Projection::Reports)?;
        management::index_startup_batches_in(&writer, revision, filter, job, progress)
    }

    pub(super) fn index_personal_reports(
        &self,
        page: &startup_page::StartupPage<'_>,
        job: &ManagementJob,
    ) -> Result<Vec<ReportHeader>, String> {
        {
            let reader = self.connect()?;
            let tx = reader.unchecked_transaction().map_err(err)?;
            if job.run(&tx, || page.pending(&tx))?.is_empty() {
                return Ok(Vec::new());
            }
        }
        let writer = self.personal_projection_writer(Projection::Reports)?;
        page.index_in(&writer, job)
    }

    pub(super) fn index_personal_analysis_settings(&self, revision: i64) -> Result<(), String> {
        let ready = |db: &Connection| -> Result<bool, String> {
            read_model::check_revision(db, revision)?;
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM analysis_settings)",
                [],
                |row| row.get(0),
            )
            .map_err(err)
        };
        {
            let reader = self.connect()?;
            let tx = reader.unchecked_transaction().map_err(err)?;
            if ready(&tx)? {
                return Ok(());
            }
        }
        let mut writer = self.personal_projection_writer(Projection::AnalysisSettings)?;
        let tx = writer.transaction().map_err(err)?;
        if ready(&tx)? {
            return Ok(());
        }
        analytics::rebuild_settings_index(&tx)?;
        tx.commit().map_err(err)
    }

    pub(super) fn publish_personal_management_settings(
        &self,
        stage: &Path,
        revision: i64,
        job: &ManagementJob,
    ) -> Result<(), String> {
        let mut writer = self.personal_projection_writer(Projection::ManagementSettings(stage))?;
        let tx = writer
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|error| format!("Begin settings index publication: {error}"))?;
        job.run(&tx, || {
            read_model::check_revision(&tx, revision)?;
            let indexed: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM management_settings)",
                    [],
                    |row| row.get(0),
                )
                .map_err(err)?;
            if !indexed {
                management::copy_tables(&tx)?;
            }
            Ok(())
        })?;
        job.finish(tx)
    }
}

#[cfg(test)]
pub(super) fn assert_denied_sql(store: &Storage, statements: &[&str]) -> Result<(), String> {
    let stage = tempfile::tempdir().map_err(err)?;
    let path = stage.path().join("settings.sqlite3");
    {
        let stage = Connection::open(&path).map_err(err)?;
        stage
            .execute("CREATE TABLE management_settings(value)", [])
            .map_err(err)?;
    }
    for (kind, outside_scope) in [
        (Projection::Reports, "DELETE FROM analysis_settings"),
        (Projection::AnalysisSettings, "DELETE FROM report_rows"),
        (
            Projection::ManagementSettings(&path),
            "DELETE FROM management_stage.management_settings",
        ),
    ] {
        let writer = store.personal_projection_writer(kind)?;
        for sql in statements.iter().copied().chain([outside_scope]) {
            assert!(
                writer.execute_batch(sql).is_err(),
                "unexpectedly allowed {sql}"
            );
        }
    }
    let reader = store.connect()?;
    assert!(reader
        .blob_open("main", "reports", "json", 1, false)
        .is_err());
    Ok(())
}
