use super::*;
use std::cell::{Cell, RefCell};

const NAME: &str = "Пример.xlsx";
const FOLDER: &str = "Тест";
const WORKSPACE: &str = "Личная";

fn review() -> PartsImportReview {
    PartsImportReview {
        watch_layout: Default::default(),
        review_token: "a".repeat(128),
        revision: 1,
        source: PartsSource {
            id: "b".into(),
            name: "Б".into(),
        },
        source_name: NAME.into(),
        report_count: 2,
        changed_count: 2,
        replacement_count: 0,
        other_source_count: 0,
        other_source: None,
        joint_days: Default::default(),
        quality: QualityCounts {
            reports: 2,
            rows: 20,
            controls: 3,
            ..Default::default()
        },
        sample_days: vec![],
        work_reductions: Default::default(),
        legacy_replacement: None,
        legacy_previous_incomplete_amount: None,
    }
}

fn rule() -> PartsWatchRule {
    PartsWatchRule {
        source: NAME.into(),
        folder: FOLDER.into(),
        name: NAME.into(),
        signature: "first".into(),
        revision: 1,
        source_id: "b".into(),
        review_token: "a".repeat(128),
        options: WideOptions::default(),
    }
}

#[derive(Default)]
struct Fixture<'a> {
    changed: Cell<bool>,
    context_stale: Cell<bool>,
    oversized: Cell<bool>,
    fail_write: Cell<bool>,
    busy: Cell<usize>,
    waits: RefCell<Vec<Duration>>,
    on_wait: Cell<Option<&'a dyn Fn()>>,
    renamed: Cell<bool>,
    damaged: Cell<bool>,
    previews: Cell<usize>,
    commits: Cell<usize>,
    pause: Cell<Option<&'a PartsWatcher>>,
    next: RefCell<Option<PartsImportReview>>,
}

impl Fixture<'_> {
    fn signature(&self) -> String {
        if self.changed.get() { "next" } else { "first" }.into()
    }
}

impl Workbooks for Fixture<'_> {
    fn source_matches(&self, binding: &Binding, label: &str) -> bool {
        !self.renamed.get() && binding.source_id == "b" && label == "Б"
    }

    fn wait(&self, delay: Duration) {
        self.waits.borrow_mut().push(delay);
        if let Some(action) = self.on_wait.take() {
            action();
        }
    }

    fn registration_file(&self, _: &Context) -> Result<Option<std::fs::File>, String> {
        Ok(None)
    }

    fn open(&self, _: &Context) -> Result<Option<std::fs::File>, String> {
        if self.busy.get() > 0 {
            self.previews.set(self.previews.get() + 1);
            self.busy.set(self.busy.get() - 1);
            return Err(EXCEL_BUSY.into());
        }
        Ok(None)
    }

    fn listing(&self) -> Result<Listing, String> {
        Ok(Listing {
            folder: Some(FOLDER.into()),
            files: vec![
                ListedFile {
                    name: "Не выбран.xlsx".into(),
                    native_signature: self.signature(),
                    native_too_large: false,
                },
                ListedFile {
                    name: NAME.into(),
                    native_signature: self.signature(),
                    native_too_large: self.oversized.get(),
                },
            ],
        })
    }

    fn context(&self, source: &str) -> Result<Context, String> {
        assert_eq!(source, NAME);
        Ok(Context {
            folder: FOLDER.into(),
            name: NAME.into(),
            native_signature: self.signature(),
            revision: if self.context_stale.get() && self.previews.get() > 1 {
                2
            } else {
                1
            },
        })
    }

    fn review(
        &self,
        binding: &Binding,
        expected: Option<(&str, &PartsImportConfirmation)>,
    ) -> Result<PartsImportReview, String> {
        assert_eq!(binding.source_id, "b");
        assert!(matches!(binding.options, PartsWorkbook::Wide { .. }));
        if let Some((token, confirm)) = expected {
            assert_eq!(token, "a".repeat(128));
            assert!(
                !confirm.accept_quality && !confirm.accept_other_source && !confirm.replace_part
            );
            self.commits.set(self.commits.get() + 1);
            if self.fail_write.get() {
                return Err("Не удалось подтвердить запись".into());
            }
        } else {
            self.previews.set(self.previews.get() + 1);
            if self.damaged.get() {
                return Err("Некорректный архив".into());
            }
            if let Some(watcher) = self.pause.take() {
                watcher.session().unwrap().stop(false);
            }
        }
        Ok(self.next.take().unwrap_or_else(review))
    }
}

