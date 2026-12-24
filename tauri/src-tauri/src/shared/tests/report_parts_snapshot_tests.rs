use super::*;
use crate::storage::shared_folder::{retention, Publication};
use crate::storage::shared_runtime::{Access, PartChange, Runtime, WorkspaceStatus};
use crate::storage::TransferDirection;
use crate::storage::{
    read_model,
    report_parts::{apply_day_part, rename_source, DayPart, PartRow},
};
use serde_json::json;
use std::cell::Cell;

const DAY: &str = "2024-01-06";

fn write_legacy(checkout: &Checkout, amount: i32) {
    checkout
        .storage
        .save(json!({
            "settings":{"orgNames":["Север","Юг","Запад","Восток"],"groups":[],"catalog":[]},
            "reports":[{
                "id":"legacy-day","type":"day","start":"2024-01-05","end":"2024-01-05",
                "rows":[{"organization":"Север","work":"Работа","count":1,"amount":amount}]
            }]
        }))
        .unwrap();
}

fn directory_at(root: &Path, name: &str) -> PathBuf {
    let directory = root.join(name);
    fs::create_dir(&directory).unwrap();
    directory.canonicalize().unwrap()
}

fn fixture() -> (tempfile::TempDir, PathBuf, Generation) {
    let root = tempfile::tempdir().unwrap();
    let folder = directory_at(root.path(), "share");
    let head = seed_legacy_share(root.path(), &folder);
    (root, folder, head)
}

fn seed_legacy_share(root: &Path, folder: &Path) -> Generation {
    let cache = directory_at(root, "first");
    let checkout = Checkout::open(folder, &cache).unwrap();
    write_legacy(&checkout, 50);
    assert_eq!(
        checkout
            .snapshot
            .prepare_publication(&checkout.storage)
            .unwrap()
            .publish()
            .unwrap(),
        1
    );
    let head = read_head(folder).unwrap().unwrap();
    assert_eq!(head.format, Format::Legacy);
    head
}

fn legacy_amount(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT json_extract(CAST(json AS TEXT),'$.rows[0].amount')
                    FROM reports WHERE id='legacy-day'",
        [],
        |row| row.get(0),
    )
    .unwrap()
}

fn part(conn: &mut Connection, slot: i64, amount: Option<f64>) -> Result<(), String> {
    let id: String = conn
        .query_row(
            "SELECT id FROM report_data_sources WHERE slot=?1",
            [slot],
            |r| r.get(0),
        )
        .map_err(err)?;
    let revision = read_model::revision(conn)?;
    if slot == 1 {
        rename_source(conn, revision, &id, "Подрядчик")?;
    }
    let revision = read_model::revision(conn)?;
    apply_day_part(
        conn,
        revision,
        &DayPart {
            day: DAY,
            source_id: &id,
            file_sha256: [slot as u8; 32],
            organizations: &["Север"],
            rows: &[PartRow {
                organization: "Север",
                work: "Работа",
                count: Some(2.),
                amount,
            }],
        },
        false,
    )?;
    Ok(())
}

fn connect_runtime(runtime: &Runtime, folder: &Path) -> WorkspaceStatus {
    runtime.grant(folder.to_owned()).unwrap();
    runtime.connect(folder).unwrap()
}

fn activate_fixture(root: &Path, folder: &Path, base: Generation) -> Generation {
    PendingParts::prepare_activation(
        folder,
        &directory_at(root, "runtime-activation"),
        base,
        &root.join("pre-f32.sqlite3"),
    )
    .unwrap()
    .publish()
    .unwrap()
}

fn publish_test_parts(root: &Path, folder: &Path, base: Generation) -> Generation {
    PendingParts::prepare_update(folder, &directory_at(root, "runtime-parts"), base, |conn| {
        part(conn, 1, Some(0.))?;
        part(conn, 2, None)
    })
    .unwrap()
    .publish()
    .unwrap()
}

fn interrupted_legacy_write(runtime: &Runtime, folder: &Path, profile: &Path) -> PathBuf {
    let before = connect_runtime(runtime, folder);
    assert!(
        runtime
            .set_snapshot_retention(&before.workspace_token, true)
            .unwrap()
            .retention_enabled
    );
    let lock = lock_publication(&directory(folder).unwrap()).unwrap();
    let error = runtime.execute(Some(&before.workspace_token), Access::Write, |store| {
        store.save(json!({"settings":{"orgNames":["Север","Юг","Запад","Восток"],"groups":[],"catalog":[]},
            "reports":[{"id":"old-draft","type":"day","start":"2024-01-07","end":"2024-01-07","rows":[]}]}))
    }).unwrap_err();
    assert!(error.contains("пока не подтверждены"), "{error}");
    drop(lock);
    assert!(runtime.status().unwrap().pending);
    runtime_pending(profile)
}

