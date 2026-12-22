use super::wire::{attach_wire, wire_schema, TABLES};
use super::*;
use rusqlite::Connection;
use serde_json::json;
use std::sync::{Arc, Barrier};

fn exchange_folder() -> TempDir {
    match std::env::var_os("ANALIZ_TEST_SMB_PARENT") {
        Some(parent) => tempfile::tempdir_in(parent).unwrap(),
        None => tempfile::tempdir().unwrap(),
    }
}

#[test]
fn generation_objects_publish_without_clobbering_on_the_exchange_volume() {
    let remote = exchange_folder();
    v2::check_immutable_publication(remote.path());
}

#[test]
fn parts_reset_keeps_the_anchor_sources_and_complete_reserves() {
    let local = tempfile::tempdir().unwrap();
    let share = exchange_folder();
    let folder = directory(share.path()).unwrap();
    report_parts_snapshot::tests::check_parts_reset_on_share(local.path(), &folder);
}

#[test]
fn measures_a_burst_of_analytics_reads_on_the_windows_smb_runner() {
    use crate::storage::shared_runtime::{Access, Runtime};
    use std::time::Instant;

    if std::env::var_os("ANALIZ_TEST_SMB_PARENT").is_none() {
        return;
    }
    let remote = exchange_folder();
    let local = tempfile::tempdir().unwrap();
    let checkout = Checkout::open(remote.path(), local.path()).unwrap();
    checkout.storage.save(json!({
        "reports": [{"id":"smb-metrics", "type":"day", "start":"2024-02-29", "end":"2024-02-29", "rows":[]}],
        "settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}
    })).unwrap();
    assert_eq!(checkout.commit().unwrap(), 1);
    let client = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(client.path().to_owned()).unwrap();
    runtime.grant(remote.path().to_owned()).unwrap();
    let status = runtime.connect(remote.path()).unwrap();
    let token = Some(status.workspace_token.as_str());
    let revision = runtime
        .execute(token, Access::Read, |store| store.revision())
        .unwrap();
    let burst = |access| {
        let started = Instant::now();
        for _ in 0..15 {
            assert_eq!(
                runtime
                    .execute(token, access, |store| store.revision())
                    .unwrap(),
                revision
            );
        }
        started.elapsed().as_secs_f64() * 1_000.0
    };
    let mut strict = Vec::new();
    let mut cached = Vec::new();
    for _ in 0..5 {
        strict.push(burst(Access::Read));
        cached.push(burst(Access::CachedRead));
    }
    strict.sort_by(f64::total_cmp);
    cached.sort_by(f64::total_cmp);
    // Write directly so the metric is visible even with libtest capturing
    // print macros in the existing Windows SMB workflow.
    writeln!(
        std::io::stdout(),
        "SMB_ANALYTICS_READS=15 TRIALS=5 STRICT_MEDIAN_MS={:.3} CACHED_MEDIAN_MS={:.3}",
        strict[2],
        cached[2],
    )
    .unwrap();
}

#[test]
fn cached_checkout_syncs_over_the_shared_folder_and_recovers_from_a_bad_index() {
    let remote = exchange_folder();
    let writer = tempfile::tempdir().unwrap();
    let reader = tempfile::tempdir().unwrap();
    let publish = |id| {
        let checkout = Checkout::open(remote.path(), writer.path()).unwrap();
        checkout.storage.save(json!({
            "reports": [{"id":id, "type":"day", "start":"2024-02-29", "end":"2024-02-29", "rows":[]}],
            "settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}
        })).unwrap();
        checkout.commit().unwrap()
    };
    for (number, name) in [(1, "first"), (2, "second"), (3, "third")] {
        assert_eq!(publish(name), number);
        let index = path(remote.path(), number).with_extension("blocks");
        assert!(index.is_file());
        if number == 2 {
            // A snapshot may be visible before its optional index is available.
            fs::remove_file(&index).unwrap();
        }
        if number == 3 {
            // The bad block is treated as an optimization failure; the full
            // snapshot digest must still agree before the update is installed.
            let mut index_bytes = fs::read(&index).unwrap();
            index_bytes[0] ^= 1;
            fs::write(&index, index_bytes).unwrap();
        }
        let mut checkout = Checkout::open(remote.path(), reader.path()).unwrap();
        assert_eq!(checkout.storage.load().unwrap()["reports"][0]["id"], name);
        checkout.retain(None);
    }
}

