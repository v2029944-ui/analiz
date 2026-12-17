use super::*;

#[test]
fn admitted_parts_are_recoverable_when_the_local_journal_is_not_promoted() {
    let (profile, author) = runtime_fixture();
    let (_peer_profile, peer) = runtime_fixture();
    let share = tempfile::tempdir().unwrap();
    let team = connect(&author, share.path());
    author
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            store.save(data("legacy"))
        })
        .unwrap();
    let review = author
        .preview_parts_activation(&team.workspace_token)
        .unwrap();
    let active = author
        .activate_parts(&team.workspace_token, &review, true)
        .unwrap()
        .status;
    let observed = connect(&peer, share.path());
    let folder = share.path().canonicalize().unwrap();
    let root_digest = shared_folder::generation_digest(&folder, 2).unwrap();
    let source = peer
        .execute(Some(&observed.workspace_token), Access::Read, |store| {
            store
                .connect()?
                .query_row(
                    "SELECT id FROM report_data_sources WHERE slot=1",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .map_err(err)
        })
        .unwrap();
    let day = |day: &'static str, amount| DayPart {
        day,
        source_id: &source,
        file_sha256: [day.as_bytes()[9]; 32],
        organizations: &["A"],
        rows: if amount == 130. {
            &[PartRow {
                organization: "A",
                work: "Work",
                count: None,
                amount: Some(130.),
            }]
        } else {
            &[PartRow {
                organization: "A",
                work: "Work",
                count: Some(1.),
                amount: Some(5.),
            }]
        },
    };
    let (prepared, admitted, digest) = {
        let mut state = author.state.write().unwrap();
        let cache = author.cache_dir(&state).unwrap();
        let checkout = state.checkout.as_ref().unwrap();
        let candidate = checkout.fork(&cache).unwrap();
        let conn = &mut candidate.storage.connect().unwrap();
        report_parts::apply_day_part(
            conn,
            candidate.storage.revision().unwrap(),
            &day("2024-03-01", 130.),
            false,
        )
        .unwrap();
        state.pending = Some(Pending {
            candidate: Some(candidate),
            publication: None,
            reserve: None,
        });
        let error = author
            .finish_pending_with(&mut state, || Err("fixture: after shared admission".into()))
            .unwrap_err();
        assert_eq!(error, "fixture: after shared admission");
        Runtime::unavailable(&mut state, error);
        assert!(state.pending.as_ref().unwrap().publication.is_none());
        let prepared = cache.join(ADMISSION_DIRECTORY);
        let admitted = cache.join(PENDING_DIRECTORY);
        let candidate = Publication::resume(&folder, &prepared).unwrap();
        assert_eq!(candidate.generation(), 3);
        (prepared, admitted, candidate.digest())
    };
    let pending_file = prepared.join("pending.snapshot");
    let exact_bytes = fs::read(&pending_file).unwrap();
    assert!(!admitted.exists());
    assert_eq!(shared_folder::head(&folder).unwrap(), 2);
    assert!(author
        .discard_pending(Some(&active.workspace_token))
        .is_err());
    let current = author.status().unwrap();
    assert!(current.pending && !current.available);
    assert!(author
        .discard_pending(Some(&current.workspace_token))
        .unwrap_err()
        .contains("закреплена"));
    let peer_revision = peer
        .execute(
            Some(&observed.workspace_token),
            Access::Read,
            Storage::revision,
        )
        .unwrap();
    assert!(peer
        .apply_shared_day_part(
            Some(&observed.workspace_token),
            peer_revision,
            &day("2024-03-02", 5.),
            false
        )
        .unwrap_err()
        .contains("незавершённая"));
    let peer_pending = peer.status().unwrap();
    assert!(peer
        .discard_pending(Some(&peer_pending.workspace_token))
        .unwrap_err()
        .contains("закреплена"));
    assert_eq!(fs::read(&pending_file).unwrap(), exact_bytes);
    assert_eq!(shared_folder::head(&folder).unwrap(), 2);
    drop(author);

    let author = Runtime::new(profile.path().to_owned()).unwrap();
    let restarted = author.status().unwrap();
    assert!(restarted.pending && !restarted.available);
    assert!(author
        .discard_pending(Some(&restarted.workspace_token))
        .unwrap_err()
        .contains("закреплена"));
    let inaccessible = prepared.join("saved-payload");
    fs::rename(&pending_file, &inaccessible).unwrap();
    assert!(author.sync().unwrap().pending);
    let still_pending = author.status().unwrap();
    assert!(author
        .discard_pending(Some(&still_pending.workspace_token))
        .unwrap_err()
        .contains("закреплена"));
    assert_eq!(shared_folder::head(&folder).unwrap(), 2);
    fs::rename(&inaccessible, &pending_file).unwrap();
    let recovered = author.sync().unwrap();
    assert!(recovered.available && !recovered.pending);
    assert_eq!(recovered.generation, Some(3));
    assert_eq!(
        shared_folder::generation_digest(&folder, 3)
            .unwrap()
            .as_deref(),
        Some(digest.as_str())
    );
    assert!(!admitted.exists() && !prepared.exists());
    assert_eq!(author.sync().unwrap().generation, Some(3));

    let peer_pending = peer.status().unwrap();
    let ready = peer
        .discard_pending(Some(&peer_pending.workspace_token))
        .unwrap();
    assert!(ready.available && !ready.pending);
    assert_eq!(ready.generation, Some(3));
    peer.execute(Some(&ready.workspace_token), Access::Read, |store| {
        let conn = store.connect()?;
        let parts: (i64, Option<f64>, f64) = conn
            .query_row(
                "SELECT count(*),sum(count),sum(amount) FROM daily_report_part_rows",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .map_err(err)?;
        assert_eq!(parts, (1, None, 130.));
        Ok(())
    })
    .unwrap();
    for date in ["2024-03-03", "2024-03-04", "2024-03-05"] {
        let status = peer.status().unwrap();
        let token = Some(status.workspace_token.as_str());
        let revision = peer
            .execute(token, Access::Read, Storage::revision)
            .unwrap();
        peer.apply_shared_day_part(token, revision, &day(date, 5.), false)
            .unwrap();
    }
    let status = peer.status().unwrap();
    assert!(
        peer.set_snapshot_retention(&status.workspace_token, true)
            .unwrap()
            .retention_enabled
    );
    assert_eq!(shared_folder::head(&folder).unwrap(), 6);
    assert!(!folder
        .join("analiz-generation-00000000000000000003.snapshot")
        .exists());
    assert_eq!(
        shared_folder::generation_digest(&folder, 3)
            .unwrap()
            .as_deref(),
        Some(digest.as_str())
    );
    assert_eq!(
        shared_folder::generation_digest(&folder, 2).unwrap(),
        root_digest
    );
}

