use super::*;
use serde_json::json;

fn data(name: &str) -> serde_json::Value {
    json!({"reports":[{"id":name,"type":"day","start":"2024-02-29","end":"2024-02-29","rows":[]}],"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}})
}
fn runtime_fixture() -> (tempfile::TempDir, Runtime) {
    let root = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(root.path().to_owned()).unwrap();
    (root, runtime)
}
fn connect(runtime: &Runtime, folder: &Path) -> WorkspaceStatus {
    runtime.grant(folder.to_owned()).unwrap();
    runtime.connect(folder).unwrap()
}
fn read(runtime: &Runtime, token: &str) -> serde_json::Value {
    runtime
        .execute(Some(token), Access::Read, |store| store.load())
        .unwrap()
}

#[path = "preview_workspace_tests.rs"]
mod preview_workspace;
#[path = "shared_publication_recovery_tests.rs"]
mod publication_recovery;
#[path = "shared_transfer_tests.rs"]
mod transfers;
#[path = "reconnect_after_reset.rs"]
mod reconnect_after_reset;

#[test]
fn database_folders_resolve_the_personal_location_and_selected_share() {
    let (_root, runtime) = runtime_fixture();
    let personal = runtime.status().unwrap();
    let personal_file = PathBuf::from(personal.personal_database_path);
    let personal_folder = personal_file.parent().unwrap();
    assert_eq!(
        runtime.database_folder(false, None).unwrap(),
        personal_folder
    );
    assert!(runtime
        .database_folder(true, Some(&personal.workspace_token))
        .is_err());

    let network = tempfile::tempdir().unwrap();
    let folder = network.path().join("team");
    fs::create_dir(&folder).unwrap();
    let shared = connect(&runtime, &folder);
    let token = Some(shared.workspace_token.as_str());
    assert_eq!(
        runtime.database_folder(false, None).unwrap(),
        personal_folder
    );
    assert_eq!(
        runtime.database_folder(true, token).unwrap(),
        folder.canonicalize().unwrap()
    );
    assert!(runtime
        .database_folder(true, Some(&personal.workspace_token))
        .is_err());

    fs::rename(&folder, network.path().join("offline")).unwrap();
    fs::write(&folder, b"not a directory").unwrap();
    assert!(runtime.database_folder(true, token).is_err());
}

#[test]
fn background_excel_poll_uses_the_local_configuration_without_an_exclusive_lock() {
    let (_root, runtime) = runtime_fixture();
    let network = tempfile::tempdir().unwrap();
    let folder = network.path().join("team");
    fs::create_dir(&folder).unwrap();
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("Day.xlsx"), b"Only metadata is needed").unwrap();
    let selected = connect(&runtime, &folder);
    let token = Some(selected.workspace_token.as_str());
    runtime
        .execute(token, Access::Local, |store| {
            store.set_folder(source.path().to_string_lossy().into_owned())
        })
        .unwrap();
    runtime.state.write().unwrap().last_read_check = None;
    let away = network.path().join("offline");
    fs::rename(&folder, &away).unwrap();

    std::thread::scope(|threads| {
        let another_read = runtime.state.read().unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let runtime = &runtime;
        threads.spawn(move || send.send(runtime.poll_excel_folder(token)).unwrap());
        let result = receive.recv_timeout(Duration::from_secs(5));
        drop(another_read);
        let listing = result.unwrap().unwrap();
        assert_eq!(listing["files"][0]["name"], "Day.xlsx");
    });

    assert!(runtime.poll_excel_folder(Some("other-workspace")).is_err());
    assert!(runtime
        .execute(token, Access::Read, Storage::list_excel)
        .is_err());
    fs::rename(away, folder).unwrap();
    assert!(runtime.sync().unwrap().available);
}

#[test]
fn nested_workspace_action_fails_without_locking_the_runtime_again() {
    let (_root, runtime) = runtime_fixture();
    let status = runtime.status().unwrap();
    let token = Some(status.workspace_token.as_str());
    let result = runtime.execute(token, Access::CachedRead, |_| {
        runtime.execute(token, Access::CachedRead, |_| Ok(()))
    });
    assert!(result.unwrap_err().contains("Вложенный вызов"));
    runtime
        .execute(token, Access::CachedRead, |_| Ok(()))
        .unwrap();
}

#[test]
fn cancelled_workspace_read_never_waits_for_an_active_writer() {
    use std::sync::mpsc;

    let (_root, runtime) = runtime_fixture();
    let status = runtime.status().unwrap();
    let token = Some(status.workspace_token.as_str());
    let control = AnalysisReadControl::default();
    let (started, ready) = mpsc::channel();
    let (finished, result) = mpsc::channel();
    std::thread::scope(|threads| {
        let writer = runtime.state.write().unwrap();
        threads.spawn(|| {
            started.send(()).unwrap();
            let result = runtime.execute_cached_read(token, Some(&control), |_| {
                panic!("cancelled read must not enter the workspace")
            });
            finished.send(result).unwrap();
        });
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        control.cancel();
        let result: Result<(), AnalysisReadError> =
            result.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(result.unwrap_err(), AnalysisReadError::Cancelled);
        drop(writer);
    });
}

#[test]
fn cached_analytics_rechecks_after_expiry_and_never_uses_an_unavailable_share_for_writes() {
    let (_root, runtime) = runtime_fixture();
    let network = tempfile::tempdir().unwrap();
    let folder = network.path().join("team");
    fs::create_dir(&folder).unwrap();
    let selected = connect(&runtime, &folder);
    runtime
        .execute(Some(&selected.workspace_token), Access::Write, |store| {
            store.save(data("confirmed"))
        })
        .unwrap();
    runtime.sync().unwrap();
    let checked = runtime.state.read().unwrap().last_read_check.unwrap();
    let away = network.path().join("offline");
    fs::rename(&folder, &away).unwrap();
    for _ in 0..15 {
        let revision = runtime
            .execute(
                Some(&selected.workspace_token),
                Access::CachedRead,
                |store| store.revision(),
            )
            .unwrap();
        assert!(revision > 0);
    }
    assert_eq!(runtime.state.read().unwrap().last_read_check, Some(checked));
    runtime.state.write().unwrap().last_read_check = checked.checked_sub(READ_CHECK_INTERVAL);
    assert!(runtime
        .execute::<()>(Some(&selected.workspace_token), Access::CachedRead, |_| {
            panic!("expired verification must check the share before reading")
        })
        .is_err());
    assert!(!runtime.status().unwrap().available);
    fs::rename(away, folder).unwrap();
    let reconnected = runtime.sync().unwrap();
    assert!(reconnected.available);
    assert_eq!(
        read(&runtime, &reconnected.workspace_token)["reports"][0]["id"],
        "confirmed"
    );
}

#[test]
fn cached_analytics_can_overlap_and_write_still_refreshes_the_generation() {
    use std::sync::mpsc;

    let (_root, runtime) = runtime_fixture();
    let (_peer_root, peer) = runtime_fixture();
    let network = tempfile::tempdir().unwrap();
    let selected = connect(&runtime, network.path());
    let peer_status = connect(&peer, network.path());
    let token = &selected.workspace_token;
    let reader_watchdog = Duration::from_secs(30);
    let pin_fresh_check = || {
        // Instant::elapsed saturates at zero until this test-only stamp.
        // Keep the cache fresh for the existing reader watchdog window.
        let checked = Instant::now() + reader_watchdog;
        runtime.state.write().unwrap().last_read_check = Some(checked);
        checked
    };
    let checked = pin_fresh_check();
    std::thread::scope(|threads| {
        let (entered, entered_rx) = mpsc::channel();
        let (release_a, release_a_rx) = mpsc::channel();
        let (release_b, release_b_rx) = mpsc::channel();
        for release in [release_a_rx, release_b_rx] {
            let entered = entered.clone();
            let runtime = &runtime;
            threads.spawn(move || {
                runtime
                    .execute(Some(token), Access::CachedRead, |store| {
                        entered.send(store.db_path()).unwrap();
                        release.recv_timeout(reader_watchdog).unwrap();
                        assert!(store.db_path().is_file());
                        Ok(())
                    })
                    .unwrap();
            });
        }
        let first = entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let second = entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(first, second);
        release_a.send(()).unwrap();
        release_b.send(()).unwrap();
    });
    assert_eq!(runtime.state.read().unwrap().last_read_check, Some(checked));

    peer.execute(Some(&peer_status.workspace_token), Access::Write, |store| {
        store.save(data("peer"))
    })
    .unwrap();
    // Even a fresh cached-read decision must not authorize a stale write.
    pin_fresh_check();
    assert!(Runtime::can_read_cached(&runtime.state.read().unwrap()));
    let error = runtime
        .execute::<()>(Some(token), Access::Write, |_| {
            panic!("a write must validate the generation even during the read interval")
        })
        .unwrap_err();
    assert!(error.contains("Общая база обновилась"), "{error}");
    let current = runtime.status().unwrap();
    assert_ne!(current.workspace_token, *token);
    assert_eq!(
        read(&runtime, &current.workspace_token)["reports"][0]["id"],
        "peer"
    );
}

#[test]
fn first_cached_read_to_discover_a_publication_reports_workspace_changed() {
    let (_reader_root, reader) = runtime_fixture();
    let (_writer_root, writer) = runtime_fixture();
    let network = tempfile::tempdir().unwrap();
    let previous = connect(&reader, network.path());
    let peer = connect(&writer, network.path());
    writer
        .execute(Some(&peer.workspace_token), Access::Write, |store| {
            store.save(data("new generation"))
        })
        .unwrap();
    reader.state.write().unwrap().last_read_check = None;

    let result = reader.execute_cached_read::<()>(Some(&previous.workspace_token), None, |_| {
        panic!("request must not read under an obsolete workspace identity");
    });
    assert_eq!(result.unwrap_err(), AnalysisReadError::WorkspaceChanged);
    let status = reader.status().unwrap();
    assert_ne!(status.workspace_token, previous.workspace_token);
    assert_eq!(
        read(&reader, &status.workspace_token)["reports"][0]["id"],
        "new generation"
    );
}

#[test]
fn shared_checkout_survives_restart_with_prepared_analytics() {
    let (_writer_root, writer) = runtime_fixture();
    let (reader_root, reader) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let selected = connect(&writer, folder.path());
    writer
        .execute(Some(&selected.workspace_token), Access::Write, |store| {
            store.save(data("retained"))
        })
        .unwrap();

    let selected = connect(&reader, folder.path());
    let prepared = |runtime: &Runtime, status: &WorkspaceStatus, index: bool| {
        runtime
            .execute(Some(&status.workspace_token), Access::Read, |store| {
                let revision = store.revision()?;
                if index {
                    let headers = store.startup_report_page(revision, "day".into(), None, 20)?;
                    assert_eq!(headers.len(), 1);
                    store.index_unified_startup_report(
                        &headers[0],
                        revision,
                        &super::super::ManagementJob::new(),
                    )?;
                }
                assert!(store
                    .startup_report_page(revision, "day".into(), None, 20)?
                    .is_empty());
                Ok(store.db_path())
            })
            .unwrap()
    };
    let previous = prepared(&reader, &selected, true);
    drop(reader);
    assert!(previous.is_file());

    let reader = Runtime::new(reader_root.path().to_owned()).unwrap();
    let selected = reader.status().unwrap();
    assert_eq!(selected.generation, Some(1));
    let startup = selected.startup.as_ref().unwrap();
    assert!(startup.verification_ms.is_finite() && startup.verification_ms >= 0.0);
    assert!(startup.checkout_ms.is_finite() && startup.checkout_ms >= 0.0);
    assert_eq!(prepared(&reader, &selected, false), previous);
    assert_eq!(
        read(&reader, &selected.workspace_token)["reports"][0]["id"],
        "retained"
    );
}

#[test]
fn cached_report_reads_reuse_verification_until_the_next_generation() {
    let (_reader_root, reader) = runtime_fixture();
    let (_writer_root, writer) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let peer = connect(&writer, folder.path());
    let mut first = data("first");
    first["reports"][0]["organizations"] = json!(["A", "B"]);
    first["reports"][0]["rows"] = json!([
        {"organization": "A", "work": "Primary", "count": 1, "amount": 10},
        {"organization": "B", "work": "Secondary", "count": 2, "amount": null}
    ]);
    writer
        .execute(Some(&peer.workspace_token), Access::Write, |store| {
            store.save(first)
        })
        .unwrap();
    let selected = connect(&reader, folder.path());
    let token = Some(selected.workspace_token.as_str());
    let revision = reader
        .execute(token, Access::CachedIndex, |store| {
            let revision = store.revision()?;
            let headers = store.startup_report_page(revision, "day".into(), None, 20)?;
            store.index_unified_startup_report(
                &headers[0],
                revision,
                &super::super::ManagementJob::new(),
            )?;
            Ok(revision)
        })
        .unwrap();
    let filter = super::super::ManagementReportFilter::default();
    let checked = reader.state.read().unwrap().last_read_check.unwrap();
    let page = reader
        .execute_cached_read(token, None, |store| {
            Ok(store.management_report_window(revision, &filter, 0, 50)?)
        })
        .unwrap();
    let summary = reader
        .execute_cached_read(token, None, |store| {
            Ok(store.management_report_summary(revision, &filter)?)
        })
        .unwrap();
    let organizations = reader
        .execute_cached_read(token, None, |store| {
            Ok(store.management_report_org_window(revision, "first", 0, 50)?)
        })
        .unwrap();
    let first_row = reader
        .execute_cached_read(token, None, |store| {
            Ok(store.management_report_rows_window(revision, "first", 0, 1)?)
        })
        .unwrap();
    let next_row = reader
        .execute_cached_read(token, None, |store| {
            let cursor =
                super::super::ManagementReportRowsCursor::After(first_row.rows[0].row_index);
            Ok(store.management_report_rows_window_with_cursor(
                revision,
                "first",
                1,
                1,
                Some(cursor),
            )?)
        })
        .unwrap();
    assert_eq!(page.total_rows, 1);
    assert_eq!(summary.reports, 1);
    assert_eq!(organizations.total_rows, 2);
    assert_eq!(
        organizations.rows,
        [(0, "A".to_owned()), (1, "B".to_owned())]
    );
    assert_eq!(first_row.total_rows, 2);
    assert_eq!(first_row.rows[0].work, "Primary");
    assert_eq!(next_row.total_rows, 2);
    assert_eq!(next_row.rows[0].work, "Secondary");
    assert_eq!(next_row.rows[0].amount, None);
    assert_eq!(reader.state.read().unwrap().last_read_check, Some(checked));

    writer
        .execute(Some(&peer.workspace_token), Access::Write, |store| {
            store.save(data("second"))
        })
        .unwrap();
    reader.state.write().unwrap().last_read_check = checked.checked_sub(READ_CHECK_INTERVAL);
    let error = reader
        .execute_cached_read(token, None, |store| {
            Ok(store.management_report_window(revision, &filter, 0, 50)?)
        })
        .err()
        .unwrap();
    assert_eq!(error, AnalysisReadError::WorkspaceChanged);
    let updated = reader.status().unwrap();
    assert_ne!(selected.workspace_token, updated.workspace_token);
    assert_eq!(
        read(&reader, &updated.workspace_token)["reports"][0]["id"],
        "second"
    );
}

#[test]
fn cached_group_pages_share_workspace_access_and_reject_an_old_generation() {
    let (_reader_root, reader) = runtime_fixture();
    let (_writer_root, writer) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let peer = connect(&writer, folder.path());
    let mut fixture = data("first");
    fixture["settings"]["groups"] = json!([
        {"id":"root","name":"Двигатель","works":[]},
        {"id":"child","name":"Опрессовка","works":["Работа"]},
    ]);
    fixture["settings"]["workGroupTreeParents"] = json!([{"child":"child","parent":"root"}]);
    writer
        .execute(Some(&peer.workspace_token), Access::Write, |store| {
            store.save(fixture)
        })
        .unwrap();
    let selected = connect(&reader, folder.path());
    let token = Some(selected.workspace_token.as_str());
    let revision = reader
        .execute(token, Access::CachedIndex, |store| {
            let revision = store.revision()?;
            store.management_index_settings(revision, &super::super::ManagementJob::new())?;
            Ok(revision)
        })
        .unwrap();
    let checked = Instant::now();
    reader.state.write().unwrap().last_read_check = Some(checked);

    std::thread::scope(|threads| {
        let reader = &reader;
        let shared_guard = reader.state.read().unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        threads.spawn(move || {
            send.send(reader.execute_cached_read(token, None, |store| {
                Ok(store.unified_management_page(revision, "group_tree", "опресс", None, 0, 50)?)
            }))
            .unwrap();
        });
        let result = receive.recv_timeout(READ_CHECK_INTERVAL);
        drop(shared_guard);
        let page = result.unwrap().unwrap();
        assert_eq!(page.rows[0].id.as_deref(), Some("child"));
    });
    assert_eq!(reader.state.read().unwrap().last_read_check, Some(checked));

    writer
        .execute(Some(&peer.workspace_token), Access::Write, |store| {
            store.save(data("second"))
        })
        .unwrap();
    reader.state.write().unwrap().last_read_check = None;
    let error = reader.execute_cached_read(token, None, |store| {
        Ok(store.unified_management_page(revision, "group_tree", "", None, 0, 50)?)
    });
    assert!(matches!(error, Err(AnalysisReadError::WorkspaceChanged)));
    assert_ne!(
        reader.status().unwrap().workspace_token,
        selected.workspace_token
    );
}

#[test]
fn corrupt_cached_report_page_is_rebuilt_from_the_verified_generation() {
    use std::io::{Seek, SeekFrom};

    let (reader_root, reader) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let selected = connect(&reader, folder.path());
    reader
        .execute(Some(&selected.workspace_token), Access::Write, |store| {
            store.save(data("verified"))
        })
        .unwrap();
    let previous = reader
        .execute(Some(&selected.workspace_token), Access::Read, |store| {
            Ok(store.db_path())
        })
        .unwrap();
    drop(reader);
    let connection = rusqlite::Connection::open(&previous).unwrap();
    connection
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
    let page: u64 = connection
        .query_row(
            "SELECT rootpage FROM sqlite_schema WHERE name='reports'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let page_size: u64 = connection
        .pragma_query_value(None, "page_size", |row| row.get(0))
        .unwrap();
    assert!(page > 1);
    let revision = crate::storage::read_model::revision(&connection).unwrap();
    drop(connection);

    // Damage only the report table in the disposable local copy.
    let mut file = fs::OpenOptions::new().write(true).open(&previous).unwrap();
    file.seek(SeekFrom::Start((page - 1) * page_size)).unwrap();
    file.write_all(&[0]).unwrap();
    file.sync_all().unwrap();
    drop(file);
    let connection = rusqlite::Connection::open(&previous).unwrap();
    assert_eq!(
        crate::storage::read_model::revision(&connection).unwrap(),
        revision
    );
    let integrity: String = connection
        .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
        .unwrap();
    assert_ne!(integrity, "ok");
    drop(connection);

    let reopened = Runtime::new(reader_root.path().to_owned()).unwrap();
    let status = reopened.status().unwrap();
    assert!(status.available);
    assert_eq!(status.generation, Some(1));
    let current = reopened
        .execute(Some(&status.workspace_token), Access::Read, |store| {
            assert_eq!(store.load()?["reports"][0]["id"], "verified");
            Ok(store.db_path())
        })
        .unwrap();
    assert_ne!(current, previous);
}

#[test]
fn invalid_update_leaves_persistent_shared_checkout_intact_and_retry_works() {
    let (_writer_root, writer) = runtime_fixture();
    let (reader_root, reader) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let selected = connect(&writer, folder.path());
    let write = |name| {
        writer.execute(Some(&selected.workspace_token), Access::Write, |store| {
            store.save(data(name))
        })
    };
    write("original").unwrap();
    let selected = connect(&reader, folder.path());
    let original = reader
        .execute(Some(&selected.workspace_token), Access::Read, |store| {
            Ok(store.db_path())
        })
        .unwrap();
    drop(reader);

    write("updated").unwrap();
    let snapshot = folder
        .path()
        .join("analiz-generation-00000000000000000002.snapshot");
    let index = snapshot.with_extension("blocks");
    assert!(index.is_file());
    let bytes = fs::read(&snapshot).unwrap();
    let mut corrupt = bytes.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    fs::write(&snapshot, corrupt).unwrap();
    let reader = Runtime::new(reader_root.path().to_owned()).unwrap();
    assert!(!reader.status().unwrap().available);
    assert!(original.is_file());

    fs::remove_file(index).unwrap(); // Previous clients publish a snapshot alone.
    fs::write(&snapshot, bytes).unwrap();
    let ready = reader.sync().unwrap();
    assert!(ready.available);
    assert_eq!(ready.generation, Some(2));
    assert_eq!(
        read(&reader, &ready.workspace_token)["reports"][0]["id"],
        "updated"
    );
    assert!(!original.exists());
}

#[test]
fn personal_and_empty_team_are_independent_and_stale_tokens_cannot_cross_modes() {
    let (_root, runtime) = runtime_fixture();
    let personal = runtime.status().unwrap();
    runtime
        .execute(Some(&personal.workspace_token), Access::Write, |store| {
            store.save(data("personal"))
        })
        .unwrap();
    let shared = tempfile::tempdir().unwrap();
    let team = connect(&runtime, shared.path());
    assert_eq!(team.generation, Some(0));
    assert!(read(&runtime, &team.workspace_token)["reports"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(runtime
        .execute(Some(&personal.workspace_token), Access::Write, |store| {
            store.save(data("wrong"))
        })
        .is_err());
    runtime
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            store.save(data("team"))
        })
        .unwrap();
    assert_eq!(runtime.status().unwrap().generation, Some(1));
    assert!(runtime.disconnect(Some(&personal.workspace_token)).is_err());
    assert_eq!(runtime.status().unwrap().mode, "shared");
    let current = runtime.status().unwrap();
    let personal = runtime.disconnect(Some(&current.workspace_token)).unwrap();
    assert_eq!(
        read(&runtime, &personal.workspace_token)["reports"][0]["id"],
        "personal"
    );
    let team = connect(&runtime, shared.path());
    assert_eq!(
        read(&runtime, &team.workspace_token)["reports"][0]["id"],
        "team"
    );
}

// Run exactly one competing action after opening the candidate. A thread-local
// hook keeps parallel tests and the competing client's own opens independent.
thread_local! {
    static AFTER_OPEN: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

pub(super) fn after_open() {
    if let Some(action) = AFTER_OPEN.take() {
        action();
    }
}

fn incremental_client(root: &Path) -> (crate::storage::AppRestoreLock, Runtime) {
    let personal = root.join("personal");
    let lease = crate::storage::AppRestoreLock::acquire_parts_only(&personal).unwrap();
    let runtime = Runtime::with_incremental(personal, root.join("local"), &lease).unwrap();
    (lease, runtime)
}

fn emptied_team(root: &Path, app: &Runtime) -> PathBuf {
    let team = root.join("team");
    fs::create_dir(&team).unwrap();
    app.grant_folder(team.clone(), true).unwrap();
    assert!(app.connect(&team).unwrap().available);
    fs::rename(&team, root.join("old-team")).unwrap();
    fs::create_dir(&team).unwrap();
    assert!(app.confirm_empty_folder(&team, |_| true).unwrap());
    team
}

#[test]
fn recreate_reselect_after_a_concurrent_writer_keeps_the_new_chain() {
    let root = tempfile::tempdir().unwrap();
    let (_lease, app) = incremental_client(root.path());
    let team = emptied_team(root.path(), &app);
    let path = team.clone();
    AFTER_OPEN.set(Some(Box::new(move || {
        let peer = tempfile::tempdir().unwrap();
        let (_peer_lease, writer) = incremental_client(peer.path());
        let joined = connect(&writer, &path);
        let source = writer.parts_import_sources(&joined.workspace_token).unwrap()[0].id.clone();
        writer.rename_parts_source(&joined.workspace_token, joined.generation.unwrap(),
            &source, "Новая запись").unwrap();
    })));
    assert!(app.connect(&team).err().unwrap().contains("обновилась"));
    assert!(AFTER_OPEN.take().is_none());
    assert!(!app.status().unwrap().available);
    let joined = connect(&app, &team);
    assert!(joined.available && !joined.pending);
    assert_eq!(app.parts_import_sources(&joined.workspace_token).unwrap()[0].name, "Новая запись");
}

#[test]
fn recreate_interruption_after_activation_never_accepts_a_different_share() {
    let root = tempfile::tempdir().unwrap();
    let team = {
        let (_lease, app) = incremental_client(root.path());
        let team = emptied_team(root.path(), &app);
        live::interrupt("renamed");
        assert!(app.connect(&team).err().unwrap().contains("renamed"));
        team
    };
    let saved = root.path().join("approved-team");
    fs::rename(&team, &saved).unwrap();
    fs::create_dir(&team).unwrap();
    {
        let (_lease, peer) = incremental_client(&root.path().join("other"));
        peer.grant_folder(team.clone(), true).unwrap();
        peer.connect(&team).unwrap();
    }
    {
        let (_lease, app) = incremental_client(root.path());
        app.grant(team.clone()).unwrap();
        assert!(app.connect(&team).is_err());
        assert!(!app.status().unwrap().available);
        fs::rename(&team, root.path().join("unrelated-team")).unwrap();
        fs::rename(saved, &team).unwrap();
        assert!(connect(&app, &team).available);
    }
    let (_lease, again) = incremental_client(root.path());
    assert!(again.status().unwrap().available);
}

#[test]
fn recreate_before_activation_requires_fresh_consent_and_no_unrelated_files() {
    let root = tempfile::tempdir().unwrap();
    let (_lease, app) = incremental_client(root.path());
    let team = emptied_team(root.path(), &app);
    live::interrupt("space");
    assert!(app.connect(&team).err().unwrap().contains("Недостаточно"));
    assert!(app.connect(&team).is_err());
    assert_eq!(fs::read_dir(&team).unwrap().count(), 1);
    assert!(app.is_creation_target(&team).unwrap());
    let lock = team.join(".analiz-publication.lock");
    let original_lock = root.path().join("original-lock");
    fs::rename(&lock, &original_lock).unwrap();
    fs::write(&lock, b"unrelated").unwrap();
    assert!(!app.is_creation_target(&team).unwrap());
    assert!(app.confirm_empty_folder(&team, |_| panic!("unrelated lock")).is_err());
    assert_eq!(fs::read(&lock).unwrap(), b"unrelated");
    fs::rename(&lock, root.path().join("unrelated-lock")).unwrap();
    fs::rename(&original_lock, &lock).unwrap();
    fs::write(team.join("other"), b"data").unwrap();
    assert!(app.confirm_empty_folder(&team, |_| panic!("unrelated file")).is_err());
    fs::rename(team.join("other"), root.path().join("saved")).unwrap();
    assert!(!app.confirm_empty_folder(&team, |_| false).unwrap());
    assert!(app.connect(&team).is_err());
    assert!(app.confirm_empty_folder(&team, |_| true).unwrap());
    assert!(app.connect(&team).unwrap().available);
}

fn race_parts_checkout(reconnect: bool) {
    let team = tempfile::tempdir().unwrap();
    let profiles = tempfile::tempdir().unwrap();
    let client = |name: &str| {
        let root = profiles.path().join(name);
        let personal = root.join("personal");
        let lease = crate::storage::AppRestoreLock::acquire_parts_only(&personal).unwrap();
        let runtime = Runtime::with_parts_only(personal, root.join("private"), &lease).unwrap();
        (lease, runtime)
    };
    let (_writer_lease, writer) = client("w");
    let (_reader_lease, reader) = client("r");
    let folder = team.path();
    writer.grant_folder(folder.to_owned(), true).unwrap();
    let initial = writer.connect(folder).unwrap();
    let old = connect(&reader, folder);
    let original = reader
        .state
        .read()
        .unwrap()
        .checkout
        .as_ref()
        .unwrap()
        .storage
        .db_path();
    let saved = reader.root.join("shared-workspace.json");
    let previous = fs::read(&saved).unwrap();
    let source = writer.parts_import_sources(&initial.workspace_token).unwrap()[0].id.clone();
    let staged = writer
        .rename_parts_source(
            &initial.workspace_token,
            initial.generation.unwrap(),
            &source,
            "First",
        )
        .unwrap();
    let opened = staged.generation.unwrap();
    let target = folder.to_owned();
    let id = source.clone();
    AFTER_OPEN.set(Some(Box::new(move || {
        let winner = writer
            .rename_parts_source(&staged.workspace_token, opened, &id, "Winner")
            .unwrap();
        assert_eq!(winner.generation, Some(opened + 1));
        assert_eq!(shared_folder::head(&target).unwrap(), opened + 1);
    })));

    if reconnect {
        reader.grant(folder.to_owned()).unwrap();
        let result = reader.connect(folder);
        assert!(result.is_err(), "connect accepted stale generation {opened}");
    } else {
        let result = reader.sync().unwrap();
        assert!(!result.available, "sync accepted stale generation {opened}");
    }
    assert!(AFTER_OPEN.take().is_none());
    let failed = reader.status().unwrap();
    assert!(!failed.available && !failed.pending && failed.error.is_some());
    assert_eq!(failed.generation, old.generation);
    assert_eq!(failed.workspace_token, old.workspace_token);
    assert_eq!(fs::read(&saved).unwrap(), previous);
    assert!(original.is_file());
    {
        let state = reader.state.read().unwrap();
        assert!(state.last_read_check.is_none());
        assert_eq!(state.selection.highest_generation, old.generation.unwrap());
        assert_eq!(state.checkout.as_ref().unwrap().storage.db_path(), original);
    }
    if reconnect {
        let mut ran = false;
        let stale = reader.execute(Some(&old.workspace_token), Access::CachedRead, |_| {
            ran = true;
            Ok(())
        });
        assert!(stale.is_err() && !ran);
    }
    let fresh = reader.sync().unwrap();
    assert!(fresh.available && !fresh.pending && fresh.error.is_none());
    assert_eq!(fresh.generation, Some(opened + 1));
    assert_ne!(fresh.workspace_token, old.workspace_token);
    let sources = reader.parts_import_sources(&fresh.workspace_token).unwrap();
    assert_eq!(sources[0].id, source);
    assert_eq!(sources[0].name, "Winner");
    assert!(reader
        .rename_parts_source(&old.workspace_token, opened, &source, "Stale")
        .is_err());
    assert_eq!(shared_folder::head(folder).unwrap(), opened + 1);
}

#[test]
fn checkout_race_connect_rejects_superseded_parts() {
    race_parts_checkout(true);
}

#[test]
fn checkout_race_sync_rejects_superseded_parts() {
    race_parts_checkout(false);
}

#[test]
fn checkout_race_rejects_replaced_candidate_at_the_same_number() {
    let (_reader_root, reader) = runtime_fixture();
    let (_writer_root, writer) = runtime_fixture();
    let (_other_root, other) = runtime_fixture();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("team");
    let replacement = temp.path().join("other");
    fs::create_dir(&path).unwrap();
    fs::create_dir(&replacement).unwrap();
    let old = connect(&reader, &path);
    assert_eq!(old.generation, Some(0));
    for (client, folder, id) in [(&writer, &path, "one"), (&other, &replacement, "two")] {
        let status = connect(client, folder);
        client
            .execute(Some(&status.workspace_token), Access::Write, |store| {
                store.save(data(id))
            })
            .unwrap();
        assert_eq!(shared_folder::head(folder).unwrap(), 1);
    }
    let digest = shared_folder::generation_digest(&path, 1).unwrap();
    assert_ne!(digest, shared_folder::generation_digest(&replacement, 1).unwrap());
    let target = path.clone();
    AFTER_OPEN.set(Some(Box::new(move || {
        fs::rename(&target, target.with_file_name("original")).unwrap();
        fs::rename(&replacement, &target).unwrap();
        assert_eq!(shared_folder::head(&target).unwrap(), 1);
    })));
    let failed = reader.sync().unwrap();
    assert!(!failed.available, "sync accepted a replaced candidate digest");
    assert_eq!(failed.workspace_token, old.workspace_token);
    assert_eq!(failed.generation, old.generation);
    assert!(reader.state.read().unwrap().last_read_check.is_none());
    fs::rename(&path, temp.path().join("other")).unwrap();
    fs::rename(temp.path().join("original"), &path).unwrap();
    let fresh = reader.sync().unwrap();
    assert!(fresh.available);
    assert_eq!(read(&reader, &fresh.workspace_token), data("one"));
}

#[test]
fn checkout_race_failed_switch_does_not_disable_the_selected_workspace() {
    let (_root, reader) = runtime_fixture();
    let current = tempfile::tempdir().unwrap();
    let selected = connect(&reader, current.path());
    let other = tempfile::tempdir().unwrap();
    let path = other.path().to_owned();
    reader.grant(path.clone()).unwrap();
    AFTER_OPEN.set(Some(Box::new(move || {
        let (_root, writer) = runtime_fixture();
        let first = connect(&writer, &path);
        writer
            .execute(Some(&first.workspace_token), Access::Write, |store| {
                store.save(data("other"))
            })
            .unwrap();
    })));
    assert!(reader.connect(other.path()).is_err());
    let unchanged = reader.status().unwrap();
    assert!(unchanged.available && unchanged.error.is_none());
    assert_eq!(unchanged.workspace_token, selected.workspace_token);
    assert_eq!(unchanged.folder, selected.folder);
    assert_eq!(read(&reader, &selected.workspace_token)["reports"], json!([]));
}

#[test]
fn checkout_race_publication_after_validation_keeps_the_pinned_read_coherent() {
    let (_writer_root, writer) = runtime_fixture();
    let (_reader_root, reader) = runtime_fixture();
    let team = tempfile::tempdir().unwrap();
    let selected = connect(&writer, team.path());
    let publish = |id| {
        writer
            .execute(Some(&selected.workspace_token), Access::Write, |store| {
                store.save(data(id))
            })
            .unwrap();
    };
    publish("first");
    let old = connect(&reader, team.path());
    let pinned = reader
        .execute(Some(&old.workspace_token), Access::Read, |store| {
            // The check has completed. This read still owns its first snapshot.
            publish("next");
            store.load()
        })
        .unwrap();
    assert_eq!(pinned, data("first"));
    let current = reader.sync().unwrap();
    assert_eq!(current.generation, Some(2));
    assert_ne!(current.workspace_token, old.workspace_token);
    assert_eq!(read(&reader, &current.workspace_token), data("next"));
}

#[test]
fn checkout_race_pending_retry_keeps_the_journal_and_the_later_writer() {
    let (root, client) = runtime_fixture();
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("team");
    let offline = temp.path().join("offline");
    fs::create_dir(&folder).unwrap();
    let selected = connect(&client, &folder);
    let write = client.execute(Some(&selected.workspace_token), Access::Write, |store| {
        store.save(data("once"))?;
        fs::rename(&folder, &offline).map_err(err)
    });
    assert!(write.is_err() && client.status().unwrap().pending);
    drop(client);
    fs::rename(&offline, &folder).unwrap();
    let restarted = Runtime::new(root.path().to_owned()).unwrap();
    let before = restarted.status().unwrap();
    assert!(before.pending && !before.available);
    let target = folder.clone();
    AFTER_OPEN.set(Some(Box::new(move || {
        let (_peer_root, peer) = runtime_fixture();
        let first = connect(&peer, &target);
        assert_eq!(first.generation, Some(1));
        assert_eq!(read(&peer, &first.workspace_token), data("once"));
        peer.execute(Some(&first.workspace_token), Access::Write, |store| {
            store.save(data("later"))
        })
        .unwrap();
    })));
    let blocked = restarted.sync().unwrap();
    assert!(blocked.pending && !blocked.available && blocked.error.is_some());
    assert_eq!(blocked.workspace_token, before.workspace_token);
    let cache = restarted.cache_dir(&restarted.state.read().unwrap()).unwrap();
    assert!(Runtime::pending_location(&cache).unwrap().is_some());
    assert_eq!(shared_folder::head(&folder).unwrap(), 2);
    let current = restarted.sync().unwrap();
    assert!(current.available && !current.pending);
    assert_eq!(current.generation, Some(2));
    assert_eq!(read(&restarted, &current.workspace_token), data("later"));
    assert!(Runtime::pending_location(&cache).unwrap().is_none());
    assert_eq!(shared_folder::head(&folder).unwrap(), 2);
}

#[test]
fn other_client_publication_invalidates_selection_and_sync_pulls_latest() {
    let (_a, a) = runtime_fixture();
    let (_b, b) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let first = connect(&a, folder.path());
    let stale = connect(&b, folder.path());
    a.execute(Some(&first.workspace_token), Access::Write, |store| {
        store.save(data("remote"))
    })
    .unwrap();
    let mut ran = false;
    assert!(b
        .execute(Some(&stale.workspace_token), Access::Write, |_| {
            ran = true;
            Ok(())
        })
        .is_err());
    assert!(!ran);
    let fresh = b.sync().unwrap();
    assert_ne!(stale.workspace_token, fresh.workspace_token);
    assert_eq!(
        read(&b, &fresh.workspace_token)["reports"][0]["id"],
        "remote"
    );
}

#[test]
fn enabled_retention_keeps_three_snapshots_and_delayed_client_can_sync() {
    let (_a, writer) = runtime_fixture();
    let (reader_root, reader) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let team = connect(&writer, folder.path());
    let write = |number| {
        writer
            .execute(Some(&team.workspace_token), Access::Write, |store| {
                store.save(data(&format!("report-{number}")))
            })
            .unwrap()
    };
    write(1);
    assert_eq!(connect(&reader, folder.path()).generation, Some(1));
    let snapshots = || {
        fs::read_dir(folder.path())
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".snapshot"))
            .count()
    };
    for number in 2..=8 {
        write(number);
    }
    assert_eq!(snapshots(), 8, "retention starts disabled");
    assert!(writer.set_snapshot_retention("stale", true).is_err());
    assert_eq!(snapshots(), 8);
    let enabled = writer
        .set_snapshot_retention(&team.workspace_token, true)
        .unwrap();
    assert!(enabled.retention_enabled);
    assert_eq!(enabled.retention_limit, Some(3));
    assert_eq!(snapshots(), 3);
    write(9);
    assert_eq!(snapshots(), 3);
    assert!(!folder
        .path()
        .join("analiz-generation-00000000000000000001.snapshot")
        .exists());
    drop(reader);
    let reader = Runtime::new(reader_root.path().to_owned()).unwrap();
    let fresh = reader.sync().unwrap();
    assert!(fresh.available, "{:?}", fresh.error);
    assert_eq!(fresh.generation, Some(9));
    assert_eq!(
        read(&reader, &fresh.workspace_token)["reports"][0]["id"],
        "report-9"
    );
    let history = folder.path().join(".analiz-retention-v1.bin");
    let history_bytes = fs::read(&history).unwrap();
    fs::write(&history, b"corrupt").unwrap();
    write(10);
    let status = writer.status().unwrap();
    assert_eq!(status.generation, Some(10));
    assert!(status.available && !status.pending && status.retention_warning.is_some());
    assert_eq!(snapshots(), 4);
    fs::write(&history, history_bytes).unwrap();
    write(11);
    assert!(writer.status().unwrap().retention_warning.is_none());
    assert_eq!(snapshots(), 3);
    assert!(
        !writer
            .set_snapshot_retention(&team.workspace_token, false)
            .unwrap()
            .retention_enabled
    );
    write(12);
    assert_eq!(
        snapshots(),
        4,
        "turning retention off preserves further snapshots"
    );
}

#[test]
fn explicit_reset_preserves_prior_snapshots_and_the_other_clients_personal_data() {
    let (_a, writer) = runtime_fixture();
    let (reader_root, reader) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let personal = reader.status().unwrap();
    reader
        .execute(Some(&personal.workspace_token), Access::Write, |store| {
            store.save(data("personal"))
        })
        .unwrap();
    let team = connect(&writer, folder.path());
    writer
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            store.save(data("team"))
        })
        .unwrap();
    let peer = connect(&reader, folder.path());
    let retained = folder
        .path()
        .join("analiz-generation-00000000000000000001.snapshot");
    let bytes = fs::read(&retained).unwrap();
    let preview = writer.preview_reset(&team.workspace_token).unwrap();
    assert_eq!(
        (preview.confirmed_generation, preview.found_generation),
        (1, 1)
    );
    let mut wrong = preview.clone();
    wrong.folder.push_str("/wrong");
    assert!(writer.reset_shared(&team.workspace_token, &wrong).is_err());
    assert_eq!(reader.sync().unwrap().workspace_token, peer.workspace_token);
    let empty = writer
        .reset_shared(&team.workspace_token, &preview)
        .unwrap();
    assert_eq!(empty.generation, Some(2));
    assert_ne!(team.workspace_token, empty.workspace_token);
    assert_eq!(fs::read(retained).unwrap(), bytes);
    assert_eq!(read(&writer, &empty.workspace_token)["reports"], json!([]));
    drop(reader);
    let reader = Runtime::new(reader_root.path().to_owned()).unwrap();
    let connected = reader.sync().unwrap();
    assert_eq!(connected.generation, Some(2));
    assert_eq!(
        read(&reader, &connected.workspace_token)["reports"],
        json!([])
    );
    let personal = reader.disconnect(Some(&connected.workspace_token)).unwrap();
    assert_eq!(
        read(&reader, &personal.workspace_token)["reports"][0]["id"],
        "personal"
    );
}

