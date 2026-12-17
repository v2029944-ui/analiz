use crate::{
    native_advanced_analysis::AdvancedRequest,
    storage::{DailyDataScope, TrendCsvOptions},
};
use tauri::AppHandle;

#[tauri::command]
pub async fn reference_trend_csv(
    app: AppHandle,
    request: AdvancedRequest,
    options: TrendCsvOptions,
    destination: String,
    daily_data: Option<DailyDataScope>,
    workspace_token: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                let range = request.range();
                request
                    .with_selected_scope(
                        routed_storage,
                        daily_data.as_ref(),
                        None,
                        None,
                        |analysis, revision, scope, _, grouping| {
                            Ok(analysis.reference_trend_csv(
                                revision,
                                scope,
                                &range,
                                grouping,
                                &options,
                                std::path::Path::new(&destination),
                            )?)
                        },
                    )
                    .map_err(Into::into)
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}
