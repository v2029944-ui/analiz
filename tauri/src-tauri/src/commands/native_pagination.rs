use crate::storage::{
    AnalysisReadError, ManagementReport, ManagementReportFilter, ManagementReportRowsCursor,
    QualityMatrixReportsPage, ReportRowsDetails, SqlPage,
};
use tauri::AppHandle;

fn report_limit(limit: usize) -> Result<(), String> {
    if (1..=50).contains(&limit) {
        Ok(())
    } else {
        Err("Report page must contain 1..=50 rows".into())
    }
}

#[tauri::command]
pub async fn unified_report_window(
    app: AppHandle,
    revision: i64,
    filter: ManagementReportFilter,
    page_index: usize,
    limit: usize,
    workspace_token: Option<String>,
) -> Result<SqlPage<ManagementReport>, AnalysisReadError> {
    report_limit(limit)?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute_cached_read(
            &app,
            workspace_token.as_deref(),
            |routed_storage| {
                routed_storage.management_report_window(revision, &filter, page_index, limit)
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_report_org_window(
    app: AppHandle,
    revision: i64,
    id: String,
    page_index: usize,
    limit: usize,
    workspace_token: Option<String>,
) -> Result<SqlPage<(i64, String)>, AnalysisReadError> {
    report_limit(limit)?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute_cached_read(
            &app,
            workspace_token.as_deref(),
            |routed_storage| {
                routed_storage.management_report_org_window(revision, &id, page_index, limit)
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_report_rows_window(
    app: AppHandle,
    revision: i64,
    id: String,
    page_index: usize,
    limit: usize,
    cursor: Option<ManagementReportRowsCursor>,
    workspace_token: Option<String>,
) -> Result<ReportRowsDetails, AnalysisReadError> {
    report_limit(limit)?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute_cached_read(
            &app,
            workspace_token.as_deref(),
            |storage| {
                storage.management_report_rows_details(revision, &id, page_index, limit, cursor)
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

command_args!(QualityMatrixReportsAtPageArgs {
    daily_data: Option<crate::storage::DailyDataScope> => "dailyData",
    revision: i64 => "revision",
    report_type: String => "reportType",
    start: String => "start",
    organization: Option<String> => "organization",
    page_index: usize => "pageIndex",
    limit: usize => "limit",
});

#[tauri::command]
pub async fn native_quality_matrix_reports_at_page(
    app: AppHandle,
    args: QualityMatrixReportsAtPageArgs,
    workspace_token: Option<String>,
) -> Result<QualityMatrixReportsPage, String> {
    let QualityMatrixReportsAtPageArgs {
        revision,
        report_type,
        start,
        organization,
        page_index,
        limit,
        daily_data,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                routed_storage
                    .coverage_analysis(daily_data.as_ref())?
                    .quality_matrix_reports_at_page(
                        revision,
                        &report_type,
                        &start,
                        organization.as_deref(),
                        page_index,
                        limit,
                    )
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}
