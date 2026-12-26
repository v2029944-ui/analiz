use super::*;

#[test]
fn active_parts_disallow_auto_import_even_for_a_clean_new_workbook() {
    use crate::storage::{FolderImportRequest, Rule};
    use analiz_import_core::{ImportMode, LegacyOptions, Limits, StageArea};

    let (root, folder, _) = fixture();
    let profile = root.path().join("auto-client");
    let runtime = Runtime::new(profile.clone()).unwrap();
    let personal = runtime.status().unwrap();
    assert!(runtime
        .execute(Some(&personal.workspace_token), Access::Local, |store| {
            store.set_folder_import_session("main", true)
        })
        .unwrap()
        .is_some());
    let legacy = connect_runtime(&runtime, &folder);
    let token = legacy.workspace_token.as_str();
    let excel = directory_at(root.path(), "excel");
    let book = excel.join("new.xlsx");
    manual_workbook(&book, "Север", &[("Новая работа", Some(17))]);
    let listing = runtime
        .execute(Some(token), Access::Local, |store| {
            store.set_folder(excel.to_string_lossy().into_owned())?;
            store.set_rule(
                "new.xlsx".into(),
                Rule {
                    kind: "day".into(),
                    start: DAY.into(),
                    format: Some("legacy".into()),
                    ..Rule::default()
                },
            )?;
            store.list_excel()
        })
        .unwrap();
    let request = FolderImportRequest {
        session: runtime
            .execute(Some(token), Access::Local, |store| {
                store.set_folder_import_session("main", true)
            })
            .unwrap()
            .unwrap(),
        folder: listing["folder"].as_str().unwrap().into(),
        revision: listing["revision"].as_i64().unwrap(),
        name: "new.xlsx".into(),
        signature: listing["files"][0]["nativeSignature"]
            .as_str()
            .unwrap()
            .into(),
    };
    let lease = runtime
        .execute(Some(token), Access::Read, |store| {
            Ok(store.folder_import_cancellation())
        })
        .unwrap();
    runtime
        .execute(Some(token), Access::Read, |store| {
            store.with_folder_import("main", &request, |job| {
                let (rule, source, file) = store.checked_folder_import(&request)?;
                let organizations = store.folder_import_organizations(request.revision)?;
                let area = StageArea::open(root.path().join("auto-review-stage")).unwrap();
                let mut stage = area
                    .ingest_opened(source, file, Limits::default(), job.cancellation(), |_| {})
                    .unwrap();
                let sheet = rule.native_legacy_sheet(&stage.sheet_names().unwrap())?;
                stage
                    .convert_legacy(
                        &LegacyOptions {
                            sheet,
                            kind: rule.kind,
                            start: rule.start,
                            organizations,
                            period_dates: None,
                            mappings: None,
                        },
                        job.cancellation(),
                        |_| {},
                    )
                    .unwrap();
                let prepared = stage
                    .prepare_with_mode(ImportMode::Folder, job.cancellation(), |_| {})
                    .unwrap();
                let preview = store.preview_import_with_cancel(&prepared, job.cancellation())?;
                let (counts, q) = (preview.counts(), preview.quality());
                assert_eq!(
                    (
                        counts.new_reports,
                        counts.replacements,
                        counts.cross_type_overlaps
                    ),
                    (1, 0, 0)
                );
                assert!(
                    [
                        q.issues,
                        q.invalid,
                        q.skipped,
                        q.mismatches,
                        q.other_notices,
                        q.mismatch_reports,
                        q.source_issues,
                        q.relevant_source_issues,
                        q.deferred_source_issues
                    ]
                    .into_iter()
                    .all(|count| count == 0),
                    "workbook did not pass unattended import checks: {q:?}"
                );
                Ok(())
            })
        })
        .unwrap();
    let peer = Runtime::new(root.path().join("auto-peer")).unwrap();
    let peer_legacy = connect_runtime(&peer, &folder);
    let peer_lease = peer
        .execute(Some(&peer_legacy.workspace_token), Access::Local, |store| {
            assert!(store.set_folder_import_session("main", true)?.is_some());
            Ok(store.folder_import_cancellation())
        })
        .unwrap();
    let preview = runtime.preview_parts_activation(token).unwrap();
    let receipt = runtime.activate_parts(token, &preview, true).unwrap();
    assert_eq!(
        legacy_amount(&Connection::open(&receipt.backup_path).unwrap()),
        50
    );
    let active = receipt.status;
    let token = active.workspace_token.as_str();
    assert!(lease.0.lock().unwrap().is_none());
    assert_eq!(peer.sync().unwrap().generation, active.generation);
    assert!(peer_lease.0.lock().unwrap().is_none());
    assert!(runtime
        .execute::<()>(Some(token), Access::Write, |_| {
            panic!("auto-import reached the write callback")
        })
        .is_err());
    assert!(
        runtime
            .execute(Some(token), Access::Local, |store| store
                .set_folder_import_session("main", true))
            .is_err(),
        "the client receives a lease and displays auto-import as enabled despite a blocked write"
    );
    drop(runtime);
    let runtime = Runtime::new(profile).unwrap();
    let restored = runtime.status().unwrap();
    assert!(!restored.pending && restored.available && restored.report_parts);
    assert_eq!(restored.generation, Some(preview.generation + 1));
    runtime
        .execute(Some(&restored.workspace_token), Access::Read, |store| {
            let preserved = store.list_excel()?;
            assert_eq!(preserved["folder"], listing["folder"]);
            assert_eq!(preserved["rules"], listing["rules"]);
            assert_eq!(legacy_amount(&store.connect()?), 50);
            assert!(store.set_folder_import_session("main", true).is_err());
            Ok(())
        })
        .unwrap();
}

