//! Installed WebView2 fixture adapter. File choices stay inside the confirmed CI profile.
use crate::storage::{
    shared_runtime::{
        Access, LegacyReplacementChoice, PartsImportConfirmation, PartsImportReview, PartsWorkbook,
        PersonalLegacyReplacement, PersonalSourceRenameReceipt, Runtime, WorkbookInput,
    },
    AppRestoreLock, ImportJob, PersonalSwitchReview, PersonalSwitchStatus, Storage,
};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU32, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use tauri::{
    ipc::JavaScriptChannelId, AppHandle, Listener, Manager, State, Webview, WebviewWindow,
};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

const TOKEN: &str = "ANALIZ_SMOKE_PERSONAL_V2";
const PROFILE: &str = "personal-v2";
const MARKER: &str = ".analiz-ci-personal-v2";
const UNAVAILABLE: &str =
    "Диагностика личной v2 недоступна вне подтверждённого временного профиля Windows CI.";

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Operation {
    ReviewActivation,
    ReviewRollback,
    Confirm,
    Cancel,
}

#[derive(Default)]
struct LegacySwitch {
    review: Option<(PersonalSwitchReview, bool)>,
    confirmed: Option<PersonalSwitchReview>,
}

pub(crate) struct Profile {
    root: PathBuf,
    runner_temp: PathBuf,
    token: String,
    sequence: AtomicU32,
    legacy_switch: Mutex<LegacySwitch>,
    settings_pending: Mutex<Option<PersonalSwitchReview>>,
}

fn local_metadata(path: &Path) -> Result<fs::Metadata, String> {
    let metadata = fs::symlink_metadata(path).map_err(|_| UNAVAILABLE.to_string())?;
    if metadata.file_type().is_symlink() {
        return Err(UNAVAILABLE.into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(UNAVAILABLE.into());
        }
    }
    Ok(metadata)
}

#[cfg(windows)]
fn single_link(path: &Path) -> Result<(), String> {
    use std::os::windows::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .access_mode(0)
        .open(path)
        .map_err(|_| UNAVAILABLE.to_string())?;
    if !crate::storage::has_single_local_link(&file).map_err(|_| UNAVAILABLE.to_string())? {
        return Err(UNAVAILABLE.into());
    }
    Ok(())
}

impl Profile {
    fn verify(&self) -> Result<(), String> {
        let root = fs::canonicalize(&self.root).map_err(|_| UNAVAILABLE.to_string())?;
        let relative = root
            .strip_prefix(&self.runner_temp)
            .map_err(|_| UNAVAILABLE.to_string())?;
        let components = relative.iter().collect::<Vec<_>>();
        if components.len() != 2
            || components[1] != PROFILE
            || !components[0]
                .to_str()
                .is_some_and(|name| name.starts_with("analiz-webview2-"))
            || root != self.root
            || !local_metadata(&root)?.is_dir()
            || !local_metadata(root.parent().ok_or(UNAVAILABLE)?)?.is_dir()
        {
            return Err(UNAVAILABLE.into());
        }
        let marker = root.join(MARKER);
        let metadata = local_metadata(&marker)?;
        if !metadata.is_file()
            || metadata.len() != 64
            || fs::read_to_string(&marker).map_err(|_| UNAVAILABLE.to_string())? != self.token
        {
            return Err(UNAVAILABLE.into());
        }
        for entry in fs::read_dir(&root).map_err(|_| UNAVAILABLE.to_string())? {
            let entry = entry.map_err(|_| UNAVAILABLE.to_string())?;
            let name = entry.file_name();
            if name.to_str().is_some_and(|name| {
                name.contains(".sqlite3")
                    || matches!(
                        name,
                        MARKER | ".analiz-app-running.lock" | ".analiz-restore-pending.json"
                    )
            }) {
                if !local_metadata(&entry.path())?.is_file() {
                    return Err(UNAVAILABLE.into());
                }
                #[cfg(windows)]
                single_link(&entry.path())?;
            }
        }
        Ok(())
    }

