use super::*;

#[test]
fn prepared_personal_v6_reads_twice_through_runtime_after_v2() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    v6_with_compound_day(root);
    let live = root.join(LIVE);
    let confirmed = protected_rows(&live);
    run_child(root, "ordinary-v6", 75);
    assert_eq!(protected_rows(&live), confirmed);
    let file = fs::read(&live).unwrap();
    run_child(root, "ordinary-v6-clean", 75);
    assert_eq!(fs::read(&live).unwrap(), file);
    assert_eq!(protected_rows(&live), confirmed);

    // Simulate a later update through the existing part writer on the fixture.
    let mut writer = Connection::open(&live).unwrap();
    let source: String = writer
        .query_row(
            "SELECT id FROM report_data_sources WHERE slot=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let revision = read_model::revision(&writer).unwrap();
    let part = report_parts::DayPart {
        day: "2024-01-02",
        source_id: &source,
        file_sha256: [3; 32],
        organizations: &["СМУ16"],
        rows: &[report_parts::PartRow {
            organization: "СМУ16",
            work: "Ремонт",
            count: Some(1.),
            amount: Some(140.),
        }],
    };
    assert_eq!(
        report_parts::apply_day_part(&mut writer, revision, &part, false).unwrap(),
        report_parts::PartChange::Published
    );
    drop(writer);
    let after_import = protected_rows(&live);
    let (_lease, _, runtime) = ordinary_runtime(root);
    assert_eq!(prepare_like_frontend(&runtime).1, 1);
    assert_eq!(protected_rows(&live), after_import);
}

#[test]
fn ordinary_personal_v4_reopens_after_rollback_and_b_remains_in_archived_v6() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    v6_with_compound_day(root);
    let suffix = format!(
        "{}confirmation.sqlite3",
        profile_prefix(&fs::canonicalize(root).unwrap())
    );
    let reserve = root.join(format!("{RESERVE_PREFIX}{suffix}"));
    let incoming_file = format!("{CANDIDATE_PREFIX}rollback-test.sqlite3");
    let retained_file = format!("{RETAINED_PREFIX}rollback-test.sqlite3");
    let incoming_path = root.join(&incoming_file);
    fs::copy(&reserve, &incoming_path).unwrap();
    let outgoing = inspect(&root.join(LIVE)).unwrap();
    let incoming = inspect(&incoming_path).unwrap();
    begin(
        root,
        &Request {
            version: VERSION,
            incoming_file,
            retained_file: retained_file.clone(),
            outgoing: outgoing.clone(),
            incoming,
        },
    )
    .unwrap();
    for _ in 0..2 {
        run_child(root, "ordinary-v4", 75);
    }
    let archived = root.join(retained_file);
    let conn = personal_parts::open_sealed_snapshot(&archived).unwrap();
    assert_eq!(read_schema_version(&conn).unwrap(), 6);
    let part_b: f64 = conn
        .query_row(
            "SELECT sum(x.amount) FROM daily_report_part_rows x
         JOIN report_data_sources s ON s.id=x.source_id WHERE s.slot=2",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(part_b, 60.);

    // The current product can verify and duplicate the fresh v6, but the
    // ordinary v1 restore command cannot make either copy the working database.
    drop(conn);
    let current_bytes = fs::read(root.join(LIVE)).unwrap();
    let archive_bytes = fs::read(&archived).unwrap();
    let (lease, resumed, runtime) = ordinary_runtime(root);
    assert!(resumed.is_none());
    let status = runtime.status().unwrap();
    let token = Some(status.workspace_token.as_str());
    let independent = fs::canonicalize(root)
        .unwrap()
        .join("checked-fresh-v6.sqlite3");
    runtime
        .execute(token, shared_runtime::Access::PersonalOnly, |store| {
            let review = store.restore_preview(&archived)?;
            let verified =
                store.restore_verified_copy(&archived, &review.verification, &independent)?;
            assert_eq!(verified.verification, review.verification);
            assert_eq!(inspect(&independent)?, outgoing);
            let rejected = lease
                .schedule_legacy_restore(store, &independent, &verified.verification)
                .unwrap_err();
            assert!(
                rejected.contains("Формат резервной копии пока не поддерживается"),
                "{rejected}"
            );
            Ok(())
        })
        .unwrap();
    assert!(!request_file(root).exists());
    assert_eq!(fs::read(root.join(LIVE)).unwrap(), current_bytes);
    assert_eq!(fs::read(&archived).unwrap(), archive_bytes);
}