#[test]
fn manual_excel_parts_replace_only_the_confirmed_source_and_survive_restart() {
    use crate::storage::shared_runtime::PartsImportConfirmation;
    let (root, folder, first) = fixture();
    let profile = root.path().join("excel-client");
    let runtime = Runtime::new(profile.clone()).unwrap();
    let legacy = connect_runtime(&runtime, &folder);
    let a_file = root.path().join("a.xlsx");
    let b_file = root.path().join("b.xlsx");
    manual_workbook(&a_file, "Север", &[("Монтаж, м", Some(100))]);
    manual_workbook(&b_file, "Юг", &[("Монтаж, м", Some(60))]);
    let a = a_file.to_str().unwrap();
    let b = b_file.to_str().unwrap();
    let options = manual_options(&[DAY]);
    assert!(runtime
        .preview_parts_import(&legacy.workspace_token, a, &options, "x")
        .err()
        .unwrap()
        .contains("активированная"));
    assert_eq!(head(&folder).unwrap(), 1);
    activate_fixture(root.path(), &folder, first);
    let active = runtime.sync().unwrap();
    let ws = &active.workspace_token;
    let sources = runtime.parts_import_sources(ws).unwrap();
    let id_a = &sources[0].id;
    let id_b = &sources[1].id;
    let accept = PartsImportConfirmation {
        accept_updated_clients: false,
        replace_part: true,
        accept_other_source: false,
        accept_quality: true,
    };
    let review = runtime.preview_parts_import(ws, a, &options, id_a).unwrap();
    assert_eq!(review.sample_days[0].combined_amount, Some(100.));
    assert_eq!(head(&folder).unwrap(), 2);
    assert!(runtime
        .apply_parts_import(ws, a, &options, id_b, &review.review_token, &accept)
        .is_err());
    assert_eq!(head(&folder).unwrap(), 2);
    runtime
        .apply_parts_import(ws, a, &options, id_a, &review.review_token, &accept)
        .unwrap();
    let first_id = runtime
        .execute(Some(ws), Access::Read, |store| {
            store
                .connect()?
                .query_row(
                    "SELECT report_id FROM composed_report_days WHERE day=?1",
                    [DAY],
                    |r| r.get::<_, String>(0),
                )
                .map_err(err)
        })
        .unwrap();
    let other = runtime.preview_parts_import(ws, a, &options, id_b).unwrap();
    assert_eq!(other.other_source_count, 1);
    assert!(runtime
        .apply_parts_import(ws, a, &options, id_b, &other.review_token, &accept)
        .is_err());
    let before_b = runtime.preview_parts_import(ws, b, &options, id_b).unwrap();
    assert_eq!(before_b.sample_days[0].combined_amount, Some(160.));
    assert_eq!(before_b.other_source_count, 1);
    assert!(before_b.joint_days[DAY].manual_columns);
    assert!(!before_b.joint_days[DAY].matching_file_or_data);
    assert!(runtime
        .apply_parts_import(ws, b, &options, id_b, &before_b.review_token, &accept)
        .is_err());
    assert_eq!(head(&folder).unwrap(), 3);
    let accept = PartsImportConfirmation {
        accept_other_source: true,
        ..accept
    };
    runtime
        .apply_parts_import(ws, b, &options, id_b, &before_b.review_token, &accept)
        .unwrap();
    assert!(runtime
        .apply_parts_import(ws, a, &options, id_a, &review.review_token, &accept)
        .is_err());
    let before_change = runtime.preview_parts_import(ws, a, &options, id_a).unwrap();
    manual_workbook(&a_file, "Север", &[("Монтаж, м", Some(130))]);
    assert!(runtime
        .apply_parts_import(ws, a, &options, id_a, &before_change.review_token, &accept)
        .is_err());
    let update = runtime.preview_parts_import(ws, a, &options, id_a).unwrap();
    assert_eq!(update.sample_days[0].previous_amount, Some(100.));
    assert_eq!(update.sample_days[0].combined_amount, Some(190.));
    assert!(update.joint_days[DAY].replaces);
    let no_replace = PartsImportConfirmation {
        replace_part: false,
        ..accept
    };
    assert!(runtime
        .apply_parts_import(ws, a, &options, id_a, &update.review_token, &no_replace)
        .is_err());
    assert_eq!(head(&folder).unwrap(), 4);
    runtime
        .apply_parts_import(ws, a, &options, id_a, &update.review_token, &accept)
        .unwrap();
    let repeated = runtime.preview_parts_import(ws, a, &options, id_a).unwrap();
    assert!(repeated.joint_days.is_empty());
    let no_replace = PartsImportConfirmation {
        accept_other_source: false,
        ..no_replace
    };
    assert_eq!(
        runtime
            .apply_parts_import(ws, a, &options, id_a, &repeated.review_token, &no_replace)
            .unwrap()
            .changed_count,
        0
    );
    assert_eq!(head(&folder).unwrap(), 5);
    drop(runtime);
    let runtime = Runtime::new(profile).unwrap();
    let status = runtime.status().unwrap();
    assert_composed(&runtime, &status, 2, 190.);
    runtime
        .execute(Some(&status.workspace_token), Access::Read, |store| {
            let db = store.connect()?;
            assert_eq!(
                db.query_row(
                    "SELECT report_id FROM composed_report_days WHERE day=?1",
                    [DAY],
                    |r| r.get::<_, String>(0)
                )
                .map_err(err)?,
                first_id
            );
            assert_eq!(legacy_amount(&db), 50);
            let organizations: i64 = db
                .query_row(
                    "SELECT count(DISTINCT organization) FROM daily_report_part_rows",
                    [],
                    |r| r.get(0),
                )
                .map_err(err)?;
            assert_eq!(organizations, 2);
            Ok(())
        })
        .unwrap();
}

