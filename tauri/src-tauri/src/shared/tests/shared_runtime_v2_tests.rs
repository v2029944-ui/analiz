use super::*;
use crate::storage::shared_runtime::{Runtime,Access};

fn fixture(root:&Path,large:usize)->Commit {
    tests::source(&root.join("src"),100);
    for dir in ["cache","new","vault","w","r"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    let old=Checkout::open(&root.join("src/legacy"),&root.join("cache")).unwrap();
    let mut db=old.storage.connect().unwrap();
    records_tests::seed(&db,"mixed");
    if large>0 {
        records_tests::large(&db,large);
        parts_tests::history(&mut db,large,false);
    }
    let p=old.snapshot.prepare_publication(&old.storage).unwrap();
    p.admit_parts(None).unwrap();
    p.publish().unwrap();
    let plan=author_tests::stage(root).unwrap();
    plan.cutover(&root.join("cache"),migration::Stop::None).unwrap();
    plan.initial
}

fn choose(root:&Path,role:&str,initial:&Commit)->Runtime {
    let client=root.join(role);
    let create=!client.join("projection").exists();
    let runtime=Runtime::new_isolated(client,grant(root,role,initial),create).unwrap();
    runtime.grant(root.join("new")).unwrap();
    runtime
}

use crate::storage::shared_runtime::{IsolatedProfile,IsolatedEdit,IsolatedDecision};

fn grant(root:&Path,role:&str,initial:&Commit)->IsolatedProfile {
    let profile=if role=="w"{1}else{2};
    IsolatedProfile{folder:root.join("new"),database:initial.identity.database,
        epoch:initial.identity.epoch,initial:initial.id().unwrap(),profile,principal:profile+10,
        policy_revision:1,writable:role=="w"}
}

#[test]
fn runtime_explicit_activation_and_reopen() {
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    let initial=fixture(root,0);
    let mut previous=String::new();
    for _ in 0..2 {
        let rt=choose(root,"w",&initial);
        let state=rt.connect(&root.join("new")).unwrap();
        assert!(state.available && state.report_parts && !state.personal_excel);
        assert_eq!(state.generation,Some(initial.number));
        assert_ne!(state.workspace_token,previous);
        previous=state.workspace_token;
        assert_eq!(rt.parts_import_sources(&previous).unwrap().len(),2);
        rt.close_window("test");
    }
}

#[test]
fn runtime_no_personal_fallback_or_generic_callback() {
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    let initial=fixture(root,0);
    let rt=choose(root,"r",&initial);
    let prior=rt.status().unwrap();
    let invoked=Cell::new(false);
    assert!(rt.execute(Some(&prior.workspace_token),Access::Read,|_|{
        invoked.set(true);
        Ok(())
    }).is_err());
    assert!(!invoked.get());
    let status=rt.connect(&root.join("new")).unwrap();
    assert!(status.available);
    for mode in [Access::Read,Access::Write,Access::ManualPeriodWrite,Access::CachedIndex,
        Access::CachedRead,Access::Local,Access::PersonalOnly] {
        assert!(rt.execute(Some(&status.workspace_token),mode,|_| {
            invoked.set(true);
            Ok(())
        }).is_err());
    }
    assert!(rt.execute_cached_read(Some(&status.workspace_token),None,|_| {
        invoked.set(true);
        Ok(())
    }).is_err());
    assert!(!invoked.get());
}

use crate::storage::shared_runtime::{
    IsolatedReview, DayPart, PartRow, PartChange, PartsWorkbook, PartsImportConfirmation,
};
use crate::storage::ReadFilter;
use records_tests::{digest,sql};
use std::time::Instant;
const DAY:&str="2024-01-06";
const NEXT:&str="2024-01-07";
const ALL:IsolatedDecision=IsolatedDecision {
    replace:true,other:true,quality:true,ambiguous:true,remove:true,
};

fn start(root:&Path,role:&str,initial:&Commit)->Runtime {
    let rt=choose(root,role,initial);
    assert!(rt.connect(&root.join("new")).unwrap().available);
    rt
}
fn session(rt:&Runtime)->String { rt.status().unwrap().workspace_token }
fn source(rt:&Runtime,i:usize)->String { rt.parts_import_sources(&session(rt)).unwrap()[i].id.clone() }
fn day(d:&str)->ReadFilter {
    ReadFilter{report_type:Some("day".into()),start:Some(d.into()),end:Some(d.into()),..Default::default()}
}
fn expect(rt:&Runtime,date:&str,total:f64,n:i64) {
    let state=rt.status().unwrap();
    let value=rt.isolated_read(&state.workspace_token,&day(date),false).unwrap();
    assert_eq!(value["stale"],false);
    assert_eq!(value["generation"],state.generation.unwrap());
    assert_eq!(value["aggregate"]["amount"],total);
    assert_eq!(value["rows"].as_array().unwrap().len(),n as usize);
    assert_eq!(value["reports"].as_array().unwrap().len(),1);
    rt.probe_mount(|m| {
        let (storage,c)=m.pair();
        assert_eq!(storage.revision().unwrap(),value["revision"]);
        let actual:f64=c.db.query_row("SELECT sum(amount) FROM daily_report_part_rows WHERE day=?1",
            [date],|r|r.get(0)).unwrap();
        assert_eq!(actual,total);
        assert_eq!(c.local().unwrap().id().unwrap(),value["digest"]);
    });
}
fn approve(rt:&Runtime,p:&IsolatedReview) {
    rt.isolated_confirm(&session(rt),&p.ticket,ALL,p.selected.as_deref()).unwrap();
}
fn publish(rt:&Runtime,edit:IsolatedEdit<'_>) {
    let w=session(rt);
    let p=rt.isolated_prepare(&w,edit).unwrap();
    assert!(!p.approved && !p.changes.is_empty());
    approve(rt,&p);
    rt.isolated_resume(&w,&p.ticket).unwrap();
    assert_ne!(session(rt),w);
    assert!(rt.isolated_resume(&w,&p.ticket).is_err());
}
fn sample(rt:&Runtime,n:usize,phase:&str,started:Instant,prior:u64)->Counts {
    let us=started.elapsed().as_micros();
    rt.probe_mount(|m| {
        let c=&m.pair().1;
        let changes=c.db.total_changes()-prior;
        let counters=c.store.take_counts();
        let base=c.local().unwrap();
        let size=sql(&c.db,"SELECT page_count*page_size FROM pragma_page_count,pragma_page_size");
        println!("RUN9 {}",serde_json::json!({"phase":phase,"pid":std::process::id(),
            "n":n,"role":c.profile,"us":us,"changes":changes,"generation":base.number,
            "db":size,"digest":base.id().unwrap(),"c":counters}));
        c.store.take_counts();
        counters
    })
}
fn begin(rt:&Runtime)->(Instant,u64) {
    let p=rt.probe_mount(|m| {
        m.pair().1.store.take_counts();
        m.pair().1.db.total_changes()
    });
    (Instant::now(),p)
}
fn contribution<'a>(date:&'a str,id:&'a str,rows:&'a [PartRow<'a>])->DayPart<'a> {
    DayPart{day:date,source_id:id,file_sha256:[44;32],organizations:&["СМУ16"],rows}
}

#[test]
fn runtime_workbook_preview_recheck_and_apply() {
    use analiz_import_core::{LegacyOptions,TripleMapping};
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    let initial=fixture(root,0);
    let start_w=Instant::now();
    let w=start(root,"w",&initial);
    assert_eq!(sample(&w,0,"first",start_w,0).first_imports,1);
    let start_r=Instant::now();
    let r=start(root,"r",&initial);
    assert_eq!(sample(&r,0,"first",start_r,0).first_imports,1);
    let id=source(&w,0);
    let other=source(&w,1);
    let token=session(&w);
    expect(&r,DAY,160.,2);
    expect(&r,NEXT,60.,2);
    let untouched=|rt:&Runtime|rt.probe_mount(|m|digest(&m.pair().1.db,
        "SELECT * FROM daily_report_part_rows WHERE day='2024-01-07' OR source_id IN
        (SELECT id FROM report_data_sources WHERE slot=2) ORDER BY day,source_id,row_no"));
    let before=untouched(&r);
    let path=root.join("private-input.xlsx");
    tests::write_book(&path,"СМУ16",10,130,40);
    let original=fs::read(&path).unwrap();
    let file=path.to_str().unwrap();
    let options=PartsWorkbook::Legacy {options:LegacyOptions {
        sheet:"xl/worksheets/sheet1.xml".into(),kind:"day".into(),start:DAY.into(),
        organizations:["СМУ16".into(),"АВТО".into(),"ТРАК".into(),"ЦЕНТР".into()],
        period_dates:Some(vec![DAY.into()]),
        mappings:Some(vec![TripleMapping{header_row:1,work_col:1,count_col:2,amount_col:3}]),
    }};
    let flags=PartsImportConfirmation{ accept_updated_clients: false,replace_part:true,accept_other_source:true,accept_quality:true};
    let (ts,p)=begin(&w);
    let review=w.preview_parts_import(&token,file,&options,&id).unwrap();
    assert_eq!(review.sample_days[0].combined_amount,Some(190.));
    let preview=w.isolated_review(&token).unwrap();
    assert_eq!(preview.sources,[id.clone(),other.clone()]);
    assert_eq!(preview.selected.as_ref(),Some(&id));
    assert!(preview.required.other && preview.required.replace && preview.required.ambiguous);
    assert_eq!(sample(&w,0,"workbook-preview",ts,p).root_commits,0);
    assert!(w.apply_parts_import(&token,file,&options,&id,&review.review_token,&flags).is_err());
    assert!(w.isolated_confirm(&token,&preview.ticket,ALL,Some(&other)).is_err());
    approve(&w,&preview);
    tests::write_book(&path,"СМУ16",10,777,40);
    assert!(w.apply_parts_import(&token,file,&options,&id,&review.review_token,&flags).is_err());
    fs::write(&path,&original).unwrap();
    assert!(w.apply_parts_import(&token,file,&options,&other,&review.review_token,&flags).is_err());
    assert!(w.apply_parts_import(&token,file,&options,&id,"wrong",&flags).is_err());
    expect(&w,DAY,160.,2);
    let (ts,p)=begin(&w);
    w.apply_parts_import(&token,file,&options,&id,&review.review_token,&flags).unwrap();
    let wc=sample(&w,0,"workbook",ts,p);
    assert_eq!(wc.root_commits,1);
    assert!(w.apply_parts_import(&token,file,&options,&id,&review.review_token,&flags).is_err());
    let (ts,p)=begin(&r);
    r.sync().unwrap();
    let rc=sample(&r,0,"workbook",ts,p);
    assert_eq!(wc.data_written,rc.data_read);
    assert!(rc.data_read>0);
    let (ts,p)=begin(&w);
    let duplicate=w.preview_parts_import(&session(&w),file,&options,&id).unwrap();
    assert_eq!(duplicate.changed_count,0);
    assert!(!w.status().unwrap().pending);
    let again=sample(&w,0,"identical",ts,p);
    assert_eq!((again.data_written,again.data_read,again.root_commits),(0,0,0));
    for rt in [&w,&r] {
        expect(rt,DAY,190.,2);
        expect(rt,NEXT,60.,2);
        assert_eq!(untouched(rt),before);
    }
}

#[test]
fn runtime_restart_approval_lost_ack_and_stale_session() {
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    author_tests::source(root,0);
    let plan=author_tests::stage(root).unwrap();
    plan.cutover(&root.join("cache"),migration::Stop::None).unwrap();
    let initial=plan.initial;
    let w=start(root,"w",&initial);
    let r=start(root,"r",&initial);
    let a=source(&w,0);
    let b=source(&w,1);
    let original=session(&w);
    let issue=r#"[{"sequence":1,"reason":"second","kind":"warning","organization":"СМУ16"}]"#;
    let rows=[parts_tests::value("Keep",Some(10.),Some(130.))];
    let review=w.isolated_prepare(&original,IsolatedEdit::Replace(contribution(DAY,&a,&rows),Some(issue))).unwrap();
    expect(&w,DAY,190.,5);
    assert!(w.disconnect(Some(&original)).is_err());
    assert!(w.discard_pending(Some(&original)).is_err());
    drop(w);
    let reopen=|| {
        let w=choose(root,"w",&initial);
        assert!(w.connect(&root.join("new")).is_err());
        let status=w.status().unwrap();
        assert!(status.pending && !status.available);
        assert!(w.isolated_read(&session(&w),&day(DAY),false).is_err());
        assert_eq!(w.isolated_read(&session(&w),&day(DAY),true).unwrap()["stale"],true);
        w
    };
    let w=reopen();
    let token=session(&w);
    let p=w.isolated_review(&token).unwrap();
    assert_eq!(p.operation,review.operation);
    assert_eq!(p.changes,review.changes);
    assert_ne!(p.ticket,review.ticket);
    assert!(w.isolated_confirm(&original,&review.ticket,ALL,Some(&a)).is_err());
    assert!(w.isolated_confirm(&token,&review.ticket,ALL,Some(&a)).is_err());
    assert!(w.isolated_confirm(&token,&p.ticket,IsolatedDecision::default(),Some(&a)).is_err());
    approve(&w,&p);
    w.probe_mount(|m|m.pair().1.store.fault.set(Fault::LostAck));
    assert!(w.isolated_resume(&token,&p.ticket).unwrap_err().contains("LostAck"));
    assert!(w.isolated_cancel(&token,&p.ticket).is_err());
    drop(w);
    r.probe_mount(|m|{
        parts_tests::check_equal_total(&m.pair().1.db,&a,&b,true);
        m.pair().1.store.fault.set(Fault::BeforeLocalCommit);
    });
    assert!(r.sync().is_err());
    r.probe_mount(|m|parts_tests::check_equal_total(&m.pair().1.db,&a,&b,true));
    let w=reopen();
    let token=session(&w);
    let p=w.isolated_review(&token).unwrap();
    assert!(p.approved && p.operation==review.operation);
    let (ts,start)=begin(&w);
    w.isolated_resume(&token,&p.ticket).unwrap();
    let counters=sample(&w,0,"recover",ts,start);
    assert_eq!((counters.root_commits,counters.data_written),(0,0));
    r.sync().unwrap();
    for rt in [&w,&r] {
        expect(rt,DAY,190.,4);
        expect(rt,NEXT,60.,2);
        assert_eq!(rt.status().unwrap().generation,Some(3));
        rt.probe_mount(|m|parts_tests::check_equal_total(&m.pair().1.db,&a,&b,false));
        assert!(rt.isolated_review(&session(rt)).is_err());
    }
}

#[test]
fn runtime_two_profiles_independent_process_restarts() {
    let phase="restart";
    if let Ok(leaf)=std::env::var("ANALIZ_NATIVE_ROOT") {
        assert!(leaf.starts_with("runtime-test-") && leaf.chars().all(|c|c=='-'||c.is_ascii_alphanumeric()));
        let root=std::env::temp_dir().join(leaf);
        let initial:Commit=serde_json::from_str(&std::env::var("ANALIZ_NATIVE_PIN").unwrap()).unwrap();
        let role=std::env::var("ANALIZ_NATIVE_ROLE").unwrap();
        assert!(matches!(role.as_str(),"r"|"w"));
        let now=Instant::now();
        let rt=start(&root,&role,&initial);
        if std::env::var("ANALIZ_NATIVE_PHASE").unwrap()=="update" {
            if role=="w" {
                expect(&rt,DAY,160.,2);
                publish(&rt,IsolatedEdit::Amount{day:DAY,source:&source(&rt,0),ordinal:0,value:130.,file:[79;32]});
            }
            let c=sample(&rt,0,"update",now,0);
            assert_eq!(c.root_commits,usize::from(role=="w"));
            assert_eq!(c.first_imports,0);
            expect(&rt,DAY,190.,2);
            expect(&rt,NEXT,60.,2);
            return;
        }
        rt.close_window("synthetic");
        let wc=sample(&rt,0,phase,now,0);
        assert_eq!((wc.data_read,wc.data_written,wc.local_commits,wc.first_imports,wc.day_indexes),(0,0,0,0,0));
        assert!(wc.meta_read>0 && wc.storage.empty() && wc.records.empty());
        expect(&rt,DAY,190.,2);
        return;
    }
    let tmp=tempfile::Builder::new().prefix("runtime-test-").tempdir().unwrap();
    let root=tmp.path();
    let initial=fixture(root,0);
    {
        let w=start(root,"w",&initial);
        let r=start(root,"r",&initial);
        for rt in [&w,&r] { expect(rt,DAY,160.,2); }
    }
    let loops:usize=std::env::var("ANALIZ_NATIVE_LOOPS").unwrap_or_else(|_|"1".into()).parse().unwrap();
    assert!(matches!(loops,1|100));
    for run in 0..=loops {
        for role in ["w","r"] {
            let mut cmd=std::process::Command::new(std::env::current_exe().unwrap());
            cmd.args(["--exact",std::thread::current().name().unwrap(),"--nocapture","--test-threads=1"])
                .env("ANALIZ_NATIVE_ROOT",root.file_name().unwrap()).env("ANALIZ_NATIVE_ROLE",role)
                .env("ANALIZ_NATIVE_PIN",serde_json::to_string(&initial).unwrap())
                .env("ANALIZ_NATIVE_PHASE",if run==0{"update"}else{phase});
            #[cfg(windows)]
            std::os::windows::process::CommandExt::creation_flags(&mut cmd,0x08000000);
            let out=cmd.output().unwrap();
            let log=String::from_utf8(out.stdout).unwrap();
            assert!(out.status.success(),"{log} {}",String::from_utf8_lossy(&out.stderr));
            let row=log.lines().find_map(|s|s.split_once("RUN9 ").map(|v|v.1)).unwrap();
            let value:serde_json::Value=serde_json::from_str(row).unwrap();
            if run==0 {
                assert_eq!(value["phase"],"update");
                println!("ROLE9 {role} {row}");
                continue;
            }
            assert_eq!(value["phase"],phase);
            assert_eq!(value["changes"],0);
            println!("OPEN9 {run} {role} {row}");
        }
    }
}

#[test]
fn runtime_scales_mixed_documents_and_index() {
    let n:usize=std::env::var("ANALIZ_NATIVE_SIZE").unwrap_or_else(|_|"25".into()).parse().unwrap();
    assert!(matches!(n,25|10000|100000));
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    let initial=fixture(root,n);
    let w=start(root,"w",&initial);
    let r=start(root,"r",&initial);
    let id=source(&w,0);
    let unchanged=|rt:&Runtime|rt.probe_mount(|m|digest(&m.pair().1.db,
        "SELECT * FROM daily_report_part_rows WHERE day>='2024-01-06' ORDER BY day,source_id,row_no"));
    let before=unchanged(&w);
    for name in ["week","large","part","month","day","metric","settings"] {
        let sizes=records_tests::object_sizes(&root.join("new"));
        let (ts,changes)=begin(&w);
        match name {
            "metric"=>publish(&w,IsolatedEdit::Cell("first",0,"hours",2.25)),
            "settings"=>{
                let raw:String=w.probe_mount(|m|m.pair().1.db.query_row(
                    "SELECT CAST(json AS TEXT) FROM kv WHERE name='settings'",[],|r|r.get(0)).unwrap());
                publish(&w,IsolatedEdit::Settings(&raw.replace("Группа","Новое имя")));
            }
            "part"=>publish(&w,IsolatedEdit::Amount{day:"2024-01-05",source:&id,ordinal:n/2,value:3.75,file:[78;32]}),
            _=>{
                let path=format!("$.rows[{}].amount",if name=="large"{n/2}else{0});
                let raw:String=w.probe_mount(|m|m.pair().1.db.query_row(
                    "SELECT CASE WHEN id='large' THEN json_set(CAST(json AS TEXT),?1,3.25)
                    ELSE json_set(CAST(json AS TEXT),?1,-3.25,'$.amount',-4) END FROM reports WHERE id=?2",
                    params![path,name],|r|r.get(0)).unwrap());
                publish(&w,IsolatedEdit::Document(name,&raw));
            }
        }
        let wc=sample(&w,n,name,ts,changes);
        assert_eq!((wc.root_commits,wc.first_imports),(1,0));
        let (ts,changes)=begin(&r);
        r.sync().unwrap();
        let rc=sample(&r,n,name,ts,changes);
        let after=records_tests::object_sizes(&root.join("new"));
        // Store::write reads the published bytes back. Both transfers must
        // equal exactly the newly created payloads, with no unrelated pages.
        let created:Vec<_>=after.iter().filter(|(k,_)|!sizes.contains_key(*k)).map(|(_,v)|*v).collect();
        println!("FILES9 {}",serde_json::json!({"phase":name,"sizes":created,"n":n}));
        assert!(!created.is_empty() && created.len()<=5);
        let bytes=created.iter().sum::<u64>();
        assert_eq!((wc.data_read,wc.data_written,rc.data_read),(bytes,bytes,bytes));
        assert_eq!((wc.data_files_read,wc.data_files_written,rc.data_files_read),
            (created.len(),created.len(),created.len()));
        assert_eq!((rc.data_written,rc.first_imports,rc.root_commits),(0,0,0));
        assert_eq!(wc.data_written,rc.data_read);
        assert_eq!(unchanged(&r),before);
        w.probe_mount(|a|r.probe_mount(|b| {
            let (l,rr)=(&a.pair().1,&b.pair().1);
            assert_eq!(l.local().unwrap(),rr.local().unwrap());
            records_tests::compare(&l.db,&rr.db);
            records_tests::compare_index(&l.db,&rr.db);
            if matches!(name,"day"|"month"|"week"|"large") {
                let idx=if name=="large" {n/2}else{0};
                let value:f64=rr.db.query_row("SELECT amount FROM report_rows WHERE report_id=?1 AND row_index=?2",
                    params![name,idx],|r|r.get(0)).unwrap();
                assert_eq!(value,if name=="large"{3.25}else{-3.25});
            }
        }));
    }
    expect(&r,DAY,160.,2);
    expect(&r,NEXT,60.,2);
    r.probe_mount(|m| {
        let db=&m.pair().1.db;
        assert_eq!(sql(db,"SELECT count(*) FROM metric_report_values WHERE report_id='first' AND value=2.25"),1);
        assert_eq!(sql(db,"SELECT count(*) FROM kv WHERE name='settings' AND CAST(json AS TEXT) LIKE '%Новое имя%'"),1);
        assert_eq!(sql(db,"SELECT count(*) FROM report_source_diagnostic_links"),2);
        assert_eq!(sql(db,"SELECT count(*) FROM daily_report_part_rows WHERE day='2024-01-05' AND amount=3.75"),1);
    });
}

#[test]
fn runtime_confirmed_day_part_add_replace_cancel_and_remove_both() {
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    let initial=fixture(root,0);
    let w=start(root,"w",&initial);
    let r=start(root,"r",&initial);
    let date="2024-01-19";
    let ids=[source(&w,0),source(&w,1)];
    let rows=[parts_tests::value("Крепёж Ω",None,Some(13.)),
        parts_tests::value("Крепёж Ω",Some(0.),Some(0.))];
    let replaced=[parts_tests::value("Крепёж Ω",Some(0.),Some(-0.25))];
    let first=session(&w);
    let p=w.isolated_prepare(&first,IsolatedEdit::Replace(contribution(date,&ids[0],&rows),None)).unwrap();
    w.isolated_cancel(&first,&p.ticket).unwrap();
    assert_eq!(w.status().unwrap().generation,Some(2));
    assert!(w.isolated_resume(&first,&p.ticket).is_err());
    for (i,id) in ids.iter().enumerate() {
        let token=session(&w);
        let rev=w.probe_mount(|m|m.pair().0.revision().unwrap());
        assert!(w.apply_shared_day_part(Some(&token),rev,&contribution(date,id,&rows),true).is_err());
        let p=w.isolated_prepare(&token,IsolatedEdit::Replace(contribution(date,id,&rows),None)).unwrap();
        approve(&w,&p);
        assert!(w.apply_shared_day_part(Some(&token),rev+1,&contribution(date,id,&rows),true).is_err());
        assert!(w.apply_shared_day_part(Some(&token),rev,&contribution(date,id,&replaced),true).is_err());
        if i==1 { assert!(w.apply_shared_day_part(Some(&token),rev,&contribution(date,id,&rows),false).is_err()); }
        assert_eq!(w.apply_shared_day_part(Some(&token),rev,&contribution(date,id,&rows),true).unwrap(),PartChange::Published);
        r.sync().unwrap();
        r.probe_mount(|m|{
            let db=&m.pair().1.db;
            assert_eq!(sql(db,"SELECT count(*) FROM daily_report_part_rows WHERE day='2024-01-19' AND count IS NULL"),1+i as i64);
            assert_eq!(sql(db,"SELECT count(*) FROM daily_report_part_rows WHERE day='2024-01-19' AND count=0"),1+i as i64);
        });
    }
    for id in &ids {
        let mut part=contribution(date,id,&replaced);
        part.file_sha256=[75;32];
        publish(&w,IsolatedEdit::Replace(part,None));
    }
    r.sync().unwrap();
    expect(&r,date,-0.5,2);
    for id in &ids {
        publish(&w,IsolatedEdit::Remove(date,id));
        r.sync().unwrap();
    }
    r.probe_mount(|m|{
        let db=&m.pair().1.db;
        assert_eq!(sql(db,"SELECT count(*) FROM reports WHERE period_start='2024-01-19'"),0);
        assert_eq!(sql(db,"SELECT count(*) FROM daily_report_parts WHERE day='2024-01-19'"),0);
    });
    expect(&r,DAY,160.,2);
    expect(&r,NEXT,60.,2);
}

#[test]
fn runtime_disconnect_race_read_only_and_no_ambient_access() {
    use std::sync::{Arc,Barrier};
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    let initial=fixture(root,0);
    let rt=start(root,"r",&initial);
    let token=session(&rt);
    assert!(Runtime::new_isolated(root.join("r"),grant(root,"r",&initial),false).is_err());
    assert!(rt.isolated_prepare(&token,IsolatedEdit::Remove(DAY,&source(&rt,0))).is_err());
    assert!(rt.scheduled_backup(Some(&token),Some(true)).is_err());
    assert!(rt.set_snapshot_retention(&token,true).is_err());
    assert!(rt.preview_reset(&token).is_err());
    assert!(rt.grant(root.join("src/legacy")).is_err());
    assert!(rt.connect(&root.join("new")).is_err());
    assert!(rt.disconnect(Some("stale")).is_err());
    let old=token.clone();
    let rt=Arc::new(rt);
    let barrier=Arc::new(Barrier::new(2));
    let other=rt.clone();
    let gate=barrier.clone();
    let race=std::thread::spawn(move||{
        gate.wait();
        assert!(other.execute(Some(&old),Access::Read,|_| -> Result<()> {
            other.sync().unwrap();
            panic!("reentrant callback executed");
        }).is_err());
    });
    barrier.wait();
    let disabled=rt.disconnect(Some(&token)).unwrap();
    race.join().unwrap();
    assert_eq!(disabled.mode,"isolated");
    assert!(!disabled.available && disabled.folder.is_none());
    assert!(rt.isolated_read(&session(&rt),&day(DAY),true).is_err());
    rt.grant(root.join("new")).unwrap();
    rt.connect(&root.join("new")).unwrap();
    assert_ne!(token,session(&rt));
    assert!(rt.isolated_read(&token,&day(DAY),true).is_err());
    assert!(rt.execute_cached_read(Some(&token),None,|_| -> std::result::Result<(),_>{panic!()}).is_err());
    expect(&rt,DAY,160.,2);
}

#[test]
fn runtime_offline_checkpoint_freeze_repair_and_profile_guards() {
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    author_tests::source(root,0);
    let plan=author_tests::stage(root).unwrap();
    let initial=&plan.initial;
    let folder=root.join("new");
    fs::create_dir(root.join("early")).unwrap();
    let early=choose(root,"early",initial);
    assert!(early.connect(&folder).is_err());
    assert!(!early.status().unwrap().available);
    drop(early);
    plan.cutover(&root.join("cache"),migration::Stop::None).unwrap();
    let rt=start(root,"w",initial);
    let old=session(&rt);
    drop(rt);
    for i in 0..4 {
        let mut grant=grant(root,"w",initial);
        match i { 0=>grant.principal+=1,1=>grant.epoch+=1,2=>grant.database=[62;16],_=>grant.profile+=1 }
        assert!(Runtime::new_isolated(root.join("w"),grant,false).is_err());
    }
    let head=fs::read(folder.join(HEAD)).unwrap();
    fs::remove_file(folder.join(HEAD)).unwrap();
    let rt=choose(root,"w",initial);
    assert!(rt.connect(&folder).is_err());
    assert!(!rt.status().unwrap().available && !rt.status().unwrap().pending);
    assert!(rt.isolated_read(&old,&day(DAY),true).is_err());
    let token=session(&rt);
    let stale=rt.isolated_read(&token,&day(DAY),true).unwrap();
    assert_eq!(stale["digest"],initial.id().unwrap());
    assert_eq!(stale["stale"],true);
    assert!(rt.isolated_read(&token,&day(DAY),false).is_err());
    assert!(rt.isolated_prepare(&token,IsolatedEdit::Cell("first",0,"hours",1.)).is_err());
    fs::write(folder.join(HEAD),head).unwrap();
    rt.sync().unwrap();
    for name in [migration::ACTIVE,GUARD,HEAD] {
        let path=folder.join(name);
        let bytes=fs::read(&path).unwrap();
        let bad=if name==GUARD {seal(b'R',&initial.identity).unwrap()} else {b"unrecognized".to_vec()};
        fs::write(&path,bad).unwrap();
        let (ts,p)=begin(&rt);
        assert!(rt.sync().is_err());
        assert!(!rt.status().unwrap().available);
        assert!(rt.execute(Some(&token),Access::Write,|_|->Result<()>{panic!()}).is_err());
        assert_eq!(sample(&rt,0,name,ts,p).first_imports,0);
        fs::write(&path,bytes).unwrap();
        rt.sync().unwrap();
    }
    let lease=lock_publication(&directory(&folder).unwrap()).unwrap();
    assert!(rt.sync().is_err());
    rt.probe_mount(|m|assert!(m.pair().1.store.collect().is_err()));
    drop(lease);
    rt.sync().unwrap();
    let id=source(&rt,0);
    rt.probe_mount(|m|m.pair().1.store.freeze(initial).unwrap());
    assert!(rt.sync().is_err());
    assert_eq!(rt.isolated_read(&session(&rt),&day(DAY),true).unwrap()["stale"],true);
    assert!(rt.parts_import_sources(&session(&rt)).is_err(),"unlabelled stale source list");
    assert!(rt.isolated_prepare(&session(&rt),IsolatedEdit::Remove(DAY,&id)).is_err());
}

#[test]
fn runtime_corruption_never_triggers_hidden_full_reload() {
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    let initial=fixture(root,0);
    let w=start(root,"w",&initial);
    let r=start(root,"r",&initial);
    let folder=root.join("new");
    let prior=records_tests::object_sizes(&folder);
    publish(&w,IsolatedEdit::Cell("first",0,"hours",7.25));
    let after=records_tests::object_sizes(&folder);
    let key=after.keys().find(|s|!prior.contains_key(*s)).unwrap();
    let path=folder.join(OBJECTS).join(key);
    let bytes=fs::read(&path).unwrap();
    for bad in [false,true] {
        if bad { fs::write(&path,b"corrupt").unwrap(); } else { fs::remove_file(&path).unwrap(); }
        assert!(r.sync().is_err());
        assert_eq!(r.status().unwrap().generation,Some(2));
        let read=r.isolated_read(&session(&r),&day(DAY),true).unwrap();
        assert_eq!(read["stale"],true);
        assert_eq!(read["digest"],initial.id().unwrap());
    }
    fs::write(&path,bytes).unwrap();
    r.sync().unwrap();
    let real=r.probe_mount(|m|m.pair().1.local().unwrap());
    let mut impostor=real.clone();
    impostor.operation="7".repeat(64);
    r.probe_mount(|m| {
        let s=&m.pair().1.store;
        let id=s.put(b'C',&encode(b'C',&impostor).unwrap()).unwrap();
        s.write(&s.folder.join(HEAD),&seal(b'H',&id).unwrap(),false,true).unwrap();
    });
    assert!(r.sync().is_err());
    fs::write(folder.join(HEAD),seal(b'H',&real.id().unwrap()).unwrap()).unwrap();
    r.sync().unwrap();
    let db=r.probe_mount(|m|m.pair().0.db_path());
    r.probe_mount(|m|{
        m.pair().1.store.take_counts();
        m.pair().1.db.execute("DELETE FROM daily_report_part_rows WHERE day=?1",[DAY]).unwrap();
    });
    assert!(r.sync().is_err());
    assert!(r.isolated_read(&session(&r),&day(DAY),true).is_err());
    r.probe_mount(|m|assert_eq!(m.pair().1.store.take_counts().first_imports,0));
    drop(r);
    assert!(Runtime::new_isolated(root.join("r"),grant(root,"r",&initial),false).is_err());
    let local=Connection::open(&db).unwrap();
    local.execute_batch("UPDATE v2_valid SET dirty=0; UPDATE state SET marker=x'01'").unwrap();
    drop(local);
    assert!(Runtime::new_isolated(root.join("r"),grant(root,"r",&initial),false).is_err());
    fs::remove_file(&db).unwrap();
    assert!(Runtime::new_isolated(root.join("r"),grant(root,"r",&initial),false).is_err());
    assert!(!db.exists());
}

#[test]
fn runtime_conflicting_confirm_no_rebase_and_negative_io_control() {
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    let initial=fixture(root,0);
    let w=start(root,"w",&initial);
    let mut auth=grant(root,"r",&initial);
    auth.writable=true;
    let r=Runtime::new_isolated(root.join("r"),auth,true).unwrap();
    r.grant(root.join("new")).unwrap();
    r.connect(&root.join("new")).unwrap();
    let other=source(&r,1);
    let token=session(&r);
    let p=r.isolated_prepare(&token,IsolatedEdit::Remove(DAY,&other)).unwrap();
    publish(&w,IsolatedEdit::Amount{day:DAY,source:&source(&w,0),ordinal:0,value:130.,file:[77;32]});
    assert!(r.isolated_confirm(&token,&p.ticket,ALL,Some(&other)).is_err());
    assert!(!r.status().unwrap().available);
    assert!(r.status().unwrap().pending);
    r.isolated_cancel(&token,&p.ticket).unwrap();
    expect(&r,DAY,190.,2);
    let token=session(&r);
    let p=r.isolated_prepare(&token,IsolatedEdit::Remove(NEXT,&other)).unwrap();
    approve(&r,&p);
    publish(&w,IsolatedEdit::Cell("first",0,"hours",4.5));
    assert!(r.isolated_resume(&token,&p.ticket).is_err());
    assert!(r.status().unwrap().pending);
    r.isolated_cancel(&token,&p.ticket).unwrap();
    expect(&r,NEXT,60.,2);
    let (ts,prior)=begin(&r);
    r.sync().unwrap();
    r.probe_mount(|m| {
        let s=&m.pair().1.store;
        let sizes=records_tests::object_sizes(&s.folder);
        let (name,size)=sizes.first_key_value().unwrap();
        assert_eq!(s.read(&s.folder.join(OBJECTS).join(name),true).unwrap().len() as u64,*size);
    });
    let bad=sample(&r,0,"negative-extra-payload",ts,prior);
    assert!(bad.data_read>0 && bad.data_files_read==1);
}

fn single_day_options() -> PartsWorkbook {
    use analiz_import_core::{LegacyOptions, TripleMapping};
    PartsWorkbook::Legacy { options: LegacyOptions {
        sheet: "xl/worksheets/sheet1.xml".into(), kind: "day".into(), start: DAY.into(),
        organizations: ["СМУ16".into(), "АВТО".into(), "ТРАК".into(), "ЦЕНТР".into()],
        period_dates: Some(vec![DAY.into()]),
        mappings: Some(vec![TripleMapping { header_row: 1, work_col: 1, count_col: 2, amount_col: 3 }]),
    }}
}

fn workbook_flags() -> PartsImportConfirmation {
    PartsImportConfirmation {
        accept_updated_clients: false, replace_part: true, accept_other_source: true, accept_quality: true }
}

// Compare durable state as well as connection work. total_changes includes
// writes that would otherwise be invisible after a successful rollback.
fn unchanged_after_rejection<T>(rt: &Runtime, name: &str, action: impl FnOnce() -> Result<T>) {
    let snapshot = || rt.probe_mount(|m| {
        let c = &m.pair().1;
        let facts = digest(&c.db, "SELECT * FROM daily_report_part_rows ORDER BY day,source_id,row_no");
        let journal = digest(&c.db, "SELECT * FROM author_draft");
        let state = digest(&c.db, "SELECT * FROM state");
        let receipts = digest(&c.db, "SELECT * FROM author_receipt ORDER BY operation");
        (c.local().unwrap(), c.store.tip().unwrap(), facts, journal, state, receipts,
            records_tests::object_sizes(&c.store.folder))
    });
    let before = snapshot();
    let (_, total) = begin(rt);
    assert!(action().is_err(), "{name} unexpectedly accepted");
    let (changes, counts) = rt.probe_mount(|m| {
        let c = &m.pair().1;
        (c.db.total_changes() - total, c.store.take_counts())
    });
    assert_eq!(before, snapshot(), "persisted state changed in {name}");
    println!("DENY10 {}", serde_json::json!({"case":name, "sql":changes, "counts":counts,
        "local":before.0.number, "shared":before.1.number, "unchanged":true}));
    assert_eq!((counts.local_commits, counts.journal_commits, counts.root_commits), (0,0,0));
    assert_eq!((counts.data_written, counts.meta_written, counts.local_writes), (0,0,0));
    assert_eq!(changes, 0, "rejection performed write statements in {name}");
}

#[test]
fn runtime_xlsx_same_payload_cannot_cross_profile_folder_or_epoch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let first = root.join("one");
    let second = root.join("two");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    tests::source(&first.join("src"), 100);
    let make = |base: &Path, epoch| {
        for dir in ["cache", "new", "vault", "w", "r"] { fs::create_dir(base.join(dir)).unwrap(); }
        let id = Identity { epoch, ..author_tests::identity() };
        let plan = migration::stage(&first.join("src/legacy"), &base.join("new"),
            &base.join("vault"), &base.join("cache"), id).unwrap();
        plan.cutover(&base.join("cache"), migration::Stop::None).unwrap();
        plan
    };
    let plan = make(&first, 12);
    let a = plan.initial.clone();
    let path = root.join("shared-input.xlsx");
    tests::write_book(&path, "СМУ16", 10, 130, 40);
    let file = path.to_str().unwrap();
    let opts = single_day_options();
    let flags = workbook_flags();
    let old = start(&first, "w", &a);
    let original = session(&old);
    let id = source(&old, 0);
    let first_review = old.preview_parts_import(&original, file, &opts, &id).unwrap();
    let ticket = old.isolated_review(&original).unwrap();
    assert!(old.disconnect(Some(&original)).is_err());
    old.isolated_cancel(&original, &ticket.ticket).unwrap();
    old.disconnect(Some(&original)).unwrap();
    drop(old);
    let reopened = start(&first, "w", &a);
    let fresh = session(&reopened);
    assert_ne!(fresh, original);
    unchanged_after_rejection(&reopened, "reopened-old-session", ||
        reopened.apply_parts_import(&original, file, &opts, &id, &first_review.review_token, &flags));
    let again = reopened.preview_parts_import(&fresh, file, &opts, &id).unwrap();
    let other = reopened.isolated_review(&fresh).unwrap();
    assert_ne!(again.review_token, first_review.review_token);
    unchanged_after_rejection(&reopened, "reopened-old-ticket", ||
        reopened.isolated_confirm(&fresh, &ticket.ticket, ALL, Some(&id)));
    reopened.isolated_cancel(&fresh, &other.ticket).unwrap();
    reopened.disconnect(Some(&fresh)).unwrap();
    drop(reopened);
    plan.rollback(&first.join("cache"), migration::Stop::None).unwrap();
    let b = make(&second, 13).initial;
    assert_eq!((a.number, a.identity.database, &a.root), (b.number, b.identity.database, &b.root));
    assert_ne!(a.identity.epoch, b.identity.epoch);
    let rt = start(&second, "w", &b);
    let token = session(&rt);
    assert_eq!(id, source(&rt, 0));
    let apply = |review: &str| rt.apply_parts_import(&token, file, &opts, &id, review, &flags);
    unchanged_after_rejection(&rt, "foreign-no-draft", || apply(&first_review.review_token));
    let valid = rt.preview_parts_import(&token, file, &opts, &id).unwrap();
    let p = rt.isolated_review(&token).unwrap();
    assert_eq!(ticket.sources, p.sources);
    assert_eq!(ticket.selected, p.selected);
    assert_eq!(ticket.changes, p.changes);
    assert_eq!(first_review.revision, valid.revision);
    assert_eq!(first_review.sample_days[0].combined_amount, valid.sample_days[0].combined_amount);
    assert_ne!(ticket.operation, p.operation);
    assert_ne!(valid.review_token, first_review.review_token);
    unchanged_after_rejection(&rt, "foreign-typed-ticket", ||
        rt.isolated_confirm(&token, &ticket.ticket, ALL, Some(&id)));
    approve(&rt, &p);
    unchanged_after_rejection(&rt, "foreign-xlsx-approved-here", || apply(&first_review.review_token));
    unchanged_after_rejection(&rt, "foreign-second-review", || apply(&again.review_token));
    unchanged_after_rejection(&rt, "wrong-source-confirm", ||
        rt.apply_parts_import(&token, file, &opts, &source(&rt,1), &valid.review_token, &flags));
    expect(&rt, DAY, 160., 2);
    apply(&valid.review_token).unwrap();
    expect(&rt, DAY, 190., 2);
    expect(&rt, NEXT, 60., 2);
    assert_eq!(rt.status().unwrap().generation, Some(3));
    unchanged_after_rejection(&rt, "already-published", || apply(&valid.review_token));
    let retired = choose(&first,"w",&a);
    assert!(retired.connect(&first.join("new")).is_err());
    assert_eq!(retired.isolated_read(&session(&retired),&day(DAY),true).unwrap()["aggregate"]["amount"],160.);
}

#[test]
fn runtime_xlsx_generation_change_refuses_before_sql() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let initial = fixture(root, 0);
    let a = start(root, "w", &initial);
    let mut second = grant(root, "r", &initial);
    second.writable = true;
    let b = Runtime::new_isolated(root.join("r"), second, true).unwrap();
    b.grant(root.join("new")).unwrap();
    b.connect(&root.join("new")).unwrap();
    let path = root.join("input.xlsx");
    tests::write_book(&path, "СМУ16", 10, 130, 40);
    let file = path.to_str().unwrap();
    let token = session(&a);
    let id = source(&a, 0);
    let opts = single_day_options();
    let flags = workbook_flags();
    let review = a.preview_parts_import(&token,file,&opts,&id).unwrap();
    let p = a.isolated_review(&token).unwrap();
    publish(&b, IsolatedEdit::Cell("first",0,"hours",4.75));
    unchanged_after_rejection(&a, "stale-generation", ||
        a.apply_parts_import(&token,file,&opts,&id,&review.review_token,&flags));
    unchanged_after_rejection(&a, "stale-confirm", ||
        a.isolated_confirm(&token,&p.ticket,ALL,Some(&id)));
    assert!(a.status().unwrap().pending && !a.status().unwrap().available);
    a.isolated_cancel(&token,&p.ticket).unwrap();
    expect(&a, DAY, 160., 2);
    let current = session(&a);
    let current_review = a.preview_parts_import(&current,file,&opts,&id).unwrap();
    approve(&a, &a.isolated_review(&current).unwrap());
    a.apply_parts_import(&current,file,&opts,&id,&current_review.review_token,&flags).unwrap();
    b.sync().unwrap();
    expect(&b, DAY, 190., 2);
    assert_eq!(b.status().unwrap().generation, Some(4));
}

#[test]
fn runtime_xlsx_pending_role_and_lost_ack() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let initial = fixture(root, 0);
    let w = start(root, "w", &initial);
    let r = start(root, "r", &initial);
    let token = session(&w);
    let id = source(&w, 0);
    let opts = single_day_options();
    let flags = workbook_flags();
    let path = root.join("private.xlsx");
    tests::write_book(&path, "СМУ16", 10, 130, 40);
    let file = path.to_str().unwrap();
    unchanged_after_rejection(&r, "read-only", ||
        r.preview_parts_import(&session(&r), file, &opts, &id));
    let preview = || w.preview_parts_import(&token, file, &opts, &id);
    let workbook = preview().unwrap();
    let p = w.isolated_review(&token).unwrap();
    unchanged_after_rejection(&w, "already-pending", preview);
    approve(&w, &p);
    let apply = || w.apply_parts_import(&token, file, &opts, &id, &workbook.review_token, &flags);
    let guard = root.join("new").join(GUARD);
    let bytes = fs::read(&guard).unwrap();
    let (_, total) = begin(&w);
    fs::write(&guard, seal(b'R', &initial.identity).unwrap()).unwrap();
    assert!(apply().is_err());
    fs::write(&guard, bytes).unwrap();
    w.probe_mount(|m| {
        let c = &m.pair().1;
        assert_eq!(c.db.total_changes(), total);
        assert_eq!(c.local().unwrap(), initial);
        assert_eq!(c.store.tip().unwrap(), initial);
        let counts = c.store.take_counts();
        assert_eq!((counts.journal_commits, counts.root_commits, counts.local_commits), (0,0,0));
    });
    assert!(!w.status().unwrap().available);
    unchanged_after_rejection(&w, "stale-after-role", apply);
    w.isolated_cancel(&token, &p.ticket).unwrap();
    let current = preview().unwrap();
    let next = w.isolated_review(&token).unwrap();
    assert_ne!(next.operation, p.operation);
    approve(&w, &next);
    unchanged_after_rejection(&w, "cancelled-same-session", apply);
    w.probe_mount(|m| m.pair().1.store.fault.set(Fault::LostAck));
    let submit = || w.apply_parts_import(&token, file, &opts, &id, &current.review_token, &flags);
    assert!(submit().err().unwrap().contains("LostAck"));
    assert!(w.status().unwrap().pending);
    unchanged_after_rejection(&w, "lost-ack-retry", submit);
    drop(w);
    let w = choose(root, "w", &initial);
    assert!(w.connect(&root.join("new")).is_err());
    let token = session(&w);
    let restored = w.isolated_review(&token).unwrap();
    assert!(restored.approved);
    assert_eq!(restored.operation, next.operation);
    assert_ne!(restored.ticket, next.ticket);
    unchanged_after_rejection(&w, "restored-xlsx", ||
        w.apply_parts_import(&token, file, &opts, &id, &current.review_token, &flags));
    unchanged_after_rejection(&w, "restored-typed-ticket", ||
        w.isolated_resume(&token, &next.ticket));
    let (ts, before) = begin(&w);
    w.isolated_resume(&token, &restored.ticket).unwrap();
    let counts = sample(&w, 0, "xlsx-recover", ts, before);
    assert_eq!((counts.root_commits, counts.data_written), (0,0));
    unchanged_after_rejection(&w, "resolved-twice", ||
        w.isolated_resume(&session(&w), &restored.ticket));
    r.sync().unwrap();
    for rt in [&w, &r] {
        expect(rt, DAY, 190., 2);
        expect(rt, NEXT, 60., 2);
        assert_eq!(rt.status().unwrap().generation, Some(3));
        assert!(!rt.status().unwrap().pending);
    }
}

#[test]
fn runtime_native_bound_workbook_and_receive_only_recovery() {
    use crate::storage::shared_runtime::IsolatedCommands;
    let stand = tempfile::tempdir().unwrap();
    let root = stand.path();
    let initial = fixture(root, 0);
    let opts = single_day_options();
    let flags = workbook_flags();
    for n in 1..=2 {
        fs::create_dir(root.join(format!("profile-{n}"))).unwrap();
    }
    let enroll = |role: &str, create| {
        IsolatedCommands::bind(&stand, grant(root, role, &initial), create).unwrap()
    };
    let other = tempfile::tempdir().unwrap();
    assert!(IsolatedCommands::bind(&other, grant(root, "w", &initial), true).is_err());
    let mut w = enroll("w", true);
    let mut r = enroll("r", true);
    assert!(w.test_runtime().desktop_route().is_err());
    w.connect().unwrap();
    r.connect().unwrap();
    assert!(w.connect().is_err());
    let state = w.status().unwrap();
    assert!(state.folder.is_none() && state.available);
    let old = state.workspace_token;
    let reader = r.status().unwrap().workspace_token;
    let filter = day(DAY);
    assert_eq!(r.read(&reader, &filter, false).unwrap()["aggregate"]["amount"], 160.);
    let sources = w.sources(&old).unwrap();
    let id = &sources[0].id;
    let file = root.join("input.xlsx");
    tests::write_book(&file, "СМУ16", 10, 130, 40);
    assert!(r.preview(&reader, &opts, id).is_err());
    let review = w.preview(&old, &opts, id).unwrap();
    let p = w.review(&old).unwrap();
    assert!(w.test_runtime().desktop_route().is_err());
    assert!(w.apply(&old, &opts, id, &review.review_token, &flags).is_err());
    assert!(w.confirm(&old, &p.ticket, ALL, &sources[1].id).is_err());
    w.confirm(&old, &p.ticket, ALL, id).unwrap();
    assert!(w.recover(&old, &p.ticket).is_err());
    assert!(w.disconnect(&old).is_err());
    drop(w);

    // Confirmation was saved. Restart cannot turn it into a publication.
    let mut w = enroll("w", false);
    assert!(w.connect().is_err());
    let fresh = w.status().unwrap().workspace_token;
    let restored = w.review(&fresh).unwrap();
    assert_eq!(p.operation, restored.operation);
    assert!(w.recover(&fresh, &restored.ticket).is_err());
    assert!(w.apply(&fresh, &opts, id, &review.review_token, &flags).is_err());
    r.sync(&reader).unwrap();
    assert_eq!(r.status().unwrap().generation, Some(2));
    w.cancel(&fresh, &restored.ticket).unwrap();
    assert!(w.preview(&old, &opts, id).is_err());
    let valid = w.preview(&fresh, &opts, id).unwrap();
    let current = w.review(&fresh).unwrap();
    w.confirm(&fresh, &current.ticket, ALL, id).unwrap();
    let data = fs::read(&file).unwrap();
    fs::remove_file(&file).unwrap();
    assert!(w.apply(&fresh, &opts, id, &valid.review_token, &flags).is_err());
    fs::write(&file, data).unwrap();
    assert!(w.apply(&fresh, &opts, id, &review.review_token, &flags).is_err());
    w.test_runtime().probe_mount(|m| m.pair().1.store.fault.set(Fault::LostAck));
    assert!(w.apply(&fresh, &opts, id, &valid.review_token, &flags).err().unwrap().contains("LostAck"));
    drop(w);
    let mut w = enroll("w", false);
    assert!(w.connect().is_err());
    let after = w.status().unwrap().workspace_token;
    let accepted = w.review(&after).unwrap();
    assert!(accepted.approved && accepted.operation == current.operation);
    assert!(w.recover(&after, &current.ticket).is_err());
    let (ts, start) = begin(w.test_runtime());
    w.recover(&after, &accepted.ticket).unwrap();
    let counts = sample(w.test_runtime(), 0, "bound-recover", ts, start);
    assert_eq!((counts.root_commits, counts.data_written), (0, 0));
    assert!(w.recover(&after, &accepted.ticket).is_err());
    r.sync(&reader).unwrap();
    assert!(r.read(&reader, &filter, false).is_err());
    for client in [&w, &r] {
        let state = client.status().unwrap();
        assert!(state.available && !state.pending && state.generation == Some(3));
        let token = &state.workspace_token;
        assert_eq!(client.read(token, &filter, false).unwrap()["aggregate"]["amount"], 190.);
        assert_eq!(client.read(token, &day(NEXT), false).unwrap()["aggregate"]["amount"], 60.);
    }
    w.disconnect(&w.status().unwrap().workspace_token).unwrap();
    assert!(w.test_runtime().desktop_route().is_err());
    let ordinary = Runtime::new(root.join("personal")).unwrap();
    assert!(ordinary.desktop_route().is_ok());
}

#[test]
fn runtime_xlsx_checks_seal_before_opening_input() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let initial = fixture(root, 0);
    let w = start(root, "w", &initial);
    let token = session(&w);
    let id = source(&w, 0);
    let path = root.join("one.xlsx");
    let alias = root.join("two.xlsx");
    tests::write_book(&path, "СМУ16", 10, 130, 40);
    fs::copy(&path, &alias).unwrap();
    let file = path.to_str().unwrap();
    let opts = single_day_options();
    let flags = workbook_flags();
    let valid = w.preview_parts_import(&token, file, &opts, &id).unwrap();
    let p = w.isolated_review(&token).unwrap();
    approve(&w, &p);
    unchanged_after_rejection(&w, "repeated-approval", ||
        w.isolated_confirm(&token, &p.ticket, ALL, Some(&id)));
    let check = |name: &str, file: &str, options: &PartsWorkbook, review: &str| {
        unchanged_after_rejection(&w, name, || {
            let result = w.apply_parts_import(&token, file, options, &id, review, &flags);
            assert!(matches!(&result, Err(e) if e.contains("не относится к этой операции")));
            result
        });
    };
    check("same-data-another-file", alias.to_str().unwrap(), &opts, &valid.review_token);
    let mut other = single_day_options();
    if let PartsWorkbook::Legacy { options } = &mut other {
        options.organizations[1] = "Другое".into();
    }
    check("different-options", file, &other, &valid.review_token);
    fs::remove_file(&path).unwrap();
    check("invalid-before-file-open", file, &opts, &"b".repeat(64));
    let error = w.apply_parts_import(&token, file, &opts, &id, &valid.review_token, &flags)
        .err().unwrap();
    assert!(!error.contains("не относится к этой операции"));
    fs::copy(&alias, &path).unwrap();
    w.apply_parts_import(&token, file, &opts, &id, &valid.review_token, &flags).unwrap();
    expect(&w, DAY, 190., 2);
}

// Exercise real migration before starting installed diagnostic clients. Only
// the dedicated CI harness requests transfer of ownership of a fresh TempDir.
// No directory, role, database or input is taken from the renderer.
#[test]
fn provision_installed_generation_fixture() {
    let tmp = tempfile::Builder::new().prefix("analiz-db15-").tempdir().unwrap();
    let dir = tmp.path();
    let initial = fixture(dir, 0);
    assert_eq!(initial.number, 2);
    let id = initial.id().unwrap();
    for leaf in ["writer", "reader", "peer"] {
        fs::create_dir(dir.join(leaf)).unwrap();
    }
    let rt = start(dir, "r", &initial);
    expect(&rt, DAY, 160., 2);
    expect(&rt, NEXT, 60., 2);
    drop(rt);
    tests::write_book(&dir.join("input.xlsx"), "СМУ16", 10, 130, 40);
    if std::env::var("ANALIZ_TEST_EXPORT_V2").as_deref() == Ok("temporary-install") {
        let proof = serde_json::json!({"root":dir,"pin":id,"database":initial.identity.database,
            "epoch":initial.identity.epoch});
        let _owned_by_runner = tmp.keep();
        println!("ANALIZ_FIXTURE={proof}");
    }
}
