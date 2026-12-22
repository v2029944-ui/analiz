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
// Also used before dispatching either personal or shared workbook commands.
pub(crate) fn desktop_status(runtime: &Runtime) -> Result<WorkspaceStatus, String> {
    runtime.desktop_route()?.status()
}

#[tauri::command]
pub async fn shared_workspace_status(app: tauri::AppHandle) -> Result<WorkspaceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
            let rt = app.state::<Runtime>();
            #[cfg(feature = "ci-webview2")]
            if let Some(stand) = app.try_state::<crate::isolated_smoke::Stand>() {
                return stand.status(&rt);
            }
            desktop_status(&rt)
        })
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
        let runtime = app.state::<Runtime>();
        runtime.desktop_route()?;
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
    workspace_token: Option<String>,
) -> Result<WorkspaceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(feature = "ci-webview2")]
        if let Some(stand) = app.try_state::<crate::isolated_smoke::Stand>() {
            return stand.connect(&app.state::<Runtime>(), workspace_token.as_deref().unwrap_or(""), &folder);
        }
        let _ = workspace_token;
        app.state::<Runtime>()
            .desktop_route()?
            .connect_with_recovery(std::path::Path::new(&folder), |error| {
                let Some(parent) = app.get_webview_window("main") else { return false };
                let prompt = format!("{error}\n\nВосстановить локальную копию из проверенных данных общей папки «{folder}»? При необходимости будет загружена полная база. Повреждённые файлы сохранятся отдельно. Данные общей папки не изменятся.");
                app.dialog().message(prompt).parent(&parent)
                    .buttons(MessageDialogButtons::OkCancel).blocking_show()
            })
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn shared_workspace_sync(
    app: tauri::AppHandle,
    workspace_token: Option<String>,
) -> Result<WorkspaceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(feature = "ci-webview2")]
        if let Some(stand) = app.try_state::<crate::isolated_smoke::Stand>() {
            return stand.sync(&app.state::<Runtime>(), workspace_token.as_deref().unwrap_or(""));
        }
        let _ = workspace_token;
        app.state::<Runtime>().desktop_route()?.sync()
    })
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn shared_workspace_disconnect(
    app: tauri::AppHandle,
    workspace_token: Option<String>,
) -> Result<WorkspaceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let rt = app.state::<Runtime>();
        #[cfg(feature = "ci-webview2")]
        if let Some(stand) = app.try_state::<crate::isolated_smoke::Stand>() {
            let _guard = stand.session(&rt, workspace_token.as_deref().unwrap_or(""))?;
            rt.disconnect(workspace_token.as_deref())?;
            return stand.status(&rt);
        }
        rt.desktop_route()?.disconnect(workspace_token.as_deref())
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
            .desktop_route()?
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

#[cfg(test)]
#[test]
fn native_desktop_status_refuses_isolated_even_without_activation() {
    use crate::storage::shared_runtime::IsolatedProfile;
    let stand = tempfile::tempdir().unwrap();
    let root = stand.path();
    let ordinary = Runtime::new(root.join("ordinary")).unwrap();
    assert_eq!(desktop_status(&ordinary).unwrap().workspace_token,
        ordinary.status().unwrap().workspace_token);
    let folder = root.join("new");
    let profile = root.join("profile-1");
    std::fs::create_dir(&folder).unwrap();
    std::fs::create_dir(&profile).unwrap();
    let grant = IsolatedProfile {
        folder: folder.clone(),
        database: [1; 16],
        epoch: 1,
        initial: "a".repeat(64),
        profile: 1,
        principal: 1,
        policy_revision: 1,
        writable: true,
    };
    let rt = Runtime::new_isolated(profile, grant, true).unwrap();
    assert!(desktop_status(&rt).is_err());
    assert!(rt.desktop_route().and_then(|r| r.grant(folder.clone())).is_err());
    assert!(rt.connect(&folder).is_err());
    rt.grant(folder.clone()).unwrap();
    assert!(rt.connect(&folder).is_err());
    assert!(desktop_status(&rt).is_err());
    let state = rt.status().unwrap();
    assert_eq!(state.mode, "isolated");
    assert!(!state.available && state.generation.is_none());
}
