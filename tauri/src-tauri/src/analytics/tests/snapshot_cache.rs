use super::snapshot_cache::{SnapshotSize, RANGE_KEYS};
use super::*;
use crate::storage::analytics_tests::{fixture, prepare, query, scope};
use tempfile::tempdir;

fn cached_schema_version(store: &Storage) -> i64 {
    let c = store.connect_analysis_snapshot(None).unwrap();
    assert_eq!(
        count_sql(&c, "SELECT COUNT(*) FROM temp.an_snapshot_memo").unwrap(),
        1
    );
    c.pragma_query_value(Some("temp"), "schema_version", |row| row.get(0))
        .unwrap()
}

#[test]
fn pages_share_a_snapshot_across_equivalent_filter_handles() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().to_owned()).unwrap();
    let revision = prepare(&store, &fixture());
    let first_scope = scope(&store, revision, "day", &["A"], None);
    let second_scope = scope(&store, revision, "day", &["A"], None);
    let range = query("2024-02-28", "2024-02-29");
    let first = store
        .analysis_range_page(revision, &first_scope, &range, None, None, 1)
        .unwrap();
    let before = cached_schema_version(&store);
    let second = store
        .analysis_range_page(
            revision,
            &second_scope,
            &range,
            None,
            Some(&first[0].key),
            1,
        )
        .unwrap();
    assert_eq!(second.len(), 1);
    assert_ne!(first[0].key, second[0].key);
    assert_eq!(cached_schema_version(&store), before);
    let diagnostics = json!(store.analysis_cache_diagnostics());
    assert_eq!(diagnostics["snapshot"]["misses"], 1);
    assert_eq!(diagnostics["snapshot"]["hits"], 1);
    assert!(
        diagnostics["snapshot"]["retainedTempBytes"]
            .as_u64()
            .unwrap()
            > 0
    );
}

#[test]
fn temporary_filters_share_the_prepared_snapshot_without_shadowing_legacy_filters() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().to_owned()).unwrap();
    let revision = prepare(&store, &fixture());
    let selected = ["A".into()];
    let names = [];
    let range = query("2024-02-28", "2024-02-29");
    let legacy_scope = scope(&store, revision, "day", &["A"], None);
    let load = |after| {
        store
            .with_temporary_analysis_scope(
                revision,
                "day",
                &selected,
                &names,
                |analysis, selected_scope| {
                    analysis.analysis_range_page(revision, selected_scope, &range, None, after, 1)
                },
            )
            .unwrap()
    };
    let first = load(None);
    {
        let c = store.connect_analysis_snapshot(None).unwrap();
        c.execute_batch(
            "CREATE TEMP TABLE snapshot_probe(value); INSERT INTO snapshot_probe VALUES(1);",
        )
        .unwrap();
    }
    let second = load(Some(&first[0].key));
    assert_eq!(second.len(), 1);
    assert_ne!(first[0].key, second[0].key);
    {
        let c = store.connect_analysis_snapshot(None).unwrap();
        assert_eq!(
            count_sql(&c, "SELECT COUNT(*) FROM temp.snapshot_probe").unwrap(),
            1
        );
        assert_eq!(count_sql(&c, "SELECT COUNT(*) FROM sqlite_temp_schema WHERE name IN ('analysis_filters','analysis_filter_items')").unwrap(), 0);
    }
    let legacy = store
        .analysis_range_page(revision, &legacy_scope, &range, None, None, 1)
        .unwrap();
    assert_eq!(json!(legacy), json!(first));
}

#[test]
fn snapshots_follow_report_updates_and_stay_inside_their_database() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().join("first")).unwrap();
    let other = Storage::new(dir.path().join("second")).unwrap();
    let mut data = fixture();
    let revision = prepare(&store, &data);
    let first_scope = scope(&store, revision, "day", &["A"], None);
    let range = query("2024-02-28", "2024-02-29");
    let first = store
        .analysis_range_summary(revision, &first_scope, &range)
        .unwrap();

    data["reports"][0]["rows"][0]["count"] = json!(200.);
    assert_eq!(prepare(&other, &data), revision);
    let other_scope = scope(&other, revision, "day", &["A"], None);
    let second = other
        .analysis_range_summary(revision, &other_scope, &range)
        .unwrap();
    assert_ne!(first.total.count, second.total.count);
    assert_eq!(
        store
            .analysis_range_summary(revision, &first_scope, &range)
            .unwrap()
            .total
            .count,
        first.total.count
    );

    let next = prepare(&store, &data);
    assert_ne!(next, revision);
    assert!(store
        .analysis_range_summary(revision, &first_scope, &range)
        .is_err());
    let updated_scope = scope(&store, next, "day", &["A"], None);
    assert_eq!(
        store
            .analysis_range_summary(next, &updated_scope, &range)
            .unwrap()
            .total
            .count,
        second.total.count
    );

    // A write from a different SQLite connection also invalidates the
    // preparation when it does not change the report revision.
    store
        .connect()
        .unwrap()
        .execute(
            "UPDATE report_rows SET count=count+1 WHERE report_id='a' AND work='one'",
            [],
        )
        .unwrap();
    assert_ne!(
        store
            .analysis_range_summary(next, &updated_scope, &range)
            .unwrap()
            .total
            .count,
        second.total.count
    );
}

