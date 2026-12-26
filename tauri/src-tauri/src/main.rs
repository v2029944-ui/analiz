#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod windows_caption;
#[cfg(windows)]
mod windows_startup;
#[cfg(windows)]
mod windows_restart;
#[cfg(windows)]
mod windows_taskbar;
#[macro_use]
mod command_args;
mod runtime_options;
use analiz_rabot_tauri::storage;
use runtime_options::DataModel;
#[path = "commands/guarded_updater.rs"]
mod guarded_updater;
#[path = "commands/native_shared_runtime.rs"]
mod native_shared_runtime;
#[path = "commands/personal/managed_reports.rs"]
mod managed_reports;
use managed_reports::native_managed_report;
#[cfg(feature = "ci-webview2")]
#[path = "commands/isolated_smoke.rs"]
mod isolated_smoke;
#[cfg(not(feature = "ci-webview2"))]
#[path = "commands/personal/personal_switch_settings.rs"]
mod personal_switch_settings;
#[cfg(feature = "ci-webview2")]
#[path = "commands/personal/personal_switch_smoke.rs"]
mod personal_switch_smoke;
use native_shared_runtime::{
    shared_workspace_choose_folder, shared_workspace_connect, shared_workspace_discard_pending,
    shared_workspace_disconnect, shared_workspace_status, shared_workspace_sync,
    shared_workspace_transfer_apply, shared_workspace_transfer_preview,
};
use native_shared_runtime::{
    shared_workspace_parts_activation_apply, shared_workspace_parts_activation_preview,
};
use native_shared_runtime::{
    shared_workspace_rename_parts_source, shared_workspace_reset_apply,
    shared_workspace_reset_preview, shared_workspace_set_snapshot_retention,
};
#[path = "commands/native_analysis_queries.rs"]
mod native_analysis_queries;
#[path = "commands/import/mod.rs"]
mod native_import;
#[path = "commands/native_management.rs"]
mod native_management;
use native_analysis_queries::*;
#[path = "commands/native_advanced_analysis.rs"]
mod native_advanced_analysis;
use native_advanced_analysis::{
    native_changes_csv, native_changes_page, native_composition_page, native_pattern_page,
};
#[path = "commands/exports/native_reference_trend_csv.rs"]
mod native_reference_trend_csv;
use native_reference_trend_csv::reference_trend_csv;
#[path = "commands/exports/native_reference_detail_csv.rs"]
mod native_reference_detail_csv;
use native_reference_detail_csv::reference_detail_csv;
#[path = "commands/native_coverage.rs"]
mod native_coverage;
#[path = "commands/native_pagination.rs"]
mod native_pagination;
#[path = "commands/native_report_quality.rs"]
mod native_report_quality;
use native_pagination::{
    native_quality_matrix_reports_at_page, unified_report_org_window, unified_report_rows_window,
    unified_report_window,
};
#[path = "commands/native_reference_changes.rs"]
mod native_reference_changes;
use native_coverage::{native_quality_matrix_page, native_quality_matrix_reports};
use native_reference_changes::{
    native_daily_changes, native_daily_changes_csv, native_daily_summary_csv, reference_changes,
    reference_changes_csv, reference_changes_print, reference_summary_csv,
};
#[path = "commands/native_name_selection.rs"]
mod native_name_selection;
#[path = "commands/unified_commands.rs"]
mod unified_commands;
#[path = "commands/unified_management.rs"]
mod unified_management;
use unified_commands::*;
use unified_management::*;

use native_management::{
    native_catalog_page, native_delete_report, native_member_page, native_settings_edit,
};
use native_report_quality::native_report_quality_page;

use native_import::form::{native_import_form, native_import_periods};
use native_import::parts_watch::{native_parts_watch, PartsWatcher};
use native_import::{
    native_folder_import_apply, native_folder_import_preview, native_folder_import_session,
    native_import_sheets, native_legacy_import_apply, native_legacy_import_preview,
    native_legacy_import_sheets, native_parts_import_apply, native_parts_import_preview,
    native_parts_import_outcome, native_parts_import_sources, native_preview_quality_csv, native_preview_quality_page,
    native_wide_import_apply, native_wide_import_preview,
};

