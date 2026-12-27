use super::*;
use crate::storage::report_parts::{self, DayPart, PartRow};

const D1: &str = "2024-01-06";
const D2: &str = "2024-01-07";

fn source_parts() -> (tempfile::TempDir, Connection, [String; 2]) {
    let dir = tempdir().unwrap();
    let store = Storage::new(dir.path().into()).unwrap();
    store.save(json!({"reports":[],"settings":{"orgNames":["A","B","C","D"],"catalog":[],"groups":[]}})).unwrap();
    let mut conn = store.connect().unwrap();
    report_parts::migrate_v4(&mut conn).unwrap();
    let sources = [1, 2].map(|slot| {
        conn.query_row(
            "SELECT id FROM report_data_sources WHERE slot=?1",
            [slot],
            |row| row.get::<_, String>(0),
        )
        .unwrap()
    });
    for (index, (day, source, work, x, y)) in [
        (D1, 0, "Alpha", 120., 0.),
        (D2, 0, "Alpha", 210., 105.),
        (D1, 1, "Beta", 30., 0.),
        (D2, 1, "Beta", 90., 0.),
    ]
    .into_iter()
    .enumerate()
    {
        let row = |organization, amount| PartRow {
            organization,
            work,
            count: Some(if amount == 0. { 0. } else { 2. }),
            amount: Some(amount),
        };
        let part = DayPart {
            day,
            source_id: &sources[source],
            file_sha256: [index as u8 + 1; 32],
            organizations: &["A", "B"],
            rows: &[row("A", x), row("B", y)],
        };
        let issues = json!([{"type":"invalid","reason":format!("{} notice",work),"skipped":true},
                            {"type":"invalid","reason":format!("{} next",work)}]);
        let revision = crate::storage::read_model::revision(&conn).unwrap();
        report_parts::apply_day_part_with_rows(
            &mut conn,
            revision,
            &part,
            false,
            Some(&issues.to_string()),
            None,
            |visit| part.rows.iter().copied().try_for_each(visit),
        )
        .unwrap();
    }
    (dir, conn, sources)
}

fn source_fixture() -> (tempfile::TempDir, Storage, i64, [String; 2]) {
    let (dir, conn, sources) = source_parts();
    drop(conn);
    let store = Storage::new_personal(dir.path().into()).unwrap();
    let revision = store.revision().unwrap();
    store.analysis_index_settings(revision).unwrap();
    (dir, store, revision, sources)
}

#[test]
fn calendar_temp_writes_do_not_scale_with_distinct_works() {
    let writes = |works: usize| {
        let dir = tempdir().unwrap();
        let store = Storage::new(dir.path().into()).unwrap();
        let mut data = fixture();
        data["reports"].as_array_mut().unwrap().truncate(1);
        data["reports"][0]["rows"] = Value::Array(
            (0..256)
                .map(|i| {
                    json!({"organization":"A","work":format!("job-{}", i % works),
                           "count":1.0,"amount":2.0})
                })
                .collect(),
        );
        let request = CalendarRequest {
            revision: prepare(&store, &data),
            year: 2024,
            organizations: vec!["A".into()],
            data: None,
        };
        // SQLite counts TEMP inserts even when the read lease discards its workspace.
        let before = store.connect_analysis().unwrap().total_changes();
        let year = store.analysis_report_year(&request, None).unwrap();
        assert_eq!(year.annual.available_total.amount, Some(512.));
        assert_eq!(year.annual.available_total.count, Some(256.));
        let after = store.connect_analysis().unwrap().total_changes();
        after - before
    };
    let one = writes(1);
    assert!(one >= 366); // The calendar still visits every day.
    assert_eq!(writes(256), one);
}