#[test]
fn only_confirmed_reset_recovers_a_share_with_all_snapshots_missing() {
    let (_a, writer) = runtime_fixture();
    let (reader_root, reader) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let team = connect(&writer, folder.path());
    for id in ["early", "latest"] {
        writer
            .execute(Some(&team.workspace_token), Access::Write, |store| {
                store.save(data(id))
            })
            .unwrap();
    }
    connect(&reader, folder.path());
    let first = folder
        .path()
        .join("analiz-generation-00000000000000000001.snapshot");
    let second = folder
        .path()
        .join("analiz-generation-00000000000000000002.snapshot");
    let original = fs::read(&second).unwrap();
    fs::remove_file(&second).unwrap();
    let unavailable = writer.sync().unwrap();
    assert!(!unavailable.available);
    assert!(writer.preview_reset(&unavailable.workspace_token).is_err());
    fs::remove_file(&first).unwrap();
    assert_eq!(shared_folder::head(folder.path()).unwrap(), 0);
    assert!(!reader.sync().unwrap().available);
    let preview = writer.preview_reset(&unavailable.workspace_token).unwrap();
    assert_eq!(
        (preview.confirmed_generation, preview.found_generation),
        (2, 0)
    );
    assert_eq!(
        shared_folder::head(folder.path()).unwrap(),
        0,
        "preview cannot publish an empty database"
    );
    fs::write(&second, &original).unwrap();
    assert!(writer
        .reset_shared(&unavailable.workspace_token, &preview)
        .is_err());
    fs::remove_file(second).unwrap();
    let empty = writer
        .reset_shared(&unavailable.workspace_token, &preview)
        .unwrap();
    assert_eq!(empty.generation, Some(3));
    assert_eq!(read(&writer, &empty.workspace_token)["reports"], json!([]));
    let reset = folder
        .path()
        .join("analiz-generation-00000000000000000003.snapshot");
    let proof = fs::read(&reset).unwrap();
    let mut tampered = proof.clone();
    *tampered.last_mut().unwrap() ^= 1;
    fs::write(&reset, tampered).unwrap();
    assert!(
        !reader.sync().unwrap().available,
        "the reset anchor does not make a damaged payload trusted"
    );
    fs::write(&reset, proof).unwrap();
    drop(reader);
    let reader = Runtime::new(reader_root.path().to_owned()).unwrap();
    let connected = reader.sync().unwrap();
    assert_eq!(connected.generation, Some(3));
    assert_eq!(
        read(&reader, &connected.workspace_token)["reports"],
        json!([])
    );
    reader
        .execute(Some(&connected.workspace_token), Access::Write, |store| {
            store.save(data("new"))
        })
        .unwrap();
    assert_eq!(writer.sync().unwrap().generation, Some(4));
}

