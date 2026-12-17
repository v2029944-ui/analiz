use super::*;

fn dates(a: &str, b: &str) -> RangeQuery {
    RangeQuery {
        from: a.into(),
        to: b.into(),
    }
}

fn plan(kind: &str, from: &str, to: &str, rule: &str) -> FilterPeriodRequest {
    FilterPeriodRequest {
        kind: kind.into(),
        current: dates(from, to),
        rule: rule.into(),
        custom: None,
        custom_end: None,
        bounds: None,
    }
}

#[test]
fn history_steps_and_comparison_method_use_the_exact_interval() {
    let mut request = PeriodSpanRequest {
        source: "daily".into(),
        display_type: "month".into(),
        range: dates("2024-02-01", "2024-02-29"),
        base: Some(dates("2023-12-31", "2024-01-31")),
    };
    let feb = request.resolve().unwrap();
    assert_eq!((feb.days, feb.base_days), (29, Some(32)));
    assert_eq!(feb.change_method, "previous");
    assert_eq!(feb.history_grouping.as_deref(), Some("month"));
    request.range = dates("2026-10-02", "2026-11-30");
    let partial = request.resolve().unwrap();
    assert_eq!(partial.history_grouping.as_deref(), Some("day"));
    assert_eq!(partial.change_method, "range");
    request.base = None;
    for (kind, from, to, step) in [
        ("week", "2024-01-01", "2024-01-14", "week"),
        ("week", "2024-01-02", "2024-01-14", "day"),
        ("week", "2024-01-01", "2024-01-13", "day"),
        ("year", "2024-01-01", "2024-12-31", "year"),
        ("year", "2024-01-02", "2024-12-31", "day"),
        ("day", "9999-12-31", "9999-12-31", "day"),
    ] {
        request.display_type = kind.into();
        request.range = dates(from, to);
        let span = request.resolve().unwrap();
        assert_eq!(span.history_grouping.as_deref(), Some(step));
        assert_eq!(span.base_days, None);
    }
}

#[test]
fn imported_spans_cover_the_last_report_and_validate_both_endpoints() {
    let mut request = PeriodSpanRequest {
        source: "imported".into(),
        display_type: "week".into(),
        range: dates("2024-01-05", "2024-01-12"),
        base: Some(dates("2023-12-29", "2023-12-29")),
    };
    let pair = request.resolve().unwrap();
    assert_eq!((pair.days, pair.base_days), (14, Some(7)));
    assert_eq!(pair.history_grouping, None);
    assert_eq!(pair.change_method, "range");
    request.base = Some(dates("2023-12-29", "2024-01-04"));
    assert!(request.resolve().is_err());
    request.base = None;
    request.range = dates("9999-12-31", "9999-12-31");
    assert!(request.resolve().is_err());
    request.display_type = "month".into();
    request.range = dates("2024-02-01", "2024-02-01");
    assert_eq!(request.resolve().unwrap().days, 29);
    request.display_type = "year".into();
    assert!(request.resolve().is_err());
    request.source = "unknown".into();
    assert!(request.resolve().is_err());
    request.source = "daily".into();
    request.range = dates("2000-01-01", "2024-01-01");
    assert!(request.resolve().is_err());
}

#[test]
fn baseline_in_calendar_units_uses_the_month_length_of_the_selected_year() {
    let mut input = plan("month", "2024-02-01", "2024-02-29", "units");
    let preceding = input.resolve().unwrap().base;
    assert_eq!(preceding.from, "2024-01-01");
    assert_eq!(preceding.to, "2024-01-31");
    input.custom = Some("2023-02-01".into());
    assert_eq!(input.resolve().unwrap().base.to, "2023-02-28");
    input.custom = Some("2023-02-02".into());
    assert!(input.resolve().is_err());
    let mut year = plan("year", "2024-01-01", "2024-12-31", "units");
    year.custom = Some("2022-01-01".into());
    assert_eq!(year.resolve().unwrap().base.to, "2022-12-31");
}
#[test]
fn filter_previous_year_and_previous_calendar_month_retain_the_leap_day() {
    for rule in ["year", "prevMonth"] {
        let month = if rule == "year" { "2025-02" } else { "2024-03" };
        let last = if rule == "year" { "28" } else { "31" };
        let result = plan(
            "month",
            &format!("{month}-01"),
            &format!("{month}-{last}"),
            rule,
        )
        .resolve()
        .unwrap();
        assert_eq!(result.base.from, "2024-02-01");
        assert_eq!(result.base.to, "2024-02-29");
        assert_eq!(result.base_days, 29);
    }
    let result = plan("day", "2024-02-29", "2024-02-29", "year")
        .resolve()
        .unwrap();
    assert_eq!(result.base.from, "2023-02-28");
    assert_eq!(result.base_days, 1);
}

