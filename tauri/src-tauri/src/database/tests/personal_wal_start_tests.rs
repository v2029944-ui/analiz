use super::*;
use std::{
    env,
    process::{self, Command},
};

const CHILD_ROOT: &str = "ANALIZ_TEST_PERSONAL_WAL_ROOT";
const CHILD_ACTION: &str = "ANALIZ_TEST_PERSONAL_WAL_ACTION";

fn payload(amount: i64, organization_name: &str) -> Value {
    json!({
        "reports":[{"id":"day","type":"day","start":"2024-01-01","end":"2024-01-01","rows":[
            {"work":"Ремонт","organization":"СМУ16","count":1,"amount":amount}]}],
        "settings":{"orgNames":["СМУ16",organization_name,"ТРАК","ЦЕНТР"],"groups":[],"catalog":[]}
    })
}

fn make_reviewed_reserve(root: &Path, tag: &str) -> Witness {
    let profile = fs::canonicalize(root).unwrap();
    let reserve = profile.join(format!(
        "{RESERVE_PREFIX}{}{tag}.sqlite3",
        profile_prefix(&profile)
    ));
    let online = profile.join(format!("online-{tag}.sqlite3"));
    let store = Storage::new_personal(profile).unwrap();
    store.backup_sqlite_verified(&online).unwrap();
    let digest = store.restore_preview(&online).unwrap().verification;
    store
        .restore_verified_copy(&online, &digest, &reserve)
        .unwrap();
    inspect(&reserve).unwrap()
}

fn arm_from_live(root: &Path) -> Witness {
    let witness = make_reviewed_reserve(root, "confirmation");
    arm_activation(root, "confirmation", &witness.digest).unwrap();
    witness
}

fn save(root: &Path, data: Value) {
    Storage::new(root.into()).unwrap().save(data).unwrap();
}

fn assert_data(path: &Path, expected: &Witness, value: f64, setting: &str) {
    assert_eq!(&inspect(path).unwrap(), expected);
    let conn = personal_parts::open_sealed_snapshot(path).unwrap();
    let amount = conn
        .query_row("SELECT amount FROM report_rows", [], |r| r.get::<_, f64>(0))
        .unwrap();
    let settings = conn
        .query_row("SELECT json FROM kv WHERE name='settings'", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap();
    assert_eq!(amount, value);
    assert_eq!(
        serde_json::from_str::<Value>(&settings).unwrap()["orgNames"][1],
        setting
    );
}

fn assert_old_refuses(root: &Path) {
    let problem = if let Some(path) = env::var_os("ANALIZ_TEST_LEGACY_11316_PROBE") {
        let result = Command::new(path).arg(root).arg("open").output().unwrap();
        assert!(!result.status.success(), "{result:?}");
        String::from_utf8(result.stderr).unwrap()
    } else {
        let _lease = AppRestoreLock::acquire(root).unwrap();
        apply_pending_restore_or_open_original(root).unwrap_err()
    };
    assert!(problem.contains("запрос восстановления"), "{problem}");
}

fn run_child(root: &Path, action: &str, code: i32) {
    let module = module_path!().split_once("::").unwrap().1;
    let result = Command::new(env::current_exe().unwrap())
        .args(["--exact", &format!("{module}::child_action"), "--nocapture"])
        .env(CHILD_ROOT, root)
        .env(CHILD_ACTION, action)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(code), "{action}: {result:?}");
}

#[test]
fn child_action() {
    let Some(root) = env::var_os(CHILD_ROOT).map(PathBuf::from) else {
        return;
    };
    let action = env::var(CHILD_ACTION).unwrap();
    reopen_tests::startup_child_action(&root, &action);
    if action == "leave-ordinary-wal" {
        save(&root, payload(100, "Авто"));
        let live = root.join(LIVE);
        let keeper = Connection::open(&live).unwrap();
        keeper
            .execute_batch("PRAGMA wal_autocheckpoint=0; BEGIN;")
            .unwrap();
        assert_eq!(
            keeper
                .query_row("SELECT amount FROM report_rows", [], |r| r.get::<_, f64>(0))
                .unwrap(),
            100.
        );
        save(&root, payload(124, "Авто из WAL"));
        arm_from_live(&root);
        assert!(
            fs::metadata(root.join("reports.sqlite3-wal"))
                .unwrap()
                .len()
                > 0
        );
        keeper.execute_batch("ROLLBACK").unwrap();
        let writer = Connection::open(&live).unwrap();
        writer
            .execute_batch("BEGIN IMMEDIATE; UPDATE report_rows SET amount=999;")
            .unwrap();
        process::exit(73);
    }
    startup_with_boundary(&root, |boundary| {
        if format!("{boundary:?}") == action {
            process::exit(74);
        }
    })
    .unwrap();
    panic!("requested boundary was not reached");
}

#[test]
fn parts_only_starts_empty_and_preserves_both_source_ids_and_names_on_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let lease = AppRestoreLock::acquire_parts_only(root).unwrap();
    assert!(AppRestoreLock::acquire_parts_only(root).is_err());
    let store = Storage::new_personal(root.into()).unwrap();
    lease.bind_personal_excel(&store).unwrap();
    let mut conn = lease.open_personal_parts_writer(&store).unwrap();
    assert_eq!(read_schema_version(&conn).unwrap(), 6);
    assert_eq!(
        conn.pragma_query_value(None, "journal_mode", |row| row.get::<_, String>(0))
            .unwrap(),
        "wal"
    );
    assert_eq!(
        conn.query_row("SELECT count(*) FROM reports", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    let sources = part_sources::PartsSource::list(&conn).unwrap();
    assert_eq!(sources.len(), 2);
    assert_ne!(sources[0].id, sources[1].id);
    let revision = read_model::revision(&conn).unwrap();
    report_parts::rename_source(&mut conn, revision, &sources[0].id, "Север").unwrap();
    drop(conn);
    drop(lease);

    let lease = AppRestoreLock::acquire_parts_only(root).unwrap();
    lease.bind_personal_excel(&store).unwrap();
    let conn = lease.open_personal_parts_writer(&store).unwrap();
    let reopened = part_sources::PartsSource::list(&conn).unwrap();
    assert_eq!(reopened[0].name, "Север");
    assert_eq!(reopened[0].id, sources[0].id);
    assert_eq!(reopened[1].id, sources[1].id);
    conn.execute("DELETE FROM report_data_sources WHERE slot=2", [])
        .unwrap();
    drop(conn);
    drop(lease);
    assert!(AppRestoreLock::acquire_parts_only(root).is_err());
}

#[test]
fn parts_only_refuses_legacy_databases_without_creating_wal_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let live = root.join(LIVE);
    save(root, payload(100, "Личная база v4"));
    for version in [4, 5] {
        Connection::open(&live)
            .unwrap()
            .pragma_update(None, "user_version", version)
            .unwrap();
        let before = fs::read(&live).unwrap();
        assert!(AppRestoreLock::acquire_parts_only(root).is_err());
        assert_eq!(fs::read(&live).unwrap(), before);
        personal_parts::require_no_journal(&live).unwrap();
    }
}

#[test]
fn parts_only_refuses_orphan_files_without_creating_a_database() {
    for name in [
        "reports.sqlite3-wal",
        "reports.sqlite3-shm",
        "reports.sqlite3-journal",
        "reports.json",
        "desktop-config.json",
        ".analiz-restore-previous-test.sqlite3",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let orphan = dir.path().join(name);
        fs::write(&orphan, b"unchanged").unwrap();
        assert!(
            AppRestoreLock::acquire_parts_only(dir.path()).is_err(),
            "{name}"
        );
        assert_eq!(fs::read(orphan).unwrap(), b"unchanged");
        assert!(!dir.path().join(LIVE).exists());
    }
}

