use super::*;
use crate::storage::DailyRead;
use crate::storage::PatternQuery;

#[test]
fn saved_report_details_show_current_sources_and_preserve_missing_and_zero() {
    let (root, folder, runtime, workspace) = daily_analysis_fixture_with_parts(|conn| {
        for (slot, amount) in [(1, None), (2, Some(0.))] {
            let source_id: String = conn
                .query_row(
                    "SELECT id FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |row| row.get(0),
                )
                .map_err(err)?;
            apply_day_part(
                conn,
                read_model::revision(conn)?,
                &DayPart {
                    day: "2024-01-26",
                    source_id: &source_id,
                    file_sha256: [slot as u8 + 6; 32],
                    organizations: &["Север"],
                    rows: &[PartRow {
                        organization: "Север",
                        work: "Работа",
                        count: Some(1.),
                        amount,
                    }],
                },
                false,
            )?;
        }
        Ok(())
    });
    let token = Some(workspace.workspace_token.as_str());
    let sources = runtime
        .parts_import_sources(&workspace.workspace_token)
        .unwrap();
    let head = read_head(&folder).unwrap().unwrap();
    let (id, revision) = runtime
        .execute_cached_read(token, None, |store| {
            let conn = store.connect()?;
            let revision = store.revision()?;
            let id = |day: &str| -> Result<String, String> {
                conn.query_row(
                    "SELECT report_id FROM composed_report_days WHERE day=?1",
                    [day],
                    |row| row.get(0),
                )
                .map_err(err)
            };
            let combined_id = id(DAY)?;
            let details =
                store.management_report_rows_details(revision, &combined_id, 0, 50, None)?;
            assert_eq!(
                details
                    .page
                    .rows
                    .iter()
                    .filter_map(|row| row.amount)
                    .sum::<f64>(),
                190.
            );
            assert_eq!(details.source_breakdown.len(), 2);
            for (entry, (source, total)) in details
                .source_breakdown
                .iter()
                .zip(sources.iter().zip([130., 60.]))
            {
                assert_eq!((&entry.source_id, &entry.name), (&source.id, &source.name));
                assert_eq!(
                    (
                        entry.present,
                        entry.organizations,
                        entry.rows,
                        entry.rows_without_amount,
                        entry.known_amount
                    ),
                    (true, 1, 1, 0, Some(total))
                );
            }
            let partial_id = id("2024-01-22")?;
            let partial =
                store.management_report_rows_details(revision, &partial_id, 0, 1, None)?;
            let first = &partial.source_breakdown[0];
            assert_eq!(
                (
                    first.present,
                    first.organizations,
                    first.rows,
                    first.rows_without_amount,
                    first.known_amount
                ),
                (true, 2, 3, 1, Some(20.))
            );
            let missing = &partial.source_breakdown[1];
            assert_eq!(missing.name, "Бригада");
            assert_eq!(
                (
                    missing.present,
                    missing.organizations,
                    missing.rows,
                    missing.rows_without_amount,
                    missing.known_amount
                ),
                (false, 0, 0, 0, None)
            );
            assert!(store
                .management_report_rows_details(revision, &partial_id, 1, 1, None)?
                .source_breakdown
                .is_empty());
            let zero_or_unknown =
                store.management_report_rows_details(revision, &id("2024-01-26")?, 0, 50, None)?;
            let unknown = &zero_or_unknown.source_breakdown[0];
            assert_eq!(
                (
                    unknown.present,
                    unknown.rows_without_amount,
                    unknown.known_amount
                ),
                (true, 1, None)
            );
            let zero = &zero_or_unknown.source_breakdown[1];
            assert_eq!(
                (zero.present, zero.rows_without_amount, zero.known_amount),
                (true, 0, Some(0.))
            );
            let legacy =
                store.management_report_rows_details(revision, "legacy-day", 0, 50, None)?;
            let json = serde_json::to_value(legacy).unwrap();
            assert_eq!(json["total_rows"], 1);
            assert_eq!(json["rows"][0]["amount"], 50.);
            assert!(json.get("source_breakdown").is_none());
            assert!(store
                .management_report_rows_details(revision - 1, &combined_id, 0, 50, None)
                .is_err());
            assert!(store
                .management_report_rows_details(revision, "unknown", 0, 50, None)
                .is_err());
            assert_eq!(read_head(&folder)?, Some(head));
            Ok((combined_id, revision))
        })
        .unwrap();

    let renamed = runtime
        .rename_parts_source(
            &workspace.workspace_token,
            workspace.generation.unwrap(),
            &sources[1].id,
            "Вечерняя смена",
        )
        .unwrap();
    assert_eq!(renamed.generation, Some(head.number + 1));
    drop(runtime);
    let restarted = Runtime::new(root.path().join("reader")).unwrap();
    let workspace = connect_runtime(&restarted, &folder);
    let token = Some(workspace.workspace_token.as_str());
    restarted
        .execute_cached_read(token, None, |store| {
            let current_revision = store.revision()?;
            assert!(current_revision > revision);
            let details =
                store.management_report_rows_details(current_revision, &id, 0, 50, None)?;
            assert_eq!(
                details
                    .page
                    .rows
                    .iter()
                    .filter_map(|row| row.amount)
                    .sum::<f64>(),
                190.
            );
            assert_eq!(details.source_breakdown[0].name, sources[0].name);
            assert_eq!(details.source_breakdown[0].known_amount, Some(130.));
            assert_eq!(details.source_breakdown[1].source_id, sources[1].id);
            assert_eq!(details.source_breakdown[1].name, "Вечерняя смена");
            assert_eq!(details.source_breakdown[1].known_amount, Some(60.));
            assert_eq!(read_head(&folder)?.unwrap().number, head.number + 1);
            Ok(())
        })
        .unwrap();
}

