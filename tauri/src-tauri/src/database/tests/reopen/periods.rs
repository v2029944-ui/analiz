use super::*;
use crate::storage::PeriodApproval;

#[test]
fn personal_v6_keeps_period_archives_out_of_daily_summary() {
    use crate::storage::ManagementReportFilter;
    use shared_runtime::Access;

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    save_period_archives(root);
    arm_from_live(root);
    let (lease, outcome) = startup(root).unwrap();
    assert!(matches!(outcome, Startup::PersonalReady(6)));
    drop(lease);

    let live = root.join(LIVE);
    let protected = protected_rows(&live);
    for _ in 0..2 {
        let (_lease, _, runtime) = ordinary_runtime(root);
        let (revision, _) = prepare_like_frontend(&runtime);
        let bytes = fs::read(&live).unwrap();
        let status = runtime.status().unwrap();
        let token = Some(status.workspace_token.as_str());
        runtime
            .execute(token, Access::Read, |store| {
                for (kind, id, start, end, amount) in ARCHIVED_PERIODS {
                    let filter = ManagementReportFilter {
                        report_type: Some(kind.into()),
                        ..ManagementReportFilter::default()
                    };
                    let archive = store.management_report_page(revision, &filter, None, 20)?;
                    assert_eq!(archive.len(), 1);
                    let header = &archive[0];
                    assert_eq!(
                        (header.id.as_str(), header.report_type.as_str()),
                        (id, kind)
                    );
                    assert_eq!((header.start.as_str(), header.end.as_str()), (start, end));
                    assert_eq!(header.amount, Some(amount));
                    let details = store.management_report_rows_window(revision, id, 0, 20)?;
                    assert_eq!(details.total_rows, 1);
                    assert_eq!(details.rows[0].amount, Some(amount));

                    let request: analytics::DailySummaryRequest = serde_json::from_value(json!({
                        "revision": revision, "data": {}, "organizations": ["СМУ16"],
                        "base": {"from": "2024-01-01", "to": "2024-01-01"},
                        "current": {"from": start, "to": end},
                    }))
                    .map_err(err)?;
                    let summary = store
                        .analysis_daily_summary(&request, &[], &[], None)
                        .map_err(err)?;
                    assert_eq!(
                        (summary.base.available_reports, summary.base.total.amount),
                        (1, Some(100.))
                    );
                    assert_eq!(
                        (
                            summary.current.available_reports,
                            summary.current.total.amount
                        ),
                        (0, None)
                    );
                }
                Ok(())
            })
            .unwrap();
        assert!(
            fs::read(&live).unwrap() == bytes,
            "archive reads changed reports.sqlite3"
        );
        assert_eq!(protected_rows(&live), protected);
    }
}