#[test]
fn repacked_shared_excel_preserves_generation_and_checks_other_source_consent() {
    use crate::storage::shared_runtime::PartsImportConfirmation;
    let (root, folder, first) = fixture();
    activate_fixture(root.path(), &folder, first);
    let runtime = Runtime::new(root.path().join("excel-client")).unwrap();
    let active = connect_runtime(&runtime, &folder);
    let ws = &active.workspace_token;
    let sources = runtime.parts_import_sources(ws).unwrap();
    let path = root.path().join("input.xlsx");
    let file = path.to_str().unwrap();
    let options = manual_options(&[DAY]);
    let preview = |idx: usize| {
        runtime
            .preview_parts_import(ws, file, &options, &sources[idx].id)
            .unwrap()
    };
    let apply = |idx: usize, token: &str, accept_other_source| {
        runtime.apply_parts_import(
            ws,
            file,
            &options,
            &sources[idx].id,
            token,
            &PartsImportConfirmation {
                accept_updated_clients: false,
                replace_part: true,
                accept_other_source,
                accept_quality: true,
            },
        )
    };
    manual_workbook(
        &path,
        "Север",
        &[("Работа", Some(100)), ("Другая", Some(60))],
    );
    apply(0, &preview(0).review_token, false).unwrap();
    let before = read_head(&folder).unwrap();
    let stale = preview(1);
    {
        let handle = File::options().read(true).write(true).open(&path).unwrap();
        let mut zip = zip::ZipWriter::new_append(handle).unwrap();
        zip.set_comment("repacked");
        zip.finish().unwrap();
    }
    assert!(apply(1, &stale.review_token, true).is_err());
    let repeat = preview(0);
    assert_eq!((repeat.changed_count, repeat.replacement_count), (0, 0));
    assert_eq!(apply(0, &repeat.review_token, false).unwrap().changed_count, 0);
    // Same repack, but B reads D:F. Neither the stored file nor the facts match.
    let mut alternate = manual_options(&[DAY]);
    if let crate::storage::shared_runtime::PartsWorkbook::Legacy { options } = &mut alternate {
        let triple = &mut options.mappings.as_mut().unwrap()[0];
        triple.work_col = 4;
        triple.count_col = 5;
        triple.amount_col = 6;
    }
    let mapped = runtime
        .preview_parts_import(ws, file, &alternate, &sources[1].id)
        .unwrap();
    assert_eq!(mapped.sample_days[0].combined_amount, Some(160.));
    assert_eq!(mapped.other_source_count, 1);
    assert!(mapped.joint_days[DAY].manual_columns);
    assert!(!mapped.joint_days[DAY].matching_file_or_data);
    assert!(runtime
        .apply_parts_import(
            ws,
            file,
            &alternate,
            &sources[1].id,
            &mapped.review_token,
            &PartsImportConfirmation {
                accept_updated_clients: false,
                replace_part: true,
                accept_other_source: false,
                accept_quality: true,
            },
        )
        .is_err());
    assert_eq!(read_head(&folder).unwrap(), before);
    let other = preview(1);
    assert_eq!(other.other_source_count, 1);
    assert!(apply(1, &other.review_token, false).is_err());
    assert_eq!(read_head(&folder).unwrap(), before);
    assert_composed(&runtime, &active, 1, 100.);
    apply(1, &other.review_token, true).unwrap();
    assert_composed(&runtime, &active, 2, 200.);
}

#[test]
fn manual_excel_parts_distinguish_null_zero_and_fail_atomically_on_a_legacy_day() {
    use crate::storage::shared_runtime::PartsImportConfirmation;
    let (root, folder, first) = fixture();
    activate_fixture(root.path(), &folder, first);
    let runtime = Runtime::new(root.path().join("excel-atomic")).unwrap();
    let active = connect_runtime(&runtime, &folder);
    let ws = &active.workspace_token;
    let sources = runtime.parts_import_sources(ws).unwrap();
    let confirmation = PartsImportConfirmation {
        accept_updated_clients: false,
        replace_part: true,
        accept_other_source: false,
        accept_quality: true,
    };
    let a_file = root.path().join("nullable.xlsx");
    manual_workbook(
        &a_file,
        "Север",
        &[("Монтаж, м", None), ("Монтаж, шт.", Some(0))],
    );
    let a = a_file.to_str().unwrap();
    let conflict = manual_options(&["2024-01-04", "2024-01-05"]);
    let shared_before = read_head(&folder).unwrap();
    let read_legacy = || {
        runtime
            .execute(Some(ws), Access::Read, |store| {
                let db = store.connect()?;
                let json: Vec<u8> = db
                    .query_row(
                        "SELECT CAST(json AS BLOB) FROM reports WHERE id='legacy-day'",
                        [],
                        |r| r.get(0),
                    )
                    .map_err(err)?;
                let parts: i64 = db
                    .query_row("SELECT count(*) FROM daily_report_parts", [], |r| r.get(0))
                    .map_err(err)?;
                Ok((read_model::revision(&db)?, json, parts))
            })
            .unwrap()
    };
    let legacy_before = read_legacy();
    for source in &sources {
        assert_eq!(
            runtime
                .preview_parts_import(ws, a, &conflict, &source.id)
                .err()
                .unwrap(),
            "2024-01-05: За эту дату уже есть дневной отчёт без источника."
        );
        assert_eq!(read_head(&folder).unwrap(), shared_before);
        assert_eq!(read_legacy(), legacy_before);
    }
    let options = manual_options(&["2024-01-04", "2024-01-06"]);
    let review = runtime
        .preview_parts_import(ws, a, &options, &sources[0].id)
        .unwrap();
    assert_eq!(review.sample_days[0].source_amount, None);
    assert_eq!(review.sample_days[1].source_amount, Some(0.));
    assert!(runtime
        .apply_parts_import(
            ws,
            a,
            &conflict,
            &sources[0].id,
            &review.review_token,
            &confirmation
        )
        .is_err());
    assert_eq!(read_head(&folder).unwrap(), shared_before);
    assert_eq!(read_legacy(), legacy_before);
    // The review succeeded. Inject an I/O-equivalent SQL failure on day two
    // in the private checkout, which the runtime will fork for this apply.
    runtime
        .execute(Some(ws), Access::Read, |store| {
            store
                .connect()?
                .execute_batch(
                    "CREATE TRIGGER stop_second_excel_day BEFORE INSERT ON daily_report_parts
            WHEN NEW.day='2024-01-06' BEGIN SELECT RAISE(ABORT,'second day failed'); END;",
                )
                .map_err(err)
        })
        .unwrap();
    assert!(runtime
        .apply_parts_import(
            ws,
            a,
            &options,
            &sources[0].id,
            &review.review_token,
            &confirmation
        )
        .err()
        .unwrap()
        .contains("second day failed"));
    assert_eq!(head(&folder).unwrap(), 2);
    runtime
        .execute(Some(ws), Access::Read, |store| {
            let db = store.connect()?;
            assert_eq!(
                db.query_row("SELECT count(*) FROM daily_report_parts", [], |r| r
                    .get::<_, i64>(0))
                    .map_err(err)?,
                0
            );
            db.execute_batch("DROP TRIGGER stop_second_excel_day")
                .map_err(err)
        })
        .unwrap();
    runtime
        .apply_parts_import(
            ws,
            a,
            &options,
            &sources[0].id,
            &review.review_token,
            &confirmation,
        )
        .unwrap();
    assert_eq!(head(&folder).unwrap(), 3);
    runtime.execute(Some(ws), Access::Read, |store| {
        let db = store.connect()?;
        let counts: (i64, i64, i64) = db.query_row(
            "SELECT count(DISTINCT work),sum(amount IS NULL),count(*) FILTER (WHERE amount=0) FROM daily_report_part_rows", [],
            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
        ).map_err(err)?;
        assert_eq!(counts, (2, 1, 1));
        assert_eq!(legacy_amount(&db), 50);
        Ok(())
    }).unwrap();
}

