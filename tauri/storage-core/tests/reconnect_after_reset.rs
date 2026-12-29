//! Start the normal Preview A/B runtime with synthetic user directories only.
use analiz_storage_core::storage::{
    shared_runtime::{Access, Runtime, WorkspaceStatus},
    AppRestoreLock, Storage,
};
use std::{fs, path::{Path, PathBuf}};

fn unique_child(parent: &Path, prefix: &str) -> PathBuf {
    let mut matches = fs::read_dir(parent).unwrap().map(Result::unwrap)
        .filter(|entry| entry.file_type().unwrap().is_dir() && entry.file_name().to_string_lossy().starts_with(prefix));
    let path = matches.next().unwrap().path();
    assert!(matches.next().is_none());
    path
}

fn source_name(file: &Path, id: &str) -> String {
    let db = rusqlite::Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    db.query_row("SELECT name FROM report_data_sources WHERE id=?1", [id], |row| row.get(0)).unwrap()
}

fn launch(personal: &Path, local: &Path) -> (AppRestoreLock, Runtime) {
    let (lease, _) = AppRestoreLock::acquire_for_parts_startup(personal).unwrap();
    let runtime = Runtime::with_startup_progress(
        personal.to_owned(), local.to_owned(), &lease, &|_| {},
    ).unwrap();
    (lease, runtime)
}

fn create(runtime: &Runtime, folder: &Path) -> Result<WorkspaceStatus, String> {
    runtime.grant_folder(folder.to_owned(), true)?;
    runtime.desktop_route()?.connect_with_recovery(folder, |_| panic!("unexpected cache repair"))
}

fn require_created(runtime: &Runtime, folder: &Path) -> WorkspaceStatus {
    assert!(runtime.confirm_empty_folder(folder, |_| true).unwrap());
    let status = runtime.desktop_route().unwrap().connect_with_recovery(
        folder, |_| panic!("unexpected cache repair"),
    ).unwrap();
    assert!(status.available && status.report_parts && !status.pending);
    status
}

fn emptied_share(folder: &Path) {
    // Keep the entire previous share intact so a recovery check can reopen it.
    fs::rename(folder, folder.with_file_name("retained")).unwrap();
    fs::create_dir(folder).unwrap();
}

#[test]
fn erased_share_is_not_replaced_by_an_ordinary_reconnect() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let (personal, local, team) = (dir.join("personal"), dir.join("local"), dir.join("team"));
    fs::create_dir(&team).unwrap();
    {
        let (_lease, app) = launch(&personal, &local);
        require_created(&app, &team);
    }
    emptied_share(&team);
    {
        let (_lease, app) = launch(&personal, &local);
        let s = app.status().unwrap();
        assert_eq!(fs::read_dir(&team).unwrap().count(), 0);
        assert!(s.error.as_deref().unwrap().contains("папка пуста"));
        assert!(!s.available && !s.pending);
        assert!(!app.sync().unwrap().available);
        let s = app.status().unwrap();
        assert!(create(&app, &team).is_err());
        assert!(!app.confirm_empty_folder(&team, |message| {
            assert!(message.contains("Сбросить прежнюю привязку"));
            assert!(message.contains("резерв"));
            false
        }).unwrap());
        assert!(app.connect(&team).is_err());
        let p = app.disconnect(Some(&s.workspace_token)).unwrap();
        assert!(p.available && p.folder.is_none());
        assert!(create(&app, &team).is_err());
        let other = dir.join("other");
        fs::create_dir(&other).unwrap();
        require_created(&app, &other);
    }
    let (_lease, clean) = launch(&personal, &dir.join("fresh-local"));
    assert_eq!(fs::read_dir(&team).unwrap().count(), 0);
    require_created(&clean, &team);
}

