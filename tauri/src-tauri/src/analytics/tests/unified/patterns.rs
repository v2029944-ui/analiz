use super::*;

#[test]
fn reference_usual_uses_available_reports_inside_equal_windows() {
    let (_dir, store, revision, scope) = fixture();
    let options = UnifiedPatternOptions {
        search: "яркая".into(),
        status: "all".into(),
        range_window: true,
        baseline: None,
    };
    let run = |from: &str, to: &str| {
        let query = ChangeQuery {
            from: from.into(),
            to: to.into(),
            ..query()
        };
        store
            .unified_pattern_page(
                PatternQuery {
                    revision,
                    scope: &scope,
                    selection: &query,
                    grouping: None,
                    mode: "usual",
                    window: 4,
                },
                &options,
                None,
            )
            .unwrap()
    };
    let current = run("2024-01-01", "2024-01-02");
    assert_eq!(current.rows[0]["count"]["current"], 3.0);
    assert_eq!(current.used, 0);
    assert!(current.rows[0]["count"]["base"].is_null());
    let observed = run("2024-01-02", "2024-01-03");
    assert!(!observed.current_complete);
    assert_eq!(observed.rows[0]["count"]["current"], 2.0);
    assert_eq!(observed.rows[0]["amount"]["current"], 94.0);
    assert_eq!(observed.rows[0]["average"]["current"], 47.0);
    for metric in ["count", "amount", "average"] {
        assert!(observed.rows[0][metric]["delta"].is_null());
        assert!(observed.rows[0][metric]["percent"].is_null());
    }
    let with_sample = run("2024-01-03", "2024-01-04");
    assert_eq!(with_sample.used, 1);
    assert_eq!(with_sample.rows[0]["count"]["base"], 3.0);
    assert!(with_sample.rows[0]["count"]["current"].is_null());
    let partial_sample = run("2024-01-04", "2024-01-06");
    assert_eq!(partial_sample.used, 1);
    assert_eq!(partial_sample.rows[0]["count"]["base"], 3.0);
    let mut data = store.load().unwrap();
    data["reports"][1]["rows"]
        .as_array_mut()
        .unwrap()
        .retain(|row| row["work"] != "ЯРКАЯ услуга");
    store.save(data).unwrap();
    let revision = store.revision().unwrap();
    store.analysis_index_report("d0", revision).unwrap();
    store.analysis_index_report("d1", revision).unwrap();
    store.analysis_index_settings(revision).unwrap();
    let organizations = store
        .analysis_filter_create(revision, "organizations")
        .unwrap();
    store
        .analysis_filter_append(revision, &organizations, &["A".into()])
        .unwrap();
    store
        .analysis_filter_seal(revision, &organizations)
        .unwrap();
    let scope = AnalysisScope {
        organizations,
        ..scope
    };
    let query = ChangeQuery {
        from: "2024-01-02".into(),
        to: "2024-01-03".into(),
        ..query()
    };
    let observed_zero = store
        .unified_pattern_page(
            PatternQuery {
                revision,
                scope: &scope,
                selection: &query,
                grouping: None,
                mode: "usual",
                window: 4,
            },
            &options,
            None,
        )
        .unwrap();
    assert_eq!(observed_zero.rows[0]["count"]["current"], 0.0);
    assert_eq!(observed_zero.rows[0]["amount"]["current"], 0.0);
    assert!(observed_zero.rows[0]["average"]["current"].is_null());
    assert!(observed_zero.rows[0]["count"]["delta"].is_null());
}

