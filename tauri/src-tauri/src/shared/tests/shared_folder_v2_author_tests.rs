use super::*;
use author::{Access,Preview,Request,prepare,inspect,confirm,resume,cancel};
use migration::{Plan,Stop,business};
use parts_tests::{apply,value,source_id,check_equal_total,expect_api,revision};
use records_tests::{seed,large,sql,compare,compare_index,digest,YES};
use crate::storage::report_parts::{DayPart,PartRow};

const DAY:&str="2024-01-06";
const OTHER:&str="2024-01-07";

pub(super) fn access(profile:u64)->Access {
    Access{profile,principal:23,policy_revision:2,rights:15}
}

fn issue(s:&str)->String {
    format!(r#"[{{"sequence":1,"reason":"{s}","kind":"warning","organization":"СМУ16"}}]"#)
}

pub(super) fn source(root:&Path,n:usize) {
    tests::source(&root.join("src"),100);
    for dir in ["new","cache","vault","w","r","back","later"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    let old=Checkout::open(&root.join("src/legacy"),&root.join("cache")).unwrap();
    let mut db=old.storage.connect().unwrap();
    seed(&db,"mixed");
    if n!=0 { large(&db,n); parts_tests::history(&mut db,n,false); }
    apply(&mut db,DAY,1,&["СМУ16"],&[
        value("Keep",Some(10.),Some(100.)),value("Gone",Some(3.),Some(30.)),
    ],Some(&issue("first")),42).unwrap();
    let row=|work,count,amount|PartRow {
        organization:"АВТО",work,count:Some(count),amount:Some(amount),
    };
    apply(&mut db,DAY,2,&["АВТО"],&[
        row("Gone",6.,60.),row("Ноль 東京",0.,0.),row("Ноль 東京",0.,0.),
    ],None,43).unwrap();
    let p=old.snapshot.prepare_publication(&old.storage).unwrap();
    p.admit_parts(None).unwrap();
    p.publish().unwrap();
}

pub(super) fn identity()->Identity { Identity{database:[51;16],epoch:12} }

pub(super) fn stage(root:&Path)->Result<Plan> {
    migration::stage(&root.join("src/legacy"),&root.join("new"),&root.join("vault"),
        &root.join("cache"),identity())
}

pub(super) fn open(root:&Path,role:&str,new:bool)->(Storage,Client) {
    let s=migration::store(&root.join("new"),identity()).unwrap();
    parts::open(s,if role=="w" {1} else {2},&root.join(role),new).unwrap()
}

pub(super) fn ready(root:&Path,n:usize)->(Plan,Client,Storage,Client) {
    source(root,n);
    let old=Checkout::open(&root.join("src/legacy"),&root.join("cache")).unwrap();
    let p=stage(root).unwrap();
    p.cutover(&root.join("cache"),Stop::None).unwrap();
    let (_,mut w)=open(root,"w",true);
    let (storage,mut r)=open(root,"r",true);
    assert_eq!(w.sync().unwrap(),p.initial);
    assert_eq!(r.sync().unwrap(),p.initial);
    compare(&old.storage.connect().unwrap(),&r.db);
    compare_index(&w.db,&r.db);
    w.store.take_counts();
    r.store.take_counts();
    (p,w,storage,r)
}

pub(super) fn replace(w:&mut Client)->Preview {
    let id=source_id(&w.db,1);
    let rows=[value("Keep",Some(10.),Some(130.))];
    let part=DayPart{day:DAY,source_id:&id,file_sha256:[44;32],organizations:&["СМУ16"],rows:&rows};
    prepare(w,access(w.profile),Request::Replace(part,Some(&issue("second")))).unwrap()
}

fn approve(w:&Client,p:&Preview) {
    confirm(w,access(w.profile),p,YES,p.selected.as_deref()).unwrap();
}

#[test]
fn author_restart_before_publication() {
    let dir=tempfile::tempdir().unwrap();
    let root=dir.path();
    let (_,mut w,storage,mut r)=ready(root,0);
    let a=source_id(&w.db,1);
    let b=source_id(&w.db,2);
    let rev=revision(&w.db);
    check_equal_total(&w.db,&a,&b,true);
    expect_api(&storage,rev,190.,5);
    let before=business(&w.db,false).unwrap();
    let history="SELECT * FROM daily_report_parts WHERE day='2024-01-07' OR source_id=(
        SELECT id FROM report_data_sources WHERE slot=2) ORDER BY day,source_id";
    let saved=digest(&w.db,history);
    let p=replace(&mut w);
    assert_eq!(p.sources,[a.clone(),b.clone()]);
    assert_eq!(p.matches,[false,false]);
    assert!(p.required.other && p.required.ambiguous && p.required.quality && p.required.replace);
    assert_eq!(w.store.take_counts().data_written,0);
    let proof=inspect(&w,access(1)).unwrap();
    assert_eq!(proof.0,p);
    assert!(!proof.1);
    assert_eq!(business(&w.db,false).unwrap(),before);
    assert!(resume(&mut w,access(1),&p).is_err());
    drop(w);
    for _ in 0..2 {
        let (_,w)=open(root,"w",false);
        assert_eq!(inspect(&w,access(1)).unwrap(),proof);
        assert_eq!(w.db.total_changes(),0);
        assert_eq!(w.store.take_counts().data_written,0);
    }
    let (_,w)=open(root,"w",false);
    assert!(confirm(&w,access(1),&p,YES,Some(&b)).is_err());
    for no in [parts::Review{other:false,..YES},parts::Review{ambiguous:false,..YES},
            parts::Review{quality:false,..YES},parts::Review{replace:false,..YES}] {
        assert!(confirm(&w,access(1),&p,no,Some(&a)).is_err());
    }
    approve(&w,&p);
    drop(w);
    let (_,mut w)=open(root,"w",false);
    let saved_draft=inspect(&w,access(1)).unwrap();
    assert_eq!(saved_draft,(p.clone(),true,proof.2));
    let next=resume(&mut w,access(1),&p).unwrap();
    assert_eq!(next.operation,p.operation);
    assert_eq!(next.root.as_ref(),Some(&p.expected_root));
    assert_eq!(next.number,p.base.number+1);
    assert_eq!(r.sync().unwrap(),next);
    for db in [&w.db,&r.db] {
        check_equal_total(db,&a,&b,false);
        assert_eq!(digest(db,history),saved);
        assert_eq!(revision(db),rev+1);
    }
    compare(&w.db,&r.db);
    compare_index(&w.db,&r.db);
    expect_api(&storage,rev+1,190.,4);
    assert_eq!(r.sync().unwrap(),next);
    assert_eq!(sql(&w.db,"SELECT count(*) FROM author_receipt"),1);
    assert!(resume(&mut w,access(1),&p).is_err());
    assert_eq!(w.store.tip().unwrap(),next);
}

#[test]
fn author_stale_confirm_and_duplicate() {
    let tmp=tempfile::tempdir().unwrap();
    let (_,mut w,_,mut r)=ready(tmp.path(),0);
    let p=replace(&mut w);
    let id=p.selected.as_deref();
    assert!(prepare(&mut w,access(1),Request::Remove(DAY,id.unwrap())).is_err());
    assert_eq!(inspect(&w,access(1)).unwrap().0,p);
    for a in [access(2),Access{principal:1,..access(1)},Access{rights:0,..access(1)},
        Access{policy_revision:4,..access(1)}] {
        assert!(inspect(&w,a).is_err());
        assert!(confirm(&w,a,&p,YES,id).is_err());
    }
    for n in 0..8 {
        let mut fake=p.clone();
        match n {
            0=>fake.base.identity.epoch+=1,
            1=>fake.base.identity.database[1]^=1,
            2=>fake.base.number+=1,
            3=>fake.base.root=None,
            4=>fake.matches[0]=true,
            5=>fake.operation=hash(b"new nonce"),
            6=>fake.kind=author::DOC,
            _=>fake.sources.swap(0,1),
        }
        assert!(confirm(&w,access(1),&fake,YES,id).is_err());
    }
    let other=prepare(&mut r,access(2),Request::Cell("first",0,"hours",-2.75)).unwrap();
    approve(&r,&other);
    let next=resume(&mut r,access(2),&other).unwrap();
    assert!(confirm(&w,access(1),&p,YES,id).is_err());
    assert!(w.sync().is_err());
    cancel(&w,access(1),&p).unwrap();
    assert_eq!(w.sync().unwrap(),next);
    let fresh=replace(&mut w);
    assert_ne!(fresh.operation,p.operation);
    assert!(confirm(&w,access(1),&p,YES,id).is_err());
    approve(&w,&fresh);
    let q=replace(&mut r);
    approve(&r,&q);
    let head=resume(&mut r,access(2),&q).unwrap();
    assert_eq!(fresh.expected_root,q.expected_root);
    assert_ne!(fresh.operation,q.operation);
    assert!(resume(&mut w,access(1),&fresh).is_err());
    assert_eq!(w.local().unwrap(),next);
    cancel(&w,access(1),&fresh).unwrap();
    assert_eq!(w.sync().unwrap(),head);
    assert_eq!(sql(&w.db,"SELECT count(*) FROM author_receipt"),2);
    compare(&w.db,&r.db);
}

#[test]
fn author_lost_ack_invalid_cancel() {
    let dir=tempfile::tempdir().unwrap();
    let (_,mut w,_,mut r)=ready(dir.path(),0);
    let p=replace(&mut w);
    approve(&w,&p);
    assert!(w.retry().is_err());
    w.store.fault.set(Fault::LostAck);
    assert!(resume(&mut w,access(1),&p).is_err());
    let published=w.store.tip().unwrap();
    assert_eq!(published.operation,p.operation);
    assert_eq!(w.local().unwrap(),p.base);
    assert!(w.db.execute("UPDATE state SET pending=NULL",[]).is_err());
    assert!(cancel(&w,access(1),&p).is_err());
    assert_eq!(r.sync().unwrap(),published);
    let q=prepare(&mut r,access(2),Request::Cell("second",0,"units",2.5)).unwrap();
    approve(&r,&q);
    let next=resume(&mut r,access(2),&q).unwrap();
    drop(w);
    let (_,mut w)=open(dir.path(),"w",false);
    assert!(cancel(&w,access(1),&p).is_err());
    assert!(resume(&mut w,access(2),&p).is_err());
    assert_eq!(resume(&mut w,access(1),&p).unwrap(),next);
    assert_eq!(next.number,p.base.number+2);
    compare(&w.db,&r.db);
    compare_index(&w.db,&r.db);
    assert_eq!(w.store.take_counts().root_commits,0);
    assert!(inspect(&w,access(1)).is_err());
    assert_eq!(sql(&w.db,"SELECT count(*) FROM author_receipt"),1);
}

fn measured<T>(c:&mut Client,n:usize,phase:&str,f:impl FnOnce(&mut Client)->T)->T {
    let before=c.db.total_changes();
    let started=std::time::Instant::now();
    let value=f(c);
    let us=started.elapsed().as_micros();
    let changes=c.db.total_changes()-before;
    let counters=c.store.take_counts();
    let generation=c.local().unwrap().number;
    c.store.take_counts();
    let size=sql(&c.db,"SELECT page_count*page_size FROM pragma_page_count,pragma_page_size");
    println!("AUTHOR8 {}",serde_json::json!({"pid":std::process::id(),"n":n,"phase":phase,
        "us":us,"changes":changes,"generation":generation,"db":size,"c":counters}));
    value
}

#[test]
fn author_size_series_and_selected_occurrence() {
    let n:usize=std::env::var("ANALIZ_AUTHOR_SIZE").unwrap_or_else(|_|"25".into()).parse().unwrap();
    assert!(matches!(n,25|10000|100000));
    let root=tempfile::tempdir().unwrap();
    let (_,mut w,_,mut r)=ready(root.path(),n);
    let id=source_id(&w.db,1);
    let other=digest(&r.db,"SELECT * FROM daily_report_part_rows WHERE day='2024-01-07' ORDER BY source_id,row_no");
    for op in ["small","large","part"] {
        let before=records_tests::object_sizes(&w.store.folder);
        let base=w.local().unwrap();
        w.store.take_counts();
        let p=measured(&mut w,n,&format!("{op}-prepare"),|w| {
            if op=="part" {
                let q=author::read_row(w,access(1),"2024-01-05",&id,n/2).unwrap();
                prepare(w,access(1),Request::Amount(&q,3.75,[78;32])).unwrap()
            } else {
                let (doc,path,number)=if op=="small" { ("week","$.rows[0].amount".into(),-3.25) }
                    else { ("large",format!("$.rows[{}].amount",n/2),3.25) };
                let raw:String=w.db.query_row(
                    "SELECT json_set(CAST(json AS TEXT),?1,?2) FROM reports WHERE id=?3",
                    params![path,number,doc],|r|r.get(0)).unwrap();
                let input=if op=="small" {
                    w.db.query_row::<String,_,_>("SELECT json_set(?1,'$.amount',-4)",[&raw],|r|r.get(0)).unwrap()
                } else { raw };
                prepare(w,access(1),Request::Document(doc,&input)).unwrap()
            }
        });
        assert_eq!(before,records_tests::object_sizes(&w.store.folder));
        measured(&mut w,n,&format!("{op}-confirm"),|w| {
            let (seen,approved,changes)=inspect(w,access(1)).unwrap();
            assert!(!approved && !changes.is_empty());
            assert_eq!(seen,p);
            approve(w,&seen);
        });
        let next=measured(&mut w,n,&format!("{op}-publish"),|w|resume(w,access(1),&p).unwrap());
        assert_eq!(next.number,base.number+1);
        assert_eq!(measured(&mut r,n,&format!("{op}-read"),|r|r.sync().unwrap()),next);
        let after=records_tests::object_sizes(&w.store.folder);
        let created:Vec<_>=after.iter().filter(|(k,_)|!before.contains_key(*k)).map(|(_,v)|*v).collect();
        println!("FILES8 {}",serde_json::json!({"n":n,"op":op,"sizes":created}));
        assert!(!created.is_empty() && created.len()<=5);
        assert_eq!(digest(&r.db,"SELECT * FROM daily_report_part_rows WHERE day='2024-01-07' ORDER BY source_id,row_no"),other);
        compare(&w.db,&r.db);
        compare_index(&w.db,&r.db);
        if op=="part" {
            assert_eq!(sql(&r.db,"SELECT count(*) FROM daily_report_part_rows WHERE day='2024-01-05' AND amount=3.75"),1);
            assert_eq!(sql(&r.db,"SELECT row_no FROM daily_report_part_rows WHERE day='2024-01-05' AND amount=3.75"),(n/2) as i64);
        } else {
            let (doc,idx,amount)=if op=="small" { ("week",0,-3.25) } else { ("large",n/2,3.25) };
            let v:f64=r.db.query_row("SELECT amount FROM report_rows WHERE report_id=?1 AND row_index=?2",
                params![doc,idx],|r|r.get(0)).unwrap();
            assert_eq!(v,amount);
        }
        w.store.take_counts();
        r.store.take_counts();
    }
}

fn child(root:&Path,phase:&str,expected:i32) {
    let mut command=std::process::Command::new(std::env::current_exe().unwrap());
    command.args(["--exact",std::thread::current().name().unwrap(),"--nocapture","--test-threads=1"])
        .env("ANALIZ_JOURNAL_ROOT",root.file_name().unwrap()).env("ANALIZ_JOURNAL_STEP",phase);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command,0x08000000);
    let result=command.output().unwrap();
    let out=String::from_utf8_lossy(&result.stdout);
    assert_eq!(result.status.code(),Some(expected),"{out} {}",String::from_utf8_lossy(&result.stderr));
    let row=out.lines().find_map(|s|s.split_once("PROCESS8 ").map(|(_,data)|data)).unwrap();
    println!("CHILD8 {row}");
    let data:serde_json::Value=serde_json::from_str(row).unwrap();
    assert_eq!(data["phase"],phase);
}