    fn require_store(&self, store: &Storage) -> Result<(), String> {
        self.require_root(store.root())
    }

    fn require_root(&self, root: &Path) -> Result<(), String> {
        if fs::canonicalize(root).map_err(|_| UNAVAILABLE.to_string())? != self.root {
            return Err(UNAVAILABLE.into());
        }
        Ok(())
    }

    fn chosen_archive_name<'a>(&self, path: &'a str) -> Result<&'a str, String> {
        let path = Path::new(path);
        let denied = "Выберите сохранённую копию v4 в папке этого диагностического профиля.";
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(denied)?;
        let expected = self.root.join(name);
        let exact = path.as_os_str() == expected.as_os_str();
        #[cfg(windows)]
        let exact = exact
            || expected
                .to_str()
                .and_then(|value| value.strip_prefix(r"\\?\"))
                .is_some_and(|value| path.as_os_str() == std::ffi::OsStr::new(value));
        if !exact || !local_metadata(&expected)?.is_file() {
            return Err(denied.into());
        }
        #[cfg(windows)]
        single_link(&expected)?;
        Ok(name)
    }

    fn workbook(&self, file: &str) -> Result<PathBuf, String> {
        if file.len() > 100
            || !file.ends_with(".xlsx")
            || !file
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        {
            return Err(UNAVAILABLE.into());
        }
        let path = self.root.join(file);
        if !local_metadata(&path)?.is_file()
            || fs::canonicalize(&path)
                .map_err(|_| UNAVAILABLE.to_string())?
                .parent()
                != Some(self.root.as_path())
        {
            return Err(UNAVAILABLE.into());
        }
        #[cfg(windows)]
        single_link(&path)?;
        Ok(path)
    }
}

// Run before opening SQLite or applying any pending switch. A bad opt-in
// must not fall through to a normal or another diagnostic profile.
pub(crate) fn confirmed_profile(root: Option<&Path>) -> Result<Option<Profile>, String> {
    let Some(token) = std::env::var_os(TOKEN) else {
        return Ok(None);
    };
    if !cfg!(windows)
        || std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || std::env::var("RUNNER_OS").as_deref() != Ok("Windows")
    {
        return Err(UNAVAILABLE.into());
    }
    let token = token.into_string().map_err(|_| UNAVAILABLE.to_string())?;
    if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(UNAVAILABLE.into());
    }
    let runner_temp = std::env::var_os("RUNNER_TEMP")
        .map(PathBuf::from)
        .ok_or(UNAVAILABLE)?;
    let provided = root.ok_or(UNAVAILABLE)?;
    if !local_metadata(provided)?.is_dir()
        || !local_metadata(provided.parent().ok_or(UNAVAILABLE)?)?.is_dir()
    {
        return Err(UNAVAILABLE.into());
    }
    let profile = Profile {
        root: fs::canonicalize(provided).map_err(|_| UNAVAILABLE.to_string())?,
        runner_temp: fs::canonicalize(runner_temp).map_err(|_| UNAVAILABLE.to_string())?,
        token,
        sequence: AtomicU32::new(0),
        legacy_switch: Mutex::new(LegacySwitch::default()),
        settings_pending: Mutex::new(None),
    };
    crate::storage::check_local_cache(&profile.root).map_err(|_| UNAVAILABLE.to_string())?;
    profile.verify()?;
    Ok(Some(profile))
}

#[path = "personal_updater_http.rs"]
mod personal_updater_http;

pub(crate) fn download_personal_update_fixture<R: tauri::Runtime>(
    app: &AppHandle<R>,
    update: &tauri_plugin_updater::Update,
    timeout: Option<u64>,
) -> Result<Vec<u8>, String> {
    app.try_state::<Profile>().ok_or(UNAVAILABLE)?.verify()?;
    let url = &update.download_url;
    let port = url
        .port()
        .filter(|port| *port != 0)
        .ok_or("Нет порта диагностического updater.")?;
    if url.as_str() != format!("http://127.0.0.1:{port}/f32-updater-fixture") {
        return Err("Диагностический updater принимает только URL тестового localhost.".into());
    }
    let timeout = std::time::Duration::from_millis(timeout.unwrap_or(5_000).clamp(1, 90_000));
    let bytes = personal_updater_http::download(port, timeout)?;
    update.verify(&bytes).map_err(|error| error.to_string())?;
    Ok(bytes)
}