#[test]
fn daily_source_summary_uses_one_revision_and_keeps_part_coverage_separate() {
    use crate::storage::{AnalysisReadControl, AnalysisReadError, DailySummaryRequest};

    let (_root, folder, runtime, workspace) = daily_analysis_fixture();
    let token = Some(workspace.workspace_token.as_str());
    runtime
        .execute_cached_read(token, None, |store| {
            let before = read_head(&folder)?.unwrap();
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
            let first = source(1);
            let second = source(2);
            let mut request: DailySummaryRequest = serde_json::from_value(json!({
                "revision":revision,"data":{"source_id":null},"organizations":["Север"],
                "base":{"from":DAY,"to":DAY},"current":{"from":"2024-01-22","to":"2024-01-22"}
            }))
            .unwrap();

            // Alternate source IDs and return to the aggregate on the same snapshot connection.
            for (source_id, baseline, rows, present) in [
                (None, 190., 2, true),
                (Some(first.clone()), 130., 1, true),
                (Some(second.clone()), 60., 1, false),
                (None, 190., 2, true),
            ] {
                request.data.source_id = source_id;
                let summary = store.analysis_daily_summary(&request, &[], &[], None)?;
                assert_eq!(summary.revision, revision);
                assert_eq!(summary.data, request.data);
                assert_eq!(summary.base.total.amount, Some(baseline));
                assert_eq!(summary.base.available_reports, 1);
                assert_eq!(summary.base.report_rows, rows);
                assert_eq!(summary.current.available_reports, i64::from(present));
                if present {
                    assert_eq!(summary.current.total.count, Some(5.));
                    assert!(summary.current.amount_missing_rows);
                    assert_eq!(summary.current.total.amount, None);
                    assert_eq!(summary.current.available_total.amount, Some(20.));
                    assert_eq!(summary.current.available_total.average, Some(10.));
                    assert_eq!(
                        summary.current.available_total.partial_average_quantity,
                        Some(2.)
                    );
                } else {
                    assert_eq!(summary.current.single_missing.unwrap().start, "2024-01-22");
                    assert_eq!(summary.current.available_total.count, None);
                    assert_eq!(summary.current.available_total.amount, None);
                }
                let mut week_span = request.clone();
                week_span.base = crate::storage::RangeQuery {
                    from: "2024-01-01".into(),
                    to: "2024-01-07".into(),
                };
                let week_summary = store.analysis_daily_summary(&week_span, &[], &[], None)?;
                assert_eq!(week_summary.base.periods, 7);
                assert_eq!(week_summary.base.missing, 6);
                assert_eq!(week_summary.base.available_total.amount, Some(baseline));
            }

            // Identical requests can reuse preparation. Work/group predicates still
            // apply to the selected source rows, not to coverage.
            request.data.source_id = Some(first.clone());
            let group = ["Группа".into()];
            assert_eq!(
                store
                    .analysis_daily_summary(&request, &group, &[], None)?
                    .base
                    .total
                    .amount,
                Some(130.)
            );
            let hits = json!(store.analysis_cache_diagnostics())["snapshot"]["hits"]
                .as_u64()
                .unwrap();
            assert_eq!(
                store
                    .analysis_daily_summary(&request, &group, &[], None)?
                    .base
                    .total
                    .amount,
                Some(130.)
            );
            assert_eq!(
                json!(store.analysis_cache_diagnostics())["snapshot"]["hits"]
                    .as_u64()
                    .unwrap(),
                hits + 1
            );
            let excluded =
                store.analysis_daily_summary(&request, &[], &["group:g".into()], None)?;
            assert_eq!(excluded.base.available_reports, 1);
            assert_eq!(excluded.base.report_rows, 0);

            request.organizations = vec!["Юг".into()];
            let zero = store.analysis_daily_summary(&request, &[], &[], None)?;
            assert_eq!(zero.current.total.amount, Some(0.));
            assert_eq!(zero.current.available_total.average, Some(0.));
            assert!(!zero.current.amount_missing_rows);
            assert_eq!(zero.base.available_total.amount, None);

            request.organizations = vec!["Север".into()];
            request.base =
                serde_json::from_value(json!({"from":"2023-12-31","to":"2023-12-31"})).unwrap();
            request.current =
                serde_json::from_value(json!({"from":"2024-01-08","to":"2024-01-14"})).unwrap();
            let source_only = store.analysis_daily_summary(&request, &[], &[], None)?;
            assert_eq!(source_only.base.available_reports, 0);
            request.data.source_id = None;
            let combined = store.analysis_daily_summary(&request, &[], &[], None)?;
            assert_eq!(combined.base.total.amount, Some(50.));
            assert_eq!(combined.current.periods, 7);
            assert_eq!(combined.current.missing, 7);
            assert_eq!(combined.current.available_total.amount, None);

            // Legacy IPC/range SQL can still read the actual week after source queries.
            let week = crate::storage::RangeQuery {
                from: "2024-01-01".into(),
                to: "2024-01-01".into(),
            };
            let legacy = store.with_temporary_analysis_scope(
                revision,
                "week",
                &request.organizations,
                &[],
                |analysis, scope| analysis.analysis_range_summary(revision, scope, &week),
            )?;
            assert_eq!(legacy.total.amount, Some(9000.));
            let reader = store.connect_analysis_snapshot(None)?;
            assert!(reader.is_readonly("main").unwrap());
            assert!(!reader
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_temp_schema WHERE name IN
              ('reports', 'analysis_orgs', 'report_rows', 'an_daily_rows', 'an_daily_source'))",
                    [],
                    |row| row.get::<_, bool>(0),
                )
                .unwrap());
            drop(reader);

            request.data.source_id = Some("Подрядчик".into());
            assert!(store
                .analysis_daily_summary(&request, &[], &[], None)
                .unwrap_err()
                .to_string()
                .contains("не найден"));
            request.data.source_id = Some(first);
            request.revision -= 1;
            assert_eq!(
                store
                    .analysis_daily_summary(&request, &[], &[], None)
                    .unwrap_err(),
                AnalysisReadError::StaleRevision
            );
            let control = AnalysisReadControl::default();
            control.cancel();
            assert_eq!(
                store
                    .analysis_daily_summary(&request, &[], &[], Some(&control))
                    .unwrap_err(),
                AnalysisReadError::Cancelled
            );
            assert_eq!(read_head(&folder)?, Some(before));
            assert_eq!(store.revision()?, revision);
            Ok(())
        })
        .unwrap();
}

