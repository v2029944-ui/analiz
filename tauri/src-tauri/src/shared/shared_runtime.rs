//! One checked-out data workspace per desktop process. Network files are transport only.
use super::check_local_cache;
use super::shared_folder::v2::{live, ChangeReview};
pub use super::management::ReportIndependentEdit;
use super::report_parts;
pub use super::report_parts::{DayPart, PartChange, PartRow};
use super::shared_folder::{
    self,
    shared_return::{self, SharedReturnReceipt, SharedReturnReview},
    Checkout, Publication, ReplacementBackup,
};
use super::{
    err, AnalysisReadControl, AnalysisReadError, Config, GroupTreeEdit, ManagementJob,
    ManagementReceipt, MetricImport, MetricReceipt, MetricReview, Storage, TransferDirection,
    TransferPeriod, TransferPreview, TransferReceipt, TransferSelection, UnifiedCatalogReceipt,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, RwLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[path = "shared_parts_import.rs"]
mod parts_import;
#[path = "workspace_edits.rs"]
mod workspace_edits;
pub use super::part_sources::{PartsSource, PersonalSourceRenameReceipt};
pub use parts_import::{
    LegacyReplacementChoice, LegacyReplacementReview, PartsDayReview, PartsImportConfirmation,
    PartsImportReview, PartsWorkbook,
};
pub use parts_import::{PersonalLegacyReplacement, WorkbookInput};

const PENDING_DIRECTORY: &str = "pending";
const ADMISSION_DIRECTORY: &str = "pending-admission";
const PARTS_ONLY: &str =
    "Анализ работ 2.0 открывает только базы A/B. Для базы прежнего формата используйте версию 1.x.";
const PENDING_STATUS: &str = "Есть неподтверждённая публикация общей базы. Нажмите «Повторить».";
const READ_CHECK_INTERVAL: Duration = Duration::from_secs(2);
const PARTS_RETENTION: &str =
    "Для F-32 очистка приостановлена. Маркер, снимок активации и цепочка поколений сохраняются.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    /// Read-only queries against the same checked-out generation.
    CachedRead,
    /// Preparation of derived indexes in the local working copy.
    CachedIndex,
    Write,
    ManualPeriodWrite,
    Local,
    PersonalOnly,
}
#[derive(Clone, Debug, Serialize)]
pub struct WorkspaceStatus {
    pub personal_database_path: String,
    pub mode: String,
    pub folder: Option<String>,
    pub generation: Option<u64>,
    pub available: bool,
    pub error: Option<String>,
    pub pending: bool,
    pub report_parts: bool,
    pub auto_import_blocked: bool,
    /// A rejected label will not change by re-running the same cutover every five seconds.
    pub manual_retry_only: bool,
    /// Source filters require a verified shared checkout or a validated personal v6.
    /// In either legacy mode, keep using the existing daily reads.
    pub daily_source_filters: bool,
    pub personal_excel: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts_restore_available: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts_folder_available: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic_personal_excel: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic_personal_switch: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub personal_switch_available: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_parts_activation_smoke: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_parts_activation_available: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_parts_return_available: Option<bool>,
    pub workspace_token: String,
    pub retention_enabled: bool,
    pub retention_limit: Option<usize>,
    pub retention_warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub startup: Option<SharedStartupTimings>,
}
#[derive(Clone, Debug, Serialize)]
pub struct SharedStartupTimings {
    /// Two explicit trust checks around checkout activation.
    pub verification_ms: f64,
    /// Opening a verified cache or downloading, verifying and opening a snapshot.
    pub checkout_ms: f64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceResetPreview {
    pub folder: String,
    pub confirmed_generation: u64,
    pub found_generation: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartsActivationPreview {
    pub folder: String,
    pub generation: u64,
    pub revision: i64,
    pub digest: String,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartsActivationReceipt {
    pub status: WorkspaceStatus,
    pub backup_path: String,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    folder: Option<PathBuf>,
    config: Option<Config>,
    #[serde(default)]
    highest_generation: u64,
    #[serde(default)]
    highest_digest: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    parts_checkout: bool,
}
impl Selection {
    fn incremental(&self) -> bool {
        self.highest_digest.as_deref().is_some_and(|s| s.starts_with("p9:"))
    }
}

// Only the native picker can issue a one-use grant for an empty, previously
// bound folder. A background sync, a path from JS or a fresh-create grant
// must never authorize replacing that folder's local checkout.
#[derive(Clone, PartialEq, Eq)]
enum FolderGrant {
    Open,
    Create,
    Recreate { token: String, generation: u64, digest: String },
}

struct Pending {
    candidate: Option<Checkout>,
    publication: Option<Publication>,
    reserve: Option<PendingReserve>,
}
enum PartsWrite {
    Deny,
    Allowed,
    RenameOrganizations,
    Reviewed(Option<u64>),
}
enum PendingReserve {
    Activation { path: PathBuf, verification: String },
    Reset { path: PathBuf, verification: String },
    Replacement(shared_folder::ReplacementBackup),
}
struct State {
    isolated: Option<Mutex<Mount>>,
    personal: Storage,
    personal_excel: bool,
    parts_only: bool,
    #[cfg(feature = "ci-webview2")]
    diagnostic_personal_excel: bool,
    #[cfg(feature = "ci-webview2")]
    shared_parts_activation_smoke: bool,
    selection: Selection,
    checkout: Option<Checkout>,
    pending: Option<Pending>,
    available: bool,
    error: Option<String>,
    retention_warning: Option<String>,
    token: String,
    grants: Vec<(PathBuf, FolderGrant)>,
    last_read_check: Option<Instant>,
    startup: Option<SharedStartupTimings>,
}
pub struct Runtime {
    incremental: bool,
    root: PathBuf,
    // A/B folder choices belong to this client and workspace only. Never
    // write a client's paths or rules into a verified or published database.
    preview_folder: Mutex<Option<(String, String)>>,
    manual_receipt: Mutex<Option<parts_import::ManualReceipt>>,
    manual_book: Mutex<Option<parts_import::ManualBook>>,
    sessions: Mutex<super::FolderImportCancellation>,
    state: RwLock<State>,
}
// Database actions run while a workspace generation is pinned. Re-entering
// execute from an action can deadlock even on a second read if a writer waits.
thread_local! {
    static WORKSPACE_ACTIONS: std::cell::RefCell<Vec<*const RwLock<State>>> = std::cell::RefCell::default();
}

struct WorkspaceAction;

impl WorkspaceAction {
    fn enter(state: &RwLock<State>) -> Result<Self, String> {
        WORKSPACE_ACTIONS.with(|actions| {
            let mut active = actions.borrow_mut();
            let current = std::ptr::from_ref(state);
            if active.contains(&current) {
                return Err("Вложенный вызов рабочей базы недопустим.".into());
            }
            active.push(current);
            Ok(Self)
        })
    }
}

impl Drop for WorkspaceAction {
    fn drop(&mut self) {
        WORKSPACE_ACTIONS.with(|actions| actions.borrow_mut().pop());
    }
}

fn token() -> String {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let entropy = format!(
        "{}:{:?}:{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH),
        SERIAL.fetch_add(1, Ordering::SeqCst)
    );
    format!("{:x}", Sha256::digest(entropy.as_bytes()))
}
pub struct ReviewedWorkspace<'a> {
    pub workspace: Option<&'a str>,
    pub revision: i64,
    pub generation: Option<u64>,
}

impl Runtime {
    pub fn new(root: PathBuf) -> Result<Self, String> {
        Self::with_cache(root.clone(), root.join("private-workspace"))
    }
    pub fn with_cache(personal_root: PathBuf, root: PathBuf) -> Result<Self, String> {
        Self::with_profile(personal_root, root, None, false, &|_| {})
    }
    pub fn with_parts_only(
        personal_root: PathBuf,
        root: PathBuf,
        lease: &super::AppRestoreLock,
    ) -> Result<Self, String> {
        Self::with_profile(personal_root, root, Some(lease), false, &|_| {})
    }
    pub fn with_incremental(
        personal_root: PathBuf,
        root: PathBuf,
        lease: &super::AppRestoreLock,
    ) -> Result<Self, String> {
        Self::with_startup_progress(personal_root, root, lease, &|_| {})
    }
    pub fn with_startup_progress(
        personal_root: PathBuf,
        root: PathBuf,
        lease: &super::AppRestoreLock,
        progress: &dyn Fn(super::StartupPhase),
    ) -> Result<Self, String> {
        Self::with_profile(personal_root, root, Some(lease), true, progress)
    }
    fn with_profile(
        personal_root: PathBuf,
        root: PathBuf,
        parts_lease: Option<&super::AppRestoreLock>,
        incremental: bool,
        progress: &dyn Fn(super::StartupPhase),
    ) -> Result<Self, String> {
        fs::create_dir_all(&root).map_err(err)?;
        // Keep the trusted root in the same form returned by Windows file
        // handles. Do not resolve the admission directory at the point of use.
        #[cfg(windows)]
        let root = fs::canonicalize(root).map_err(err)?;
        check_local_cache(&root)?;
        fs::create_dir_all(root.join("shared-cache")).map_err(err)?;
        let personal = Storage::new_personal(personal_root)?;
        let parts_only = parts_lease.is_some();
        if let Some(lease) = parts_lease {
            if !personal.personal_parts_read_only {
                return Err(PARTS_ONLY.into());
            }
            lease.bind_personal_excel(&personal)?;
        }
        let (selection, selection_error) = match fs::read(root.join("shared-workspace.json")) {
            Ok(bytes) => match serde_json::from_slice::<Selection>(&bytes) {
                Ok(saved) if parts_only && saved.folder.is_some() && !saved.parts_checkout =>
                    (Selection::default(), Some(format!("{PARTS_ONLY} Открыта личная база."))),
                Ok(selection) => (selection, None),
                Err(_) => (Selection::default(), Some(
                    "Настройки подключения к общей базе повреждены. Открыта личная база. Настройки и ожидающие публикации общей базы сохранены.".into(),
                )),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Selection::default(), None),
            Err(e) => (Selection::default(), Some(format!(
                "Не удалось прочитать настройки подключения к общей базе: {e}. Открыта личная база. Настройки и ожидающие публикации общей базы сохранены."
            ))),
        };
        let sessions = Mutex::new(personal.folder_import_cancellation());
        let runtime = Self {
            incremental,
            root,
            preview_folder: Mutex::new(None),
            manual_receipt: Mutex::new(None),
            manual_book: Mutex::new(None),
            sessions,
            state: RwLock::new(State {
                isolated: None,
                personal,
                personal_excel: parts_only,
                parts_only,
                #[cfg(feature = "ci-webview2")]
                diagnostic_personal_excel: false,
                #[cfg(feature = "ci-webview2")]
                shared_parts_activation_smoke: false,
                selection,
                checkout: None,
                pending: None,
                available: true,
                error: selection_error,
                retention_warning: None,
                token: token(),
                grants: Vec::new(),
                last_read_check: None,
                startup: None,
            }),
        };
        {
            let mut state = runtime.state.write().map_err(err)?;
            if state.selection.folder.is_some() {
                progress(super::StartupPhase::Shared);
                let cache = runtime.cache_dir(&state)?;
                let folder = state.selection.folder.as_deref().unwrap();
                match Self::recover_pending(folder, &cache) {
                    Ok(pending) => state.pending = pending,
                    Err(error) => {
                        state.pending = Some(Pending {
                            candidate: None,
                            publication: None,
                            reserve: None,
                        });
                        state.available = false;
                        state.error = Some(error);
                    }
                }
                if state.pending.is_some() {
                    state.available = false;
                    if state.error.is_none() {
                        state.error = Some(PENDING_STATUS.into());
                    }
                } else if state.error.is_none() {
                    match runtime.pull_with_progress(&mut state, progress) {
                        Ok(timings) => state.startup = Some(timings),
                        Err(error) => {
                            state.available = false;
                            state.error = Some(error);
                        }
                    }
                }
            }
            if !state.available {
                progress(super::StartupPhase::ConnectionProblem);
            }
        }
        Ok(runtime)
    }
    fn cache_dir(&self, state: &State) -> Result<PathBuf, String> {
        let folder = state
            .selection
            .folder
            .as_ref()
            .ok_or("Общая папка не выбрана.")?;
        let dir = self.folder_cache(folder);
        fs::create_dir_all(&dir).map_err(err)?;
        Ok(dir)
    }
    fn folder_cache(&self, folder: &Path) -> PathBuf {
        let key = format!("{:x}", Sha256::digest(folder.to_string_lossy().as_bytes()));
        self.root.join("shared-cache").join(key)
    }
    fn pending_location(cache: &Path) -> Result<Option<PathBuf>, String> {
        let pending = cache.join(PENDING_DIRECTORY);
        let admission = cache.join(ADMISSION_DIRECTORY);
        match (
            pending.try_exists().map_err(err)?,
            admission.try_exists().map_err(err)?,
        ) {
            (true, true) => Err(
                "Обнаружены две локальные записи ожидающей публикации. Сохраните обе для проверки."
                    .into(),
            ),
            (true, false) => Ok(Some(pending)),
            (false, true) => Ok(Some(admission)),
            (false, false) => Ok(None),
        }
    }
    fn recover_pending(folder: &Path, cache: &Path) -> Result<Option<Pending>, String> {
        let Some(location) = Self::pending_location(cache)? else {
            return Ok(None);
        };
        let publication = Publication::resume(folder, &location)?;
        let admitted = location != cache.join(ADMISSION_DIRECTORY);
        if !admitted && !publication.is_parts() {
            return Err("Подготовленный допуск относится не к F-32.".into());
        }
        Ok(Some(Pending {
            candidate: None,
            publication: admitted.then_some(publication),
            reserve: None,
        }))
    }
    fn save_selection(&self, selection: &Selection) -> Result<(), String> {
        let write = |destination: PathBuf| -> Result<(), String> {
            let parent = destination
                .parent()
                .ok_or("Нет папки локальных настроек.")?;
            fs::create_dir_all(parent).map_err(err)?;
            let mut file = tempfile::NamedTempFile::new_in(parent).map_err(err)?;
            serde_json::to_writer(&mut file, selection).map_err(err)?;
            file.flush().map_err(err)?;
            file.as_file().sync_all().map_err(err)?;
            file.persist(destination)
                .map_err(|failure| err(failure.error))?;
            Ok(())
        };
        if let Some(folder) = &selection.folder {
            write(self.folder_cache(folder).join("workspace.json"))?;
        }
        write(self.root.join("shared-workspace.json"))
    }
    fn check_generation(selection: &Selection, generation: u64) -> Result<(), String> {
        if generation < selection.highest_generation {
            Err(format!("Общая папка потеряла подтверждённое поколение {} (найдено {}). Восстановите общую папку; пустая база не создана.",selection.highest_generation,generation))
        } else {
            Ok(())
        }
    }
    fn check_trust(selection: &Selection) -> Result<u64, String> {
        let folder = selection.folder.as_ref().ok_or("Общая папка не выбрана.")?;
        if selection.incremental() {
            return live::current(folder, selection.highest_generation,
                selection.highest_digest.as_deref().ok_or("Нет отметки поколения.")?);
        }
        let (head, marked) = shared_folder::head_with_format(folder)?;
        Self::check_generation(selection, head)?;
        if selection.parts_checkout && !marked {
            if selection.highest_generation == 0 {
                return Err(format!(
                    "{PARTS_ONLY} Для создания новой базы выберите пустую папку."
                ));
            }
            return Err("В общей папке отсутствует маркер активации F-32.".into());
        }
        if selection.highest_generation > 0 {
            let expected = selection
                .highest_digest
                .as_deref()
                .ok_or("Не найдена контрольная сумма подтверждённого поколения общей базы.")?;
            match shared_folder::generation_digest(folder, selection.highest_generation) {
                Ok(digest) if digest.as_deref() == Some(expected) => {}
                Ok(_) => return Err("Подтверждённое поколение общей базы изменилось. Проверьте выбранную общую папку.".into()),
                Err(error) => {
                    if !shared_folder::reset_follows(folder, selection.highest_generation, expected)? {
                        return Err(error);
                    }
                }
            }
        }
        Ok(head)
    }

    fn confirm_checkout(selection: &mut Selection, checkout: &Checkout) -> Result<Instant, String> {
        #[cfg(test)]
        tests::after_open();

        // check_trust protects the previous anchor. A newly opened generation
        // also has to match the head we observed, including its own digest.
        let checked_at = Instant::now();
        let head = Self::check_trust(selection)?;
        if head != checkout.snapshot.generation() {
            return Err("Общая база обновилась во время открытия. Повторите обновление.".into());
        }
        let digest = checkout.snapshot.verified_digest();
        let expected = if head == selection.highest_generation {
            selection.highest_digest.clone()
        } else {
            let folder = selection.folder.as_ref().ok_or("Общая папка не выбрана.")?;
            shared_folder::generation_digest(folder, head)?
        };
        if digest != expected {
            return Err(
                "Снимок общей базы изменился во время открытия. Проверьте общую папку.".into(),
            );
        }
        if selection.parts_checkout && !checkout.storage.parts_checkout {
            return Err(
                "Общая папка вернулась к прежнему формату. Восстановите снимок F-32.".into(),
            );
        }
        selection.highest_generation = head;
        selection.highest_digest = digest;
        selection.parts_checkout = checkout.storage.parts_checkout;
        Ok(checked_at)
    }

    fn open_checked(&self, selection: &mut Selection, cache: &Path, mode: live::OpenMode<'_>,
                    progress: &dyn Fn(super::StartupPhase))
        -> Result<(Checkout, Instant), String>
    {
        let folder = selection.folder.as_deref().ok_or("Папка не выбрана.")?;
        if self.incremental {
            let checkout = live::open(folder, cache, selection.highest_generation,
                selection.highest_digest.as_deref(), mode, progress,
                || Self::check_trust(selection).map(|_| ()))?;
            let generation = checkout.snapshot.generation();
            let id = checkout.snapshot.verified_digest().ok_or("Не проверено поколение.")?;
            let pin = format!("p9:{id}");
            #[cfg(test)]
            tests::after_open();
            let checked_at = Instant::now();
            if live::current(folder, generation, &pin)? != generation {
                return Err("Общая база обновилась во время открытия. Повторите обновление.".into());
            }
            selection.highest_generation = generation;
            selection.highest_digest = Some(pin);
            selection.parts_checkout = true;
            return Ok((checkout, checked_at));
        }
        let checkout = Checkout::open(folder, cache)?;
        let checked = Self::confirm_checkout(selection, &checkout)?;
        Ok((checkout, checked))
    }

    fn pull(&self, state: &mut State) -> Result<SharedStartupTimings, String> {
        self.pull_with_progress(state, &|_| {})
    }

    fn pull_with_progress(&self, state: &mut State, progress: &dyn Fn(super::StartupPhase))
        -> Result<SharedStartupTimings, String>
    {
        let before_checkout = Instant::now();
        if !self.incremental { Self::check_trust(&state.selection)?; }
        let cache = self.cache_dir(state)?;
        let checkout_started = Instant::now();
        let (mut checkout, checked_at) = self.open_checked(&mut state.selection, &cache, live::OpenMode::Connect, progress)
            .inspect_err(|error| Self::reject_checkout(state, error.clone()))?;
        let checkout_elapsed = checked_at.duration_since(checkout_started);
        let verification_elapsed = checkout_started.duration_since(before_checkout) + checked_at.elapsed();
        self.save_selection(&state.selection)?;
        if let Some(config) = &state.selection.config {
            checkout.storage.install_local_config(config)?;
        }
        self.update_import_workspace(&checkout.storage)?;
        drop(state.checkout.take());
        checkout.retain(None);
        state.checkout = Some(checkout);
        state.available = true;
        state.error = None;
        state.last_read_check = Some(checked_at);
        Ok(SharedStartupTimings {
            verification_ms: verification_elapsed.as_secs_f64() * 1000.0,
            checkout_ms: checkout_elapsed.as_secs_f64() * 1000.0,
        })
    }
    #[cfg(feature = "ci-webview2")]
    pub fn enable_diagnostic_personal_excel(&self) -> Result<(), String> {
        self.state.write().map_err(err)?.diagnostic_personal_excel = true;
        Ok(())
    }

    #[cfg(feature = "ci-webview2")]
    pub fn allow_shared_parts_activation_smoke(&self) -> Result<(), String> {
        self.state
            .write()
            .map_err(err)?
            .shared_parts_activation_smoke = true;
        Ok(())
    }

    pub fn bind_personal_excel(&self, lease: &super::AppRestoreLock) -> Result<(), String> {
        let mut state = self.state.write().map_err(err)?;
        if state.isolated.is_some() {
            return Err(ISOLATED_ONLY.into());
        }
        if state.personal.personal_parts_read_only {
            lease.bind_personal_excel(&state.personal)?;
            state.personal_excel = true;
        }
        Ok(())
    }

    pub fn ordinary_parts_activation_available(&self) -> Result<bool, String> {
        let state = self.state.read().map_err(err)?;
        Ok(Self::can_activate_parts(&state))
    }

    fn can_activate_parts(state: &State) -> bool {
        !state.parts_only
            && cfg!(all(windows, not(feature = "ci-webview2")))
            && state.selection.folder.is_some()
            && state.available
            && state.pending.is_none()
            && !state.selection.parts_checkout
            && state
                .checkout
                .as_ref()
                .is_some_and(|checkout| checkout.snapshot.generation() > 0)
    }

    fn snapshot(state: &State) -> WorkspaceStatus {
        if let Some(slot) = &state.isolated {
            return Self::isolated_snapshot(state, slot);
        }
        let parts = state.selection.parts_checkout;
        let managed = state
            .selection
            .folder
            .as_deref()
            .filter(|_| parts && !state.selection.incremental())
            .map(shared_folder::retention::managed_parts)
            .transpose();
        let retention_supported = !state.selection.incremental()
            && (!parts || matches!(managed, Ok(Some(true))));
        let retention = state
            .selection
            .folder
            .as_deref()
            .filter(|_| state.available && retention_supported)
            .map(shared_folder::retention::enabled)
            .transpose();
        #[cfg(feature = "ci-webview2")]
        let diagnostic_switch = !state.parts_only
            && state.diagnostic_personal_excel
            && state.selection.folder.is_none();
        #[cfg(not(feature = "ci-webview2"))]
        let diagnostic_switch = false;
        #[cfg(feature = "ci-webview2")]
        let shared_smoke = !state.parts_only && state.shared_parts_activation_smoke;
        #[cfg(not(feature = "ci-webview2"))]
        let shared_smoke = false;
        let personal_excel = state.selection.folder.is_none() && state.personal_excel;
        let diagnostic_personal = diagnostic_switch && personal_excel;
        WorkspaceStatus {
            personal_database_path: state.personal.db_path().to_string_lossy().into_owned(),
            mode: if state.selection.folder.is_some() {
                "shared"
            } else {
                "personal"
            }
            .into(),
            folder: state
                .selection
                .folder
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            generation: state
                .checkout
                .as_ref()
                .map(|checkout| checkout.snapshot.generation()),
            available: state.available,
            error: state.error.clone(),
            pending: state.pending.is_some(),
            report_parts: parts,
            manual_retry_only: !state.available && state.pending.is_none()
                && matches!(state.error.as_deref(), Some(live::LABEL_ERROR | live::LEGACY_READER_ERROR)),
            auto_import_blocked: if state.selection.folder.is_some() {
                parts
            } else {
                state.personal.personal_parts_read_only
            },
            daily_source_filters: state.available
                && state.pending.is_none()
                && (personal_excel
                    || (state.selection.folder.is_some()
                        && state
                            .checkout
                            .as_ref()
                            .is_some_and(|checkout| checkout.storage.parts_checkout))),
            personal_excel,
            parts_only: state.parts_only.then_some(true),
            parts_restore_available: (state.parts_only && state.selection.folder.is_none())
                .then_some(true),
            parts_folder_available: state.parts_only.then_some(true),
            diagnostic_personal_excel: diagnostic_personal.then_some(true),
            diagnostic_personal_switch: diagnostic_switch.then_some(true),
            personal_switch_available: (cfg!(all(windows, not(feature = "ci-webview2")))
                && !state.parts_only
                && state.selection.folder.is_none())
            .then_some(true),
            shared_parts_activation_smoke: shared_smoke.then_some(true),
            shared_parts_activation_available: Self::can_activate_parts(state).then_some(true),
            shared_parts_return_available: (cfg!(all(windows, not(feature = "ci-webview2")))
                && !state.parts_only
                && parts
                && retention_supported)
                .then_some(true),
            workspace_token: state.token.clone(),
            retention_enabled: retention.as_ref().is_ok_and(|value| *value == Some(true)),
            retention_limit: retention_supported.then_some(shared_folder::RETAINED_SNAPSHOTS),
            retention_warning: if state.selection.incremental() {
                Some("Идёт обмен изменёнными частями. Исходная история и резервная копия сохраняются.".into())
            } else if retention_supported {
                state.retention_warning.clone().or_else(|| retention.err())
            } else {
                managed.err().or_else(|| Some(PARTS_RETENTION.into()))
            },
            startup: state.startup.clone(),
        }
    }
    pub fn status(&self) -> Result<WorkspaceStatus, String> {
        let state = self.state.read().map_err(err)?;
        Ok(Self::snapshot(&state))
    }
    pub fn database_folder(
        &self,
        shared: bool,
        workspace_token: Option<&str>,
    ) -> Result<PathBuf, String> {
        let folder = {
            let state = self.state.read().map_err(err)?;
            if state.isolated.is_some() {
                return Err(ISOLATED_ONLY.into());
            }
            if shared {
                Self::checked_workspace(&state, workspace_token)?;
                state
                    .selection
                    .folder
                    .clone()
                    .ok_or("Общая папка не подключена.")?
            } else {
                state.personal.root().to_path_buf()
            }
        };
        if !folder.is_dir() {
            return Err("Папка базы недоступна. Проверьте подключение и права доступа.".into());
        }
        Ok(folder)
    }
    /// Only the native OS folder picker grants paths; peers and JS paths cannot.
    pub fn grant(&self, folder: PathBuf) -> Result<(), String> {
        self.grant_folder(folder, false)
    }
    pub fn grant_folder(&self, folder: PathBuf, create_parts: bool) -> Result<(), String> {
        let folder = fs::canonicalize(folder).map_err(err)?;
        if !folder.is_dir() {
            return Err("Выберите существующую общую папку.".into());
        }
        let mut state = self.state.write().map_err(err)?;
        if let Some(slot) = &mut state.isolated {
            if create_parts || slot.get_mut().map_err(err)?.folder != folder {
                return Err(ISOLATED_ONLY.into());
            }
        }
        if create_parts
            && (!state.parts_only || fs::read_dir(&folder).map_err(err)?.next().is_some())
        {
            return Err("Создать общую базу A/B можно только в пустой папке.".into());
        }
        state.grants.retain(|(path, _)| path != &folder);
        state.grants.push((folder, if create_parts { FolderGrant::Create } else { FolderGrant::Open }));
        Ok(())
    }

    fn read_selection(cache: &Path) -> Result<Option<Selection>, String> {
        let file = cache.join("workspace.json");
        match fs::symlink_metadata(&file) {
            Ok(_) => serde_json::from_reader(std::io::BufReader::new(shared_folder::open_regular(&file)?))
                .map(Some).map_err(err),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(err(e)),
        }
    }

    pub fn is_creation_target(&self, folder: &Path) -> Result<bool, String> {
        let path = fs::canonicalize(folder).map_err(err)?;
        live::creation_target(&path, &self.folder_cache(&path), None)
    }

    fn empty_folder_grant(&self, state: &State, folder: &Path) -> Result<FolderGrant, String> {
        if !state.parts_only || state.isolated.is_some() || state.pending.is_some() {
            return Err("Создание общей базы сейчас недоступно.".into());
        }
        if fs::canonicalize(folder).map_err(err)? != folder {
            return Err("Папка изменилась. Для создания базы выберите пустую папку.".into());
        }
        let cache = self.folder_cache(folder);
        if Self::pending_location(&cache)?.is_some() {
            return Err(PENDING_STATUS.into());
        }
        let current = state.selection.folder.as_deref() == Some(folder);
        let Some(saved) = Self::read_selection(&cache)? else {
            if current || live::has_local_copy(&cache)? || fs::read_dir(folder).map_err(err)?.next().is_some() {
                return Err("Не удалось подтвердить привязку прежней базы. Выберите другую пустую папку.".into());
            }
            return Ok(FolderGrant::Create);
        };
        if !self.incremental || !saved.incremental() || !saved.parts_checkout
            || saved.folder.as_deref() != Some(folder) || saved.highest_generation == 0
            || (current && (saved.highest_generation != state.selection.highest_generation
                || saved.highest_digest != state.selection.highest_digest))
        {
            return Err("Привязка общей папки изменилась. Выберите другую пустую папку.".into());
        }
        let digest = saved.highest_digest.ok_or("Нет отметки поколения.")?;
        if !live::creation_target(folder, &cache, Some(&digest))? {
            return Err("Папка изменилась. Для создания базы выберите пустую папку.".into());
        }
        Ok(FolderGrant::Recreate {
            token: state.token.clone(), generation: saved.highest_generation, digest,
        })
    }

    /// The dialog runs outside the workspace lock. Keep the existing binding
    /// until the user confirms and the native connect consumes this exact grant.
    pub fn confirm_empty_folder(
        &self, folder: &Path, confirm: impl FnOnce(&str) -> bool,
    ) -> Result<bool, String> {
        let path = fs::canonicalize(folder).map_err(err)?;
        let grant = {
            let mut state = self.state.write().map_err(err)?;
            state.grants.retain(|(existing, _)| existing != &path);
            let grant = self.empty_folder_grant(&state, &path)?;
            if let FolderGrant::Recreate { digest, .. } = &grant {
                live::check_recreation(&path, &self.folder_cache(&path), digest)?;
            }
            grant
        };
        let prompt = match &grant {
            FolderGrant::Recreate { generation, .. } => format!(
                "Папка «{}» пуста. Раньше здесь была общая база А/Б, версия {generation}.\n\nСбросить прежнюю привязку на этом компьютере и создать новую пустую базу? Старая локальная копия сохранится отдельно. Личная база и резервные копии сохранятся.\n\nЕсли файлы пропали случайно, отмените действие и восстановите папку из резервной копии.",
                folder.display()
            ),
            _ => format!("Создать общую базу A/B в пустой папке «{}»?\n\nДля работы с ней на всех компьютерах нужна поддержка A/B. Личные отчёты останутся в личной базе.", folder.display()),
        };
        if !confirm(&prompt) {
            return Ok(false);
        }
        let mut state = self.state.write().map_err(err)?;
        if fs::canonicalize(folder).map_err(err)? != path
            || self.empty_folder_grant(&state, &path)? != grant
        {
            return Err("Состояние подключения изменилось. Повторите выбор.".into());
        }
        state.grants.retain(|(existing, _)| existing != &path);
        state.grants.push((path, grant));
        Ok(true)
    }
    pub fn connect(&self, folder: &Path) -> Result<WorkspaceStatus, String> {
        self.connect_with_recovery(folder, |_| false)
    }

    pub fn connect_with_recovery(&self, folder: &Path, confirm: impl FnOnce(&str) -> bool)
        -> Result<WorkspaceStatus, String> {
        let folder = fs::canonicalize(folder).map_err(err)?;
        let mut state = self.state.write().map_err(err)?;
        if state.pending.is_some() {
            return Err("Сначала подтвердите подготовленную публикацию общей базы.".into());
        }
        let grant = state
            .grants
            .iter()
            .position(|(path, _)| path == &folder)
            .ok_or("Сначала выберите общую папку в системном диалоге.")?;
        if state.isolated.is_some() {
            state.grants.remove(grant);
            state.token = token();
            Self::update_isolated(&mut state, |m| {
                if m.folder != folder { return Err(ISOLATED_ONLY.into()); }
                m.sync()
            })?;
            return Ok(Self::snapshot(&state));
        }
        let cache = self.folder_cache(&folder);
        let choice = state.grants[grant].1.clone();
        let create = choice != FolderGrant::Open;
        let mut mode = match &choice {
            FolderGrant::Open => live::OpenMode::Connect,
            FolderGrant::Create => live::OpenMode::Create,
            FolderGrant::Recreate { digest, .. } => {
                state.grants.remove(grant);
                if self.empty_folder_grant(&state, &folder)? != choice {
                    return Err("Состояние подключения изменилось. Повторите выбор.".into());
                }
                self.sessions.lock().map_err(err)?.stop()?;
                if state.selection.folder.as_ref() == Some(&folder) {
                    state.checkout = None;
                    Self::reject_checkout(&mut state, live::EMPTY_BOUND_FOLDER.into());
                }
                live::OpenMode::Recreate(digest)
            }
        };
        let recreate = matches!(choice, FolderGrant::Recreate { .. });
        let saved = if recreate { None } else { Self::read_selection(&cache)? };
        if create && self.incremental && (saved.is_some() || Self::pending_location(&cache)?.is_some()) {
            return Err("Для создания базы нужна ранее не использованная папка.".into());
        }
        if choice == FolderGrant::Create && !self.incremental {
            state.grants.remove(grant);
            if saved.is_some() || Self::pending_location(&cache)?.is_some() {
                return Err("Эта папка уже использовалась. Для новой базы A/B выберите другую пустую папку.".into());
            }
            let creation = self
                .stage_shared_parts(&mut state, folder, &cache)
                .and_then(|()| self.finish_pending(&mut state));
            if let Err(error) = creation {
                if state.pending.is_none() {
                    return Err(error);
                }
                Self::unavailable(
                    &mut state,
                    format!("Создание общей базы A/B не завершено. {error} {PENDING_STATUS}"),
                );
            }
            return Ok(Self::snapshot(&state));
        }
        if state.parts_only
            && saved
                .as_ref()
                .is_some_and(|previous| !previous.parts_checkout)
        {
            return Err(PARTS_ONLY.into());
        }
        let pending = Self::recover_pending(&folder, &cache)?;
        if pending.is_some() && saved.is_none() {
            return Err(
                "Не найдены подтверждённые настройки общей папки. Ожидающая публикация сохранена."
                    .into(),
            );
        }
        let mut selection = saved.unwrap_or_else(|| Selection {
            folder: Some(folder.clone()),
            parts_checkout: state.parts_only,
            ..Selection::default()
        });
        if selection.folder.as_ref() != Some(&folder) {
            return Err("Локальные настройки относятся к другой общей папке.".into());
        }
        // No personal records or local Excel paths are copied into a new team.
        fs::create_dir_all(&cache).map_err(err)?;
        if !self.incremental || pending.is_some() {
            Self::check_trust(&selection)?;
        }
        if let Some(pending) = pending {
            // Persist the trusted selection before the existing sync path can
            // verify and publish the original journal.
            self.sessions.lock().map_err(err)?.stop()?;
            self.save_selection(&selection)?;
            state.grants.remove(grant);
            Self::select_pending(&mut state, selection, pending);
            return Ok(Self::snapshot(&state));
        }
        // Only an explicit re-selection may finish an already confirmed
        // recreation. Sync and startup always enforce the last saved anchor.
        let old_pin = selection.highest_digest.clone();
        if !create && self.incremental && selection.incremental() {
            if let Some(old) = old_pin.as_deref() {
                if let Some(pin) = live::resumed_pin(&folder, &cache, old) {
                    self.sessions.lock().map_err(err)?.stop()?;
                    if state.selection.folder.as_ref() == Some(&folder) {
                        state.checkout = None;
                        Self::reject_checkout(&mut state, "Повторное подключение к общей базе.".into());
                    }
                    if live::check_recreation(&folder, &cache, old).is_ok() {
                        mode = live::OpenMode::Resume(old);
                    }
                    selection.highest_generation = 2;
                    selection.highest_digest = Some(pin);
                    selection.config = None;
                }
            }
        }
        let (mut checkout, checked_at) = match self.open_checked(&mut selection, &cache, mode, &|_| {}) {
            Ok(opened) => opened,
            Err(error) => {
                let current = state.selection.folder.as_ref() == Some(&folder);
                if current { Self::reject_checkout(&mut state, error.clone()); }
                if !self.incremental || create || !selection.incremental()
                    || !error.starts_with(live::REBUILD) {
                    return Err(error);
                }
                let token_before = state.token.clone();
                drop(state);
                if !confirm(&error) { return Err(error); }
                state = self.state.write().map_err(err)?;
                Self::checked_workspace(&state, Some(&token_before))?;
                if state.pending.is_some() || state.grants.get(grant) != Some(&(folder.clone(), FolderGrant::Open))
                    || Self::pending_location(&cache)?.is_some() {
                    return Err("Состояние подключения изменилось. Повторите выбор.".into());
                }
                if current {
                    self.sessions.lock().map_err(err)?.stop()?;
                    state.checkout = None;
                    state.token = token();
                }
                live::recover(&folder, &cache, selection.highest_generation,
                    selection.highest_digest.as_deref().ok_or("Нет контрольной записи.")?)?;
                self.open_checked(&mut selection, &cache, live::OpenMode::Connect, &|_| {})?
            }
        };
        if create && !recreate { self.sessions.lock().map_err(err)?.stop()?; }
        if let Some(config) = &selection.config {
            checkout.storage.install_local_config(config)?;
        }
        self.save_selection(&selection)?;
        state.grants.retain(|(path, _)| path != &folder);
        state.selection = selection;
        state.retention_warning = None;
        self.update_import_workspace(&checkout.storage)?;
        drop(state.checkout.take());
        checkout.retain(None);
        state.checkout = Some(checkout);
        state.available = true;
        state.error = None;
        state.last_read_check = Some(checked_at);
        state.token = token();
        Ok(Self::snapshot(&state))
    }
    fn select_pending(state: &mut State, selection: Selection, pending: Pending) {
        state.selection = selection;
        state.checkout = None;
        state.pending = Some(pending);
        state.retention_warning = None;
        state.last_read_check = None;
        state.startup = None;
        state.available = false;
        state.error = Some(PENDING_STATUS.into());
        state.token = token();
    }
    fn stage_shared_parts(
        &self,
        state: &mut State,
        folder: PathBuf,
        cache: &Path,
    ) -> Result<(), String> {
        fs::create_dir_all(cache).map_err(err)?;
        // The shared protocol anchors A/B to a verified first generation. Build
        // both generations privately, never using a selected legacy snapshot.
        let mut empty = Checkout::empty_successor(&folder, cache, 0, None, false)?;
        let anchor = empty.snapshot.prepare_publication(&empty.storage)?;
        empty.snapshot.confirm_publication(1, &anchor)?;
        let (pending, _) = self.prepare_parts(&state.personal, &empty, cache)?;
        let selection = Selection {
            folder: Some(folder),
            highest_generation: 1,
            highest_digest: Some(anchor.digest()),
            parts_checkout: true,
            ..Selection::default()
        };
        let candidate = pending
            .candidate
            .as_ref()
            .ok_or("Не найдена подготовленная база A/B.")?;
        let activation = candidate
            .snapshot
            .prepare_parts_activation(&candidate.storage)?;
        // A crash after the first snapshot must leave a recoverable A/B journal.
        // Save it only after the empty-folder check under the publication lock.
        anchor.publish_initial_empty(|| {
            self.sessions.lock().map_err(err)?.stop()?;
            Self::save_parts_admission(
                candidate,
                &activation,
                pending.reserve.as_ref(),
                &cache.join(ADMISSION_DIRECTORY),
            )?;
            self.save_selection(&selection)?;
            Self::select_pending(
                state,
                selection,
                Pending {
                    candidate: None,
                    publication: None,
                    reserve: None,
                },
            );
            Ok(())
        })
    }
    pub fn disconnect(&self, expected: Option<&str>) -> Result<WorkspaceStatus, String> {
        let mut state = self.state.write().map_err(err)?;
        if Some(state.token.as_str()) != expected {
            return Err("Выбранная база изменилась. Повторите переключение.".into());
        }
        if let Some(slot) = &mut state.isolated {
            let m = slot.get_mut().map_err(err)?;
            if m.pending { return Err(PENDING_STATUS.into()); }
            m.connected = false;
            state.grants.clear();
            state.token = token();
            state.available = false;
            state.error = Some("Изолированная база отключена.".into());
            return Ok(Self::snapshot(&state));
        }
        if state.selection.folder.is_none() && state.error.is_some() {
            return Ok(Self::snapshot(&state));
        }
        if state.pending.is_some() {
            return Err("Сначала подтвердите подготовленную публикацию общей базы.".into());
        }
        self.save_selection(&Selection::default())?;
        state.selection = Selection::default();
        state.retention_warning = None;
        *self.sessions.lock().map_err(err)? = state.personal.folder_import_cancellation();
        state.checkout = None;
        state.last_read_check = None;
        state.available = true;
        state.error = None;
        state.token = token();
        Ok(Self::snapshot(&state))
    }
    // A rejected candidate never becomes a new workspace. Keep the last
    // checkout and token, but require revalidation even for cached reads.
    fn reject_checkout(state: &mut State, error: String) {
        state.last_read_check = None;
        state.available = false;
        state.error = Some(error);
    }
    fn unavailable(state: &mut State, error: String) {
        if state.available {
            state.token = token();
        }
        Self::reject_checkout(state, error);
    }
    // The signed-off generation can be byte-identical in a restored copy.
    // Reuse the normal trust read and invalidate the lease on that boundary.
    fn checked_head(state: &State) -> Result<(u64, bool), String> {
        #[cfg(windows)]
        if let Some(checkout) = state.checkout.as_ref().filter(|_| state.selection.incremental()) {
            let pin = &state.selection;
            return live::current_for_checkout(
                pin.folder.as_deref().ok_or("Папка не выбрана.")?,
                pin.highest_generation,
                pin.highest_digest.as_deref().ok_or("Нет отметки поколения.")?,
                checkout,
            );
        }
        Self::check_trust(&state.selection).map(|number| (number, false))
    }

    fn latest(&self, state: &mut State) -> Result<(), String> {
        if state.isolated.is_some() {
            return Err(ISOLATED_ONLY.into());
        }
        state.last_read_check = None;
        if state.selection.folder.is_none() {
            return Ok(());
        }
        if state.pending.is_some() {
            return Err("Публикация не подтверждена. Повторите синхронизацию; новые изменения заблокированы.".into());
        }
        // The other client may have completed the cutover while our
        // previous open was blocked on the old publication lock.
        if self.incremental && !state.available && !state.selection.incremental() {
            self.pull(state)?;
            state.token = token();
            return Err("Общая база обновилась. Повторите выбор.".into());
        }
        let (head, replaced) = match Self::checked_head(state) {
            Ok(head) => head,
            Err(error) => {
                Self::unavailable(state, error.clone());
                return Err(error);
            }
        };
        if let Err(error) = Self::check_generation(&state.selection, head) {
            Self::unavailable(state, error.clone());
            return Err(error);
        }
        if !state.available
            || replaced
            || state
                .checkout
                .as_ref()
                .map(|checkout| checkout.snapshot.generation())
                != Some(head)
        {
            if let Err(error) = self.pull(state) {
                Self::unavailable(state, error.clone());
                return Err(error);
            }
            state.token = token();
            return Err(
                "Общая база обновилась. Обновите данные и повторите выбор или предпросмотр.".into(),
            );
        }
        state.last_read_check = Some(Instant::now());
        Ok(())
    }
    pub fn sync(&self) -> Result<WorkspaceStatus, String> {
        let mut state = self.state.write().map_err(err)?;
        if state.isolated.is_some() {
            Self::update_isolated(&mut state, |m| {
                if !m.connected { return Err(ISOLATED_ONLY.into()); }
                m.sync()
            })?;
            return Ok(Self::snapshot(&state));
        }
        if state.selection.folder.is_none() {
            return Ok(Self::snapshot(&state));
        }
        if state.pending.is_some() {
            if let Err(error) = self.finish_pending(&mut state) {
                Self::unavailable(&mut state, error);
                return Ok(Self::snapshot(&state));
            }
        }
        if let Err(error) = self.latest(&mut state) {
            if !state.available {
                state.error = Some(error);
            }
        }
        Ok(Self::snapshot(&state))
    }
    pub fn discard_pending(
        &self,
        workspace_token: Option<&str>,
    ) -> Result<WorkspaceStatus, String> {
        let mut state = self.state.write().map_err(err)?;
        if workspace_token != Some(state.token.as_str()) {
            return Err("Выбранная база изменилась. Повторите проверку состояния.".into());
        }
        if state.isolated.is_some() {
            return Err(ISOLATED_ONLY.into());
        }
        let prepared = state
            .pending
            .as_ref()
            .ok_or("Нет неподтверждённой публикации.")?;
        let folder = state
            .selection
            .folder
            .as_deref()
            .ok_or("Общая папка не выбрана.")?;
        let cache = self.cache_dir(&state)?;
        let location = Self::pending_location(&cache)?;
        let staged = location
            .as_deref()
            .is_some_and(|path| path == cache.join(ADMISSION_DIRECTORY));
        let guard = shared_folder::lock_pending_discard(
            folder,
            prepared.publication.as_ref(),
            staged || state.selection.parts_checkout,
        )?;
        if let Some(location) = location {
            Self::move_pending_directory(&location, &cache.join(format!("abandoned-{}", token())))?;
        }
        drop(guard);
        state.pending = None;
        state.token = token();
        if let Err(error) = self.pull(&mut state) {
            Self::unavailable(&mut state, error);
        }
        Ok(Self::snapshot(&state))
    }
    fn describe_reset(
        state: &State,
        expected_token: &str,
    ) -> Result<WorkspaceResetPreview, String> {
        if state.isolated.is_some() {
            return Err(ISOLATED_ONLY.into());
        }
        if state.token != expected_token {
            return Err("Выбранная база изменилась. Повторите проверку состояния.".into());
        }
        if state.pending.is_some() {
            return Err("Сначала завершите неподтверждённую публикацию общей базы.".into());
        }
        let folder = state
            .selection
            .folder
            .as_ref()
            .ok_or("Общая папка не выбрана.")?;
        let found = if state.selection.incremental() {
            Self::check_trust(&state.selection)?
        } else {
            shared_folder::head(folder)?
        };
        let confirmed = state.selection.highest_generation;
        if found > confirmed {
            return Err("Общая база обновилась. Синхронизируйте её перед сбросом.".into());
        }
        // An unreadable directory, partial loss, a changed digest, or a
        // different generation are not permission to start an empty share.
        if state.selection.parts_checkout {
            Self::check_trust(&state.selection)?;
            if !state.available
                || state
                    .checkout
                    .as_ref()
                    .map(|copy| copy.snapshot.generation())
                    != Some(found)
            {
                return Err("Синхронизируйте проверенную рабочую копию F-32 перед сбросом.".into());
            }
        } else if found != 0 || confirmed == 0 {
            Self::check_trust(&state.selection)?;
        } else if state.selection.highest_digest.is_none() {
            return Err("Не удалось подтвердить исходное состояние общей базы.".into());
        }
        Ok(WorkspaceResetPreview {
            folder: folder.to_string_lossy().into_owned(),
            confirmed_generation: confirmed,
            found_generation: found,
        })
    }
    pub fn preview_reset(&self, expected_token: &str) -> Result<WorkspaceResetPreview, String> {
        let state = self.state.read().map_err(err)?;
        Self::describe_reset(&state, expected_token)
    }

    fn describe_parts_activation(
        state: &State,
        expected_token: &str,
    ) -> Result<PartsActivationPreview, String> {
        Self::checked_workspace(state, Some(expected_token))?;
        if state.parts_only {
            return Err(PARTS_ONLY.into());
        }
        if !state.available || state.pending.is_some() || state.selection.parts_checkout {
            return Err("Общая база недоступна для активации F-32.".into());
        }
        let generation = Self::check_trust(&state.selection)?;
        let checkout = state.checkout.as_ref().ok_or("Общая база недоступна.")?;
        if checkout.snapshot.generation() != generation {
            return Err(
                "Общая база обновилась. Синхронизируйте её и повторите подтверждение.".into(),
            );
        }
        Ok(PartsActivationPreview {
            folder: state
                .selection
                .folder
                .as_ref()
                .ok_or("Общая папка не выбрана.")?
                .to_string_lossy()
                .into_owned(),
            generation,
            revision: checkout.storage.revision()?,
            digest: checkout
                .snapshot
                .verified_digest()
                .ok_or("Для активации нужно исходное поколение общей базы.")?,
        })
    }

    pub fn preview_parts_activation(
        &self,
        expected_token: &str,
    ) -> Result<PartsActivationPreview, String> {
        let state = self.state.read().map_err(err)?;
        Self::describe_parts_activation(&state, expected_token)
    }

    /// Explicit activation for the reviewed folder and legacy snapshot.
    pub fn activate_parts(
        &self,
        expected_token: &str,
        expected: &PartsActivationPreview,
        clients_confirmed: bool,
    ) -> Result<PartsActivationReceipt, String> {
        if !clients_confirmed {
            return Err(
                "Подтвердите обновление всех компьютеров, которые используют эту папку.".into(),
            );
        }
        let _action = WorkspaceAction::enter(&self.state)?;
        let mut state = self.state.write().map_err(err)?;
        if Self::describe_parts_activation(&state, expected_token)? != *expected {
            return Err("Общая база изменилась. Повторите подтверждение активации F-32.".into());
        }
        let checkout = state.checkout.as_ref().ok_or("Общая база недоступна.")?;
        let (pending, backup) =
            self.prepare_parts(&state.personal, checkout, &self.cache_dir(&state)?)?;
        checkout.storage.folder_import_cancellation().stop()?;
        state.pending = Some(pending);
        if let Err(error) = self.finish_pending(&mut state) {
            Self::unavailable(&mut state, error.clone());
            return Err(format!(
                "Активация F-32 не подтверждена: {error} Проверьте состояние публикации."
            ));
        }
        state.token = token();
        Ok(PartsActivationReceipt {
            status: Self::snapshot(&state),
            backup_path: backup.to_string_lossy().into_owned(),
        })
    }
    fn prepare_parts(
        &self,
        personal: &Storage,
        checkout: &Checkout,
        cache: &Path,
    ) -> Result<(Pending, PathBuf), String> {
        let backup = self.retain_reserve(
            &checkout.storage,
            "f32-activation-backups",
            "legacy.sqlite3",
        )?;
        let verification = personal.restore_preview(&backup)?.verification;
        let mut candidate = checkout.fork(cache)?;
        report_parts::migrate_v4(&mut candidate.storage.connect()?)?;
        candidate.storage.mark_parts_checkout()?;
        Ok((
            Pending {
                candidate: Some(candidate),
                publication: None,
                reserve: Some(PendingReserve::Activation {
                    path: backup.clone(),
                    verification,
                }),
            },
            backup,
        ))
    }
    fn describe_shared_return(
        state: &State,
        expected_token: &str,
        revision: i64,
    ) -> Result<PartsActivationPreview, String> {
        Self::checked_workspace(state, Some(expected_token))?;
        if state.parts_only {
            return Err(PARTS_ONLY.into());
        }
        let folder = state
            .selection
            .folder
            .as_deref()
            .ok_or("Общая папка не выбрана.")?;
        if !state.available
            || state.pending.is_some()
            || !state.selection.parts_checkout
            || !shared_folder::retention::managed_parts(folder)?
        {
            return Err(
                "Для возврата нужна доступная общая A/B с проверенной контрольной записью.".into(),
            );
        }
        let generation = Self::check_trust(&state.selection)?;
        let checkout = state.checkout.as_ref().ok_or("Общая база недоступна.")?;
        if checkout.snapshot.generation() != generation || checkout.storage.revision()? != revision
        {
            return Err("Общая база изменилась. Синхронизируйте её и повторите проверку.".into());
        }
        Ok(PartsActivationPreview {
            folder: folder.to_string_lossy().into_owned(),
            generation,
            revision,
            digest: checkout
                .snapshot
                .verified_digest()
                .ok_or("Не удалось проверить общий снимок.")?,
        })
    }

    pub fn preview_shared_return(
        &self,
        token: &str,
        revision: i64,
    ) -> Result<PartsActivationPreview, String> {
        let state = self.state.read().map_err(err)?;
        Self::describe_shared_return(&state, token, revision)
    }

    pub fn review_shared_return(
        &self,
        token: &str,
        expected: &PartsActivationPreview,
        destination: &Path,
        backup: &Path,
    ) -> Result<SharedReturnReview, String> {
        let state = self.state.read().map_err(err)?;
        if Self::describe_shared_return(&state, token, expected.revision)? != *expected {
            return Err("Общая база изменилась. Повторите проверку возврата.".into());
        }
        let folder = state
            .selection
            .folder
            .as_deref()
            .ok_or("Общая папка не выбрана.")?;
        shared_return::SharedReturnReview::from_managed(
            folder,
            destination,
            backup,
            expected.generation,
            expected.revision,
            expected.digest.clone(),
            &state.personal,
        )
    }

    pub fn publish_reviewed_shared_return(
        &self,
        token: &str,
        review: &SharedReturnReview,
    ) -> Result<SharedReturnReceipt, String> {
        let _action = WorkspaceAction::enter(&self.state)?;
        // Pin the local selection while the return primitive serializes both shares.
        let state = self.state.write().map_err(err)?;
        let current = Self::describe_shared_return(&state, token, review.local_revision)?;
        if state.selection.folder.as_deref() != Some(review.source.as_path())
            || current.generation != review.generation
            || current.digest != review.digest
        {
            return Err("Общая база изменилась. Повторите подтверждение возврата.".into());
        }
        let key = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(review).map_err(err)?)
        );
        // Check separation before creating the private directory. A chosen
        // destination may not be a parent of or inside the application cache.
        let private_root = self.root.canonicalize().map_err(err)?;
        if [&review.source, &review.destination]
            .into_iter()
            .any(|folder| folder.starts_with(&private_root) || private_root.starts_with(folder))
        {
            return Err("Выберите отдельную общую папку за пределами локального хранилища.".into());
        }
        let return_root = private_root.join("f32-shared-returns");
        let operation = return_root.join(key);
        for directory in [&return_root, &operation] {
            match fs::create_dir(directory) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(err(error)),
            }
            if directory.canonicalize().map_err(err)? != *directory || !directory.is_dir() {
                return Err("Расположение локальной папки возврата изменилось.".into());
            }
        }
        shared_return::publish_shared_return(review, &operation, current.revision)
    }

    pub fn set_snapshot_retention(
        &self,
        expected_token: &str,
        enabled: bool,
    ) -> Result<WorkspaceStatus, String> {
        let mut state = self.state.write().map_err(err)?;
        if state.token != expected_token {
            return Err("Выбранная база изменилась. Откройте настройки повторно.".into());
        }
        self.latest(&mut state)?;
        let folder = state
            .selection
            .folder
            .as_deref()
            .ok_or("Общая папка не выбрана.")?;
        if state.selection.incremental() || (state.selection.parts_checkout && !shared_folder::retention::managed_parts(folder)?) {
            return Err(PARTS_RETENTION.into());
        }
        let result = shared_folder::retention::configure(
            folder,
            enabled,
            state.selection.highest_generation,
            state.selection.highest_digest.as_deref(),
        );
        state.retention_warning = result.as_ref().err().cloned();
        result?;
        Ok(Self::snapshot(&state))
    }
    pub fn reset_shared(
        &self,
        expected_token: &str,
        expected: &WorkspaceResetPreview,
    ) -> Result<WorkspaceStatus, String> {
        let mut state = self.state.write().map_err(err)?;
        if Self::describe_reset(&state, expected_token)? != *expected {
            return Err("Состояние общей папки изменилось. Повторите подтверждение сброса.".into());
        }
        let folder = state
            .selection
            .folder
            .as_ref()
            .ok_or("Общая папка не выбрана.")?;
        let cache = self.cache_dir(&state)?;
        let (candidate, reserve) = if state.selection.parts_checkout {
            let checkout = state.checkout.as_ref().ok_or("Общая база недоступна.")?;
            let path = self.retain_reserve(
                &checkout.storage,
                "f32-reset-backups",
                "before-reset.sqlite3",
            )?;
            let verification = state.personal.restore_preview(&path)?.verification;
            let directory = path.parent().ok_or("Не найдена папка резерва F-32.")?;
            let receipt = serde_json::json!({
                "folder": expected.folder,
                "generation": expected.confirmed_generation,
                "snapshotSha256": checkout.snapshot.verified_digest().ok_or("Не подтверждён снимок резерва F-32.")?,
                "sqliteVerification": verification,
            });
            super::file_publish::write_new_file_before(
                &directory.join("generation.json"),
                |output| serde_json::to_writer(output, &receipt).map_err(err),
                || {},
            )?;
            #[cfg(unix)]
            fs::File::open(directory)
                .and_then(|dir| dir.sync_all())
                .map_err(err)?;
            let candidate = checkout.empty_parts_successor(&cache)?;
            if state.selection.incremental() {
                live::reset_changes(&checkout.storage, &candidate.storage)?;
                let reserve = ReplacementBackup { path, verification };
                self.publish_candidate_with_reserve(&mut state, candidate,
                    Some(PendingReserve::Replacement(reserve)),
                    ChangeReview { remove: true, replace: true, ..Default::default() })?;
                let active = state.selection.folder.clone();
                state.grants.retain(|(path, _)| Some(path) != active.as_ref());
                state.token = token();
                return Ok(Self::snapshot(&state));
            }
            (
                candidate,
                Some(PendingReserve::Reset { path, verification }),
            )
        } else {
            let candidate = Checkout::empty_successor(
                folder,
                &cache,
                expected.confirmed_generation,
                state.selection.highest_digest.as_deref(),
                expected.found_generation != expected.confirmed_generation,
            )?;
            (candidate, None)
        };
        if let Some(config) = &state.selection.config {
            candidate.storage.install_local_config(config)?;
        }
        state.pending = Some(Pending {
            candidate: Some(candidate),
            publication: None,
            reserve,
        });
        if let Err(error) = self.finish_pending(&mut state) {
            Self::unavailable(&mut state, error.clone());
            return Err(format!(
                "Сброс не подтверждён общей папкой: {error} Проверьте состояние публикации."
            ));
        }
        state.token = token();
        Ok(Self::snapshot(&state))
    }

    fn retain_reserve(
        &self,
        storage: &Storage,
        name: &str,
        filename: &str,
    ) -> Result<PathBuf, String> {
        let root = self.root.join(name);
        fs::create_dir_all(&root).map_err(err)?;
        let reserve = tempfile::tempdir_in(&root).map_err(err)?;
        storage.backup_sqlite_verified(&reserve.path().join(filename))?;
        let path = reserve.keep();
        #[cfg(unix)]
        for directory in [&path, &root, &self.root] {
            fs::File::open(directory)
                .and_then(|dir| dir.sync_all())
                .map_err(err)?;
        }
        Ok(path.join(filename))
    }

    fn save_parts_admission(
        candidate: &Checkout,
        publication: &Publication,
        reserve: Option<&PendingReserve>,
        destination: &Path,
    ) -> Result<(), String> {
        let parent = destination
            .parent()
            .ok_or("Не найдена папка ожидающей публикации.")?;
        let staging = tempfile::tempdir_in(parent).map_err(err)?;
        candidate
            .storage
            .backup_sqlite_verified(&staging.path().join("working.sqlite3"))?;
        match reserve {
            Some(PendingReserve::Activation { path, verification }) => {
                fs::hard_link(path, staging.path().join("legacy.sqlite3")).map_err(err)?;
                publication.record_activation_reserve(staging.path(), verification)?;
            }
            Some(PendingReserve::Reset { path, .. }) => {
                fs::hard_link(path, staging.path().join("before-reset.sqlite3")).map_err(err)?
            }
            None | Some(PendingReserve::Replacement(_)) => {}
        }
        publication.persist(staging.path())?;
        Self::move_pending_directory(staging.path(), destination)
    }

    fn move_pending_directory(source: &Path, destination: &Path) -> Result<(), String> {
        #[cfg(windows)]
        shared_folder::move_write_through(source, destination).map_err(err)?;
        #[cfg(not(windows))]
        fs::rename(source, destination).map_err(err)?;
        Self::sync_pending_parent(destination)
    }

    fn sync_pending_parent(_directory: &Path) -> Result<(), String> {
        #[cfg(unix)]
        {
            let parent = _directory
                .parent()
                .ok_or("Не найдена папка ожидающей публикации.")?;
            fs::File::open(parent)
                .and_then(|directory| directory.sync_all())
                .map_err(err)?;
        }
        Ok(())
    }

    fn finish_pending(&self, state: &mut State) -> Result<(), String> {
        self.finish_pending_with(state, || Ok(()))
    }

    fn finish_pending_with(
        &self,
        state: &mut State,
        after_admission: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let cache = self.cache_dir(state)?;
        let directory = cache.join(PENDING_DIRECTORY);
        let admission = cache.join(ADMISSION_DIRECTORY);
        let folder = state
            .selection
            .folder
            .as_deref()
            .ok_or("Общая папка не выбрана.")?;
        let pending = state
            .pending
            .as_mut()
            .ok_or("Нет подготовленной публикации.")?;
        if pending.publication.is_none() {
            let location = Self::pending_location(&cache)?;
            let resumed_from_admission = location.as_ref() == Some(&admission);
            let resumed = location
                .as_deref()
                .map(|path| Publication::resume(folder, path))
                .transpose();
            let (publication, needs_admission) = match resumed {
                Ok(Some(publication)) => (publication, resumed_from_admission),
                Err(error) if resumed_from_admission || pending.candidate.is_none() => {
                    return Err(error)
                }
                Ok(None) | Err(_) => {
                    let candidate = pending
                        .candidate
                        .as_ref()
                        .ok_or("Рабочая копия публикации недоступна.")?;
                    let mut publication = match &pending.reserve {
                        Some(PendingReserve::Activation { .. }) => candidate
                            .snapshot
                            .prepare_parts_activation(&candidate.storage)?,
                        Some(PendingReserve::Reset { verification, .. }) => candidate
                            .snapshot
                            .prepare_parts_reset(&candidate.storage, verification.clone())?,
                        None | Some(PendingReserve::Replacement(_)) => {
                            candidate.snapshot.prepare_publication(&candidate.storage)?
                        }
                    };
                    if let Some(PendingReserve::Replacement(backup)) = &pending.reserve {
                        publication.replacement_backup = Some(backup.clone());
                    }
                    if publication.is_parts() {
                        if location.is_some() {
                            return Err("Локальный журнал F-32 не удалось проверить.".into());
                        }
                        // The exact payload must survive a failure after the shared pin
                        // but before promotion to the admitted local journal.
                        Self::save_parts_admission(
                            candidate,
                            &publication,
                            pending.reserve.as_ref(),
                            &admission,
                        )?;
                        (publication, true)
                    } else {
                        fs::create_dir_all(&directory).map_err(err)?;
                        publication.persist(&directory)?;
                        (publication, false)
                    }
                }
            };
            if needs_admission {
                if !publication.is_parts() {
                    return Err("Подготовленный допуск относится не к F-32.".into());
                }
                if !publication.is_parts_activation() && !state.selection.parts_checkout {
                    return Err("Формат подготовленного допуска не соответствует подтверждённой общей базе.".into());
                }
                // Also recheck durability on retry after an uncertain local rename.
                Self::sync_pending_parent(&admission)?;
                publication.admit_parts(Some(&admission))?;
                after_admission()?;
                Self::move_pending_directory(&admission, &directory)?;
            }
            // An in-memory candidate still owns its original export. A resumed
            // admission reads its payload from the promoted path.
            pending.publication = Some(if resumed_from_admission {
                Publication::resume(folder, &directory)?
            } else {
                publication
            });
        }
        let publication = pending.publication.as_ref().unwrap();
        if !publication.is_parts_activation()
            && publication.is_parts() != state.selection.parts_checkout
        {
            return Err(
                "Формат ожидающей публикации не соответствует подтверждённой общей базе.".into(),
            );
        }
        publication.verify_staged_sqlite_reserve(&directory)?;
        if publication.is_parts() {
            Self::sync_pending_parent(&directory)?;
        }
        let generation = publication.publish()?;
        if generation >= state.selection.highest_generation {
            state.selection.highest_generation = generation;
            state.selection.highest_digest = Some(pending.publication.as_ref().unwrap().digest());
            state.selection.parts_checkout = publication.is_parts();
        }
        if let Some(mut candidate) = pending.candidate.take() {
            let publication = pending.publication.as_ref().unwrap();
            candidate
                .snapshot
                .confirm_publication(generation, publication)?;
            self.update_import_workspace(&candidate.storage)?;
            drop(state.checkout.take());
            candidate.retain(Some(publication));
            state.checkout = Some(candidate);
        } else {
            self.pull(state)?;
        }
        self.save_selection(&state.selection)?;
        // Remove only this runtime's private publication journal after confirmation.
        fs::remove_dir_all(&directory).map_err(err)?;
        state.pending = None;
        state.last_read_check = None;
        state.available = true;
        state.error = None;
        let folder = state
            .selection
            .folder
            .as_deref()
            .ok_or("Общая папка не выбрана.")?;
        state.retention_warning = shared_folder::retention::maintain(
            folder,
            state.selection.highest_generation,
            state.selection.highest_digest.as_deref(),
        )
        .err();
        Ok(())
    }
    fn checked_workspace(state: &State, expected: Option<&str>) -> Result<(), String> {
        if state.isolated.is_some() {
            return Err(ISOLATED_ONLY.into());
        }
        if expected != Some(state.token.as_str()) {
            return Err("Выбранная база изменилась. Обновите данные и повторите действие.".into());
        }
        Ok(())
    }

    fn preview_excel_config(&self, workspace: &str) -> Result<Config, String> {
        let selected = self.preview_folder.lock().map_err(err)?;
        let folder = selected
            .as_ref()
            .filter(|(token, _)| token == workspace)
            .map(|(_, path)| path.clone());
        Ok(Config {
            folder,
            ..Config::default()
        })
    }

    pub fn choose_preview_excel(
        &self,
        workspace: &str,
        folder: &str,
    ) -> Result<serde_json::Value, String> {
        let path = fs::canonicalize(folder).map_err(err)?;
        if !path.is_dir() {
            return Err("Выбранный путь не является папкой.".into());
        }
        let path = path.to_str().ok_or("Некорректный путь к папке.")?;
        self.execute(Some(workspace), Access::Read, |store| {
            *self.preview_folder.lock().map_err(err)? = Some((workspace.into(), path.into()));
            Ok(serde_json::json!({"folder":path, "rules":{}, "dataFile":store.db_path(), "configFile":null}))
        })
    }

    pub fn preview_excel_context(
        &self,
        workspace: &str,
        source: &Path,
    ) -> Result<Option<serde_json::Value>, String> {
        self.execute(Some(workspace), Access::Read, |store| {
            Storage::resolve_excel_context(
                source,
                self.preview_excel_config(workspace)?,
                store.revision()?,
            )
        })
    }

    pub fn poll_excel_folder(
        &self,
        workspace_token: Option<&str>,
    ) -> Result<serde_json::Value, String> {
        let _action = WorkspaceAction::enter(&self.state)?;
        let (config, revision) = {
            let state = self.state.read().map_err(err)?;
            Self::checked_workspace(&state, workspace_token)?;
            if !state.available || state.pending.is_some() {
                return Err("Общая база недоступна.".into());
            }
            let store = if state.selection.folder.is_none() {
                &state.personal
            } else {
                &state
                    .checkout
                    .as_ref()
                    .ok_or("Общая база недоступна.")?
                    .storage
            };
            if state.parts_only {
                (self.preview_excel_config(&state.token)?, store.revision()?)
            } else {
                store.excel_listing_source()?
            }
        };
        // A watcher only needs a change hint. The explicit listing and
        // import still verify the selected database and relevant revisions.
        let listing = Storage::scan_excel_listing(config, revision)?;
        let state = self.state.read().map_err(err)?;
        Self::checked_workspace(&state, workspace_token)?;
        Ok(listing)
    }

    fn can_read_cached(state: &State) -> bool {
        state.available
            && state.pending.is_none()
            && state
                .last_read_check
                .is_some_and(|checked| checked.elapsed() < READ_CHECK_INTERVAL)
    }

    pub fn execute_cached_read<T>(
        &self,
        expected: Option<&str>,
        control: Option<&AnalysisReadControl>,
        action: impl FnOnce(&Storage) -> Result<T, AnalysisReadError>,
    ) -> Result<T, AnalysisReadError> {
        let _action = WorkspaceAction::enter(&self.state)?;
        loop {
            let state = match control {
                Some(control) => control.wait_for_lock(|| self.state.try_read())?,
                None => self.state.read().map_err(err)?,
            };
            Self::checked_workspace(&state, expected)
                .map_err(|_| AnalysisReadError::WorkspaceChanged)?;
            if state.selection.folder.is_none() {
                return action(&state.personal);
            }
            if Self::can_read_cached(&state) {
                let checkout = state.checkout.as_ref().ok_or("Общая база недоступна.")?;
                // Concurrent queries share this generation. The read guard
                // pins its working directory until their SQLite handles close.
                return action(&checkout.storage);
            }
            drop(state);
            let mut state = match control {
                Some(control) => control.wait_for_lock(|| self.state.try_write())?,
                None => self.state.write().map_err(err)?,
            };
            Self::checked_workspace(&state, expected)
                .map_err(|_| AnalysisReadError::WorkspaceChanged)?;
            if !Self::can_read_cached(&state) {
                if let Err(error) = self.latest(&mut state) {
                    if state.available && expected != Some(state.token.as_str()) {
                        return Err(AnalysisReadError::WorkspaceChanged);
                    }
                    return Err(error.into());
                }
            }
        }
    }

    pub fn execute<T>(
        &self,
        workspace_token: Option<&str>,
        access: Access,
        action: impl FnOnce(&Storage) -> Result<T, String>,
    ) -> Result<T, String> {
        self.execute_inner(workspace_token, access, false, action)
    }

    fn execute_reviewed_change<T>(
        &self,
        workspace: Option<&str>,
        generation: Option<u64>,
        action: impl FnOnce(&Storage) -> Result<(T, Option<ReplacementBackup>), String>,
    ) -> Result<T, String> {
        self.execute_prepared(
            workspace,
            Access::Write,
            PartsWrite::Reviewed(generation),
            action,
        )
    }

    // Unlisted commands still cannot write to an active F-32 checkout.
    fn execute_inner<T>(
        &self,
        workspace_token: Option<&str>,
        access: Access,
        allow_parts_write: bool,
        action: impl FnOnce(&Storage) -> Result<T, String>,
    ) -> Result<T, String> {
        let permission = if allow_parts_write {
            PartsWrite::Allowed
        } else {
            PartsWrite::Deny
        };
        self.execute_prepared(workspace_token, access, permission, |store| {
            Ok((action(store)?, None))
        })
    }

    fn execute_prepared<T>(
        &self,
        workspace_token: Option<&str>,
        access: Access,
        parts_write: PartsWrite,
        action: impl FnOnce(&Storage) -> Result<(T, Option<ReplacementBackup>), String>,
    ) -> Result<T, String> {
        if access == Access::CachedRead {
            return self
                .execute_cached_read(workspace_token, None, |store| Ok(action(store)?.0))
                .map_err(Into::into);
        }
        let _action = WorkspaceAction::enter(&self.state)?;
        let mut state = self.state.write().map_err(err)?;
        Self::checked_workspace(&state, workspace_token)?;
        if access != Access::CachedIndex || !Self::can_read_cached(&state) {
            self.latest(&mut state)?;
        }
        if !state.available {
            return Err(state
                .error
                .clone()
                .unwrap_or_else(|| "База недоступна.".into()));
        }
        if state.selection.folder.is_none() {
            if matches!(
                access,
                Access::Write | Access::ManualPeriodWrite | Access::Local
            ) {
                state.personal.ensure_personal_writable()?;
            }
            return action(&state.personal).map(|(value, _)| value);
        }
        if access == Access::PersonalOnly {
            return Err("Восстановление при перезапуске доступно только для личной базы.".into());
        }
        let checkout = state.checkout.as_ref().ok_or("Общая база недоступна.")?;
        if !matches!(access, Access::Write | Access::ManualPeriodWrite) {
            let (result, _) = action(&checkout.storage)?;
            if access == Access::Local {
                state.selection.config = Some(checkout.storage.local_config()?);
                self.save_selection(&state.selection)?;
            }
            return Ok(result);
        }
        if checkout.storage.parts_checkout && access != Access::ManualPeriodWrite {
            match parts_write {
                PartsWrite::Deny => return Err(shared_folder::PARTS_READ_ONLY.into()),
                PartsWrite::Reviewed(generation) => {
                    if generation != Some(checkout.snapshot.generation()) {
                        return Err(
                            "Поколение общей A/B изменилось. Повторите подтверждение.".into()
                        );
                    }
                    let folder = state
                        .selection
                        .folder
                        .as_deref()
                        .ok_or("Общая папка не выбрана.")?;
                    if !state.selection.incremental() && !shared_folder::retention::managed_parts(folder)? {
                        return Err(
                            "Для этой A/B нет проверенной контрольной записи публикации.".into(),
                        );
                    }
                }
                PartsWrite::Allowed | PartsWrite::RenameOrganizations => {}
            }
        }
        let mut candidate = self.fork_for_change(&state, checkout)?;
        candidate.storage.inherit_folder_import(&checkout.storage);
        let (value, reserve) = action(&candidate.storage)?;
        // Only the F-32 manual period route can return a confirmed empty
        // import here. Inserts, replacements and settings writes all advance
        // storage_revision. Recheck the shared base even when discarding a fork.
        if access == Access::ManualPeriodWrite
            && checkout.storage.parts_checkout
            && reserve.is_none()
            && candidate.storage.revision()? == checkout.storage.revision()?
        {
            self.latest(&mut state)?;
            return Ok(value);
        }
        if !checkout.storage.parts_checkout || !matches!(parts_write, PartsWrite::Reviewed(_)) {
            state.selection.config = Some(candidate.storage.local_config()?);
            self.save_selection(&state.selection)?;
        }
        self.publish_candidate_with_reserve(
            &mut state,
            candidate,
            reserve.map(PendingReserve::Replacement),
            ChangeReview {
                replace: matches!(parts_write, PartsWrite::Allowed | PartsWrite::Reviewed(_) | PartsWrite::RenameOrganizations)
                    || access == Access::ManualPeriodWrite,
                remove: matches!(parts_write, PartsWrite::Reviewed(_)),
                period_exchange: access == Access::ManualPeriodWrite,
                // A backed-up organization rename rewrites existing labels
                // in both sources and their diagnostics, not incoming Excel.
                other: matches!(parts_write, PartsWrite::RenameOrganizations),
                quality: matches!(parts_write, PartsWrite::RenameOrganizations),
                // A swap may leave multiple unmatched occurrences of one work.
                // Only this reviewed operation may allocate fresh IDs for them here.
                ambiguous: matches!(parts_write, PartsWrite::RenameOrganizations),
            },
        )?;
        Ok(value)
    }

    /// Apply a reviewed day part only to an already active shared F-32 checkout.
    pub fn apply_shared_day_part(
        &self,
        workspace_token: Option<&str>,
        revision: i64,
        part: &DayPart<'_>,
        confirm_other_source: bool,
    ) -> Result<PartChange, String> {
        if self.uses_isolated()? {
            let workspace = workspace_token.ok_or(ISOLATED_ONLY)?;
            return self.isolated(workspace, |m| {
                m.publish_part(workspace, revision, part, confirm_other_source)?;
                Ok(PartChange::Published)
            });
        }
        let _action = WorkspaceAction::enter(&self.state)?;
        let mut state = self.state.write().map_err(err)?;
        Self::checked_workspace(&state, workspace_token)?;
        self.latest(&mut state)?;
        let checkout = state
            .checkout
            .as_ref()
            .filter(|checkout| state.available && checkout.storage.parts_checkout)
            .ok_or("Для записи частей требуется уже активированная общая база F-32.")?;
        if state.selection.incremental() {
            let (change, plan) = live::stage_change(checkout, |tx| {
                super::read_model::check_revision(tx, revision)?;
                // stage_change rolls back this guarded projection before publication,
                // just like the incremental workbook path. Keep unchanged index rows.
                let change = report_parts::apply_checked_part(
                    tx, part, confirm_other_source, None, None, true,
                    |visit| part.rows.iter().copied().try_for_each(visit),
                )?;
                let approved = (change == PartChange::Published).then_some(ChangeReview {
                    // apply_checked_part has checked matching
                    // file/content and the other-source decision.
                    other: true, replace: true, ..Default::default()
                });
                Ok((change, approved))
            })?;
            if let Some(plan) = plan {
                self.publish_live(&mut state, None, None, ChangeReview::default(), Some(plan))?;
            } else {
                self.latest(&mut state)?;
            }
            return Ok(change);
        }
        let candidate = self.fork_for_change(&state, checkout)?;
        let change = report_parts::apply_day_part(
            &mut candidate.storage.connect()?,
            revision,
            part,
            confirm_other_source,
        )?;
        if change == PartChange::Published {
            self.publish_candidate_with_reserve(&mut state, candidate, None, ChangeReview {
                other: confirm_other_source, ..Default::default()
            })?;
        }
        Ok(change)
    }

    fn fork_for_change(&self, state: &State, checkout: &Checkout) -> Result<Checkout, String> {
        let mut candidate = checkout.fork(&self.cache_dir(state)?)?;
        if state.selection.incremental() {
            live::watch(&candidate.storage)?;
            candidate.storage.publishing_v2_records = true;
        }
        Ok(candidate)
    }

    fn publish_candidate(&self, state: &mut State, candidate: Checkout) -> Result<(), String> {
        self.publish_candidate_with_reserve(state, candidate, None, ChangeReview::default())
    }

    fn publish_live(&self, state: &mut State, fork: Option<&Checkout>, reserve: Option<PendingReserve>,
                    approved: ChangeReview, book: Option<live::Reviewed>) -> Result<(), String> {
        let candidate = fork.or(state.checkout.as_ref()).ok_or("Нет проверенной базы.")?;
        let backup = match &reserve {
            Some(PendingReserve::Replacement(backup)) => Some(backup),
            None => None,
            _ => return Err("Для этой базы запрещена публикация старого формата.".into()),
        };
        let pin = state.selection.highest_digest.as_deref().ok_or("Нет отметки поколения.")?;
        let result = live::publish(candidate, state.selection.highest_generation, pin, backup, approved, book)
            .and_then(|_| self.pull(state).map(|_| ()));
        if let Err(error) = result {
            let message = format!("Запись не подтверждена. Сначала обновите данные, не повторяйте импорт. {error}");
            Self::unavailable(state, message.clone());
            return Err(message);
        }
        Ok(())
    }

    fn publish_candidate_with_reserve(
        &self,
        state: &mut State,
        candidate: Checkout,
        reserve: Option<PendingReserve>,
        approved: ChangeReview,
    ) -> Result<(), String> {
        if state.selection.incremental() {
            return self.publish_live(state, Some(&candidate), reserve, approved, None);
        }
        state.pending = Some(Pending {
            candidate: Some(candidate),
            publication: None,
            reserve,
        });
        if let Err(error) = self.finish_pending(state) {
            Self::unavailable(state, error.clone());
            return Err(format!("Изменения пока не подтверждены общей папкой: {error} Повторите синхронизацию; не повторяйте импорт."));
        }
        Ok(())
    }
    /// Keep the schedule and its verified snapshots local to this installation.
    pub fn scheduled_backup(
        &self,
        workspace_token: Option<&str>,
        enabled: Option<bool>,
    ) -> Result<super::ScheduledBackupStatus, String> {
        let key = {
            let state = self.state.read().map_err(err)?;
            if workspace_token != Some(state.token.as_str()) {
                return Err(
                    "Выбранная база изменилась. Обновите данные и повторите действие.".into(),
                );
            }
            match state.selection.folder.as_ref() {
                Some(folder) => format!(
                    "shared-{:x}",
                    Sha256::digest(folder.to_string_lossy().as_bytes())
                ),
                None => "personal".into(),
            }
        };
        self.execute(workspace_token, Access::Read, |store| {
            store.scheduled_backup(&self.root, &key, enabled)
        })
    }

    fn update_import_workspace(&self, storage: &Storage) -> Result<(), String> {
        let mut sessions = self.sessions.lock().map_err(err)?;
        if storage.parts_checkout {
            sessions.stop()?;
        }
        *sessions = storage.folder_import_cancellation();
        Ok(())
    }

    pub fn close_window(&self, owner: &str) {
        // Cancellation is independent of the data lock: an import may hold that
        // lock while waiting for SQLite or parsing a large workbook.
        if let Ok(sessions) = self.sessions.lock() {
            sessions.close_window(owner);
        }
    }
}
impl Storage {
    fn local_config(&self) -> Result<Config, String> {
        self.config(&self.connect()?)
    }
    fn install_local_config(&self, config: &Config) -> Result<(), String> {
        let mut connection = self.connect()?;
        let tx = connection.transaction().map_err(err)?;
        let config = serde_json::to_string(config).map_err(err)?;
        if super::read_key(&tx, "config")?.as_deref() != Some(&config) {
            super::insert_key(&tx, "config", &config)?;
        }
        tx.commit().map_err(err)
    }
}


