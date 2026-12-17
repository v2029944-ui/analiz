//! Export the same filtered table that the installed UI is displaying.
use crate::{
    native_advanced_analysis::AdvancedRequest,
    storage::{DailyDataScope, DetailCsvOptions},
};
use serde::Deserialize;
use tauri::AppHandle;

#[derive(Deserialize)]
pub struct DetailCsvRequest {
    request: AdvancedRequest,
    #[serde(rename = "dailyData")]
    daily_data: Option<DailyDataScope>,
    #[serde(flatten)]
    table: DetailCsvOptions,
}

#[tauri::command]
pub async fn reference_detail_csv(
    app: AppHandle,
    payload: DetailCsvRequest,
    destination: String,
    workspace_token: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                payload
                    .request
                    .with_selected_scope(
                        routed_storage,
                        payload.daily_data.as_ref(),
                        payload.table.before(),
                        None,
                        |analysis, revision, scope, query, grouping| {
                            Ok(analysis.reference_detail_csv(
                                revision,
                                scope,
                                query,
                                grouping,
                                &payload.table,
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
