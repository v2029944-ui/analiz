use super::*;
use super::super::session::{ManagedRequest as Request, ManagedReply as Reply, Session};

fn fixed(b: &Binding, first: &str, last: &str, sources: Selection) -> Query {
    Query { view: b.view.clone(), definition: b.definition, sources, window: Window::Fixed {
        period: Period { first: first.into(), last: last.into() }
    } }
}

fn options(offset: usize, limit: usize) -> AnalysisOptions {
    AnalysisOptions { trend: true, detail: Some(DetailPage { offset, limit }),
        comparison: ComparisonRule::Previous {} }
}

fn percentage(db: &mut Catalog) -> Binding {
    let mut b = registered(db, 3);
    let mut def = output();
    def.fields[1].unit = "шт".into();
    def.fields[0].required = false;
    def.unit = "%".into();
    def.formula = Formula::Ratio { numerator: 0, denominator: 1, factor: 100.0 };
    b.view = edit(db, add_view(def)).registry.views[1].id.clone();
    b.profile = edit(db, add_profile(&b.view, "Доли", mapping([1,2,3,4],1))).registry.profiles[1].id.clone();
    b
}

#[test]
fn one_revision_for_unequal_denominators_dates_details_and_archive() {
    let (_temp, mut db) = create();
    let mut b = percentage(&mut db);
    let keys: Vec<_> = db.snapshot().unwrap().registry.sources.into_iter().map(|s| s.id).collect();
    for (date, rows) in [
        ("2024-02-29", vec![(0., 2.), (2., 2.)]),
        ("2024-03-01", vec![(3., 5.), (1., 7.), (0., 3.)])
    ] {
        for (i, (n, d)) in rows.into_iter().enumerate() {
            b.source = keys[i].clone();
            b.period = day(date);
            let mut fact = book(&[(Some(n), Some(d))]);
            fact.rows[0].division = divisions()[i].clone();
            seed_document(&mut db, b.clone(), fact);
        }
    }
    let all = fixed(&b, "2024-03-01", "2024-03-01", Selection::All);
    let first = db.snapshot().unwrap().stamp;
    let x = db.analyze(&first, &all, &options(0, 2)).unwrap();
    let base = x.baseline.as_ref().unwrap();
    assert_eq!(base.period, Some(day("2024-02-29")));
    assert_eq!(base.stamp, first);
    assert_eq!(base.total.result, Some(50.));
    assert_eq!(base.divisions[0].metrics.result, Some(0.));
    assert_eq!(base.divisions[2].metrics.result, None);
    assert_eq!(x.summary.divisions[2].metrics.result, Some(0.));
    assert!((x.summary.total.result.unwrap() - 400. / 15.).abs() < 1e-12);
    assert_eq!(x.trend.len(), 1);
    assert_eq!(x.trend[0].documents, 3);
    assert_eq!(x.trend[0].metrics, x.summary.total);
    assert_eq!(x.detail.len(), 2);
    let next = db.analyze(&first, &all, &options(2, 2)).unwrap();
    assert_eq!(next.detail.len(), 1);
    let mut seen = Vec::new();
    for line in x.detail.iter().chain(&next.detail) {
        assert_eq!(line.work, TITLE);
        assert_eq!(line.period, day("2024-03-01"));
        seen.push(line.source.clone());
    }
    let mut expected = keys.clone();
    expected.sort();
    assert_eq!(seen, expected);
    let state = edit(&mut db, Edit::UpdateSource { id: keys[0].clone(), index: 2, archived: true, name: "Новая подпись".into() });
    assert!(db.analyze(&first, &all, &options(2, 2)).is_err());
    let only = Query { sources: Selection::Only { ids: keys[..2].to_vec() }, ..all };
    let mut selected = options(0, 20);
    selected.comparison = ComparisonRule::PreviousMonth {};
    let y = db.analyze(&state.stamp, &only, &selected).unwrap();
    assert_eq!(y.summary.total.sums, [Some(4.),Some(12.)]);
    assert!((y.summary.total.result.unwrap() - 100. / 3.).abs() < 1e-12);
    let previous = y.baseline.unwrap();
    assert_eq!(previous.period, Some(Period { first:"2024-02-01".into(), last:"2024-02-29".into() }));
    assert_eq!(previous.total.result, Some(50.));
    assert_eq!(y.detail.len(),2);
    assert!(y.detail.iter().all(|r| keys[..2].contains(&r.source)));
    assert_eq!(y.summary.total, db.summary(&state.stamp, &only).unwrap().total);
}

