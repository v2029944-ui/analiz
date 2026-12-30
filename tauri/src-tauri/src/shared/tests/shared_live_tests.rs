use super::*;
use crate::storage::{AppRestoreLock, shared_runtime::{
    Runtime, Access, PartsImportConfirmation, PartsWorkbook,
}};
use analiz_import_core::{LegacyOptions, TripleMapping};

fn launch(root: &Path) -> (AppRestoreLock, Runtime) {
    let personal = root.join("private");
    let lease = AppRestoreLock::acquire_parts_only(&personal).unwrap();
    let runtime = Runtime::with_incremental(personal, root.join("cache"), &lease).unwrap();
    (lease, runtime)
}

fn connect(client: &Runtime, folder: &Path, create: bool) -> String {
    client.grant_folder(folder.to_owned(), create).unwrap();
    let s = client.connect(folder).unwrap();
    assert!(s.available && s.report_parts && !s.pending, "{:?}", s.error);
    s.workspace_token
}

fn amounts(r: &Runtime) -> Vec<f64> {
    let token = r.status().unwrap().workspace_token;
    r.execute(Some(&token), Access::Read, |store| {
        let db = store.connect()?;
        let mut stmt = db.prepare("SELECT amount FROM daily_report_part_rows
            JOIN report_data_sources ON source_id=id ORDER BY day,slot,row_no").map_err(err)?;
        let values = stmt.query_map([], |r| r.get(0)).map_err(err)?
            .collect::<rusqlite::Result<_>>().map_err(err)?;
        Ok(values)
    }).unwrap()
}

fn replace(writer: &Runtime, path: &Path) {
    let token = writer.status().unwrap().workspace_token;
    let source = writer.parts_import_sources(&token).unwrap()[0].id.clone();
    let options = PartsWorkbook::Legacy { options: LegacyOptions {
        sheet: "xl/worksheets/sheet1.xml".into(), kind: "day".into(), start: "2024-01-06".into(),
        organizations: ["СМУ16".into(), "АВТО".into(), "ТРАК".into(), "ЦЕНТР".into()],
        period_dates: Some(vec!["2024-01-06".into(), "2024-01-07".into()]),
        mappings: Some((0..2).map(|i| TripleMapping {
            header_row: 1, work_col: 3 * i + 1, count_col: 3 * i + 2, amount_col: 3 * i + 3,
        }).collect()),
    }};
    tests::write_book(path, "СМУ16", 10, 130, 40);
    let file = path.to_str().unwrap();
    let review = writer.preview_parts_import(&token, file, &options, &source).unwrap();
    let mut flags = PartsImportConfirmation {
        replace_part: false, accept_other_source: true, accept_quality: true,
    };
    assert!(writer.apply_parts_import(&token, file, &options, &source, &review.review_token, &flags).is_err());
    flags.replace_part = true;
    writer.apply_parts_import(&token, file, &options, &source, &review.review_token, &flags).unwrap();
    assert!(writer.apply_parts_import(&token, file, &options, &source, &review.review_token, &flags).is_err());
    let after = writer.status().unwrap();
    let token = &after.workspace_token;
    for _ in 0..2 {
        let repeated = writer.preview_parts_import(token, file, &options, &source).unwrap();
        assert_eq!(repeated.changed_count, 0);
        writer.apply_parts_import(token, file, &options, &source, &repeated.review_token, &flags).unwrap();
        assert_eq!(writer.status().unwrap().generation, after.generation);
    }
}

#[test]
fn desktop_upgrade_preserves_sources_and_fences_open_legacy_writer() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("p8");
    tests::source(&base, 100);
    let folder = base.join("legacy");
    let old_root = root.path().join("old");
    let old_personal = old_root.join("private");
    let lease = AppRestoreLock::acquire_parts_only(&old_personal).unwrap();
    let old = Runtime::with_parts_only(old_personal, old_root.join("cache"), &lease).unwrap();
    let token = connect(&old, &folder, false);
    let old_source = old.parts_import_sources(&token).unwrap()[0].id.clone();
    let generation = old.status().unwrap().generation.unwrap();
    let profile = root.path().join("reader");
    let (lease8, reader8) = launch(&profile);
    connect(&reader8, &folder, false);
    assert_eq!(amounts(&reader8), [100.,60.,40.,20.]);
    assert!(head(&folder).is_err());
    assert!(old.rename_parts_source(&token, generation, &old_source, "Stale").is_err());
    let pin = reader8.status().unwrap().generation;
    drop((reader8, lease8));
    let (_a, writer) = launch(&root.path().join("writer"));
    connect(&writer, &folder, false);
    let (_b, reader) = launch(&profile);
    assert_eq!(reader.status().unwrap().generation, pin);
    assert_eq!(amounts(&reader), [100.,60.,40.,20.]);
    replace(&writer, &base.join("next.xlsx"));
    assert_eq!(amounts(&writer), [130.,60.,40.,20.]);
    assert!(reader.sync().unwrap().available);
    assert_eq!(amounts(&reader), [130.,60.,40.,20.]);
    let received = live::counts();
    assert_eq!(received.first_imports, 0);
    assert_eq!(received.indexed, BTreeSet::from([20240106]));
    assert_eq!(received.storage.index_writes, 1);
    assert!(received.data_read > 0 && received.data_files_read < 10);
    println!("DESKTOP_DELTA {}", serde_json::to_string(&received).unwrap());
    assert_eq!(reader.status().unwrap().generation, Some(pin.unwrap()+1));
}

#[test]
fn desktop_empty_ab_uses_fragments_immediately() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("new");
    fs::create_dir(&folder).unwrap();
    let (_a, writer) = launch(&root.path().join("writer"));
    let token = connect(&writer, &folder, true);
    assert!(head(&folder).is_err());
    assert!(!path(&folder, 1).exists());
    let (_b, reader) = launch(&root.path().join("reader"));
    connect(&reader, &folder, false);
    let old = reader.status().unwrap();
    let id = writer.parts_import_sources(&token).unwrap()[0].id.clone();
    let n = old.generation.unwrap();
    writer.rename_parts_source(&token, n, &id, "Объект 1").unwrap();
    assert!(reader.rename_parts_source(&old.workspace_token, n, &id, "Conflict").is_err());
    let fresh = reader.sync().unwrap();
    assert_eq!(fresh.generation, Some(n+1));
    assert_eq!(reader.parts_import_sources(&fresh.workspace_token).unwrap()[0].name, "Объект 1");
}

#[test]
fn desktop_cutover_failure_resumption_and_validated_copy() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("old");
    fs::create_dir(&base).unwrap();
    author_tests::source(&base, 0);
    let folder = directory(&base.join("src/legacy")).unwrap();
    let original = path(&folder, head(&folder).unwrap());
    let proof = migration::digest(&original).unwrap();
    let (_a, runtime) = launch(&root.path().join("user"));
    runtime.grant_folder(folder.clone(), false).unwrap();
    for stage in ["space", "damaged", "verified", "ready", "renamed"] {
        live::interrupt(stage);
        let message = runtime.connect(&folder).err().expect("cutover must stop");
        if stage == "space" { assert!(message.contains("Недостаточно")); }
        if stage == "damaged" { assert!(message.contains("копи")); }
        if stage == "ready" || stage == "verified" || stage == "renamed" {
            assert!(message.contains(stage), "{message}");
        }
        assert_eq!(migration::digest(&original).unwrap(), proof);
        assert_eq!(head(&folder).is_ok(), stage != "renamed");
    }
    let status = runtime.connect(&folder).unwrap();
    assert!(status.available);
    assert_eq!(migration::digest(&folder.join("analiz-generation-live.snapshot/preview8-original.snapshot")).unwrap(), proof);
    assert!(amounts(&runtime).contains(&60.));
}

#[test]
fn desktop_recovery_after_lost_ack_and_local_rollback() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("new");
    fs::create_dir(&folder).unwrap();
    let user = root.path().join("writer");
    let (a, writer) = launch(&user);
    let token = connect(&writer, &folder, true);
    let (_b, reader) = launch(&root.path().join("reader"));
    connect(&reader, &folder, false);
    let id = writer.parts_import_sources(&token).unwrap()[0].id.clone();
    let n = writer.status().unwrap().generation.unwrap();
    live::interrupt("lost");
    assert!(writer.rename_parts_source(&token, n, &id, "Один").is_err());
    drop((a, writer));
    let (_a, writer) = launch(&user);
    let seen = writer.status().unwrap();
    assert!(seen.available, "{:?}", seen.error);
    assert_eq!(seen.generation, Some(n+1));
    live::interrupt("receive");
    assert!(!reader.sync().unwrap().available);
    assert_eq!(reader.sync().unwrap().generation, Some(n+1));
    live::interrupt("before");
    assert!(writer.rename_parts_source(&seen.workspace_token, n+1, &id, "Два").is_err());
    let failed = writer.sync().unwrap();
    assert!(!failed.available && failed.error.unwrap().contains("не опубликована"));
    let current = writer.sync().unwrap();
    assert!(current.available);
    assert_eq!(current.generation, Some(n+1));
    assert_eq!(writer.parts_import_sources(&current.workspace_token).unwrap()[0].name, "Один");
}

#[test]
fn desktop_delete_and_group_change_preserve_neighbors() {
    use crate::storage::shared_runtime::ReportIndependentEdit;
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("p8");
    tests::source(&base, 100);
    let folder = base.join("legacy");
    let (lease, writer) = launch(&root.path().join("writer"));
    let token = connect(&writer, &folder, false);
    let (_b, reader) = launch(&root.path().join("reader"));
    connect(&reader, &folder, false);
    let revision = writer.execute(Some(&token), Access::Read, |s| {
        s.prepare_management_bootstrap()?;
        s.revision()
    }).unwrap();
    writer.edit_report_independent_settings(Some(&token), revision,
        ReportIndependentEdit::CreateGroupWithMembers {
            id: "grp".into(), name: "Работы".into(), works: vec!["Монтаж, м".into()],
        }).unwrap();
    let status = writer.status().unwrap();
    let (revision, id) = writer.execute(Some(&status.workspace_token), Access::Read, |s| {
        let db = s.connect()?;
        let id = db.query_row("SELECT report_id FROM composed_report_days WHERE day='2024-01-06'",
            [], |r| r.get(0)).map_err(err)?;
        Ok((s.revision()?, id))
    }).unwrap();
    writer.delete_workspace_report_reviewed(&lease, Some(&status.workspace_token), revision,
        status.generation, id, &crate::storage::ManagementJob::new()).unwrap();
    let now = reader.sync().unwrap();
    assert!(now.available, "{:?}", now.error);
    assert_eq!(amounts(&reader), [40.,20.]);
    let counts = live::counts();
    assert_eq!(counts.storage.documents_removed, 1);
    assert_eq!(counts.first_imports, 0);
    reader.execute(Some(&now.workspace_token), Access::Read, |s| {
        let snapshot = s.prepare_management_bootstrap()?;
        assert_eq!((snapshot.reports, snapshot.groups), (1,1));
        Ok(())
    }).unwrap();
}