#[test]
fn ordinary_entry_preserves_v1_empty_profiles_and_fail_closed_v2() {
    use shared_runtime::Access;

    let directory = tempfile::tempdir().unwrap();
    let empty = directory.path().join("empty-profile");
    let (lease, restored, runtime) = ordinary_runtime(&empty);
    assert!(restored.is_none());
    assert!(!empty.join(LIVE).exists());
    let status = runtime.status().unwrap();
    runtime
        .execute(Some(&status.workspace_token), Access::Write, |store| {
            store.save(payload(100, "Авто"))
        })
        .unwrap();
    drop(runtime);
    drop(lease);

    let store = Storage::new(empty.clone()).unwrap();
    let v1 = fs::canonicalize(directory.path())
        .unwrap()
        .join("v1-test.sqlite3");
    store.backup_sqlite_verified(&v1).unwrap();
    let review = store.restore_preview(&v1).unwrap();
    store.save(payload(170, "Авто")).unwrap();
    store.schedule_restore(&v1, &review.verification).unwrap();
    drop(store);

    let (lease, restored, runtime) = ordinary_runtime(&empty);
    assert!(restored.is_some_and(|result| result.restored));
    let status = runtime.status().unwrap();
    assert_eq!(
        runtime
            .execute(Some(&status.workspace_token), Access::Read, Storage::load)
            .unwrap(),
        payload(100, "Авто")
    );
    drop(runtime);
    drop(lease);

    arm_from_live(&empty);
    fs::rename(empty.join(LIVE), empty.join("displaced-for-test.sqlite3")).unwrap();
    assert!(AppRestoreLock::acquire_for_startup(&empty).is_err());
    assert!(request_file(&empty).exists());
    assert!(!empty.join(LIVE).exists());
}

#[test]
fn personal_v6_does_not_change_the_shared_checkout() {
    use shared_runtime::Access;

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    v6_with_compound_day(root);
    let (_lease, _, runtime) = ordinary_runtime(root);
    let team = tempfile::tempdir().unwrap();
    runtime.grant(team.path().to_owned()).unwrap();
    let shared = runtime.connect(team.path()).unwrap();
    assert_eq!(shared.mode, "shared");
    assert!(!shared.report_parts && !shared.daily_source_filters);
    let token = Some(shared.workspace_token.as_str());
    let team_data = payload(80, "Общая настройка");
    runtime
        .execute(token, Access::Write, |store| store.save(team_data.clone()))
        .unwrap();
    assert_eq!(
        runtime.execute(token, Access::Read, Storage::load).unwrap(),
        team_data
    );

    let personal = runtime.disconnect(token).unwrap();
    let token = Some(personal.workspace_token.as_str());
    runtime
        .execute(token, Access::Read, |store| {
            assert_eq!(read_schema_version(&store.connect()?)?, 6);
            Ok(())
        })
        .unwrap();
}

