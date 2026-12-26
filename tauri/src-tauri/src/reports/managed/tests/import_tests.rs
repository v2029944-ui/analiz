use super::*;

const NONE: Approvals = Approvals { replace:false, together:false };
const BOTH: Approvals = Approvals { replace:true, together:true };

fn inspect(db:&Catalog, b:&Binding, data:&Workbook) -> Preview {
    db.preview_book(&db.snapshot().unwrap().stamp,b.clone(),data.clone()).unwrap()
}

fn apply(db:&mut Catalog,b:&Binding,data:Workbook) -> Snapshot {
    let p=inspect(db,b,&data);
    db.apply_book(&p,BOTH,data).unwrap()
}

fn amount(n:f64) -> Workbook {
    book(&[(Some(n),Some(2.0))])
}

fn report(db:&Catalog,b:&Binding,sources:Selection) -> Summary {
    db.summary(&db.snapshot().unwrap().stamp,&Query {
        view:b.view.clone(),definition:b.definition,sources,window:Window::Fixed{period:b.period.clone()},
    }).unwrap()
}

#[test]
fn distinct_decisions_idempotency_archived_peers_and_fixed_membership() {
    let (_tmp,mut db)=create();
    let mut b=registered(&mut db,3);
    let sources=db.snapshot().unwrap().registry.sources;
    let ids=sources.iter().map(|s|s.id.clone()).collect::<Vec<_>>();
    let fixed=Selection::Only{ids:ids[..2].to_vec()};
    let a=b.clone();
    let current=apply(&mut db,&a,amount(100.));
    let mut prior=a.clone();
    prior.period=day("2026-01-14");
    apply(&mut db,&prior,amount(71.));
    for (n,x) in [(1,60.),(2,40.)] {
        b.source=ids[n].clone();
        let preview=inspect(&db,&b,&amount(x));
        assert_eq!(preview.action,Action::Add);
        assert!(preview.needs_together);
        assert!(db.apply_book(&preview,NONE,amount(x)).is_err());
        assert!(db.apply_book(&preview,Approvals{replace:true,..NONE},amount(x)).is_err());
        db.apply_book(&preview,Approvals{together:true,..NONE},amount(x)).unwrap();
    }
    assert_eq!(report(&db,&a,Selection::All).total.sums[0],Some(200.));
    assert_eq!(report(&db,&a,fixed.clone()).total.sums[0],Some(160.));
    let update=inspect(&db,&a,&amount(130.));
    assert_eq!(update.action,Action::Replace);
    assert!(update.needs_together);
    assert_eq!(update.previous.as_ref().unwrap().sums[0],Some(100.));
    assert_eq!(update.incoming.sums[0],Some(130.));
    assert_eq!(update.before.sums[0],Some(200.));
    assert_eq!(update.after.sums[0],Some(230.));
    let unchanged=db.snapshot().unwrap();
    for decision in [NONE,Approvals{replace:true,..NONE},Approvals{together:true,..NONE}] {
        assert!(db.apply_book(&update,decision,amount(130.)).is_err());
    }
    assert!(db.apply_book(&update,BOTH,amount(131.)).is_err());
    assert_eq!(db.snapshot().unwrap(),unchanged);
    let after=db.apply_book(&update,BOTH,amount(130.)).unwrap();
    assert_eq!(report(&db,&a,Selection::All).total.sums[0],Some(230.));
    assert_eq!(report(&db,&prior,Selection::All).total.sums[0],Some(71.));
    assert_eq!(report(&db,&a,fixed).total.sums[0],Some(190.));
    assert_eq!(report(&db,&a,Selection::Only{ids:vec![ids[0].clone(),ids[2].clone()]}).total.sums[0],Some(170.));
    let mut same=amount(130.);
    same.digest=digest(b"repacked archive");
    let no_op=inspect(&db,&a,&same);
    assert_eq!(no_op.action,Action::Unchanged);
    assert!(!no_op.needs_together);
    assert_eq!(db.apply_book(&no_op,NONE,same).unwrap(),after);
    assert_eq!(contributions::entries(&db.db).unwrap().len(),4);
    let stale=inspect(&db,&a,&amount(130.));
    edit(&mut db,Edit::UpdateSource{id:ids[2].clone(),name:"Третий".into(),archived:true,index:2});
    assert!(db.apply_book(&stale,BOTH,amount(130.)).is_err());
    assert!(db.preview_book(&db.snapshot().unwrap().stamp,b.clone(),amount(70.)).is_err());
    assert_eq!(report(&db,&a,Selection::All).total.sums[0],Some(230.));
    let matching=inspect(&db,&a,&amount(40.));
    let found=matching.peers.iter().find(|p|p.binding.source==ids[2]).unwrap();
    assert!(found.same_file && found.same_facts && found.archived);
    assert_eq!(found.common_rows,1);
    assert!(db.preview_book(&current.stamp,a,amount(130.)).is_err());
}