#[test]
fn personal_v6_period_workbook_preview_is_read_only_and_pinned_to_workspace() {
    use crate::storage::{import_apply_tests, import_wide_apply_tests};
    use analiz_import_core::{ImportMode, Limits, StageArea, WideOptions};
    use shared_runtime::Access;
    use std::sync::{atomic::AtomicBool, Arc};

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    save_period_archives(root);
    let scratch = tempfile::tempdir_in(root).unwrap();
    let area = StageArea::open(scratch.path().to_owned()).unwrap();
    let triple = root.join("triple.xlsx");
    import_apply_tests::fixture(&triple, 1);

    let legacy = Storage::new(root.into()).unwrap();
    let archived_revision = legacy.revision().unwrap();
    let triple_week = import_apply_tests::prepared(&area, &triple, "week", "2024-01-08");
    assert_eq!(
        legacy
            .preview_import(&triple_week)
            .unwrap()
            .counts()
            .replacements,
        1
    );
    assert!(legacy.preview_personal_period_import(&triple_week).is_err());
    drop(legacy);

    arm_from_live(root);
    let (lease, outcome) = startup(root).unwrap();
    assert!(matches!(outcome, Startup::PersonalReady(6)));
    drop(lease);
    let (_lease, _, runtime) = ordinary_runtime(root);
    let status = runtime.status().unwrap();
    let token = Some(status.workspace_token.as_str());
    let live = root.join(LIVE);
    let bytes = fs::read(&live).unwrap();
    let protected = protected_rows(&live);
    runtime
        .execute(token, Access::PersonalOnly, |store| {
            assert!(store.connect()?.is_readonly("main").map_err(err)?);
            assert!(store
                .preview_import(&triple_week)
                .err()
                .unwrap()
                .contains("только для чтения"));

            let cancel = Arc::new(AtomicBool::new(false));
            let pair = root.join("pairs.xlsx");
            for (kind, _, start, end, _) in ARCHIVED_PERIODS {
                let classic = import_apply_tests::prepared(&area, &triple, kind, start);
                import_wide_apply_tests::fixture_at(&pair, 1, false, false, false, start, "Работа");
                let mut stage = area
                    .ingest(&pair, Limits::default(), &cancel, |_| {})
                    .map_err(err)?;
                stage
                    .convert_wide(
                        &WideOptions {
                            kind: kind.into(),
                            ..WideOptions::default()
                        },
                        cancel.clone(),
                        |_| {},
                    )
                    .map_err(err)?;
                let wide = stage.prepare(&cancel, |_| {}).map_err(err)?;
                for book in [&classic, &wide] {
                    let head = book.next_report(0).map_err(err)?.unwrap();
                    assert_eq!(
                        (head.kind.as_str(), head.start.as_str(), head.end.as_str()),
                        (kind, start, end)
                    );
                    assert!(head.rows > 0);
                    let review = store.preview_personal_period_import(book)?;
                    assert_eq!(review.revision(), archived_revision);
                    assert_eq!(review.counts().replacements, 1);
                    assert_eq!(review.counts().new_reports, 0);
                }
            }
            let day = import_apply_tests::prepared(&area, &triple, "day", "2024-01-01");
            assert!(store
                .preview_personal_period_import(&day)
                .err()
                .unwrap()
                .contains("только недельных"));
            let mut stage = area
                .ingest(&triple, Limits::default(), &cancel, |_| {})
                .map_err(err)?;
            stage
                .convert_legacy(
                    &analiz_import_core::LegacyOptions {
                        kind: "week".into(),
                        start: "2024-01-08".into(),
                        sheet: "xl/worksheets/sheet1.xml".into(),
                        organizations: WideOptions::default().organizations,
                        period_dates: None,
                        mappings: Some(vec![analiz_import_core::TripleMapping {
                            header_row: 1,
                            work_col: 1,
                            count_col: 2,
                            amount_col: 3,
                        }]),
                    },
                    &cancel,
                    |_| {},
                )
                .map_err(err)?;
            let folder = stage
                .prepare_with_mode(ImportMode::Folder, &cancel, |_| {})
                .map_err(err)?;
            assert!(store.preview_personal_period_import(&folder).is_err());
            Ok(())
        })
        .unwrap();

    for access in [Access::Write, Access::ManualPeriodWrite, Access::Local] {
        let error = runtime
            .execute::<()>(token, access, |_| panic!("personal write was dispatched"))
            .unwrap_err();
        assert!(error.contains("только для чтения"));
    }
    let updated = runtime.disconnect(token).unwrap();
    assert_ne!(updated.workspace_token, status.workspace_token);
    let error = runtime
        .execute::<()>(token, Access::PersonalOnly, |_| {
            panic!("stale preview was dispatched")
        })
        .unwrap_err();
    assert!(error.contains("Выбранная база изменилась"));
    assert!(
        fs::read(&live).unwrap() == bytes,
        "preview changed reports.sqlite3"
    );
    assert_eq!(protected_rows(&live), protected);
}