use shared_folder::v2::mounted::Mount;
pub use shared_folder::v2::mounted::{IsolatedDecision, IsolatedEdit, IsolatedProfile, IsolatedReview};

const ISOLATED_ONLY: &str =
    "Команда недоступна в изолированной базе. Используйте проверяемую операцию нового формата.";

impl Runtime {
    /// An explicit native grant. Never inferred from a directory, preference or old cache.
    pub fn new_isolated(root: PathBuf, grant: IsolatedProfile, create: bool) -> Result<Self, String> {
        let mount = Mount::new(&root, grant, create)?;
        let scratch = mount.scratch.path();
        let mut rt = Self::with_cache(scratch.join("unused"), scratch.join("runtime"))?;
        let state = rt.state.get_mut().map_err(err)?;
        state.isolated = Some(Mutex::new(mount));
        state.available = false;
        state.error = Some("Изолированная база отключена.".into());
        Ok(rt)
    }

    fn isolated_snapshot(state: &State, slot: &Mutex<Mount>) -> WorkspaceStatus {
        let mount = slot.lock().ok();
        let active = mount.as_ref().filter(|m| m.connected);
        WorkspaceStatus {
            mode: "isolated".into(), personal_database_path: String::new(),
            folder: active.map(|m| m.folder.to_string_lossy().into_owned()),
            generation: active.and_then(|m| m.generation),
            available: active.is_some() && state.available,
            pending: mount.as_ref().is_none_or(|m| m.pending),
            workspace_token: state.token.clone(), error: state.error.clone(),
            report_parts: active.is_some_and(|m| m.generation.is_some()),
            manual_retry_only: false,
            auto_import_blocked: true, daily_source_filters: false, personal_excel: false,
            parts_only: None, parts_restore_available: None, parts_folder_available: None,
            diagnostic_personal_excel: None, diagnostic_personal_switch: None,
            personal_switch_available: None, shared_parts_activation_smoke: None,
            shared_parts_activation_available: None, shared_parts_return_available: None,
            retention_enabled: false, retention_limit: None, retention_warning: None, startup: None,
        }
    }