#[test]
fn parts_snapshot_returns_a_read_only_connection_outside_a_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let _lease = AppRestoreLock::acquire_parts_only(root).unwrap();
    let mut conn = personal_parts::open_parts_snapshot(&root.join(LIVE)).unwrap();
    assert!(
        conn.is_autocommit(),
        "snapshot still holds a read transaction"
    );
    let tx = conn.transaction().unwrap();
    report_parts::check_personal_excel_schema(&tx).unwrap();
    assert!(tx.execute("DELETE FROM reports", []).is_err());
    tx.commit().unwrap();
    assert!(conn.is_autocommit());
}

#[test]
fn parts_restore_reopens_live_in_wal_full_and_keeps_archives_sealed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let backup = root.join("reviewed.sqlite3");
    let request = {
        let lease = AppRestoreLock::acquire_parts_only(&root).unwrap();
        let store = Storage::new_personal(root.clone()).unwrap();
        lease.bind_personal_excel(&store).unwrap();
        let revision = store.backup_sqlite_verified(&backup).unwrap();
        let digest = store.parts_backup_preview(&backup).unwrap().verification;
        let mut writer = lease.open_personal_parts_writer(&store).unwrap();
        let source = part_sources::PartsSource::list(&writer).unwrap().remove(0);
        report_parts::rename_source(&mut writer, revision, &source.id, "Поздняя правка").unwrap();
        drop(writer);
        lease
            .schedule_parts_restore(&store, &backup, &digest, store.revision().unwrap())
            .unwrap();
        read_request(&root).unwrap().unwrap()
    };
    let (candidate, retained) = request.paths(&root).unwrap();
    let reserve = reserve_for(&root, &request).unwrap();
    let originals = [&backup, &candidate, &reserve].map(|path| fs::read(path).unwrap());

    for first_start in [true, false] {
        let (lease, launch) = AppRestoreLock::acquire_for_parts_startup(&root).unwrap();
        assert_eq!(launch.is_some_and(|info| info.restored), first_start);
        assert!(!request_file(&root).exists());
        let store = Storage::new_personal(root.clone()).unwrap();
        lease.bind_personal_excel(&store).unwrap();
        let writer = lease.open_personal_parts_writer(&store).unwrap();
        assert_eq!(witness(&writer).unwrap(), request.incoming);
        let sync: i64 = writer
            .pragma_query_value(None, "synchronous", |r| r.get(0))
            .unwrap();
        let mode: String = writer
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        assert_eq!(sync, 2, "personal writer must use FULL");
        assert_eq!(mode, "wal", "active personal v6 must use WAL");
        assert_eq!(inspect(&backup).unwrap(), request.incoming);
        assert_eq!(inspect(&candidate).unwrap(), request.incoming);
        assert_eq!(inspect(&reserve).unwrap(), request.outgoing);
        assert_eq!(inspect(&retained).unwrap(), request.outgoing);
        for (path, bytes) in [&backup, &candidate, &reserve].into_iter().zip(&originals) {
            assert_eq!(&fs::read(path).unwrap(), bytes);
        }
    }
}

#[test]
fn parts_startup_retries_wal_without_replacing_or_mutating_a_linked_backup() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("profile");
    let archive = dir.path().join("backup.sqlite3");
    let lease = AppRestoreLock::acquire_parts_only(&profile).unwrap();
    let store = Storage::new_personal(profile.clone()).unwrap();
    store.backup_sqlite_verified(&archive).unwrap();
    drop(store);
    drop(lease);
    let original = fs::read(&archive).unwrap();

    let linked = dir.path().join("linked");
    fs::create_dir(&linked).unwrap();
    fs::hard_link(&archive, linked.join(LIVE)).unwrap();
    assert!(AppRestoreLock::acquire_for_parts_startup(&linked).is_err());
    assert_eq!(fs::read(&archive).unwrap(), original);
    personal_parts::require_no_journal(&linked.join(LIVE)).unwrap();

    // A sealed live file can remain if the previous startup stopped after
    // clearing the request but before WAL could be enabled.
    let retry = dir.path().join("retry");
    fs::create_dir(&retry).unwrap();
    let live = retry.join(LIVE);
    fs::copy(&archive, &live).unwrap();
    let reader = personal_parts::open_sealed_snapshot(&live).unwrap();
    let expected = witness(&reader).unwrap();
    assert!(AppRestoreLock::acquire_for_parts_startup(&retry).is_err());
    assert_eq!(fs::read(&live).unwrap(), original);
    assert!(!request_file(&retry).exists());
    drop(reader);
    let (_lease, launch) = AppRestoreLock::acquire_for_parts_startup(&retry).unwrap();
    assert!(launch.is_none());
    let active = personal_parts::open_parts_snapshot(&live).unwrap();
    assert_eq!(witness(&active).unwrap(), expected);
    let mode: String = active
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    assert_eq!(fs::read(&archive).unwrap(), original);
}

#[test]
fn parts_backup_restore_is_bound_to_review_and_survives_restart_and_interruption() {
    for interrupt in [
        None,
        Some(Boundary::OutgoingSaved),
        Some(Boundary::LiveReplaced),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let backup = root.join("test-backup.sqlite3");
        let lease = AppRestoreLock::acquire_parts_only(root).unwrap();
        let store = Storage::new_personal(root.into()).unwrap();
        lease.bind_personal_excel(&store).unwrap();
        store.backup_sqlite_verified(&backup).unwrap();
        let digest = store.parts_backup_preview(&backup).unwrap().verification;
        let rev = store.revision().unwrap();
        assert!(lease
            .schedule_parts_restore(&store, &backup, &digest, rev)
            .is_err());
        assert!(!fs::read_dir(root).unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(RESERVE_PREFIX)));
        let mut conn = lease.open_personal_parts_writer(&store).unwrap();
        let source = part_sources::PartsSource::list(&conn).unwrap().remove(0);
        report_parts::rename_source(&mut conn, rev, &source.id, "Изменено").unwrap();
        drop(conn);
        let next = store.revision().unwrap();
        assert!(lease
            .schedule_parts_restore(&store, &backup, &digest, rev)
            .is_err());
        assert!(lease
            .schedule_parts_restore(&store, &backup, &"0".repeat(64), next)
            .is_err());
        assert!(!lease.parts_restore_pending(&store).unwrap());
        for cancel in [true, false] {
            let result = lease
                .schedule_parts_restore(&store, &backup, &digest, next)
                .unwrap();
            assert!(result.restart_required && lease.parts_restore_pending(&store).unwrap());
            assert!(lease.install_update(|| Ok(())).is_err());
            assert!(lease.check_personal_excel(&store).is_err());
            if cancel {
                assert!(lease.cancel_parts_restore(&store).unwrap());
                assert!(!lease.parts_restore_pending(&store).unwrap());
                assert_eq!(store.revision().unwrap(), next);
            }
        }
        let request = read_request(root).unwrap().unwrap();
        let (incoming, retained) = request.paths(root).unwrap();
        drop(store);
        drop(lease);
        assert!(AppRestoreLock::acquire_for_startup(root).is_err());
        if interrupt.is_none() {
            let staged = fs::read(&incoming).unwrap();
            let live_before = fs::read(root.join(LIVE)).unwrap();
            fs::write(&incoming, b"broken staged copy").unwrap();
            assert!(AppRestoreLock::acquire_for_parts_startup(root).is_err());
            assert_eq!(fs::read(root.join(LIVE)).unwrap(), live_before);
            assert!(request_file(root).is_file());
            fs::write(&incoming, staged).unwrap();
        }
        if let Some(stop) = interrupt {
            let canonical = root.canonicalize().unwrap();
            let result = std::panic::catch_unwind(|| {
                apply_request(&canonical, &request, |at| assert_ne!(at, stop)).unwrap()
            });
            assert!(result.is_err() && incoming.exists());
        }
        let (_lock, result) = AppRestoreLock::acquire_for_parts_startup(root).unwrap();
        assert!(result.unwrap().restored);
        assert_eq!(inspect(&retained).unwrap(), request.outgoing);
        let active = personal_parts::open_parts_snapshot(&root.join(LIVE)).unwrap();
        assert_eq!(witness(&active).unwrap(), request.incoming);
        assert_eq!(request.incoming.digest, digest);
        assert!(!request_file(root).exists());
    }
}

