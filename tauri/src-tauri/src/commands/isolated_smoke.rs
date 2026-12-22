//! Installed diagnostic only. The native launcher selects a synthetic profile.
//! No IPC can create a grant, change a role, choose a path or activate a store.
use crate::storage::shared_runtime::{IsolatedDecision, IsolatedProfile, Runtime, WorkspaceStatus};
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}, sync::Mutex};
use tauri::Manager;

const INVALID: &str = "Недействительный тестовый профиль или сеанс общей базы.";

pub(crate) struct Stand {
    root: PathBuf,
    folder: PathBuf,
    writable: bool,
    gate: Mutex<()>,
}

fn profile(root: &Path) -> Result<(PathBuf, u64, bool), String> {
    let temp = fs::canonicalize(std::env::temp_dir()).map_err(|_| INVALID)?;
    let dir = fs::canonicalize(root).map_err(|_| INVALID)?;
    let parent = dir.parent().ok_or(INVALID)?;
    let leaf = parent.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
    let nonce = leaf.strip_prefix("analiz-db15-").ok_or(INVALID)?;
    if parent.parent() != Some(&temp) || nonce.len() < 6
        || !nonce.bytes().all(|x| x.is_ascii_alphanumeric())
        || fs::symlink_metadata(root).map_err(|_| INVALID)?.file_type().is_symlink()
    {
        return Err(INVALID.into());
    }
    let (id, writable) = match dir.file_name().and_then(|s| s.to_str()) {
        Some("writer") => (101, true),
        Some("reader") => (102, false),
        Some("peer") => (103, true),
        _ => return Err(INVALID.into()),
    };
    Ok((parent.to_owned(), id, writable))
}

pub(crate) fn launch(root: Option<&Path>, parts: bool) -> Result<Option<(Runtime, Stand)>, String> {
    let Some(pin) = std::env::var_os("ANALIZ_GENERATION_PIN") else { return Ok(None); };
    let home = root.filter(|_| parts).ok_or(INVALID)?;
    let (base, id, writable) = profile(home)?;
    let local = fs::canonicalize(home).map_err(|_| INVALID)?.join("client");
    let new = !local.try_exists().map_err(|_| INVALID)?;
    if new {
        fs::create_dir(&local).map_err(|_| INVALID)?;
    }
    if fs::canonicalize(&local).map_err(|_| INVALID)? != local {
        return Err(INVALID.into());
    }
    // Only the transport directory is shared. Profiles and the source book
    // are siblings, and the database is never the UNC share root.
    let network = std::env::var_os("ANALIZ_GENERATION_SMB").is_some();
    let mut folder = if network { base.join("transport") } else { base.clone() }.join("new");
    if fs::canonicalize(&folder).map_err(|_| INVALID)? != folder {
        return Err(INVALID.into());
    }
    if network {
        folder = crate::storage::shared_runtime::diagnostic_share(&base)?;
    }
    let grant = IsolatedProfile {
        folder: folder.clone(), database: [51; 16], epoch: 12,
        initial: pin.into_string().map_err(|_| INVALID)?, profile: id, principal: id + 10,
        policy_revision: 1, writable,
    };
    let rt = Runtime::new_isolated(local, grant, new)?;
    rt.grant(folder.clone())?;
    if let Err(error) = rt.connect(&folder) {
        // A held intent must remain reachable for exact cancellation or ACK recovery.
        let status = rt.status()?;
        if status.generation.is_none() || status.folder.is_none() {
            return Err(error);
        }
    }
    Ok(Some((rt, Stand { root: base, folder, writable, gate: Mutex::new(()) })))
}