#[test]
fn whole_periods_only_and_unknown_is_distinct_from_zero() {
    let (_temp, mut db) = create();
    let mut b = percentage(&mut db);
    for (date, n, d) in [
        ("2026-01-01", Some(0.), 3.), ("2026-01-02", Some(1.), 0.), ("2026-01-03", None, 5.)
    ] {
        b.period = day(date);
        seed_document(&mut db, b.clone(), book(&[(n, Some(d))]));
    }
    b.period = Period { first:"2026-01-04".into(), last:"2026-01-10".into() };
    seed_document(&mut db, b.clone(), book(&[(Some(3.), Some(5.))]));
    let stamp = db.snapshot().unwrap().stamp;
    let q = fixed(&b, "2026-01-01", "2026-01-08", Selection::All);
    let x = db.analyze(&stamp, &q, &options(0, 20)).unwrap();
    assert_eq!(x.summary.partial, [b.period.clone()]);
    assert_eq!(x.summary.total.result, None);
    assert_eq!(x.summary.total.known, [2, 3]);
    assert_eq!(x.trend.iter().map(|t| t.metrics.result).collect::<Vec<_>>(), [Some(0.), None, None]);
    assert_eq!(x.detail[2].metrics.sums, [None, Some(5.)]);
    assert_eq!(x.baseline.unwrap().total.result, None);
    let full = fixed(&b, "2026-01-01", "2026-01-10", Selection::All);
    let mut cfg = options(0, 3);
    cfg.comparison = ComparisonRule::Fixed { period: day("2026-01-02") };
    let y = db.analyze(&stamp, &full, &cfg).unwrap();
    assert_eq!(y.summary.days, 10);
    assert_eq!(y.trend.len(), 4);
    assert_eq!(y.trend[3].period, b.period);
    assert_eq!(y.trend[3].metrics.result, Some(60.));
    assert_eq!(y.baseline.unwrap().total.sums, [Some(1.),Some(0.)]);
    assert!(db.analyze(&stamp, &full, &options(0, 1001)).is_err());
    assert!(db.analyze(&stamp, &full, &options(usize::MAX, 1)).is_err());
    let latest = Query { window: Window::LastDay, ..q };
    let minimal = AnalysisOptions { trend: false, detail: None, comparison: ComparisonRule::Off {} };
    let z = db.analyze(&stamp, &latest, &minimal).unwrap();
    assert!(z.trend.is_empty() && z.detail.is_empty() && z.baseline.is_none());
    assert_eq!(z.summary.period, Some(day("2026-01-03")));
    let earliest = fixed(&b, "0001-01-01", "0001-01-01", Selection::All);
    assert!(db.analyze(&stamp, &earliest, &options(0, 1)).is_err());
}

fn sheet() -> ReportSheet {
    ReportSheet {
        meta: vec![["Вид".into(), "Строки".into()]],
        blocks: vec![ReportBlock {
            kind: "detail".into(), title: "Вклад".into(), caption: "Январь".into(),
            headers: ["Период","Источник","Отдел","Работа","Количество"].map(String::from).into(),
            rows: vec![
                ["День", "   =марка", "Текст;", TITLE, "-12\u{a0}345,00"].map(String::from).into(),
                ["День", "@метка", "Юг", "Знак \";\" / ещё\nстрока", "0,00"].map(String::from).into(),
                ["День", "Пост", "Север", "-10", "—"].map(String::from).into(),
            ],
            footer: None,
        }]
    }
}

#[test]
fn csv_quotes_typed_numbers_literal_work_and_protects_text_fields() {
    let mut data = sheet();
    let text = String::from_utf8(data.encode().unwrap()).unwrap();
    assert!(text.starts_with("\u{feff}\"Тип\";\"Раздел\";\"Значение 1\""));
    assert!(text.contains(&format!("\"'   =марка\";\"Текст;\";\"{TITLE}\";\"-12\u{a0}345,00\"\r\n")));
    assert!(text.contains("\"'@метка\";\"Юг\";\"Знак \"\";\"\" / ещё\nстрока\";\"0,00\"\r\n"));
    assert!(text.ends_with("\"'-10\";\"—\"\r\n"));
    data.blocks[0].rows[0][4] = "-1+2".into();
    assert!(String::from_utf8(data.encode().unwrap()).unwrap().contains("\"'-1+2\""));
    data.blocks[0].rows[0].pop();
    assert!(data.encode().is_err());
    data.blocks.clear();
    assert!(data.encode().is_err());
}

fn prepare(session: &mut Session, stamp: &Stamp, path: &std::path::Path) -> Result<String> {
    let req = Request::ChooseCsv { stamp: stamp.clone(), sheet: Box::new(sheet()) };
    let Reply::Destination { ticket } = session.call("owner", req, Some(path.into()))? else { panic!("destination expected") };
    Ok(ticket)
}

