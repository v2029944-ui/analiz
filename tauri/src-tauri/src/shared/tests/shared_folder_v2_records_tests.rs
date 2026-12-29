use super::*;
use parts::{Input, Review, open};
use records::store;
use serde_json::json;

pub(super) const YES: Review = Review { replace:true, other:true, quality:true, remove:true, ambiguous:true, period_exchange: false, };
const PERIODS: [(&str,&str,&str);3] = [
    ("day","2024-01-10","2024-01-10"),
    ("week","2024-01-06","2024-01-12"),
    ("month","2024-01-01","2024-01-31"),
];

fn identity() -> Identity { Identity { database:[27;16], epoch:8 } }

fn profile(root:&Path, role:&str, new:bool) -> (Storage,Client) {
    let store = store(&root.join("share"),identity()).unwrap();
    open(store, if role=="w" { 31 } else { 32 }, &root.join(role),new).unwrap()
}

fn origin(root:&Path) -> (Checkout,Client) {
    tests::source(&root.join("src"),100);
    for name in ["scratch","share","w","r"] { fs::create_dir(root.join(name)).unwrap(); }
    store(&root.join("share"),identity()).unwrap().initialize().unwrap();
    let (_,mut w) = profile(root,"w",true);
    w.sync().unwrap();
    let old = Checkout::open(&root.join("src/legacy"),&root.join("scratch")).unwrap();
    (old,w)
}

fn report(db:&Connection,id:&str,period:(&str,&str,&str),anchor:Option<&str>) {
    let (kind,start,end) = period;
    let row = json!({"organization":"СМУ16","work":"Сборка • Ω","count":null,"amount":-0.75});
    let mut doc = json!({"id":id,"type":kind,"start":start,"end":end,
        "desktopFolder":"C:\\private777","fileName":"secret777.xlsx","desktopSource":"secret777.xlsx",
        "organizations":["СМУ16"],"warnings":[],"amount":-1.5,"rowCount":3,
        "rows":[row,row,{"organization":"СМУ16","work":"Нуль","count":0,"amount":null}]});
    if let Some(a) = anchor {
        doc["sourceDiagnosticsReport"] = json!(a);
        if a==id { doc["sourceDiagnostics"]=json!({"issues":0,"relevant":0,"deferred":0,"sha256":"0".repeat(64)}); }
    }
    db.execute("INSERT INTO reports VALUES(?1,?2,?3,?4,'secret777.xlsx',?5)",
        params![id,kind,start,end,doc.to_string().as_bytes()]).unwrap();
    if let Some(a) = anchor {
        db.execute("INSERT INTO report_source_diagnostic_links VALUES(?1,?2)",params![id,a]).unwrap();
    }
}

