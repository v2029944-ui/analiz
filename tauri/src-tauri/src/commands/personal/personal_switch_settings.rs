//! Explicit personal v4/v6 transition at the next application launch.
use crate::storage::{
    shared_runtime::{Access, Runtime},
    AppRestoreLock, PersonalSwitchReview, PersonalSwitchStatus,
};
use std::{
    path::Path,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

#[derive(Default)]
pub(crate) struct PersonalSwitchWindow(Mutex<Option<(String, PersonalSwitchReview)>>);

#[tauri::command]
pub async fn native_personal_switch_settings(
    app: AppHandle,
    window: WebviewWindow,
    workspace_token: String,
    revision: i64,
    action: String,
    archive: Option<String>,
) -> Result<PersonalSwitchStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let lease = app.state::<AppRestoreLock>();
        let runtime = app.state::<Runtime>();
        if runtime.status()?.personal_switch_available != Some(true) {
            return Err("Переключение доступно только для выбранной личной базы.".into());
        }
        let panel = app.state::<PersonalSwitchWindow>();
        let mut owned = panel.0.lock().map_err(|error| error.to_string())?;
        let token = Some(workspace_token.as_str());
        let status = |owned: &Option<(String, PersonalSwitchReview)>| {
            let review = owned.as_ref().filter(|(label, _)| label == window.label()).map(|(_, review)| review);
            runtime.execute(token, Access::PersonalOnly, |store| lease.personal_switch_status(store, revision, review))
        };
        match action.as_str() {
            "status" => (),
            "prepare" | "restore_v6" => {
                let reopen = action == "restore_v6";
                let mut current = status(&owned)?;
                if current.pending_version.is_some() {
                    return Err("Сначала завершите или отмените ожидающую операцию.".into());
                }
                let rollback = match current.schema {
                    4 => false,
                    6 => true,
                    _ => return Err("Эта версия личной базы не поддерживает переключение.".into()),
                };
                let selected = if reopen {
                    if rollback {
                        return Err("Сохранённую личную v6 можно открыть из действующей v4.".into());
                    }
                    let path = archive.as_deref().ok_or("Выберите сохранённую копию личной v6.")?;
                    Some(lease.verify_personal_v6_archive_path(Path::new(path))?)
                } else {
                    if !rollback && archive.is_some() {
                        return Err("Архив v4 можно выбрать только для возврата из v6.".into());
                    }
                    archive.as_deref().map(|path| lease.verify_personal_v4_archive_path(Path::new(path))).transpose()?
                };
                let nanos = SystemTime::now().duration_since(UNIX_EPOCH)
                    .map_err(|error| error.to_string())?.as_nanos();
                let nonce = u64::try_from(nanos).map_err(|error| error.to_string())?;
                let id = format!("p-{nonce:016x}");
                let prepared = runtime.execute(token, Access::PersonalOnly, |store| {
                    lease.personal_switch_status(store, revision, None)?;
                    if rollback { lease.verify_personal_excel_file(store)?; }
                    if reopen {
                        let archive = selected.as_ref().ok_or("Выберите сохранённую копию личной v6.")?;
                        lease.prepare_personal_v6_reopen(store, &id, archive).map(Some)
                    } else {
                        lease.prepare_personal_transition(store, &id, rollback, selected.as_ref())
                    }
                })?;
                let Some(prepared) = prepared else {
                    current.archive_choice_required = Some(true);
                    return Ok(current);
                };
                let prompt = if reopen {
                    let path = archive.as_deref().ok_or("Выберите сохранённую копию личной v6.")?;
                    format!("Копия проверена: {path}\n\nОткрыть сохранённую v6 при следующем запуске? \
                        Текущая v4 будет сохранена отдельно. В рабочей базе будут отчёты A/B, группы и настройки из выбранного архива.")
                } else if let Some(path) = archive.as_deref() {
                    format!("Копия {path} проверена. Вернуться к v4 при следующем запуске? Текущая v6 будет сохранена отдельно.")
                } else if rollback {
                    "Копии проверены. Вернуться к v4 при следующем запуске? Текущая v6 будет сохранена отдельно.".into()
                } else {
                    "Копии проверены. Включить A/B при следующем запуске? Исходная v4 сохранится отдельно. \
                     Папочный автоимпорт будет недоступен, его правила сохранятся. \
                     Чтобы восстановить базу из отдельной резервной копии v4, сначала вернитесь к v4.".into()
                };
                if app.dialog().message(prompt).parent(&window).buttons(MessageDialogButtons::OkCancel).blocking_show() {
                    let result = runtime.execute(token, Access::PersonalOnly, |store| {
                        lease.personal_switch_status(store, revision, None)?;
                        if rollback { lease.verify_personal_excel_file(store)?; }
                        match &selected {
                            Some(archive) => lease.confirm_personal_archive_switch(&prepared, archive),
                            None => lease.confirm_personal_switch(&prepared),
                        }
                    });
                    // A publication error can leave this request pinned.
                    *owned = Some((window.label().to_owned(), prepared));
                    result?;
                }
            }
            "cancel" => {
                let review = owned.as_ref().filter(|(label, _)| label == window.label())
                    .map(|(_, review)| review).ok_or("Нет подтверждённого переключения этого окна.")?;
                runtime.execute(token, Access::PersonalOnly, |store| {
                    lease.personal_switch_status(store, revision, Some(review))?;
                    lease.cancel_owned_personal_switch(review)
                })?;
                *owned = None;
            }
            _ => return Err("Неизвестное действие переключения личной базы.".into()),
        }
        status(&owned)
    }).await.map_err(|error| error.to_string())?
}
