//! Original UI management operations backed by revision-checked SQLite domains.
use crate::storage::shared_runtime::ReviewedWorkspace;
use crate::storage::shared_runtime::{ReportIndependentEdit, Runtime};
use crate::storage::{
    AnalysisReadError, GroupTreeEdit, ManagementReceipt, UnifiedCatalogReceipt,
    UnifiedManagementPage, UnifiedSettingsReview,
};
use tauri::{AppHandle, Manager};

pub(crate) fn group_handle(value: Option<String>) -> Result<Option<i64>, String> {
    value
        .map(|s| {
            s.parse::<i64>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| "Недопустимый идентификатор группы.".to_string())
        })
        .transpose()
}

command_args!(ManagementPageArgs {
    revision: i64 => "revision",
    kind: String => "kind",
    query: String => "query",
    group: Option<String> => "group",
    offset: u32 => "offset",
    limit: usize => "limit",
});

#[tauri::command]
pub async fn unified_management_page(
    app: AppHandle,
    args: ManagementPageArgs,
    workspace_token: Option<String>,
) -> Result<UnifiedManagementPage, AnalysisReadError> {
    let ManagementPageArgs {
        revision,
        kind,
        query,
        group,
        offset,
        limit,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute_cached_read(
            &app,
            workspace_token.as_deref(),
            |routed_storage| {
                routed_storage.unified_management_page(
                    revision,
                    &kind,
                    &query,
                    group_handle(group)?,
                    offset,
                    limit,
                )
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_group_member_names(
    app: AppHandle,
    revision: i64,
    group: String,
    workspace_token: Option<String>,
) -> Result<Vec<String>, String> {
    let group = group_handle(Some(group))?.ok_or("Выберите группу.")?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |storage| storage.unified_group_member_names(revision, group),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn unified_group_save(
    app: AppHandle,
    revision: i64,
    handle: Option<String>,
    id: String,
    name: String,
    works: Vec<String>,
    workspace_token: Option<String>,
) -> Result<ManagementReceipt, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let edit = match group_handle(handle)? {
            Some(handle) => ReportIndependentEdit::SaveGroupMembers {
                handle,
                id,
                name,
                works,
            },
            None if works.is_empty() => ReportIndependentEdit::CreateEmptyGroup { id, name },
            None => ReportIndependentEdit::CreateGroupWithMembers { id, name, works },
        };
        crate::native_management::save_staged_settings(
            &app,
            workspace_token.as_deref(),
            revision,
            edit,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GroupTreeAction {
    Create {
        id: String,
        name: String,
        parent: Option<String>,
    },
    Move {
        group: String,
        parent: Option<String>,
    },
    Delete {
        group: String,
        delete_descendants: bool,
        confirmed: bool,
        backup: Option<String>,
    },
}

#[tauri::command]
pub async fn unified_group_tree_edit(
    app: AppHandle,
    revision: i64,
    action: GroupTreeAction,
    workspace_token: Option<String>,
    expected_generation: Option<u64>,
) -> Result<ManagementReceipt, String> {
    fn required(value: String) -> Result<i64, String> {
        group_handle(Some(value))?.ok_or_else(|| "Выберите группу.".into())
    }
    let (edit, backup) = match action {
        GroupTreeAction::Create { id, name, parent } => {
            let parent = group_handle(parent)?;
            return tauri::async_runtime::spawn_blocking(move || {
                crate::native_management::save_staged_settings(
                    &app,
                    workspace_token.as_deref(),
                    revision,
                    ReportIndependentEdit::CreateGroupUnder { id, name, parent },
                )
            })
            .await
            .map_err(|error| error.to_string())?;
        }
        GroupTreeAction::Move { group, parent } => {
            let group = required(group)?;
            let parent = group_handle(parent)?;
            return tauri::async_runtime::spawn_blocking(move || {
                crate::native_management::save_staged_settings(
                    &app,
                    workspace_token.as_deref(),
                    revision,
                    ReportIndependentEdit::MoveGroup { group, parent },
                )
            })
            .await
            .map_err(|error| error.to_string())?;
        }
        GroupTreeAction::Delete {
            group,
            delete_descendants,
            confirmed,
            backup,
        } => (
            GroupTreeEdit::Delete {
                group: required(group)?,
                delete_descendants,
                confirmed,
            },
            backup,
        ),
    };
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Runtime>().delete_workspace_group_tree_reviewed(
            &app.state::<crate::storage::AppRestoreLock>(),
            workspace_token.as_deref(),
            revision,
            expected_generation,
            edit,
            backup.as_deref().map(std::path::Path::new),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

command_args!(GroupsDeleteArgs {
    revision: i64 => "revision",
    handles: Option<Vec<String>> => "handles",
    confirmed_count: usize => "confirmedCount",
    backup: Option<String> => "backup",
    confirmed: bool => "confirmed",
    workspace_token: Option<String> => "workspaceToken",
    expected_generation: Option<u64> => "expectedGeneration",
});

#[tauri::command]
pub async fn unified_groups_delete(
    app: AppHandle,
    args: GroupsDeleteArgs,
) -> Result<ManagementReceipt, String> {
    let GroupsDeleteArgs {
        revision,
        handles,
        confirmed_count,
        backup,
        confirmed,
        workspace_token,
        expected_generation,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        let handles = handles
            .map(|values| {
                if values.len() > 10_000 {
                    return Err("Выберите не более 10 000 групп.".into());
                }
                values
                    .into_iter()
                    .map(|value| {
                        group_handle(Some(value))?.ok_or_else(|| "Укажите группу.".to_string())
                    })
                    .collect::<Result<Vec<_>, String>>()
            })
            .transpose()?;
        app.state::<Runtime>().delete_workspace_groups_reviewed(
            &app.state::<crate::storage::AppRestoreLock>(),
            ReviewedWorkspace {
                workspace: workspace_token.as_deref(),
                revision,
                generation: expected_generation,
            },
            handles.as_deref(),
            confirmed_count,
            backup.as_deref().map(std::path::Path::new),
            confirmed,
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn unified_work_assign(
    app: AppHandle,
    revision: i64,
    work: String,
    group: Option<String>,
    workspace_token: Option<String>,
) -> Result<ManagementReceipt, String> {
    unified_works_assign(app, revision, vec![work], group, workspace_token).await
}

#[tauri::command]
pub async fn unified_works_assign(
    app: AppHandle,
    revision: i64,
    works: Vec<String>,
    group: Option<String>,
    workspace_token: Option<String>,
) -> Result<ManagementReceipt, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let edit = ReportIndependentEdit::AssignWorks {
            works,
            group: group_handle(group)?,
        };
        crate::native_management::save_staged_settings(
            &app,
            workspace_token.as_deref(),
            revision,
            edit,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_groups_preview(
    app: AppHandle,
    revision: i64,
    source: String,
    workspace_token: Option<String>,
) -> Result<UnifiedSettingsReview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                routed_storage.unified_groups_preview(revision, std::path::Path::new(&source))
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}
command_args!(GroupsImportArgs {
    revision: i64 => "revision",
    source: String => "source",
    hash: String => "hash",
    confirmed: bool => "confirmed",
    create_recovery: Option<bool> => "createRecovery",
    workspace_token: Option<String> => "workspaceToken",
    expected_generation: Option<u64> => "expectedGeneration",
});

#[tauri::command]
pub async fn unified_groups_import(
    app: AppHandle,
    args: GroupsImportArgs,
) -> Result<GroupsImportReceipt, String> {
    let GroupsImportArgs {
        revision,
        source,
        hash,
        confirmed,
        create_recovery,
        workspace_token,
        expected_generation,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = app.state::<Runtime>();
        let recovery_root = if create_recovery == Some(false) {
            None
        } else {
            let root = app
                .path()
                .app_local_data_dir()
                .map_err(|error| error.to_string())?;
            #[cfg(feature = "ci-webview2")]
            let root = if crate::smoke_configuration()?.is_some() {
                runtime.database_folder(false, workspace_token.as_deref())?
            } else {
                root
            };
            Some(root.join("group-import-backups"))
        };
        let (receipt, recovery_path) = runtime.import_workspace_groups_reviewed(
            &app.state::<crate::storage::AppRestoreLock>(),
            ReviewedWorkspace {
                workspace: workspace_token.as_deref(),
                revision,
                generation: expected_generation,
            },
            std::path::Path::new(&source),
            &hash,
            confirmed,
            recovery_root.as_deref(),
        )?;
        Ok(GroupsImportReceipt {
            receipt,
            recovery_path,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}
#[derive(serde::Serialize)]
pub struct GroupsImportReceipt {
    #[serde(flatten)]
    receipt: ManagementReceipt,
    recovery_path: Option<std::path::PathBuf>,
}
#[tauri::command]
pub async fn unified_groups_export(
    app: AppHandle,
    revision: i64,
    destination: String,
    workspace_token: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                routed_storage.unified_groups_export(revision, std::path::Path::new(&destination))
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_catalog_preview(
    app: AppHandle,
    revision: i64,
    source: String,
    workspace_token: Option<String>,
) -> Result<UnifiedSettingsReview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                routed_storage.unified_catalog_preview(revision, std::path::Path::new(&source))
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn unified_catalog_apply(
    app: AppHandle,
    revision: i64,
    source: String,
    hash: String,
    confirmed: bool,
    workspace_token: Option<String>,
) -> Result<UnifiedCatalogReceipt, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Runtime>().add_catalog_from_workbook(
            workspace_token.as_deref(),
            revision,
            std::path::Path::new(&source),
            &hash,
            confirmed,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}
