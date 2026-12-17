use super::*;
use std::time::Instant;

fn populate(store: &Storage, count: usize) -> Connection {
    let c = store.connect().unwrap();
    let tx = c.unchecked_transaction().unwrap();
    for day in 0..count {
        let date = chrono::NaiveDate::from_ymd_opt(2024, 1, 1)
            .unwrap()
            .checked_add_days(chrono::Days::new(day as u64))
            .unwrap()
            .to_string();
        let doc = json!({"id":date,"type":"day","start":date,"end":date,"organizations":["A"],
            "rows":[{"organization":"A","work":"Service","count":1,"amount":7}]});
        tx.execute(
            "INSERT INTO reports(id,report_type,period_start,period_end,json) VALUES(?1,'day',?1,?1,?2)",
            params![date, doc.to_string()],
        ).unwrap();
    }
    tx.commit().unwrap();
    c
}

fn indexed(c: &Connection) -> usize {
    c.query_row("SELECT count(*) FROM report_row_index", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn startup_scans_once_per_connection_regardless_of_page_count() {
    // Count work, not wall-clock milliseconds. A slow CI runner must still
    // reject a full validation scan on each of the 20-report pages.
    for n in [20, 41, 201] {
        let dir = tempfile::tempdir().unwrap();
        let store = Storage::new(dir.path().into()).unwrap();
        let c = populate(&store, n);
        let rev = store.revision().unwrap();
        for expected in [n, 0] {
            let start = Instant::now();
            let before = read_model::METADATA_SCANS.with(|counter| counter.get());
            let mut messages = vec![];
            let actual = store
                .index_unified_startup_type(rev, "day".into(), &ManagementJob::new(), |count| {
                    assert_eq!(indexed(&c), count);
                    messages.push(count);
                    Ok(())
                })
                .unwrap();
            let scans = read_model::METADATA_SCANS.with(|counter| counter.get()) - before;
            eprintln!(
                "startup reports={n} indexed={actual} scans={scans} elapsed={:?}",
                start.elapsed()
            );
            assert_eq!(actual, expected);
            assert_eq!(messages, (20..=expected).step_by(20).collect::<Vec<_>>());
            assert_eq!(scans, 1);
            assert_eq!(indexed(&c), n);
            assert_eq!(store.revision().unwrap(), rev);
        }
    }
}

#[test]
fn external_header_write_invalidates_the_scan_even_at_the_same_revision() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let c = populate(&store, 41);
    c.execute(
        "UPDATE reports SET source_name=?1 WHERE id='2024-02-10'",
        ["я".repeat(32768)],
    )
    .unwrap();
    let rev = store.revision().unwrap();
    let before = read_model::METADATA_SCANS.with(|counter| counter.get());
    let error = store
        .index_unified_startup_type(rev, "day".into(), &ManagementJob::new(), |n| {
            assert_eq!(n, 20);
            // Simulate a separate writer that preserves the logical revision.
            // An ordinary UPDATE increments it through the reports trigger.
            let external = c.unchecked_transaction().unwrap();
            external
                .execute(
                    "UPDATE reports SET source_name=source_name||'x' WHERE id='2024-02-10'",
                    [],
                )
                .unwrap();
            external
                .execute(
                    "UPDATE storage_revision SET revision=?1 WHERE singleton=1",
                    [rev],
                )
                .unwrap();
            external.commit().unwrap();
            Ok(())
        })
        .unwrap_err();
    assert!(error.contains("64 KiB"), "{error}");
    assert_eq!(
        read_model::METADATA_SCANS.with(|counter| counter.get()) - before,
        2
    );
    assert_eq!(indexed(&c), 20);
    assert_eq!(store.revision().unwrap(), rev);
    c.execute(
        "UPDATE reports SET source_name='fixed' WHERE id='2024-02-10'",
        [],
    )
    .unwrap();
    let new_rev = store.revision().unwrap();
    assert_ne!(new_rev, rev);
    let stale = store
        .index_unified_startup_type(rev, "day".into(), &ManagementJob::new(), |_| Ok(()))
        .unwrap_err();
    assert!(stale.contains("Stale storage revision"), "{stale}");
    assert_eq!(indexed(&c), 20);
    assert_eq!(
        store
            .index_unified_startup_type(new_rev, "day".into(), &ManagementJob::new(), |_| Ok(()))
            .unwrap(),
        21
    );
    assert_eq!(indexed(&c), 41);
}

#[test]
fn an_external_index_change_before_the_cursor_is_not_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let external = populate(&store, 43);
    let rev = store.revision().unwrap();
    let before = read_model::METADATA_SCANS.with(|counter| counter.get());
    let indexed = store
        .index_unified_startup_type(rev, "day".into(), &ManagementJob::new(), |processed| {
            if processed == 20 {
                // Dropping an index entry does not change the reports or their revision.
                let changed = external
                    .execute(
                        "DELETE FROM management_report_meta WHERE report_id='2024-01-01'",
                        [],
                    )
                    .unwrap();
                assert_eq!(changed, 1);
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(indexed, 44);
    assert_eq!(
        read_model::METADATA_SCANS.with(|counter| counter.get()) - before,
        2
    );
    assert_eq!(store.revision().unwrap(), rev);
    let totals: (usize, f64) = external
        .query_row(
            "SELECT COUNT(*), SUM(amount) FROM management_report_meta",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(totals, (43, 301.));
}

#[test]
fn stop_and_failed_second_page_preserve_prior_commits_and_allow_retry() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let c = populate(&store, 61);
    let rev = store.revision().unwrap();
    let job = ManagementJob::new();
    let error = store
        .index_unified_startup_type(rev, "day".into(), &job, |n| {
            assert_eq!(n, 20);
            assert!(job.cancel());
            Ok(())
        })
        .unwrap_err();
    assert!(error.contains("cancelled"), "{error}");
    assert_eq!(indexed(&c), 20);
    c.execute_batch(
        "CREATE TRIGGER reject_late_report BEFORE INSERT ON management_report_meta
        WHEN NEW.report_id='2024-02-15' BEGIN SELECT RAISE(ABORT,'simulated fault'); END;",
    )
    .unwrap();
    let run =
        || store.index_unified_startup_type(rev, "day".into(), &ManagementJob::new(), |_| Ok(()));
    assert!(run().unwrap_err().contains("simulated fault"));
    assert_eq!(indexed(&c), 40);
    c.execute_batch("DROP TRIGGER reject_late_report").unwrap();
    assert_eq!(run().unwrap(), 21);
    assert_eq!(indexed(&c), 61);
    assert_eq!(run().unwrap(), 0);
    assert_eq!(
        c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
}

#[test]
fn large_startup_uses_bounded_multi_hundred_report_commits() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let db = populate(&store, 1_025);
    let revision = store.revision().unwrap();
    let scans = read_model::METADATA_SCANS.with(|n| n.get());
    let mut committed = 0;
    let indexed_count = store
        .index_unified_startup_type(revision, "day".into(), &ManagementJob::new(), |total| {
            assert!(
                (200..=500).contains(&(total - committed)),
                "{total} after {committed}"
            );
            assert_eq!(indexed(&db), total);
            committed = total;
            Ok(())
        })
        .unwrap();
    assert_eq!(indexed_count, 1_025);
    assert!(committed >= 1_000);
    assert_eq!(read_model::METADATA_SCANS.with(|n| n.get()) - scans, 1);
    assert_eq!(indexed(&db), 1_025);
}

#[test]
fn ipc_pages_validate_once_and_recheck_revision_before_reusing_the_scan() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let db = populate(&store, 67);
    let rev = store.revision().unwrap();
    let scans = read_model::METADATA_SCANS.with(|n| n.get());
    let page = |revision, cursor: Option<&ReportHeader>| {
        store.index_unified_startup_page(
            revision,
            "day".into(),
            cursor.map(|h| (h.period_start.as_str(), h.id.as_str())),
            20,
            &ManagementJob::new(),
        )
    };
    let first = page(rev, None).unwrap();
    let second = page(rev, first.last()).unwrap();
    let third = page(rev, second.last()).unwrap();
    assert_eq!((first.len(), second.len(), third.len()), (20, 20, 20));
    assert_eq!(read_model::METADATA_SCANS.with(|n| n.get()) - scans, 1);
    db.execute(
        "UPDATE reports SET source_name=?1 WHERE id='2024-03-07'",
        ["я".repeat(32_769)],
    )
    .unwrap();
    assert!(page(rev, third.last())
        .unwrap_err()
        .contains("Stale storage revision"));
    let changed = store.revision().unwrap();
    assert_ne!(changed, rev);
    assert!(page(changed, third.last()).unwrap_err().contains("64 KiB"));
    assert_eq!(indexed(&db), 60);
    db.execute(
        "UPDATE reports SET source_name=NULL WHERE id='2024-03-07'",
        [],
    )
    .unwrap();
    assert_eq!(
        page(store.revision().unwrap(), third.last()).unwrap().len(),
        7
    );
    assert_eq!(indexed(&db), 67);
}

#[test]
fn ipc_large_pages_roll_back_on_failure_and_detect_oversized_continuation() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let db = populate(&store, 513);
    let rev = store.revision().unwrap();
    let page = |after: Option<&ReportHeader>, size| {
        store.index_unified_startup_page(
            rev,
            "day".into(),
            after.map(|h| (h.period_start.as_str(), h.id.as_str())),
            size,
            &ManagementJob::new(),
        )
    };
    assert!(page(None, 501).is_err());
    let first = page(None, 256).unwrap();
    assert_eq!(first.len(), 256);
    db.execute_batch(
        "CREATE TRIGGER reject_large_batch BEFORE INSERT ON management_report_meta
        WHEN NEW.report_id='2025-01-01' BEGIN SELECT RAISE(ABORT,'large batch fault'); END;",
    )
    .unwrap();
    assert!(page(first.last(), 256)
        .unwrap_err()
        .contains("large batch fault"));
    assert_eq!(indexed(&db), 256);
    db.execute_batch("DROP TRIGGER reject_large_batch").unwrap();
    let second = page(first.last(), 256).unwrap();
    assert_eq!(second.len(), 256);
    let last: String = db
        .query_row("SELECT max(id) FROM reports", [], |r| r.get(0))
        .unwrap();
    let tx = db.unchecked_transaction().unwrap();
    tx.execute(
        "UPDATE reports SET source_name=?1 WHERE id=?2",
        params!["z".repeat(65537), last],
    )
    .unwrap();
    tx.execute(
        "UPDATE storage_revision SET revision=?1 WHERE singleton=1",
        [rev],
    )
    .unwrap();
    tx.commit().unwrap();
    assert!(page(second.last(), 256).unwrap_err().contains("64 KiB"));
    assert_eq!(indexed(&db), 512);
    db.execute("UPDATE reports SET source_name=NULL WHERE id=?1", [last])
        .unwrap();
    let current = store.revision().unwrap();
    assert_eq!(
        store
            .index_unified_startup_type(current, "day".into(), &ManagementJob::new(), |_| Ok(()))
            .unwrap(),
        1
    );
    assert_eq!(indexed(&db), 513);
}

#[test]
fn cancelling_a_large_startup_only_keeps_committed_reports() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let db = populate(&store, 701);
    let rev = store.revision().unwrap();
    let job = ManagementJob::new();
    let mut committed = 0;
    let result = store.index_unified_startup_type(rev, "day".into(), &job, |n| {
        assert!((200..=500).contains(&n), "first batch {n}");
        committed = n;
        assert!(job.cancel());
        Ok(())
    });
    assert!(result.unwrap_err().contains("cancelled"));
    assert_eq!(indexed(&db), committed);
    assert_eq!(
        store
            .index_unified_startup_type(rev, "day".into(), &ManagementJob::new(), |_| Ok(()))
            .unwrap(),
        701 - committed
    );
    assert_eq!(indexed(&db), 701);
}