#[test]
fn reference_usual_calculates_deviation_for_partial_current_and_historical_windows() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().join("store")).unwrap();
    let reports: Vec<_> = [
        ("2023-12-31", 8, None),
        ("2024-01-02", 0, Some(0)),
        ("2024-01-04", 4, Some(20)),
        ("2024-01-06", 6, Some(60)),
    ]
    .into_iter()
    .map(|(day, count, amount)| {
        json!({"id":day,"type":"day","start":day,"end":day,"organizations":["A"],
                "rows":[{"organization":"A","work":"Работа","count":count,"amount":amount}]})
    })
    .collect();
    store.save(json!({"reports":reports,"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}})).unwrap();
    let revision = store.revision().unwrap();
    for id in ["2023-12-31", "2024-01-02", "2024-01-04", "2024-01-06"] {
        store.analysis_index_report(id, revision).unwrap();
    }
    store.analysis_index_settings(revision).unwrap();
    let scope = partial_pattern_scope(&store, revision);
    let q = ChangeQuery {
        from: "2024-01-05".into(),
        to: "2024-01-06".into(),
        ..query()
    };
    let options = UnifiedPatternOptions {
        search: "работа".into(),
        status: "all".into(),
        range_window: true,
        baseline: None,
    };
    let page = store
        .unified_pattern_page_at_page(
            PatternQuery {
                revision,
                scope: &scope,
                selection: &q,
                grouping: None,
                mode: "usual",
                window: 4,
            },
            &options,
            0,
        )
        .unwrap();
    assert_eq!(
        (page.used, page.expected, page.current_complete),
        (3, 4, false)
    );
    for (metric, base, current, delta) in [
        ("count", 4., 6., 2.),
        ("amount", 10., 60., 50.),
        ("average", 5., 10., 5.),
    ] {
        let value = &page.rows[0][metric];
        assert_eq!(
            (&value["base"], &value["current"], &value["delta"]),
            (&json!(base), &json!(current), &json!(delta))
        );
        assert_eq!(value["status"], "high");
    }

    let spec = serde_json::from_value(
        json!({"section":"usual","metric":"amount","window":4,"options":options}),
    )
    .unwrap();
    let target = dir.path().join("usual.csv");
    store
        .reference_detail_csv(revision, &scope, &q, None, &spec, &target)
        .unwrap();
    let csv = std::fs::read_to_string(target).unwrap();
    assert!(
        csv.contains(r#""Работа";"10";"60";"50";"500";"Необычно выше""#),
        "{csv}"
    );

    let q = ChangeQuery {
        from: "2024-01-03".into(),
        to: "2024-01-04".into(),
        ..q
    };
    let page = store
        .unified_pattern_page_at_page(
            PatternQuery {
                revision,
                scope: &scope,
                selection: &q,
                grouping: None,
                mode: "usual",
                window: 4,
            },
            &options,
            0,
        )
        .unwrap();
    assert_eq!(page.rows[0]["count"]["delta"], 0.);
    assert_eq!(page.rows[0]["amount"]["base"], 0.);
    assert!(page.rows[0]["amount"]["delta"].is_null());
}

#[test]
fn reference_usual_total_compares_priced_rows_across_multiple_works() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().join("store")).unwrap();
    let days = [("2024-01-01", 10), ("2024-01-02", 10), ("2024-01-03", 20)];
    let reports: Vec<_> = days
        .iter()
        .map(|(day, rate)| {
            json!({"id":day,"type":"day","start":day,"end":day,"organizations":["A"],"rows":[
                {"organization":"A","work":"Первая работа","count":1,"amount":rate},
                {"organization":"A","work":"Вторая работа","count":2,"amount":rate * 2},
                {"organization":"A","work":"Без суммы","count":10,"amount":null}
            ]})
        })
        .collect();
    store.save(json!({"reports":reports,"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}})).unwrap();
    let revision = store.revision().unwrap();
    for (day, _) in days {
        store.analysis_index_report(day, revision).unwrap();
    }
    store.analysis_index_settings(revision).unwrap();
    let scope = partial_pattern_scope(&store, revision);
    let q = ChangeQuery {
        from: "2024-01-03".into(),
        to: "2024-01-03".into(),
        ..query()
    };
    let options = UnifiedPatternOptions {
        search: String::new(),
        status: "all".into(),
        range_window: true,
        baseline: None,
    };
    let page = store
        .unified_pattern_page_at_page(
            PatternQuery {
                revision,
                scope: &scope,
                selection: &q,
                grouping: None,
                mode: "usual",
                window: 2,
            },
            &options,
            0,
        )
        .unwrap();
    assert_eq!(page.used, 2);
    let total = page.rows.iter().find(|row| row["key"].is_null()).unwrap();
    assert_eq!(total["average"]["base"], 10.);
    assert_eq!(total["average"]["current"], 20.);
    assert_eq!(total["average"]["delta"], 10.);
    let unknown = page
        .rows
        .iter()
        .find(|row| row["name"] == "Без суммы")
        .unwrap();
    assert!(unknown["average"]["delta"].is_null());
}

#[test]
fn reference_usual_classifies_decimal_thresholds_and_equivalent_totals() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().join("store")).unwrap();
    let works = [
        ("Точно вверх", 0.01, 0.013, 0.),
        ("Ниже порога вверх", 0.01, 0.012999, 0.),
        ("Выше порога вверх", 0.01, 0.013001, 0.),
        ("Точно вниз", 0.03, 0.021, 0.),
        ("Ниже порога вниз", 0.03, 0.021001, 0.),
        ("Выше порога вниз", 0.03, 0.020999, 0.),
        ("Равная сумма", 0.30, 0.10, 0.20),
        ("Нулевая база", 0., 0.000001, 0.),
        ("Малое реальное изменение", 0.30, 0.30, 0.00000001),
    ];
    let days = [
        "2024-01-01",
        "2024-01-02",
        "2024-01-03",
        "2024-01-04",
        "2024-01-05",
        "2024-01-06",
    ];
    let reports: Vec<_> = days
        .iter()
        .enumerate()
        .map(|(index, day)| {
            let rows: Vec<_> = works
                .iter()
                .map(|(name, base, first, second)| {
                    let amount = match index {
                        0 | 2 => *base,
                        4 => *first,
                        5 => *second,
                        _ => 0.,
                    };
                    json!({"organization":"A","work":name,"count":1,"amount":amount})
                })
                .collect();
            json!({"id":day,"type":"day","start":day,"end":day,"organizations":["A"],"rows":rows})
        })
        .collect();
    store.save(json!({"reports":reports,"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}})).unwrap();
    let revision = store.revision().unwrap();
    for day in days {
        store.analysis_index_report(day, revision).unwrap();
    }
    store.analysis_index_settings(revision).unwrap();
    let scope = partial_pattern_scope(&store, revision);
    let options = UnifiedPatternOptions {
        search: String::new(),
        status: "all".into(),
        range_window: true,
        baseline: None,
    };
    let read = |percent| {
        let q = ChangeQuery {
            from: "2024-01-05".into(),
            to: "2024-01-06".into(),
            percent,
            ..query()
        };
        let page = store
            .unified_pattern_page(
                PatternQuery {
                    revision,
                    scope: &scope,
                    selection: &q,
                    grouping: None,
                    mode: "usual",
                    window: 4,
                },
                &options,
                None,
            )
            .unwrap();
        assert_eq!(page.used, 2);
        page.rows
    };
    let measure = |rows: &[Value], name: &str| {
        rows.iter().find(|r| r["name"] == name).unwrap()["amount"].clone()
    };
    let threshold = read(30.);
    let zero = read(0.);
    let report: Vec<_> = works
        .iter()
        .map(|(name, ..)| measure(&threshold, name)["status"].clone())
        .collect();
    let equal = measure(&zero, "Равная сумма");
    assert_eq!(
        (
            json!(report),
            equal["status"].clone(),
            equal["delta"].clone(),
            equal["percent"].clone()
        ),
        (
            json!(["high", "normal", "high", "low", "normal", "low", "normal", "high", "normal"]),
            json!("normal"),
            json!(0.0),
            json!(0.0)
        )
    );
    assert_eq!(measure(&zero, "Малое реальное изменение")["status"], "high");
    assert!(measure(&threshold, "Нулевая база")["percent"].is_null());
}

fn partial_pattern_scope(store: &Storage, revision: i64) -> AnalysisScope {
    let organizations = store
        .analysis_filter_create(revision, "organizations")
        .unwrap();
    store
        .analysis_filter_append(revision, &organizations, &["A".into(), "B".into()])
        .unwrap();
    store
        .analysis_filter_seal(revision, &organizations)
        .unwrap();
    AnalysisScope {
        report_type: "day".into(),
        organizations,
        names: None,
    }
}

#[test]
fn pattern_pages_preserve_search_order_totals_and_cursor_pagination() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    let reports: Vec<_> = (1..=4).map(|day| {
        let start = format!("2024-01-{day:02}");
        let rows: Vec<_> = (0..116)
            .filter(|index| day <= 3 || index % 2 == 0)
            .map(|index| {
                let name = if index < 64 {format!("Ремонт {index:03}")} else {format!("Аварийный ремонт {index:03}")};
                json!({"organization":"A","work":name,"count":1,"amount":10})
            }).collect();
        json!({"id":start,"type":"day","start":start,"end":start,"organizations":["A"],"rows":rows})
    }).collect();
    store.save(json!({"reports":reports,"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}})).unwrap();
    let revision = store.revision().unwrap();
    for day in 1..=4 {
        store
            .analysis_index_report(&format!("2024-01-{day:02}"), revision)
            .unwrap();
    }
    store.analysis_index_settings(revision).unwrap();
    let scope = partial_pattern_scope(&store, revision);
    let q = ChangeQuery {
        from: "2024-01-03".into(),
        to: "2024-01-04".into(),
        ..query()
    };
    for mode in ["usual", "regularity"] {
        let options = UnifiedPatternOptions {
            search: "РЕМОНТ".into(),
            status: "all".into(),
            range_window: mode == "usual",
            baseline: None,
        };
        let page = |options: &UnifiedPatternOptions, index| {
            store.unified_pattern_page_at_page(
                PatternQuery {
                    revision,
                    scope: &scope,
                    selection: &q,
                    grouping: None,
                    mode,
                    window: 1,
                },
                options,
                index,
            )
        };
        let first = page(&options, 0).unwrap();
        let second = page(&options, 1).unwrap();
        let last = page(&options, 2).unwrap();
        assert_eq!(
            (first.total_rows, second.total_rows, last.total_rows),
            (116, 116, 116)
        );
        assert_eq!(
            (first.rows.len(), second.rows.len(), last.rows.len()),
            (50, 50, 16)
        );
        assert_eq!(first.rows[0]["name"], "Ремонт 000");
        assert_eq!(second.rows[0]["name"], "Ремонт 050");
        assert_eq!(second.rows[14]["name"], "Аварийный ремонт 064");
        assert!(last.next.is_none());
        assert!(page(&options, 3).is_err());
        let from_cursor = store
            .unified_pattern_page(
                PatternQuery {
                    revision,
                    scope: &scope,
                    selection: &q,
                    grouping: None,
                    mode,
                    window: 1,
                },
                &options,
                first.next.as_deref(),
            )
            .unwrap();
        assert_eq!(from_cursor.rows, second.rows);
        let no_match = UnifiedPatternOptions {
            search: "другое".into(),
            ..options.clone()
        };
        assert_eq!(page(&no_match, 0).unwrap().total_rows, 0);
        assert!(store
            .unified_pattern_page(
                PatternQuery {
                    revision,
                    scope: &scope,
                    selection: &q,
                    grouping: None,
                    mode,
                    window: 1
                },
                &no_match,
                first.next.as_deref()
            )
            .is_err());
        if mode == "regularity" {
            let frequent = UnifiedPatternOptions {
                status: "frequent".into(),
                ..options
            };
            let first_frequent = page(&frequent, 0).unwrap();
            let last_frequent = page(&frequent, 1).unwrap();
            assert_eq!(first_frequent.total_rows, 58);
            assert_eq!(last_frequent.rows.len(), 8);
            assert!(last_frequent.next.is_none());
        }
    }
}

#[test]
fn reference_frequency_counts_reports_from_partially_covered_periods() {
    let (_dir, store, revision, _) = fixture();
    let scope = partial_pattern_scope(&store, revision);
    let q = ChangeQuery {
        from: "2024-01-02".into(),
        to: "2024-01-03".into(),
        ..query()
    };
    let options = UnifiedPatternOptions {
        search: "яркая".into(),
        status: "all".into(),
        range_window: false,
        baseline: Some(RangeQuery {
            from: "2024-01-01".into(),
            to: "2024-01-01".into(),
        }),
    };
    let page = store
        .unified_pattern_page_at_page(
            PatternQuery {
                revision,
                scope: &scope,
                selection: &q,
                grouping: None,
                mode: "regularity",
                window: 4,
            },
            &options,
            0,
        )
        .unwrap();
    assert_eq!(
        (
            page.used,
            page.expected,
            page.previous_used,
            page.current_complete
        ),
        (1, 2, 1, false)
    );
    let row = &page.rows[0];
    assert_eq!(row["hits"], 1);
    assert_eq!(row["previousHits"], 1);
    assert_eq!(row["frequency"], 100.0);
    assert_eq!(row["previousFrequency"], 100.0);

    let q = ChangeQuery {
        from: "2024-01-03".into(),
        ..q
    };
    let empty = store
        .unified_pattern_page_at_page(
            PatternQuery {
                revision,
                scope: &scope,
                selection: &q,
                grouping: None,
                mode: "regularity",
                window: 4,
            },
            &options,
            0,
        )
        .unwrap();
    assert_eq!(empty.used, 0);
    assert!(empty.rows[0]["frequency"].is_null());
    assert!(empty.rows[0]["trailing"].is_null());
}

#[test]
fn reference_frequency_counts_inactive_observed_periods_with_partial_coverage() {
    let (dir, store, _, _) = fixture();
    let mut snapshot = store.load().unwrap();
    snapshot["reports"][1]["rows"]
        .as_array_mut()
        .unwrap()
        .retain(|row| row["work"] != "ЯРКАЯ услуга");
    store.save(snapshot).unwrap();
    let revision = store.revision().unwrap();
    for id in ["d0", "d1"] {
        store.analysis_index_report(id, revision).unwrap();
    }
    store.analysis_index_settings(revision).unwrap();
    let scope = partial_pattern_scope(&store, revision);
    let options = UnifiedPatternOptions {
        search: "яркая".into(),
        status: "disappeared".into(),
        range_window: false,
        baseline: Some(RangeQuery {
            from: "2024-01-01".into(),
            to: "2024-01-01".into(),
        }),
    };
    let q = ChangeQuery {
        from: "2024-01-02".into(),
        to: "2024-01-02".into(),
        ..query()
    };
    let page = store
        .unified_pattern_page_at_page(
            PatternQuery {
                revision,
                scope: &scope,
                selection: &q,
                grouping: None,
                mode: "regularity",
                window: 4,
            },
            &options,
            0,
        )
        .unwrap();
    assert!(!page.current_complete);
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0]["frequency"], 0.);
    assert_eq!(page.rows[0]["trailing"], 1);
    let spec = serde_json::from_value(
        json!({"section":"regularity","metric":"count","window":4,"options":options}),
    )
    .unwrap();
    let path = dir.path().join("partial-inactivity.csv");
    store
        .reference_detail_csv(revision, &scope, &q, None, &spec, &path)
        .unwrap();
    let csv = std::fs::read_to_string(path).unwrap();
    assert!(csv.contains(r#""ЯРКАЯ услуга";"0";"0";"1";"100";"-100";"2024-01-01";"2024-01-01";"1";"Перестала встречаться""#), "{csv}");
}

#[test]
fn reference_frequency_counts_overlapping_and_future_baseline_days_separately() {
    let (_dir, store, revision, scope) = fixture();
    let q = ChangeQuery {
        from: "2024-01-01".into(),
        to: "2024-01-01".into(),
        ..query()
    };
    let options = UnifiedPatternOptions {
        search: "яркая".into(),
        status: "all".into(),
        range_window: false,
        baseline: Some(RangeQuery {
            from: "2024-01-01".into(),
            to: "2024-01-02".into(),
        }),
    };
    let result = store
        .unified_pattern_page(
            PatternQuery {
                revision,
                scope: &scope,
                selection: &q,
                grouping: None,
                mode: "regularity",
                window: 4,
            },
            &options,
            None,
        )
        .unwrap();
    assert_eq!(result.used, 1);
    assert_eq!(result.previous_used, 2);
    assert_eq!(result.rows[0]["hits"], 1);
    assert_eq!(result.rows[0]["previousHits"], 2);
    assert_eq!(result.rows[0]["last"], "2024-01-01");
}

#[test]
fn reference_frequency_includes_observed_months_inside_exact_baseline() {
    let (dir, store, _, mut scope) = fixture();
    let first = date("2024-01-01").unwrap();
    let offsets = (0..91).filter(|&offset| offset != 62);
    let reports: Vec<Value> = offsets
        .clone()
        .map(|offset| {
            let day = (first + Duration::days(offset)).to_string();
            let count = i64::from(!(27..59).contains(&offset));
            json!({"id":day,"type":"day","start":day,"end":day,"organizations":["A"],
               "rows":[{"organization":"A","work":"Работа","count":count,"amount":0}]})
        })
        .collect();
    store.save(json!({"reports":reports,"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}})).unwrap();
    let revision = store.revision().unwrap();
    for offset in offsets {
        store
            .analysis_index_report(&(first + Duration::days(offset)).to_string(), revision)
            .unwrap();
    }
    store.analysis_index_settings(revision).unwrap();
    scope.organizations = store
        .analysis_filter_create(revision, "organizations")
        .unwrap();
    store
        .analysis_filter_append(revision, &scope.organizations, &["A".into()])
        .unwrap();
    store
        .analysis_filter_seal(revision, &scope.organizations)
        .unwrap();
    let q = ChangeQuery {
        from: "2024-03-01".into(),
        to: "2024-03-31".into(),
        ..query()
    };
    for (from, to, previous_used, hits, frequency, values) in [
        (
            "2024-01-28",
            "2024-02-29",
            2,
            1,
            Some(50.),
            r#""Работа";"1";"100";"1";"50";"50""#,
        ),
        (
            "2024-01-28",
            "2024-02-28",
            2,
            0,
            Some(0.),
            r#""Работа";"1";"100";"0";"0";"100""#,
        ),
        (
            "2024-03-03",
            "2024-03-03",
            0,
            0,
            None,
            r#""Работа";"1";"100";"";"";"""#,
        ),
    ] {
        let options = UnifiedPatternOptions {
            search: "".into(),
            status: "all".into(),
            range_window: false,
            baseline: Some(RangeQuery {
                from: from.into(),
                to: to.into(),
            }),
        };
        let result = store
            .unified_pattern_page_at_page(
                PatternQuery {
                    revision,
                    scope: &scope,
                    selection: &q,
                    grouping: Some("month"),
                    mode: "regularity",
                    window: 4,
                },
                &options,
                0,
            )
            .unwrap();
        assert!(!result.current_complete);
        assert_eq!(result.used, 1);
        assert_eq!(result.previous_used, previous_used);
        assert_eq!(result.rows[0]["frequency"], 100.);
        assert_eq!(result.rows[0]["previousHits"], hits);
        assert_eq!(result.rows[0]["previousFrequency"].as_f64(), frequency);

        let spec = serde_json::from_value(json!({
            "section":"regularity","metric":"count","window":4,"options":options
        }))
        .unwrap();
        let target = dir.path().join(format!("frequency-{to}.csv"));
        store
            .reference_detail_csv(revision, &scope, &q, Some("month"), &spec, &target)
            .unwrap();
        let csv = std::fs::read_to_string(target).unwrap();
        assert!(csv.contains(&format!(r#""Базовый период";"{from}";"{to}""#)));
        assert!(csv.contains(values), "{csv}");
    }
}

#[test]
fn reference_frequency_keeps_unknown_quantity_activity_in_a_clipped_month() {
    use crate::storage::report_parts::{self, DayPart, PartRow};

    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    store.save(json!({
        "reports": [], "settings": {"orgNames": ["A", "B", "C", "D"], "catalog": [], "groups": []}
    })).unwrap();
    store
        .analysis_index_settings(store.revision().unwrap())
        .unwrap();
    let mut conn = store.connect().unwrap();
    report_parts::migrate_v4(&mut conn).unwrap();
    let source: String = conn
        .query_row(
            "SELECT id FROM report_data_sources WHERE slot=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let zero = PartRow {
        organization: "A",
        work: "Нулевая",
        count: Some(0.),
        amount: Some(0.),
    };
    let rows = [
        PartRow {
            work: "Частичная",
            count: None,
            ..zero
        },
        zero,
    ];
    let outside = [PartRow {
        count: Some(1.),
        ..zero
    }];
    for (day, rows, file) in [
        ("2024-01-19", &outside[..], 1),
        ("2024-01-20", &rows[..], 2),
        ("2024-02-03", &rows[..], 3),
    ] {
        let revision = crate::storage::read_model::revision(&conn).unwrap();
        let part = DayPart {
            day,
            source_id: &source,
            file_sha256: [file; 32],
            organizations: &["A"],
            rows,
        };
        assert_eq!(
            report_parts::apply_day_part(&mut conn, revision, &part, false).unwrap(),
            report_parts::PartChange::Published
        );
    }
    drop(conn);
    let store = Storage::new_personal(dir.path().into()).unwrap();
    let revision = store.revision().unwrap();
    let q = ChangeQuery {
        from: "2024-02-01".into(),
        to: "2024-02-29".into(),
        ..query()
    };
    let options = UnifiedPatternOptions {
        search: String::new(),
        status: "all".into(),
        range_window: false,
        baseline: Some(RangeQuery {
            from: "2024-01-20".into(),
            to: "2024-01-21".into(),
        }),
    };
    let spec = serde_json::from_value(json!({
        "section": "regularity", "metric": "count", "window": 4, "options": options
    }))
    .unwrap();
    let path = dir.path().join("frequency.csv");
    let page = store
        .with_analysis_work_selection(
            revision,
            "day",
            &["A".into()],
            &[],
            &[],
            |analysis, scope| -> Result<_, String> {
                let page = analysis.unified_pattern_page_at_page(
                    PatternQuery {
                        revision,
                        scope,
                        selection: &q,
                        grouping: Some("month"),
                        mode: "regularity",
                        window: 4,
                    },
                    &options,
                    0,
                )?;
                analysis.reference_detail_csv(revision, scope, &q, Some("month"), &spec, &path)?;
                Ok(page)
            },
        )
        .unwrap();
    assert_eq!((page.used, page.previous_used), (1, 1));
    for (name, hits, frequency) in [("Частичная", 1, 100.0), ("Нулевая", 0, 0.0)] {
        let row = page.rows.iter().find(|row| row["name"] == name).unwrap();
        assert_eq!(row["hits"], hits, "current {name}");
        assert_eq!(row["previousHits"], hits, "baseline {name}");
        assert_eq!(row["frequency"], frequency);
        assert_eq!(row["previousFrequency"], frequency);
    }

    let csv = std::fs::read_to_string(path).unwrap();
    assert!(
        csv.contains(r#""Частичная";"1";"100";"1";"100";"0""#),
        "{csv}"
    );
    assert!(csv.contains(r#""Нулевая";"0";"0";"0";"0";"0""#), "{csv}");
}

#[test]
fn configurable_pattern_history_uses_calendar_windows_and_bounds_requests() {
    let (_dir, store, revision, _) = fixture();
    let scope = partial_pattern_scope(&store, revision);
    let q = ChangeQuery {
        from: "2024-01-03".into(),
        to: "2024-01-03".into(),
        ..query()
    };
    let options = UnifiedPatternOptions {
        search: "яркая".into(),
        status: "all".into(),
        range_window: true,
        baseline: None,
    };
    for (window, first) in [
        (1, "2024-01-02"),
        (3, "2023-12-31"),
        (4, "2023-12-30"),
        (8, "2023-12-26"),
        (12, "2023-12-22"),
        (120, "2023-09-05"),
    ] {
        let page = store
            .unified_pattern_page_at_page(
                PatternQuery {
                    revision,
                    scope: &scope,
                    selection: &q,
                    grouping: None,
                    mode: "usual",
                    window,
                },
                &options,
                0,
            )
            .unwrap();
        assert_eq!(
            (
                page.expected,
                page.baseline_from.as_str(),
                page.baseline_to.as_str()
            ),
            (i64::from(window), first, "2024-01-02")
        );
        assert!(page.used < page.expected || window == 1);
    }
    let frequency = UnifiedPatternOptions {
        range_window: false,
        ..options
    };
    let page = store
        .unified_pattern_page_at_page(
            PatternQuery {
                revision,
                scope: &scope,
                selection: &q,
                grouping: None,
                mode: "regularity",
                window: 3,
            },
            &frequency,
            0,
        )
        .unwrap();
    assert_eq!(page.baseline_from, "2023-12-31");
    assert_eq!(page.baseline_to, "2024-01-02");
    let month = ChangeQuery {
        from: "2024-01-01".into(),
        to: "2024-01-31".into(),
        ..q.clone()
    };
    let full_windows = UnifiedPatternOptions {
        range_window: true,
        ..frequency.clone()
    };
    let bounded = store.unified_pattern_page_at_page(
        PatternQuery {
            revision,
            scope: &scope,
            selection: &month,
            grouping: None,
            mode: "usual",
            window: 120,
        },
        &full_windows,
        0,
    );
    assert!(bounded.err().unwrap().contains("3660 calendar buckets"));
    for invalid in [-1, 0, 121] {
        assert!(store
            .unified_pattern_page_at_page(
                PatternQuery {
                    revision,
                    scope: &scope,
                    selection: &q,
                    grouping: None,
                    mode: "usual",
                    window: invalid,
                },
                &frequency,
                0
            )
            .is_err());
    }
}