#[test]
fn calendar_checks_hidden_work_overflow_only_in_selected_sources() {
    for quantity in [false, true] {
        let (dir, mut conn, [a, b]) = source_parts();
        for day in [D1, D2] {
            // The two works cancel every day, but their separate sums overflow.
            let row = |work, value| PartRow {
                organization: "A",
                work,
                count: Some(if quantity { value } else { 1. }),
                amount: Some(if quantity { 1. } else { value }),
            };
            let part = DayPart {
                day,
                source_id: &a,
                file_sha256: [99; 32],
                organizations: &["A"],
                rows: &[row("one", 1e308), row("two", -1e308)],
            };
            let revision = crate::storage::read_model::revision(&conn).unwrap();
            report_parts::apply_day_part(&mut conn, revision, &part, false).unwrap();
        }
        drop(conn);
        let store = Storage::new_personal(dir.path().into()).unwrap();
        let revision = store.revision().unwrap();
        store.analysis_index_settings(revision).unwrap();
        let read = |data| {
            let request = CalendarRequest {
                revision,
                year: 2024,
                organizations: vec!["A".into()],
                data,
            };
            store.analysis_report_year(&request, None)
        };
        let single = |id| Some(DailyDataScope { source_id: Some(id) });
        for data in [single(a), Some(DailyDataScope { source_id: None }), None] {
            let error = read(data).unwrap_err();
            assert_eq!(error.to_string(), "Analysis numeric overflow");
        }
        let other = read(single(b)).unwrap().annual.available_total;
        assert_eq!(other.amount, Some(120.));
        assert_eq!(other.count, Some(4.));
    }
}

#[test]
fn calendar_uses_one_revision_and_matches_source_rollups_for_a_leap_year() {
    let (_dir, store, revision, [a, b]) = source_fixture();
    for (source_id, amount) in [(Some(a), 435.), (Some(b), 120.), (None, 555.)] {
        let named = source_id.is_some();
        let data = DailyDataScope { source_id };
        let request = CalendarRequest {
            revision,
            year: 2024,
            organizations: vec!["A".into(), "B".into()],
            data: Some(data.clone()),
        };
        let calendar = store.analysis_report_year(&request, None).unwrap();
        assert_eq!(calendar.months.len(), 12);
        assert_eq!(calendar.annual.days, 366);
        assert_eq!(calendar.annual.available_total.amount, Some(amount));
        assert_eq!(calendar.months[1].days[28].point.start, "2024-02-29");
        assert_eq!(calendar.months[11].days[30].point.start, "2024-12-31");
        assert_eq!(calendar.months[1].status, "missing");
        assert_eq!(calendar.known_quality, named);
        let jan = &calendar.months[0];
        assert_eq!(jan.loaded, 2);
        assert_eq!(jan.point.available_total.amount, Some(amount));
        assert_eq!(jan.status, "warn");
        assert!(jan.warned && jan.days[5].warned);
        let rollup = DailySourceRollupRequest {
            scope: DailyFilterScope {
                revision,
                data,
                organizations: request.organizations,
                range: query("2024-01-01", "2024-01-31"),
            },
            grouping: "day".into(),
            after: None,
            limit: 31,
        };
        let expected = store
            .analysis_daily_source_rollup(&rollup, (&[], &[]), None)
            .unwrap();
        assert_eq!(jan.days.len(), expected.points.len());
        for (day, point) in jan.days.iter().zip(expected.points) {
            assert_eq!(json!(&day.point), json!(point));
        }
    }
}

#[test]
fn calendar_distinguishes_missing_zero_outside_selection_and_invalid_requests() {
    let (_dir, store, revision, [a, _]) = source_fixture();
    let mut request = CalendarRequest {
        revision,
        year: 2024,
        organizations: vec!["B".into()],
        data: Some(DailyDataScope { source_id: Some(a) }),
    };
    let calendar = store.analysis_report_year(&request, None).unwrap();
    let jan = &calendar.months[0];
    assert_eq!(jan.days[4].status, "missing");
    assert!(!jan.days[4].zero);
    assert!(jan.days[5].zero);
    assert!(jan.days[5].warned);
    assert!(!jan.days[6].zero);
    assert_eq!(jan.days[6].point.available_total.amount, Some(105.));
    request.organizations = vec!["C".into()];
    request.data = Some(DailyDataScope { source_id: None });
    let outside = store.analysis_report_year(&request, None).unwrap();
    let day = &outside.months[0].days[5];
    assert!(day.outside_selection);
    assert_eq!(day.status, "warn");
    assert_eq!(day.point.available_total.amount, None);
    request.revision -= 1;
    assert!(store.analysis_report_year(&request, None).is_err());
    request.revision = revision;
    request.year = 9999;
    assert!(store.analysis_report_year(&request, None).is_err());
    request.year = 2024;
    request.organizations.clear();
    assert!(store.analysis_report_year(&request, None).is_err());
}