use storage::{ReadFilter, ReportHeader, Rule};
use tauri::{Manager, State};

#[tauri::command]
fn set_window_caption(
    window: tauri::Window,
    background: Option<[u8; 3]>,
    dark: bool,
) -> Result<bool, String> {
    #[cfg(windows)]
    {
        let hwnd = window.hwnd().map_err(|error| error.to_string())?;
        windows_caption::apply(hwnd, background, dark).map_err(|error| error.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = (window, background, dark);
        Ok(false)
    }
}

#[tauri::command]
async fn native_report_calendar(
    app: tauri::AppHandle,
    revision: i64,
    year: i32,
    workspace_token: Option<String>,
) -> Result<storage::ReportCalendar, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| routed_storage.report_calendar(revision, year),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

// Report kind (family) is independent of day/week/month periodicity.
// Commands only exchange bounded metadata and measured totals with WebView.
#[tauri::command]
fn native_metric_kinds() -> Result<Vec<storage::MetricKind>, String> {
    storage::metric_kinds()
}

#[tauri::command]
async fn native_metric_preview(
    app: tauri::AppHandle,
    source: String,
    workspace_token: Option<String>,
) -> Result<storage::MetricReview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<storage::shared_runtime::Runtime>()
            .preview_metric_import(
                workspace_token.as_deref(),
                storage::MetricImport::Json { source: &source },
            )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn native_metric_apply(
    app: tauri::AppHandle,
    source: String,
    review_token: String,
    workspace_token: Option<String>,
) -> Result<storage::MetricReceipt, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<storage::shared_runtime::Runtime>()
            .apply_workspace_metric_import(
                &app.state::<storage::AppRestoreLock>(),
                workspace_token.as_deref(),
                storage::MetricImport::Json { source: &source },
                &review_token,
            )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn native_metric_xlsx_profiles() -> Result<Vec<storage::MetricXlsxProfile>, String> {
    storage::metric_xlsx_profiles()
}
#[tauri::command]
async fn native_metric_xlsx_preview(
    app: tauri::AppHandle,
    source: String,
    profile: String,
    start: String,
    end: String,
    workspace_token: Option<String>,
) -> Result<storage::MetricReview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<storage::shared_runtime::Runtime>()
            .preview_metric_import(
                workspace_token.as_deref(),
                storage::MetricImport::Xlsx {
                    source: &source,
                    profile: &profile,
                    start: &start,
                    end: &end,
                },
            )
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn native_metric_xlsx_apply(
    app: tauri::AppHandle,
    source: String,
    profile: String,
    start: String,
    end: String,
    review_token: String,
    workspace_token: Option<String>,
) -> Result<storage::MetricReceipt, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<storage::shared_runtime::Runtime>()
            .apply_workspace_metric_import(
                &app.state::<storage::AppRestoreLock>(),
                workspace_token.as_deref(),
                storage::MetricImport::Xlsx {
                    source: &source,
                    profile: &profile,
                    start: &start,
                    end: &end,
                },
                &review_token,
            )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn native_metric_summary(
    app: tauri::AppHandle,
    kind: String,
    start: String,
    end: String,
    workspace_token: Option<String>,
) -> Result<storage::MetricSummary, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| routed_storage.metric_summary(&kind, &start, &end),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct NativeReportCursor {
    start: String,
    id: String,
}

// SQLite reads are executed away from the WebView thread. The existing D1
// backend guarantees bounded metadata pages and revision-checked keyset order.
#[tauri::command]
async fn native_read_revision(
    app: tauri::AppHandle,
    workspace_token: Option<String>,
) -> Result<i64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| routed_storage.revision(),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn native_report_page(
    app: tauri::AppHandle,
    revision: i64,
    filter: ReadFilter,
    after: Option<NativeReportCursor>,
    limit: usize,
    workspace_token: Option<String>,
) -> Result<Vec<ReportHeader>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                routed_storage.report_page(
                    revision,
                    &filter,
                    after
                        .as_ref()
                        .map(|cursor| (cursor.start.as_str(), cursor.id.as_str())),
                    limit,
                )
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(serde::Serialize)]
struct NativeGroup {
    handle: String,
    id: String,
    name: String,
    members: i64,
}