// Public test vector from tauri-plugin-updater 2.14.1 (offline_tests).
// It signs the four inert bytes b"test" for version 2.0.0.
const UPDATER_PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEE0OUVGNDc0NkZBNkU2RDcKUldUWDVxWnZkUFNlcERHV2cyYno4bjZBclFuQk13Z1FLMWdlVm9zb3JjYkx6Y3VuRCtLSitjWWU=";
const UPDATER_SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUWDVxWnZkUFNlcFBGMnpzanZQL0wvVFF0QkxSbldSdmFxKzRvbUsxVUV1Z3RRcC9VU3JHaUkxdjc2MnNEeTNpZDNhb3I3YlJDOUVUeWVvdDZsTUhIcldvWjVoalVNMVFjPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzkxNjQ5MDUxCWZpbGU6cGF5bG9hZAl2ZXJzaW9uOjIuMC4wCkREcTJDTE9FbDVjUW1DMmVKUkhsblpQVlZpT1pzdTFDanBQS1FvZWk0QS9YQmZrRHFHTzBCK1FNcmNySGdFUTVxVjNtbmU3NXRkRldoSnBxVVhoOUFBPT0=";
pub(crate) const UPDATER_TEST_TARGET: &str = "analiz-ci-personal-updater-probe";

#[tauri::command]
pub(crate) fn smoke_personal_update_resource(
    webview: Webview,
    port: u16,
) -> Result<tauri::ResourceId, String> {
    use tauri_plugin_updater::UpdaterExt;

    let profile = webview.try_state::<Profile>().ok_or(UNAVAILABLE)?;
    profile.verify()?;
    if port == 0 {
        return Err("Не указан временный порт диагностического updater.".into());
    }
    let manifest = serde_json::json!({
        "version": "2.0.0",
        "url": format!("http://127.0.0.1:{port}/f32-updater-fixture"),
        "signature": UPDATER_SIGNATURE,
    });
    let update = webview
        .updater_builder()
        .target(UPDATER_TEST_TARGET)
        .pubkey(UPDATER_PUBLIC_KEY)
        .no_proxy()
        .build()
        .map_err(|error| error.to_string())?
        .restore_update(manifest)
        .map_err(|error| error.to_string())?
        .ok_or("Диагностическая версия должна быть новее версии приложения.")?;
    update.verify(b"test").map_err(|error| error.to_string())?;
    Ok(webview.resources_table().add(update))
}

/// Exercise the final guarded handoff with a sentinel instead of an OS installer.
pub(crate) fn smoke_personal_update_install<R: tauri::Runtime>(
    app: &AppHandle<R>,
    update: &tauri_plugin_updater::Update,
    bytes: &[u8],
) -> Result<(), String> {
    app.try_state::<Profile>().ok_or(UNAVAILABLE)?.verify()?;
    if update.version != "2.0.0" || update.signature != UPDATER_SIGNATURE || bytes != b"test" {
        return Err("Неожиданный пакет диагностического updater.".into());
    }
    update.verify(bytes).map_err(|error| error.to_string())?;
    Err("Диагностический имитатор установщика вызван.".into())
}