#[test]
fn desktop_profile_upgrade_and_warm_reopens() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("previous");
    tests::source(&base, 100);
    let folder = base.join("legacy");
    let profile = base.join("private");
    let cache = base.join("cache");
    let mut elapsed = Vec::new();
    let mut overhead = 0;
    for i in 0..=100 {
        let start = std::time::Instant::now();
        let lease = AppRestoreLock::acquire_parts_only(&profile).unwrap();
        let runtime = Runtime::with_incremental(profile.clone(), cache.clone(), &lease).unwrap();
        let state = runtime.status().unwrap();
        assert!(state.available && state.report_parts, "{:?}", state.error);
        let counts = live::counts();
        if i > 0 {
            elapsed.push(start.elapsed().as_micros());
            assert_eq!(counts.first_imports + counts.local_commits + counts.root_commits, 0);
            assert_eq!(counts.data_read + counts.data_written + counts.storage.full_checks, 0);
            assert!(counts.storage.empty() && counts.records.empty());
            assert_eq!(counts.day_indexes, 0);
            overhead += counts.meta_read;
        }
        assert_eq!(amounts(&runtime), [100.,60.,40.,20.]);
        if i == 100 {
            assert!(runtime.sync().unwrap().available);
            connect(&runtime, &folder, false);
            assert_eq!(live::counts().data_read, 0);
        }
    }
    elapsed.sort_unstable();
    println!("DESKTOP_REOPEN 100 in-process us median={} p95={} receiver_metadata={overhead}",
        elapsed[49], elapsed[94]);
}

#[test]
fn desktop_export_previous_shared_selection() {
    let root = tempfile::tempdir().unwrap();
    let folder = if std::env::var("ANALIZ_UPGRADE_FIXTURE").as_deref() == Ok("shared") {
        let exchange = std::env::temp_dir().join("analiz-upgrade-fixture");
        assert_eq!(directory(&exchange).unwrap(), directory(&std::env::temp_dir()).unwrap().join("analiz-upgrade-fixture"));
        exchange.join("before")
    } else {
        root.path().join("before")
    };
    if std::env::var("ANALIZ_UPGRADE_FIXTURE").as_deref() == Ok("shared")
        && std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted") {
        assert_eq!(std::env::var("GITHUB_REPOSITORY").unwrap(), "v2029944-ui/analiz");
        assert_eq!(std::env::var("GITHUB_ACTIONS").unwrap(), "true");
        let remote = PathBuf::from(r"\\localhost\analiz-upgrade-fixture\legacy");
        tests::source_in(&folder, remote, 100);
    } else {
        tests::source(&folder, 100);
    }
    assert!(folder.join("cache/shared-workspace.json").is_file());
    println!("Prepared verified legacy A/B workspace for installed Preview");
}

#[test]
fn desktop_guarded_reset_preserves_sources_and_backup() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("p8");
    tests::source(&base, 100);
    let folder = base.join("legacy");
    let (_lease, writer) = launch(&root.path().join("user"));
    let token = connect(&writer, &folder, false);
    let ids = writer.parts_import_sources(&token).unwrap();
    assert!(writer.preview_reset("obsolete").is_err());
    let confirmed = writer.preview_reset(&token).unwrap();
    let state = writer.reset_shared(&token, &confirmed).unwrap();
    assert_eq!(state.generation, Some(confirmed.found_generation+1));
    assert!(amounts(&writer).is_empty());
    let next = writer.parts_import_sources(&state.workspace_token).unwrap();
    assert_eq!(ids[0].id, next[0].id);
    assert_eq!(ids[1].id, next[1].id);
    assert!(writer.reset_shared(&token, &confirmed).is_err());
    let backup = fs::read_dir(root.path().join("user/cache/f32-reset-backups"))
        .unwrap().next().unwrap().unwrap().path().join("before-reset.sqlite3");
    let db = Connection::open_with_flags(backup, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(db.query_row("SELECT count(*) FROM daily_report_part_rows", [], |r| r.get::<_,i64>(0)).unwrap(), 4);
}

#[test]
fn desktop_repair_needs_consent_and_never_activates_a_foreign_store() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("p8");
    tests::source(&base, 100);
    let folder = directory(&base.join("legacy")).unwrap();
    let home = root.path().join("user");
    let (a, client) = launch(&home);
    connect(&client, &folder, false);
    drop((a, client));
    let cache = home.join("cache/shared-cache").join(hash(folder.to_string_lossy().as_bytes()));
    let db = cache.join("local-parts-v9/reports.sqlite3");
    let corrupt = Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
    corrupt.execute("UPDATE nodes SET value=x'01' WHERE depth=0", []).unwrap();
    drop(corrupt);
    let (_b, client) = launch(&home);
    assert!(!client.status().unwrap().available);
    client.grant(folder.clone()).unwrap();
    assert!(client.connect(&folder).is_err());
    client.connect_with_recovery(&folder, |_| true).unwrap();
    assert_eq!(amounts(&client), [100.,60.,40.,20.]);
    assert_eq!(live::counts().data_read, 0);
    drop((client, _b));
    let local = cache.join("local-parts-v9");
    fs::rename(&local, cache.join("offline")).unwrap();
    let (_c, client) = launch(&home);
    assert!(!client.status().unwrap().available);
    client.grant(folder.clone()).unwrap();
    assert!(client.connect_with_recovery(&folder, |_| false).is_err());
    assert!(!local.exists());
    let confirmed = client.connect_with_recovery(&folder, |_| true).unwrap();
    assert!(confirmed.available && db.is_file());
    assert_eq!(amounts(&client), [100.,60.,40.,20.]);
    fs::rename(&folder, base.join("original")).unwrap();
    fs::create_dir(&folder).unwrap();
    let (_d, other) = launch(&root.path().join("peer"));
    connect(&other, &folder, true);
    assert!(!client.sync().unwrap().available);
    client.grant(folder.clone()).unwrap();
    assert!(client.connect_with_recovery(&folder, |_| panic!("wrong identity")).is_err());
}

#[test]
fn preview9_rename_both_contributions_requires_valid_revision_and_backup() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("p8");
    tests::source(&base, 100);
    let folder = base.join("legacy");
    let (lease, writer) = launch(&root.path().join("writer"));
    let token = connect(&writer, &folder, false);
    let (_b, reader) = launch(&root.path().join("reader"));
    connect(&reader, &folder, false);
    let revision = writer.execute(Some(&token), Access::Read, |s| {
        s.prepare_management_bootstrap()?;
        s.revision()
    }).unwrap();
    let backup = root.path().canonicalize().unwrap().join("before-rename.sqlite3");
    let names = ["Юг".into(), "Север".into(), "Запад".into(), "Восток".into()];
    let rename = |n| writer.rename_organizations(&lease, Some(&token), n, &names, &backup,
        &crate::storage::ManagementJob::new());
    assert!(rename(revision-1).is_err());
    assert!(!backup.exists());
    rename(revision).unwrap();
    assert!(backup.is_file());
    assert!(reader.sync().unwrap().available);
    assert_eq!(amounts(&reader), [100.,60.,40.,20.]);
    let token = reader.status().unwrap().workspace_token;
    reader.execute(Some(&token), Access::Read, |storage| {
        assert_eq!(storage.connect()?.query_row("SELECT count(*) FROM daily_report_part_rows
            WHERE organization IN ('Юг','Север','Запад','Восток')",[],|r| r.get::<_,usize>(0)).unwrap(),4);
        Ok(())
    }).unwrap();
}

#[test]
fn preview9_verified_rebuild_preserves_unrepairable_cache() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("p8");
    tests::source(&base, 100);
    let folder = directory(&base.join("legacy")).unwrap();
    let home = root.path().join("reader");
    let (lease, client) = launch(&home);
    connect(&client, &folder, false);
    drop((client,lease));
    let cache = home.join("cache/shared-cache").join(hash(folder.to_string_lossy().as_bytes()));
    let db = cache.join("local-parts-v9/reports.sqlite3");
    // A damaged pending operation cannot be discarded by granting recovery.
    Connection::open(&db).unwrap().execute_batch("DROP TABLE nodes; UPDATE state SET pending=x'01'").unwrap();
    {
        let (_guard, damaged) = launch(&home);
        damaged.grant(folder.clone()).unwrap();
        assert!(damaged.connect_with_recovery(&folder, |_| true).is_err());
        let probe = Connection::open(&db).unwrap();
        assert_eq!(probe.query_row("SELECT hex(pending) FROM state", [], |r|r.get::<_,String>(0)).unwrap(), "01");
        // Remove the injected fault from this synthetic fixture only.
        probe.execute("UPDATE state SET pending=NULL", []).unwrap();
    }
    let (_b, client) = launch(&home);
    assert!(!client.status().unwrap().available);
    client.grant(folder.clone()).unwrap();
    assert!(client.connect_with_recovery(&folder, |_| false).is_err());
    client.connect_with_recovery(&folder, |_| true).unwrap();
    assert_eq!(amounts(&client), [100.,60.,40.,20.]);
    assert!(fs::read_dir(cache).unwrap().flatten().any(|f| f.file_name().to_string_lossy()
        .starts_with("preserved-ab-") && f.path().join("original/reports.sqlite3").is_file()));
}

#[test]
fn preview9_confirmed_xlsx_can_replace_two_identical_keys() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("new");
    fs::create_dir(&folder).unwrap();
    let (_lease, writer) = launch(&root.path().join("writer"));
    connect(&writer, &folder, true);
    let options = PartsWorkbook::Legacy { options: LegacyOptions {
        sheet: "xl/worksheets/sheet1.xml".into(), kind: "day".into(), start: "2024-01-06".into(),
        organizations: ["СМУ16".into(), "АВТО".into(), "ТРАК".into(), "ЦЕНТР".into()],
        period_dates: Some(vec!["2024-01-06".into(), "2024-01-07".into()]),
        mappings: Some((0..2).map(|i| TripleMapping {
            header_row: 1, work_col: 3 * i + 1, count_col: 3 * i + 2, amount_col: 3 * i + 3,
        }).collect()),
    }};

    for amount in [50,65] {
        let path = root.path().join(format!("duplicate-{amount}.xlsx"));
        tests::write_contribution(&path, "СМУ16", 5, amount, 20, true);
        let file = path.to_str().unwrap();
        let token = writer.status().unwrap().workspace_token;
        let source = writer.parts_import_sources(&token).unwrap()[0].id.clone();
        let review = writer.preview_parts_import(&token, file, &options, &source).unwrap();
        let mut flags = PartsImportConfirmation {
            replace_part: false, accept_other_source: false, accept_quality: true,
        };
        if amount == 65 {
            assert!(writer.apply_parts_import(&token,file,&options,&source,&review.review_token,&flags).is_err());
            flags.replace_part = true;
        }
        writer.apply_parts_import(&token,file,&options,&source,&review.review_token,&flags).unwrap();
    }
    assert_eq!(amounts(&writer), [65.,65.,20.,20.]);
}

