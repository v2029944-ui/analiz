use super::*;
use std::{
    env,
    process::{self, Command, Output},
};

const TEST_ROOT: &str = "ANALIZ_TEST_PERSONAL_SWITCH_ROOT";
const TEST_PHASE: &str = "ANALIZ_TEST_PERSONAL_SWITCH_PHASE";
const LEGACY_PROBE: &str = "ANALIZ_TEST_LEGACY_11316_PROBE";
const STAGE: &str = ".analiz-personal-candidate-test.sqlite3";
const SAVED: &str = ".analiz-personal-saved-test.sqlite3";

fn seal(path: &Path) {
    let conn = Connection::open(path).unwrap();
    let mode: String = conn
        .query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "delete");
}

fn new_fixture(root: &Path, rollback: bool) -> Request {
    let store = Storage::new(root.into()).unwrap();
    store
        .save(
            json!({"settings":{"orgNames":["Север","Юг","Запад","Восток"],"catalog":[],"groups":[]},
        "reports":[{"id":"before", "type":"day", "start":"2024-01-01","end":"2024-01-01","rows":[
            {"organization":"Север","work":"Контроль","count":1,"amount":100}]}]}),
        )
        .unwrap();
    let live = store.db_path();
    seal(&live);
    let incoming = root.join(STAGE);
    let v4 = inspect(&live).unwrap();
    store
        .prepare_personal_parts_candidate(&live_reserve(root, &live), &v4.digest, &incoming)
        .unwrap();
    if rollback {
        // Prepare a later v6 with independently stored parts A and B.
        let v4_copy = root.join("before-v4.sqlite3");
        fs::copy(&live, &v4_copy).unwrap();
        fs::rename(&incoming, &live).unwrap();
        fs::rename(v4_copy, &incoming).unwrap();
        let mut db = Connection::open(&live).unwrap();
        for (slot, amount) in [(1, 130.), (2, 60.)] {
            let id: String = db
                .query_row(
                    "SELECT id FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |row| row.get(0),
                )
                .unwrap();
            let revision = read_model::revision(&db).unwrap();
            report_parts::apply_day_part(
                &mut db,
                revision,
                &report_parts::DayPart {
                    day: "2024-01-02",
                    source_id: &id,
                    file_sha256: [slot as u8; 32],
                    organizations: &["Север"],
                    rows: &[report_parts::PartRow {
                        organization: "Север",
                        work: "Контроль",
                        count: Some(1.),
                        amount: Some(amount),
                    }],
                },
                false,
            )
            .unwrap();
        }
    }
    let outgoing = inspect(&live).unwrap();
    let incoming = inspect(&incoming).unwrap();
    assert_eq!(
        (outgoing.schema, incoming.schema),
        if rollback { (6, 4) } else { (4, 6) }
    );
    Request {
        version: 2,
        incoming_file: STAGE.into(),
        retained_file: SAVED.into(),
        outgoing,
        incoming,
    }
}

fn live_reserve(root: &Path, live: &Path) -> PathBuf {
    let reserve = root.join("reviewed-v4.sqlite3");
    fs::copy(live, &reserve).unwrap();
    reserve
}

fn legacy_action(root: &Path, mutate: bool) -> Result<(), String> {
    let _lock = AppRestoreLock::acquire(root)?;
    apply_pending_restore_or_open_original(root)?;
    let store = Storage::new(root.into())?;
    store.revision()?;
    if mutate {
        let mut data = store.load()?;
        data["reports"][0]["rows"][0]["amount"] = 124.into();
        data["settings"]["orgNames"][1] = "Юг после записи 1.13.16".into();
        store.save(data)?;
    }
    Ok(())
}

fn legacy_first(root: &Path, mutate: bool) -> Result<(), String> {
    if let Some(exact_probe) = env::var_os(LEGACY_PROBE) {
        let result = Command::new(exact_probe)
            .arg(root)
            .arg(if mutate { "mutate" } else { "open" })
            .output()
            .unwrap();
        return if result.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8(result.stderr).unwrap())
        };
    }
    legacy_action(root, mutate)
}

