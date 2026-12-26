//! Local designer session. All paths and approvals are server-side. A change
//! of workspace or revision invalidates the file list and the pending review.
use super::{
    database::{local_parent, INCOMPATIBLE, STALE}, digest, err,
    exchange::{Client, Grant, Outcome}, workbook::{self, HeaderSample},
    report_csv::PreparedCsv, AnalysisOptions, Approvals, Binding, Edit, Preview, Query, ReportAnalysis,
    ReportSheet, Result, Snapshot, Stamp, Summary,
};
use crate::storage::{check_local_cache, shared_folder::open_regular};
use serde::{Deserialize, Serialize};
use std::{fs::{self, File}, path::{Path, PathBuf}};

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ManagedRequest {
    Catalog {},
    Create { divisions: [String; 4] },
    Edit { stamp: Stamp, edit: Edit },
    Summary { stamp: Stamp, query: Query },
    Analyze { stamp: Stamp, query: Query, options: AnalysisOptions },
    VerifyOutput { stamp: Stamp },
    ChooseCsv { stamp: Stamp, sheet: Box<ReportSheet> },
    SaveCsv { stamp: Stamp, ticket: String },
    Choose { stamp: Stamp, folder: bool },
    Inspect { stamp: Stamp, selection: String, index: usize, sheet: Option<String>, header: u32 },
    Preview { stamp: Stamp, selection: String, index: usize, binding: Binding },
    Apply { stamp: Stamp, review: String, approvals: Approvals },
    Dismiss { selection: String },
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ManagedReply {
    Catalog { state: Option<Snapshot>, scope: Option<String>, notice: Option<String> },
    Summary { summary: Summary },
    Analysis { data: Box<ReportAnalysis> },
    Current { stamp: Stamp },
    Destination { ticket: String },
    Saved {},
    Files { selection: String, files: Vec<String> },
    Sample { sample: HeaderSample },
    Review { review: String, preview: Preview },
    Cancelled {},
}

const CHOOSE_AGAIN: &str = "Выберите книгу или папку ещё раз.";
const NO_CATALOG: &str = "Сначала создайте отдельную базу конструктора.";
const MAX_FILES: usize = 1000;

struct Picked {
    actor: String,
    stamp: Stamp,
    selection: String,
    files: Vec<PathBuf>,
    pending: Option<(String, usize, Preview)>,
}

fn xlsx(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("xlsx"))
        && path.file_name().and_then(|n| n.to_str()).is_some_and(|s| !s.starts_with("~$"))
}

fn source_files(path: &Path, folder: bool) -> Result<Vec<PathBuf>> {
    let mut items = Vec::new();
    if folder {
        local_parent(&path.join("probe"))?;
        let directory = fs::canonicalize(path).map_err(|_| CHOOSE_AGAIN)?;
        for item in fs::read_dir(&directory).map_err(|_| CHOOSE_AGAIN)? {
            let file = item.map_err(|_| CHOOSE_AGAIN)?;
            if !file.file_type().map_err(|_| CHOOSE_AGAIN)?.is_file() || !xlsx(&file.path()) {
                continue;
            }
            if items.len() == MAX_FILES {
                return Err("В папке больше 1000 книг. Выберите одну книгу.".into());
            }
            items.push(file.path());
        }
        items.sort();
    } else {
        let parent = local_parent(path)?;
        if !xlsx(path) { return Err("Нужна книга XLSX.".into()); }
        let directory = fs::canonicalize(parent).map_err(|_| CHOOSE_AGAIN)?;
        items.push(directory.join(path.file_name().ok_or(CHOOSE_AGAIN)?));
    }
    if items.is_empty() { return Err("В папке нет книг XLSX.".into()); }
    Ok(items)
}

