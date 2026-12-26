use super::*;
use crate::storage::shared_folder::{Checkout, head};
use exchange::{Client, Fail, Grant, Outcome};

fn local() -> tempfile::TempDir { tempfile::tempdir().unwrap() }

struct Pair {
    share: tempfile::TempDir,
    owner: tempfile::TempDir,
    peer: tempfile::TempDir,
    a: Client,
    b: Client,
}

fn pair() -> Pair {
    let (share,owner,peer)=(local(),local(),local());
    let a=Client::create(share.path(), &owner.path().join("one.sqlite3"), divisions()).unwrap();
    let b=Client::open(share.path(), &peer.path().join("two.sqlite3"), Grant::Editor).unwrap();
    Pair {share,owner,peer,a,b}
}

#[test]
fn old_checkout_prepared_before_creation_cannot_publish_or_reopen() {
    let (share,old,new)=(local(),local(),local());
    let before=Checkout::open(share.path(),old.path()).unwrap();
    let prepared=before.snapshot.prepare_publication(&before.storage).unwrap();
    let mut client=Client::create(share.path(),&new.path().join("db"),divisions()).unwrap();
    let expected=client.snapshot().unwrap();
    let prior=fs::read(share.path().join(exchange::HEAD)).unwrap();
    assert!(prepared.publish().is_err());
    assert!(head(share.path()).is_err());
    assert!(Checkout::open(share.path(),old.path()).is_err());
    assert_eq!(client.sync().unwrap().state,expected);
    assert_eq!(fs::read(share.path().join(exchange::HEAD)).unwrap(),prior);
    assert!(!share.path().join("analiz-generation-00000000000000000001.snapshot").exists());
}

#[test]
fn unknown_empty_aliased_or_existing_locations_are_not_upgraded() {
    let (share,cache)=(local(),local());
    let local_path=cache.path().join("db");
    assert!(Client::open(share.path(),&local_path,Grant::Editor).is_err());
    assert!(!local_path.exists());
    assert_eq!(fs::read_dir(share.path()).unwrap().count(),0);
    assert!(Client::create(share.path(),&share.path().join("nested"),divisions()).is_err());
    fs::write(share.path().join("occupied"),b"original").unwrap();
    assert!(Client::create(share.path(),&local_path,divisions()).is_err());
    assert_eq!(fs::read_dir(share.path()).unwrap().count(),1);
    assert_eq!(fs::read(share.path().join("occupied")).unwrap(),b"original");
    assert!(!local_path.exists());
    let (one,two)=(local(),local());
    Catalog::create(&local_path,divisions()).unwrap();
    assert!(Client::create(one.path(),&local_path,divisions()).is_err());
    assert_eq!(fs::read_dir(one.path()).unwrap().count(),0);
    let fresh=Client::create(two.path(),&cache.path().join("fresh"),divisions()).unwrap();
    assert!(Client::open(two.path(),&local_path,Grant::Editor).is_err());
    assert!(Client::create(two.path(),&cache.path().join("new"),divisions()).is_err());
    assert_eq!(fresh.snapshot().unwrap().stamp.revision,0);
}

#[test]
fn changed_descriptions_only_conflict_and_direct_write_denial() {
    let Pair{share,mut a,mut b,owner,peer}=pair();
    let empty=b.snapshot().unwrap();
    assert_eq!(a.snapshot().unwrap(),empty);
    let stable=b.sync().unwrap();
    assert_eq!((stable.io.received,stable.io.sent,stable.io.local_writes),(0,0,0));
    let created=a.edit(&empty.stamp,source("Один")).unwrap();
    assert_eq!(created.io.sent,2); // A source and its position.
    assert!(b.edit(&empty.stamp,source("Два")).is_err());
    assert_eq!(b.snapshot().unwrap(),empty);
    let received=b.sync().unwrap();
    assert_eq!(received.state,created.state);
    assert_eq!(received.io.received,2);
    let added=b.edit(&received.state.stamp,source("Два")).unwrap();
    assert_eq!(a.sync().unwrap().state,added.state);
    let id=added.state.registry.sources[0].id.clone();
    let rename=Edit::UpdateSource{id,name:"Переименован".into(),index:0,archived:false};
    let renamed=a.edit(&added.state.stamp,rename.clone()).unwrap();
    assert_eq!(renamed.io.sent,1);
    let same=a.edit(&renamed.state.stamp,rename).unwrap();
    assert_eq!(same.state,renamed.state);
    assert_eq!(same.io.sent,0);
    assert_eq!(b.sync().unwrap().io.received,1);
    let mut readonly=Client::open(share.path(),&peer.path().join("reader"),Grant::Reader).unwrap();
    assert!(readonly.edit(&renamed.state.stamp,source("Запрещено")).is_err());
    let mut copy=Catalog::open(&owner.path().join("one.sqlite3")).unwrap();
    assert!(copy.edit(&renamed.state.stamp,source("В обход")).is_err());
    assert_eq!(a.sync().unwrap().state,renamed.state);
    assert_eq!(b.sync().unwrap().state,renamed.state);
}

#[test]
fn pending_survives_restart_and_lost_reply_is_resolved_by_first_successor() {
    for point in [Fail::AfterIntent,Fail::BeforeHead,Fail::AfterHead,Fail::BeforeLocalCommit] {
        let Pair{share,owner,peer:_other,mut a,mut b}=pair();
        let base=a.snapshot().unwrap();
        a.fail(point);
        assert!(a.edit(&base.stamp,source("X")).is_err());
        assert_eq!(a.snapshot().unwrap(),base);
        drop(a);
        let result=b.sync().unwrap();
        let published=matches!(point,Fail::AfterHead|Fail::BeforeLocalCommit);
        assert_eq!(result.state.registry.sources.len(),usize::from(published));
        let latest=b.edit(&result.state.stamp,source("Y")).unwrap();
        let mut reopened=Client::open(share.path(),&owner.path().join("one.sqlite3"),Grant::Editor).unwrap();
        let checked=reopened.sync().unwrap();
        assert_eq!(checked.outcome,if published {Outcome::Published} else {Outcome::NotPublished});
        assert_eq!(checked.state,latest.state);
        assert_eq!(reopened.sync().unwrap().outcome,Outcome::None);
        assert_eq!(checked.state.registry.sources.len(),1+usize::from(published));
    }
}