#[test]
fn parts_only_never_applies_a_pending_personal_switch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    save(root, payload(100, "До перехода"));
    arm_from_live(root);
    let marker = fs::read(request_file(root)).unwrap();
    let before = fs::read(root.join(LIVE)).unwrap();
    let error = AppRestoreLock::acquire_parts_only(root).err().unwrap();
    assert!(error.contains("запрос восстановления"), "{error}");
    assert_eq!(fs::read(request_file(root)).unwrap(), marker);
    assert_eq!(fs::read(root.join(LIVE)).unwrap(), before);
}

#[test]
fn sealed_switch_can_start_with_a_closed_ordinary_wal_database() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    save(root, payload(100, "Авто"));
    let live = root.join(LIVE);
    let outgoing = arm_from_live(root);
    let request = read_request(root).unwrap().unwrap();
    assert_eq!(&fs::read(&live).unwrap()[18..20], [2, 2]);
    assert_old_refuses(root);

    let (lease, result) = startup(root).unwrap();
    assert!(matches!(result, Startup::PersonalReady(6)));
    assert_eq!(inspect(&live).unwrap(), request.incoming);
    assert_data(&root.join(request.retained_file), &outgoing, 100., "Авто");
    assert!(!request_file(root).exists());
    assert!(!root.join("reports.sqlite3-wal").exists());
    assert!(!root.join("reports.sqlite3-shm").exists());
    assert!(AppRestoreLock::acquire(root).is_err());
    drop(lease);
}

#[test]
fn confirmed_upgrade_from_experimental_v5_keeps_source_ids_and_the_previous_copy() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let live = root.join(LIVE);
    save(root, payload(100, "Исходная настройка"));
    arm_from_live(root);
    drop(AppRestoreLock::acquire_for_startup(root).unwrap());

    // Reconstruct the unreleased v5 shape in the isolated fixture only.
    // The v6 copy helper owns the real migration and integrity checks.
    let mut fixture = Connection::open(&live).unwrap();
    let source_id: String = fixture
        .query_row("SELECT id FROM report_data_sources WHERE slot=2", [], |r| {
            r.get(0)
        })
        .unwrap();
    let revision = read_model::revision(&fixture).unwrap();
    report_parts::apply_day_part(
        &mut fixture,
        revision,
        &report_parts::DayPart {
            day: "2024-01-02",
            source_id: &source_id,
            file_sha256: [2; 32],
            organizations: &["СМУ16"],
            rows: &[report_parts::PartRow {
                organization: "СМУ16",
                work: "Ремонт",
                count: Some(1.),
                amount: None,
            }],
        },
        false,
    )
    .unwrap();
    let rows_schema: String = fixture
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name='daily_report_part_rows'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    fixture
        .execute_batch(&format!(
            "BEGIN;
        DROP TABLE daily_report_part_quality;
        ALTER TABLE daily_report_part_rows RENAME TO fixture_nullable_rows;
        {};
        INSERT INTO daily_report_part_rows SELECT * FROM fixture_nullable_rows;
        DROP TABLE fixture_nullable_rows;
        PRAGMA user_version=5; COMMIT;",
            rows_schema.replace("count REAL,", "count REAL NOT NULL,")
        ))
        .unwrap();
    read_model::allow_missing_amount(&fixture).unwrap();
    read_model::initialize(&fixture).unwrap();
    let mode: String = fixture
        .query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "delete");
    drop(fixture);

    let profile = fs::canonicalize(root).unwrap();
    let reserve = profile.join(format!(
        "{RESERVE_PREFIX}{}upgrade.sqlite3",
        profile_prefix(&profile)
    ));
    fs::copy(&live, &reserve).unwrap();
    let previous = inspect(&reserve).unwrap();
    assert_eq!(previous.schema, 5);
    let original_bytes = fs::read(&reserve).unwrap();
    let lease = AppRestoreLock::acquire(root).unwrap();
    let review = lease
        .review_personal_activation("upgrade", &previous.digest)
        .unwrap();
    assert!(!request_file(root).exists());
    assert_eq!(fs::read(&live).unwrap(), original_bytes);
    lease.confirm_personal_switch(&review).unwrap();
    let request = read_request(root).unwrap().unwrap();
    assert_eq!(request.outgoing, previous);
    assert_eq!(
        (request.incoming.schema, request.incoming.revision),
        (6, previous.revision)
    );
    drop(lease);

    let (_lease, result) = AppRestoreLock::acquire_for_startup(root).unwrap();
    assert!(result.unwrap().message.contains("v6 открыта"));
    assert!(!request_file(root).exists());
    assert_eq!(
        inspect(&root.join(request.retained_file)).unwrap(),
        previous
    );
    assert_eq!(fs::read(&reserve).unwrap(), original_bytes);
    assert_eq!(inspect(&live).unwrap(), request.incoming);
    let upgraded = Storage::new_personal(root.into())
        .unwrap()
        .connect()
        .unwrap();
    let part: (String, Option<f64>, Option<f64>) = upgraded
        .query_row(
            "SELECT source_id,count,amount FROM daily_report_part_rows",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(part, (source_id, Some(1.), None));
}

