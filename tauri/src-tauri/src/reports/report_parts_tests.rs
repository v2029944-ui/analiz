use super::*;
use crate::storage::{recovery, Storage};
use serde_json::{json, Value};

const DAY: &str = "2024-01-06";
const NEXT_DAY: &str = "2024-01-07";

fn fixture() -> (tempfile::TempDir, Storage, Connection) {
    let root = tempfile::tempdir().unwrap();
    let store = Storage::new(root.path().join("data")).unwrap();
    store
        .save(json!({
            "settings": {"orgNames":["Север","Юг","Запад","Восток"],"catalog":[],"groups":[]},
            "reports":[
                {"id":"old-day","type":"day","start":"2024-01-05","end":"2024-01-05",
                 "rows":[{"organization":"Север","work":"Выполнено","count":5,"amount":50}]},
                {"id":"old-week","type":"week","start":DAY,"end":"2024-01-12",
                 "rows":[{"organization":"Север","work":"Выполнено","count":9,"amount":900}]},
                {"id":"old-month","type":"month","start":"2024-01-01","end":"2024-01-31",
                 "rows":[{"organization":"Север","work":"Выполнено","count":10,"amount":1000}]}
            ]
        }))
        .unwrap();
    let conn = store.connect().unwrap();
    (root, store, conn)
}

fn sources(conn: &Connection) -> (String, String) {
    let lookup = |slot| {
        conn.query_row(
            "SELECT id FROM report_data_sources WHERE slot=?1",
            [slot],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
    };
    (lookup(1), lookup(2))
}

fn row(work: &str, count: f64, amount: Option<f64>) -> PartRow<'_> {
    PartRow {
        organization: "Север",
        work,
        count: Some(count),
        amount,
    }
}

