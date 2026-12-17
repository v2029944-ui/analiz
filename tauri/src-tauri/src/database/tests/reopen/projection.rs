use super::*;

fn seed_reports(root: &Path, days: usize) {
    let start = chrono::NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
    let mut data = payload(100, "Авто");
    let report = data["reports"][0].clone();
    data["reports"] = Value::Array(
        (0..days)
            .map(|offset| {
                let mut report = report.clone();
                let date = (start + chrono::Duration::days(offset as i64)).to_string();
                report["id"] = format!("day-{offset:04}").into();
                report["start"] = date.clone().into();
                report["end"] = date.into();
                report
            })
            .collect(),
    );
    save(root, data);
    arm_from_live(root);
    assert!(matches!(
        startup(root).unwrap().1,
        Startup::PersonalReady(6)
    ));
}

#[test]
fn personal_preparation_resumes_between_batches_and_handles_restored_projections() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    seed_reports(root, 45);
    let live = root.join(LIVE);
    let original = protected_rows(&live);
    run_child(root, "interrupt-preparation", 76);

    let (_lease, _, runtime) = ordinary_runtime(root);
    assert_eq!(prepare_like_frontend(&runtime).1, 25);
    assert_eq!(protected_rows(&live), original);
    drop(runtime);
    drop(_lease);

    let writer = Connection::open(&live).unwrap();
    writer
        .execute(
            "DELETE FROM management_report_meta WHERE report_id='day-0021'",
            [],
        )
        .unwrap();
    drop(writer);
    let copied = tempfile::tempdir().unwrap();
    let path = fs::canonicalize(copied.path()).unwrap().join(LIVE);
    let target = Storage::new_personal(root.into()).unwrap();
    let backup = fs::canonicalize(root)
        .unwrap()
        .join("reviewed-for-test.sqlite3");
    target.backup_sqlite_verified(&backup).unwrap();
    let review = target.restore_preview(&backup).unwrap();
    target
        .restore_verified_copy(&backup, &review.verification, &path)
        .unwrap();
    let (_lease, _, runtime) = ordinary_runtime(copied.path());
    assert_eq!(prepare_like_frontend(&runtime).1, 1);
    assert_eq!(protected_rows(&path), original);
}