fn metrics(db:&Connection) {
    db.execute_batch("INSERT INTO metric_report_docs VALUES('first','labor','2024-01-01','2024-01-31','test777.xlsx',2),
        ('second','labor','2024-01-02','2024-01-31','Секция',1);
        INSERT INTO metric_report_values VALUES
        ('first',0,NULL,'Монтаж','hours',0.0),('first',0,NULL,'Монтаж','units',1.3),
        ('first',1,'СМУ16','Ω','hours',2.0),('first',1,'СМУ16','Ω','units',-0.125),
        ('second',0,NULL,'Монтаж','hours',1.0),('second',0,NULL,'Монтаж','units',0.25);
        UPDATE metric_catalog_revision SET revision=revision+2").unwrap();
}

fn settings(db:&Connection) {
    let s=json!({"orgNames":["СМУ16","АВТО","ТРАК","ЦЕНТР"],
        "groups":[{"id":"a","name":"Группа","works":["Сборка • Ω","Сборка • Ω"]},
                  {"id":"b","name":"Верх","works":[]}],
        "catalog":[{"work":"Сборка • Ω","organization":"СМУ16"},{"work":"Нуль"}],
        "workGroupTreeParents":[{"child":"a","parent":"b"}]});
    db.execute("INSERT OR REPLACE INTO kv VALUES('settings',?1)",[s.to_string()]).unwrap();
}

fn receipt(db:&Connection) {
    let op="a".repeat(64);
    report(db,&format!("native-{op}-1"),("day","2024-01-14","2024-01-14"),None);
    db.execute("INSERT INTO import_receipts SELECT ?1,revision,1,3,0 FROM storage_revision",[op]).unwrap();
}

pub(super) fn seed(db:&Connection,case:&str) {
    let want=|s:&str| case==s || case=="mixed";
    for p in PERIODS {
        if want(p.0) { report(db,p.0,p,None); }
    }
    if want("links") {
        report(db,"anchor",("day","2024-01-17","2024-01-17"),Some("anchor"));
        report(db,"child",("day","2024-01-18","2024-01-18"),Some("anchor"));
    }
    if want("settings") { settings(db); }
    if want("metrics") { metrics(db); }
    if want("receipt") { receipt(db); }
}

pub(super) fn compare(db:&Connection,r:&Connection) {
    for sql in [
        "SELECT id,report_type,period_start,period_end,json_remove(CAST(json AS TEXT),'$.desktopFolder','$.desktopSource','$.fileName') FROM reports ORDER BY id",
        "SELECT * FROM metric_report_values ORDER BY report_id,row_no,metric",
        "SELECT id,kind,start,end,row_count FROM metric_report_docs ORDER BY id",
        "SELECT * FROM report_source_diagnostic_links ORDER BY report_id",
        "SELECT * FROM import_receipts ORDER BY operation_id",
        "SELECT * FROM storage_revision","SELECT * FROM metric_catalog_revision","SELECT * FROM import_generation",
        "SELECT name,json(CAST(json AS TEXT)) FROM kv WHERE name='settings'",
        "SELECT * FROM daily_report_part_rows ORDER BY day,source_id,row_no",
        "SELECT * FROM report_data_sources ORDER BY slot",
    ] {
        assert_eq!(digest(db,sql),digest(r,sql),"{sql}");
    }
}

pub(super) fn digest(db:&Connection,sql:&str) -> String {
    let mut stmt=db.prepare(sql).unwrap();
    let n=stmt.column_count();
    let mut cursor=stmt.query([]).unwrap();
    let mut h=Sha256::new();
    while let Some(row)=cursor.next().unwrap() {
        h.update(b"row");
        for i in 0..n {
            use rusqlite::types::ValueRef::*;
            match row.get_ref(i).unwrap() {
                Null=>h.update(b"N"),
                Integer(v)=>{ h.update(b"I");h.update(v.to_be_bytes()); }
                Real(v)=>{ h.update(b"R");h.update(v.to_bits().to_be_bytes()); }
                x @ (Text(v)|Blob(v))=>{ h.update(if matches!(x,Text(_)){b"T"}else{b"B"});
                    h.update((v.len() as u64).to_be_bytes());h.update(v); }
            }
        }
    }
    format!("{:x}",h.finalize())
}

fn roundtrip(case:&str) {
    let root=tempfile::tempdir().unwrap();
    let (old,mut w)=origin(root.path());
    let db=old.storage.connect().unwrap();
    seed(&db,case);
    let mut input=Input::start(db,&w).unwrap();
    let next=input.send(&mut w,YES).unwrap();
    let (_,mut r)=profile(root.path(),"r",true);
    assert_eq!(r.sync().unwrap(),next);
    compare(&input.db,&w.db);
    compare(&input.db,&r.db);
}

#[test]
fn records_day() { roundtrip("day"); }
#[test]
fn records_week() { roundtrip("week"); }
#[test]
fn records_month() { roundtrip("month"); }
#[test]
fn records_settings_tree_and_catalog() { roundtrip("settings"); }
#[test]
fn records_metrics() { roundtrip("metrics"); }
#[test]
fn records_diagnostic_links() { roundtrip("links"); }
#[test]
fn records_current_receipt() { roundtrip("receipt"); }
#[test]
fn records_mixed() { roundtrip("mixed"); }

fn ready(root:&Path) -> (Checkout, Input, Client, Storage, Client) {
    let (old,mut w)=origin(root);
    let db=old.storage.connect().unwrap();
    seed(&db,"mixed");
    db.execute("INSERT OR REPLACE INTO kv VALUES('config','\"private777\"')",[]).unwrap();
    let mut input=Input::start(db,&w).unwrap();
    let v=input.send(&mut w,YES).unwrap();
    let (reader,mut r)=profile(root,"r",true);
    r.db.execute("INSERT OR REPLACE INTO kv VALUES('config','\"only-reader\"')",[]).unwrap();
    assert_eq!(r.sync().unwrap(),v);
    compare(&input.db,&r.db);
    w.store.take_counts();
    r.store.take_counts();
    (old,input,w,reader,r)
}

pub(super) fn sql(db:&Connection,s:&str) -> i64 {
    db.query_row(s,[],|r|r.get(0)).unwrap()
}

pub(super) fn compare_index(a:&Connection,b:&Connection) {
    for q in [
        "SELECT * FROM report_row_index ORDER BY report_id",
        "SELECT * FROM report_rows ORDER BY report_id,row_index",
        "SELECT * FROM analysis_orgs ORDER BY report_id,org",
        "SELECT * FROM analysis_reports ORDER BY report_id",
        "SELECT * FROM management_report_meta ORDER BY report_id",
        "SELECT * FROM management_report_orgs ORDER BY report_id,ordinal",
        "SELECT * FROM analysis_groups ORDER BY work",
        "SELECT * FROM analysis_group_nodes ORDER BY key",
        "SELECT * FROM analysis_group_ancestors ORDER BY 1,2",
        "SELECT * FROM analysis_group_names ORDER BY name",
    ] { assert_eq!(digest(a,q),digest(b,q),"{q}"); }
}

// Separate database via the shipping full Parts wire, followed by the normal
// startup projections. The only normalization in compare is the local names.
fn full(old:&Checkout,root:&Path,r:&Connection) {
    use crate::storage::{analytics,management,read_model,ManagementJob};
    let tmp=tempfile::tempdir_in(root).unwrap();
    let wire=tmp.path().join("snapshot");
    report_parts_snapshot::export_parts(old.storage.connect().unwrap(),&wire).unwrap();
    let dir=tmp.path().join("client");
    fs::create_dir(&dir).unwrap();
    let mut other=Storage::new(dir).unwrap();
    report_parts_snapshot::import_parts(&mut other,&wire).unwrap();
    let mut db=other.connect().unwrap();
    let tx=db.transaction().unwrap();
    let docs:Vec<_>=tx.prepare("SELECT id,report_type,period_start,period_end,source_name FROM reports
        WHERE id NOT IN (SELECT report_id FROM composed_report_days)").unwrap().query_map([],|row|Ok(read_model::ReportHeader {
            id:row.get(0)?,report_type:row.get(1)?,period_start:row.get(2)?,period_end:row.get(3)?,source_name:row.get(4)?,
        })).unwrap().collect::<rusqlite::Result<_>>().unwrap();
    for header in docs { management::index_startup_report_in(&tx,&header,&ManagementJob::new()).unwrap(); }
    analytics::rebuild_settings_index(&tx).unwrap();
    tx.commit().unwrap();
    compare(&db,r);
    compare_index(&db,r);
    report_parts_snapshot::validate_parts(r).unwrap();
    assert_eq!(sql(r,"SELECT count(*) FROM pragma_foreign_key_check"),0);
    assert_eq!(sql(r,"SELECT count(*) FROM kv WHERE name='config' AND json='\"only-reader\"'"),1);
}