#[test]
fn unavailable_publication_leaves_previous_generation_readable_and_reset_discardable() {
    let (_a, writer) = runtime_fixture();
    let (_b, reader) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let team = connect(&writer, folder.path());
    writer
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            store.save(data("team"))
        })
        .unwrap();
    let peer = connect(&reader, folder.path());
    let lock = folder.path().join(".analiz-publication.lock");
    fs::remove_file(&lock).unwrap();
    fs::create_dir(&lock).unwrap();
    let preview = writer.preview_reset(&team.workspace_token).unwrap();
    assert!(writer
        .reset_shared(&team.workspace_token, &preview)
        .is_err());
    assert_eq!(shared_folder::head(folder.path()).unwrap(), 1);
    assert_eq!(
        read(&reader, &peer.workspace_token)["reports"][0]["id"],
        "team"
    );
    let pending = writer.status().unwrap();
    assert!(pending.pending);
    assert!(writer.preview_reset(&pending.workspace_token).is_err());
    let discarded = writer
        .discard_pending(Some(&pending.workspace_token))
        .unwrap();
    assert!(discarded.available && !discarded.pending);
    assert_eq!(
        read(&writer, &discarded.workspace_token)["reports"][0]["id"],
        "team"
    );
}

#[test]
fn acknowledged_reset_waiting_for_write_access_can_resume_after_restart() {
    let (root, writer) = runtime_fixture();
    let (_b, peer) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let team = connect(&writer, folder.path());
    writer
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            store.save(data("team"))
        })
        .unwrap();
    connect(&peer, folder.path());
    fs::remove_file(
        folder
            .path()
            .join("analiz-generation-00000000000000000001.snapshot"),
    )
    .unwrap();
    let lock = folder.path().join(".analiz-publication.lock");
    fs::remove_file(&lock).unwrap();
    fs::create_dir(&lock).unwrap();
    let unavailable = writer.sync().unwrap();
    let preview = writer.preview_reset(&unavailable.workspace_token).unwrap();
    assert!(writer
        .reset_shared(&unavailable.workspace_token, &preview)
        .is_err());
    assert!(writer.status().unwrap().pending);
    assert_eq!(shared_folder::head(folder.path()).unwrap(), 0);
    drop(writer);
    let writer = Runtime::new(root.path().to_owned()).unwrap();
    assert!(writer.status().unwrap().pending);
    fs::remove_dir(lock).unwrap();
    let synced = writer.sync().unwrap();
    assert!(synced.available && !synced.pending);
    assert_eq!(synced.generation, Some(2));
    let synced = peer.sync().unwrap();
    assert_eq!(synced.generation, Some(2));
    assert_eq!(read(&peer, &synced.workspace_token)["reports"], json!([]));
}

