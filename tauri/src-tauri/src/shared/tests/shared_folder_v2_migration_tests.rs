use super::*;
use author::{confirm,resume,prepare,Request,cancel};
use author_tests::{source,identity,ready,stage,access,replace};
use migration::{Plan,Stop,business,store};
use records_tests::{YES,compare,compare_index};

fn legacy(root:&Path)->PathBuf { directory(&root.join("src/legacy")).unwrap() }

fn handshake(message:&str,expected:&str) {
    if std::env::var("ANALIZ_COMPARE_PREVIEW").as_deref()==Ok("1") {
        println!("{}",message);
        std::io::stdout().flush().unwrap();
        let mut line=String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        assert_eq!(line.trim(),expected);
    }
}

#[test]
fn migration_rollback_old_stale_writer() {
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    source(root,0);
    let old=legacy(root);
    let cache=root.join("cache");
    let current=Checkout::open(&old,&cache).unwrap();
    let before=business(&current.storage.connect().unwrap(),true).unwrap();
    let n=head(&old).unwrap();
    let digest=generation_digest(&old,n).unwrap();
    let db=current.storage.connect().unwrap();
    db.execute("UPDATE storage_revision SET revision=revision+1",[]).unwrap();
    let stale=current.snapshot.prepare_publication(&current.storage).unwrap();
    let p=stage(root).unwrap();
    let s=store(&root.join("new"),identity()).unwrap();
    assert!(s.writable().is_err());
    assert_eq!(head(&old).unwrap(),n);
    handshake(&format!("SOURCE_READY {}",root.file_name().unwrap().to_str().unwrap()),"pinned");
    assert_eq!(p.cutover(&cache,Stop::Fenced).unwrap_err(),"interrupted cutover");
    assert!(head(&old).is_err() && s.writable().is_err());
    assert!(stale.admit_parts(None).is_err());
    assert!(stale.publish().is_err());
    assert!(checkpoint::prune(&old,n,digest.as_deref()).is_err());
    assert!(!checkpoint::read(&old).unwrap().unwrap().has_pin());
    assert!(Checkout::open(&old,&cache).is_err());
    let plan=Plan::reopen(&root.join("vault")).unwrap();
    assert_eq!(plan.cutover(&cache,Stop::Activated).unwrap_err(),"interrupted cutover");
    handshake("SOURCE_FROZEN","verified");
    plan.cutover(&cache,Stop::None).unwrap();
    assert!(head(&old).is_err() && s.writable().is_ok());
    assert!(records::store(&root.join("new"),identity()).unwrap().tip().is_err());
    let lease=lock_publication(&s.folder).unwrap();
    assert!(plan.rollback(&cache,Stop::None).is_err());
    drop(lease);
    assert_eq!(plan.rollback(&cache,Stop::Frozen).unwrap_err(),"interrupted cutover");
    assert!(head(&old).is_err() && s.writable().is_err());
    Plan::reopen(&root.join("vault")).unwrap().rollback(&cache,Stop::None).unwrap();
    assert_eq!(head(&old).unwrap(),n);
    assert_eq!(generation_digest(&old,n).unwrap(),digest);
    assert_eq!(business(&Checkout::open(&old,&cache).unwrap().storage.connect().unwrap(),true).unwrap(),before);
    assert!(s.writable().is_err() && plan.cutover(&cache,Stop::None).is_err());
    stale.admit_parts(None).unwrap();
    assert_eq!(stale.publish().unwrap(),n+1);
}

