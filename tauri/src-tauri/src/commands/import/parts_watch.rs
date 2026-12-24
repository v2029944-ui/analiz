//! Session-only auto-import for manually reviewed Preview workbooks.
//! Only the native side retains paths, signatures, and import options.
use super::*;
use crate::storage::{open_checked_folder_excel, watch_identity, WatchIdentity, EXCEL_BUSY};
use std::time::Duration;

#[cfg(test)]
#[path = "parts_watch/tests.rs"]
mod tests;
use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard},
};

const STALE: &str = "Файл или база изменились. Повторите проверку.";
const STOPPED: &str = "Автоимпорт остановлен.";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartsWatchRule {
    pub source: String,
    pub folder: String,
    pub name: String,
    pub signature: String,
    pub revision: i64,
    pub source_id: String,
    pub review_token: String,
    pub options: WideOptions,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PartsWatchAction {
    Register { rule: Box<PartsWatchRule> },
    Enable { folder: String },
    Scan,
    Pause,
    Reset,
}

#[derive(Serialize)]
pub struct PartsWatchStatus {
    pub folder: Option<String>,
    pub enabled: bool,
    pub files: Vec<PartsWatchFile>,
    pub imported: usize,
    pub error: Option<String>,
}

#[derive(Serialize)]
pub struct PartsWatchFile {
    pub name: String,
    pub label: String,
    pub state: Option<String>,
    pub reason: Option<String>,
    pub action: Option<String>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Context {
    folder: String,
    name: String,
    native_signature: String,
    revision: i64,
}

#[derive(Deserialize)]
struct Listing {
    folder: Option<String>,
    files: Vec<ListedFile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedFile {
    name: String,
    native_signature: String,
    native_too_large: bool,
}

struct Binding {
    layout: std::collections::BTreeSet<[u8; 32]>,
    identity: Option<WatchIdentity>,
    source: String,
    source_id: String,
    options: PartsWorkbook,
}

type Issue = (&'static str, &'static str);
const REBIND: Issue = (
    "Изменились файл, папка, лист или подразделение",
    "Выключите автоимпорт, проверьте книгу и задайте правило заново.",
);
const CHANGED: Issue = ("Файл, источник или база изменились", "Проверьте файл и источник вручную.");
const UNCERTAIN: Issue = ("Результат записи неизвестен", "Сверьте день, источник и ревизию в базе до включения автоимпорта.");
const BUSY: Issue = ("Файл занят после трёх попыток", "Закройте книгу и проверьте её вручную.");

fn review_issue(review: &PartsImportReview) -> Issue {
    if review.replacement_count > 0 || review.legacy_replacement.is_some() {
        ("Замена сохранённого дня", "Откройте файл и подтвердите замену вручную.")
    } else if review.other_source_count > 0 {
        ("На дату есть другой источник", "Проверьте совместный учёт вручную.")
    } else if review.report_count == 0 {
        ("Нет дневных отчётов", "Проверьте лист и заголовки дат.")
    } else {
        ("Есть замечания к импорту", "Откройте файл для проверки замечаний.")
    }
}

struct Entry {
    binding: Arc<Binding>,
    label: String,
    signature: String,
    state: Option<&'static str>,
    issue: Option<Issue>,
}

#[derive(Default)]
struct Session {
    epoch: u64,
    enabled: bool,
    workspace: String,
    folder: Option<String>,
    files: BTreeMap<String, Entry>,
}

impl Session {
    fn status(&self, imported: usize) -> PartsWatchStatus {
        let files = self
            .files
            .iter()
            .map(|(name, entry)| PartsWatchFile {
                name: name.clone(),
                label: entry.label.clone(),
                state: entry.state.map(str::to_owned),
                reason: entry.issue.map(|(reason, _)| reason.to_owned()),
                action: entry.issue.map(|(_, action)| action.to_owned()),
            })
            .collect();
        PartsWatchStatus {
            folder: self.folder.clone(),
            enabled: self.enabled,
            files,
            imported,
            error: self.files.iter().find(|(_, e)| e.issue == Some(UNCERTAIN))
                .map(|(name, _)| format!("Автоимпорт остановлен. Проверьте результат записи «{name}». {}", UNCERTAIN.1)),
        }
    }

    fn stop(&mut self, reset: bool) {
        let epoch = self.epoch.wrapping_add(1);
        if reset {
            *self = Self::default();
        }
        self.enabled = false;
        self.epoch = epoch;
    }
}

// Serialise disk operations. A pause can still invalidate an outstanding
// preview immediately, and waits for any already started commit to finish.
#[derive(Default)]
pub struct PartsWatcher {
    session: Mutex<Session>,
    queue: Mutex<()>,
}

trait Workbooks {
    fn wait(&self, delay: Duration) {
        std::thread::sleep(delay);
    }
    fn source_matches(&self, binding: &Binding, label: &str) -> bool;
    fn open(&self, context: &Context) -> Result<Option<std::fs::File>, String> {
        self.registration_file(context)
    }
    fn registration_file(&self, context: &Context) -> Result<Option<std::fs::File>, String> {
        let path = Path::new(&context.folder).join(&context.name);
        open_checked_folder_excel(&path, &context.native_signature).map(Some)
    }

    fn listing(&self) -> Result<Listing, String>;
    fn context(&self, source: &str) -> Result<Context, String>;
    fn review(
        &self,
        binding: &Binding,
        expected: Option<(&str, &PartsImportConfirmation)>,
    ) -> Result<PartsImportReview, String>;
}

struct Excel<'a> {
    app: &'a tauri::AppHandle,
    webview: &'a tauri::Webview,
    workspace: &'a str,
    runtime: &'a Runtime,
}

impl Workbooks for Excel<'_> {
    fn source_matches(&self, binding: &Binding, label: &str) -> bool {
        let Ok(status) = self.runtime.status() else {
            return false;
        };
        if status.workspace_token != self.workspace || !status.available || status.pending
            || status.parts_folder_available != Some(true) {
            return false;
        }
        let sources = if status.personal_excel {
            self.runtime.personal_excel_sources(
                &self.app.state::<crate::storage::AppRestoreLock>(), self.workspace)
        } else {
            self.runtime.parts_import_sources(self.workspace)
        };
        sources.is_ok_and(|list| {
            list.iter().any(|s| s.id == binding.source_id && s.name == label)
        })
    }

    fn listing(&self) -> Result<Listing, String> {
        let listing = self.runtime.poll_excel_folder(Some(self.workspace))?;
        serde_json::from_value(listing).map_err(|error| error.to_string())
    }

    fn context(&self, source: &str) -> Result<Context, String> {
        let value = self
            .runtime
            .preview_excel_context(self.workspace, Path::new(source))?
            .ok_or(STALE)?;
        serde_json::from_value(value).map_err(|error| error.to_string())
    }

    fn review(
        &self,
        binding: &Binding,
        expected: Option<(&str, &PartsImportConfirmation)>,
    ) -> Result<PartsImportReview, String> {
        let status = self.runtime.status()?;
        if status.parts_folder_available != Some(true)
            || !status.available
            || status.pending
            || status.workspace_token != self.workspace
        {
            return Err(STALE.into());
        }
        let Binding {
            source,
            options,
            source_id,
            ..
        } = binding;
        if status.personal_excel {
            let input = WorkbookInput {
                workspace: self.workspace,
                source,
                options,
                source_id,
            };
            return personal_excel(
                self.app,
                self.webview.clone(),
                None,
                input,
                PersonalLegacyReplacement::None,
                expected,
            );
        }
        match expected {
            Some((token, confirmation)) => self.runtime.apply_parts_import(
                self.workspace,
                source,
                options,
                source_id,
                token,
                confirmation,
            ),
            None => self
                .runtime
                .preview_parts_import(self.workspace, source, options, source_id),
        }
    }
}

fn eligible(review: &PartsImportReview, source_id: &str) -> bool {
    let quality = &review.quality;
    review.source.id == source_id
        && review.review_token.len() == 128
        && review
            .review_token
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && review.report_count > 0
        && review.changed_count <= review.report_count
        && review.replacement_count == 0
        && review.other_source_count == 0
        && !review.requires_updated_clients
        && review.legacy_replacement.is_none()
        && quality
            == &QualityCounts {
                reports: quality.reports,
                rows: quality.rows,
                controls: quality.controls,
                ..QualityCounts::default()
            }
}

impl PartsWatcher {
    fn session(&self) -> Result<MutexGuard<'_, Session>, String> {
        self.session.lock().map_err(|_| STOPPED.to_owned())
    }

    fn register(
        &self,
        files: &impl Workbooks,
        workspace: &str,
        epoch: u64,
        rule: PartsWatchRule,
    ) -> Result<PartsWatchStatus, String> {
        let PartsWatchRule {
            source,
            folder,
            name,
            signature,
            revision,
            source_id,
            review_token,
            options,
        } = rule;
        if options.kind != "day"
            || options.start.is_some()
            || !options.sequential_periods.is_empty()
            || signature.is_empty()
            || source_id.is_empty()
            || workspace.is_empty()
        {
            return Err(
                "Проверьте дневной файл с датами в заголовках и выберите источник заново.".into(),
            );
        }
        let mut binding = Binding {
            layout: Default::default(),
            identity: None,
            source,
            source_id,
            options: PartsWorkbook::Wide { options },
        };
        let context = files.context(&binding.source)?;
        if context.folder != folder
            || context.name != name
            || context.native_signature != signature
            || context.revision != revision
        {
            return Err(STALE.into());
        }
        // Hold the verified file through the manual review, just as during apply.
        let guard = files.registration_file(&context)?;
        binding.identity = guard.as_ref()
            .map(|file| watch_identity(file, Path::new(&context.folder)))
            .transpose()?;
        // Recreate the manual review. A modified rule must never silently follow
        // a different sheet, source, or revision of the selected file.
        let review = files.review(&binding, None)?;
        if review.source.id != binding.source_id
            || review.revision != revision
            || review.legacy_replacement.is_some()
            || review.review_token != review_token
            || files.context(&binding.source)? != context
        {
            return Err(STALE.into());
        }
        binding.layout = review.watch_layout;
        let mut session = self.session()?;
        if session.enabled
            || epoch != session.epoch
            || session
                .folder
                .as_ref()
                .is_some_and(|existing| existing != &folder || session.workspace != workspace)
        {
            return Err(STALE.into());
        }
        session.folder = Some(folder);
        workspace.clone_into(&mut session.workspace);
        session.files.insert(
            name,
            Entry {
                binding: Arc::new(binding),
                signature,
                label: review.source.name,
                state: None,
                issue: None,
            },
        );
        Ok(session.status(0))
    }

    // The queue owns this scan, but pause/reset can invalidate its epoch while
    // sleeping. Never sleep under the session lock or retry the apply path.
    fn preview(
        &self,
        files: &impl Workbooks,
        epoch: u64,
        binding: &Arc<Binding>,
        label: &str,
        context: &Context,
    ) -> Result<(PartsImportReview, Option<std::fs::File>), Issue> {
        for attempt in 0..=2 {
            if attempt != 0 {
                files.wait(Duration::from_secs(3));
            }
            let active = || self.session().is_ok_and(|s| {
                s.enabled && s.epoch == epoch && s.files.get(&context.name)
                    .is_some_and(|e| Arc::ptr_eq(&e.binding, binding) && e.signature == context.native_signature)
            });
            if !active() || !files.source_matches(binding, label)
                || files.context(&binding.source).as_ref() != Ok(context) || !active() {
                return Err(CHANGED);
            }
            // Keep the checked read handle through apply. Only a sharing/lock
            // violation at open qualifies, never an error from the parser or DB.
            let guard = match files.open(context) {
                Ok(file) => file,
                Err(reason) if reason == EXCEL_BUSY => continue,
                Err(_) => return Err(("Файл недоступен", "Проверьте доступ к книге вручную.")),
            };
            if !active() {
                return Err(CHANGED);
            }
            let identity = guard.as_ref()
                .map(|file| watch_identity(file, Path::new(&context.folder)))
                .transpose()
                .map_err(|_| REBIND)?;
            if binding.identity != identity {
                return Err(REBIND);
            }
            let review = files.review(binding, None).map_err(|_| (
                "Не удалось проверить книгу", "Проверьте формат, лист и даты вручную."
            ))?;
            if review.revision != context.revision || review.source.id != binding.source_id
                || review.source.name != label || files.context(&binding.source).as_ref() != Ok(context) {
                return Err(CHANGED);
            }
            if review.watch_layout != binding.layout {
                return Err(REBIND);
            }
            if !eligible(&review, &binding.source_id) {
                return Err(review_issue(&review));
            }
            return Ok((review, guard));
        }
        Err(BUSY)
    }

    fn scan(
        &self,
        files: &impl Workbooks,
        workspace: &str,
        epoch: u64,
        enable: Option<String>,
    ) -> Result<PartsWatchStatus, String> {
        let folder = {
            let session = self.session()?;
            if session.epoch != epoch
                || session.workspace != workspace
                || session.files.is_empty()
                || (!session.enabled && enable.is_none())
            {
                return Err(STOPPED.into());
            }
            if session.files.values().any(|entry| entry.issue == Some(UNCERTAIN)) {
                return Ok(session.status(0));
            }
            session.folder.clone().ok_or(STALE)?
        };
        let listing = files.listing()?;
        {
            let mut session = self.session()?;
            if session.epoch != epoch {
                return Err(STOPPED.into());
            }
            if listing.folder.as_ref() != Some(&folder)
                || enable.is_some_and(|selected| selected != folder)
            {
                session.stop(true);
                return Err(STALE.into());
            }
            session.enabled = true;
        }

        let mut imported = 0;
        for file in listing.files {
            let (binding, label) = {
                let mut session = self.session()?;
                if epoch != session.epoch {
                    break;
                }
                let Some(entry) = session.files.get_mut(&file.name) else {
                    continue;
                };
                if entry.issue == Some(REBIND) || entry.signature == file.native_signature {
                    continue;
                }
                entry.signature.clone_from(&file.native_signature);
                entry.state = Some("manual");
                entry.issue = Some(CHANGED);
                if file.native_too_large {
                    entry.issue = Some(("Книга больше 100 МиБ", "Уменьшите размер книги."));
                    continue;
                }
                if file.native_signature.is_empty() {
                    continue;
                }
                (Arc::clone(&entry.binding), entry.label.clone())
            };
            let Ok(context) = files.context(&binding.source) else {
                continue;
            };
            if context.folder != folder
                || context.name != file.name
                || context.native_signature != file.native_signature
            {
                continue;
            }
            let (review, _guard) = match self.preview(files, epoch, &binding, &label, &context) {
                Ok(result) => result,
                Err(issue) => {
                    let mut session = self.session()?;
                    if let Some(entry) = session.files.get_mut(&file.name) {
                        entry.issue = Some(issue);
                    }
                    continue;
                }
            };
            if self.session()?.epoch != epoch {
                break;
            }
            let state = if review.changed_count == 0 {
                None
            } else {
                let confirmation = PartsImportConfirmation {
                    replace_part: false,
                    accept_other_source: false,
                    accept_quality: false,
                    accept_updated_clients: false,
                };
                if files
                    .review(&binding, Some((&review.review_token, &confirmation)))
                    .is_err()
                {
                    // This signature is consumed even if the caller lost the receipt.
                    // Never replay an uncertain write.
                    let mut session = self.session()?;
                    if let Some(entry) = session.files.get_mut(&file.name) {
                        entry.issue = Some(UNCERTAIN);
                        session.stop(false);
                    }
                    break;
                }
                imported += 1;
                Some("imported")
            };
            let mut session = self.session()?;
            if let Some(entry) = session
                .files
                .get_mut(&file.name)
                .filter(|entry| Arc::ptr_eq(&entry.binding, &binding))
            {
                entry.state = state;
                entry.issue = None;
            }
        }
        Ok(self.session()?.status(imported))
    }

    fn run(
        &self,
        files: &impl Workbooks,
        workspace: &str,
        epoch: u64,
        action: PartsWatchAction,
    ) -> Result<PartsWatchStatus, String> {
        let _guard = self.queue.lock().map_err(|_| STOPPED.to_owned())?;
        match action {
            PartsWatchAction::Register { rule } => self.register(files, workspace, epoch, *rule),
            PartsWatchAction::Enable { folder } => self.scan(files, workspace, epoch, Some(folder)),
            PartsWatchAction::Scan => self.scan(files, workspace, epoch, None),
            PartsWatchAction::Pause | PartsWatchAction::Reset => {
                Ok(self.session()?.status(0))
            }
        }
    }
}

#[tauri::command]
pub async fn native_parts_watch(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    workspace_token: String,
    action: PartsWatchAction,
) -> Result<PartsWatchStatus, String> {
    let epoch = {
        let watcher = app.state::<PartsWatcher>();
        let mut session = watcher.session()?;
        match action {
            PartsWatchAction::Reset => session.stop(true),
            PartsWatchAction::Pause => session.stop(false),
            _ => {}
        }
        session.epoch
    };
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = app.state::<Runtime>();
        let files = Excel {
            app: &app,
            webview: &webview,
            workspace: &workspace_token,
            runtime: &runtime,
        };
        app.state::<PartsWatcher>()
            .run(&files, &workspace_token, epoch, action)
    })
    .await
    .map_err(|error| error.to_string())?
}