#[test]
fn intentional_reset_then_cleared_folder_can_be_used_again() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let (personal, local, team) = (dir.join("personal"), dir.join("local"), dir.join("team"));
    fs::create_dir(&team).unwrap();
    let old_id = {
        let (_lease, app) = launch(&personal, &local);
        let active = require_created(&app, &team);
        let old_id = app.parts_import_sources(&active.workspace_token).unwrap()[0].id.clone();
        app.rename_parts_source(&active.workspace_token, active.generation.unwrap(), &old_id, "Объект 1").unwrap();
        let active = app.status().unwrap();
        let request = app.preview_reset(&active.workspace_token).unwrap();
        app.grant(team.clone()).unwrap();
        let status = app.reset_shared(&active.workspace_token, &request).unwrap();
        assert!(app.connect(&team).is_err(), "a pre-reset picker grant survived");
        assert!(status.available && status.report_parts && !status.pending);
        assert!(status.generation > active.generation);
        assert_eq!(status.folder, active.folder);
        assert_eq!(app.parts_import_sources(&status.workspace_token).unwrap()[0].id, old_id);
        old_id
    };
    let cache = unique_child(&local.join("shared-cache"), "");
    let original = fs::read(cache.join("workspace.json")).unwrap();
    let backup = unique_child(&local.join("f32-reset-backups"), "");
    let receipt = fs::read(backup.join("generation.json")).unwrap();
    emptied_share(&team);
    let new = {
        let (_lease, app) = launch(&personal, &local);
        let missing = app.status().unwrap();
        assert_eq!(fs::read_dir(&team).unwrap().count(), 0);
        let new = require_created(&app, &team);
        assert!(app.sync().unwrap().available);
        assert!(app.connect(&team).is_err());
        assert!(app.disconnect(Some(&missing.workspace_token)).is_err());
        assert_ne!(app.parts_import_sources(&new.workspace_token).unwrap()[0].id, old_id);
        new
    };
    let archive = unique_child(&cache, "preserved-ab-");
    assert_eq!(fs::read(archive.join("workspace.json")).unwrap(), original);
    assert_ne!(fs::read(cache.join("workspace.json")).unwrap(), original);
    assert_eq!(source_name(&archive.join("original/reports.sqlite3"), &old_id), "Объект 1");
    assert_eq!(source_name(&backup.join("before-reset.sqlite3"), &old_id), "Объект 1");
    assert_eq!(fs::read(backup.join("generation.json")).unwrap(), receipt);
    let (_lease, app) = launch(&personal, &local);
    let reopened = app.status().unwrap();
    assert!(reopened.available && !reopened.pending);
    assert_eq!(reopened.folder, new.folder);
    assert_eq!(reopened.generation, new.generation);
    let (_peer_lease, peer) = launch(&dir.join("p2"), &dir.join("l2"));
    peer.grant(team.clone()).unwrap();
    let received = peer.connect(&team).unwrap();
    assert_eq!(received.generation, new.generation);
    assert!(received.available && !received.pending);
}

#[test]
fn lost_files_before_reset_need_consent_even_on_the_same_session() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let team = dir.join("team");
    fs::create_dir(&team).unwrap();
    let (_lease, app) = launch(&dir.join("personal"), &dir.join("local"));
    let active = require_created(&app, &team);
    app.execute(Some(&active.workspace_token), Access::Read, Storage::revision).unwrap();
    emptied_share(&team);
    assert!(app.preview_reset(&active.workspace_token).unwrap_err().contains("папка пуста"));
    assert_eq!(fs::read_dir(&team).unwrap().count(), 0);
    let new = require_created(&app, &team);
    assert_ne!(new.workspace_token, active.workspace_token);
    assert_eq!(new.folder, active.folder);
}

#[test]
fn sync_explains_an_emptied_folder_without_reusing_the_stale_token() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let team = dir.join("team");
    fs::create_dir(&team).unwrap();
    let (_lease, app) = launch(&dir.join("personal"), &dir.join("local"));
    let active = require_created(&app, &team);
    emptied_share(&team);
    let lost = app.sync().unwrap();
    assert!(!lost.available && lost.error.as_deref().unwrap().contains("папка пуста"));
    assert_ne!(lost.workspace_token, active.workspace_token);
    assert!(app.preview_reset(&active.workspace_token).is_err());
    assert_eq!(fs::read_dir(&team).unwrap().count(), 0);
    assert!(require_created(&app, &team).available);
}

#[test]
fn disconnecting_during_the_prompt_invalidates_it_and_keeps_personal_data() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let team = dir.join("team");
    fs::create_dir(&team).unwrap();
    let (lease, app) = launch(&dir.join("personal"), &dir.join("local"));
    let private = app.status().unwrap();
    let token = &private.workspace_token;
    let source = app.personal_excel_sources(&lease, token).unwrap()[0].id.clone();
    let revision = app.execute(Some(token), Access::PersonalOnly, Storage::revision).unwrap();
    app.rename_personal_parts_source(&lease, token, revision, &source, "Личный объект", |_| Ok(())).unwrap();
    let saved = app.execute(Some(token), Access::PersonalOnly, Storage::revision).unwrap();
    let active = require_created(&app, &team);
    emptied_share(&team);
    assert!(app.confirm_empty_folder(&team, |_| {
        assert_eq!(app.disconnect(Some(&active.workspace_token)).unwrap().mode, "personal");
        true
    }).is_err());
    assert!(app.connect(&team).is_err());
    assert_eq!(fs::read_dir(&team).unwrap().count(), 0);
    let new = require_created(&app, &team);
    let personal = app.disconnect(Some(&new.workspace_token)).unwrap();
    assert_eq!(personal.personal_database_path, private.personal_database_path);
    let token = &personal.workspace_token;
    assert_eq!(app.execute(Some(token), Access::PersonalOnly, Storage::revision).unwrap(), saved);
    let sources = app.personal_excel_sources(&lease, token).unwrap();
    assert_eq!(sources[0].id, source);
    assert_eq!(sources[0].name, "Личный объект");
}

