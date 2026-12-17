use crate::storage::{QualityScope, ReportQualityPage};
use tauri::AppHandle;

command_args!(ReportQualityPageArgs {
    revision: i64 => "revision",
    id: String => "id",
    scope: QualityScope => "scope",
    offset: u32 => "offset",
    limit: usize => "limit",
    daily_data: Option<crate::storage::DailyDataScope> => "dailyData",
});

#[tauri::command]
pub async fn native_report_quality_page(
    app: AppHandle,
    args: ReportQualityPageArgs,
    workspace_token: Option<String>,
) -> Result<ReportQualityPage, String> {
    let ReportQualityPageArgs {
        revision,
        id,
        scope,
        offset,
        limit,
        daily_data,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| match daily_data
                .as_ref()
                .and_then(|data| data.source_id.as_deref())
            {
                Some(source) => {
                    routed_storage.daily_quality_page(revision, &id, source, scope, offset, limit)
                }
                None => routed_storage.report_quality_page(revision, &id, scope, offset, limit),
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}
