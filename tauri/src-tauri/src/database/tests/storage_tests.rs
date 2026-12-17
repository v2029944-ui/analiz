use super::*;
use tempfile::tempdir;

fn example() -> Value {
    json!({"reports":[{
        "id":"report-1","type":"week","start":"2026-10-19","end":"2026-10-25",
        "rows":[{"work":"Работа","organization":"СМУ16","count":1.5,"amount":250}]
    }],"settings":default_settings()})
}

fn leap_year_source() -> Value {
    let first = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let organizations = ["СМУ16", "АВТО", "ТРАК", "ЦЕНТР"];
    let reports: Vec<Value> = (0..366)
        .map(|offset| {
            let date = (first + chrono::Duration::days(offset))
                .format("%Y-%m-%d")
                .to_string();
            let rows: Vec<Value> = organizations
                .iter()
                .enumerate()
                .map(|(index, organization)| {
                    json!({"work":"Дробная работа","organization":organization,
                "count":index as f64 + 0.25,"amount":100.125 + index as f64})
                })
                .collect();
            json!({"id":format!("annual-{date}"),"type":"day","start":date,"end":date,
            "desktopSource":"Год-2024.xlsx","rows":rows})
        })
        .collect();
    json!({"reports":reports,"settings":default_settings()})
}