fn enabled(watcher: &PartsWatcher, files: &Fixture<'_>) {
    let registered = watcher.register(files, WORKSPACE, 0, rule()).unwrap();
    assert!(!registered.enabled);
    assert_eq!(registered.files[0].label, "Б");
    let first = watcher
        .scan(files, WORKSPACE, 0, Some(FOLDER.into()))
        .unwrap();
    assert_eq!(first.imported, 0);
    assert!(first.enabled);
    assert_eq!(files.previews.get(), 1);
    files.changed.set(true);
}

#[path = "../../../import/wide_fixture.rs"]
mod wide_fixture;
use crate::storage::AppRestoreLock;
use std::fs;

fn watch_fixture(path: &Path, days: usize) {
    wide_fixture::fixture_at(path, days, false, false, false, "2024-01-01", "Работа");
}

struct Local<'a> {
    runtime: &'a Runtime,
    token: &'a str,
    reads: Cell<usize>,
    previews: Cell<usize>,
    applies: Cell<usize>,
    lose_reply: Cell<bool>,
    clock: Cell<u64>,
    disconnect: Cell<bool>,
    lock: RefCell<Option<fs::File>>,
}
impl Workbooks for Local<'_> {
    fn listing(&self) -> Result<Listing, String> {
        serde_json::from_value(self.runtime.poll_excel_folder(Some(self.token))?).map_err(|e| e.to_string())
    }
    fn context(&self, source: &str) -> Result<Context, String> {
        let value = self.runtime.preview_excel_context(self.token, Path::new(source))?.ok_or(STALE)?;
        serde_json::from_value(value).map_err(|e| e.to_string())
    }
    fn source_matches(&self, binding: &Binding, label: &str) -> bool {
        self.runtime.parts_import_sources(self.token).is_ok_and(|list| {
            list.iter().any(|s| s.id == binding.source_id && s.name == label)
        })
    }
    fn wait(&self, delay: Duration) {
        assert_eq!(delay, Duration::from_secs(3));
        self.clock.set(self.clock.get() + delay.as_secs());
        if self.disconnect.get() {
            let switched = self.runtime.disconnect(Some(self.token)).unwrap();
            assert_ne!(switched.workspace_token, self.token);
        }
        if self.clock.get() >= 6 {
            self.lock.borrow_mut().take();
        }
    }
    fn open(&self, ctx: &Context) -> Result<Option<fs::File>, String> {
        self.reads.set(self.reads.get() + 1);
        let result = open_checked_folder_excel(&Path::new(&ctx.folder).join(&ctx.name), &ctx.native_signature);
        eprintln!("read {} t={} {:?}", self.reads.get(), self.clock.get(), result.as_ref().err());
        result.map(Some)
    }
    fn review(
        &self,
        b: &Binding,
        expected: Option<(&str, &PartsImportConfirmation)>,
    ) -> Result<PartsImportReview, String> {
        if let Some((token, consent)) = expected {
            self.applies.set(self.applies.get() + 1);
            let result = self.runtime.apply_parts_import(
                self.token, &b.source, &b.options, &b.source_id, token, consent,
            )?;
            if self.lose_reply.get() {
                return Err("Ответ потерян после публикации".into());
            }
            Ok(result)
        } else {
            self.previews.set(self.previews.get() + 1);
            self.runtime.preview_parts_import(self.token, &b.source, &b.options, &b.source_id)
        }
    }
}