#[test]
fn ordinary_personal_review_requires_confirmation_and_keeps_v6_on_return() {
    use shared_runtime::Access;

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let original = payload(100, "Исходное имя");
    save(root, original.clone());
    let restore_source = tempfile::tempdir().unwrap();
    let recovery_doc = payload(225, "Настройки из проверенной копии v4");
    save(restore_source.path(), recovery_doc.clone());
    let recovery_file = root.join("separate-v4-recovery.sqlite3");
    Storage::new(restore_source.path().into())
        .unwrap()
        .backup_sqlite_verified(&recovery_file)
        .unwrap();
    let recovery_bytes = fs::read(&recovery_file).unwrap();
    let (lease, _, runtime) = ordinary_runtime(root);
    let workspace = runtime.status().unwrap().workspace_token;
    let token = Some(workspace.as_str());
    let revision = runtime
        .execute(token, Access::Read, Storage::revision)
        .unwrap();
    let preview = |id| {
        runtime
            .execute(token, Access::PersonalOnly, |store| {
                assert_eq!(
                    lease.personal_switch_status(store, revision, None)?.schema,
                    4
                );
                lease.prepare_personal_transition(store, id, false, None)
            })
            .unwrap()
            .unwrap()
    };
    drop(preview("ordinary-dismiss"));
    assert!(!request_file(root).exists());

    let cancelled = preview("ordinary-cancel");
    lease.confirm_personal_switch(&cancelled).unwrap();
    assert!(lease
        .install_update(|| -> Result<(), String> { panic!("must not install while switching") })
        .is_err());
    assert!(lease.cancel_owned_personal_switch(&cancelled).unwrap());
    assert!(lease.install_update(|| Ok(())).is_ok());
    let reviewed = preview("ordinary-confirm");
    lease.confirm_personal_switch(&reviewed).unwrap();
    let activation = read_request(root).unwrap().unwrap();
    drop(runtime);
    drop(lease);

    let (lease, result, runtime) = ordinary_runtime(root);
    assert!(result.is_some());
    assert!(runtime.status().unwrap().personal_excel);
    assert!(!request_file(root).exists());
    drop(runtime);
    drop(lease);

    let (lease, result, runtime) = ordinary_runtime(root);
    assert!(result.is_none());
    let workspace = runtime.status().unwrap().workspace_token;
    let token = Some(workspace.as_str());
    let revision = runtime
        .execute(token, Access::Read, Storage::revision)
        .unwrap();
    let source = runtime
        .execute(token, Access::Read, |store| {
            Ok(
                shared_runtime::PartsSource::list(&store.connect()?).map_err(err)?[1]
                    .id
                    .clone(),
            )
        })
        .unwrap();
    let renamed = runtime
        .rename_personal_parts_source(
            &lease,
            &workspace,
            revision,
            &source,
            "Проверенный источник Б",
            |_| Ok(()),
        )
        .unwrap();
    let v4 = root.join(&activation.retained_file);
    let copied_v4 = fs::read(&v4).unwrap();
    let foreign = tempfile::tempdir().unwrap();
    let foreign_v4 = foreign.path().join(v4.file_name().unwrap());
    fs::copy(&v4, &foreign_v4).unwrap();
    assert!(lease.verify_personal_v4_archive_path(&foreign_v4).is_err());
    let selected = lease.verify_personal_v4_archive_path(&v4).unwrap();
    #[cfg(windows)]
    {
        let canonical = v4.canonicalize().unwrap();
        let dos = canonical.to_str().unwrap().strip_prefix(r"\\?\").unwrap();
        let display = dos.replace('\\', "/");
        selected
            .require_same(&lease.verify_personal_v4_archive_path(&canonical).unwrap())
            .unwrap();
        selected
            .require_same(
                &lease
                    .verify_personal_v4_archive_path(Path::new(&display))
                    .unwrap(),
            )
            .unwrap();
        for share in [
            r"\\foreign.invalid\other-profile",
            r"\\?\UNC\foreign.invalid\other-profile",
        ] {
            assert!(lease
                .verify_personal_v4_archive_path(&Path::new(share).join(v4.file_name().unwrap()))
                .is_err());
        }
        let (parent, file) = dos.rsplit_once('\\').unwrap();
        let profile_name = parent.rsplit('\\').next().unwrap();
        let traversal = format!(r"{parent}\..\{profile_name}\{file}");
        assert!(lease
            .verify_personal_v4_archive_path(Path::new(&traversal))
            .is_err());
    }
    let rollback = runtime
        .execute(token, Access::PersonalOnly, |store| {
            assert_eq!(
                lease
                    .personal_switch_status(store, renamed.revision, None)?
                    .schema,
                6
            );
            lease.prepare_personal_transition(store, "ordinary-return", true, Some(&selected))
        })
        .unwrap()
        .unwrap();
    lease
        .confirm_personal_archive_switch(&rollback, &selected)
        .unwrap();
    let retained = read_request(root).unwrap().unwrap().retained_file;
    assert!(runtime
        .rename_personal_parts_source(
            &lease,
            &workspace,
            renamed.revision,
            &source,
            "Блокируется во время возврата",
            |_| Ok(())
        )
        .is_err());
    drop(runtime);
    drop(lease);

    let (lease, result, runtime) = ordinary_runtime(root);
    assert!(result.is_some());
    let workspace = runtime.status().unwrap().workspace_token;
    assert!(!runtime.status().unwrap().personal_excel);
    assert_eq!(
        runtime
            .execute(Some(&workspace), Access::Read, Storage::load)
            .unwrap(),
        original
    );
    assert_eq!(fs::read(v4).unwrap(), copied_v4);
    let retained = root.join(retained);
    let archive = personal_parts::open_sealed_snapshot(&retained).unwrap();
    assert_eq!(read_schema_version(&archive).unwrap(), 6);
    let name: String = archive
        .query_row(
            "SELECT name FROM report_data_sources WHERE id=?1",
            [&source],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(name, "Проверенный источник Б");
    drop(archive);
    let retained_bytes = fs::read(&retained).unwrap();
    runtime
        .execute(Some(&workspace), Access::PersonalOnly, |store| {
            let review = store.restore_preview(&recovery_file)?;
            assert!(
                lease
                    .schedule_legacy_restore(store, &recovery_file, &review.verification)?
                    .restart_required
            );
            Ok(())
        })
        .unwrap();
    drop(runtime);
    drop(lease);
    let (_lease, restored, runtime) = ordinary_runtime(root);
    assert!(restored.is_some_and(|result| result.restored));
    let workspace = runtime.status().unwrap().workspace_token;
    assert!(!runtime.status().unwrap().personal_excel);
    assert_eq!(
        runtime
            .execute(Some(&workspace), Access::Read, Storage::load)
            .unwrap(),
        recovery_doc
    );
    assert_eq!(fs::read(retained).unwrap(), retained_bytes);
    assert_eq!(fs::read(recovery_file).unwrap(), recovery_bytes);
}

#[test]
fn ordinary_personal_reopens_its_retained_v6_without_losing_the_current_v4() {
    use shared_runtime::{Access, ReportIndependentEdit};

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    v6_with_compound_day(&root);
    let (lease, _, runtime) = ordinary_runtime(&root);
    let (revision, _) = prepare_like_frontend(&runtime);
    let workspace = runtime.status().unwrap().workspace_token;
    let token = Some(workspace.as_str());
    let reviewed = runtime
        .edit_personal_ab_settings(
            &lease,
            &workspace,
            revision,
            ReportIndependentEdit::AddCatalogEntry {
                work: "Настройка только в свежей v6".into(),
                organization: None,
            },
            |_| Ok(()),
        )
        .unwrap();
    let expected = runtime.execute(token, Access::Read, Storage::load).unwrap();
    let rollback = runtime
        .execute(token, Access::PersonalOnly, |store| {
            lease.personal_switch_status(store, reviewed.revision, None)?;
            Ok(lease
                .prepare_personal_transition(store, "return-before-reopen", true, None)?
                .unwrap())
        })
        .unwrap();
    lease.confirm_personal_switch(&rollback).unwrap();
    let returned = read_request(&root).unwrap().unwrap();
    drop(runtime);
    drop(lease);

    let (lease, restored, runtime) = ordinary_runtime(&root);
    assert!(restored.is_some());
    let workspace = runtime.status().unwrap().workspace_token;
    let token = Some(workspace.as_str());
    let revision = || {
        runtime
            .execute(token, Access::Read, Storage::revision)
            .unwrap()
    };
    let archive = root.join(&returned.retained_file);
    let archive_bytes = fs::read(&archive).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let foreign_path = outside.path().join(archive.file_name().unwrap());
    fs::copy(&archive, &foreign_path).unwrap();
    assert!(lease
        .verify_personal_v6_archive_path(&foreign_path)
        .is_err());
    let untracked = root.join("exported.sqlite3");
    fs::copy(&archive, &untracked).unwrap();
    assert!(lease.verify_personal_v6_archive_path(&untracked).is_err());
    let selected = lease.verify_personal_v6_archive_path(&archive).unwrap();
    let reopen = |workspace, expected, id| {
        runtime.execute(workspace, Access::PersonalOnly, |store| {
            lease.personal_switch_status(store, expected, None)?;
            lease.prepare_personal_v6_reopen(store, id, &selected)
        })
    };
    assert!(reopen(Some("other-profile"), revision(), "wrong-token").is_err());
    assert!(reopen(token, revision() - 1, "wrong-revision").is_err());
    drop(reopen(token, revision(), "before-dialog-cancel").unwrap());
    assert!(!request_file(&root).exists());

    let reviewed = reopen(token, revision(), "changed-archive").unwrap();
    let conn = Connection::open(&archive).unwrap();
    conn.execute(
        "UPDATE report_data_sources SET name='Подменённое имя' WHERE slot=1",
        [],
    )
    .unwrap();
    drop(conn);
    for _ in 0..2 {
        let denied = lease
            .confirm_personal_archive_switch(&reviewed, &selected)
            .unwrap_err();
        assert!(denied.contains("Выбранная копия v6 изменилась"), "{denied}");
        assert!(!request_file(&root).exists());
    }
    fs::write(&archive, &archive_bytes).unwrap();

    let reviewed = reopen(token, revision(), "stale-live-v4").unwrap();
    let newer_v4 = payload(345, "Изменения в действующей v4");
    runtime
        .execute(token, Access::Write, |store| store.save(newer_v4.clone()))
        .unwrap();
    assert!(lease
        .confirm_personal_archive_switch(&reviewed, &selected)
        .is_err());
    assert!(!request_file(&root).exists());
    assert_eq!(
        runtime.execute(token, Access::Read, Storage::load).unwrap(),
        newer_v4
    );

    let cancelled = reopen(token, revision(), "confirmed-cancel").unwrap();
    lease
        .confirm_personal_archive_switch(&cancelled, &selected)
        .unwrap();
    assert!(reopen(token, revision(), "while-pending").is_err());
    assert!(lease
        .install_update(|| -> Result<(), String> { panic!("installer cannot run") })
        .is_err());
    assert!(lease.cancel_owned_personal_switch(&cancelled).unwrap());
    assert!(!request_file(&root).exists());
    assert_eq!(
        runtime.execute(token, Access::Read, Storage::load).unwrap(),
        newer_v4
    );

    let verified = reopen(token, revision(), "confirmed-reopen").unwrap();
    lease
        .confirm_personal_archive_switch(&verified, &selected)
        .unwrap();
    let request = read_request(&root).unwrap().unwrap();
    let marker = fs::read(request_file(&root)).unwrap();
    drop(runtime);
    drop(lease);

    run_child(&root, "OutgoingSaved", 74);
    let incoming = root.join(&request.incoming_file);
    let incoming_bytes = fs::read(&incoming).unwrap();
    fs::write(&incoming, b"failed candidate verification").unwrap();
    for _ in 0..2 {
        assert!(AppRestoreLock::acquire_for_startup(&root).is_err());
        assert_eq!(fs::read(request_file(&root)).unwrap(), marker);
        assert_eq!(inspect(&root.join(LIVE)).unwrap(), request.outgoing);
        assert_eq!(
            inspect(&root.join(&request.retained_file)).unwrap(),
            request.outgoing
        );
        assert_eq!(fs::read(&archive).unwrap(), archive_bytes);
    }
    fs::write(incoming, incoming_bytes).unwrap();
    for expected_restore in [true, false] {
        let (_lease, restored, runtime) = ordinary_runtime(&root);
        assert_eq!(restored.is_some(), expected_restore);
        assert!(runtime.status().unwrap().personal_excel);
        assert!(!request_file(&root).exists());
        let workspace = runtime.status().unwrap().workspace_token;
        runtime
            .execute(Some(&workspace), Access::Read, |store| {
                assert_eq!(store.load()?, expected);
                let conn = store.connect()?;
                let sums = conn
                    .prepare(
                        "SELECT s.slot,r.amount,r.count,q.issues FROM report_data_sources s
                 JOIN daily_report_part_rows r ON s.id=r.source_id
                 LEFT JOIN daily_report_part_quality q USING(day,source_id) ORDER BY s.slot",
                    )
                    .map_err(err)?
                    .query_map([], |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, f64>(1)?,
                            row.get::<_, Option<f64>>(2)?,
                            row.get::<_, Option<String>>(3)?,
                        ))
                    })
                    .map_err(err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err)?;
                assert_eq!(sums[0], (1, 130., Some(15.), None));
                assert_eq!(sums[1].0, 2);
                assert_eq!((sums[1].1, sums[1].2), (60., None));
                assert!(sums[1]
                    .3
                    .as_deref()
                    .unwrap()
                    .contains("Количество в B не указано"));
                Ok(())
            })
            .unwrap();
    }
    assert_eq!(fs::read(archive).unwrap(), archive_bytes);
    let protected_v4 =
        personal_parts::open_sealed_snapshot(&root.join(&request.retained_file)).unwrap();
    assert_eq!(read_schema_version(&protected_v4).unwrap(), 4);
    assert_eq!(witness(&protected_v4).unwrap(), request.outgoing);
}