#[test]
fn daily_structure_uses_only_the_selected_source_in_both_ranges() {
    use crate::storage::{DailySummaryRequest, RangeQuery};

    let (_root, folder, runtime, workspace) = daily_analysis_fixture_with_parts(|conn| {
        let id: String = conn
            .query_row(
                "SELECT id FROM report_data_sources WHERE slot=1",
                [],
                |row| row.get(0),
            )
            .map_err(err)?;
        for (day, marker, member, namesake) in [
            ("2024-01-26", 71, 5., None),
            ("2024-01-27", 72, 7., Some(3.)),
        ] {
            let rows = [
                PartRow {
                    organization: "Север",
                    work: "Работа",
                    count: Some(1.),
                    amount: Some(member),
                },
                PartRow {
                    organization: "Север",
                    work: "Группа",
                    count: Some(1.),
                    amount: namesake,
                },
            ];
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
        Ok(())
    });
    runtime
        .execute_cached_read(Some(&workspace.workspace_token), None, |store| {
            let head = read_head(&folder)?;
            let revision = store.revision()?;
            let conn = store.connect()?;
            let source = |slot| {
                conn.query_row(
                    "SELECT id, name FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
            };
            let (a, _) = source(1)?;
            let (b, name) = source(2)?;
            assert_eq!(name, "Бригада");
            let dates = |from: &str, to: &str| RangeQuery {
                from: from.into(),
                to: to.into(),
            };
            let mut request: DailySummaryRequest = serde_json::from_value(json!({
                "revision":revision,"data":{},"organizations":["Север"],
                "base":{"from":"2024-01-01","to":"2024-01-07"},"current":{"from":DAY,"to":DAY}
            }))
            .unwrap();
            let group = ["Группа".into()];
            for (source, amount) in [
                (None, 190.),
                (Some(a.clone()), 130.),
                (Some(b.clone()), 60.),
            ] {
                request.data.source_id = source;
                let page =
                    store.analysis_daily_structure(&request, (&group, &[]), "amount", 10, None)?;
                assert_eq!(page["total"], amount, "{page}");
                assert_eq!(page["rows"][0]["key"], "group:g");
                assert_eq!(page["rows"][0]["base"], amount, "{page}");
                assert_eq!(page["rows"][0]["share"], 100.);
            }
            request.current = dates("2024-01-22", "2024-01-22");
            let missing =
                store.analysis_daily_structure(&request, (&group, &[]), "amount", 10, None)?;
            assert_eq!(missing["rows"], json!([]), "{missing}");
            assert!(missing["total"].is_null());
            request.current = dates("2024-01-08", "2024-01-14");
            request.data.source_id = None;
            let weekly_only =
                store.analysis_daily_structure(&request, (&group, &[]), "amount", 10, None)?;
            assert_eq!(weekly_only["rows"], json!([]), "{weekly_only}");
            assert!(weekly_only["total"].is_null());

            request.data.source_id = Some(a);
            request.base = dates("2024-01-26", "2024-01-26");
            request.current = dates("2024-01-27", "2024-01-27");
            let namesake =
                store.analysis_daily_structure(&request, (&[], &[]), "amount", 10, None)?;
            assert_eq!(namesake["total"], 10.);
            let rows = namesake["rows"].as_array().unwrap();
            assert_eq!(rows.len(), 2, "{namesake}");
            assert_eq!(rows[0]["key"], "group:g");
            assert_eq!(rows[0]["base"], 5.);
            assert_eq!(rows[1]["key"], "work:Группа");
            assert!(rows[1]["base"].is_null(), "{namesake}");

            request.base = dates("2024-01-24", "2024-01-24");
            request.current = dates("2024-01-25", "2024-01-25");
            for limit in [10, 20] {
                let page =
                    store.analysis_daily_structure(&request, (&[], &[]), "count", limit, None)?;
                let rows = page["rows"].as_array().unwrap();
                assert_eq!(rows.len(), limit + 1, "{page}");
                assert_eq!(rows[limit]["other"], true);
                assert_eq!(rows[limit]["current"], (53 - limit) as f64);
                assert_eq!(page["total"], 53.);
                assert!(page["next"].is_null());
            }
            request.revision -= 1;
            assert!(store
                .analysis_daily_structure(&request, (&[], &[]), "count", 10, None)
                .is_err());
            assert_eq!(read_head(&folder)?, head);
            Ok(())
        })
        .unwrap();
}

#[test]
fn daily_deviations_share_source_history_current_and_coverage() {
    use crate::storage::{DailyDataScope, RangeQuery, UnifiedPatternOptions};

    let (_root, folder, runtime, workspace) = daily_analysis_fixture_with_parts(|conn| {
        for (slot, amount) in [(1, 50.), (2, 100.)] {
            let id: String = conn
                .query_row(
                    "SELECT id FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |row| row.get(0),
                )
                .map_err(err)?;
            for (day, marker) in [("2024-01-02", 80), ("2024-01-04", 82)] {
                apply_day_part(
                    conn,
                    read_model::revision(conn)?,
                    &DayPart {
                        day,
                        source_id: &id,
                        file_sha256: [marker + slot; 32],
                        organizations: &["Север"],
                        rows: &[PartRow {
                            organization: "Север",
                            work: "Работа",
                            count: Some(1.),
                            amount: Some(amount),
                        }],
                    },
                    false,
                )?;
            }
            if slot == 1 {
                apply_day_part(
                    conn,
                    read_model::revision(conn)?,
                    &DayPart {
                        day: "2024-01-07",
                        source_id: &id,
                        file_sha256: [85; 32],
                        organizations: &["Север"],
                        rows: &[
                            PartRow {
                                organization: "Север",
                                work: "Выемка, м",
                                count: Some(1.),
                                amount: Some(0.),
                            },
                            PartRow {
                                organization: "Север",
                                work: "Выемка, шт",
                                count: Some(1.),
                                amount: None,
                            },
                        ],
                    },
                    false,
                )?;
            }
        }
        Ok(())
    });

    let sources = runtime
        .parts_import_sources(&workspace.workspace_token)
        .unwrap();
    runtime
        .execute_cached_read(Some(&workspace.workspace_token), None, |store| {
            let head = read_head(&folder)?;
            let revision = store.revision()?;
            let options = UnifiedPatternOptions {
                range_window: true,
                baseline: None,
                search: String::new(),
                status: "all".into(),
            };
            let orgs = ["Север".into()];
            let read = |source: Option<usize>, from: &str, to: &str, grouping: &str, percent| {
                let range = RangeQuery {
                    from: from.into(),
                    to: to.into(),
                };
                let query = serde_json::from_value(json!({"method":"range","from":from,"to":to,
                "percent":percent,"min_count":0,"min_amount":0}))
                .unwrap();
                let data = DailyDataScope {
                    source_id: source.map(|index| sources[index].id.clone()),
                };
                store.with_daily_analysis_scope(
                    DailyRead {
                        revision,
                        data: &data,
                        organizations: &orgs,
                        ranges: &[&range],
                    },
                    (&[], &[]),
                    None,
                    |analysis, scope| {
                        Ok(analysis.unified_pattern_page_at_page(
                            PatternQuery {
                                revision,
                                scope,
                                selection: &query,
                                grouping: Some(grouping),
                                mode: "usual",
                                window: 4,
                            },
                            &options,
                            0,
                        )?)
                    },
                )
            };
            let a = read(Some(0), DAY, "2024-01-07", "day", 30.)?;
            let b = read(Some(1), DAY, "2024-01-07", "day", 30.)?;
            let combined = read(None, DAY, "2024-01-07", "day", 30.)?;
            for page in [&a, &b, &combined] {
                assert_eq!(
                    (page.baseline_from.as_str(), page.baseline_to.as_str()),
                    ("2023-12-29", "2024-01-05")
                );
                assert_eq!(
                    (page.current_from.as_str(), page.current_to.as_str()),
                    (DAY, "2024-01-07")
                );
                assert_eq!(page.rows[0]["kind"], "total");
                assert!(page.rows.iter().all(|r| r["name"] != "Только недельная"));
            }
            assert_eq!((a.used, b.used, combined.used), (2, 2, 3));
            assert!(a.current_complete && a.current_amount_incomplete);
            assert!(!b.current_complete && !b.current_amount_incomplete);
            assert_eq!(combined.rows[0]["amount"]["current"], 190.);
            assert_eq!(a.rows[0]["amount"]["current"], 130.);
            let partial_average = a.rows[0]["average"]["current"].as_f64().unwrap();
            assert!((partial_average - 130. / 3.).abs() < 1e-10);
            assert_eq!(a.rows[0]["amount"]["base"], 50.);
            assert_eq!(a.rows[0]["amount"]["status"], "high");
            assert_eq!(b.rows[0]["amount"]["current"], 60.);
            assert_eq!(b.rows[0]["amount"]["base"], 100.);
            assert_eq!(b.rows[0]["average"]["current"], 30.);
            assert_eq!(b.rows[0]["amount"]["status"], "low");
            let under_threshold = read(Some(1), DAY, "2024-01-07", "day", 50.)?;
            assert_eq!(under_threshold.rows[0]["amount"]["status"], "normal");
            assert_eq!(under_threshold.rows[0]["amount"]["delta"], -40.);

            let zero = a.rows.iter().find(|r| r["name"] == "Выемка, м").unwrap();
            let unknown = a.rows.iter().find(|r| r["name"] == "Выемка, шт").unwrap();
            assert_eq!(zero["amount"]["current"], 0.);
            assert!(unknown["amount"]["current"].is_null());
            assert_eq!(unknown["count"]["current"], 1.);
            let absent = read(Some(1), "2024-01-07", "2024-01-07", "day", 30.)?;
            assert!(absent.rows[0]["amount"]["current"].is_null());
            assert!(absent.rows[0]["count"]["current"].is_null());
            let weekly_only = read(Some(1), "2024-01-08", "2024-01-14", "week", 30.)?;
            assert!(weekly_only.rows[0]["amount"]["current"].is_null());
            assert_eq!(read_head(&folder)?, head);
            Ok(())
        })
        .unwrap();
}

#[test]
fn daily_frequency_uses_source_coverage_and_clips_both_calendar_boundaries() {
    use crate::storage::{DailyDataScope, RangeQuery, UnifiedPatternOptions};

    let (_root, folder, runtime, workspace) = daily_analysis_fixture_with_parts(|conn| {
        for (slot, days) in [
            (
                1,
                vec![
                    ("2024-01-04", 91, 1.),
                    ("2024-01-05", 92, 0.),
                    ("2024-01-07", 93, 0.),
                    ("2024-03-02", 94, 1.),
                ],
            ),
            (
                2,
                vec![
                    ("2024-01-04", 95, 0.),
                    ("2024-01-08", 96, 0.),
                    ("2024-02-28", 97, 0.),
                    ("2024-02-29", 98, 1.),
                    ("2024-03-01", 99, 0.),
                ],
            ),
        ] {
            let id: String = conn
                .query_row(
                    "SELECT id FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |row| row.get(0),
                )
                .map_err(err)?;
            for (day, marker, count) in days {
                let mut rows = vec![PartRow {
                    organization: "Север",
                    work: "Работа",
                    count: Some(count),
                    amount: Some(0.),
                }];
                if day == "2024-01-07" {
                    rows.extend([
                        PartRow {
                            organization: "Север",
                            work: "Выемка, м",
                            count: Some(0.),
                            amount: Some(0.),
                        },
                        PartRow {
                            organization: "Север",
                            work: "Выемка, шт",
                            count: Some(0.),
                            amount: None,
                        },
                    ]);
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
        }
        Ok(())
    });

    let sources = runtime
        .parts_import_sources(&workspace.workspace_token)
        .unwrap();
    runtime
        .execute_cached_read(Some(&workspace.workspace_token), None, |store| {
            let head = read_head(&folder)?;
            let revision = store.revision()?;
            let orgs = ["Север".into()];
            let group = ["Группа".into()];
            let range = |(from, to): (&str, &str)| RangeQuery {
                from: from.into(),
                to: to.into(),
            };
            let read = |source: Option<usize>, current, base, grouping, names: &[String]| {
                let (current, base) = (range(current), range(base));
                let query = serde_json::from_value(json!({"method":"range","from":current.from,
                "to":current.to,"percent":0,"min_count":0,"min_amount":0}))
                .unwrap();
                let options = UnifiedPatternOptions {
                    range_window: false,
                    baseline: Some(base.clone()),
                    search: String::new(),
                    status: "all".into(),
                };
                let data = DailyDataScope {
                    source_id: source.map(|index| sources[index].id.clone()),
                };
                store.with_daily_analysis_scope(
                    DailyRead {
                        revision,
                        data: &data,
                        organizations: &orgs,
                        ranges: &[&current, &base],
                    },
                    (names, &[]),
                    None,
                    |analysis, scope| {
                        Ok(analysis.unified_pattern_page_at_page(
                            PatternQuery {
                                revision,
                                scope,
                                selection: &query,
                                grouping: Some(grouping),
                                mode: "regularity",
                                window: 4,
                            },
                            &options,
                            0,
                        )?)
                    },
                )
            };
            let (current, base) = ((DAY, "2024-01-08"), ("2024-01-04", "2024-01-05"));
            for (source, current_days, base_days, base_frequency) in
                [(Some(0), 2, 2, 50.), (Some(1), 2, 1, 0.), (None, 3, 2, 50.)]
            {
                let page = read(source, current, base, "day", &group)?;
                assert_eq!(
                    (page.used, page.expected, page.previous_used),
                    (current_days, 3, base_days)
                );
                assert_eq!(page.current_complete, source.is_none());
                assert_eq!(page.rows.len(), 1);
                let row = &page.rows[0];
                assert_eq!(row["key"], "group:g");
                assert_eq!(row["hits"], 1);
                assert!(
                    (row["frequency"].as_f64().unwrap() - 100. / current_days as f64).abs() < 1e-10
                );
                assert_eq!(row["previousFrequency"], base_frequency);
            }
            let seventh = ("2024-01-07", "2024-01-07");
            let zero = read(Some(0), seventh, base, "day", &[])?;
            assert!(zero.current_complete);
            assert_eq!(
                zero.rows
                    .iter()
                    .find(|row| row["name"] == "Выемка, м")
                    .unwrap()["frequency"],
                0.
            );
            assert_eq!(
                zero.rows
                    .iter()
                    .find(|row| row["name"] == "Выемка, шт")
                    .unwrap()["frequency"],
                100.
            );
            let missing = read(Some(1), seventh, base, "day", &group)?;
            assert_eq!(missing.used, 0);
            assert!(missing.rows[0]["frequency"].is_null());

            let week = read(
                Some(1),
                ("2024-01-08", "2024-01-14"),
                ("2024-01-07", "2024-01-08"),
                "week",
                &group,
            )?;
            assert_eq!(
                (week.used, week.previous_used, week.current_complete),
                (1, 1, false)
            );
            assert_eq!(
                (week.baseline_from.as_str(), week.baseline_to.as_str()),
                ("2024-01-07", "2024-01-08")
            );
            assert_eq!(week.rows[0]["previousFrequency"], 0.);
            assert_eq!(week.rows[0]["frequency"], 0.);

            let march = ("2024-03-01", "2024-03-31");
            for (last, frequency) in [("2024-02-28", 0.), ("2024-02-29", 100.)] {
                let month = read(Some(1), march, ("2024-02-28", last), "month", &group)?;
                assert_eq!(
                    (month.used, month.previous_used, month.current_complete),
                    (1, 1, false)
                );
                assert_eq!(month.baseline_to, last);
                assert_eq!(month.rows[0]["previousFrequency"], frequency);
                assert_eq!(month.rows[0]["frequency"], 0.);
            }
            assert_eq!(read_head(&folder)?, head);
            Ok(())
        })
        .unwrap();
}

#[test]
fn daily_source_comparison_and_trends_share_scope_and_legacy_reads_still_use_week_reports() {
    use crate::storage::{
        AnalysisReadControl, AnalysisReadError, DailySummaryRequest, DailyTrendRequest,
        DailyTrendResult, DailyTrendTarget, RangeQuery,
    };

    let (_root, folder, runtime, workspace) = daily_analysis_fixture();
    let token = Some(workspace.workspace_token.as_str());
    let date_range = |from: &str, to: &str| RangeQuery {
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
                    |row| row.get::<_, String>(0),
                )
                .unwrap()
            };
            let (first, second) = (source(1), source(2));
            let group = ["Группа".into()];
            let selection = (group.as_slice(), [].as_slice());
            let mut compare: DailySummaryRequest = serde_json::from_value(json!({
                "revision": revision, "data":{"source_id":null},"organizations":["Север"],
                "base":{"from":DAY,"to":DAY},"current":{"from":"2024-01-22","to":"2024-01-22"}
            }))
            .unwrap();

            for (id, amount, after_amount) in [
                (None, 190., Some(20.)),
                (Some(first.clone()), 130., Some(20.)),
                (Some(second.clone()), 60., None),
                (None, 190., Some(20.)),
            ] {
                compare.data.source_id = id;
                let dashboard =
                    store.analysis_daily_comparison(&compare, selection, false, None)?;
                assert_eq!(
                    dashboard.summary.before.available_total.amount,
                    Some(amount)
                );
                assert_eq!(dashboard.summary.after.available_total.amount, after_amount);
                assert_eq!(
                    dashboard.summary.after.available_reports,
                    i64::from(after_amount.is_some())
                );
                let page = store
                    .analysis_daily_comparison_window(&compare, selection, None, 0, 50, None)?;
                assert_eq!(page.total_rows, 1);
                let row = &page.rows[0];
                assert_eq!(row.key, "group:g");
                assert_eq!(row.observed_before.as_ref().unwrap().amount, Some(amount));
                assert_eq!(row.observed_after.as_ref().unwrap().amount, after_amount);
                assert_eq!(
                    row.observed_after.as_ref().unwrap().average,
                    after_amount.map(|sum| sum / 2.)
                );

                // The selection and revision are preserved for each chunk. Buckets
                // contain only daily rows even when a saved 9,000 week overlaps.
                for grouping in ["week", "month"] {
                    let mut request = DailyTrendRequest {
                        revision,
                        data: compare.data.clone(),
                        organizations: compare.organizations.clone(),
                        range: date_range("2024-01-01", "2024-01-14"),
                        grouping: grouping.into(),
                        target: DailyTrendTarget::Total {},
                    };
                    let DailyTrendResult::Total { timeline } =
                        store.analysis_daily_trends(&request, selection, None)?
                    else {
                        panic!("expected the total timeline");
                    };
                    assert_eq!(timeline.granularity, grouping);
                    assert_eq!(timeline.points[0].available_total.amount, Some(amount));
                    assert_eq!(
                        timeline.points[0].periods,
                        if grouping == "week" { 7 } else { 14 }
                    );
                    if grouping == "week" {
                        assert_eq!(timeline.points.len(), 2);
                        assert_eq!(timeline.points[1].available_total.amount, None);
                        assert_eq!(timeline.buckets_with_reports, ["2024-01-01"]);
                    }
                    request.target = DailyTrendTarget::Works {
                        keys: vec!["group:g".into()],
                        organization: None,
                    };
                    let DailyTrendResult::Works { timelines } =
                        store.analysis_daily_trends(&request, selection, None)?
                    else {
                        panic!("expected the group timeline");
                    };
                    assert_eq!(timelines[0].key, "group:g");
                    assert_eq!(timelines[0].points[0].available_total.amount, Some(amount));

                    request.target = DailyTrendTarget::Organizations {};
                    let DailyTrendResult::Organizations { timelines } =
                        store.analysis_daily_trends(&request, selection, None)?
                    else {
                        panic!("expected organization timelines");
                    };
                    assert_eq!(
                        timelines.series[0].points[0].available_total.amount,
                        Some(amount)
                    );
                    assert_eq!(
                        timelines.buckets_with_reports,
                        timeline.buckets_with_reports
                    );
                }
            }

            compare.data.source_id = Some(first);
            compare.current = date_range("2024-01-23", "2024-01-23");
            let mixed =
                store.analysis_daily_comparison_window(&compare, selection, None, 0, 50, None)?;
            let average = &mixed.rows[0].average;
            assert_eq!((average.base, average.current), (Some(65.), Some(8.)));
            assert_eq!(average.delta, None); // The priced portions refer to different works.

            let mut trends = DailyTrendRequest {
                revision,
                data: compare.data.clone(),
                organizations: vec!["Север".into(), "Юг".into()],
                range: date_range("2024-01-22", "2024-01-22"),
                grouping: "day".into(),
                target: DailyTrendTarget::Organizations {},
            };
            let DailyTrendResult::Organizations { timelines } =
                store.analysis_daily_trends(&trends, selection, None)?
            else {
                panic!("expected organization timelines");
            };
            assert_eq!(timelines.series[0].points[0].total.amount, None);
            assert_eq!(
                timelines.series[0].points[0].available_total.average,
                Some(10.)
            );
            assert_eq!(timelines.series[1].points[0].total.amount, Some(0.));
            trends.data.source_id = Some(second);
            let DailyTrendResult::Organizations { timelines } =
                store.analysis_daily_trends(&trends, selection, None)?
            else {
                panic!("expected organization timelines");
            };
            assert!(timelines
                .series
                .iter()
                .all(|org| org.points[0].missing == 1
                    && org.points[0].available_total.amount.is_none()));
            assert!(timelines.buckets_with_reports.is_empty());

            // A known ungrouped work remains selectable after switching to B.
            // The day with no B report stays missing and the covered day is zero.
            trends.organizations = vec!["Север".into()];
            trends.range = date_range(DAY, "2024-01-22");
            trends.target = DailyTrendTarget::Works {
                keys: vec!["work:Распил".into()],
                organization: None,
            };
            let DailyTrendResult::Works { timelines } =
                store.analysis_daily_trends(&trends, (&[], &[]), None)?
            else {
                panic!("expected the known daily work");
            };
            assert_eq!(timelines[0].points.first().unwrap().total.amount, Some(0.));
            assert_eq!(
                timelines[0].points.last().unwrap().available_total.amount,
                None
            );
            trends.target = DailyTrendTarget::Works {
                keys: vec!["work:Только недельная".into()],
                organization: None,
            };
            assert!(store
                .analysis_daily_trends(&trends, (&[], &[]), None)
                .unwrap_err()
                .to_string()
                .contains("work/group not found"));

            let control = AnalysisReadControl::default();
            control.cancel();
            assert_eq!(
                store
                    .analysis_daily_trends(&trends, selection, Some(&control))
                    .unwrap_err(),
                AnalysisReadError::Cancelled
            );
            assert_eq!(
                store
                    .analysis_daily_comparison(&compare, selection, false, Some(&control))
                    .unwrap_err(),
                AnalysisReadError::Cancelled
            );
            trends.revision -= 1;
            for target in [
                DailyTrendTarget::Total {},
                DailyTrendTarget::Organizations {},
                DailyTrendTarget::Works {
                    keys: vec!["group:g".into()],
                    organization: None,
                },
            ] {
                trends.target = target;
                assert_eq!(
                    store
                        .analysis_daily_trends(&trends, selection, None)
                        .unwrap_err(),
                    AnalysisReadError::StaleRevision
                );
            }
            compare.revision -= 1;
            assert_eq!(
                store
                    .analysis_daily_comparison(&compare, selection, false, None)
                    .unwrap_err(),
                AnalysisReadError::StaleRevision
            );
            assert_eq!(
                store
                    .analysis_daily_comparison_window(&compare, selection, None, 0, 50, None)
                    .unwrap_err(),
                AnalysisReadError::StaleRevision
            );

            let legacy_week = date_range("2024-01-01", "2024-01-01");
            let legacy = store.with_temporary_analysis_scope(
                revision,
                "week",
                &compare.organizations,
                &[],
                |analysis, scope| {
                    analysis.analysis_timeline_grouped(revision, scope, &legacy_week, None)
                },
            )?;
            assert_eq!(legacy.points[0].available_total.amount, Some(9000.));
            assert_eq!(read_head(&folder)?, Some(head));
            assert_eq!(store.revision()?, revision);
            Ok(())
        })
        .unwrap();
}