#[test]
fn author_two_processes_exit_resume_and_idle() {
    if let Ok(leaf)=std::env::var("ANALIZ_JOURNAL_ROOT") {
        assert!(leaf.starts_with("journal-test-") && leaf.chars().all(|c|c=='-'||c.is_ascii_alphanumeric()));
        let root=std::env::temp_dir().join(leaf);
        assert_eq!(fs::read(root.join("test-only")).unwrap(),b"author");
        let phase=std::env::var("ANALIZ_JOURNAL_STEP").unwrap();
        let start=std::time::Instant::now();
        let reading=matches!(phase.as_str(),"reader"|"idle");
        let (storage,mut c)=open(&root,if reading {"r"} else {"w"},false);
        let who=access(1);
        let proof=root.join("seen");
        let p:Preview=if phase=="prepare" {
            let p=replace(&mut c);
            fs::write(&proof,seal(b'y',&p).unwrap()).unwrap();
            p
        } else {
            unseal(b'y',&fs::read(&proof).unwrap()).unwrap()
        };
        let fail=match phase.as_str() {
            "prepare"=>None,
            "approve"=>{
                assert_eq!(inspect(&c,who).unwrap().0,p);
                approve(&c,&p);
                None
            }
            "pointer"=>Some(Fault::BeforePointer),
            "lost"=>Some(Fault::LostAck),
            "commit"=>Some(Fault::BeforeLocalCommit),
            "recover"=>{
                assert!(cancel(&c,who,&p).is_err());
                assert_eq!(resume(&mut c,who,&p).unwrap().operation,p.operation);
                assert_eq!(sql(&c.db,"SELECT count(*) FROM author_receipt"),1);
                None
            }
            "reader"|"idle"=>{
                let next=c.sync().unwrap();
                assert_eq!(next.operation,p.operation);
                assert_eq!(next.number,p.base.number+1);
                None
            }
            _=>panic!("invalid child role"),
        };
        let elapsed=start.elapsed().as_micros();
        let counter=c.store.take_counts();
        let changes=c.db.total_changes();
        if phase=="idle" {
            assert_eq!(changes,0);
            assert_eq!(counter.data_read+counter.data_written+counter.local_writes,0);
            assert_eq!(counter.pages+counter.first_imports+counter.day_indexes+counter.root_commits,0);
            assert!(counter.storage.empty() && counter.records.empty());
        }
        println!("PROCESS8 {}",serde_json::json!({"phase":phase,"pid":std::process::id(),
            "us":elapsed,"sql":changes,"operation":p.operation,"generation":c.local().unwrap().number,"c":counter}));
        if let Some(point)=fail {
            std::io::stdout().flush().unwrap();
            assert_eq!(inspect(&c,who).unwrap().0,p);
            c.store.fault.set(point);
            c.store.exit_on_fault=true;
            let result=resume(&mut c,who,&p);
            panic!("missing process fault {result:?}");
        }
        if reading { expect_api(&storage,revision(&c.db),190.,4); }
        return;
    }
    let dir=tempfile::Builder::new().prefix("journal-test-").tempdir().unwrap();
    let root=dir.path();
    fs::write(root.join("test-only"),b"author").unwrap();
    let (plan,w,storage,r)=ready(root,0);
    drop((w,storage,r));
    for phase in ["prepare","approve","pointer","lost","reader","commit","recover"] {
        child(root,phase,if matches!(phase,"pointer"|"lost"|"commit"){75}else{0});
        let (_,w)=open(root,"w",false);
        let tip=w.store.tip().unwrap();
        if matches!(phase,"prepare"|"approve"|"pointer") { assert_eq!(tip,plan.initial); }
        else { assert_eq!(tip.number,plan.initial.number+1); }
        if phase=="recover" { assert_eq!(w.local().unwrap(),tip); }
        else { assert_eq!(w.local().unwrap(),plan.initial); }
        if phase=="pointer" {
            let p=inspect(&w,access(1)).unwrap().0;
            assert!(cancel(&w,access(1),&p).is_err());
        }
    }
    for _ in 0..100 { child(root,"idle",0); }
}