#[test]
fn replacement_book_at_the_same_path_requires_manual_rebinding() {
    check_replacement("book");
}

#[test]
fn replacement_directory_with_the_original_file_requires_manual_rebinding() {
    check_replacement("directory");
}

#[test]
fn changed_organization_in_the_same_workbook_requires_manual_rebinding() {
    check_replacement("organization");
}

#[test]
fn replaced_sheet_with_the_same_display_name_requires_manual_rebinding() {
    check_replacement("sheet");
}

const WATCH_WORK: &str = r"Осмотр/замена \ узел";

fn rewrite_workbook(file: &Path, change: &str) {
    use std::io::{Read, Write};
    let bytes = fs::read(file).unwrap();
    let mut input = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = zip::ZipWriter::new(fs::File::create(file).unwrap());
    let replace = |value: &str| match change {
        "sheet" => value.replace("sheet1.xml", "sheet22.xml"),
        "organization" => value.replace("СМУ16", "АВТО"),
        "work" => value.replace("<t>Work</t>", &format!("<t>{WATCH_WORK}</t>")),
        "changed-work" => value.replace("<t>Work</t>", &format!("<t>{WATCH_WORK} 2</t>")),
        _ => unreachable!(),
    };
    for i in 0..input.len() {
        let mut entry = input.by_index(i).unwrap();
        let mut xml = String::new();
        entry.read_to_string(&mut xml).unwrap();
        out.start_file(replace(entry.name()), zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(replace(&xml).as_bytes()).unwrap();
    }
    out.finish().unwrap();
}

fn check_replacement(change: &str) {
    let root = tempfile::tempdir().unwrap();
    let share = tempfile::tempdir().unwrap();
    let input = root.path().join("input");
    fs::create_dir(&input).unwrap();
    let personal = root.path().join("personal");
    let (lease, _) = AppRestoreLock::acquire_for_parts_startup(&personal).unwrap();
    let runtime = Runtime::with_parts_only(personal, root.path().join("private"), &lease).unwrap();
    runtime.grant_folder(share.path().into(), true).unwrap();
    let active = runtime.connect(share.path()).unwrap();
    let ws = &active.workspace_token;
    runtime.choose_preview_excel(ws, input.to_str().unwrap()).unwrap();
    let file = input.join(NAME);
    let path = file.to_str().unwrap();
    watch_fixture(&file, 1);
    let id = runtime.parts_import_sources(ws).unwrap()[0].id.clone();
    let local = Local {
        runtime: &runtime,
        token: ws,
        reads: Cell::default(),
        previews: Cell::default(),
        applies: Cell::default(),
        clock: Cell::default(),
        lock: RefCell::default(),
        lose_reply: Cell::default(),
        disconnect: Cell::default(),
    };
    let watcher = PartsWatcher::default();
    let bind = |epoch| {
        let options = PartsWorkbook::Wide { options: Default::default() };
        let manual = runtime.preview_parts_import(ws, path, &options, &id).unwrap();
        let ctx = local.context(path).unwrap();
        let folder = ctx.folder.clone();
        let status = watcher.register(&local, ws, epoch, PartsWatchRule {
            source: path.into(), folder: ctx.folder, signature: ctx.native_signature,
            revision: ctx.revision, source_id: id.clone(), review_token: manual.review_token,
            ..rule()
        }).unwrap();
        assert!(!status.enabled);
        assert!(watcher.scan(&local, ws, epoch, None).is_err());
        assert_eq!(watcher.scan(&local, ws, epoch, Some(folder)).unwrap().imported, 0);
    };
    bind(0);
    let previous = root.path().join("previous");
    if change == "directory" {
        // Preserve the file itself but put it in a different directory at the old path.
        fs::rename(&input, &previous).unwrap();
        fs::create_dir(&input).unwrap();
        fs::rename(previous.join(NAME), &file).unwrap();
    } else if change == "book" {
        fs::rename(&file, &previous).unwrap();
    }
    watch_fixture(&file, 2);
    if matches!(change, "sheet" | "organization") {
        rewrite_workbook(&file, change);
    }
    let result = watcher.scan(&local, ws, 0, None).unwrap();
    assert_eq!(result.imported, 0, "{change}");
    assert_eq!(result.files[0].state.as_deref(), Some("manual"));
    watch_fixture(&file, 3);
    watcher.scan(&local, ws, 0, None).unwrap();
    let previews = if matches!(change, "book" | "directory") { 1 } else { 2 };
    assert_eq!((local.previews.get(), local.applies.get()), (previews, 0));
    assert_eq!(runtime.status().unwrap().generation, active.generation);
    watcher.session().unwrap().stop(false);
    bind(1);
    assert_eq!(local.applies.get(), 0);
    watch_fixture(&file, 4);
    assert_eq!(watcher.scan(&local, ws, 1, None).unwrap().imported, 1);
    assert_eq!(local.applies.get(), 1);
    watcher.session().unwrap().stop(true);
}

#[test]
fn incremental_folder_import_accepts_literal_titles_but_stops_on_replacement() {
    use crate::storage::shared_runtime::Access;
    let root = tempfile::tempdir().unwrap();
    let share = tempfile::tempdir().unwrap();
    let input = tempfile::tempdir().unwrap();
    let personal = root.path().join("personal");
    let (lease, _) = AppRestoreLock::acquire_for_parts_startup(&personal).unwrap();
    let runtime = Runtime::with_incremental(personal, root.path().join("private"), &lease).unwrap();
    runtime.grant_folder(share.path().into(), true).unwrap();
    let active = runtime.connect(share.path()).unwrap();
    let ws = &active.workspace_token;
    runtime.choose_preview_excel(ws, input.path().to_str().unwrap()).unwrap();
    let file = input.path().join(NAME);
    let path = file.to_str().unwrap();
    let id = runtime.parts_import_sources(ws).unwrap()[0].id.clone();
    let local = Local {
        runtime: &runtime, token: ws, reads: Cell::default(), previews: Cell::default(),
        applies: Cell::default(), clock: Cell::default(), lock: RefCell::default(),
        lose_reply: Cell::default(), disconnect: Cell::default(),
    };
    let watcher = PartsWatcher::default();
    // Bind to a reviewed workbook with a plain title, without publishing it.
    watch_fixture(&file, 1);
    let options = PartsWorkbook::Wide { options: Default::default() };
    let manual = runtime.preview_parts_import(ws, path, &options, &id).unwrap();
    let ctx = local.context(path).unwrap();
    watcher.register(&local, ws, 0, PartsWatchRule {
        source: path.into(), folder: ctx.folder.clone(), signature: ctx.native_signature,
        revision: ctx.revision, source_id: id, review_token: manual.review_token, ..rule()
    }).unwrap();
    assert_eq!(watcher.scan(&local, ws, 0, Some(ctx.folder)).unwrap().imported, 0);
    assert_eq!(runtime.status().unwrap().generation, active.generation);
    let snapshot = || runtime.execute(Some(ws), Access::Read, |s| {
        let rev = s.prepare_management_bootstrap()?.revision;
        Ok((rev, s.management_work_page(rev, "", None, None, 10)?))
    }).unwrap();
    watch_fixture(&file, 2);
    rewrite_workbook(&file, "work");
    let saved = watcher.scan(&local, ws, 0, None).unwrap();
    assert_eq!(saved.imported, 1, "{:?}", saved.files[0].reason);
    let first = snapshot();
    assert_eq!(first.1, [WATCH_WORK]);
    let generation = runtime.status().unwrap().generation;
    assert_eq!(generation, Some(active.generation.unwrap() + 1));

    watch_fixture(&file, 2);
    rewrite_workbook(&file, "changed-work");
    let refused = watcher.scan(&local, ws, 0, None).unwrap();
    assert_eq!(refused.imported, 0);
    assert_eq!(refused.files[0].state.as_deref(), Some("manual"));
    assert_eq!(refused.files[0].reason.as_deref(), Some("Замена сохранённого дня"));
    assert_eq!(local.applies.get(), 1);
    assert_eq!(runtime.status().unwrap().generation, generation);
    assert_eq!(snapshot(), first);
}

#[test]
fn local_shared_folder_lock_repair_and_lost_publication_receipt() {
    let root = tempfile::tempdir().unwrap();
    let share = tempfile::tempdir().unwrap();
    let input = tempfile::tempdir().unwrap();
    let personal = root.path().join("personal");
    let (lease, _) = AppRestoreLock::acquire_for_parts_startup(&personal).unwrap();
    let runtime = Runtime::with_parts_only(personal, root.path().join("private"), &lease).unwrap();
    runtime.grant_folder(share.path().into(), true).unwrap();
    let active = runtime.connect(share.path()).unwrap();
    let ws = &active.workspace_token;
    runtime.choose_preview_excel(ws, input.path().to_str().unwrap()).unwrap();
    let file = input.path().join(NAME);
    let path = file.to_str().unwrap();
    let write_days = |days| {
        watch_fixture(&file, days);
        rewrite_workbook(&file, "work");
    };
    write_days(1);
    let id = runtime.parts_import_sources(ws).unwrap()[0].id.clone();
    let options = PartsWorkbook::Wide { options: Default::default() };
    let preview = || runtime.preview_parts_import(ws, path, &options, &id).unwrap();
    let generation = || runtime.status().unwrap().generation.unwrap();
    let start = generation();
    let manual = preview();
    eprintln!("manual first: changed={}", manual.changed_count);
    let confirm = PartsImportConfirmation {replace_part: false, accept_other_source: false, accept_quality: false};
    runtime.apply_parts_import(ws, path, &options, &id, &manual.review_token, &confirm).unwrap();
    assert_eq!(generation(), start + 1);
    let manual = preview();
    assert_eq!(manual.changed_count, 0);
    runtime.apply_parts_import(ws, path, &options, &id, &manual.review_token, &confirm).unwrap();
    assert_eq!(generation(), start + 1);
    eprintln!("watch registration after manual unchanged: generation={}", generation());
    let local = Local {
        runtime: &runtime,
        token: ws,
        reads: Cell::default(),
        previews: Cell::default(),
        applies: Cell::default(),
        clock: Cell::default(),
        lock: RefCell::default(),
        lose_reply: Cell::default(),
        disconnect: Cell::default(),
    };
    let context = local.context(path).unwrap();
    let watcher = PartsWatcher::default();
    let folder = context.folder.clone();
    watcher.register(&local, ws, 0, PartsWatchRule {
        folder: folder.clone(), signature: context.native_signature, revision: context.revision,
        source_id: id.clone(), source: path.into(), review_token: manual.review_token, ..rule()
    }).unwrap();
    watcher.scan(&local, ws, 0, Some(folder.clone())).unwrap();
    let scan = || watcher.scan(&local, ws, 0, None).unwrap();
    for _ in 0..100 {
        scan();
    }
    assert_eq!((local.previews.get(), local.applies.get(), generation()), (1, 0, start + 1));
    eprintln!("100 scans, unchanged: generation={}", generation());
    fs::write(&file, b"broken").unwrap();
    let broken = scan();
    assert_eq!(broken.files[0].state.as_deref(), Some("manual"));
    scan();
    assert_eq!((local.previews.get(), local.applies.get()), (2, 0));
    write_days(2);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        local.lock.replace(Some(fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap()));
    }
    let repaired = scan();
    assert_eq!(repaired.imported, 1, "{:?} {:?}", repaired.error, repaired.files[0].reason);
    #[cfg(windows)]
    assert_eq!((local.clock.get(), local.reads.get()), (6, 4));
    scan();
    assert_eq!((local.previews.get(), local.applies.get(), generation()), (3, 1, start + 2));
    assert_eq!(preview().changed_count, 0);
    let names = runtime.execute(Some(ws), crate::storage::shared_runtime::Access::Read, |store| {
        let data = store.prepare_management_bootstrap()?;
        store.management_work_page(data.revision, "", None, None, 10)
    }).unwrap();
    assert_eq!(names, [WATCH_WORK]);
    eprintln!("before lost reply: generation={}", generation());
    write_days(3);
    local.lose_reply.set(true);
    let lost = scan();
    assert!(!lost.enabled && lost.error.is_some());
    assert_eq!(generation(), start + 3);
    assert_eq!(preview().changed_count, 0);
    eprintln!("after lost reply: generation={}", generation());
    write_days(4);
    assert!(!watcher.scan(&local, ws, 1, Some(folder)).unwrap().enabled);
    assert_eq!((local.previews.get(), local.applies.get(), generation()), (4, 2, start + 3));
    let reviewed = preview();
    assert_eq!(reviewed.changed_count, 1);
    let current = local.context(path).unwrap();
    let checked = watcher.register(&local, ws, 1, PartsWatchRule {
        folder: current.folder.clone(), signature: current.native_signature, revision: current.revision,
        source_id: id, source: path.into(), review_token: reviewed.review_token, ..rule()
    }).unwrap();
    assert!(!checked.enabled && checked.error.is_none());
    assert_eq!(watcher.scan(&local, ws, 1, Some(current.folder)).unwrap().imported, 0);
    assert_eq!((local.applies.get(), generation()), (2, start + 3));
    eprintln!("watch previews=4 + manual rebind=1 applies=2 after loss=0 generation {} -> {}", start, generation());
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        write_days(5);
        local.disconnect.set(true);
        local.lock.replace(Some(fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap()));
        let before = local.reads.get();
        let result = watcher.scan(&local, ws, 1, None).unwrap();
        assert_eq!(result.imported, 0);
        assert_eq!(local.reads.get(), before + 1);
        assert_eq!(local.applies.get(), 2);
        assert_ne!(runtime.status().unwrap().workspace_token, *ws);
        eprintln!("real disconnect during wait: one locked read, no retry or apply");
    }
}