#[test]
fn migration_rollback_new_without_freeze() {
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    let (p,mut w,_,mut r)=ready(root,0);
    let old=legacy(root);
    let cache=root.join("cache");
    let back=root.join("back");
    let edit=replace(&mut w);
    confirm(&w,access(1),&edit,YES,edit.selected.as_deref()).unwrap();
    let first=resume(&mut w,access(1),&edit).unwrap();
    let metric=prepare(&mut w,access(1),Request::Cell("second",0,"hours",7.125)).unwrap();
    confirm(&w,access(1),&metric,YES,None).unwrap();
    let head_now=resume(&mut w,access(1),&metric).unwrap();
    assert_eq!(r.sync().unwrap(),head_now);
    let changes=prepare(&mut r,access(2),Request::Cell("first",0,"hours",1.)).unwrap();
    confirm(&r,access(2),&changes,YES,None).unwrap();
    assert!(p.rollback(&cache,Stop::None).is_err());
    assert!(p.reverse(&first,&back,&cache,Stop::None).is_err());
    let lease=lock_publication(&w.store.folder).unwrap();
    assert!(p.reverse(&head_now,&back,&cache,Stop::None).is_err());
    drop(lease);
    assert!(head(&old).is_err() && w.store.writable().is_ok());
    let id=Identity{epoch:13,..identity()};
    for stop in [Stop::Frozen,Stop::Verified,Stop::Reserved,Stop::Activated] {
        let p=Plan::reopen(&root.join("vault")).unwrap();
        assert_eq!(p.reverse(&head_now,&back,&cache,stop).unwrap_err(),"interrupted cutover");
        assert!(w.store.writable().is_err() && head(&old).is_err());
        assert_eq!(store(&back,id).unwrap().writable().is_ok(),stop==Stop::Activated);
        assert!(resume(&mut r,access(2),&changes).is_err());
        assert!(pending(&r.db,&r.store).unwrap().is_some());
    }
    cancel(&r,access(2),&changes).unwrap();
    let final_head=p.reverse(&head_now,&back,&cache,Stop::None).unwrap();
    assert!(p.reverse(&head_now,&root.join("later"),&cache,Stop::None).is_err());
    assert!(p.rollback(&cache,Stop::None).is_err());
    assert_eq!(final_head.root,head_now.root);
    assert_eq!(final_head.identity,id);
    let (storage,mut check)=parts::open(store(&back,id).unwrap(),11,&root.join("later"),true).unwrap();
    assert_eq!(check.sync().unwrap(),final_head);
    compare(&w.db,&check.db);
    compare_index(&w.db,&check.db);
    parts_tests::expect_api(&storage,parts_tests::revision(&check.db),190.,4);
    assert!(store(&back,identity()).unwrap().tip().is_err());
    let q=prepare(&mut check,access(11),Request::Cell("second",0,"hours",-3.)).unwrap();
    confirm(&check,access(11),&q,YES,None).unwrap();
    assert_eq!(resume(&mut check,access(11),&q).unwrap().number,3);
    assert_eq!(w.store.tip().unwrap(),head_now);
    assert!(w.store.writable().is_err() && head(&old).is_err());
}

#[test]
fn migration_refuses_unfinished_changed_or_damaged_source() {
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    source(root,0);
    let old=legacy(root);
    let cache=root.join("cache");
    let c=Checkout::open(&old,&cache).unwrap();
    c.storage.connect().unwrap().execute("UPDATE storage_revision SET revision=revision+1",[]).unwrap();
    let stale=c.snapshot.prepare_publication(&c.storage).unwrap();
    let plan=stage(root).unwrap();
    stale.admit_parts(None).unwrap();
    assert!(checkpoint::read(&old).unwrap().unwrap().has_pin());
    assert!(plan.cutover(&cache,Stop::None).is_err());
    stale.publish().unwrap();
    assert!(plan.cutover(&cache,Stop::None).is_err());
    assert!(head(&old).is_ok() && store(&root.join("new"),identity()).unwrap().writable().is_err());
    let tmp=tempfile::tempdir().unwrap();
    let root=tmp.path();
    let (plan,w,_,_)=ready(root,0);
    fs::write(root.join("vault/backup-0"),b"changed").unwrap();
    assert!(plan.rollback(&root.join("cache"),Stop::None).is_err());
    assert!(head(&legacy(root)).is_err() && w.store.writable().is_ok());
}