    fn update_isolated<T>(state: &mut State, action: impl FnOnce(&mut Mount) -> Result<T, String>)
        -> Result<T, String>
    {
        let m = state.isolated.as_mut().ok_or(ISOLATED_ONLY)?.get_mut().map_err(err)?;
        let prior = m.generation;
        let result = action(m);
        if prior != m.generation {
            state.token = token();
        }
        state.available = m.connected && m.error.is_none() && m.generation.is_some();
        state.error.clone_from(&m.error);
        result
    }

    #[cfg(test)]
    pub(in crate::storage) fn probe_mount<T>(&self, f: impl FnOnce(&Mount) -> T) -> T {
        let state = self.state.read().unwrap();
        let slot = state.isolated.as_ref().unwrap().lock().unwrap();
        f(&slot)
    }

    fn uses_isolated(&self) -> Result<bool, String> {
        let _action = WorkspaceAction::enter(&self.state)?;
        Ok(self.state.read().map_err(err)?.isolated.is_some())
    }

    fn isolated<T>(&self, workspace: &str, action: impl FnOnce(&mut Mount) -> Result<T, String>)
        -> Result<T, String>
    {
        let _action = WorkspaceAction::enter(&self.state)?;
        let mut state = self.state.write().map_err(err)?;
        if state.token != workspace {
            return Err("Сеанс изменился. Повторите проверку.".into());
        }
        Self::update_isolated(&mut state, |m| {
            if !m.connected {
                return Err("Изолированная база отключена.".into());
            }
            let result = action(m);
            if result.is_err() {
                m.verify_after_failure();
            }
            result
        })
    }