#[test]
fn foreign_epoch_rollback_unsupported_head_and_partial_receive_preserve_last_good_copy() {
    let Pair{share,owner,peer:_other,mut a,mut b}=pair();
    let other=pair();
    let base=a.snapshot().unwrap();
    let path=share.path().join(exchange::HEAD);
    let first=fs::read(&path).unwrap();
    let next=a.edit(&base.stamp,source("Новый")).unwrap().state;
    b.fail(Fail::BeforeLocalCommit);
    assert!(b.sync().is_err());
    assert_eq!(b.snapshot().unwrap(),base);
    assert_eq!(b.sync().unwrap().state,next);
    let valid=fs::read(&path).unwrap();
    for invalid in [first,b"future format".to_vec(),fs::read(other.share.path().join(exchange::HEAD)).unwrap()] {
        fs::write(&path,&invalid).unwrap();
        assert!(b.sync().is_err());
        assert!(a.edit(&next.stamp,source("X")).is_err());
        assert_eq!(b.snapshot().unwrap(),next);
        assert_eq!(fs::read(&path).unwrap(),invalid);
    }
    fs::write(&path,valid).unwrap();
    assert_eq!(b.sync().unwrap().state,next);
    assert!(Client::open(other.share.path(),&owner.path().join("one.sqlite3"),Grant::Editor).is_err());
}


#[test]
fn legacy_cannot_use_object_directory_as_a_second_empty_publication() {
    let Pair {share, owner, ..} = pair();
    let parts = share.path().join("analiz-managed");
    let first = head(&parts).expect_err("the object store must also be fenced");
    assert_eq!(head(&parts).unwrap_err(), first);
    assert!(Checkout::open(&parts, owner.path()).is_err());
    let root = head(share.path()).unwrap_err();
    assert_eq!(root, first);
    assert!(!root.to_lowercase().contains("busy"));
}

#[test]
fn documented_recovery_is_required_after_an_interrupted_first_intent() {
    let mut clients = pair();
    let a=&mut clients.a;
    let before=a.snapshot().unwrap();
    a.fail(Fail::AfterIntent);
    assert!(a.edit(&before.stamp,source("Один")).is_err());
    assert!(a.edit(&before.stamp,source("Два")).is_err());
    let proof=a.sync().unwrap();
    assert_eq!(proof.outcome,Outcome::NotPublished);
    assert_eq!(proof.state,before);
    assert_eq!(a.edit(&before.stamp,source("Два")).unwrap().state.registry.sources.len(),1);
}


#[test]
fn actual_process_loss_after_flushing_uncommitted_local_pages() {
    use std::{env, process::Command};
    const CHILD: &str = "ANALIZ_MANAGED_CRASH_TEST_LEAF";
    if let Some(leaf) = env::var_os(CHILD) {
        let leaf=leaf.to_str().unwrap();
        let suffix=leaf.strip_prefix("managed-loss-").unwrap();
        assert!(suffix.len()==18 && suffix.bytes().all(|b| b.is_ascii_alphanumeric()));
        let root=env::temp_dir().join(leaf);
        let point=fs::read_to_string(root.join("crash-point")).unwrap();
        let mut writer=Client::open(&root.join("share"), &root.join("client/db"), Grant::Editor).unwrap();
        let before=writer.snapshot().unwrap();
        assert_eq!(before.stamp.revision,0);
        writer.crash(if point=="before" { Fail::BeforeHead } else { Fail::AfterHead });
        writer.edit(&before.stamp,source("Аварийная проверка")).unwrap();
        panic!("child did not stop at the target boundary");
    }
    for phase in ["before","after"] {
        let dir=tempfile::Builder::new().prefix("managed-loss-").rand_bytes(18).tempdir().unwrap();
        let share=dir.path().join("share");
        let cache=dir.path().join("client/db");
        fs::create_dir(&share).unwrap();
        fs::create_dir(cache.parent().unwrap()).unwrap();
        fs::write(dir.path().join("crash-point"),phase).unwrap();
        let before=Client::create(&share,&cache,divisions()).unwrap().snapshot().unwrap();
        let mut process=Command::new(env::current_exe().unwrap());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            process.creation_flags(0x08000000);
        }
        let output=process.env(CHILD,dir.path().file_name().unwrap())
            .args(["--exact","storage::managed::tests::exchange_tests::actual_process_loss_after_flushing_uncommitted_local_pages","--nocapture"])
            .output().unwrap();
        assert_eq!(output.status.code(),Some(75),"{:?}",output);
        assert!(String::from_utf8_lossy(&output.stderr).contains("after SQLite page flush"));
        let mut reopened=Client::open(&share,&cache,Grant::Editor).unwrap();
        let checked=reopened.sync().unwrap();
        if phase=="before" {
            assert_eq!(checked.outcome,Outcome::NotPublished);
            assert_eq!(checked.state,before);
        } else {
            assert_eq!(checked.outcome,Outcome::Published);
            assert_eq!(checked.state.stamp.revision,1);
            assert_eq!(checked.state.registry.sources[0].name,"Аварийная проверка");
        }
        assert_eq!(reopened.sync().unwrap().outcome,Outcome::None);
    }
}