#[test]
fn shared_deletions_survive_a_second_clients_sync_and_restart() {
    use super::super::{ManagementJob, ReadFilter, UnifiedReportDeletion};

    fn reindex(store: &Storage, revision: i64) -> Result<(), String> {
        for header in store.report_page(revision, &ReadFilter::default(), None, 10)? {
            store.index_unified_startup_report(&header, revision, &ManagementJob::new())?;
        }
        Ok(())
    }

    let (_first_root, writer) = runtime_fixture();
    let (reader_root, reader) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let personal = reader.status().unwrap();
    reader
        .execute(Some(&personal.workspace_token), Access::Write, |store| {
            store.save(data("personal"))
        })
        .unwrap();
    let team = connect(&writer, folder.path());
    let revision = writer.execute(Some(&team.workspace_token), Access::Write, |store| {
        let reports = (1..=5).map(|day| {
            let stamp = format!("2024-02-{day:02}");
            json!({"id":format!("day-{day}"),"type":"day","start":stamp,"end":stamp,"organizations":["A"],
                "rows":[{"organization":"A","work":"W","count":day,"amount":day * 10}]})
        }).collect::<Vec<_>>();
        let mut payload = data("unused");
        payload["reports"] = json!(reports);
        store.save(payload)?;
        let revision = store.revision()?;
        for day in 1..=5 {
            let id = format!("day-{day}");
            store.index_report(&id, revision)?;
            store.management_index_report(&id, revision, &ManagementJob::new())?;
        }
        Ok(revision)
    }).unwrap();
    connect(&reader, folder.path());
    let mut observed = reader.sync().unwrap();
    let mut revision = revision;
    for (scope, count, remaining) in [
        (
            UnifiedReportDeletion::Selected {
                ids: vec!["day-1".into()],
            },
            1,
            4,
        ),
        (
            UnifiedReportDeletion::Selected {
                ids: vec!["day-2".into(), "day-3".into()],
            },
            2,
            2,
        ),
        (
            UnifiedReportDeletion::Period {
                from: "2024-02-04".into(),
                to: "2024-02-04".into(),
            },
            1,
            1,
        ),
    ] {
        let receipt = writer
            .execute(Some(&team.workspace_token), Access::Write, |store| {
                assert_eq!(
                    store.unified_report_deletion_count(revision, &scope)?,
                    count
                );
                if remaining == 4 {
                    return store.management_delete_report(
                        revision,
                        "day-1",
                        &ManagementJob::new(),
                    );
                }
                store.unified_delete_reports(revision, &scope, count, &ManagementJob::new())
            })
            .unwrap();
        assert_eq!(receipt.deleted, count);
        revision = receipt.revision;
        observed = reader.sync().unwrap();
        reader
            .execute(Some(&observed.workspace_token), Access::Read, |store| {
                reindex(store, revision)?;
                let days = store.unified_calendar(revision, 2024)?.days;
                let expected: Vec<_> = (6 - remaining..=5)
                    .map(|day| format!("2024-02-{day:02}"))
                    .collect();
                assert_eq!(
                    days.iter()
                        .map(|day| day["date"].as_str().unwrap())
                        .collect::<Vec<_>>(),
                    expected
                );
                let totals = store.aggregate(revision, &ReadFilter::default())?;
                let expected_count: i64 = (6 - remaining..=5).sum();
                assert_eq!(
                    (totals.rows, totals.count, totals.amount),
                    (
                        remaining,
                        Some(expected_count as f64),
                        Some(expected_count as f64 * 10.0)
                    )
                );
                Ok(())
            })
            .unwrap();
    }
    drop(reader);
    let reader = Runtime::new(reader_root.path().to_owned()).unwrap();
    let after = reader.sync().unwrap();
    assert_eq!(after.generation, observed.generation);
    reader
        .execute(Some(&after.workspace_token), Access::Read, |store| {
            reindex(store, revision)?;
            assert_eq!(
                store.unified_calendar(revision, 2024)?.days[0]["date"],
                "2024-02-05"
            );
            let reports = store.report_page(revision, &ReadFilter::default(), None, 10)?;
            assert_eq!(
                reports
                    .iter()
                    .map(|report| report.id.as_str())
                    .collect::<Vec<_>>(),
                ["day-5"]
            );
            assert_eq!(
                store.aggregate(revision, &ReadFilter::default())?.amount,
                Some(50.0)
            );
            let conn = store.connect()?;
            let integrity: String = conn
                .query_row("PRAGMA integrity_check", [], |row| row.get(0))
                .unwrap();
            assert_eq!(integrity, "ok");
            for table in [
                "report_rows",
                "report_row_index",
                "management_report_meta",
                "management_report_orgs",
            ] {
                let ids: Vec<String> = conn
                    .prepare(&format!("SELECT DISTINCT report_id FROM {table}"))
                    .unwrap()
                    .query_map([], |row| row.get(0))
                    .unwrap()
                    .collect::<Result<_, _>>()
                    .unwrap();
                assert_eq!(ids, ["day-5"], "{table}");
            }
            Ok(())
        })
        .unwrap();
    let personal = reader.disconnect(Some(&after.workspace_token)).unwrap();
    assert_eq!(
        read(&reader, &personal.workspace_token)["reports"][0]["id"],
        "personal"
    );
}

