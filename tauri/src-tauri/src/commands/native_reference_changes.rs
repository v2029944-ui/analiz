//! IPC adapters for explicit independent reference comparison intervals.
use crate::native_analysis_queries::{cancellable_operation, cancellable_read};
use crate::storage::{
    AnalysisReadControl, AnalysisReadError, DailyChangesRequest, ReferenceChangeRow,
    ReferenceChangesPage, ReferenceChangesRequest,
};
use std::sync::mpsc;
use std::time::Duration;
use tauri::{ipc::JavaScriptChannelId, AppHandle, Listener, Webview};

#[derive(serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PrintEvent {
    Ready {
        control: String,
    },
    Rows {
        offset: usize,
        rows: Vec<ReferenceChangeRow>,
    },
    Done,
}

#[tauri::command]
pub async fn reference_changes(
    app: AppHandle,
    webview: Webview,
    request: ReferenceChangesRequest,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<ReferenceChangesPage, AnalysisReadError> {
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |storage, control| {
            storage.with_reference_analysis(&request, |analysis, scope| {
                analysis
                    .with_read_control(control)
                    .reference_changes(&request, scope)
            })
        },
    )
    .await
}

#[tauri::command]
pub async fn native_daily_changes(
    app: AppHandle,
    webview: Webview,
    request: DailyChangesRequest,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<ReferenceChangesPage, AnalysisReadError> {
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |storage, control| storage.analysis_daily_changes(&request, control),
    )
    .await
}

#[tauri::command]
pub async fn reference_changes_print(
    app: AppHandle,
    request: Option<ReferenceChangesRequest>,
    daily_request: Option<DailyChangesRequest>,
    batches: tauri::ipc::Channel<PrintEvent>,
    workspace_token: Option<String>,
) -> Result<Vec<String>, String> {
    if request.is_some() == daily_request.is_some() {
        return Err("Specify exactly one print request".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        // Renderer acknowledgements and cancellation bypass the workspace data mutex.
        let control = format!("reference-print-{}", batches.id());
        let cancellation = AnalysisReadControl::default();
        let stop = cancellation.clone();
        let (sender, replies) = mpsc::sync_channel(1);
        let listener = app.listen(control.clone(), move |event| {
            if let Ok(reply) = serde_json::from_str::<Option<usize>>(event.payload()) {
                if reply.is_none() {
                    stop.cancel();
                }
                let _ = sender.try_send(reply);
            }
        });
        let run = || {
            batches
                .send(PrintEvent::Ready { control })
                .map_err(|e| e.to_string())?;
            let comparable = crate::native_shared_runtime::execute(
                &app,
                workspace_token.as_deref(),
                crate::storage::shared_runtime::Access::Read,
                |storage| {
                    let mut offset = 0;
                    let send = |rows: Vec<ReferenceChangeRow>| {
                        let end = offset + rows.len();
                        batches
                            .send(PrintEvent::Rows { offset, rows })
                            .map_err(|e| e.to_string())?;
                        let reply = replies
                            .recv_timeout(Duration::from_secs(30))
                            .map_err(|_| "Прервано получение строк печати.".to_string())?;
                        if reply != Some(end) || cancellation.is_cancelled() {
                            return Err("Печать отменена.".into());
                        }
                        offset = end;
                        Ok(())
                    };
                    let result = if let Some(query) = &daily_request {
                        storage.analysis_daily_changes_print(query, &cancellation, send)
                    } else if let Some(query) = &request {
                        storage.with_reference_analysis(query, |analysis, scope| {
                            analysis.reference_changes_print(query, scope, &cancellation, send)
                        })
                    } else {
                        return Err("Specify exactly one print request".into());
                    };
                    result.map_err(|error| {
                        if error == AnalysisReadError::Cancelled {
                            "Печать отменена.".into()
                        } else {
                            error.into()
                        }
                    })
                },
            )?;
            batches.send(PrintEvent::Done).map_err(|e| e.to_string())?;
            Ok(comparable)
        };
        let result = run();
        app.unlisten(listener);
        result
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn reference_changes_csv(
    app: AppHandle,
    request: ReferenceChangesRequest,
    destination: String,
    workspace_token: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |storage| {
                storage.with_reference_analysis(&request, |analysis, scope| {
                    analysis
                        .reference_changes_csv(&request, scope, std::path::Path::new(&destination))
                        .map_err(Into::into)
                })
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn native_daily_changes_csv(
    app: AppHandle,
    webview: Webview,
    request: DailyChangesRequest,
    destination: String,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<(), AnalysisReadError> {
    cancellable_operation(
        app,
        webview,
        control,
        workspace_token,
        false,
        move |storage, control| {
            storage.analysis_daily_changes_csv(
                &request,
                std::path::Path::new(&destination),
                control,
            )
        },
    )
    .await
}

#[tauri::command]
pub async fn native_daily_summary_csv(
    app: AppHandle,
    webview: Webview,
    request: DailyChangesRequest,
    destination: String,
    paired_averages: Option<bool>,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<(), AnalysisReadError> {
    cancellable_operation(
        app,
        webview,
        control,
        workspace_token,
        false,
        move |storage, control| {
            let path = std::path::Path::new(&destination);
            if paired_averages == Some(true) {
                storage.analysis_daily_summary_csv_with_averages(&request, path, control, true)
            } else {
                storage.analysis_daily_summary_csv(&request, path, control)
            }
        },
    )
    .await
}

#[tauri::command]
pub async fn reference_summary_csv(
    app: AppHandle,
    request: ReferenceChangesRequest,
    destination: String,
    paired_averages: Option<bool>,
    workspace_token: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |storage| {
                storage.with_reference_analysis(&request, |analysis, scope| {
                    let path = std::path::Path::new(&destination);
                    if paired_averages == Some(true) {
                        analysis.reference_summary_csv_with_averages(&request, scope, path, true)
                    } else {
                        analysis.reference_summary_csv(&request, scope, path)
                    }
                    .map_err(String::from)
                })
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}