    pub fn isolated_read(&self, workspace: &str, filter: &super::ReadFilter, allow_stale: bool)
        -> Result<serde_json::Value, String>
    {
        self.isolated(workspace, |m| m.read(filter, allow_stale))
    }

    pub fn isolated_prepare(&self, workspace: &str, edit: IsolatedEdit<'_>) -> Result<IsolatedReview, String> {
        self.isolated(workspace, |m| {
            m.prepare(edit)?;
            m.inspect(workspace)
        })
    }

    pub fn isolated_review(&self, workspace: &str) -> Result<IsolatedReview, String> {
        self.isolated(workspace, |m| m.inspect(workspace))
    }

    pub fn isolated_confirm(&self, workspace: &str, ticket: &str, decision: IsolatedDecision,
        choice: Option<&str>) -> Result<(), String>
    {
        self.isolated(workspace, |m| m.confirm(workspace, ticket, decision, choice))
    }

    pub fn isolated_resume(&self, workspace: &str, ticket: &str) -> Result<(), String> {
        self.isolated(workspace, |m| m.resolve(workspace, ticket, false))
    }

    pub fn isolated_cancel(&self, workspace: &str, ticket: &str) -> Result<(), String> {
        self.isolated(workspace, |m| m.resolve(workspace, ticket, true))
    }
}