#[test]
fn failed_snapshot_install_leaves_no_block_index_and_can_be_retried() {
    let remote = exchange_folder();
    let client = tempfile::tempdir().unwrap();
    let checkout = Checkout::open(remote.path(), client.path()).unwrap();
    let publication = checkout
        .snapshot
        .prepare_publication(&checkout.storage)
        .unwrap();
    let folder = &publication.folder;
    let target = path(folder, 1);
    let index = target.with_extension("blocks");
    let staged = NamedTempFile::new_in(folder).unwrap();
    {
        let _lock = lock_publication(folder).unwrap();
        fs::write(&target, b"unconfirmed snapshot").unwrap();
        assert!(publication.finish_publication(staged, &target).is_err());
        assert!(!index.exists());
        assert_eq!(fs::read(&target).unwrap(), b"unconfirmed snapshot");
        fs::remove_file(&target).unwrap();
    }
    assert_eq!(publication.publish().unwrap(), 1);
    assert!(target.is_file());
    assert!(index.is_file());
}

#[test]
fn nested_group_edits_sync_between_clients_without_changing_reports() {
    let share = exchange_folder();
    super::super::shared_runtime::tests::verify_nested_group_edits_between_clients(share.path());

    let shared = directory(share.path()).unwrap();
    let generation = head(&shared).unwrap();
    let mut snapshot = open_regular(&path(&shared, generation)).unwrap();
    let (digest, reset) = snapshot_header(&mut snapshot, generation).unwrap();
    let mut wire = NamedTempFile::new().unwrap();
    assert_eq!(
        transfer_snapshot(&mut snapshot, wire.as_file_mut(), reset).unwrap(),
        digest
    );
    let wire = wire.into_temp_path();
    let conn = Connection::open_in_memory().unwrap();
    attach_wire(&conn, &wire, true).unwrap();
    wire_schema(&conn).unwrap();
    // Old readers require exactly TABLES.len() objects. An explicit format
    // marker makes tree snapshots fail closed in those clients.
    let objects: usize = conn
        .query_row("SELECT count(*) FROM wire.sqlite_schema", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(objects, TABLES.len() + 1);
}

#[test]
fn snapshot_rejects_a_database_from_another_checkout() {
    let shared = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let active = Checkout::open(shared.path(), local.path()).unwrap();
    let other = Checkout::open(shared.path(), local.path()).unwrap();
    let mixed = Checkout {
        snapshot: active.snapshot,
        storage: other.storage,
    };
    assert!(mixed.fork(local.path()).is_err());
    assert!(mixed.snapshot.prepare_publication(&mixed.storage).is_err());
    assert_eq!(head(shared.path()).unwrap(), 0);
}

#[test]
fn retention_preserves_lost_acknowledgement_and_stops_when_history_is_corrupt() {
    let folder = exchange_folder();
    let client = tempfile::tempdir().unwrap();
    let initial = Checkout::open(folder.path(), client.path()).unwrap();
    let first = initial
        .snapshot
        .prepare_publication(&initial.storage)
        .unwrap();
    let shared = fs::canonicalize(folder.path()).unwrap();
    assert_eq!(first.publish().unwrap(), 1);
    for number in 2..=9 {
        assert_eq!(
            Checkout::open(&shared, client.path())
                .unwrap()
                .commit()
                .unwrap(),
            number
        );
    }
    let latest = Checkout::open(&shared, client.path()).unwrap();
    let digest = latest.snapshot.verified_digest();
    let lock = lock_publication(&shared).unwrap();
    assert!(retention::configure(&shared, true, 9, digest.as_deref()).is_err());
    assert!(!retention::enabled(&shared).unwrap());
    drop(lock);
    let retained = path(&shared, 8);
    let retained_bytes = fs::read(&retained).unwrap();
    fs::write(&retained, b"corrupt").unwrap();
    assert!(retention::configure(&shared, true, 9, digest.as_deref()).is_err());
    assert!(
        path(&shared, 1).exists(),
        "a damaged survivor cannot replace a good older snapshot"
    );
    fs::write(&retained, retained_bytes).unwrap();
    let prune_candidate = path(&shared, 2);
    let candidate_bytes = fs::read(&prune_candidate).unwrap();
    fs::write(&prune_candidate, b"corrupt").unwrap();
    assert!(retention::configure(&shared, true, 9, digest.as_deref()).is_err());
    assert!(
        path(&shared, 1).exists() && prune_candidate.exists(),
        "pruning requires verification of every candidate"
    );
    fs::write(prune_candidate, candidate_bytes).unwrap();
    retention::configure(&shared, true, 9, digest.as_deref()).unwrap();
    for number in 1..=9 {
        assert_eq!(path(&shared, number).exists(), number >= 7);
    }
    assert_eq!(
        first.publish().unwrap(),
        1,
        "a committed but unacknowledged publication can be retried after pruning"
    );
    let ledger = shared.join(".analiz-retention-v1.bin");
    let original = fs::read(&ledger).unwrap();
    fs::write(&ledger, b"corrupt").unwrap();
    assert!(generation_digest(&shared, 1).is_err());
    assert_eq!(latest.commit().unwrap(), 10);
    let latest = Checkout::open(&shared, client.path()).unwrap();
    assert!(
        retention::maintain(&shared, 10, latest.snapshot.verified_digest().as_deref()).is_err()
    );
    assert!(
        path(&shared, 7).exists(),
        "no snapshot is deleted without verified history"
    );
    fs::remove_file(&ledger).unwrap();
    assert!(
        retention::maintain(&shared, 10, latest.snapshot.verified_digest().as_deref()).is_err()
    );
    assert!(
        path(&shared, 7).exists(),
        "a missing history cannot be replaced with a partial new one"
    );
    fs::write(&ledger, original).unwrap();
    retention::maintain(&shared, 10, latest.snapshot.verified_digest().as_deref()).unwrap();
    assert!(!path(&shared, 7).exists());
    assert_eq!(head(&shared).unwrap(), 10);
}

#[test]
fn simultaneous_publications_keep_one_complete_generation_and_cancel_is_local() {
    let folder = exchange_folder();
    let clients = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let barrier = Arc::new(Barrier::new(2));
    let results = std::thread::scope(|threads| {
        let mut workers = Vec::new();
        for (i, client) in clients.iter().enumerate() {
            let checkout = Checkout::open(folder.path(), client.path()).unwrap();
            let barrier = Arc::clone(&barrier);
            workers.push(threads.spawn(move || {
                let id = format!("source-{i}");
                checkout.storage.save(json!({"reports":[{"id":id,"type":"day",
                    "start":"2024-02-29","end":"2024-02-29","rows":[]}],"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}})).unwrap();
                barrier.wait();
                (id, checkout.commit())
            }));
        }
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(results.iter().filter(|(_, r)| r.is_ok()).count(), 1);
    let (winner, result) = results.iter().find(|(_, r)| r.is_ok()).unwrap();
    assert_eq!(result.as_ref().unwrap(), &1);
    let checkout = Checkout::open(folder.path(), clients[1].path()).unwrap();
    let data = checkout.storage.load().unwrap();
    assert_eq!(data["reports"].as_array().unwrap().len(), 1);
    assert_eq!(data["reports"][0]["id"].as_str(), Some(winner.as_str()));
    checkout.storage.save(json!({"reports":[],"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}})).unwrap();
    drop(checkout);
    let fresh = Checkout::open(folder.path(), clients[0].path()).unwrap();
    assert_eq!(fresh.storage.load().unwrap(), data);
    assert_eq!(fresh.commit().unwrap(), 2);
    assert_eq!(head(folder.path()).unwrap(), 2);
}

#[test]
fn another_client_reads_the_committed_xlsx_without_reading_the_source_file() {
    use crate::storage::{import_apply_tests, ImportConfirmation, ImportJob};
    use analiz_import_core::StageArea;
    let folder = exchange_folder();
    let writer = tempfile::tempdir().unwrap();
    let reader = tempfile::tempdir().unwrap();
    let source = writer.path().join("daily.xlsx");
    import_apply_tests::fixture(&source, 3);
    let area = StageArea::open(writer.path().join("stage")).unwrap();
    let prepared = import_apply_tests::prepared(&area, &source, "day", "2026-11-01");
    let checkout = Checkout::open(folder.path(), writer.path()).unwrap();
    let preview = checkout.storage.preview_import(&prepared).unwrap();
    assert_eq!(head(folder.path()).unwrap(), 0);
    let receipt = checkout
        .storage
        .apply_import(
            &prepared,
            &preview,
            ImportConfirmation::default(),
            &ImportJob::new(),
            |_| {},
        )
        .unwrap();
    assert_eq!((receipt.reports, receipt.rows), (1, 3));
    let mut confirmed = checkout.storage.load().unwrap();
    confirmed["reports"][0]
        .as_object_mut()
        .unwrap()
        .remove("desktopFolder");
    checkout.commit().unwrap();
    drop(prepared);
    fs::remove_file(&source).unwrap();
    let fresh = Checkout::open(folder.path(), reader.path()).unwrap();
    assert_eq!(fresh.storage.load().unwrap(), confirmed);
    let revision = fresh.storage.revision().unwrap();
    let filter = crate::storage::ReadFilter::default();
    for header in fresh
        .storage
        .report_page(revision, &filter, None, 20)
        .unwrap()
    {
        fresh
            .storage
            .index_unified_startup_report(&header, revision, &crate::storage::ManagementJob::new())
            .unwrap();
    }
    assert_eq!(
        fresh
            .storage
            .row_page(revision, &filter, None, 20)
            .unwrap()
            .len(),
        3
    );
    assert_eq!(confirmed["reports"][0]["start"], "2026-11-01");
    assert_eq!(confirmed["reports"][0]["rows"].as_array().unwrap().len(), 3);
}

#[test]
fn retry_after_lost_acknowledgement_keeps_later_imports_and_checks_actual_bytes() {
    let folder = exchange_folder();
    let client = tempfile::tempdir().unwrap();
    let checkout = Checkout::open(folder.path(), client.path()).unwrap();
    let publication = checkout
        .snapshot
        .prepare_publication(&checkout.storage)
        .unwrap();
    assert_eq!(publication.publish().unwrap(), 1);
    // Another writer advances the shared state before this caller retries.
    assert_eq!(
        Checkout::open(folder.path(), client.path())
            .unwrap()
            .commit()
            .unwrap(),
        2
    );
    assert_eq!(publication.publish().unwrap(), 1);
    assert_eq!(head(folder.path()).unwrap(), 2);
    OpenOptions::new()
        .append(true)
        .open(path(folder.path(), 1))
        .unwrap()
        .write_all(b"damage")
        .unwrap();
    assert!(publication.publish().is_err());
}

#[test]
fn incomplete_staging_is_invisible_and_corrupt_generation_is_rejected() {
    let folder = exchange_folder();
    let client = tempfile::tempdir().unwrap();
    fs::write(folder.path().join(".interrupted-upload"), b"incomplete").unwrap();
    assert_eq!(head(folder.path()).unwrap(), 0);
    Checkout::open(folder.path(), client.path())
        .unwrap()
        .commit()
        .unwrap();
    OpenOptions::new()
        .append(true)
        .open(path(folder.path(), 1))
        .unwrap()
        .write_all(b"damage")
        .unwrap();
    assert!(Checkout::open(folder.path(), client.path()).is_err());
}
#[test]
fn shared_copy_keeps_report_provenance_but_never_transports_a_local_grant() {
    let folder = exchange_folder();
    let writer = tempfile::tempdir().unwrap();
    let reader = tempfile::tempdir().unwrap();
    let excel = writer.path().join("private-machine-excel-marker");
    fs::create_dir(&excel).unwrap();
    let checkout = Checkout::open(folder.path(), writer.path()).unwrap();
    checkout
        .storage
        .set_folder(excel.to_str().unwrap().into())
        .unwrap();
    checkout
        .storage
        .save(
            json!({"reports":[{"id":"r","type":"day","start":"2026-02-28","end":"2026-02-28",
        "desktopSource":"report.xlsx","desktopFolder":excel,"sourceImportMode":"folder","rows":[]}],
        "settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}}),
        )
        .unwrap();
    let conn = checkout.storage.connect().unwrap();
    conn.execute(
        "INSERT INTO report_source_ownership VALUES('r','report.xlsx',?1,'folder')",
        [excel.to_str().unwrap()],
    )
    .unwrap();
    drop(conn);
    checkout.commit().unwrap();
    let bytes = fs::read(path(folder.path(), 1)).unwrap();
    assert!(!bytes
        .windows(b"private-machine-excel-marker".len())
        .any(|s| s == b"private-machine-excel-marker"));
    let received = Checkout::open(folder.path(), reader.path()).unwrap();
    let report = &received.storage.load().unwrap()["reports"][0];
    assert!(report.get("desktopFolder").is_none());
    assert_eq!(report["sourceImportMode"], "folder");
    let conn = received.storage.connect().unwrap();
    assert!(super::super::read_key(&conn, "config").unwrap().is_none());
    let grant: (String, String) = conn
        .query_row(
            "SELECT folder,mode FROM report_source_ownership WHERE report_id='r'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(grant, (String::new(), "manual".into()));
}

#[test]
fn reject_unknown_schema_and_local_config_even_if_sender_rehashes_the_snapshot() {
    // Harmless foreign objects exercise the structural allowlist.
    for alteration in [
        "CREATE TABLE unrelated(note TEXT)",
        "CREATE VIEW unrelated AS SELECT 1",
        "INSERT INTO kv VALUES('config','{}')",
        "INSERT INTO report_source_diagnostic_links VALUES('no-report','no-owner')",
        r#"INSERT INTO reports VALUES('r','day','2026-01-01','2026-01-01',NULL,'{"desktopFolder":"unapproved"}')"#,
    ] {
        let folder = exchange_folder();
        let client = tempfile::tempdir().unwrap();
        let source = Checkout::open(folder.path(), client.path()).unwrap();
        let wire = client.path().join("foreign.sqlite3");
        export_wire(&source.storage, &wire).unwrap();
        let c = Connection::open(&wire).unwrap();
        c.execute_batch(alteration).unwrap();
        drop(c);
        let mut bytes = File::open(wire).unwrap();
        let checksum = transfer(&mut bytes, &mut std::io::sink()).unwrap();
        bytes.rewind().unwrap();
        let mut output = File::create_new(path(folder.path(), 1)).unwrap();
        output.write_all(MAGIC).unwrap();
        output.write_all(&checksum).unwrap();
        std::io::copy(&mut bytes, &mut output).unwrap();
        drop(output);
        let error = Checkout::open(folder.path(), client.path()).err().unwrap();
        assert!(
            error.contains("структур") || error.contains("параметр") || error.contains("связь"),
            "{error}"
        );
    }
}

#[test]
fn durable_payload_restarts_offline_and_retries_without_overwriting_another_workspace() {
    let folder = exchange_folder();
    let share = folder.path().join("team");
    fs::create_dir(&share).unwrap();
    let other = exchange_folder();
    let parent = tempfile::tempdir().unwrap();
    let local = parent.path().join("cache % #");
    fs::create_dir(&local).unwrap();
    let pending = tempfile::tempdir_in(&local).unwrap();
    let active = Checkout::open(&share, &local).unwrap();
    let mut candidate = active.fork(&local).unwrap();
    candidate.storage.save(json!({"reports":[{"id":"r","type":"day","start":"2026-01-01","end":"2026-01-01","rows":[]}],"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}})).unwrap();
    assert_eq!(
        active.storage.load().unwrap()["reports"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let publication = candidate
        .snapshot
        .prepare_publication(&candidate.storage)
        .unwrap();
    publication.persist(pending.path()).unwrap();
    publication.persist(pending.path()).unwrap();
    let remote = fs::canonicalize(&share).unwrap();
    drop(publication);
    drop(active);
    assert!(Publication::resume(other.path(), pending.path()).is_err());
    let offline = folder.path().join("disconnected");
    fs::rename(&share, &offline).unwrap();
    let resumed = Publication::resume(&remote, pending.path()).unwrap();
    assert!(resumed.publish().is_err());
    fs::rename(offline, &share).unwrap();
    assert_eq!(resumed.publish().unwrap(), 1);
    assert!(candidate.snapshot.confirm_publication(2, &resumed).is_err());
    candidate.snapshot.confirm_publication(1, &resumed).unwrap();
    assert_eq!(candidate.snapshot.generation(), 1);
    assert_eq!(resumed.publish().unwrap(), 1);
    assert_eq!(
        Checkout::open(&remote, &local)
            .unwrap()
            .storage
            .load()
            .unwrap()["reports"][0]["id"],
        "r"
    );
    assert_eq!(head(other.path()).unwrap(), 0);
}

#[cfg(unix)]
#[test]
fn shared_directory_cannot_include_private_cache_or_linked_generations() {
    use std::os::unix::fs::symlink;
    let folder = exchange_folder();
    let cache = tempfile::tempdir().unwrap();
    assert!(Checkout::open(folder.path(), folder.path()).is_err());
    let file = cache.path().join("outside");
    fs::write(&file, b"outside").unwrap();
    symlink(&file, path(folder.path(), 1)).unwrap();
    assert!(Checkout::open(folder.path(), cache.path()).is_err());
    assert_eq!(fs::read(file).unwrap(), b"outside");
}
#[test]
fn publication_refuses_a_different_base_at_the_same_path_and_generation() {
    let root = exchange_folder();
    let client = tempfile::tempdir().unwrap();
    let shared = root.path().join("team");
    fs::create_dir(&shared).unwrap();
    Checkout::open(&shared, client.path())
        .unwrap()
        .commit()
        .unwrap();
    let local = Checkout::open(&shared, client.path()).unwrap();
    assert_eq!(
        local.snapshot.verified_digest(),
        generation_digest(&shared, 1).unwrap()
    );
    let pending = local.snapshot.prepare_publication(&local.storage).unwrap();
    fs::rename(&shared, root.path().join("original")).unwrap();
    fs::create_dir(&shared).unwrap();
    let other = Checkout::open(&shared, client.path()).unwrap();
    other.storage.save(json!({"reports":[],"settings":{"orgNames":["Other","B","C","D"],"groups":[],"catalog":[]}})).unwrap();
    other.commit().unwrap();
    assert_ne!(
        local.snapshot.verified_digest(),
        generation_digest(&shared, 1).unwrap()
    );
    assert!(pending.publish().is_err());
    assert_eq!(head(&shared).unwrap(), 1);
}