#[test]
fn only_the_confirmed_file_is_applied_once_without_consents() {
    let watcher = PartsWatcher::default();
    let files = Fixture::default();
    enabled(&watcher, &files);
    let added = watcher.scan(&files, WORKSPACE, 0, None).unwrap();
    assert_eq!(added.imported, 1);
    assert_eq!(added.files[0].state.as_deref(), Some("imported"));
    assert_eq!(
        watcher.scan(&files, WORKSPACE, 0, None).unwrap().imported,
        0
    );
    assert_eq!(files.commits.get(), 1);
    assert_eq!(files.previews.get(), 2);
    let mut state = watcher.session().unwrap();
    state.stop(false);
    assert_eq!(state.files.len(), 1);
    state.stop(true);
    assert!(state.files.is_empty() && state.folder.is_none());
}

#[test]
fn automatic_review_rejects_all_warning_categories_replacements_and_unrelated_sources() {
    assert!(eligible(&review(), "b"));
    for change in [
        (|r: &mut PartsImportReview| r.quality.issues = 1) as fn(&mut PartsImportReview),
        |r| r.quality.invalid = 1,
        |r| r.quality.skipped = 1,
        |r| r.quality.omitted_rows = 1,
        |r| r.quality.mismatches = 1,
        |r| r.quality.other_notices = 1,
        |r| r.quality.mismatch_reports = 1,
        |r| r.quality.source_issues = 1,
        |r| r.quality.relevant_source_issues = 1,
        |r| r.quality.deferred_source_issues = 1,
        |r| r.replacement_count = 1,
        |r| r.other_source_count = 1,
        |r| r.report_count = 0,
        |r| r.changed_count = 3,
        |r| r.review_token = "a".repeat(64),
        |r| r.review_token = "z".repeat(128),
        |r| r.source.id = "a".into(),
    ] {
        let mut candidate = review();
        change(&mut candidate);
        assert!(!eligible(&candidate, "b"));
    }
}

