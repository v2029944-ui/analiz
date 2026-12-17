use super::*;
use crate::storage::PeriodApproval;

const BATCH_ORGS: [&str; 4] = [
    "Сектор Альфа",
    "Сектор Бета",
    "Сектор Гамма",
    "Сектор Дельта",
];

fn legacy_period_batch_book(path: &Path, replacement: bool) {
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};

    // Same small layout and values as the synthetic three-week acceptance book.
    let batch: [[&[f64]; 4]; 3] = [
        [&[1.25, 0.75], &[2.5], &[1.5, 0.5], &[1.]],
        [&[0.5], &[1.25, 2.], &[3.5], &[0.75, 1., 2.]],
        [&[0.25, 0.5, 0.75], &[2.], &[1.25, 0.75], &[3., 1.5]],
    ];
    let replace: [[&[f64]; 4]; 1] = [[&[1.5], &[1.25, 2.], &[3.5], &[0.75, 1., 2.]]];
    let blocks = if replacement {
        &replace[..]
    } else {
        &batch[..]
    };
    let mut rows = vec![String::new(); 16];
    fn text(col: char, row: usize, value: &str) -> String {
        format!(r#"<c r="{col}{row}" t="inlineStr"><is><t>{value}</t></is></c>"#)
    }
    for (cols, &block) in [['A', 'B', 'C'], ['E', 'F', 'G'], ['I', 'J', 'K']]
        .into_iter()
        .zip(blocks)
    {
        let [work, count, amount] = cols;
        if work == 'A' {
            rows[2] += &text(work, 2, "Работа, № по каталогу");
        }
        rows[2] += &text(count, 2, "Количество");
        rows[2] += &text(amount, 2, "На сумму");
        let mut row = 3;
        let mut add = |name: &str, qty: f64| {
            rows[row] += &text(work, row, name);
            rows[row] += &format!(
                r#"<c r="{count}{row}"><v>{qty}</v></c><c r="{amount}{row}"><v>{}</v></c>"#,
                qty * 10.
            );
            row += 1;
        };
        for (org, details) in BATCH_ORGS.into_iter().zip(block) {
            add(org, details.iter().sum());
            for (i, qty) in details.iter().enumerate() {
                add(&format!("Контрольная работа {}", i + 1), *qty);
            }
        }
        add("Итого", block.into_iter().flatten().sum());
    }
    let mut book = ZipWriter::new(fs::File::create(path).unwrap());
    book.start_file("xl/worksheets/sheet1.xml", SimpleFileOptions::default())
        .unwrap();
    write!(book, "<worksheet><sheetData>").unwrap();
    for (row, cells) in rows
        .iter()
        .enumerate()
        .skip(2)
        .filter(|(_, cells)| !cells.is_empty())
    {
        write!(book, r#"<row r="{row}">{cells}</row>"#).unwrap();
    }
    write!(book, "</sheetData></worksheet>").unwrap();
    book.start_file("xl/worksheets/sheet2.xml", SimpleFileOptions::default())
        .unwrap();
    write!(book, "<worksheet><sheetData>").unwrap();
    let catalog = [
        BATCH_ORGS[0],
        "Услуга только из справочника 1",
        BATCH_ORGS[2],
        "Услуга только из справочника 3",
        BATCH_ORGS[1],
        "Услуга только из справочника 2",
        BATCH_ORGS[3],
        "Услуга только из справочника 4",
        "Итого",
    ];
    for (i, value) in catalog.into_iter().enumerate() {
        let row = i + 1;
        write!(book, r#"<row r="{row}">{}</row>"#, text('A', row, value)).unwrap();
    }
    write!(book, "</sheetData></worksheet>").unwrap();
    for (name, xml) in [
        (
            "xl/workbook.xml",
            r#"<workbook xmlns:r="r"><sheets><sheet name="Лист1" r:id="r1"/><sheet name="работы" r:id="r2"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships><Relationship Id="r1" Target="worksheets/sheet1.xml" Type="worksheet"/><Relationship Id="r2" Target="worksheets/sheet2.xml" Type="worksheet"/></Relationships>"#,
        ),
    ] {
        book.start_file(name, SimpleFileOptions::default()).unwrap();
        book.write_all(xml.as_bytes()).unwrap();
    }
    book.finish().unwrap();
}

#[test]
fn personal_v6_new_period_batch_commits_or_rolls_back_as_one_workbook() {
    use crate::storage::{ImportConfirmation, ImportJob, ManagementReportFilter};
    use analiz_import_core::{LegacyOptions, Limits, StageArea};
    use shared_runtime::Access;
    use std::{cell::Cell, sync::atomic::AtomicBool};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    save(
        root,
        json!({
            "reports":[{"id":"archive","type":"week","start":"2023-12-25","end":"2023-12-31",
                "rows":[{"work":"Архивная работа","organization":BATCH_ORGS[0],"count":1,"amount":700}]}],
            "settings":{"orgNames":BATCH_ORGS,"groups":[],"custom":"keep",
                "catalog":[{"organization":BATCH_ORGS[0],"work":"Ранее добавленная услуга"}]}
        }),
    );
    arm_from_live(root);
    let (lease, outcome) = startup(root).unwrap();
    assert!(matches!(outcome, Startup::PersonalReady(6)));
    let live = root.join(LIVE);
    {
        let mut conn = Connection::open(&live).unwrap();
        for (slot, count, amount, issues) in [
            (1, Some(15.), 130., None),
            (2, None, 60., Some(r#"[{"reason":"Замечание B"}]"#)),
        ] {
            let id: String = conn
                .query_row(
                    "SELECT id FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |r| r.get(0),
                )
                .unwrap();
            let row = report_parts::PartRow {
                organization: BATCH_ORGS[0],
                work: "Ремонт",
                count,
                amount: Some(amount),
            };
            let part = report_parts::DayPart {
                day: "2024-01-02",
                source_id: &id,
                file_sha256: [slot; 32],
                organizations: &BATCH_ORGS[..1],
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
    let db_text = |sql| {
        Connection::open_with_flags(&live, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap()
            .query_row(sql, [], |row| row.get::<_, String>(0))
            .unwrap()
    };
    let parts = || {
        db_text("SELECT json_array(
        (SELECT hex(r.json) FROM composed_report_days d JOIN reports r ON r.id=d.report_id WHERE d.day='2024-01-02'),
        (SELECT json_group_array(json_array(source_id,hex(file_sha256),hex(content_sha256))) FROM
            (SELECT * FROM daily_report_parts ORDER BY day,source_id)),
        (SELECT json_group_array(json_array(source_id, work,count,amount)) FROM
            (SELECT * FROM daily_report_part_rows ORDER BY day,source_id,row_no)),
        (SELECT json_group_array(json_array(source_id,issues)) FROM
            (SELECT * FROM daily_report_part_quality ORDER BY day,source_id)),
        (SELECT json_group_array(json_array(source_id,organization)) FROM
            (SELECT * FROM daily_report_part_organizations ORDER BY day,source_id,organization)))")
    };
    let protected = parts();
    assert!(protected.contains("Замечание B"));
    let persisted = || {
        db_text("SELECT json_array(
        (SELECT revision FROM storage_revision),
        (SELECT json_group_array(json_array(id,hex(json))) FROM (SELECT * FROM reports ORDER BY id)),
        (SELECT json_group_array(json_array(operation_id,reports,rows)) FROM (SELECT * FROM import_receipts ORDER BY operation_id)),
        (SELECT CAST(json AS TEXT) FROM kv WHERE name='settings'))")
    };
    let workbook = root.join("three-weeks.xlsx");
    legacy_period_batch_book(&workbook, false);
    let replacement = root.join("replace-week.xlsx");
    legacy_period_batch_book(&replacement, true);
    let area = StageArea::open(root.join("batch-stage")).unwrap();
    let cancel = AtomicBool::new(false);
    let stage = |book: &Path, kind: &str, start: &str| {
        let mut stage = area
            .ingest(book, Limits::default(), &cancel, |_| {})
            .unwrap();
        stage
            .convert_legacy(
                &LegacyOptions {
                    sheet: "xl/worksheets/sheet1.xml".into(),
                    kind: kind.into(),
                    start: start.into(),
                    organizations: BATCH_ORGS.map(str::to_owned),
                    mappings: None,
                    period_dates: None,
                },
                &cancel,
                |_| {},
            )
            .unwrap();
        stage.prepare(&cancel, |_| {}).unwrap()
    };
    let runtime =
        shared_runtime::Runtime::with_cache(root.to_owned(), root.join("shared-runtime")).unwrap();
    runtime.bind_personal_excel(&lease).unwrap();
    assert!(runtime.status().unwrap().personal_excel);
    prepare_like_frontend(&runtime);
    let status = runtime.status().unwrap();
    let token = Some(status.workspace_token.as_str());
    runtime.execute(token, Access::PersonalOnly, |store| {
        let week = stage(&workbook, "week", "2024-01-08");
        let preview = store.preview_personal_period_import(&week)?;
        assert_eq!((preview.counts().new_reports, preview.counts().replacements), (3, 0));
        assert_eq!((week.report_count(), week.row_count()), (3, 21));
        let before = persisted();
        let flags = ImportConfirmation::default();
        let key = "9".repeat(64);
        let job = ImportJob::new();
        let progress = Cell::new(None);
        let week_approval = |reviewed| PeriodApproval {
            preview: &preview, reviewed, receipt_key: &key, confirmation: flags,
        };
        let stopped = lease.apply_personal_period_import(store, &week, week_approval(true), &job,
            |update| {
                if update.phase == "copy" && update.reports == 1 && progress.get().is_none() {
                    progress.set(Some(update.reports));
                    assert!(job.cancel());
                }
            }, || Ok(()));
        assert!(stopped.unwrap_err().to_lowercase().contains("cancel"));
        assert_eq!(progress.get(), Some(1), "cancel happened after the first staged report");
        assert_eq!(persisted(), before);
        assert_eq!(parts(), protected);

        let reached_commit_boundary = Cell::new(false);
        let failed = lease.apply_personal_period_import(store, &week, week_approval(true),
            &ImportJob::new(), |update| {
                if update.phase == "before_commit" {
                    reached_commit_boundary.set(true);
                    assert_eq!(update.reports, 3);
                }
            }, || Err("Профиль изменился непосредственно перед commit.".into()));
        assert!(failed.unwrap_err().contains("Профиль изменился"));
        assert!(reached_commit_boundary.get(), "failure happened after reports, catalog and receipt were staged");
        assert_eq!(persisted(), before);
        assert_eq!(parts(), protected);

        let committed = lease.apply_personal_period_import(store, &week, week_approval(true),
            &ImportJob::new(), |_| {}, || Ok(()))?;
        assert_eq!((committed.reports,committed.rows,committed.replaced), (3,21,0));
        assert_eq!(db_text("SELECT CAST(COUNT(*) AS TEXT) FROM import_receipts"), "1");
        let saved = persisted();
        let repeat = store.preview_personal_period_import(&week)?;
        assert_eq!(repeat.counts().replacements, 3);
        assert_eq!(lease.apply_personal_period_import(store, &week,
            PeriodApproval { preview: &repeat, reviewed: false, receipt_key: &key, confirmation: flags },
            &ImportJob::new(), |_| {}, || Ok(()))?, committed);
        assert!(lease.apply_personal_period_import(store, &week,
            PeriodApproval { preview: &repeat, reviewed: true, receipt_key: &"8".repeat(64), confirmation: flags },
            &ImportJob::new(), |_| {}, || Ok(())).unwrap_err().contains("Exact-period replacement"));

        let mixed = stage(&workbook, "week", "2024-01-22");
        let preview = store.preview_personal_period_import(&mixed)?;
        assert_eq!((preview.counts().new_reports, preview.counts().replacements), (2,1));
        assert!(lease.apply_personal_period_import(store, &mixed,
            PeriodApproval { preview: &preview, reviewed: true, receipt_key: &"7".repeat(64), confirmation: flags },
            &ImportJob::new(), |_| {}, || Ok(())).unwrap_err().contains("Exact-period replacement"));
        let unknown = stage(&workbook, "week", "2023-12-25");
        let preview = store.preview_personal_period_import(&unknown)?;
        let replace = ImportConfirmation { replace_exact:true, accept_cross_type:true, ..flags };
        assert!(preview.period_replacement_blocked());
        assert!(lease.apply_personal_period_import(store, &unknown,
            PeriodApproval { preview: &preview, reviewed: true, receipt_key: &"4".repeat(64), confirmation: replace },
            &ImportJob::new(), |_| {}, || Ok(())).unwrap_err().contains("только для чтения"));
        assert_eq!(persisted(), saved);

        let amended = stage(&replacement, "week", "2024-01-15");
        let preview = store.preview_personal_period_import(&amended)?;
        assert!(!preview.period_replacement_blocked());
        assert_eq!((preview.counts().new_reports, preview.counts().replacements), (0,1));
        let replacement_key = "3".repeat(64);
        let replace_week = || lease.apply_personal_period_import(store, &amended,
            PeriodApproval { preview: &preview, reviewed: true, receipt_key: &replacement_key, confirmation: replace },
            &ImportJob::new(), |_| {}, || Ok(()));
        let neighbor_bytes = || db_text("SELECT json_group_array(json_array(id,hex(json))) FROM
            (SELECT id,json FROM reports WHERE report_type='week' AND period_start IN ('2024-01-08','2024-01-22')
            ORDER BY period_start)");
        let neighbors = neighbor_bytes();
        let original = fs::read(&replacement).map_err(err)?;
        fs::write(&replacement, "changed source").map_err(err)?;
        let changed = replace_week();
        fs::write(&replacement, original).map_err(err)?;
        assert!(changed.unwrap_err().contains("source changed"));
        assert_eq!(persisted(), saved);

        // Changing only the indexed origin leaves the report and revision
        // unchanged. The exact target witness still invalidates the review.
        let rw = Connection::open(&live).map_err(err)?;
        let owner: (String,String) = rw.query_row("SELECT o.report_id,o.folder FROM report_source_ownership o
            JOIN reports r ON r.id=o.report_id WHERE r.report_type='week' AND r.period_start='2024-01-15'",
            [], |r| Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
        rw.execute("UPDATE report_source_ownership SET folder=?1 WHERE report_id=?2",
            params![root.join("other-source").to_string_lossy(), owner.0]).map_err(err)?;
        assert!(replace_week().unwrap_err().contains("Цели замены изменились"));
        assert_eq!(persisted(), saved);
        rw.execute("UPDATE report_source_ownership SET folder=?1 WHERE report_id=?2",
            params![owner.1, owner.0]).map_err(err)?;
        drop(rw);
        let done = replace_week()?;
        assert_eq!((done.reports, done.rows, done.replaced), (1,7,1));
        assert_eq!(neighbor_bytes(), neighbors);
        let saved = persisted();
        let repeat = store.preview_personal_period_import(&amended)?;
        assert_eq!(lease.apply_personal_period_import(store, &amended,
            PeriodApproval { preview: &repeat, reviewed: false, receipt_key: &replacement_key, confirmation: replace },
            &ImportJob::new(), |_| {}, || Ok(()))?, done);
        assert_eq!(persisted(), saved);

        let overlap = stage(&workbook, "month", "2024-01-01");
        let preview = store.preview_personal_period_import(&overlap)?;
        assert_eq!(preview.counts().cross_type_overlaps, 4);
        assert!(lease.apply_personal_period_import(store, &overlap,
            PeriodApproval { preview: &preview, reviewed: true, receipt_key: &"6".repeat(64), confirmation: flags },
            &ImportJob::new(), |_| {}, || Ok(())).unwrap_err().contains("Cross-type overlap"));
        let accept = ImportConfirmation {accept_cross_type:true, ..flags};
        let cancel = ImportJob::new();
        assert!(lease.apply_personal_period_import(store, &overlap,
            PeriodApproval { preview: &preview, reviewed: true, receipt_key: &"6".repeat(64), confirmation: accept },
            &cancel,
            |progress| { if progress.phase == "before_commit" { assert!(cancel.cancel()); } },
            || Ok(())).unwrap_err().to_lowercase().contains("cancel"));
        assert_eq!(persisted(), saved);
        assert_eq!(parts(), protected);

        let done = lease.apply_personal_period_import(store, &overlap,
            PeriodApproval { preview: &preview, reviewed: true, receipt_key: &"6".repeat(64), confirmation: accept },
            &ImportJob::new(), |_| {}, || Ok(()))?;
        assert_eq!((done.reports,done.rows,done.replaced), (3,21,0));
        assert_eq!(db_text("SELECT CAST(COUNT(*) AS TEXT) FROM import_receipts"), "3");
        Ok(())
    }).unwrap();
    drop(runtime);
    drop(lease);
    assert_eq!(parts(), protected);

    let (_lease, _, runtime) = ordinary_runtime(root);
    let (revision, _) = prepare_like_frontend(&runtime);
    let status = runtime.status().unwrap();
    runtime.execute_cached_read(Some(status.workspace_token.as_str()), None, |store| {
        let week = ManagementReportFilter {report_type: Some("week".into()), ..Default::default()};
        let mut actual = store.management_report_page(revision, &week, None, 20)?;
        actual.sort_by(|a,b| a.start.cmp(&b.start));
        assert_eq!(actual.iter().map(|r| (r.start.as_str(), r.end.as_str(), r.rows, r.amount)).collect::<Vec<_>>(), [
            ("2023-12-25","2023-12-31",1,Some(700.)), ("2024-01-08","2024-01-14",6,Some(75.)),
            ("2024-01-15","2024-01-21",7,Some(120.)), ("2024-01-22","2024-01-28",8,Some(100.)),
        ]);
        let month = ManagementReportFilter {report_type: Some("month".into()), ..Default::default()};
        let months = store.management_report_page(revision, &month, None, 20)?;
        assert_eq!(months.len(), 3);
        assert!(months.iter().any(|r| r.start == "2024-01-01" && r.amount == Some(75.)));
        for report in &actual[1..] {
            let details = store.management_report_rows_window(revision, &report.id, 0, 50)?;
            assert!(details.rows.iter().all(|r| r.work.starts_with("Контрольная работа")));
        }
        let query: analytics::DailySummaryRequest = serde_json::from_value(json!({
            "revision":revision, "data":{}, "organizations":BATCH_ORGS,
            "base":{"from":"2024-01-02","to":"2024-01-02"}, "current":{"from":"2024-01-08","to":"2024-01-28"}
        })).unwrap();
        let totals = store.analysis_daily_summary(&query, &[], &[], None)?;
        assert_eq!((totals.base.available_total.amount, totals.base.available_total.count), (Some(190.),Some(15.)));
        assert_eq!((totals.current.available_reports, totals.current.available_total.amount), (0,None));
        Ok(())
    }).unwrap();
    assert_eq!(parts(), protected);
    assert_eq!(
        db_text(
            "SELECT CAST(json_array_length(json_extract(CAST(json AS TEXT),'$.catalog')) AS TEXT)
        FROM kv WHERE name='settings'"
        ),
        "5"
    );
    assert_eq!(
        db_text(
            "SELECT json_extract(CAST(json AS TEXT),'$.catalog[0].work')
        FROM kv WHERE name='settings'"
        ),
        "Ранее добавленная услуга"
    );
    assert_eq!(
        db_text("SELECT json_extract(CAST(json AS TEXT),'$.custom') FROM kv WHERE name='settings'"),
        "keep"
    );
    assert_eq!(db_text("SELECT CAST(count(*) AS TEXT) FROM kv,json_each(CAST(kv.json AS TEXT),'$.catalog') c
        WHERE kv.name='settings' AND json_extract(c.value,'$.work') LIKE 'Услуга только из справочника %'"), "4");
}