#[test]
fn comparison_keeps_the_unchanged_range_slot() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().to_owned()).unwrap();
    let revision = prepare(&store, &fixture());
    let scope = scope(&store, revision, "day", &["A"], None);
    let mut comparison = ComparisonQuery {
        before: query("2024-02-28", "2024-02-28"),
        after: query("2024-02-29", "2024-02-29"),
        percent: 5.,
        min_count: 0.,
        min_amount: 0.,
    };
    let first = store
        .analysis_comparison_summary(revision, &scope, &comparison)
        .unwrap();
    store
        .connect_analysis_snapshot(None)
        .unwrap()
        .execute_batch(
            "CREATE TEMP TRIGGER protect_range BEFORE DELETE ON an_values
         WHEN OLD.slot=1 BEGIN SELECT RAISE(ABORT,'unchanged range was cleared'); END;",
        )
        .unwrap();
    comparison.after = query("2024-03-01", "2024-03-01");
    let second = store
        .analysis_comparison_summary(revision, &scope, &comparison)
        .unwrap();
    assert_eq!(json!(first.before), json!(second.before));
    assert_ne!(first.after.total.count, second.after.total.count);
}

#[test]
fn oversized_and_failed_reads_do_not_replace_the_previous_snapshot() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().to_owned()).unwrap();
    let revision = prepare(&store, &fixture());
    let scope = scope(&store, revision, "day", &["A"], None);
    let normal = query("2024-02-28", "2024-02-29");
    let oversized = query("2024-02-28", "2024-03-01");
    store
        .analysis_range_summary(revision, &scope, &normal)
        .unwrap();
    let before = cached_schema_version(&store);
    let expected = store
        .analysis()
        .with_snapshot(revision, &scope, |tx| {
            fill_range(tx, &scope, &oversized, 1)?;
            range_summary(tx, &scope, 1)
        })
        .unwrap();
    let actual = store
        .analysis()
        .with_cached_snapshot(
            revision,
            &scope,
            json!(["range", oversized]),
            SnapshotSize::range("SELECT 500001"),
            |tx| fill_range(tx, &scope, &oversized, 1),
            |tx| range_summary(tx, &scope, 1),
        )
        .unwrap();
    assert_eq!(json!(actual), json!(expected));
    assert_eq!(cached_schema_version(&store), before);
    let diagnostics = json!(store.analysis_cache_diagnostics());
    assert_eq!(diagnostics["snapshot"]["budgetRejections"], 1);
    assert_eq!(diagnostics["snapshot"]["evictions"], 0);

    let failure = store.analysis().with_cached_snapshot(
        revision,
        &scope,
        json!(["failed-read"]),
        SnapshotSize::range(RANGE_KEYS),
        |tx| fill_range(tx, &scope, &oversized, 1),
        |tx| -> Result<(), String> {
            tx.execute_batch("CREATE TEMP TABLE cancelled(value)")
                .map_err(err)?;
            Err("cancelled".into())
        },
    );
    assert_eq!(failure.unwrap_err(), "cancelled");
    assert_eq!(cached_schema_version(&store), before);
}

#[test]
fn snapshot_read_errors_keep_their_codes_from_sqlite_to_ipc() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let revision = prepare(&store, &fixture());
    let mut scope = scope(&store, revision, "day", &["A"], None);
    let range = query("2024-02-28", "2024-02-29");
    let analysis = store.analysis();

    let stale = analysis
        .analysis_range_summary(revision + 1, &scope, &range)
        .unwrap_err();
    assert_eq!(stale, AnalysisReadError::StaleRevision);
    assert_eq!(json!(stale)["code"], "stale_revision");

    scope.organizations = "unavailable".into();
    let filter = analysis
        .analysis_range_summary(revision, &scope, &range)
        .unwrap_err();
    assert_eq!(filter, AnalysisReadError::InvalidFilter);
    assert_eq!(json!(filter)["code"], "invalid_filter");

    // Rollback mode makes an exclusive connection lock observable to a real
    // reader. The application database above continues to use WAL.
    let path = dir.path().join("busy.sqlite3");
    let writer = Connection::open(&path).unwrap();
    writer
        .execute_batch(
            "CREATE TABLE storage_revision(singleton, revision);
        INSERT INTO storage_revision VALUES(1, 1); BEGIN EXCLUSIVE;",
        )
        .unwrap();
    let reader = Connection::open(&path).unwrap();
    reader.busy_timeout(std::time::Duration::ZERO).unwrap();
    let busy = crate::storage::read_model::check_analysis_revision(&reader, 1).unwrap_err();
    assert_eq!(busy, AnalysisReadError::Busy);
    assert_eq!(json!(busy)["code"], "busy");
}

