//! Dispatch index preparation without giving the normal read path access to a personal writer.
use super::management::index_startup_batches_in;
use super::read_model::{check_metadata_bounds, check_revision};
use super::startup_page::StartupPage;
use super::*;

impl Storage {
    pub fn analysis_index_settings(&self, expected: i64) -> Result<(), String> {
        if self.personal_parts_read_only {
            return self.index_personal_analysis_settings(expected);
        }
        let mut c = self.connect()?;
        c.execute_batch("PRAGMA temp_store=FILE;PRAGMA temp.cache_size=-2048;")
            .map_err(err)?;
        let tx = c.transaction().map_err(err)?;
        check_revision(&tx, expected)?;
        analytics::rebuild_settings_index(&tx)?;
        tx.commit().map_err(err)
    }

    /// Keep a single connection for a bounded stream of independently committed pages.
    pub fn index_unified_startup_type(
        &self,
        revision: i64,
        report_type: String,
        job: &ManagementJob,
        progress: impl FnMut(usize) -> Result<(), String>,
    ) -> Result<usize, String> {
        if !matches!(report_type.as_str(), "day" | "week" | "month") {
            return Err("Неизвестный тип отчётов для подготовки данных.".into());
        }
        let filter = ReadFilter {
            report_type: Some(report_type),
            ..ReadFilter::default()
        };
        let _guard = self.gate.lock().map_err(err)?;
        let db = self.connect()?;
        if self.personal_parts_read_only {
            // Never open a personal writer on a warm start. If work exists,
            // recheck on the separately authorized projection connection.
            let needs_index = job.run(&db, || {
                let tx = db.unchecked_transaction().map_err(err)?;
                check_revision(&tx, revision)?;
                check_metadata_bounds(&tx)?;
                Ok(!read_model::read_report_page_in(&tx, &filter, None, 1, true)?.is_empty())
            })?;
            if !needs_index {
                return Ok(0);
            }
            drop(db);
            return self.index_personal_report_type(revision, &filter, job, progress);
        }
        db.pragma_update(None, "cache_size", -32_768_i64)
            .map_err(err)?;
        index_startup_batches_in(&db, revision, &filter, job, progress)
    }

    /// Build all projections for an IPC page with one SQLite transaction.
    pub fn index_unified_startup_page(
        &self,
        revision: i64,
        report_type: String,
        after: Option<(&str, &str)>,
        size: usize,
        job: &ManagementJob,
    ) -> Result<Vec<ReportHeader>, String> {
        if !(1..=MAX_PAGE_ROWS).contains(&size) {
            return Err("Analysis indexing batch must contain 1..=500 reports".into());
        }
        let _guard = self.gate.lock().map_err(err)?;
        let mut cursor = self.startup_cursor.lock().map_err(err)?;
        let page = StartupPage::resume(revision, report_type, after, size, cursor.take());
        let headers = if self.personal_parts_read_only {
            self.index_personal_reports(&page, job)?
        } else {
            let db = self.connect()?;
            db.pragma_update(None, "cache_size", -32_768_i64)
                .map_err(err)?;
            page.index_in(&db, job)?
        };
        *cursor = page.committed(&headers);
        Ok(headers)
    }

    pub fn management_index_settings(
        &self,
        rev: i64,
        job: &ManagementJob,
    ) -> Result<ManagementReceipt, String> {
        if self.personal_parts_read_only {
            job.check()?;
            let reader = self.management_connect()?;
            let tx = reader.unchecked_transaction().map_err(err)?;
            check_revision(&tx, rev)?;
            let indexed: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM management_settings)",
                    [],
                    |row| row.get(0),
                )
                .map_err(err)?;
            if indexed {
                return Ok(ManagementReceipt {
                    revision: rev,
                    deleted: 0,
                    cleanup_error: None,
                });
            }
        }
        management::Stage::index_settings(
            &self.root,
            || self.local_connections.lock_filter_writer(),
            rev,
            job,
            || self.management_connect(),
            self.personal_parts_read_only.then_some(|stage: &Path| {
                self.publish_personal_management_settings(stage, rev, job)
            }),
        )
    }
    pub fn prepare_management_bootstrap(&self) -> Result<ManagementBootstrap, String> {
        let revision = self.revision()?;
        self.management_index_settings(revision, &ManagementJob::new())?;
        self.management_bootstrap(revision)
    }
}