#[cfg(test)]
#[path = "tests/shared_runtime_tests.rs"]
pub(in crate::storage) mod tests;

/// The WebView may use only the ordinary, application-managed runtime. A
/// runtime's mode is fixed before sharing it, including while disconnected.
impl Runtime {
    pub fn desktop_route(&self) -> Result<&Self, String> {
        if self.uses_isolated()? {
            return Err(ISOLATED_ONLY.into());
        }
        Ok(self)
    }
}

/// Native-only commands for a server-owned synthetic stand. Neither the
/// enrollment nor file selection is an IPC argument. No generic execute,
/// profile switching or grant method is exposed by this handle.
pub struct IsolatedCommands<'a> {
    runtime: Runtime,
    stand: &'a tempfile::TempDir,
    root: PathBuf,
}

impl<'a> IsolatedCommands<'a> {
    #[cfg(test)]
    pub(in crate::storage) fn test_runtime(&self) -> &Runtime {
        &self.runtime
    }

    pub fn bind(
        stand: &'a tempfile::TempDir,
        grant: IsolatedProfile,
        create: bool,
    ) -> Result<Self, String> {
        let root = fs::canonicalize(stand.path()).map_err(err)?;
        let temp = fs::canonicalize(std::env::temp_dir()).map_err(err)?;
        let profile = root.join(format!("profile-{}", grant.profile));
        let folder = root.join("new");
        if root.parent() != Some(temp.as_path())
            || grant.folder != stand.path().join("new")
            || fs::canonicalize(&folder).map_err(err)? != folder
            || fs::canonicalize(&profile).map_err(err)? != profile
        {
            return Err(ISOLATED_ONLY.into());
        }
        let runtime = Runtime::new_isolated(profile, grant, create)?;
        Ok(Self { runtime, stand, root })
    }

