use super::*;

#[test]
fn runtime_reads_parts_on_pull_connect_and_restart_and_guards_incompatible_actions() {
    let (root, folder, first) = fixture();
    let profile = root.path().join("runtime-reader");
    let runtime = Runtime::new(profile.clone()).unwrap();
    let prior = connect_runtime(&runtime, &folder);
    assert_eq!(prior.generation, Some(1));
    let active = activate_fixture(root.path(), &folder, first);
    let latest = publish_test_parts(root.path(), &folder, active);
    let current = runtime.sync().unwrap();
    assert!(current.available);
    assert_eq!(current.generation, Some(latest.number));
    let token = Some(current.workspace_token.as_str());
    assert!(runtime
        .execute::<()>(token, Access::Write, |_| {
            panic!("write action ran on a parts checkout");
        })
        .is_err());
    assert_eq!(
        runtime
            .preview_reset(&current.workspace_token)
            .unwrap()
            .confirmed_generation,
        latest.number
    );
    assert!(runtime
        .set_snapshot_retention(&current.workspace_token, true)
        .is_err());
    assert!(runtime
        .set_snapshot_retention(&current.workspace_token, false)
        .is_err());
    let preview = runtime
        .preview_report_transfer(token, 0, TransferDirection::ToPersonal, None)
        .unwrap();
    assert!(preview
        .rows
        .iter()
        .any(|row| row.start == DAY && row.status == "composed_source"));
    assert!(preview
        .rows
        .iter()
        .any(|row| row.id == "legacy-day" && row.status == "ready"));

    let saved = root.path().join("runtime-backup.sqlite3");
    let composed_id = runtime
        .execute(token, Access::Read, |store| {
            let report = store.load()?["reports"]
                .as_array()
                .unwrap()
                .iter()
                .find(|report| report["start"] == DAY)
                .unwrap()
                .clone();
            assert_eq!(report["rows"][0]["amount"], 0.);
            assert!(report["rows"][1]["amount"].is_null());
            let revision = store.revision()?;
            assert_eq!(
                store
                    .report_page(revision, &Default::default(), None, 10)?
                    .len(),
                2
            );
            store.startup_report_page(revision, "day".into(), None, 10)?;
            assert_eq!(store.backup_sqlite_verified(&saved)?, revision);
            assert!(store.connect_analysis_snapshot(None).is_ok());
            assert!(wire::export_wire(store, &root.path().join("incomplete-v1.sqlite3")).is_err());
            Ok(report["id"].as_str().unwrap().to_owned())
        })
        .unwrap();
    runtime
        .execute(token, Access::CachedIndex, |store| {
            let revision = store.revision()?;
            store.analysis_index_settings(revision)?;
            store.analysis_index_report_for_startup(&composed_id, revision)?;
            Ok(())
        })
        .unwrap();
    let backup = Connection::open(&saved).unwrap();
    let marks: (i64, i64) = backup
        .query_row(
            "SELECT sum(amount IS NULL),sum(amount=0) FROM daily_report_part_rows",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(marks, (1, 1));
    drop(backup);
    let fresh = Runtime::new(root.path().join("runtime-fresh")).unwrap();
    assert_eq!(
        connect_runtime(&fresh, &folder).generation,
        Some(latest.number)
    );
    let personal = Storage::new(root.path().join("personal")).unwrap();
    let check = personal.restore_preview(&saved).unwrap();
    let copy = root.path().join("runtime-recovery-copy.sqlite3");
    assert_eq!(
        personal
            .restore_verified_copy(&saved, &check.verification, &copy)
            .unwrap()
            .verification,
        check.verification
    );
    assert!(personal
        .schedule_restore(&saved, &check.verification)
        .unwrap_err()
        .contains("не поддерживается"));
    assert!(!personal.restore_is_pending().unwrap());

    drop(runtime);
    let restarted = Runtime::new(profile.clone()).unwrap();
    assert_eq!(restarted.status().unwrap().generation, Some(latest.number));
    assert_eq!(read_head(&folder).unwrap(), Some(latest));
    // A higher number alone cannot make an old-format snapshot the new head.
    let incompatible = path(&folder, latest.number + 1);
    fs::copy(path(&folder, first.number), &incompatible).unwrap();
    let blocked = restarted.sync().unwrap();
    assert!(!blocked.available);
    assert!(blocked
        .error
        .unwrap()
        .contains("вернулась к прежнему формату"));
    fs::remove_file(incompatible).unwrap();
    assert_eq!(restarted.sync().unwrap().generation, Some(latest.number));
    drop(restarted);

    // A locally remembered parts checkout must never become an empty v4 reset,
    // even after restart with all remote snapshots absent.
    fs::rename(&folder, root.path().join("preserved-share")).unwrap();
    fs::create_dir(&folder).unwrap();
    let missing = Runtime::new(profile).unwrap();
    let status = missing.status().unwrap();
    assert!(!status.available);
    assert!(missing.preview_reset(&status.workspace_token).is_err());
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
}

#[test]
fn runtime_restart_keeps_a_conflicting_legacy_pending_until_explicit_discard() {
    let (root, folder, first) = fixture();
    let profile = root.path().join("runtime-conflict");
    let runtime = Runtime::new(profile.clone()).unwrap();
    let journal = interrupted_legacy_write(&runtime, &folder, &profile);
    drop(runtime);
    let latest = activate_fixture(root.path(), &folder, first);
    let runtime = Runtime::new(profile).unwrap();
    let conflict = runtime.sync().unwrap();
    assert!(conflict.pending && !conflict.available);
    assert!(journal.exists());
    assert_eq!(read_head(&folder).unwrap(), Some(latest));
    let settled = runtime
        .discard_pending(Some(&conflict.workspace_token))
        .unwrap();
    assert!(!settled.pending && settled.available);
    assert_eq!(settled.generation, Some(latest.number));
    runtime
        .execute(Some(&settled.workspace_token), Access::Read, |store| {
            assert_eq!(legacy_amount(&store.connect()?), 50);
            Ok(())
        })
        .unwrap();
}

#[test]
fn runtime_restart_confirms_an_old_ack_then_pulls_the_later_parts_generation() {
    let (root, folder, _) = fixture();
    let profile = root.path().join("runtime-ack");
    let runtime = Runtime::new(profile.clone()).unwrap();
    let journal = interrupted_legacy_write(&runtime, &folder, &profile);
    drop(runtime);
    // The share committed the write, but the originating runtime did not see its result.
    assert_eq!(
        Publication::resume(&folder, &journal)
            .unwrap()
            .publish()
            .unwrap(),
        2
    );
    let latest = activate_fixture(root.path(), &folder, read_head(&folder).unwrap().unwrap());
    let latest = publish_test_parts(root.path(), &folder, latest);
    let runtime = Runtime::new(profile).unwrap();
    assert!(runtime.status().unwrap().pending);
    let status = runtime.sync().unwrap();
    assert!(status.available && !status.pending);
    assert_eq!(status.generation, Some(latest.number));
    assert!(!journal.exists());
    assert!(!status.retention_enabled);
    assert!(retention::enabled(&folder).unwrap());
    assert!(
        path(&folder, 1).exists(),
        "the legacy policy did not prune a mixed-format share"
    );
    runtime
        .execute(Some(&status.workspace_token), Access::Read, |store| {
            let reports = store.load()?;
            assert!(reports["reports"]
                .as_array()
                .unwrap()
                .iter()
                .any(|report| report["id"] == "old-draft"));
            assert!(reports["reports"]
                .as_array()
                .unwrap()
                .iter()
                .any(|report| report["start"] == DAY));
            Ok(())
        })
        .unwrap();
    assert_eq!(read_head(&folder).unwrap(), Some(latest));
}

#[test]
fn runtime_parts_writer_preserves_both_conflicts_until_a_new_review() {
    for winner in [1, 2] {
        let (root, folder, first) = fixture();
        let active = activate_fixture(root.path(), &folder, first);
        let winner_profile = root.path().join("parts-winner");
        let loser_profile = root.path().join("parts-loser");
        let first_client = Runtime::new(winner_profile.clone()).unwrap();
        let second_client = Runtime::new(loser_profile.clone()).unwrap();
        let left = connect_runtime(&first_client, &folder);
        let right = connect_runtime(&second_client, &folder);
        let lock = lock_publication(&folder).unwrap();
        for (client, status, slot) in [
            (&first_client, &left, winner),
            (&second_client, &right, 3 - winner),
        ] {
            let error = runtime_part(client, status, slot).unwrap_err();
            assert!(error.contains("пока не подтверждены"), "{error}");
        }
        let loser_directory = runtime_pending(&loser_profile);
        assert!(
            loser_directory.join("pending.snapshot").exists(),
            "{:?}",
            second_client.status().unwrap().error
        );
        assert_eq!(read_head(&folder).unwrap(), Some(active));
        drop(lock);
        let confirmed = first_client.sync().unwrap();
        assert!(confirmed.available && !confirmed.pending);
        assert_eq!(confirmed.generation, Some(3));
        assert_composed(
            &first_client,
            &confirmed,
            1,
            if winner == 1 { 130. } else { 60. },
        );
        assert!(!runtime_pending(&winner_profile).exists());

        drop(second_client);
        let second_client = Runtime::new(loser_profile).unwrap();
        let conflict = second_client.sync().unwrap();
        assert!(!conflict.available && conflict.pending);
        assert!(loser_directory.join("pending.snapshot").exists());
        let working = Connection::open(loser_directory.join("working.sqlite3")).unwrap();
        let amount: f64 = working
            .query_row(
                "SELECT amount FROM daily_report_part_rows WHERE day=?1",
                [DAY],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(amount, if winner == 1 { 60. } else { 130. });
        drop(working);
        assert_eq!(head(&folder).unwrap(), 3);
        let reconciled = second_client
            .discard_pending(Some(&conflict.workspace_token))
            .unwrap();
        assert_eq!(
            runtime_part(&second_client, &reconciled, 3 - winner).unwrap(),
            PartChange::Published
        );
        let current = second_client.status().unwrap();
        assert_eq!(current.generation, Some(4));
        assert_composed(&second_client, &current, 2, 190.);
        assert_eq!(
            runtime_part(&second_client, &current, 3 - winner).unwrap(),
            PartChange::Unchanged
        );
        assert_eq!(head(&folder).unwrap(), 4);
    }
}

#[test]
fn runtime_parts_writer_recovers_a_lost_ack_without_replacing_a_later_generation() {
    let (root, folder, first) = fixture();
    activate_fixture(root.path(), &folder, first);
    let profile = root.path().join("parts-ack");
    let runtime = Runtime::new(profile.clone()).unwrap();
    let status = connect_runtime(&runtime, &folder);
    let lock = lock_publication(&folder).unwrap();
    assert!(runtime_part(&runtime, &status, 1)
        .unwrap_err()
        .contains("пока не подтверждены"));
    let journal = runtime_pending(&profile);
    assert!(journal.exists(), "{:?}", runtime.status().unwrap().error);
    drop(runtime);
    drop(lock);
    // Deliver the published snapshot without delivering the result to the initiating runtime.
    assert_eq!(
        Publication::resume(&folder, &journal)
            .unwrap()
            .publish()
            .unwrap(),
        3
    );
    let other = Runtime::new(root.path().join("parts-other")).unwrap();
    let current = connect_runtime(&other, &folder);
    assert_eq!(
        runtime_part(&other, &current, 2).unwrap(),
        PartChange::Published
    );
    let latest = read_head(&folder).unwrap().unwrap();
    assert_eq!(latest.number, 4);

    let restarted = Runtime::new(profile).unwrap();
    let recovered = restarted.sync().unwrap();
    assert!(recovered.available && !recovered.pending);
    assert_eq!(recovered.generation, Some(latest.number));
    assert!(!journal.exists());
    assert_eq!(read_head(&folder).unwrap(), Some(latest));
    assert_composed(&restarted, &recovered, 2, 190.);
}

#[test]
fn runtime_parts_writer_blocks_legacy_and_detects_a_corrupt_pending_before_publication() {
    let (root, folder, first) = fixture();
    let profile = root.path().join("parts-corruption");
    let runtime = Runtime::new(profile.clone()).unwrap();
    let legacy = connect_runtime(&runtime, &folder);
    assert!(runtime
        .apply_shared_day_part(
            Some(&legacy.workspace_token),
            0,
            &DayPart {
                day: DAY,
                source_id: "unavailable",
                file_sha256: [1; 32],
                organizations: &[],
                rows: &[],
            },
            false
        )
        .unwrap_err()
        .contains("уже активированная"));
    assert!(!runtime_pending(&profile).exists());
    assert_eq!(read_head(&folder).unwrap(), Some(first));
    let active = activate_fixture(root.path(), &folder, first);
    let status = runtime.sync().unwrap();
    let lock = lock_publication(&folder).unwrap();
    assert!(runtime_part(&runtime, &status, 1)
        .unwrap_err()
        .contains("пока не подтверждены"));
    let journal = runtime_pending(&profile);
    assert!(journal.exists(), "{:?}", runtime.status().unwrap().error);
    drop(runtime);
    drop(lock);
    let pending = journal.join("pending.snapshot");
    let original = fs::read(&pending).unwrap();
    let header_size = u32::from_le_bytes(original[..4].try_into().unwrap()) as usize;
    let journal_header: serde_json::Value =
        serde_json::from_slice(&original[4..4 + header_size]).unwrap();
    assert_eq!(journal_header["format"], "ANALIZ04");
    assert_eq!(journal_header["generation"], 3);
    let mut damaged = original.clone();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(&pending, damaged).unwrap();
    let runtime = Runtime::new(profile.clone()).unwrap();
    let blocked = runtime.sync().unwrap();
    assert!(!blocked.available && blocked.pending);
    assert_eq!(read_head(&folder).unwrap(), Some(active));
    assert!(journal.join("working.sqlite3").exists());
    drop(runtime);
    fs::write(pending, original).unwrap();
    let runtime = Runtime::new(profile).unwrap();
    let base_path = path(&folder, active.number);
    let base = fs::read(&base_path).unwrap();
    let mut damaged = base.clone();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(&base_path, damaged).unwrap();
    let blocked = runtime.sync().unwrap();
    assert!(blocked.pending && !blocked.available);
    assert!(blocked.error.unwrap().contains("Контрольная сумма"));
    assert_eq!(head(&folder).unwrap(), active.number);
    fs::write(base_path, base).unwrap();
    let recovered = runtime.sync().unwrap();
    assert!(recovered.available && !recovered.pending);
    assert_eq!(recovered.generation, Some(3));
    assert_composed(&runtime, &recovered, 1, 130.);
}

#[test]
fn runtime_activation_resumes_on_both_sides_of_the_first_snapshot_publication() {
    let (root, folder, first) = fixture();
    let profile = root.path().join("activation-runtime");
    let activator = Runtime::new(profile.clone()).unwrap();
    let before = connect_runtime(&activator, &folder);
    let preview = activator
        .preview_parts_activation(&before.workspace_token)
        .unwrap();
    assert_eq!(preview.generation, first.number);
    assert_eq!(
        preview.digest,
        crate::storage::shared_folder::hex_digest(first.digest)
    );
    assert!(!folder
        .join(crate::storage::shared_folder::FORMAT_FLOOR)
        .exists());

    let peer = Runtime::new(root.path().join("activation-peer")).unwrap();
    let old = connect_runtime(&peer, &folder);
    assert_eq!(old.generation, Some(1));
    assert!(
        peer.set_snapshot_retention(&old.workspace_token, true)
            .unwrap()
            .retention_enabled
    );
    let lock = lock_publication(&folder).unwrap();
    assert!(activator
        .activate_parts(&before.workspace_token, &preview, true)
        .unwrap_err()
        .contains("не подтверждена"));
    let journal = runtime_pending(&profile);
    assert!(
        !journal.exists(),
        "no local pending without shared admission"
    );
    assert_eq!(head(&folder).unwrap(), 1);
    assert!(crate::storage::shared_folder::scan_generations(&folder, false, |_| {}).is_ok());
    drop(lock);
    drop(activator);

    // Use the exact payload prepared by the failed activation instead of
    // creating a second candidate for the same generation.
    let staged = journal
        .with_file_name("pending-admission")
        .canonicalize()
        .unwrap();
    let plan = Publication::resume(&folder, &staged).unwrap();
    let staged_digest = plan.digest();
    let backup = staged.join("legacy.sqlite3");
    let exact_backup = root.path().join("exact-activation-reserve.sqlite3");
    fs::rename(&backup, &exact_backup).unwrap();
    let foreign = Storage::new(root.path().join("foreign-activation-reserve")).unwrap();
    foreign.backup_sqlite_verified(&backup).unwrap();
    assert!(plan
        .admit_parts(Some(&staged))
        .unwrap_err()
        .contains("изменилась"));
    assert_eq!(head(&folder).unwrap(), 1);
    assert!(!retention::managed_parts(&folder).unwrap());
    fs::remove_file(&backup).unwrap();
    fs::rename(&exact_backup, &backup).unwrap();
    plan.admit_parts(Some(&staged)).unwrap();
    fs::rename(&staged, &journal).unwrap();
    assert_eq!(
        Publication::resume(&folder, &journal).unwrap().digest(),
        staged_digest
    );
    let v4_copy = Connection::open(journal.join("legacy.sqlite3")).unwrap();
    assert_eq!(legacy_amount(&v4_copy), 50);
    assert_eq!(
        v4_copy
            .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap(),
        4
    );
    drop(v4_copy);
    assert!(journal.join("working.sqlite3").exists());
    assert_eq!(head(&folder).unwrap(), 1);
    assert!(crate::storage::shared_folder::scan_generations(&folder, false, |_| {}).is_ok());
    let publication = Publication::resume(&folder, &journal).unwrap();
    assert_eq!(
        publication
            .publish_with(|| Err("interrupted after marker".into()))
            .unwrap_err(),
        "interrupted after marker"
    );
    let floor = crate::storage::shared_folder::read_format_floor(&folder)
        .unwrap()
        .unwrap();
    assert_eq!(floor.number().unwrap(), 2);
    assert!(!path(&folder, 2).exists());
    assert!(crate::storage::shared_folder::scan_generations(&folder, false, |_| {}).is_err());
    assert!(retention::maintain(&folder, 1, Some(&preview.digest)).is_err());
    assert!(!peer.sync().unwrap().available);
    let cold = Runtime::new(root.path().join("activation-cold")).unwrap();
    cold.grant(folder.clone()).unwrap();
    assert!(cold.connect(&folder).unwrap_err().contains("не завершена"));
    let activator = Runtime::new(profile.clone()).unwrap();
    let pending = activator.status().unwrap();
    assert!(pending.pending);
    assert!(activator
        .discard_pending(Some(&pending.workspace_token))
        .is_err());
    drop(activator);

    // The second file reaches the share but its acknowledgement is lost.
    assert_eq!(publication.publish().unwrap(), 2);
    assert_eq!(publication.publish().unwrap(), 2);
    assert_eq!(read_head(&folder).unwrap().unwrap().digest, floor.digest);
    let activator = Runtime::new(profile.clone()).unwrap();
    let active = activator.sync().unwrap();
    assert!(active.available && !active.pending);
    assert_eq!(active.generation, Some(2));
    assert!(!journal.exists());
    assert!(profile
        .join("private-workspace/f32-activation-backups")
        .read_dir()
        .unwrap()
        .any(|entry| entry.unwrap().path().join("legacy.sqlite3").is_file()));
    assert_eq!(peer.sync().unwrap().generation, Some(2));
    assert_eq!(connect_runtime(&cold, &folder).generation, Some(2));
    assert_eq!(
        runtime_part(&activator, &active, 1).unwrap(),
        PartChange::Published
    );
    let after = activator.status().unwrap();
    assert_composed(&activator, &after, 1, 130.);
    assert_eq!(
        activator
            .preview_reset(&after.workspace_token)
            .unwrap()
            .confirmed_generation,
        3
    );
    assert!(
        activator
            .set_snapshot_retention(&after.workspace_token, true)
            .unwrap()
            .retention_enabled
    );

    // An incomplete restoration of the share cannot enable legacy access.
    let saved_genesis = root.path().join("preserved-activation.snapshot");
    fs::rename(path(&folder, 2), &saved_genesis).unwrap();
    let clean = Runtime::new(root.path().join("activation-restore-client")).unwrap();
    clean.grant(folder.clone()).unwrap();
    assert!(clean.connect(&folder).is_err());
    assert!(crate::storage::shared_folder::scan_generations(&folder, false, |_| {}).is_err());
    assert!(!activator.sync().unwrap().available);
    fs::rename(saved_genesis, path(&folder, 2)).unwrap();
    let restored = activator.sync().unwrap();
    assert_composed(&activator, &restored, 1, 130.);

    let marker = folder.join(crate::storage::shared_folder::FORMAT_FLOOR);
    let saved_marker = root.path().join("preserved-format.snapshot");
    fs::rename(&marker, &saved_marker).unwrap();
    assert!(!activator.sync().unwrap().available);
    assert!(clean.connect(&folder).unwrap_err().contains("маркер"));
    let mut old_head = open_regular(&path(&folder, 3)).unwrap();
    assert!(snapshot_header(&mut old_head, 3).is_err());
    drop(old_head);
    fs::rename(saved_marker, marker).unwrap();
    assert_eq!(activator.sync().unwrap().generation, Some(3));
}

#[test]
fn runtime_activation_requires_review_and_a_v4_reserve_before_changing_the_share() {
    let (root, folder, first) = fixture();
    let profile = root.path().join("activation-reserve-error");
    let runtime = Runtime::new(profile.clone()).unwrap();
    let status = connect_runtime(&runtime, &folder);
    let preview = runtime
        .preview_parts_activation(&status.workspace_token)
        .unwrap();
    assert!(runtime
        .activate_parts(&status.workspace_token, &preview, false)
        .is_err());
    assert!(!profile
        .join("private-workspace/f32-activation-backups")
        .exists());
    let mut stale_preview = preview.clone();
    stale_preview.revision += 1;
    assert!(runtime
        .activate_parts(&status.workspace_token, &stale_preview, true)
        .is_err());
    let reserve = profile.join("private-workspace/f32-activation-backups");
    fs::write(&reserve, b"reserved location unavailable").unwrap();
    assert!(runtime
        .activate_parts(&status.workspace_token, &preview, true)
        .is_err());
    assert!(!runtime.status().unwrap().pending);
    assert_eq!(
        fs::read(&reserve).unwrap(),
        b"reserved location unavailable"
    );
    assert!(!folder
        .join(crate::storage::shared_folder::FORMAT_FLOOR)
        .exists());
    assert_eq!(read_head(&folder).unwrap(), Some(first));
    assert!(crate::storage::shared_folder::scan_generations(&folder, false, |_| {}).is_ok());
}

#[test]
fn runtime_legacy_publication_can_win_before_the_marker_and_requires_reconfirmation() {
    let (root, folder, _) = fixture();
    let profile = root.path().join("activation-race");
    let activator = Runtime::new(profile.clone()).unwrap();
    let before = connect_runtime(&activator, &folder);
    let preview = activator
        .preview_parts_activation(&before.workspace_token)
        .unwrap();
    let peer = Runtime::new(root.path().join("activation-legacy-writer")).unwrap();
    let legacy = connect_runtime(&peer, &folder);
    let lock = lock_publication(&folder).unwrap();
    assert!(activator
        .activate_parts(&before.workspace_token, &preview, true)
        .is_err());
    let pend = runtime_pending(&profile);
    assert!(!pend.exists());
    drop(lock);
    peer.execute(Some(&legacy.workspace_token), Access::Write, |store| {
        store.save(json!({"settings":{"orgNames":["Север","Юг","Запад","Восток"],"groups":[],"catalog":[]},
            "reports":[{"id":"legacy-won","type":"day","start":"2024-01-07","end":"2024-01-07","rows":[]}]}))
    }).unwrap();
    let conflict = activator.sync().unwrap();
    assert!(conflict.pending && !conflict.available);
    assert!(!pend.exists());
    assert!(profile
        .join("private-workspace/f32-activation-backups")
        .read_dir()
        .unwrap()
        .any(|entry| entry.unwrap().path().join("legacy.sqlite3").is_file()));
    assert!(!folder
        .join(crate::storage::shared_folder::FORMAT_FLOOR)
        .exists());
    assert_eq!(read_head(&folder).unwrap().unwrap().format, Format::Legacy);
    let available = activator
        .discard_pending(Some(&conflict.workspace_token))
        .unwrap();
    assert!(activator
        .activate_parts(&available.workspace_token, &preview, true)
        .is_err());
    let reviewed = activator
        .preview_parts_activation(&available.workspace_token)
        .unwrap();
    assert_eq!(reviewed.generation, 2);
    let active = activator
        .activate_parts(&available.workspace_token, &reviewed, true)
        .unwrap()
        .status;
    assert_eq!(active.generation, Some(3));
    let data = activator
        .execute(Some(&active.workspace_token), Access::Read, |store| {
            store.load()
        })
        .unwrap();
    assert_eq!(data["reports"][0]["id"], "legacy-won");
}

#[test]
fn runtime_parts_reset_keeps_the_share_on_reserve_error_or_stale_confirmation() {
    let (root, folder, first) = fixture();
    activate_fixture(root.path(), &folder, first);
    let profile = root.path().join("reset-race");
    let runtime = Runtime::new(profile.clone()).unwrap();
    let active = connect_runtime(&runtime, &folder);
    assert_eq!(
        runtime_part(&runtime, &active, 1).unwrap(),
        PartChange::Published
    );
    let current = runtime.status().unwrap();
    let reviewed = runtime.preview_reset(&current.workspace_token).unwrap();
    let reserve_root = profile.join("private-workspace/f32-reset-backups");
    fs::write(&reserve_root, b"unavailable backup directory").unwrap();
    assert!(runtime
        .reset_shared(&current.workspace_token, &reviewed)
        .is_err());
    assert!(!runtime.status().unwrap().pending);
    assert_eq!(head(&folder).unwrap(), 3);
    fs::remove_file(reserve_root).unwrap();

    let lock = lock_publication(&folder).unwrap();
    assert!(runtime
        .reset_shared(&current.workspace_token, &reviewed)
        .unwrap_err()
        .contains("Сброс не подтверждён"));
    let pending = runtime_pending(&profile);
    assert!(pending.join("working.sqlite3").exists());
    let backup = pending.join("before-reset.sqlite3");
    let original = root.path().join("preserved-before-reset.sqlite3");
    fs::rename(&backup, &original).unwrap();
    fs::copy(&original, &backup).unwrap();
    {
        let changed = Connection::open(&backup).unwrap();
        changed
            .execute(
                "UPDATE report_data_sources SET name='Changed' WHERE slot=1",
                [],
            )
            .unwrap();
    }
    drop(runtime);
    drop(lock);
    let runtime = Runtime::new(profile).unwrap();
    let changed = runtime.sync().unwrap();
    assert!(changed.pending && !changed.available);
    assert!(changed
        .error
        .unwrap()
        .contains("копия перед сбросом F-32 изменилась"));
    assert_eq!(head(&folder).unwrap(), 3);
    fs::remove_file(&backup).unwrap();
    fs::rename(original, &backup).unwrap();

    let peer = Runtime::new(root.path().join("reset-peer")).unwrap();
    let preview = connect_runtime(&peer, &folder);
    assert_eq!(
        runtime_part(&peer, &preview, 2).unwrap(),
        PartChange::Published
    );
    let conflict = runtime.sync().unwrap();
    assert!(conflict.pending && !conflict.available);
    assert!(backup.exists() && pending.join("working.sqlite3").exists());
    let current = peer.status().unwrap();
    assert_eq!(current.generation, Some(4));
    assert_composed(&peer, &current, 2, 190.);
    assert!(
        runtime
            .discard_pending(Some(&conflict.workspace_token))
            .unwrap()
            .available
    );
    let current = runtime.status().unwrap();
    assert!(runtime
        .reset_shared(&current.workspace_token, &reviewed)
        .is_err());
    assert_eq!(head(&folder).unwrap(), 4);
}
