//! Session-only auto-import for manually reviewed Preview workbooks.
//! Only the native side retains paths, signatures, and import options.
use super::*;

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
    source: String,
    source_id: String,
    options: PartsWorkbook,
}

struct Entry {
    binding: Arc<Binding>,
    label: String,
    signature: String,
    state: Option<&'static str>,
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
    fn status(&self, imported: usize, error: Option<String>) -> PartsWatchStatus {
        let files = self
            .files
            .iter()
            .map(|(name, entry)| PartsWatchFile {
                name: name.clone(),
                label: entry.label.clone(),
                state: entry.state.map(str::to_owned),
            })
            .collect();
        PartsWatchStatus {
            folder: self.folder.clone(),
            enabled: self.enabled,
            files,
            imported,
            error,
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
        let binding = Binding {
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
            },
        );
        Ok(session.status(0, None))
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
        let mut error = None;
        for file in listing.files {
            let binding = {
                let mut session = self.session()?;
                if epoch != session.epoch {
                    break;
                }
                let Some(entry) = session.files.get_mut(&file.name) else {
                    continue;
                };
                if entry.signature == file.native_signature {
                    continue;
                }
                entry.signature.clone_from(&file.native_signature);
                entry.state = Some("manual");
                if file.native_too_large || file.native_signature.is_empty() {
                    continue;
                }
                Arc::clone(&entry.binding)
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
            let Ok(review) = files.review(&binding, None) else {
                continue;
            };
            if !eligible(&review, &binding.source_id)
                || review.revision != context.revision
                || files.context(&binding.source).as_ref() != Ok(&context)
            {
                continue;
            }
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
                };
                if let Err(reason) =
                    files.review(&binding, Some((&review.review_token, &confirmation)))
                {
                    // This signature is consumed even if the caller lost the receipt.
                    // Never replay an uncertain write.
                    let mut session = self.session()?;
                    if session.epoch == epoch {
                        session.stop(false);
                    }
                    error = Some(format!("Автоимпорт остановлен. Проверьте результат записи «{}» перед повтором. {reason}", file.name));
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
            }
        }
        Ok(self.session()?.status(imported, error))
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
                Ok(self.session()?.status(0, None))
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
