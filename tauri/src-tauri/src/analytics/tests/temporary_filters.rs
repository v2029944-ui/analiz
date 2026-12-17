use super::*;
use crate::storage::ComparisonQuery;
use std::sync::Barrier;

fn fixture() -> (tempfile::TempDir, Storage, i64) {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().to_owned()).unwrap();
    let reports: Vec<Value> = (1..=2)
        .map(|day| {
            let date = format!("2024-01-0{day}");
            json!({
                "id":date, "type":"day", "start":date, "end":date, "organizations":["A","B"],
                "rows":[
                    {"organization":"A","work":"Wash","count":day,"amount":null},
                    {"organization":"A","work":"Repair","count":10,"amount":70},
                    {"organization":"B","work":"Wash","count":day*3,"amount":day*12},
                    {"organization":"B","work":"Repair","count":0,"amount":0}
                ]
            })
        })
        .collect();
    store
        .save(
            json!({"reports":reports,"settings":{"orgNames":["A","B","C","D"],"catalog":[],
        "groups":[{"id":"g","name":"Cleaning","works":["Wash"]}]}}),
        )
        .unwrap();
    let revision = store.revision().unwrap();
    for id in ["2024-01-01", "2024-01-02"] {
        store.analysis_index_report(id, revision).unwrap();
    }
    store.analysis_index_settings(revision).unwrap();
    (dir, store, revision)
}

fn range(day: &str) -> RangeQuery {
    RangeQuery {
        from: day.into(),
        to: day.into(),
    }
}

fn seal(store: &Storage, revision: i64, kind: &str, values: &[String]) -> String {
    let id = store.analysis_filter_create(revision, kind).unwrap();
    store.analysis_filter_append(revision, &id, values).unwrap();
    store.analysis_filter_seal(revision, &id).unwrap();
    id
}

#[test]
fn temporary_filters_match_persistent_results_and_leave_legacy_filters_intact() {
    let (_dir, store, revision) = fixture();
    let organizations = ["B".into(), "A".into(), "B".into()];
    let names = ["Cleaning".into()];
    let query = ComparisonQuery {
        before: range("2024-01-01"),
        after: range("2024-01-02"),
        percent: 5.,
        min_count: 0.,
        min_amount: 0.,
    };
    let scope = AnalysisScope {
        report_type: "day".into(),
        organizations: seal(&store, revision, "organizations", &organizations),
        names: Some(seal(&store, revision, "names", &names)),
    };
    let expected = store
        .analysis_comparison_dashboard(revision, &scope, &query)
        .unwrap();
    let actual = store
        .with_temporary_analysis_scope(
            revision,
            "day",
            &organizations,
            &names,
            |analysis, scope| analysis.analysis_comparison_dashboard(revision, scope, &query, true),
        )
        .unwrap();
    assert_eq!(json!(actual), json!(expected));
    assert_eq!(actual.divisions[0].organization, "B");
    let legacy = store
        .analysis_comparison_dashboard(revision, &scope, &query)
        .unwrap();
    assert_eq!(json!(actual), json!(legacy));
    let c = store.connect().unwrap();
    assert_eq!(
        count_sql(&c, "SELECT COUNT(*) FROM main.analysis_filters").unwrap(),
        2
    );
    assert_eq!(
        count_sql(&c, "SELECT COUNT(*) FROM main.analysis_filter_items").unwrap(),
        3
    );
}

#[test]
fn temporary_summary_reads_during_a_main_writer_without_committing_main() {
    let (_dir, store, revision) = fixture();
    let observer = store.connect().unwrap();
    let data_version = || count_sql(&observer, "PRAGMA main.data_version").unwrap();
    let before = data_version();
    let mut writer = store.connect().unwrap();
    let write = writer
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let selected = ["A".into()];
    let range = range("2024-01-02");
    let run = |rev| {
        store.with_temporary_analysis_scope(rev, "day", &selected, &[], |analysis, scope| {
            analysis.analysis_range_summary(rev, scope, &range)
        })
    };
    assert_eq!(run(revision).unwrap().total.count, Some(12.));
    assert_eq!(
        run(revision + 1).unwrap_err(),
        AnalysisReadError::StaleRevision
    );
    write.rollback().unwrap();
    assert_eq!(run(revision).unwrap().total.count, Some(12.));
    assert_eq!(data_version(), before);
    assert_eq!(
        count_sql(&observer, "SELECT COUNT(*) FROM main.analysis_filters").unwrap(),
        0
    );
    assert_eq!(
        count_sql(&observer, "SELECT COUNT(*) FROM main.analysis_filter_items").unwrap(),
        0
    );
}

#[test]
fn concurrent_requests_keep_their_own_temporary_filter_on_a_reused_session() {
    let (_dir, store, revision) = fixture();
    let barrier = Barrier::new(2);
    std::thread::scope(|threads| {
        for (org, count) in [("A", 2.), ("B", 6.)] {
            let barrier = &barrier;
            let store = &store;
            threads.spawn(move || {
                store
                    .with_temporary_analysis_scope(
                        revision,
                        "day",
                        &[org.into()],
                        &["Cleaning".into()],
                        |analysis, scope| {
                            barrier.wait();
                            let mut connection = analysis.database.connect().unwrap();
                            let tx = connection.transaction().unwrap();
                            workspace(&tx, revision, scope).unwrap();
                            fill_range(&tx, scope, &range("2024-01-02"), 1).unwrap();
                            assert_eq!(
                                range_summary(&tx, scope, 1).unwrap().total.count,
                                Some(count)
                            );
                            Ok::<_, String>(())
                        },
                    )
                    .unwrap();
            });
        }
    });
}