#[test]
fn stale_review_or_non_header_dates_never_create_a_binding() {
    let watcher = PartsWatcher::default();
    let files = Fixture::default();
    for change in [
        (|r: &mut PartsWatchRule| r.options.kind = "week".into()) as fn(&mut PartsWatchRule),
        |r| r.options.kind = "month".into(),
        |r| {
            r.options.sequential_periods.insert(
                "Data".into(),
                analiz_import_core::WideSequentialPeriod { year: 2024, quarter: None },
            );
        },
        |r| r.options.start = Some("2024-01-01".into()),
        |r| r.name = "Другой.xlsx".into(),
        |r| r.folder = "Старая".into(),
        |r| r.signature = "stale".into(),
        |r| r.revision += 1,
        |r| r.review_token = "b".repeat(128),
    ] {
        let mut candidate = rule();
        change(&mut candidate);
        assert!(watcher.register(&files, WORKSPACE, 0, candidate).is_err());
    }
    assert!(watcher.session().unwrap().files.is_empty());
    assert_eq!(files.commits.get(), 0);
}

#[test]
fn failed_or_ineligible_review_is_held_for_manual_inspection() {
    for case in [
        "stale",
        "large",
        "replacement",
        "other",
        "revision",
        "unchanged",
    ] {
        let watcher = PartsWatcher::default();
        let files = Fixture::default();
        enabled(&watcher, &files);
        let mut candidate = review();
        match case {
            "stale" => files.context_stale.set(true),
            "large" => files.oversized.set(true),
            "replacement" => candidate.replacement_count = 1,
            "other" => candidate.other_source_count = 1,
            "revision" => candidate.revision += 1,
            _ => candidate.changed_count = 0,
        }
        files.next.replace(Some(candidate));
        let last = watcher.scan(&files, WORKSPACE, 0, None).unwrap();
        assert_eq!(
            last.files[0].state.as_deref(),
            (case != "unchanged").then_some("manual")
        );
        assert_eq!(files.commits.get(), 0, "{case}");
    }
}

