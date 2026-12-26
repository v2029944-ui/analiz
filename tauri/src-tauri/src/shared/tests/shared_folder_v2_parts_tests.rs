use super::*;
use crate::storage::report_parts;
use parts::{Input, Review, open, store};

const APPROVED: Review = Review {
    replace: true, other: true, quality: true, ambiguous: true, remove: true, period_exchange: false,
};

const DAY: &str = "2024-01-06";
const NEXT: &str = "2024-01-07";

fn identity() -> Identity {
    Identity { database: [19;16], epoch: 5 }
}

fn profile(root: &Path, role: &str, new: bool) -> (Storage, Client) {
    let store = store(&root.join("share"), identity()).unwrap();
    open(store, if role=="w" {11} else {22}, &root.join(role), new).unwrap()
}

fn reference(root: &Path) -> Checkout {
    tests::source(&root.join("source"), 100);
    for name in ["scratch","w","r","share"] {
        fs::create_dir(root.join(name)).unwrap();
    }
    store(&root.join("share"), identity()).unwrap().initialize().unwrap();
    Checkout::open(&root.join("source/legacy"), &root.join("scratch")).unwrap()
}

fn prepare(root: &Path) -> (Checkout, Input, Client, Client) {
    let old = reference(root);
    let (_,mut w) = profile(root,"w",true);
    let (_,mut r) = profile(root,"r",true);
    w.sync().unwrap();
    let mut input = Input::start(old.storage.connect().unwrap(),&w).unwrap();
    let version = input.send(&mut w,APPROVED).unwrap();
    assert_eq!(r.sync().unwrap(),version);
    assert_eq!(amount(&r.db,DAY),160.0);
    assert_eq!(amount(&r.db,NEXT),60.0);
    (old,input,w,r)
}

