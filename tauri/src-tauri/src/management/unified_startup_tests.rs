use super::*;
use tempfile::tempdir;

#[test]
fn startup_batch_rolls_back_every_projection_and_retries_without_duplicates() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let conn = store.connect().unwrap();
    for day in 1..=21 {
        let date = format!("2024-02-{day:02}");
        let report = json!({"id":date,"type":"day","start":date,"end":date,"organizations":["A"],
               "rows":[{"organization":"A","work":"service","count":1,"amount":7}]});
        conn.execute(
            "INSERT INTO reports(id,report_type,period_start,period_end,json) VALUES(?1,'day',?1,?1,?2)",
            params![date, report.to_string()],
        ).unwrap();
    }
    let revision = store.revision().unwrap();
    let count = |table: &str| {
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    let batch = |after| {
        store.index_unified_startup_page(revision, "day".into(), after, 20, &ManagementJob::new())
    };

    conn.execute_batch(
        "CREATE TRIGGER reject_second_projection BEFORE INSERT ON management_report_meta
         WHEN NEW.report_id='2024-02-02' BEGIN SELECT RAISE(ABORT,'simulated indexing fault'); END;",
    ).unwrap();
    let failure = batch(None).unwrap_err();
    assert!(
        failure.contains("2024-02-02") && failure.contains("simulated indexing fault"),
        "{failure}"
    );
    for table in [
        "analysis_reports",
        "analysis_orgs",
        "report_row_index",
        "report_rows",
        "management_report_meta",
        "management_report_orgs",
    ] {
        assert_eq!(count(table), 0, "{table}");
    }
    assert_eq!(count("reports"), 21);
    assert_eq!(store.revision().unwrap(), revision);

    conn.execute_batch("DROP TRIGGER reject_second_projection")
        .unwrap();
    let first = batch(None).unwrap();
    assert_eq!(first.len(), 20);
    let last = first.last().unwrap();
    assert_eq!(last.id, "2024-02-20");
    let tail = batch(Some((&last.period_start, &last.id))).unwrap();
    assert_eq!(tail[0].id, "2024-02-21");
    assert!(batch(None).unwrap().is_empty());
    assert_eq!(count("management_report_meta"), 21);
    assert_eq!(count("report_rows"), 21);

    let filter = ManagementReportFilter {
        report_type: Some("day".into()),
        from: Some("2024-02-01".into()),
        to: Some("2024-02-01".into()),
        ..Default::default()
    };
    let report_window = || store.management_report_window(revision, &filter, 0, 1);
    assert_eq!(report_window().unwrap().total_rows, 1);
    assert_eq!(report_window().unwrap().rows[0].id, "2024-02-01");
    conn.execute(
        "DELETE FROM management_report_meta WHERE report_id='2024-02-21'",
        [],
    )
    .unwrap();
    assert_eq!(store.revision().unwrap(), revision);
    assert!(report_window().unwrap_err().contains("unindexed history"));
    assert_eq!(batch(None).unwrap()[0].id, "2024-02-21");
    assert_eq!(report_window().unwrap().total_rows, 1);
}

#[test]
fn restored_reports_preserve_quality_without_certifying_a_partial_raw_index() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let conn = store.connect().unwrap();
    let first = "2024-02-01";
    for (id, end, org) in [
        ("invalid-period", "2024-02-03", json!("A")),
        ("omitted-org", first, json!({"legacy":true})),
        ("ordinary", first, json!("A")),
    ] {
        let report = json!({"id":id, "type":"day", "start":first, "end":end,
            "organizations":["A"], "warnings":["Restored report warning"],
            "rows":[{"work":"service","organization":org,"amount":7,"count":1}]});
        conn.execute(
            "INSERT INTO reports(id,report_type,period_start,period_end,json) VALUES(?1,'day',?2,?3,?4)",
            params![id, first, end, report.to_string()],
        ).unwrap();
    }
    let revision = store.revision().unwrap();
    let headers = store
        .report_page(revision, &ReadFilter::default(), None, 20)
        .unwrap();
    assert_eq!(headers.len(), 3);
    for header in headers {
        store
            .index_unified_startup_report(&header, revision, &ManagementJob::new())
            .unwrap();
        let page = store
            .report_quality_page(revision, &header.id, QualityScope::Report, 0, 50)
            .unwrap();
        assert_eq!(
            serde_json::to_value(page).unwrap()["issues"][0]["reason"],
            "Restored report warning"
        );
    }
    let flags: (bool, bool, bool, bool) = conn.query_row(
        "SELECT
            EXISTS(SELECT 1 FROM analysis_reports WHERE report_id='invalid-period' AND issue='invalid_bounds'),
            EXISTS(SELECT 1 FROM management_report_meta WHERE report_id='invalid-period' AND amount=7),
            EXISTS(SELECT 1 FROM report_row_index WHERE report_id='omitted-org'),
            EXISTS(SELECT 1 FROM management_report_meta WHERE report_id='ordinary' AND amount=7)",
        [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
    ).unwrap();
    assert_eq!(flags, (true, true, false, true));
    assert_eq!(store.revision().unwrap(), revision);
}

#[test]
fn startup_pages_skip_complete_reports_and_revisit_invalidated_projections() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let conn = store.connect().unwrap();
    for day in ["2024-02-01", "2024-02-02", "2024-02-03"] {
        let report = json!({"id":day,"type":"day","start":day,"end":day,"organizations":["A"],
            "rows":[{"organization":"A","work":"service","count":1,"amount":7}]});
        conn.execute(
            "INSERT INTO reports(id,report_type,period_start,period_end,json) VALUES(?1,'day',?1,?1,?2)",
            params![day, report.to_string()],
        ).unwrap();
    }
    let revision = store.revision().unwrap();
    let page = |after| {
        store
            .startup_report_page(revision, "day".into(), after, 1)
            .unwrap()
    };
    let first = page(None);
    assert_eq!(first[0].id, "2024-02-01");
    store
        .index_unified_startup_report(&first[0], revision, &ManagementJob::new())
        .unwrap();

    let pending = page(None);
    assert_eq!(pending[0].id, "2024-02-02");
    let next = page(Some((&pending[0].period_start, &pending[0].id)));
    assert_eq!(next[0].id, "2024-02-03");

    conn.execute(
        "DELETE FROM management_report_meta WHERE report_id='2024-02-01'",
        [],
    )
    .unwrap();
    assert_eq!(page(None)[0].id, "2024-02-01");
    store
        .index_unified_startup_report(&first[0], revision, &ManagementJob::new())
        .unwrap();
    conn.execute("UPDATE reports SET json=json WHERE id='2024-02-01'", [])
        .unwrap();
    assert!(store
        .startup_report_page(revision, "day".into(), None, 1)
        .is_err());
    let current = store.revision().unwrap();
    assert_eq!(
        store
            .startup_report_page(current, "day".into(), None, 1)
            .unwrap()[0]
            .id,
        "2024-02-01"
    );
    assert!(store
        .startup_report_page(current, "week".into(), None, 1)
        .unwrap()
        .is_empty());
}