fn assert_b_saved(path: &Path) {
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let get = |sql: &str| db.query_row(sql, [], |row| row.get::<_, f64>(0)).unwrap();
    assert_eq!(
        get("SELECT sum(amount) FROM report_rows WHERE report_id =
        (SELECT report_id FROM composed_report_days WHERE day='2024-01-02')"),
        190.
    );
    for (slot, amount) in [(1, 130.), (2, 60.)] {
        assert_eq!(get(&format!("SELECT p.amount FROM daily_report_part_rows p JOIN report_data_sources s ON s.id=p.source_id WHERE s.slot={slot}")), amount);
    }
}

// Spawn the same compiled test binary and stop it before destructors run.
// The next opener must be 1.13.16 (or the unchanged v1 startup path in CI).
#[test]
fn exit_at_requested_boundary() {
    let Some(root) = env::var_os(TEST_ROOT).map(PathBuf::from) else {
        return;
    };
    let selected = env::var(TEST_PHASE).unwrap();
    let request: Request =
        serde_json::from_slice(&fs::read(root.join("test-intent.json")).unwrap()).unwrap();
    begin_with_boundary(&root, &request, |phase| {
        if format!("{phase:?}") == selected {
            process::exit(73);
        }
    })
    .unwrap();
    panic!("requested boundary was not reached");
}

fn start_then_interrupt(root: &Path, request: &Request, phase: Boundary) -> Output {
    fs::write(
        root.join("test-intent.json"),
        serde_json::to_vec(request).unwrap(),
    )
    .unwrap();
    let test_module = module_path!().split_once("::").unwrap().1;
    Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("{test_module}::exit_at_requested_boundary"),
            "--nocapture",
        ])
        .env(TEST_ROOT, root)
        .env(TEST_PHASE, format!("{phase:?}"))
        .output()
        .unwrap()
}

#[test]
fn interruption_is_fail_closed_both_ways_with_legacy_first() {
    for rollback in [false, true] {
        for phase in [
            Boundary::BeforeMarker,
            Boundary::MarkerPublished,
            Boundary::OutgoingSaved,
            Boundary::LiveReplaced,
            Boundary::Completed,
        ] {
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path();
            let request = new_fixture(root, rollback);
            let candidate_bytes = fs::read(root.join(STAGE)).unwrap();
            let stopped = start_then_interrupt(root, &request, phase);
            assert_eq!(stopped.status.code(), Some(73), "{phase:?}: {stopped:?}");
            let live = root.join("reports.sqlite3");
            let saved = root.join(SAVED);
            let before_marker = phase == Boundary::BeforeMarker;
            let finished = phase == Boundary::Completed;
            let pending = !before_marker && !finished;
            let before_old = fs::read(&live).unwrap();
            assert_eq!(request_file(root).exists(), pending);
            assert_eq!(
                saved.exists(),
                !matches!(phase, Boundary::BeforeMarker | Boundary::MarkerPublished)
            );
            if (before_marker && !rollback) || (finished && rollback) {
                legacy_first(root, false).unwrap();
                seal(&live);
            } else {
                let problem = legacy_first(root, false).unwrap_err();
                assert!(
                    problem.contains(if pending {
                        "запрос восстановления"
                    } else {
                        "схемы SQLite"
                    }),
                    "{phase:?}: {problem}"
                );
                assert_eq!(fs::read(&live).unwrap(), before_old);
            }
            assert_eq!(resume(root).unwrap(), pending);
            if before_marker {
                assert_eq!(inspect(&live).unwrap(), request.outgoing);
                begin(root, &request).unwrap();
            }
            assert_eq!(inspect(&live).unwrap(), request.incoming);
            assert_eq!(inspect(&saved).unwrap(), request.outgoing);
            assert_eq!(fs::read(root.join(STAGE)).unwrap(), candidate_bytes);
            assert!(!request_file(root).exists());
            assert!(!resume(root).unwrap());
            if rollback {
                assert_b_saved(&saved);
            }
        }
    }
}

#[test]
fn a_write_by_legacy_before_the_marker_invalidates_the_prepared_candidate() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let review = new_fixture(root, false);
    let live = root.join("reports.sqlite3");
    let candidate = root.join(STAGE);
    let candidate_bytes = fs::read(&candidate).unwrap();
    legacy_first(root, true).unwrap();
    seal(&live);
    let revised = inspect(&live).unwrap();
    let db =
        Connection::open_with_flags(&live, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let amount = db
        .query_row("SELECT amount FROM report_rows", [], |row| {
            row.get::<_, f64>(0)
        })
        .unwrap();
    let settings = db
        .query_row("SELECT json FROM kv WHERE name='settings'", [], |row| {
            row.get::<_, String>(0)
        })
        .unwrap();
    assert_eq!(amount, 124.);
    assert!(settings.contains("Юг после записи 1.13.16"));
    assert_eq!(revised.schema, 4);
    assert_ne!(revised.digest, review.outgoing.digest);
    drop(db);
    let live_bytes = fs::read(&live).unwrap();
    let error = begin(root, &review).unwrap_err();
    assert!(error.contains("отпечаток"), "{error}");
    assert_eq!(fs::read(&live).unwrap(), live_bytes);
    assert_eq!(fs::read(&candidate).unwrap(), candidate_bytes);
    assert!(!request_file(root).exists());
    assert!(!root.join(SAVED).exists());
}