#[test]
fn retry_requires_the_exact_reset_backup_before_shared_admission() {
    let (profile, author) = runtime_fixture();
    let (_peer_profile, peer) = runtime_fixture();
    let share = tempfile::tempdir().unwrap();
    let legacy = connect(&author, share.path());
    author
        .execute(Some(&legacy.workspace_token), Access::Write, |store| {
            store.save(data("saved"))
        })
        .unwrap();
    let preview = author
        .preview_parts_activation(&legacy.workspace_token)
        .unwrap();
    let active = author
        .activate_parts(&legacy.workspace_token, &preview, true)
        .unwrap()
        .status;
    let folder = share.path().canonicalize().unwrap();
    let observed = connect(&peer, &folder);
    let base = active.generation.unwrap();
    let control = folder.join(".analiz-parts-retention-control");
    let checkpoint = fs::read(&control).unwrap();
    let before = author.preview_reset(&active.workspace_token).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(folder.join(".analiz-publication.lock"))
        .unwrap();
    fs2::FileExt::try_lock_exclusive(&lock).unwrap();
    assert!(author
        .reset_shared(&active.workspace_token, &before)
        .is_err());
    drop(lock);
    let cache = author.cache_dir(&author.state.read().unwrap()).unwrap();
    let stage = cache.join(ADMISSION_DIRECTORY);
    let journal = stage.join("pending.snapshot");
    let backup = stage.join("before-reset.sqlite3");
    let exact = Publication::resume(&folder, &stage).unwrap();
    let exact_digest = exact.digest();
    let journal_bytes = fs::read(&journal).unwrap();
    let backup_bytes = fs::read(&backup).unwrap();
    let different = profile.path().join("different-v6.sqlite3");
    fs::write(&different, &backup_bytes).unwrap();
    {
        let conn = rusqlite::Connection::open(&different).unwrap();
        assert_eq!(
            conn.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            report_parts::PARTS_SCHEMA_VERSION
        );
        assert_eq!(
            conn.execute("DELETE FROM reports WHERE id='saved'", [])
                .unwrap(),
            1
        );
    }
    let different_bytes = fs::read(&different).unwrap();
    drop(author);

    for replacement in [
        None,
        Some(b"not SQLite".as_slice()),
        Some(different_bytes.as_slice()),
    ] {
        match replacement {
            None => fs::remove_file(&backup).unwrap(),
            Some(bytes) => {
                // Replace the staged path without changing its retained hard link.
                if backup.exists() {
                    fs::remove_file(&backup).unwrap();
                }
                fs::write(&backup, bytes).unwrap();
            }
        }
        let author = Runtime::new(profile.path().to_owned()).unwrap();
        let rejected = author.sync().unwrap();
        assert!(rejected.pending && !rejected.available);
        assert_eq!(shared_folder::head(&folder).unwrap(), base);
        assert!(
            fs::read(&control).unwrap() == checkpoint,
            "invalid reserve acquired a shared pin"
        );
        assert_eq!(fs::read(&journal).unwrap(), journal_bytes);
        assert!(!cache.join(PENDING_DIRECTORY).exists());
        assert_eq!(fs::read(&backup).ok().as_deref(), replacement);
        assert_eq!(
            read(&peer, &observed.workspace_token)["reports"][0]["id"],
            "saved"
        );
        assert!(
            peer.set_snapshot_retention(&observed.workspace_token, true)
                .unwrap()
                .retention_enabled
        );
    }

    fs::remove_file(&backup).unwrap();
    fs::write(&backup, &backup_bytes).unwrap();
    let author = Runtime::new(profile.path().to_owned()).unwrap();
    let held_backup = profile.path().join("held-reset-reserve.sqlite3");
    {
        let mut state = author.state.write().unwrap();
        let error = author
            .finish_pending_with(&mut state, || {
                fs::rename(&backup, &held_backup).map_err(err)
            })
            .unwrap_err();
        assert!(
            error.contains("Резервная копия") || error.contains("резервная копия"),
            "{error}"
        );
    }
    assert_eq!(shared_folder::head(&folder).unwrap(), base);
    assert!(
        fs::read(&control).unwrap() != checkpoint,
        "the valid reserve must have admitted this exact reset"
    );
    let pending = cache.join(PENDING_DIRECTORY);
    assert_eq!(
        fs::read(pending.join("pending.snapshot")).unwrap(),
        journal_bytes
    );
    fs::rename(&held_backup, pending.join("before-reset.sqlite3")).unwrap();
    drop(author);
    let author = Runtime::new(profile.path().to_owned()).unwrap();
    let complete = author.sync().unwrap();
    assert!(complete.available && !complete.pending);
    assert_eq!(complete.generation, Some(base + 1));
    assert_eq!(
        shared_folder::generation_digest(&folder, base + 1).unwrap(),
        Some(exact_digest.clone())
    );
    assert_eq!(fs::read(&control).unwrap(), checkpoint);
    assert!(!stage.exists());
    let observed = peer.sync().unwrap();
    assert_eq!(observed.generation, Some(base + 1));
    let reset = read(&peer, &observed.workspace_token);
    assert_eq!(reset["reports"], json!([]));
    let organization = reset["settings"]["orgNames"][0].as_str().unwrap();
    let organizations = [organization];
    let rows = [PartRow {
        organization,
        work: "Work",
        count: Some(1.),
        amount: Some(5.),
    }];
    let source = peer
        .execute(Some(&observed.workspace_token), Access::Read, |store| {
            store
                .connect()?
                .query_row(
                    "SELECT id FROM report_data_sources WHERE slot=1",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .map_err(err)
        })
        .unwrap();
    for day in ["2024-03-01", "2024-03-02", "2024-03-03"] {
        let status = peer.status().unwrap();
        let token = Some(status.workspace_token.as_str());
        let revision = peer
            .execute(token, Access::Read, Storage::revision)
            .unwrap();
        let part = DayPart {
            day,
            source_id: &source,
            file_sha256: [day.as_bytes()[9]; 32],
            organizations: &organizations,
            rows: &rows,
        };
        peer.apply_shared_day_part(token, revision, &part, false)
            .unwrap();
    }
    assert_eq!(shared_folder::head(&folder).unwrap(), base + 4);
    assert!(!folder
        .join(format!("analiz-generation-{:020}.snapshot", base + 1))
        .exists());
    assert_eq!(
        shared_folder::generation_digest(&folder, base + 1).unwrap(),
        Some(exact_digest)
    );
    let retained = fs::read_dir(profile.path().join("private-workspace/f32-reset-backups"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("before-reset.sqlite3");
    assert_eq!(fs::read(retained).unwrap(), backup_bytes);
}

#[test]
fn damaged_workspace_selection_keeps_personal_reports_and_pending_publications() {
    let (root, runtime) = runtime_fixture();
    let personal = runtime.status().unwrap();
    runtime
        .execute(Some(&personal.workspace_token), Access::Write, |store| {
            store.save(data("personal"))
        })
        .unwrap();
    drop(runtime);

    let private = root.path().join("private-workspace");
    let selection = private.join("shared-workspace.json");
    fs::write(&selection, b"{").unwrap();
    let pending = private
        .join("shared-cache")
        .join("previous-folder")
        .join("pending");
    fs::create_dir_all(&pending).unwrap();
    fs::write(pending.join("marker"), b"unconfirmed").unwrap();

    let runtime = Runtime::new(root.path().into()).unwrap();
    let status = runtime.status().unwrap();
    assert_eq!(status.mode, "personal");
    assert!(status.available && status.error.unwrap().contains("повреждены"));
    assert_eq!(
        read(&runtime, &status.workspace_token)["reports"][0]["id"],
        "personal"
    );
    runtime.disconnect(Some(&status.workspace_token)).unwrap();
    assert_eq!(fs::read(selection).unwrap(), b"{");
    assert_eq!(fs::read(pending.join("marker")).unwrap(), b"unconfirmed");
}

#[test]
fn unreadable_workspace_selection_keeps_personal_database_open() {
    let (root, runtime) = runtime_fixture();
    let personal = runtime.status().unwrap();
    runtime
        .execute(Some(&personal.workspace_token), Access::Write, |store| {
            store.save(data("personal"))
        })
        .unwrap();
    drop(runtime);

    let selection = root.path().join("private-workspace/shared-workspace.json");
    fs::create_dir(&selection).unwrap();
    fs::write(selection.join("keep"), b"unchanged").unwrap();
    let restarted = Runtime::new(root.path().to_owned()).unwrap();
    let personal = restarted.status().unwrap();
    assert_eq!(personal.mode, "personal");
    assert!(personal.available && personal.error.unwrap().contains("Не удалось прочитать"));
    assert_eq!(
        read(&restarted, &personal.workspace_token)["reports"][0]["id"],
        "personal"
    );
    assert_eq!(fs::read(selection.join("keep")).unwrap(), b"unchanged");
}

#[test]
fn reconnect_recovers_durable_publication_after_damaged_workspace_selection() {
    let (root, runtime) = runtime_fixture();
    let share = tempfile::tempdir().unwrap();
    let folder = share.path().join("team");
    let offline = share.path().join("offline");
    fs::create_dir(&folder).unwrap();
    let team = connect(&runtime, &folder);
    runtime
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            store.save(data("base"))
        })
        .unwrap();
    let team = runtime.status().unwrap();
    assert!(runtime
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            store.save(data("once"))?;
            fs::rename(&folder, &offline).unwrap();
            Ok(())
        })
        .is_err());
    let journal = runtime
        .cache_dir(&runtime.state.read().unwrap())
        .unwrap()
        .join(PENDING_DIRECTORY)
        .join("pending.snapshot");
    let original = fs::read(&journal).unwrap();
    drop(runtime);

    let selection = root.path().join("private-workspace/shared-workspace.json");
    fs::write(&selection, b"{").unwrap();
    let restarted = Runtime::new(root.path().to_owned()).unwrap();
    assert_eq!(restarted.status().unwrap().mode, "personal");
    // An empty directory at the same path does not match the trusted team.
    fs::create_dir(&folder).unwrap();
    restarted.grant(folder.clone()).unwrap();
    assert!(restarted
        .connect(&folder)
        .unwrap_err()
        .contains("потеряла подтверждённое поколение"));
    assert_eq!(fs::read(&journal).unwrap(), original);
    assert_eq!(fs::read(&selection).unwrap(), b"{");
    fs::remove_dir(&folder).unwrap();
    fs::rename(&offline, &folder).unwrap();

    let recovered = restarted.connect(&folder).unwrap();
    assert_eq!(recovered.mode, "shared");
    assert!(recovered.pending && !recovered.available);
    assert_eq!(shared_folder::head(&folder).unwrap(), 1);
    assert_eq!(fs::read(&journal).unwrap(), original);
    let synced = restarted.sync().unwrap();
    assert!(synced.available && !synced.pending);
    assert_eq!(synced.generation, Some(2));
    assert_eq!(
        read(&restarted, &synced.workspace_token)["reports"][0]["id"],
        "once"
    );
    assert!(!journal.exists());
    assert_eq!(restarted.sync().unwrap().generation, Some(2));
    drop(restarted);
    assert!(
        Runtime::new(root.path().to_owned())
            .unwrap()
            .status()
            .unwrap()
            .available
    );
}