#[test]
fn identical_snapshot_requests_read_in_parallel() {
    use std::{sync::mpsc, time::Duration};

    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let revision = prepare(&store, &fixture());
    let scope = scope(&store, revision, "day", &["A"], None);
    let range = query("2024-02-28", "2024-02-29");
    let (results, finished) = mpsc::channel();

    std::thread::scope(|threads| {
        let (release, wait) = mpsc::channel();
        let (ready, entered) = mpsc::channel();
        let store = &store;
        let scope = &scope;
        let range = &range;
        threads.spawn(move || {
            store
                .analysis()
                .with_range_snapshot(revision, scope, range, |tx| -> Result<(), String> {
                    ready.send(json!(range_summary(tx, scope, 1)?)).unwrap();
                    wait.recv_timeout(Duration::from_secs(5)).unwrap();
                    Ok(())
                })
                .unwrap();
        });
        let first = entered.recv_timeout(Duration::from_secs(5)).unwrap();
        threads.spawn(move || {
            let second = store
                .analysis_range_summary(revision, scope, range)
                .unwrap();
            results.send(json!(second)).unwrap();
        });
        let second = finished.recv_timeout(Duration::from_secs(3));
        release.send(()).unwrap();
        assert_eq!(
            first,
            second.expect("second reader must finish while first holds its slot")
        );
    });
    let diagnostics = json!(store.analysis_cache_diagnostics());
    assert_eq!(diagnostics["snapshot"]["misses"], 2);
    assert_eq!(diagnostics["snapshot"]["queuedReads"], 0);
}

#[test]
fn queued_snapshot_can_be_cancelled_before_the_connection_is_released() {
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let revision = prepare(&store, &fixture());
    let scope = scope(&store, revision, "day", &["A"], None);
    let range = query("2024-02-28", "2024-02-29");
    let control = AnalysisReadControl::default();
    let (done, result) = mpsc::channel();

    std::thread::scope(|threads| {
        let held = [
            store.connect_analysis_snapshot(None).unwrap(),
            store.connect_analysis_snapshot(None).unwrap(),
        ];
        threads.spawn(|| {
            done.send(
                store
                    .analysis()
                    .with_read_control(Some(&control))
                    .analysis_range_summary(revision, &scope, &range),
            )
            .unwrap();
        });
        let start = Instant::now();
        while json!(store.analysis_cache_diagnostics())["snapshot"]["queuedReads"] == 0 {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "reader did not queue"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        control.cancel();
        let error = result
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap_err();
        assert_eq!(error, AnalysisReadError::Cancelled);
        drop(held);
    });

    assert!(store
        .analysis_range_summary(revision, &scope, &range)
        .is_ok());
    let diagnostics = json!(store.analysis_cache_diagnostics());
    assert_eq!(diagnostics["snapshot"]["queuedReads"], 1);
    assert!(diagnostics["snapshot"]["queuedMicros"].as_u64().unwrap() > 0);
}

#[test]
fn interruption_during_preparation_keeps_the_previous_snapshot_reusable() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let revision = prepare(&store, &fixture());
    let scope = scope(&store, revision, "day", &["A"], None);
    let range = query("2024-02-28", "2024-02-29");
    let previous = store
        .analysis_range_summary(revision, &scope, &range)
        .unwrap();
    let control = AnalysisReadControl::default();
    let analysis = store.analysis();
    let result: Result<(), String> = analysis
        .with_read_control(Some(&control))
        .with_cached_snapshot(
            revision,
            &scope,
            json!(["large query"]),
            SnapshotSize::range(RANGE_KEYS),
            |tx| {
                control.cancel();
                tx.query_row(
                "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<1000000)
                 SELECT SUM(n) FROM seq",
                [],
                |row| row.get::<_, i64>(0),
            ).map(|_| ()).map_err(err)
            },
            |_| panic!("interrupted query must not reach the read phase"),
        );
    let error = result.unwrap_err();
    assert!(error.contains("interrupted"), "{error}");
    let next = store
        .analysis_range_summary(revision, &scope, &range)
        .unwrap();
    assert_eq!(json!(previous), json!(next));
    let diagnostics = json!(store.analysis_cache_diagnostics());
    assert_eq!(diagnostics["snapshot"]["hits"], 1);
    assert_eq!(diagnostics["snapshot"]["evictions"], 0);
}
