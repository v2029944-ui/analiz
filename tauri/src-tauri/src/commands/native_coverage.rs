use crate::storage::{QualityMatrixPage, QualityMatrixReportsPage};

command_args!(QualityMatrixPageArgs {
    revision: i64 => "revision",
    report_type: String => "reportType",
    from: String => "from",
    to: String => "to",
    organizations: Vec<String> => "organizations",
    daily_data: Option<crate::storage::DailyDataScope> => "dailyData",
    page_index: Option<usize> => "pageIndex",
});

#[tauri::command]
pub async fn native_quality_matrix_page(
    app: tauri::AppHandle,
    args: QualityMatrixPageArgs,
    workspace_token: Option<String>,
) -> Result<QualityMatrixPage, String> {
    let QualityMatrixPageArgs {
        revision,
        report_type,
        from,
        to,
        organizations,
        daily_data,
        page_index,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                routed_storage
                    .coverage_analysis(daily_data.as_ref())?
                    .quality_matrix_window(
                        revision,
                        &report_type,
                        &from,
                        &to,
                        &organizations,
                        page_index,
                    )
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

command_args!(QualityMatrixReportsArgs {
    revision: i64 => "revision",
    report_type: String => "reportType",
    start: String => "start",
    organization: Option<String> => "organization",
    after: Option<String> => "after",
    limit: usize => "limit",
});

#[tauri::command]
pub async fn native_quality_matrix_reports(
    app: tauri::AppHandle,
    args: QualityMatrixReportsArgs,
    workspace_token: Option<String>,
) -> Result<QualityMatrixReportsPage, String> {
    let QualityMatrixReportsArgs {
        revision,
        report_type,
        start,
        organization,
        after,
        limit,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                routed_storage.quality_matrix_reports(
                    revision,
                    &report_type,
                    &start,
                    organization.as_deref(),
                    after.as_deref(),
                    limit,
                )
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}