#[test]
fn an_unrelated_or_unverified_cache_is_not_a_license_to_create() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let (personal, local, team) = (dir.join("personal"), dir.join("local"), dir.join("team"));
    fs::create_dir(&team).unwrap();
    {
        let (_lease, app) = launch(&personal, &local);
        let active = require_created(&app, &team);
        app.disconnect(Some(&active.workspace_token)).unwrap();
    }
    let cache = unique_child(&local.join("shared-cache"), "");
    let binding = cache.join("workspace.json");
    let original = fs::read(&binding).unwrap();
    emptied_share(&team);
    let (_lease, app) = launch(&personal, &local);
    fs::rename(&binding, dir.join("binding")).unwrap();
    assert!(app.confirm_empty_folder(&team, |_| panic!("orphan copy")).is_err());
    let mut stale: serde_json::Value = serde_json::from_slice(&original).unwrap();
    stale["highest_digest"] = format!("p9:{}", "0".repeat(64)).into();
    fs::write(&binding, serde_json::to_vec(&stale).unwrap()).unwrap();
    assert!(app.confirm_empty_folder(&team, |_| panic!("mismatched copy")).is_err());
    assert!(app.connect(&team).is_err());
    assert_eq!(fs::read_dir(&team).unwrap().count(), 0);
    assert!(cache.join("local-parts-v9/reports.sqlite3").is_file());
    assert_eq!(app.status().unwrap().mode, "personal");
}

#[test]
fn changes_during_or_after_consent_do_not_replace_the_share() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let (personal, local, team) = (dir.join("personal"), dir.join("local"), dir.join("team"));
    fs::create_dir(&team).unwrap();
    {
        let (_lease, app) = launch(&personal, &local);
        require_created(&app, &team);
    }
    let cache = unique_child(&local.join("shared-cache"), "");
    let original = fs::read(cache.join("workspace.json")).unwrap();
    emptied_share(&team);
    let (_lease, app) = launch(&personal, &local);
    let stray = team.join("other-file");
    assert!(app.confirm_empty_folder(&team, |_| {
        fs::write(&stray, b"unrelated").unwrap();
        true
    }).is_err());
    assert!(app.connect(&team).is_err());
    assert_eq!(fs::read(&stray).unwrap(), b"unrelated");
    fs::rename(&stray, dir.join("other-file")).unwrap();
    assert!(app.confirm_empty_folder(&team, |_| true).unwrap());
    let (_peer_lease, peer) = launch(&dir.join("p2"), &dir.join("l2"));
    let other = require_created(&peer, &team);
    assert!(app.connect(&team).is_err());
    assert!(peer.sync().unwrap().available);
    assert_eq!(peer.status().unwrap().generation, other.generation);
    assert_eq!(fs::read(cache.join("workspace.json")).unwrap(), original);
    fs::rename(&team, dir.join("other-team")).unwrap();
    fs::create_dir(&team).unwrap();
    assert!(app.connect(&team).is_err(), "a stale grant was replayed");
    assert_eq!(fs::read_dir(&team).unwrap().count(), 0);
    fs::rename(&team, dir.join("empty")).unwrap();
    fs::rename(dir.join("retained"), &team).unwrap();
    assert!(app.sync().unwrap().available);
}

#[test]
fn unfinished_local_operations_are_never_retired() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let (personal, local, team) = (dir.join("personal"), dir.join("local"), dir.join("team"));
    fs::create_dir(&team).unwrap();
    {
        let (_lease, app) = launch(&personal, &local);
        require_created(&app, &team);
    }
    emptied_share(&team);
    let cache = unique_child(&local.join("shared-cache"), "");
    let original = fs::read(cache.join("workspace.json")).unwrap();
    let (_lease, app) = launch(&personal, &local);
    for name in ["pending", "pending-admission"] {
        fs::create_dir(cache.join(name)).unwrap();
        assert!(app.confirm_empty_folder(&team, |_| panic!("unresolved operation")).is_err());
        fs::rename(cache.join(name), dir.join(name)).unwrap();
    }
    assert!(app.confirm_empty_folder(&team, |_| true).unwrap());
    let path = cache.join("local-parts-v9/reports.sqlite3");
    let db = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(db.execute("UPDATE state SET pending=X'01' WHERE singleton=1", []).unwrap(), 1);
    drop(db);
    assert!(app.connect(&team).is_err());
    assert!(app.confirm_empty_folder(&team, |_| panic!("unresolved journal")).is_err());
    assert_eq!(fs::read_dir(&team).unwrap().count(), 0);
    assert_eq!(fs::read(cache.join("workspace.json")).unwrap(), original);
    let db = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(db.query_row("SELECT pending FROM state WHERE singleton=1", [], |row| row.get::<_, Vec<u8>>(0)).unwrap(), [1]);
}