#[test]
fn one_source_for_quality_matrix_report_and_paged_warnings() {
    let (_dir, store, revision, sources) = source_fixture();
    let mut parent = None;
    for (i, work, amount) in [(0, "Alpha", 210.), (1, "Beta", 90.)] {
        let data = DailyDataScope {
            source_id: Some(sources[i].clone()),
        };
        let coverage = store.coverage_analysis(Some(&data)).unwrap();
        let orgs = ["A".into(), "B".into(), "C".into()];
        let matrix = coverage
            .quality_matrix_page(revision, "day", D1, D2, &orgs)
            .unwrap();
        assert_eq!(matrix.rows[0].cells[1].amount, Some(amount));
        assert_eq!(matrix.rows[0].cells[1].warned_reports, 1);
        assert!(!matrix.rows[2].cells[1].available);
        assert_eq!(matrix.rows[2].cells[1].amount, None);
        assert_eq!(matrix.rows[1].cells[0].amount, Some(0.));
        let reports = coverage
            .quality_matrix_reports_at_page(revision, "day", D2, Some("A"), 0, 20)
            .unwrap();
        assert_eq!(reports.total_rows, 1);
        let report = &reports.rows[0];
        assert_eq!(
            report.source_name.as_deref(),
            Some(if i == 0 {
                "Источник А"
            } else {
                "Источник Б"
            })
        );
        assert_eq!(parent.get_or_insert_with(|| report.id.clone()), &report.id);
        let notes = |rev, id: &str, offset| {
            store.daily_quality_page(rev, &report.id, id, QualityScope::Report, offset, 1)
        };
        let first = json!(notes(revision, &sources[i], 0).unwrap());
        assert_eq!(first["issues"][0]["reason"], format!("{work} notice"));
        assert_eq!(first["total_rows"], 2);
        assert_eq!(first["next_offset"], 1);
        let next = json!(notes(revision, &sources[i], 1).unwrap());
        assert_eq!(next["issues"][0]["reason"], format!("{work} next"));
        assert!(next["next_offset"].is_null());
        assert!(notes(revision - 1, &sources[i], 0).is_err());
        assert!(notes(revision, "missing", 0).is_err());
        assert!(coverage
            .quality_matrix_page(revision - 1, "day", D1, D2, &orgs)
            .is_err());
        assert!(coverage
            .quality_matrix_page(revision, "week", "2024-01-01", "2024-01-01", &orgs)
            .is_err());
    }
    let combined = store
        .quality_matrix_page(revision, "day", D2, D2, &["A".into()])
        .unwrap();
    assert_eq!(combined.rows[0].cells[0].amount, Some(300.));
}