#[test]
fn confirmed_activation_and_rollback_use_the_app_startup_and_keep_both_versions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let original_data = payload(100, "Исходная настройка");
    save(root, original_data.clone());
    let outgoing = make_reviewed_reserve(root, "activation");
    let (lease, _) = AppRestoreLock::acquire_for_startup(root).unwrap();
    let review = lease
        .review_personal_activation("activation", &outgoing.digest)
        .unwrap();
    lease.confirm_personal_switch(&review).unwrap();
    drop(lease);
    let activation = read_request(root).unwrap().unwrap();
    assert_old_refuses(root);

    let (lease, result) = AppRestoreLock::acquire_for_startup(root).unwrap();
    assert!(result.unwrap().message.contains("v6 открыта"));
    assert_eq!(inspect(&root.join(LIVE)).unwrap(), activation.incoming);
    assert_data(
        &root.join(&activation.retained_file),
        &outgoing,
        100.,
        "Исходная настройка",
    );
    assert!(AppRestoreLock::acquire(root).is_err());
    drop(lease);

    if let Some(probe) = env::var_os("ANALIZ_TEST_LEGACY_11316_PROBE") {
        let old = Command::new(probe).arg(root).arg("open").output().unwrap();
        assert!(!old.status.success(), "{old:?}");
        assert!(
            String::from_utf8_lossy(&old.stderr).contains("новее"),
            "{old:?}"
        );
    }
    let (lease, result) = AppRestoreLock::acquire_for_startup(root).unwrap();
    assert!(result.is_none());
    let local = Storage::new_personal(root.into()).unwrap();
    assert_eq!(local.load().unwrap(), original_data);
    // Only the disposable test profile has v6 edits. The application still
    // keeps the native personal v6 write gate closed.
    let mut fixture = Connection::open(root.join(LIVE)).unwrap();
    let source_b: String = fixture
        .query_row(
            "SELECT id FROM report_data_sources WHERE slot=2",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let revision = read_model::revision(&fixture).unwrap();
    report_parts::apply_day_part(
        &mut fixture,
        revision,
        &report_parts::DayPart {
            day: "2024-01-02",
            source_id: &source_b,
            file_sha256: [2; 32],
            organizations: &["СМУ16"],
            rows: &[report_parts::PartRow {
                organization: "СМУ16",
                work: "Ремонт",
                count: None,
                amount: Some(60.),
            }],
        },
        false,
    )
    .unwrap();
    fixture
        .execute(
            "UPDATE kv SET json=?1 WHERE name='settings'",
            [payload(0, "Настройка v6")["settings"].to_string()],
        )
        .unwrap();
    drop(fixture);
    drop(local);
    drop(lease);

    let reviewed_v6 = make_reviewed_reserve(root, "rollback");
    assert!(arm_rollback(
        root,
        "rollback",
        &outgoing.digest,
        &activation.retained_file,
        &outgoing.digest
    )
    .is_err());
    assert!(arm_rollback(
        root,
        "rollback",
        &reviewed_v6.digest,
        &activation.retained_file,
        &reviewed_v6.digest
    )
    .is_err());
    assert!(!request_file(root).exists());
    let lease = AppRestoreLock::acquire(root).unwrap();
    let review = lease
        .review_personal_rollback(
            "rollback",
            &reviewed_v6.digest,
            &activation.retained_file,
            &outgoing.digest,
        )
        .unwrap();
    lease.confirm_personal_switch(&review).unwrap();
    let second = Connection::open(root.join(LIVE)).unwrap();
    second.busy_timeout(Duration::ZERO).unwrap();
    assert!(second
        .execute_batch("BEGIN IMMEDIATE")
        .unwrap_err()
        .to_string()
        .contains("locked"));
    drop(second);
    drop(lease);
    let rollback = read_request(root).unwrap().unwrap();
    assert_old_refuses(root);
    run_child(root, "OutgoingSaved", 74);
    let marker = fs::read(request_file(root)).unwrap();
    assert!(cancel_reviewed_switch(root)
        .unwrap_err()
        .contains("Переключение уже началось"));
    assert_eq!(fs::read(request_file(root)).unwrap(), marker);
    assert_eq!(inspect(&root.join(LIVE)).unwrap(), reviewed_v6);
    assert_eq!(
        inspect(&root.join(&rollback.retained_file)).unwrap(),
        reviewed_v6
    );
    let (lease, result) = AppRestoreLock::acquire_for_startup(root).unwrap();
    assert!(result.unwrap().message.contains("v4 возвращена"));
    assert_eq!(inspect(&root.join(LIVE)).unwrap(), outgoing);
    let archive = root.join(&rollback.retained_file);
    assert_eq!(inspect(&archive).unwrap(), reviewed_v6);
    let archived = personal_parts::open_sealed_snapshot(&archive).unwrap();
    let part: (Option<f64>, f64) = archived
        .query_row(
            "SELECT count,amount FROM daily_report_part_rows WHERE source_id=?1",
            [&source_b],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let setting: String = archived
        .query_row("SELECT json FROM kv WHERE name='settings'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(part, (None, 60.));
    assert_eq!(
        serde_json::from_str::<Value>(&setting).unwrap()["orgNames"][1],
        "Настройка v6"
    );
    drop(archived);
    drop(lease);

    let (_lease, result) = AppRestoreLock::acquire_for_startup(root).unwrap();
    assert!(result.is_none());
    assert_eq!(
        Storage::new_personal(root.into()).unwrap().load().unwrap(),
        original_data
    );
    assert_eq!(inspect(&archive).unwrap(), reviewed_v6);
    assert_data(
        &root.join(&activation.retained_file),
        &outgoing,
        100.,
        "Исходная настройка",
    );
}

#[test]
fn personal_restore_card_backend_stays_on_v1_and_refuses_v2() {
    use shared_runtime::Access;

    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    let original = payload(100, "Личная база v4");
    save(&root, original.clone());
    let outgoing = make_reviewed_reserve(&root, "card-review");
    let (lease, _) = AppRestoreLock::acquire_for_startup(&root).unwrap();
    let runtime =
        shared_runtime::Runtime::with_cache(root.clone(), root.join("shared-runtime")).unwrap();
    let status = runtime.status().unwrap();
    let token = Some(status.workspace_token.as_str());
    let review = lease
        .review_personal_activation("card-review", &outgoing.digest)
        .unwrap();
    let candidate = root.join(&review.0.incoming_file);
    let reserve = reserve_for(&root, &review.0).unwrap();

    // The existing card can inspect the copy, but its scheduling operation
    // is the v1 path and may not activate the reviewed v6.
    let preview = runtime
        .execute(token, Access::Read, |store| {
            store.restore_preview(&candidate)
        })
        .unwrap();
    assert_eq!(preview.verification, review.0.incoming.digest);
    let rejected = runtime
        .execute(token, Access::PersonalOnly, |store| {
            store.schedule_restore(&candidate, &preview.verification)
        })
        .unwrap_err();
    assert!(
        rejected.contains("Формат резервной копии пока не поддерживается"),
        "{rejected}"
    );
    assert!(!lease.cancel_personal_switch().unwrap());
    assert!(!runtime
        .execute(token, Access::PersonalOnly, Storage::restore_is_pending)
        .unwrap());
    assert!(!request_file(&root).exists());

    lease.confirm_personal_switch(&review).unwrap();
    let marker = fs::read(request_file(&root)).unwrap();
    assert!(runtime
        .execute(token, Access::PersonalOnly, Storage::restore_is_pending)
        .is_err());
    assert!(runtime
        .execute(
            token,
            Access::PersonalOnly,
            Storage::cancel_scheduled_restore
        )
        .is_err());
    assert_eq!(fs::read(request_file(&root)).unwrap(), marker);
    assert!(lease.cancel_personal_switch().unwrap());
    assert!(!request_file(&root).exists());
    assert!(!runtime
        .execute(token, Access::PersonalOnly, Storage::restore_is_pending)
        .unwrap());
    assert_eq!(
        runtime.execute(token, Access::Read, Storage::load).unwrap(),
        original
    );
    assert_eq!(inspect(&reserve).unwrap(), outgoing);
    assert_eq!(inspect(&candidate).unwrap(), review.0.incoming);
    assert!(!root.join(review.0.retained_file).exists());
}

#[test]
fn cancel_unstarted_switch_keeps_live_wal_and_verified_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let data = payload(100, "Без переключения");
    save(root, data.clone());
    let outgoing = arm_from_live(root);
    let request = read_request(root).unwrap().unwrap();
    let reserve = reserve_for(&fs::canonicalize(root).unwrap(), &request).unwrap();
    let live = root.join(LIVE);
    let bytes = fs::read(&live).unwrap();
    assert!(cancel_reviewed_switch(root).unwrap());
    assert!(!cancel_reviewed_switch(root).unwrap());
    assert!(!request_file(root).exists());
    assert!(!root.join(&request.retained_file).exists());
    assert_eq!(fs::read(&live).unwrap(), bytes);
    assert_eq!(inspect(&reserve).unwrap(), outgoing);
    assert_eq!(
        inspect(&root.join(request.incoming_file)).unwrap(),
        request.incoming
    );
    let (_lease, result) = AppRestoreLock::acquire_for_startup(root).unwrap();
    assert!(result.is_none());
    assert_eq!(
        Storage::new_personal(root.into()).unwrap().load().unwrap(),
        data
    );
}

#[test]
fn normal_startup_refuses_unwritable_backup_destination_and_keeps_request() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    save(root, payload(100, "Сохранено"));
    let outgoing = arm_from_live(root);
    let request = read_request(root).unwrap().unwrap();
    let blocker = root.join(&request.retained_file);
    fs::create_dir(&blocker).unwrap();
    let live = fs::read(root.join(LIVE)).unwrap();
    let marker = fs::read(request_file(root)).unwrap();
    assert!(AppRestoreLock::acquire_for_startup(root).is_err());
    assert!(cancel_reviewed_switch(root).is_err());
    assert_eq!(fs::read(root.join(LIVE)).unwrap(), live);
    assert_eq!(fs::read(request_file(root)).unwrap(), marker);
    assert_eq!(
        inspect(&root.join(&request.incoming_file)).unwrap(),
        request.incoming
    );
    fs::remove_dir(&blocker).unwrap();
    let (_lease, result) = AppRestoreLock::acquire_for_startup(root).unwrap();
    assert!(result.unwrap().restored);
    assert_data(&blocker, &outgoing, 100., "Сохранено");
}