#[test]
fn rejects_wrong_version_even_with_matching_digest_and_no_fallback_on_missing_live() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let review = new_fixture(root, false);
    let candidate = root.join(STAGE);
    let conn = Connection::open(&candidate).unwrap();
    conn.pragma_update(None, "user_version", 4).unwrap();
    drop(conn);
    assert_eq!(
        recovery::check_snapshot(&candidate).unwrap().verification,
        review.incoming.digest
    );
    assert!(begin(root, &review).unwrap_err().contains("версии"));
    assert!(!request_file(root).exists());
    Connection::open(&candidate)
        .unwrap()
        .pragma_update(None, "user_version", 6)
        .unwrap();

    let stopped = start_then_interrupt(root, &review, Boundary::OutgoingSaved);
    assert_eq!(stopped.status.code(), Some(73), "{stopped:?}");
    let live = root.join("reports.sqlite3");
    let moved = root.join("displaced-for-test.sqlite3");
    fs::rename(&live, &moved).unwrap();
    assert!(legacy_first(root, false)
        .unwrap_err()
        .contains("запрос восстановления"));
    assert!(resume(root).is_err());
    assert!(!live.exists());
    assert!(request_file(root).exists());
    assert_eq!(inspect(&moved).unwrap(), review.outgoing);
    assert_eq!(inspect(&root.join(SAVED)).unwrap(), review.outgoing);
    assert_eq!(inspect(&candidate).unwrap(), review.incoming);
    let empty = tempfile::tempdir().unwrap();
    assert!(resume(empty.path()).is_err());
    assert!(!empty.path().join("reports.sqlite3").exists());
}

#[test]
fn legacy_request_is_preserved_and_the_same_process_lock_is_required() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let request = new_fixture(root, false);
    let lock = AppRestoreLock::acquire(root).unwrap();
    assert!(begin(root, &request)
        .unwrap_err()
        .contains("Другой экземпляр"));
    assert!(!request_file(root).exists());
    drop(lock);
    let store = Storage::new(root.into()).unwrap();
    let backup = root.join("reviewed-v4.sqlite3");
    let digest = store.restore_preview(&backup).unwrap().verification;
    store.schedule_restore(&backup, &digest).unwrap();
    let legacy_bytes = fs::read(request_file(root)).unwrap();
    assert!(!resume(root).unwrap());
    assert_eq!(fs::read(request_file(root)).unwrap(), legacy_bytes);
    legacy_first(root, false).unwrap();
    assert!(!request_file(root).exists());
    assert_eq!(
        read_schema_version(&Connection::open(root.join("reports.sqlite3")).unwrap()).unwrap(),
        4
    );
}

#[test]
fn wrong_archived_schema_after_replacement_keeps_both_databases_and_the_marker() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let request = new_fixture(root, true);
    let stopped = start_then_interrupt(root, &request, Boundary::LiveReplaced);
    assert_eq!(stopped.status.code(), Some(73), "{stopped:?}");
    let live = root.join(LIVE);
    let retained = root.join(SAVED);
    Connection::open(&retained)
        .unwrap()
        .pragma_update(None, "user_version", 4)
        .unwrap();
    assert_eq!(
        recovery::check_snapshot(&retained).unwrap().verification,
        request.outgoing.digest
    );

    let before = fs::read(&live).unwrap();
    let retained_before = fs::read(&retained).unwrap();
    assert!(legacy_first(root, false)
        .unwrap_err()
        .contains("запрос восстановления"));
    assert!(resume(root).unwrap_err().contains("версии"));
    assert!(request_file(root).exists());
    assert_eq!(fs::read(&live).unwrap(), before);
    assert_eq!(fs::read(&retained).unwrap(), retained_before);

    Connection::open(&retained)
        .unwrap()
        .pragma_update(None, "user_version", 6)
        .unwrap();
    assert!(resume(root).unwrap());
    assert_eq!(inspect(&live).unwrap(), request.incoming);
    assert_eq!(inspect(&retained).unwrap(), request.outgoing);
    assert_b_saved(&retained);
}