#[tauri::command]
pub(crate) async fn smoke_personal_v2(
    app: AppHandle,
    window: WebviewWindow,
    workspace_token: String,
    operation: Operation,
) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let profile = app.try_state::<Profile>().ok_or(UNAVAILABLE)?;
        profile.verify()?;
        let lease = app.state::<AppRestoreLock>();
        let runtime = app.state::<Runtime>();
        let mut legacy = profile.legacy_switch.lock().map_err(|error| error.to_string())?;
        let token = Some(workspace_token.as_str());
        match operation {
            Operation::ReviewActivation | Operation::ReviewRollback => {
                let rollback = matches!(operation, Operation::ReviewRollback);
                let nonce = profile.sequence.fetch_add(1, Ordering::Relaxed);
                let confirmation = if rollback { format!("diag-r-{nonce}") } else { format!("diag-a-{nonce}") };
                let prepared = runtime.execute(token, Access::PersonalOnly, |store| {
                    profile.require_store(store)?;
                    lease.review_smoke_personal_switch(store, &confirmation, rollback)
                })?;
                legacy.review = Some((prepared, rollback));
                Ok(true)
            }
            Operation::Confirm => {
                runtime.execute(token, Access::PersonalOnly, |store| profile.require_store(store))?;
                let (prepared, rollback) = legacy.review.take()
                    .ok_or("Сначала проверьте исходную и целевую копии.")?;
                let prompt = if rollback { "Подтвердить диагностический возврат личной базы к v4?" }
                    else { "Подтвердить диагностический переход личной базы на v6? Автоимпорт из папки Excel будет недоступен. Сохранённые правила и данные останутся." };
                let accepted = app.dialog().message(prompt).parent(&window)
                    .buttons(MessageDialogButtons::OkCancel).blocking_show();
                if !accepted {
                    return Ok(false);
                }
                profile.verify()?;
                let result = runtime.execute(token, Access::PersonalOnly, |store| {
                    profile.require_store(store)?;
                    lease.confirm_personal_switch(&prepared)
                });
                // A failed marker publication may still have reserved this exact request.
                legacy.confirmed = Some(prepared);
                result?;
                Ok(true)
            }
            Operation::Cancel => {
                let cancelled = runtime.execute(token, Access::PersonalOnly, |store| {
                    profile.require_store(store)?;
                    let confirmed = legacy.confirmed.as_ref().ok_or("Нет подтверждённого переключения этого окна.")?;
                    lease.cancel_owned_personal_switch(confirmed)
                })?;
                legacy.confirmed = None;
                legacy.review = None;
                Ok(cancelled)
            }
        }
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn smoke_personal_switch_settings(
    app: AppHandle,
    window: WebviewWindow,
    workspace_token: String,
    revision: i64,
    action: String,
    archive: Option<String>,
) -> Result<PersonalSwitchStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let profile = app.try_state::<Profile>().ok_or(UNAVAILABLE)?;
        let lease = app.state::<AppRestoreLock>();
        let runtime = app.state::<Runtime>();
        let mut owned = profile.settings_pending.lock().map_err(|error| error.to_string())?;
        let token = Some(workspace_token.as_str());
        let status = |store: &Storage, review: Option<&PersonalSwitchReview>| {
            profile.verify()?;
            profile.require_store(store)?;
            lease.personal_switch_status(store, revision, review)
        };
        match action.as_str() {
            "status" => (),
            "prepare" => {
                let (prepared, mut current, rollback, selected) = runtime.execute(token, Access::PersonalOnly, |store| {
                    let current = status(store, owned.as_ref())?;
                    if current.pending_version.is_some() {
                        return Err("Сначала завершите или отмените ожидающую операцию.".into());
                    }
                    let rollback = match current.schema {
                        4 => false,
                        6 => true,
                        _ => return Err("Эта версия личной базы не поддерживает диагностическое переключение.".into()),
                    };
                    let nonce = profile.sequence.fetch_add(1, Ordering::Relaxed);
                    let id = if rollback { format!("diag-r-{nonce}") } else { format!("diag-a-{nonce}") };
                    let selected = archive.as_deref().map(|path|
                        lease.verify_personal_v4_archive(profile.chosen_archive_name(path)?)
                    ).transpose()?;
                    let prepared = lease.prepare_personal_transition(store, &id, rollback, selected.as_ref())?;
                    Ok((prepared, current, rollback, selected))
                })?;
                let Some(prepared) = prepared else {
                    current.archive_choice_required = Some(true);
                    return Ok(current);
                };
                let prompt = if let Some(path) = archive.as_deref() {
                    format!("Копия {} проверена. Вернуть личную базу к v4 при следующем запуске? Текущая v6 будет сохранена отдельно.",
                        profile.chosen_archive_name(path)?)
                } else if rollback {
                    "Копии проверены. Вернуть личную базу к v4 при следующем запуске? Текущая v6 будет сохранена отдельно.".into()
                } else {
                    "Копии проверены. Перейти на личную v6 при следующем запуске? Исходная v4 будет сохранена отдельно. Автоимпорт из папки Excel будет недоступен. Сохранённые правила и данные останутся.".into()
                };
                if app.dialog().message(prompt).parent(&window)
                    .buttons(MessageDialogButtons::OkCancel).blocking_show()
                {
                    let result = runtime.execute(token, Access::PersonalOnly, |store| {
                        status(store, None)?;
                        if let Some(selected) = &selected {
                            profile.chosen_archive_name(archive.as_deref().ok_or(UNAVAILABLE)?)?;
                            lease.confirm_personal_archive_switch(&prepared, selected)
                        } else {
                            lease.confirm_personal_switch(&prepared)
                        }
                    });
                    // If publishing the marker had an uncertain result, status
                    // verifies both the stored request and the live reservation.
                    *owned = Some(prepared);
                    result?;
                }
            }
            "cancel" => {
                let review = owned.as_ref().ok_or("Нет подтверждённого переключения этого окна.")?;
                runtime.execute(token, Access::PersonalOnly, |store| {
                    status(store, Some(review))?;
                    lease.cancel_owned_personal_switch(review)
                })?;
                *owned = None;
            }
            _ => return Err("Неизвестное действие переключения личной базы.".into()),
        }
        runtime.execute(token, Access::PersonalOnly, |store| status(store, owned.as_ref()))
    }).await.map_err(|error| error.to_string())?
}