#[test]
fn source_scoped_ranking_contribution_departments_and_csv_use_identical_values() {
    let (dir, store, revision, sources) = source_fixture();
    let base = query(D1, D1);
    let current = query(D2, D2);
    let orgs = ["A".into(), "B".into()];
    for (i, work, other, total, delta, org_delta) in [
        (0, "Alpha", "Beta", 315., 195., -105.),
        (1, "Beta", "Alpha", 90., 60., -90.),
    ] {
        let data = DailyDataScope {
            source_id: Some(sources[i].clone()),
        };
        let input = DailyRead {
            revision,
            data: &data,
            organizations: &orgs,
            ranges: &[&base, &current],
        };
        store
            .with_daily_analysis_scope(input, (&[], &[]), None, |analysis, scope| {
                let ranking = analysis
                    .analysis_ranking(revision, scope, &current, None, "amount", "chart")?;
                assert_eq!(ranking.rows[0].name, work);
                assert_eq!(ranking.rows[0].amount, Some(total));
                let mut page =
                    analysis.organization_work_window(revision, scope, &current, 0, 50, None)?;
                assert_eq!(page.total_rows, 1);
                assert_eq!(page.interval.start, D2);
                assert_eq!(page.interval.end, D2);
                assert!(!page.interval.partial);
                assert_eq!(page.rows[0].entry.name, work);
                assert!(page.compare_to("C").is_err());
                page.compare_to("A")?;
                for rows in [&page.organizations, &page.rows[0].rows] {
                    let b = &rows[1];
                    assert_eq!(b.available_reports, 1);
                    assert_eq!(b.metric_status.amount, "complete");
                    assert_eq!(
                        b.metric_status.average,
                        if i == 0 { "complete" } else { "unknown" }
                    );
                    assert_eq!(
                        b.differences.as_ref().unwrap().amount,
                        [Some(org_delta), Some(if i == 0 { -50. } else { -100. })]
                    );
                    assert!(
                        (b.amount_share.unwrap() - if i == 0 { 100. / 3. } else { 0. }).abs()
                            < 1e-10
                    );
                }
                let q = changes(D2, D2, "range");
                let result = analysis.advanced_composition_at_page(
                    CompositionQuery {
                        revision,
                        scope,
                        selection: &q,
                        grouping: Some("day"),
                        before: &base,
                        mode: "contributions",
                        metric: "amount",
                    },
                    10,
                    0,
                )?;
                assert_eq!(result["rows"][0]["delta"].as_f64(), Some(delta));
                assert_eq!(result["check"]["reconciled"], true);
                for section in [
                    "structure",
                    "organizations",
                    "contributions",
                    "comparison",
                    "regularity",
                    "usual",
                ] {
                    let options: DetailCsvOptions=serde_json::from_value(json!({
                    "section":section,"metric":"amount","baseOrg":"A","limit":10,
                    "before":{"from":D1,"to":D1},"window":1,"options":{"status":"all","search":""},
                })).unwrap();
                    let path = dir.path().join(format!("{work}-{section}.csv"));
                    analysis.reference_detail_csv(
                        revision,
                        scope,
                        &q,
                        Some("day"),
                        &options,
                        &path,
                    )?;
                    let csv = std::fs::read_to_string(path).unwrap();
                    assert!(
                        csv.contains(if i == 0 {
                            "Источник А"
                        } else {
                            "Источник Б"
                        }),
                        "{section}: {csv}"
                    );
                    assert!(
                        csv.contains(work) && !csv.contains(other),
                        "{section}: {csv}"
                    );
                    if section == "organizations" {
                        assert!(csv.contains(&format!("\"{org_delta}\"")), "{csv}");
                    }
                    if section == "contributions" {
                        assert!(csv.contains(&format!("\"{delta}\"")), "{csv}");
                    }
                }
                for table in ["works", "organizations", "organizationTotals"] {
                    let options: TrendCsvOptions = serde_json::from_value(json!({
                        "table": table, "metrics": ["amount"], "hideEmpty": true, "matchChart": true
                    }))
                    .unwrap();
                    let path = dir.path().join(format!("{work}-trend-{table}.csv"));
                    let range = query(D1, D2);
                    analysis.reference_trend_csv(
                        revision,
                        scope,
                        &range,
                        Some("day"),
                        &options,
                        &path,
                    )?;
                    let csv = std::fs::read_to_string(path).unwrap();
                    let expected = if i == 0 {
                        "Источник А"
                    } else {
                        "Источник Б"
                    };
                    assert!(
                        csv.contains(expected) && csv.contains("Ревизия"),
                        "{table}: {csv}"
                    );
                    match table {
                        "works" => {
                            assert!(csv.contains(work) && !csv.contains(other), "{csv}");
                            assert!(csv.contains(&format!("\"{total}\"")), "{csv}");
                        }
                        "organizations" => assert!(
                            csv.contains(if i == 0 {
                                "\"120\";\"210\""
                            } else {
                                "\"30\";\"90\""
                            }),
                            "{csv}"
                        ),
                        _ => assert!(
                            csv.contains(if i == 0 { "\"330\"" } else { "\"120\"" }),
                            "{csv}"
                        ),
                    }
                }
                Ok(())
            })
            .unwrap();
    }
    assert_eq!(store.revision().unwrap(), revision);
}
