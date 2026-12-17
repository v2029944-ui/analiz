use super::*;
use rusqlite::OpenFlags;

fn sealed_reserve(store: &Storage, dir: &Path) -> (PathBuf, RestorePreview) {
    let online = dir.join("online-v4.sqlite3");
    let reserve = dir.join("reserve-v4.sqlite3");
    store.backup_sqlite_verified(&online).unwrap();
    let reviewed = store.restore_preview(&online).unwrap();
    let proof = store
        .restore_verified_copy(&online, &reviewed.verification, &reserve)
        .unwrap();
    (reserve, proof)
}

fn version(db: &Connection) -> i64 {
    db.pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap()
}

fn source_ids(db: &Connection) -> Vec<String> {
    db.prepare("SELECT id FROM report_data_sources ORDER BY slot")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[derive(Debug, PartialEq)]
struct LegacyFacts {
    reports: Vec<(String, Vec<u8>)>,
    settings: String,
    metrics: Vec<(String, String, String, f64)>,
    amounts: (Option<f64>, Option<f64>),
}

fn legacy_facts(db: &Connection) -> LegacyFacts {
    let reports = db
        .prepare("SELECT id, CAST(json AS BLOB) FROM reports ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let settings = db
        .query_row("SELECT json FROM kv WHERE name='settings'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let metrics = db
        .prepare(
            "SELECT report_id,dimension,metric,value FROM metric_report_values
        ORDER BY report_id,row_no,metric",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let amounts = db
        .query_row(
            "SELECT (SELECT amount FROM report_rows WHERE work='Выемка, м'),
                (SELECT amount FROM report_rows WHERE work='Выемка, шт')",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    LegacyFacts {
        reports,
        settings,
        metrics,
        amounts,
    }
}

#[test]
fn prepares_independent_v6_from_reviewed_v4_while_leaving_live_wal_intact() {
    let root = tempfile::tempdir().unwrap();
    let store = Storage::new(root.path().join("live")).unwrap();
    let writer = store.connect().unwrap();
    writer.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    store
        .save(json!({"settings": {
            "orgNames":["Север","Юг","Запад","Восток"],"catalog":[],
            "groups":[{"id":"g","name":"Группа","works":["Выемка, м"]}]
        }, "reports":[
            {"id":"old-day","type":"day","start":"2024-01-06","end":"2024-01-06","rows":[
                {"organization":"Север","work":"Выемка, м","count":1,"amount":0},
                {"organization":"Север","work":"Выемка, шт","count":1,"amount":null}]},
            {"id":"old-week","type":"week","start":"2024-01-01","end":"2024-01-07","rows":[
                {"organization":"Север","work":"Работа","count":1,"amount":9000}]}
        ]}))
        .unwrap();
    let metric = root.path().join("metrics.json");
    fs::write(
        &metric,
        json!({"kind":"labor","id":"metric-1","start":"2024-01-01","end":"2024-01-31",
        "sourceName":"hours.xlsx","rows":[{"organization":"Север","dimension":"Монтаж",
            "values":{"hours":2.0,"units":3.0}}]})
        .to_string(),
    )
    .unwrap();
    let metric = metric.to_str().unwrap();
    let review = store.metric_preview(metric).unwrap();
    store.metric_apply(metric, &review.review_token).unwrap();

    let live = store.db_path();
    let wal = live.with_file_name("reports.sqlite3-wal");
    let before = fs::read(&live).unwrap();
    let wal_before = fs::read(&wal).unwrap();
    assert!(!wal_before.is_empty());
    let expected = legacy_facts(&writer);
    assert_eq!(
        expected.metrics,
        [
            ("metric-1".into(), "Монтаж".into(), "hours".into(), 2.),
            ("metric-1".into(), "Монтаж".into(), "units".into(), 3.),
        ]
    );
    assert_eq!(
        serde_json::from_str::<Value>(&expected.settings).unwrap()["groups"][0]["id"],
        "g"
    );
    assert_eq!(expected.amounts, (Some(0.), None));
    let (reserve, reviewed) = sealed_reserve(&store, root.path());
    let backup_before = fs::read(&reserve).unwrap();
    let target = root.path().join("personal-v6.sqlite3");
    let receipt = store
        .prepare_personal_parts_candidate(&reserve, &reviewed.verification, &target)
        .unwrap();
    let db = Connection::open_with_flags(&target, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(version(&db), 6);
    assert_eq!(
        receipt.verification,
        recovery::check_snapshot(&target).unwrap().verification
    );
    assert_eq!(legacy_facts(&db), expected);
    assert_eq!(
        read_model::revision(&db).unwrap(),
        read_model::revision(&writer).unwrap()
    );
    let assignments: (i64, i64) = db
        .query_row(
            "SELECT (SELECT count(*) FROM composed_report_days),
        (SELECT count(*) FROM daily_report_parts)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(assignments, (0, 0));
    let ids = source_ids(&db);
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    assert!(ids
        .iter()
        .all(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())));
    drop(db);
    let reopened = Connection::open_with_flags(&target, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(source_ids(&reopened), ids);
    assert_eq!(fs::read(&live).unwrap(), before);
    assert_eq!(fs::read(&wal).unwrap(), wal_before);
    assert_eq!(fs::read(&reserve).unwrap(), backup_before);
    assert_eq!(version(&writer), 4);
    assert_eq!(
        version(&Connection::open_with_flags(&reserve, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()),
        4
    );
    assert!(!store.root.join(".analiz-restore-pending.json").exists());
}

#[test]
fn rejects_busy_stale_unsealed_wrong_and_corrupt_reserves_without_replacement() {
    let root = tempfile::tempdir().unwrap();
    let store = Storage::new(root.path().join("live")).unwrap();
    store.connect().unwrap();
    let (reserve, reviewed) = sealed_reserve(&store, root.path());
    let digest = &reviewed.verification;
    let original = fs::read(&reserve).unwrap();
    let previous = root.path().join("already-prepared.sqlite3");
    let receipt = store
        .prepare_personal_parts_candidate(&reserve, digest, &previous)
        .unwrap();
    let previous_before = fs::read(&previous).unwrap();
    let target = root.path().join("next.sqlite3");
    let prepare = |source: &Path, fingerprint: &str| {
        store.prepare_personal_parts_candidate(source, fingerprint, &target)
    };
    let copy = |name: &str| {
        let path = root.path().join(name);
        store
            .restore_verified_copy(&reserve, digest, &path)
            .unwrap();
        path
    };

    assert!(store
        .prepare_personal_parts_candidate(&reserve, digest, &previous)
        .is_err());
    assert!(prepare(&store.db_path(), digest)
        .unwrap_err()
        .contains("Рабочую базу"));
    assert!(prepare(&previous, &receipt.verification)
        .unwrap_err()
        .contains("v4"));

    let locked = Connection::open(&reserve).unwrap();
    locked.execute_batch("BEGIN EXCLUSIVE").unwrap();
    assert!(prepare(&reserve, digest)
        .unwrap_err()
        .to_lowercase()
        .contains("locked"));
    assert!(!target.exists());
    locked.execute_batch("ROLLBACK").unwrap();
    drop(locked);

    let stale = copy("stale.sqlite3");
    Connection::open(&stale)
        .unwrap()
        .execute(
            "INSERT INTO kv(name,json) VALUES('personal-test','true')",
            [],
        )
        .unwrap();
    assert!(prepare(&stale, digest).unwrap_err().contains("изменилась"));
    assert!(!target.exists());

    let not_sealed = copy("still-wal.sqlite3");
    {
        let writer = Connection::open(&not_sealed).unwrap();
        writer.pragma_update(None, "journal_mode", "wal").unwrap();
        writer
            .execute(
                "INSERT INTO kv(name,json) VALUES('personal-test','true')",
                [],
            )
            .unwrap();
        let wal = not_sealed.with_file_name("still-wal.sqlite3-wal");
        let bytes = fs::read(&wal).unwrap();
        let main = fs::read(&not_sealed).unwrap();
        assert!(prepare(&not_sealed, digest)
            .unwrap_err()
            .contains("журнал SQLite"));
        assert_eq!(fs::read(&wal).unwrap(), bytes);
        assert_eq!(fs::read(&not_sealed).unwrap(), main);
    }
    let lingering_wal = not_sealed.with_file_name("still-wal.sqlite3-wal");
    assert!(!lingering_wal.exists());
    assert!(prepare(&not_sealed, digest)
        .unwrap_err()
        .contains("без WAL"));
    assert!(!lingering_wal.exists());

    let orphan = target.with_file_name("next.sqlite3-wal");
    fs::write(&orphan, b"unrelated sidecar").unwrap();
    assert!(prepare(&reserve, digest)
        .unwrap_err()
        .contains("журнал SQLite"));
    assert_eq!(fs::read(&orphan).unwrap(), b"unrelated sidecar");
    fs::remove_file(&orphan).unwrap();

    let corrupt = copy("truncated.sqlite3");
    fs::OpenOptions::new()
        .write(true)
        .open(&corrupt)
        .unwrap()
        .set_len(100)
        .unwrap();
    assert!(prepare(&corrupt, digest).is_err());
    assert_eq!(fs::metadata(&corrupt).unwrap().len(), 100);
    assert_eq!(fs::read(&previous).unwrap(), previous_before);
    assert_eq!(fs::read(&reserve).unwrap(), original);
    assert!(!target.exists());
    assert!(fs::read_dir(root.path()).unwrap().all(|entry| !entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".analiz-personal-parts-")));
    assert!(!store.root.join(".analiz-restore-pending.json").exists());
}