#[test]
fn classic_reports_keep_the_persisted_desktop_signature() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("excel");
    fs::create_dir(&folder).unwrap();
    let name = "same.xlsx";
    let source = folder.join(name);
    fs::write(&source, b"sample").unwrap();
    let store = Storage::new(temp.path().join("store")).unwrap();
    store.set_folder(folder.to_str().unwrap().into()).unwrap();
    let meta = fs::metadata(source).unwrap();
    let millis = |time: std::io::Result<std::time::SystemTime>| {
        time.ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |x| x.as_millis())
    };
    let persisted = format!(
        "{}:{}:{}",
        meta.len(),
        millis(meta.modified()),
        millis(meta.created())
    );
    let listing = store.list_excel().unwrap();
    let file = &listing["files"][0];
    assert_eq!(file["signature"], persisted);
    assert_ne!(file["nativeSignature"], persisted);
    assert_eq!(store.read_excel(name.into()).unwrap().signature, persisted);
    assert!(store.check_excel(name.into(), persisted));
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn folder_import_checks_session_revision_and_source_and_cancels_at_commit() {
    use analiz_import_core::{ImportMode, LegacyOptions, Limits, StageArea, TripleMapping};
    use std::sync::atomic::Ordering;
    let temp = tempfile::tempdir().unwrap();
    let store = Storage::new(temp.path().join("data")).unwrap();
    let folder = temp.path().join("Excel");
    fs::create_dir(&folder).unwrap();
    let source = folder.join("report.xlsx");
    import_apply_tests::fixture(&source, 1);
    store.set_folder(folder.to_str().unwrap().into()).unwrap();
    let rule = Rule {
        format: Some("legacy".into()),
        kind: "day".into(),
        start: "2025-01-01".into(),
        ..Rule::default()
    };
    store.set_rule("report.xlsx".into(), rule.clone()).unwrap();
    let listing = store.list_excel().unwrap();
    let mut request = FolderImportRequest {
        session: "outside-window".into(),
        folder: listing["folder"].as_str().unwrap().into(),
        revision: listing["revision"].as_i64().unwrap(),
        name: "report.xlsx".into(),
        signature: listing["files"][0]["nativeSignature"]
            .as_str()
            .unwrap()
            .into(),
    };
    assert_eq!(
        store.folder_import_organizations(request.revision).unwrap(),
        ["СМУ16", "АВТО", "ТРАК", "ЦЕНТР"]
    );
    assert_eq!(store.revision().unwrap(), request.revision);
    assert!(store.begin_folder_import("main", &request).is_err());
    request.session = store
        .set_folder_import_session("main", true)
        .unwrap()
        .unwrap();
    assert!(store.begin_folder_import("other-window", &request).is_err());
    assert!(store
        .set_folder_import_session("other-window", false)
        .is_err());
    let operation = store.begin_folder_import("main", &request).unwrap();
    assert!(store.begin_folder_import("main", &request).is_err());
    request.name = "../report.xlsx".into();
    assert!(store.begin_folder_import("main", &request).is_err());
    request.name = "report.xlsx".into();
    let (current, path, file) = store.checked_folder_import(&request).unwrap();
    assert_eq!(current.start, rule.start);
    let area = StageArea::open(temp.path().join("stage")).unwrap();
    let cancel = operation.job.cancellation();
    let mut stage = area
        .ingest_opened(path, file, Limits::default(), cancel, |_| {})
        .unwrap();
    stage
        .convert_legacy(
            &LegacyOptions {
                period_dates: None,
                sheet: "xl/worksheets/sheet1.xml".into(),
                kind: rule.kind.clone(),
                start: rule.start.clone(),
                organizations: ["СМУ16".into(), "АВТО".into(), "ТРАК".into(), "ЦЕНТР".into()],
                mappings: Some(vec![TripleMapping {
                    header_row: 1,
                    work_col: 1,
                    count_col: 2,
                    amount_col: 3,
                }]),
            },
            cancel,
            |_| {},
        )
        .unwrap();
    let prepared = stage
        .prepare_with_mode(ImportMode::Folder, cancel, |_| {})
        .unwrap();
    assert_eq!(prepared.source_folder(), request.folder);
    assert_eq!(prepared.source_name(), request.name);
    let preview = store.preview_import(&prepared).unwrap();
    let out = store.apply_import(
        &prepared,
        &preview,
        ImportConfirmation::default(),
        &operation.job,
        |progress| {
            if progress.phase == "before_commit" {
                store.set_folder_import_session("main", false).unwrap();
            }
        },
    );
    assert!(out.is_err());
    assert!(cancel.load(Ordering::Acquire));
    assert_eq!(store.revision().unwrap(), request.revision);
    assert!(store.begin_folder_import("main", &request).is_err());
    drop(operation);

    request.session = store
        .set_folder_import_session("main", true)
        .unwrap()
        .unwrap();
    let operation = store.begin_folder_import("main", &request).unwrap();
    let receipt = store
        .apply_import(
            &prepared,
            &preview,
            ImportConfirmation::default(),
            &operation.job,
            |_| {},
        )
        .unwrap();
    assert_eq!(receipt.reports, 1);
    assert_eq!(receipt.replaced, 0);
    assert!(
        store.checked_folder_import(&request).is_err(),
        "The consumed revision is stale"
    );
    request.revision = receipt.revision;
    assert!(store.checked_folder_import(&request).is_ok());
    let changed = Rule {
        start: "2025-02-01".into(),
        ..rule
    };
    store.set_rule("report.xlsx".into(), changed).unwrap();
    assert!(
        store.checked_folder_import(&request).is_err(),
        "A changed rule invalidates the snapshot"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn checked_folder_import_rejects_swapped_links_files_and_parent() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("folder");
    let outside = temp.path().join("outside");
    fs::create_dir(&folder).unwrap();
    fs::create_dir(&outside).unwrap();
    let source = folder.join("report.xlsx");
    let target = outside.join("report.xlsx");
    fs::write(&source, b"valid").unwrap();
    fs::write(&target, b"other").unwrap();
    let signature = native_file_signature(&fs::metadata(&source).unwrap());
    assert!(open_checked_folder_excel(&source, &signature).is_ok());

    fs::rename(&source, folder.join("old")).unwrap();
    symlink(&target, &source).unwrap();
    assert!(open_checked_folder_excel(&source, &signature).is_err());
    fs::remove_file(&source).unwrap();

    fs::hard_link(&target, &source).unwrap();
    assert!(open_checked_folder_excel(&source, &signature).is_err());
    fs::remove_file(&source).unwrap();
    fs::rename(&folder, temp.path().join("old-folder")).unwrap();
    symlink(&outside, &folder).unwrap();
    let target_signature = native_file_signature(&fs::metadata(&target).unwrap());
    assert!(open_checked_folder_excel(&source, &target_signature).is_err());
}

#[test]
fn manual_import_resolves_a_single_file_without_enumerating_the_connected_folder() {
    let temp = tempdir().unwrap();
    let store = Storage::new(temp.path().join("db")).unwrap();
    let folder = temp.path().join("Connected");
    fs::create_dir(&folder).unwrap();
    let book = folder.join("February.xlsx");
    fs::write(&book, b"folder").unwrap();
    let outside = temp.path().join("February.xlsx");
    fs::write(&outside, b"local").unwrap();
    store
        .set_folder(folder.to_string_lossy().into_owned())
        .unwrap();
    store
        .set_rule(
            "February.xlsx".into(),
            Rule {
                kind: "week".into(),
                start: "2024-02-05".into(),
                sheet: "Second".into(),
                format: Some("legacy".into()),
                ..Default::default()
            },
        )
        .unwrap();

    let from_picker = store.import_folder_context(&book).unwrap().unwrap();
    let canonical = fs::canonicalize(&book).unwrap();
    assert_eq!(
        from_picker,
        store.import_folder_context(&canonical).unwrap().unwrap()
    );
    assert_eq!(
        from_picker["folder"].as_str(),
        canonical.parent().and_then(Path::to_str)
    );
    assert_eq!(from_picker["rule"]["sheet"], "Second");
    assert_eq!(
        from_picker["nativeSignature"],
        native_file_signature(&fs::metadata(&book).unwrap())
    );
    #[cfg(windows)]
    {
        let alternate = folder.with_file_name("CONNECTED").join("february.XLSX");
        if alternate.exists() {
            assert_eq!(
                from_picker,
                store.import_folder_context(&alternate).unwrap().unwrap()
            );
        }
    }
    #[cfg(unix)]
    {
        let alias = folder.join("alias.xlsx");
        std::os::unix::fs::symlink(&outside, &alias).unwrap();
        assert!(store.import_folder_context(&alias).unwrap().is_none());
        fs::remove_file(alias).unwrap();
    }
    fs::rename(&folder, temp.path().join("Disconnected")).unwrap();
    assert!(store.list_excel().is_err());
    assert!(store.import_folder_context(&outside).unwrap().is_none());
}

#[test]
fn checked_rule_saves_only_for_current_sql_revision_folder_and_file() {
    let tmp = tempdir().unwrap();
    let excel_dir = tmp.path().join("excel");
    fs::create_dir(&excel_dir).unwrap();
    let file = excel_dir.join("sample.xlsx");
    fs::write(&file, b"test workbook metadata").unwrap();
    let store = Storage::new(tmp.path().join("data")).unwrap();
    store
        .set_folder(excel_dir.to_string_lossy().to_string())
        .unwrap();
    let listing = store.list_excel().unwrap();
    let folder = listing["folder"].as_str().unwrap().to_string();
    let signature = listing["files"][0]["nativeSignature"]
        .as_str()
        .unwrap()
        .to_string();
    let revision = store.revision().unwrap();
    let rule = Rule {
        kind: "week".to_string(),
        start: "2026-11-16".to_string(),
        format: Some("legacy".to_string()),
        ..Default::default()
    };
    assert!(store
        .set_rule_checked(
            "sample.xlsx".into(),
            rule.clone(),
            revision,
            "other-folder".into(),
            signature.clone()
        )
        .is_err());
    assert_eq!(store.revision().unwrap(), revision);
    assert!(store
        .set_rule_checked(
            "sample.xlsx".into(),
            rule.clone(),
            revision,
            folder.clone(),
            "wrong-signature".into()
        )
        .is_err());
    assert_eq!(store.revision().unwrap(), revision);
    let next = store
        .set_rule_checked(
            "sample.xlsx".into(),
            rule.clone(),
            revision,
            folder.clone(),
            signature.clone(),
        )
        .unwrap();
    assert!(next > revision);
    assert_eq!(
        store.list_excel().unwrap()["rules"]["sample.xlsx"]["type"],
        "week"
    );
    assert!(
        store
            .set_rule_checked(
                "sample.xlsx".into(),
                rule.clone(),
                revision,
                folder.clone(),
                signature.clone()
            )
            .is_err(),
        "stale revision must not overwrite another edit"
    );
    let fresh = store.revision().unwrap();
    fs::write(&file, b"completely different Excel contents").unwrap();
    assert!(
        store
            .set_rule_checked("sample.xlsx".into(), rule, fresh, folder, signature)
            .is_err(),
        "a changed source file must require a fresh selection"
    );
    assert_eq!(store.revision().unwrap(), fresh);
}

#[test]
fn native_40_mib_rule_does_not_raise_classic_browser_excel_budget() {
    let tmp = tempdir().unwrap();
    let folder = tmp.path().join("sources");
    fs::create_dir_all(&folder).unwrap();
    let source = folder.join("native-only.xlsx");
    let f = fs::File::create(&source).unwrap();
    f.set_len(40 * 1024 * 1024).unwrap(); // Sparse file; no workbook content is read.
    let store = Storage::new(tmp.path().join("db")).unwrap();
    store
        .set_folder(folder.to_string_lossy().to_string())
        .unwrap();
    let listing = store.list_excel().unwrap();
    assert_eq!(listing["files"][0]["tooLarge"], true);
    assert_eq!(listing["files"][0]["nativeTooLarge"], false);
    assert!(store.read_excel("native-only.xlsx".into()).is_err());
    let rule = Rule {
        kind: "week".into(),
        start: "2026-11-16".into(),
        format: Some("legacy".into()),
        ..Default::default()
    };
    let rev = listing["revision"].as_i64().unwrap();
    let sig = listing["files"][0]["nativeSignature"].as_str().unwrap();
    // On Windows, set_folder canonicalizes to a verbatim ("\\\\?\\") path;
    // versioned rule writes must pass that exact folder from the snapshot.
    let selected_folder = listing["folder"].as_str().unwrap().to_string();
    let saved = store.set_rule_checked(
        "native-only.xlsx".into(),
        rule.clone(),
        rev,
        selected_folder.clone(),
        sig.into(),
    );
    assert!(
        saved.is_ok(),
        "40-MiB native rule was rejected: {:?}",
        saved.err()
    );
    f.set_len(101 * 1024 * 1024).unwrap();
    let refreshed = store.list_excel().unwrap();
    assert_eq!(refreshed["files"][0]["nativeTooLarge"], true);
    assert_eq!(refreshed["files"][0]["tooLarge"], true);
    let current = refreshed["revision"].as_i64().unwrap();
    assert!(store
        .set_rule_checked(
            "native-only.xlsx".into(),
            rule,
            current,
            refreshed["folder"].as_str().unwrap().to_string(),
            refreshed["files"][0]["nativeSignature"]
                .as_str()
                .unwrap()
                .into()
        )
        .is_err());
    assert_eq!(store.revision().unwrap(), current);
}

#[test]
fn full_leap_year_round_trips_and_duplicate_replacement_rolls_back() {
    let tmp = tempdir().unwrap();
    let original = leap_year_source();
    let store = Storage::new(tmp.path().to_path_buf()).unwrap();
    store.save(original.clone()).unwrap();
    drop(store);
    let reopened = Storage::new(tmp.path().to_path_buf()).unwrap();
    let saved = reopened.load().unwrap();
    assert_eq!(saved, original);
    assert_eq!(saved["reports"].as_array().unwrap().len(), 366);
    assert_eq!(saved["reports"][59]["start"], "2024-02-29");
    assert_eq!(saved["reports"][365]["end"], "2024-12-31");
    assert_eq!(saved["reports"][365]["rows"][3]["count"], 3.25);
    assert_eq!(saved["reports"][365]["rows"][3]["amount"], 103.125);

    let mut replacement = original.clone();
    replacement["reports"][0]["rows"][0]["amount"] = json!(999.875);
    replacement["settings"]["catalog"] = json!(["replacement"]);
    // Fail at the final insert after DELETE and 365 successful new inserts.
    let duplicate_id = replacement["reports"][0]["id"].clone();
    replacement["reports"][365]["id"] = duplicate_id;
    assert!(reopened.save(replacement).is_err());
    assert_eq!(reopened.load().unwrap(), original);
    drop(reopened);
    assert_eq!(
        Storage::new(tmp.path().to_path_buf())
            .unwrap()
            .load()
            .unwrap(),
        original
    );
}

#[test]
fn sqlite_round_trip_and_reopen() {
    let tmp = tempdir().unwrap();
    Storage::new(tmp.path().to_path_buf())
        .unwrap()
        .save(example())
        .unwrap();
    let reopened = Storage::new(tmp.path().to_path_buf()).unwrap();
    assert_eq!(
        reopened.load().unwrap()["reports"][0]["rows"][0]["amount"],
        250
    );
    assert!(tmp.path().join("reports.sqlite3").exists());
}

#[test]
fn invalid_report_cannot_replace_good_data() {
    let tmp = tempdir().unwrap();
    let store = Storage::new(tmp.path().to_path_buf()).unwrap();
    store.save(example()).unwrap();
    let mut invalid = example();
    invalid["reports"][0]["rows"][0]["amount"] = json!("invalid");
    assert!(store.save(invalid).is_err());
    assert_eq!(
        store.load().unwrap()["reports"][0]["rows"][0]["amount"],
        250
    );
}

#[test]
fn imports_legacy_without_deleting_json() {
    let tmp = tempdir().unwrap();
    let source = tmp.path().join("reports.json");
    fs::write(&source, example().to_string()).unwrap();
    let store = Storage::new(tmp.path().to_path_buf()).unwrap();
    assert_eq!(
        store.load().unwrap()["reports"].as_array().unwrap().len(),
        1
    );
    assert!(source.exists());
    assert_eq!(
        store.load().unwrap()["reports"].as_array().unwrap().len(),
        1
    );
}

#[test]
fn invalid_legacy_refuses_silent_reset() {
    let tmp = tempdir().unwrap();
    fs::write(tmp.path().join("reports.json"), "{broken").unwrap();
    let store = Storage::new(tmp.path().to_path_buf()).unwrap();
    assert!(store.load().is_err());
    assert!(tmp.path().join("reports.json").exists());
}

#[test]
fn filename_and_period_validation() {
    for unsafe_name in [
        "../x.xlsx",
        "~$lock.xlsx",
        "name:stream.xlsx",
        r"dir\x.xlsx",
        "a.xls",
    ] {
        assert!(!safe_excel_name(unsafe_name));
    }
    assert!(safe_excel_name("Анализ.xlsx"));
    // Electron uses JavaScript string.length (UTF-16 code units), not UTF-8 bytes.
    assert!(safe_excel_name(&format!("{}.xlsx", "Я".repeat(235))));
    assert!(!safe_excel_name(&format!("{}.xlsx", "Я".repeat(236))));
    assert!(safe_excel_name(&format!("{}.xlsx", "😀".repeat(117))));
    assert!(!safe_excel_name(&format!("{}.xlsx", "😀".repeat(118))));
    assert!(!valid_date("2026-02-30"));
    assert!(valid_date("2026-10-19"));
}

#[test]
fn long_cyrillic_legacy_filename_migrates_and_remains_visible() {
    let tmp = tempdir().unwrap();
    let folder = tmp.path().join("Excel");
    fs::create_dir_all(&folder).unwrap();
    let name = format!("{}.xlsx", "Я".repeat(121));
    assert!(name.len() > 240);
    fs::write(folder.join(&name), b"example").unwrap();
    let mut rules = serde_json::Map::new();
    rules.insert(
        name.clone(),
        json!({"type":"day","start":"2026-11-16","sheet":""}),
    );
    let config = json!({
        "version":1,
        "folder":folder.to_string_lossy().to_string(),
        "rules":rules
    });
    fs::write(tmp.path().join("desktop-config.json"), config.to_string()).unwrap();
    let store = Storage::new(tmp.path().to_path_buf()).unwrap();
    let info = store.info().unwrap();
    assert_eq!(info["rules"][name.as_str()]["type"], "day");
    let listing = store.list_excel().unwrap();
    assert_eq!(listing["files"][0]["name"], name);
    assert_eq!(store.read_excel(name).unwrap().bytes, b"example");
}

#[test]
fn daily_period_saves_in_sqlite_and_rule_matches_browser_import() {
    let tmp = tempdir().unwrap();
    let folder = tmp.path().join("Excel");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("День-2026-11-16.xlsx"), b"sample").unwrap();
    let store = Storage::new(tmp.path().join("database")).unwrap();
    let mut data = example();
    data["reports"][0]["type"] = json!("day");
    data["reports"][0]["start"] = json!("2026-11-16");
    data["reports"][0]["end"] = json!("2026-11-16");
    store.save(data).unwrap();
    assert_eq!(store.load().unwrap()["reports"][0]["type"], "day");
    store
        .set_folder(folder.to_string_lossy().to_string())
        .unwrap();
    let rule = Rule {
        kind: "day".into(),
        start: "2026-11-16".into(),
        sheet: String::new(),
        ..Rule::default()
    };
    store.set_rule("День-2026-11-16.xlsx".into(), rule).unwrap();
    let info = store.info().unwrap();
    assert_eq!(info["rules"]["День-2026-11-16.xlsx"]["type"], "day");
    assert_eq!(info["rules"]["День-2026-11-16.xlsx"]["start"], "2026-11-16");
    assert_eq!(
        store.list_excel().unwrap()["files"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn legacy_daily_monthly_and_weekly_reports_migrate_without_modifying_json() {
    let tmp = tempdir().unwrap();
    let mut old = example();
    let mut day = old["reports"][0].clone();
    day["id"] = json!("day");
    day["type"] = json!("day");
    day["start"] = json!("2026-11-16");
    day["end"] = json!("2026-11-16");
    let mut month = old["reports"][0].clone();
    month["id"] = json!("month");
    month["type"] = json!("month");
    month["start"] = json!("2026-11-01");
    month["end"] = json!("2026-11-30");
    old["reports"].as_array_mut().unwrap().extend([day, month]);
    let source = old.to_string();
    fs::write(tmp.path().join("reports.json"), &source).unwrap();
    let config = json!({
        "version":1,
        "folder":null,
        "rules":{"Дневной.xlsx":{
            "type":"day","start":"2026-11-16","sheet":""
        }}
    })
    .to_string();
    fs::write(tmp.path().join("desktop-config.json"), &config).unwrap();
    let store = Storage::new(tmp.path().to_path_buf()).unwrap();
    let loaded = store.load().unwrap();
    assert_eq!(loaded["reports"].as_array().unwrap().len(), 3);
    assert_eq!(
        store.info().unwrap()["rules"]["Дневной.xlsx"]["type"],
        "day"
    );
    assert_eq!(
        fs::read_to_string(tmp.path().join("reports.json")).unwrap(),
        source
    );
    assert_eq!(
        fs::read_to_string(tmp.path().join("desktop-config.json")).unwrap(),
        config
    );
    assert_eq!(
        store.load().unwrap()["reports"].as_array().unwrap().len(),
        3
    );
}

#[test]
fn unknown_report_type_does_not_change_saved_data() {
    let tmp = tempdir().unwrap();
    let store = Storage::new(tmp.path().to_path_buf()).unwrap();
    store.save(example()).unwrap();
    let mut unknown = example();
    unknown["reports"][0]["type"] = json!("quarter");
    assert!(store.save(unknown).is_err());
    assert_eq!(store.load().unwrap()["reports"][0]["type"], "week");
    let rule = Rule {
        kind: "quarter".into(),
        start: "2026-11-16".into(),
        sheet: String::new(),
        ..Rule::default()
    };
    assert!(rule.validate().is_err());
}

#[test]
fn daily_wide_config_migrates_and_round_trips_with_legacy_rules() {
    let tmp = tempdir().unwrap();
    let excel = tmp.path().join("Excel");
    fs::create_dir_all(&excel).unwrap();
    let legacy = json!({"type":"week","start":"2026-11-16","sheet":""});
    let wide = json!({"type":"day","start":"","sheet":"","format":"daily-wide","year":2026,
    "sheets":["Январь"],"mappings":{"Январь":{
        "workCol":0,"headerRow":3,"firstDayCol":1,"totalAmountCol":64
    }}});
    fs::write(
        tmp.path().join("desktop-config.json"),
        json!({
            "version":1,"folder":excel.to_string_lossy(),
            "rules":{"legacy.xlsx":legacy,"annual.xlsx":wide}
        })
        .to_string(),
    )
    .unwrap();
    let store = Storage::new(tmp.path().to_path_buf()).unwrap();
    assert_eq!(store.info().unwrap()["rules"]["legacy.xlsx"], legacy);
    assert_eq!(store.info().unwrap()["rules"]["annual.xlsx"], wide);
    let rule: Rule = serde_json::from_value(wide.clone()).unwrap();
    store.set_rule("annual.xlsx".into(), rule).unwrap();
    let reopened = Storage::new(tmp.path().to_path_buf()).unwrap();
    assert_eq!(reopened.info().unwrap()["rules"]["annual.xlsx"], wide);
    assert_eq!(reopened.info().unwrap()["rules"]["legacy.xlsx"], legacy);
    let mut invalid: Rule = serde_json::from_value(wide.clone()).unwrap();
    invalid.year = Some(1899);
    assert!(reopened.set_rule("annual.xlsx".into(), invalid).is_err());
    assert_eq!(reopened.info().unwrap()["rules"]["annual.xlsx"], wide);
}

#[test]
fn explicit_import_format_survives_sqlite_round_trip() {
    let tmp = tempdir().unwrap();
    let store = Storage::new(tmp.path().to_path_buf()).unwrap();
    store
        .set_folder(tmp.path().to_string_lossy().to_string())
        .unwrap();
    for format in ["auto", "legacy"] {
        let value = json!({"type":"week","start":"2024-01-01","sheet":"Legacy","format":format});
        let rule: Rule = serde_json::from_value(value.clone()).unwrap();
        store.set_rule(format!("{format}.xlsx"), rule).unwrap();
        let reopened = Storage::new(tmp.path().to_path_buf()).unwrap();
        assert_eq!(
            reopened.info().unwrap()["rules"][format!("{format}.xlsx")],
            value
        );
    }
}

#[test]
fn malformed_daily_wide_options_are_rejected() {
    let base = json!({"type":"day","start":"","sheet":"","format":"daily-wide"});
    for extra in [
        json!({"format":"annual"}),
        json!({"type":"month"}),
        json!({"start":"2026-02-30"}),
        json!({"year":1899}),
        json!({"year":10000}),
        json!({"year":2026.5}),
        json!({"year":null}),
        json!({"sheets":[""]}),
        json!({"sheets":vec!["Лист";13]}),
        json!({"sheets":"Лист"}),
        json!({"mappings":[]}),
        json!({"mappings":null}),
        json!({"mappings":{"Sheet":{"workCol":0,"headerRow":60000,"firstDayCol":1}}}),
        json!({"mappings":{"Sheet":{"workCol":2048,"headerRow":0,"firstDayCol":1}}}),
        json!({"mappings":{"Sheet":{"workCol":-1,"headerRow":0,"firstDayCol":1}}}),
        json!({"mappings":{"Sheet":{"headerRow":0,"firstDayCol":1}}}),
        json!({"mappings":{"Sheet":{"workCol":0,"headerRow":0,"firstDayCol":1,"totalCountCol":"2"}}}),
    ] {
        let mut value = base.clone();
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let rejected = match serde_json::from_value::<Rule>(value.clone()) {
            Err(_) => true,
            Ok(rule) => rule.validate().is_err(),
        };
        assert!(rejected, "accepted malformed rule: {value}");
    }
    let boundary: Rule = serde_json::from_value(json!({
        "type":"day","start":"","sheet":"","format":"daily-wide","year":9999,
        "mappings":{"Sheet":{"workCol":2047,"headerRow":59999,"firstDayCol":2047,
            "totalCountCol":null,"totalAmountCol":2047}}
    }))
    .unwrap();
    assert!(boundary.validate().is_ok());
}

#[test]
fn disk_folder_scans_and_reads_only_safe_xlsx() {
    let tmp = tempdir().unwrap();
    let excel = tmp.path().join("source");
    fs::create_dir_all(&excel).unwrap();
    fs::write(excel.join("Анализ.xlsx"), b"demo").unwrap();
    fs::write(excel.join("~$temp.xlsx"), b"skip").unwrap();
    let store = Storage::new(tmp.path().join("data")).unwrap();
    store
        .set_folder(excel.to_string_lossy().to_string())
        .unwrap();
    let list = store.list_excel().unwrap();
    assert_eq!(list["files"].as_array().unwrap().len(), 1);
    let bytes = store.read_excel("Анализ.xlsx".into()).unwrap();
    assert_eq!(bytes.bytes, b"demo");
    assert!(store.check_excel("Анализ.xlsx".into(), bytes.signature));
}