#[test]
fn live_confirmation_blocks_writers_and_indexing_without_blocking_cancel() {
    use shared_runtime::Access;
    use std::sync::mpsc;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let original = payload(100, "Подтверждённая настройка");
    save(root, original.clone());
    let outgoing = make_reviewed_reserve(root, "barrier");
    let (lease, _) = AppRestoreLock::acquire_for_startup(root).unwrap();
    let runtime =
        shared_runtime::Runtime::with_cache(root.into(), root.join("shared-runtime")).unwrap();
    let token = runtime.status().unwrap().workspace_token;
    let review = lease
        .review_personal_activation("barrier", &outgoing.digest)
        .unwrap();
    lease.confirm_personal_switch(&review).unwrap();
    assert!(AppRestoreLock::acquire(root)
        .err()
        .unwrap()
        .contains("Другой экземпляр"));

    let second = Connection::open(root.join(LIVE)).unwrap();
    second.busy_timeout(Duration::ZERO).unwrap();
    assert!(second
        .execute_batch("BEGIN IMMEDIATE")
        .unwrap_err()
        .to_string()
        .contains("locked"));
    let (send, result) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let indexed = runtime.execute(Some(&token), Access::CachedIndex, |store| {
            store.analysis_index_settings(outgoing.revision)
        });
        send.send(indexed).unwrap();
    });
    let refusal = result
        .recv_timeout(Duration::from_secs(12))
        .unwrap()
        .unwrap_err();
    assert!(refusal.contains("locked"), "{refusal}");
    worker.join().unwrap();

    let path = request_file(root);
    let verified = fs::read(&path).unwrap();
    let foreign = serde_json::to_vec(&RestoreRequest {
        version: 1,
        stage: ".analiz-restore-stage-foreign.sqlite3".into(),
        previous: ".analiz-restore-previous-foreign.sqlite3".into(),
        safety: ".analiz-restore-safety-foreign.sqlite3".into(),
        digest: "a".repeat(64),
    })
    .unwrap();
    fs::write(&path, &foreign).unwrap();
    assert!(lease
        .cancel_personal_switch()
        .unwrap_err()
        .contains("изменился"));
    assert_eq!(fs::read(&path).unwrap(), foreign);
    assert!(second
        .execute_batch("BEGIN IMMEDIATE")
        .unwrap_err()
        .to_string()
        .contains("locked"));
    fs::write(&path, verified).unwrap();
    assert!(lease.cancel_personal_switch().unwrap());
    assert!(!request_file(root).exists());
    assert_eq!(Storage::new(root.into()).unwrap().load().unwrap(), original);
    assert_eq!(
        inspect(&root.join(&review.0.incoming_file)).unwrap(),
        review.0.incoming
    );
    second.execute_batch("BEGIN IMMEDIATE; ROLLBACK").unwrap();
    drop(second);
    save(root, payload(101, "Запись после отмены"));
}

#[test]
fn confirmation_rechecks_profile_revision_and_both_copies_before_publishing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    save(root, payload(100, "Первоначальная"));
    let outgoing = make_reviewed_reserve(root, "binding");
    let lease = AppRestoreLock::acquire(root).unwrap();
    let review = lease
        .review_personal_activation("binding", &outgoing.digest)
        .unwrap();
    let other = tempfile::tempdir().unwrap();
    let other_lease = AppRestoreLock::acquire(other.path()).unwrap();
    assert!(other_lease
        .confirm_personal_switch(&review)
        .unwrap_err()
        .contains("другому профилю"));
    let candidate = root.join(&review.0.incoming_file);
    let held = root.join("held-candidate.sqlite3");
    fs::rename(&candidate, &held).unwrap();
    assert!(lease.confirm_personal_switch(&review).is_err());
    fs::rename(held, &candidate).unwrap();
    let reserve = reserve_for(&lease.root, &review.0).unwrap();
    let held = root.join("held-reserve.sqlite3");
    fs::rename(&reserve, &held).unwrap();
    assert!(lease.confirm_personal_switch(&review).is_err());
    fs::rename(held, &reserve).unwrap();

    save(root, payload(120, "Новая настройка"));
    assert!(lease
        .confirm_personal_switch(&review)
        .unwrap_err()
        .contains("отпечаток"));
    assert!(!request_file(root).exists());
    assert_eq!(inspect(&reserve).unwrap(), outgoing);
    assert_eq!(inspect(&candidate).unwrap(), review.0.incoming);
    save(root, payload(125, "Запись всё ещё доступна"));
}

#[test]
fn stale_intent_after_a_failed_restart_can_be_safely_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    save(root, payload(100, "Исходная настройка"));
    let outgoing = make_reviewed_reserve(root, "stale");
    let lease = AppRestoreLock::acquire(root).unwrap();
    let review = lease
        .review_personal_activation("stale", &outgoing.digest)
        .unwrap();
    lease.confirm_personal_switch(&review).unwrap();
    drop(lease);

    let updated = payload(120, "Изменено после остановки");
    save(root, updated.clone());
    assert!(AppRestoreLock::acquire_for_startup(root)
        .err()
        .unwrap()
        .contains("отпечаток"));
    let lease = AppRestoreLock::acquire(root).unwrap();
    let before = fs::read(root.join(LIVE)).unwrap();
    assert!(lease.cancel_personal_switch().unwrap());
    assert_eq!(fs::read(root.join(LIVE)).unwrap(), before);
    assert_eq!(Storage::new(root.into()).unwrap().load().unwrap(), updated);
    assert_eq!(
        inspect(&reserve_for(&lease.root, &review.0).unwrap()).unwrap(),
        outgoing
    );
    assert_eq!(
        inspect(&root.join(&review.0.incoming_file)).unwrap(),
        review.0.incoming
    );
    assert!(!root.join(&review.0.retained_file).exists());
    assert!(!request_file(root).exists());
}

#[test]
fn marker_publication_error_keeps_only_an_uncertain_confirmation_reserved() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    save(root, payload(100, "Данные для восстановления"));
    let outgoing = make_reviewed_reserve(root, "marker-error");
    let lease = AppRestoreLock::acquire(root).unwrap();
    let review = lease
        .review_personal_activation("marker-error", &outgoing.digest)
        .unwrap();
    assert!(lease
        .confirm_personal_switch_with(&review, |_, _| Err("write failed before rename".into()))
        .is_err());
    assert!(!request_file(root).exists());
    let second = Connection::open(root.join(LIVE)).unwrap();
    second.busy_timeout(Duration::ZERO).unwrap();
    second.execute_batch("BEGIN IMMEDIATE; ROLLBACK").unwrap();

    assert!(lease
        .confirm_personal_switch_with(&review, |root, request| {
            publish_request(root, request)?;
            Err("sync failed after rename".into())
        })
        .is_err());
    assert!(request_file(root).exists());
    assert!(second
        .execute_batch("BEGIN IMMEDIATE")
        .unwrap_err()
        .to_string()
        .contains("locked"));
    drop(second);
    drop(lease);
    let (_lease, restored) = AppRestoreLock::acquire_for_startup(root).unwrap();
    assert!(restored.unwrap().restored);
    assert_eq!(inspect(&root.join(LIVE)).unwrap(), review.0.incoming);
    assert_data(
        &root.join(review.0.retained_file),
        &outgoing,
        100.,
        "Данные для восстановления",
    );
}

