use super::*;

fn query(b:&Binding, sources:Selection) -> Query {
    Query {
        view:b.view.clone(), definition:b.definition, sources,
        window:Window::Fixed{period:b.period.clone()},
    }
}

fn summary(db:&Catalog, q:&Query) -> Summary {
    db.summary(&db.snapshot().unwrap().stamp,q).unwrap()
}

#[test]
fn classic_pairs_known_ratio_missing_and_single_unit_are_distinct() {
    let (_tmp,mut db)=create();
    let mut b=registered(&mut db,1);
    let cases=[
        (vec![(Some(20.),Some(2.)),(None,Some(2.))],Some(10.),Some(5.)),
        (vec![(Some(24.),Some(2.)),(None,Some(2.))],Some(12.),Some(6.)),
        (vec![(Some(100.),Some(10.)),(None,Some(5.)),(Some(60.),Some(0.))],Some(16.),Some(160./15.)),
        (vec![(Some(1.),None),(None,Some(2.))],None,Some(0.5)),
        (vec![(Some(0.),Some(2.))],Some(0.),Some(0.)),
        (vec![(Some(7.),Some(0.))],None,None),
        (vec![(Some(7.),Some(-2.))],None,None),
        (vec![(None,Some(2.))],None,None),
        (vec![(Some(20.),Some(2.)),(Some(4.),Some(2.))],Some(6.),Some(6.)),
        (vec![(Some(20000.),Some(10.)),(Some(15000.),Some(5.)),(None,Some(4.))],
            Some(35000./15.),Some(35000./19.)),
    ];
    for (n,(values,paired,known)) in cases.into_iter().enumerate() {
        b.period=day(&format!("2026-01-{:02}",n+1));
        let mut input=book(&values);
        if n==8 { input.rows[1].work="Другая работа / шт".into(); }
        seed_document(&mut db,b.clone(),input);
        let result=summary(&db,&query(&b,Selection::All));
        assert_eq!(result.divisions.len(),4);
        assert_eq!(result.total,result.divisions[0].metrics);
        assert_eq!(result.total.result,paired,"day {}",n+1);
        assert_eq!(result.total.known_per_quantity,known);
        assert_eq!(result.divisions[1].metrics.sums,[None,None]);
        assert_eq!(result.days,1);
    }
}

#[test]
fn archived_history_explicit_list_all_and_division_name_reuse() {
    let (_tmp,mut db)=create();
    let mut b=registered(&mut db,3);
    let before=db.snapshot().unwrap();
    let ids=before.registry.sources.iter().map(|s|s.id.clone()).collect::<Vec<_>>();
    let selected=query(&b,Selection::Only{ids:ids.clone()});
    let all=query(&b,Selection::All);
    for (i,values) in [
        vec![(Some(12.0),Some(2.0)),(None,Some(3.0))],
        vec![(Some(7.0),Some(0.0))],
        vec![(Some(11.0),None)],
    ].into_iter().enumerate() {
        b.source=ids[i].clone();
        seed_document(&mut db,b.clone(),book(&values));
    }
    edit(&mut db,Edit::UpdateSource{id:ids[2].clone(),name:"Переименован".into(),index:0,archived:true});
    edit(&mut db,Edit::RenameDivision{id:before.registry.divisions[0].id.clone(),name:"Старый".into()});
    edit(&mut db,Edit::RenameDivision{id:before.registry.divisions[1].id.clone(),name:"Север".into()});
    let current=edit(&mut db,source("Новый"));
    b.source=current.registry.sources[3].id.clone();
    seed_document(&mut db,b.clone(),book(&[(Some(6.0),Some(2.0))]));
    let subset=summary(&db,&selected);
    assert_eq!(subset.total.sums,[Some(30.),Some(5.)]);
    assert_eq!(subset.total.paired_sum,Some(19.));
    assert_eq!(subset.total.result,Some(9.5));
    assert_eq!(subset.total.known_per_quantity,Some(6.));
    assert_eq!(subset.days,1);
    assert_eq!(subset.documents,3);
    assert_eq!(subset.divisions[0].id,before.registry.divisions[0].id);
    assert_eq!(subset.divisions[0].metrics.rows,4);
    assert_eq!(subset.divisions[1].metrics.rows,0);
    let entire=summary(&db,&all);
    assert_eq!(entire.divisions[1].metrics.rows,1);
    assert_eq!(entire.total.paired_sum,Some(25.));
    assert_eq!(entire.total.result,Some(6.25));
    assert_eq!(entire.total.known_per_quantity,Some(36./7.));
    assert!(db.summary(&before.stamp,&all).is_err());
    for bad in [Vec::new(),vec![ids[0].clone(),ids[0].clone()],vec!["absent".into()]] {
        let q=query(&b,Selection::Only{ids:bad});
        assert!(db.summary(&entire.stamp,&q).is_err());
    }
}