#[test]
fn manual_excel_parts_accept_the_wide_daily_converter_and_keep_exact_work_labels() {
    use crate::storage::shared_runtime::{PartsImportConfirmation, PartsWorkbook};
    let root = tempfile::tempdir().unwrap();
    let folder = directory_at(root.path(), "wide-share");
    let seed = Checkout::open(&folder, &directory_at(root.path(), "wide-seed")).unwrap();
    seed.storage.save(json!({
        "settings":{"orgNames":analiz_import_core::WideOptions::default().organizations,"groups":[],"catalog":[]},
        "reports":[{"id":"legacy-day","type":"day","start":"2024-01-05","end":"2024-01-05",
            "rows":[{"organization":"СМУ16","work":"Работа","count":1,"amount":50}]}]
    })).unwrap();
    seed.commit().unwrap();
    let first = read_head(&folder).unwrap().unwrap();
    activate_fixture(root.path(), &folder, first);
    let runtime = Runtime::new(root.path().join("wide-client")).unwrap();
    let active = connect_runtime(&runtime, &folder);
    let ws = &active.workspace_token;
    let sources = runtime.parts_import_sources(ws).unwrap();
    let options = PartsWorkbook::Wide {
        options: Default::default(),
    };
    let conflict_file = root.path().join("wide-conflict.xlsx");
    crate::storage::import_wide_apply_tests::fixture_at(
        &conflict_file,
        2,
        false,
        false,
        false,
        "2024-01-04",
        "Работа",
    );
    let shared_before = read_head(&folder).unwrap();
    let revision_before = runtime
        .execute(Some(ws), Access::Read, |store| store.revision())
        .unwrap();
    for source in &sources {
        assert_eq!(
            runtime
                .preview_parts_import(ws, conflict_file.to_str().unwrap(), &options, &source.id)
                .err()
                .unwrap(),
            "2024-01-05: За эту дату уже есть дневной отчёт без источника."
        );
        assert_eq!(read_head(&folder).unwrap(), shared_before);
        assert_eq!(
            runtime
                .execute(Some(ws), Access::Read, |store| store.revision())
                .unwrap(),
            revision_before
        );
    }
    let file = root.path().join("wide.xlsx");
    crate::storage::import_wide_apply_tests::fixture_at(
        &file,
        1,
        false,
        false,
        false,
        DAY,
        "Работа",
    );
    let file = file.to_str().unwrap();
    let review = runtime
        .preview_parts_import(ws, file, &options, &sources[0].id)
        .unwrap();
    assert_eq!(review.sample_days[0].source_amount, Some(2.));
    let confirm = PartsImportConfirmation {
        accept_updated_clients: false,
        replace_part: false,
        accept_other_source: false,
        accept_quality: true,
    };
    runtime
        .apply_parts_import(
            ws,
            file,
            &options,
            &sources[0].id,
            &review.review_token,
            &confirm,
        )
        .unwrap();

    let file = root.path().join("ordinary.xlsx");
    manual_workbook(&file, "СМУ16", &[("Work, м²", Some(3))]);
    let mut options = manual_options(&[DAY]);
    if let PartsWorkbook::Legacy { options } = &mut options {
        options.organizations = analiz_import_core::WideOptions::default().organizations;
    }
    let file = file.to_str().unwrap();
    let review = runtime
        .preview_parts_import(ws, file, &options, &sources[1].id)
        .unwrap();
    runtime
        .apply_parts_import(
            ws,
            file,
            &options,
            &sources[1].id,
            &review.review_token,
            &PartsImportConfirmation {
                accept_other_source: true,
                ..confirm
            },
        )
        .unwrap();
    let current = runtime.status().unwrap();
    assert_composed(&runtime, &current, 2, 5.);
    // An explicit mapping restored from a folder rule has the same semantics
    // as typed columns, even when automatic detection finds the same layout.
    let changed = root.path().join("other-wide.xlsx");
    crate::storage::import_wide_apply_tests::fixture_at(
        &changed, 1, true, false, false, DAY, "Работа",
    );
    let inspect = |options| {
        runtime
            .preview_parts_import(
                ws,
                changed.to_str().unwrap(),
                &PartsWorkbook::Wide { options },
                &sources[0].id,
            )
            .unwrap()
    };
    let automatic = inspect(Default::default());
    assert_eq!((automatic.changed_count, automatic.other_source_count), (1, 0));
    let mut mapped = analiz_import_core::WideOptions::default();
    mapped.mappings.insert(
        "Data".into(),
        analiz_import_core::WideMapping {
            header_row: 2,
            work_col: 1,
            first_day_col: 2,
            total_count_col: Some(4),
            total_amount_col: Some(5),
        },
    );
    let manual = inspect(mapped);
    assert_eq!(manual.other_source_count, 1);
    assert!(manual.joint_days[DAY].manual_columns);
    assert!(!manual.joint_days[DAY].matching_file_or_data);
    runtime
        .execute(Some(ws), Access::Read, |store| {
            let conn = store.connect()?;
            let distinct: i64 = conn
                .query_row(
                    "SELECT count(DISTINCT work) FROM daily_report_part_rows",
                    [],
                    |r| r.get(0),
                )
                .map_err(err)?;
            assert_eq!(distinct, 2);
            assert_eq!(legacy_amount(&conn), 50);
            Ok(())
        })
        .unwrap();
}