fn managed(client:&mut Client, n:usize) -> Binding {
    let mut s=client.snapshot().unwrap();
    let view=s.registry.views[0].id.clone();
    for i in 0..n {
        s=client.edit(&s.stamp,source(&format!("Узел {}",i+1))).unwrap().state;
    }
    let result=client.edit(&s.stamp,add_profile(&view,"Импорт",mapping([1,2,3,4],1))).unwrap();
    let r=result.state.registry;
    Binding{
        view,definition:1,profile:r.profiles[0].id.clone(),version:1,
        source:r.sources[0].id.clone(),period:day("2026-01-15"),
    }
}

fn amount(n:f64) -> Workbook { book(&[(Some(n),Some(2.0))]) }

fn check(client:&Client, b:&Binding, input:Workbook) -> Preview {
    client.catalog().preview_book(&client.snapshot().unwrap().stamp,b.clone(),input).unwrap()
}

const YES: Approvals=Approvals{replace:true,together:true};
const NO: Approvals=Approvals{replace:false,together:false};

fn upload(c:&mut Client,b:&Binding,input:Workbook) -> exchange::Update {
    let request=check(c,b,input.clone());
    c.apply_book(&request,YES,input).unwrap()
}

fn totals(client:&Client,b:&Binding,select:Selection) -> Summary {
    let query=Query{
        view:b.view.clone(),definition:b.definition,sources:select,
        window:Window::Fixed{period:b.period.clone()},
    };
    client.summary(&client.snapshot().unwrap().stamp,&query).unwrap()
}

#[test]
fn both_clients_converge_changed_payload_only_and_no_replay_after_concurrent_archive() {
    let mut p=pair();
    let first=managed(&mut p.a,3);
    let ids=p.b.sync().unwrap().state.registry.sources.iter().map(|s|s.id.clone()).collect::<Vec<_>>();
    let mut second=first.clone();
    let mut third=first.clone();
    second.source=ids[1].clone();
    third.source=ids[2].clone();
    let mut neighbor=first.clone();
    neighbor.period=day("2026-01-16");
    for (b,x) in [(&first,100.),(&second,60.),(&third,40.),(&neighbor,72.)] {
        upload(&mut p.a,b,amount(x));
    }
    assert_eq!(p.b.sync().unwrap().io.received,8);
    let all=Selection::All;
    let ac=Selection::Only{ids:vec![ids[0].clone(),ids[2].clone()]};
    for c in [&p.a,&p.b] {
        assert_eq!(totals(c,&first,all.clone()).total.sums[0],Some(200.));
    }
    let proof=check(&p.b,&second,amount(61.));
    let update=upload(&mut p.a,&first,amount(130.));
    assert_eq!(update.io.sent,2);
    assert!(p.b.apply_book(&proof,YES,amount(61.)).is_err());
    assert_eq!(p.b.sync().unwrap().io.received,2);
    let same=upload(&mut p.b,&first,amount(130.));
    assert_eq!(same.state,update.state);
    assert_eq!((same.io.sent,same.io.local_writes),(0,0));
    assert_eq!(p.a.sync().unwrap().io.received,0);
    for c in [&p.a,&p.b] {
        let summary=totals(c,&first,all.clone());
        assert_eq!(summary.total.sums[0],Some(230.));
        assert_eq!(summary.days,1);
        assert_eq!(totals(c,&first,ac.clone()).total.sums[0],Some(170.));
        assert_eq!(totals(c,&second,Selection::Only{ids:vec![ids[1].clone()]}).total.sums[0],Some(60.));
        assert_eq!(totals(c,&neighbor,all.clone()).total.sums[0],Some(72.));
    }
    let pending=check(&p.a,&third,amount(58.));
    let archived=p.b.edit(&same.state.stamp,Edit::UpdateSource{
        id:third.source.clone(),name:"В архиве".into(),index:2,archived:true,
    }).unwrap();
    assert!(p.a.apply_book(&pending,YES,amount(58.)).is_err());
    assert_eq!(p.a.sync().unwrap().state,archived.state);
    assert!(p.a.apply_book(&pending,YES,amount(58.)).is_err());
    assert_eq!(totals(&p.a,&first,all.clone()).total.sums[0],Some(230.));
    let mut reader=Client::open(p.share.path(),&p.peer.path().join("readonly"),Grant::Reader).unwrap();
    let unauthorized=check(&p.a,&first,amount(131.));
    assert!(reader.apply_book(&unauthorized,YES,amount(131.)).is_err());
    assert_eq!(totals(&reader,&first,all).total.sums[0],Some(230.));
}

#[test]
fn growing_one_source_leaves_two_others_stable_including_rebased_peer_change() {
    let mut p=pair();
    let r=managed(&mut p.a,3);
    let ids=p.b.sync().unwrap().state.registry.sources.iter().map(|s|s.id.clone()).collect::<Vec<_>>();
    let mut s=r.clone();
    let mut t=r.clone();
    s.source=ids[1].clone();
    t.source=ids[2].clone();
    let data=|size|book(&vec![(Some(3.0),Some(1.0));size]);
    upload(&mut p.a,&r,data(9));
    upload(&mut p.a,&s,amount(21.));
    upload(&mut p.a,&t,amount(40.));
    p.b.sync().unwrap();
    let before=contributions::entries(&p.b.catalog().db).unwrap();
    let peer=check(&p.b,&s,amount(25.));
    assert_eq!(upload(&mut p.a,&r,data(14)).io.sent,2);
    assert!(p.b.apply_book(&peer,YES,amount(25.)).is_err());
    assert_eq!(p.b.sync().unwrap().io.received,2);
    let changed=contributions::entries(&p.b.catalog().db).unwrap();
    assert_eq!(changed.iter().filter(|entry|before.contains(*entry)).count(),2);
    assert_eq!(upload(&mut p.b,&s,amount(25.)).io.sent,2);
    assert_eq!(p.a.sync().unwrap().io.received,2);
    for c in [&p.a,&p.b] {
        assert_eq!(totals(c,&r,Selection::All).total.sums[0],Some(107.));
        assert_eq!(totals(c,&t,Selection::Only{ids:vec![t.source.clone()]}).total.sums[0],Some(40.));
    }
    let n=parts::BLOCK_ROWS;
    assert_eq!(upload(&mut p.a,&r,data(3*n+1)).io.sent,5);
    assert_eq!(p.b.sync().unwrap().io.received,5);
    let mut updated=data(3*n+1);
    updated.rows[n+2].values[1]=Some(11.);
    updated.digest=digest(b"changed middle");
    assert_eq!(upload(&mut p.a,&r,updated).io.sent,2);
    assert_eq!(p.b.sync().unwrap().io.received,2);
    // Tail truncation reuses the first unmodified block and omits all removed blocks.
    assert_eq!(upload(&mut p.a,&r,data(n)).io.sent,1);
    assert_eq!(p.b.sync().unwrap().io.received,1);
    assert_eq!(totals(&p.b,&r,Selection::All).total.rows,n+2);
}


