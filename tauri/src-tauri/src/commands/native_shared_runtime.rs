use crate::storage::{
    shared_runtime::{
        Access, PartsActivationPreview, PartsActivationReceipt, PersonalSourceRenameReceipt,
        Runtime, WorkspaceResetPreview, WorkspaceStatus,
    },
    AnalysisReadError, Storage, TransferDirection, TransferPeriod,
};
use tauri::{Manager, Runtime as TauriRuntime};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

pub fn execute<T, R: TauriRuntime, M: Manager<R>>(
    manager: &M,
    token: Option<&str>,
    access: Access,
    action: impl FnOnce(&Storage) -> Result<T, String>,
) -> Result<T, String> {
    manager.state::<Runtime>().execute(token, access, action)
}

pub fn execute_cached_read<T, R: TauriRuntime, M: Manager<R>>(
    manager: &M,
    token: Option<&str>,
    action: impl FnOnce(&Storage) -> Result<T, String>,
) -> Result<T, AnalysisReadError> {
    manager
        .state::<Runtime>()
        .execute_cached_read(token, None, |store| {
            action(store).map_err(AnalysisReadError::from)
        })
}
#[tauri::command]
pub async fn shared_workspace_status(app: tauri::AppHandle) -> Result<WorkspaceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<Runtime>().status())
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn open_database_folder(
    app: tauri::AppHandle,
    shared: bool,
    workspace_token: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let folder = app
            .state::<Runtime>()
            .database_folder(shared, workspace_token.as_deref())?;
        tauri_plugin_opener::open_path(folder, None::<&str>)
            .map_err(|_| "Проверьте, доступна ли папка в Проводнике.".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn native_personal_rename_parts_source(
    app: tauri::AppHandle,
    workspace_token: String,
    revision: i64,
    source_id: String,
    name: String,
) -> Result<PersonalSourceRenameReceipt, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Runtime>().rename_personal_parts_source(
            &app.state::<crate::storage::AppRestoreLock>(),
            &workspace_token,
            revision,
            &source_id,
            &name,
            |_| Ok(()),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn shared_workspace_choose_folder(
    app: tauri::AppHandle,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let parent = app
            .get_webview_window("main")
            .ok_or("Главное окно недоступно.")?;
        let Some(folder) = app
            .dialog()
            .file()
            .set_title("Общая папка команды")
            .set_parent(&parent)
            .blocking_pick_folder()
        else {
            return Ok(None);
        };
        let folder = folder.into_path().map_err(|e| e.to_string())?;
        let runtime = app.state::<Runtime>();
        if runtime.status()?.parts_only == Some(true)
            && std::fs::read_dir(&folder).map_err(|e| e.to_string())?.next().is_none()
        {
            let prompt = format!("Создать общую базу A/B в пустой папке «{}»?\n\nДля работы с ней на всех компьютерах нужна поддержка A/B. Личные отчёты останутся в личной базе.", folder.display());
            if !app.dialog().message(prompt).parent(&parent)
                .buttons(MessageDialogButtons::OkCancel).blocking_show()
            {
                return Ok(None);
            }
            runtime.grant_folder(folder.clone(), true)?;
        } else {
            runtime.grant(folder.clone())?;
        }
        Ok(Some(folder.to_string_lossy().into_owned()))
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn shared_workspace_connect(
    app: tauri::AppHandle,
    folder: String,
) -> Result<WorkspaceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Runtime>()
            .connect(std::path::Path::new(&folder))
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn shared_workspace_sync(app: tauri::AppHandle) -> Result<WorkspaceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<Runtime>().sync())
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn shared_workspace_disconnect(
    app: tauri::AppHandle,
    workspace_token: Option<String>,
) -> Result<WorkspaceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Runtime>()
            .disconnect(workspace_token.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn shared_workspace_discard_pending(
    app: tauri::AppHandle,
    workspace_token: Option<String>,
) -> Result<WorkspaceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Runtime>()
            .discard_pending(workspace_token.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn shared_workspace_reset_preview(
    app: tauri::AppHandle,
    workspace_token: String,
) -> Result<WorkspaceResetPreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Runtime>().preview_reset(&workspace_token)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn shared_workspace_reset_apply(
    app: tauri::AppHandle,
    workspace_token: String,
    preview: WorkspaceResetPreview,
) -> Result<WorkspaceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Runtime>()
            .reset_shared(&workspace_token, &preview)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(crate) fn parts_activation_smoke_available() -> Result<bool, String> {
    #[cfg(all(windows, feature = "ci-webview2"))]
    {
        Ok(std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && crate::smoke_configuration()?.is_some())
    }
    #[cfg(not(all(windows, feature = "ci-webview2")))]
    {
        Ok(false)
    }
}

fn require_parts_activation(runtime: &Runtime) -> Result<(), String> {
    if runtime.ordinary_parts_activation_available()? || parts_activation_smoke_available()? {
        return Ok(());
    }
    Err("Для включения A/B нужна доступная общая база с проверенным исходным снимком. Общая папка не изменена.".into())
}

#[tauri::command]
pub async fn shared_workspace_parts_activation_preview(
    app: tauri::AppHandle,
    workspace_token: String,
) -> Result<PartsActivationPreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = app.state::<Runtime>();
        require_parts_activation(&runtime)?;
        runtime.preview_parts_activation(&workspace_token)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn shared_workspace_parts_activation_apply(
    app: tauri::AppHandle,
    workspace_token: String,
    preview: PartsActivationPreview,
    clients_confirmed: bool,
) -> Result<PartsActivationReceipt, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = app.state::<Runtime>();
        require_parts_activation(&runtime)?;
        runtime.activate_parts(&workspace_token, &preview, clients_confirmed)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedWorkspaceReturnReceipt {
    pub folder: String,
    pub generation: u64,
    pub revision: i64,
    pub digest: String,
    pub v6_backup: String,
    pub v6_verification: String,
}

#[tauri::command]
pub async fn shared_workspace_return_to_v4(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    workspace_token: String,
    revision: i64,
) -> Result<Option<SharedWorkspaceReturnReceipt>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = app.state::<Runtime>();
        if runtime.status()?.shared_parts_return_available != Some(true) && !parts_activation_smoke_available()? {
            return Err("Для этой общей папки штатный возврат не подтверждён.".into());
        }
        let context = runtime.preview_shared_return(&workspace_token, revision)?;
        let Some(backup) = app.dialog().file()
            .set_title("Выбрать проверенный резерв v4 до включения A/B")
            .add_filter("Копия SQLite", &["sqlite3"])
            .set_parent(&window).blocking_pick_file()
        else { return Ok(None) };
        let backup = backup.into_path().map_err(|error| error.to_string())?;
        let Some(destination) = app.dialog().file()
            .set_title("Выбрать отдельную пустую общую папку для v4")
            .set_parent(&window).blocking_pick_folder()
        else { return Ok(None) };
        let destination = destination.into_path().map_err(|error| error.to_string())?;
        let review = runtime.review_shared_return(&workspace_token, &context, &destination, &backup)?;
        let prompt = format!(
            "Восстановить v4 в отдельной общей папке?\n\nИсходная папка A/B: {}\nПоколение {}, локальная ревизия {}, SHA-256 снимка: {}\n\nРезерв v4: {}\nПапка назначения: {}\n\nТекущая v6 будет проверена и сохранена отдельно. Остановите запись других клиентов до завершения операции. После подтверждения исходная папка останется подключённой. Для работы с v4 все клиенты явно переподключаются к новой папке.",
            review.source().display(), review.generation(), review.local_revision(), review.digest(),
            review.activation_backup().display(), review.destination().display(),
        );
        if !app.dialog().message(prompt).parent(&window)
            .buttons(MessageDialogButtons::OkCancel).blocking_show()
        {
            return Ok(None);
        }
        let receipt = runtime.publish_reviewed_shared_return(&workspace_token, &review)?;
        Ok(Some(SharedWorkspaceReturnReceipt {
            folder: review.destination().to_string_lossy().into_owned(),
            generation: receipt.generation,
            revision: receipt.revision,
            digest: receipt.digest,
            v6_backup: receipt.v6_backup.to_string_lossy().into_owned(),
            v6_verification: receipt.v6_verification,
        }))
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn shared_workspace_set_snapshot_retention(
    app: tauri::AppHandle,
    workspace_token: String,
    enabled: bool,
) -> Result<WorkspaceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Runtime>()
            .set_snapshot_retention(&workspace_token, enabled)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn shared_workspace_transfer_preview(
    app: tauri::AppHandle,
    workspace_token: String,
    page: usize,
    direction: Option<TransferDirection>,
    period: Option<TransferPeriod>,
    selection: Option<crate::storage::TransferSelection>,
) -> Result<crate::storage::TransferPreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Runtime>().review_report_transfer(
            Some(&workspace_token),
            page,
            direction.unwrap_or_default(),
            period.as_ref(),
            selection.as_ref(),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn shared_workspace_transfer_apply(
    app: tauri::AppHandle,
    workspace_token: String,
    source_revision: i64,
    target_revision: i64,
    selected_ids: Vec<String>,
    direction: Option<TransferDirection>,
) -> Result<crate::storage::TransferReceipt, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Runtime>().apply_reviewed_report_transfer(
            Some(&app.state::<crate::storage::AppRestoreLock>()),
            Some(&workspace_token),
            &crate::storage::TransferSelection {
                source_revision,
                target_revision,
                selected_ids,
            },
            direction.unwrap_or_default(),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn shared_workspace_rename_parts_source(
    app: tauri::AppHandle,
    workspace_token: String,
    generation: u64,
    source_id: String,
    name: String,
) -> Result<WorkspaceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Runtime>()
            .rename_parts_source(&workspace_token, generation, &source_id, &name)
    })
    .await
    .map_err(|error| error.to_string())?
}