#[test]
fn shared_parts_source_rename_preserves_identity_data_and_invalidates_stale_reviews() {
    let (root, folder, first) = fixture();
    activate_fixture(root.path(), &folder, first);
    let profile = root.path().join("rename-client");
    let runtime = Runtime::new(profile.clone()).unwrap();
    let current = connect_runtime(&runtime, &folder);
    runtime_part(&runtime, &current, 1).unwrap();
    let current = runtime.status().unwrap();
    let token = &current.workspace_token;
    let generation = current.generation.unwrap();
    let original = runtime.parts_import_sources(token).unwrap();
    let a = &original[0].id;
    assert!(runtime
        .rename_parts_source(token, generation, a, "   ")
        .is_err());
    assert!(runtime
        .rename_parts_source(token, generation, a, &original[1].name)
        .is_err());
    assert!(runtime
        .rename_parts_source(token, generation - 1, a, "База A")
        .is_err());
    assert_eq!(head(&folder).unwrap(), generation);
    let renamed = runtime
        .rename_parts_source(token, generation, a, "База A")
        .unwrap();
    assert_eq!(renamed.generation, Some(generation + 1));
    assert_composed(&runtime, &renamed, 1, 130.);
    drop(runtime);
    let runtime = Runtime::new(profile).unwrap();
    let reopened = runtime.status().unwrap();
    let sources = runtime
        .parts_import_sources(&reopened.workspace_token)
        .unwrap();
    assert_eq!((&sources[0].id, sources[0].name.as_str()), (a, "База A"));
    assert_eq!(
        (&sources[1].id, &sources[1].name),
        (&original[1].id, &original[1].name)
    );
    assert_composed(&runtime, &reopened, 1, 130.);
}

#[test]
fn active_parts_retains_manual_week_and_month_without_allowing_legacy_day_overwrite() {
    use crate::storage::{ImportConfirmation, ImportJob};
    use analiz_import_core::StageArea;
    let root = tempfile::tempdir().unwrap();
    let folder = directory_at(root.path(), "period-share");
    Checkout::open(&folder, &directory_at(root.path(), "period-seed"))
        .unwrap()
        .commit()
        .unwrap();
    let first = read_head(&folder).unwrap().unwrap();
    activate_fixture(root.path(), &folder, first);
    let runtime = Runtime::new(root.path().join("period-client")).unwrap();
    let active = connect_runtime(&runtime, &folder);
    let sources = runtime
        .parts_import_sources(&active.workspace_token)
        .unwrap();
    let day_file = root.path().join("day.xlsx");
    manual_workbook(&day_file, "СМУ16", &[("Работа", Some(190))]);
    let mut options = manual_options(&[DAY]);
    if let crate::storage::shared_runtime::PartsWorkbook::Legacy { options } = &mut options {
        options.organizations = analiz_import_core::WideOptions::default().organizations;
    }
    let token = &active.workspace_token;
    let source = &sources[0].id;
    let preview = runtime
        .preview_parts_import(token, day_file.to_str().unwrap(), &options, source)
        .unwrap();
    runtime
        .apply_parts_import(
            token,
            day_file.to_str().unwrap(),
            &options,
            source,
            &preview.review_token,
            &crate::storage::shared_runtime::PartsImportConfirmation {
                accept_updated_clients: false,
                replace_part: false,
                accept_other_source: false,
                accept_quality: true,
            },
        )
        .unwrap();
    let area = StageArea::open(root.path().join("period-stage")).unwrap();
    let workbook = root.path().join("ordinary.xlsx");
    crate::storage::import_apply_tests::fixture(&workbook, 1);
    for kind in ["week", "month", "day"] {
        let staged =
            crate::storage::import_apply_tests::prepared(&area, &workbook, kind, "2024-01-01");
        let result = runtime.execute(Some(token), Access::ManualPeriodWrite, |store| {
            let review = store.preview_import(&staged)?;
            store.apply_import(
                &staged,
                &review,
                ImportConfirmation {
                    accept_cross_type: true,
                    accept_quality: true,
                    ..ImportConfirmation::default()
                },
                &ImportJob::new(),
                |_| {},
            )
        });
        assert_eq!(result.is_ok(), kind != "day", "{kind}: {:?}", result.err());
    }
    let after = runtime.status().unwrap();
    assert_composed(&runtime, &after, 1, 190.);
    runtime
        .execute(Some(token), Access::Read, |store| {
            let conn = store.connect()?;
            let count: i64 = conn
                .query_row(
                    "SELECT count(*) FROM reports WHERE report_type IN ('week','month')",
                    [],
                    |row| row.get(0),
                )
                .map_err(err)?;
            assert_eq!(count, 2);
            Ok(())
        })
        .unwrap();
}