#[test]
fn failed_mutation_is_discarded_without_publication_and_local_config_is_not_shared() {
    let (_a, a) = runtime_fixture();
    let (_b, b) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let team = connect(&a, folder.path());
    assert!(a
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            store.save(data("partial"))?;
            Err::<(), _>("later validation failed".into())
        })
        .is_err());
    assert_eq!(a.status().unwrap().generation, Some(0));
    assert!(read(&a, &team.workspace_token)["reports"]
        .as_array()
        .unwrap()
        .is_empty());
    let excel = tempfile::tempdir().unwrap();
    a.execute(Some(&team.workspace_token), Access::Local, |store| {
        store.set_folder(excel.path().to_string_lossy().to_string())
    })
    .unwrap();
    a.execute(Some(&team.workspace_token), Access::Write, |store| {
        store.save(data("remote"))
    })
    .unwrap();
    let peer = connect(&b, folder.path());
    assert!(b
        .execute(Some(&peer.workspace_token), Access::Read, |store| store
            .info())
        .unwrap()["folder"]
        .is_null());
    assert_eq!(
        a.execute(Some(&team.workspace_token), Access::Read, |store| store
            .info())
            .unwrap()["folder"],
        excel
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .as_ref()
    );
}

#[test]
fn selected_share_offline_at_restart_never_falls_back_to_personal_and_reconnects_explicitly() {
    let (root, a) = runtime_fixture();
    let personal = a.status().unwrap();
    a.execute(Some(&personal.workspace_token), Access::Write, |store| {
        store.save(data("personal"))
    })
    .unwrap();
    let parent = tempfile::tempdir().unwrap();
    let folder = parent.path().join("team");
    fs::create_dir(&folder).unwrap();
    let shared = connect(&a, &folder);
    a.execute(Some(&shared.workspace_token), Access::Write, |store| {
        store.save(data("shared"))
    })
    .unwrap();
    drop(a);
    let away = parent.path().join("away");
    fs::rename(&folder, &away).unwrap();
    let restarted = Runtime::new(root.path().to_owned()).unwrap();
    let status = restarted.status().unwrap();
    assert_eq!(status.mode, "shared");
    assert!(!status.available);
    assert!(status.error.as_ref().is_some_and(|error| !error.is_empty()));
    assert!(restarted
        .execute(Some(&status.workspace_token), Access::CachedRead, |store| {
            store.load()
        })
        .is_err());
    assert!(restarted
        .execute(
            Some(&status.workspace_token),
            Access::Write,
            |_| -> Result<(), String> {
                panic!("a retained checkout must not accept writes while the share is unavailable")
            }
        )
        .is_err());
    fs::rename(&away, &folder).unwrap();
    let recovered = restarted.sync().unwrap();
    assert!(recovered.available);
    assert_eq!(read(&restarted, &recovered.workspace_token), data("shared"));
    let personal = restarted
        .disconnect(Some(&recovered.workspace_token))
        .unwrap();
    assert_eq!(
        read(&restarted, &personal.workspace_token)["reports"][0]["id"],
        "personal"
    );
}