#[test]
fn personal_v6_adds_single_periods_under_the_existing_install_and_restore_lock() {
    use crate::storage::{
        import_apply_tests, import_wide_apply_tests, ImportConfirmation, ImportJob,
        ManagementReportFilter,
    };
    use analiz_import_core::{Limits, StageArea, WideOptions};
    use shared_runtime::Access;
    use std::sync::{atomic::AtomicBool, Arc};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    save_period_archives(root);
    arm_from_live(root);
    let (lease, outcome) = startup(root).unwrap();
    assert!(matches!(outcome, Startup::PersonalReady(6)));
    let live = root.join(LIVE);
    {
        let mut conn = Connection::open(&live).unwrap();
        for (slot, amount, issues) in [
            (1, 130., None),
            (2, 60., Some(r#"[{"reason":"Замечание B"}]"#)),
        ] {
            let id: String = conn
                .query_row(
                    "SELECT id FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |row| row.get(0),
                )
                .unwrap();
            let row = report_parts::PartRow {
                organization: "СМУ16",
                work: "Ремонт",
                count: Some(1.),
                amount: Some(amount),
            };
            let part = report_parts::DayPart {
                day: "2024-01-02",
                source_id: &id,
                file_sha256: [slot; 32],
                organizations: &["СМУ16"],
                rows: &[row],
            };
            let revision = read_model::revision(&conn).unwrap();
            report_parts::apply_day_part_with_rows(
                &mut conn,
                revision,
                &part,
                false,
                issues,
                None,
                |visit| visit(row),
            )
            .unwrap();
        }
    }
    let protected = || {
        let conn =
            Connection::open_with_flags(&live, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        [
            "SELECT json_group_array(hex(json)) FROM (SELECT json FROM reports WHERE period_start<'2024-03-01' ORDER BY id)",
            "SELECT json_group_array(json_array(day,source_id,work,count,amount)) FROM (
                SELECT * FROM daily_report_part_rows ORDER BY day,source_id,row_no)",
            "SELECT json_group_array(json_array(day,source_id,json(issues))) FROM (
                SELECT * FROM daily_report_part_quality ORDER BY day,source_id)",
        ].map(|sql| conn.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap())
    };
    let original = protected();
    assert!(original[2].contains("Замечание B"));

    let runtime =
        shared_runtime::Runtime::with_cache(root.to_owned(), root.join("shared-runtime")).unwrap();
    prepare_like_frontend(&runtime);
    let status = runtime.status().unwrap();
    let token = Some(status.workspace_token.as_str());
    let workbook = root.join("periods.xlsx");
    import_apply_tests::fixture(&workbook, 1);
    let area = StageArea::open(root.join("period-stage")).unwrap();

    assert!(runtime
        .execute::<()>(
            Some("stale-profile-token"),
            Access::PersonalOnly,
            |_| panic!("stale workspace entered Apply")
        )
        .unwrap_err()
        .contains("Выбранная база изменилась"));
    runtime
        .execute(token, Access::PersonalOnly, |store| {
            let week = import_apply_tests::prepared(&area, &workbook, "week", "2024-03-04");
            let preview = store.preview_personal_period_import(&week)?;
            let older_month = import_apply_tests::prepared(&area, &workbook, "month", "2024-04-01");
            let older_month_preview = store.preview_personal_period_import(&older_month)?;
            let refused = ImportJob::new();
            let key = "1".repeat(64);
            let base = store.revision()?;
            let flags = ImportConfirmation::default();
            let week_approval = |reviewed| PeriodApproval {
                preview: &preview,
                reviewed,
                receipt_key: &key,
                confirmation: flags,
            };
            let apply = |job: &ImportJob| {
                lease.apply_personal_period_import(
                    store,
                    &week,
                    week_approval(true),
                    job,
                    |_| {},
                    || Ok(()),
                )
            };
            lease.install_update(|| {
                assert!(apply(&refused)
                    .unwrap_err()
                    .contains("установки обновления"));
                Ok(())
            })?;
            // A candidate or activation marker prevents a period write too.
            let pending = request_file(root);
            fs::write(&pending, "invalid pending fixture").map_err(err)?;
            let result = apply(&ImportJob::new());
            fs::remove_file(&pending).map_err(err)?;
            assert!(result.unwrap_err().contains("запрос восстановления"));
            let cancelled = ImportJob::new();
            assert!(lease
                .apply_personal_period_import(
                    store,
                    &week,
                    week_approval(true),
                    &cancelled,
                    |_| {},
                    || {
                        assert!(cancelled.cancel());
                        Ok(())
                    }
                )
                .unwrap_err()
                .contains("cancelled"));
            assert_eq!(store.revision()?, base);
            let original_xlsx = fs::read(&workbook).map_err(err)?;
            fs::write(&workbook, "changed fixture workbook").map_err(err)?;
            let changed = apply(&ImportJob::new());
            fs::write(&workbook, original_xlsx).map_err(err)?;
            assert!(changed.unwrap_err().contains("source changed"));
            assert_eq!(store.revision()?, base);

            assert!(lease
                .apply_personal_period_import(
                    store,
                    &week,
                    week_approval(false),
                    &ImportJob::new(),
                    |_| {},
                    || Ok(())
                )
                .unwrap_err()
                .contains("ревизия"));
            let job = ImportJob::new();
            let receipt = lease.apply_personal_period_import(
                store,
                &week,
                week_approval(true),
                &job,
                |_| {},
                || {
                    assert!(lease
                        .install_update::<()>(|| panic!(
                            "installer acquired the active period transaction"
                        ))
                        .unwrap_err()
                        .contains("установки обновления"));
                    Ok(())
                },
            )?;
            assert!(!job.cancel());
            assert_eq!((receipt.reports, receipt.rows, receipt.replaced), (1, 1, 0));
            let latest = store.revision()?;
            assert!(lease
                .apply_personal_period_import(
                    store,
                    &older_month,
                    PeriodApproval {
                        preview: &older_month_preview,
                        reviewed: true,
                        receipt_key: &"5".repeat(64),
                        confirmation: flags
                    },
                    &ImportJob::new(),
                    |_| {},
                    || Ok(())
                )
                .unwrap_err()
                .to_lowercase()
                .contains("revision"));
            assert_eq!(store.revision()?, latest);
            let restaged = import_apply_tests::prepared(&area, &workbook, "week", "2024-03-04");
            assert_ne!(restaged.operation_id(), week.operation_id());
            let repeated = store.preview_personal_period_import(&restaged)?;
            assert_eq!(repeated.counts().replacements, 1);
            assert_eq!(
                lease.apply_personal_period_import(
                    store,
                    &restaged,
                    PeriodApproval {
                        preview: &repeated,
                        reviewed: false,
                        receipt_key: &key,
                        confirmation: flags
                    },
                    &ImportJob::new(),
                    |_| {},
                    || Ok(())
                )?,
                receipt
            );
            assert_eq!(store.revision()?, latest);
            assert!(lease
                .apply_personal_period_import(
                    store,
                    &restaged,
                    PeriodApproval {
                        preview: &repeated,
                        reviewed: true,
                        receipt_key: &"2".repeat(64),
                        confirmation: flags
                    },
                    &ImportJob::new(),
                    |_| {},
                    || Ok(())
                )
                .unwrap_err()
                .contains("Exact-period replacement"));

            let pair = root.join("month.xlsx");
            import_wide_apply_tests::fixture_at(
                &pair,
                1,
                false,
                false,
                true,
                "2024-04-01",
                "Работа",
            );
            let cancel = Arc::new(AtomicBool::new(false));
            let mut stage = area
                .ingest(&pair, Limits::default(), &cancel, |_| {})
                .map_err(err)?;
            stage
                .convert_wide(
                    &WideOptions {
                        kind: "month".into(),
                        ..Default::default()
                    },
                    cancel.clone(),
                    |_| {},
                )
                .map_err(err)?;
            let month = stage.prepare(&cancel, |_| {}).map_err(err)?;
            let month_preview = store.preview_personal_period_import(&month)?;
            assert!(month_preview.quality().requires_acknowledgment());
            let before_month = store.revision()?;
            assert!(lease
                .apply_personal_period_import(
                    store,
                    &month,
                    PeriodApproval {
                        preview: &month_preview,
                        reviewed: true,
                        receipt_key: &"3".repeat(64),
                        confirmation: flags
                    },
                    &ImportJob::new(),
                    |_| {},
                    || Ok(())
                )
                .unwrap_err()
                .contains("acknowledgment"));
            assert_eq!(store.revision()?, before_month);
            assert_eq!(
                lease
                    .apply_personal_period_import(
                        store,
                        &month,
                        PeriodApproval {
                            preview: &month_preview,
                            reviewed: true,
                            receipt_key: &"3".repeat(64),
                            confirmation: ImportConfirmation {
                                accept_quality: true,
                                ..flags
                            }
                        },
                        &ImportJob::new(),
                        |_| {},
                        || Ok(())
                    )?
                    .reports,
                1
            );
            let day = import_apply_tests::prepared(&area, &workbook, "day", "2024-03-04");
            assert!(lease
                .apply_personal_period_import(
                    store,
                    &day,
                    PeriodApproval {
                        preview: &month_preview,
                        reviewed: true,
                        receipt_key: &"4".repeat(64),
                        confirmation: flags
                    },
                    &ImportJob::new(),
                    |_| {},
                    || Ok(())
                )
                .unwrap_err()
                .contains("только недельные и месячные"));
            Ok(())
        })
        .unwrap();
    assert_eq!(protected(), original);
    drop(runtime);
    drop(lease);

    let (_lease, _, runtime) = ordinary_runtime(root);
    let (revision, _) = prepare_like_frontend(&runtime);
    let status = runtime.status().unwrap();
    let token = Some(status.workspace_token.as_str());
    runtime
        .execute_cached_read(token, None, |store| {
            for (kind, start, end) in [
                ("week", "2024-03-04", "2024-03-10"),
                ("month", "2024-04-01", "2024-04-30"),
            ] {
                let archive = store.management_report_page(
                    revision,
                    &ManagementReportFilter {
                        report_type: Some(kind.into()),
                        from: Some(start.into()),
                        to: Some(end.into()),
                        ..Default::default()
                    },
                    None,
                    20,
                )?;
                assert_eq!(archive.len(), 1);
                assert_eq!(archive[0].amount, Some(2.));
                if kind == "month" {
                    assert!(archive[0].warnings > 0);
                }
                let query: analytics::DailySummaryRequest = serde_json::from_value(json!({
                "revision":revision, "data":{}, "organizations":["СМУ16"],
                "base":{"from":"2024-01-02","to":"2024-01-02"}, "current":{"from":start,"to":end}
            })).unwrap();
                let result = store.analysis_daily_summary(&query, &[], &[], None)?;
                assert_eq!(result.base.available_total.amount, Some(190.));
                assert_eq!(
                    (
                        result.current.available_reports,
                        result.current.available_total.amount
                    ),
                    (0, None)
                );
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(protected(), original);
}