#[test]
fn pause_during_review_and_wrong_workspace_do_not_commit() {
    let watcher = PartsWatcher::default();
    let files = Fixture::default();
    enabled(&watcher, &files);
    assert!(watcher.scan(&files, "Другая", 0, None).is_err());
    files.pause.set(Some(&watcher));
    assert!(!watcher.scan(&files, WORKSPACE, 0, None).unwrap().enabled);
    assert!(watcher
        .scan(&files, WORKSPACE, 0, Some(FOLDER.into()))
        .is_err());
    assert_eq!(files.commits.get(), 0);
    assert!(watcher
        .scan(&files, WORKSPACE, 1, Some("Другая".into()))
        .is_err());
    assert!(watcher.session().unwrap().files.is_empty());
}

#[test]
fn busy_reads_are_bounded_and_damage_is_not_retried() {
    for (busy, damaged, reads, writes) in [(2, false, 3, 1), (4, false, 3, 0), (0, true, 1, 0)] {
        let watcher = PartsWatcher::default();
        let files = Fixture::default();
        enabled(&watcher, &files);
        files.busy.set(busy);
        files.damaged.set(damaged);
        let result = watcher.scan(&files, WORKSPACE, 0, None).unwrap();
        watcher.scan(&files, WORKSPACE, 0, None).unwrap();
        assert_eq!(files.previews.get() - 1, reads);
        assert_eq!(*files.waits.borrow(), vec![Duration::from_secs(3); reads - 1]);
        assert_eq!(files.commits.get(), writes);
        if writes == 0 {
            let issue = serde_json::to_value(&result.files[0]).unwrap();
            assert!(issue["reason"].is_string() && issue["action"].is_string());
        }
    }
}

