use super::*;

#[test]
fn personal_ab_organization_rename_rolls_back_both_parts_and_keeps_the_verified_backup() {
    use shared_runtime::Access;

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let mut original = payload(100, "АВТО");
    original["settings"]["catalog"] =
        json!([{"work":"Ремонт","organization":"СМУ16","extra":"keep"}]);
    v6_with_compound_day_from(&root, original.clone());
    let live = root.join(LIVE);
    let (lease, _, runtime) = ordinary_runtime(&root);
    let token = runtime.status().unwrap().workspace_token;
    let query = |conn: &Connection| {
        conn.query_row(
        "SELECT json_array(
          (SELECT CAST(json AS TEXT) FROM kv WHERE name='settings'),
          (SELECT json_group_array(json_array(id,CAST(json AS TEXT))) FROM (SELECT * FROM reports ORDER BY id)),
          (SELECT json_group_array(json_array(day,source_id,hex(file_sha256),hex(content_sha256)))
            FROM (SELECT * FROM daily_report_parts ORDER BY day,source_id)),
          (SELECT json_group_array(json_array(source_id,organization,work,count,amount))
            FROM (SELECT * FROM daily_report_part_rows ORDER BY day,source_id,row_no)),
          (SELECT json_group_array(json_array(source_id,issues))
            FROM (SELECT * FROM daily_report_part_quality ORDER BY day,source_id)))",
        [], |r| r.get::<_, String>(0)).map_err(err)
    };
    let (revision, baseline) = runtime
        .execute(Some(&token), Access::Read, |store| {
            Ok((store.revision()?, query(&store.connect()?)?))
        })
        .unwrap();
    let names = [
        "Дороги".into(),
        "АВТО".into(),
        "ТРАК".into(),
        "ЦЕНТР".into(),
    ];
    let reserve = root.join("before-organization-rename.sqlite3");
    let attempt = |token: &str, expected, backup: &Path| {
        runtime.rename_organizations(
            &lease,
            Some(token),
            expected,
            &names,
            backup,
            &ManagementJob::new(),
        )
    };
    assert!(attempt(&token, revision - 1, &reserve).is_err());
    assert!(attempt("obsolete", revision, &reserve).is_err());
    fs::write(request_file(&root), "test incomplete request").unwrap();
    assert!(attempt(&token, revision, &reserve)
        .unwrap_err()
        .contains("запрос восстановления"));
    fs::remove_file(request_file(&root)).unwrap();
    let pending = runtime
        .execute(Some(&token), Access::PersonalOnly, |store| {
            lease.review_smoke_personal_switch(store, "organization-pending", true)
        })
        .unwrap();
    lease.confirm_personal_switch(&pending).unwrap();
    assert!(attempt(&token, revision, &reserve)
        .unwrap_err()
        .contains("подтверждённое переключение"));
    assert!(lease.cancel_owned_personal_switch(&pending).unwrap());
    assert!(!reserve.exists());

    let fault = Connection::open(&live).unwrap();
    fault.execute_batch(
        "CREATE TRIGGER fail_second_part_hash BEFORE UPDATE OF content_sha256 ON daily_report_parts
         WHEN OLD.source_id=(SELECT max(id) FROM report_data_sources)
         BEGIN SELECT RAISE(ABORT,'synthetic fault after staging the renamed parts'); END;",
    ).unwrap();
    let failed_reserve = root.join("verified-before-fault.sqlite3");
    let error = attempt(&token, revision, &failed_reserve).unwrap_err();
    assert!(
        error.contains("synthetic fault after staging the renamed parts"),
        "{error}"
    );
    assert_eq!(query(&fault).unwrap(), baseline);
    assert_eq!(read_model::revision(&fault).unwrap(), revision);
    let rejected_bytes = fs::read(&failed_reserve).unwrap();
    fault
        .execute_batch("DROP TRIGGER fail_second_part_hash;")
        .unwrap();
    drop(fault);

    assert!(attempt(&token, revision, &failed_reserve)
        .unwrap_err()
        .contains("already exists"));
    assert_eq!(fs::read(&failed_reserve).unwrap(), rejected_bytes);
    let job = ManagementJob::new();
    let receipt = runtime
        .rename_organizations(&lease, Some(&token), revision, &names, &reserve, &job)
        .unwrap();
    let final_record = job.records_processed();
    assert!(final_record > 1);
    let reserve_bytes = fs::read(&reserve).unwrap();
    let reserve_conn =
        Connection::open_with_flags(&reserve, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        reserve_conn
            .query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    assert_eq!(query(&reserve_conn).unwrap(), baseline);
    assert_eq!(read_model::revision(&reserve_conn).unwrap(), revision);
    assert_eq!(fs::read(&failed_reserve).unwrap(), rejected_bytes);
    assert!(attempt(&token, revision, &failed_reserve).is_err());
    let after = runtime
        .execute(Some(&token), Access::Read, |store| {
            assert_eq!(store.revision()?, receipt.revision);
            query(&store.connect()?)
        })
        .unwrap();
    assert_ne!(after, baseline);
    drop(runtime);
    drop(lease);

    let (_lease, restored, runtime) = ordinary_runtime(&root);
    assert!(restored.is_none());
    let fresh = runtime.status().unwrap().workspace_token;
    runtime.execute(Some(&fresh), Access::Read, |store| {
        let c = store.connect()?;
        assert_eq!(store.revision()?, receipt.revision);
        assert_eq!(query(&c)?, after);
        let doc = store.load()?;
        assert_eq!(doc["settings"]["orgNames"][0], "Дороги");
        assert_eq!(doc["settings"]["catalog"][0], json!({"work":"Ремонт","organization":"Дороги","extra":"keep"}));
        let raw: (f64, f64, i64) = c.query_row(
            "SELECT sum(amount),sum(count),count(*)-count(count) FROM daily_report_part_rows WHERE organization='Дороги'",
            [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(err)?;
        assert_eq!(raw, (190., 15., 1));
        let before: i64 = c.query_row("SELECT COUNT(*) FROM report_rows WHERE organization='СМУ16'", [], |r| r.get(0)).map_err(err)?;
        assert_eq!(before, 0);
        let request = serde_json::from_value(json!({
            "revision":receipt.revision,"data":{},"organizations":["Дороги"],
            "base":{"from":"2024-01-01","to":"2024-01-01"},
            "current":{"from":"2024-01-02","to":"2024-01-02"}
        })).unwrap();
        let summary = store.analysis_daily_summary(&request, &[], &[], None).map_err(err)?;
        assert_eq!(summary.base.available_total.amount, Some(100.));
        assert_eq!((summary.current.available_total.amount,summary.current.available_total.count), (Some(190.),Some(15.)));
        Ok(())
    }).unwrap();
    assert_eq!(fs::read(&reserve).unwrap(), reserve_bytes);
    assert_eq!(fs::read(&failed_reserve).unwrap(), rejected_bytes);

    let interrupted = root.join("interrupted");
    v6_with_compound_day_from(&interrupted, original);
    let interrupted_live = interrupted.join(LIVE);
    let original_conn =
        Connection::open_with_flags(&interrupted_live, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let interrupted_baseline = query(&original_conn).unwrap();
    let interrupted_revision = read_model::revision(&original_conn).unwrap();
    drop(original_conn);
    run_child(
        &interrupted,
        &format!("interrupt-ab-organization-rename:{final_record}"),
        77,
    );
    let backup = interrupted.join("before-interrupted-rename.sqlite3");
    let backup_bytes = fs::read(&backup).unwrap();
    let (_lease, restored, reopened) = ordinary_runtime(&interrupted);
    assert!(restored.is_none());
    let state = reopened.status().unwrap();
    assert!(state.personal_excel);
    reopened
        .execute(Some(&state.workspace_token), Access::Read, |store| {
            assert_eq!(store.revision()?, interrupted_revision);
            assert_eq!(query(&store.connect()?)?, interrupted_baseline);
            Ok(())
        })
        .unwrap();
    let backup_conn =
        Connection::open_with_flags(&backup, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        backup_conn
            .query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    assert_eq!(query(&backup_conn).unwrap(), interrupted_baseline);
    assert_eq!(
        read_model::revision(&backup_conn).unwrap(),
        interrupted_revision
    );
    assert_eq!(fs::read(&backup).unwrap(), backup_bytes);
}

#[test]
fn ordinary_personal_metrics_preserve_parts_and_require_the_reviewed_context() {
    use shared_runtime::Access;

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    v6_with_compound_day(root);
    let (lease, _, runtime) = ordinary_runtime(root);
    let workspace = runtime.status().unwrap().workspace_token;
    let token = Some(workspace.as_str());
    let before = protected_rows(&root.join(LIVE));
    let json_path = root.join("metric.json");
    let document = |hours| {
        json!({
            "kind":"labor", "id":"ordinary-personal", "start":"2024-01-08", "end":"2024-01-08",
            "sourceName":"fixture.xlsx",
            "rows":[{"organization":"СМУ16","dimension":"Ремонт","values":{"hours":hours,"units":3}}]
        })
    };
    fs::write(&json_path, document(2).to_string()).unwrap();
    let json = MetricImport::Json {
        source: json_path.to_str().unwrap(),
    };
    let workbook = root.join("metric.xlsx");
    crate::storage::metric_xlsx::tests::book(&workbook, "Часы", "8", false);
    let xlsx = MetricImport::Xlsx {
        source: workbook.to_str().unwrap(),
        profile: "labor_simple",
        start: "2024-01-09",
        end: "2024-01-09",
    };
    let reviewed = runtime.preview_metric_import(token, json).unwrap();
    assert_eq!(reviewed.values["hours"], Some(2.));
    assert!(runtime
        .apply_workspace_metric_import(
            &lease,
            Some("another-profile"),
            json,
            &reviewed.review_token
        )
        .is_err());
    fs::write(&json_path, document(5).to_string()).unwrap();
    assert!(runtime
        .apply_workspace_metric_import(&lease, token, json, &reviewed.review_token)
        .is_err());
    fs::write(&json_path, document(2).to_string()).unwrap();
    let old_xlsx = runtime.preview_metric_import(token, xlsx).unwrap();
    assert_eq!(
        runtime
            .apply_workspace_metric_import(&lease, token, json, &reviewed.review_token)
            .unwrap()
            .row_count,
        1
    );
    assert!(runtime
        .apply_workspace_metric_import(&lease, token, xlsx, &old_xlsx.review_token)
        .is_err());
    let fresh = runtime.preview_metric_import(token, xlsx).unwrap();
    assert_eq!(
        runtime
            .apply_workspace_metric_import(&lease, token, xlsx, &fresh.review_token)
            .unwrap()
            .row_count,
        2
    );
    assert!(runtime.preview_metric_import(token, json).is_err());
    assert!(runtime
        .apply_workspace_metric_import(&lease, token, json, &reviewed.review_token)
        .is_err());
    runtime
        .execute(token, Access::Read, |store| {
            let summary = store.metric_summary("labor", "2024-01-08", "2024-01-09")?;
            assert_eq!(summary.report_count, 2);
            assert_eq!(summary.values["hours"], Some(14.));
            Ok(())
        })
        .unwrap();
    assert_eq!(protected_rows(&root.join(LIVE)), before);
    drop(runtime);
    drop(lease);
    let (_lease, _, runtime) = ordinary_runtime(root);
    let workspace = runtime.status().unwrap().workspace_token;
    assert_eq!(
        runtime
            .execute(Some(&workspace), Access::Read, |store| {
                store.metric_summary("labor", "2024-01-08", "2024-01-09")
            })
            .unwrap()
            .report_count,
        2
    );
    runtime.execute(Some(&workspace), Access::Read, |store| {
        let conn = store.connect()?;
        let parts = conn.query_row(
            "SELECT sum(amount),sum(count),count(*),count(count) FROM daily_report_part_rows",
            [], |row| Ok((row.get::<_,f64>(0)?,row.get::<_,f64>(1)?,row.get::<_,i64>(2)?,row.get::<_,i64>(3)?)),
        ).map_err(err)?;
        assert_eq!(parts, (190., 15., 2, 1));
        Ok(())
    }).unwrap();
}

#[test]
fn ordinary_personal_delete_is_atomic_and_rejects_an_ambiguous_composed_selection() {
    use shared_runtime::Access;

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    v6_with_compound_day(root);
    let live = root.join(LIVE);
    let mut conn = Connection::open(&live).unwrap();
    let b: String = conn
        .query_row(
            "SELECT id FROM report_data_sources WHERE slot=2",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let revision = read_model::revision(&conn).unwrap();
    report_parts::apply_day_part(
        &mut conn,
        revision,
        &report_parts::DayPart {
            day: "2024-01-03",
            source_id: &b,
            file_sha256: [3; 32],
            organizations: &["СМУ16"],
            rows: &[report_parts::PartRow {
                organization: "СМУ16",
                work: "Ремонт",
                count: None,
                amount: Some(40.),
            }],
        },
        false,
    )
    .unwrap();
    drop(conn);
    let (lease, _, runtime) = ordinary_runtime(root);
    let (revision, _) = prepare_like_frontend(&runtime);
    let workspace = runtime.status().unwrap().workspace_token;
    let token = Some(workspace.as_str());
    let day = runtime
        .execute(token, Access::Read, |store| {
            store
                .connect()?
                .query_row(
                    "SELECT report_id FROM composed_report_days WHERE day='2024-01-02'",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .map_err(err)
        })
        .unwrap();
    let scope = UnifiedReportDeletion::Selected {
        ids: vec![day.clone()],
    };
    let period = UnifiedReportDeletion::Period {
        from: "2024-01-01".into(),
        to: "2024-01-02".into(),
    };
    let count = |scope| {
        runtime.execute(token, Access::Read, |store| {
            store.unified_report_deletion_count(revision, scope)
        })
    };
    assert_eq!(count(&scope).unwrap(), 1);
    assert!(count(&period).unwrap_err().contains("Составной день"));
    let before = protected_rows(&live);
    assert!(runtime
        .delete_workspace_report(
            &lease,
            Some("another-profile"),
            revision,
            day.clone(),
            &ManagementJob::new()
        )
        .is_err());
    assert!(runtime
        .delete_workspace_report(
            &lease,
            token,
            revision - 1,
            day.clone(),
            &ManagementJob::new()
        )
        .is_err());
    assert!(runtime
        .delete_workspace_reports(&lease, token, revision, &period, 2, &ManagementJob::new())
        .is_err());
    let conn = Connection::open(&live).unwrap();
    conn.execute_batch("CREATE TRIGGER fixture_fail_delete BEFORE DELETE ON reports BEGIN SELECT RAISE(ABORT, 'fixture'); END;").unwrap();
    assert!(runtime
        .delete_workspace_report(&lease, token, revision, day.clone(), &ManagementJob::new())
        .is_err());
    conn.execute_batch("DROP TRIGGER fixture_fail_delete;")
        .unwrap();
    drop(conn);
    assert_eq!(protected_rows(&live), before);

    let cancelled = ManagementJob::new();
    cancelled.cancel();
    assert!(runtime
        .delete_workspace_report(&lease, token, revision, day.clone(), &cancelled)
        .is_err());
    assert_eq!(protected_rows(&live), before);

    let receipt = runtime
        .delete_workspace_report(&lease, token, revision, day.clone(), &ManagementJob::new())
        .unwrap();
    assert_eq!(receipt.deleted, 1);
    assert!(receipt.revision > revision);
    drop(runtime);
    drop(lease);
    let (_lease, _, runtime) = ordinary_runtime(root);
    let workspace = runtime.status().unwrap().workspace_token;
    runtime.execute(Some(&workspace), Access::Read, |store| {
        let conn = store.connect()?;
        for table in ["composed_report_days", "daily_report_parts", "daily_report_part_rows",
            "daily_report_part_organizations", "daily_report_part_quality"] {
            let count: i64 = conn.query_row(&format!("SELECT count(*) FROM {table} WHERE day='2024-01-02'"), [], |row| row.get(0)).map_err(err)?;
            assert_eq!(count, 0, "{table}");
        }
        for table in ["report_rows", "management_report_meta", "report_source_ownership"] {
            let count: i64 = conn.query_row(&format!("SELECT count(*) FROM {table} WHERE report_id=?1"), [&day], |row| row.get(0)).map_err(err)?;
            assert_eq!(count, 0, "{table}");
        }
        let unaffected_part = conn.query_row(
            "SELECT amount,count FROM daily_report_part_rows WHERE day='2024-01-03' AND source_id=?1",
            [&b], |row| Ok((row.get::<_, f64>(0)?, row.get::<_, Option<f64>>(1)?)),
        ).map_err(err)?;
        assert_eq!(unaffected_part, (40., None));
        let data = store.load()?;
        assert_eq!(data["reports"].as_array().unwrap().len(), 2);
        assert!(data["reports"].as_array().unwrap().contains(&payload(100, "Исходное имя")["reports"][0]));
        let sources: i64 = conn.query_row("SELECT count(*) FROM report_data_sources", [], |row| row.get(0)).map_err(err)?;
        assert_eq!(sources, 2);
        Ok(())
    }).unwrap();
}

#[test]
fn ordinary_personal_clear_reports_removes_only_selected_profiles_reports_atomically() {
    use shared_runtime::Access;

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut original = payload(100, "Исходное имя");
    original["settings"]["groups"] = json!([{"id":"group","name":"Группа","works":["Ремонт"]}]);
    original["settings"]["catalog"] = json!([{"work":"Справочная работа","organization":"СМУ16"}]);
    v6_with_compound_day_from(root, original.clone());
    let other = tempfile::tempdir().unwrap();
    save(other.path(), original.clone());
    let other_bytes = fs::read(other.path().join(LIVE)).unwrap();
    let archived_v4 = fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(RETAINED_PREFIX)
        })
        .unwrap();
    let archive_bytes = fs::read(&archived_v4).unwrap();
    let (lease, _, runtime) = ordinary_runtime(root);
    let workspace = runtime.status().unwrap().workspace_token;
    let token = Some(workspace.as_str());
    let source = root.join("metric.json");
    let bytes = json!({
        "kind":"labor","id":"kept","start":"2024-01-01","end":"2024-01-01","sourceName":"fixture.xlsx",
        "rows":[{"organization":"СМУ16","dimension":"Ремонт","values":{"hours":8,"units":3}}]
    });
    fs::write(&source, bytes.to_string()).unwrap();
    let metric = MetricImport::Json {
        source: source.to_str().unwrap(),
    };
    let reviewed = runtime.preview_metric_import(token, metric).unwrap();
    runtime
        .apply_workspace_metric_import(&lease, token, metric, &reviewed.review_token)
        .unwrap();

    let rev = runtime
        .execute(token, Access::Read, Storage::revision)
        .unwrap();
    let live = root.join(LIVE);
    let before = protected_rows(&live);
    assert!(runtime
        .clear_workspace_reports(&lease, Some("foreign"), rev, &ManagementJob::new())
        .is_err());
    assert!(runtime
        .clear_workspace_reports(&lease, token, rev - 1, &ManagementJob::new())
        .is_err());
    let other_lease = AppRestoreLock::acquire(other.path()).unwrap();
    assert!(runtime
        .clear_workspace_reports(&other_lease, token, rev, &ManagementJob::new())
        .is_err());
    let pending = runtime
        .execute(token, Access::PersonalOnly, |store| {
            lease.review_smoke_personal_switch(store, "before-clear", true)
        })
        .unwrap();
    lease.confirm_personal_switch(&pending).unwrap();
    assert!(runtime
        .clear_workspace_reports(&lease, token, rev, &ManagementJob::new())
        .is_err());
    assert!(lease.cancel_owned_personal_switch(&pending).unwrap());

    let conn = Connection::open(&live).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(runtime
        .clear_workspace_reports(&lease, token, rev, &ManagementJob::new())
        .is_err());
    conn.execute_batch(
        "ROLLBACK;
        CREATE TRIGGER fixture_failed_clear BEFORE DELETE ON reports
        BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
    )
    .unwrap();
    assert!(runtime
        .clear_workspace_reports(&lease, token, rev, &ManagementJob::new())
        .is_err());
    conn.execute_batch("DROP TRIGGER fixture_failed_clear")
        .unwrap();
    drop(conn);
    let cancelled = ManagementJob::new();
    cancelled.cancel();
    assert!(runtime
        .clear_workspace_reports(&lease, token, rev, &cancelled)
        .is_err());
    assert_eq!(protected_rows(&live), before);
    let receipt = runtime
        .clear_workspace_reports(&lease, token, rev, &ManagementJob::new())
        .unwrap();
    assert_eq!(receipt.deleted, 2);
    assert!(receipt.revision > rev);
    drop(runtime);
    drop(lease);

    let (_lease, _, runtime) = ordinary_runtime(root);
    let workspace = runtime.status().unwrap().workspace_token;
    runtime
        .execute(Some(&workspace), Access::Read, |store| {
            let doc = store.load()?;
            assert_eq!(doc["reports"], json!([]));
            assert_eq!(doc["settings"], original["settings"]);
            let conn = store.connect()?;
            for table in [
                "composed_report_days",
                "daily_report_parts",
                "daily_report_part_rows",
                "daily_report_part_organizations",
                "daily_report_part_quality",
                "report_rows",
                "management_report_meta",
                "report_source_diagnostic_links",
                "report_source_ownership",
            ] {
                let count: i64 = conn
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                        row.get(0)
                    })
                    .map_err(err)?;
                assert_eq!(count, 0, "{table}");
            }
            let sources: i64 = conn
                .query_row("SELECT count(*) FROM report_data_sources", [], |row| {
                    row.get(0)
                })
                .map_err(err)?;
            assert_eq!(sources, 2);
            assert_eq!(
                store
                    .metric_summary("labor", "2024-01-01", "2024-01-01")?
                    .values["hours"],
                Some(8.)
            );
            Ok(())
        })
        .unwrap();
    assert_eq!(fs::read(archived_v4).unwrap(), archive_bytes);
    assert_eq!(fs::read(other.path().join(LIVE)).unwrap(), other_bytes);
    assert_eq!(fs::read_to_string(source).unwrap(), bytes.to_string());
}
