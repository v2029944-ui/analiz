use super::*;

#[test]
fn detail_csv_streams_all_filtered_rows_and_preserves_the_selected_table_shape() {
    let (dir, store, revision, scope) = fixture();
    let mut q = query();
    q.to = "2024-01-02".into();
    q.from = q.to.clone();
    let before = json!({"from":"2024-01-01","to":"2024-01-01"});
    for section in [
        "comparison",
        "contributions",
        "organizations",
        "usual",
        "regularity",
        "structure",
    ] {
        let mut spec = json!({"section":section,"metric":"amount"});
        match section {
            "usual" | "regularity" => {
                spec["options"] = json!({"status":"all","search":""});
                spec["window"] = json!(4);
            }
            "organizations" => spec["baseOrg"] = json!("A"),
            _ => {
                spec["before"] = before.clone();
                if section == "structure" {
                    spec["limit"] = json!(10);
                }
            }
        }
        let table: DetailCsvOptions = serde_json::from_value(spec).unwrap();
        let path = dir.path().join(format!("{section}.csv"));
        store
            .reference_detail_csv(revision, &scope, &q, None, &table, &path)
            .unwrap();
        let data = std::fs::read_to_string(&path).unwrap();
        assert!(data.starts_with('\u{feff}'));
        assert!(data.contains("\"Подразделения\";\"A\""));
        let data_rows = data
            .lines()
            .filter(|line| line.starts_with("\"Работа ") && !line.starts_with("\"Работа /"))
            .count();
        if section == "structure" {
            assert!(data_rows <= 10);
            assert!(
                data.contains("Остальн") || data.contains("Прочие"),
                "{data}"
            );
        } else {
            assert!(data_rows > 50, "{section} exported {data_rows}");
            assert!(
                data.contains("\"ЯРКАЯ услуга\""),
                "missing final record in {section}"
            );
        }
        let original = std::fs::read(&path).unwrap();
        assert!(store
            .reference_detail_csv(revision, &scope, &q, None, &table, &path)
            .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
}
#[test]
fn detail_csv_validates_scope_destination_and_formula_safe_filter_text() {
    let (dir, store, r, scope) = fixture();
    let q = query();
    let table:DetailCsvOptions=serde_json::from_value(json!({"section":"regularity","metric":"count","options":{"search":"=формула","status":"all"},"window":4})).unwrap();
    let path = dir.path().join("scope.csv");
    assert!(store
        .reference_detail_csv(r + 1, &scope, &q, None, &table, &path)
        .is_err());
    assert!(!path.exists());
    assert!(store
        .reference_detail_csv(r, &scope, &q, None, &table, Path::new("relative.csv"))
        .is_err());
    assert!(store
        .reference_detail_csv(
            r,
            &scope,
            &q,
            None,
            &table,
            &dir.path().join("report.sqlite3")
        )
        .is_err());
    store
        .reference_detail_csv(r, &scope, &q, None, &table, &path)
        .unwrap();
    let data = std::fs::read_to_string(&path).unwrap();
    assert!(data.contains("\"Поиск\";\"'=формула\""));
    assert!(!data.contains("ЯРКАЯ услуга"));
}

#[test]
fn usual_csv_exports_observed_values_with_coverage_notice_and_empty_deltas() {
    let (dir, store, revision, scope) = fixture();
    let q = ChangeQuery {
        from: "2024-01-02".into(),
        to: "2024-01-03".into(),
        ..query()
    };
    let table: DetailCsvOptions = serde_json::from_value(json!({
        "section":"usual","metric":"amount","window":4,
        "options":{"search":"яркая","status":"all","range_window":true}
    }))
    .unwrap();
    let path = dir.path().join("observed-usual.csv");
    store
        .reference_detail_csv(revision, &scope, &q, None, &table, &path)
        .unwrap();
    let data = std::fs::read_to_string(path).unwrap();
    assert!(data.contains("Текущий интервал неполон. Показаны доступные значения."));
    assert!(
        data.lines()
            .any(|line| line == r#""ЯРКАЯ услуга";"84";"94";"";"";"Недостаточно данных""#),
        "{data}"
    );
}

#[test]
fn usual_csv_labels_partial_sums_even_with_complete_calendar_coverage() {
    let (dir, store, _, scope) = fixture();
    let mut data = store.load().unwrap();
    data["reports"][1]["rows"][74]["amount"] = Value::Null;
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
    let q = ChangeQuery {
        from: "2024-01-01".into(),
        to: "2024-01-02".into(),
        ..query()
    };
    let options = json!({"search":"яркая","status":"all","range_window":true});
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
            &serde_json::from_value(options.clone()).unwrap(),
            None,
        )
        .unwrap();
    assert!(page.current_complete);
    assert_eq!(page.rows[0]["amount"]["current"], 84.0);
    assert_eq!(page.rows[0]["average"]["current"], 84.0);
    assert!(page.rows[0]["average"]["delta"].is_null());
    let table: DetailCsvOptions = serde_json::from_value(json!({
        "section":"usual","metric":"amount","window":4,"options":options
    }))
    .unwrap();
    let path = dir.path().join("usual-missing-amount.csv");
    store
        .reference_detail_csv(revision, &scope, &q, None, &table, &path)
        .unwrap();
    let data = std::fs::read_to_string(path).unwrap();
    assert!(data.contains("В некоторых строках сумма не указана."));
    assert!(
        data.lines()
            .any(|line| line == r#""ЯРКАЯ услуга";"";"84";"";"";"Недостаточно данных""#),
        "{data}"
    );
}

#[test]
fn contributions_with_incomplete_coverage_keep_observed_rows_across_pages_and_csv() {
    let (dir, store, revision, scope) = fixture();
    let q = ChangeQuery {
        from: "2024-01-02".into(),
        to: "2024-01-03".into(),
        ..query()
    };
    let before = RangeQuery {
        from: "2024-01-01".into(),
        to: "2024-01-01".into(),
    };
    let first = store
        .advanced_composition_at_page(
            CompositionQuery {
                revision,
                scope: &scope,
                selection: &q,
                grouping: None,
                before: &before,
                mode: "contributions",
                metric: "amount",
            },
            12,
            0,
        )
        .unwrap();
    let last = store
        .advanced_composition_at_page(
            CompositionQuery {
                revision,
                scope: &scope,
                selection: &q,
                grouping: None,
                before: &before,
                mode: "contributions",
                metric: "amount",
            },
            12,
            1,
        )
        .unwrap();
    assert_eq!(first["currentComplete"], false);
    assert_eq!(first["total_rows"], 73);
    assert_eq!(first["rows"].as_array().unwrap().len(), 50);
    assert_eq!(first["check"]["delta"], 730.);
    assert_eq!(first["check"]["reconciled"], true);
    let row = last["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "ЯРКАЯ услуга")
        .unwrap();
    assert_eq!(
        (row["base"].as_f64(), row["current"].as_f64()),
        (Some(84.), Some(94.))
    );
    assert_eq!(row["delta"], 10.);
    assert!((row["percent"].as_f64().unwrap() - 1000. / 84.).abs() < 1e-9);
    assert!((row["contribution"].as_f64().unwrap() - 1000. / 730.).abs() < 1e-9);
    let table: DetailCsvOptions = serde_json::from_value(json!({
        "section":"contributions","metric":"amount","before":before
    }))
    .unwrap();
    let path = dir.path().join("observed-contributions.csv");
    store
        .reference_detail_csv(revision, &scope, &q, None, &table, &path)
        .unwrap();
    let csv = std::fs::read_to_string(path).unwrap();
    let notice = csv.find("Показаны доступные значения.").unwrap();
    let header = csv.find(r#""Услуга / группа";"Значение раньше""#).unwrap();
    assert!(notice < header, "{csv}");
    assert!(
        csv.lines()
            .any(|line| line.starts_with(r#""ЯРКАЯ услуга";"84";"94";"10";"11,904761"#)),
        "{csv}"
    );
}

#[test]
fn amount_contributions_keep_available_comparisons_when_a_different_work_lacks_a_sum() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().join("store")).unwrap();
    let row = |work, amount| json!({"organization":"A","work":work,"count":1,"amount":amount});
    let report = |day, rows| json!({"id":day,"type":"day","start":day,"end":day,"organizations":["A"],"rows":rows});
    store
        .save(json!({"reports":[
        report("2024-02-01",vec![row("Known",Some(10)),row("Unknown",Some(8))]),
        report("2024-02-03",vec![row("Known",Some(30)),row("Unknown",None)])
    ],"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}}))
        .unwrap();
    let current_revision = store.revision().unwrap();
    for day in ["2024-02-01", "2024-02-03"] {
        store.analysis_index_report(day, current_revision).unwrap();
    }
    store.analysis_index_settings(current_revision).unwrap();
    let scope = AnalysisScope {
        report_type: "day".into(),
        organizations: store
            .analysis_filter_create(current_revision, "organizations")
            .unwrap(),
        names: None,
    };
    store
        .analysis_filter_append(current_revision, &scope.organizations, &["A".into()])
        .unwrap();
    store
        .analysis_filter_seal(current_revision, &scope.organizations)
        .unwrap();
    let mut q = ChangeQuery {
        from: "2024-02-03".into(),
        to: "2024-02-04".into(),
        ..query()
    };
    let before = RangeQuery {
        from: "2024-02-01".into(),
        to: "2024-02-02".into(),
    };
    let page = store
        .advanced_composition_at_page(
            CompositionQuery {
                revision: current_revision,
                scope: &scope,
                selection: &q,
                grouping: None,
                before: &before,
                mode: "contributions",
                metric: "amount",
            },
            12,
            0,
        )
        .unwrap();
    let rows = page["rows"].as_array().unwrap();
    assert_eq!(rows[0]["delta"], 20.);
    assert_eq!(rows[0]["percent"], 200.);
    assert_eq!(rows[0]["contribution"], 100.);
    assert!(rows[1]["current"].is_null() && rows[1]["delta"].is_null());
    let table = serde_json::from_value(
        json!({"section":"contributions","metric":"amount","before":before}),
    )
    .unwrap();
    let path = dir.path().join("filtered-contributions.csv");
    store
        .reference_detail_csv(current_revision, &scope, &q, None, &table, &path)
        .unwrap();
    let csv = std::fs::read_to_string(path).unwrap();
    assert!(
        csv.contains(r#""Known";"10";"30";"20";"200";"100""#),
        "{csv}"
    );
    assert!(csv.contains(r#""Unknown";"8";"";"";"";"""#), "{csv}");
    q.from = "2024-02-04".into();
    let page = store
        .advanced_composition_at_page(
            CompositionQuery {
                revision: current_revision,
                scope: &scope,
                selection: &q,
                grouping: None,
                before: &before,
                mode: "contributions",
                metric: "amount",
            },
            12,
            0,
        )
        .unwrap();
    assert!(page["rows"][0]["current"].is_null() && page["rows"][0]["delta"].is_null());
}

#[test]
fn unavailable_interval_preserves_only_the_complete_sides_values_on_screen_and_in_csv() {
    let (dir, store, r, scope) = fixture();
    let mut selection = query();
    selection.from = "2024-03-01".into();
    selection.to = selection.from.clone();
    let before = RangeQuery {
        from: "2024-01-01".into(),
        to: "2024-01-01".into(),
    };
    let cmp = ComparisonQuery {
        before: before.clone(),
        after: RangeQuery {
            from: selection.from.clone(),
            to: selection.to.clone(),
        },
        percent: 0.,
        min_amount: 0.,
        min_count: 0.,
    };
    let page = store
        .analysis_comparison_page(r, &scope, &cmp, None, None, 50)
        .unwrap();
    let first = page.iter().find(|x| x.name == "Работа 00").unwrap();
    assert!(first.amount.is_none());
    let available = first.available.as_ref().unwrap();
    assert_eq!(available.amount, Some(-10.));
    assert_eq!(available.count, Some(-1.));
    assert_eq!(available.average, None);
    let zero = page.iter().find(|x| x.name == "Работа 01").unwrap();
    let available = zero.available.as_ref().unwrap();
    assert_eq!(
        (available.amount, available.count, available.average),
        (Some(0.), Some(1.), Some(0.))
    );
    for (metric, negative, zero) in [
        ("amount", Some("-10"), "0"),
        ("count", Some("-1"), "1"),
        ("average", None, "0"),
    ] {
        let table: DetailCsvOptions = serde_json::from_value(json!({
            "section":"comparison","metric":metric,"before":before,
        }))
        .unwrap();
        let path = dir.path().join(format!("partial-{metric}.csv"));
        store
            .reference_detail_csv(r, &scope, &selection, None, &table, &path)
            .unwrap();
        let data = std::fs::read_to_string(path).unwrap();
        assert!(
            data.contains(r#""Работа / группа";"Значение раньше""#),
            "{data}"
        );
        let negative = negative.map(|n| format!(r#""Работа 00";"{n}""#));
        assert_eq!(
            data.lines()
                .find(|line| line.starts_with(r#""Работа 00";"#)),
            negative.as_deref(),
            "{data}"
        );
        assert!(
            data.lines()
                .any(|line| line == format!(r#""Работа 01";"{zero}""#)),
            "{data}"
        );
        assert!(!data.contains("Разница"), "{data}");
    }
}

#[test]
fn imported_detail_csv_labels_the_inclusive_end_of_each_source_period() {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().join("periods")).unwrap();
    let sources = [
        (
            "week",
            "2026-11-04",
            "2026-11-10",
            "2026-11-11",
            "2026-11-17",
        ),
        (
            "month",
            "2024-02-01",
            "2024-02-29",
            "2025-02-01",
            "2025-02-28",
        ),
    ];
    let mut reports = Vec::new();
    for (kind, previous, previous_end, current, current_end) in sources {
        for (start, end, amount) in [(previous, previous_end, 10), (current, current_end, 20)] {
            reports.push(
                json!({"id":start,"type":kind,"start":start,"end":end,"organizations":["A"],
                "rows":[{"organization":"A","work":"Work","count":1,"amount":amount}]}),
            );
        }
    }
    store.save(json!({"reports":reports,"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}})).unwrap();
    let rev = store.revision().unwrap();
    for (_, previous, _, current, _) in sources {
        for id in [previous, current] {
            store.analysis_index_report(id, rev).unwrap();
        }
    }
    store.analysis_index_settings(rev).unwrap();
    let orgs = store.analysis_filter_create(rev, "organizations").unwrap();
    store
        .analysis_filter_append(rev, &orgs, &["A".into()])
        .unwrap();
    store.analysis_filter_seal(rev, &orgs).unwrap();
    for (kind, previous, previous_end, current, current_end) in sources {
        let scope = AnalysisScope {
            report_type: kind.into(),
            organizations: orgs.clone(),
            names: None,
        };
        let mut q = query();
        q.from = current.into();
        q.to = current.into();
        let table: DetailCsvOptions =
            serde_json::from_value(json!({"section":"contributions","metric":"amount",
            "before":{"from":previous,"to":previous}}))
            .unwrap();
        let file = dir.path().join(format!("{kind}.csv"));
        store
            .reference_detail_csv(rev, &scope, &q, None, &table, &file)
            .unwrap();
        let csv = std::fs::read_to_string(file).unwrap();
        assert!(
            csv.contains(&format!(
                r#""Анализируемый период";"{current}";"{current_end}""#
            )),
            "{csv}"
        );
        assert!(
            csv.contains(&format!(
                r#""Базовый период";"{previous}";"{previous_end}""#
            )),
            "{csv}"
        );
    }
}

#[test]
fn department_work_pages_and_detail_csvs_keep_group_and_work_namesakes_separate() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::new(dir.path().join("store")).unwrap();
    let report = |day: &str, factor: f64| {
        let mut rows = Vec::new();
        for (org, group, work) in [("A", 100., 40.), ("B", 200., 60.)] {
            for (name, amount) in [("Сварка", group), ("Я", work)] {
                rows.push(json!({"organization":org,"work":name,"amount":amount*factor,"count":1}));
            }
        }
        // The matching pair straddles the 50-row page boundary.
        for i in 0..49 {
            rows.push(json!({"organization":"A","work":format!("А{i:02}"),"amount":0,"count":0}));
        }
        json!({"id":day,"type":"day","start":day,"end":day,"organizations":["A","B"],"rows":rows})
    };
    let first = "2025-03-01";
    let second = "2025-03-02";
    store.save(json!({"reports":[report(first,0.5),report(second,1.)],
        "settings":{"orgNames":["A","B","C","D"],"groups":[{"id":"g","name":"Я","works":["Сварка"]}],"catalog":[]}})).unwrap();
    let revision = store.revision().unwrap();
    for day in [first, second] {
        store.analysis_index_report(day, revision).unwrap();
    }
    store.analysis_index_settings(revision).unwrap();
    let make_scope = |names: &[&str]| {
        let orgs = store
            .analysis_filter_create(revision, "organizations")
            .unwrap();
        let items: Vec<_> = names.iter().map(|name| (*name).to_owned()).collect();
        store
            .analysis_filter_append(revision, &orgs, &items)
            .unwrap();
        store.analysis_filter_seal(revision, &orgs).unwrap();
        AnalysisScope {
            report_type: "day".into(),
            organizations: orgs,
            names: None,
        }
    };
    let scope = make_scope(&["B", "A", "C"]);
    let range = RangeQuery {
        from: second.into(),
        to: second.into(),
    };
    let mut q = query();
    q.from = second.into();
    q.to = second.into();
    for (index, label, key, b, a) in [
        (0, "Я (группа)", "group:g", 200., 100.),
        (1, "Я (работа)", "work:Я", 60., 40.),
    ] {
        let page = store
            .organization_work_window(revision, &scope, &range, index, 50)
            .unwrap();
        assert_eq!(page.total_rows, 51);
        let item = page.rows.last().unwrap();
        assert_eq!(item.entry.name, label);
        assert_eq!(item.entry.key, key);
        let cells: Vec<_> = item
            .rows
            .iter()
            .map(|org| (org.org.as_str(), org.total.amount))
            .collect();
        assert_eq!(cells, vec![("B", Some(b)), ("A", Some(a)), ("C", None)]);
    }
    assert!(store
        .organization_work_window(revision, &scope, &range, 2, 50)
        .is_err());
    let orgs = ["A".into(), "B".into(), "C".into()];
    let names = ["Я".into(), "А00".into()];
    let keys = ["group:g".into(), "work:А00".into()];
    let revision_scope = store
        .with_temporary_analysis_scope(revision, "day", &orgs, &names, |analysis, scope| {
            analysis.organization_work_window(revision, scope, &range, 0, 50, Some(&keys))
        })
        .unwrap();
    assert_eq!(revision_scope.total_rows, 2);
    for (index, item) in revision_scope.rows.iter().enumerate() {
        let single = store
            .with_temporary_analysis_scope(
                revision,
                "day",
                &orgs,
                &names[index..=index],
                |analysis, scope| {
                    analysis.analysis_organization_page(revision, scope, &range, None, 50)
                },
            )
            .unwrap();
        assert_eq!(item.entry.key, keys[index]);
        assert_eq!(
            json!(item.rows),
            json!(single),
            "batched values changed for {}",
            item.entry.key
        );
    }
    let invalid =
        store.with_temporary_analysis_scope(revision, "day", &orgs, &names, |analysis, scope| {
            analysis.organization_work_window(
                revision,
                scope,
                &range,
                0,
                50,
                Some(&["work:unexpected".into()]),
            )
        });
    assert!(matches!(invalid, Err(AnalysisReadError::InvalidFilter)));

    let spec =
        serde_json::from_value(json!({"section":"organizations","metric":"amount","baseOrg":"B"}))
            .unwrap();
    let path = dir.path().join("organization.csv");
    store
        .reference_detail_csv(revision, &scope, &q, None, &spec, &path)
        .unwrap();
    let csv = std::fs::read_to_string(path).unwrap();
    for expected in [
        r#""Я (группа)";"200";"100";"-100";"-50";"";"";"""#,
        r#""Я (работа)";"60";"40";"-20";"-33,333333333333"#,
    ] {
        assert!(csv.contains(expected), "{csv}");
    }
    let partial = ChangeQuery {
        to: "2025-03-05".into(),
        ..q.clone()
    };
    let path = dir.path().join("partial-organization.csv");
    store
        .reference_detail_csv(revision, &scope, &partial, None, &spec, &path)
        .unwrap();
    let csv = std::fs::read_to_string(path).unwrap();
    assert!(
        csv.contains(r#""Итого по выбранным работам";"260";"140";"-120";"-46,153846153846"#),
        "{csv}"
    );
    assert!(
        csv.contains(r#""Я (группа)";"200";"100";"-100";"-50";"";"";"""#),
        "{csv}"
    );
    let structure = serde_json::from_value(json!({
        "section":"structure","metric":"amount","before":{"from":first,"to":first},"limit":10
    }))
    .unwrap();
    let path = dir.path().join("partial-structure.csv");
    store
        .reference_detail_csv(revision, &scope, &partial, None, &structure, &path)
        .unwrap();
    let csv = std::fs::read_to_string(path).unwrap();
    assert!(
        csv.contains(r#""Я (группа)";"150";"300";"75";"75";"75";"0""#),
        "{csv}"
    );
    assert!(
        csv.contains(r#""Я";"50";"100";"25";"25";"100";"0""#),
        "{csv}"
    );
    assert!(
        csv.contains("Доли рассчитаны от доступного итога."),
        "{csv}"
    );
    let covered = make_scope(&["A", "B"]);
    for section in [
        "comparison",
        "contributions",
        "structure",
        "usual",
        "regularity",
    ] {
        let mut options = json!({"section":section,"metric":"amount"});
        if matches!(section, "usual" | "regularity") {
            options["window"] = json!(4);
            options["options"] = json!({"search":"","status":"all"});
        } else {
            options["before"] = json!({"from":first,"to":first});
            if section == "structure" {
                options["limit"] = json!(10);
            }
        }
        let spec = serde_json::from_value(options).unwrap();
        let path = dir.path().join(format!("{section}.csv"));
        store
            .reference_detail_csv(revision, &covered, &q, None, &spec, &path)
            .unwrap();
        let csv = std::fs::read_to_string(path).unwrap();
        assert_eq!(
            csv.lines()
                .filter(|r| r.starts_with(r#""Я (группа)";"#))
                .count(),
            1,
            "{section}: {csv}"
        );
        assert_eq!(
            csv.lines().filter(|r| r.starts_with(r#""Я";"#)).count(),
            1,
            "{section}: {csv}"
        );
    }
}

fn partial_personal_ranges(
    before: &[crate::storage::report_parts::PartRow<'_>],
    after: &[crate::storage::report_parts::PartRow<'_>],
) -> (tempfile::TempDir, Storage, i64, RangeQuery, ChangeQuery) {
    use crate::storage::report_parts::{self, DayPart, PartChange};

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
        .query_row("SELECT id FROM report_data_sources WHERE slot=1", [], |r| {
            r.get(0)
        })
        .unwrap();
    for (day, rows, file) in [("2024-01-01", before, 1), ("2024-01-02", after, 2)] {
        let organizations: Vec<_> = rows
            .iter()
            .map(|row| row.organization)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let revision = crate::storage::read_model::revision(&conn).unwrap();
        let part = DayPart {
            day,
            source_id: &source,
            file_sha256: [file; 32],
            organizations: &organizations,
            rows,
        };
        assert_eq!(
            report_parts::apply_day_part(&mut conn, revision, &part, false).unwrap(),
            PartChange::Published
        );
    }
    drop(conn);
    let store = Storage::new_personal(dir.path().into()).unwrap();
    let revision = store.revision().unwrap();
    let before = RangeQuery {
        from: "2024-01-01".into(),
        to: "2024-01-01".into(),
    };
    (dir, store, revision, before, query())
}

#[test]
fn work_leaders_preserve_a_known_baseline_amount_without_quantity() {
    use crate::storage::report_parts::PartRow;
    let before_row = PartRow {
        organization: "A",
        work: "Existing",
        count: None,
        amount: Some(100.),
    };
    let after_row = PartRow {
        count: Some(10.),
        amount: Some(110.),
        ..before_row
    };
    let (_dir, store, revision, before, q) = partial_personal_ranges(&[before_row], &[after_row]);
    let comparison = crate::storage::ComparisonQuery {
        before,
        after: RangeQuery {
            from: q.from,
            to: q.to,
        },
        percent: 0.,
        min_count: 0.,
        min_amount: 0.,
    };
    let dashboard = store
        .with_analysis_work_selection(
            revision,
            "day",
            &["A".into()],
            &[],
            &[],
            |analysis, scope| {
                analysis.analysis_comparison_dashboard(revision, scope, &comparison, true)
            },
        )
        .unwrap();
    let leader = &dashboard.amount_leaders.up[0];
    assert_eq!(
        (leader.delta, leader.percent, leader.is_new),
        (10., Some(10.), false)
    );
    assert!(dashboard.count_leaders.up.is_empty());
}

#[test]
fn partial_quantity_structure_and_contributions_use_their_own_denominators() {
    use crate::storage::report_parts::PartRow;
    let known = PartRow {
        organization: "A",
        work: "Known",
        count: Some(2.),
        amount: Some(100.),
    };
    let unknown = PartRow {
        work: "MissingCount",
        count: Some(7.),
        amount: Some(200.),
        ..known
    };
    let (dir, store, revision, before, q) = partial_personal_ranges(
        &[known, unknown],
        &[
            PartRow {
                count: Some(5.),
                ..known
            },
            PartRow {
                count: None,
                ..unknown
            },
        ],
    );
    for (section, column, expected) in [
        ("structure", "share", r#""Known";"2";"5";"22,222222"#),
        (
            "contributions",
            "contribution",
            r#""Known";"2";"5";"3";"150";"100""#,
        ),
    ] {
        let spec = serde_json::from_value(
            json!({"section":section,"metric":"count","before":before,"limit":12}),
        )
        .unwrap();
        let path = dir.path().join(format!("{section}.csv"));
        let page = store
            .with_analysis_work_selection(
                revision,
                "day",
                &["A".into()],
                &[],
                &[],
                |analysis, scope| -> Result<_, String> {
                    let page = analysis.advanced_composition_limit(
                        CompositionQuery {
                            revision,
                            scope,
                            selection: &q,
                            grouping: None,
                            before: &before,
                            mode: section,
                            metric: "count",
                        },
                        None,
                        12,
                    )?;
                    analysis.reference_detail_csv(revision, scope, &q, None, &spec, &path)?;
                    Ok(page)
                },
            )
            .unwrap();
        let row = page["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == "Known")
            .unwrap();
        assert_eq!(row[column], 100.);
        let csv = std::fs::read_to_string(path).unwrap();
        let line = csv
            .lines()
            .find(|line| line.starts_with(r#""Known";"#))
            .unwrap();
        assert!(line.starts_with(expected), "{line}");
        if section == "structure" {
            assert!(line.contains(r#";"100";"100";"#), "{line}");
        }
    }
}

#[test]
fn contributions_preserve_disjoint_organizations_without_comparing_them() {
    use crate::storage::report_parts::PartRow;
    let south = PartRow {
        organization: "B",
        work: "South",
        count: Some(3.),
        amount: Some(30.),
    };
    let north = PartRow {
        organization: "A",
        work: "North",
        count: Some(5.),
        amount: Some(50.),
    };
    let (dir, store, revision, before, q) = partial_personal_ranges(&[south], &[north]);
    let spec =
        serde_json::from_value(json!({"section":"contributions","metric":"count","before":before}))
            .unwrap();
    let path = dir.path().join("coverage.csv");
    let page = store
        .with_analysis_work_selection(
            revision,
            "day",
            &["A".into(), "B".into()],
            &[],
            &[],
            |analysis, scope| -> Result<_, String> {
                let page = analysis.advanced_composition_at_page(
                    CompositionQuery {
                        revision,
                        scope,
                        selection: &q,
                        grouping: None,
                        before: &before,
                        mode: "contributions",
                        metric: "count",
                    },
                    12,
                    0,
                )?;
                analysis.reference_detail_csv(revision, scope, &q, None, &spec, &path)?;
                Ok(page)
            },
        )
        .unwrap();
    assert!(page.get("check").is_none(), "{page}");
    let rows = page["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let north = rows.iter().find(|r| r["name"] == "North").unwrap();
    let south = rows.iter().find(|r| r["name"] == "South").unwrap();
    assert!(north["base"].is_null() && south["current"].is_null());
    assert_eq!(
        (south["base"].as_f64(), north["current"].as_f64()),
        (Some(3.), Some(5.))
    );
    assert!(rows
        .iter()
        .all(|r| r["delta"].is_null() && r["contribution"].is_null()));
    let csv = std::fs::read_to_string(path).unwrap();
    assert!(
        csv.lines().any(|l| l == r#""North";"";"5";"";"";"""#),
        "{csv}"
    );
    assert!(
        csv.lines().any(|l| l == r#""South";"3";"";"";"";"""#),
        "{csv}"
    );
}