#[test]
fn seven_manual_causes_have_individual_reasons_and_actions() {
    let mut reasons = std::collections::BTreeSet::new();
    for case in ["large", "damaged", "busy", "replacement", "joint", "empty", "quality"] {
        let files = Fixture::default();
        let watcher = PartsWatcher::default();
        enabled(&watcher, &files);
        let mut r = review();
        match case {
            "large" => files.oversized.set(true),
            "damaged" => files.damaged.set(true),
            "busy" => files.busy.set(3),
            "replacement" => r.replacement_count = 1,
            "joint" => r.other_source_count = 1,
            "empty" => r.report_count = 0,
            _ => r.quality.issues = 1,
        }
        files.next.replace(Some(r));
        let result = watcher.scan(&files, WORKSPACE, 0, None).unwrap();
        let entry = &result.files[0];
        assert_eq!(entry.state.as_deref(), Some("manual"));
        assert_eq!(files.commits.get(), 0);
        let reason = entry.reason.clone().unwrap();
        let action = entry.action.as_deref().unwrap();
        eprintln!("{case}: {reason} / {action}");
        assert!(!action.is_empty() && !reason.is_empty() && reasons.insert(reason));
    }
}

#[test]
fn pending_read_checks_pause_reset_revision_rename_and_file_again() {
    for change in ["pause", "reset", "revision", "source", "file"] {
        let watcher = PartsWatcher::default();
        let files = Fixture::default();
        enabled(&watcher, &files);
        files.busy.set(1);
        let interrupt = || match change {
            "pause" => watcher.session().unwrap().stop(false),
            "reset" => watcher.session().unwrap().stop(true),
            "revision" => files.context_stale.set(true),
            "source" => files.renamed.set(true),
            _ => files.changed.set(false),
        };
        files.on_wait.set(Some(&interrupt));
        watcher.scan(&files, WORKSPACE, 0, None).unwrap();
        assert_eq!(files.previews.get(), 2, "{change}");
        assert_eq!(files.commits.get(), 0, "{change}");
        if change == "file" {
            watcher.scan(&files, WORKSPACE, 0, None).unwrap();
            assert_eq!(files.commits.get(), 1);
        }
    }
}

