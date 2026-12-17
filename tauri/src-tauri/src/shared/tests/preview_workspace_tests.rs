use super::*;

fn parts_only_runtime(root: &Path) -> (crate::storage::AppRestoreLock, Runtime) {
    let personal = root.join("personal");
    let lease = crate::storage::AppRestoreLock::acquire_parts_only(&personal).unwrap();
    let runtime = Runtime::with_parts_only(personal, root.join("private"), &lease).unwrap();
    (lease, runtime)
}

#[test]
fn preview_folder_is_local_to_the_client_and_workspace_and_never_mutates_the_database() {
    let root = tempfile::tempdir().unwrap();
    let share = tempfile::tempdir().unwrap();
    let excel = tempfile::tempdir().unwrap();
    let source = excel.path().join("Книга.xlsx");
    fs::write(&source, b"only file metadata is used").unwrap();
    let (lease, runtime) = parts_only_runtime(root.path());
    let personal = runtime.status().unwrap();
    assert_eq!(personal.parts_folder_available, Some(true));
    let check = |token: &str| {
        let revision = || {
            runtime
                .execute(Some(token), Access::Read, Storage::revision)
                .unwrap()
        };
        let before = revision();
        let folder = excel.path().to_str().unwrap();
        assert!(runtime.choose_preview_excel("old", folder).is_err());
        assert!(runtime.poll_excel_folder(Some(token)).unwrap()["folder"].is_null());
        runtime.choose_preview_excel(token, folder).unwrap();
        let listing = runtime.poll_excel_folder(Some(token)).unwrap();
        let context = runtime
            .preview_excel_context(token, &source)
            .unwrap()
            .unwrap();
        assert_eq!(
            listing["files"][0]["nativeSignature"],
            context["nativeSignature"]
        );
        assert_eq!(listing["folder"], context["folder"]);
        assert_eq!(listing["revision"], before);
        assert_eq!(revision(), before);
        assert!(runtime
            .execute(Some(token), Access::Read, |store| Ok(store
                .local_config()?
                .folder))
            .unwrap()
            .is_none());
    };
    check(&personal.workspace_token);
    runtime.grant_folder(share.path().into(), true).unwrap();
    let shared = runtime.connect(share.path()).unwrap();
    check(&shared.workspace_token);
    assert_eq!(runtime.status().unwrap().generation, shared.generation);
    drop(runtime);
    drop(lease);
    let (_lease, restarted) = parts_only_runtime(root.path());
    let token = restarted.status().unwrap().workspace_token;
    assert!(restarted.poll_excel_folder(Some(&token)).unwrap()["folder"].is_null());
}

#[test]
fn preview_two_processes_reject_stale_write_and_converge_after_restart() {
    const PEER: &str = "ANALIZ_TEST_PREVIEW_SECOND_PROFILE";
    let write = |runtime: &Runtime, state: &WorkspaceStatus, index: usize, amount: f64| {
        let token = Some(state.workspace_token.as_str());
        let (sources, rev) = runtime.execute(token, Access::Read, |store| {
            Ok((
                PartsSource::list(&store.connect()?).map_err(err)?,
                store.revision()?,
            ))
        })?;
        runtime.apply_shared_day_part(
            token,
            rev,
            &DayPart {
                day: "2026-01-02",
                source_id: &sources[index].id,
                file_sha256: [index as u8 + 1; 32],
                organizations: &["СМУ16"],
                rows: &[PartRow {
                    organization: "СМУ16",
                    work: "Монтаж",
                    count: Some(1.),
                    amount: Some(amount),
                }],
            },
            false,
        )
    };
    if let Some(path) = std::env::var_os(PEER) {
        let root = PathBuf::from(path);
        let (_lease, peer) = parts_only_runtime(&root.join("second"));
        let ready = connect(&peer, &root.join("share"));
        assert_eq!(write(&peer, &ready, 1, 30.).unwrap(), PartChange::Published);
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("share");
    fs::create_dir(&folder).unwrap();
    let (_lease, first) = parts_only_runtime(&temp.path().join("first"));
    first.grant_folder(folder.clone(), true).unwrap();
    let old = first.connect(&folder).unwrap();
    let peer = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap()])
        .env(PEER, temp.path())
        .output()
        .unwrap();
    assert!(peer.status.success(), "{peer:?}");
    assert!(write(&first, &old, 0, 120.)
        .unwrap_err()
        .contains("обновилась"));
    let current = first.sync().unwrap();
    assert_ne!(old.workspace_token, current.workspace_token);
    assert_eq!(
        write(&first, &current, 0, 120.).unwrap(),
        PartChange::Published
    );
    let (_other, second) = parts_only_runtime(&temp.path().join("second"));
    let a = first.sync().unwrap();
    let b = second.sync().unwrap();
    assert_eq!(a.generation, b.generation);
    assert!(!a.pending && !b.pending && a.available && b.available);
    let reports = read(&first, &a.workspace_token)["reports"].clone();
    assert_eq!(read(&second, &b.workspace_token)["reports"], reports);
    assert_eq!(reports.as_array().unwrap().len(), 1);
    let rows = reports[0]["rows"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row["amount"].as_f64().unwrap())
            .sum::<f64>(),
        150.
    );
    for (client, state) in [(&first, a), (&second, b)] {
        verify_shared_calendar(client, &state.workspace_token);
    }
}