#[test]
fn review9_only_confirmed_replacement_of_period_reaches_peer() {
    use crate::storage::{import_apply_tests, ImportConfirmation, ImportJob};
    use analiz_import_core::StageArea;
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("new");
    fs::create_dir(&folder).unwrap();
    let (_a, writer) = launch(&root.path().join("writer"));
    connect(&writer, &folder, true);
    let (_b, reader) = launch(&root.path().join("reader"));
    connect(&reader, &folder, false);
    let area = StageArea::open(root.path().join("stage")).unwrap();
    let source = root.path().join("period.xlsx");
    for kind in ["week", "month"] {
        let apply = |n, allow| {
            if n == 3 {
                import_apply_tests::named_fixture(&source, n, r"Монтаж\демонтаж");
            } else {
                import_apply_tests::named_fixture(&source, n, "Монтаж /демонтаж");
            }
            let start = if kind == "week" { "2024-01-01" } else { "2024-02-01" };
            let input = import_apply_tests::prepared(&area, &source, kind, start);
            let token = writer.status().unwrap().workspace_token;
            let attempt = kind.len() as u64 * 100 + n as u64 * 2 + u64::from(allow);
            let attempt = format!("{attempt:032x}");
            let review = "f".repeat(64);
            let result = writer.execute_excel(Some(&token), Access::ManualPeriodWrite, &review, Some(&attempt), |store| {
                let preview = store.preview_import(&input)?;
                let result = store.apply_import(&input, &preview, ImportConfirmation {
                    replace_exact: allow, ..Default::default()
                }, &ImportJob::new(), |_| {})?;
                Ok(result)
            });
            let proof = writer.manual_excel_outcome(&token, &review, &attempt).unwrap();
            assert_eq!(proof["status"], if result.is_ok() { "confirmed" } else { "rejected" });
            if let Ok(ref receipt) = result {
                assert_eq!(proof["receipt"], serde_json::to_value(receipt).unwrap());
            }
            result
        };
        assert_eq!(apply(2, false).unwrap().reports, 1);
        let before = reader.sync().unwrap().generation;
        assert!(apply(3, false).unwrap_err().contains("explicit confirmation"));
        assert_eq!(reader.sync().unwrap().generation, before);
        assert_eq!(apply(3, true).unwrap().replaced, 1);
        let status = reader.sync().unwrap();
        assert_eq!(status.generation, Some(before.unwrap()+1));
        reader.execute(Some(&status.workspace_token), Access::Read, |store| {
            let db = store.connect()?;
            let totals: (i64,i64) = db.query_row(
                "SELECT count(DISTINCT id), count(r.row_index) FROM reports d
                 JOIN report_rows r ON d.id=r.report_id WHERE report_type=?1", [kind],
                |row| Ok((row.get(0)?,row.get(1)?))).map_err(err)?;
            assert_eq!(totals, (1,3));
            let work: String = db.query_row(
                "SELECT r.work FROM reports d JOIN report_rows r ON d.id=r.report_id
                 WHERE report_type=?1 ORDER BY row_index LIMIT 1", [kind], |row| row.get(0)).map_err(err)?;
            assert_eq!(work, r"Монтаж\демонтаж 3");
            Ok(())
        }).unwrap();
    }
}

#[test]
fn preview9_source_lookup_waits_for_a_short_publication_lock() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("new");
    fs::create_dir(&folder).unwrap();
    let (_lease, runtime) = launch(&root.path().join("reader"));
    let token = connect(&runtime, &folder, true);
    let generation = runtime.status().unwrap().generation;
    let lock = lock_publication(&directory(&folder).unwrap()).unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        drop(lock);
    });
    let sources = runtime.parts_import_sources(&token);
    release.join().unwrap();
    assert_eq!(sources.unwrap().len(), 2);
    assert_eq!(runtime.status().unwrap().generation, generation);
}

#[test]
fn reviewed_shared_numeric_edit_keeps_the_other_source_in_the_index() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("p8");
    tests::source(&base, 100);
    let folder = directory(&base.join("legacy")).unwrap();
    let home = root.path().join("writer");
    let (_a, writer) = launch(&home);
    let token = connect(&writer, &folder, false);
    let (_b, reader) = launch(&root.path().join("reader"));
    connect(&reader, &folder, false);
    let cache = home.join("cache/shared-cache").join(hash(folder.to_string_lossy().as_bytes()));
    let db = cache.join("local-parts-v9/reports.sqlite3");
    assert!(db.is_file());
    // The workbook stores its diagnostics as JSON. The direct input uses no
    // diagnostics. Match its representation before testing a numeric-only edit.
    let id = writer.parts_import_sources(&token).unwrap()[0].id.clone();
    let rev = writer.execute(Some(&token), Access::Read, |s| s.revision()).unwrap();
    let baseline = [parts_tests::value("Монтаж, м", Some(10.), Some(100.))];
    let seed = crate::storage::report_parts::DayPart {
        day: "2024-01-06", source_id: &id, file_sha256: [54;32],
        organizations: &["СМУ16"], rows: &baseline,
    };
    writer.apply_shared_day_part(Some(&token), rev, &seed, true).unwrap();
    reader.sync().unwrap();
    assert_eq!(amounts(&reader), [100.,60.,40.,20.]);
    Connection::open(db).unwrap().execute_batch(
        "CREATE TRIGGER protect_other_source BEFORE DELETE ON report_rows
         WHEN OLD.organization='АВТО' BEGIN SELECT RAISE(ABORT,'unrelated index deletion'); END;"
    ).unwrap();
    let revision = writer.execute(Some(&token), Access::Read, |s| s.revision()).unwrap();
    let rows = [parts_tests::value("Монтаж, м",Some(10.),Some(130.))];
    let part = crate::storage::report_parts::DayPart {
        day: "2024-01-06", source_id: &id, file_sha256: [55;32],
        organizations: &["СМУ16"], rows: &rows,
    };
    assert!(writer.apply_shared_day_part(Some(&token), revision + 1, &part, true).is_err());
    assert_eq!(amounts(&writer), [100.,60.,40.,20.]);
    writer.apply_shared_day_part(Some(&token), revision, &part, true).unwrap();
    reader.sync().unwrap();
    for client in [&writer,&reader] {
        assert_eq!(amounts(client), [130.,60.,40.,20.]);
        let token = client.status().unwrap().workspace_token;
        client.execute(Some(&token), Access::Read, |s| {
            let db = s.connect()?;
            assert_eq!(parts_tests::amount(&db,"2024-01-06"),190.);
            assert_eq!(parts_tests::amount(&db,"2024-01-07"),60.);
            Ok(())
        }).unwrap();
    }
}

#[test]
fn reviewed_swap_with_duplicate_work_keys_preserves_each_occurrence_and_backup() {
    use crate::storage::report_parts::{DayPart,PartRow};
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("p8");
    tests::source(&base, 100);
    let folder = base.join("legacy");
    let home = root.path().join("writer");
    let (lease, writer) = launch(&home);
    let token = connect(&writer, &folder, false);
    let (_b, reader) = launch(&root.path().join("reader"));
    connect(&reader, &folder, false);
    let id = writer.parts_import_sources(&token).unwrap()[0].id.clone();
    let row = |organization,amount| PartRow {
        organization, work:"Сборка", count:Some(1.), amount:Some(amount),
    };
    let part = DayPart {
        day:"2024-01-06", source_id:&id, file_sha256:[76;32],
        organizations:&["СМУ16","АВТО"],
        rows:&[row("СМУ16",1.),row("СМУ16",2.),row("АВТО",3.),row("АВТО",4.)],
    };
    let rev = writer.execute(Some(&token), Access::Read, |s| s.revision()).unwrap();
    writer.apply_shared_day_part(Some(&token),rev,&part,true).unwrap();
    let token = writer.status().unwrap().workspace_token;
    let revision = writer.execute(Some(&token), Access::Read, |s| {
        s.prepare_management_bootstrap()?;
        s.revision()
    }).unwrap();
    let backup = root.path().canonicalize().unwrap().join("before-swap.sqlite3");
    let names = ["АВТО".into(),"СМУ16".into(),"ТРАК".into(),"ЦЕНТР".into()];
    let rename = |n| writer.rename_organizations(&lease,Some(&token),n,&names,&backup,
        &crate::storage::ManagementJob::new());
    let before = reader.sync().unwrap().generation;
    assert!(rename(revision-1).is_err());
    assert!(!backup.exists());
    assert_eq!(reader.sync().unwrap().generation,before);
    rename(revision).unwrap();
    assert_eq!(reader.sync().unwrap().generation,Some(before.unwrap()+1));
    let verify = |db:&Connection,a:&str,b:&str| {
        let mut stmt = db.prepare("SELECT organization,amount FROM daily_report_part_rows
            JOIN report_data_sources ON id=source_id ORDER BY day,slot,row_no").unwrap();
        let data = stmt.query_map([], |r|Ok((r.get::<_,String>(0)?,r.get::<_,f64>(1)?))).unwrap()
            .collect::<rusqlite::Result<Vec<_>>>().unwrap();
        assert_eq!(data,[(a.into(),1.),(a.into(),2.),(b.into(),3.),(b.into(),4.),
                         (b.into(),60.),(a.into(),40.),(b.into(),20.)]);
    };
    assert!(backup.is_file());
    verify(&Connection::open_with_flags(&backup,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap(),"СМУ16","АВТО");
    drop((writer,lease));
    let (_next,reopened) = launch(&home);
    for client in [&reopened,&reader] {
        let token = client.status().unwrap().workspace_token;
        client.execute(Some(&token),Access::Read,|s| {
            let db=s.connect()?;
            verify(&db,"АВТО","СМУ16");
            assert_eq!(parts_tests::amount(&db,"2024-01-06"),70.);
            assert_eq!(parts_tests::amount(&db,"2024-01-07"),60.);
            Ok(())
        }).unwrap();
    }
}

fn legacy_group(base: &Path, name: &str, work: &str) {
    use crate::storage::shared_runtime::ReportIndependentEdit;
    tests::source(base, 100);
    let personal = base.join("private");
    let lease = AppRestoreLock::acquire_parts_only(&personal).unwrap();
    let old = Runtime::with_parts_only(personal, base.join("cache"), &lease).unwrap();
    let token = old.status().unwrap().workspace_token;
    let revision = old.execute(Some(&token), Access::Read, |s| {
        s.prepare_management_bootstrap()?;
        s.revision()
    }).unwrap();
    old.edit_report_independent_settings(Some(&token), revision,
        ReportIndependentEdit::CreateGroupWithMembers {
            id: "crew".into(), name: name.into(), works: vec![work.into()],
        }).unwrap();
}

#[test]
fn startup_legacy_group_preserves_display_punctuation_and_backup() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("old");
    legacy_group(&base, "Монтаж//ремонт", "Сборка/");
    let folder = directory(&base.join("legacy")).unwrap();
    let original = path(&folder, head(&folder).unwrap());
    let proof = migration::digest(&original).unwrap();
    let (lease, client) = launch(&base);
    let status = client.status().unwrap();
    assert!(status.available, "{:?}", status.error);
    let pin = status.generation.unwrap();
    let backup = folder.join("analiz-generation-live.snapshot/preview8-original.snapshot");
    assert_eq!(migration::digest(&backup).unwrap(), proof);
    assert_eq!(migration::digest(&original).unwrap(), proof);
    drop((client, lease));
    let (_a, reopened) = launch(&base);
    let (_b, reader) = launch(&root.path().join("peer"));
    connect(&reader, &folder, false);
    for runtime in [&reopened, &reader] {
        let status = runtime.status().unwrap();
        assert_eq!(status.generation, Some(pin));
        assert_eq!(amounts(runtime), [100., 60., 40., 20.]);
        runtime.execute(Some(&status.workspace_token), Access::Read, |s| {
            let db = s.connect()?;
            let group: String = db.query_row(
                "SELECT json_extract(json, '$.groups[0]') FROM kv WHERE name='settings'",
                [], |row| row.get(0)).unwrap();
            let value: serde_json::Value = serde_json::from_str(&group).unwrap();
            assert_eq!(value["name"], "Монтаж//ремонт");
            assert_eq!(value["works"][0], "Сборка/");
            Ok(())
        }).unwrap();
    }
}

#[test]
fn startup_rejected_label_keeps_original_and_allows_explicit_retry() {
    rejected_legacy_group("Испытание", "Узел/../пример", live::LEGACY_READER_ERROR);
    rejected_legacy_group("Узел/../пример", "Испытание", live::LABEL_ERROR);
}

fn rejected_legacy_group(group: &str, work: &str, message: &str) {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("old");
    legacy_group(&base, group, work);
    let folder = directory(&base.join("legacy")).unwrap();
    let original = path(&folder, head(&folder).unwrap());
    let proof = migration::digest(&original).unwrap();
    let (_lease, client) = launch(&base);
    for status in [client.status().unwrap(), client.sync().unwrap()] {
        assert!(!status.available && !status.pending && status.manual_retry_only);
        assert_eq!(status.error.as_deref(), Some(message));
        assert!(!status.error.unwrap().contains("Узел"));
        assert!(!folder.join("analiz-generation-live.snapshot").exists());
        assert_eq!(migration::digest(&original).unwrap(), proof);
    }
}

#[test]
fn startup_reports_actual_steps_without_second_migration() {
    use crate::storage::StartupPhase::*;
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("old");
    tests::source(&base, 100);
    let checkout = || {
        let events = std::cell::RefCell::new(Vec::new());
        let personal = base.join("private");
        let lease = AppRestoreLock::acquire_parts_only(&personal).unwrap();
        let runtime = Runtime::with_startup_progress(personal, base.join("cache"), &lease,
            &|stage| events.borrow_mut().push(stage)).unwrap();
        (events.into_inner(), runtime.status().unwrap())
    };
    live::interrupt("damaged");
    let (events, failed) = checkout();
    assert_eq!(events, [Shared, Backup, CheckCopy, RestoreCheck, ConnectionProblem]);
    assert!(!failed.available && !failed.manual_retry_only);
    assert!(head(&base.join("legacy")).is_ok());
    let (events, current) = checkout();
    let mut steps = Vec::new();
    let mut counts = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for event in events {
        match event {
            RestoredDays(n, total) => counts[0].push((n, total)),
            PreparedDays(n, total) => counts[1].push((n, total)),
            SavedParts(n, total) => counts[2].push((n, total)),
            VerifiedTables(n, total) => counts[3].push((n, total)),
            phase => steps.push(phase),
        }
    }
    assert_eq!(steps, [Shared, Backup, CheckCopy, RestoreCheck, RestoreIntegrity,
        Convert, Publish, Verify, Activate, LocalCopy, Synchronize]);
    for series in &counts {
        let total = series[0].1;
        assert!(total > 0 && series.len() <= 101);
        assert_eq!(series[0], (0, total));
        assert_eq!(series.last(), Some(&(total, total)));
        assert!(series.windows(2).all(|w| w[1].0 > w[0].0 && w[1].1 == total));
    }
    assert_eq!(counts[0].last(), Some(&(2, 2)));
    assert_eq!(counts[1], counts[0]);
    assert!(current.available && current.report_parts);
    let (events, reopened) = checkout();
    assert_eq!(events, [Shared, Synchronize]);
    assert!(reopened.available);
    assert_eq!(reopened.generation, current.generation);
    let counts = live::counts();
    assert_eq!(counts.first_imports, 0);
    assert_eq!(counts.data_read, 0);
    assert!(counts.indexed.is_empty());
}

#[test]
fn manual_excel_recovers_an_exact_lost_ack_without_resubmission() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("p8");
    tests::source(&base, 100);
    let folder = base.join("legacy");
    let (_lease, writer) = launch(&root.path().join("writer"));
    connect(&writer, &folder, false);
    let peer = root.path().join("reader");
    let (lease, reader) = launch(&peer);
    connect(&reader, &folder, false);
    let n = reader.status().unwrap().generation.unwrap();
    live::interrupt("lost");
    replace(&writer, &root.path().join("a.xlsx"));
    assert_eq!(reader.sync().unwrap().generation, Some(n + 1));
    assert_eq!(amounts(&reader), [130.,60.,40.,20.]);
    drop((reader, lease));
    let (_lease2, reopened) = launch(&peer);
    assert_eq!(amounts(&reopened), amounts(&writer));
}