#[test]
fn closing_window_cancels_its_auto_import_lease_while_runtime_is_busy() {
    use std::sync::{mpsc, Arc};
    use std::time::Duration;
    let (_root, runtime) = runtime_fixture();
    let runtime = Arc::new(runtime);
    let token = runtime.status().unwrap().workspace_token;
    let session = runtime
        .execute(Some(&token), Access::Local, |store| {
            store.set_folder_import_session("main", true)
        })
        .unwrap()
        .unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let reader = Arc::clone(&runtime);
    let token2 = token.clone();
    let busy = std::thread::spawn(move || {
        reader.execute(Some(&token2), Access::Read, |_| {
            entered_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            Ok(())
        })
    });
    entered_rx.recv().unwrap();
    let (done_tx, done_rx) = mpsc::channel();
    let closer = Arc::clone(&runtime);
    let closing = std::thread::spawn(move || {
        closer.close_window("main");
        done_tx.send(()).unwrap();
    });
    let cancelled_without_waiting = done_rx.recv_timeout(Duration::from_millis(250)).is_ok();
    release_tx.send(()).unwrap();
    busy.join().unwrap().unwrap();
    closing.join().unwrap();
    assert!(
        cancelled_without_waiting,
        "window teardown must not wait behind a running import"
    );
    runtime
        .execute(Some(&token), Access::Read, |store| {
            let request = folder_import_request(session, store.revision()?);
            let result = store.with_folder_import("main", &request, |_| {
                panic!("a closed window cannot start another import")
            });
            assert_eq!(
                result,
                Err::<(), _>("Автоматический импорт выключен.".into())
            );
            Ok(())
        })
        .unwrap();
}

