use super::*;
use crate::storage::shared_runtime::WorkbookInput;

#[test]
fn parts_quality_contract_survives_replacement_restart_and_rejected_copy() {
    use crate::storage::analytics::DailySourceRollupRequest;
    use crate::storage::{
        shared_runtime::PartsImportConfirmation, DailySummaryRequest, UnifiedQualityFilter,
    };
    use zip::{write::SimpleFileOptions, ZipWriter};
    fn workbook(path: &Path, totals: [&str; 3], rows: &[[&str; 3]]) {
        let mut zip = ZipWriter::new(File::create(path).unwrap());
        zip.start_file("xl/worksheets/sheet1.xml", SimpleFileOptions::default())
            .unwrap();
        write!(zip, "<worksheet><sheetData>").unwrap();
        let headers = ["Работа", "Количество", "Сумма"];
        for (index, row) in [&headers, &totals].into_iter().chain(rows).enumerate() {
            let rownum = index + 1;
            write!(zip, "<row r=\"{rownum}\">").unwrap();
            for (column, text) in ['A', 'B', 'C'].into_iter().zip(row) {
                if text.is_empty() {
                    continue;
                }
                write!(
                    zip,
                    "<c r=\"{column}{rownum}\" t=\"inlineStr\"><is><t>{text}</t></is></c>"
                )
                .unwrap();
            }
            write!(zip, "</row>").unwrap();
        }
        write!(zip, "</sheetData></worksheet>").unwrap();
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

    let (root, folder, first) = fixture();
    activate_fixture(root.path(), &folder, first);
    let profile = root.path().join("quality-client");
    let mut runtime = Runtime::new(profile.clone()).unwrap();
    let active = connect_runtime(&runtime, &folder);
    let ws = active.workspace_token;
    let sources = runtime.parts_import_sources(&ws).unwrap();
    let options = manual_options(&[DAY]);
    let read = |runtime: &Runtime, ws: &str, label: &str, expected_amounts: [Option<f64>; 3]| {
        let token = Some(ws);
        runtime
            .execute(token, Access::CachedIndex, |store| {
                let revision = store.revision()?;
                store.index_unified_startup_page(
                    revision,
                    "day".into(),
                    None,
                    20,
                    &crate::storage::ManagementJob::new(),
                )?;
                store.analysis_index_settings(revision)
            })
            .unwrap();
        runtime.execute_cached_read(token, None, |store| {
            let revision=store.revision()?;
            let mut req:DailySummaryRequest=serde_json::from_value(json!({"revision":revision,"data":{},
              "organizations":["Север","Юг"],"base":{"from":DAY,"to":DAY},"current":{"from":DAY,"to":DAY}})).unwrap();
            let mut per_source=vec![];
            let mut warned_reports=vec![];
            let mut checked_source_ids=vec![];
            for (source, expected_amount) in [Some(&sources[0].id),Some(&sources[1].id),None].into_iter().zip(expected_amounts) {
                req.data.source_id=source.cloned();
                let item=store.analysis_daily_summary(&req,&[],&[],None)?.current;
                assert_eq!(item.available_total.amount,expected_amount);
                warned_reports.push(item.import_warning_reports);
                if let Some(source) = source {
                    let query: DailySourceRollupRequest = serde_json::from_value(json!({
                        "scope":{"revision":revision,"data":{"source_id":source},
                            "organizations":["Север","Юг"],"range":{"from":DAY,"to":DAY}},
                        "grouping":"day","limit":10
                    })).unwrap();
                    let day = store.analysis_daily_source_rollup(&query, (&[], &[]), None)?.points.remove(0);
                    let expected_quality = expected_amount.map(|_| if item.import_warning_reports == 0 { "reviewed" } else { "warned" });
                    assert_eq!(day.source_quality.as_deref(), expected_quality);
                    if expected_quality == Some("warned") { checked_source_ids.push(source.clone()); }
                }
                per_source.push(json!({"amount":item.available_total.amount,"available":item.available_reports,
                    "import_warning_reports":item.import_warning_reports,"invalid_reports":item.invalid_reports}));
            }
            let filter=UnifiedQualityFilter{from:Some(DAY.into()),to:Some(DAY.into()),..Default::default()};
            let all_quality=store.unified_quality_page(revision,&filter,0,50)?;
            assert_eq!(all_quality.issues.iter().map(|issue| issue["source_id"].as_str().unwrap()).collect::<Vec<_>>(),
                checked_source_ids.iter().map(String::as_str).collect::<Vec<_>>());
            let days=store.unified_calendar(revision,2024)?.days;
            let day=days.iter().find(|day|day["date"]==DAY).unwrap();
            println!("SAVED {label} calendar={day} quality={:?} sources={}",all_quality.counts,json!(per_source));
            Ok((day["day_warned"].as_bool().unwrap(),all_quality.total,warned_reports))
        }).unwrap()
    };
    let mut warnings = vec![];
    let mut previous_amounts = None;
    let mut previous_quality = None;
    for (label, index, org, total, detail, expected_mismatch, expected_amounts) in [
        (
            "A accepted warning",
            0,
            "Север",
            "25",
            "20",
            true,
            [Some(20.), None, Some(20.)],
        ),
        (
            "B added clean",
            1,
            "Юг",
            "40",
            "40",
            false,
            [Some(20.), Some(40.), Some(60.)],
        ),
        (
            "B replaced with warning",
            1,
            "Юг",
            "55",
            "50",
            true,
            [Some(20.), Some(50.), Some(70.)],
        ),
        (
            "A replaced clean",
            0,
            "Север",
            "30",
            "30",
            false,
            [Some(30.), Some(50.), Some(80.)],
        ),
    ] {
        let path = root.path().join(format!("{label}.xlsx"));
        workbook(&path, [org, "1", total], &[["Монтаж", "1", detail]]);
        let id = &sources[index].id;
        let file = path.to_str().unwrap();
        let review = runtime
            .preview_parts_import(&ws, file, &options, id)
            .unwrap();
        println!(
            "PREVIEW {label} {}",
            serde_json::to_value(&review.quality).unwrap()
        );
        assert_eq!(review.quality.mismatches > 0, expected_mismatch);
        assert_eq!(review.quality.rows, 1);
        let expected_generation = read_head(&folder).unwrap().unwrap();
        let mut confirm = PartsImportConfirmation {
            accept_updated_clients: false,
            replace_part: true,
            accept_other_source: previous_amounts.is_some(),
            accept_quality: false,
        };
        if expected_mismatch {
            let failure = runtime
                .apply_parts_import(&ws, file, &options, id, &review.review_token, &confirm)
                .err()
                .unwrap();
            assert!(
                failure.contains("Подтвердите замечания к данным Excel"),
                "{failure}"
            );
            assert_eq!(read_head(&folder).unwrap(), Some(expected_generation));
            if let Some(amounts) = previous_amounts {
                assert_eq!(
                    read(&runtime, &ws, "after rejected candidate", amounts),
                    previous_quality.clone().unwrap()
                );
            }
            confirm.accept_quality = true;
        }
        let applied = runtime
            .apply_parts_import(&ws, file, &options, id, &review.review_token, &confirm)
            .unwrap();
        assert_eq!(applied.changed_count, 1);
        let state = read(&runtime, &ws, label, expected_amounts);
        let new_head = read_head(&folder).unwrap();
        let repeat = runtime
            .preview_parts_import(&ws, file, &options, id)
            .unwrap();
        assert_eq!(repeat.changed_count, 0);
        let repeated = runtime
            .apply_parts_import(&ws, file, &options, id, &repeat.review_token, &confirm)
            .unwrap();
        assert_eq!(repeated.changed_count, 0);
        assert_eq!(read_head(&folder).unwrap(), new_head);
        previous_amounts = Some(expected_amounts);
        previous_quality = Some(state.clone());
        warnings.push(state);
    }
    drop(runtime);
    runtime = Runtime::new(profile).unwrap();
    let current = runtime.status().unwrap();
    warnings.push(read(
        &runtime,
        &current.workspace_token,
        "restart",
        [Some(30.), Some(50.), Some(80.)],
    ));
    assert_eq!(
        warnings,
        [
            (true, 1, vec![1, 0, 1]),
            (true, 1, vec![1, 0, 1]),
            (true, 2, vec![1, 1, 1]),
            (true, 1, vec![0, 1, 1]),
            (true, 1, vec![0, 1, 1]),
        ],
        "saved diagnostics must follow the replaced source and survive restart"
    );
}

#[test]
fn f32_nullable_quantity_preserves_amount_and_quality_from_actual_excel() {
    use crate::storage::{
        shared_runtime::{PartsImportConfirmation, PartsWorkbook},
        DailyChangesRequest, DailySummaryRequest, ImportConfirmation, ImportJob,
    };
    use analiz_import_core::{Limits, StageArea};
    use std::sync::atomic::AtomicBool;
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn xlsx(path: &Path, rows: &[[&str; 3]]) {
        let mut zip = ZipWriter::new(File::create(path).unwrap());
        zip.start_file("xl/worksheets/sheet1.xml", SimpleFileOptions::default())
            .unwrap();
        write!(zip, "<worksheet><sheetData>").unwrap();
        let heading = ["Работа", "Количество", "Сумма"];
        for (index, row) in std::iter::once(&heading).chain(rows).enumerate() {
            let n = index + 1;
            write!(zip, "<row r=\"{n}\">").unwrap();
            for (col, value) in ['A', 'B', 'C'].into_iter().zip(row) {
                if !value.is_empty() {
                    write!(
                        zip,
                        "<c r=\"{col}{n}\" t=\"inlineStr\"><is><t>{value}</t></is></c>"
                    )
                    .unwrap();
                }
            }
            write!(zip, "</row>").unwrap();
        }
        write!(zip, "</sheetData></worksheet>").unwrap();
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

    let (root, folder, first) = fixture();
    activate_fixture(root.path(), &folder, first);
    let profile = root.path().join("nullable-client");
    let runtime = Runtime::new(profile.clone()).unwrap();
    let active = connect_runtime(&runtime, &folder);
    let ws = active.workspace_token;
    let sources = runtime.parts_import_sources(&ws).unwrap();
    let first_day = "2024-01-06";
    let amount_only_day = "2024-01-07";
    let zero_day = "2024-01-08";
    let confirmation = PartsImportConfirmation {
        accept_updated_clients: false,
        accept_quality: true,
        replace_part: true,
        accept_other_source: true,
    };
    let replace_a = root.path().join("a-replacement.xlsx");
    xlsx(
        &replace_a,
        &[
            ["Север", "15", "100"],
            ["Монтаж", "10", "100"],
            ["Монтаж", "5", ""],
        ],
    );
    let save = |path: &Path, source: usize, date: &str| {
        let options = manual_options(&[date]);
        let source = &sources[source].id;
        let file = path.to_str().unwrap();
        let review = runtime
            .preview_parts_import(&ws, file, &options, source)
            .unwrap();
        runtime
            .apply_parts_import(
                &ws,
                file,
                &options,
                source,
                &review.review_token,
                &confirmation,
            )
            .unwrap();
        review
    };
    for (file, source, date, rows) in [
        (
            "a.xlsx",
            0,
            first_day,
            &[
                ["Север", "15", ""],
                ["Монтаж", "10", "100"],
                ["Монтаж", "5", ""],
            ][..],
        ),
        (
            "b-first.xlsx",
            1,
            first_day,
            &[["Север", "0", "60"], ["Монтаж", "", "60"]][..],
        ),
        (
            "b-next.xlsx",
            1,
            amount_only_day,
            &[["Север", "0", "60"], ["Монтаж", "", "60"]][..],
        ),
        (
            "a-zero.xlsx",
            0,
            zero_day,
            &[["Север", "0", "0"], ["Монтаж", "0", "0"]][..],
        ),
    ] {
        let path = root.path().join(file);
        xlsx(&path, rows);
        let review = save(&path, source, date);
        assert_eq!(review.changed_count, 1);
        if source == 1 {
            assert_eq!(
                (
                    review.quality.rows,
                    review.quality.invalid,
                    review.quality.issues
                ),
                (1, 0, 1)
            );
        }
    }
    let b_contents = |runtime: &Runtime, token: &str| {
        runtime
            .execute_cached_read(Some(token), None, |store| {
                let conn = store.connect()?;
                Ok(conn.query_row(
                    "SELECT count,amount,issues,hex(content_sha256)
            FROM daily_report_part_rows JOIN daily_report_part_quality USING(day,source_id)
            JOIN daily_report_parts USING(day,source_id) WHERE day=?1 AND source_id=?2",
                    [first_day, &sources[1].id],
                    |r| {
                        Ok((
                            r.get::<_, Option<f64>>(0)?,
                            r.get::<_, f64>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                        ))
                    },
                )?)
            })
            .unwrap()
    };
    let replace_b = root.path().join("b-replacement.xlsx");
    xlsx(&replace_b, &[["Север", "00", "60"], ["Монтаж", "", "60"]]);
    let previous_b = b_contents(&runtime, &ws);
    // "00" and "0" in the control row produce the same facts and quality.
    let before = read_head(&folder).unwrap();
    let review = save(&replace_b, 1, first_day);
    assert_eq!((review.replacement_count, review.changed_count), (0, 0));
    assert_eq!(read_head(&folder).unwrap(), before);
    assert_eq!(b_contents(&runtime, &ws), previous_b);

    let edited_b = root.path().join("b-edited.xlsx");
    xlsx(&edited_b, &[["Север", "0", "61"], ["Монтаж", "", "61"]]);
    let edit = save(&edited_b, 1, first_day);
    assert_eq!((edit.replacement_count, edit.changed_count), (1, 1));
    assert_eq!(b_contents(&runtime, &ws).1, 61.);
    let review = save(&replace_b, 1, first_day);
    assert_eq!((review.replacement_count, review.changed_count), (1, 1));
    let b_before = b_contents(&runtime, &ws);
    assert_eq!(b_before, previous_b);
    assert_eq!((b_before.0, b_before.1), (None, 60.));
    assert!(b_before.2.contains("Количество не указано: сумма учтена"));
    let review = save(&replace_a, 0, first_day);
    assert_eq!((review.replacement_count, review.changed_count), (1, 1));
    assert_eq!(b_contents(&runtime, &ws), b_before);
    assert_eq!(save(&replace_a, 0, first_day).changed_count, 0);
    drop(runtime);
    let runtime = Runtime::new(profile).unwrap();
    let current = runtime.status().unwrap();
    let token = Some(current.workspace_token.as_str());
    assert_eq!(b_contents(&runtime, &current.workspace_token), b_before);
    runtime
        .execute(token, Access::CachedIndex, |store| {
            let revision = store.revision()?;
            store.index_unified_startup_page(
                revision,
                "day".into(),
                None,
                20,
                &crate::storage::ManagementJob::new(),
            )?;
            store.analysis_index_settings(revision)
        })
        .unwrap();
    let captured = runtime.execute_cached_read(token,None,|store| {
        let revision = store.revision()?;
        let mut result = Vec::new();
        for date in [first_day, amount_only_day, zero_day, "2024-01-09"] {
            let query: DailySummaryRequest = serde_json::from_value(json!({"revision":revision,"data":{},
                "organizations":["Север"],"base":{"from":date,"to":date},"current":{"from":date,"to":date}})).unwrap();
            let summary = store.analysis_daily_summary(&query,&[],&[],None)?.current;
            assert_eq!(summary.quantity_missing_rows, date==first_day || date==amount_only_day);
            let request: DailyChangesRequest = serde_json::from_value(json!({
                "scope":{"revision":revision,"data":{},"organizations":["Север"],
                "base":{"from":date,"to":date},"current":{"from":date,"to":date}},
                "metric":"amount","percent":0,"min_count":0,"min_amount":0,
                "kind":"all","search":"","sort":"delta","page":0
            })).unwrap();
            let csv = root.path().join(format!("{date}.csv"));
            store.analysis_daily_summary_csv(&request, &csv, None)?;
            let csv = fs::read_to_string(csv).unwrap();
            for expected in match date {
                d if d==first_day => vec![r#""Итого";"160";"15";"100";"10,666666666666666";"По доступным данным""#,
                    r#""Север";"160";"15";"100";"10";"частичные данные, есть строки без количества и без суммы""#],
                d if d==amount_only_day => vec![r#""Итого";"60";"";"100";""#],
                d if d==zero_day => vec![r#""Итого";"0";"0";"";""#],
                _ => vec![r#""Итого";"";"";"";""#],
            } {
                assert!(csv.contains(expected), "{date}: {expected}\n{csv}");
            }

            let output = (summary.report_rows,summary.priced_rows,summary.available_total.count,
                summary.available_total.amount,summary.available_total.average);
            println!("saved {date} = {output:?}");
            result.push(output);
        }
        Ok(result)
    }).unwrap();
    assert_eq!(
        captured,
        [
            (3, 2, Some(15.), Some(160.), Some(10.)),
            (1, 1, None, Some(60.), None),
            (1, 1, Some(0.), Some(0.), None),
            (0, 0, None, None, None)
        ]
    );

    // The personal switch owns selecting a verified candidate. Exercise the
    // ordinary importer independently against a copy with that same schema.
    let old = Storage::new(root.path().join("personal-v4")).unwrap();
    let old_revision = old.revision().unwrap();
    let mut private_v6 = Storage::new(root.path().join("personal-v6")).unwrap();
    Storage::prepare_report_parts_v6_copy(&old.db_path(), &private_v6.db_path()).unwrap();
    private_v6.parts_checkout = true;
    assert!(!old.supports_nullable_daily_quantity().unwrap());
    assert!(private_v6.supports_nullable_daily_quantity().unwrap());
    let legacy_opener = Storage::new(root.path().join("personal-v6")).unwrap();
    assert!(legacy_opener
        .revision()
        .unwrap_err()
        .contains("новее поддерживаемой"));
    let area = StageArea::open(root.path().join("personal-stages")).unwrap();
    let cancel = AtomicBool::new(false);
    let source = root.path().join("b-next.xlsx");
    let PartsWorkbook::Legacy { options } = manual_options(&[amount_only_day]) else {
        unreachable!()
    };
    let mut stage = area
        .ingest(&source, Limits::default(), &cancel, |_| {})
        .unwrap();
    stage.retain_amount_without_quantity();
    stage.convert_legacy(&options, &cancel, |_| {}).unwrap();
    let prepared = stage.prepare(&cancel, |_| {}).unwrap();
    let preview = private_v6.preview_import(&prepared).unwrap();
    let report = prepared.next_report(0).unwrap().unwrap();
    let rows = prepared.rows(&report, 0).unwrap();
    assert_eq!(
        (rows.len(), rows[0].count, rows[0].amount),
        (1, None, Some(60.))
    );

    // This handle still represents a shared parts checkout. The personal
    // startup stack must grant a separate writable v6 handle before Apply.
    let rejected = private_v6
        .apply_import(
            &prepared,
            &preview,
            ImportConfirmation {
                accept_quality: true,
                ..Default::default()
            },
            &ImportJob::new(),
            |_| {},
        )
        .unwrap_err();
    assert!(rejected.contains("с указанием источника"));
    assert_eq!(private_v6.revision().unwrap(), old_revision);
    assert_eq!(old.revision().unwrap(), old_revision);
}

#[test]
fn legacy_replacement_without_backup_requires_review_and_keeps_one_active_day() {
    use crate::storage::shared_runtime::LegacyReplacementChoice::WithoutBackup;
    let (root, folder, runtime, active) = legacy_replacement_fixture(false, true);
    let ws = &active.workspace_token;
    let sources = runtime.parts_import_sources(ws).unwrap();
    let a = root.path().join("replacement-a.xlsx");
    manual_workbook(&a, "СМУ16", &[("Работа", Some(100))]);
    let mut options = manual_options(&[DAY]);
    if let crate::storage::shared_runtime::PartsWorkbook::Legacy { options } = &mut options {
        options.organizations = analiz_import_core::WideOptions::default().organizations;
    }
    let file = a.to_str().unwrap();
    let before = read_head(&folder).unwrap();
    let revision = runtime
        .execute(Some(ws), Access::Read, |store| store.revision())
        .unwrap();
    assert!(runtime
        .preview_parts_import(ws, file, &options, &sources[0].id)
        .err()
        .unwrap()
        .contains("без источника"));
    let review = runtime
        .preview_legacy_replacement(ws, file, &options, &sources[0].id)
        .unwrap();
    let legacy = review.legacy_replacement.unwrap();
    assert_eq!(
        (
            legacy.report_id.as_str(),
            legacy.day.as_str(),
            legacy.previous_amount,
            legacy.active_amount
        ),
        ("legacy-day", DAY, None, Some(100.))
    );
    assert_eq!(
        review
            .legacy_previous_incomplete_amount
            .as_ref()
            .unwrap()
            .known_amount,
        Some(160.)
    );
    assert!(review.sample_days[0].combined_incomplete_amount.is_none());
    assert_eq!(legacy.missing_source, sources[1].name);

    let unknown = root.path().join("replacement-unknown.xlsx");
    manual_workbook(&unknown, "СМУ16", &[("Работа", None)]);
    let incomplete = runtime
        .preview_legacy_replacement(ws, unknown.to_str().unwrap(), &options, &sources[0].id)
        .unwrap();
    assert_eq!(
        incomplete
            .legacy_replacement
            .as_ref()
            .unwrap()
            .active_amount,
        None
    );
    assert!(incomplete.sample_days[0]
        .combined_incomplete_amount
        .as_ref()
        .unwrap()
        .known_amount
        .is_none());
    assert_eq!(read_head(&folder).unwrap(), before);
    assert_eq!(
        runtime
            .execute(Some(ws), Access::Read, |store| store.revision())
            .unwrap(),
        revision
    );
    let confirmation = legacy_replacement_confirmation();
    assert!(runtime
        .apply_parts_import(
            ws,
            file,
            &options,
            &sources[0].id,
            &review.review_token,
            &confirmation
        )
        .is_err());
    assert_eq!(read_head(&folder).unwrap(), before);

    runtime
        .execute(Some(ws), Access::Read, |store| {
            store
                .connect()?
                .execute_batch(
                    "CREATE TRIGGER fail_replacement BEFORE INSERT ON daily_report_parts
            BEGIN SELECT RAISE(ABORT,'replacement fault'); END;",
                )
                .map_err(err)
        })
        .unwrap();
    let apply = || {
        runtime.apply_legacy_replacement(
            WorkbookInput {
                workspace: ws,
                source: file,
                options: &options,
                source_id: &sources[0].id,
            },
            &review.review_token,
            &confirmation,
            &WithoutBackup,
        )
    };
    let original_workbook = fs::read(file).unwrap();
    manual_workbook(Path::new(file), "СМУ16", &[("Работа", Some(101))]);
    assert!(apply().err().unwrap().contains("Повторите предпросмотр"));
    assert_eq!(read_head(&folder).unwrap(), before);
    fs::write(file, original_workbook).unwrap();
    assert!(apply().err().unwrap().contains("replacement fault"));
    assert_eq!(read_head(&folder).unwrap(), before);
    runtime
        .execute(Some(ws), Access::Read, |store| {
            let db = store.connect()?;
            assert_eq!(legacy_amount(&db), 160);
            db.execute_batch("DROP TRIGGER fail_replacement")
                .map_err(err)
        })
        .unwrap();
    let private_root = root.path().join("replacement-client");
    let paths_before: std::collections::BTreeSet<_> = fs::read_dir(&private_root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    apply().unwrap();
    let new = read_head(&folder).unwrap();
    assert_eq!(new.unwrap().number, before.unwrap().number + 1);
    assert!(apply().is_err());
    assert_eq!(read_head(&folder).unwrap(), new);
    assert_eq!(
        fs::read_dir(&private_root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<std::collections::BTreeSet<_>>(),
        paths_before
    );
    assert_composed(&runtime, &runtime.status().unwrap(), 1, 100.);

    let b = root.path().join("replacement-b.xlsx");
    manual_workbook(&b, "СМУ16", &[("Работа", Some(60))]);
    let b = b.to_str().unwrap();
    let next = runtime
        .preview_parts_import(ws, b, &options, &sources[1].id)
        .unwrap();
    runtime
        .apply_parts_import(
            ws,
            b,
            &options,
            &sources[1].id,
            &next.review_token,
            &crate::storage::shared_runtime::PartsImportConfirmation {
                accept_other_source: true,
                ..confirmation
            },
        )
        .unwrap();
    assert_composed(&runtime, &runtime.status().unwrap(), 2, 160.);
}

#[test]
fn legacy_replacement_wide_backup_must_survive_until_publication() {
    use crate::storage::shared_runtime::{LegacyReplacementChoice::WithBackup, PartsWorkbook};
    let (root, folder, runtime, active) = legacy_replacement_fixture(false, false);
    let ws = &active.workspace_token;
    let a = runtime.parts_import_sources(ws).unwrap().remove(0).id;
    let file = root.path().join("replacement-wide.xlsx");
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
    let options = PartsWorkbook::Wide {
        options: Default::default(),
    };
    let review = runtime
        .preview_legacy_replacement(ws, file, &options, &a)
        .unwrap();
    let backup = root.path().join("before-replacement.sqlite3");
    let choice = WithBackup {
        destination: backup.to_str().unwrap().into(),
    };
    let apply = |runtime: &Runtime, ws: &str, review_token: &str| {
        runtime.apply_legacy_replacement(
            WorkbookInput {
                workspace: ws,
                source: file,
                options: &options,
                source_id: &a,
            },
            review_token,
            &legacy_replacement_confirmation(),
            &choice,
        )
    };
    let before = read_head(&folder).unwrap();
    fs::write(&backup, b"not a backup").unwrap();
    assert!(apply(&runtime, ws, &review.review_token).is_err());
    assert_eq!(fs::read(&backup).unwrap(), b"not a backup");
    assert_eq!(read_head(&folder).unwrap(), before);
    fs::remove_file(&backup).unwrap();

    let peer = Runtime::new(root.path().join("replacement-peer")).unwrap();
    let peer_state = connect_runtime(&peer, &folder);
    peer.rename_parts_source(
        &peer_state.workspace_token,
        peer_state.generation.unwrap(),
        &a,
        "Подрядчик",
    )
    .unwrap();
    let winner = read_head(&folder).unwrap();
    assert!(apply(&runtime, ws, &review.review_token).is_err());
    assert!(!backup.exists());
    assert_eq!(read_head(&folder).unwrap(), winner);
    let active = runtime.status().unwrap();
    let ws = &active.workspace_token;
    let review = runtime
        .preview_legacy_replacement(ws, file, &options, &a)
        .unwrap();

    let lock = lock_publication(&folder).unwrap();
    assert!(apply(&runtime, ws, &review.review_token).is_err());
    assert!(runtime.status().unwrap().pending);
    assert_eq!(read_head(&folder).unwrap(), winner);
    let reserved =
        Connection::open_with_flags(&backup, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(legacy_amount(&reserved), 160);
    drop(reserved);
    drop(lock);
    let moved = root.path().join("moved-replacement.sqlite3");
    fs::rename(&backup, &moved).unwrap();
    drop(runtime);
    let restarted = Runtime::new(root.path().join("replacement-client")).unwrap();
    assert!(restarted.sync().unwrap().pending);
    assert_eq!(read_head(&folder).unwrap(), winner);
    fs::write(&backup, b"changed since review").unwrap();
    assert!(restarted.sync().unwrap().pending);
    assert_eq!(read_head(&folder).unwrap(), winner);
    fs::remove_file(&backup).unwrap();
    fs::rename(&moved, &backup).unwrap();
    let after = restarted.sync().unwrap();
    assert!(!after.pending);
    assert_composed(&restarted, &after, 1, 2.);
    assert_eq!(
        legacy_amount(
            &Connection::open_with_flags(&backup, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap()
        ),
        160
    );
}

#[test]
fn legacy_replacement_cannot_remove_a_surviving_diagnostics_anchor() {
    let (root, folder, runtime, active) = legacy_replacement_fixture(true, false);
    let ws = &active.workspace_token;
    let a = runtime.parts_import_sources(ws).unwrap().remove(0).id;
    let file = root.path().join("anchored-wide.xlsx");
    crate::storage::import_wide_apply_tests::fixture_at(
        &file,
        1,
        false,
        false,
        false,
        DAY,
        "Работа",
    );
    let options = crate::storage::shared_runtime::PartsWorkbook::Wide {
        options: Default::default(),
    };
    let before = read_head(&folder).unwrap();
    assert!(runtime
        .preview_legacy_replacement(ws, file.to_str().unwrap(), &options, &a)
        .err()
        .unwrap()
        .contains("связан с общими замечаниями"));
    assert_eq!(read_head(&folder).unwrap(), before);
    runtime.execute(Some(ws), Access::Read, |store| {
        let db = store.connect()?;
        assert_eq!(legacy_amount(&db), 160);
        assert_eq!(db.query_row("SELECT anchor_id FROM report_source_diagnostic_links WHERE report_id='adjacent'",
            [], |r| r.get::<_, String>(0)).map_err(err)?, "legacy-day");
        assert_eq!(db.query_row("SELECT json_extract(CAST(json AS TEXT),'$.sourceIssues[0].reason') FROM reports WHERE id='legacy-day'",
            [], |r| r.get::<_, String>(0)).map_err(err)?, "Замечание соседнего дня");
        Ok(())
    }).unwrap();
}