#[test]
fn week_crosses_the_year_and_custom_dates_are_inclusive() {
    let result = plan("week", "2024-01-01", "2024-01-14", "prev")
        .resolve()
        .unwrap();
    assert_eq!(result.base.from, "2023-12-18");
    assert_eq!(result.base.to, "2023-12-31");
    assert_eq!(result.next.unwrap().to, "2024-01-28");
    let result = plan("day", "2024-01-03", "2024-01-03", "prevWeek")
        .resolve()
        .unwrap();
    assert_eq!(result.base.from, "2023-12-25");
    assert_eq!(result.base.to, "2023-12-31");
    let mut manual = plan("week", "2024-01-01", "2024-01-14", "custom");
    manual.custom = Some("2023-11-06".into());
    assert_eq!(manual.resolve().unwrap().base.to, "2023-11-19");
    manual.custom_end = Some("2023-11-26".into());
    assert_eq!(manual.resolve().unwrap().base_days, 21);
    manual.custom_end = Some("2023-10-29".into());
    assert!(manual.resolve().is_err());
}

#[test]
fn calendar_shift_preserves_the_unit_and_respects_the_report_window() {
    let mut p = plan("month", "2024-01-01", "2024-02-29", "prev");
    p.bounds = Some(dates("2023-12-11", "2024-04-02"));
    let result = p.resolve().unwrap();
    assert!(result.previous.is_none());
    let next = result.next.unwrap();
    assert_eq!(next.from, "2024-03-01");
    assert_eq!(next.to, "2024-04-30");
    let result = plan("year", "2024-01-01", "2024-12-31", "year")
        .resolve()
        .unwrap();
    assert_eq!(result.previous.unwrap().to, "2023-12-31");
    assert_eq!(result.next.unwrap().to, "2025-12-31");
}

#[test]
fn both_missing_sides_keep_their_own_partial_calendar_buckets() {
    let mut q = DynamicsGridRequest {
        source: "daily".into(),
        step: "week".into(),
        before: dates("2023-12-29", "2024-01-04"),
        after: dates("2024-02-28", "2024-03-05"),
    };
    let grid = q.resolve().unwrap();
    assert_eq!(grid.before[0].start, "2023-12-25");
    assert_eq!((grid.before_days, grid.after_days), (7, 7));
    assert_eq!(grid.before[0].days, 3);
    assert_eq!(grid.after[0].days, 5);
    assert_eq!(grid.after[1].end, "2024-03-05");
    assert!(grid.after[1].partial);
    q.step = "month".into();
    assert_eq!(q.resolve().unwrap().after[0].end, "2024-02-29");
    q.step = "day".into();
    let grid = q.resolve().unwrap();
    assert_eq!(grid.after[1].start, "2024-02-29");
    assert_eq!(grid.after.len(), 7);
    assert_eq!(grid.chunk_size, 366);
}

#[test]
fn imported_week_anchor_is_preserved_and_misaligned_endpoints_are_rejected() {
    let mut q = DynamicsGridRequest {
        source: "imported".into(),
        step: "week".into(),
        before: dates("2020-01-01", "2022-05-04"),
        after: dates("2024-02-01", "2024-02-08"),
    };
    let grid = q.resolve().unwrap();
    assert_eq!(grid.chunk_size, 120);
    assert_eq!(grid.before[0].end, "2020-01-07");
    assert_eq!(grid.before[120].start, "2022-04-20");
    assert_eq!(grid.after[1].end, "2024-02-14");
    assert_eq!(grid.after_days, 14);
    q.after.to = "2024-02-09".into();
    assert!(q.resolve().is_err());
    q.step = "month".into();
    assert!(q.resolve().is_err());
}

#[test]
fn imported_weeks_keep_the_full_report_across_year_and_month_edges() {
    for (label, first, last, expected) in [
        ("2023-12", "2023-12-27", "2023-12-27", "2024-01-02"),
        ("2024-01", "2024-01-03", "2024-01-31", "2024-02-06"),
    ] {
        let p = ChartPeriod::from_bucket(label, first, last, "week", "month").unwrap();
        assert_eq!(p.start, format!("{label}-01"));
        assert_eq!(p.actual_start, first);
        assert_eq!(p.end, expected);
        assert!(p.partial);
    }
    let day = "2024-02-01";
    let month = ChartPeriod::from_bucket(day, day, day, "month", "period").unwrap();
    assert_eq!(month.end, "2024-02-29");
    assert_eq!(month.days, 29);
    assert!(!month.partial);
}

#[test]
fn invalid_dates_and_overlong_intervals_do_not_wrap_or_expand() {
    for (a, b) in [
        ("0001-01-01", "0001-01-01"),
        ("0000-12-31", "0001-01-01"),
        ("2010-01-01", "2024-01-01"),
        ("2025-02-29", "2025-03-01"),
        ("2025-03-01", "2025-02-28"),
    ] {
        assert!(plan("day", a, b, "prev").resolve().is_err(), "{a}..{b}");
    }
    assert!(plan("day", "9999-12-31", "9999-12-31", "prev")
        .resolve()
        .unwrap()
        .next
        .is_none());
    assert!(plan("bad", "2024-01-01", "2024-01-01", "year")
        .resolve()
        .is_err());
    assert!(plan("day", "2024-01-01", "2024-01-01", "bad")
        .resolve()
        .is_err());
}