#[cfg(unix)]
#[test]
fn temporary_directory_write_denial_after_wal_seal_preserves_both_copies() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    save(root, payload(100, "Сохранено"));
    let outgoing = arm_from_live(root);
    let request = read_request(root).unwrap().unwrap();
    let permissions = fs::metadata(root).unwrap().permissions();
    let read_only = fs::Permissions::from_mode(0o500);
    fs::set_permissions(root, read_only.clone()).unwrap();
    let can_write = fs::File::create(root.join("permission-probe")).is_ok();
    fs::set_permissions(root, permissions.clone()).unwrap();
    if can_write {
        // A privileged harness can bypass mode bits. The portable collision
        // test still exercises refusal and retry on such a runner.
        return;
    }

    let result = startup_with_boundary(root, |boundary| {
        if boundary == Boundary::WalSealed {
            fs::set_permissions(root, read_only.clone()).unwrap();
        }
    });
    fs::set_permissions(root, permissions).unwrap();
    let error = result
        .err()
        .expect("the outgoing temporary file could not be written");
    assert!(error.contains("os error 13"), "{error}");
    assert!(request_file(root).exists());
    assert_eq!(inspect(&root.join(LIVE)).unwrap(), outgoing);
    assert_eq!(
        inspect(&root.join(&request.incoming_file)).unwrap(),
        request.incoming
    );
    assert!(!root.join(&request.retained_file).exists());
    let (_lease, result) = AppRestoreLock::acquire_for_startup(root).unwrap();
    assert!(result.unwrap().restored);
    assert_data(
        &root.join(request.retained_file),
        &outgoing,
        100.,
        "Сохранено",
    );
}

#[test]
fn committed_wal_survives_process_exit_and_repeated_startup() {
    for boundary in ["WalCheckpointed", "WalSealed", "LiveReplaced"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        run_child(root, "leave-ordinary-wal", 73);
        let request = read_request(root).unwrap().unwrap();
        assert!(
            fs::metadata(root.join("reports.sqlite3-wal"))
                .unwrap()
                .len()
                > 0
        );
        assert_old_refuses(root);

        run_child(root, boundary, 74);
        assert!(request_file(root).is_file());
        assert_old_refuses(root);
        let (_lease, result) = startup(root).unwrap();
        assert!(matches!(result, Startup::PersonalReady(6)));
        assert_data(&root.join(LIVE), &request.incoming, 124., "Авто из WAL");
        assert_data(
            &root.join(request.retained_file),
            &request.outgoing,
            124.,
            "Авто из WAL",
        );
        assert!(!request_file(root).exists());
        assert!(!root.join("reports.sqlite3-wal").exists());
        assert!(!root.join("reports.sqlite3-shm").exists());
    }
}

#[test]
fn rejects_changed_report_or_setting_and_never_falls_back() {
    for (amount, setting) in [(115, "Авто"), (100, "Переименовано")] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        save(root, payload(100, "Авто"));
        arm_from_live(root);
        save(root, payload(amount, setting));
        let live = root.join(LIVE);
        let before = fs::read(&live).unwrap();
        let marker = fs::read(request_file(root)).unwrap();
        let error = startup(root).err().unwrap();
        assert!(error.contains("отпечаток"), "{error}");
        assert_eq!(fs::read(&live).unwrap(), before);
        assert_eq!(fs::read(request_file(root)).unwrap(), marker);
        assert_old_refuses(root);
    }
}

#[test]
fn rejects_an_active_lease_and_an_independent_sqlite_reader() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    save(root, payload(100, "Авто"));
    arm_from_live(root);
    let lease = AppRestoreLock::acquire(root).unwrap();
    let error = startup(root).err().unwrap();
    assert!(error.contains("Другой экземпляр"), "{error}");
    drop(lease);

    let reader = Connection::open(root.join(LIVE)).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    assert_eq!(read_schema_version(&reader).unwrap(), 4);
    let error = startup(root).err().unwrap();
    assert!(error.to_lowercase().contains("locked"), "{error}");
    assert!(request_file(root).exists());
    drop(reader);

    assert!(matches!(
        startup(root).unwrap().1,
        Startup::PersonalReady(6)
    ));
}

#[test]
fn copied_intent_for_another_profile_and_missing_wal_do_not_switch() {
    let original = tempfile::tempdir().unwrap();
    let root = original.path();
    run_child(root, "leave-ordinary-wal", 73);
    let request = read_request(root).unwrap().unwrap();
    let copy = tempfile::tempdir().unwrap();
    // Deliberately omit WAL from this broken test input. It is never a reserve.
    fs::copy(root.join(LIVE), copy.path().join(LIVE)).unwrap();
    fs::copy(request_file(root), request_file(copy.path())).unwrap();
    let error = startup(copy.path()).err().unwrap();
    assert!(error.contains("другому профилю"), "{error}");

    let wrong_dir = tempfile::tempdir().unwrap();
    let wrong = wrong_dir.path();
    // Model loss of the WAL in the intended profile as well. Use a disposable
    // copy so none of the interrupted fixture's sidecars have to be removed.
    fs::copy(root.join(LIVE), wrong.join(LIVE)).unwrap();
    let incomplete = fs::read(wrong.join(LIVE)).unwrap();
    assert_eq!(&incomplete[18..20], [2, 2]);
    let suffix = format!(
        "{}confirmation.sqlite3",
        profile_prefix(&fs::canonicalize(wrong).unwrap())
    );
    let reserve = reserve_for(&fs::canonicalize(root).unwrap(), &request).unwrap();
    let incoming_file = format!("{CANDIDATE_PREFIX}{suffix}");
    let retained_file = format!("{RETAINED_PREFIX}{suffix}");
    fs::copy(reserve, wrong.join(format!("{RESERVE_PREFIX}{suffix}"))).unwrap();
    fs::copy(
        root.join(&request.incoming_file),
        wrong.join(&incoming_file),
    )
    .unwrap();
    let posted = Request {
        incoming_file,
        retained_file,
        ..request
    };
    publish_request(wrong, &posted).unwrap();
    let error = startup(wrong).err().unwrap();
    assert!(error.contains("отпечаток"), "{error}");
    assert!(request_file(wrong).exists());
    assert_eq!(fs::read(wrong.join(LIVE)).unwrap(), incomplete);
    assert!(!wrong.join(&posted.retained_file).exists());
    assert_old_refuses(wrong);
}

#[test]
fn no_request_and_legacy_v1_keep_the_existing_launch_route() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().join("first-launch");
    let (lease, state) = startup(root).unwrap();
    assert!(matches!(state, Startup::Legacy(None)));
    assert!(!root.join(LIVE).exists());
    drop(lease);

    save(root, payload(100, "Авто"));
    let store = Storage::new(root.into()).unwrap();
    let online = fs::canonicalize(root).unwrap().join("legacy.sqlite3");
    store.backup_sqlite_verified(&online).unwrap();
    let digest = store.restore_preview(&online).unwrap().verification;
    save(root, payload(140, "Авто"));
    store.schedule_restore(&online, &digest).unwrap();
    let (_lease, state) = startup(root).unwrap();
    assert!(matches!(state, Startup::Legacy(Some(result)) if result.restored));
    assert_eq!(store.load().unwrap(), payload(100, "Авто"));
}

#[test]
fn missing_reviewed_reserve_or_live_file_leaves_v2_pending() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    save(root, payload(100, "Авто"));
    arm_from_live(root);
    let request = read_request(root).unwrap().unwrap();
    let reserve = reserve_for(&fs::canonicalize(root).unwrap(), &request).unwrap();
    let moved_reserve = root.join("displaced-reserve.sqlite3");
    fs::rename(&reserve, &moved_reserve).unwrap();
    let live = root.join(LIVE);
    let before = fs::read(&live).unwrap();
    assert!(startup(root).is_err());
    assert_eq!(fs::read(&live).unwrap(), before);
    assert!(request_file(root).exists());
    fs::rename(moved_reserve, reserve).unwrap();

    fs::rename(&live, root.join("displaced-live.sqlite3")).unwrap();
    assert_old_refuses(root);
    assert!(startup(root).is_err());
    assert!(!live.exists());
    assert!(request_file(root).exists());
    assert_eq!(
        fs::read(root.join("displaced-live.sqlite3")).unwrap(),
        before
    );
}