#[test]
fn pending_export_bound_to_actor_and_tip_no_replay_no_overwrite() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("managed");
    let mut session = Session::new(root.clone());
    let created = session.call("owner", Request::Create { divisions: divisions() }, None).unwrap();
    let Reply::Catalog { state: Some(s), .. } = created else { panic!("catalog expected") };
    let stamp = s.stamp;
    let path = home.path().join("report.csv");
    let save = |ticket: &str| Request::SaveCsv { stamp: stamp.clone(), ticket: ticket.into() };
    assert!(prepare(&mut session, &stamp, &root.join("store/unsafe.csv")).is_err());
    assert!(prepare(&mut session, &stamp, &home.path().join("wrong.xml")).is_err());
    let token = prepare(&mut session, &stamp, &path).unwrap();
    assert!(!path.exists());
    assert!(session.call("other", save(&token), None).is_err());
    assert!(session.call("owner", save(&token), None).is_err());
    let token = prepare(&mut session, &stamp, &path).unwrap();
    session.call("owner", Request::Dismiss { selection: token.clone() }, None).unwrap();
    assert!(session.call("owner", save(&token), None).is_err());
    assert!(!path.exists());
    let token = prepare(&mut session, &stamp, &path).unwrap();
    assert!(matches!(session.call("owner", save(&token), None).unwrap(), Reply::Saved {}));
    assert_eq!(fs::read(&path).unwrap(), sheet().encode().unwrap());
    assert!(session.call("owner", save(&token), None).is_err());
    assert!(prepare(&mut session, &stamp, &path).is_err());
    let dest = home.path().join("another.csv");
    let token = prepare(&mut session, &stamp, &dest).unwrap();
    fs::write(&dest, b"prior").unwrap();
    assert!(session.call("owner", save(&token), None).is_err());
    assert_eq!(fs::read(&dest).unwrap(), b"prior");
    let after = home.path().join("changed.csv");
    let token = prepare(&mut session, &stamp, &after).unwrap();
    let other = tempfile::tempdir().unwrap();
    let mut peer = exchange::Client::open(&root.join("store"), &other.path().join("other.sqlite3"), exchange::Grant::Editor).unwrap();
    peer.edit(&stamp, source("Смена")).unwrap();
    assert!(session.require_output(&stamp).is_err());
    assert!(session.call("owner", save(&token), None).is_err());
    assert!(!after.exists());
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 3);
}

#[test]
fn rejected_save_consumes_its_ticket_even_before_opening_the_catalog() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("managed");
    let mut session = Session::new(root.clone());
    let reply = session.call("owner", Request::Create { divisions: divisions() }, None).unwrap();
    let Reply::Catalog { state: Some(s), .. } = reply else { panic!("catalog expected") };
    let mut wrong = s.stamp.clone();
    wrong.revision += 1;
    let path = home.path().join("rejected.csv");
    for inaccessible in [false, true] {
        let ticket = prepare(&mut session, &s.stamp, &path).unwrap();
        let save = |stamp: &Stamp| Request::SaveCsv { stamp: stamp.clone(), ticket: ticket.clone() };
        let other = home.path().join("away");
        if inaccessible { fs::rename(&root, &other).unwrap(); }
        let attempt = session.call("owner", save(if inaccessible { &s.stamp } else { &wrong }), None);
        if inaccessible { fs::rename(&other, &root).unwrap(); }
        assert!(attempt.is_err());
        assert!(session.call("owner", save(&s.stamp), None).is_err(), "reused failed ticket");
        assert!(!path.exists());
    }
}

#[test]
fn csv_limit_includes_the_terminator_of_the_last_record() {
    let mut data = sheet();
    let limit = 32 * 1024 * 1024;
    let last = &mut data.blocks[0].rows[2][4];
    last.clear();
    let base = data.encode().unwrap().len();
    data.blocks[0].rows[2][4] = "5".repeat(limit - base);
    assert_eq!(data.encode().unwrap().len(), limit);
    data.blocks[0].rows[2][4].push('5');
    assert!(data.encode().is_err(), "CRLF above limit");
}

#[test]
fn one_extreme_detail_ratio_does_not_hide_a_valid_total_or_fake_zero() {
    let (_temp, mut db) = create();
    let b = registered(&mut db, 1);
    let input = book(&[(Some(1e200), Some(1e-200)), (Some(0.), Some(1.))]);
    seed_document(&mut db, b.clone(), input);
    let stamp = db.snapshot().unwrap().stamp;
    let all = fixed(&b, &b.period.first, &b.period.last, Selection::All);
    let summary = db.summary(&stamp, &all).unwrap();
    assert_eq!(summary.total.result, Some(1e200));
    let result = db.analyze(&stamp, &all, &options(0, 2)).expect("both input rows and total must remain available");
    assert_eq!(result.detail.len(), 2);
    assert_eq!(result.detail[0].metrics.sums, [Some(1e200), Some(1e-200)]);
    assert!(result.detail[0].out_of_range);
    assert!(!result.detail[1].out_of_range);
    assert_eq!(result.detail[0].metrics.result, None);
    assert_eq!(result.detail[1].metrics.result, Some(0.));
    assert_eq!(result.summary.total, summary.total);
}