impl Picked {
    fn file(&self, index: usize) -> Result<File> {
        let path = self.files.get(index).ok_or(CHOOSE_AGAIN)?;
        local_parent(path)?;
        let file = open_regular(path).map_err(|_| CHOOSE_AGAIN)?;
        #[cfg(windows)]
        if !crate::storage::has_single_local_link(&file).map_err(err)? {
            return Err(CHOOSE_AGAIN.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if file.metadata().map_err(err)?.nlink() != 1 { return Err(CHOOSE_AGAIN.into()); }
        }
        Ok(file)
    }
}

fn check_profile(root: &Path) -> Result<()> {
    local_parent(&root.join("profile"))?;
    check_local_cache(root)
}

fn scope(root: &Path, state: &Snapshot) -> Result<String> {
    let mut bytes = b"analiz/managed/personal/1\0".to_vec();
    #[cfg(windows)]
    for word in crate::storage::report_preset_scope::physical_id(root, true).ok_or(INCOMPATIBLE)? {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::metadata(root).map_err(err)?;
        bytes.extend_from_slice(&meta.dev().to_le_bytes());
        bytes.extend_from_slice(&meta.ino().to_le_bytes());
    }
    bytes.extend_from_slice(state.stamp.database.as_bytes());
    bytes.extend_from_slice(state.stamp.epoch.as_bytes());
    Ok(digest(&bytes))
}

pub struct Session {
    root: PathBuf,
    choice: Option<Picked>,
    export: Option<PreparedCsv>,
}

impl Session {
    // Supplied by desktop setup, never from the webview.
    pub fn new(root: PathBuf) -> Self {
        Self { root, choice: None, export: None }
    }

    fn reply(&self, state: Snapshot, outcome: Outcome) -> Result<ManagedReply> {
        let notice = match outcome {
            Outcome::None => None,
            Outcome::Published => Some("Предыдущая запись подтверждена. Данные обновлены.".into()),
            Outcome::NotPublished => Some("Предыдущая запись не применена. Повторите проверку.".into()),
        };
        Ok(ManagedReply::Catalog {
            scope: Some(scope(&self.root, &state)?), state: Some(state), notice,
        })
    }

    fn create(&mut self, names: [String; 4]) -> Result<ManagedReply> {
        if fs::symlink_metadata(&self.root).is_ok() {
            return Err("Хранилище уже существует. Замена базы запрещена.".into());
        }
        let parent = local_parent(&self.root)?;
        check_local_cache(parent)?;
        let temporary = tempfile::tempdir_in(parent).map_err(err)?;
        let store = temporary.path().join("store");
        let cache = temporary.path().join("cache");
        fs::create_dir(&store).map_err(err)?;
        fs::create_dir(&cache).map_err(err)?;
        let client = Client::create(&store, &cache.join("projection.sqlite3"), names)?;
        let state = client.snapshot()?;
        drop(client);
        fs::rename(temporary.path(), &self.root).map_err(err)?;
        let _ = temporary.keep();
        self.reply(state, Outcome::None)
    }

    fn open(&self) -> Result<Client> {
        check_profile(&self.root)?;
        let cache = self.root.join("cache/projection.sqlite3");
        Client::open(&self.root.join("store"), &cache, Grant::Editor)
    }

    pub fn require_choice(&self, stamp: &Stamp) -> Result<()> {
        let client = self.open()?;
        client.snapshot()?.stamp.check(stamp)?;
        client.require_import()
    }

    pub fn require_output(&self, stamp: &Stamp) -> Result<()> {
        let client = self.open()?;
        let _guard = client.guard_output(stamp)?;
        Ok(())
    }

    fn files(&mut self, token: &str) -> Result<&mut Picked> {
        self.choice.as_mut().filter(|p| p.selection == token).ok_or_else(|| CHOOSE_AGAIN.into())
    }