fn shuffled_history(store: &Storage) -> Connection {
    let db = populate(store, 601);
    // Composed reports have opaque keys. Interleave them across the timeline.
    db.execute(
        "UPDATE reports SET id=printf('k%04d',(rowid*179)%601),
         json=json_set(json,'$.id',printf('k%04d',(rowid*179)%601))",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO reports(id,report_type,period_start,period_end,json)
         VALUES('k0001-week','week','2024-01-01','2024-01-07',?1)",
        [json!({"id":"k0001-week","type":"week","start":"2024-01-01","end":"2024-01-07",
            "organizations":["A"],"rows":[{"organization":"A","work":"Service","count":1,"amount":49}]})
            .to_string()],
    )
    .unwrap();
    db
}

#[test]
fn shuffled_keys_preserve_public_date_pages_and_partial_projection_repair() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let db = shuffled_history(&store);
    let rev = store.revision().unwrap();
    let page = |after: Option<&ReportHeader>| {
        store
            .index_unified_startup_page(
                rev,
                "day".into(),
                after.map(|h| (h.period_start.as_str(), h.id.as_str())),
                256,
                &ManagementJob::new(),
            )
            .unwrap()
    };
    let first = page(None);
    let next = page(first.last());
    assert_eq!((first.len(), next.len()), (256, 256));
    let dates: Vec<_> = first.iter().chain(&next).map(|h| &h.period_start).collect();
    assert!(dates.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(first[0].id, "k0179");
    db.execute("DELETE FROM analysis_reports WHERE report_id='k0179'", [])
        .unwrap();
    let run =
        || store.index_unified_startup_type(rev, "day".into(), &ManagementJob::new(), |_| Ok(()));
    assert_eq!(run().unwrap(), 90);
    assert_eq!(run().unwrap(), 0);
    assert_eq!(indexed(&db), 601);
    assert_eq!(store.revision().unwrap(), rev);
}