fn apply(
    conn: &mut Connection,
    source_id: &str,
    day: &str,
    file: u8,
    rows: &[PartRow<'_>],
) -> Result<PartChange, String> {
    let revision = read_model::revision(conn)?;
    apply_day_part(
        conn,
        revision,
        &DayPart {
            day,
            source_id,
            file_sha256: [file; 32],
            organizations: &["Север"],
            rows,
        },
        false,
    )
}

fn snapshot(conn: &Connection, day: &str) -> (String, Value) {
    let (id, json): (String, Vec<u8>) = conn.query_row(
        "SELECT r.id,r.json FROM composed_report_days d JOIN reports r ON r.id=d.report_id WHERE d.day=?1",
        [day], |row| Ok((row.get(0)?, row.get(1)?)),
    ).unwrap();
    (id, serde_json::from_slice(&json).unwrap())
}

fn values(
    conn: &Connection,
    day: &str,
    source: Option<&str>,
) -> (i64, f64, Option<f64>, Option<f64>) {
    conn.query_row(
        "SELECT count(*),total(count),sum(amount),sum(count) FILTER(WHERE amount IS NOT NULL)
         FROM (
             SELECT count,amount FROM daily_report_part_rows WHERE day=?1 AND source_id=?2
             UNION ALL
             SELECT r.count,r.amount FROM report_rows r JOIN composed_report_days d ON d.report_id=r.report_id
             WHERE d.day=?1 AND ?2 IS NULL
         )",
        params![day, source], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    ).unwrap()
}

#[test]
fn v4_backup_and_legacy_reports_survive_explicit_migration() {
    let (root, store, mut conn) = fixture();
    let revision = read_model::revision(&conn).unwrap();
    let previous = store.load().unwrap();
    let backup = root.path().join("before-v5.sqlite3");
    assert_eq!(store.backup_sqlite_verified(&backup).unwrap(), revision);
    let proof = recovery::check_snapshot(&backup).unwrap();
    assert_eq!(proof.report_count, 3);

    migrate_v4(&mut conn).unwrap();
    assert_eq!(read_model::revision(&conn).unwrap(), revision);
    let old_docs: Vec<String> = conn
        .prepare("SELECT CAST(json AS TEXT) FROM reports ORDER BY period_start,id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        old_docs
            .iter()
            .map(|raw| serde_json::from_str::<Value>(raw).unwrap())
            .collect::<Vec<_>>(),
        previous["reports"].as_array().unwrap().as_slice()
    );
    let part_count: i64 = conn
        .query_row("SELECT count(*) FROM daily_report_parts", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(part_count, 0);
    let id = sources(&conn).0;
    let pristine = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
        .unwrap();
    assert_eq!(pristine, "ok");
    assert!(store.revision().unwrap_err().contains("новее"));
    assert!(apply(
        &mut conn,
        &id,
        "2024-01-05",
        1,
        &[row("Выполнено", 1., Some(100.))]
    )
    .unwrap_err()
    .contains("без источника"));
    assert_eq!(
        recovery::check_snapshot(&backup).unwrap().verification,
        proof.verification
    );
    let reopened_backup =
        Connection::open_with_flags(&backup, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        reopened_backup
            .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap(),
        4
    );
    assert_eq!(read_model::revision(&reopened_backup).unwrap(), revision);
    assert!(migrate_v4(&mut conn).is_err());
    assert_eq!(sources(&conn).0, id);
}

#[test]
fn updating_one_part_preserves_the_other_and_reuses_report_identity() {
    let (_root, store, mut conn) = fixture();
    migrate_v4(&mut conn).unwrap();
    let (a, b) = sources(&conn);
    let a_initial = [row("Общая", 4., Some(40.)), row("Только А", 6., Some(60.))];
    let b_initial = [
        row("Общая", 1., Some(10.)),
        PartRow {
            organization: "Юг",
            ..row("Только А", 5., Some(50.))
        },
    ];
    let a_updated = [row("Только А", 9., Some(90.)), row("Новая", 4., Some(40.))];
    assert_eq!(
        apply(&mut conn, &a, DAY, 1, &a_initial).unwrap(),
        PartChange::Published
    );
    let first = snapshot(&conn, DAY);
    assert_eq!(first.1["amount"], 100.);
    assert_eq!(values(&conn, DAY, Some(&b)), (0, 0., None, None));
    // Use explicit coverage for the second organization in B.
    let revision = read_model::revision(&conn).unwrap();
    assert_eq!(
        apply_day_part(
            &mut conn,
            revision,
            &DayPart {
                day: DAY,
                source_id: &b,
                file_sha256: [2; 32],
                organizations: &["Север", "Юг"],
                rows: &b_initial,
            },
            false
        )
        .unwrap(),
        PartChange::Published
    );
    assert_eq!(snapshot(&conn, DAY).1["amount"], 160.);
    let revision = read_model::revision(&conn).unwrap();
    rename_source(&mut conn, revision, &a, "  База подрядчика  ").unwrap();
    assert_eq!(read_model::revision(&conn).unwrap(), revision + 1);
    let revision = read_model::revision(&conn).unwrap();
    let duplicate = rename_source(&mut conn, revision, &a, " источник   б. ").unwrap_err();
    assert!(duplicate.contains("уже существует"));
    assert_eq!(read_model::revision(&conn).unwrap(), revision);
    assert!(rename_source(&mut conn, revision, &a, " \t ").is_err());
    assert_eq!(snapshot(&conn, DAY).1["amount"], 160.);

    drop(conn);
    let mut conn = Connection::open(store.db_path()).unwrap();
    assert_eq!(sources(&conn), (a.clone(), b.clone()));
    assert_eq!(
        conn.query_row(
            "SELECT name FROM report_data_sources WHERE id=?1",
            [&a],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "База подрядчика"
    );
    assert_eq!(
        apply(&mut conn, &a, DAY, 3, &a_updated).unwrap(),
        PartChange::Published
    );
    let updated = snapshot(&conn, DAY);
    assert_eq!(updated.0, first.0);
    assert_eq!(updated.1["amount"], 190.);
    assert_eq!(values(&conn, DAY, None), (4, 19., Some(190.), Some(19.)));
    assert_eq!(
        values(&conn, DAY, Some(&a)),
        (2, 13., Some(130.), Some(13.))
    );
    assert_eq!(values(&conn, DAY, Some(&b)), (2, 6., Some(60.), Some(6.)));
    // Only B's common row survives. The two "Только А" rows retain distinct organizations.
    let facts = updated.1["rows"].as_array().unwrap();
    assert_eq!(
        facts
            .iter()
            .filter(|row| row["work"] == "Общая")
            .map(|row| row["amount"].as_f64().unwrap())
            .collect::<Vec<_>>(),
        vec![10.]
    );
    assert_eq!(
        facts.iter().filter(|row| row["work"] == "Только А").count(),
        2
    );
    assert!(facts
        .iter()
        .any(|row| row["work"] == "Новая" && row["amount"] == 40.));
    let revision = read_model::revision(&conn).unwrap();
    assert_eq!(
        apply(&mut conn, &a, DAY, 3, &a_updated).unwrap(),
        PartChange::Unchanged
    );
    assert_eq!(read_model::revision(&conn).unwrap(), revision);
    assert_eq!(snapshot(&conn, DAY), updated);

    assert!(apply(&mut conn, &b, DAY, 3, &a_updated)
        .unwrap_err()
        .contains("другого источника"));
    assert_eq!(read_model::revision(&conn).unwrap(), revision);
    assert_eq!(
        apply(&mut conn, &a, NEXT_DAY, 3, &a_updated).unwrap(),
        PartChange::Published
    );
    assert_eq!(snapshot(&conn, DAY), updated);
    assert_eq!(snapshot(&conn, NEXT_DAY).1["amount"], 130.);
    let revision = read_model::revision(&conn).unwrap();
    let same_file_other_source = DayPart {
        day: NEXT_DAY,
        source_id: &b,
        file_sha256: [3; 32],
        organizations: &["Север"],
        rows: &a_updated,
    };
    assert_eq!(
        apply_day_part(&mut conn, revision, &same_file_other_source, true).unwrap(),
        PartChange::Published
    );
    assert_eq!(snapshot(&conn, NEXT_DAY).1["amount"], 260.);
    assert_eq!(snapshot(&conn, DAY), updated);
    let period_counts: (i64, i64, i64) = conn.query_row(
        "SELECT count(*) FILTER(WHERE report_type='day'),count(*) FILTER(WHERE report_type='week'),
            count(*) FILTER(WHERE report_type='month') FROM reports", [],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
    ).unwrap();
    assert_eq!(period_counts, (3, 1, 1));
}

#[test]
fn raw_pairs_keep_null_zero_and_source_coverage_distinct() {
    let (_root, _store, mut conn) = fixture();
    migrate_v4(&mut conn).unwrap();
    let (a, b) = sources(&conn);
    let a_rows = [row("Работа", 10., Some(100.)), row("Работа", 4., None)];
    apply(&mut conn, &a, DAY, 1, &a_rows).unwrap();
    assert_eq!(values(&conn, DAY, Some(&b)), (0, 0., None, None));
    assert_eq!(values(&conn, DAY, None), (2, 14., Some(100.), Some(10.)));
    let b_rows = [row("Работа", 5., Some(0.))];
    apply(&mut conn, &b, DAY, 2, &b_rows).unwrap();
    let (_, document) = snapshot(&conn, DAY);
    assert_eq!(document["count"], 19.);
    assert!(document["amount"].is_null());
    assert_eq!(values(&conn, DAY, Some(&b)), (1, 5., Some(0.), Some(5.)));
    let (_, count, sum, paired_count) = values(&conn, DAY, None);
    assert_eq!((count, sum, paired_count), (19., Some(100.), Some(15.)));
    assert!((sum.unwrap() / paired_count.unwrap() - 6.666666666666667).abs() < 1e-10);

    // Same workbook with different converted content isn't an unchanged replay.
    let different = [row("Работа", 10., Some(100.)), row("Работа", 4., Some(0.))];
    assert_eq!(
        apply(&mut conn, &a, DAY, 1, &different).unwrap(),
        PartChange::Published
    );
    assert_eq!(values(&conn, DAY, None), (3, 19., Some(100.), Some(19.)));
    // An explicitly covered but empty organization is distinct from an absent part.
    apply(&mut conn, &b, NEXT_DAY, 4, &[]).unwrap();
    let (_, zero) = snapshot(&conn, NEXT_DAY);
    assert_eq!(zero["organizations"], json!(["Север"]));
    assert_eq!(zero["amount"], 0.);
    let covered: i64 = conn
        .query_row(
            "SELECT count(*) FROM daily_report_part_organizations WHERE day=?1 AND source_id=?2",
            params![NEXT_DAY, a],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(covered, 0);
}

#[test]
fn projection_uses_actual_rows_for_amount_completeness_and_preserves_unknown_count() {
    let (_root, _store, mut conn) = fixture();
    migrate_v4(&mut conn).unwrap();
    // Exercise the production projection with a private nullable input.
    // The real v6 column remains unchanged until import and analytics are ready.
    conn.execute_batch(
        "CREATE TEMP TABLE daily_report_part_rows AS
        SELECT * FROM main.daily_report_part_rows;
        CREATE TEMP TABLE daily_report_part_organizations AS
        SELECT * FROM main.daily_report_part_organizations;",
    )
    .unwrap();
    let (a, b) = sources(&conn);
    for day in ["2024-01-06", "2024-01-07", "2024-01-08", "2024-01-09"] {
        conn.execute(
            "INSERT INTO temp.daily_report_part_organizations VALUES(?1,?2,'Север')",
            params![day, a],
        )
        .unwrap();
    }
    for (day, source, row_no, count, amount) in [
        ("2024-01-06", &a, 0, Some(10.), Some(100.)),
        ("2024-01-06", &a, 1, Some(5.), None),
        ("2024-01-06", &b, 0, None, Some(60.)),
        ("2024-01-07", &b, 0, None, Some(60.)),
        ("2024-01-08", &a, 0, Some(0.), Some(0.)),
    ] {
        conn.execute(
            "INSERT INTO temp.daily_report_part_rows VALUES(?1,?2,?3,'Север','Монтаж',?4,?5)",
            params![day, source, row_no, count, amount],
        )
        .unwrap();
    }
    for (day, count, amount, rows) in [
        ("2024-01-06", json!(15.), json!(null), 3),
        ("2024-01-07", json!(null), json!(60.), 1),
        ("2024-01-08", json!(0.), json!(0.), 1),
        ("2024-01-09", json!(0.), json!(0.), 0),
    ] {
        let report: serde_json::Value =
            serde_json::from_str(&daily_report_json(&conn, day, "projection").unwrap()).unwrap();
        assert_eq!(
            (&report["count"], &report["amount"]),
            (&count, &amount),
            "{day}"
        );
        let org = &report["organizationTotals"][0];
        assert_eq!((&org["count"], &org["amount"]), (&count, &amount), "{day}");
        assert_eq!(report["rows"].as_array().unwrap().len(), rows);
    }
}

#[test]
fn repacked_part_matches_other_source_by_facts_and_still_checks_the_file() {
    let (_root, _store, mut conn) = fixture();
    migrate_v4(&mut conn).unwrap();
    let (a, b) = sources(&conn);
    let rows = [row("Работа", 1., Some(100.))];
    apply(&mut conn, &a, DAY, 1, &rows).unwrap();
    let revision = read_model::revision(&conn).unwrap();
    let before = snapshot(&conn, DAY);
    let different = [row("Работа", 1., Some(101.))];
    for (file, data) in [(2, &rows), (1, &different)] {
        assert!(apply(&mut conn, &b, DAY, file, data)
            .unwrap_err()
            .contains("другого источника"));
        assert_eq!(read_model::revision(&conn).unwrap(), revision);
        assert_eq!(snapshot(&conn, DAY), before);
    }
    assert_eq!(
        apply(&mut conn, &a, DAY, 2, &rows).unwrap(),
        PartChange::Unchanged
    );
    assert_eq!(read_model::revision(&conn).unwrap(), revision);
    assert_eq!(snapshot(&conn, DAY), before);
}

#[test]
fn repacked_part_distinguishes_quality_and_offsetting_edits() {
    let (_root, _store, mut conn) = fixture();
    migrate_v4(&mut conn).unwrap();
    let (a, b) = sources(&conn);
    let save = |conn: &mut Connection, file, amounts: [f64; 2], issues| {
        apply_day_part_with_rows(
            conn,
            read_model::revision(conn).unwrap(),
            &DayPart {
                day: DAY,
                source_id: &a,
                file_sha256: [file; 32],
                organizations: &["Север"],
                rows: &[],
            },
            false,
            Some(issues),
            None,
            |visit| {
                visit(row("Первая", 1., Some(amounts[0])))?;
                visit(row("Вторая", 1., Some(amounts[1])))
            },
        )
        .unwrap()
    };
    save(&mut conn, 1, [70., 30.], "[]");
    apply(&mut conn, &b, DAY, 2, &[row("Работа", 1., Some(60.))]).unwrap();
    let before = read_model::revision(&conn).unwrap();
    let issues = r#"[{"kind":"warning","reason":"Проверить"}]"#;
    assert_eq!(save(&mut conn, 3, [70., 30.], issues), PartChange::Published);
    let reviewed = read_model::revision(&conn).unwrap();
    assert!(reviewed > before);
    assert_eq!(save(&mut conn, 4, [70., 30.], issues), PartChange::Unchanged);
    assert_eq!(read_model::revision(&conn).unwrap(), reviewed);
    assert_eq!(save(&mut conn, 5, [71., 29.], issues), PartChange::Published);
    assert!(read_model::revision(&conn).unwrap() > reviewed);
    let amounts: Vec<f64> = conn
        .prepare(
            "SELECT amount FROM daily_report_part_rows
             WHERE day=?1 AND source_id=?2 ORDER BY row_no",
        )
        .unwrap()
        .query_map(params![DAY, a], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(amounts, [71., 29.]);
    assert_eq!(values(&conn, DAY, Some(&b)), (1, 1., Some(60.), Some(1.)));
    assert_eq!(snapshot(&conn, DAY).1["amount"], 160.);
}

#[test]
fn publication_failure_rolls_back_parts_indexes_and_revision() {
    let (_root, _store, mut conn) = fixture();
    migrate_v4(&mut conn).unwrap();
    let (a, b) = sources(&conn);
    let original_quality = r#"[{"kind":"mismatch","reason":"Исходное замечание A"}]"#;
    let first = DayPart {
        day: DAY,
        source_id: &a,
        file_sha256: [1; 32],
        organizations: &["Север"],
        rows: &[],
    };
    let initial_revision = read_model::revision(&conn).unwrap();
    apply_day_part_with_rows(
        &mut conn,
        initial_revision,
        &first,
        false,
        Some(original_quality),
        None,
        |visit| visit(row("Общая", 1., Some(100.))),
    )
    .unwrap();
    apply(&mut conn, &b, DAY, 2, &[row("Общая", 2., Some(60.))]).unwrap();
    let original = snapshot(&conn, DAY);
    let rev = read_model::revision(&conn).unwrap();
    conn.execute_batch(
        "CREATE TEMP TRIGGER fail_projection BEFORE INSERT ON main.analysis_reports
         BEGIN SELECT RAISE(ABORT,'injected analysis index failure'); END;",
    )
    .unwrap();
    let replacement = DayPart {
        file_sha256: [3; 32],
        ..first
    };
    assert!(apply_day_part_with_rows(
        &mut conn,
        rev,
        &replacement,
        false,
        Some("[]"),
        None,
        |visit| visit(row("Новая", 3., Some(130.)))
    )
    .unwrap_err()
    .contains("injected analysis index failure"));
    let quality: String = conn
        .query_row(
            "SELECT issues FROM daily_report_part_quality WHERE day=?1 AND source_id=?2",
            params![DAY, a],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(quality, original_quality);
    assert_eq!(snapshot(&conn, DAY), original);
    assert_eq!(values(&conn, DAY, Some(&a)), (1, 1., Some(100.), Some(1.)));
    assert_eq!(values(&conn, DAY, Some(&b)), (1, 2., Some(60.), Some(2.)));
    assert_eq!(values(&conn, DAY, None), (2, 3., Some(160.), Some(3.)));
    assert_eq!(read_model::revision(&conn).unwrap(), rev);
    let valid: bool = conn
        .query_row(
            "SELECT valid FROM analysis_reports WHERE report_id=?1",
            [&original.0],
            |r| r.get(0),
        )
        .unwrap();
    assert!(valid);
    conn.execute_batch("DROP TRIGGER fail_projection;").unwrap();
    let overflow = [
        row("Очень большая сумма", 1., Some(f64::MAX)),
        row("Другая сумма", 1., Some(f64::MAX)),
    ];
    assert!(apply(&mut conn, &a, DAY, 3, &overflow)
        .unwrap_err()
        .contains("диапазон"));
    assert_eq!(snapshot(&conn, DAY), original);
    assert_eq!(read_model::revision(&conn).unwrap(), rev);
    assert_eq!(
        apply(&mut conn, &a, DAY, 3, &[row("Новая", 3., Some(130.))]).unwrap(),
        PartChange::Published
    );
    assert_eq!(snapshot(&conn, DAY).1["amount"], 190.);
    assert!(apply_day_part(
        &mut conn,
        rev,
        &DayPart {
            day: DAY,
            source_id: &a,
            file_sha256: [4; 32],
            organizations: &["Север"],
            rows: &[row("Новая", 4., Some(140.))],
        },
        false
    )
    .is_err());
    assert_eq!(snapshot(&conn, DAY).1["amount"], 190.);
}
