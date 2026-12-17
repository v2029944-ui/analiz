use super::*;

#[test]
fn report_parts_v6_copy_keeps_v4_and_reads_committed_v5_wal_without_promoting_quality() {
    let (root, folder, _) = fixture();
    let checkout = Checkout::open(&folder, &directory_at(root.path(), "source-copy")).unwrap();
    let root_path = root.path().canonicalize().unwrap();
    let v4 = root_path.join("original-v4.sqlite3");
    checkout.storage.backup_sqlite_verified(&v4).unwrap();
    let original_v4 = fs::read(&v4).unwrap();
    let fresh = root_path.join("from-v4.sqlite3");
    Storage::prepare_report_parts_v6_copy(&v4, &fresh).unwrap();
    assert_eq!(fs::read(&v4).unwrap(), original_v4);

    // An experimental v5 checkpoint has the original five parts tables.
    // Keep the connection open so B's committed changes still live in WAL.
    let mut source = Connection::open(&fresh).unwrap();
    part(&mut source, 1, Some(0.)).unwrap();
    source.pragma_update(None, "journal_mode", "WAL").unwrap();
    part(&mut source, 2, None).unwrap();
    let part_schema: String = source
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name='daily_report_part_rows'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    source
        .execute_batch(&format!(
            "BEGIN;
        DROP TABLE daily_report_part_quality;
        ALTER TABLE daily_report_part_rows RENAME TO test_rows_with_null;
        {};
        INSERT INTO daily_report_part_rows SELECT * FROM test_rows_with_null;
        DROP TABLE test_rows_with_null;
        PRAGMA user_version=5; COMMIT;",
            part_schema.replace("count REAL,", "count REAL NOT NULL,")
        ))
        .unwrap();
    read_model::allow_missing_amount(&source).unwrap();
    read_model::initialize(&source).unwrap();
    let original_v5 = fs::read(&fresh).unwrap();
    let wal = fresh.with_extension("sqlite3-wal");
    let original_wal = fs::read(&wal).unwrap();
    assert!(!original_wal.is_empty());
    let revision = read_model::revision(&source).unwrap();
    let contents = |conn: &Connection| -> String {
        conn.query_row("SELECT json_array(
            (SELECT group_concat(id||':'||slot||':'||name) FROM (SELECT * FROM report_data_sources ORDER BY slot)),
            (SELECT group_concat(quote(json)) FROM (SELECT * FROM reports ORDER BY id)),
            (SELECT group_concat(name||':'||quote(json)) FROM (SELECT * FROM kv ORDER BY name)),
            (SELECT group_concat(source_id||':'||quote(count)||':'||quote(amount))
                FROM (SELECT * FROM daily_report_part_rows ORDER BY source_id))
        )", [], |r| r.get(0)).unwrap()
    };
    let dest = root_path.join("from-v5.sqlite3");
    assert_eq!(
        Storage::prepare_report_parts_v6_copy(&fresh, &dest).unwrap(),
        revision
    );
    assert_eq!(fs::read(&fresh).unwrap(), original_v5);
    assert_eq!(fs::read(&wal).unwrap(), original_wal);
    assert!(!dest.with_extension("sqlite3-wal").exists());
    let reopened = Connection::open(&dest).unwrap();
    assert_eq!(
        reopened
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        6
    );
    assert_eq!(read_model::revision(&reopened).unwrap(), revision);
    assert_eq!(contents(&source), contents(&reopened));
    for table in ["daily_report_part_rows", "report_rows"] {
        let not_null = |conn: &Connection| {
            conn.query_row(
                "SELECT [notnull] FROM pragma_table_info(?1) WHERE name='count'",
                [table],
                |row| row.get::<_, bool>(0),
            )
            .unwrap()
        };
        assert!(not_null(&source));
        assert!(!not_null(&reopened));
    }
    assert_eq!(
        reopened
            .query_row("SELECT COUNT(*) FROM daily_report_part_quality", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap(),
        0
    );
    assert_eq!(legacy_amount(&reopened), 50);

    assert!(Storage::prepare_report_parts_v6_copy(&fresh, &dest).is_err());
    assert!(Storage::prepare_report_parts_v6_copy(&fresh, &fresh).is_err());
    source
        .execute(
            "UPDATE daily_report_part_rows SET amount=99 WHERE amount IS NULL",
            [],
        )
        .unwrap();
    let rejected = root_path.join("rejected.sqlite3");
    assert!(Storage::prepare_report_parts_v6_copy(&fresh, &rejected).is_err());
    assert!(!rejected.exists());
    assert_eq!(legacy_amount(&Connection::open(&v4).unwrap()), 50);
    assert_eq!(fs::read(&v4).unwrap(), original_v4);
    assert_eq!(legacy_amount(&reopened), 50);
}

#[test]
fn legacy_remains_default_and_activation_stops_cached_fresh_and_pending_legacy_writers() {
    let (root, folder, first) = fixture();
    let old_cache = directory_at(root.path(), "old-cache");
    let old_journal = directory_at(root.path(), "old-pending");
    let new_journal = directory_at(root.path(), "new-pending");
    let mut old = Checkout::open(&folder, &old_cache).unwrap();
    old.retain(None);
    // This mutation is in a private fork, not the retained checkout.
    let old_candidate = old.fork(&old_cache).unwrap();
    write_legacy(&old_candidate, 70);
    let old_write = old_candidate
        .snapshot
        .prepare_publication(&old_candidate.storage)
        .unwrap();
    old_write.persist(&old_journal).unwrap();

    let mutated = Cell::new(false);
    assert!(
        PendingParts::prepare_update(&folder, &new_journal, first, |_| {
            mutated.set(true);
            Ok(())
        })
        .err()
        .unwrap()
        .contains("активируйте")
    );
    assert!(!mutated.get());
    assert_eq!(read_head(&folder).unwrap(), Some(first));
    assert_eq!(fs::read_dir(&new_journal).unwrap().count(), 0);

    let backup = root.path().join("before-v5.sqlite3");
    let activation =
        PendingParts::prepare_activation(&folder, &new_journal, first, &backup).unwrap();
    let blocked = lock_publication(&folder).unwrap();
    assert!(activation.publish().is_err());
    assert_eq!(read_head(&folder).unwrap(), Some(first));
    drop(blocked);
    let head = activation.publish().unwrap();
    assert_eq!((head.number, head.format), (2, Format::Parts));
    assert_eq!(super::super::head(&folder).unwrap(), 2); // the legacy scanner sees the same filename.
                                                         // The legacy reader enters through the strict header parser before it checks the cache.
    let mut legacy_input = open_regular(&path(&folder, head.number)).unwrap();
    assert!(snapshot_header(&mut legacy_input, head.number)
        .err()
        .unwrap()
        .contains("только для чтения"));
    assert_eq!(legacy_amount(&old.storage.connect().unwrap()), 50);
    assert!(old_write.publish().is_err());
    drop(old_write);
    assert!(Publication::resume(&folder, &old_journal)
        .unwrap()
        .publish()
        .is_err());
    assert!(retention::configure(
        &folder,
        true,
        head.number,
        Some(&crate::storage::shared_folder::hex_digest(head.digest))
    )
    .is_err());
    let old_reset_cache = directory_at(root.path(), "old-reset");
    let reset = Checkout::empty_successor(
        &folder,
        &old_reset_cache,
        head.number,
        Some(&crate::storage::shared_folder::hex_digest(head.digest)),
        false,
    )
    .unwrap();
    assert!(reset
        .snapshot
        .prepare_publication(&reset.storage)
        .unwrap()
        .publish()
        .is_err());
    assert_eq!(read_head(&folder).unwrap(), Some(head));
    assert!(!path(&folder, 3).exists());
}

#[test]
fn old_writer_wins_then_activation_requires_a_fresh_confirmation() {
    let (root, folder, first) = fixture();
    let new_journal = directory_at(root.path(), "first-confirmation");
    let old_cache = directory_at(root.path(), "old-cache");
    let activation = PendingParts::prepare_activation(
        &folder,
        &new_journal,
        first,
        &root.path().join("first-backup.sqlite3"),
    )
    .unwrap();
    let old = Checkout::open(&folder, &old_cache).unwrap();
    write_legacy(&old, 70);
    let old_write = old.snapshot.prepare_publication(&old.storage).unwrap();
    assert_eq!(old_write.publish().unwrap(), 2);
    assert_eq!(activation.publish().unwrap_err(), RETRY);
    drop(activation);
    assert_eq!(
        PendingParts::resume(&folder, &new_journal)
            .unwrap()
            .publish()
            .unwrap_err(),
        RETRY
    );
    let head = read_head(&folder).unwrap().unwrap();
    assert_eq!((head.number, head.format), (2, Format::Legacy));
    let inspected = Checkout::open(&folder, &old_cache).unwrap();
    assert_eq!(legacy_amount(&inspected.storage.connect().unwrap()), 70);

    let confirmed = directory_at(root.path(), "new-confirmation");
    let backup = root.path().join("confirmed-backup.sqlite3");
    let ready = PendingParts::prepare_activation(&folder, &confirmed, head, &backup).unwrap();
    assert_eq!(legacy_amount(&Connection::open(&backup).unwrap()), 70);
    let parts = ready.publish().unwrap();
    let conn = restore_parts(
        &path(&folder, 3),
        parts,
        &directory_at(root.path(), "pulled"),
    )
    .unwrap();
    assert_eq!(legacy_amount(&conn), 70);
    // Acknowledging an actually published old generation is read-only.
    assert_eq!(old_write.publish().unwrap(), 2);
    assert_eq!(read_head(&folder).unwrap(), Some(parts));
}

#[test]
fn parts_roundtrip_and_restarted_pending_do_not_replace_later_generation() {
    let (root, folder, first) = fixture();
    let activation_dir = directory_at(root.path(), "activation");
    let active = PendingParts::prepare_activation(
        &folder,
        &activation_dir,
        first,
        &root.path().join("backup.sqlite3"),
    )
    .unwrap()
    .publish()
    .unwrap();
    let journal_a = directory_at(root.path(), "journal-a");
    let stale = PendingParts::prepare_update(&folder, &journal_a, active, |conn| {
        part(conn, 1, Some(130.))
    })
    .unwrap();
    let written = stale.publish().unwrap();
    drop(stale); // simulate losing the result and restarting with only on-disk pending data.
    let journal_b = directory_at(root.path(), "journal-b");
    let latest = PendingParts::prepare_update(&folder, &journal_b, written, |conn| {
        part(conn, 2, Some(60.))
    })
    .unwrap()
    .publish()
    .unwrap();
    assert_eq!(
        PendingParts::resume(&folder, &journal_a)
            .unwrap()
            .publish()
            .unwrap(),
        written
    );
    assert_eq!(read_head(&folder).unwrap(), Some(latest));

    let scratch = directory_at(root.path(), "restored");
    let conn = restore_parts(&path(&folder, latest.number), latest, &scratch).unwrap();
    let amounts: (i64, f64, f64, i64) = conn
        .query_row(
            "SELECT count(*),sum(count),sum(amount),count(DISTINCT report_id) FROM report_rows",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(amounts, (2, 4., 190., 1));
    let registry: Vec<(String, String)> = conn
        .prepare("SELECT id,name FROM report_data_sources ORDER BY slot")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(registry[0].1, "Подрядчик");
    let stored_a: String = conn
        .query_row(
            "SELECT source_id FROM daily_report_parts WHERE file_sha256=?1",
            [&[1u8; 32]],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored_a, registry[0].0);

    // Missing input or a mismatched derived report fails before creating a pending publication.
    let rejected = directory_at(root.path(), "reject");
    assert!(
        PendingParts::prepare_update(&folder, &rejected, latest, |conn| {
            conn.execute(
                "UPDATE reports SET json=json_set(CAST(json AS TEXT),'$.amount',5)
                      WHERE id IN (SELECT report_id FROM composed_report_days)",
                [],
            )
            .map_err(err)?;
            Ok(())
        })
        .err()
        .unwrap()
        .contains("не соответствует")
    );
    assert_eq!(fs::read_dir(rejected).unwrap().count(), 0);
    assert_eq!(read_head(&folder).unwrap(), Some(latest));
}

#[test]
fn rollback_uses_a_separate_v4_copy_and_preserves_new_snapshot_and_backup() {
    let (root, folder, first) = fixture();
    let legacy_share = directory_at(root.path(), "rollback-share");
    fs::copy(
        path(&folder, first.number),
        path(&legacy_share, first.number),
    )
    .unwrap();
    let backup = root.path().join("before-v5.sqlite3");
    let activation_dir = directory_at(root.path(), "activation");
    let active = PendingParts::prepare_activation(&folder, &activation_dir, first, &backup)
        .unwrap()
        .publish()
        .unwrap();
    let pending = directory_at(root.path(), "pending");
    let latest = PendingParts::prepare_update(&folder, &pending, active, |conn| {
        part(conn, 1, None)?;
        part(conn, 2, Some(0.))
    })
    .unwrap()
    .publish()
    .unwrap();
    let rolled_back =
        Checkout::open(&legacy_share, &directory_at(root.path(), "old-rollback")).unwrap();
    assert_eq!(legacy_amount(&rolled_back.storage.connect().unwrap()), 50);
    let v4 =
        Connection::open_with_flags(&backup, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        v4.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        4
    );
    assert_eq!(legacy_amount(&v4), 50);
    drop(v4);
    let restore_tool = Storage::new(root.path().join("restore-tool")).unwrap();
    let v4_copy = restore_tool.restore_preview(&backup).unwrap();
    let restored_v4 = directory_at(root.path(), "restored-v4");
    restore_tool
        .restore_verified_copy(
            &backup,
            &v4_copy.verification,
            &restored_v4.join("reports.sqlite3"),
        )
        .unwrap();
    assert_eq!(
        legacy_amount(&Storage::new(restored_v4).unwrap().connect().unwrap()),
        50
    );
    let mut legacy_input = open_regular(&path(&folder, latest.number)).unwrap();
    assert!(snapshot_header(&mut legacy_input, latest.number).is_err());

    let fresh = directory_at(root.path(), "fresh-v5");
    let conn = restore_parts(&path(&folder, latest.number), latest, &fresh).unwrap();
    let legacy_export = root.path().join("legacy-export.sqlite3");
    let v5_as_legacy = Storage::new(fresh.join("data")).unwrap();
    assert!(wire::export_wire(&v5_as_legacy, &legacy_export)
        .unwrap_err()
        .contains("новее"));
    assert!(!legacy_export.exists());
    let data = root.path().join("after-v5.sqlite3");
    let mut v5 = Connection::open(&data).unwrap();
    rusqlite::backup::Backup::new(&conn, &mut v5)
        .unwrap()
        .step(-1)
        .unwrap();
    let recorded: (i64, i64, i64) = v5
        .query_row(
            "SELECT count(*),count(*) FILTER(WHERE amount IS NULL),count(*) FILTER(WHERE amount=0)
         FROM daily_report_part_rows WHERE day=?1",
            [DAY],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(recorded, (2, 1, 1));
    drop(v5);
    assert_eq!(
        crate::storage::recovery::check_snapshot(&data)
            .unwrap()
            .report_count,
        2
    );
    assert_eq!(read_head(&folder).unwrap(), Some(latest));

    // Verifying a damaged copy must fail before touching an independent target.
    let corrupt = root.path().canonicalize().unwrap().join("damaged.snapshot");
    fs::copy(path(&folder, latest.number), &corrupt).unwrap();
    File::options()
        .append(true)
        .open(&corrupt)
        .unwrap()
        .write_all(b"changed")
        .unwrap();
    let untouched = directory_at(root.path(), "untouched");
    assert!(restore_parts(&corrupt, latest, &untouched)
        .err()
        .unwrap()
        .contains("Контрольная сумма"));
    assert_eq!(fs::read_dir(&untouched).unwrap().count(), 0);
}

#[test]
fn newer_header_alone_is_not_a_valid_parts_payload() {
    let (root, folder, first) = fixture();
    let mut old = open_regular(&path(&folder, first.number)).unwrap();
    snapshot_header(&mut old, first.number).unwrap();
    let mut payload = NamedTempFile::new_in(root.path()).unwrap();
    io::copy(&mut old, payload.as_file_mut()).unwrap();
    payload.as_file_mut().rewind().unwrap();
    let mut header = PartsHeader {
        digest: [0; 32],
        base: first.number,
        base_digest: first.digest,
    };
    let mut framed = NamedTempFile::new_in(root.path().canonicalize().unwrap()).unwrap();
    header.write(framed.as_file_mut()).unwrap();
    header.digest = header
        .copy_payload(payload.as_file_mut(), framed.as_file_mut())
        .unwrap();
    framed.as_file_mut().rewind().unwrap();
    header.write(framed.as_file_mut()).unwrap();
    framed.as_file_mut().sync_all().unwrap();
    let framed = framed.into_temp_path();
    let copied = directory_at(root.path(), "copied");
    assert!(
        restore_parts(&framed, header.generation().unwrap(), &copied)
            .err()
            .unwrap()
            .contains("структура")
    );
    let conn = Connection::open(copied.join("data/reports.sqlite3")).unwrap();
    let inserted: i64 = conn
        .query_row("SELECT count(*) FROM reports", [], |r| r.get(0))
        .unwrap();
    assert_eq!(inserted, 0);
}