#[test]
fn bulk_stream_commits_adjacent_projection_keys_and_resumes_after_interruption() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let db = shuffled_history(&store);
    let rev = store.revision().unwrap();
    let job = ManagementJob::new();
    let mut committed = 0;
    let stopped = store.index_unified_startup_type(rev, "day".into(), &job, |n| {
        // A time-ordered batch of opaque IDs touches pages across the whole tree.
        // A key range covers precisely the first n day IDs, independent of timing.
        let (first, last): (String, String) = db
            .query_row(
                "SELECT MIN(report_id), MAX(report_id) FROM management_report_meta",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(first, "k0000");
        assert_eq!(last, format!("k{:04}", n - 1));
        assert_eq!(indexed(&db), n);
        committed = n;
        assert!(job.cancel());
        Ok(())
    });
    assert!(stopped.unwrap_err().contains("cancelled"));
    assert!((200..=500).contains(&committed));
    let run =
        || store.index_unified_startup_type(rev, "day".into(), &ManagementJob::new(), |_| Ok(()));
    assert_eq!(run().unwrap(), 601 - committed);
    assert_eq!(run().unwrap(), 0);
    let totals: (usize, f64) = db
        .query_row(
            "SELECT COUNT(*), SUM(amount) FROM management_report_meta",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(totals, (601, 4207.));
    assert_eq!(store.revision().unwrap(), rev);
}

#[test]
fn bulk_stream_rechecks_earlier_keys_after_external_projection_change() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let db = shuffled_history(&store);
    let rev = store.revision().unwrap();
    let scans = read_model::METADATA_SCANS.with(|n| n.get());
    let mut changed = false;
    let count = store
        .index_unified_startup_type(rev, "day".into(), &ManagementJob::new(), |_| {
            if !changed {
                let rows = db
                    .execute(
                        "DELETE FROM management_report_meta WHERE report_id='k0000'",
                        [],
                    )
                    .unwrap();
                assert_eq!(rows, 1);
                changed = true;
            }
            Ok(())
        })
        .unwrap();
    assert!(changed);
    assert_eq!(count, 602);
    assert_eq!(read_model::METADATA_SCANS.with(|n| n.get()) - scans, 2);
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM management_report_meta", [], |r| r
            .get::<_, usize>(
            0
        ))
        .unwrap(),
        601
    );
    assert_eq!(store.revision().unwrap(), rev);
}