#[test]
fn temporary_reference_changes_match_the_persistent_path() {
    let (_dir, store, revision) = fixture();
    let request = ReferenceChangesRequest {
        revision,
        report_type: "day".into(),
        from: "2024-01-02".into(),
        to: "2024-01-02".into(),
        base_from: "2024-01-01".into(),
        base_to: "2024-01-01".into(),
        organizations: vec!["B".into(), "A".into()],
        metric: "amount".into(),
        percent: 5.,
        min_count: 0.,
        min_amount: 0.,
        kind: "all".into(),
        search: String::new(),
        sort: "name".into(),
        page: 0,
    };
    let expected = store.reference_changes(&request).unwrap();
    let observer = store.connect().unwrap();
    let before = count_sql(&observer, "PRAGMA main.data_version").unwrap();
    let actual = store
        .with_reference_analysis(&request, |analysis, scope| {
            analysis.reference_changes(&request, scope)
        })
        .unwrap();
    assert_eq!(json!(actual), json!(expected));
    assert!(!actual.rows.is_empty());
    assert_eq!(
        count_sql(&observer, "PRAGMA main.data_version").unwrap(),
        before
    );
}

#[test]
fn group_exclusion_retains_ungrouped_works_and_applies_to_cached_reads_and_csv() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().to_owned()).unwrap();
    let mut rows: Vec<_> = (0..70)
        .map(|i| {
            json!({
                "organization":"A", "work":format!("Ungrouped {i:02}"), "count":1, "amount":2
            })
        })
        .collect();
    rows.extend([
        json!({"organization":"A", "work":"Hidden", "count":2, "amount":4}),
        json!({"organization":"A", "work":"Visible member", "count":3, "amount":15}),
        json!({"organization":"A", "work":"Hidden member", "count":100, "amount":null}),
        json!({"organization":"A", "work":"Grandchild member", "count":200, "amount":300}),
    ]);
    let date = "2024-01-01";
    store.save(json!({"reports":[{"id":"d","type":"day","start":date,"end":date,"organizations":["A"],"rows":rows}],
        "settings":{"orgNames":["A","B","C","D"],"catalog":[],
        "groups":[
            {"id":"root","name":"Root","works":["Visible member"]},
            {"id":"hidden","name":"Hidden","works":["Hidden member"]},
            {"id":"grand","name":"Grandchild","works":["Grandchild member"]}
        ],
        "workGroupTreeParents":[{"child":"hidden","parent":"root"},{"child":"grand","parent":"hidden"}]}})).unwrap();
    let revision = store.revision().unwrap();
    store.analysis_index_report("d", revision).unwrap();
    store.analysis_index_settings(revision).unwrap();
    let orgs = ["A".to_owned()];
    let query = range(date);
    let excluded = ["group:hidden".to_owned()];
    let roots = store
        .unified_work_series_excluding_groups(revision, None, 1, 50, &excluded)
        .unwrap();
    assert_eq!(roots.total_rows, 72);
    assert!(roots.rows.iter().any(|row| row.key == "work:Ungrouped 69"));
    let child = store
        .unified_work_series_excluding_groups(revision, Some("group:root"), 0, 50, &excluded)
        .unwrap();
    assert_eq!(child.total_rows, 1);
    assert_eq!(child.rows[0].key, "work:Visible member");

    let summary = |groups: &[String]| {
        store
            .with_analysis_work_selection(revision, "day", &orgs, &[], groups, |analysis, scope| {
                analysis.analysis_range_summary(revision, scope, &query)
            })
            .unwrap()
    };
    assert_eq!(summary(&[]).total.count, Some(375.));
    let selected = summary(&excluded);
    assert!(selected.complete);
    assert_eq!(selected.total.count, Some(75.));
    assert_eq!(selected.total.amount, Some(159.));
    assert_eq!(summary(&["group:root".into()]).total.count, Some(72.));
    assert_eq!(summary(&excluded).total.count, Some(75.));
    assert_eq!(summary(&[]).total.amount, None);

    let csv = dir.path().join("trend.csv");
    store
        .with_analysis_work_selection(
            revision,
            "day",
            &orgs,
            &[],
            &excluded,
            |analysis, scope| -> Result<(), String> {
                let trends = analysis.analysis_work_timelines_grouped(
                    revision,
                    scope,
                    &query,
                    None,
                    &["group:root".into(), "work:Hidden".into()],
                    Some("day"),
                )?;
                assert_eq!(trends[0].points[0].total.count, Some(3.));
                assert_eq!(trends[1].points[0].total.count, Some(2.));
                let page =
                    analysis.organization_work_window(revision, scope, &query, 1, 50, None)?;
                assert_eq!(page.total_rows, 72);
                assert_eq!(page.rows.len(), 22);
                analysis.reference_trend_csv(
                    revision,
                    scope,
                    &query,
                    Some("day"),
                    &TrendCsvOptions {
                        table: TrendTable::Works,
                        metrics: vec![TrendMetric::Count],
                        hide_empty: false,
                        match_chart: true,
                    },
                    &csv,
                )
            },
        )
        .unwrap();
    let exported = std::fs::read_to_string(csv).unwrap();
    assert!(exported.contains("Ungrouped 69"));
    assert!(exported.contains("Visible member"));
    assert!(!exported.contains("Hidden member"));
    assert!(!exported.contains("Grandchild"));
    assert_eq!(store.revision().unwrap(), revision);
}