    pub fn connect(&mut self) -> Result<(), String> {
        if self.runtime.status()?.folder.is_some() {
            return Err("Сначала отключите текущий сеанс.".into());
        }
        let folder = self.root.join("new");
        self.runtime.grant(folder.clone())?;
        self.runtime.connect(&folder).map(|_| ())
    }

    pub fn status(&self) -> Result<WorkspaceStatus, String> {
        let mut status = self.runtime.status()?;
        status.folder = None;
        Ok(status)
    }

    pub fn read(&self, session: &str, filter: &super::ReadFilter, stale: bool)
        -> Result<serde_json::Value, String>
    {
        self.runtime.isolated_read(session, filter, stale)
    }

    pub fn sources(&self, session: &str) -> Result<Vec<PartsSource>, String> {
        self.runtime.parts_import_sources(session)
    }

    fn workbook(&self) -> Result<String, String> {
        let path = self.root.join("input.xlsx");
        if fs::canonicalize(self.stand.path()).map_err(err)? != self.root
            || !fs::symlink_metadata(&path).map_err(err)?.is_file()
            || fs::canonicalize(&path).map_err(err)? != path
        {
            return Err(ISOLATED_ONLY.into());
        }
        path.into_os_string().into_string().map_err(|_| ISOLATED_ONLY.into())
    }