    pub fn call(&mut self, actor: &str, request: ManagedRequest, chosen: Option<PathBuf>) -> Result<ManagedReply> {
        use ManagedReply as Reply;
        use ManagedRequest as Request;
        if self.choice.as_ref().is_some_and(|p| p.actor != actor) {
            self.choice = None;
        }
        if self.export.as_ref().is_some_and(|e| e.actor != actor)
            || matches!(&request, Request::ChooseCsv { .. }) {
            self.export = None;
        }
        if actor.is_empty() { return Err(STALE.into()); }
        // A matching ticket authorizes one attempt, even if opening the
        // catalog or checking its revision fails before the write.
        let output = if let Request::SaveCsv { ticket, .. } = &request {
            self.export.take_if(|pending| pending.ticket == *ticket)
        } else { None };
        let stamp = match &request {
            Request::Catalog {} if !self.root.try_exists().map_err(err)? => {
                self.choice = None;
                return Ok(Reply::Catalog { state: None, scope: None, notice: None });
            }
            Request::Create { divisions } => return self.create(divisions.clone()),
            Request::Dismiss { selection } => {
                if self.export.as_ref().is_some_and(|e| e.ticket == *selection) { self.export = None; }
                if self.choice.as_ref().is_some_and(|p| p.selection == *selection) { self.choice = None; }
                return Ok(Reply::Cancelled {});
            }
            Request::Catalog {} => None,
            Request::Edit { stamp, .. } | Request::Summary { stamp, .. } | Request::Choose { stamp, .. }
            | Request::Analyze { stamp, .. } | Request::VerifyOutput { stamp }
            | Request::ChooseCsv { stamp, .. } | Request::SaveCsv { stamp, .. }
            | Request::Inspect { stamp, .. } | Request::Preview { stamp, .. } | Request::Apply { stamp, .. } => Some(stamp),
        };
        if !self.root.try_exists().map_err(err)? { return Err(NO_CATALOG.into()); }
        let mut client = self.open()?;
        let current = client.snapshot()?;
        if self.choice.as_ref().is_some_and(|p| p.stamp != current.stamp) { self.choice = None; }
        if self.export.as_ref().is_some_and(|e| e.stamp != current.stamp) { self.export = None; }
        if let Some(expected) = stamp { current.stamp.check(expected)?; }
        let area = self.root.join("cache");
        match request {
            Request::Catalog {} => {
                let update = client.sync()?;
                if update.state.stamp != current.stamp { self.choice = None; }
                self.reply(update.state, update.outcome)
            }
            Request::Summary { stamp, query } => Ok(Reply::Summary { summary: client.summary(&stamp, &query)? }),
            Request::Analyze { stamp, query, options } => {
                let data = client.analyze(&stamp, &query, &options)?;
                Ok(Reply::Analysis { data: Box::new(data) })
            }
            Request::VerifyOutput { stamp } => {
                let _guard = client.guard_output(&stamp)?;
                Ok(Reply::Current { stamp })
            }
            Request::ChooseCsv { stamp, sheet } => {
                let Some(path) = chosen else { return Ok(Reply::Cancelled {}) };
                let prepared = PreparedCsv::prepare(&client, &self.root, &path, actor, stamp, &sheet)?;
                let ticket = prepared.ticket.clone();
                self.export = Some(prepared);
                Ok(Reply::Destination { ticket })
            }
            Request::SaveCsv { stamp, .. } => {
                let prepared = output.filter(|e| e.stamp == stamp)
                    .ok_or("Сохранение больше не подтверждено. Выберите новый файл.")?;
                prepared.publish(&client, &self.root)?;
                Ok(Reply::Saved {})
            }
            Request::Edit { stamp, edit } => {
                let update = client.edit(&stamp, edit)?;
                self.choice = None;
                self.reply(update.state, Outcome::None)
            }
            Request::Choose { stamp, folder } => {
                self.choice = None;
                let Some(path) = chosen else { return Ok(Reply::Cancelled {}) };
                let files = source_files(&path, folder)?;
                let names = files.iter().map(|p| p.file_name().and_then(|name| name.to_str())
                    .map(String::from).ok_or(CHOOSE_AGAIN)).collect::<std::result::Result<Vec<_>,_>>()?;
                let selection = client.ticket()?;
                self.choice = Some(Picked {
                    actor: actor.to_owned(), stamp, selection: selection.clone(), files, pending: None,
                });
                Ok(Reply::Files { selection, files: names })
            }
            Request::Inspect { selection, index, sheet, header, .. } => {
                let choice = self.files(&selection)?;
                choice.pending = None;
                let sample = workbook::headers(&choice.file(index)?, &area, sheet.as_deref(), header)?;
                Ok(Reply::Sample { sample })
            }
            Request::Preview { stamp, selection, index, binding } => {
                let choice = self.files(&selection)?;
                choice.pending = None;
                let preview = client.preview(&stamp, binding, &choice.file(index)?, &area)?;
                let review = client.ticket()?;
                choice.pending = Some((review.clone(), index, preview.clone()));
                Ok(Reply::Review { review, preview })
            }
            Request::Apply { review, approvals, .. } => {
                let choice = self.choice.as_mut().ok_or(CHOOSE_AGAIN)?;
                let (_, index, proof) = choice.pending.take()
                    .filter(|(ticket,_,_)| *ticket == review).ok_or(CHOOSE_AGAIN)?;
                let applied = client.apply(&proof, approvals, &choice.file(index)?, &area)?;
                self.choice = None;
                self.reply(applied.state, Outcome::None)
            }
            Request::Dismiss { .. } | Request::Create { .. } => Err(STALE.into()),
        }
    }
}