fn verify_shared_calendar(runtime: &Runtime, token: &str) {
    use crate::storage::{CalendarRequest, DailyDataScope};
    runtime
        .execute(Some(token), Access::CachedIndex, |store| {
            store.analysis_index_settings(store.revision()?)
        })
        .unwrap();
    runtime
        .execute_cached_read(Some(token), None, |store| {
            let revision = store.revision()?;
            let sources = PartsSource::list(&store.connect()?).map_err(err)?;
            for (source_id, expected) in [
                (None, 150.),
                (Some(sources[0].id.clone()), 120.),
                (Some(sources[1].id.clone()), 30.),
            ] {
                let request = CalendarRequest {
                    revision,
                    year: 2026,
                    data: Some(DailyDataScope { source_id }),
                    organizations: vec!["СМУ16".into()],
                };
                let result = store.analysis_report_year(&request, None)?;
                assert_eq!(result.annual.available_total.amount, Some(expected));
                let january = &result.months[0];
                assert_eq!(january.loaded, 1);
                assert_eq!(january.days[0].status, "missing");
                assert_eq!(january.days[1].point.available_total.amount, Some(expected));
                let matrix = store
                    .coverage_analysis(request.data.as_ref())?
                    .quality_matrix_window(
                        revision,
                        "day",
                        "2026-01-01",
                        "2026-12-31",
                        &request.organizations,
                        Some(0),
                    )?;
                assert_eq!(matrix.rows[0].cells[1].amount, Some(expected));
                assert!(!matrix.rows[0].cells[0].available);
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn parts_only_creates_on_confirmation_and_reopens_shared_reports() {
    let root = tempfile::tempdir().unwrap();
    let share = tempfile::tempdir().unwrap();
    let folder = share.path();
    let (lease, runtime) = parts_only_runtime(root.path());
    let personal = runtime.status().unwrap();
    assert_eq!(personal.parts_only, Some(true));
    assert!(personal.personal_excel && personal.daily_source_filters);
    assert_eq!(personal.personal_switch_available, None);
    runtime.grant(folder.into()).unwrap();
    assert!(runtime.connect(folder).is_err());
    assert_eq!(fs::read_dir(folder).unwrap().count(), 0);
    runtime.grant_folder(folder.into(), true).unwrap();
    let shared = runtime.connect(folder).unwrap();
    assert!(
        shared.available && shared.report_parts && shared.daily_source_filters,
        "{shared:?}"
    );
    assert_eq!(shared.shared_parts_return_available, None);
    assert_eq!(shared.shared_parts_activation_available, None);
    assert!(runtime
        .preview_parts_activation(&shared.workspace_token)
        .is_err());
    let token = Some(shared.workspace_token.as_str());
    let (sources, revision) = runtime
        .execute(token, Access::Read, |store| {
            Ok((
                PartsSource::list(&store.connect()?).map_err(err)?,
                store.revision()?,
            ))
        })
        .unwrap();
    assert_eq!(sources.len(), 2);
    assert!(runtime
        .preview_shared_return(&shared.workspace_token, revision)
        .unwrap_err()
        .contains("1.x"));
    runtime
        .apply_shared_day_part(
            token,
            revision,
            &DayPart {
                day: "2026-01-02",
                source_id: &sources[1].id,
                file_sha256: [2; 32],
                organizations: &["СМУ16"],
                rows: &[PartRow {
                    organization: "СМУ16",
                    work: "Work",
                    count: Some(1.),
                    amount: Some(12.),
                }],
            },
            false,
        )
        .unwrap();
    drop(runtime);
    drop(lease);
    let (_lease, reopened) = parts_only_runtime(root.path());
    let status = reopened.status().unwrap();
    assert!(
        status.available && status.report_parts && !status.pending,
        "{status:?}"
    );
    let reports = read(&reopened, &status.workspace_token);
    assert_eq!(reports["reports"].as_array().unwrap().len(), 1);
    let peer = tempfile::tempdir().unwrap();
    let (_lease2, second) = parts_only_runtime(peer.path());
    let ready = connect(&second, folder);
    assert_eq!(
        read(&second, &ready.workspace_token)["reports"],
        reports["reports"]
    );
    let local = reopened.disconnect(Some(&status.workspace_token)).unwrap();
    assert!(local.personal_excel && local.daily_source_filters);
    assert_eq!(
        read(&reopened, &local.workspace_token)["reports"],
        json!([])
    );
}

#[test]
fn parts_only_resumes_interrupted_creation_without_opening_the_empty_anchor() {
    let root = tempfile::tempdir().unwrap();
    let share = tempfile::tempdir().unwrap();
    let folder = share.path().canonicalize().unwrap();
    {
        let (_lease, runtime) = parts_only_runtime(root.path());
        let key = format!("{:x}", Sha256::digest(folder.to_string_lossy().as_bytes()));
        let cache = runtime.root.join("shared-cache").join(key);
        let mut state = runtime.state.write().unwrap();
        runtime
            .stage_shared_parts(&mut state, folder.clone(), &cache)
            .unwrap();
        assert_eq!(
            shared_folder::head_with_format(&folder).unwrap(),
            (1, false)
        );
    }
    let (_lease, runtime) = parts_only_runtime(root.path());
    let partial = runtime.status().unwrap();
    assert!(partial.pending && !partial.available && partial.generation.is_none());
    assert!(runtime
        .execute(Some(&partial.workspace_token), Access::Read, |store| store
            .load())
        .is_err());
    let ready = runtime.sync().unwrap();
    assert!(
        ready.available && ready.report_parts && !ready.pending,
        "{ready:?}"
    );
    assert_eq!(shared_folder::head_with_format(&folder).unwrap(), (2, true));
    assert_eq!(
        runtime
            .parts_import_sources(&ready.workspace_token)
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn parts_only_rejects_legacy_share_even_if_it_appears_after_confirmation() {
    let root = tempfile::tempdir().unwrap();
    let share = tempfile::tempdir().unwrap();
    let folder = share.path();
    let (_lease, runtime) = parts_only_runtime(root.path());
    let token = runtime.status().unwrap().workspace_token;
    runtime.grant_folder(folder.into(), true).unwrap();
    let (_other, legacy) = runtime_fixture();
    let old = connect(&legacy, folder);
    legacy
        .execute(Some(&old.workspace_token), Access::Write, |store| {
            store.save(data("keep"))
        })
        .unwrap();
    let before = shared_folder::generation_digest(folder, 1).unwrap();
    assert!(runtime.connect(folder).is_err());
    assert!(runtime.grant_folder(folder.into(), true).is_err());
    runtime.grant(folder.into()).unwrap();
    assert!(runtime.connect(folder).unwrap_err().contains("1.x"));
    assert_eq!(runtime.status().unwrap().workspace_token, token);
    assert_eq!(shared_folder::head_with_format(folder).unwrap(), (1, false));
    assert_eq!(shared_folder::generation_digest(folder, 1).unwrap(), before);
    assert_eq!(
        read(&legacy, &old.workspace_token)["reports"][0]["id"],
        "keep"
    );
}

#[test]
fn parts_only_never_resumes_saved_legacy_workspace_or_restores_its_backup() {
    let root = tempfile::tempdir().unwrap();
    let share = tempfile::tempdir().unwrap();
    let previous =
        Runtime::with_cache(root.path().join("old"), root.path().join("private")).unwrap();
    let selected = connect(&previous, share.path());
    previous
        .execute(Some(&selected.workspace_token), Access::Write, |store| {
            store.save(data("old"))
        })
        .unwrap();
    let old_backup = root.path().join("old.sqlite3");
    previous
        .execute(Some(&selected.workspace_token), Access::Read, |store| {
            store.backup_sqlite(&old_backup)
        })
        .unwrap();
    drop(previous);
    let (_lease, runtime) = parts_only_runtime(root.path());
    let status = runtime.status().unwrap();
    assert!(status.personal_excel && status.error.unwrap().contains("1.x"));
    runtime.grant(share.path().into()).unwrap();
    assert!(runtime.connect(share.path()).unwrap_err().contains("1.x"));
    runtime
        .execute(Some(&status.workspace_token), Access::Read, |store| {
            assert!(store
                .parts_backup_preview(&old_backup)
                .unwrap_err()
                .contains("1.x"));
            let backup = root.path().join("ab.sqlite3");
            store.backup_sqlite(&backup)?;
            assert_eq!(store.parts_backup_preview(&backup)?.report_count, 0);
            Ok(())
        })
        .unwrap();
}
