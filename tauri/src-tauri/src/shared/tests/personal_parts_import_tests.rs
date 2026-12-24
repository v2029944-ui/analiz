use super::*;
use crate::storage::shared_runtime::WorkbookInput;
use crate::storage::{DailyChangesRequest, DailyFilterContextRequest, DailySummaryRequest};
use analiz_import_core::{LegacyOptions, TripleMapping};
use serde_json::{json, Value};
use zip::{write::SimpleFileOptions, ZipWriter};

const DAY: &str = "2024-01-06";
const NEXT: &str = "2024-01-07";
const ORG: &str = "Север";

type Row<'a> = [&'a str; 3];

fn workbook(path: &Path, days: &[&[Row<'_>]]) {
    let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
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
    zip.start_file("xl/worksheets/sheet1.xml", SimpleFileOptions::default())
        .unwrap();
    write!(zip, "<worksheet><sheetData>").unwrap();
    let heading = ["Работа", "Количество", "Сумма"];
    for offset in 0..=days.iter().map(|rows| rows.len()).max().unwrap() {
        let number = offset + 1;
        write!(zip, "<row r=\"{number}\">").unwrap();
        for (day, rows) in days.iter().enumerate() {
            let row = if offset == 0 {
                &heading
            } else if let Some(row) = rows.get(offset - 1) {
                row
            } else {
                continue;
            };
            for (col, cell) in row.iter().enumerate().filter(|(_, cell)| !cell.is_empty()) {
                let letter = char::from(b'A' + (day * 3 + col) as u8);
                write!(
                    zip,
                    "<c r=\"{letter}{number}\" t=\"inlineStr\"><is><t>{cell}</t></is></c>"
                )
                .unwrap();
            }
        }
        write!(zip, "</row>").unwrap();
    }
    write!(zip, "</sheetData></worksheet>").unwrap();
    zip.finish().unwrap();
}

fn options(days: &[&str]) -> PartsWorkbook {
    PartsWorkbook::Legacy {
        options: LegacyOptions {
            sheet: "xl/worksheets/sheet1.xml".into(),
            kind: "day".into(),
            start: days[0].into(),
            organizations: [ORG.into(), "Юг".into(), "Запад".into(), "Восток".into()],
            period_dates: Some(days.iter().map(|day| (*day).into()).collect()),
            mappings: Some(
                (0..days.len() as u32)
                    .map(|i| TripleMapping {
                        header_row: 1,
                        work_col: i * 3 + 1,
                        count_col: i * 3 + 2,
                        amount_col: i * 3 + 3,
                    })
                    .collect(),
            ),
        },
    }
}

fn fixture() -> (
    tempfile::TempDir,
    PathBuf,
    AppRestoreLock,
    Runtime,
    Vec<PartsSource>,
) {
    fixture_with_legacy_reports(json!([]))
}

fn fixture_with_legacy_reports(
    reports: Value,
) -> (
    tempfile::TempDir,
    PathBuf,
    AppRestoreLock,
    Runtime,
    Vec<PartsSource>,
) {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("personal-v2");
    let legacy = Storage::new(root.path().join("legacy")).unwrap();
    legacy.save(json!({"reports":reports,"settings":{"orgNames":[ORG,"Юг","Запад","Восток"],"groups":[],"catalog":[]}})).unwrap();
    fs::create_dir(&profile).unwrap();
    let reserve = root.path().join("v4-reserve.sqlite3");
    legacy.backup_sqlite_verified(&reserve).unwrap();
    Storage::prepare_report_parts_v6_copy(&reserve, &profile.join("reports.sqlite3")).unwrap();
    let (lease, restored) = AppRestoreLock::acquire_for_startup(&profile).unwrap();
    assert!(restored.is_none());
    let runtime = Runtime::new(profile.clone()).unwrap();
    runtime.bind_personal_excel(&lease).unwrap();
    let token = runtime.status().unwrap().workspace_token;
    let sources = runtime.personal_excel_sources(&lease, &token).unwrap();
    (root, profile, lease, runtime, sources)
}

fn invoke(
    runtime: &Runtime,
    lease: &AppRestoreLock,
    token: &str,
    file: &Path,
    days: &[&str],
    source_id: &str,
    expected: Option<(&str, &PartsImportConfirmation)>,
) -> Result<PartsImportReview, String> {
    runtime.review_personal_excel(
        lease,
        WorkbookInput {
            workspace: token,
            source: file.to_str().unwrap(),
            options: &options(days),
            source_id,
        },
        PersonalLegacyReplacement::None,
        expected,
        &ImportJob::new(),
        |root| {
            let profile = root.canonicalize().map_err(err)?;
            if file.canonicalize().map_err(err)?.parent() != Some(profile.as_path()) {
                return Err("Fixture outside personal profile".into());
            }
            Ok(())
        },
    )
}

fn named_sources(sources: &[PartsSource]) -> Vec<(&str, &str)> {
    sources
        .iter()
        .map(|source| (source.id.as_str(), source.name.as_str()))
        .collect()
}

const CONFIRM: PartsImportConfirmation = PartsImportConfirmation {
    replace_part: true,
    accept_other_source: false,
    accept_quality: true,
    accept_updated_clients: false,
};

const CONFIRM_BOTH: PartsImportConfirmation = PartsImportConfirmation {
    accept_other_source: true,
    ..CONFIRM
};

fn revision(runtime: &Runtime, token: &str) -> i64 {
    runtime
        .execute(Some(token), Access::PersonalOnly, Storage::revision)
        .unwrap()
}

#[test]
fn personal_legacy_day_replacement_requires_exact_consent_and_preserves_b_on_a_update() {
    for with_backup in [false, true] {
        let old = json!({"id":"old-day","type":"day","start":DAY,"end":DAY,
            "rows":[{"organization":ORG,"work":"Монтаж","count":2,"amount":80}]});
        let neighbor = json!({"id":"neighbor","type":"day","start":NEXT,"end":NEXT,
            "rows":[{"organization":ORG,"work":"Монтаж","count":2,"amount":999}]});
        let (root, profile, lease, runtime, sources) =
            fixture_with_legacy_reports(json!([old, neighbor]));
        let state = runtime.status().unwrap();
        let token = &state.workspace_token;
        let original = runtime
            .execute(Some(token), Access::Read, Storage::load)
            .unwrap();
        let before = revision(&runtime, token);
        let a = profile.join("a.xlsx");
        let b = profile.join("b.xlsx");
        let update = profile.join("updated-a.xlsx");
        workbook(&a, &[&[[ORG, "15", "100"], ["Монтаж", "15", "100"]]]);
        workbook(&b, &[&[[ORG, "0", "60"], ["Монтаж", "", "60"]]]);
        workbook(&update, &[&[[ORG, "15", "130"], ["Монтаж", "15", "130"]]]);

        let selected = &sources[0].id;
        let run = |workspace: &str, path: &Path, id: &str, replacement, confirmed| {
            runtime.review_personal_excel(
                &lease,
                WorkbookInput {
                    workspace,
                    source: path.to_str().unwrap(),
                    options: &options(&[DAY]),
                    source_id: id,
                },
                replacement,
                confirmed,
                &ImportJob::new(),
                |_| Ok(()),
            )
        };
        assert!(
            run(token, &a, selected, PersonalLegacyReplacement::None, None)
                .err()
                .unwrap()
                .contains("дневной отчёт без источника")
        );
        let preview = run(
            token,
            &a,
            selected,
            PersonalLegacyReplacement::Preview,
            None,
        )
        .unwrap();
        let day = preview.legacy_replacement.as_ref().unwrap();
        assert_eq!(
            (
                day.report_id.as_str(),
                day.day.as_str(),
                day.previous_amount,
                day.active_amount
            ),
            ("old-day", DAY, Some(80.), Some(100.))
        );
        let original_digest = runtime
            .execute(Some(token), Access::Read, |store| {
                report_digest(&store.connect()?, day)
            })
            .unwrap();
        let expected = Some((preview.review_token.as_str(), &CONFIRM));
        let backup = root
            .path()
            .canonicalize()
            .unwrap()
            .join("before-day.sqlite3");
        let choice = if with_backup {
            LegacyReplacementChoice::WithBackup {
                destination: backup.to_str().unwrap().into(),
            }
        } else {
            LegacyReplacementChoice::WithoutBackup
        };
        let apply = PersonalLegacyReplacement::Apply(&choice);
        assert!(run(token, &a, selected, apply, None).is_err());
        assert!(run(
            token,
            &a,
            selected,
            PersonalLegacyReplacement::None,
            expected
        )
        .is_err());
        assert!(run(token, &a, &sources[1].id, apply, expected).is_err());
        assert!(run(token, &update, selected, apply, expected).is_err());
        assert!(run("another-profile", &a, selected, apply, expected).is_err());
        assert!(!backup.exists());

        let pending = profile.join(".analiz-restore-pending.json");
        fs::write(&pending, "unreadable fixture request").unwrap();
        assert!(run(token, &a, selected, apply, expected).is_err());
        fs::remove_file(&pending).unwrap();
        let cancelled = ImportJob::new();
        assert!(cancelled.cancel());
        assert!(runtime
            .review_personal_excel(
                &lease,
                WorkbookInput {
                    workspace: token,
                    source: a.to_str().unwrap(),
                    options: &options(&[DAY]),
                    source_id: selected,
                },
                apply,
                expected,
                &cancelled,
                |_| Ok(())
            )
            .is_err());

        if with_backup {
            fs::write(&backup, b"previous backup").unwrap();
            assert!(run(token, &a, selected, apply, expected).is_err());
            assert_eq!(fs::read(&backup).unwrap(), b"previous backup");
            fs::remove_file(&backup).unwrap();
        } else {
            let fault = Connection::open(profile.join("reports.sqlite3")).unwrap();
            fault
                .execute_batch(
                    "CREATE TRIGGER reject_day_part BEFORE INSERT ON daily_report_parts
                BEGIN SELECT RAISE(ABORT,'synthetic error after replacing old day'); END;",
                )
                .unwrap();
            assert!(run(token, &a, selected, apply, expected)
                .err()
                .unwrap()
                .contains("synthetic error after replacing old day"));
            fault
                .execute_batch("DROP TRIGGER reject_day_part;")
                .unwrap();
        }
        assert_eq!(
            runtime
                .execute(Some(token), Access::Read, Storage::load)
                .unwrap(),
            original
        );
        assert_eq!(revision(&runtime, token), before);

        let saved = run(token, &a, selected, apply, expected).unwrap();
        assert_eq!(saved.changed_count, 1);
        assert!(
            run(token, &a, selected, apply, expected).is_err(),
            "a confirmation may only replace its original day"
        );
        let backup_bytes = if with_backup {
            let copy =
                Connection::open_with_flags(&backup, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .unwrap();
            assert_eq!(read_model::revision(&copy).unwrap(), before);
            assert_eq!(report_digest(&copy, day).unwrap(), original_digest);
            drop(copy);
            Some(fs::read(&backup).unwrap())
        } else {
            assert!(!backup.exists());
            None
        };
        let save = |path, id| {
            let ready = invoke(&runtime, &lease, token, path, &[DAY], id, None).unwrap();
            invoke(
                &runtime,
                &lease,
                token,
                path,
                &[DAY],
                id,
                Some((&ready.review_token, &CONFIRM_BOTH)),
            )
            .unwrap()
        };
        assert_eq!(save(&b, &sources[1].id).changed_count, 1);
        let interim = runtime
            .execute(Some(token), Access::Read, |store| {
                store
                    .connect()?
                    .query_row(
                        "SELECT sum(amount),sum(count) FROM daily_report_part_rows WHERE day=?1",
                        [DAY],
                        |row| Ok((row.get::<_, f64>(0)?, row.get::<_, f64>(1)?)),
                    )
                    .map_err(err)
            })
            .unwrap();
        assert_eq!(interim, (160., 15.));
        assert_eq!(save(&update, selected).replacement_count, 1);
        assert_eq!(save(&update, selected).changed_count, 0);
        let final_revision = revision(&runtime, token);
        drop(runtime);
        drop(lease);

        let (lease, _) = AppRestoreLock::acquire_for_startup(&profile).unwrap();
        let reopened = Runtime::new(profile).unwrap();
        reopened.bind_personal_excel(&lease).unwrap();
        let token = reopened.status().unwrap().workspace_token;
        reopened
            .execute(Some(&token), Access::CachedIndex, |store| {
                store.index_unified_startup_page(
                    final_revision,
                    "day".into(),
                    None,
                    20,
                    &crate::storage::ManagementJob::new(),
                )?;
                store.analysis_index_settings(final_revision)
            })
            .unwrap();
        reopened.execute_cached_read(Some(&token), None, |store| {
            let c = store.connect()?;
            let kept: (i64, i64) = c.query_row("SELECT sum(id='old-day'),sum(id='neighbor') FROM reports",
                [], |row| Ok((row.get(0)?, row.get(1)?))).map_err(err)?;
            assert_eq!(kept, (0, 1));
            let row: (Option<f64>, f64, String) = c.query_row(
                "SELECT r.count,r.amount,q.issues FROM daily_report_part_rows r
                 JOIN daily_report_part_quality q USING(day,source_id) WHERE day=?1 AND source_id=?2",
                rusqlite::params![DAY, sources[1].id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).map_err(err)?;
            assert_eq!((row.0, row.1), (None, 60.));
            assert!(row.2.contains("Количество не указано"));
            let query: DailySummaryRequest = serde_json::from_value(json!({"revision":final_revision,"data":{},
                "organizations":[ORG],"base":{"from":DAY,"to":DAY},"current":{"from":DAY,"to":DAY}})).unwrap();
            let total = store.analysis_daily_summary(&query, &[], &[], None)?.current.available_total;
            assert_eq!((total.amount, total.count), (Some(190.), Some(15.)));
            Ok(())
        }).unwrap();
        if let Some(bytes) = backup_bytes {
            assert_eq!(fs::read(&backup).unwrap(), bytes);
        }
    }
}

#[test]
#[ignore = "manual A/B XLSX load and daily summary benchmark"]
fn preview_ab_large_history() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("preview");
    let open = || {
        let lease = AppRestoreLock::acquire_parts_only(&profile).unwrap();
        let runtime =
            Runtime::with_parts_only(profile.clone(), root.path().join("private"), &lease).unwrap();
        let token = runtime.status().unwrap().workspace_token;
        (lease, runtime, token)
    };
    let (lease, runtime, token) = open();
    let names = [ORG, "Юг", "Запад", "Восток"].map(str::to_owned);
    runtime
        .rename_organizations(
            &lease,
            Some(&token),
            revision(&runtime, &token),
            &names,
            &root.path().join("before-rename.sqlite3"),
            &crate::storage::ManagementJob::new(),
        )
        .unwrap();
    let sources = runtime.personal_excel_sources(&lease, &token).unwrap();
    let works: Vec<_> = (1..=2000).map(|i| format!("Работа {i}")).collect();
    let dates: Vec<_> = (1..=28).map(|d| format!("2024-01-{d:02}")).collect();
    let mut elapsed = std::time::Duration::ZERO;
    for (source, amount, sum) in [(&sources[0], "12", "24000"), (&sources[1], "3", "6000")] {
        let path = profile.join(format!("{}.xlsx", source.id));
        let mut rows = vec![[ORG, "2000", sum]];
        rows.extend(works.iter().map(|name| [name.as_str(), "1", amount]));
        workbook(&path, &[rows.as_slice(); 7]);
        for week in dates.chunks(7) {
            let days: Vec<_> = week.iter().map(String::as_str).collect();
            let start = std::time::Instant::now();
            let review = invoke(&runtime, &lease, &token, &path, &days, &source.id, None).unwrap();
            let saved = invoke(
                &runtime,
                &lease,
                &token,
                &path,
                &days,
                &source.id,
                Some((&review.review_token, &CONFIRM_BOTH)),
            )
            .unwrap();
            assert_eq!(saved.changed_count, 7);
            elapsed += start.elapsed();
        }
    }
    drop(runtime);
    drop(lease);
    let start = std::time::Instant::now();
    let (_lease, runtime, token) = open();
    let rev = revision(&runtime, &token);
    runtime
        .execute(Some(&token), Access::CachedIndex, |store| {
            store.analysis_index_settings(rev)
        })
        .unwrap();
    println!(
        "AB 112000 rows preview + commit {elapsed:?}, restart + index {:?}",
        start.elapsed()
    );
    runtime
        .execute_cached_read(Some(&token), None, |store| {
            for (data, amount, count) in [
                (json!({}), 420000., 56000.),
                (json!({"source_id":sources[0].id}), 336000., 28000.),
                (json!({"source_id":sources[1].id}), 84000., 28000.),
            ] {
                let query: DailySummaryRequest = serde_json::from_value(json!({
                "revision":rev, "data":data, "organizations":[ORG],
                "base":{"from":dates[0],"to":dates[13]}, "current":{"from":dates[14],"to":dates[27]}
            })).unwrap();
                let mut durations = Vec::new();
                for _ in 0..5 {
                    let start = std::time::Instant::now();
                    let result = store.analysis_daily_summary(&query, &[], &[], None)?;
                    durations.push(start.elapsed());
                    for period in [result.base, result.current] {
                        assert_eq!(period.available_total.count, Some(count));
                        assert_eq!(period.available_total.amount, Some(amount));
                    }
                }
                println!("AB filter {data} summary {durations:?}");
                let start = std::time::Instant::now();
                let calendar = store.analysis_report_year(
                    &crate::storage::CalendarRequest {
                        revision: rev,
                        year: 2024,
                        data: Some(query.data),
                        organizations: query.organizations,
                    },
                    None,
                )?;
                println!("AB filter {data} calendar {:?}", start.elapsed());
                assert_eq!(calendar.months[0].loaded, 28);
                assert_eq!(
                    calendar.months[0].point.available_total.amount,
                    Some(amount * 2.)
                );
                assert_eq!(calendar.annual.available_total.amount, Some(amount * 2.));
                assert_eq!(calendar.annual.available_total.count, Some(count * 2.));
                for day in &calendar.months[0].days[..28] {
                    assert_eq!(day.point.available_total.amount, Some(amount / 14.));
                    assert_eq!(day.status, "complete");
                }
                assert_eq!(calendar.months[0].days[28].status, "missing");
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn preview_imports_both_sources_into_a_fresh_profile_and_reopens_filtered_totals() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("preview");
    let open = || {
        let lease = AppRestoreLock::acquire_parts_only(&profile).unwrap();
        let runtime =
            Runtime::with_parts_only(profile.clone(), root.path().join("private"), &lease).unwrap();
        let token = runtime.status().unwrap().workspace_token;
        (lease, runtime, token)
    };
    let (lease, runtime, token) = open();
    let names = [ORG, "Юг", "Запад", "Восток"].map(str::to_owned);
    runtime
        .rename_organizations(
            &lease,
            Some(&token),
            revision(&runtime, &token),
            &names,
            &root.path().join("before-rename.sqlite3"),
            &crate::storage::ManagementJob::new(),
        )
        .unwrap();
    let sources = runtime.personal_excel_sources(&lease, &token).unwrap();
    assert_eq!(sources.len(), 2);
    for (source, name, first, second) in [
        (&sources[0], "Отчёт А.xlsx", ["2", "120"], ["3", "210"]),
        (&sources[1], "Отчёт Б.xlsx", ["1", "30"], ["2", "90"]),
    ] {
        let path = profile.join(name);
        let rows =
            |[count, amount]: [&'static str; 2]| [[ORG, count, amount], ["Монтаж", count, amount]];
        workbook(&path, &[&rows(first), &rows(second)]);
        let before = revision(&runtime, &token);
        let review = invoke(
            &runtime,
            &lease,
            &token,
            &path,
            &[DAY, NEXT],
            &source.id,
            None,
        )
        .unwrap();
        assert_eq!(review.changed_count, 2);
        assert_eq!(revision(&runtime, &token), before);
        let saved = invoke(
            &runtime,
            &lease,
            &token,
            &path,
            &[DAY, NEXT],
            &source.id,
            Some((&review.review_token, &CONFIRM_BOTH)),
        )
        .unwrap();
        assert_eq!(saved.changed_count, 2);
    }
    drop(runtime);
    drop(lease);

    let (_lease, runtime, token) = open();
    let rev = revision(&runtime, &token);
    runtime
        .execute(Some(&token), Access::CachedIndex, |store| {
            store.analysis_index_settings(rev)
        })
        .unwrap();
    runtime
        .execute_cached_read(Some(&token), None, |store| {
            for (data, base, current) in [
                (json!({}), (3., 150.), (5., 300.)),
                (json!({"source_id":sources[0].id}), (2., 120.), (3., 210.)),
                (json!({"source_id":sources[1].id}), (1., 30.), (2., 90.)),
            ] {
                let query: DailySummaryRequest = serde_json::from_value(json!({
                    "revision":rev, "data":data, "organizations":[ORG],
                    "base":{"from":DAY,"to":DAY}, "current":{"from":NEXT,"to":NEXT}
                }))
                .unwrap();
                let result = store.analysis_daily_summary(&query, &[], &[], None)?;
                for (period, (count, amount)) in [(result.base, base), (result.current, current)] {
                    assert_eq!(period.available_total.count, Some(count));
                    assert_eq!(period.available_total.amount, Some(amount));
                }
            }
            Ok(())
        })
        .unwrap();
    runtime
        .execute(Some(&token), Access::Read, |store| {
            let backup = root.path().join("preview-copy.sqlite3");
            store.backup_sqlite(&backup)?;
            assert_eq!(store.parts_backup_preview(&backup)?.report_count, 2);
            Ok(())
        })
        .unwrap();
}

#[test]
fn replacement_preview_lists_reduced_works_only_for_the_selected_source() {
    let (_root, profile, lease, runtime, sources) = fixture();
    let token = runtime.status().unwrap().workspace_token;
    let file = profile.join("loss.xlsx");
    let check = |i: usize, confirmation: Option<(&str, &PartsImportConfirmation)>| {
        invoke(&runtime, &lease, &token, &file, &[DAY], &sources[i].id, confirmation).unwrap()
    };
    let save = |i: usize| {
        let preview = check(i, None);
        check(i, Some((&preview.review_token, &CONFIRM_BOTH)))
    };
    workbook(&file, &[&[[ORG, "2", "100"], ["Keep", "1", "70"], ["Gone", "1", "30"]]]);
    save(0);
    workbook(&file, &[&[[ORG, "1", "60"], ["Gone", "1", "60"]]]);
    save(1);
    let before = revision(&runtime, &token);
    workbook(&file, &[&[[ORG, "1", "130"], ["Keep", "1", "130"]]]);
    let preview = check(0, None);
    assert_eq!(preview.sample_days[0].combined_amount, Some(190.));
    assert_eq!(revision(&runtime, &token), before);
    let reduced = |r: &PartsImportReview| serde_json::to_value(r).unwrap()["workReductions"].clone();
    assert_eq!(reduced(&preview), json!({(DAY):{(ORG):{"Gone":[1,0]}}}));
    assert_eq!(reduced(&save(0)), reduced(&preview));
    assert_eq!(reduced(&check(0, None)), json!({}));

    workbook(&file, &[&[
        [ORG, "3", "130"], ["Keep", "1", "20"], ["Keep", "1", "30"], ["Work", "1", "80"],
        ["Юг", "1", "40"], ["Keep", "1", "40"],
    ]]);
    save(0);
    workbook(&file, &[&[
        [ORG, "2", "130"], ["Keep", "1", "40"], ["Work", "1", "90"],
        ["Юг", "1", "40"], ["Keep", "1", "40"],
    ]]);
    assert_eq!(reduced(&check(0, None)), json!({(DAY):{(ORG):{"Keep":[2,1]}}}));
}

#[test]
fn repacked_personal_excel_keeps_the_file_binding_and_requires_other_source_consent() {
    let (_root, profile, lease, runtime, sources) = fixture();
    let token = runtime.status().unwrap().workspace_token;
    let file = profile.join("input.xlsx");
    workbook(&file, &[&[[ORG, "1", "100"], ["Работа", "1", "100"]]]);
    let review = |index: usize| {
        invoke(&runtime, &lease, &token, &file, &[DAY], &sources[index].id, None).unwrap()
    };
    let apply = |index: usize, preview: &PartsImportReview, confirm: &PartsImportConfirmation| {
        invoke(
            &runtime,
            &lease,
            &token,
            &file,
            &[DAY],
            &sources[index].id,
            Some((&preview.review_token, confirm)),
        )
    };
    apply(0, &review(0), &CONFIRM).unwrap();
    let before = revision(&runtime, &token);
    let stale = review(1);
    let accept = PartsImportConfirmation {
        accept_other_source: true,
        ..CONFIRM
    };
    {
        let handle = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&file)
            .unwrap();
        let mut zip = ZipWriter::new_append(handle).unwrap();
        zip.set_comment("repacked");
        zip.finish().unwrap();
    }
    assert!(apply(1, &stale, &accept).is_err());
    let other = review(1);
    assert_eq!(other.other_source_count, 1);
    assert!(apply(1, &other, &CONFIRM)
        .err()
        .unwrap()
        .contains("другого источника"));
    assert_eq!(apply(0, &review(0), &CONFIRM).unwrap().changed_count, 0);
    assert_eq!(revision(&runtime, &token), before);
    let saved = apply(1, &other, &accept).unwrap();
    assert_eq!(saved.sample_days[0].combined_amount, Some(200.));
    assert_eq!(saved.other_source_count, 1);
    let repeat = review(1);
    assert_eq!((repeat.changed_count, repeat.other_source_count), (0, 0));
}

#[test]
fn personal_excel_applies_a_and_b_independently_and_preserves_the_pair_rules_after_restart() {
    let (root, profile, lease, runtime, sources) = fixture();
    let token = runtime.status().unwrap().workspace_token;
    let a = profile.join("a.xlsx");
    let b = profile.join("b.xlsx");
    let zero = profile.join("zero.xlsx");
    let replacement = profile.join("a-replacement.xlsx");
    workbook(
        &a,
        &[&[
            [ORG, "15", ""],
            ["Монтаж", "10", "100"],
            ["Монтаж", "5", ""],
        ]],
    );
    workbook(&b, &[&[[ORG, "0", "60"], ["Монтаж", "", "60"]]]);
    workbook(&zero, &[&[[ORG, "0", "0"], ["Монтаж", "0", "0"]]]);
    workbook(
        &replacement,
        &[&[
            [ORG, "15", "100"],
            ["Монтаж", "10", "100"],
            ["Монтаж", "5", ""],
        ]],
    );

    let save = |file: &Path, day: &str, index: usize| {
        let previous = revision(&runtime, &token);
        let id = &sources[index].id;
        let preview = invoke(&runtime, &lease, &token, file, &[day], id, None).unwrap();
        assert_eq!(
            revision(&runtime, &token),
            previous,
            "review must roll back"
        );
        let applied = invoke(
            &runtime,
            &lease,
            &token,
            file,
            &[day],
            id,
            Some((&preview.review_token, &CONFIRM_BOTH)),
        )
        .unwrap();
        assert_eq!(preview.changed_count, applied.changed_count);
        applied
    };
    let first = save(&a, DAY, 0);
    assert_eq!(first.changed_count, 1);
    let day = &first.sample_days[0];
    assert_eq!((day.source_amount, day.combined_amount), (None, None));
    assert_eq!(
        day.source_incomplete_amount.as_ref().unwrap().known_amount,
        Some(100.)
    );
    assert_eq!(
        day.combined_incomplete_amount
            .as_ref()
            .unwrap()
            .known_amount,
        Some(100.)
    );
    let rejected = invoke(&runtime, &lease, &token, &b, &[DAY], &sources[1].id, None).unwrap();
    assert_eq!(rejected.quality.issues, 1);
    assert!(rejected.joint_days[DAY].manual_columns);
    assert!(!rejected.joint_days[DAY].matching_file_or_data);
    assert_eq!(rejected.other_source.as_ref().unwrap().id, sources[0].id);
    let before = revision(&runtime, &token);
    assert!(invoke(
        &runtime,
        &lease,
        &token,
        &b,
        &[DAY],
        &sources[1].id,
        Some((&rejected.review_token, &CONFIRM))
    )
    .err()
    .unwrap()
    .contains("совместный учёт"));
    assert_eq!(revision(&runtime, &token), before);
    let day = &rejected.sample_days[0];
    assert_eq!((day.source_amount, day.combined_amount), (Some(60.), None));
    assert!(day.source_incomplete_amount.is_none());
    assert_eq!(
        day.combined_incomplete_amount
            .as_ref()
            .unwrap()
            .known_amount,
        Some(160.)
    );
    let unchanged = revision(&runtime, &token);
    let no_ack = PartsImportConfirmation {
        accept_quality: false,
        ..CONFIRM_BOTH
    };
    assert!(invoke(
        &runtime,
        &lease,
        &token,
        &b,
        &[DAY],
        &sources[1].id,
        Some((&rejected.review_token, &no_ack))
    )
    .err()
    .expect("rejected without acknowledgment")
    .contains("Подтвердите замечания"));
    assert_eq!(revision(&runtime, &token), unchanged);
    assert_eq!(save(&b, DAY, 1).changed_count, 1);

    let b_row = |runtime: &Runtime, token: &str| {
        runtime.execute(Some(token), Access::PersonalOnly, |store| {
        store.connect()?.query_row(
            "SELECT count,amount,issues,hex(content_sha256) FROM daily_report_part_rows
             JOIN daily_report_part_quality USING(day,source_id) JOIN daily_report_parts USING(day,source_id)
             WHERE day=?1 AND source_id=?2", [DAY, &sources[1].id], |row| Ok((row.get::<_,Option<f64>>(0)?,
                 row.get::<_,f64>(1)?, row.get::<_,String>(2)?, row.get::<_,String>(3)?)),
        ).map_err(err)
    }).unwrap()
    };
    let saved_b = b_row(&runtime, &token);
    assert_eq!((saved_b.0, saved_b.1), (None, 60.));
    assert!(saved_b.2.contains("Количество не указано: сумма учтена"));
    assert_eq!(save(&replacement, DAY, 0).replacement_count, 1);
    let increased = profile.join("a-increased.xlsx");
    workbook(
        &increased,
        &[&[
            [ORG, "15", "130"],
            ["Монтаж", "10", "130"],
            ["Монтаж", "5", ""],
        ]],
    );
    let unchanged = revision(&runtime, &token);
    let preview = invoke(
        &runtime,
        &lease,
        &token,
        &increased,
        &[DAY],
        &sources[0].id,
        None,
    )
    .unwrap();
    let day = &preview.sample_days[0];
    assert_eq!(
        (day.previous_amount, day.source_amount, day.combined_amount),
        (None, None, None)
    );
    assert_eq!(
        day.previous_incomplete_amount
            .as_ref()
            .unwrap()
            .known_amount,
        Some(100.)
    );
    assert_eq!(
        day.source_incomplete_amount.as_ref().unwrap().known_amount,
        Some(130.)
    );
    assert_eq!(
        day.combined_incomplete_amount
            .as_ref()
            .unwrap()
            .known_amount,
        Some(190.)
    );
    let unknown = profile.join("unknown.xlsx");
    workbook(&unknown, &[&[[ORG, "1", ""], ["Монтаж", "1", ""]]]);
    let preview = invoke(
        &runtime,
        &lease,
        &token,
        &unknown,
        &[NEXT],
        &sources[0].id,
        None,
    )
    .unwrap();
    let day = &preview.sample_days[0];
    assert_eq!((day.source_amount, day.combined_amount), (None, None));
    assert!(day
        .source_incomplete_amount
        .as_ref()
        .unwrap()
        .known_amount
        .is_none());
    assert!(day
        .combined_incomplete_amount
        .as_ref()
        .unwrap()
        .known_amount
        .is_none());
    assert_eq!(revision(&runtime, &token), unchanged);
    assert_eq!(save(&increased, DAY, 0).replacement_count, 1);

    let zero = save(&zero, NEXT, 0);
    assert_eq!(zero.changed_count, 1);
    let day = &zero.sample_days[0];
    assert_eq!(
        (day.source_amount, day.combined_amount),
        (Some(0.), Some(0.))
    );
    assert!(day.source_incomplete_amount.is_none() && day.combined_incomplete_amount.is_none());
    let latest = revision(&runtime, &token);
    assert_eq!(save(&increased, DAY, 0).changed_count, 0);
    assert_eq!(revision(&runtime, &token), latest);
    assert_eq!(b_row(&runtime, &token), saved_b);
    drop(runtime);
    drop(lease);

    let (lease, _) = AppRestoreLock::acquire_for_startup(&profile).unwrap();
    let runtime = Runtime::new(profile).unwrap();
    runtime.bind_personal_excel(&lease).unwrap();
    let reopened = runtime.status().unwrap();
    assert!(!reopened.report_parts && reopened.generation.is_none());
    assert!(reopened.personal_excel && reopened.daily_source_filters);
    assert!(
        reopened.diagnostic_personal_excel.is_none()
            && reopened.diagnostic_personal_switch.is_none()
    );
    let token = &reopened.workspace_token;
    assert_eq!(b_row(&runtime, token), saved_b);
    runtime
        .execute(Some(token), Access::CachedIndex, |store| {
            store.analysis_index_settings(latest)
        })
        .unwrap();
    runtime.execute_cached_read(Some(token), None, |store| {
        for (day, expected) in [(DAY, (Some(15.), Some(190.))), (NEXT, (Some(0.), Some(0.)))] {
            let query: DailySummaryRequest = serde_json::from_value(json!({"revision":latest,"data":{},
                "organizations":[ORG],"base":{"from":day,"to":day},"current":{"from":day,"to":day}})).unwrap();
            let summary = store.analysis_daily_summary(&query, &[], &[], None)?.current;
            assert_eq!((summary.available_total.count, summary.available_total.amount), expected);
        }
        lease.check_personal_daily_filters(store)?;
        let listed = named_sources(&sources);
        for (source, amount) in sources.iter().zip([130., 60.]) {
            let data = json!({"source_id":source.id});
            let request: DailyFilterContextRequest = serde_json::from_value(json!({
                "scope":{"revision":latest,"data":data,"organizations":[ORG],
                    "range":{"from":DAY,"to":NEXT}},"search":"","page_index":0,"limit":20,"selected_keys":[]
            })).unwrap();
            let context = store.analysis_daily_filter_context(&request, None)?;
            assert_eq!(context.revision, latest);
            assert_eq!(context.data.source_id.as_deref(), Some(source.id.as_str()));
            assert_eq!(named_sources(&context.sources), listed);
            assert_eq!(context.days[0].covered_organizations, 1);
            assert_eq!(context.days[1].covered_organizations, i64::from(amount == 130.));
            let range = json!({"from":DAY,"to":DAY});
            let request: DailySummaryRequest = serde_json::from_value(json!({
                "revision":latest,"data":data,"organizations":[ORG],"base":range,"current":range
            })).unwrap();
            assert_eq!(store.analysis_daily_summary(&request, &[], &[], None)?.current.available_total.amount,
                Some(amount));
        }

        let query: DailyChangesRequest = serde_json::from_value(json!({"scope":{
            "revision":latest,"data":{},"organizations":[ORG],"base":{"from":DAY,"to":DAY},
            "current":{"from":DAY,"to":DAY}},"metric":"amount","percent":0,"min_count":0,
            "min_amount":0,"kind":"all","search":"","sort":"delta","page":0})).unwrap();
        let csv = root.path().join("personal.csv");
        store.analysis_daily_summary_csv(&query, &csv, None)?;
        let csv = fs::read_to_string(csv).unwrap();
        assert!(csv.contains(r#""Итого";"190";"15";"100";"12,666666666666666""#), "{csv}");
        assert!(csv.contains(r#""Север";"190";"15";"100";"13""#), "{csv}");
        Ok(())
    }).unwrap();
}

#[test]
fn personal_excel_sources_require_the_bound_local_profile_and_no_pending_switch() {
    let (root, profile, lease, runtime, sources) = fixture();
    let status = runtime.status().unwrap();
    assert!(status.personal_excel && status.daily_source_filters);
    assert!(status.generation.is_none() && status.diagnostic_personal_excel.is_none());
    let token = &status.workspace_token;
    assert!(runtime.personal_excel_sources(&lease, "stale").is_err());

    let other = root.path().join("other");
    let other_runtime = Runtime::new(other.clone()).unwrap();
    let (other_lease, _) = AppRestoreLock::acquire_for_startup(&other).unwrap();
    other_runtime.bind_personal_excel(&other_lease).unwrap();
    let legacy = other_runtime.status().unwrap();
    assert!(!legacy.personal_excel && !legacy.daily_source_filters);
    assert!(other_runtime
        .personal_excel_sources(&other_lease, &legacy.workspace_token)
        .is_err());
    assert!(runtime.personal_excel_sources(&other_lease, token).is_err());

    let pending = profile.join(".analiz-restore-pending.json");
    fs::write(&pending, "unreadable fixture request").unwrap();
    assert!(runtime
        .personal_excel_sources(&lease, token)
        .expect_err("pending request rejected")
        .contains("запрос восстановления"));
    assert!(runtime
        .execute(Some(token), Access::PersonalOnly, |store| lease
            .check_personal_daily_filters(store))
        .is_err());
    fs::remove_file(pending).unwrap();
    assert_eq!(
        runtime
            .personal_excel_sources(&lease, token)
            .unwrap()
            .into_iter()
            .map(|source| source.id)
            .collect::<Vec<_>>(),
        sources
            .into_iter()
            .map(|source| source.id)
            .collect::<Vec<_>>()
    );

    let shared = root.path().join("share");
    fs::create_dir(&shared).unwrap();
    runtime.grant(shared.clone()).unwrap();
    let shared = runtime.connect(&shared).unwrap();
    assert!(!shared.personal_excel && !shared.daily_source_filters);
    assert!(runtime
        .personal_excel_sources(&lease, &shared.workspace_token)
        .is_err());
    assert!(runtime.personal_excel_sources(&lease, token).is_err());
}

#[test]
fn personal_excel_rejects_an_incomplete_database_even_with_the_v6_version() {
    let (_root, profile, lease, runtime, _) = fixture();
    drop(runtime);
    drop(lease);
    Connection::open(profile.join("reports.sqlite3"))
        .unwrap()
        .execute_batch("DROP TABLE daily_report_part_quality")
        .unwrap();
    let (lease, _) = AppRestoreLock::acquire_for_startup(&profile).unwrap();
    let runtime = Runtime::new(profile).unwrap();
    assert!(runtime
        .bind_personal_excel(&lease)
        .unwrap_err()
        .contains("Схема личной базы F-32 неполна"));
    assert!(!runtime.status().unwrap().personal_excel);
}

#[cfg(target_os = "linux")]
#[test]
fn personal_excel_rejects_replacement_of_the_live_file_after_startup() {
    let (_root, profile, lease, runtime, _) = fixture();
    let token = runtime.status().unwrap().workspace_token;
    let live = profile.join("reports.sqlite3");
    let moved = profile.join("moved.sqlite3");
    fs::rename(&live, &moved).unwrap();
    fs::copy(&moved, &live).unwrap();
    assert!(runtime
        .personal_excel_sources(&lease, &token)
        .err()
        .expect("substituted database rejected")
        .contains("Файл личной базы изменился"));
}

#[test]
fn personal_excel_rechecks_profile_token_revision_file_and_rolls_back_multiple_days() {
    let (_root, profile, lease, runtime, sources) = fixture();
    let token = runtime.status().unwrap().workspace_token;
    let file = profile.join("two-days.xlsx");
    let first = [[ORG, "1", "20"], ["Монтаж", "1", "20"]];
    let second = [[ORG, "1", "30"], ["Монтаж", "1", "30"]];
    workbook(&file, &[&first, &second]);
    let days = [DAY, NEXT];
    let source = &sources[0].id;
    let initial = revision(&runtime, &token);
    let preview = invoke(&runtime, &lease, &token, &file, &days, source, None).unwrap();
    assert_eq!((preview.report_count, preview.changed_count), (2, 2));
    let apply = |token: &str, id: &str| {
        invoke(
            &runtime,
            &lease,
            token,
            &file,
            &days,
            id,
            Some((&preview.review_token, &CONFIRM)),
        )
    };
    assert!(apply("stale-profile-token", source).is_err());
    assert!(apply(&token, &sources[1].id).is_err());
    let other = profile.parent().unwrap().join("foreign.xlsx");
    fs::copy(&file, &other).unwrap();
    assert!(invoke(
        &runtime,
        &lease,
        &token,
        &other,
        &days,
        source,
        Some((&preview.review_token, &CONFIRM))
    )
    .is_err());
    let original = fs::read(&file).unwrap();
    workbook(&file, &[&second, &first]);
    assert!(apply(&token, source)
        .err()
        .expect("rejected changed workbook")
        .contains("изменились"));
    fs::write(&file, original).unwrap();

    let conn = Connection::open(profile.join("reports.sqlite3")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER reject_second_day BEFORE INSERT ON daily_report_parts
        WHEN NEW.day='2024-01-07' BEGIN SELECT RAISE(ABORT,'second day refused'); END;",
    )
    .unwrap();
    assert!(apply(&token, source)
        .err()
        .expect("rejected second day")
        .contains("second day refused"));
    assert_eq!(revision(&runtime, &token), initial);
    conn.execute_batch("DROP TRIGGER reject_second_day;")
        .unwrap();
    conn.execute(
        "UPDATE storage_revision SET revision=revision+1 WHERE singleton=1",
        [],
    )
    .unwrap();
    assert!(apply(&token, source)
        .err()
        .expect("rejected stale revision")
        .contains("изменились"));
    let saved: i64 = conn
        .query_row("SELECT count(*) FROM reports", [], |row| row.get(0))
        .unwrap();
    assert_eq!(saved, 0);
    assert_eq!(revision(&runtime, &token), initial + 1);
    let current = invoke(&runtime, &lease, &token, &file, &days, source, None).unwrap();
    let pending = profile.join(".analiz-restore-pending.json");
    fs::write(&pending, "unreadable fixture request").unwrap();
    assert!(invoke(
        &runtime,
        &lease,
        &token,
        &file,
        &days,
        source,
        Some((&current.review_token, &CONFIRM))
    )
    .err()
    .expect("rejected pending switch")
    .contains("запрос восстановления"));
    assert_eq!(revision(&runtime, &token), initial + 1);
    fs::remove_file(pending).unwrap();
    assert_eq!(
        invoke(
            &runtime,
            &lease,
            &token,
            &file,
            &days,
            source,
            Some((&current.review_token, &CONFIRM))
        )
        .unwrap()
        .changed_count,
        2
    );
    let saved: i64 = conn
        .query_row("SELECT count(*) FROM reports", [], |row| row.get(0))
        .unwrap();
    assert_eq!(saved, 2);
}

#[test]
fn personal_excel_status_is_available_and_cancellation_stops_preparation() {
    use std::sync::mpsc;
    use std::time::Duration;

    let (_root, profile, lease, runtime, sources) = fixture();
    let workspace = runtime.status().unwrap().workspace_token;
    let file = profile.join("cancel-preparation.xlsx");
    workbook(&file, &[&[[ORG, "1", "20"], ["Монтаж", "1", "20"]]]);
    let revision_before = revision(&runtime, &workspace);
    let job = ImportJob::new();

    std::thread::scope(|threads| {
        let (entered, preparation) = mpsc::channel();
        let (resume, proceed) = mpsc::channel();
        let (runtime, lease, workspace, job) = (&runtime, &lease, &workspace, &job);
        let source = file.to_str().unwrap();
        let id = &sources[0].id;
        let worker = threads.spawn(move || {
            let calls = std::cell::Cell::new(0);
            runtime.review_personal_excel(
                lease,
                WorkbookInput {
                    workspace,
                    source,
                    options: &options(&[DAY]),
                    source_id: id,
                },
                PersonalLegacyReplacement::None,
                None,
                job,
                |_| {
                    let count = calls.get() + 1;
                    calls.set(count);
                    if count == 2 {
                        entered.send(()).map_err(err)?;
                        proceed.recv().map_err(err)?;
                    }
                    Ok(())
                },
            )
        });
        preparation.recv_timeout(Duration::from_secs(10)).unwrap();
        // This is the actual guard Runtime::status needs. Check it before a
        // blocking status call so a regression cannot deadlock the fixture.
        assert!(runtime.state.try_read().is_ok());
        assert_eq!(runtime.status().unwrap().workspace_token, *workspace);
        assert!(job.cancel());
        resume.send(()).unwrap();
        assert!(worker.join().unwrap().err().unwrap().contains("cancelled"));
    });
    assert_eq!(revision(&runtime, &workspace), revision_before);
}

#[test]
fn personal_excel_cancellation_rolls_back_both_days_and_late_cancel_keeps_commit() {
    let (_root, profile, lease, runtime, sources) = fixture();
    let workspace = runtime.status().unwrap().workspace_token;
    let file = profile.join("cancel-commit.xlsx");
    let first = [[ORG, "1", "20"], ["Монтаж", "1", "20"]];
    let second = [[ORG, "1", "30"], ["Монтаж", "1", "30"]];
    workbook(&file, &[&first, &second]);
    let days = [DAY, NEXT];
    let source = &sources[0].id;
    let revision_before = revision(&runtime, &workspace);
    let preview = invoke(&runtime, &lease, &workspace, &file, &days, source, None).unwrap();
    assert_eq!(preview.changed_count, 2);

    let cancelled = ImportJob::new();
    let checks = std::cell::Cell::new(0);
    let expected = Some((preview.review_token.as_str(), &CONFIRM));
    let result = runtime.review_personal_excel(
        &lease,
        WorkbookInput {
            workspace: &workspace,
            source: file.to_str().unwrap(),
            options: &options(&days),
            source_id: source,
        },
        PersonalLegacyReplacement::None,
        expected,
        &cancelled,
        |_| {
            checks.set(checks.get() + 1);
            if checks.get() == 4 {
                // Both writes have executed inside the transaction, before commit.
                assert!(cancelled.cancel());
            }
            Ok(())
        },
    );
    assert_eq!(checks.get(), 4);
    assert!(result.err().unwrap().contains("cancelled"));
    assert_eq!(revision(&runtime, &workspace), revision_before);
    let conn = Connection::open(profile.join("reports.sqlite3")).unwrap();
    let amount = || {
        conn.query_row(
            "SELECT sum(amount) FROM daily_report_part_rows WHERE day=?1",
            [DAY],
            |row| row.get::<_, Option<f64>>(0),
        )
        .unwrap()
    };
    assert_eq!(amount(), None);
    assert_eq!(
        conn.query_row("SELECT count(*) FROM daily_report_parts", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );

    let committed = ImportJob::new();
    let result = runtime
        .review_personal_excel(
            &lease,
            WorkbookInput {
                workspace: &workspace,
                source: file.to_str().unwrap(),
                options: &options(&days),
                source_id: source,
            },
            PersonalLegacyReplacement::None,
            expected,
            &committed,
            |_| Ok(()),
        )
        .unwrap();
    assert_eq!(result.changed_count, 2);
    assert!(!committed.cancel());
    let committed_revision = revision(&runtime, &workspace);
    let repeat = invoke(&runtime, &lease, &workspace, &file, &days, source, None).unwrap();
    assert_eq!(
        invoke(
            &runtime,
            &lease,
            &workspace,
            &file,
            &days,
            source,
            Some((&repeat.review_token, &CONFIRM))
        )
        .unwrap()
        .changed_count,
        0
    );
    assert_eq!(revision(&runtime, &workspace), committed_revision);
    assert_eq!(amount(), Some(20.));
    assert_eq!(
        conn.query_row("SELECT count(*) FROM daily_report_parts", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
}

#[test]
fn personal_excel_transaction_and_updater_install_exclude_each_other() {
    let (_root, profile, lease, runtime, sources) = fixture();
    let workspace = runtime.status().unwrap().workspace_token;
    let file = profile.join("update-race.xlsx");
    workbook(&file, &[&[[ORG, "1", "20"], ["Монтаж", "1", "20"]]]);
    let source = &sources[0].id;
    let revision_before = revision(&runtime, &workspace);
    let preview = invoke(&runtime, &lease, &workspace, &file, &[DAY], source, None).unwrap();
    let expected = Some((preview.review_token.as_str(), &CONFIRM));

    // A worker may reach the transaction after installation acquired the
    // gate. It must return while the fake installer still holds the gate.
    lease
        .install_update(|| {
            std::thread::scope(|threads| {
                let apply = threads.spawn(|| {
                    invoke(
                        &runtime,
                        &lease,
                        &workspace,
                        &file,
                        &[DAY],
                        source,
                        expected,
                    )
                });
                let refusal = apply.join().unwrap().err().unwrap();
                assert!(refusal.contains("установки обновления"), "{refusal}");
            });
            Ok(())
        })
        .unwrap();
    assert_eq!(revision(&runtime, &workspace), revision_before);

    // In the opposite order, try the updater while Excel has provisionally
    // written the report and is performing the final check before commit.
    let job = ImportJob::new();
    let checks = std::cell::Cell::new(0);
    let receipt = runtime
        .review_personal_excel(
            &lease,
            WorkbookInput {
                workspace: &workspace,
                source: file.to_str().unwrap(),
                options: &options(&[DAY]),
                source_id: source,
            },
            PersonalLegacyReplacement::None,
            expected,
            &job,
            |_| {
                checks.set(checks.get() + 1);
                if checks.get() == 4 {
                    let refusal = lease
                        .install_update::<()>(|| {
                            panic!("installer reached with an active Excel transaction")
                        })
                        .unwrap_err();
                    assert!(refusal.contains("установки обновления"), "{refusal}");
                }
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(checks.get(), 4);
    assert_eq!(receipt.changed_count, 1);
    assert!(!job.cancel());
    let committed = revision(&runtime, &workspace);
    assert!(committed > revision_before);
    lease.install_update(|| Ok(())).unwrap();
    assert_eq!(revision(&runtime, &workspace), committed);
}

#[test]
fn personal_source_rename_preserves_parts_and_rejects_old_context() {
    let (root, profile, lease, runtime, sources) = fixture();
    let token = runtime.status().unwrap().workspace_token;
    let a = &sources[0].id;
    let b = &sources[1].id;
    for (index, (id, count, amount)) in [(a, "1", "130"), (b, "", "60")].into_iter().enumerate() {
        let file = profile.join(format!("rename-{index}.xlsx"));
        workbook(&file, &[&[[ORG, "1", amount], ["Монтаж", count, amount]]]);
        let preview = invoke(&runtime, &lease, &token, &file, &[DAY], id, None).unwrap();
        invoke(
            &runtime,
            &lease,
            &token,
            &file,
            &[DAY],
            id,
            Some((&preview.review_token, &CONFIRM_BOTH)),
        )
        .unwrap();
    }
    let read_parts = |runtime: &Runtime, token: &str| {
        runtime.execute(Some(token), Access::PersonalOnly, |store| {
        store.connect()?.query_row(
            "SELECT
                (SELECT sum(amount) FROM daily_report_part_rows WHERE source_id=?1),
                (SELECT sum(amount) FROM daily_report_part_rows WHERE source_id=?2),
                (SELECT sum(amount) FROM report_rows),
                (SELECT json_group_array(json_array(day,source_id,hex(file_sha256),hex(content_sha256)))
                 FROM (SELECT * FROM daily_report_parts ORDER BY day,source_id)),
                (SELECT json_group_array(json_array(day,source_id,organization))
                 FROM (SELECT * FROM daily_report_part_organizations ORDER BY day,source_id,organization)),
                (SELECT json_group_array(json_array(day,source_id,issues))
                 FROM (SELECT * FROM daily_report_part_quality ORDER BY day,source_id))",
            [a, b],
            |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?,
                r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?)),
        ).map_err(err)
    }).unwrap()
    };
    let before = read_parts(&runtime, &token);
    assert_eq!((before.0, before.1, before.2), (130., 60., 190.));
    let old_revision = revision(&runtime, &token);
    let rename = |workspace: &str, rev: i64, id: &str, name: &str| {
        runtime.rename_personal_parts_source(&lease, workspace, rev, id, name, |_| Ok(()))
    };
    for (workspace, rev, id, name) in [
        ("stale", old_revision, a.as_str(), "Тест"),
        (token.as_str(), old_revision - 1, a.as_str(), "Тест"),
        (token.as_str(), old_revision, "unknown", "Тест"),
        (token.as_str(), old_revision, a.as_str(), "  "),
        (
            token.as_str(),
            old_revision,
            a.as_str(),
            sources[1].name.as_str(),
        ),
    ] {
        assert!(rename(workspace, rev, id, name).is_err());
        assert_eq!(revision(&runtime, &token), old_revision);
    }
    lease
        .install_update(|| {
            assert!(rename(&token, old_revision, a, "Тест")
                .unwrap_err()
                .contains("установки обновления"));
            Ok(())
        })
        .unwrap();
    let marker = profile.join(".analiz-restore-pending.json");
    fs::write(&marker, b"invalid synthetic marker").unwrap();
    assert!(rename(&token, old_revision, a, "Тест")
        .unwrap_err()
        .contains("запрос восстановления"));
    fs::remove_file(marker).unwrap();

    let receipt = rename(&token, old_revision, a, "  Подрядчик  ").unwrap();
    assert_eq!(receipt.revision, old_revision + 1);
    assert_eq!(
        (
            receipt.sources[0].id.as_str(),
            receipt.sources[0].name.as_str()
        ),
        (a.as_str(), "Подрядчик")
    );
    assert_eq!(
        (
            receipt.sources[1].id.as_str(),
            receipt.sources[1].name.as_str()
        ),
        (b.as_str(), sources[1].name.as_str())
    );
    assert_eq!(
        rename(&token, receipt.revision, a, "Подрядчик")
            .unwrap()
            .revision,
        receipt.revision
    );
    assert_eq!(read_parts(&runtime, &token), before);

    let shared = root.path().join("share");
    fs::create_dir(&shared).unwrap();
    runtime.grant(shared.clone()).unwrap();
    let connected = runtime.connect(&shared).unwrap();
    assert_ne!(connected.workspace_token, token);
    assert!(rename(&connected.workspace_token, receipt.revision, a, "Тест").is_err());
    assert!(rename(&token, receipt.revision, a, "Тест").is_err());
    let returned = runtime
        .disconnect(Some(&connected.workspace_token))
        .unwrap();
    assert_ne!(returned.workspace_token, token);
    assert_eq!(read_parts(&runtime, &returned.workspace_token), before);
    drop(runtime);
    drop(lease);

    let (_lease, _) = AppRestoreLock::acquire_for_startup(&profile).unwrap();
    let reopened = Runtime::new(profile).unwrap();
    let token = reopened.status().unwrap().workspace_token;
    assert_eq!(read_parts(&reopened, &token), before);
    reopened
        .execute(Some(&token), Access::PersonalOnly, |store| {
            let sources = PartsSource::list(&store.connect()?).map_err(err)?;
            assert_eq!(
                (sources[0].id.as_str(), sources[0].name.as_str()),
                (a.as_str(), "Подрядчик")
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn preview_upgrade_two_books_and_settings() {
    // Never open an installed database in a test. The Windows smoke test
    // passes only a synthetic SQLite backup through its temporary directory.
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("preview");
    let exchange = std::env::temp_dir().join("analiz-upgrade-fixture");
    let mode = std::env::var("ANALIZ_UPGRADE_FIXTURE").unwrap_or_default();
    assert!(matches!(mode.as_str(), "" | "seed" | "check"));
    if mode == "check" {
        fs::create_dir(&profile).unwrap();
        fs::copy(exchange.join("check.sqlite3"), profile.join("reports.sqlite3")).unwrap();
    }
    let open = || {
        let lease = AppRestoreLock::acquire_parts_only(&profile).unwrap();
        let runtime =
            Runtime::with_parts_only(profile.clone(), root.path().join("private"), &lease).unwrap();
        let token = runtime.status().unwrap().workspace_token;
        (lease, runtime, token)
    };
    let names = [ORG, "Юг", "Запад", "Восток"].map(str::to_owned);
    if mode != "check" {
        let (lease, runtime, token) = open();
        runtime
            .rename_organizations(
                &lease,
                Some(&token),
                revision(&runtime, &token),
                &names,
                &root.path().join("before-rename.sqlite3"),
                &crate::storage::ManagementJob::new(),
            )
            .unwrap();
        let sources = runtime.personal_excel_sources(&lease, &token).unwrap();
        for (source, first, last) in [(&sources[0], "30", "130"), (&sources[1], "20", "60")] {
            let path = profile.join(format!("{}.xlsx", source.id));
            let rows = |n: &'static str| [[ORG, "1", n], ["Монтаж", "1", n]];
            // Equal totals alone cannot prove a warning survived the upgrade.
            let mut earlier = rows(first);
            if source.id == sources[0].id {
                earlier[0][2] = "31";
            }
            workbook(&path, &[&earlier, &rows(last)]);
            let review = invoke(&runtime, &lease, &token, &path, &[DAY, NEXT], &source.id, None).unwrap();
            let saved = invoke(
                &runtime,
                &lease,
                &token,
                &path,
                &[DAY, NEXT],
                &source.id,
                Some((&review.review_token, &CONFIRM_BOTH)),
            ).unwrap();
            assert_eq!(saved.changed_count, 2);
        }
        runtime.edit_personal_ab_settings(
            &lease, &token, revision(&runtime, &token),
            crate::storage::shared_runtime::ReportIndependentEdit::CreateGroupWithMembers {
                id: "upgrade".into(), name: "Монтажные работы".into(), works: vec!["Монтаж".into()],
            },
            |store| {
                let state = store.prepare_management_bootstrap()?;
                assert_eq!((state.reports, state.groups), (2, 0));
                Ok(())
            },
        ).unwrap();
    }
    let (lease, runtime, token) = open();
    let sources = runtime.personal_excel_sources(&lease, &token).unwrap();
    assert_eq!(sources.len(), 2);
    let rev = revision(&runtime, &token);
    runtime.execute(Some(&token), Access::CachedIndex, |store| {
        store.analysis_index_settings(rev)?;
        let state = store.prepare_management_bootstrap()?;
        assert_eq!(state.org_names, names);
        assert_eq!((state.reports, state.groups, state.memberships), (2, 1, 1));
        let groups = store.management_group_page(rev, "Монтажные работы", None, 10)?;
        assert_eq!(groups[0].id, "upgrade");
        let issues: String = store.connect()?.query_row(
            "SELECT issues FROM daily_report_part_quality WHERE day=?1 AND source_id=?2",
            rusqlite::params![DAY, sources[0].id], |row| row.get(0),
        ).map_err(err)?;
        let issues: Vec<serde_json::Value> = serde_json::from_str(&issues).map_err(err)?;
        assert!(issues.iter().any(|i| i["expected_amount"] == 31.0 && i["actual_amount"] == 30.0));
        Ok(())
    }).unwrap();
    runtime.execute_cached_read(Some(&token), None, |store| {
        for (data, past, now, count) in [
            (json!({"source_id":sources[0].id}), 30., 130., 1.),
            (json!({"source_id":sources[1].id}), 20., 60., 1.),
            (json!({}), 50., 190., 2.),
        ] {
            let query: DailySummaryRequest = serde_json::from_value(json!({
                "revision":rev, "data":data, "organizations":[ORG],
                "base":{"from":DAY,"to":DAY}, "current":{"from":NEXT,"to":NEXT}
            })).unwrap();
            let result = store.analysis_daily_summary(&query, &[], &[], None)?;
            for (span, amount) in [(result.base, past), (result.current, now)] {
                assert_eq!(span.available_total.amount, Some(amount));
                assert_eq!(span.available_total.count, Some(count));
            }
            let trend = serde_json::from_value(json!({
                "revision":rev,"data":data,"organizations":[ORG],
                "range":{"from":DAY,"to":NEXT},"grouping":"day",
                "target":{"kind":"works","keys":["group:upgrade"]}
            })).unwrap();
            let result = store.analysis_daily_trends(&trend, (&[], &[]), None)?;
            let lines = serde_json::to_value(result).unwrap()["timelines"].clone();
            assert_eq!(lines.as_array().unwrap().len(), 1);
            let points = lines[0]["points"].as_array().unwrap();
            assert_eq!(points.len(), 2);
            for (point, amount) in points.iter().zip([past, now]) {
                assert_eq!(point["available_total"]["amount"].as_f64(), Some(amount));
                assert_eq!(point["available_total"]["count"].as_f64(), Some(count));
            }
        }
        Ok(())
    }).unwrap();
    if mode == "seed" {
        runtime.execute(Some(&token), Access::Read, |store| {
            let backup = exchange.join("seed.sqlite3");
            assert!(!backup.exists());
            store.backup_sqlite(&backup)?;
            assert_eq!(store.parts_backup_preview(&backup)?.report_count, 2);
            Ok(())
        }).unwrap();
    }
    println!("Preview upgrade verified A=130 B=60 total=190 revision={rev}");
}