pub(super) fn amount(db: &Connection, date: &str) -> f64 {
    db.query_row("SELECT sum(amount) FROM report_rows r JOIN composed_report_days d
                  ON r.report_id=d.report_id JOIN analysis_reports a ON a.report_id=d.report_id
                  WHERE d.day=?1 AND a.valid=1", [date], |r| r.get(0)).unwrap()
}

fn remove(db: &mut Connection, day: &str, slot: i64) {
    let tx = db.transaction().unwrap();
    let id: String = tx.query_row("SELECT report_id FROM composed_report_days WHERE day=?1",
        [day], |r| r.get(0)).unwrap();
    assert_eq!(tx.execute("DELETE FROM daily_report_parts WHERE day=?1 AND source_id=(
        SELECT id FROM report_data_sources WHERE slot=?2)", params![day,slot]).unwrap(),1);
    let remaining: i64 = tx.query_row("SELECT count(*) FROM daily_report_parts WHERE day=?1",
        [day], |r| r.get(0)).unwrap();
    if remaining == 0 {
        tx.execute("DELETE FROM composed_report_days WHERE day=?1", [day]).unwrap();
        tx.execute("DELETE FROM reports WHERE id=?1", [&id]).unwrap();
    } else {
        report_parts::rebuild_daily_report(&tx,day,&id).unwrap();
    }
    tx.commit().unwrap();
}

#[test]
fn last_contribution_removes_materialized_day_and_index() {
    let root = tempfile::tempdir().unwrap();
    let (_old,mut input,mut w,mut r) = prepare(root.path());
    let prior = w.local().unwrap();
    println!("F32_BEFORE_DELETE verified={} sum=160", prior.number);
    remove(&mut input.db, DAY, 1);
    input.send(&mut w,APPROVED).unwrap();
    r.sync().unwrap();
    assert_eq!(amount(&r.db,DAY),60.0);
    remove(&mut input.db, DAY, 2);
    input.send(&mut w,APPROVED).unwrap();
    r.sync().unwrap();
    for db in [&input.db,&w.db,&r.db] {
        assert_eq!(amount(db,NEXT),60.0);
        for table in ["reports","analysis_reports","composed_report_days"] {
            let count: i64 = db.query_row(&format!("SELECT count(*) FROM {table}"),
                [], |r| r.get(0)).unwrap();
            assert_eq!(count,1,"{table}");
        }
    }
}

fn fingerprint(db: &Connection, query: &str) -> String {
    use rusqlite::types::ValueRef;
    let mut stmt = db.prepare(query).unwrap();
    let columns = stmt.column_count();
    let mut rows = stmt.query([]).unwrap();
    let mut digest = Sha256::new();
    while let Some(row) = rows.next().unwrap() {
        for i in 0..columns {
            match row.get_ref(i).unwrap() {
                ValueRef::Integer(x) => { digest.update(b"i"); digest.update(x.to_be_bytes()); }
                ValueRef::Real(x) => { digest.update(b"f"); digest.update(x.to_bits().to_be_bytes()); }
                ValueRef::Null => digest.update(b"n"),
                ValueRef::Blob(s) | ValueRef::Text(s) => {
                    digest.update(b"s");
                    digest.update((s.len() as u64).to_be_bytes());
                    digest.update(s);
                }
            }
        }
    }
    format!("{:x}", digest.finalize())
}

fn proofs(db: &Connection) -> BTreeMap<String,String> {
    let mut result = BTreeMap::new();
    for (table,order) in [
        ("report_data_sources","slot"),("composed_report_days","day"),
        ("daily_report_parts","day,source_id"),
        ("daily_report_part_organizations","day,source_id,organization"),
        ("daily_report_part_rows","day,source_id,row_no"),("daily_report_part_quality","day,source_id"),
        ("reports","id"),("analysis_reports","report_id"),("analysis_orgs","report_id,org"),
        ("report_rows","report_id,row_index"),("storage_revision","singleton"),
        ("import_generation","singleton"),("metric_catalog_revision","singleton"),
    ] {
        let sql = format!("SELECT * FROM {table} ORDER BY {order}");
        result.insert(table.to_string(),fingerprint(db,&sql));
    }
    result.insert("settings".to_string(),fingerprint(db,"SELECT json FROM kv WHERE name='settings'"));
    result
}

fn parity(input: &Input, w: &Client, r: &Client) {
    let expected = proofs(&input.db);
    for db in [&w.db,&r.db] {
        report_parts_snapshot::validate_parts(db).unwrap();
        assert_eq!(expected,proofs(db));
        assert_eq!(db.query_row("PRAGMA integrity_check", [], |r| r.get::<_,String>(0)).unwrap(),"ok");
    }
    assert_eq!(w.local().unwrap(),r.local().unwrap());
}

pub(super) fn source_id(db: &Connection, slot: u8) -> String {
    db.query_row("SELECT id FROM report_data_sources WHERE slot=?1", [slot], |r| r.get(0)).unwrap()
}

pub(super) fn revision(db: &Connection) -> i64 {
    db.query_row("SELECT revision FROM storage_revision", [], |r| r.get(0)).unwrap()
}

pub(super) fn apply(db: &mut Connection, date: &str, slot: u8, orgs: &[&str],
         rows: &[report_parts::PartRow<'_>], issues: Option<&str>, file: u8) -> Result<()> {
    let id = source_id(db,slot);
    let part = report_parts::DayPart {
        day:date, source_id:&id, file_sha256:[file;32], organizations:orgs, rows,
    };
    report_parts::apply_day_part_with_rows(db, revision(db), &part, true, issues, None,
        |visit| rows.iter().copied().try_for_each(visit))?;
    Ok(())
}

pub(super) fn value<'a>(work: &'a str, count: Option<f64>, amount: Option<f64>) -> report_parts::PartRow<'a> {
    report_parts::PartRow { organization:"СМУ16", work, count, amount }
}

fn change_a(db: &mut Connection, amount: f64) {
    apply(db,DAY,1,&["СМУ16"], &[value("Монтаж, м",Some(10.),Some(amount))], None, 88).unwrap();
}

fn transfer(input: &mut Input, w: &mut Client, r: &mut Client) -> Commit {
    let commit = input.send(w,APPROVED).unwrap();
    assert_eq!(r.sync().unwrap(),commit);
    parity(input,w,r);
    commit
}

#[test]
fn exact_rows_coverage_quality_and_source_renames() {
    let root = tempfile::tempdir().unwrap();
    let (_old,mut input,mut w,mut r) = prepare(root.path());
    parity(&input,&w,&r);
    let long = "Длинное имя 東京 ".repeat(410);
    let rows = [
        value(&long,Some(f64::from_bits(0x3ff0000000000001)),Some(-12.25)),
        value("Неизвестно",None,Some(0.0)), value("Ноль",Some(0.0),None),
        value("Дробь",Some(-1.25),Some(13.75)), value("Дробь",Some(-1.25),Some(13.75)),
    ];
    let quality = r#"[{"sequence":1,"kind":"warning","reason":"Проверить","organization":"СМУ16"}]"#;
    apply(&mut input.db,DAY,1,&["СМУ16","ЦЕНТР"],&rows,Some(quality),17).unwrap();
    assert!(input.plan(&w,Review::default()).is_err());
    assert!(input.plan(&w,Review { other:false, ..APPROVED }).is_err());
    assert!(input.plan(&w,Review { quality:false, ..APPROVED }).is_err());
    assert!(input.plan(&w,Review { replace:false, ..APPROVED }).is_err());
    let first = transfer(&mut input,&mut w,&mut r);
    assert_eq!(amount(&r.db,NEXT),60.0);
    apply(&mut input.db,DAY,1,&["СМУ16","ЦЕНТР"],&rows,Some(quality),18).unwrap();
    assert!(input.plan(&w,Review::default()).unwrap().is_none());
    assert_eq!(transfer(&mut input,&mut w,&mut r),first);
    r.store.take_counts();
    apply(&mut input.db,DAY,1,&["СМУ16","ЦЕНТР"],&rows,None,19).unwrap();
    transfer(&mut input,&mut w,&mut r);
    let c = r.store.take_counts();
    assert_eq!(c.rows_written,0);
    assert_eq!(c.indexed, BTreeSet::from([20240106]));
    apply(&mut input.db,DAY,1,&["СМУ16"],&rows,None,20).unwrap();
    transfer(&mut input,&mut w,&mut r);
    let id = source_id(&input.db,1);
    let rev = revision(&input.db);
    report_parts::rename_source(&mut input.db,rev,&id,"Новая группа 東京").unwrap();
    w.store.take_counts();
    transfer(&mut input,&mut w,&mut r);
    assert_eq!(source_id(&r.db,1),id);
    let renamed = w.store.take_counts();
    assert_eq!(renamed.changed,BTreeSet::from([0,1]));
    assert_eq!(renamed.day_indexes,0);
    let tx = input.db.transaction().unwrap();
    tx.execute_batch("CREATE TEMP TABLE admin_org_map(old TEXT PRIMARY KEY,new TEXT);
        INSERT INTO admin_org_map VALUES('СМУ16','Ремонт');
        INSERT OR REPLACE INTO kv VALUES('settings',
        '{\"orgNames\":[\"Ремонт\",\"АВТО\",\"ТРАК\",\"ЦЕНТР\"],\"groups\":[],\"catalog\":[]}');").unwrap();
    report_parts::rename_part_organizations(&tx,&crate::storage::ManagementJob::new()).unwrap();
    tx.commit().unwrap();
    transfer(&mut input,&mut w,&mut r);
    let old: usize = r.db.query_row("SELECT count(*) FROM daily_report_part_rows
        WHERE organization='СМУ16'", [], |r| r.get(0)).unwrap();
    assert_eq!(old,0);
}

#[test]
fn row_order_insertion_and_duplicate_multiplicity_only_touch_changed_groups() {
    let root = tempfile::tempdir().unwrap();
    let (_old,mut input,mut w,mut r) = prepare(root.path());
    let d = "2024-01-08";
    let mut rows = (0..1024).map(|i| value("Работа",Some(2.5),Some((i%17) as f64))).collect::<Vec<_>>();
    apply(&mut input.db,d,1,&["СМУ16"],&rows,None,1).unwrap();
    transfer(&mut input,&mut w,&mut r);
    let step = |i, rows: &[report_parts::PartRow<'_>], input: &mut Input, w:&mut Client,r:&mut Client| {
        apply(&mut input.db,d,1,&["СМУ16"],rows,None,i).unwrap();
        w.store.take_counts();
        r.store.take_counts();
        transfer(input,w,r);
        let a = w.store.take_counts();
        let b = r.store.take_counts();
        assert_eq!(a.changed,b.changed);
        assert_eq!(a.data_written,b.data_read);
        println!("F32_ORDER {}",serde_json::json!({"step":i,"counts":b}));
        b
    };
    rows.insert(0,value("Новая",Some(7.0),Some(8.0)));
    let insert = step(2,&rows,&mut input,&mut w,&mut r);
    assert!(insert.pages <= 5);
    rows.remove(511);
    let delete = step(3,&rows,&mut input,&mut w,&mut r);
    assert!(delete.pages <= 6);
    rows.swap(2,999);
    let swap = step(4,&rows,&mut input,&mut w,&mut r);
    assert!(swap.pages <= 6);
    assert!(swap.changed.iter().all(|k| (k >> 24) & 15 != 1));
}

#[test]
fn interrupted_storage_commit_recovers_same_operation_and_conflict_is_not_rebased() {
    let root = tempfile::tempdir().unwrap();
    let (_old,mut input,mut w,mut r) = prepare(root.path());
    let before = proofs(&r.db);
    change_a(&mut input.db,130.0);
    let p = input.plan(&w,APPROVED).unwrap().unwrap();
    let competing = input.plan(&r,APPROVED).unwrap().unwrap();
    w.store.fault.set(Fault::LostAck);
    assert!(w.submit(&p).is_err());
    assert_eq!(proofs(&w.db),before);
    assert!(r.submit(&competing).is_err());
    for point in [Fault::MidApply,Fault::BeforeIndex,Fault::BeforeLocalCommit] {
        r.store.fault.set(point);
        assert!(r.sync().is_err());
        assert_eq!(proofs(&r.db),before);
        assert_eq!(r.local().unwrap().number,2);
    }
    drop(w);
    let (_,mut w) = profile(root.path(),"w",false);
    assert!(w.sync().is_err());
    let end = w.retry().unwrap();
    assert_eq!(end.number,3);
    assert_eq!(w.submit(&p).unwrap(),end);
    assert_eq!(r.sync().unwrap(),end);
    assert_eq!(amount(&r.db,DAY),190.);
    parity(&input,&w,&r);
    drop(r);
    let (storage,_) = profile(root.path(),"r",false);
    assert_eq!(storage.load().unwrap()["reports"].as_array().unwrap().len(),2);
}

#[test]
fn unsupported_data_and_damaged_content_must_not_advance() {
    let root = tempfile::tempdir().unwrap();
    let (old,input,mut w,mut r) = prepare(root.path());
    let before = w.local().unwrap();
    assert!(Store::new(&root.path().join("share"),identity()).unwrap().tip().is_err());
    let pilot = tempfile::tempdir().unwrap();
    Store::create(pilot.path(),identity()).unwrap();
    assert!(store(pilot.path(),identity()).unwrap().tip().is_err());
    let id = source_id(&input.db,1);
    input.db.execute("UPDATE daily_report_parts SET content_sha256=zeroblob(32)
        WHERE day=?1 AND source_id=?2", params![DAY,id]).unwrap();
    assert!(input.plan(&w,APPROVED).is_err());
    assert!(pending(&w.db,&w.store).unwrap().is_none());
    assert_eq!(w.local().unwrap(),before);
    assert_eq!(r.sync().unwrap(),before);
    assert!(w.retry().is_err());
    let db = old.storage.connect().unwrap();
    db.execute("INSERT INTO reports(id,report_type,period_start,period_end,json)
        VALUES('extra','week','2024-02-01','2024-02-07','{}')",[]).unwrap();
    assert!(input.plan(&r,APPROVED).is_err());
    let separate = tempfile::tempdir().unwrap();
    let old = reference(separate.path());
    let (_,mut c) = profile(separate.path(),"r",true);
    c.sync().unwrap();
    let db = old.storage.connect().unwrap();
    db.execute("INSERT INTO reports(id,report_type,period_start,period_end,json)
        VALUES('ordinary','week','2024-02-01','2024-02-07','{}')",[]).unwrap();
    assert!(Input::start(db,&c).is_err());
}

fn event(client: &Client, op: &str, n: usize, elapsed: std::time::Duration,
         prior: u64, source_changes: u64, check_all: bool) {
    let count = client.db.total_changes()-prior;
    let c = client.store.take_counts();
    if matches!(op,"idle"|"author-idle"|"final"|"author-final") {
        assert_eq!((c.data_read,c.data_written,c.meta_written,c.local_writes,count),(0,0,0,0,0));
        assert_eq!(c.first_imports+c.rows_read+c.pages+c.day_indexes+c.branches+c.local_commits,0);
        assert!(c.storage.empty() && c.meta_read>0);
    }
    let current = client.local().unwrap();
    let first = matches!(op,"seed"|"initial"|"author-idle"|"idle");
    assert_eq!(amount(&client.db,DAY), if first {160.} else {190.});
    assert_eq!(amount(&client.db,NEXT),60.);
    let other = fingerprint(&client.db,"SELECT * FROM daily_report_part_rows WHERE day='2024-01-07'
        OR (day='2024-01-06' AND source_id=(SELECT id FROM report_data_sources WHERE slot=2))
        ORDER BY day,source_id,row_no");
    let hashes = check_all.then(|| proofs(&client.db));
    let path: String = client.db.query_row("SELECT file FROM pragma_database_list WHERE name='main'",
        [],|r|r.get(0)).unwrap();
    let bytes = fs::metadata(&path).unwrap().len();
    let wal = fs::metadata(format!("{path}-wal")).map(|m|m.len()).unwrap_or_default();
    println!("F32_EVENT {}",serde_json::json!({
        "n":n,"op":op,"pid":std::process::id(),"us":elapsed.as_micros() as u64,
        "root":current.root,"commit":current.id().unwrap(),"gen":current.number,
        "db_bytes":bytes,"wal_length":wal,"storage_sql_changes":count,"reference_changes":source_changes,
        "amount":amount(&client.db,DAY),"neighbor":amount(&client.db,NEXT),
        "unchanged":other,"proofs":hashes,"stats":c,
    }));
}

fn reader_step(root: &Path, op: &str, n: usize) {
    let start = std::time::Instant::now();
    let (_,mut client) = profile(root,"r",op=="initial");
    client.sync().unwrap();
    event(&client,op,n,start.elapsed(),0,0,op!="idle");
}

fn child(root: &Path, op: &str) {
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", std::thread::current().name().unwrap(), "--nocapture", "--test-threads=1"])
        .env("ANALIZ_TYPED_FIXTURE", root.file_name().unwrap())
        .env("ANALIZ_TYPED_STEP", op);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd,0x08000000);
    let out = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(),"{op}: {stdout} {}",String::from_utf8_lossy(&out.stderr));
    let json = stdout.lines().find_map(|s| s.split_once("F32_EVENT ")).unwrap().1;
    let v:serde_json::Value = serde_json::from_str(json).unwrap();
    assert_eq!(v["op"],op);
    println!("F32_EVENT {json}");
}

pub(super) fn history(db: &mut Connection, n: usize, change: bool) {
    let mut rows = vec![value("История",Some(1.0),Some(2.5));n];
    if change {
        rows[n/2].amount = Some(3.75);
    }
    apply(db,"2024-01-05",1,&["СМУ16"],&rows,None,if change {78} else {77}).unwrap();
}

fn reference_digests(db: &Connection, op: &str) {
    println!("F32_ORACLE {}",serde_json::json!({"op":op,"proofs":proofs(db)}));
}

#[test]
fn actual_f32_restarts_and_size_series() {
    let n = std::env::var("ANALIZ_TYPED_ROWS").unwrap_or_else(|_| "0".into()).parse::<usize>().unwrap();
    assert!(matches!(n,0|25|10000|100000|1000000));
    if let Ok(name) = std::env::var("ANALIZ_TYPED_FIXTURE") {
        assert!(name.starts_with("typed-synthetic-") && name.chars().all(|x| x.is_ascii_alphanumeric() || x=='-'));
        let root = std::env::temp_dir().join(name);
        assert_eq!(fs::read(root.join("test-only")).unwrap(), b"current F32");
        let step = std::env::var("ANALIZ_TYPED_STEP").unwrap();
        assert!(matches!(step.as_str(),"initial"|"idle"|"receive"|"history-reader"|"final"));
        reader_step(&root,&step,n);
        return;
    }
    let lab = tempfile::Builder::new().prefix("typed-synthetic-").tempdir().unwrap();
    let root = lab.path();
    fs::write(root.join("test-only"),b"current F32").unwrap();
    let old = reference(root);
    let mut original = old.storage.connect().unwrap();
    if n>0 {
        history(&mut original,n,false);
    }
    let start = std::time::Instant::now();
    let (_,mut w) = profile(root,"w",true);
    w.sync().unwrap();
    let mut input = Input::start(original,&w).unwrap();
    let before = input.db.total_changes();
    input.send(&mut w,APPROVED).unwrap();
    event(&w,"seed",n,start.elapsed(),0,input.db.total_changes()-before,true);
    reference_digests(&input.db,"seed");
    drop(w);
    child(root,"initial");
    let start = std::time::Instant::now();
    let (_,mut w) = profile(root,"w",false);
    w.sync().unwrap();
    event(&w,"author-idle",n,start.elapsed(),0,0,false);
    drop(w);
    for _ in 0..if n==0 {100} else {1} {
        child(root,"idle");
    }
    // Real F-32 import of the replacement workbook. Keep only its active fact
    // and file digest; the original stable source and report IDs belong to G2.
    tests::source(&root.join("replacement"),130);
    let other = Checkout::open(&root.join("replacement/legacy"),&root.join("scratch")).unwrap();
    let replaced = other.storage.connect().unwrap();
    let (digest,work,count,price): ([u8;32],String,f64,f64) = replaced.query_row(
        "SELECT p.file_sha256,r.work,r.count,r.amount FROM daily_report_parts p
         JOIN daily_report_part_rows r USING(day,source_id) JOIN report_data_sources s
         ON s.id=p.source_id WHERE s.slot=1 AND p.day=?1", [DAY],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap();
    assert_eq!(price,130.);
    drop(replaced);
    let (_,mut w) = profile(root,"w",false);
    let start = std::time::Instant::now();
    let before = input.db.total_changes();
    let id = source_id(&input.db,1);
    let part = report_parts::DayPart { day:DAY,source_id:&id,organizations:&["СМУ16"],
        rows:&[value(&work,Some(count),Some(price))],file_sha256:digest };
    let rev = revision(&input.db);
    report_parts::apply_day_part(&mut input.db,rev,&part,true).unwrap();
    input.send(&mut w,APPROVED).unwrap();
    assert_eq!(w.store.counters.borrow().indexed,BTreeSet::from([20240106]));
    assert_eq!(w.store.counters.borrow().rows_written,1);
    let k = (20240106u64 << 32) | (1 << 28);
    assert_eq!(w.store.counters.borrow().changed,BTreeSet::from([0,k,k | (1<<24)]));
    event(&w,"change",n,start.elapsed(),0,input.db.total_changes()-before,true);
    reference_digests(&input.db,"change");
    child(root,"receive");
    let before = w.db.total_changes();
    let start = std::time::Instant::now();
    let input_before = input.db.total_changes();
    let rev = revision(&input.db);
    let same = report_parts::apply_day_part(&mut input.db,rev,&part,true).unwrap();
    assert_eq!(same,report_parts::PartChange::Unchanged);
    input.send(&mut w,APPROVED).unwrap();
    event(&w,"identical",n,start.elapsed(),before,input.db.total_changes()-input_before,false);

    // Stock export and real legacy reopen run separately from v2 measurements.
    let original_folder = root.join("source/legacy");
    let publication = old.snapshot.prepare_publication(&old.storage).unwrap();
    let size = fs::metadata(&publication.source).unwrap().len();
    publication.admit_parts(None).unwrap();
    let generation = publication.publish().unwrap();
    let total = fs::metadata(path(&original_folder,generation)).unwrap().len();
    let reopened = Checkout::open(&original_folder,&root.join("scratch")).unwrap();
    let check = reopened.storage.connect().unwrap();
    assert_eq!(proofs(&check),proofs(&input.db));
    println!("F32_STOCK {}",serde_json::json!({"generation":generation,"payload":size,"file":total,
        "rows":n+4,"proofs":proofs(&check)}));
    drop(check);
    if n>0 {
        let before = w.db.total_changes();
        let input_before = input.db.total_changes();
        let start = std::time::Instant::now();
        history(&mut input.db,n,true);
        input.send(&mut w,APPROVED).unwrap();
        assert_eq!(w.store.counters.borrow().rows_written,1);
        assert!(w.store.counters.borrow().pages<=3);
        event(&w,"history-writer",n,start.elapsed(),before,input.db.total_changes()-input_before,true);
        reference_digests(&input.db,"history-writer");
        child(root,"history-reader");
    }
    drop(w);
    child(root,"final");
    let start = std::time::Instant::now();
    let (_,mut w) = profile(root,"w",false);
    w.sync().unwrap();
    event(&w,"author-final",n,start.elapsed(),0,0,true);
}

#[test]
fn missing_leaf_and_sql_failure_keep_both_indexes_and_marker() {
    let root = tempfile::tempdir().unwrap();
    let (_old,mut input,mut w,mut r) = prepare(root.path());
    let old = r.local().unwrap();
    let prior = proofs(&r.db);
    change_a(&mut input.db,130.);
    let end = input.send(&mut w,APPROVED).unwrap();
    let key = (20240106u64 << 32) | (1 << 28) | (1 << 24);
    let bytes: Vec<u8> = w.db.query_row("SELECT value FROM v2_chunks WHERE k=?1",
        [key], |r|r.get(0)).unwrap();
    let file = w.store.object(b'P',&hash(&bytes)).unwrap();
    let hidden = file.with_extension("unreachable");
    fs::rename(&file,&hidden).unwrap();
    assert!(r.sync().is_err());
    assert_eq!(r.local().unwrap(),old);
    assert_eq!(proofs(&r.db),prior);
    fs::rename(&hidden,&file).unwrap();
    r.db.execute_batch("CREATE TEMP TRIGGER stop_index BEFORE INSERT ON main.report_rows
        BEGIN SELECT RAISE(ABORT,'test failed index'); END;").unwrap();
    assert!(r.sync().is_err());
    assert_eq!(r.local().unwrap(),old);
    assert_eq!(proofs(&r.db),prior);
    r.db.execute_batch("DROP TRIGGER stop_index").unwrap();
    assert_eq!(r.sync().unwrap(),end);
    parity(&input,&w,&r);
    r.db.execute("UPDATE storage_revision SET revision=revision+1",[]).unwrap();
    assert!(r.sync().is_err());
}

#[test]
fn ambiguous_duplicates_source_rebinding_and_private_data_fail_closed() {
    let root = tempfile::tempdir().unwrap();
    let (_old,mut input,mut w,mut r) = prepare(root.path());
    let d = "2024-01-08";
    let repeat = value("Дубль",Some(3.0),Some(2.0));
    apply(&mut input.db,d,1,&["СМУ16"],&[repeat,repeat],None,1).unwrap();
    transfer(&mut input,&mut w,&mut r);
    let replacement = [value("Дубль",Some(3.0),Some(1.5)),value("Дубль",Some(3.0),Some(2.5))];
    apply(&mut input.db,d,1,&["СМУ16"],&replacement,None,2).unwrap();
    assert!(input.plan(&w,Review { ambiguous:false, ..APPROVED }).is_err());
    let before = proofs(&r.db);
    transfer(&mut input,&mut w,&mut r);
    assert_ne!(proofs(&r.db)["daily_report_part_rows"],before["daily_report_part_rows"]);
    assert_eq!(amount(&r.db,d),4.0);
    let good = w.local().unwrap();
    apply(&mut input.db,d,1,&["СМУ16"],&replacement,
        Some(r#"[{"reason":"ok","local_path":"synthetic-private.xlsx"}]"#),3).unwrap();
    assert!(input.plan(&w,APPROVED).is_err());
    apply(&mut input.db,d,1,&["СМУ16"],&replacement,None,4).unwrap();
    input.db.execute("INSERT OR REPLACE INTO kv VALUES('config','local-sentinel')",[]).unwrap();
    transfer(&mut input,&mut w,&mut r);
    assert!(w.local().unwrap().number >= good.number);
    for e in fs::read_dir(w.store.folder.join(OBJECTS)).unwrap() {
        let bytes = fs::read(e.unwrap().path()).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        for forbidden in ["local-sentinel","synthetic-private","private-0.xlsx","workspaceToken","local_path"] {
            assert!(!text.contains(forbidden));
        }
    }
    remove(&mut input.db, DAY, 2);
    remove(&mut input.db, NEXT, 2);
    assert!(input.plan(&w,Review { remove:false, ..APPROVED }).is_err());
    transfer(&mut input,&mut w,&mut r);
    input.db.execute("UPDATE report_data_sources SET id=lower(hex(randomblob(16))) WHERE slot=2",[]).unwrap();
    assert!(input.plan(&w,APPROVED).is_err());
}

#[test]
fn unsupported_settings_receipts_and_metric_tables_are_rejected() {
    let root = tempfile::tempdir().unwrap();
    let old = reference(root.path());
    let (_,mut w) = profile(root.path(),"w",true);
    w.sync().unwrap();
    for statement in [
        "INSERT INTO import_receipts VALUES('synthetic',1,1,1,0)",
        "INSERT INTO metric_report_docs VALUES('synthetic','week','2024-01-01','2024-01-07','fixture',0)",
        "INSERT OR REPLACE INTO kv VALUES('settings','{\"groups\":[1]}')",
        "INSERT OR REPLACE INTO kv VALUES('unmapped','1')",
    ] {
        let db = old.storage.connect().unwrap();
        db.execute_batch("BEGIN").unwrap();
        db.execute(statement,[]).unwrap();
        assert!(Input::start(db,&w).is_err());
        assert_eq!(w.store.tip().unwrap().number,1);
    }
}

fn previous_stage(db: &Connection) -> u64 {
    let present: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_temp_master WHERE name='an_row')",
        [], |r| r.get(0),
    ).unwrap();
    if present {
        db.query_row("SELECT count(*) FROM temp.an_row", [], |r| r.get(0)).unwrap()
    } else {
        0
    }
}

#[test]
fn k048_small_operation_does_not_clear_previous_day() {
    let lab = tempfile::tempdir().unwrap();
    let old = reference(lab.path());
    let mut db = old.storage.connect().unwrap();
    let start = db.total_changes();
    history(&mut db, 10_000, false);
    let pending = previous_stage(&db);
    let before = db.total_changes();
    change_a(&mut db, 130.);
    let delta = db.total_changes() - before;
    println!("K048_STAGE first={} retained={pending} second={delta}", before-start);
    assert_eq!(amount(&db, DAY), 190.);
    assert_eq!(amount(&db, NEXT), 60.);
    assert_eq!(amount(&db, "2024-01-05"), 25_000.);
    assert_eq!(pending, 0, "staged rows leaked from preceding index");
    assert!(delta < 100, "small edit cleared prior report");
}

// Count actual effects, including trigger work on WITHOUT ROWID tables.
// Audit callbacks never write to SQLite or change total_changes().
#[derive(Clone, Default)]
struct Effects(std::sync::Arc<std::sync::Mutex<BTreeMap<String,(usize,i64,i64)>>>);

impl Effects {
    fn install(db: &Connection) -> Self {
        use rusqlite::functions::FunctionFlags;
        let effects = Self::default();
        let out = effects.clone();
        db.create_scalar_function("observe_row", 2,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_INNOCUOUS, move |args| {
                let key: String = args.get(0)?;
                let n: i64 = args.get(1)?;
                let mut state = out.0.lock().unwrap();
                let entry = state.entry(key).or_insert((0,n,n));
                entry.0 += 1;
                entry.1 = entry.1.min(n);
                entry.2 = entry.2.max(n);
                Ok(0)
            }).unwrap();
        for (table, column) in [("report_rows","row_index"),("daily_report_part_rows","row_no"),
                                ("report_row_index","row_count"),("reports","rowid")] {
            for action in ["INSERT","UPDATE","DELETE"] {
                let row = if action == "DELETE" { "old" } else { "new" };
                db.execute_batch(&format!(
                    "CREATE TEMP TRIGGER watch_{table}_{action} AFTER {action} ON main.{table}
                     BEGIN SELECT observe_row('{table}.{action}',{row}.{column}); END;"
                )).unwrap();
            }
        }
        effects
    }

    fn take(&self) -> BTreeMap<String,(usize,i64,i64)> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

fn observe_cost<T: serde::Serialize>(db: &Connection, effects: &Effects, role: &str,
    n: usize, elapsed: std::time::Duration, prior: u64, stats: T) -> usize {
    let changes = db.total_changes() - prior;
    let writes = effects.take();
    let index_writes: usize = writes.iter().filter(|(k,_)| k.starts_with("report_rows."))
        .map(|(_,v)|v.0).sum();
    let (name, doc): (String,i64) = db.query_row(
        "SELECT file,(SELECT length(json) FROM reports WHERE period_start='2024-01-05')
         FROM pragma_database_list WHERE name='main'", [], |r| Ok((r.get(0)?,r.get(1)?))).unwrap();
    let info = serde_json::json!({
        "n":n,"role":role,"us":elapsed.as_micros() as u64,"sql":changes,
        "writes":writes,"index":index_writes,"stats":stats,"retained":previous_stage(db),
        "json_bytes":doc,"db":fs::metadata(&name).unwrap().len(),
        "wal":fs::metadata(format!("{name}-wal")).map(|x|x.len()).unwrap_or_default(),
    });
    println!("K048_COST {info}");
    index_writes
}

#[test]
fn k048_one_position_changes_one_derived_row_per_profile() {
    let n = std::env::var("ANALIZ_K048_ROWS").map(|x| x.parse().unwrap()).unwrap_or(25usize);
    assert!(matches!(n,25|10000|100000|1000000));
    let lab = tempfile::tempdir().unwrap();
    let root = lab.path();
    let old = reference(root);
    let mut db = old.storage.connect().unwrap();
    let source = Effects::install(&db);
    let before = db.total_changes();
    let start = std::time::Instant::now();
    history(&mut db,n,false);
    observe_cost(&db,&source,"load",n,start.elapsed(),before,());
    let (_,mut w) = profile(root,"w",true);
    let (_,mut r) = profile(root,"r",true);
    w.sync().unwrap();
    let mut input = Input::start(db,&w).unwrap();
    let start = std::time::Instant::now();
    input.send(&mut w,APPROVED).unwrap();
    r.sync().unwrap();
    println!("K048_COLD n={n} us={}",start.elapsed().as_micros());
    let wa = Effects::install(&w.db);
    let ra = Effects::install(&r.db);
    w.store.take_counts();
    r.store.take_counts();
    source.take();
    let before = input.db.total_changes();
    let start = std::time::Instant::now();
    change_a(&mut input.db,130.);
    observe_cost(&input.db,&source,"small",n,start.elapsed(),before,());
    let before = w.db.total_changes();
    let start = std::time::Instant::now();
    input.send(&mut w,APPROVED).unwrap();
    observe_cost(&w.db,&wa,"small-w",n,start.elapsed(),before,w.store.take_counts());
    let before = r.db.total_changes();
    let start = std::time::Instant::now();
    r.sync().unwrap();
    observe_cost(&r.db,&ra,"small-r",n,start.elapsed(),before,r.store.take_counts());
    let before = input.db.total_changes();
    let start = std::time::Instant::now();
    history(&mut input.db,n,true);
    observe_cost(&input.db,&source,"replace",n,start.elapsed(),before,());
    let before = w.db.total_changes();
    let start = std::time::Instant::now();
    let end = input.send(&mut w,APPROVED).unwrap();
    let wc = observe_cost(&w.db,&wa,"writer",n,start.elapsed(),before,w.store.take_counts());
    let before = r.db.total_changes();
    let start = std::time::Instant::now();
    assert_eq!(r.sync().unwrap(), end);
    let rc = observe_cost(&r.db,&ra,"reader",n,start.elapsed(),before,r.store.take_counts());
    let expected = proofs(&input.db);
    for db in [&w.db,&r.db] {
        assert_eq!(proofs(db),expected);
        assert_eq!(amount(db,"2024-01-05"),n as f64 * 2.5 + 1.25);
        assert_eq!(amount(db,DAY),190.);
        assert_eq!(amount(db,NEXT),60.);
    }
    assert_eq!((wc,rc),(1,1),"unchanged derived rows were rewritten");
}

pub(super) fn expect_api(storage: &Storage, rev: i64, total: f64, count: i64) -> Vec<u8> {
    let filter = crate::storage::ReadFilter {
        report_type: Some("day".into()), start: Some(DAY.into()), end: Some(DAY.into()),
        ..Default::default()
    };
    let aggregate = storage.aggregate(rev, &filter).unwrap();
    assert_eq!(aggregate.amount, Some(total));
    assert_eq!(aggregate.rows, count);
    let rows = storage.row_page(rev, &filter, None, 20).unwrap();
    assert_eq!(rows.len(), count as usize);
    let reports = storage.report_page(rev, &filter, None, 20).unwrap();
    assert_eq!(reports.len(), 1);
    serde_json::to_vec(&(reports, rows, aggregate)).unwrap()
}

pub(super) fn check_equal_total(db: &Connection, a: &str, b: &str, prior: bool) {
    assert_eq!(source_id(db,1),a);
    assert_eq!(source_id(db,2),b);
    assert_eq!(amount(db,DAY),190.);
    assert_eq!(amount(db,NEXT),60.);
    let contributions: i64 = db.query_row(
        "SELECT count(*) FROM daily_report_parts WHERE day=?1", [DAY], |r|r.get(0),
    ).unwrap();
    assert_eq!(contributions,2);
    let mut stmt = db.prepare(
        "SELECT p.source_id,p.work,p.count,p.amount FROM daily_report_part_rows p
         JOIN report_data_sources s ON s.id=p.source_id
         JOIN daily_report_part_organizations o USING(day,source_id,organization)
         WHERE p.day=?1 ORDER BY s.slot,p.row_no",
    ).unwrap();
    let facts = stmt.query_map([DAY], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,
        r.get::<_,Option<f64>>(2)?,r.get::<_,f64>(3)?))).unwrap()
        .collect::<rusqlite::Result<Vec<_>>>().unwrap();
    let mut expected = vec![(a.to_string(),"Keep".to_string(),Some(10.),if prior {100.} else {130.})];
    if prior {
        expected.push((a.to_string(),"Gone".into(),Some(3.),30.));
    }
    expected.push((b.to_string(),"Gone".into(),Some(6.),60.));
    for _ in 0..2 {
        expected.push((b.to_string(),"Ноль 東京".into(),Some(0.),0.));
    }
    assert_eq!(facts, expected);
    let (size,issue,warning,link): (usize,String,bool,String) = db.query_row(
        "SELECT i.row_count,json_extract(r.json,'$.issues[0].reason'),a.warned,
                json_extract(r.json,'$.issues[0].source_id')
         FROM composed_report_days d JOIN reports r ON r.id=d.report_id
         JOIN report_row_index i USING(report_id) JOIN analysis_reports a USING(report_id)
         WHERE d.day=?1", [DAY], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
    ).unwrap();
    assert_eq!(size, expected.len());
    assert_eq!(issue,if prior {"first"} else {"second"});
    assert!(warning);
    assert_eq!(link,a);
}

#[test]
fn k048_equal_total_removes_only_the_selected_gone_and_keeps_zero_duplicates() {
    let root = tempfile::tempdir().unwrap();
    let (old,mut input,mut w,mut r) = prepare(root.path());
    let a = source_id(&input.db,1);
    let b = source_id(&input.db,2);
    let org: String = input.db.query_row(
        "SELECT organization FROM daily_report_part_organizations WHERE day=?1 AND source_id=?2",
        params![DAY,b],|r|r.get(0),
    ).unwrap();
    let issue = |name:&str| format!(r#"[{{"sequence":1,"reason":"{name}","kind":"warning","organization":"СМУ16"}}]"#);
    apply(&mut input.db,DAY,1,&["СМУ16"],&[
        value("Keep",Some(10.),Some(100.)),value("Gone",Some(3.),Some(30.)),
    ],Some(&issue("first")),42).unwrap();
    let row_b = |work,qty,amount| report_parts::PartRow {
        organization: &org, work, count: Some(qty), amount: Some(amount),
    };
    apply(&mut input.db,DAY,2,&[&org],&[
        row_b("Gone",6.,60.),row_b("Ноль 東京",0.,0.),row_b("Ноль 東京",0.,0.),
    ],None,43).unwrap();
    let base = transfer(&mut input,&mut w,&mut r);
    for db in [&input.db,&w.db,&r.db] { check_equal_total(db,&a,&b,true); }
    let revision_before = revision(&r.db);
    let previous = proofs(&r.db);
    let stable = "SELECT * FROM daily_report_parts WHERE day='2024-01-07' OR source_id=(
        SELECT id FROM report_data_sources WHERE slot=2) ORDER BY day,source_id";
    let prior_hash = fingerprint(&r.db,stable);
    let expected_day = fingerprint(&r.db,"SELECT * FROM composed_report_days ORDER BY day");
    expect_api(&old.storage,revision_before,190.,5);
    let replace = |db:&mut Connection| apply(db,DAY,1,&["СМУ16"],
        &[value("Keep",Some(10.),Some(130.))],Some(&issue("second")),44);
    replace(&mut input.db).unwrap();
    assert!(input.plan(&w,Review {other:false,..APPROVED}).is_err());
    let other = input.plan(&w,APPROVED).unwrap().unwrap();
    w.db.execute_batch("CREATE TEMP TABLE captured(payload BLOB);
        CREATE TEMP TRIGGER capture_intent AFTER UPDATE OF pending ON main.state
        WHEN NEW.pending IS NOT NULL BEGIN INSERT INTO captured VALUES(NEW.pending); END;").unwrap();
    let next = input.send(&mut w,APPROVED).unwrap();
    let bytes: Vec<u8> = w.db.query_row("SELECT payload FROM captured",[],|r|r.get(0)).unwrap();
    let p: Intent = unseal(b'J',&bytes).unwrap();
    assert_ne!(p.id().unwrap(),other.id().unwrap());
    assert!(w.submit(&other).is_err());
    assert_eq!(next.number,base.number+1);
    assert_ne!(next.root,base.root);
    assert_eq!(revision(&w.db),revision_before+1);
    // Fail after the first changed row and again after all derived writes.
    r.db.execute_batch(
        "CREATE TEMP TRIGGER fail_gone BEFORE UPDATE ON main.report_rows
         WHEN NEW.row_index=1 BEGIN SELECT RAISE(ABORT,'injected shift failure'); END;",
    ).unwrap();
    assert!(r.sync().is_err());
    r.db.execute_batch("DROP TRIGGER fail_gone").unwrap();
    for point in [Fault::BeforeIndex,Fault::BeforeLocalCommit] {
        assert_eq!(r.local().unwrap(),base);
        check_equal_total(&r.db,&a,&b,true);
        assert_eq!(proofs(&r.db),previous);
        r.store.fault.set(point);
        assert!(r.sync().is_err());
    }
    assert_eq!(proofs(&r.db),previous);
    assert_eq!(r.local().unwrap(),base);
    assert_eq!(r.sync().unwrap(),next);
    assert_eq!(w.submit(&p).unwrap(),next);
    parity(&input,&w,&r);
    replace(&mut input.db).unwrap();
    assert_eq!(input.send(&mut w,APPROVED).unwrap(),next);
    drop(w);
    drop(r);
    let (ws,mut w) = profile(root.path(),"w",false);
    let (rs,mut r) = profile(root.path(),"r",false);
    for c in [&mut w,&mut r] {
        assert_eq!(c.sync().unwrap(),next);
        assert_eq!(c.store.take_counts().data_read,0);
        assert_eq!(revision(&c.db),revision_before+1);
        assert_eq!(fingerprint(&c.db,stable),prior_hash);
        assert_eq!(fingerprint(&c.db,"SELECT * FROM composed_report_days ORDER BY day"),expected_day);
        check_equal_total(&c.db,&a,&b,false);
    }
    let api = expect_api(&old.storage,revision_before+1,190.,4);
    for s in [&ws,&rs] {
        assert_eq!(expect_api(s,revision_before+1,190.,4),api);
    }
    // Independent full generic parser in a rolled-back control transaction.
    let mut db = old.storage.connect().unwrap();
    let tx = db.transaction().unwrap();
    let id: String = tx.query_row("SELECT report_id FROM composed_report_days WHERE day=?1",
        [DAY],|r|r.get(0)).unwrap();
    assert!(crate::storage::analytics::index_analysis_report_in(&tx,&id,||Ok(())).unwrap());
    assert_eq!(proofs(&tx),proofs(&r.db));
    println!("K048_EQUAL 190/5 -> 190/4 generation={} revision={} stable={prior_hash}",
        next.number,revision_before+1);
}

#[test]
fn k048_rejects_invalid_manifest_and_unguarded_document_changes() {
    let root = tempfile::tempdir().unwrap();
    let (_old,mut input,mut w,mut r) = prepare(root.path());
    let prior = r.local().unwrap();
    change_a(&mut input.db,130.);
    let next = input.send(&mut w,APPROVED).unwrap();
    let id: String = r.db.query_row("SELECT report_id FROM composed_report_days WHERE day=?1",
        [DAY],|row|row.get(0)).unwrap();
    r.db.execute("UPDATE report_row_index SET row_count=0 WHERE report_id=?1",[&id]).unwrap();
    assert!(r.sync().is_err());
    assert_eq!(r.local().unwrap(),prior);
    r.db.execute("UPDATE report_row_index SET row_count=2 WHERE report_id=?1",[&id]).unwrap();
    assert_eq!(r.sync().unwrap(),next);
    let rev = revision(&r.db);
    r.db.execute("UPDATE reports SET json=json WHERE id=?1",[&id]).unwrap();
    assert_eq!(revision(&r.db),rev+1);
    for table in ["report_row_index","report_rows","analysis_orgs","analysis_reports"] {
        assert_eq!(r.db.query_row(&format!("SELECT count(*) FROM {table} WHERE report_id=?1"),
            [&id],|row|row.get::<_,usize>(0)).unwrap(),0);
    }
    assert!(r.sync().is_err());
}

#[test]
fn k048_source_rejects_a_day_linked_to_different_document_bounds() {
    let root = tempfile::tempdir().unwrap();
    let old = reference(root.path());
    let mut db = old.storage.connect().unwrap();
    assert_eq!(db.execute("UPDATE reports SET period_end='2024-01-08'
        WHERE period_start=?1",[DAY]).unwrap(),1);
    let before = proofs(&db);
    let result = apply(&mut db,DAY,1,&["СМУ16"],
        &[value("Keep",Some(10.),Some(130.))],None,120);
    assert!(result.is_err(), "a generated document cannot supersede different bounds");
    assert_eq!(proofs(&db),before);
}

#[test]
fn preview9_quality_above_leaf_limit_roundtrips_and_can_be_removed() {
    let root = tempfile::tempdir().unwrap();
    let (_old, mut input, mut w, mut r) = prepare(root.path());
    let rows = [value("Тест", Some(2.), Some(10.))];
    let list: Vec<_> = (1..=2400).map(|i| serde_json::json!({
        "sequence":i, "reason":"Проверить показание", "kind":"warning", "organization":"СМУ16"
    })).collect();
    let issues = serde_json::to_string(&list).unwrap();
    assert!(issues.len() > LIMIT);
    apply(&mut input.db, "2024-01-08", 1, &["СМУ16"], &rows, Some(&issues), 87).unwrap();
    assert!(input.plan(&w, Review { quality:false, ..APPROVED }).is_err());
    transfer(&mut input, &mut w, &mut r);
    let actual: String = r.db.query_row("SELECT issues FROM daily_report_part_quality WHERE day='2024-01-08'",[],|r|r.get(0)).unwrap();
    assert_eq!(actual, issues);
    apply(&mut input.db, "2024-01-08", 1, &["СМУ16"], &rows, None, 88).unwrap();
    transfer(&mut input, &mut w, &mut r);
    assert_eq!(r.db.query_row("SELECT count(*) FROM daily_report_part_quality WHERE day='2024-01-08'",[],|r|r.get::<_,usize>(0)).unwrap(),0);
}

// The shape describes already parsed contributions, not an Excel parser or SMB benchmark.
#[test]
fn sparse_history_and_dense_day_preserve_the_other_contributions() {
    use std::time::Instant;
    let shape = std::env::var("ANALIZ_HISTORY_SHAPE").unwrap_or_default();
    let (days, dense, background, repeats) = match shape.as_str() {
        "" => (4, 128, 12, 1),
        "wide" => (1000, 10000, 100, 3),
        "short" => (100, 10000, 1000, 3),
        _ => panic!("unknown synthetic history shape"),
    };
    let lab = tempfile::tempdir().unwrap();
    let root = lab.path();
    let old = reference(root);
    let mut db = old.storage.connect().unwrap();
    let orgs = ["СМУ16", "АВТО", "ТРАК", "ЦЕНТР"];
    let names: Vec<_> = (0..dense).map(|i| format!("Операция {}", i / 4)).collect();
    let mut rows: Vec<_> = names.iter().enumerate().map(|(i, name)| report_parts::PartRow {
        organization: orgs[i % 4], work: name, count: Some(1.), amount: Some(2.5),
    }).collect();
    let start = Instant::now();
    for i in 0..days {
        let day: String = db.query_row("SELECT date('2020-01-01',?1 || ' days')", [i],
            |r| r.get(0)).unwrap();
        apply(&mut db, &day, 1, &orgs, &rows[..background], None, 65).unwrap();
    }
    let target = "2024-01-05";
    apply(&mut db, target, 1, &orgs, &rows, None, 66).unwrap();
    let prep = start.elapsed().as_micros();
    let (_, mut w) = profile(root, "w", true);
    w.sync().unwrap();
    let mut input = Input::start(db, &w).unwrap();
    let start = Instant::now();
    let mut end = input.send(&mut w, APPROVED).unwrap();
    let publish = start.elapsed().as_micros();
    let start = Instant::now();
    let (_, mut r) = profile(root, "r", true);
    assert_eq!(r.sync().unwrap(), end);
    println!("HISTORY_LOAD {days} {dense} {background} {prep} {publish} {}", start.elapsed().as_micros());
    drop(r);
    let mut expected = dense as f64 * 2.5;
    for iteration in 0..repeats {
        let start = Instant::now();
        let (_, mut r) = profile(root, "r", false);
        assert_eq!(r.sync().unwrap(), end);
        let idle = start.elapsed().as_micros();
        let c = r.store.take_counts();
        assert_eq!((c.data_read, c.data_written, c.local_writes, c.first_imports), (0,0,0,0));
        assert!(c.storage.empty());
        w.store.take_counts();
        for kind in ["small", "dense"] {
            let previous = end.clone();
            observe_pages(&w,&r);
            let start = Instant::now();
            if kind == "small" {
                change_a(&mut input.db, if iteration % 2 == 0 { 130. } else { 100. });
            } else {
                let changed = iteration % 2 == 0;
                rows[dense / 2].amount = Some(if changed { 3.75 } else { 2.5 });
                expected = dense as f64 * 2.5 + if changed { 1.25 } else { 0. };
                apply(&mut input.db, target, 1, &orgs, &rows, None, 67 + iteration).unwrap();
            }
            let prepare = start.elapsed().as_micros();
            let writing = Instant::now();
            end = input.send(&mut w, APPROVED).unwrap();
            let writer = writing.elapsed().as_micros();
            let receiving = Instant::now();
            assert_eq!(r.sync().unwrap(), end);
            let reader = receiving.elapsed().as_micros();
            let wc = w.store.take_counts();
            let rc = r.store.take_counts();
            println!("HISTORY_STEP {}",serde_json::json!({
                "days":days, "step":iteration, "kind":kind, "open_us":idle,
                "prepare_us":prepare, "writer_us":writer, "reader_us":reader,
                "payload":rc.data_read, "service":rc.meta_read, "writer":wc.storage, "reader":rc.storage
            }));
            // Returning to a prior value may reuse a content-addressed page.
            check_pages(&w, &r, &wc, &rc, &previous, &end);
            assert_eq!(wc.data_read, rc.data_read);
            assert!(rc.data_read > 0 && wc.data_written <= rc.data_read);
            if iteration == 0 { assert_eq!(wc.data_written, rc.data_read); }
            for c in [wc,rc] {
                assert_eq!((c.storage.index_writes,c.rows_written,c.day_indexes), (1,1,1));
                assert_eq!(c.storage.document_rows, if kind == "dense" { dense as u64 } else { 2 });
            }
            assert_eq!(amount(&r.db, target), expected);
            assert_eq!(amount(&r.db, DAY), if iteration % 2 == 0 { 190. } else { 160. });
            assert_eq!(amount(&r.db, NEXT), 60.);
        }
    }
    drop(w);
    for role in ["w", "r"] {
        let (_, mut client) = profile(root, role, false);
        assert_eq!(client.sync().unwrap(), end);
        assert!(client.store.take_counts().storage.empty());
        assert_eq!(amount(&client.db, target), expected);
        assert_eq!(amount(&client.db, DAY), 190.);
        assert_eq!(amount(&client.db, NEXT), 60.);
        assert_eq!(proofs(&client.db), proofs(&input.db));
    }
}

#[test]
fn manual_large_day_checks_work_before_splitting_value_pages() {
    let root = tempfile::tempdir().unwrap();
    let (_old, mut input, w, r) = prepare(root.path());
    let text = "Я".repeat(1200);
    let mut rows = vec![value(&text, Some(1.), Some(2.)); 63];
    rows[31] = value("Монтаж\n/ демонтаж", Some(1.), Some(2.));
    apply(&mut input.db, DAY, 1, &["СМУ16"], &rows, None, 70).unwrap();
    assert!(input.plan(&w, APPROVED).is_ok(), "punctuation must survive a split page");
    rows[31] = value("Монтаж\n/private/root", Some(1.), Some(2.));
    apply(&mut input.db, DAY, 1, &["СМУ16"], &rows, None, 71).unwrap();
    assert!(input.plan(&w, APPROVED).is_ok(), "a path-like title is still text on split pages");
    rows[31] = value("Монтаж\n/private/root\u{7f}", Some(1.), Some(2.));
    apply(&mut input.db, DAY, 1, &["СМУ16"], &rows, None, 72).unwrap();
    assert!(input.plan(&w, APPROVED).is_err(), "oversized page skipped control validation");
    for client in [&w, &r] {
        assert_eq!(amount(&client.db, DAY), 160.);
        assert_eq!(amount(&client.db, NEXT), 60.);
    }
}

#[test]
fn review9_large_value_blocks_round_trip_and_shrink() {
    let root = tempfile::tempdir().unwrap();
    let (_old, mut input, mut w, mut r) = prepare(root.path());
    for size in [1100, 30000, 3] {
        let text = format!(r"Узел\Б / В {}", "Я".repeat(size));
        let rows = vec![value(&text, Some(0.), Some(2.)); 63];
        apply(&mut input.db, DAY, 1, &["СМУ16"], &rows, None, 71).unwrap();
        transfer(&mut input, &mut w, &mut r);
        assert_eq!(amount(&r.db, DAY), 186.);
        for db in [&w.db, &r.db] {
            let exact: usize = db.query_row(
                "SELECT count(*) FROM daily_report_part_rows WHERE day=?1 AND work=?2",
                [DAY,&text], |r| r.get(0)).unwrap();
            assert_eq!(exact, 63);
            let max: usize = db.query_row("SELECT max(length(value)) FROM v2_chunks", [],
                                          |row| row.get(0)).unwrap();
            assert!(max <= LIMIT);
        }
    }
}

#[test]
fn numeric_stage_matches_complete_rebuild_without_reindexing_other_source() {
    let lab = tempfile::tempdir().unwrap();
    let (_old, mut input, mut w, mut r) = prepare(lab.path());
    let rows = [
        value("Сборка", Some(0.), Some(0.1)),
        value("Сборка", None, Some(1.2)),
        value("Пропуск", Some(3.), None),
    ];
    apply(&mut input.db, DAY, 2, &["СМУ16"], &rows, None, 60).unwrap();
    transfer(&mut input, &mut w, &mut r);
    let before = proofs(&w.db);
    let effects = Effects::install(&w.db);
    let mut changed = rows;
    changed[1].amount = Some(0.0);
    apply(&mut input.db, DAY, 2, &["СМУ16"], &changed, None, 61).unwrap();
    let id = source_id(&w.db, 2);
    let part = report_parts::DayPart {
        day: DAY, source_id: &id, file_sha256: [61;32], organizations: &["СМУ16"], rows: &changed,
    };
    let tx = w.db.transaction().unwrap();
    report_parts::apply_checked_part(&tx, &part, true, None, None, true,
        |visit| changed.iter().copied().try_for_each(visit)).unwrap();
    let written = effects.take();
    assert_eq!(written["daily_report_part_rows.UPDATE"], (1,1,1));
    assert_eq!(written["report_rows.UPDATE"], (1,2,2));
    assert!(!written.contains_key("report_rows.DELETE") && !written.contains_key("report_rows.INSERT"));
    assert_eq!(proofs(&tx), proofs(&input.db));
    tx.rollback().unwrap();
    assert_eq!(proofs(&w.db), before);
    transfer(&mut input, &mut w, &mut r);
    // A null/zero transition and a reorder must still preserve every field.
    changed[1].count = Some(0.);
    changed.swap(0, 2);
    apply(&mut input.db, DAY, 2, &["СМУ16"], &changed, None, 62).unwrap();
    transfer(&mut input, &mut w, &mut r);
}

#[test]
fn review9_multiline_work_round_trips_without_opening_private_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let (_old, mut input, mut w, mut r) = prepare(tmp.path());
    let text = "Монтаж /демонтаж\nоборудования\r\nсекция\t2";
    apply(&mut input.db, DAY, 1, &["СМУ16"], &[value(text, Some(1.), Some(130.))], None, 72).unwrap();
    transfer(&mut input, &mut w, &mut r);
    for db in [&w.db, &r.db] {
        assert_eq!(amount(db, DAY), 190.);
        assert_eq!(amount(db, NEXT), 60.);
        let exact: i64 = db.query_row("SELECT count(*) FROM daily_report_part_rows WHERE work=?1",
                                      [text], |r| r.get(0)).unwrap();
        assert_eq!(exact, 1);
    }
    for (i, work) in ["а\n  /local/file", "а\nc:/local", "а\tprivate.xlsx", "а\npassword=value"].into_iter().enumerate() {
        apply(&mut input.db, DAY, 1, &["СМУ16"], &[value(work, Some(1.), Some(130.))], None, 74 + i as u8).unwrap();
        transfer(&mut input, &mut w, &mut r);
        for db in [&w.db, &r.db] {
            assert_eq!(amount(db, DAY), 190.);
            assert_eq!(amount(db, NEXT), 60.);
            let n: i64 = db.query_row("SELECT count(*) FROM daily_report_part_rows WHERE work=?1",
                                       [work], |r| r.get(0)).unwrap();
            assert_eq!(n, 1);
        }
    }
    for bad in ["а\u{0}б", "а\u{1b}б", "а\u{7f}б", "а\u{85}б"] {
        apply(&mut input.db, DAY, 1, &["СМУ16"], &[value(bad, Some(1.), Some(1.))], None, 73).unwrap();
        assert!(input.plan(&w, APPROVED).is_err(), "{bad:?}");
    }
}

impl Store {
    pub(super) fn audit_payload(&self, role: u8, action: &'static str, id: &str, n: usize) {
        if role == b'P' {
            if let Some(log) = &mut self.counters.borrow_mut().payload_log {
                log.push((action, id.to_owned(), n as u64));
            }
        }
    }
}

fn observe_pages(w: &Client, r: &Client) {
    for client in [w,r] {
        client.store.counters.borrow_mut().payload_log = Some(Vec::new());
    }
}

// Use the applied SQLite chunks as an independent inventory. Equal byte
// counts alone cannot detect a lost page replaced by another of equal size.
fn check_pages(w: &Client, r: &Client, wc: &Counts, rc: &Counts, previous: &Commit, end: &Commit) -> u64 {
    assert_eq!(end.number, previous.number + 1);
    assert_eq!(end.parent, Some(previous.id().unwrap()));
    assert_eq!(wc.changed, rc.changed);
    assert!(!wc.changed.is_empty());
    let inventory = |db: &Connection| {
        let mut objects = BTreeSet::new();
        for &k in &wc.changed {
            let bytes: Vec<u8> = db.query_row("SELECT value FROM v2_chunks WHERE k=?1",
                [k], |row| row.get(0)).unwrap();
            assert!(objects.insert((hash(&bytes), bytes.len() as u64)));
        }
        objects
    };
    let expected = inventory(&w.db);
    assert_eq!(inventory(&r.db), expected);
    let sent = wc.payload_log.as_ref().unwrap();
    let received = rc.payload_log.as_ref().unwrap();
    for log in [sent,received] {
        assert_eq!(log.len(), expected.len());
        assert_eq!(log.iter().map(|(_,id,n)| (id.clone(),*n)).collect::<BTreeSet<_>>(), expected);
    }
    assert!(received.iter().all(|(action,_,_)| *action == "read"));
    assert_eq!(rc.data_written, 0);
    let mut written = 0;
    let mut reused = 0;
    for &(action, ref id, bytes) in sent {
        match action {
            "new" => written += bytes,
            "reused" => reused += bytes,
            _ => panic!("unexpected writer operation"),
        }
        assert_eq!(fs::metadata(w.store.object(b'P',id).unwrap()).unwrap().len(), bytes);
    }
    assert_eq!(written,wc.data_written);
    assert_eq!(written+reused, wc.data_read);
    assert_eq!(wc.data_read, rc.data_read);
    assert_eq!(rc.data_files_read,expected.len());
    assert_eq!(wc.data_files_read,expected.len());
    assert_eq!(wc.data_files_written,sent.iter().filter(|x|x.0=="new").count());
    println!("PAYLOAD_PROOF {}",serde_json::json!({
        "generation":end.number, "parent":end.parent, "id":end.id().unwrap(),
        "publisher":sent, "recipient":received, "written":written, "reused":reused,
    }));
    reused
}

#[test]
fn returning_to_a_prior_sum_reuses_verified_pages_without_rewriting_them() {
    let lab = tempfile::tempdir().unwrap();
    let (_old,mut input,mut w,mut r) = prepare(lab.path());
    let mut previous = w.local().unwrap();
    for n in [130.,100.,130.] {
        w.store.take_counts();
        r.store.take_counts();
        observe_pages(&w,&r);
        change_a(&mut input.db,n);
        let end = input.send(&mut w,APPROVED).unwrap();
        let wc = w.store.take_counts();
        if n == 100. {
            // A reused object is still required by a reader of the prior head.
            let log = wc.payload_log.as_ref().unwrap();
            let (_,id,_) = log.iter().find(|x|x.0=="reused").unwrap();
            let file = w.store.object(b'P',id).unwrap();
            let mut bytes = fs::read(&file).unwrap();
            assert_eq!(hash(&bytes), *id);
            let saved = lab.path().join("missing-leaf");
            let before = proofs(&r.db);
            fs::rename(&file, &saved).unwrap();
            assert!(r.sync().is_err());
            assert_eq!(r.local().unwrap(), previous);
            assert_eq!(proofs(&r.db), before);
            bytes[0] ^= 1;
            fs::write(&file, bytes).unwrap();
            assert!(r.sync().is_err());
            assert_eq!(r.local().unwrap(), previous);
            assert_eq!(proofs(&r.db), before);
            fs::copy(saved, file).unwrap();
            r.store.take_counts();
            observe_pages(&w,&r);
        }
        assert_eq!(r.sync().unwrap(), end);
        let rc = r.store.take_counts();
        let reuse = check_pages(&w,&r,&wc,&rc,&previous,&end);
        if n == 100. { assert!(reuse > 0); }
        previous = end;
        for db in [&w.db,&r.db] {
            assert_eq!(amount(db,DAY), n+60.);
            assert_eq!(amount(db,NEXT), 60.);
            assert_eq!(proofs(db), proofs(&input.db));
        }
    }
    drop((w,r));
    for role in ["w","r"] {
        let (_,mut reopened) = profile(lab.path(), role, false);
        assert_eq!(reopened.sync().unwrap(), previous);
        assert_eq!(reopened.store.take_counts().data_read, 0);
        assert_eq!(proofs(&reopened.db), proofs(&input.db));
    }
}

#[test]
fn typed_work_accepts_free_text_within_technical_limits() {
    for value in [r"private-work\2", "Монтаж/демонтаж", "Монтаж /демонтаж", r"Узел\\секция//", r"М...02\Т.01",
                  "  Узел 1\nØ80 × 1,5\tм² / смена  ", r"ГОСТ 12.0.1\А-01 (№ 3)"] {
        parts::check_import_work(value).unwrap();
    }
    for value in [r"Смета C:\dir\book", "D:/root", r"\\host\share", r"\root", "//host/path",
                  "/etc/local", "строка\n /root", "https://example.invalid", "file:///folder",
                  r"data\..\private", "x/ ./y", "../file", r".\x", r"..\x", r"~\x",
                  r"План (\\host\share)", r"Объект %TEMP%\file", r"План X:folder", "шаг /private/name",
                  "secret = example", "API-Key: example", "пароль = example", "токен: example",
                  "token=example", "password=example", "bearer example"] {
        parts::check_import_work(value).unwrap();
    }
    for value in ["", "  \r\n\t", "a\0b", "a\u{7f}b"] {
        assert!(parts::check_import_work(value).is_err(), "{value:?}");
    }
    for (n,ok) in [(32768,true),(32769,false)] {
        assert_eq!(parts::check_import_work(&"Я".repeat(n)).is_ok(), ok);
    }
    assert!(parts::check_import_work(&r"A\".repeat(22000)).is_err());
}

#[test]
fn technical_labels_are_not_drive_paths() {
    for work in [r"Монтаж \демонтаж", "Монтаж /демонтаж", "Труба D:110 мм", "Рельс L:1500 мм"] {
        assert!(parts::check_import_work(work).is_ok(), "{work}");
    }
}

#[test]
fn punctuation_and_wrapped_work_names_are_data() {
    let values = [
        "Датчики /МодельА/ Перепроверить,",
        "Датчики\n/МодельА/\nПерепроверить,",
        "Датчики\n/МодельА ISX/\nПерепроверить,",
        "Датчики / МодельА / Перепроверить,",
        r"Монтаж \демонтаж",
        r"Монтаж\ демонтаж",
        "Монтаж /демонтаж",
        "Монтаж / демонтаж",
        "Труба D:110 мм",
        "Рельс L:1500 мм",
        "Размер H:1,5 мм",
        "Работа № 2, ремонт. (Ø80 × 1,5; /МодельА/)",
        "Ремонт\n / демонтаж",
        "Сверка формата .xlsx",
        "  Ремонт  , . ; (тест) /  ",
    ];
    let rejected: Vec<_> = values.into_iter().filter_map(|s| parts::check_import_work(s).err().map(|e| (s, e))).collect();
    assert!(rejected.is_empty(), "unexpected refusal: {rejected:?}");
}

#[test]
fn only_the_work_title_accepts_unrestricted_printable_text() {
    for value in [
        r"Датчики /МодельА/ C:\private\report.xlsx",
        r"Датчики /МодельА/ \\server\share",
        "Датчики /МодельА/ ../private",
        "Датчики /МодельА/ /private/root",
        "Датчики /МодельА/ report.xlsx",
        "Датчики /МодельА/ https://example.invalid",
        "Датчики /МодельА/ token=example",
        "Датчики /МодельА/ пароль: example",
    ] { parts::check_import_work(value).unwrap(); }
    assert_eq!(parts::check_import_work("Узел /Тип/ a\0b").unwrap_err(), "work-control");
    for value in [r"C:\demo\book", "https://example.invalid", "password=example", "план.xlsx", "/путь"] {
        parts::check_import_work(value).unwrap();
        assert_eq!(parts::check_import_header(&[value], "[]").unwrap_err(), "XLSX-ORG");
        let issues = serde_json::json!([{"reason":value}]).to_string();
        assert_eq!(parts::check_import_header(&[], &issues).unwrap_err(), "XLSX-QUALITY");
    }
}

#[test]
fn retained_sentence_punctuation_and_dimension_ratios_are_work_data() {
    for title in ["Осмотр /МодельА/.", "Осмотр /МодельА/: проверить", "Осмотр /МодельА/!",
                  "Осмотр /МодельА/?", "Осмотр /МодельА/—проверить", "Осмотр /МодельА/ и /Урал/.",
                  "Ремонт. /МодельА/. Повторить.", "Осмотр\n/МодельА/.", "Осмотр\t/ISX 15/!", "Датчики\n/МодельА/: проверить", "Размер D:12/24 мм"] {
        assert!(parts::check_import_work(title).is_ok(), "{title:?}");
    }
    for title in ["/каталог/.", "/каталог/узел/.", "Осмотр /tmp/.", "Осмотр /var/log/.", "Осмотр /каталог/../",
                  "Осмотр /Модель/.xlsx", "Осмотр /Модель/../узел", "Размер D:12/24/узел мм",
                  "Размер D:12/узел мм", "Размер D:12/24", "Размер D:/12/24 мм"] {
        parts::check_import_work(title).unwrap();
    }
}

pub(super) fn punctuation_samples() -> Vec<String> {
    let ascii = ('!'..='~').filter(char::is_ascii_punctuation);
    let extra = "«»„“”‘’№°±×÷Ø∅²³…–—−·•→↔≤≥≠≈₽€✅🔧";
    let mut cases = Vec::new();
    for c in ascii.chain(extra.chars()) {
        cases.extend([
            format!("{c}Узел{c}"), format!("Узел {c}{c} ДВС"), format!("Деталь\n{c}Тип-1.2{c}\nСнять,"),
            format!("Узел /Тип-1.2/{c}"), format!("Узел {c}/Тип-1.2/{c}"), format!("Узел /{c}/"),
        ]);
    }
    cases
}

#[test]
fn work_titles_accept_printable_punctuation_independently_of_position() {
    let cases = punctuation_samples();
    assert_eq!(cases.len(), 384);
    for title in cases {
        assert!(parts::check_import_work(&title).is_ok(), "{title:?}");
    }
}

#[test]
fn work_titles_do_not_classify_displays_as_paths_or_credentials() {
    let cases = [
        "Осмотр /ДВС/…", "Замена /ИС-2/?!", "Размер D:12/24мм.", "Марка X:LS",
        "Клапан\n/Модель/\nПерепроверить,", "Сервис /М-123/...", "Сервис /Блок/—1",
        r"Пример C:\demo\text.pdf", "//участок/1", "Печать a.xlsx", "file: пример",
        "Обучение https://example.invalid/test", "Token ring", "Сброс пароля Password",
        "Bearer", "data: ТУ", "API_KEY (тест)", "Дата\tвремя\r\n№2", "🛠️ № 2 < 5 & 7 > 1",
    ];
    let failed = cases.iter().filter(|s| parts::check_import_work(s).is_err()).count();
    assert_eq!(failed, 0, "rejected {failed}/{} labels", cases.len());
}