    pub fn preview(&mut self, session: &str, options: &PartsWorkbook, source: &str)
        -> Result<PartsImportReview, String>
    {
        self.runtime.preview_parts_import(session, &self.workbook()?, options, source)
    }

    pub fn review(&self, session: &str) -> Result<IsolatedReview, String> {
        self.runtime.isolated_review(session)
    }

    pub fn confirm(&mut self, session: &str, ticket: &str, decision: IsolatedDecision, source: &str)
        -> Result<(), String>
    {
        if !self.status()?.available {
            return Err("Проверьте сохранённую операцию.".into());
        }
        self.runtime.isolated_confirm(session, ticket, decision, Some(source))
    }

    pub fn apply(&mut self, session: &str, options: &PartsWorkbook, source: &str,
        token: &str, flags: &PartsImportConfirmation) -> Result<PartsImportReview, String>
    {
        if !self.review(session)?.approved {
            return Err("Сначала подтвердите выбранный источник.".into());
        }
        self.runtime.apply_parts_import(session, &self.workbook()?, options, source, token, flags)
    }

    pub fn cancel(&mut self, session: &str, ticket: &str) -> Result<(), String> {
        self.runtime.isolated_cancel(session, ticket)
    }

    pub fn recover(&mut self, session: &str, ticket: &str) -> Result<(), String> {
        let status = self.status()?;
        if status.available || !status.pending {
            return Err("Нет прерванной операции.".into());
        }
        self.runtime.isolated(session, |m| m.recover_workbook(session, ticket))
    }