fn folder_import_request(session: String, revision: i64) -> crate::storage::FolderImportRequest {
    // This exercises session ownership before any workbook is opened.
    crate::storage::FolderImportRequest {
        session,
        folder: "test-excel".into(),
        revision,
        name: "report.xlsx".into(),
        signature: "test-signature".into(),
    }
}

#[test]
fn shared_write_preserves_auto_import_session_and_does_not_reuse_its_token() {
    let (_root, runtime) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let team = connect(&runtime, folder.path());
    let token = &team.workspace_token;
    let session = runtime
        .execute(Some(token), Access::Local, |store| {
            store.set_folder_import_session("main", true)
        })
        .unwrap()
        .unwrap();

    runtime
        .execute(Some(token), Access::Write, |store| {
            let request = folder_import_request(session.clone(), store.revision()?);
            store.with_folder_import("main", &request, |_| store.save(data("team")))
        })
        .unwrap();

    let current = runtime.status().unwrap();
    runtime
        .execute(Some(&current.workspace_token), Access::Local, |store| {
            let request = folder_import_request(session.clone(), store.revision()?);
            store.with_folder_import("main", &request, |_| Ok(()))?;
            let renewed = store.set_folder_import_session("main", true)?.unwrap();
            assert_ne!(renewed, session);
            assert!(store
                .with_folder_import("main", &request, |_| Ok(()))
                .is_err());
            Ok(())
        })
        .unwrap();
}

#[test]
fn confirmed_share_cannot_silently_roll_back_to_empty_after_poll_restart_or_reconnect() {
    let (root, runtime) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let team = connect(&runtime, folder.path());
    runtime
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            store.save(data("confirmed"))
        })
        .unwrap();
    let snapshot = fs::read_dir(folder.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|s| s == "snapshot"))
        .unwrap();
    let bytes = fs::read(&snapshot).unwrap();
    fs::remove_file(&snapshot).unwrap();
    let missing = runtime.sync().unwrap();
    assert!(
        !missing.available,
        "a disappeared generation is not a new empty team"
    );
    assert!(missing.error.unwrap().contains("поколен"));
    drop(runtime);
    let restarted = Runtime::new(root.path().to_owned()).unwrap();
    assert!(!restarted.status().unwrap().available);
    restarted.grant(folder.path().to_owned()).unwrap();
    assert!(restarted.connect(folder.path()).is_err());
    assert!(!restarted.status().unwrap().available);
    fs::write(snapshot, bytes).unwrap();
    let restored = restarted.sync().unwrap();
    assert!(restored.available);
    assert_eq!(
        read(&restarted, &restored.workspace_token)["reports"][0]["id"],
        "confirmed"
    );
}

#[test]
fn durable_pending_retries_after_restart_without_reapplying_the_mutation() {
    let (root, runtime) = runtime_fixture();
    let parent = tempfile::tempdir().unwrap();
    let folder = parent.path().join("team");
    let away = parent.path().join("away");
    fs::create_dir(&folder).unwrap();
    let team = connect(&runtime, &folder);
    let result = runtime.execute(Some(&team.workspace_token), Access::Write, |store| {
        store.save(data("once"))?;
        fs::rename(&folder, &away).unwrap();
        Ok(())
    });
    assert!(result.is_err());
    assert!(runtime.status().unwrap().pending);
    drop(runtime);
    let restarted = Runtime::new(root.path().to_owned()).unwrap();
    assert_eq!(restarted.status().unwrap().mode, "shared");
    assert!(restarted.status().unwrap().pending);
    assert!(!restarted.status().unwrap().available);
    fs::rename(&away, &folder).unwrap();
    let synced = restarted.sync().unwrap();
    assert!(!synced.pending);
    assert!(synced.available);
    assert_eq!(synced.generation, Some(1));
    assert_eq!(
        read(&restarted, &synced.workspace_token)["reports"][0]["id"],
        "once"
    );
    // Exactly one snapshot, its index, and the publication lock remain.
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
    assert_eq!(shared_folder::head(&folder).unwrap(), 1);
}

#[test]
fn remapped_share_with_same_or_higher_generation_does_not_replace_the_trusted_team() {
    for other_generations in [1, 2] {
        let (_root, runtime) = runtime_fixture();
        let (_other_root, other) = runtime_fixture();
        let parent = tempfile::tempdir().unwrap();
        let folder = parent.path().join("team");
        let replacement = parent.path().join("replacement");
        fs::create_dir(&folder).unwrap();
        fs::create_dir(&replacement).unwrap();
        let selected = connect(&runtime, &folder);
        runtime
            .execute(Some(&selected.workspace_token), Access::Write, |store| {
                store.save(data("trusted"))
            })
            .unwrap();
        let peer = connect(&other, &replacement);
        for _ in 0..other_generations {
            other
                .execute(Some(&peer.workspace_token), Access::Write, |store| {
                    store.save(data("different-team"))
                })
                .unwrap();
        }
        fs::rename(&folder, parent.path().join("original")).unwrap();
        fs::rename(&replacement, &folder).unwrap();
        let status = runtime.sync().unwrap();
        assert!(
            !status.available,
            "a remapped share is not the same trusted team even when its generation is higher"
        );
        assert!(runtime
            .execute(Some(&status.workspace_token), Access::Read, |store| store
                .load())
            .is_err());
    }
}

