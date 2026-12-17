use super::*;

pub(super) fn startup_child_action(root: &Path, action: &str) {
    use shared_runtime::Access;

    if matches!(action, "ordinary-v6" | "ordinary-v6-clean" | "ordinary-v4") {
        assert_ordinary_start(root, action);
        process::exit(75);
    }
    if let Some(records) = action.strip_prefix("interrupt-ab-organization-rename:") {
        let (lease, _, runtime) = ordinary_runtime(root);
        let token = runtime.status().unwrap().workspace_token;
        let revision = runtime
            .execute(Some(&token), Access::Read, Storage::revision)
            .unwrap();
        let job = ManagementJob::new();
        job.on_record(records.parse().unwrap(), || process::exit(77));
        runtime
            .rename_organizations(
                &lease,
                Some(&token),
                revision,
                &[
                    "Дороги".into(),
                    "АВТО".into(),
                    "ТРАК".into(),
                    "ЦЕНТР".into(),
                ],
                &root.join("before-interrupted-rename.sqlite3"),
                &job,
            )
            .unwrap();
        panic!("interrupted organization rename did not reach the pre-commit record");
    }
    if action == "interrupt-preparation" {
        let (_lease, _, runtime) = ordinary_runtime(root);
        let status = runtime.status().unwrap();
        let token = Some(status.workspace_token.as_str());
        let bootstrap = runtime
            .execute(token, Access::Read, Storage::prepare_management_bootstrap)
            .unwrap();
        let headers = runtime
            .execute(token, Access::CachedIndex, |store| {
                store.index_unified_startup_page(
                    bootstrap.revision,
                    "day".into(),
                    None,
                    20,
                    &ManagementJob::new(),
                )
            })
            .unwrap();
        assert_eq!(headers.len(), 20);
        process::exit(76);
    }
}

fn v6_with_compound_day(root: &Path) {
    v6_with_compound_day_from(root, payload(100, "Исходное имя"));
}