fn edit(db:&Connection) {
    db.execute_batch("UPDATE reports SET json=json_set(CAST(json AS TEXT),'$.rows[0].amount',-3.25,'$.amount',-4)
        WHERE id='week'").unwrap();
}

#[test]
fn records_full_wire_read_api_and_targeted_cascades() {
    use crate::storage::ReadFilter;
    let temp=tempfile::tempdir().unwrap();
    let (old,mut input,mut w,reader,mut r)=ready(temp.path());
    full(&old,temp.path(),&r.db);
    let summary=reader.metric_summary("labor","2024-01-01","2024-01-31").unwrap();
    assert_eq!((summary.report_count,summary.row_count,summary.values["hours"]),(2,3,Some(3.)));
    let rev=sql(&r.db,"SELECT revision FROM storage_revision");
    let filter=ReadFilter{report_type:Some("week".into()),..Default::default()};
    let page=reader.report_page(rev,&filter,None,20).unwrap();
    assert_eq!(page.len(),1);
    assert_eq!(page[0].id,"week");
    assert_eq!(reader.aggregate(rev,&filter).unwrap().rows,3);
    assert_eq!(sql(&r.db,"SELECT count(*) FROM report_rows WHERE report_id='week' AND count IS NULL"),2);
    let neighbor="SELECT * FROM report_rows WHERE report_id<>'week' ORDER BY report_id,row_index";
    let kept=digest(&r.db,neighbor);
    edit(&input.db);
    input.send(&mut w,YES).unwrap();
    r.sync().unwrap();
    let c=r.store.take_counts();
    assert_eq!((c.records.reports,c.records.metric_cells,c.records.settings,c.day_indexes),(1,0,0,0));
    assert_eq!(kept,digest(&r.db,neighbor));
    assert!(reader.report_page(rev,&filter,None,20).is_err());
    full(&old,temp.path(),&r.db);
    input.db.execute_batch("UPDATE metric_report_values SET value=1.2345678901234567
        WHERE report_id='first' AND row_no=1 AND metric='hours';
        UPDATE metric_catalog_revision SET revision=revision+1").unwrap();
    input.send(&mut w,YES).unwrap();
    r.sync().unwrap();
    let c=r.store.take_counts();
    assert_eq!((c.records.metric_docs,c.records.metric_cells,c.records.reports,c.day_indexes),(0,1,0,0));
    compare(&input.db,&r.db);
    input.db.execute_batch("DELETE FROM metric_report_values WHERE report_id='first';
        DELETE FROM metric_report_docs WHERE id='first'; UPDATE metric_catalog_revision SET revision=revision+1;
        DELETE FROM reports WHERE id='child'; DELETE FROM reports WHERE id='anchor';
        DELETE FROM reports WHERE id='week'; DELETE FROM reports WHERE id LIKE 'native-%'; DELETE FROM import_receipts").unwrap();
    assert!(input.plan(&w,Review { remove:false,..YES }).is_err());
    input.send(&mut w,YES).unwrap();
    r.sync().unwrap();
    let c=r.store.take_counts();
    assert_eq!((c.records.metric_docs,c.records.metric_cells,c.records.links,c.records.receipts),(1,4,2,1));
    assert_eq!(sql(&r.db,"SELECT count(*) FROM report_rows WHERE report_id='week'"),0);
    assert_eq!(sql(&r.db,"SELECT count(*) FROM metric_report_values WHERE report_id='second'"),2);
    full(&old,temp.path(),&r.db);
    input.db.execute_batch("UPDATE kv SET json=json_set(CAST(json AS TEXT),'$.groups[0].name','Новый')
        WHERE name='settings'").unwrap();
    input.send(&mut w,YES).unwrap();
    r.sync().unwrap();
    let c=r.store.take_counts();
    assert_eq!((c.records.reports,c.records.settings,c.day_indexes),(0,1,0));
    full(&old,temp.path(),&r.db);
    for item in fs::read_dir(w.store.folder.join(OBJECTS)).unwrap() {
        let bytes=fs::read(item.unwrap().path()).unwrap();
        let raw=String::from_utf8_lossy(&bytes);
        for word in ["private777","secret777","test777","only-reader","desktopFolder","fileName","desktopSource"] {
            assert!(!raw.contains(word),"{word}");
        }
    }
}

fn workbook_plan(input: &mut Input, writer: &Client) -> Intent {
    // Enough value/order fragments to exercise the concurrent Excel path.
    parts_tests::history(&mut input.db, 1024, false);
    let plan = input.plan(writer, YES).unwrap().unwrap();
    assert!(plan.chunks.len() >= workbook_files::MIN_CHUNKS);
    plan
}

#[test]
fn workbook_object_failure_does_not_expose_a_partial_generation() {
    for role in [b'N', b'P'] {
        let temp = tempfile::tempdir().unwrap();
        let (_old, mut input, mut writer, _storage, mut peer) = ready(temp.path());
        let before = writer.local().unwrap();
        let plan = workbook_plan(&mut input, &writer);
        // Derive an address from this exact intent. Use the last object so
        // that other files have already passed through the workers.
        let mut last = None;
        let mut remember = |bytes: Vec<u8>| {
            let id = hash(&bytes);
            last = Some(id.clone());
            Ok(id)
        };
        if role == b'N' {
            let tx = writer.db.unchecked_transaction().unwrap();
            let mut preview = Apply { db: &tx, store: &writer.store, days: BTreeMap::new() };
            preview.walk_nodes(0, 0, before.root.as_deref(),
                Delta::Publish(Batch::Parts(&plan.chunks)), &mut remember).unwrap();
            tx.rollback().unwrap();
        } else {
            parts::publish_checked(&mut remember, &plan.chunks, None).unwrap();
        }
        let path = writer.store.object(role, &last.unwrap()).unwrap();
        {
            let mut file = fs::File::create_new(&path).unwrap();
            file.write_all(b"wrong object").unwrap();
        }
        let error = writer.submit_with_mode(&plan, SubmitMode::ManualExcel).unwrap_err();
        assert!(error.contains("damaged immutable object"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), b"wrong object");
        let counts = writer.store.take_counts();
        assert_eq!((counts.journal_commits, counts.root_commits, counts.local_commits), (1, 0, 0));
        if role == b'N' {
            assert_eq!(counts.data_files_written, 0);
        } else {
            assert!(counts.data_files_written > 0);
        }
        assert_eq!(writer.local().unwrap(), before);
        assert_eq!(writer.store.tip().unwrap(), before);
        assert_eq!(pending(&writer.db, &writer.store).unwrap().unwrap().id().unwrap(), plan.id().unwrap());
        assert_eq!(peer.sync().unwrap(), before);
        compare(&writer.db, &peer.db);
    }
}

#[test]
fn workbook_publication_recovers_once_and_keeps_the_verified_rows() {
    for fault in [Fault::BeforePointer, Fault::LostAck] {
        let temp = tempfile::tempdir().unwrap();
        let (_old, mut input, mut writer, _storage, mut peer) = ready(temp.path());
        let before = writer.local().unwrap();
        let plan = workbook_plan(&mut input, &writer);
        writer.store.fault.set(fault);
        assert!(writer.submit_with_mode(&plan, SubmitMode::ManualExcel).is_err());
        let counts = writer.store.take_counts();
        assert_eq!(counts.journal_commits, 1);
        assert_eq!(counts.root_commits, usize::from(fault == Fault::LostAck));
        assert!(counts.data_files_written > 0);
        assert_eq!(counts.data_files_read, counts.data_files_written);
        assert_eq!(counts.data_read, counts.data_written);
        assert_eq!(writer.local().unwrap(), before);
        if fault == Fault::BeforePointer {
            assert_eq!(peer.sync().unwrap(), before);
        }
        let committed = writer.retry().unwrap();
        assert_eq!(committed.number, before.number + 1);
        assert_eq!(committed.operation, plan.id().unwrap());
        assert_eq!(writer.store.take_counts().data_files_written, 0);
        assert!(pending(&writer.db, &writer.store).unwrap().is_none());
        assert_eq!(peer.sync().unwrap(), committed);
        compare(&input.db, &writer.db);
        compare(&input.db, &peer.db);
        compare_index(&writer.db, &peer.db);
        drop((peer, _storage));
        let (_, mut reopened) = profile(temp.path(), "r", false);
        assert_eq!(reopened.sync().unwrap(), committed);
        assert_eq!(reopened.store.take_counts().data_read, 0);
        compare(&input.db, &reopened.db);
    }
}

#[test]
fn records_fault_replay_lagged_reader_and_stale_writer() {
    let temp=tempfile::tempdir().unwrap();
    let (_old,input,mut w,_reader,mut r)=ready(temp.path());
    let base=r.local().unwrap();
    let before=digest(&r.db,"SELECT * FROM report_rows ORDER BY report_id,row_index");
    edit(&input.db);
    let intent=input.plan(&w,YES).unwrap().unwrap();
    w.store.fault.set(Fault::LostAck);
    assert!(w.submit(&intent).is_err());
    assert_eq!(w.local().unwrap(),base);
    let next=w.retry().unwrap();
    assert_eq!(next.number,base.number+1);
    assert_eq!(w.submit(&intent).unwrap(),next);
    let mut conflict=intent;
    conflict.nonce[0]^=1;
    assert!(r.submit(&conflict).is_err());
    for point in [Fault::MidApply,Fault::BeforeIndex,Fault::BeforeLocalCommit] {
        r.store.fault.set(point);
        assert!(r.sync().is_err());
        assert_eq!(base,r.local().unwrap());
        assert_eq!(before,digest(&r.db,"SELECT * FROM report_rows ORDER BY report_id,row_index"));
    }
    assert_eq!(r.sync().unwrap(),next);
    compare(&input.db,&r.db);
    drop((_reader,r));
    let (_,mut reopened)=profile(temp.path(),"r",false);
    assert_eq!(reopened.sync().unwrap(),next);
    assert_eq!(reopened.store.take_counts().data_read,0);
    assert!(parts::store(&temp.path().join("share"),identity()).unwrap().tip().is_err());
    assert!(store(&temp.path().join("share"),Identity{epoch:9,..identity()}).unwrap().tip().is_err());
    reopened.db.execute("UPDATE metric_report_values SET value=9 WHERE report_id='first'",[]).unwrap();
    assert!(reopened.sync().is_err());
}

#[test]
fn records_skipped_delete_and_reuse_cannot_retarget_a_child() {
    let temp=tempfile::tempdir().unwrap();
    let (old,mut input,mut w,_reader,mut r)=ready(temp.path());
    let v=r.local().unwrap();
    input.db.execute_batch("DELETE FROM reports WHERE id='child'; DELETE FROM reports WHERE id='anchor'").unwrap();
    input.send(&mut w,YES).unwrap();
    report(&input.db,"anchor",("day","2024-02-01","2024-02-01"),Some("anchor"));
    report(&input.db,"other",("day","2024-02-02","2024-02-02"),Some("anchor"));
    let new=input.send(&mut w,YES).unwrap();
    assert_eq!(new.number,v.number+2);
    w.store.collect().unwrap();
    assert_eq!(r.sync().unwrap(),new);
    assert_eq!(sql(&r.db,"SELECT count(*) FROM report_source_diagnostic_links WHERE report_id='child'"),0);
    full(&old,temp.path(),&r.db);
}

#[test]
fn records_invalid_inputs_never_publish() {
    let mut n=0;
    for bad in [
        "UPDATE reports SET json=json_set(json,'$.unknown',1) WHERE id='day'",
        "UPDATE reports SET json=json_set(json,'$.rows[1].path','bad') WHERE id='day'",
        "UPDATE reports SET json=json_set(json,'$.rows[1].organization','C:\\private777') WHERE id='day'",
        "UPDATE reports SET json=json_set(json,'$.rows[1].work','C:\\private777'||char(127)) WHERE id='day'",
        "UPDATE reports SET json=json_set(json,'$.id','other') WHERE id='day'",
        "UPDATE reports SET json=json_set(json,'$.rows[1].amount',null) WHERE id='day'",
        "UPDATE reports SET json=json_set(json,'$.end','2024-01-13'),period_end='2024-01-13' WHERE id='week'",
        "INSERT INTO reports SELECT 'duplicate',report_type,period_start,period_end,NULL,json_set(json,'$.id','duplicate') FROM reports WHERE id='month'",
        "UPDATE metric_report_docs SET kind='unknown' WHERE id='first';UPDATE metric_catalog_revision SET revision=revision+1",
        "UPDATE metric_report_docs SET source_name='Секция' WHERE id='first';UPDATE metric_catalog_revision SET revision=revision+1",
        "DELETE FROM metric_report_values WHERE report_id='first' AND metric='hours';UPDATE metric_catalog_revision SET revision=revision+1",
        "DELETE FROM metric_report_docs WHERE id='first'",
        "DELETE FROM report_source_diagnostic_links WHERE report_id='child'",
        "UPDATE report_source_diagnostic_links SET anchor_id='no-anchor' WHERE report_id='child'",
        "INSERT INTO import_receipts VALUES('bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',1,1,3,0)",
        "UPDATE import_receipts SET rows=2",
        "UPDATE kv SET json=json_set(json,'$.login','bad') WHERE name='settings'",
        "UPDATE kv SET json=json_set(json,'$.workGroupTreeParents[0].parent','absent') WHERE name='settings'",
    ] {
        let temp=tempfile::tempdir().unwrap();
        let (_old,input,mut w,_reader,_r)=ready(temp.path());
        let base=w.local().unwrap();
        input.db.execute_batch(bad).unwrap();
        let res=input.plan(&w,YES).and_then(|p|w.submit(&p.ok_or("missing mutation")?));
        assert!(res.is_err(),"{bad}");
        assert_eq!(w.store.tip().unwrap(),base);
        assert_eq!(w.local().unwrap(),base);
        n+=1;
    }
    assert_eq!(n,18);
}

pub(super) fn object_sizes(dir:&Path) -> BTreeMap<String,u64> {
    fs::read_dir(dir.join(OBJECTS)).unwrap().map(|x| {
        let e=x.unwrap();
        (e.file_name().to_string_lossy().into_owned(),e.metadata().unwrap().len())
    }).filter(|(s,_)|s.starts_with("P-")).collect()
}

fn measure(client:&Client,step:&str,n:usize,elapsed:std::time::Duration,before:u64,source_changes:u64) {
    let sql_changes=client.db.total_changes()-before;
    let counts=client.store.take_counts();
    let v=client.local().unwrap();
    client.store.take_counts();
    let size=sql(&client.db,"SELECT (SELECT page_count FROM pragma_page_count)*(SELECT page_size FROM pragma_page_size)");
    let data=counts.data_written+counts.data_read;
    if step=="idle" {
        assert_eq!((data,counts.first_imports,counts.root_commits,sql_changes),(0,0,0,0));
        assert!(counts.storage.empty() && counts.records.empty());
    }
    if step.starts_with("small") || step.starts_with("large") {
        assert_eq!(counts.day_indexes,0);
        assert_eq!(counts.records.reports,1);
        assert!(counts.records.index_changes<=12);
        assert!(data<65536,"{step} {n} {data}");
        assert_eq!(counts.records.rows,if step.starts_with("small"){3}else{n});
    }
    println!("RECORD_EVENT {}",json!({"step":step,"n":n,"us":elapsed.as_micros() as u64,
        "sql":sql_changes,"source_sql":source_changes,"bytes":size,"generation":v.number,
        "root":v.root,"counts":counts}));
}

pub(super) fn large(db:&Connection,n:usize) {
    let rows:Vec<_>=(0..n).map(|i|json!({"work":format!("T{i:06}"),"organization":"СМУ16","count":1,
        "amount":if i%2==0 {Some(1.25)}else{None}})).collect();
    let raw=json!({"id":"large","type":"month","start":"2024-03-01","end":"2024-03-31",
        "organizations":["СМУ16"],"rowCount":n,"rows":rows}).to_string();
    db.execute("INSERT INTO reports VALUES('large','month','2024-03-01','2024-03-31',NULL,?1)",[raw.as_bytes()]).unwrap();
}

fn restart(root:&Path) {
    let mut command=std::process::Command::new(std::env::current_exe().unwrap());
    command.args(["--exact",std::thread::current().name().unwrap(),"--nocapture","--test-threads=1"])
        .env("ANALIZ_RECORDS_REOPEN",root.file_name().unwrap());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command,0x08000000);
    let reader=command.output().unwrap();
    let out=String::from_utf8_lossy(&reader.stdout);
    assert!(reader.status.success(),"{out} {}",String::from_utf8_lossy(&reader.stderr));
    let event=out.lines().find_map(|s|s.split_once("RECORD_EVENT ")).unwrap().1;
    println!("RECORD_EVENT {event}");
}

#[test]
fn records_restart_and_scaling() {
    use std::time::Instant;
    let n:usize=std::env::var("ANALIZ_RECORDS_N").unwrap_or_else(|_|"25".into()).parse().unwrap();
    assert!(matches!(n,25|10000|100000));
    if let Ok(name)=std::env::var("ANALIZ_RECORDS_REOPEN") {
        assert!(name.starts_with("records-synthetic-") && name.chars().all(|c|c.is_ascii_alphanumeric()||c=='-'));
        let dir=std::env::temp_dir().join(name);
        assert_eq!(fs::read(dir.join("test-only")).unwrap(),b"records");
        let start=Instant::now();
        let (_reader,mut r)=profile(&dir,"r",false);
        r.sync().unwrap();
        measure(&r,"idle",n,start.elapsed(),0,0);
        assert_eq!(sql(&r.db,"SELECT count(*) FROM report_rows WHERE report_id='large'"),n as i64);
        return;
    }
    let dir=tempfile::Builder::new().prefix("records-synthetic-").tempdir().unwrap();
    let root=dir.path();
    fs::write(root.join("test-only"),b"records").unwrap();
    let (old,mut w)=origin(root);
    let db=old.storage.connect().unwrap();
    seed(&db,"mixed");
    large(&db,n);
    let mut source=db.total_changes();
    let before=w.db.total_changes();
    let start=Instant::now();
    let mut input=Input::start(db,&w).unwrap();
    input.send(&mut w,YES).unwrap();
    measure(&w,"initial-w",n,start.elapsed(),before,input.db.total_changes()-source);
    let start=Instant::now();
    let (reader,mut r)=profile(root,"r",true);
    r.sync().unwrap();
    measure(&r,"initial-r",n,start.elapsed(),0,0);
    compare(&input.db,&r.db);
    drop((reader,r));
    if n==25 {
        for _ in 0..100 { restart(root); }
    }
    let (_,mut r)=profile(root,"r",false);
    for step in ["small","large"] {
        let previous=object_sizes(&w.store.folder);
        source=input.db.total_changes();
        let before=w.db.total_changes();
        let start=Instant::now();
        if step=="small" {edit(&input.db);}
        else {
            input.db.execute("UPDATE reports SET json=json_set(CAST(json AS TEXT),?1,3.25)
                WHERE id='large'",[format!("$.rows[{}].amount",n/2)]).unwrap();
        }
        let v=input.send(&mut w,YES).unwrap();
        measure(&w,&format!("{step}-w"),n,start.elapsed(),before,input.db.total_changes()-source);
        let before=r.db.total_changes();
        let start=Instant::now();
        assert_eq!(r.sync().unwrap(),v);
        measure(&r,&format!("{step}-r"),n,start.elapsed(),before,0);
        let objects=object_sizes(&w.store.folder);
        let created:Vec<_>=objects.iter().filter(|(k,_)| !previous.contains_key(*k)).map(|(_,v)|*v).collect();
        println!("OBJECT_CHECK {}",json!({"n":n,"step":step,"files":created}));
        compare(&input.db,&w.db);
        compare(&input.db,&r.db);
        compare_index(&w.db,&r.db);
    }
    assert_eq!(sql(&r.db,&format!("SELECT count(*) FROM report_rows WHERE report_id='large'
        AND row_index={} AND amount=3.25",n/2)),1);
}

#[test]
fn records_numeric_edit_does_not_rebuild_ordinary_index() {
    let temp=tempfile::tempdir().unwrap();
    let (old,mut input,mut w,_reader,mut r)=ready(temp.path());
    large(&input.db,250);
    input.send(&mut w,YES).unwrap();
    r.sync().unwrap();
    r.store.take_counts();
    input.db.execute_batch("UPDATE reports SET json=json_set(CAST(json AS TEXT),'$.rows[100].amount',2.75)
        WHERE id='large'").unwrap();
    input.send(&mut w,YES).unwrap();
    r.sync().unwrap();
    let c=r.store.take_counts();
    full(&old,temp.path(),&r.db);
    assert!(c.records.index_changes<=12,"{} changes for one value",c.records.index_changes);
}

#[test]
fn records_reject_backwards_metric_revision() { invalid_transition(0); }
#[test]
fn records_reject_backwards_storage_revision() { invalid_transition(1); }
#[test]
fn records_reject_missing_link_deletion() { invalid_transition(2); }

fn invalid_transition(trial:usize) {
    let root=tempfile::tempdir().unwrap();
    let (_old,input,mut w,_reader,_r)=ready(root.path());
    let base=w.local().unwrap();
    let q=match trial {
        0=>"UPDATE metric_report_values SET value=2 WHERE report_id='first';
            UPDATE metric_catalog_revision SET revision=1",
        1=>"UPDATE storage_revision SET revision=0",
        _=>"DELETE FROM reports WHERE id='child'",
    };
    input.db.execute_batch(q).unwrap();
    let mut intent=input.plan(&w,YES).unwrap().unwrap();
    if trial==2 {
        // Simulate a sender forgetting the link tombstone while deleting
        // the report. The legacy cascade alone must not hide this omission.
        intent.chunks.retain(|c| c.0>>60!=4);
    }
    assert!(w.submit(&intent).is_err(),"accepted trial {trial}");
    assert_eq!(w.local().unwrap(),base);
    assert_eq!(w.store.tip().unwrap(),base);
}

#[test]
fn records_semantic_oracle_rejects_multiplicity_type_order_and_target() {
    let root=tempfile::tempdir().unwrap();
    let (_old,input,_w,_reader,r)=ready(root.path());
    let q="SELECT json_remove(CAST(json AS TEXT),'$.desktopFolder','$.desktopSource','$.fileName') FROM reports WHERE id='day'";
    let control=digest(&input.db,q);
    assert_eq!(control,digest(&r.db,q));
    for expr in [
        "json_remove(json,'$.rows[1]')",
        "json_set(json,'$.rows[0].count',0)",
        "json_set(json,'$.rows[0]',json_extract(json,'$.rows[2]'),'$.rows[2]',json_extract(json,'$.rows[0]'))",
        "json_set(json,'$.rows[2].count','0')",
    ] {
        r.db.execute_batch("SAVEPOINT wrong").unwrap();
        r.db.execute(&format!("UPDATE reports SET json={expr} WHERE id='day'"),[]).unwrap();
        assert_ne!(control,digest(&r.db,q));
        r.db.execute_batch("ROLLBACK TO wrong; RELEASE wrong").unwrap();
    }
    let q="SELECT * FROM report_source_diagnostic_links ORDER BY report_id";
    let before=digest(&r.db,q);
    r.db.execute("UPDATE report_source_diagnostic_links SET anchor_id='month' WHERE report_id='child'",[]).unwrap();
    assert_ne!(before,digest(&r.db,q));
    assert!(r.local().is_err());
}

#[test]
fn records_mixed_f32_and_broken_dependencies() {
    use crate::storage::report_parts;
    let root=tempfile::tempdir().unwrap();
    let (old,mut input,mut w,_reader,mut r)=ready(root.path());
    let base=r.local().unwrap();
    let before=digest(&r.db,"SELECT * FROM report_rows WHERE report_id='month' ORDER BY row_index");
    let source:String=input.db.query_row("SELECT id FROM report_data_sources WHERE slot=1",[],|v|v.get(0)).unwrap();
    let rows=[report_parts::PartRow{ organization:"СМУ16", work:"А", count:Some(10.),amount:Some(130.) }];
    let part=report_parts::DayPart{day:"2024-01-06",source_id:&source,file_sha256:[31;32],
        organizations:&["СМУ16"],rows:&rows};
    let rev=sql(&input.db,"SELECT revision FROM storage_revision");
    report_parts::apply_day_part_with_rows(&mut input.db,rev,&part,true,None,None,
        |visit|rows.iter().copied().try_for_each(visit)).unwrap();
    edit(&input.db);
    let prior=object_sizes(&w.store.folder);
    let next=input.send(&mut w,YES).unwrap();
    let files=object_sizes(&w.store.folder);
    let name=files.keys().find(|k| !prior.contains_key(*k)).unwrap();
    let file=w.store.folder.join(OBJECTS).join(name);
    let original=fs::read(&file).unwrap();
    fs::remove_file(&file).unwrap();
    assert!(r.sync().is_err());
    assert_eq!(r.local().unwrap(),base);
    fs::write(&file,b"unknown version").unwrap();
    assert!(r.sync().is_err());
    assert_eq!(r.local().unwrap(),base);
    fs::write(&file,original).unwrap();
    assert_eq!(r.sync().unwrap(),next);
    full(&old,root.path(),&r.db);
    assert_eq!(before,digest(&r.db,"SELECT * FROM report_rows WHERE report_id='month' ORDER BY row_index"));
    assert_eq!(sql(&r.db,"SELECT CAST(sum(amount) AS INTEGER) FROM daily_report_part_rows WHERE day='2024-01-06'"),190);
    assert_eq!(sql(&r.db,"SELECT CAST(sum(amount) AS INTEGER) FROM daily_report_part_rows WHERE day='2024-01-07'"),60);
}

#[test]
fn records_unmapped_column_and_private_shape_block_cutover() {
    let root=tempfile::tempdir().unwrap();
    let (old,w)=origin(root.path());
    let db=old.storage.connect().unwrap();
    db.execute_batch("BEGIN; ALTER TABLE metric_report_docs ADD COLUMN unknown_value TEXT").unwrap();
    assert!(Input::start(db,&w).is_err());
    let db=old.storage.connect().unwrap();
    report(&db,"day",PERIODS[0],None);
    db.execute_batch("UPDATE reports SET json=json_set(json,'$.desktopSource',json_object('data',1)) WHERE id='day'").unwrap();
    let input=Input::start(db,&w).unwrap();
    assert!(input.plan(&w,YES).is_err());
    assert_eq!(w.store.tip().unwrap().number,1);
}

#[test]
fn records_reordered_duplicates_and_fractional_tokens_survive() {
    let root=tempfile::tempdir().unwrap();
    let (old,mut input,mut w,_reader,mut r)=ready(root.path());
    for text in [
        r#"[{"organization":"СМУ16","work":"Нуль","count":0,"amount":null},{"organization":"СМУ16","work":"Ω","count":null,"amount":-1.2345678901234567},{"organization":"СМУ16","work":"Ω","count":null,"amount":-1.2345678901234567}]"#,
        r#"[{"organization":"СМУ16","work":"Ω","count":null,"amount":-1.2345678901234567},{"organization":"СМУ16","work":"Нуль","count":0,"amount":null},{"organization":"СМУ16","work":"Ω","count":null,"amount":-1.2345678901234567}]"#,
        r#"[{"organization":"СМУ16","work":"Ω","count":null,"amount":-1.2345678901234567},{"organization":"СМУ16","work":"Ω","count":null,"amount":-1.2345678901234567}]"#,
    ] {
        input.db.execute("UPDATE reports SET json=json_set(json,'$.rows',json(?1),'$.rowCount',json_array_length(?1)) WHERE id='day'",[text]).unwrap();
        let next=input.send(&mut w,YES).unwrap();
        assert_eq!(r.sync().unwrap(),next);
        full(&old,root.path(),&r.db);
        let actual:String=r.db.query_row("SELECT json_extract(json,'$.rows') FROM reports WHERE id='day'",[],|r|r.get(0)).unwrap();
        assert_eq!(actual,text);
    }
    r.db.execute("DELETE FROM report_rows WHERE report_id='month' AND row_index=0",[]).unwrap();
    assert!(r.sync().is_err());
}

#[test]
fn preview9_historical_receipts_survive_deletion_and_initial_transfer() {
    let tmp = tempfile::tempdir().unwrap();
    let (old, mut w) = origin(tmp.path());
    let db = old.storage.connect().unwrap();
    receipt(&db);
    db.execute("DELETE FROM reports WHERE id LIKE 'native-%'", []).unwrap();
    let mut input = Input::start(db, &w).unwrap();
    let tip = input.send(&mut w, YES).unwrap();
    let (_, mut r) = profile(tmp.path(), "r", true);
    assert_eq!(r.sync().unwrap(), tip);
    assert_eq!(sql(&r.db, "SELECT rows FROM import_receipts"), 3);
    assert_eq!(sql(&r.db, "SELECT count(*) FROM reports WHERE id LIKE 'native-%'"), 0);
    compare(&input.db, &r.db);

    let next = tempfile::tempdir().unwrap();
    let (_old, mut input, mut w, _storage, mut reader) = ready(next.path());
    input.db.execute("DELETE FROM reports WHERE id LIKE 'native-%'", []).unwrap();
    let published = input.send(&mut w, YES).unwrap();
    assert_eq!(reader.sync().unwrap(), published);
    assert_eq!(sql(&reader.db, "SELECT rows FROM import_receipts"), 3);
    compare(&input.db, &reader.db);
}

#[test]
fn preview9_slashes_in_business_names_never_allow_paths_in_source() {
    let tmp = tempfile::tempdir().unwrap();
    let (old, mut w) = origin(tmp.path());
    let db = old.storage.connect().unwrap();
    seed(&db, "mixed");
    db.execute("UPDATE kv SET json=replace(replace(CAST(json AS TEXT),'Сборка • Ω','Монтаж/демонтаж'),'Группа','С/В') WHERE name='settings'", []).unwrap();
    db.execute("UPDATE reports SET json=CAST(replace(CAST(json AS TEXT),'Сборка • Ω','Монтаж/демонтаж') AS BLOB) WHERE id='week'", []).unwrap();
    let mut input = Input::start(db, &w).unwrap();
    input.send(&mut w, YES).unwrap();
    assert_eq!(sql(&w.db, "SELECT count(*) FROM report_rows WHERE work='Монтаж/демонтаж' AND report_id='week'"), 2);
    for s in ["a/b", "/local/data", "../data", "C:/folder/file.xlsx", "ref-not-a-digest"] {
        assert!(records::source(s).is_err());
    }
    compare(&input.db, &w.db);
}

#[test]
fn preview9_metric_source_alias_survives_repeated_publication() {
    let alias = records::source("name.xlsx").unwrap();
    assert_ne!(alias, "name.xlsx");
    assert_eq!(records::source(&alias).unwrap(), alias);
    let tmp = tempfile::tempdir().unwrap();
    let (_old, mut input, mut w, _reader, mut r) = ready(tmp.path());
    input.db.execute("UPDATE metric_report_docs SET source_name=?1 WHERE id='first'", [&alias]).unwrap();
    input.db.execute_batch("UPDATE metric_report_values SET organization='АВТО' WHERE report_id='first' AND row_no=1;
        UPDATE metric_catalog_revision SET revision=revision+1").unwrap();
    let tip = input.send(&mut w, YES).unwrap();
    assert_eq!(r.sync().unwrap(), tip);
    let actual:String = r.db.query_row("SELECT source_name FROM metric_report_docs WHERE id='first'", [], |r|r.get(0)).unwrap();
    assert_eq!(actual, alias);
}

#[test]
fn review9_period_route_cannot_delete_or_redirect_a_week() {
    let lab = tempfile::tempdir().unwrap();
    let (old, mut w) = origin(lab.path());
    let db = old.storage.connect().unwrap();
    report(&db, "week-to-keep", PERIODS[1], None);
    let mut input = Input::start(db, &w).unwrap();
    let expected = input.send(&mut w, YES).unwrap();
    input.db.execute("DELETE FROM reports WHERE id='week-to-keep'", []).unwrap();
    let review = Review { replace: true, period_exchange: true, ..Default::default() };
    assert!(input.plan(&w, review).unwrap_err().contains("confirm deletion"));
    report(&input.db, "different-period", PERIODS[2], None);
    assert!(input.plan(&w, review).unwrap_err().contains("confirm deletion"));
    assert_eq!(w.sync().unwrap(), expected);
}

#[test]
fn review9_multiline_work_in_prior_week_and_group_preserves_exact_text() {
    let tmp = tempfile::tempdir().unwrap();
    let (old, mut w) = origin(tmp.path());
    let db = old.storage.connect().unwrap();
    seed(&db, "mixed");
    let work = "Сборка\nузла\t2\\труба/Ø80";
    let encoded = serde_json::to_string(work).unwrap();
    db.execute("UPDATE kv SET json=replace(CAST(json AS TEXT),'\"Сборка • Ω\"',?1) WHERE name='settings'", [&encoded]).unwrap();
    db.execute("UPDATE reports SET json=CAST(replace(CAST(json AS TEXT),'\"Сборка • Ω\"',?1) AS BLOB) WHERE id='week'", [&encoded]).unwrap();
    let mut input = Input::start(db, &w).unwrap();
    input.send(&mut w, YES).unwrap();
    let n: i64 = w.db.query_row("SELECT count(*) FROM report_rows WHERE report_id='week' AND work=?1",
                               [work], |r| r.get(0)).unwrap();
    assert_eq!(n, 2);
    let values: (String,String) = w.db.query_row(
        "SELECT json_extract(json,'$.groups[0].works[0]'), json_extract(json,'$.catalog[0].work')
         FROM kv WHERE name='settings'", [], |r| Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert_eq!(values, (work.to_owned(),work.to_owned()));
    assert!(records::source(work).is_err());
    compare(&input.db, &w.db);
}

#[test]
fn startup_display_labels_preserve_punctuation_but_reject_paths_and_private_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let (old, mut writer) = origin(tmp.path());
    let db = old.storage.connect().unwrap();
    seed(&db, "mixed");
    let work = "Узел / / Деталь//";
    db.execute("UPDATE kv SET json=replace(replace(CAST(json AS TEXT),'Сборка • Ω',?1),'Группа','Секция/') WHERE name='settings'", [work]).unwrap();
    db.execute("UPDATE reports SET json=CAST(replace(CAST(json AS TEXT),'Сборка • Ω',?1) AS BLOB) WHERE id IN ('week','month')", [work]).unwrap();
    db.execute("UPDATE metric_report_values SET dimension='м//шт.' WHERE dimension='Ω'", []).unwrap();
    let mut input = Input::start(db, &writer).unwrap();
    input.send(&mut writer, YES).unwrap();
    compare(&input.db, &writer.db);
}

#[test]
fn work_titles_in_records_are_text_but_source_paths_stay_private() {
    let temp = tempfile::tempdir().unwrap();
    let (_old, mut input, mut writer, _storage, mut peer) = ready(temp.path());
    let title = r"C:\private777";
    assert!(records::source(title).is_err());
    input.db.execute("UPDATE reports SET json=json_set(json,'$.rows[1].work',?1) WHERE id='day'", [title]).unwrap();
    input.db.execute("UPDATE kv SET json=json_set(CAST(json AS TEXT),'$.groups[0].works[0]',?1,'$.catalog[0].work',?1)
        WHERE name='settings'", [title]).unwrap();
    let published = input.send(&mut writer, YES).unwrap();
    assert_eq!(peer.sync().unwrap(), published);
    for db in [&writer.db, &peer.db] {
        let mut stmt = db.prepare("SELECT work FROM report_rows WHERE report_id='day' ORDER BY row_index").unwrap();
        let names = stmt.query_map([], |row| row.get::<_, String>(0)).unwrap()
            .collect::<rusqlite::Result<Vec<_>>>().unwrap();
        assert_eq!(names, ["Сборка • Ω", title, "Нуль"]);
        let (group, catalog): (String, String) = db.query_row(
            "SELECT json_extract(json,'$.groups[0].works[0]'),json_extract(json,'$.catalog[0].work')
             FROM kv WHERE name='settings'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(group, title);
        assert_eq!(catalog, title);
    }
}