#[tauri::command]
async fn native_settings_bootstrap(
    app: tauri::AppHandle,
    workspace_token: Option<String>,
) -> Result<storage::ManagementBootstrap, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            storage::Storage::prepare_management_bootstrap,
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn native_group_page(
    app: tauri::AppHandle,
    revision: i64,
    after_handle: Option<String>,
    limit: usize,
    workspace_token: Option<String>,
) -> Result<Vec<NativeGroup>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                native_management::page_limit(limit)?;
                let after = after_handle
                    .as_deref()
                    .map(|value| {
                        value
                            .parse::<i64>()
                            .map_err(|_| "Invalid group cursor".to_string())
                    })
                    .transpose()?;
                let groups = routed_storage.management_group_page(revision, "", after, limit)?;
                Ok(groups
                    .into_iter()
                    .map(|group| NativeGroup {
                        handle: group.handle.to_string(),
                        id: group.id,
                        name: group.name,
                        members: group.members,
                    })
                    .collect())
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn native_group_rename(
    app: tauri::AppHandle,
    revision: i64,
    handle: String,
    name: String,
    workspace_token: Option<String>,
) -> Result<i64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use crate::storage::shared_runtime::ReportIndependentEdit;
        let handle = handle
            .parse::<i64>()
            .map_err(|_| "Invalid group handle".to_string())?;
        native_management::save_staged_settings(
            &app,
            workspace_token.as_deref(),
            revision,
            ReportIndependentEdit::RenameGroup { handle, name },
        )
        .map(|receipt| receipt.revision)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(Default)]
struct LastBackup(std::sync::Mutex<Option<(std::path::PathBuf, std::path::PathBuf)>>);