#[test]
fn partial_match_across_dates_counts_multiplicities_and_replacement_prunes_fingerprints() {
    let (_tmp,mut db)=create();
    let b=registered(&mut db,11);
    let mut last=b.clone();
    last.source=db.snapshot().unwrap().registry.sources[10].id.clone();
    last.period=day("2026-02-01");
    let row=(Some(12.0),Some(2.0));
    let two=book(&[row,row,(None,Some(1.0))]);
    apply(&mut db,&last,two);
    let three=book(&[row,row,row]);
    let preview=inspect(&db,&b,&three);
    assert!(preview.needs_together);
    assert_eq!(preview.peers.len(),1);
    assert_eq!(preview.peers[0].common_rows,2);
    assert_eq!(preview.peers[0].binding,last);
    assert!(!preview.peers[0].same_facts);
    assert!(!inspect(&db,&b,&amount(120.)).needs_together);
    apply(&mut db,&last,amount(3.0));
    assert!(inspect(&db,&b,&three).peers.is_empty());
    assert_eq!(db.db.query_row("SELECT count(*) FROM active_marks",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    let mut week=last.clone();
    week.period=Period{first:"2026-01-26".into(),last:"2026-02-01".into()};
    week.source=b.source;
    let result=db.preview_book(&db.snapshot().unwrap().stamp,week,amount(700.));
    assert!(result.unwrap_err().contains("2026-02-01"));
}

#[test]
fn reordering_rows_and_equivalent_profile_do_not_duplicate_or_transfer_authority() {
    let (_tmp,mut db)=create();
    let mut b=registered(&mut db,2);
    let original=book(&[(Some(4.),None),(Some(8.),Some(2.))]);
    apply(&mut db,&b,original.clone());
    let alt=edit(&mut db,add_profile(&b.view,"Другая раскладка",mapping([4,3,2,1],1)));
    b.profile=alt.registry.profiles[1].id.clone();
    let mut packed=original.clone();
    packed.rows.reverse();
    packed.digest=digest(b"alternate layout");
    let preview=inspect(&db,&b,&packed);
    assert_eq!(preview.action,Action::Unchanged);
    assert_eq!(db.apply_book(&preview,NONE,packed).unwrap(),alt);
    b.source=alt.registry.sources[1].id.clone();
    let another=inspect(&db,&b,&original);
    assert!(another.needs_together);
    let _changed=edit(&mut db,Edit::Remap{profile:b.profile.clone(),mapping:mapping([3,1,4,2],1)});
    assert!(db.apply_book(&another,BOTH,original.clone()).is_err());
    let now=db.snapshot().unwrap();
    assert!(db.preview_book(&now.stamp,b.clone(),original.clone()).is_err());
    b.version=2;
    let mut wrong=b.clone();
    wrong.view=wrong.source.clone();
    assert!(db.preview_book(&now.stamp,wrong,original.clone()).is_err());
    let draft=inspect(&db,&b,&original);
    let archived=edit(&mut db,Edit::UpdateProfile{id:b.profile,name:"Шаблон".into(),archived:true});
    assert!(db.apply_book(&draft,BOTH,original).is_err());
    assert_eq!(db.snapshot().unwrap(),archived);
}


#[test]
fn preview_and_report_match_under_cancellation_and_reordering() {
    let (_area,mut db) = create();
    let mut a = registered(&mut db, 2);
    let mut ids = db.snapshot().unwrap().registry.sources.into_iter().map(|s|s.id).collect::<Vec<_>>();
    ids.sort();
    a.source = ids[0].clone();
    let b = Binding { source: ids[1].clone(), ..a.clone() };
    let values = |xs:&[f64]| book(&xs.iter().map(|&v|(Some(v),Some(1.))).collect::<Vec<_>>());
    apply(&mut db, &b, values(&[1e20,1.,-1e20,-1e40]));
    let incoming = values(&[1e40]);
    let proposal = inspect(&db,&a,&incoming);
    db.apply_book(&proposal,BOTH,incoming).unwrap();
    let actual = report(&db,&a,Selection::All);
    assert_eq!(actual.total,proposal.after);
    assert_eq!(actual.total.sums[0],Some(1.));
    assert_eq!(actual.total.result,Some(0.2));
    let mut next = a;
    next.period = day("2026-01-19");
    let current = apply(&mut db, &next, values(&[1e40,1e20,1.,-1e20,-1e40]));
    let repeated = values(&[1e20,1.,-1e20,-1e40,1e40]);
    let preview = inspect(&db, &next, &repeated);
    assert_eq!(preview.action,Action::Unchanged);
    assert_eq!(preview.before,preview.after);
    assert_eq!(preview.incoming.sums[0],Some(1.));
    assert_eq!(db.apply_book(&preview,NONE,repeated).unwrap(),current);
    assert_eq!(report(&db,&next,Selection::All).total,preview.after);
}

#[test]
fn preview_rejects_unrepresentable_division_even_if_global_result_is_finite() {
    let (_area,mut db) = create();
    let b = registered(&mut db, 2);
    let base = db.snapshot().unwrap();
    let mut input = book(&[(Some(1e200),Some(1e-200)), (Some(0.),Some(1.))]);
    input.rows[1].division="Запад".into();
    let checked = db.preview_book(&base.stamp,b.clone(),input);
    assert!(checked.is_err(), "unsafe division was accepted: {checked:?}");
    assert_eq!(db.snapshot().unwrap(),base);
    assert_eq!(report(&db,&b,Selection::All).documents,0);

    // Each separate source has a finite quotient. The selected combination
    // would round its first division to zero despite a nonzero numerator.
    let mut x = book(&[(Some(1e-200),Some(1.)),(Some(1.),Some(1.))]);
    x.rows[1].division = "Запад".into();
    let saved = apply(&mut db,&b,x);
    let peer = Binding { source:base.registry.sources[1].id.clone(), ..b.clone() };
    let addition = book(&[(Some(0.),Some(1e200))]);
    assert!(db.preview_book(&saved.stamp,peer,addition).is_err());
    assert_eq!(report(&db,&b,Selection::All).documents,1);
}

#[test]
fn required_field_errors_name_the_mapped_excel_cell() {
    let (_area,mut db) = create();
    let source = edit(&mut db, super::source("Станция"));
    let view = edit(&mut db, add_view(output())).registry.views[1].id.clone();
    let config = edit(&mut db, add_profile(&view,"Проверка",mapping([4,27,1,28],1)));
    let binding = Binding {
        view, definition:1, source:source.registry.sources[0].id.clone(),
        profile:config.registry.profiles[0].id.clone(), version:1, period:day("2026-01-15"),
    };
    let mut input = book(&[(Some(5.0), None)]);
    input.rows[0].line=91;
    let reject = |incoming|db.preview_book(&config.stamp,binding.clone(),incoming).unwrap_err();
    assert!(reject(input.clone()).contains("AB91"));
    input.rows[0].values[1]=Some(1.);
    input.rows[0].values[0]=Some(-1.);
    assert!(reject(input.clone()).contains("A91"));
    input.rows[0].division="Ошибочный отдел".into();
    assert!(reject(input).contains("D91"));
    assert_eq!(db.snapshot().unwrap(),config);
}