#[test]
fn first_ordinary_weekly_import_publishes_before_returning_to_the_writer() {
    use crate::storage::{ImportConfirmation, ImportJob};
    use analiz_import_core::StageArea;

    let root = tempfile::tempdir().unwrap();
    let folder = directory_at(root.path(), "weekly-share");
    let writer = Runtime::new(root.path().join("writer")).unwrap();
    let workspace = connect_runtime(&writer, &folder);
    assert_eq!(workspace.generation, Some(0));
    assert!(read_head(&folder).unwrap().is_none());
    let area = StageArea::open(root.path().join("weekly-stage")).unwrap();
    let workbook = root.path().join("weekly.xlsx");
    crate::storage::import_apply_tests::fixture(&workbook, 1);
    let prepared =
        crate::storage::import_apply_tests::prepared(&area, &workbook, "week", "2024-01-01");
    let token = Some(workspace.workspace_token.as_str());
    writer
        .execute(token, Access::Read, |store| store.preview_import(&prepared))
        .unwrap();
    assert!(read_head(&folder).unwrap().is_none());
    let receipt = writer
        .execute(token, Access::ManualPeriodWrite, |store| {
            let review = store.preview_import(&prepared)?;
            store.apply_import(
                &prepared,
                &review,
                ImportConfirmation::default(),
                &ImportJob::new(),
                |_| {},
            )
        })
        .unwrap();
    assert_eq!(receipt.reports, 1);

    let published = writer.status().unwrap();
    assert_eq!(published.generation, Some(1));
    assert!(published.available && !published.pending);
    let head = read_head(&folder).unwrap().unwrap();
    assert_eq!((head.number, head.format), (1, Format::Legacy));
    let reader = Runtime::new(root.path().join("fresh-reader")).unwrap();
    let reopened = connect_runtime(&reader, &folder);
    assert_eq!(reopened.generation, published.generation);
    assert!(reopened.available && !reopened.pending);
    reader
        .execute(Some(&reopened.workspace_token), Access::Read, |store| {
            let saved = store.load()?;
            assert_eq!(saved["reports"].as_array().unwrap().len(), 1);
            assert_eq!(saved["reports"][0]["type"], "week");
            assert_eq!(saved["reports"][0]["start"], "2024-01-01");
            assert_eq!(saved["reports"][0]["end"], "2024-01-07");
            assert_eq!(saved["reports"][0]["rows"][0]["amount"], 2.);
            Ok(())
        })
        .unwrap();
    assert_eq!(read_head(&folder).unwrap(), Some(head));
}