#[tauri::command]
async fn native_backup_sqlite(
    app: tauri::AppHandle,
    destination: String,
    workspace_token: Option<String>,
) -> Result<i64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                if destination.len() > 32767 {
                    return Err("Backup destination is too long".to_string());
                }
                let path = std::path::PathBuf::from(destination);
                let parent = path
                    .parent()
                    .ok_or("У файла копии нет папки.")?
                    .canonicalize()
                    .map_err(|error| error.to_string())?;
                let last = app.state::<LastBackup>();
                let mut saved = last.0.lock().map_err(|e| e.to_string())?;
                let revision = routed_storage.backup_sqlite_verified(&path)?;
                *saved = Some((path, parent));
                Ok(revision)
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn native_scheduled_backup(
    app: tauri::AppHandle,
    enabled: Option<bool>,
    workspace_token: Option<String>,
) -> Result<storage::ScheduledBackupStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<storage::shared_runtime::Runtime>()
            .scheduled_backup(workspace_token.as_deref(), enabled)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn native_open_backup_folder(
    app: tauri::AppHandle,
    destination: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let last = app.state::<LastBackup>();
        let saved = last.0.lock().map_err(|e| e.to_string())?;
        let (file, directory) = saved.as_ref().ok_or("Сначала сохраните копию базы.")?;
        if file.as_path() != std::path::Path::new(&destination)
            || !file.symlink_metadata().is_ok_and(|meta| meta.is_file())
            || file.canonicalize().map_err(|e| e.to_string())?.parent() != Some(directory.as_path())
        {
            return Err("Проверенная копия перемещена или больше недоступна.".into());
        }
        tauri_plugin_opener::open_path(directory.as_path(), None::<&str>).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn native_restore_pending(
    app: tauri::AppHandle,
    workspace_token: Option<String>,
) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            storage::shared_runtime::Access::PersonalOnly,
            |store| {
                if app.state::<DataModel>().parts_only() {
                    app.state::<storage::AppRestoreLock>()
                        .parts_restore_pending(store)
                } else {
                    store.restore_is_pending()
                }
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn native_restore_preview(
    app: tauri::AppHandle,
    source: String,
    workspace_token: Option<String>,
) -> Result<storage::RestorePreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                if source.len() > 32767 {
                    return Err("Слишком длинный путь к копии.".into());
                }
                if app.state::<DataModel>().parts_only() {
                    routed_storage.parts_backup_preview(std::path::Path::new(&source))
                } else {
                    routed_storage.restore_preview(std::path::Path::new(&source))
                }
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn native_restore_copy(
    app: tauri::AppHandle,
    source: String,
    verification: String,
    destination: String,
    workspace_token: Option<String>,
) -> Result<storage::RestorePreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                if source.len() > 32767 || destination.len() > 32767 {
                    return Err("Слишком длинный путь к файлу.".into());
                }
                if app.state::<DataModel>().parts_only() {
                    routed_storage.parts_backup_preview(std::path::Path::new(&source))?;
                }
                routed_storage.restore_verified_copy(
                    std::path::Path::new(&source),
                    &verification,
                    std::path::Path::new(&destination),
                )
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn native_restore_schedule(
    app: tauri::AppHandle,
    source: String,
    verification: String,
    revision: Option<i64>,
    workspace_token: Option<String>,
) -> Result<storage::ScheduledRestore, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::PersonalOnly,
            |routed_storage| {
                if source.len() > 32767 {
                    return Err("Слишком длинный путь к резервной копии.".into());
                }
                if let Some(expected) = revision {
                    if routed_storage.revision()? != expected {
                        return Err("Личная база изменилась. Проверьте копию ещё раз.".into());
                    }
                }
                if app.state::<DataModel>().parts_only() {
                    return app
                        .state::<storage::AppRestoreLock>()
                        .schedule_parts_restore(
                            routed_storage,
                            std::path::Path::new(&source),
                            &verification,
                            revision.ok_or("Проверьте актуальную ревизию личной базы.")?,
                        );
                }
                app.state::<storage::AppRestoreLock>()
                    .schedule_legacy_restore(
                        routed_storage,
                        std::path::Path::new(&source),
                        &verification,
                    )
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn native_restore_launch_info(
    state: State<'_, storage::RestoreLaunchInfo>,
) -> Option<storage::RestoreLaunchResult> {
    state.0.clone()
}

#[tauri::command]
async fn native_restore_cancel(
    app: tauri::AppHandle,
    workspace_token: Option<String>,
) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::PersonalOnly,
            |store| {
                let lease = app.state::<storage::AppRestoreLock>();
                if app.state::<DataModel>().parts_only() {
                    lease.cancel_parts_restore(store)
                } else {
                    lease.cancel_legacy_restore(store)
                }
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_info(
    app: tauri::AppHandle,
    workspace_token: Option<String>,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            storage::shared_runtime::Access::Read,
            |store| store.info(),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn set_folder(
    app: tauri::AppHandle,
    folder: String,
    workspace_token: Option<String>,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if app.state::<DataModel>().parts_only() {
            return app
                .state::<storage::shared_runtime::Runtime>()
                .choose_preview_excel(
                    workspace_token.as_deref().ok_or("Выберите рабочую базу.")?,
                    &folder,
                );
        }
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            storage::shared_runtime::Access::Local,
            |store| store.set_folder(folder),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn native_set_rule_checked(
    app: tauri::AppHandle,
    name: String,
    rule: Rule,
    revision: i64,
    folder: String,
    signature: String,
    workspace_token: Option<String>,
) -> Result<i64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Local,
            |routed_storage| {
                routed_storage.set_rule_checked(name, rule, revision, folder, signature)
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn native_import_folder_context(
    app: tauri::AppHandle,
    source: String,
    workspace_token: Option<String>,
) -> Result<Option<serde_json::Value>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if app.state::<DataModel>().parts_only() {
            return app
                .state::<storage::shared_runtime::Runtime>()
                .preview_excel_context(
                    workspace_token.as_deref().ok_or("Выберите рабочую базу.")?,
                    std::path::Path::new(&source),
                );
        }
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            storage::shared_runtime::Access::Read,
            |store| store.import_folder_context(std::path::Path::new(&source)),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn list_excel(
    app: tauri::AppHandle,
    workspace_token: Option<String>,
    background: Option<bool>,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if background == Some(true) || app.state::<DataModel>().parts_only() {
            return app
                .state::<storage::shared_runtime::Runtime>()
                .poll_excel_folder(workspace_token.as_deref());
        }
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            storage::shared_runtime::Access::Read,
            |store| store.list_excel(),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn open_data_folder(
    app: tauri::AppHandle,
    workspace_token: Option<String>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            storage::shared_runtime::Access::Read,
            |store| {
                tauri_plugin_opener::open_path(store.root(), None::<&str>)
                    .map_err(|e| e.to_string())?;
                Ok(String::new())
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn updater_configured(app: tauri::AppHandle) -> bool {
    !app.state::<DataModel>().updater_key().is_empty()
}

#[cfg(feature = "ci-webview2")]
fn smoke_configuration() -> Result<Option<(std::path::PathBuf, u16)>, String> {
    let Some(root) = std::env::var_os("ANALIZ_SMOKE_DATA_ROOT") else {
        return Ok(None);
    };
    let root = std::path::PathBuf::from(root);
    if !root.is_absolute()
        || root
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err("Smoke data root must be an absolute local fixture directory".into());
    }
    #[cfg(windows)]
    if !matches!(root.components().next(), Some(std::path::Component::Prefix(prefix))
        if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
    {
        return Err("Smoke data root must use a local disk path, not UNC".into());
    }
    let port = std::env::var("ANALIZ_SMOKE_CDP_PORT")
        .unwrap_or_else(|_| "9227".into())
        .parse::<u16>()
        .map_err(|_| "Invalid smoke CDP port")?;
    if port == 0 {
        return Err("Invalid smoke CDP port".into());
    }
    Ok(Some((root, port)))
}

fn main() {
    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    let model = DataModel::from_config(context.config()).expect("Invalid data model configuration");
    #[cfg(windows)]
    if let Err(error) = windows_taskbar::set_process_identity(&context.config().identifier) {
        eprintln!("Unable to set Windows application identity: {error}");
    }
    // Build the window hidden and set its shell properties before Explorer groups it.
    #[cfg(windows)]
    let startup_windows: Vec<_> = context
        .config_mut()
        .app
        .windows
        .iter_mut()
        .filter(|window| window.create)
        .map(|window| {
            let config = window.clone();
            window.create = false;
            config
        })
        .collect();
    #[cfg(feature = "ci-webview2")]
    let smoke = smoke_configuration().expect("Invalid CI-only smoke configuration");
    #[cfg(all(feature = "ci-webview2", not(windows)))]
    if smoke.is_some() {
        for window in &mut context.config_mut().app.windows {
            window.create = false;
        }
    }
    #[cfg(windows)]
    let startup = if model.parts_only() && startup_windows.iter().any(|window| window.visible) {
        windows_startup::start()
    } else {
        None
    };
    let builder = tauri::Builder::default().manage(model);
    #[cfg(windows)]
    let builder = builder.on_page_load(|webview, page| {
        // Apply the native small and large icons to the window that actually finished loading, including cold WebView2 starts.
        if matches!(page.event(), tauri::webview::PageLoadEvent::Finished) {
            let icon = webview
                .window()
                .hwnd()
                .map_err(|error| std::io::Error::other(error.to_string()))
                .and_then(|hwnd| {
                    windows_taskbar::set_window_icons(hwnd).map_err(std::io::Error::other)
                });
            if let Err(error) = icon {
                eprintln!("Unable to set the Windows taskbar icon: {error}");
            }
        }
    });
    builder
        .on_window_event(|window, event| {
            #[cfg(windows)]
            if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                if let Ok(hwnd) = window.hwnd() {
                    if let Err(error) = windows_taskbar::clear_relaunch(hwnd) {
                        eprintln!("Unable to clear Windows relaunch metadata: {error}");
                    }
                }
            }
            if matches!(event, tauri::WindowEvent::Destroyed) {
                if let Some(runtime) = window.try_state::<storage::shared_runtime::Runtime>() {
                    runtime.close_window(window.label());
                }
            }
        })
        .plugin(guarded_updater::GuardedUpdater::new(model.updater_key()))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(move |app| {
            #[cfg(windows)]
            let mut startup = startup;
            #[cfg(windows)]
            if let Some(sender) = &startup {
                let _ = sender.send(storage::StartupPhase::Local);
            }
            #[cfg(feature = "ci-webview2")]
            let personal_smoke = personal_switch_smoke::confirmed_profile(smoke.as_ref().map(|(root, _)| root.as_path()))
                .map_err(std::io::Error::other)?;
            // Keep the preview's personal database, locks and backups separate
            // from the installed application, even on the first launch.
            let parts_only = model.parts_only();
            let folder = if parts_only {
                "Анализ работ 2.0 Preview AB"
            } else {
                "Анализ работ"
            };
            let root = app.path().document_dir()?.join(folder);
            #[cfg(feature = "ci-webview2")]
            let root = smoke.as_ref().map(|(root, _)| root.clone()).unwrap_or(root);
            #[cfg(feature = "ci-webview2")]
            if smoke.is_some() {
                std::fs::create_dir_all(&root)?;
                storage::check_local_cache(&root).map_err(std::io::Error::other)?;
            }
            // Hold one exclusive lock for the entire application lifetime.
            // Offline recovery runs before ANY native SQLite connection opens.
            let (lease, restored) = if parts_only {
                use tauri_plugin_dialog::DialogExt;
                storage::AppRestoreLock::acquire_for_parts_startup(&root).map_err(|error| {
                    #[cfg(windows)]
                    drop(startup.take());
                    app.dialog().message(&error).title("Не удалось открыть личную базу A/B").blocking_show();
                    std::io::Error::other(error)
                })?
            } else {
                storage::AppRestoreLock::acquire_for_startup(&root).map_err(std::io::Error::other)?
            };
            let private_root = app.path().app_local_data_dir()?.join("shared-runtime");
            #[cfg(feature = "ci-webview2")]
            let private_root = smoke
                .as_ref()
                .map(|(root, _)| root.join("shared-runtime"))
                .unwrap_or(private_root);
            let report = |_phase: storage::StartupPhase| {
                #[cfg(windows)]
                if let Some(sender) = &startup {
                    let _ = sender.send(_phase);
                }
            };
            let designer_root = private_root.with_file_name("managed-reports");
            app.manage(managed_reports::Designer::new(
                designer_root,
                #[cfg(feature = "ci-webview2")]
                smoke.as_ref().map(|(directory, _)| directory.join("managed-input")),
            ));
            let desktop = || if parts_only {
                storage::shared_runtime::Runtime::with_startup_progress(root.clone(), private_root, &lease, &report)
            } else {
                storage::shared_runtime::Runtime::with_cache(root.clone(), private_root)
            };
            #[cfg(not(feature = "ci-webview2"))]
            let runtime = desktop().map_err(std::io::Error::other)?;
            #[cfg(feature = "ci-webview2")]
            let runtime = match isolated_smoke::launch(smoke.as_ref().map(|(r, _)| r.as_path()), parts_only)
                .map_err(std::io::Error::other)? {
                Some((runtime, stand)) => {
                    app.manage(stand);
                    runtime
                }
                None => desktop().map_err(std::io::Error::other)?,
            };
            #[cfg(feature = "ci-webview2")]
            if !parts_only && personal_smoke.is_some() {
                runtime.bind_personal_excel(&lease).map_err(std::io::Error::other)?;
            }
            #[cfg(not(feature = "ci-webview2"))]
            if !parts_only {
                runtime.bind_personal_excel(&lease).map_err(std::io::Error::other)?;
            }
            app.manage(LastBackup::default());
            app.manage(PartsWatcher::default());
            app.manage(lease);
            #[cfg(not(feature = "ci-webview2"))]
            app.manage(personal_switch_settings::PersonalSwitchWindow::default());
            #[cfg(feature = "ci-webview2")]
            if let Some(profile) = personal_smoke {
                runtime.enable_diagnostic_personal_excel().map_err(std::io::Error::other)?;
                app.manage(profile);
            }
            #[cfg(feature = "ci-webview2")]
            if native_shared_runtime::parts_activation_smoke_available().map_err(std::io::Error::other)? {
                runtime.allow_shared_parts_activation_smoke().map_err(std::io::Error::other)?;
            }
            report(storage::StartupPhase::Interface);
            app.manage(runtime);
            app.manage(storage::RestoreLaunchInfo(restored));
            #[cfg(any(windows, feature = "ci-webview2"))]
            {
                #[cfg(not(windows))]
                let startup_windows = if smoke.is_some() {
                    app.config().app.windows.clone()
                } else {
                    Vec::new()
                };
                for config in &startup_windows {
                    let create = || -> tauri::Result<_> {
                        let builder = tauri::WebviewWindowBuilder::from_config(app, config)?;
                        #[cfg(windows)]
                        let builder = builder.visible(false);
                        #[cfg(feature = "ci-webview2")]
                        let builder = if let Some((_, port)) = &smoke {
                            builder.data_directory(root.join(format!("webview-profile-{port}")))
                                .additional_browser_args(&format!(
                                    "--remote-debugging-address=127.0.0.1 --remote-debugging-port={port}"
                                ))
                        } else {
                            builder
                        };
                        #[cfg(feature = "ci-webview2")]
                        let builder = if app.try_state::<isolated_smoke::Stand>().is_some() {
                            builder.initialization_script(include_str!("commands/isolated-panel.js"))
                        } else { builder };
                        builder.build()
                    };
                    #[cfg(windows)]
                    let _window = if parts_only && config.visible {
                        match windows_restart::open(create, || report(storage::StartupPhase::WaitingForBrowser)) {
                            Err(error) if windows_restart::busy(&error) => {
                                use tauri_plugin_dialog::DialogExt;
                                drop(startup.take());
                                app.dialog()
                                    .message("Предыдущее окно ещё закрывается. Подождите несколько секунд и запустите приложение снова. Удалять профиль или базу не нужно.")
                                    .title("Не удалось открыть окно приложения")
                                    .blocking_show();
                                return Err(error.into());
                            }
                            result => result?,
                        }
                    } else {
                        create()?
                    };
                    #[cfg(not(windows))]
                    let _window = create()?;
                    #[cfg(windows)]
                    {
                        match _window.hwnd() {
                            Ok(hwnd) => {
                                if let Err(error) = windows_taskbar::set_window_icons(hwnd) {
                                    eprintln!("Unable to set the Windows taskbar icon: {error}");
                                }
                                if let Err(error) = windows_taskbar::configure_relaunch(hwnd, &app.config().identifier) {
                                    eprintln!("Unable to set Windows relaunch metadata: {error}");
                                }
                            }
                            Err(error) => eprintln!("Unable to obtain the Windows window handle: {error}"),
                        }
                        if config.visible {
                            _window.show()?;
                            if config.focus {
                                if let Err(error) = _window.set_focus() {
                                    eprintln!("Unable to focus the startup window: {error}");
                                }
                            }
                        }
                    }
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            #[cfg(feature = "ci-webview2")]
            personal_switch_smoke::smoke_personal_v2,
            #[cfg(feature = "ci-webview2")]
            isolated_smoke::smoke_generation,
            #[cfg(feature = "ci-webview2")]
            personal_switch_smoke::smoke_personal_update_resource,
            #[cfg(feature = "ci-webview2")]
            personal_switch_smoke::smoke_personal_excel,
            #[cfg(feature = "ci-webview2")]
            personal_switch_smoke::smoke_personal_rename_source,
            #[cfg(feature = "ci-webview2")]
            personal_switch_smoke::smoke_personal_switch_settings,
            set_window_caption,
            shared_workspace_status,
            native_shared_runtime::open_database_folder,
            shared_workspace_choose_folder,
            shared_workspace_connect,
            shared_workspace_sync,
            shared_workspace_disconnect,
            shared_workspace_discard_pending,
            shared_workspace_reset_preview,
            shared_workspace_reset_apply,
            shared_workspace_parts_activation_preview,
            shared_workspace_parts_activation_apply,
            native_shared_runtime::shared_workspace_return_to_v4,
            shared_workspace_set_snapshot_retention,
            shared_workspace_rename_parts_source,
            native_shared_runtime::native_personal_rename_parts_source,
            shared_workspace_transfer_preview,
            shared_workspace_transfer_apply,
            reference_changes,
            native_daily_changes,
            native_daily_changes_csv,
            reference_changes_csv,
            reference_changes_print,
            reference_summary_csv,
            native_daily_summary_csv,
            unified_period_options,
            unified_name_options,
            unified_changes_page,
            unified_changes_csv,
            reference_trend_csv,
            reference_detail_csv,
            unified_pattern_page,
            unified_comparison_page,
            unified_comparison_window,
            unified_organization_work_window,
            unified_group_audit_page,
            unified_group_audit_assign,
            unified_rename_organizations,
            unified_clear_reports,
            unified_report_deletion_count,
            unified_delete_reports,
            unified_report_page,
            unified_report_summary,
            unified_report_org_page,
            unified_report_window,
            unified_report_org_window,
            unified_report_rows_window,
            native_quality_matrix_reports_at_page,
            unified_quality_page,
            unified_calendar,
            unified_group_audit_csv,
            unified_quality_csv,
            unified_management_page,
            unified_group_member_names,
            unified_group_save,
            unified_group_tree_edit,
            unified_work_assign,
            unified_works_assign,
            unified_groups_preview,
            unified_groups_import,
            unified_groups_export,
            unified_groups_delete,
            unified_catalog_preview,
            unified_catalog_apply,
            updater_configured,
            native_read_revision,
            native_report_page,
            native_report_calendar,
            native_report_quality_page,
            native_quality_matrix_page,
            native_quality_matrix_reports,
            native_settings_bootstrap,
            native_group_page,
            native_group_rename,
            native_catalog_page,
            native_delete_report,
            native_member_page,
            native_settings_edit,
            native_analysis_index_page,
            native_analysis_index_type,
            native_analysis_index_settings,
            native_analysis_name_options,
            native_analysis_range,
            native_daily_analysis_summary,
            native_daily_analysis_compare,
            native_daily_structure,
            native_daily_analysis_compare_window,
            native_daily_analysis_trends,
            native_analysis_timeline,
            native_analysis_ranking,
            native_analysis_organization_trends,
            native_analysis_work_timeline,
            native_analysis_work_timelines,
            analysis_cache_diagnostics,
            native_analysis_compare,
            native_daily_rollup,
            native_filter_periods,
            native_period_span,
            native_report_year,
            native_dynamics_grid,
            native_daily_bounds,
            native_daily_filter_context,
            native_daily_source_rollup,
            native_changes_page,
            native_changes_csv,
            native_pattern_page,
            native_composition_page,
            native_analysis_organizations,
            native_analysis_range_page,
            native_export_range_csv,
            native_backup_sqlite,
            native_scheduled_backup,
            native_open_backup_folder,
            #[cfg(not(feature = "ci-webview2"))]
            personal_switch_settings::native_personal_switch_settings,
            native_restore_pending,
            native_restore_preview,
            native_restore_copy,
            native_restore_schedule,
            native_restore_launch_info,
            native_restore_cancel,
            native_folder_import_session,
            native_folder_import_preview,
            native_folder_import_apply,
            native_managed_report,
            native_parts_import_sources,
            native_parts_import_preview,
            native_parts_import_apply,
            native_parts_import_outcome,
            native_parts_watch,
            native_import_form,
            native_import_periods,
            native_wide_import_preview,
            native_wide_import_apply,
            native_preview_quality_page,
            native_preview_quality_csv,
            native_import_folder_context,
            native_import_sheets,
            native_legacy_import_sheets,
            native_legacy_import_preview,
            native_legacy_import_apply,
            native_metric_kinds,
            native_metric_preview,
            native_metric_apply,
            native_metric_summary,
            native_metric_xlsx_profiles,
            native_metric_xlsx_preview,
            native_metric_xlsx_apply,
            get_info,
            set_folder,
            native_set_rule_checked,
            list_excel,
            open_data_folder
        ])
        .run(context)
        .expect("Failed to start Tauri application");
}