#[test]
fn manual_attempt_proof_separates_refusal_publication_and_unavailable_copy() {
    use crate::storage::shared_runtime::WorkbookInput;
    for (fault, expected) in [
        ("changed", "rejected"),
        ("peer", "rejected"),
        ("prepare_excel", "rejected"),
        ("before", "unknown"),
        ("lost", "confirmed"),
        ("after_excel", "refresh"),
        ("ok", "confirmed"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("p8");
        tests::source(&base, 100);
        let folder = base.join("legacy");
        let profile = root.path().join("author");
        let (lease, writer) = launch(&profile);
        let token = connect(&writer, &folder, false);
        let (_b, reader) = launch(&root.path().join("other"));
        connect(&reader, &folder, false);
        let n = reader.status().unwrap().generation.unwrap();
        let source = writer.parts_import_sources(&token).unwrap()[0].id.clone();
        let options = PartsWorkbook::Legacy { options: LegacyOptions {
            sheet: "xl/worksheets/sheet1.xml".into(), kind: "day".into(), start: "2024-01-06".into(),
            organizations: ["СМУ16".into(), "АВТО".into(), "ТРАК".into(), "ЦЕНТР".into()],
            period_dates: Some(vec!["2024-01-06".into(), "2024-01-07".into()]),
            mappings: Some((0..2).map(|i| TripleMapping {
                header_row: 1, work_col: 3*i+1, count_col: 3*i+2, amount_col: 3*i+3,
            }).collect()),
        }};
        let path = root.path().join("single.xlsx");
        tests::write_book(&path, "СМУ16", 10, 130, 40);
        let file = path.to_str().unwrap();
        // Recheck without reopening the picker. The previous stage holds an
        // exclusive recovery lock and must be dropped before replacement.
        writer.preview_parts_import(&token, file, &options, &source).unwrap();
        assert_eq!(amounts(&writer), [100., 60., 40., 20.]);
        let review = writer.preview_parts_import(&token, file, &options, &source).unwrap();
        let flags = PartsImportConfirmation { replace_part: true, accept_other_source: true, accept_quality: true };
        match fault {
            "changed" => tests::write_book(&path, "СМУ16", 10, 132, 40),
            "peer" => replace(&reader, &path),
            "ok" => {}
            _ => live::interrupt(fault),
        }
        let attempt = "acef".repeat(8);
        let call = || writer.apply_manual_excel(WorkbookInput {
            workspace: &token, source: file, options: &options, source_id: &source,
        }, &review.review_token, &flags, None, &attempt);
        let result = call();
        assert_eq!(result.is_ok(), expected=="confirmed", "{fault}: {:?}", result.err());
        assert!(call().is_err());
        let proof = writer.manual_excel_outcome(&token, &review.review_token, &attempt).unwrap();
        assert_eq!(proof["status"], expected, "{fault}");
        if fault == "changed" { assert_eq!(proof["reason"], "snapshot"); }
        if fault == "prepare_excel" { assert_eq!(proof["reason"], "prepare"); }
        if fault == "peer" { assert_eq!(proof["reason"], "stale"); }
        if matches!(expected, "confirmed" | "refresh") {
            assert_eq!(proof["receipt"], serde_json::to_value(&review).unwrap());
        }
        assert!(writer.manual_excel_outcome(&token, "foreign", &attempt).is_err());
        assert!(writer.manual_excel_outcome("foreign", &review.review_token, &attempt).is_err());
        assert!(writer.manual_excel_outcome(&token, &review.review_token, &"b".repeat(32)).is_err());
        let changed = !matches!(fault,"changed" | "before" | "prepare_excel");
        assert_eq!(reader.sync().unwrap().generation, Some(n + u64::from(changed)), "{fault}");
        assert_eq!(amounts(&reader), [if changed {130.} else {100.}, 60., 40., 20.]);
        drop((writer, lease));
        let (_lease, reopened) = launch(&profile);
        if !reopened.status().unwrap().available { assert!(reopened.sync().unwrap().available); }
        assert_eq!(amounts(&reopened), amounts(&reader));
    }
}

#[test]
fn manual_shared_sheet_reuse_revalidates_files_and_prepared_documents() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("p8");
    tests::source(&base, 100);
    let profile = root.path().join("client");
    let (_lease, writer) = launch(&profile);
    let token = connect(&writer, &base.join("legacy"), false);
    let id = writer.parts_import_sources(&token).unwrap()[0].id.clone();
    let options = PartsWorkbook::Legacy { options: LegacyOptions {
        sheet: "xl/worksheets/sheet1.xml".into(), kind: "day".into(), start: "2024-01-06".into(),
        organizations: ["СМУ16".into(), "АВТО".into(), "ТРАК".into(), "ЦЕНТР".into()],
        period_dates: Some(vec!["2024-01-06".into(), "2024-01-07".into()]),
        mappings: Some((0..2).map(|i| TripleMapping {
            header_row: 1, work_col: 3*i+1, count_col: 3*i+2, amount_col: 3*i+3,
        }).collect()),
    }};
    let path = root.path().join("input.xlsx");
    let file = path.to_str().unwrap();
    let flags = PartsImportConfirmation { replace_part: true, accept_other_source: true, accept_quality: true };
    for tamper in [true, false] {
        tests::write_book(&path, "СМУ16", 10, 130, 40);
        // Two triples require another pass. Discovery omits both numeric sums.
        let discovery = discover_for_review(&writer, &token, &path, &profile);
        let review = writer.preview_parts_import(&token, file, &options, &id).unwrap();
        assert!(!discovery.exists(), "release incomplete discovery before selecting both triples");
        let dir = only_manual_stage(&profile);
        let document = dir.join("report-1.json");
        assert!(document.is_file());
        if tamper {
            fs::write(&document, b"{}").unwrap();
        }
        let applied = writer.apply_parts_import(&token, file, &options, &id, &review.review_token, &flags);
        if tamper {
            assert!(applied.is_err(), "must verify sealed documents, not reparse over corruption");
            assert_eq!(amounts(&writer), [100., 60., 40., 20.]);
        } else {
            applied.unwrap();
            assert_eq!(amounts(&writer), [130., 60., 40., 20.]);
        }
        assert!(!dir.exists(), "one-shot cache retained after apply");
    }
}

#[test]
fn manual_overlap_backoff_rechecks_a_short_lock_and_stops_at_the_budget() {
    let root = tempfile::tempdir().unwrap();
    let folder = directory(root.path()).unwrap();
    let mut guard = Some(lock_publication(&folder).unwrap());
    let mut waits = Vec::new();
    let acquired = live::lock_existing(&folder, |delay| {
        waits.push(delay.as_millis());
        if waits.iter().sum::<u128>() >= 200 {
            drop(guard.take());
        }
    }).unwrap();
    assert_eq!(waits, [50, 100, 200]);
    let mut total = 0;
    assert!(live::lock_existing(&folder, |delay| total += delay.as_millis()).is_err());
    assert_eq!(total, 6000);
    drop(acquired);
    assert!(live::lock_existing(&folder, |_| panic!("uncontended lock slept")).is_ok());
    assert!(live::lock_existing(&folder.join("missing"), |_| panic!("retried I/O error")).is_err());
}