#[test]
fn personal_projection_scopes_refuse_original_writes_and_rollback_a_batch() {
    use shared_runtime::Access;

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    seed_reports(root, 2);
    let (_lease, _, runtime) = ordinary_runtime(root);
    let status = runtime.status().unwrap();
    let token = Some(status.workspace_token.as_str());
    runtime
        .execute(token, Access::Read, |store| {
            personal_projection::assert_denied_sql(
                store,
                &[
                    "UPDATE reports SET json='{}'",
                    "DELETE FROM kv",
                    "UPDATE storage_revision SET revision=0",
                    "DELETE FROM report_data_sources",
                    "DELETE FROM composed_report_days",
                    "UPDATE daily_report_parts SET file_sha256=zeroblob(32)",
                    "DELETE FROM daily_report_part_organizations",
                    "DELETE FROM daily_report_part_rows",
                    "CREATE TABLE anything(id)",
                    "PRAGMA writable_schema=1",
                    "ATTACH ':memory:' AS other",
                ],
            )
        })
        .unwrap();

    let live = root.join(LIVE);
    let synthetic = Connection::open(&live).unwrap();
    synthetic
        .execute_batch(
            "CREATE TRIGGER synthetic_forbidden BEFORE INSERT ON management_report_meta
        WHEN NEW.report_id='day-0001' BEGIN UPDATE kv SET json='{}' WHERE name='settings'; END;",
        )
        .unwrap();
    let original = protected_rows(&live);
    let status = runtime.status().unwrap();
    let token = Some(status.workspace_token.as_str());
    let revision = runtime
        .execute(token, Access::Read, Storage::revision)
        .unwrap();
    let error = runtime
        .execute(token, Access::CachedIndex, |store| {
            store.index_unified_startup_page(
                revision,
                "day".into(),
                None,
                20,
                &ManagementJob::new(),
            )
        })
        .unwrap_err();
    assert!(error.contains("not authorized"), "{error}");
    let metadata: i64 = synthetic
        .query_row("SELECT count(*) FROM management_report_meta", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(metadata, 0);
    assert_eq!(protected_rows(&live), original);
}

#[test]
fn personal_startup_measurement_indexes_only_what_changed() {
    use shared_runtime::Access;
    use std::{io::Write, time::Instant};

    const DAYS: usize = 1096;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    seed_reports(root, DAYS);
    let live = root.join(LIVE);
    let original = protected_rows(&live);
    let measure = || {
        let start = Instant::now();
        let (_lease, _, runtime) = ordinary_runtime(root);
        let (revision, processed) = prepare_like_frontend(&runtime);
        let startup = start.elapsed();
        let token = runtime.status().unwrap().workspace_token;
        let filter = Instant::now();
        let amount = runtime
            .execute(Some(&token), Access::CachedRead, |store| {
                let request: analytics::DailySummaryRequest = serde_json::from_value(json!({
                    "revision":revision, "data":{"source_id":null}, "organizations":["СМУ16"],
                    "base":{"from":"2020-01-01","to":"2020-01-31"},
                    "current":{"from":"2020-02-01","to":"2020-02-29"}
                }))
                .map_err(err)?;
                Ok(store
                    .analysis_daily_summary(&request, &[], &[], None)
                    .map_err(err)?
                    .base
                    .total
                    .amount)
            })
            .unwrap();
        assert_eq!(amount, Some(3100.));
        (processed, startup, filter.elapsed())
    };

    let first = measure();
    assert_eq!(first.0, DAYS);
    assert_eq!(personal_projection::writer_opens(), [1, 1, 1]);
    assert_eq!(protected_rows(&live), original);
    let sealed = fs::read(&live).unwrap();
    let repeat = measure();
    assert_eq!(repeat.0, 0);
    assert_eq!(personal_projection::writer_opens(), [1, 1, 1]);
    assert_eq!(fs::read(&live).unwrap(), sealed);

    let writer = Connection::open(&live).unwrap();
    writer
        .execute(
            "UPDATE reports SET json=json_set(CAST(json AS TEXT),'$.rows[0].amount',125)
        WHERE id='day-0100'",
            [],
        )
        .unwrap();
    drop(writer);
    let changed_report = protected_rows(&live);
    let changed = measure();
    assert_eq!(changed.0, 1);
    assert_eq!(personal_projection::writer_opens(), [2, 1, 1]);
    assert_eq!(protected_rows(&live), changed_report);

    let writer = Connection::open(&live).unwrap();
    writer
        .execute(
            "UPDATE kv SET json=json_set(CAST(json AS TEXT),'$.orgNames[1]','Переименовано')
        WHERE name='settings'",
            [],
        )
        .unwrap();
    drop(writer);
    let changed_settings = protected_rows(&live);
    let settings = measure();
    assert_eq!(settings.0, 0);
    assert_eq!(personal_projection::writer_opens(), [2, 2, 2]);
    assert_eq!(protected_rows(&live), changed_settings);
    writeln!(std::io::stderr(),
        "F32_PERSONAL_STARTUP {} reports={DAYS} first={first:?} repeat={repeat:?} one_day={changed:?} settings={settings:?}",
        std::env::consts::OS).unwrap();
}

#[test]
fn personal_ipc_pages_share_the_checked_revision_but_not_a_writer() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    seed_reports(root, 47);
    let live = root.join(LIVE);
    let original = protected_rows(&live);
    let (_lease, _, runtime) = ordinary_runtime(root);
    let token = runtime.status().unwrap().workspace_token;
    let before = read_model::METADATA_SCANS.with(|n| n.get());
    let writers = personal_projection::writer_opens()[0];
    let mut cursor: Option<(String, String)> = None;
    for expected in [20, 20, 7, 0] {
        let batch = runtime
            .execute(Some(&token), shared_runtime::Access::CachedIndex, |store| {
                let rev = store.revision()?;
                store.index_unified_startup_page(
                    rev,
                    "day".into(),
                    cursor
                        .as_ref()
                        .map(|(date, id)| (date.as_str(), id.as_str())),
                    20,
                    &ManagementJob::new(),
                )
            })
            .unwrap();
        assert_eq!(batch.len(), expected);
        cursor = batch.into_iter().last().map(|h| (h.period_start, h.id));
        if expected == 7 {
            assert!(read_model::METADATA_SCANS.with(|n| n.get()) - before <= 2);
        }
    }
    assert_eq!(personal_projection::writer_opens()[0] - writers, 3);
    assert_eq!(protected_rows(&live), original);
}