#[test]
fn ratios_recompute_from_totals_and_old_versions_never_mix() {
    let (_tmp,mut db)=create();
    let mut b=registered(&mut db,1);
    let mut percentage=output();
    percentage.fields[1].unit="шт".into();
    percentage.unit="%".into();
    percentage.formula=Formula::Ratio{numerator:0,denominator:1,factor:100.0};
    let created=edit(&mut db,add_view(percentage));
    b.view=created.registry.views[1].id.clone();
    let new=edit(&mut db,add_profile(&b.view,"Первый",mapping([1,2,3,4],1)));
    b.profile=new.registry.profiles[1].id.clone();
    let old=query(&b,Selection::All);
    let mut data=book(&[(Some(1.),Some(2.)),(Some(1.),Some(4.))]);
    data.rows[1].division="Восток".into();
    seed_document(&mut db,b.clone(),data);
    let pct=summary(&db,&old);
    assert_eq!(pct.divisions[0].metrics.result,Some(50.));
    assert_eq!(pct.divisions[1].metrics.result,Some(25.));
    assert!((pct.total.result.unwrap()-100./3.).abs()<1e-12);
    assert_ne!(pct.total.result,Some(37.5));
    edit(&mut db,Edit::Define{view:b.view.clone(),definition:output()});
    edit(&mut db,Edit::Remap{profile:b.profile.clone(),mapping:mapping([1,2,3,4],2)});
    b.period=day("2026-01-16");
    b.definition=2;
    b.version=2;
    seed_document(&mut db,b.clone(),book(&[(Some(100.),Some(4.)),(Some(20.),Some(2.))]));
    assert_eq!(summary(&db,&old).total,pct.total);
    let mut q=query(&b,Selection::All);
    q.window=Window::Fixed{period:Period{first:"2026-01-01".into(),last:"2026-01-31".into()}};
    let report=summary(&db,&q);
    assert_eq!(report.total.result,Some(20.0));
    assert_eq!(report.excluded_versions,vec![1]);
    assert_eq!(report.documents,1);
    q.definition=3;
    assert!(db.summary(&report.stamp,&q).is_err());
}


#[test]
fn no_partial_week_no_arbitrary_latest_or_zero_day() {
    let (_tmp,mut db)=create();
    let mut b=registered(&mut db,2);
    let mut q=query(&b,Selection::Only{ids:vec![b.source.clone()]});
    q.window=Window::LastDay;
    let empty=summary(&db,&q);
    assert_eq!(empty.days,0);
    assert_eq!(empty.period,None);
    assert_eq!(empty.total.sums,[None,None]);
    assert_eq!(empty.total.paired_sum,None);
    let mut other=b.clone();
    other.source=db.snapshot().unwrap().registry.sources[1].id.clone();
    other.period=day("2026-01-20");
    seed_document(&mut db,other,book(&[(Some(50.0),None)]));
    assert!(summary(&db,&q).period.is_none());
    seed_document(&mut db,b.clone(),book(&[(Some(12.0),None)]));
    assert_eq!(summary(&db,&q).period,Some(b.period.clone()));
    b.period=Period {first:"2026-01-26".into(),last:"2026-02-01".into()};
    seed_document(&mut db,b.clone(),book(&[(Some(700.0),None)]));
    assert_eq!(summary(&db,&q).period,Some(day("2026-01-15")));
    let week=summary(&db,&query(&b,Selection::All));
    assert_eq!(week.total.sums[0],Some(700.0));
    assert_eq!(week.days,7);
    q.window=Window::Fixed{period:day("2026-01-31")};
    let partial=summary(&db,&q);
    assert_eq!(partial.partial,vec![b.period]);
    assert_eq!(partial.documents,0);
    assert_eq!(partial.total.sums[0],None);
}