#[path = "personal_reopen_tests.rs"]
mod reopen_tests;

#[test]
fn updater_interlock_blocks_confirmed_v1_and_releases_after_cancel_and_install_error() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let original = payload(100, "Исходная база");
    save(root, original.clone());
    let store = Storage::new_personal(root.into()).unwrap();
    let backup = root.join("legacy-backup.sqlite3");
    store.backup_sqlite_verified(&backup).unwrap();
    let digest = store.restore_preview(&backup).unwrap().verification;
    let lease = AppRestoreLock::acquire(root).unwrap();

    assert!(
        lease
            .schedule_legacy_restore(&store, &backup, &digest)
            .unwrap()
            .restart_required
    );
    let marker = fs::read(request_file(root)).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&marker).unwrap()["version"],
        1
    );
    assert!(lease
        .install_update::<()>(|| panic!("installer reached with v1 pending"))
        .is_err());
    assert_eq!(fs::read(request_file(root)).unwrap(), marker);
    assert!(lease.cancel_legacy_restore(&store).unwrap());
    assert_eq!(
        lease
            .install_update::<()>(|| Err("installer refused".into()))
            .unwrap_err(),
        "installer refused"
    );
    assert_eq!(lease.install_update(|| Ok(42)).unwrap(), 42);
    assert_eq!(store.load().unwrap(), original);
}

#[test]
fn updater_interlock_rechecks_at_install_and_excludes_personal_confirmation_in_both_orders() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    save(root, payload(100, "Исходная база"));
    let outgoing = make_reviewed_reserve(root, "update-race");
    let lease = AppRestoreLock::acquire(root).unwrap();
    let review = lease
        .review_personal_activation("update-race", &outgoing.digest)
        .unwrap();
    let marker = request_file(root);

    // First the updater wins the final gate. Simulate an installer error
    // without starting any process and race the real confirmation/cancel.
    let error = lease
        .install_update(|| {
            std::thread::scope(|scope| {
                let refusal = scope
                    .spawn(|| lease.confirm_personal_switch(&review))
                    .join()
                    .unwrap()
                    .unwrap_err();
                assert!(refusal.contains("установки обновления"));
                assert!(scope
                    .spawn(|| lease.cancel_personal_switch())
                    .join()
                    .unwrap()
                    .is_err());
            });
            assert!(!marker.exists());
            Err::<(), _>("handoff refused".into())
        })
        .unwrap_err();
    assert_eq!(error, "handoff refused");

    // Then confirmation wins between the initial check and the attempted
    // handoff, as it can while updater bytes are being fetched.
    lease.install_update(|| Ok(())).unwrap();
    lease.confirm_personal_switch(&review).unwrap();
    let confirmed = fs::read(&marker).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&confirmed).unwrap()["version"],
        2
    );
    assert!(lease
        .install_update::<()>(|| panic!("installer reached with v2 pending"))
        .is_err());
    assert_eq!(fs::read(&marker).unwrap(), confirmed);

    // A missing directory entry is insufficient while the process retains
    // a confirmation (for example if marker removal was not durable).
    fs::remove_file(&marker).unwrap();
    assert!(lease
        .install_update::<()>(|| panic!("installer reached with a retained confirmation"))
        .is_err());
    fs::write(&marker, confirmed).unwrap();
    assert!(lease.cancel_personal_switch().unwrap());
    lease.install_update(|| Ok(())).unwrap();
    assert_eq!(
        Storage::new_personal(root.into()).unwrap().load().unwrap(),
        payload(100, "Исходная база")
    );
}

#[test]
fn updater_interlock_refuses_unrecognized_markers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let lease = AppRestoreLock::acquire(root).unwrap();
    let marker = request_file(root);
    fs::write(&marker, b"{").unwrap();
    assert!(lease
        .install_update::<()>(|| panic!("installer reached with a malformed marker"))
        .is_err());
    assert_eq!(fs::read(&marker).unwrap(), b"{");
    fs::remove_file(&marker).unwrap();
    fs::create_dir(&marker).unwrap();
    assert!(lease
        .install_update::<()>(|| panic!("installer reached with a directory at the marker path"))
        .is_err());
    fs::remove_dir(&marker).unwrap();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("absent"), &marker).unwrap();
        assert!(lease
            .install_update::<()>(|| panic!("installer reached with a dangling marker"))
            .is_err());
        fs::remove_file(&marker).unwrap();
    }
    lease.install_update(|| Ok(())).unwrap();
}

#[test]
fn diagnostic_status_distinguishes_pending_versions_and_cancels_only_its_confirmed_review() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let original = payload(100, "До перехода");
    save(root, original.clone());
    let store = Storage::new_personal(root.into()).unwrap();
    let outgoing = make_reviewed_reserve(root, "settings-a");
    let lease = AppRestoreLock::acquire(root).unwrap();
    let review = lease
        .review_personal_activation("settings-a", &outgoing.digest)
        .unwrap();
    let other = make_reviewed_reserve(root, "other-review");
    let foreign_review = lease
        .review_personal_activation("other-review", &other.digest)
        .unwrap();

    let status = || {
        lease
            .personal_switch_status(&store, outgoing.revision, Some(&review))
            .unwrap()
    };
    assert!(lease
        .personal_switch_status(&store, outgoing.revision - 1, Some(&review))
        .is_err());
    assert_eq!(
        (
            status().schema,
            status().pending_version,
            status().can_cancel
        ),
        (4, None, false)
    );
    let backup = root.join("legacy-backup.sqlite3");
    store.backup_sqlite_verified(&backup).unwrap();
    let digest = store.restore_preview(&backup).unwrap().verification;
    lease
        .schedule_legacy_restore(&store, &backup, &digest)
        .unwrap();
    let marker = fs::read(request_file(root)).unwrap();
    assert_eq!(
        (
            status().pending_version,
            status().target_schema,
            status().can_cancel
        ),
        (Some(1), None, false)
    );
    assert!(lease.cancel_owned_personal_switch(&review).is_err());
    assert_eq!(fs::read(request_file(root)).unwrap(), marker);
    assert!(lease.cancel_legacy_restore(&store).unwrap());

    lease.confirm_personal_switch(&review).unwrap();
    let marker = fs::read(request_file(root)).unwrap();
    let foreign_status = lease
        .personal_switch_status(&store, outgoing.revision, Some(&foreign_review))
        .unwrap();
    assert_eq!(
        (
            foreign_status.pending_version,
            foreign_status.target_schema,
            foreign_status.can_cancel
        ),
        (Some(2), Some(6), false)
    );
    assert!(status().can_cancel);
    assert!(lease.cancel_owned_personal_switch(&foreign_review).is_err());
    assert!(lease.cancel_legacy_restore(&store).is_err());
    assert!(lease
        .install_update::<()>(|| panic!("installer reached with a pending personal switch"))
        .is_err());
    assert_eq!(fs::read(request_file(root)).unwrap(), marker);
    assert!(lease.cancel_owned_personal_switch(&review).unwrap());
    assert_eq!(status().pending_version, None);
    assert!(!status().can_cancel);
    assert_eq!(store.load().unwrap(), original);
    let profile = fs::canonicalize(root).unwrap();
    assert_eq!(
        inspect(&reserve_for(&profile, &review.0).unwrap()).unwrap(),
        outgoing
    );
    assert_eq!(
        inspect(&profile.join(&review.0.incoming_file)).unwrap(),
        review.0.incoming
    );
    assert!(lease.install_update(|| Ok(())).is_ok());
}

#[test]
fn second_return_requires_explicit_archive_and_keeps_every_copy_for_either_choice() {
    check_second_return(true);
    check_second_return(false);
}

