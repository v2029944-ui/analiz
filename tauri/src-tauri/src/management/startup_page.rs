//! One page of projection work shared by ordinary and personal storage.
use super::management::index_startup_report_in;
use super::read_model::{check_metadata_bounds, check_revision};
use super::*;

// Only the exact continuation of a committed IPC page may reuse its proof.
// No SQLite connection, transaction, or personal writer survives an IPC call.
pub(super) struct CheckedCursor {
    revision: i64,
    report_type: String,
    date: String,
    id: String,
}

pub(super) struct StartupPage<'a> {
    revision: i64,
    filter: ReadFilter,
    after: Option<(&'a str, &'a str)>,
    size: usize,
    checked: bool,
}

impl<'a> StartupPage<'a> {
    pub(super) fn resume(
        revision: i64,
        report_type: String,
        after: Option<(&'a str, &'a str)>,
        size: usize,
        cursor: Option<CheckedCursor>,
    ) -> Self {
        let checked = cursor.is_some_and(|previous| {
            previous.revision == revision
                && previous.report_type == report_type
                && after == Some((previous.date.as_str(), previous.id.as_str()))
        });
        Self {
            revision,
            filter: ReadFilter {
                report_type: Some(report_type),
                ..ReadFilter::default()
            },
            after,
            size,
            checked,
        }
    }

    pub(super) fn committed(self, headers: &[ReportHeader]) -> Option<CheckedCursor> {
        if headers.len() != self.size {
            return None;
        }
        let last = headers.last()?;
        Some(CheckedCursor {
            revision: self.revision,
            report_type: self.filter.report_type?,
            date: last.period_start.clone(),
            id: last.id.clone(),
        })
    }

    pub(super) fn pending(&self, tx: &Connection) -> Result<Vec<ReportHeader>, String> {
        check_revision(tx, self.revision)?;
        if !self.checked {
            check_metadata_bounds(tx)?;
        }
        read_model::read_report_page_in(tx, &self.filter, self.after, self.size, true)
    }

    pub(super) fn index_in(
        &self,
        db: &Connection,
        job: &ManagementJob,
    ) -> Result<Vec<ReportHeader>, String> {
        job.run(db, || {
            let tx = db.unchecked_transaction().map_err(err)?;
            let headers = self.pending(&tx)?;
            for header in &headers {
                index_startup_report_in(&tx, header, job).map_err(|error| {
                    format!(
                        "Пакет индексации не сохранён (отчёт {}): {error}",
                        header.id
                    )
                })?;
            }
            job.finish(tx)?;
            Ok(headers)
        })
    }
}
