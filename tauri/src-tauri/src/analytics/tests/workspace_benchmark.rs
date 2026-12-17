use super::*;
use crate::storage::analytics_tests::{query, scope};
use std::time::Instant;

// Run with cargo test --manifest-path tauri/storage-core/Cargo.toml
// seven_day_workspace_scaling -- --ignored --nocapture.
#[test]
#[ignore = "manual SQLite timing; no wall-clock assertions in CI"]
fn seven_day_workspace_scaling() {
    for history in [85, 850, 8_500] {
        let dir = tempfile::tempdir().unwrap();
        let store = Storage::new(dir.path().into()).unwrap();
        let mut connection = store.connect().unwrap();
        let seed = connection.transaction().unwrap();
        seed.execute("WITH RECURSIVE days(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM days WHERE n+1<?1)
            INSERT INTO reports(id,report_type,period_start,period_end,json)
            SELECT 'd'||n,'day',date('2024-01-01','-'||n||' days'),date('2024-01-01','-'||n||' days'),'{}' FROM days",
            [history]).unwrap();
        seed.execute_batch(
            "INSERT INTO analysis_reports SELECT id,1,NULL,0 FROM reports;
            INSERT INTO analysis_orgs SELECT id,'A' FROM reports;
            INSERT INTO report_rows SELECT id,0,'A','Work',CASE WHEN id='d1' THEN 0 ELSE 2 END,
                CASE id WHEN 'd1' THEN 0 WHEN 'd2' THEN NULL ELSE 20 END FROM reports;
            INSERT INTO analysis_settings VALUES(1);",
        )
        .unwrap();
        seed.commit().unwrap();
        let revision = store.revision().unwrap();
        let selected = scope(&store, revision, "day", &["A", "B"], None);
        let range = query("2023-12-26", "2024-01-01");
        let mut times = [Vec::new(), Vec::new()];

        for sample in 0..20 {
            let mut evidence = [None, None];
            for mode in [sample % 2, 1 - sample % 2] {
                let tx = connection.transaction().unwrap();
                let started = Instant::now();
                if mode == 0 {
                    workspace(&tx, revision, &selected).unwrap();
                } else {
                    range_workspace(&tx, revision, &selected, &range).unwrap();
                }
                fill_range(&tx, &selected, &range, 1).unwrap();
                times[mode].push(started.elapsed().as_secs_f64() * 1000.);
                assert_eq!(
                    count_sql(&tx, "SELECT count(*) FROM an_candidates").unwrap(),
                    if mode == 0 { history } else { 7 }
                );
                evidence[mode] = Some(
                    tx.query_row(
                        "SELECT count,amount,known_amount,
                    (SELECT count(*) FROM an_missing) FROM an_combined",
                        [],
                        |r| {
                            Ok((
                                r.get::<_, f64>(0)?,
                                r.get::<_, Option<f64>>(1)?,
                                r.get::<_, f64>(2)?,
                                r.get::<_, i64>(3)?,
                            ))
                        },
                    )
                    .unwrap(),
                );

                if sample == 0 && mode == 1 {
                    let sql = format!("EXPLAIN QUERY PLAN {RANGE_CANDIDATES_SQL}");
                    let mut stmt = tx.prepare(&sql).unwrap();
                    let plan = stmt
                        .query_map(
                            params![selected.organizations, "day", range.from, range.to],
                            |r| r.get::<_, String>(3),
                        )
                        .unwrap()
                        .collect::<Result<Vec<_>, _>>()
                        .unwrap();
                    assert!(plan.iter().any(|line|
                        line.contains("SEARCH r USING INDEX reports_by_period (report_type=? AND period_start>? AND period_start<?)")),
                        "{plan:?}");
                    println!("{history} reports: {plan:?}");
                }
            }
            assert_eq!(evidence, [Some((12., None, 100., 7)); 2]);
        }
        for sample in &mut times {
            sample.sort_by(f64::total_cmp);
        }
        println!(
            "{history} reports, ms median/p95, full {:.2}/{:.2}, bounded {:.2}/{:.2}",
            (times[0][9] + times[0][10]) / 2.,
            times[0][18],
            (times[1][9] + times[1][10]) / 2.,
            times[1][18]
        );
    }
}
