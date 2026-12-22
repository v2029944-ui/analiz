use super::*;
use crate::storage::DailyRead;

#[test]
fn daily_changes_use_source_for_both_ranges_and_all_ranked_candidates() {
    use crate::storage::{AnalysisReadControl, AnalysisReadError, DailyChangesRequest, RangeQuery};

    let (_root, _folder, runtime, workspace) = daily_analysis_fixture();
    let token = Some(workspace.workspace_token.as_str());
    let range = |from: &str, to: &str| RangeQuery {
        from: from.into(),
        to: to.into(),
    };
    runtime
        .execute_cached_read(token, None, |store| {
            let revision = store.revision()?;
            let conn = store.connect()?;
            let source = |slot| {
                conn.query_row(
                    "SELECT id FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |r| r.get::<_, String>(0),
                )
                .unwrap()
            };
            let (first, second) = (source(1), source(2));
            let mut request: DailyChangesRequest = serde_json::from_value(json!({
                "scope":{"revision":revision,"data":{},"organizations":["Север"],
                    "base":{"from":"2024-01-01","to":"2024-01-07"},
                    "current":{"from":"2024-01-22","to":"2024-01-22"}},
                "metric":"amount","percent":0,"min_count":0,"min_amount":0,
                "kind":"significant","search":"Работа","sort":"delta","page":0
            }))
            .unwrap();
            for (id, before, after) in [
                (None, 190., Some(20.)),
                (Some(first.clone()), 130., Some(20.)),
                (Some(second.clone()), 60., None),
                (None, 190., Some(20.)),
            ] {
                request.scope.data.source_id = id;
                let page = store.analysis_daily_changes(&request, None)?;
                assert_eq!(page.total, 1);
                assert_eq!(page.significant, i64::from(after.is_some()));
                assert_eq!(page.partial_fallback, after.is_none());
                assert_eq!(page.counts.down, i64::from(after.is_some()));
                assert_eq!(page.counts.gone, 0);
                let work = &page.rows[0];
                assert_eq!(
                    (work.before, work.after, work.delta),
                    (Some(before), after, after.map(|v| v - before))
                );
                assert_eq!(
                    page.leader.as_ref().and_then(|row| row.before),
                    after.map(|_| before)
                );
            }

            request.scope.base = range(DAY, DAY);
            request.scope.current = range("2024-01-23", "2024-01-23");
            request.scope.data.source_id = Some(first.clone());
            request.kind = "all".into();
            let unknown = store.analysis_daily_changes(&request, None)?;
            assert_eq!(
                (unknown.rows[0].before, unknown.rows[0].after),
                (Some(130.), None)
            );
            assert_eq!(unknown.counts.gone, 0);

            request.scope.organizations = vec!["Юг".into()];
            request.scope.current = range("2024-01-22", "2024-01-22");
            let zero = store.analysis_daily_changes(&request, None)?;
            assert_eq!(
                (zero.rows[0].before, zero.rows[0].after, zero.rows[0].delta),
                (None, Some(0.), None)
            );

            request.scope.organizations = vec!["Север".into()];
            request.scope.base = range("2024-01-24", "2024-01-24");
            request.scope.current = range("2024-01-25", "2024-01-25");
            request.kind = "up".into();
            request.search = "Монтаж".into();
            let page = store.analysis_daily_changes(&request, None)?;
            assert_eq!((page.total, page.counts.up, page.rows.len()), (53, 53, 50));
            assert_eq!(
                (page.rows[0].name.as_str(), page.rows[1].name.as_str()),
                ("Монтаж, шт", "Монтаж, м")
            );
            assert_eq!(page.leader.unwrap().delta, Some(53.));
            assert_eq!(page.rows[0].delta, Some(53.));
            assert_eq!(page.rows[1].delta, Some(52.));
            request.page = 1;
            let rest = store.analysis_daily_changes(&request, None)?;
            assert_eq!(rest.rows.len(), 3);
            assert_eq!(rest.rows.last().unwrap().delta, Some(1.));
            request.sort = "name".into();
            request.page = 0;
            let by_name = store.analysis_daily_changes(&request, None)?;
            assert_ne!(by_name.rows[0].name, page.rows[0].name);
            request.scope.data.source_id = Some(second);
            let other_source = store.analysis_daily_changes(&request, None)?;
            assert_eq!((other_source.total, other_source.counts.up), (0, 0));
            assert!(other_source.leader.is_none());

            let control = AnalysisReadControl::default();
            control.cancel();
            assert_eq!(
                store
                    .analysis_daily_changes(&request, Some(&control))
                    .unwrap_err(),
                AnalysisReadError::Cancelled
            );
            request.scope.revision -= 1;
            assert_eq!(
                store.analysis_daily_changes(&request, None).unwrap_err(),
                AnalysisReadError::StaleRevision
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn daily_summary_csv_uses_display_order_and_distinguishes_missing_from_zero() {
    use crate::storage::{AnalysisReadControl, AnalysisReadError, DailyChangesRequest};

    let (root, folder, runtime, workspace) = daily_analysis_fixture();
    let exports = directory_at(root.path(), "summary-exports");
    runtime
        .execute_cached_read(Some(&workspace.workspace_token), None, |store| {
            let head = read_head(&folder)?;
            let revision = store.revision()?;
            let conn = store.connect()?;
            let source = |slot| {
                conn.query_row(
                    "SELECT id FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |row| row.get::<_, String>(0),
                )
                .unwrap()
            };
            let mut request: DailyChangesRequest = serde_json::from_value(json!({
                "scope":{"revision":revision,"data":{},"organizations":["Юг","Север"],
                    "base":{"from":"2023-12-31","to":"2023-12-31"},
                    "current":{"from":DAY,"to":DAY}},
                "metric":"amount","percent":0,"min_count":0,"min_amount":0,
                "kind":"all","search":"","sort":"delta","page":0
            }))
            .unwrap();

            for (name, id, amount) in [
                ("Общий итог", None, 190),
                ("Подрядчик", Some(source(1)), 130),
                ("Бригада", Some(source(2)), 60),
            ] {
                request.scope.data.source_id = id;
                let path = exports.join(format!("{amount}.csv"));
                store.analysis_daily_summary_csv(&request, &path, None)?;
                let csv = fs::read_to_string(&path).unwrap();
                assert!(csv.contains(&format!(r#""Данные";"{name}""#)));
                assert!(csv.contains(&format!(r#""Ревизия";"{revision}""#)));
                assert!(csv.contains(&format!(r#""Сводка доступных данных";"{DAY}";"{DAY}""#)));
                assert!(csv.contains(r#""База сравнения";"2023-12-31";"2023-12-31""#));
                assert!(csv.contains(&format!(r#""Итого";"{amount}";"#)));
                let south = csv
                    .lines()
                    .position(|line| line.starts_with(r#""Юг";"#))
                    .unwrap();
                let north = csv
                    .lines()
                    .position(|line| line.starts_with(r#""Север";"#))
                    .unwrap();
                assert!(south < north);
                assert!(!csv.contains("9000"));
            }

            request.scope.current = serde_json::from_value(json!({
                "from":"2024-01-22","to":"2024-01-22"
            }))
            .unwrap();
            request.scope.data.source_id = Some(source(1));
            let target = exports.join("zero.csv");
            store.analysis_daily_summary_csv(&request, &target, None)?;
            let csv = fs::read_to_string(&target).unwrap();
            assert!(csv.contains(r#""Юг";"0";"1";"0";"0";"полные периоды""#));
            assert!(csv.contains(
                r#""Север";"20";"5";"100";"10";"частичные данные, есть строки без суммы""#
            ));

            request.scope.data.source_id = Some(source(2));
            let missing = exports.join("missing.csv");
            store.analysis_daily_summary_csv(&request, &missing, None)?;
            let csv = fs::read_to_string(&missing).unwrap();
            assert!(csv.contains(r#""Юг";"";"";"";"";"нет данных""#));

            let original = fs::read(&target).unwrap();
            let control = AnalysisReadControl::default();
            control.cancel();
            let stopped = exports.join("cancelled.csv");
            assert_eq!(
                store
                    .analysis_daily_summary_csv(&request, &stopped, Some(&control))
                    .unwrap_err(),
                AnalysisReadError::Cancelled
            );
            assert_eq!(
                store
                    .analysis_daily_summary_csv(&request, &target, Some(&control))
                    .unwrap_err(),
                AnalysisReadError::Cancelled
            );
            assert_eq!(fs::read(&target).unwrap(), original);
            assert!(!stopped.exists());
            request.scope.revision -= 1;
            let stale = exports.join("stale.csv");
            assert_eq!(
                store
                    .analysis_daily_summary_csv(&request, &stale, None)
                    .unwrap_err(),
                AnalysisReadError::StaleRevision
            );
            assert!(!stale.exists());
            assert_eq!(fs::read_dir(&exports).unwrap().count(), 5);
            assert_eq!(read_head(&folder)?, head);
            Ok(())
        })
        .unwrap();
}

#[test]
fn daily_changes_csv_matches_the_source_sort_and_filters_and_checks_publication() {
    use crate::storage::{
        csv_export::{csv_record, Cell},
        AnalysisReadControl, AnalysisReadError, DailyChangesRequest, RangeQuery,
    };

    let (root, folder, runtime, workspace) = daily_analysis_fixture();
    let exports = directory_at(root.path(), "exports");
    let token = Some(workspace.workspace_token.as_str());
    let range = |from: &str, to: &str| RangeQuery {
        from: from.into(),
        to: to.into(),
    };
    runtime
        .execute_cached_read(token, None, |store| {
            let head = read_head(&folder)?.unwrap();
            let revision = store.revision()?;
            let conn = store.connect()?;
            let source = |slot| {
                conn.query_row(
                    "SELECT id FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |r| r.get::<_, String>(0),
                )
                .unwrap()
            };
            let (first, second) = (source(1), source(2));
            let mut request: DailyChangesRequest = serde_json::from_value(json!({
                "scope":{"revision":revision,"data":{},"organizations":["Север"],
                    "base":{"from":"2024-01-01","to":"2024-01-07"},
                    "current":{"from":"2024-01-22","to":"2024-01-22"}},
                "metric":"amount","percent":0,"min_count":0,"min_amount":0,
                "kind":"significant","search":"Работа","sort":"delta","page":0
            }))
            .unwrap();
            for (name, id, before, after) in [
                ("Общий итог", None, "190", "20"),
                ("Подрядчик", Some(first.clone()), "130", "20"),
                ("Бригада", Some(second), "60", ""),
            ] {
                request.scope.data.source_id = id;
                let destination = exports.join(format!("{before}.csv"));
                store.analysis_daily_changes_csv(&request, &destination, None)?;
                let csv = fs::read_to_string(&destination).unwrap();
                assert!(csv.contains(&format!("\"Данные\";\"{name}\"")));
                assert!(csv.contains(&format!("\"Работа\";\"Север\";\"{before}\";\"{after}\"")));
                assert!(csv.contains(r#""База сравнения";"2024-01-01";"2024-01-07""#));
                assert!(csv.contains(r#""Анализируемый период";"2024-01-22";"2024-01-22""#));
                assert!(!csv.contains("9000"));
                if name == "Бригада" {
                    assert!(csv.contains(r#""Работа";"Север";"60";"";"";"""#));
                }
                if name == "Подрядчик" {
                    assert!(csv.contains(r#""Сумма / количество";"65";"10";"-55";"#));
                }
            }

            request.scope.data.source_id = Some(first);
            request.scope.base = range(DAY, DAY);
            request.scope.current = range("2024-01-23", "2024-01-23");
            request.kind = "all".into();
            let partial = exports.join("partial.csv");
            store.analysis_daily_changes_csv(&request, &partial, None)?;
            let csv = fs::read_to_string(partial).unwrap();
            assert!(csv.contains(r#""Сумма / количество";"65";"8";"";"""#));
            assert!(csv.contains(r#""Работа";"Север";"130";"";"";"""#));
            assert!(!csv.contains("Распил"));

            request.scope.organizations = vec!["Юг".into()];
            request.scope.current = range("2024-01-22", "2024-01-22");
            let zero = exports.join("zero.csv");
            store.analysis_daily_changes_csv(&request, &zero, None)?;
            let csv = fs::read_to_string(zero).unwrap();
            assert!(csv.contains(r#""Работа";"Юг";"";"0";"";"""#));
            assert!(!csv.contains(r#""Работа";"Север""#));

            request.scope.organizations.push("Север".into());
            let changed_sample = exports.join("changed-sample.csv");
            store.analysis_daily_changes_csv(&request, &changed_sample, None)?;
            let csv = fs::read_to_string(changed_sample).unwrap();
            let average = csv
                .lines()
                .find(|line| line.starts_with(r#""Сумма / количество";"65";"#))
                .unwrap();
            assert!(average.ends_with(r#";"";"""#));

            request.scope.organizations = vec!["Север".into()];
            request.scope.base = range("2024-01-24", "2024-01-24");
            request.scope.current = range("2024-01-25", "2024-01-25");
            request.kind = "up".into();
            request.search = "Монтаж".into();
            request.sort = "percent".into();
            let mut expected = Vec::new();
            for page in [0, 1] {
                request.page = page;
                for row in store.analysis_daily_changes(&request, None)?.rows {
                    csv_record(
                        &mut expected,
                        &[
                            Cell::Text(&row.name),
                            Cell::Text(&row.org),
                            Cell::Number(row.before),
                            Cell::Number(row.after),
                            Cell::Number(row.delta),
                            Cell::Number(row.percent),
                        ],
                    )?;
                }
            }
            let sorted = exports.join("sorted.csv");
            store.analysis_daily_changes_csv(&request, &sorted, None)?;
            let csv = fs::read_to_string(&sorted).unwrap();
            let (_, table) = csv
                .split_once(
                    "\"Работа\";\"Подразделение\";\"Было\";\"Стало\";\"Изменение\";\"%\"\r\n",
                )
                .unwrap();
            assert_eq!(table.as_bytes(), expected);
            assert_eq!(table.lines().count(), 53);
            assert!(table.starts_with(r#""Монтаж, шт""#));
            assert!(table.contains(r#""Монтаж, м""#));
            let print_control = AnalysisReadControl::default();
            let mut printed = Vec::new();
            let comparable =
                store.analysis_daily_changes_print(&request, &print_control, |batch| {
                    for row in batch {
                        csv_record(
                            &mut printed,
                            &[
                                Cell::Text(&row.name),
                                Cell::Text(&row.org),
                                Cell::Number(row.before),
                                Cell::Number(row.after),
                                Cell::Number(row.delta),
                                Cell::Number(row.percent),
                            ],
                        )?;
                    }
                    Ok(())
                })?;
            assert_eq!(comparable, ["Север"]);
            assert_eq!(printed, expected);
            print_control.cancel();
            assert_eq!(
                store
                    .analysis_daily_changes_print(&request, &print_control, |_| panic!(
                        "cancelled print sent rows"
                    ))
                    .unwrap_err(),
                AnalysisReadError::Cancelled
            );

            let bytes = fs::read(&sorted).unwrap();
            assert_eq!(&bytes[..3], b"\xef\xbb\xbf");
            assert!(store
                .analysis_daily_changes_csv(&request, &sorted, None)
                .unwrap_err()
                .to_string()
                .contains("already exists"));
            assert_eq!(fs::read(&sorted).unwrap(), bytes);

            let control = AnalysisReadControl::default();
            control.cancel();
            let stopped = exports.join("cancelled.csv");
            assert_eq!(
                store
                    .analysis_daily_changes_csv(&request, &stopped, Some(&control))
                    .unwrap_err(),
                AnalysisReadError::Cancelled
            );
            assert!(!stopped.exists());
            request.scope.revision -= 1;
            let stale = exports.join("stale.csv");
            assert_eq!(
                store
                    .analysis_daily_changes_csv(&request, &stale, None)
                    .unwrap_err(),
                AnalysisReadError::StaleRevision
            );
            assert_eq!(
                store
                    .analysis_daily_changes_print(
                        &request,
                        &AnalysisReadControl::default(),
                        |_| panic!("stale print sent rows")
                    )
                    .unwrap_err(),
                AnalysisReadError::StaleRevision
            );
            assert!(!stale.exists());
            assert_eq!(fs::read_dir(&exports).unwrap().count(), 7);
            assert_eq!(store.revision()?, revision);
            assert_eq!(read_head(&folder)?, Some(head));
            Ok(())
        })
        .unwrap();
}

#[test]
fn daily_source_filter_context_keeps_bounds_calendar_and_selection_on_the_same_checkout() {
    use crate::storage::{
        AnalysisReadControl, AnalysisReadError, DailyFilterContextRequest,
        DailySourceRollupRequest, RangeQuery,
    };

    let (_root, folder, runtime, previous) = daily_analysis_fixture();
    assert!(previous.daily_source_filters);
    let previous_sources = runtime
        .parts_import_sources(&previous.workspace_token)
        .unwrap();
    let (first, second) = (
        previous_sources[0].id.clone(),
        previous_sources[1].id.clone(),
    );
    let label = format!(
        "Северное подразделение — {}",
        "Длинное имя ".repeat(55).trim()
    );
    let shared = runtime
        .rename_parts_source(
            &previous.workspace_token,
            previous.generation.unwrap(),
            &first,
            &label,
        )
        .unwrap();
    assert!(shared.daily_source_filters);
    assert_ne!(shared.workspace_token, previous.workspace_token);
    assert_eq!(
        runtime
            .execute_cached_read(Some(&previous.workspace_token), None, |_| Ok(()))
            .unwrap_err(),
        AnalysisReadError::WorkspaceChanged
    );
    let token = Some(shared.workspace_token.as_str());
    let range = |from: &str, to: &str| RangeQuery {
        from: from.into(),
        to: to.into(),
    };

    runtime
        .execute(token, Access::CachedIndex, |store| {
            let revision = store.revision()?;
            for report_type in ["day", "week"] {
                store.index_unified_startup_page(
                    revision,
                    report_type.into(),
                    None,
                    20,
                    &crate::storage::ManagementJob::new(),
                )?;
            }
            store.analysis_index_settings(revision)
        })
        .unwrap();

    runtime.execute_cached_read(token, None, |store| {
        let before = read_head(&folder)?.unwrap();
        let revision = store.revision()?;
        let conn = store.connect()?;
        let persisted = || conn.query_row(
            "SELECT (SELECT count(*) FROM reports), (SELECT count(*) FROM daily_report_parts),
                    (SELECT sum(amount) FROM daily_report_part_rows)", [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, f64>(2)?)),
        );
        let facts = persisted()?;
        let mut request: DailyFilterContextRequest = serde_json::from_value(json!({
            "scope":{"revision":revision,"data":{},"organizations":["Север","Юг"],
                "range":{"from":"2024-01-22","to":"2024-01-23"}},
            "search":"","page_index":0,"limit":1,
            "selected_keys":["work:Распил","group:g","work:Только недельная"]
        })).unwrap();

        let bounds = |r: &DailyFilterContextRequest, control: Option<&AnalysisReadControl>| {
            store.analysis_daily_bounds(&crate::storage::DailyBoundsRequest {
                revision: r.scope.revision,
                data: r.scope.data.clone(),
                organizations: r.scope.organizations.clone(),
            }, control)
        };
        let verify = |r: &DailyFilterContextRequest, full: &crate::storage::DailyFilterContext| {
            let basic = bounds(r, None).unwrap();
            assert_eq!(basic.revision, full.revision);
            assert_eq!(basic.data, full.data);
            assert_eq!(basic.first_day, full.first_day);
            assert_eq!(basic.last_day, full.last_day);
            assert_eq!(serde_json::to_value(&basic.sources).unwrap(), serde_json::to_value(&full.sources).unwrap());
        };
        let combined = store.analysis_daily_filter_context(&request, None)?;
        verify(&request, &combined);
        assert_eq!(combined.revision, revision);
        assert_eq!(combined.data, request.scope.data);
        assert_eq!(combined.sources[0].id, first);
        assert_eq!(combined.sources[0].name, label);
        assert_eq!((combined.first_day.as_deref(), combined.last_day.as_deref()),
            (Some("2023-12-31"), Some("2024-01-25")));
        assert_eq!((combined.days[0].covered_organizations, combined.days[0].missing_organizations), (2, 0));
        assert_eq!((combined.days[1].covered_organizations, combined.days[1].missing_organizations), (1, 1));
        assert_eq!(combined.organizations[1].name, "Юг");
        assert_eq!(combined.organizations[1].covered_days, 1);

        request.scope.data.source_id = Some(first.clone());
        let only_first = store.analysis_daily_filter_context(&request, None)?;
        verify(&request, &only_first);
        assert_eq!(only_first.first_day.as_deref(), Some(DAY));
        assert!(only_first.selected.iter().any(|row| row.key == "work:Распил" && row.available));
        assert!(only_first.selected.iter().any(|row| row.key == "group:g" && row.available));
        assert_eq!(only_first.selected.len(), 2);
        assert!(only_first.candidate_count > 1);
        request.page_index = 1;
        let next = store.analysis_daily_filter_context(&request, None)?;
        assert_ne!(only_first.candidates[0].key, next.candidates[0].key);
        request.page_index = 0;
        request.search = "Распил".into();
        let search = store.analysis_daily_filter_context(&request, None)?;
        assert_eq!(search.candidates[0].key, "work:Распил");

        request.scope.data.source_id = Some(second.clone());
        let only_second = store.analysis_daily_filter_context(&request, None)?;
        verify(&request, &only_second);
        assert_eq!((only_second.first_day.as_deref(), only_second.last_day.as_deref()), (Some(DAY), Some(DAY)));
        assert!(only_second.days.iter().all(|day| day.covered_organizations == 0 && day.missing_organizations == 2));
        assert!(only_second.organizations.iter().all(|org| org.covered_days == 0));
        assert!(only_second.candidates.is_empty());
        assert_eq!(only_second.selected.len(), 2);
        assert_eq!(only_second.selected[0].key, "work:Распил");
        assert!(only_second.selected.iter().all(|selection| !selection.available));
        assert_eq!(only_second.data.source_id, Some(second.clone()));

        request.search.clear();
        request.scope.range = range("2023-12-31", "2023-12-31");
        let unassigned_second = store.analysis_daily_filter_context(&request, None)?;
        assert_eq!(unassigned_second.days[0].covered_organizations, 0);
        request.scope.data.source_id = Some(first.clone());
        let unassigned_first = store.analysis_daily_filter_context(&request, None)?;
        assert_eq!(unassigned_first.days[0].covered_organizations, 0);
        request.scope.data.source_id = None;
        let unassigned_total = store.analysis_daily_filter_context(&request, None)?;
        verify(&request, &unassigned_total);
        assert_eq!(unassigned_total.days[0].covered_organizations, 1);
        request.scope.range = range("2024-01-08", "2024-01-14");
        request.scope.data.source_id = None;
        let week_only = store.analysis_daily_filter_context(&request, None)?;
        verify(&request, &week_only);
        assert!(week_only.days.iter().all(|day| day.covered_organizations == 0));
        assert_eq!(week_only.candidate_count, 0);
        assert!(store.unified_calendar(revision, 2024)?.days.iter().any(|day|
            day["date"] == "2024-01-08" && day["week_reports"] == 1));
        let stored_week: i64 = conn.query_row(
            "SELECT json_extract(CAST(json AS TEXT),'$.rows[0].amount') FROM reports WHERE id='week-without-days'",
            [], |row| row.get(0),
        )?;
        assert_eq!(stored_week, 9000);

        for (id, amount) in [(None, 190.), (Some(first.clone()), 130.), (Some(second), 60.)] {
            request.scope.data.source_id = id;
            request.scope.range = range("2024-01-01", "2024-01-14");
            let rollup = DailySourceRollupRequest {
                scope: crate::storage::DailyFilterScope {
                    revision, data: request.scope.data.clone(), organizations: vec!["Север".into()],
                    range: range("2024-01-01", "2024-01-14"),
                },
                grouping: "week".into(), after: None, limit: 60,
            };
            let points = store.analysis_daily_source_rollup(&rollup, (&[], &[]), None)?.points;
            assert_eq!(points[0].available_total.amount, Some(amount));
            assert_eq!((points[1].available_reports, points[1].available_total.amount), (0, None));
        }

        // A covered report can have no rows of the preserved selected work.
        request.scope.data.source_id = only_second.data.source_id;
        let rollup = DailySourceRollupRequest {
            scope: crate::storage::DailyFilterScope {
                revision, data: request.scope.data.clone(), organizations: vec!["Север".into()],
                range: range(DAY, DAY),
            },
            grouping: "day".into(), after: None, limit: 60,
        };
        let points = store.analysis_daily_source_rollup(&rollup, (&["Распил".into()], &[]), None)?.points;
        assert_eq!(points[0].total.amount, Some(0.));
        assert_eq!(points[0].available_reports, 1);

        let control = AnalysisReadControl::default();
        control.cancel();
        assert_eq!(bounds(&request, Some(&control)).unwrap_err(), AnalysisReadError::Cancelled);
        assert_eq!(store.analysis_daily_filter_context(&request, Some(&control)).unwrap_err(),
            AnalysisReadError::Cancelled);
        request.scope.revision -= 1;
        assert_eq!(bounds(&request, None).unwrap_err(), AnalysisReadError::StaleRevision);
        assert_eq!(store.analysis_daily_filter_context(&request, None).unwrap_err(), AnalysisReadError::StaleRevision);
        assert_eq!(read_head(&folder)?, Some(before));
        assert_eq!(store.revision()?, revision);
        assert_eq!(persisted()?, facts);
        Ok(())
    }).unwrap();
}

#[test]
fn daily_source_capability_keeps_personal_and_shared_v4_on_the_legacy_daily_reader() {
    use crate::storage::{DailyFilterContextRequest, RangeQuery};

    let (root, folder, before) = fixture();
    let runtime = Runtime::new(root.path().join("legacy-reader")).unwrap();
    let personal = runtime.status().unwrap();
    runtime
        .execute(Some(&personal.workspace_token), Access::Write, |store| {
            store.save(json!({
                "settings":{"orgNames":["Север","Юг","Запад","Восток"],"groups":[],"catalog":[]},
                "reports":[{"id":"legacy-day","type":"day","start":"2024-01-05","end":"2024-01-05",
                    "rows":[{"organization":"Север","work":"Работа","count":1,"amount":80}]}]
            }))
        })
        .unwrap();

    for (expected_mode, expected_amount) in [("personal", 80.), ("shared", 50.)] {
        let workspace = if expected_mode == "personal" {
            runtime.status().unwrap()
        } else {
            connect_runtime(&runtime, &folder)
        };
        assert_eq!(workspace.mode, expected_mode);
        assert!(workspace.available);
        assert!(!workspace.report_parts);
        assert!(!workspace.daily_source_filters);
        assert_eq!(
            serde_json::to_value(&workspace).unwrap()["daily_source_filters"],
            false
        );
        let token = Some(workspace.workspace_token.as_str());
        runtime
            .execute(token, Access::CachedIndex, |store| {
                let revision = store.revision()?;
                store.analysis_index_report_for_startup("legacy-day", revision)?;
                store.analysis_index_settings(revision)
            })
            .unwrap();
        runtime
            .execute_cached_read(token, None, |store| {
                let revision = store.revision()?;
                let conn = store.connect()?;
                assert_eq!(
                    conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
                    4
                );
                let bounds = store.unified_period_options(revision, "day", None, None, 1, None)?;
                assert_eq!(bounds.max.as_deref(), Some("2024-01-05"));
                let range = RangeQuery {
                    from: "2024-01-05".into(),
                    to: "2024-01-05".into(),
                };
                let rollup = store.with_temporary_analysis_scope(
                    revision,
                    "day",
                    &["Север".into()],
                    &[],
                    |analysis, scope| {
                        analysis.analysis_daily_rollup(revision, scope, &range, "day", None, 1)
                    },
                )?;
                assert_eq!(rollup.points[0].total.amount, Some(expected_amount));
                let request: DailyFilterContextRequest = serde_json::from_value(json!({
                    "scope":{"revision":revision,"data":{},"organizations":["Север"],"range":range},
                    "search":"","page_index":0,"limit":1,"selected_keys":[]
                }))
                .unwrap();
                assert!(store
                    .analysis_daily_filter_context(&request, None)
                    .unwrap_err()
                    .to_string()
                    .contains("после активации"));
                Ok(())
            })
            .unwrap();
    }
    assert_eq!(read_head(&folder).unwrap(), Some(before));
}

#[test]
fn daily_source_adjacent_changes_share_scope_with_csv_and_keep_missing_pairs() {
    use crate::storage::{
        AnalysisReadControl, AnalysisReadError, ChangeQuery, DailyDataScope, RangeQuery,
        UnifiedChangeOptions,
    };
    let (root, folder, runtime, workspace) = daily_analysis_fixture_with_parts(|conn| {
        for (day, slot, amount, marker) in [
            ("2024-01-07", 1, 140., 15),
            ("2024-01-07", 2, 70., 16),
            ("2024-01-08", 1, 150., 17),
        ] {
            let id: String = conn
                .query_row(
                    "SELECT id FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |row| row.get(0),
                )
                .map_err(err)?;
            let work = [PartRow {
                organization: "Север",
                work: "Работа",
                count: Some(2.),
                amount: Some(amount),
            }];
            let mut rows = work.to_vec();
            if marker == 17 {
                rows.push(PartRow {
                    organization: "Север",
                    work: "Новая в неполной неделе",
                    count: Some(1.),
                    amount: Some(1.),
                });
            }
            apply_day_part(
                conn,
                read_model::revision(conn)?,
                &DayPart {
                    day,
                    source_id: &id,
                    file_sha256: [marker; 32],
                    organizations: &["Север"],
                    rows: &rows,
                },
                false,
            )?;
        }
        let id: String = conn
            .query_row(
                "SELECT id FROM report_data_sources WHERE slot=1",
                [],
                |row| row.get(0),
            )
            .map_err(err)?;
        for (day, other_amount, marker) in [("2024-01-26", 40., 18), ("2024-01-27", 0., 19)] {
            apply_day_part(
                conn,
                read_model::revision(conn)?,
                &DayPart {
                    day,
                    source_id: &id,
                    file_sha256: [marker; 32],
                    organizations: &["Север"],
                    rows: &[
                        PartRow {
                            organization: "Север",
                            work: "Работа",
                            count: Some(2.),
                            amount: Some(20.),
                        },
                        PartRow {
                            organization: "Север",
                            work: "Работа",
                            count: Some(3.),
                            amount: None,
                        },
                        PartRow {
                            organization: "Север",
                            work: "Объём",
                            count: Some(5.),
                            amount: Some(other_amount),
                        },
                    ],
                },
                false,
            )?;
        }
        Ok(())
    });
    let token = Some(workspace.workspace_token.as_str());
    let directory = directory_at(root.path(), "adjacent-csv");
    runtime.execute_cached_read(token, None, |store| {
        let original_head = read_head(&folder)?.unwrap();
        let revision = store.revision()?;
        let conn = store.connect()?;
        let source = |slot| conn.query_row(
            "SELECT id FROM report_data_sources WHERE slot=?1", [slot], |r| r.get::<_, String>(0),
        ).unwrap();
        let (first, second) = (source(1), source(2));
        let selected_orgs = ["Север".into()];
        let group = ["Группа".into()];
        let opts = UnifiedChangeOptions {
            metrics: vec!["amount".into(), "average".into()], mode: "all".into(),
            search: "Группа".into(), direction: "all".into(), sort: "absolute-amount".into(),
        };
        let query = |method: &str, from: &str, to: &str| ChangeQuery {
            method: method.into(), from: from.into(), to: to.into(), percent:0., min_count:0., min_amount:0.,
        };
        let read = |data: &DailyDataScope, q: &ChangeQuery, grouping: &str, opts: &UnifiedChangeOptions,
                    names: &[String], after: Option<&str>, expected, control: Option<&AnalysisReadControl>| {
            let range = RangeQuery { from: q.from.clone(), to: q.to.clone() };
            store.with_daily_analysis_scope(DailyRead {
                    revision: expected,
                    data,
                    organizations: &selected_orgs,
                    ranges: &[&range],
                }, (names, &[]), control,
                |analysis, scope| analysis.unified_changes_page(expected, scope, q, Some(grouping), opts, after))
        };

        for (id, name, base, current) in [
            (None, "Общий итог", 190., 210.),
            (Some(first.clone()), "Подрядчик", 130., 140.),
            (Some(second.clone()), "Бригада", 60., 70.),
        ] {
            let data = DailyDataScope { source_id: id };
            let q = query("previous", "2024-01-07", "2024-01-07");
            let page = read(&data, &q, "day", &opts, &group, None, revision, None)?;
            assert_eq!((page.first_base.as_deref(), page.last_current.as_deref()), (Some(DAY), Some("2024-01-07")));
            assert_eq!(page.total_rows, 1);
            let row = &page.rows[0];
            assert_eq!((&*row.key, &*row.org), ("group:g", "Север"));
            let amount = row.amount.as_ref().unwrap();
            assert_eq!((amount.base, amount.current, amount.delta), (base, current, current - base));
            let destination = directory.join(format!("{base}.csv"));
            let range = RangeQuery { from: q.from.clone(), to: q.to.clone() };
            store.with_daily_analysis_scope(
                DailyRead {
                    revision,
                    data: &data,
                    organizations: &selected_orgs,
                    ranges: &[&range],
                }, (&group, &[]), None,
                |analysis, scope| analysis.unified_changes_csv(revision, scope, &q, Some("day"), &opts, &destination),
            )?;
            let csv = fs::read_to_string(destination).unwrap();
            assert!(csv.contains(&format!("\"Данные\";\"{name}\"")));
            assert!(csv.contains(&format!("\"group:g\";\"Группа\";\"group\";\"Север\";\"{DAY}\";\"2024-01-07\";\"existing\";\"{base}\";\"{current}\";")));
            assert!(!csv.contains("9000"));
        }

        let second = DailyDataScope { source_id: Some(second) };
        let consecutive = query("range", "2024-01-07", "2024-01-08");
        let missing = read(&second, &consecutive, "day", &opts, &group, None, revision, None)?;
        assert_eq!(missing.total_rows, 0);
        assert_eq!(missing.summary.totals.missing_pairs, 1);
        assert!(missing.summary.totals.count.is_none() && missing.summary.totals.amount.is_none());
        assert!(missing.missing_examples[0].missing_current && !missing.missing_examples[0].missing_base);

        let absent_csv = directory.join("absent.csv");
        let range = RangeQuery { from: consecutive.from.clone(), to: consecutive.to.clone() };
        store.with_daily_analysis_scope(DailyRead {
                revision,
                data: &second,
                organizations: &selected_orgs,
                ranges: &[&range],
            }, (&group, &[]), None,
            |analysis, scope| analysis.unified_changes_csv(
                revision, scope, &consecutive, Some("day"), &opts, &absent_csv,
            ))?;
        let csv = fs::read_to_string(absent_csv).unwrap();
        assert!(csv.contains("Пар без отчётов за один или оба периода: 1."));
        assert!(!csv.contains(r#""group:g";"Группа";"group";"Север""#));

        let first = DailyDataScope { source_id: Some(first) };
        let weekly = query("range", "2024-01-01", "2024-01-14");
        let all = UnifiedChangeOptions { search: String::new(), ..opts.clone() };
        let partial = read(&first, &weekly, "week", &all, &[], None, revision, None)?;
        assert_eq!(partial.summary.totals.partial_pairs, 1);
        assert!(partial.rows.iter().all(|row| row.name != "Новая в неполной неделе"));
        let amount = partial.rows[0].amount.as_ref().unwrap();
        assert_eq!((amount.base, amount.current), (270., 150.));

        let mixed = query("previous", "2024-01-27", "2024-01-27");
        let sequential = read(&first, &mixed, "day", &opts, &group, None, revision, None)?;
        let average = &sequential.rows[0].average;
        assert_eq!((average.base, average.current, average.delta), (Some(60. / 7.), Some(20. / 7.), None));
        let captured = serde_json::from_value(json!({
            "revision":revision,"data":first,"organizations":["Север"],
            "base":{"from":"2024-01-26","to":"2024-01-26"},
            "current":{"from":"2024-01-27","to":"2024-01-27"}
        })).unwrap();
        let comparison = store.analysis_daily_comparison_window(&captured, (&group, &[]), None, 0, 50, None)?;
        assert_eq!(json!(comparison.rows[0].average), json!(average));

        let many = query("previous", "2024-01-25", "2024-01-25");
        let page = read(&first, &many, "day", &all, &[], None, revision, None)?;
        assert_eq!((page.total_rows, page.rows.len()), (53, 50));
        let cursor = page.next.as_deref().unwrap();
        assert_eq!(read(&first, &many, "day", &all, &[], Some(cursor), revision, None)?.rows.len(), 3);
        assert!(matches!(
            read(&second, &many, "day", &all, &[], Some(cursor), revision, None),
            Err(error) if error.to_string().contains("another query")
        ));
        let control = AnalysisReadControl::default();
        control.cancel();
        assert!(matches!(read(&first, &many, "day", &all, &[], None, revision, Some(&control)),
            Err(AnalysisReadError::Cancelled)));
        assert!(matches!(read(&first, &many, "day", &all, &[], None, revision - 1, None),
            Err(AnalysisReadError::StaleRevision)));
        assert_eq!(read_head(&folder)?, Some(original_head));
        Ok(())
    }).unwrap();
}

#[test]
fn daily_source_comparison_organization_ranges_match_both_scoped_windows() {
    use crate::storage::{AnalysisReadError, DailySummaryRequest, RangeQuery};

    let (_root, _folder, runtime, workspace) = daily_analysis_fixture();
    runtime
        .execute_cached_read(Some(&workspace.workspace_token), None, |store| {
            let revision = store.revision()?;
            let conn = store.connect()?;
            let source = |slot| {
                conn.query_row(
                    "SELECT id FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |r| r.get::<_, String>(0),
                )
                .unwrap()
            };
            let (first, second) = (source(1), source(2));
            let mut request: DailySummaryRequest = serde_json::from_value(json!({
                "revision":revision,"data":{},"organizations":["Юг","Север"],
                "base":{"from":"2024-01-01","to":"2024-01-07"},
                "current":{"from":"2024-01-22","to":"2024-01-22"}
            }))
            .unwrap();
            let group = ["Группа".into()];
            for (id, amount, after_amount) in [
                (None, 190., Some(20.)),
                (Some(first.clone()), 130., Some(20.)),
                (Some(second), 60., None),
            ] {
                request.data.source_id = id;
                let comparison =
                    store.analysis_daily_comparison(&request, (&group, &[]), false, None)?;
                assert_eq!(
                    comparison.summary.before.available_total.amount,
                    Some(amount)
                );
                let ranges = &comparison.organization_ranges;
                assert_eq!(ranges.before.len(), 2);
                let north = &ranges.before[0];
                assert_eq!(north.org, "Север");
                assert_eq!(north.available_total.amount, Some(amount));
                assert_eq!(north.missing, 6);
                assert_eq!(north.total.amount, None);
                let current = &ranges.after[0];
                assert_eq!(current.available_total.amount, after_amount);
                let differences = current.differences.as_ref().unwrap();
                assert_eq!(differences.amount[0], after_amount.map(|new| new - amount));
                assert_eq!(differences.amount[1].is_some(), after_amount.is_some());
                assert_eq!(
                    current.available_total.partial_average_quantity,
                    after_amount.map(|_| 2.)
                );
                assert_eq!(
                    current.average_source_work.as_deref(),
                    after_amount.map(|_| "Работа")
                );
                assert_eq!(
                    ranges.after[1].available_total.amount,
                    after_amount.map(|_| 0.)
                );
                assert_eq!(ranges.after[1].missing, i64::from(after_amount.is_none()));
                assert!(
                    comparison.summary.average.delta.is_none(),
                    "observed organization samples differ or one side is missing"
                );
            }
            request.data.source_id = Some(first);
            request.current = RangeQuery {
                from: "2024-01-23".into(),
                to: "2024-01-23".into(),
            };
            request.organizations = vec!["Север".into()];
            let unmatched =
                store.analysis_daily_comparison(&request, (&group, &[]), false, None)?;
            assert_eq!(
                (
                    unmatched.summary.average.base,
                    unmatched.summary.average.current,
                    unmatched.summary.average.delta
                ),
                (Some(65.), Some(8.), None)
            );
            request.revision -= 1;
            assert_eq!(
                store
                    .analysis_daily_comparison(&request, (&group, &[]), false, None)
                    .unwrap_err(),
                AnalysisReadError::StaleRevision
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn daily_summary_csv_paired_averages_keep_source_scope_and_file_guards() {
    use crate::storage::{AnalysisReadControl, AnalysisReadError, DailyChangesRequest};

    let (root, _folder, runtime, workspace) = daily_analysis_fixture();
    let exports = directory_at(root.path(), "paired-exports");
    runtime
        .execute_cached_read(Some(&workspace.workspace_token), None, |store| {
            let revision = store.revision()?;
            let conn = store.connect()?;
            let mut request: DailyChangesRequest = serde_json::from_value(json!({
                "scope":{"revision":revision,"data":{},"organizations":["Юг","Север"],
                    "base":{"from":"2023-12-31","to":"2023-12-31"},
                    "current":{"from":DAY,"to":DAY}},
                "metric":"amount","percent":0,"min_count":0,"min_amount":0,
                "kind":"all","search":"","sort":"delta","page":0
            }))
            .unwrap();
            for (slot, amount) in [(0, 190), (1, 130), (2, 60)] {
                request.scope.data.source_id = if slot == 0 {
                    None
                } else {
                    Some(conn.query_row(
                        "SELECT id FROM report_data_sources WHERE slot=?1",
                        [slot],
                        |r| r.get(0),
                    )?)
                };
                let legacy = exports.join(format!("legacy-{slot}.csv"));
                let explicit = exports.join(format!("explicit-{slot}.csv"));
                store.analysis_daily_summary_csv(&request, &legacy, None)?;
                store.analysis_daily_summary_csv_with_averages(&request, &explicit, None, false)?;
                assert_eq!(fs::read(&legacy).unwrap(), fs::read(&explicit).unwrap());
                let path = exports.join(format!("paired-{slot}.csv"));
                store.analysis_daily_summary_csv_with_averages(&request, &path, None, true)?;
                let csv = fs::read_to_string(&path).unwrap();
                assert!(csv.starts_with('\u{feff}'));
                assert!(csv.contains("\"Известная сумма / всё количество\";\"\";"));
                assert!(csv.contains("\"Доля суммы, %\";\"Среднее по заполненным строкам\";"));
                assert!(csv.lines().last().unwrap().starts_with(&format!("\"Итого\";\"{amount}\";")));
                assert!(csv.find("\r\n\"Юг\";").unwrap() < csv.find("\r\n\"Север\";").unwrap());
                assert!(store
                    .analysis_daily_summary_csv_with_averages(&request, &path, None, true)
                    .is_err());
                assert_eq!(fs::read_to_string(path).unwrap(), csv);
            }
            let control = AnalysisReadControl::default();
            control.cancel();
            let path = exports.join("cancelled.csv");
            assert_eq!(
                store
                    .analysis_daily_summary_csv_with_averages(&request, &path, Some(&control), true)
                    .unwrap_err(),
                AnalysisReadError::Cancelled
            );
            assert!(!path.exists());
            request.scope.revision -= 1;
            assert_eq!(
                store
                    .analysis_daily_summary_csv_with_averages(&request, &path, None, true)
                    .unwrap_err(),
                AnalysisReadError::StaleRevision
            );
            assert_eq!(fs::read_dir(&exports).unwrap().count(), 9);
            Ok(())
        })
        .unwrap();
}