#[test]
fn manual_far_columns_keep_diagnostics_and_facts_on_both_clients() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("p8");
    tests::source(&base, 100);
    let folder = base.join("legacy");
    let (_a, writer) = launch(&root.path().join("author"));
    let token = connect(&writer, &folder, false);
    let (_b, peer) = launch(&root.path().join("peer"));
    connect(&peer, &folder, false);
    let id = writer.parts_import_sources(&token).unwrap()[0].id.clone();
    let options = PartsWorkbook::Legacy { options: LegacyOptions {
        sheet: "xl/worksheets/sheet1.xml".into(), kind: "day".into(), start: "2024-01-06".into(),
        organizations: ["СМУ16".into(), "АВТО".into(), "ТРАК".into(), "ЦЕНТР".into()],
        period_dates: Some(vec!["2024-01-06".into()]),
        mappings: Some(vec![TripleMapping {
            header_row: 1, work_col: 2049, count_col: 5000, amount_col: 10000,
        }]),
    }};
    let path = root.path().join("physical.xlsx");
    let file = path.to_str().unwrap();
    let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
    zip.start_file("xl/worksheets/sheet1.xml", zip::write::SimpleFileOptions::default()).unwrap();
    write!(zip, r#"<worksheet><dimension ref="A1"/><sheetData>
        <row r="1"><c r="BZU1" t="inlineStr"><is><t>Работа</t></is></c><c r="GJH1" t="inlineStr"><is><t>Количество</t></is></c><c r="NTP1" t="inlineStr"><is><t>Сумма</t></is></c></row>
        <row r="2"><c r="BZU2" t="inlineStr"><is><t>СМУ16</t></is></c><c r="GJH2"><v>10</v></c><c r="NTP2"><v>131</v></c></row>
        <row r="30005"><c r="BZT30005"><v>999</v></c><c r="BZU30005" t="inlineStr"><is><t xml:space="preserve">  private-work\2  </t></is></c><c r="GJH30005"><v>10</v></c><c r="NTP30005"><v>130</v></c></row>
        </sheetData></worksheet>"#).unwrap();
    zip.start_file("xl/workbook.xml", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(r#"<workbook xmlns:r="r"><sheets><sheet name="Отчёт" r:id="r1"/></sheets></workbook>"#.as_bytes()).unwrap();
    zip.start_file("xl/_rels/workbook.xml.rels", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(br#"<Relationships><Relationship Id="r1" Target="worksheets/sheet1.xml"/></Relationships>"#).unwrap();
    drop(zip.finish().unwrap());
    let profile = root.path().join("author");
    let discovery = discover_for_review(&writer, &token, &path, &profile);
    let flags = PartsImportConfirmation { replace_part: true, accept_other_source: true, accept_quality: false };
    let r = writer.preview_parts_import(&token, file, &options, &id).unwrap();
    assert!(r.quality.requires_acknowledgment());
    // All three fields were already captured, including the far edge.
    assert_eq!(only_manual_stage(&profile), discovery);
    assert!(discovery.join("report-1.json").is_file());
    assert!(writer.apply_parts_import(&token, file, &options, &id, &r.review_token, &flags).is_err());
    assert!(!discovery.exists(), "release the cache even on refusal");
    assert_eq!(amounts(&writer), [100., 60., 40., 20.]);
    let review = writer.preview_parts_import(&token, file, &options, &id).unwrap();
    let accepted = PartsImportConfirmation { accept_quality: true, ..flags };
    writer.apply_parts_import(&token, file, &options, &id, &review.review_token, &accepted).unwrap();
    assert!(peer.sync().unwrap().available);
    for client in [&writer, &peer] {
        assert_eq!(amounts(client), [130., 60., 40., 20.]);
        client.execute(Some(&client.status().unwrap().workspace_token), Access::Read, |store| {
            let db = store.connect()?;
            let work: String = db.query_row(
                "SELECT work FROM daily_report_part_rows WHERE day='2024-01-06' AND source_id=?1",
                [&id], |r| r.get(0)).map_err(err)?;
            assert_eq!(work, r"  private-work\2  ");
            let issue: String = db.query_row("SELECT issues FROM daily_report_part_quality
                WHERE day='2024-01-06' AND source_id=?1", [&id], |r| r.get(0)).map_err(err)?;
            let issues: serde_json::Value = serde_json::from_str(&issue).map_err(err)?;
            assert!(issues.as_array().unwrap().iter().any(|entry|
                entry["expected_amount"] == 131.0 && entry["actual_amount"] == 130.0));
            let report: String = db.query_row(
                "SELECT report_id FROM composed_report_days WHERE day='2024-01-06'",
                [], |row| row.get(0),
            ).map_err(err)?;
            let page = store.report_quality_page(store.revision()?, &report,
                crate::storage::QualityScope::Report, 0, 50)?;
            let page = serde_json::to_value(page).map_err(err)?;
            assert!(page["issues"].as_array().unwrap().iter().any(|row|
                row["expected"]["amount"] == 131.0 && row["actual"]["amount"] == 130.0
                && row["cells"].as_array().is_some_and(|cells| !cells.is_empty())));
            Ok(())
        }).unwrap();
    }
}

fn only_manual_stage(profile: &Path) -> std::path::PathBuf {
    let mut dirs = fs::read_dir(profile.join("cache/manual-sheet-cache")).unwrap()
        .map(|entry| entry.unwrap().path()).filter(|path| path.is_dir());
    let dir = dirs.next().expect("manual stage missing");
    assert!(dirs.next().is_none(), "more than one staging directory");
    dir
}

fn discover_for_review(writer: &Runtime, token: &str, path: &Path, profile: &Path) -> std::path::PathBuf {
    writer.execute(Some(token), Access::Read, |store| {
        let area = writer.manual_sheet_area(store)?.unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let stage = area.discover_manual(path, analiz_import_core::Limits::shared_manual(), &cancel, |_| {})
            .map_err(err)?;
        assert_eq!(stage.sheet_names().map_err(err)?.len(), 1);
        assert!(stage.stats().stored_cells < stage.stats().cells);
        writer.keep_manual_sheets(token, path.to_str().unwrap(), stage, &cancel)
    }).unwrap();
    only_manual_stage(profile)
}

// Two years, two dates per sheet. The invalid field may occur after good days.
fn wide_pair_book(path: &Path, second: &str, warning: bool) {
    pair_labels(path, "Монтаж / демонтаж", second, warning, 4);
}

fn xml_label(work: &str) -> String {
    work.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\r', "&#13;")
}

fn pair_labels(path: &Path, first: &str, second: &str, warning: bool, row: usize) {
    use std::io::Write;
    let mut book = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let mut part = |name: &str, text: &str| {
        book.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        book.write_all(text.as_bytes()).unwrap();
    };
    part("xl/workbook.xml", r#"<workbook xmlns:r="r"><sheets>
        <sheet name="first" sheetId="1" r:id="r1"/>
        <sheet name="private-name" sheetId="2" r:id="r2"/></sheets></workbook>"#);
    part("xl/_rels/workbook.xml.rels", r#"<Relationships>
        <Relationship Id="r1" Target="worksheets/sheet4.xml" Type="worksheet"/>
        <Relationship Id="r2" Target="worksheets/sheet3.xml" Type="worksheet"/></Relationships>"#);
    for (n, year, work) in [(4, 2024, first), (3, 2025, second)] {
        let work = xml_label(work);
        let control = if warning { 131 } else { 130 };
        let (year, d1, d2) = match (row, n) {
            (3638, 4) => (2023, "09", "10"),
            (1819, 4) => (2023, "10", "11"),
            _ => (year, "05", "06"),
        };
        part(&format!("xl/worksheets/sheet{n}.xml"), &format!(r#"<worksheet><sheetData>
            <row r="1"><c r="A1" t="inlineStr"><is><t>Работа</t></is></c>
            <c r="B1" t="inlineStr"><is><t>{year}-01-{d1}</t></is></c>
            <c r="D1" t="inlineStr"><is><t>{year}-01-{d2}</t></is></c></row>
            <row r="2"><c r="B2" t="inlineStr"><is><t>Количество</t></is></c>
            <c r="C2" t="inlineStr"><is><t>Сумма</t></is></c>
            <c r="D2" t="inlineStr"><is><t>Количество</t></is></c>
            <c r="E2" t="inlineStr"><is><t>Сумма</t></is></c></row>
            <row r="3"><c r="A3" t="inlineStr"><is><t>СМУ16</t></is></c>
            <c r="B3"><v>1</v></c><c r="C3"><v>21</v></c><c r="D3"><v>1</v></c><c r="E3"><v>{control}</v></c></row>
            <row r="{row}"><c r="A{row}" t="inlineStr"><is><t>{work}</t></is></c>
            <c r="B{row}"><v>1</v></c><c r="C{row}"><v>21</v></c><c r="D{row}"><v>1</v></c><c r="E{row}"><v>130</v></c></row>
            </sheetData><mergeCells><mergeCell ref="A1:A2"/><mergeCell ref="B1:C1"/>
            <mergeCell ref="D1:E1"/></mergeCells></worksheet>"#));
    }
    book.finish().unwrap();
}

#[test]
fn manual_excel_wide_batch_survives_lost_ack_and_duplicate_save() {
    use crate::storage::shared_runtime::WorkbookInput;

    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("shared");
    fs::create_dir(&folder).unwrap();
    let (_author, writer) = launch(&temp.path().join("author"));
    let token = connect(&writer, &folder, true);
    let (_reader, peer) = launch(&temp.path().join("reader"));
    connect(&peer, &folder, false);
    let before = peer.status().unwrap().generation.unwrap();
    let source = &writer.parts_import_sources(&token).unwrap()[0].id;
    let options = PartsWorkbook::Wide { options: Default::default() };
    let flags = PartsImportConfirmation {
        replace_part: true,
        accept_other_source: true,
        accept_quality: true,
    };
    let path = temp.path().join("book.xlsx");
    wide_pair_book(&path, "Проверка", false);
    let file = path.to_str().unwrap();
    let attempt = "a2".repeat(16);
    let preview = || writer.preview_parts_import(&token, file, &options, source).unwrap();
    let review = preview();
    assert_eq!(review.changed_count, 4);
    assert!(amounts(&peer).is_empty());
    let save = || writer.apply_manual_excel(
        WorkbookInput { workspace: &token, source: file, options: &options, source_id: source },
        &review.review_token, &flags, None, &attempt,
    );
    live::interrupt("lost");
    assert_eq!(save().unwrap().changed_count, 4);
    assert!(save().is_err());
    let proof = writer.manual_excel_outcome(&token, &review.review_token, &attempt).unwrap();
    assert_eq!(proof["status"], "confirmed");
    assert_eq!(peer.sync().unwrap().generation, Some(before + 1));
    assert_eq!(amounts(&peer), [21., 130., 21., 130.]);
    assert_eq!(amounts(&writer), amounts(&peer));
    assert_eq!(preview().changed_count, 0);
    assert_eq!(writer.status().unwrap().generation, Some(before + 1));
}

#[test]
fn manual_wide_rejects_control_characters_in_preview_and_rechecks_consent() {
    use crate::storage::shared_runtime::WorkbookInput;
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("seed");
    tests::source(&base, 100);
    let folder = base.join("legacy");
    let profile = root.path().join("writer");
    let (lease, writer) = launch(&profile);
    let token = connect(&writer, &folder, false);
    let (_other, reader) = launch(&root.path().join("reader"));
    connect(&reader, &folder, false);
    let generation = reader.status().unwrap().generation.unwrap();
    let id = writer.parts_import_sources(&token).unwrap()[0].id.clone();
    let options = PartsWorkbook::Wide { options: Default::default() };
    let path = root.path().join("private-file.xlsx");
    let file = path.to_str().unwrap();
    let preview = || writer.preview_parts_import(&token, file, &options, &id);
    let input = || WorkbookInput { workspace: &token, source: file, options: &options, source_id: &id };
    for title in ["private-work\n/private/root", r"private-work\..\2", r"C:\private-work\2", "private-work token=xyz"] {
        wide_pair_book(&path, title, false);
        let review = preview().expect("a title is free text");
        assert_eq!(review.report_count, 4);
        wide_pair_book(&path, &format!("{title}\u{7f}"), false);
        // A previously valid review must not authorize the changed book.
        assert!(writer.apply_parts_import(&token, file, &options, &id, &review.review_token,
            &PartsImportConfirmation { replace_part: true, accept_other_source: true, accept_quality: true }).is_err());
        let refused = preview().err().expect("invalid control passed preview");
        assert!(refused.contains("управляющий символ"));
        for part in ["XLSX-WORK", "лист 2", "2025-01-05", "A4"] {
            assert!(refused.contains(part), "{refused}");
        }
        assert!(!refused.contains("private") && !refused.contains("xyz"));
        assert_eq!(reader.sync().unwrap().generation, Some(generation));
        assert_eq!(amounts(&writer), [100., 60., 40., 20.]);
        assert_eq!(amounts(&reader), amounts(&writer));
    }
    wide_pair_book(&path, "Монтаж\nм² / смена", true);
    let first = preview().unwrap();
    assert_eq!(first.report_count, 4);
    assert!(first.quality.requires_acknowledgment());
    let checked = preview().unwrap();
    assert_eq!(first.review_token, checked.review_token);
    let mut flags = PartsImportConfirmation { replace_part: true, accept_other_source: true, accept_quality: false };
    let attempt = "12".repeat(16);
    assert!(writer.apply_manual_excel(input(), &checked.review_token, &flags, None, &attempt).is_err());
    let evidence = writer.manual_excel_outcome(&token, &checked.review_token, &attempt).unwrap();
    assert_eq!(evidence["status"], "rejected");
    assert_eq!(evidence["reason"], "consent");
    assert!(evidence["receipt"].is_null());
    assert_eq!(reader.sync().unwrap().generation, Some(generation));
    flags.accept_quality = true;
    let current = preview().unwrap();
    let outcome = writer.apply_manual_excel(input(), &current.review_token, &flags, None, &"34".repeat(16)).unwrap();
    assert_eq!(outcome.changed_count, 4);
    assert_eq!(reader.sync().unwrap().generation, Some(generation+1));
    let expected = [21.,130.,60.,40.,20.,21.,130.];
    assert_eq!(amounts(&reader), expected);
    let same = preview().unwrap();
    let repeat = writer.apply_manual_excel(input(), &same.review_token, &flags, None, &"56".repeat(16)).unwrap();
    assert_eq!(repeat.changed_count, 0);
    assert_eq!(reader.sync().unwrap().generation, Some(generation+1));
    drop((writer, lease));
    let (_lease, reopened) = launch(&profile);
    if !reopened.status().unwrap().available { assert!(reopened.sync().unwrap().available); }
    assert_eq!(amounts(&reopened), expected);
}

#[test]
fn manual_pair_contributions_and_neighbor_survive_repeat_and_restart() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("empty");
    fs::create_dir(&folder).unwrap();
    let profile = root.path().join("a");
    let (lease, writer) = launch(&profile);
    let token = connect(&writer, &folder, true);
    let (_b, peer) = launch(&root.path().join("b"));
    connect(&peer, &folder, false);
    let sources = writer.parts_import_sources(&token).unwrap();
    let options = PartsWorkbook::Legacy { options: LegacyOptions {
        sheet: "xl/worksheets/sheet1.xml".into(), kind: "day".into(), start: "2024-01-06".into(),
        organizations: ["СМУ16".into(), "АВТО".into(), "ТРАК".into(), "ЦЕНТР".into()],
        period_dates: Some(vec!["2024-01-06".into(), "2024-01-07".into()]),
        mappings: Some((0..2).map(|i| TripleMapping {
            header_row: 1, work_col: 3*i+1, count_col: 3*i+2, amount_col: 3*i+3,
        }).collect()),
    }};
    let flags = PartsImportConfirmation { replace_part: true, accept_other_source: true, accept_quality: true };
    let mut generation = peer.status().unwrap().generation.unwrap();
    for (slot, value, days, expected) in [
        (0, 100, 2, vec![100., 40.]),
        (1, 60, 2, vec![100., 60., 40., 20.]),
        (0, 130, 1, vec![130., 60., 40., 20.]),
        (0, 130, 0, vec![130., 60., 40., 20.]),
    ] {
        let file = root.path().join(if days == 0 { "renamed.xlsx" } else { "pairs.xlsx" });
        let org = if slot == 0 { "СМУ16" } else { "АВТО" };
        tests::write_book(&file, org, 10, value, if slot == 0 { 40 } else { 20 });
        let id = &sources[slot].id;
        let path = file.to_str().unwrap();
        let check = writer.preview_parts_import(&token, path, &options, id).unwrap();
        assert_eq!(check.changed_count, days);
        writer.apply_parts_import(&token, path, &options, id, &check.review_token, &flags).unwrap();
        generation += u64::from(days != 0);
        assert_eq!(peer.sync().unwrap().generation, Some(generation));
        assert_eq!(amounts(&peer), expected);
        assert_eq!(amounts(&writer), expected);
    }
    drop((writer, lease));
    let (_a, reopened) = launch(&profile);
    if !reopened.status().unwrap().available { assert!(reopened.sync().unwrap().available); }
    assert_eq!(amounts(&reopened), [130., 60., 40., 20.]);
}

#[test]
fn manual_work_labels_exact_in_wide_book_and_peer_cache() {
    let temp = tempfile::tempdir().unwrap();
    // The installed upgrade test needs a second, isolated workspace with
    // a prior selection. Never import or export an existing user profile.
    let root = if std::env::var("ANALIZ_UPGRADE_FIXTURE").as_deref() == Ok("work-labels") {
        let root = std::env::temp_dir().join("analiz-work-label-fixture");
        fs::create_dir(&root).unwrap();
        assert_eq!(directory(&root).unwrap(), directory(&std::env::temp_dir()).unwrap().join("analiz-work-label-fixture"));
        root
    } else {
        temp.path().to_owned()
    };
    let folder = root.join("empty");
    fs::create_dir(&folder).unwrap();
    let profile = root.join("peer");
    let (_lease, writer) = launch(&root.join("writer"));
    let token = connect(&writer, &folder, true);
    let (lease, peer) = launch(&profile);
    connect(&peer, &folder, false);
    {
        let (_lease, older) = launch(&root.join("older"));
        connect(&older, &folder, false);
    }
    // Preserve a complete, closed generation for the installed reader.
    // Copy only the empty synthetic store created above, never a client cache.
    if std::env::var("ANALIZ_UPGRADE_FIXTURE").as_deref() == Ok("work-labels") {
        fn save_tree(src: &Path, dst: &Path) {
            fs::create_dir(dst).unwrap();
            for entry in fs::read_dir(src).unwrap() {
                let entry = entry.unwrap();
                let kind = entry.file_type().unwrap();
                let to = dst.join(entry.file_name());
                if kind.is_dir() {
                    save_tree(&entry.path(), &to);
                } else {
                    assert!(kind.is_file());
                    fs::copy(entry.path(), to).unwrap();
                }
            }
        }
        save_tree(&folder, &root.join("prior"));
        // Same A1819 pair as shared_a1819_paired_slashes_and_linebreaks_roundtrip_without_merging.
        // Only export the workbook. Both installed readers must use the native Excel picker.
        pair_labels(&root.join("a1819.xlsx"), "Датчики\n/МодельА/\nПерепроверить,",
                    "Датчики /МодельА/ Перепроверить,", false, 1819);
    }
    let before = peer.status().unwrap().generation.unwrap();
    let source = &writer.parts_import_sources(&token).unwrap()[0].id;
    let options = PartsWorkbook::Wide { options: Default::default() };
    let book = root.join("pair.xlsx");
    let file = book.to_str().unwrap();
    let preview = || writer.preview_parts_import(&token, file, &options, source);
    let first = r"Монтаж\демонтаж";
    let second = "Монтаж/демонтаж";
    pair_labels(&book, first, second, false, 3638);
    let review = preview().unwrap();
    assert_eq!(review.report_count, 4);
    assert_eq!(peer.sync().unwrap().generation, Some(before));
    assert!(amounts(&writer).is_empty());
    let flags = PartsImportConfirmation { replace_part: false, accept_other_source: false, accept_quality: false };
    writer.apply_parts_import(&token, file, &options, source, &review.review_token, &flags).unwrap();
    assert_eq!(peer.sync().unwrap().generation, Some(before + 1));
    let verify = |session: &Runtime| {
        assert_eq!(amounts(session), [21.,130.,21.,130.]);
        let id = session.status().unwrap().workspace_token;
        let actual: Vec<String> = session.execute(Some(&id), Access::Read, |store| {
            let db = store.connect()?;
            let mut sql = db.prepare("SELECT work FROM daily_report_part_rows ORDER BY day").map_err(err)?;
            let work = sql.query_map([], |r| r.get(0)).map_err(err)?
                .collect::<rusqlite::Result<_>>().map_err(err)?;
            Ok(work)
        }).unwrap();
        assert_eq!(actual, [first, first, second, second]);
    };
    verify(&peer);
    verify(&writer);
    drop((peer, lease));
    let (_lease, reopened) = launch(&profile);
    assert!(reopened.sync().unwrap().available);
    verify(&reopened);
    pair_labels(&book, first, r"D:\private\last", false, 3638);
    let review = preview().expect("path-shaped text in a title is valid");
    assert!(review.replacement_count > 0);
    let denied = writer.apply_parts_import(&token, file, &options, source, &review.review_token, &flags);
    assert!(denied.err().unwrap().contains("замену части"));
    pair_labels(&book, first, "D:\\private\\last\u{7f}", false, 3638);
    let failure = preview().err().expect("control character in last worksheet passed");
    assert!(failure.contains("XLSX-WORK") && failure.contains("A3638") && !failure.contains("private"));
    assert_eq!(reopened.sync().unwrap().generation, Some(before + 1));
    verify(&reopened);
}

#[test]
fn shared_titles_a1819_survive_preview_apply_and_fresh_checkout() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("shared");
    fs::create_dir(&folder).unwrap();
    let (_lease, writer) = launch(&temp.path().join("one"));
    let token = connect(&writer, &folder, true);
    let initial = writer.status().unwrap().generation.unwrap();
    let source = &writer.parts_import_sources(&token).unwrap()[0].id;
    let options = PartsWorkbook::Wide { options: Default::default() };
    let book = temp.path().join("pair.xlsx");
    let file = book.to_str().unwrap();
    let preview = || writer.preview_parts_import(&token, file, &options, source);
    let first = r"Монтаж \демонтаж";
    let second = "Монтаж /демонтаж";
    pair_labels(&book, first, second, false, 1819);
    let review = preview().unwrap();
    assert!(!review.quality.requires_acknowledgment());
    let flags = PartsImportConfirmation {
        replace_part: false, accept_other_source: false, accept_quality: false,
    };
    let save = |review_token: &str, flags: &PartsImportConfirmation| writer.apply_parts_import(&token, file, &options, source, review_token, flags);
    assert_eq!(writer.status().unwrap().generation, Some(initial));
    save(&review.review_token, &flags).unwrap();

    let repeat = preview().unwrap();
    assert_eq!(repeat.changed_count, 0);
    save(&repeat.review_token, &flags).unwrap();
    assert_eq!(writer.status().unwrap().generation, Some(initial + 1));
    let profile = temp.path().join("two");
    for open in 0..2 {
        let (_lease, reader) = launch(&profile);
        if open == 0 { connect(&reader, &folder, false); }
        let status = reader.sync().unwrap();
        assert_eq!(status.generation, Some(initial + 1));
        assert_eq!(amounts(&reader), [21.,130.,21.,130.]);
        let works = reader.execute(Some(&status.workspace_token), Access::Read, |store| {
            let db = store.connect()?;
            let mut q = db.prepare("SELECT work FROM daily_report_part_rows ORDER BY day").map_err(err)?;
            let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(err)?
                .collect::<rusqlite::Result<Vec<String>>>().map_err(err)?;
            Ok(rows)
        }).unwrap();
        assert_eq!(works, [first,first,second,second]);
    }
}

#[test]
fn shared_a1819_paired_slashes_and_linebreaks_roundtrip_without_merging() {
    check_wide_titles("Датчики\n/МодельА/\nПерепроверить,", "Датчики /МодельА/ Перепроверить,");
}

#[test]
fn work_titles_roundtrip_as_plain_text_across_clients() {
    check_wide_titles(
        "Насос /Т-2/… «ТО» < 5 & 7 > 1 № 5 + 17 %\r\nРазмер D:12/24мм.",
        r#"Узел "№2" — C:\demo\план.xlsx, этап 1/2"#,
    );
    check_wide_titles(
        "Запись https://example.invalid/?n=2&k=3 + TOKEN (обозначение)",
        "Проверка\n/Тип-1.2/?!\nA:B → [№3] ★ × ± @ # $ ; : ^ | ~",
    );
}

fn check_wide_titles(first: &str, second: &str) {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("shared");
    fs::create_dir(&folder).unwrap();
    let (_lease, writer) = launch(&temp.path().join("writer"));
    let token = connect(&writer, &folder, true);
    let initial = writer.status().unwrap().generation.unwrap();
    let source = &writer.parts_import_sources(&token).unwrap()[0].id;
    let options = PartsWorkbook::Wide { options: Default::default() };
    let book = temp.path().join("labels.xlsx");
    let file = book.to_str().unwrap();
    pair_labels(&book, first, second, false, 1819);
    let preview = || writer.preview_parts_import(&token, file, &options, source);
    let review = preview().unwrap();
    assert!(!review.quality.requires_acknowledgment());
    // Reading the picker metadata never authorizes the pending publication.
    let menu = writer.execute(Some(&token), Access::Read, Storage::prepare_management_bootstrap).unwrap();
    #[cfg(windows)]
    assert!(menu.preset_scope.is_some());
    assert_eq!(writer.status().unwrap().generation, Some(initial));
    assert_eq!(menu.revision, writer.execute(Some(&token), Access::Read, Storage::revision).unwrap());
    let flags = PartsImportConfirmation { replace_part: false, accept_other_source: false, accept_quality: false };
    writer.apply_parts_import(&token, file, &options, source, &review.review_token, &flags).unwrap();
    let repeat = preview().unwrap();
    writer.apply_parts_import(&token, file, &options, source, &repeat.review_token, &flags).unwrap();
    assert_eq!(writer.status().unwrap().generation, Some(initial + 1));
    let profile = temp.path().join("reader");
    for open in 0..2 {
        let (_lease, reader) = launch(&profile);
        if open == 0 { connect(&reader, &folder, false); }
        let status = reader.sync().unwrap();
        assert_eq!(status.generation, Some(initial + 1));
        assert_eq!(amounts(&reader), [21.,130.,21.,130.]);
        let works = reader.execute(Some(&status.workspace_token), Access::Read, |store| {
            let db = store.connect()?;
            let mut q = db.prepare("SELECT work FROM daily_report_part_rows ORDER BY day").map_err(err)?;
            let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(err)?.collect::<rusqlite::Result<Vec<String>>>().map_err(err)?;
            Ok(rows)
        }).unwrap();
        assert_eq!(works, [first,first,second,second]);
    }
}


#[test]
fn ordinary_punctuation_and_numeric_notation_do_not_require_peer_update() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("shared"); fs::create_dir(&folder).unwrap();
    let (_lease, writer) = launch(&temp.path().join("writer"));
    let token = connect(&writer, &folder, true);
    let source = &writer.parts_import_sources(&token).unwrap()[0].id;
    let opts = PartsWorkbook::Wide { options: Default::default() };
    let book = temp.path().join("labels.xlsx"); let file = book.to_str().unwrap();
    let first = "Датчики /МодельА/ Перепроверить,";
    let second = "Труба D:110 мм";
    pair_labels(&book, first, second, false, 1819);
    let review = writer.preview_parts_import(&token, file, &opts, source).unwrap();
    let flags = PartsImportConfirmation { replace_part: false, accept_other_source: false, accept_quality: false };
    writer.apply_parts_import(&token, file, &opts, source, &review.review_token, &flags).unwrap();
    let (_lease, peer) = launch(&temp.path().join("reader"));
    let peer_token = connect(&peer, &folder, false);
    let names = peer.execute(Some(&peer_token), Access::Read, |store| {
        let db = store.connect()?;
        let mut stmt = db.prepare("SELECT work FROM daily_report_part_rows ORDER BY day").map_err(err)?;
        let names = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
        Ok(names)
    }).unwrap();
    assert_eq!(names, [first, first, second, second]);
    assert_eq!(amounts(&peer), [21.,130.,21.,130.]);
}

#[test]
fn a1819_sentence_and_ratio_survive_real_parts_entrypoints() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("share");
    fs::create_dir(&folder).unwrap();
    let (_lease, writer) = launch(&root.path().join("writer"));
    let token = connect(&writer, &folder, true);
    let generation = writer.status().unwrap().generation.unwrap();
    let source = &writer.parts_import_sources(&token).unwrap()[0].id;
    let book = root.path().join("punct.xlsx");
    let (a,b) = ("Осмотр\n/МодельА/.", "Размер D:12/24 мм");
    pair_labels(&book, a, b, false, 1819);
    let opts = PartsWorkbook::Wide { options: Default::default() };
    let preview = || writer.preview_parts_import(&token, book.to_str().unwrap(), &opts, source).unwrap();
    let review = preview();
    let flags = PartsImportConfirmation { replace_part: false, accept_other_source: false, accept_quality: false };
    let apply = |review_token: &str, consent: &PartsImportConfirmation| writer.apply_parts_import(&token, book.to_str().unwrap(), &opts, source, review_token, consent);
    assert_eq!(writer.status().unwrap().generation, Some(generation));
    apply(&review.review_token, &flags).unwrap();
    apply(&preview().review_token, &flags).unwrap();
    assert_eq!(writer.status().unwrap().generation, Some(generation+1));
    let (_lease, peer) = launch(&root.path().join("reader"));
    let other = connect(&peer, &folder, false);
    let names = peer.execute(Some(&other), Access::Read, |s| {
        let db = s.connect()?;
        let mut q=db.prepare("SELECT work FROM daily_report_part_rows ORDER BY day").map_err(err)?;
        let rows=q.query_map([],|r|r.get::<_,String>(0)).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
        Ok(rows)
    }).unwrap();
    assert_eq!(names,[a,a,b,b]);
    assert_eq!(amounts(&peer),[21.,130.,21.,130.]);
    // Once the exact text is already in the shared report, using it in a
    // manual catalog edit must not prompt for or require another import.
    let rev=writer.execute(Some(&token), Access::Read, |s| {
        s.prepare_management_bootstrap()?;
        s.revision()
    }).unwrap();
    writer.edit_report_independent_settings(Some(&token),rev,
        crate::storage::shared_runtime::ReportIndependentEdit::AddCatalogEntry {
            work:a.into(),organization:None,
        }).unwrap();
    assert!(peer.sync().unwrap().available);
    // Each published generation has its own private checkout; the UI obtains
    // the current management bootstrap before submitting the next edit.
    let revision=|| writer.execute(Some(&token),Access::Read,|s|{
        s.prepare_management_bootstrap()?;
        s.revision()
    }).unwrap();
    use crate::storage::shared_runtime::ReportIndependentEdit::{CreateGroupWithMembers, SaveGroupMembers};
    writer.edit_report_independent_settings(Some(&token),revision(),CreateGroupWithMembers {
        id:"existing".into(),name:"Проверенные работы".into(),works:vec![a.into()],
    }).unwrap();
    let id=writer.execute(Some(&token),Access::Read,|s|{
        s.prepare_management_bootstrap()?;
        s.connect()?.query_row("SELECT handle FROM management_groups WHERE id='existing'",[],|r| r.get::<_,i64>(0)).map_err(err)
    }).unwrap();
    for works in [vec![a.to_string()], vec![]] {
        writer.edit_report_independent_settings(Some(&token),revision(),SaveGroupMembers {
            handle:id,id:"existing".into(),name:"Проверенные работы".into(),works,
        }).unwrap();
    }
    assert!(peer.sync().unwrap().available);
}

#[test]
fn shared_group_json_keeps_slashes_after_import_edit_sync_and_reopen() {
    use crate::storage::shared_runtime::{ReviewedWorkspace, ReportIndependentEdit::SaveGroupMembers};
    use serde_json::{json, Value};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let folder = root.join("share");
    fs::create_dir(&folder).unwrap();
    let (lease, writer) = launch(&root.join("writer"));
    let token = connect(&writer, &folder, true);
    let (_peer_lease, peer) = launch(&root.join("peer"));
    connect(&peer, &folder, false);
    let source = root.join("groups.json");
    let recovery = root.join("group-import-backups");
    let mut doc = json!({
        "format":"work-groups", "version":2,
        "groups":[
            {"id":"a","name":"Участок","works":["Осмотр А/Б",r"Осмотр А\Б"]},
            {"id":"b","name":"Проверка","works":[r"Линия\1 / осмотр", "Обработка .xlsx"]}
        ],
        "parents":[{"child":"b","parent":"a"}]
    });
    let bytes = serde_json::to_vec(&doc).unwrap();
    fs::write(&source, &bytes).unwrap();
    let (revision, review) = writer.execute(Some(&token), Access::Read, |s| {
        s.prepare_management_bootstrap()?;
        let rev = s.revision()?;
        Ok((rev, s.unified_groups_preview(rev, &source)?))
    }).unwrap();
    assert_eq!((review.groups, review.works, review.requires_backup), (2,4,true));
    let generation = writer.status().unwrap().generation.unwrap();
    let apply = |confirmed, digest: &str, rev, expected| {
        writer.import_workspace_groups_reviewed(
            &lease, ReviewedWorkspace { workspace: Some(&token), revision: rev, generation: Some(expected) },
            &source, digest, confirmed, Some(&recovery),
        )
    };
    assert!(apply(false, &review.hash, revision, generation).is_err());
    assert!(apply(true, "invalid", revision, generation).is_err());
    assert!(apply(true, &review.hash, revision + 1, generation).is_err());
    assert!(apply(true, &review.hash, revision, generation + 1).is_err());
    assert_eq!(writer.status().unwrap().generation, Some(generation));
    let (_, backup) = apply(true, &review.hash, revision, generation).unwrap();
    let original: Value = serde_json::from_slice(&fs::read(backup.unwrap()).unwrap()).unwrap();
    assert_eq!(original["groups"], json!([]));
    assert_eq!(writer.status().unwrap().generation, Some(generation + 1));
    assert!(apply(true, &review.hash, revision, generation).is_err());

    let export = |client: &Runtime, file: &str| -> Value {
        let status = client.status().unwrap();
        let path = root.join(file);
        client.execute(Some(&status.workspace_token), Access::Read, |s| {
            s.prepare_management_bootstrap()?;
            s.unified_groups_export(s.revision()?, &path)
        }).unwrap();
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    };
    assert_eq!(export(&writer, "writer.json"), doc);
    assert!(peer.sync().unwrap().available);
    assert_eq!(export(&peer, "peer.json"), doc);
    let (rev, handle) = writer.execute(Some(&token), Access::Read, |s| {
        let handle = s.connect()?.query_row(
            "SELECT handle FROM management_groups WHERE id='b'", [], |r| r.get::<_,i64>(0)
        ).map_err(err)?;
        Ok((s.revision()?, handle))
    }).unwrap();
    let works = vec![r"Линия\2 / осмотр".to_string(), "Линия/2 / осмотр".to_string()];
    doc["groups"][1]["works"] = json!(works);
    writer.edit_report_independent_settings(Some(&token), rev, SaveGroupMembers {
        handle, id: "b".into(), name: "Проверка".into(), works,
    }).unwrap();
    assert!(peer.sync().unwrap().available);
    assert_eq!(export(&peer, "edited.json"), doc);
    drop(writer);
    drop(lease);
    let (_lease, reopened) = launch(&root.join("writer"));
    assert_eq!(export(&reopened, "reopened.json"), doc);
    assert_eq!(fs::read(&source).unwrap(), bytes);
}

#[test]
fn shared_catalog_preserves_new_titles_on_add_edit_and_sync() {
    use crate::storage::shared_runtime::ReportIndependentEdit::{AddCatalogEntry, UpdateCatalogEntry};
    let root=tempfile::tempdir().unwrap();
    let base=root.path().join("legacy");
    tests::source(&base, 100);
    let folder=base.join("legacy");
    let (_lease, writer)=launch(&root.path().join("writer"));
    let token=connect(&writer, &folder, false);
    let revision=writer.execute(Some(&token), Access::Read, |s| {
        s.prepare_management_bootstrap()?;
        s.revision()
    }).unwrap();
    let n=writer.status().unwrap().generation.unwrap();
    let original = r"Сверка формата .xlsx / Линия\А";
    writer.edit_report_independent_settings(Some(&token),revision,
        AddCatalogEntry { work:original.into(), organization:None }).unwrap();
    let (_lease, peer)=launch(&root.path().join("peer"));
    let peer_token=connect(&peer, &folder, false);
    assert_eq!(peer.status().unwrap().generation,Some(n+1));
    let find = |client: &Runtime, session: &str, work: &str| {
        client.execute(Some(session), Access::Read, |s| {
            s.prepare_management_bootstrap()?;
            let handle = s.connect()?.query_row(
                "SELECT handle FROM management_catalog WHERE work=?1", [work], |r| r.get::<_,i64>(0)
            ).map_err(err)?;
            Ok((s.revision()?, handle))
        }).unwrap()
    };
    find(&peer, &peer_token, original);
    let (current, handle) = find(&writer, &token, original);
    let changed = r"Сверка формата .xlsx / Линия\Б";
    let edit = || UpdateCatalogEntry { handle, work: changed.into(), organization: None };
    assert!(writer.edit_report_independent_settings(Some(&token),current-1,edit()).is_err());
    assert_eq!(writer.status().unwrap().generation, Some(n+1));
    writer.edit_report_independent_settings(Some(&token),current,edit()).unwrap();
    let synced = peer.sync().unwrap();
    assert!(synced.available);
    assert_eq!(synced.generation, Some(n+2));
    find(&peer, &synced.workspace_token, changed);
    let personal=crate::storage::Storage::new(root.path().join("personal")).unwrap();
    personal.prepare_management_bootstrap().unwrap();
    let edit=AddCatalogEntry {work:"Сверка формата .xlsx".into(),organization:None};
    let stage=edit.stage_settings(&personal,personal.revision().unwrap()).unwrap();
    personal.management_commit_settings(stage).unwrap();
}

#[test]
fn a1819_daily_row_can_be_used_verbatim_in_shared_settings() {
    use crate::storage::shared_runtime::ReportIndependentEdit::AddCatalogEntry;
    let temp=tempfile::tempdir().unwrap();
    let folder=temp.path().join("share"); fs::create_dir(&folder).unwrap();
    let (_lease, writer)=launch(&temp.path().join("writer"));
    let token=connect(&writer,&folder,true);
    let source=&writer.parts_import_sources(&token).unwrap()[0].id;
    let book=temp.path().join("day.xlsx"); let opts=PartsWorkbook::Wide { options:Default::default() };
    let name="Проверка формата .json";
    pair_labels(&book,name,"Работа",false,1819);
    let preview=writer.preview_parts_import(&token,book.to_str().unwrap(),&opts,source).unwrap();
    writer.apply_parts_import(&token,book.to_str().unwrap(),&opts,source,&preview.review_token,
        &PartsImportConfirmation { replace_part:true, accept_other_source:true, accept_quality:true }).unwrap();
    let generation=writer.status().unwrap().generation;
    let revision=writer.execute(Some(&token),Access::Read,|s|{s.prepare_management_bootstrap()?;s.revision()}).unwrap();
    writer.edit_report_independent_settings(Some(&token), revision,
        AddCatalogEntry { work:name.into(), organization:None }).unwrap();
    assert_eq!(writer.status().unwrap().generation,Some(generation.unwrap()+1));
    let (_lease, peer)=launch(&temp.path().join("peer"));
    let peer_token=connect(&peer, &folder, false);
    peer.execute(Some(&peer_token),Access::Read,|s| {
        s.prepare_management_bootstrap()?;
        let count: i64 = s.connect()?.query_row(
            "SELECT count(*) FROM management_catalog c WHERE c.work=?1
             AND EXISTS(SELECT 1 FROM report_rows r WHERE r.work=c.work)", [name], |r| r.get(0)
        ).map_err(err)?;
        assert_eq!(count,1);
        Ok(())
    }).unwrap();
}

#[test]
fn work_titles_all_punctuation_in_one_daily_workbook_matches_both_clients() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("base");
    tests::source(&folder, 100);
    let shared = folder.join("legacy");
    let (_lease, writer) = launch(&home.path().join("writer"));
    let token = connect(&writer, &shared, false);
    let source = &writer.parts_import_sources(&token).unwrap()[0].id;
    let before = writer.status().unwrap().generation.unwrap();
    let book = home.path().join("punctuation.xlsx");
    let mut names = parts_tests::punctuation_samples();
    names.extend([
        "Монтаж/демонтаж", r"Монтаж\демонтаж",
        "Работа / осмотр // узла\nсоединение/замена",
        "Текст /Пример/?!", "Слово toKen=demo", r"C:\demo\проверка.xlsx", "https://example.invalid",
        "  Позиция <10 & >3  ", "=1+1", "+сборка", "-проверка", "@знак", "Узел\t2\r\n/ДВС/…",
    ].map(str::to_owned));
    let mut sheet = String::from(r#"<worksheet><sheetData><row r="1">
        <c r="A1" t="inlineStr"><is><t>Работа</t></is></c>
        <c r="B1" t="inlineStr"><is><t>Количество</t></is></c>
        <c r="C1" t="inlineStr"><is><t>Сумма</t></is></c></row>"#);
    let n = names.len();
    for (i, title) in std::iter::once("СМУ16").chain(names.iter().map(String::as_str)).enumerate() {
        let row = i + 2;
        let qty = if i == 0 { n } else { 1 };
        let sum = if i == 0 { n * (n + 1) / 2 } else { i };
        let label = xml_label(title);
        sheet += &format!(r#"<row r="{row}"><c r="A{row}" t="inlineStr"><is><t xml:space="preserve">{label}</t></is></c>
            <c r="B{row}"><v>{qty}</v></c><c r="C{row}"><v>{sum}</v></c></row>"#);
    }
    sheet += "</sheetData></worksheet>";
    let mut zip = zip::ZipWriter::new(File::create(&book).unwrap());
    for (name, xml) in [
        ("xl/worksheets/sheet1.xml", sheet.as_str()),
        ("xl/workbook.xml", r#"<workbook xmlns:r="r"><sheets><sheet name="Тест" sheetId="1" r:id="r1"/></sheets></workbook>"#),
        ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="r1" Target="worksheets/sheet1.xml" Type="worksheet"/></Relationships>"#),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    drop(zip.finish().unwrap());
    let options = PartsWorkbook::Legacy { options: LegacyOptions {
        sheet: "xl/worksheets/sheet1.xml".into(), kind: "day".into(), start: "2024-01-06".into(),
        organizations: ["СМУ16".into(), "АВТО".into(), "ТРАК".into(), "ЦЕНТР".into()],
        period_dates: Some(vec!["2024-01-06".into()]),
        mappings: Some(vec![TripleMapping { header_row: 1, work_col: 1, count_col: 2, amount_col: 3 }]),
    }};
    let file = book.to_str().unwrap();
    let flags = PartsImportConfirmation { replace_part: true,
        accept_other_source: true, accept_quality: false };
    for pass in 0..2 {
        let review = writer.preview_parts_import(&token, file, &options, source).unwrap();
        assert_eq!(review.changed_count, if pass == 0 { 1 } else { 0 });
        assert!(!review.quality.requires_acknowledgment());
        writer.apply_parts_import(&token, file, &options, source, &review.review_token, &flags).unwrap();
        assert_eq!(writer.status().unwrap().generation, Some(before + 1));
    }
    let verify = |client: &Runtime| {
        let status = client.sync().unwrap();
        assert_eq!(status.generation, Some(before + 1));
        let rows = client.execute(Some(&status.workspace_token), Access::Read, |store| {
            let db = store.connect()?;
            let mut q = db.prepare("SELECT work,amount FROM daily_report_part_rows WHERE day='2024-01-06'
                AND source_id=?1 ORDER BY row_no").map_err(err)?;
            let rows = q.query_map([source], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)))
                .map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
            Ok(rows)
        }).unwrap();
        assert_eq!(rows.len(), n);
        for (i, (title, amount)) in rows.iter().enumerate() {
            assert_eq!(title, &names[i], "Excel row {}", i + 3);
            assert_eq!(*amount, (i + 1) as f64);
        }
        assert_eq!(&amounts(client)[n..], &[60., 40., 20.]);
    };
    verify(&writer);
    let profile = home.path().join("peer");
    for open in 0..2 {
        let (_lease, peer) = launch(&profile);
        if open == 0 { connect(&peer, &shared, false); }
        verify(&peer);
    }
}

#[cfg(windows)]
#[test]
fn report_preset_scope_tracks_verified_profile_and_database_not_generation() {
    fn key(runtime: &Runtime) -> String {
        let token = runtime.status().unwrap().workspace_token;
        let result = runtime.execute(Some(&token), Access::Read, Storage::prepare_management_bootstrap).unwrap();
        let value = serde_json::to_value(result).unwrap();
        let id = value["preset_scope"].as_str().expect("missing V2 preset scope");
        assert_eq!(id.len(), 64);
        assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
        id.to_owned()
    }
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let folder = base.join("shared");
    fs::create_dir(&folder).unwrap();
    let owner = base.join("owner");
    let expected = {
        let (_lease, writer) = launch(&owner);
        let local = key(&writer);
        let token = connect(&writer, &folder, true);
        let original = key(&writer);
        assert_ne!(local, original);
        let (_lease, peer) = launch(&base.join("peer"));
        connect(&peer, &folder, false);
        let other = key(&peer);
        assert_ne!(other, original);
        let label = &writer.parts_import_sources(&token).unwrap()[0].id;
        let generation = writer.status().unwrap().generation.unwrap();
        writer.rename_parts_source(&token, generation, label, "Другое имя").unwrap();
        peer.sync().unwrap();
        assert_eq!(key(&peer), other);
        assert_eq!(key(&writer), original);
        original
    };
    let (lease, reopened) = launch(&owner);
    assert_eq!(key(&reopened), expected);
    let token = reopened.status().unwrap().workspace_token;
    // Copy the immutable publication tree at the same address. Keep both
    // the client's persistent cache and every logical ID unchanged.
    fn duplicate(source: &Path, target: &Path) {
        fs::create_dir(target).unwrap();
        for entry in fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let to = target.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                duplicate(&entry.path(), &to);
            } else {
                assert!(entry.file_type().unwrap().is_file());
                fs::copy(entry.path(), to).unwrap();
            }
        }
    }
    let original = base.join("original");
    fs::rename(&folder, &original).unwrap();
    duplicate(&original, &folder);
    let status = reopened.sync().unwrap();
    assert!(status.available && !status.pending);
    let copy = key(&reopened);
    assert_ne!(copy, expected, "same-generation copy kept the live preset scope");
    assert_ne!(status.workspace_token, token);
    drop(reopened);
    drop(lease);
    let (_lease, replaced) = launch(&owner);
    assert_eq!(key(&replaced), copy);
    assert_ne!(key(&replaced), expected, "copied share inherited local presets");
}
