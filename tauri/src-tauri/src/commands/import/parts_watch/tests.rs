use super::*;
use std::cell::{Cell, RefCell};

const NAME: &str = "Пример.xlsx";
const FOLDER: &str = "Тест";
const WORKSPACE: &str = "Личная";

fn review() -> PartsImportReview {
    PartsImportReview {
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