fn v6_with_compound_day_from(root: &Path, legacy_data: Value) {
    save(root, legacy_data);
    // Ordinary v4 can prepare its indexes before the reviewed snapshot.
    let legacy = Storage::new(root.into()).unwrap();
    let revision = legacy.revision().unwrap();
    legacy
        .index_unified_startup_page(revision, "day".into(), None, 20, &ManagementJob::new())
        .unwrap();
    legacy.analysis_index_settings(revision).unwrap();
    drop(legacy);
    arm_from_live(root);
    let (lease, outcome) = startup(root).unwrap();
    assert!(matches!(outcome, Startup::PersonalReady(6)));
    assert!(!request_file(root).exists());
    let mut conn = Connection::open(root.join(LIVE)).unwrap();
    let source = |slot| {
        conn.query_row(
            "SELECT id FROM report_data_sources WHERE slot=?1",
            [slot],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
    };
    let (a, b) = (source(1), source(2));
    for (id, amount, count, file) in [(&a, 130., Some(15.), 1), (&b, 60., None, 2)] {
        let revision = read_model::revision(&conn).unwrap();
        let part = report_parts::DayPart {
            day: "2024-01-02",
            source_id: id,
            file_sha256: [file; 32],
            organizations: &["СМУ16"],
            rows: &[report_parts::PartRow {
                organization: "СМУ16",
                work: "Ремонт",
                count,
                amount: Some(amount),
            }],
        };
        let issues = (file == 2).then_some(r#"[{"reason":"Количество в B не указано"}]"#);
        assert_eq!(
            report_parts::apply_day_part_with_rows(
                &mut conn,
                revision,
                &part,
                false,
                issues,
                None,
                |visit| visit(part.rows[0])
            )
            .unwrap(),
            report_parts::PartChange::Published
        );
    }
    let (total, count): (f64, i64) = conn
        .query_row(
            "SELECT sum(amount),count(DISTINCT report_id) FROM report_rows WHERE report_id=(
            SELECT report_id FROM composed_report_days WHERE day='2024-01-02')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((total, count), (190., 1));
    drop(conn);
    drop(lease);
}

fn ordinary_runtime(
    root: &Path,
) -> (
    AppRestoreLock,
    Option<RestoreLaunchResult>,
    shared_runtime::Runtime,
) {
    let (lease, restored) = AppRestoreLock::acquire_for_startup(root).unwrap();
    let runtime =
        shared_runtime::Runtime::with_cache(root.to_owned(), root.join("shared-runtime")).unwrap();
    runtime.bind_personal_excel(&lease).unwrap();
    (lease, restored, runtime)
}

fn assert_ordinary_start(root: &Path, action: &str) {
    use shared_runtime::Access;

    let v6 = action != "ordinary-v4";
    let (_lease, restored, runtime) = ordinary_runtime(root);
    assert!(restored.is_none());
    assert!(AppRestoreLock::acquire(root).is_err());
    let status = runtime.status().unwrap();
    let token = Some(status.workspace_token.as_str());
    assert_eq!(status.mode, "personal");
    assert!(!status.report_parts);
    assert_eq!(status.auto_import_blocked, v6);
    assert_eq!(status.daily_source_filters, v6);
    assert_eq!(status.personal_excel, v6);
    assert!(
        status.diagnostic_personal_excel.is_none() && status.diagnostic_personal_switch.is_none()
    );
    assert!(!request_file(root).exists());
    let expected = payload(100, "Исходное имя");
    runtime
        .execute(token, Access::Read, |store| {
            let data = store.load()?;
            assert_eq!(data["reports"][0], expected["reports"][0]);
            assert_eq!(data["settings"], expected["settings"]);
            let conn = store.connect()?;
            assert_eq!(read_schema_version(&conn)?, if v6 { 6 } else { 4 });
            assert_eq!(conn.is_readonly("main").map_err(err)?, v6);
            Ok(())
        })
        .unwrap();
    let (_, indexed) = prepare_like_frontend(&runtime);
    if !v6 {
        return;
    }
    assert_eq!(indexed, usize::from(action == "ordinary-v6"));
    assert_eq!(
        personal_projection::writer_opens(),
        if action == "ordinary-v6" {
            [1, 0, 1]
        } else {
            [0; 3]
        }
    );

    runtime
        .execute(token, Access::CachedRead, |store| {
            let revision = store.revision()?;
            let conn = store.connect()?;
            let source = |slot| {
                conn.query_row(
                    "SELECT id FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |r| r.get::<_, String>(0),
                )
                .map_err(err)
            };
            for (id, amount) in [
                (Some(source(1)?), 130.),
                (Some(source(2)?), 60.),
                (None, 190.),
            ] {
                let request: analytics::DailySummaryRequest = serde_json::from_value(json!({
                    "revision":revision, "data":{"source_id":id}, "organizations":["СМУ16"],
                    "base":{"from":"2024-01-02","to":"2024-01-02"},
                    "current":{"from":"2024-01-01","to":"2024-01-01"}
                }))
                .map_err(err)?;
                let summary = store
                    .analysis_daily_summary(&request, &[], &[], None)
                    .map_err(err)?;
                assert_eq!(summary.base.total.amount, Some(amount));
                assert_eq!(summary.base.available_reports, 1);
                let legacy_amount = if request.data.source_id.is_none() {
                    Some(100.)
                } else {
                    None
                };
                assert_eq!(summary.current.total.amount, legacy_amount);
            }
            Ok(())
        })
        .unwrap();

    for operation in [Access::Write, Access::Local, Access::ManualPeriodWrite] {
        assert!(runtime
            .execute::<()>(token, operation, |_| panic!(
                "personal v6 must not dispatch writes"
            ))
            .unwrap_err()
            .contains("только для чтения"));
    }
    assert!(runtime
        .execute(token, Access::CachedIndex, |store| {
            store.set_folder(root.to_str().unwrap().into())
        })
        .is_err());
    assert!(runtime
        .execute(
            token,
            Access::Read,
            Storage::invalidate_import_previews_after_restore
        )
        .unwrap_err()
        .contains("только для чтения"));
}

const ARCHIVED_PERIODS: [(&str, &str, &str, &str, f64); 2] = [
    ("week", "old-week", "2024-01-08", "2024-01-14", 700.),
    ("month", "old-month", "2024-02-01", "2024-02-29", 2900.),
];

fn save_period_archives(root: &Path) {
    let mut data = payload(100, "Исходное имя");
    for (kind, id, start, end, amount) in ARCHIVED_PERIODS {
        data["reports"].as_array_mut().unwrap().push(json!({
            "id": id, "type": kind, "start": start, "end": end,
            "rows": [{"work": "Ремонт", "organization": "СМУ16", "count": 1, "amount": amount}],
        }));
    }
    save(root, data);
}

fn prepare_like_frontend(runtime: &shared_runtime::Runtime) -> (i64, usize) {
    use shared_runtime::Access;
    let status = runtime.status().unwrap();
    let token = Some(status.workspace_token.as_str());
    let bootstrap = runtime
        .execute(token, Access::Read, Storage::prepare_management_bootstrap)
        .unwrap();
    let mut processed = 0;
    for kind in ["day", "week", "month"] {
        processed += runtime
            .execute(token, Access::CachedIndex, |store| {
                store.index_unified_startup_type(
                    bootstrap.revision,
                    kind.into(),
                    &ManagementJob::new(),
                    |_| Ok(()),
                )
            })
            .unwrap();
    }
    runtime
        .execute(token, Access::CachedIndex, |store| {
            store.analysis_index_settings(bootstrap.revision)
        })
        .unwrap();
    (bootstrap.revision, processed)
}

fn protected_rows(path: &Path) -> impl PartialEq + std::fmt::Debug {
    use rusqlite::types::Value as SqlValue;
    let conn =
        Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let tables = [
        "SELECT * FROM reports ORDER BY id",
        "SELECT * FROM kv ORDER BY name",
        "SELECT * FROM storage_revision",
        "SELECT * FROM report_data_sources ORDER BY id",
        "SELECT * FROM composed_report_days ORDER BY day",
        "SELECT * FROM daily_report_parts ORDER BY day,source_id",
        "SELECT * FROM daily_report_part_organizations ORDER BY day,source_id,organization",
        "SELECT * FROM daily_report_part_rows ORDER BY day,source_id,row_no",
        "SELECT * FROM daily_report_part_quality ORDER BY day,source_id",
        "SELECT * FROM sqlite_schema ORDER BY name",
    ]
    .map(|sql| {
        let mut query = conn.prepare(sql).unwrap();
        let columns = query.column_count();
        query
            .query_map([], |row| {
                (0..columns)
                    .map(|i| row.get::<_, SqlValue>(i))
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    });
    (read_schema_version(&conn).unwrap(), tables)
}

#[path = "reopen/groups.rs"]
mod groups;
#[path = "reopen/periods.rs"]
mod periods;
#[path = "reopen/projection.rs"]
mod projection;
#[path = "reopen/startup.rs"]
mod startup;
#[path = "reopen/transactions.rs"]
mod transactions;
#[path = "reopen/workbooks.rs"]
mod workbooks;