fn runtime_pending(profile: &Path) -> PathBuf {
    let caches = profile.join("private-workspace/shared-cache");
    fs::read_dir(caches)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("pending")
}

fn runtime_part(
    runtime: &Runtime,
    status: &WorkspaceStatus,
    slot: i64,
) -> Result<PartChange, String> {
    let token = Some(status.workspace_token.as_str());
    let (source_id, revision) = runtime.execute(token, Access::Read, |store| {
        let source_id: String = store
            .connect()?
            .query_row(
                "SELECT id FROM report_data_sources WHERE slot=?1",
                [slot],
                |row| row.get(0),
            )
            .map_err(err)?;
        Ok((source_id, store.revision()?))
    })?;
    let amount = if slot == 1 { 130. } else { 60. };
    runtime.apply_shared_day_part(
        token,
        revision,
        &DayPart {
            day: DAY,
            source_id: &source_id,
            file_sha256: [slot as u8; 32],
            organizations: &["Север"],
            rows: &[PartRow {
                organization: "Север",
                work: "Работа",
                count: Some(2.),
                amount: Some(amount),
            }],
        },
        false,
    )
}

fn assert_composed(runtime: &Runtime, status: &WorkspaceStatus, count: i64, amount: f64) {
    runtime
        .execute(Some(&status.workspace_token), Access::Read, |store| {
            let conn = store.connect()?;
            let (parts, total, projections): (i64, f64, i64) = conn
                .query_row(
                    "SELECT (SELECT count(*) FROM daily_report_parts WHERE day=?1),
                    json_extract(CAST(r.json AS TEXT),'$.amount'),
                    (SELECT count(*) FROM reports d WHERE d.period_start=?1)
             FROM composed_report_days c JOIN reports r ON r.id=c.report_id WHERE c.day=?1",
                    [DAY],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .map_err(err)?;
            assert_eq!((parts, total, projections), (count, amount, 1));
            Ok(())
        })
        .unwrap();
}

fn source_registry(conn: &Connection) -> Vec<(String, String)> {
    conn.prepare("SELECT id,name FROM report_data_sources ORDER BY slot")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
}

pub(in crate::storage::shared_folder) fn check_parts_reset_on_share(root: &Path, folder: &Path) {
    seed_legacy_share(root, folder);
    let profile = root.join("reset-runtime");
    let runtime = Runtime::new(profile.clone()).unwrap();
    let legacy = connect_runtime(&runtime, folder);
    assert!(
        runtime
            .set_snapshot_retention(&legacy.workspace_token, true)
            .unwrap()
            .retention_enabled
    );
    let review = runtime
        .preview_parts_activation(&legacy.workspace_token)
        .unwrap();
    let active = runtime
        .activate_parts(&legacy.workspace_token, &review, true)
        .unwrap()
        .status;
    assert_eq!(active.generation, Some(2));
    assert!(active.retention_enabled);
    assert_eq!(active.retention_limit, Some(3));
    assert!(active.retention_warning.is_none());
    let marker = folder.join(super::super::FORMAT_FLOOR);
    let original_marker = fs::read(&marker).unwrap();
    let original_anchor = fs::read(path(folder, 2)).unwrap();

    let active = runtime.status().unwrap();
    assert_eq!(
        runtime_part(&runtime, &active, 1).unwrap(),
        PartChange::Published
    );
    assert_eq!(
        runtime_part(&runtime, &active, 2).unwrap(),
        PartChange::Published
    );
    let parts = runtime.status().unwrap();
    assert_composed(&runtime, &parts, 2, 190.);
    let token = Some(parts.workspace_token.as_str());
    let registry = runtime
        .execute(token, Access::Read, |store| {
            Ok(source_registry(&store.connect()?))
        })
        .unwrap();
    let schedule =
        serde_json::to_value(runtime.scheduled_backup(token, Some(true)).unwrap()).unwrap();
    let scheduled = PathBuf::from(schedule["lastPath"].as_str().unwrap());
    let transfer = runtime
        .preview_report_transfer(token, 0, TransferDirection::ToPersonal, None)
        .unwrap();
    let composed = transfer
        .rows
        .iter()
        .find(|row| row.status == "composed_source")
        .unwrap();
    assert!(runtime
        .apply_report_transfer(
            token,
            transfer.source_revision,
            transfer.target_revision,
            vec!["legacy-day".into(), composed.id.clone()],
            TransferDirection::ToPersonal
        )
        .unwrap_err()
        .contains("составной день"));
    assert!(!profile.join("private-workspace/transfer-backups").exists());

    let review = runtime.preview_reset(&parts.workspace_token).unwrap();
    assert_eq!(review.confirmed_generation, 4);
    let previous_digest = super::super::generation_digest(folder, 4).unwrap().unwrap();
    let intermediate = folder.join("temporarily-missing-generation.snapshot");
    fs::rename(path(folder, 3), &intermediate).unwrap();
    assert!(runtime
        .reset_shared(&parts.workspace_token, &review)
        .unwrap_err()
        .contains("Сброс не подтверждён"));
    assert_eq!(head(folder).unwrap(), 4);
    assert!(!path(folder, 5).exists());
    assert!(!runtime_pending(&profile).exists());
    fs::rename(intermediate, path(folder, 3)).unwrap();
    let reset = runtime.sync().unwrap();
    assert_eq!(reset.generation, Some(5));
    assert_eq!(read_head(folder).unwrap().unwrap().format, Format::Parts);
    assert_eq!(fs::read(&marker).unwrap(), original_marker);
    assert_eq!(fs::read(path(folder, 2)).unwrap(), original_anchor);
    assert!(path(folder, 4).exists());
    assert!(retention::enabled(folder).unwrap());
    assert!(retention::maintain(folder, 5, None).is_err());
    drop(runtime);

    let runtime = Runtime::new(profile.clone()).unwrap();
    let reopened = runtime.status().unwrap();
    assert_eq!(reopened.generation, Some(5));
    runtime
        .execute(Some(&reopened.workspace_token), Access::Read, |store| {
            let conn = store.connect()?;
            assert_eq!(source_registry(&conn), registry);
            for table in [
                "reports",
                "composed_report_days",
                "daily_report_parts",
                "daily_report_part_rows",
                "report_rows",
                "analysis_reports",
            ] {
                let count: i64 = conn
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                        row.get(0)
                    })
                    .map_err(err)?;
                assert_eq!(count, 0, "{table}");
            }
            Ok(())
        })
        .unwrap();

    let backups = profile.join("private-workspace/f32-reset-backups");
    let before_reset = fs::read_dir(backups)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("before-reset.sqlite3");
    let personal = Storage::new(profile).unwrap();
    for backup in [&before_reset, &scheduled] {
        let conn = Connection::open(backup).unwrap();
        assert_eq!(source_registry(&conn), registry);
        let amount: f64 = conn
            .query_row(
                "SELECT sum(amount) FROM daily_report_part_rows",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(amount, 190.);
    }
    let verified = personal.restore_preview(&before_reset).unwrap();
    let receipt: serde_json::Value = serde_json::from_slice(
        &fs::read(before_reset.parent().unwrap().join("generation.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["generation"], 4);
    assert_eq!(receipt["snapshotSha256"], previous_digest);
    assert_eq!(receipt["sqliteVerification"], verified.verification);
    let recovered = root.join("recover-f32-separately.sqlite3");
    assert_eq!(
        personal
            .restore_verified_copy(&before_reset, &verified.verification, &recovered)
            .unwrap()
            .verification,
        verified.verification
    );
    assert!(personal
        .schedule_restore(&before_reset, &verified.verification)
        .unwrap_err()
        .contains("отдельный файл"));
    assert!(!personal.restore_is_pending().unwrap());
    assert_eq!(head(folder).unwrap(), 5);
}

fn manual_workbook(path: &Path, organization: &str, days: &[(&str, Option<i32>)]) {
    use zip::{write::SimpleFileOptions, ZipWriter};
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    zip.start_file("xl/worksheets/sheet1.xml", SimpleFileOptions::default())
        .unwrap();
    write!(zip, "<worksheet><sheetData><row r=\"1\">").unwrap();
    for index in 0..days.len() {
        for (offset, heading) in ["Работа", "Количество", "Сумма"].into_iter().enumerate()
        {
            let column = (b'A' + (index * 3 + offset) as u8) as char;
            write!(
                zip,
                "<c r=\"{column}1\" t=\"inlineStr\"><is><t>{heading}</t></is></c>"
            )
            .unwrap();
        }
    }
    write!(zip, "</row><row r=\"2\">").unwrap();
    for (index, (_, amount)) in days.iter().enumerate() {
        let [work_col, count_col, amount_col] =
            [0, 1, 2].map(|offset| (b'A' + (index * 3 + offset) as u8) as char);
        write!(zip, "<c r=\"{work_col}2\" t=\"inlineStr\"><is><t>{organization}</t></is></c><c r=\"{count_col}2\"><v>1</v></c>").unwrap();
        if let Some(amount) = amount {
            write!(zip, "<c r=\"{amount_col}2\"><v>{amount}</v></c>").unwrap();
        }
    }
    write!(zip, "</row><row r=\"3\">").unwrap();
    for (index, (work, amount)) in days.iter().enumerate() {
        let [work_col, count_col, amount_col] =
            [0, 1, 2].map(|offset| (b'A' + (index * 3 + offset) as u8) as char);
        write!(zip, "<c r=\"{work_col}3\" t=\"inlineStr\"><is><t>{work}</t></is></c><c r=\"{count_col}3\"><v>1</v></c>").unwrap();
        if let Some(amount) = amount {
            write!(zip, "<c r=\"{amount_col}3\"><v>{amount}</v></c>").unwrap();
        }
    }
    write!(zip, "</row></sheetData></worksheet>").unwrap();
    for (name, xml) in [
        (
            "xl/workbook.xml",
            r#"<workbook xmlns:r="r"><sheets><sheet name="Отчёт" r:id="r1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships><Relationship Id="r1" Target="worksheets/sheet1.xml"/></Relationships>"#,
        ),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
}

fn manual_options(dates: &[&str]) -> crate::storage::shared_runtime::PartsWorkbook {
    use analiz_import_core::{LegacyOptions, TripleMapping};
    crate::storage::shared_runtime::PartsWorkbook::Legacy {
        options: LegacyOptions {
            sheet: "xl/worksheets/sheet1.xml".into(),
            kind: "day".into(),
            start: dates[0].into(),
            organizations: ["Север".into(), "Юг".into(), "Запад".into(), "Восток".into()],
            period_dates: Some(dates.iter().map(|day| (*day).to_owned()).collect()),
            mappings: Some(
                (0..dates.len() as u32)
                    .map(|index| TripleMapping {
                        header_row: 1,
                        work_col: index * 3 + 1,
                        count_col: index * 3 + 2,
                        amount_col: index * 3 + 3,
                    })
                    .collect(),
            ),
        },
    }
}

fn daily_analysis_fixture() -> (tempfile::TempDir, PathBuf, Runtime, WorkspaceStatus) {
    daily_analysis_fixture_with_parts(|_| Ok(()))
}

fn daily_analysis_fixture_with_parts(
    more_parts: impl FnOnce(&mut Connection) -> Result<(), String>,
) -> (tempfile::TempDir, PathBuf, Runtime, WorkspaceStatus) {
    let root = tempfile::tempdir().unwrap();
    let folder = directory_at(root.path(), "share");
    {
        let initial = Checkout::open(&folder, &directory_at(root.path(), "seed")).unwrap();
        initial.storage.save(json!({
            "settings":{"orgNames":["Север","Юг","Запад","Восток"],"catalog":[],
                        "groups":[{"id":"g","name":"Группа","works":["Работа","Объём"]}]},
            "reports":[
                {"id":"legacy-day","type":"day","start":"2023-12-31","end":"2023-12-31",
                 "rows":[{"organization":"Север","work":"Работа","count":1,"amount":50}]},
                {"id":"legacy-week","type":"week","start":"2024-01-01","end":"2024-01-07",
                 "rows":[{"organization":"Север","work":"Работа","count":1,"amount":9000},
                         {"organization":"Север","work":"Только недельная","count":0,"amount":0}]},
                {"id":"week-without-days","type":"week","start":"2024-01-08","end":"2024-01-14",
                 "rows":[{"organization":"Север","work":"Работа","count":1,"amount":9000}]}
            ]
        })).unwrap();
        let revision = initial.storage.revision().unwrap();
        let request = serde_json::from_value(json!({
            "revision":revision,"data":{},"organizations":["Север"],
            "base":{"from":DAY,"to":DAY},"current":{"from":DAY,"to":DAY}
        }))
        .unwrap();
        assert!(initial
            .storage
            .analysis_daily_summary(&request, &[], &[], None)
            .unwrap_err()
            .to_string()
            .contains("после активации"));
        initial
            .snapshot
            .prepare_publication(&initial.storage)
            .unwrap()
            .publish()
            .unwrap();
    }

    let base = read_head(&folder).unwrap().unwrap();
    let active = activate_fixture(root.path(), &folder, base);
    PendingParts::prepare_update(
        &folder,
        &directory_at(root.path(), "daily-summary-parts"),
        active,
        |conn| {
            part(conn, 1, Some(130.))?;
            part(conn, 2, Some(60.))?;
            let id: String = conn
                .query_row(
                    "SELECT id FROM report_data_sources WHERE slot=1",
                    [],
                    |row| row.get(0),
                )
                .map_err(err)?;
            let revision = read_model::revision(conn)?;
            apply_day_part(
                conn,
                revision,
                &DayPart {
                    day: "2024-01-22",
                    source_id: &id,
                    file_sha256: [3; 32],
                    organizations: &["Север", "Юг"],
                    rows: &[
                        PartRow {
                            organization: "Север",
                            work: "Работа",
                            count: Some(2.),
                            amount: Some(20.),
                        },
                        PartRow {
                            organization: "Север",
                            work: "Работа",
                            count: Some(3.),
                            amount: None,
                        },
                        PartRow {
                            organization: "Юг",
                            work: "Работа",
                            count: Some(1.),
                            amount: Some(0.),
                        },
                    ],
                },
                false,
            )?;
            let revision = read_model::revision(conn)?;
            apply_day_part(
                conn,
                revision,
                &DayPart {
                    day: "2024-01-23",
                    source_id: &id,
                    file_sha256: [4; 32],
                    organizations: &["Север"],
                    rows: &[
                        PartRow {
                            organization: "Север",
                            work: "Объём",
                            count: Some(10.),
                            amount: Some(80.),
                        },
                        PartRow {
                            organization: "Север",
                            work: "Распил",
                            count: Some(1.),
                            amount: None,
                        },
                        PartRow {
                            organization: "Север",
                            work: "Работа",
                            count: Some(3.),
                            amount: None,
                        },
                    ],
                },
                false,
            )?;
            let second: String = conn
                .query_row(
                    "SELECT id FROM report_data_sources WHERE slot=2",
                    [],
                    |row| row.get(0),
                )
                .map_err(err)?;
            rename_source(conn, read_model::revision(conn)?, &second, "Бригада")?;
            let labels: Vec<_> = (1..=53)
                .map(|number| match number {
                    52 => "Монтаж, м".into(),
                    53 => "Монтаж, шт".into(),
                    _ => format!("Монтаж {number:02}"),
                })
                .collect();
            for (day, marker) in [("2024-01-24", 5), ("2024-01-25", 6)] {
                let rows: Vec<_> = labels
                    .iter()
                    .enumerate()
                    .map(|(index, work)| PartRow {
                        organization: "Север",
                        work,
                        count: Some(1.),
                        amount: Some(if marker == 5 { 1. } else { index as f64 + 2. }),
                    })
                    .collect();
                apply_day_part(
                    conn,
                    read_model::revision(conn)?,
                    &DayPart {
                        day,
                        source_id: &id,
                        file_sha256: [marker; 32],
                        organizations: &["Север"],
                        rows: &rows,
                    },
                    false,
                )?;
            }
            more_parts(conn)
        },
    )
    .unwrap()
    .publish()
    .unwrap();
    let runtime = Runtime::new(root.path().join("reader")).unwrap();
    let workspace = connect_runtime(&runtime, &folder);
    let token = Some(workspace.workspace_token.as_str());
    runtime
        .execute(token, Access::CachedIndex, |store| {
            let revision = store.revision()?;
            for report_type in ["day", "week"] {
                store.index_unified_startup_page(
                    revision,
                    report_type.into(),
                    None,
                    20,
                    &crate::storage::ManagementJob::new(),
                )?;
            }
            store.analysis_index_settings(revision)
        })
        .unwrap();

    (root, folder, runtime, workspace)
}

fn prepare_management_settings(runtime: &Runtime, workspace: &WorkspaceStatus) {
    runtime
        .execute(Some(&workspace.workspace_token), Access::Read, |store| {
            store
                .management_index_settings(store.revision()?, &crate::storage::ManagementJob::new())
        })
        .unwrap();
}

fn stored_parts_and_reports(conn: &Connection) -> Result<Vec<Vec<rusqlite::types::Value>>, String> {
    let mut stored = Vec::new();
    for sql in [
        "SELECT * FROM reports ORDER BY id",
        "SELECT * FROM report_data_sources ORDER BY slot",
        "SELECT * FROM composed_report_days ORDER BY day",
        "SELECT * FROM daily_report_parts ORDER BY day,source_id",
        "SELECT * FROM daily_report_part_organizations ORDER BY day,source_id,organization",
        "SELECT * FROM daily_report_part_rows ORDER BY day,source_id,row_no",
        "SELECT * FROM daily_report_part_quality ORDER BY day,source_id",
    ] {
        let mut stmt = conn.prepare(sql).map_err(err)?;
        let fields = stmt.column_count();
        let rows = stmt
            .query_map([], |row| (0..fields).map(|i| row.get(i)).collect())
            .map_err(err)?;
        stored.extend(rows.collect::<Result<Vec<Vec<_>>, _>>().map_err(err)?);
    }
    Ok(stored)
}

fn metric_json(root: &Path, id: &str, hours: f64) -> PathBuf {
    let file = root.join(format!("{id}.json"));
    fs::write(
        &file,
        json!({
            "kind":"labor", "id":id, "start":"2026-11-18", "end":"2026-11-18",
            "sourceName":format!("{id}.xlsx"), "rows":[
                {"organization":"Север","dimension":"Монтаж","values":{"hours":hours,"units":3}}
            ]
        })
        .to_string(),
    )
    .unwrap();
    file
}

fn legacy_replacement_fixture(
    linked: bool,
    incomplete: bool,
) -> (tempfile::TempDir, PathBuf, Runtime, WorkspaceStatus) {
    let root = tempfile::tempdir().unwrap();
    let folder = directory_at(root.path(), "replacement-share");
    let seed = Checkout::open(&folder, &directory_at(root.path(), "replacement-seed")).unwrap();
    let day = |id: &str, day: &str| {
        json!({"id":id,"type":"day","start":day,"end":day,
        "rows":[{"organization":"СМУ16","work":"Работа","count":1,"amount":160}]})
    };
    let mut reports = vec![day("legacy-day", DAY)];
    if incomplete {
        reports[0]["rows"]
            .as_array_mut()
            .unwrap()
            .push(json!({"organization":"СМУ16","work":"Без суммы","count":1,"amount":null}));
    }
    if linked {
        reports[0]["sourceIssues"] =
            json!([{"kind":"mismatch","reason":"Замечание соседнего дня"}]);
        let mut next = day("adjacent", "2024-01-07");
        next["sourceDiagnosticsReport"] = json!("legacy-day");
        reports.push(next);
    }
    seed.storage.save(json!({
        "settings":{"orgNames":analiz_import_core::WideOptions::default().organizations,"groups":[],"catalog":[]},
        "reports":reports
    })).unwrap();
    if linked {
        seed.storage
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO report_source_diagnostic_links VALUES('adjacent','legacy-day')",
                [],
            )
            .unwrap();
    }
    seed.commit().unwrap();
    let first = read_head(&folder).unwrap().unwrap();
    activate_fixture(root.path(), &folder, first);
    let runtime = Runtime::new(root.path().join("replacement-client")).unwrap();
    let active = connect_runtime(&runtime, &folder);
    (root, folder, runtime, active)
}

fn legacy_replacement_confirmation() -> crate::storage::shared_runtime::PartsImportConfirmation {
    crate::storage::shared_runtime::PartsImportConfirmation {
        replace_part: false,
        accept_other_source: false,
        accept_quality: true,
        accept_updated_clients: false,
    }
}

#[path = "snapshot/daily_analysis.rs"]
mod daily_analysis;
#[path = "snapshot/daily_outputs.rs"]
mod daily_outputs;
#[path = "snapshot/format.rs"]
mod format;
#[path = "snapshot/management.rs"]
mod management;
#[path = "snapshot/organizations.rs"]
mod organizations;
#[path = "snapshot/publication.rs"]
mod publication;
#[path = "snapshot/quality.rs"]
mod quality;
#[path = "snapshot/workbooks.rs"]
mod workbooks;