#[test]
fn lost_receipt_prevents_reenable_even_on_changed_signature() {
    let watcher = PartsWatcher::default();
    let files = Fixture::default();
    enabled(&watcher, &files);
    files.fail_write.set(true);
    watcher.scan(&files, WORKSPACE, 0, None).unwrap();
    files.fail_write.set(false);
    files.changed.set(false);
    let next = watcher.scan(&files, WORKSPACE, 1, Some(FOLDER.into())).unwrap();
    assert_eq!(files.commits.get(), 1);
    assert!(!next.enabled);
    assert!(next.error.unwrap().contains("ревизию"));
}

#[test]
fn commit_error_stops_the_queue_without_retrying_the_same_signature() {
    let watcher = PartsWatcher::default();
    let files = Fixture::default();
    enabled(&watcher, &files);
    files.fail_write.set(true);
    let last = watcher.scan(&files, WORKSPACE, 0, None).unwrap();
    assert!(!last.enabled);
    assert!(last.error.unwrap().contains("Проверьте результат записи"));
    assert!(watcher.scan(&files, WORKSPACE, 0, None).is_err());
    files.fail_write.set(false);
    let retry = watcher
        .scan(&files, WORKSPACE, 1, Some(FOLDER.into()))
        .unwrap();
    assert_eq!(retry.imported, 0);
    assert_eq!(files.commits.get(), 1);
}