impl Stand {
    pub(crate) fn session<'s>(&'s self, rt: &Runtime, token: &str) -> Result<std::sync::MutexGuard<'s, ()>, String> {
        let guard = self.gate.try_lock().map_err(|_| "Дождитесь завершения операции.")?;
        if rt.status()?.workspace_token != token { return Err(INVALID.into()); }
        Ok(guard)
    }

    pub(crate) fn status(&self, rt: &Runtime) -> Result<WorkspaceStatus, String> {
        let mut status = rt.status()?;
        if status.mode != "isolated" { return Err(INVALID.into()); }
        status.folder = None;
        Ok(status)
    }

    pub(crate) fn connect(&self, rt: &Runtime, token: &str, folder: &str) -> Result<WorkspaceStatus, String> {
        let _guard = self.session(rt, token)?;
        if folder != "fixture" || rt.status()?.folder.is_some() { return Err(INVALID.into()); }
        rt.grant(self.folder.clone())?;
        rt.connect(&self.folder)?;
        self.status(rt)
    }

    pub(crate) fn sync(&self, rt: &Runtime, token: &str) -> Result<WorkspaceStatus, String> {
        let _guard = self.session(rt, token)?;
        if rt.status()?.pending { return Err("Сначала завершите проверку файла.".into()); }
        rt.sync()?;
        self.status(rt)
    }

    pub(crate) fn book(&self, source: &str) -> Result<String, String> {
        let path = self.root.join("input.xlsx");
        if !self.writable || source != "input.xlsx"
            || !fs::symlink_metadata(&path).map_err(|_| INVALID)?.is_file()
            || fs::canonicalize(&path).map_err(|_| INVALID)? != path
        { return Err(INVALID.into()); }
        path.into_os_string().into_string().map_err(|_| INVALID.into())
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    replace: bool,
    other: bool,
    quality: bool,
    ambiguous: bool,
    remove: bool,
}

#[tauri::command]
pub async fn smoke_generation(
    app: tauri::AppHandle,
    action: String,
    workspace_token: String,
    ticket: Option<String>,
    source_id: Option<String>,
    decision: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let stand = app.try_state::<Stand>().ok_or(INVALID)?;
        let rt = app.state::<Runtime>();
        let session = workspace_token.as_str();
        let _guard = stand.session(&rt, session)?;
        let status = rt.status()?;
        if action == "state" && ticket.is_none() && source_id.is_none() && decision.is_none() {
            let pending = if status.pending {
                let p = rt.isolated_review(session)?;
                let required = p.required;
                json!({"ticket":p.ticket, "approved":p.approved, "selected":p.selected,
                    "subject":p.subject, "required":{"replace":required.replace, "other":required.other,
                    "ambiguous":required.ambiguous, "remove":required.remove, "quality":required.quality}})
            } else { Value::Null };
            let connected = status.folder.is_some();
            let mut state = if connected {
                rt.diagnostic_snapshot(session)?
            } else {
                json!({"day":null,"next":null,"counts":null})
            };
            state["writable"] = json!(stand.writable);
            state["connected"] = json!(connected);
            state["pending"] = pending;
            return Ok(state);
        }
        if !status.pending || !stand.writable { return Err(INVALID.to_owned()); }
        let key = ticket.as_deref().ok_or(INVALID)?;
        match action.as_str() {
            "confirm" if status.available => {
                let choice = source_id.as_deref().ok_or(INVALID)?;
                let d: Decision = serde_json::from_value(decision.ok_or(INVALID)?).map_err(|_| INVALID)?;
                let p = rt.isolated_review(session)?;
                if p.approved || p.selected.as_deref()!=Some(choice) || d.remove {
                    return Err(INVALID.to_owned());
                }
                rt.isolated_confirm(session, key, IsolatedDecision {
                    replace: d.replace, other: d.other, quality: d.quality,
                    ambiguous: d.ambiguous, remove: false,
                }, Some(choice))?;
            }
            "cancel" if source_id.is_none() && decision.is_none() => rt.isolated_cancel(session, key)?,
            "recover" if !status.available && source_id.is_none() && decision.is_none() =>
                rt.diagnostic_recover(session, key)?,
            _ => return Err(INVALID.to_owned()),
        }
        Ok(Value::Null)
    }).await.map_err(|e| e.to_string())?
}