    pub fn sync(&mut self, session: &str) -> Result<(), String> {
        let status = self.runtime.status()?;
        if status.workspace_token != session || status.folder.is_none() || status.pending {
            return Err(ISOLATED_ONLY.into());
        }
        self.runtime.sync().map(|_| ())
    }

    pub fn disconnect(&mut self, session: &str) -> Result<(), String> {
        self.runtime.disconnect(Some(session)).map(|_| ())
    }
}

// Only a local, disposable GitHub Windows runner may address the fixture over
// SMB. Neither a UNC host nor the share name is an argument from the WebView.
#[cfg(feature = "ci-webview2")]
pub fn diagnostic_share(root: &Path) -> Result<PathBuf, String> {
    let temp = fs::canonicalize(std::env::temp_dir()).map_err(err)?;
    let label = root.file_name().and_then(|x| x.to_str()).ok_or(ISOLATED_ONLY)?;
    let suffix = label.strip_prefix("analiz-db15-").ok_or(ISOLATED_ONLY)?;
    let home = std::env::var_os("ANALIZ_SMOKE_DATA_ROOT").ok_or(ISOLATED_ONLY)?;
    if !cfg!(windows) || root.parent() != Some(temp.as_path())
        || suffix.len() < 6 || !suffix.bytes().all(|c| c.is_ascii_alphanumeric())
        || fs::canonicalize(home).map_err(err)?.parent() != Some(root)
        || std::env::var("ANALIZ_GENERATION_SMB").as_deref() != Ok("loopback")
        || std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || std::env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
        || std::env::var("GITHUB_REPOSITORY").as_deref() != Ok("v2029944-ui/analiz")
    {
        return Err(ISOLATED_ONLY.into());
    }
    Ok(PathBuf::from(format!(r"\\localhost\{label}\new")))
}

#[cfg(feature = "ci-webview2")]
impl Runtime {
    pub fn diagnostic_snapshot(&self, session: &str) -> Result<serde_json::Value, String> {
        self.isolated(session, |mount| mount.diagnostic_snapshot())
    }

    pub fn diagnostic_recover(&self, session: &str, ticket: &str) -> Result<(), String> {
        self.isolated(session, |mount| mount.recover_workbook(session, ticket))
    }
}