#[test]
fn ordinary_transfer_with_parts_in_both_bases_preserves_backups_and_rejects_whole_conflicting_batches(
) {
    use crate::storage::{AppRestoreLock, TransferSelection};

    let (root, folder, observer, observer_status) = daily_analysis_fixture();
    let legacy = Storage::new(root.path().join("transfer-legacy")).unwrap();
    legacy.save(json!({
        "settings":{"orgNames":["Север","Юг","Запад","Восток"],"catalog":[],"groups":[]},
        "reports":[
            {"id":"p-anchor","type":"day","start":"2024-03-01","end":"2024-03-01","rows":[],
             "desktopFolder":"unavailable-synthetic-folder","desktopSource":"source.xlsx"},
            {"id":"p-child","type":"day","start":"2024-03-02","end":"2024-03-02","rows":[]},
            {"id":"p-composed-dependent","type":"day","start":"2024-03-03","end":"2024-03-03","rows":[]},
            {"id":"p-overlap","type":"week","start":"2024-01-01","end":"2024-01-07","rows":[]}
        ]
    })).unwrap();
    legacy
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO report_source_diagnostic_links VALUES('p-child','p-anchor')",
            [],
        )
        .unwrap();
    let legacy_backup = root
        .path()
        .canonicalize()
        .unwrap()
        .join("transfer-v4.sqlite3");
    legacy.backup_sqlite_verified(&legacy_backup).unwrap();
    let original_v4 = fs::read(&legacy_backup).unwrap();
    let profile = directory_at(root.path(), "transfer-v6");
    let live = profile.join("reports.sqlite3");
    Storage::prepare_report_parts_v6_copy(&legacy_backup, &live).unwrap();
    let mut seeded = Connection::open(&live).unwrap();
    let source_id = source_registry(&seeded)[0].0.clone();
    let revision = read_model::revision(&seeded).unwrap();
    apply_day_part(
        &mut seeded,
        revision,
        &DayPart {
            day: "2024-01-02",
            source_id: &source_id,
            file_sha256: [8; 32],
            organizations: &["Север"],
            rows: &[PartRow {
                organization: "Север",
                work: "Работа",
                count: None,
                amount: Some(60.),
            }],
        },
        false,
    )
    .unwrap();
    seeded
        .execute(
            "INSERT INTO report_source_diagnostic_links
         SELECT 'p-composed-dependent',report_id FROM composed_report_days WHERE day='2024-01-02'",
            [],
        )
        .unwrap();
    drop(seeded);
    let (lease, _) = AppRestoreLock::acquire_for_startup(&profile).unwrap();
    let runtime = Runtime::new(profile.clone()).unwrap();
    let status = connect_runtime(&runtime, &folder);
    let token = Some(status.workspace_token.as_str());
    let head = read_head(&folder).unwrap().unwrap();
    let apply = |selection: &TransferSelection, direction| {
        runtime.apply_reviewed_report_transfer(Some(&lease), token, selection, direction)
    };
    let preview = |direction, selection: Option<&TransferSelection>| {
        runtime.review_report_transfer(token, 0, direction, None, selection)
    };
    let parts_and_legacy = |db: &Connection| stored_parts_and_reports(db).unwrap();
    let prior_personal = parts_and_legacy(&Connection::open(&live).unwrap());
    let prior_shared = observer
        .execute(
            Some(&observer_status.workspace_token),
            Access::Read,
            |store| Ok(parts_and_legacy(&store.connect()?)),
        )
        .unwrap();
    let backup_root = profile.join("private-workspace/transfer-backups");
    let selection = |review: &crate::storage::TransferPreview, ids: &[&str]| TransferSelection {
        source_revision: review.source_revision,
        target_revision: review.target_revision,
        selected_ids: ids.iter().map(|id| (*id).into()).collect(),
    };

    let outgoing = preview(TransferDirection::ToShared, None).unwrap();
    let check = |list: &crate::storage::TransferPreview, id| {
        list.rows
            .iter()
            .find(|row| row.id == id)
            .unwrap()
            .status
            .clone()
    };
    let personal_part = outgoing
        .rows
        .iter()
        .find(|r| r.status == "composed_source")
        .unwrap();
    assert_eq!(check(&outgoing, "p-overlap"), "composed_target");
    assert_eq!(check(&outgoing, "p-child"), "ready");
    assert_eq!(
        check(&outgoing, "p-composed-dependent"),
        "composed_dependency"
    );
    let incoming = preview(TransferDirection::ToPersonal, None).unwrap();
    let shared_part = incoming
        .rows
        .iter()
        .find(|r| r.status == "composed_source" && r.start == DAY)
        .unwrap();
    assert_eq!(check(&incoming, "legacy-week"), "composed_target");
    assert_eq!(check(&incoming, "legacy-day"), "ready");

    for (direction, review, ids, reason) in [
        (
            TransferDirection::ToShared,
            &outgoing,
            vec!["p-anchor", personal_part.id.as_str()],
            "2024-01-02",
        ),
        (
            TransferDirection::ToShared,
            &outgoing,
            vec!["p-anchor", "p-overlap"],
            "p-overlap",
        ),
        (
            TransferDirection::ToShared,
            &outgoing,
            vec!["p-child"],
            "p-anchor",
        ),
        (
            TransferDirection::ToShared,
            &outgoing,
            vec!["p-anchor", "p-composed-dependent"],
            "2024-01-02",
        ),
        (
            TransferDirection::ToPersonal,
            &incoming,
            vec!["legacy-day", shared_part.id.as_str()],
            DAY,
        ),
        (
            TransferDirection::ToPersonal,
            &incoming,
            vec!["legacy-day", "legacy-week"],
            "2024-01-02",
        ),
    ] {
        let picked = selection(review, &ids);
        assert!(preview(direction, Some(&picked))
            .err()
            .unwrap()
            .contains(reason));
        assert!(apply(&picked, direction).unwrap_err().contains(reason));
    }
    let mut outdated = selection(&outgoing, &["p-anchor"]);
    outdated.source_revision -= 1;
    assert!(preview(TransferDirection::ToShared, Some(&outdated)).is_err());
    assert!(apply(&outdated, TransferDirection::ToShared).is_err());
    let mut outdated = selection(&incoming, &["legacy-day"]);
    outdated.target_revision -= 1;
    assert!(apply(&outdated, TransferDirection::ToPersonal).is_err());
    lease
        .install_update(|| {
            assert!(apply(
                &selection(&incoming, &["legacy-day"]),
                TransferDirection::ToPersonal
            )
            .is_err());
            Ok(())
        })
        .unwrap();
    let pending = profile.join(".analiz-restore-pending.json");
    fs::write(&pending, b"synthetic unresolved request").unwrap();
    assert!(apply(
        &selection(&incoming, &["legacy-day"]),
        TransferDirection::ToPersonal
    )
    .unwrap_err()
    .contains("запрос восстановления"));
    assert_eq!(fs::read(&pending).unwrap(), b"synthetic unresolved request");
    fs::remove_file(pending).unwrap();
    assert!(!backup_root.exists());
    assert_eq!(
        parts_and_legacy(&Connection::open(&live).unwrap()),
        prior_personal
    );
    assert_eq!(read_head(&folder).unwrap(), Some(head));

    let verified_backup = |receipt: &crate::storage::TransferReceipt, revision| {
        let backup = open_regular(Path::new(&receipt.backup_path)).unwrap();
        assert!(backup.metadata().unwrap().len() > 0);
        let conn = Connection::open_with_flags(
            &receipt.backup_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        assert_eq!(
            conn.pragma_query_value(None, "quick_check", |r| r.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
        assert_eq!(read_model::revision(&conn).unwrap(), revision);
        parts_and_legacy(&conn)
    };
    let picked = selection(&outgoing, &["p-child", "p-anchor"]);
    preview(TransferDirection::ToShared, Some(&picked)).unwrap();
    let receipt = apply(&picked, TransferDirection::ToShared).unwrap();
    assert_eq!(receipt.imported, 2);
    assert_eq!(
        verified_backup(&receipt, outgoing.target_revision),
        prior_shared
    );
    assert_eq!(
        parts_and_legacy(&Connection::open(&live).unwrap()),
        prior_personal
    );
    let published = read_head(&folder).unwrap().unwrap();
    assert_eq!(published.number, head.number + 1);
    let observed = observer.sync().unwrap();
    assert_composed(&observer, &observed, 2, 190.);
    observer.execute(Some(&observed.workspace_token), Access::Read, |store| {
        let c = store.connect()?;
        let anchor: String = c.query_row(
            "SELECT anchor_id FROM report_source_diagnostic_links WHERE report_id='p-child'", [], |r| r.get(0),
        ).map_err(err)?;
        let (name, folder): (String, Option<String>) = c.query_row(
            "SELECT source_name,json_extract(CAST(json AS TEXT),'$.desktopFolder') FROM reports WHERE id='p-anchor'", [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).map_err(err)?;
        assert_eq!((anchor.as_str(), name.as_str(), folder), ("p-anchor", "source.xlsx", None));
        Ok(())
    }).unwrap();

    let incoming = preview(TransferDirection::ToPersonal, None).unwrap();
    let picked = selection(&incoming, &["legacy-day"]);
    preview(TransferDirection::ToPersonal, Some(&picked)).unwrap();
    let receipt = apply(&picked, TransferDirection::ToPersonal).unwrap();
    assert_eq!(receipt.imported, 1);
    assert_eq!(
        verified_backup(&receipt, incoming.target_revision),
        prior_personal
    );
    assert_eq!(read_head(&folder).unwrap(), Some(published));
    let personal = Connection::open(&live).unwrap();
    assert_eq!(legacy_amount(&personal), 50);
    assert_eq!(
        personal
            .query_row("SELECT count(*) FROM daily_report_parts", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(personal.query_row(
        "SELECT json_extract(CAST(json AS TEXT),'$.desktopFolder') FROM reports WHERE id='p-anchor'", [],
        |r| r.get::<_, String>(0),
    ).unwrap(), "unavailable-synthetic-folder");
    assert_eq!(fs::read(&legacy_backup).unwrap(), original_v4);
}

#[test]
fn manual_period_reimport_checks_consent_and_the_current_shared_head() {
    use crate::storage::{import_apply_tests, ImportConfirmation, ImportJob};
    use analiz_import_core::StageArea;

    let root = tempfile::tempdir().unwrap();
    let folder = directory_at(root.path(), "period-repeat");
    Checkout::open(&folder, &directory_at(root.path(), "seed"))
        .unwrap()
        .commit()
        .unwrap();
    activate_fixture(root.path(), &folder, read_head(&folder).unwrap().unwrap());
    let area = StageArea::open(root.path().join("stage")).unwrap();
    let source = root.path().join("weekly.xlsx");
    import_apply_tests::fixture(&source, 2);
    let runtime = Runtime::new(root.path().join("writer")).unwrap();
    let active = connect_runtime(&runtime, &folder);
    let token = Some(active.workspace_token.as_str());
    let apply = |allow, race| {
        let input = import_apply_tests::prepared(&area, &source, "week", "2024-01-01");
        runtime.execute(token, Access::ManualPeriodWrite, |store| {
            let preview = store.preview_import(&input)?;
            let result = store.apply_import(
                &input,
                &preview,
                ImportConfirmation {
                    replace_exact: allow,
                    ..Default::default()
                },
                &ImportJob::new(),
                |_| {},
            )?;
            if race {
                let peer = Runtime::new(root.path().join("peer")).unwrap();
                let status = connect_runtime(&peer, &folder);
                let other = &status.workspace_token;
                let sources = peer.parts_import_sources(other).unwrap();
                peer.rename_parts_source(other, status.generation.unwrap(), &sources[1].id, "Б-2")
                    .unwrap();
            }
            Ok(result)
        })
    };
    let first = apply(false, false).unwrap();
    let current = read_head(&folder).unwrap().unwrap();
    assert!(apply(false, false).unwrap_err().contains("explicit confirmation"));
    let repeat = apply(true, false).unwrap();
    assert_ne!(first.operation_id, repeat.operation_id);
    assert_eq!((repeat.reports, repeat.rows, repeat.replaced), (0, 0, 0));
    assert_eq!(repeat.revision, first.revision);
    assert_eq!(read_head(&folder).unwrap(), Some(current));

    // A competing writer advances the head while the identical input is checked.
    assert!(apply(true, true).unwrap_err().contains("обновилась"));
    assert_eq!(head(&folder).unwrap(), current.number + 1);
    assert!(!runtime.status().unwrap().pending);
    assert!(runtime.execute(token, Access::ManualPeriodWrite, |_| Ok(())).is_err());
}


#[test]
fn manual_week_and_month_extended_work_label_requires_compatible_peers() {
    use crate::storage::{import_apply_tests, ImportConfirmation, ImportJob};
    use analiz_import_core::StageArea;
    for kind in ["week", "month"] {
        let root = tempfile::tempdir().unwrap();
        let folder = directory_at(root.path(), "extended-label-period");
        Checkout::open(&folder, &directory_at(root.path(), "seed")).unwrap().commit().unwrap();
        activate_fixture(root.path(), &folder, read_head(&folder).unwrap().unwrap());
        let area = StageArea::open(root.path().join("stage")).unwrap();
        let source = root.path().join("period.xlsx");
        let work = "Датчики\n/МодельА/\nПерепроверить,";
        import_apply_tests::named_fixture(&source, 2, work);
        let runtime = Runtime::new(root.path().join("writer")).unwrap();
        let active = connect_runtime(&runtime, &folder);
        let token = Some(active.workspace_token.as_str());
        let before = read_head(&folder).unwrap();
        let apply = |allow| {
            let input = import_apply_tests::prepared(&area, &source, kind, "2024-01-01");
            assert!(input.period_work_requires_updated_clients());
            runtime.execute(token, Access::ManualPeriodWrite, |store| {
                let preview = store.preview_import(&input)?;
                assert!(preview.shared_period_requires_update(&input, false));
                store.apply_import(&input, &preview, ImportConfirmation {
                    replace_exact: true, accept_updated_clients: allow, ..Default::default()
                }, &ImportJob::new(), |_| {})
            })
        };
        assert!(apply(false).unwrap_err().contains("Preview 13"));
        assert_eq!(read_head(&folder).unwrap(), before);
        let applied = apply(true).unwrap();
        assert_eq!((applied.reports, applied.rows), (1, 2));
        let committed = read_head(&folder).unwrap();
        let repeat = apply(true).unwrap();
        assert_eq!((repeat.reports, repeat.rows, repeat.replaced), (0, 0, 0));
        assert_eq!(read_head(&folder).unwrap(), committed);
        let peer = Runtime::new(root.path().join("reader")).unwrap();
        let reader = connect_runtime(&peer, &folder);
        let names = peer.execute(Some(&reader.workspace_token), Access::Read, |store| {
            let db = store.connect()?;
            let mut stmt = db.prepare("SELECT json_extract(value,'$.work') FROM reports, json_each(CAST(reports.json AS TEXT),'$.rows') WHERE reports.period_start='2024-01-01'").map_err(err)?;
            let names = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
            Ok(names)
        }).unwrap();
        assert_eq!(names, [format!("{work} 3"), format!("{work} 4")]);
    }
}