#[test]
fn competing_publication_is_not_success_and_explicit_discard_keeps_remote_winner() {
    let (_a, a) = runtime_fixture();
    let (_b, b) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let client = connect(&a, folder.path());
    let peer = connect(&b, folder.path());
    let result = a.execute(Some(&client.workspace_token), Access::Write, |store| {
        store.save(data("unpublished"))?;
        b.execute(Some(&peer.workspace_token), Access::Write, |other| {
            other.save(data("winner"))
        })?;
        Ok(())
    });
    assert!(result.is_err());
    let pending = a.status().unwrap();
    assert!(pending.pending);
    assert!(!pending.available);
    assert!(a
        .execute(Some(&pending.workspace_token), Access::Read, |store| store
            .load())
        .is_err());
    let still_pending = a.sync().unwrap();
    assert!(still_pending.pending);
    let refreshed = a
        .discard_pending(Some(&still_pending.workspace_token))
        .unwrap();
    assert!(!refreshed.pending);
    assert!(refreshed.available);
    assert_eq!(refreshed.generation, Some(1));
    assert_eq!(
        read(&a, &refreshed.workspace_token)["reports"][0]["id"],
        "winner"
    );
    let state = a.state.read().unwrap();
    let cache = a.cache_dir(&state).unwrap();
    assert!(fs::read_dir(cache).unwrap().any(|entry| entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with("abandoned-")));
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 3);
    assert_eq!(shared_folder::head(folder.path()).unwrap(), 1);
}

#[test]
fn concurrent_local_mutations_are_serialized_and_publish_each_latest_state() {
    use std::sync::{Arc, Barrier};
    let (_root, runtime) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let selected = connect(&runtime, folder.path());
    let runtime = Arc::new(runtime);
    let barrier = Arc::new(Barrier::new(2));
    std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for id in ["one", "two"] {
            let runtime = Arc::clone(&runtime);
            let barrier = Arc::clone(&barrier);
            let token = selected.workspace_token.clone();
            workers.push(scope.spawn(move || {
                barrier.wait();
                runtime.execute(Some(&token), Access::Write, |store| {
                    let mut value = store.load()?;
                    value["reports"]
                        .as_array_mut()
                        .unwrap()
                        .push(data(id)["reports"][0].clone());
                    store.save(value)
                })
            }));
        }
        for worker in workers {
            worker.join().unwrap().unwrap();
        }
    });
    assert_eq!(runtime.status().unwrap().generation, Some(2));
    let value = read(&runtime, &selected.workspace_token);
    let mut ids: Vec<_> = value["reports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|report| report["id"].as_str().unwrap())
        .collect();
    ids.sort();
    assert_eq!(ids, ["one", "two"]);
}

#[test]
fn ungranted_folder_and_missing_workspace_token_never_run_data_commands() {
    let (_root, runtime) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    assert!(runtime.connect(folder.path()).is_err());
    assert_eq!(runtime.status().unwrap().mode, "personal");
    let mut ran = false;
    assert!(runtime
        .execute(None, Access::Write, |_| {
            ran = true;
            Ok(())
        })
        .is_err());
    assert!(!ran);
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
}

#[test]
fn bulk_group_removal_publishes_once_for_both_clients_without_changing_reports() {
    use super::super::ManagementJob;

    let (writer_root, writer) = runtime_fixture();
    let (_reader_root, reader) = runtime_fixture();
    let share = tempfile::tempdir().unwrap();
    let team = connect(&writer, share.path());
    let initial = writer
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            let mut payload = data("retained");
            payload["settings"]["groups"] = json!([
                {"id":"first","name":"First","works":["one"]},
                {"id":"second","name":"Second","works":["two"]}
            ]);
            store.save(payload.clone())?;
            Ok(payload)
        })
        .unwrap();
    let second = connect(&reader, share.path());
    let generation = second.generation.unwrap();
    let backup = writer_root.path().join("before-groups.sqlite3");
    let revision = writer
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            let revision = store.revision()?;
            store.management_index_settings(revision, &ManagementJob::new())?;
            let receipt = store.unified_delete_groups(revision, None, 2, Some(&backup), true)?;
            Ok(receipt.revision)
        })
        .unwrap();
    let second = reader.sync().unwrap();
    assert_eq!(second.generation, Some(generation + 1));
    let mut expected = initial;
    expected["settings"]["groups"] = json!([]);
    assert_eq!(read(&reader, &second.workspace_token), expected);
    assert_eq!(read(&writer, &team.workspace_token), expected);
    assert!(backup.is_file());
    assert!(writer
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            store.unified_delete_groups(revision - 1, None, 2, Some(&backup), true)
        })
        .is_err());
    assert_eq!(reader.sync().unwrap().generation, second.generation);
}

pub(in crate::storage) fn verify_nested_group_edits_between_clients(share: &Path) {
    use super::super::{GroupTreeEdit, ManagementJob};

    let (_writer_root, writer) = runtime_fixture();
    let (_reader_root, reader) = runtime_fixture();
    let team = connect(&writer, share);
    let mut initial = data("retained");
    initial["reports"][0]["rows"] = json!([
        {"organization":"A","work":"Known","count":4,"amount":15},
        {"organization":"A","work":"Incomplete","count":2,"amount":null}
    ]);
    initial["settings"]["groups"] = json!([
        {"id":"root","name":"Root","works":["Known"]},
        {"id":"alternate","name":"Alternate","works":["Incomplete"]}
    ]);
    let initial_revision = writer
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            store.save(initial.clone())?;
            store.revision()
        })
        .unwrap();
    let peer = connect(&reader, share);
    let generation = peer.generation.unwrap();

    let create_child = |revision, parent: &str, id: &str, name: &str| {
        writer
            .execute(Some(&team.workspace_token), Access::Write, |store| {
                store.management_index_settings(revision, &ManagementJob::new())?;
                let parent = store
                    .management_group_page(revision, "", None, 50)?
                    .into_iter()
                    .find(|row| row.id == parent)
                    .unwrap()
                    .handle;
                let receipt = store.unified_group_tree_edit(
                    revision,
                    GroupTreeEdit::Create {
                        id: id.into(),
                        name: name.into(),
                        parent: Some(parent),
                    },
                )?;
                Ok(receipt.revision)
            })
            .unwrap()
    };
    let branch_revision = create_child(initial_revision, "root", "branch", "Branch");
    assert_eq!(writer.status().unwrap().generation, Some(generation + 1));
    let revision = create_child(branch_revision, "branch", "leaf", "Leaf");
    assert!(revision > branch_revision && branch_revision > initial_revision);

    let peer = reader.sync().unwrap();
    assert_eq!(peer.generation, Some(generation + 2));
    let received = read(&reader, &peer.workspace_token);
    assert_eq!(received["reports"], initial["reports"]);
    assert_eq!(
        received["settings"]["workGroupTreeParents"],
        json!([
            {"child":"branch","parent":"root"},
            {"child":"leaf","parent":"branch"}
        ])
    );
    let (branch, alternate) = reader
        .execute(Some(&peer.workspace_token), Access::Read, |store| {
            assert_eq!(store.revision()?, revision);
            store.management_index_settings(revision, &ManagementJob::new())?;
            let roots = store.unified_management_page(revision, "group_tree", "", None, 0, 50)?;
            assert_eq!(roots.total, 2);
            let root = roots
                .rows
                .iter()
                .find(|row| row.id.as_deref() == Some("root"))
                .unwrap();
            assert_eq!(root.children, Some(1));
            let root = root.handle.as_ref().unwrap().parse().unwrap();
            let children =
                store.unified_management_page(revision, "group_tree", "", Some(root), 0, 50)?;
            assert_eq!(children.total, 1);
            let branch = &children.rows[0];
            assert_eq!(branch.id.as_deref(), Some("branch"));
            assert_eq!(branch.children, Some(1));
            let branch = branch.handle.as_ref().unwrap().parse().unwrap();
            let leaves =
                store.unified_management_page(revision, "group_tree", "", Some(branch), 0, 50)?;
            assert_eq!(leaves.total, 1);
            assert_eq!(leaves.rows[0].id.as_deref(), Some("leaf"));
            let alternate = roots
                .rows
                .iter()
                .find(|row| row.id.as_deref() == Some("alternate"))
                .unwrap()
                .handle
                .as_ref()
                .unwrap()
                .parse()
                .unwrap();
            Ok((branch, alternate))
        })
        .unwrap();

    let move_branch = |revision| {
        reader.execute(Some(&peer.workspace_token), Access::Write, |store| {
            let receipt = store.unified_group_tree_edit(
                revision,
                GroupTreeEdit::Move {
                    group: branch,
                    parent: Some(alternate),
                },
            )?;
            Ok(receipt.revision)
        })
    };
    assert!(move_branch(branch_revision).is_err());
    assert_eq!(reader.status().unwrap().generation, peer.generation);
    let moved_revision = move_branch(revision).unwrap();
    assert!(moved_revision > revision);

    let refreshed = writer.sync().unwrap();
    assert_eq!(refreshed.generation, Some(generation + 3));
    let received = read(&writer, &refreshed.workspace_token);
    assert_eq!(received["reports"], initial["reports"]);
    let parent_links = received["settings"]["workGroupTreeParents"]
        .as_array()
        .unwrap();
    assert_eq!(parent_links.len(), 2);
    assert!(parent_links.contains(&json!({"child":"branch","parent":"alternate"})));
    assert!(parent_links.contains(&json!({"child":"leaf","parent":"branch"})));
    // Pull restores the client's separate local config after installing the
    // published snapshot. Its kv insert increments the local revision once.
    assert_eq!(
        writer
            .execute(Some(&refreshed.workspace_token), Access::Read, |store| {
                store.revision()
            })
            .unwrap(),
        moved_revision + 1
    );
}