pub(super) fn xlsx(path:&std::path::Path, volume:usize, hours:usize, reverse:bool, padding:usize) -> fs::File {
    use std::io::Write;
    use zip::{ZipWriter,write::SimpleFileOptions};
    let mut zip=ZipWriter::new(fs::File::create(path).unwrap());
    let headings=["Отдел","Работа","План","Время"];
    let (volume,hours)=(volume.to_string(),hours.to_string());
    let raw=["Север",TITLE,volume.as_str(),hours.as_str()];
    let mut xml="<worksheet><sheetData>".to_owned();
    for (number,row) in [(1,headings),(2,raw)] {
        xml.push_str(&format!("<row r=\"{number}\">"));
        for (index,col) in ['A','B','C','D'].into_iter().enumerate() {
            let pos=if reverse {3-index}else{index};
            let value=row[pos];
            if number==2 && pos>=2 {
                xml.push_str(&format!(r#"<c r="{col}{number}"><v>{value}</v></c>"#));
            } else {
                xml.push_str(&format!(r#"<c r="{col}{number}" t="inlineStr"><is><t>{value}</t></is></c>"#));
            }
        }
        xml.push_str("</row>");
    }
    xml.push_str("</sheetData></worksheet>");
    xml.push_str(&" ".repeat(padding));
    for (entry,body) in [
        ("xl/workbook.xml",r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Лист" r:id="s1"/></sheets></workbook>"#),
        ("xl/_rels/workbook.xml.rels",r#"<Relationships><Relationship Id="s1" Type="worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
        ("xl/worksheets/sheet1.xml",&xml),
    ] {
        zip.start_file(entry,SimpleFileOptions::default()).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    drop(zip.finish().unwrap());
    fs::File::open(path).unwrap()
}

#[test]
fn xlsx_two_layouts_real_records_backup_and_restart() {
    let mut p=pair();
    let stage=local();
    let area=stage.path();
    let mut b=managed(&mut p.a,2);
    let mut state=p.a.snapshot().unwrap();
    state=p.a.edit(&state.stamp,add_view(output())).unwrap().state;
    b.view=state.registry.views[1].id.clone();
    state=p.a.edit(&state.stamp,add_profile(&b.view,"Отчёт 1",mapping([1,2,3,4],1))).unwrap().state;
    state=p.a.edit(&state.stamp,add_profile(&b.view,"Отчёт 2",mapping([4,3,2,1],1))).unwrap().state;
    b.profile=state.registry.profiles[1].id.clone();
    let mut second=b.clone();
    second.profile=state.registry.profiles[2].id.clone();
    second.source=state.registry.sources[1].id.clone();
    let path=area.join("book.xlsx");
    let input=xlsx(&path,100,4,false,0);
    let another=xlsx(&area.join("reversed.xlsx"),20,2,true,0);
    let changed=xlsx(&area.join("changed.xlsx"),101,4,false,0);
    assert!(p.a.preview(&state.stamp,b.clone(),&another,area).is_err());
    let preview=p.a.preview(&state.stamp,b.clone(),&input,area).unwrap();
    assert_eq!(preview.sample[0].work,TITLE);
    assert_eq!(preview.after.result,Some(25.0));
    assert!(p.a.apply(&preview,NO,&changed,area).is_err());
    assert_eq!(p.a.snapshot().unwrap(),state);
    let imported=p.a.apply(&preview,NO,&input,area).unwrap();
    let repacked=xlsx(&area.join("repacked.xlsx"),100,4,false,18);
    let same=p.a.preview(&imported.state.stamp,b.clone(),&repacked,area).unwrap();
    assert_eq!(same.action,Action::Unchanged);
    assert_eq!(p.a.apply(&same,NO,&repacked,area).unwrap().state,imported.state);
    drop(input);
    let moved=area.join("renamed.xlsx");
    fs::rename(&path,&moved).unwrap();
    let file=fs::File::open(&moved).unwrap();
    assert_eq!(p.a.preview(&imported.state.stamp,b.clone(),&file,area).unwrap().action,Action::Unchanged);
    let s=p.b.sync().unwrap();
    let extra=p.b.preview(&s.state.stamp,second.clone(),&another,area).unwrap();
    assert!(extra.needs_together);
    assert_eq!(extra.after.result,Some(20.0));
    assert!(p.b.apply(&extra,NO,&another,area).is_err());
    p.b.apply(&extra,YES,&another,area).unwrap();
    let active=p.a.sync().unwrap().state;
    let report=totals(&p.a,&b,Selection::All);
    assert_eq!(report.total.sums,[Some(120.0),Some(6.0)]);
    assert_eq!(report.total.result,Some(20.0));
    let reserve=area.join("backup.sqlite3");
    let proof=p.a.catalog().backup(&reserve,&active.stamp).unwrap();
    drop(p.a);
    drop(p.b);
    let mut opened=Client::open(p.share.path(),&p.owner.path().join("one.sqlite3"),Grant::Editor).unwrap();
    assert_eq!(opened.sync().unwrap().io.received,0);
    assert_eq!(totals(&opened,&b,Selection::All).total,report.total);
    let restored=Catalog::restore(&reserve,&proof,&area.join("copy.sqlite3")).unwrap();
    let state=restored.snapshot().unwrap();
    let q=Query{view:b.view,definition:1,sources:Selection::All,window:Window::Fixed{period:b.period}};
    assert_eq!(restored.summary(&state.stamp,&q).unwrap().total,report.total);
    for entry in contributions::entries(&restored.db).unwrap() {
        assert_eq!(entry.load(&restored.db,&state.registry).unwrap().rows[0].work,TITLE);
    }
}


#[test]
fn changed_manifest_cannot_reuse_missing_or_short_blocks() {
    for truncate in [false, true] {
        let mut p = pair();
        let b = managed(&mut p.a, 1);
        let mut first = book(&vec![(Some(3.), Some(1.)); 2 * parts::BLOCK_ROWS]);
        let state = upload(&mut p.a, &b, first.clone()).state;
        assert_eq!(p.b.sync().unwrap().state, state);
        let entry = contributions::entries(&p.b.catalog().db).unwrap().pop().unwrap();
        let stored = entry.load(&p.b.catalog().db, &state.registry).unwrap();
        let manifest = parts::Manifest::split(&entry.id, &stored).unwrap().0;
        let block = p.share.path().join("analiz-managed").join(format!("b-{}", manifest.blocks[0]));
        let original = fs::read(&block).unwrap();
        let head = p.share.path().join(exchange::HEAD);
        let pinned = fs::read(&head).unwrap();
        if truncate {
            fs::write(&block, &original[..original.len()-1]).unwrap();
        } else {
            fs::remove_file(&block).unwrap();
        }
        first.rows[parts::BLOCK_ROWS].values[0] = Some(30.);
        first.digest = digest(b"one changed value");
        let review = check(&p.a, &b, first.clone());
        assert!(p.a.apply_book(&review, YES, first.clone()).is_err(), "lost dependency advanced HEAD");
        assert_eq!(fs::read(&head).unwrap(), pinned);
        assert_eq!(p.a.snapshot().unwrap(), state);
        assert_eq!(p.b.snapshot().unwrap(), state);
        assert!(Client::open(p.share.path(), &p.owner.path().join("blank"), Grant::Reader).is_err());
        assert!(!p.owner.path().join("blank").exists());
        fs::write(&block, original).unwrap();
        assert_eq!(p.a.sync().unwrap().outcome, Outcome::NotPublished);
        let applied = upload(&mut p.a, &b, first);
        assert_eq!(applied.io.sent, 2);
        let c = Client::open(p.share.path(), &p.owner.path().join("blank"), Grant::Reader).unwrap();
        assert_eq!(totals(&c, &b, Selection::All).total.sums[0], Some(219.));
    }
}

#[test]
fn delta_does_not_advance_over_broken_projection_metadata() {
    let mut p = pair();
    let binding = managed(&mut p.a, 2);
    let state = upload(&mut p.a, &binding, amount(10.)).state;
    assert_eq!(p.b.sync().unwrap().state, state);
    let renamed = p.a.edit(&state.stamp, Edit::UpdateSource {
        id: binding.source.clone(), name: "Ёж".into(), archived: false, index: 0,
    }).unwrap();
    for (column,value,original) in [
        ("definition", "999999", "1"),
        ("source_id", state.registry.sources[1].id.as_str(), binding.source.as_str()),
        ("first_day", "2026-01-09", binding.period.first.as_str()),
    ] {
        let sql = format!("UPDATE contributions SET {column}=?1");
        p.b.catalog().db.execute(&sql, [value]).unwrap();
        assert!(p.b.sync().is_err(), "metadata drift in {column} advanced the receiver");
        assert_eq!(p.b.snapshot().unwrap(), state);
        p.b.catalog().db.execute(&sql, [original]).unwrap();
    }
    let update = p.b.sync().unwrap();
    assert_eq!(update.io.received, 1);
    assert_eq!(update.state, renamed.state);
    assert_eq!(totals(&p.b, &binding, Selection::All).total.sums[0], Some(10.));
}

#[test]
fn corrupt_or_absent_incoming_block_preserves_the_pinned_projection() {
    let mut p = pair();
    let binding = managed(&mut p.a, 1);
    let old = upload(&mut p.a, &binding, amount(14.)).state;
    p.b.sync().unwrap();
    let next = upload(&mut p.a, &binding, amount(42.)).state;
    let entry = contributions::entries(&p.a.catalog().db).unwrap().pop().unwrap();
    let doc = entry.load(&p.a.catalog().db, &next.registry).unwrap();
    let hash = &parts::Manifest::split(&entry.id, &doc).unwrap().0.blocks[0];
    let file = p.share.path().join("analiz-managed").join(format!("b-{hash}"));
    let original = fs::read(&file).unwrap();
    fs::remove_file(&file).unwrap();
    for absent in [true, false] {
        if !absent { fs::write(&file, vec![b'x'; original.len()]).unwrap(); }
        assert!(p.b.sync().is_err());
        assert_eq!(p.b.snapshot().unwrap(), old);
        assert_eq!(totals(&p.b, &binding, Selection::All).total.sums[0], Some(14.));
    }
    fs::write(&file, original).unwrap();
    assert_eq!(p.b.sync().unwrap().state, next);
    assert_eq!(totals(&p.b, &binding, Selection::All).total.sums[0], Some(42.));
}

#[test]
fn local_client_matrix_fixed_and_growing_payloads() {
    use std::time::Instant;
    for count in [0usize, 1, 2, 3, 10, 11] {
        let cases: &[usize] = if count == 0 { &[0] } else { &[660 / count, 60] };
        for (series, &rows) in cases.iter().enumerate() {
            let mut p = pair();
            let setup = Instant::now();
            if count == 0 {
                let state = p.a.snapshot().unwrap();
                let query = Query {
                    view: state.registry.views[0].id.clone(), definition: 1,
                    sources: Selection::All, window: Window::LastDay,
                };
                assert!(p.b.summary(&state.stamp, &query).unwrap().total.sums[0].is_none());
                println!("MATRIX {}", serde_json::json!({"sources":0,"rows":0,"total":null}));
                continue;
            }
            let binding = managed(&mut p.a, count);
            let sources = p.a.snapshot().unwrap().registry.sources;
            let mut total = 0.0;
            for (i, s) in sources.iter().enumerate() {
                let b = Binding { source: s.id.clone(), ..binding.clone() };
                let value = (i+1) as f64;
                upload(&mut p.a, &b, book(&vec![(Some(value), Some(1.0)); rows]));
                total += value * rows as f64;
            }
            let warm = p.b.sync().unwrap();
            assert_eq!(warm.state.registry.sources.len(), count);
            for c in [&p.a, &p.b] {
                let report = totals(c, &binding, Selection::All);
                assert_eq!(report.days, 1);
                assert_eq!(report.documents, count);
                assert_eq!(report.total.rows, count * rows);
                assert_eq!(report.total.sums[0], Some(total));
            }
            let before = contributions::entries(&p.b.catalog().db).unwrap();
            let setup_ms = setup.elapsed().as_millis() as u64;
            let now = Instant::now();
            let mut updated = book(&vec![(Some(1.0),Some(1.0)); rows]);
            updated.rows[rows / 2].values[0] = Some(6.0);
            updated.digest = digest(b"fixed cell");
            let author = upload(&mut p.a, &binding, updated.clone());
            let upload_us = now.elapsed().as_micros() as u64;
            assert_eq!(author.io.sent, 2);
            assert_eq!(author.io.reuse_checks, rows.div_ceil(parts::BLOCK_ROWS)-1);
            let started = Instant::now();
            let receiver = p.b.sync().unwrap();
            let sync_us = started.elapsed().as_micros() as u64;
            assert_eq!(receiver.state, author.state);
            assert_eq!(receiver.io.received, 2);
            assert_eq!(receiver.io.reuse_checks, author.io.reuse_checks);
            assert_eq!(receiver.io.incoming, author.io.outgoing);
            let after = contributions::entries(&p.b.catalog().db).unwrap();
            assert_eq!(after.iter().filter(|entry|before.contains(*entry)).count(), count-1);
            let repeat = upload(&mut p.b, &binding, updated);
            assert_eq!((repeat.io.sent, repeat.io.local_writes), (0, 0));
            assert_eq!(author.state, repeat.state);
            for c in [&p.a, &p.b] {
                let report = totals(c, &binding, Selection::All);
                assert_eq!(report.total.sums[0], Some(total + 5.0));
                assert_eq!(report.total.rows, count * rows);
                let only = Selection::Only { ids: vec![binding.source.clone()] };
                assert_eq!(totals(c, &binding, only).total.sums[0], Some(rows as f64 + 5.0));
            }
            println!("MATRIX {}", serde_json::json!({
                "series": if series==0 {"fixed"} else {"growing"},
                "sources": count, "rows": count*rows, "before": total, "after":total+5.0,
                "setup_ms":setup_ms, "author_us":upload_us, "receiver_us":sync_us,
                "initial":warm.io, "author":author.io, "receiver":receiver.io, "repeat":repeat.io,
                "other_entries_unchanged":count-1,
            }));
        }
    }
}

#[test]
fn hundred_warm_reopens_transfer_no_payload_and_do_not_rewrite_the_local_file() {
    let Pair {share, owner, peer, mut a, mut b} = pair();
    let binding = managed(&mut a, 3);
    let state = upload(&mut a, &binding, amount(160.)).state;
    assert_eq!(b.sync().unwrap().state, state);
    drop((a, b));
    let first = owner.path().join("one.sqlite3");
    let second = peer.path().join("two.sqlite3");
    let head = share.path().join(exchange::HEAD);
    let initial = (fs::read(&first).unwrap(), fs::read(&second).unwrap(), fs::read(&head).unwrap());
    let mut times = Vec::new();
    let (mut open_meta,mut sync_meta) = (0,0);
    for i in 0..102 {
        let path = if i == 1 { &second } else { &first };
        let start = std::time::Instant::now();
        let mut client = Client::open(share.path(), path, Grant::Editor).unwrap();
        let opened = client.io();
        let update = client.sync().unwrap();
        // Open also reads the root domain once before its first floor check.
        let guard = "analiz-generation-managed.snapshot";
        let root_bytes = fs::metadata(share.path().join(guard)).unwrap().len();
        let parts_bytes = fs::metadata(share.path().join("analiz-managed").join(guard)).unwrap().len();
        assert_eq!(opened.meta_in, update.io.meta_in + 2 * root_bytes + parts_bytes);
        assert_eq!(update.state, state);
        for io in [&opened, &update.io] {
            assert_eq!((io.local_writes, io.incoming, io.outgoing, io.meta_out), (0,0,0,0));
            assert_eq!((io.sent,io.received,io.verified,io.reuse_checks), (0,0,0,0));
        }
        if i >= 2 {
            open_meta += opened.meta_in;
            sync_meta += update.io.meta_in;
            times.push(start.elapsed().as_micros() as u64);
        }
    }
    assert_eq!(initial.0,fs::read(first).unwrap());
    assert_eq!(initial.1,fs::read(second).unwrap());
    assert_eq!(initial.2,fs::read(head).unwrap());
    assert_eq!(times.len(),100);
    println!("WARM {}",serde_json::json!({"opens":100, "open_meta":open_meta, "sync_meta":sync_meta,
        "payload":0, "local_writes":0, "microseconds":times}));
}

#[test]
fn verified_reserve_requires_the_current_generation_and_forks_into_a_new_empty_store() {
    let mut p = pair();
    let binding = managed(&mut p.a, 1);
    let state = upload(&mut p.a, &binding, amount(42.)).state;
    let target = local();
    let reserve = target.path().join("reserve");
    let stale = p.b.snapshot().unwrap();
    assert!(p.b.backup(&reserve, &stale.stamp).is_err());
    assert!(!reserve.exists());
    assert_eq!(p.b.sync().unwrap().state, state);
    let receipt = p.b.backup(&reserve, &state.stamp).unwrap();
    assert_eq!(receipt.rows, 1);
    let original = fs::read(p.share.path().join(exchange::HEAD)).unwrap();
    let new_folder = local();
    let empty = local();
    let path = empty.path().join("restored");
    let mut bad = receipt.clone();
    bad.sha256 = digest(b"corrupt");
    assert!(Client::restore(&reserve, &bad, new_folder.path(), &path).is_err());
    assert_eq!(fs::read_dir(new_folder.path()).unwrap().count(), 0);
    assert!(!path.exists());
    assert!(Client::restore(&reserve, &receipt, p.share.path(), &path).is_err());
    assert!(!path.exists());
    let mut restored = Client::restore(&reserve, &receipt, new_folder.path(), &path).unwrap();
    let fresh = restored.snapshot().unwrap();
    assert_eq!(fresh.stamp.database, state.stamp.database);
    assert_ne!(fresh.stamp.epoch, state.stamp.epoch);
    assert_eq!(fresh.stamp.revision, 0);
    assert_eq!(fresh.registry, state.registry);
    assert!(restored.edit(&state.stamp, source("Старый запрос")).is_err());
    assert!(Client::open(new_folder.path(), &p.owner.path().join("one.sqlite3"), Grant::Reader).is_err());
    let mut independent = Client::open(new_folder.path(), &empty.path().join("observer"), Grant::Reader).unwrap();
    assert_eq!(totals(&independent, &binding, Selection::All).total.sums[0], Some(42.));
    upload(&mut restored, &binding, amount(84.));
    independent.sync().unwrap();
    assert_eq!(totals(&independent, &binding, Selection::All).total.sums[0], Some(84.));
    assert_eq!(totals(&p.a, &binding, Selection::All).total.sums[0], Some(42.));
    assert_eq!(p.b.sync().unwrap().state, state);
    assert_eq!(fs::read(p.share.path().join(exchange::HEAD)).unwrap(), original);
}

#[test]
fn backup_checks_the_store_independently_of_the_warm_cache() {
    let mut p = pair();
    let binding = managed(&mut p.a, 1);
    let update = upload(&mut p.a, &binding, amount(15.));
    let record = contributions::entries(&p.a.catalog().db).unwrap().pop().unwrap();
    let doc = record.load(&p.a.catalog().db, &update.state.registry).unwrap();
    let manifest = parts::Manifest::split(&record.id,&doc).unwrap().0;
    let key = p.share.path().join("analiz-managed").join(format!("b-{}", manifest.blocks[0]));
    let original = fs::read(&key).unwrap();
    let target = local();
    let reserve = target.path().join("copy");
    fs::write(&key, vec![b'_';original.len()]).unwrap();
    assert!(p.a.backup(&reserve, &update.state.stamp).is_err());
    assert!(!reserve.exists());
    assert_eq!(p.a.snapshot().unwrap(), update.state);
    fs::write(&key, original).unwrap();
    let result = p.a.backup(&reserve, &update.state.stamp).unwrap();
    assert_eq!(result.stamp,update.state.stamp);
    assert!(p.a.backup(&p.share.path().join("bad-reserve"),&update.state.stamp).is_err());
    assert!(!p.share.path().join("bad-reserve").exists());
}

#[test]
fn future_writer_floor_is_enforced_on_an_already_open_client() {
    let mut p = pair();
    let b = managed(&mut p.a, 1);
    let initial = p.b.sync().unwrap().state;
    let preview = check(&p.b, &b, amount(17.0));
    let floor = "analiz-generation-managed.snapshot";
    let primary = p.share.path().join(floor);
    let fragment = p.share.path().join("analiz-managed").join(floor);
    let head = p.share.path().join(exchange::HEAD);
    let before = fs::read(&head).unwrap();
    for attr in ["writer", "reader"] {
        let original = [&primary, &fragment].map(|p| fs::read_to_string(p).unwrap());
        for (file, data) in [&primary, &fragment].into_iter().zip(&original) {
            let changed = data.replace(&format!("\"{attr}\":1"), &format!("\"{attr}\":2"));
            assert_ne!(&changed, data);
            fs::write(file, changed).unwrap();
        }
        assert!(p.b.apply_book(&preview, YES, amount(17.0)).is_err());
        assert!(p.b.edit(&initial.stamp, source("Нельзя")).is_err());
        assert!(p.b.sync().is_err());
        let empty = p.peer.path().join("invalid");
        assert!(Client::open(p.share.path(), &empty, Grant::Editor).is_err());
        assert!(!empty.exists());
        assert_eq!(p.b.snapshot().unwrap(), initial);
        assert_eq!(fs::read(&head).unwrap(), before);
        for (file, data) in [&primary, &fragment].into_iter().zip(original) {
            fs::write(file, data).unwrap();
        }
        assert_eq!(p.b.sync().unwrap().outcome, Outcome::None);
    }
}

#[test]
fn incoming_future_definition_is_rejected_before_replacing_known_facts() {
    let mut p = pair();
    let b = managed(&mut p.a, 1);
    upload(&mut p.a, &b, amount(7.0));
    let previous = p.b.sync().unwrap().state;
    let latest = upload(&mut p.a, &b, amount(18.0)).state;
    let entry = contributions::entries(&p.a.catalog().db).unwrap().pop().unwrap();
    let root = p.share.path().join("analiz-managed");
    let head = p.share.path().join(exchange::HEAD);
    let valid = fs::read(&head).unwrap();
    let tip_hash: String = serde_json::from_slice(&valid).unwrap();
    let commit = fs::read_to_string(root.join(format!("c-{tip_hash}"))).unwrap();

    // Build a synthetic newer peer message with valid content addresses.
    // Keep canonical JSON order, so a checksum or codec failure cannot pass.
    let put = |kind, data: String| {
        let hash = digest(data.as_bytes());
        fs::write(root.join(format!("{kind}-{hash}")), data).unwrap();
        hash
    };
    let doc = fs::read_to_string(root.join(format!("d-{}", entry.parts_hash))).unwrap();
    let updated_doc = put('d', doc.replace("\"definition\":1", "\"definition\":999"));
    assert_ne!(updated_doc, entry.parts_hash);
    let parsed: serde_json::Value = serde_json::from_str(&commit).unwrap();
    let (old, index) = parsed["buckets"].as_object().unwrap().values().find_map(|item| {
        let hash = item.as_str().unwrap();
        let index = fs::read_to_string(root.join(format!("i-{hash}"))).unwrap();
        index.contains(&entry.parts_hash).then_some((hash, index))
    }).unwrap();
    let updated_index = put('i', index.replace(&entry.parts_hash, &updated_doc));
    let updated_commit = put('c', commit.replace(old, &updated_index));
    fs::write(&head, serde_json::to_vec(&updated_commit).unwrap()).unwrap();
    let failure = p.b.sync().err().unwrap();
    assert!(failure.contains("Неизвестная версия определения"), "{failure}");
    assert_eq!(p.b.snapshot().unwrap(), previous);
    assert_eq!(totals(&p.b, &b, Selection::All).total.sums[0], Some(7.0));
    let empty = p.peer.path().join("invalid");
    assert!(Client::open(p.share.path(), &empty, Grant::Reader).is_err());
    assert!(!empty.exists());

    fs::write(&head, valid).unwrap();
    assert_eq!(p.b.sync().unwrap().state, latest);
    assert_eq!(totals(&p.b, &b, Selection::All).total.sums[0], Some(18.0));
}

#[test]
fn reserve_cannot_be_opened_as_a_writable_replica_or_catalog() {
    let mut p = pair();
    let b = managed(&mut p.a, 1);
    let before = upload(&mut p.a, &b, amount(20.0)).state;
    let scratch = local();
    let reserve = scratch.path().join("reserve");
    let receipt = p.a.backup(&reserve, &before.stamp).unwrap();
    let bytes = fs::read(&reserve).unwrap();
    upload(&mut p.a, &b, amount(30.0));
    for grant in [Grant::Reader, Grant::Editor] {
        if let Ok(mut mistaken) = Client::open(p.share.path(), &reserve, grant) {
            let _ = mistaken.sync();
            assert_eq!(digest(&fs::read(&reserve).unwrap()), receipt.sha256, "sync modified the backup");
            panic!("the backup was accepted as a client projection");
        }
        assert_eq!(fs::read(&reserve).unwrap(), bytes);
    }
    assert!(Catalog::open(&reserve).is_err());
    let copy = Catalog::restore(&reserve, &receipt, &scratch.path().join("recovery")).unwrap();
    let query = Query {
        view:b.view, definition:1, sources: Selection::All, window: Window::Fixed{period:b.period},
    };
    let stamp = copy.snapshot().unwrap().stamp;
    assert_eq!(copy.summary(&stamp, &query).unwrap().total.sums[0], Some(20.0));
    assert_eq!(fs::read(&reserve).unwrap(), bytes);
}

#[test]
fn receiver_checks_reused_blocks_even_if_the_cache_still_has_them() {
    for truncate in [false, true] {
        let mut p = pair();
        let b = managed(&mut p.a, 1);
        let mut sample = book(&vec![(Some(1.), Some(2.)); 2 * parts::BLOCK_ROWS]);
        let before = upload(&mut p.a, &b, sample.clone()).state;
        assert_eq!(p.b.sync().unwrap().state, before);
        let entry = contributions::entries(&p.b.catalog().db).unwrap().pop().unwrap();
        let doc = entry.load(&p.b.catalog().db, &before.registry).unwrap();
        let manifest = parts::Manifest::split(&entry.id, &doc).unwrap().0;
        let block = p.share.path().join("analiz-managed").join(format!("b-{}", manifest.blocks[0]));
        let original = fs::read(&block).unwrap();
        sample.rows[parts::BLOCK_ROWS].values[0] = Some(3.);
        sample.digest = digest(b"second fragment changed");
        let next = upload(&mut p.a, &b, sample).state;

        if truncate {
            fs::write(&block, &original[..original.len()-1]).unwrap();
        } else {
            fs::remove_file(&block).unwrap();
        }
        assert!(p.b.sync().is_err(), "advanced despite a missing dependency on a changed manifest");
        assert_eq!(p.b.snapshot().unwrap(), before);
        assert_eq!(totals(&p.b, &b, Selection::All).total.sums[0], Some(64.));
        fs::write(&block, original).unwrap();
        let recovered = p.b.sync().unwrap();
        assert_eq!(recovered.io.reuse_checks, 1);
        assert_eq!(recovered.io.received, 2);
        assert_eq!(recovered.state, next);
        assert_eq!(totals(&p.b, &b, Selection::All).total.sums[0], Some(66.));
    }
}