fn check_second_return(select_first: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let live = root.join(LIVE);
    save(root, payload(100, "Первая v4"));

    let apply = |id: &str, rollback: bool, schema: i64| {
        let lease = AppRestoreLock::acquire(root).unwrap();
        let store = Storage::new_personal(root.into()).unwrap();
        let review = lease
            .review_smoke_personal_switch(&store, id, rollback)
            .unwrap();
        let archive = root.join(&review.0.retained_file);
        lease.confirm_personal_switch(&review).unwrap();
        drop(store);
        drop(lease);
        let (lease, outcome) = startup(root).unwrap();
        assert!(matches!(outcome, Startup::PersonalReady(version) if version == schema));
        assert!(!request_file(root).exists());
        drop(lease);
        archive
    };

    let first_v4 = apply("first-up", false, 6);
    let first_v6 = apply("first-back", true, 4);
    save(root, payload(140, "Вторая v4"));
    let second_v4 = apply("second-up", false, 6);
    assert_eq!(inspect(&first_v4).unwrap().schema, 4);
    assert_eq!(inspect(&second_v4).unwrap().schema, 4);
    assert_ne!(
        inspect(&first_v4).unwrap().digest,
        inspect(&second_v4).unwrap().digest
    );
    assert_eq!(inspect(&first_v6).unwrap().schema, 6);
    assert_eq!(inspect(&live).unwrap().schema, 6);

    let database_hashes = || {
        let mut hashes = std::collections::BTreeMap::new();
        for item in fs::read_dir(root).unwrap() {
            let file = item.unwrap().path();
            if file.extension().and_then(|ext| ext.to_str()) == Some("sqlite3") {
                hashes.insert(file.clone(), Sha256::digest(fs::read(&file).unwrap()));
            }
        }
        hashes
    };
    let before = database_hashes();
    let (lease, outcome) = startup(root).unwrap();
    assert!(matches!(outcome, Startup::Legacy(None)));
    let store = Storage::new_personal(root.into()).unwrap();
    assert!(lease
        .review_smoke_personal_switch(&store, "second-back", true)
        .err()
        .unwrap()
        .contains("больше одной исходной v4"));
    assert!(!request_file(root).exists());
    assert_eq!(database_hashes(), before);
    assert!(lease
        .prepare_personal_transition(&store, "choice", true, None)
        .unwrap()
        .is_none());
    assert_eq!(database_hashes(), before);
    assert!(lease
        .verify_personal_v4_archive(first_v6.file_name().unwrap().to_str().unwrap())
        .is_err());
    assert!(lease
        .verify_personal_v4_archive("../reports.sqlite3")
        .is_err());

    let (selected_path, other, amount, setting) = if select_first {
        (&first_v4, &second_v4, 100., "Первая v4")
    } else {
        (&second_v4, &first_v4, 140., "Вторая v4")
    };
    let selected = lease
        .verify_personal_v4_archive(selected_path.file_name().unwrap().to_str().unwrap())
        .unwrap();
    let wrong = tempfile::tempdir().unwrap();
    let outside = wrong.path().join("elsewhere.sqlite3");
    let outside_hash = Sha256::digest(fs::read(selected_path).unwrap());
    fs::copy(selected_path, &outside).unwrap();
    assert!(lease
        .verify_personal_v4_archive(outside.to_str().unwrap())
        .is_err());
    let linked_name = format!(
        "{RETAINED_PREFIX}{}outside.sqlite3",
        profile_prefix(&lease.root)
    );
    let linked = root.join(&linked_name);
    fs::hard_link(&outside, &linked).unwrap();
    assert!(lease.verify_personal_v4_archive(&linked_name).is_err());
    fs::remove_file(linked).unwrap();
    assert_eq!(Sha256::digest(fs::read(outside).unwrap()), outside_hash);
    let wrong_store = Storage::new(wrong.path().into()).unwrap();
    assert!(lease
        .prepare_personal_transition(&wrong_store, "wrong", true, Some(&selected))
        .is_err());
    assert_eq!(database_hashes(), before);

    let review = lease
        .prepare_personal_transition(&store, "second-back", true, Some(&selected))
        .unwrap()
        .unwrap();
    let prepared = database_hashes();
    assert!(lease
        .prepare_personal_transition(&store, "second-back", true, Some(&selected))
        .is_err());
    assert_eq!(database_hashes(), prepared);
    assert!(!request_file(root).exists());
    let original = fs::read(selected_path).unwrap();
    fs::write(selected_path, fs::read(other).unwrap()).unwrap();
    assert!(lease
        .confirm_personal_archive_switch(&review, &selected)
        .unwrap_err()
        .contains("копия v4 изменилась"));
    assert!(!request_file(root).exists());
    fs::write(selected_path, original).unwrap();
    assert_eq!(database_hashes(), prepared);

    let second_v6 = root.join(&review.0.retained_file);
    let outgoing = inspect(&live).unwrap();
    lease
        .confirm_personal_archive_switch(&review, &selected)
        .unwrap();
    drop(store);
    drop(lease);
    let (_lease, outcome) = startup(root).unwrap();
    assert!(matches!(outcome, Startup::PersonalReady(4)));
    assert_data(&live, &selected.witness, amount, setting);
    assert_eq!(inspect(&second_v6).unwrap(), outgoing);
    assert!(!request_file(root).exists());
    let after = database_hashes();
    for (path, hash) in prepared {
        if path != live {
            assert_eq!(after.get(&path), Some(&hash), "{path:?}");
        }
    }
}

#[cfg(windows)]
#[test]
fn report_preset_scope_survives_changes_but_not_clones_or_restore() {
    fn scope(store: &Storage) -> String {
        let value = serde_json::to_value(store.prepare_management_bootstrap().unwrap()).unwrap();
        let id = value["preset_scope"].as_str().expect("missing personal preset scope");
        assert_eq!(id.len(), 64);
        assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
        id.to_owned()
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("private");
    let clone = dir.path().join("clone");
    fs::create_dir(&clone).unwrap();
    let key = {
        let lease = AppRestoreLock::acquire_parts_only(&root).unwrap();
        let store = Storage::new_personal(root.clone()).unwrap();
        lease.bind_personal_excel(&store).unwrap();
        let before = scope(&store);
        let mut writer = lease.open_personal_parts_writer(&store).unwrap();
        let source = part_sources::PartsSource::list(&writer).unwrap().remove(0);
        let rev = store.revision().unwrap();
        report_parts::rename_source(&mut writer, rev, &source.id, "Новое имя").unwrap();
        drop(writer);
        assert_eq!(before, scope(&store));
        store.backup_sqlite_verified(&clone.join("reports.sqlite3")).unwrap();
        before
    };
    {
        let lease = AppRestoreLock::acquire_parts_only(&clone).unwrap();
        let copy = Storage::new_personal(clone).unwrap();
        lease.bind_personal_excel(&copy).unwrap();
        assert_ne!(key, scope(&copy));
    }
    {
        let lease = AppRestoreLock::acquire_parts_only(&root).unwrap();
        let store = Storage::new_personal(root.clone()).unwrap();
        lease.bind_personal_excel(&store).unwrap();
        assert_eq!(key, scope(&store));
        let backup = dir.path().join("snapshot.sqlite3");
        let rev = store.backup_sqlite_verified(&backup).unwrap();
        let digest = store.parts_backup_preview(&backup).unwrap().verification;
        let mut writer = lease.open_personal_parts_writer(&store).unwrap();
        let source = part_sources::PartsSource::list(&writer).unwrap().remove(0);
        report_parts::rename_source(&mut writer, rev, &source.id, "После копии").unwrap();
        drop(writer);
        assert_eq!(key, scope(&store));
        lease
            .schedule_parts_restore(&store, &backup, &digest, store.revision().unwrap())
            .unwrap();
    }
    let (lease, result) = AppRestoreLock::acquire_for_parts_startup(&root).unwrap();
    assert!(result.unwrap().restored);
    let restored = Storage::new_personal(root).unwrap();
    lease.bind_personal_excel(&restored).unwrap();
    assert_ne!(key, scope(&restored));
}