pub(crate) fn excel_profile(app: &AppHandle) -> Result<Option<State<'_, Profile>>, String> {
    let Some(profile) = app.try_state::<Profile>() else {
        return Ok(None);
    };
    if app.state::<Runtime>().status()?.diagnostic_personal_excel != Some(true) {
        return Ok(None);
    }
    profile.verify()?;
    Ok(Some(profile))
}

#[tauri::command]
pub async fn smoke_personal_rename_source(
    app: AppHandle,
    workspace_token: String,
    revision: i64,
    source_id: String,
    name: String,
) -> Result<PersonalSourceRenameReceipt, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let profile = excel_profile(&app)?.ok_or(UNAVAILABLE)?;
        app.state::<Runtime>().rename_personal_parts_source(
            &app.state::<AppRestoreLock>(),
            &workspace_token,
            revision,
            &source_id,
            &name,
            |store| {
                profile.verify()?;
                profile.require_store(store)
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

impl Profile {
    pub(crate) fn edit_settings(
        &self,
        app: &AppHandle,
        workspace: Option<&str>,
        revision: i64,
        edit: crate::storage::shared_runtime::ReportIndependentEdit,
    ) -> Result<crate::storage::ManagementReceipt, String> {
        app.state::<Runtime>().edit_personal_ab_settings(
            &app.state::<AppRestoreLock>(),
            workspace.ok_or("Выбранная база изменилась. Обновите данные и повторите действие.")?,
            revision,
            edit,
            |store| {
                self.verify()?;
                self.require_store(store)
            },
        )
    }

    pub(crate) fn checked_period_workbook(
        &self,
        store: &Storage,
        source: &str,
    ) -> Result<PathBuf, String> {
        self.verify()?;
        self.require_store(store)?;
        self.checked_workbook_path(source)
    }

    fn checked_workbook_path(&self, source: &str) -> Result<PathBuf, String> {
        let supplied = Path::new(source);
        let file = supplied
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(UNAVAILABLE)?;
        let workbook = self.workbook(file)?;
        if !supplied.is_absolute()
            || fs::canonicalize(supplied).map_err(|_| UNAVAILABLE.to_string())? != workbook
        {
            return Err(UNAVAILABLE.into());
        }
        Ok(workbook)
    }

    pub(crate) fn import_excel(
        &self,
        app: &AppHandle,
        webview: Webview,
        control: Option<JavaScriptChannelId>,
        input: WorkbookInput<'_>,
        replacement: PersonalLegacyReplacement<'_>,
        confirmed: Option<(&str, &PartsImportConfirmation)>,
    ) -> Result<PartsImportReview, String> {
        let source = input.source;
        let workbook = self.checked_workbook_path(source)?;
        let job = Arc::new(ImportJob::new());
        let run = || {
            self.run_excel(
                app,
                WorkbookInput {
                    source: workbook.to_str().ok_or(UNAVAILABLE)?,
                    ..input
                },
                replacement,
                confirmed,
                &job,
            )
        };
        let Some(control) = control else {
            return run();
        };
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let event = format!(
            "personal-excel-cancel-{}",
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let cancel = job.clone();
        let listener = webview.listen(event.clone(), move |_| {
            cancel.cancel();
        });
        let result = control
            .channel_on::<_, String>(webview.clone())
            .send(event)
            .map_err(|e| e.to_string())
            .and_then(|()| run());
        webview.unlisten(listener);
        result
    }

    fn run_excel(
        &self,
        app: &AppHandle,
        input: WorkbookInput<'_>,
        replacement: PersonalLegacyReplacement<'_>,
        confirmed: Option<(&str, &PartsImportConfirmation)>,
        job: &ImportJob,
    ) -> Result<PartsImportReview, String> {
        let source = input.source;
        let workbook = Path::new(source);
        let file = workbook
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(UNAVAILABLE)?;
        app.state::<Runtime>().review_personal_excel(
            &app.state::<AppRestoreLock>(),
            input,
            replacement,
            confirmed,
            job,
            |root| {
                self.verify()?;
                self.require_root(root)?;
                self.workbook(file)?;
                if let PersonalLegacyReplacement::Apply(LegacyReplacementChoice::WithBackup {
                    destination,
                }) = replacement
                {
                    let parent = Path::new(destination).parent().ok_or(UNAVAILABLE)?;
                    if !local_metadata(parent)?.is_dir()
                        || fs::canonicalize(parent)
                            .map_err(|_| UNAVAILABLE.to_string())?
                            .as_path()
                            != self.root.parent().ok_or(UNAVAILABLE)?
                    {
                        return Err(UNAVAILABLE.into());
                    }
                }
                Ok(())
            },
        )
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExcelReviewRequest {
    file: String,
    options: PartsWorkbook,
    source_id: String,
    confirmed: Option<ExcelConfirmation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExcelConfirmation {
    review_token: String,
    acknowledgments: PartsImportConfirmation,
}

#[tauri::command]
pub(crate) async fn smoke_personal_excel(
    app: AppHandle,
    window: WebviewWindow,
    workspace_token: String,
    request: ExcelReviewRequest,
) -> Result<Option<PartsImportReview>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let profile = app.try_state::<Profile>().ok_or(UNAVAILABLE)?;
        profile.verify()?;
        let workbook = profile.workbook(&request.file)?;
        let runtime = app.state::<Runtime>();
        if request.confirmed.is_some() {
            runtime.execute(Some(&workspace_token), Access::PersonalOnly, |store| {
                profile.require_store(store)
            })?;
            if !app
                .dialog()
                .message("Применить проверенный Excel в диагностической личной v6?")
                .parent(&window)
                .buttons(MessageDialogButtons::OkCancel)
                .blocking_show()
            {
                return Ok(None);
            }
        }
        let confirmed = request
            .confirmed
            .as_ref()
            .map(|accepted| (accepted.review_token.as_str(), &accepted.acknowledgments));
        profile
            .run_excel(
                &app,
                WorkbookInput {
                    workspace: &workspace_token,
                    source: workbook.to_str().ok_or(UNAVAILABLE)?,
                    options: &request.options,
                    source_id: &request.source_id,
                },
                PersonalLegacyReplacement::None,
                confirmed,
                &ImportJob::new(),
            )
            .map(Some)
    })
    .await
    .map_err(|error| error.to_string())?
}