#[test]
fn author_invalid_pending_scope_and_atomic_cancellation() {
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    let (plan,mut w,_,_)=ready(root,0);
    let id=source_id(&w.db,1);
    let before=business(&w.db,false).unwrap();
    w.store.fault.set(Fault::BeforeDraft);
    assert!(prepare(&mut w,access(1),Request::Remove(OTHER,&id)).is_err());
    assert!(inspect(&w,access(1)).is_err());
    let p=replace(&mut w);
    w.store.fault.set(Fault::BeforeConfirm);
    assert!(confirm(&w,access(1),&p,YES,Some(&id)).is_err());
    assert!(pending(&w.db,&w.store).unwrap().is_none());
    assert!(!inspect(&w,access(1)).unwrap().1);
    w.store.fault.set(Fault::AfterIntent);
    assert!(confirm(&w,access(1),&p,YES,Some(&id)).is_err());
    assert!(inspect(&w,access(1)).unwrap().1);
    let data:Vec<u8>=w.db.query_row("SELECT body FROM author_draft",[],|r|r.get(0)).unwrap();
    w.db.execute("UPDATE author_draft SET body=zeroblob(6)",[]).unwrap();
    assert!(resume(&mut w,access(1),&p).is_err());
    assert!(cancel(&w,access(1),&p).is_err());
    assert!(w.sync().is_err());
    assert_eq!(pending(&w.db,&w.store).unwrap().unwrap().id().unwrap(),p.operation);
    w.db.execute("UPDATE author_draft SET body=?1",[&data]).unwrap();
    let mut other=pending(&w.db,&w.store).unwrap().unwrap();
    other.nonce[0]^=1;
    assert!(w.submit(&other).is_err());
    assert!(w.db.execute("UPDATE state SET pending=?1",[seal(b'J',&other).unwrap()]).is_err());
    w.db.execute_batch("CREATE TEMP TRIGGER fail_cancel BEFORE UPDATE ON state
        BEGIN SELECT RAISE(ABORT,'stop'); END").unwrap();
    assert!(cancel(&w,access(1),&p).is_err());
    assert!(inspect(&w,access(1)).unwrap().1);
    assert_eq!(sql(&w.db,"SELECT count(*) FROM author_receipt"),0);
    w.db.execute_batch("DROP TRIGGER fail_cancel").unwrap();
    drop(w);
    for s in [
        migration::store(&root.join("new"),Identity{epoch:13,..identity()}).unwrap(),
        migration::store(&root.join("new"),Identity{database:[13;16],..identity()}).unwrap(),
        records::store(&root.join("new"),identity()).unwrap(),
    ] {
        assert!(s.tip().is_err());
        assert!(parts::open(s,1,&root.join("w"),false).is_err());
    }
    assert!(parts::open(migration::store(&root.join("new"),identity()).unwrap(),9,&root.join("w"),false).is_err());
    let (_,mut w)=open(root,"w",false);
    cancel(&w,access(1),&p).unwrap();
    assert!(resume(&mut w,access(1),&p).is_err());
    assert_eq!(business(&w.db,false).unwrap(),before);
    assert_eq!(w.store.tip().unwrap(),plan.initial);
    assert_eq!(w.store.take_counts().data_written,0);
}

#[test]
fn author_typed_settings_privacy_match_delete_and_lag() {
    let tmp=tempfile::tempdir().unwrap();
    let (_,mut w,_,mut r)=ready(tmp.path(),0);
    let initial=w.local().unwrap();
    let id=source_id(&w.db,1);
    let b=source_id(&w.db,2);
    let quoted=author::read_row(&w,access(1),OTHER,&id,0).unwrap();
    assert!(prepare(&mut w,access(1),Request::Settings(r#"{"token":"x"}"#)).is_err());
    assert!(prepare(&mut w,access(1),Request::Cell("first",0,"hours",f64::NAN)).is_err());
    assert!(prepare(&mut w,access(1),Request::Remove(OTHER,"foreign")).is_err());
    let raw:String=w.db.query_row("SELECT json_set(CAST(json AS TEXT),'$.fileName','private777.xlsx')
        FROM reports WHERE id='week'",[],|r|r.get(0)).unwrap();
    assert!(prepare(&mut w,access(1),Request::Document("week",&raw)).is_err());
    assert_eq!(w.store.tip().unwrap(),initial);
    let settings:String=w.db.query_row("SELECT CAST(json AS TEXT) FROM kv WHERE name='settings'",[],|r|r.get(0)).unwrap();
    let text=settings.replace("Группа","Новое имя");
    let p=prepare(&mut w,access(1),Request::Settings(&text)).unwrap();
    approve(&w,&p);
    resume(&mut w,access(1),&p).unwrap();
    assert!(prepare(&mut w,access(1),Request::Amount(&quoted,1.,[77;32])).is_err());
    let rows=[value("Новая",Some(0.),Some(-0.25))];
    let part=DayPart{day:OTHER,source_id:&id,file_sha256:[43;32],organizations:&["СМУ16"],rows:&rows};
    let p=prepare(&mut w,access(1),Request::Replace(part,None)).unwrap();
    assert_eq!(p.matches,[false,true]);
    assert!(p.required.ambiguous);
    assert!(confirm(&w,access(1),&p,YES,Some(&b)).is_err());
    approve(&w,&p);
    resume(&mut w,access(1),&p).unwrap();
    for src in [&id,&b] {
        let p=prepare(&mut w,access(1),Request::Remove(OTHER,src)).unwrap();
        assert!(confirm(&w,access(1),&p,parts::Review{remove:false,..YES},Some(src)).is_err());
        approve(&w,&p);
        resume(&mut w,access(1),&p).unwrap();
    }
    w.store.collect().unwrap();
    assert_eq!(r.sync().unwrap().number,initial.number+4);
    compare(&w.db,&r.db);
    compare_index(&w.db,&r.db);
    assert_eq!(sql(&r.db,"SELECT count(*) FROM composed_report_days WHERE day='2024-01-07'"),0);
    assert_eq!(sql(&r.db,"SELECT count(*) FROM import_receipts"),1);
    assert_eq!(sql(&r.db,"SELECT count(*) FROM report_source_diagnostic_links"),2);
    assert_eq!(sql(&r.db,"SELECT count(*) FROM analysis_group_names WHERE name='Новое имя'"),1);
    for file in fs::read_dir(w.store.folder.join(OBJECTS)).unwrap() {
        let text=fs::read(file.unwrap().path()).unwrap();
        let text=String::from_utf8_lossy(&text);
        for forbidden in ["private777","secret777","test777.xlsx","desktopFolder","author_draft","principal"] {
            assert!(!text.contains(forbidden),"{forbidden}");
        }
    }
}

#[test]
fn author_repacked_identical_input_keeps_fingerprint_and_version() {
    let tmp=tempfile::tempdir().unwrap();
    let (_,mut w,_,_)=ready(tmp.path(),0);
    let before=w.local().unwrap();
    let id=source_id(&w.db,1);
    let rows=[value("Keep",Some(10.),Some(100.)),value("Gone",Some(3.),Some(30.))];
    let part=DayPart{day:DAY,source_id:&id,file_sha256:[55;32],organizations:&["СМУ16"],rows:&rows};
    let result=prepare(&mut w,access(1),Request::Replace(part,Some(&issue("first"))));
    assert_eq!(result.unwrap_err(),"no business changes");
    assert!(inspect(&w,access(1)).is_err());
    assert_eq!(w.store.tip().unwrap(),before);
    assert_eq!(w.store.take_counts().data_written,0);
}

#[test]
fn author_cancelled_draft_cannot_be_resurrected() {
    let tmp=tempfile::tempdir().unwrap();
    let (_,mut w,_,_)=ready(tmp.path(),0);
    let p=replace(&mut w);
    let draft:Vec<u8>=w.db.query_row("SELECT body FROM author_draft",[],|r|r.get(0)).unwrap();
    cancel(&w,access(1),&p).unwrap();
    w.db.execute("INSERT INTO author_draft VALUES(1,?1)",[&draft]).unwrap();
    assert!(confirm(&w,access(1),&p,YES,p.selected.as_deref()).is_err());
    assert!(resume(&mut w,access(1),&p).is_err());
    assert_eq!(w.store.tip().unwrap(),p.base);
}

#[test]
fn author_first_write_prevents_thaw_after_pointer_regression() {
    let tmp=tempfile::tempdir().unwrap();
    let (plan,mut w,_,_)=ready(tmp.path(),0);
    let p=replace(&mut w);
    approve(&w,&p);
    let pointer=w.store.folder.join(HEAD);
    let stale=fs::read(&pointer).unwrap();
    w.store.fault.set(Fault::LostAck);
    assert!(resume(&mut w,access(1),&p).is_err());
    let actual=fs::read(&pointer).unwrap();
    fs::write(&pointer,&stale).unwrap();
    assert!(plan.rollback(&tmp.path().join("cache"),Stop::None).is_err());
    assert!(cancel(&w,access(1),&p).is_err());
    assert!(head(&tmp.path().join("src/legacy")).is_err());
    fs::write(&pointer,actual).unwrap();
    assert_eq!(resume(&mut w,access(1),&p).unwrap().operation,p.operation);
}
