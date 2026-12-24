use super::*;

#[test]
fn incomplete_v2_must_not_open_as_an_empty_legacy_database() {
    let root = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("analiz-v2")).unwrap();
    let old_head = head(root.path());
    let old_checkout = Checkout::open(root.path(), local.path());
    assert!(old_head.is_err() && old_checkout.is_err(), "legacy head was {old_head:?}");
}

fn identity() -> Identity {
    Identity { database: [7; 16], epoch: 1 }
}

fn fact(day: u32, source: u8, row: u32, qty: i64, amount: i64) -> Edit {
    Edit(Key { day, source, row }, Some(Fact {
        rank: 1, org: source, work: 1, qty: Some(qty), amount: Some(amount),
    }))
}

fn small() -> Vec<Edit> {
    vec![fact(1, 1, 1, 10, 100), fact(1, 2, 1, 5, 60),
         fact(2, 1, 1, 4, 40), fact(2, 2, 1, 2, 20)]
}

fn put(client: &mut Client, edits: Vec<Edit>) -> Commit {
    let intent = client.plan(edits).unwrap();
    client.submit(&intent).unwrap()
}

fn fixture() -> tempfile::TempDir {
    let root = tempfile::Builder::new().prefix("analiz-v2-test-").tempdir().unwrap();
    for name in ["s", "w", "r"] {
        fs::create_dir(root.path().join(name)).unwrap();
    }
    Store::create(&root.path().join("s"), identity()).unwrap();
    root
}

fn client(root: &Path, role: &str, create: bool) -> Client {
    let store = Store::new(&root.join("s"), identity()).unwrap();
    Client::open(store, if role == "w" { 11 } else { 22 }, &root.join(role), create).unwrap()
}

fn pair(root: &Path) -> (Client, Client) {
    let mut w = client(root, "w", true);
    w.sync().unwrap();
    let start = put(&mut w, small());
    let mut r = client(root, "r", true);
    assert_eq!(r.sync().unwrap(), start);
    assert_eq!(r.total(1).unwrap().amount, 160);
    r.store.take_counts();
    w.store.take_counts();
    (w, r)
}

fn assert_idle(c: &Counts) {
    assert!(c.meta_read > 0 && c.local_reads > 0);
    assert_eq!(c.data_read + c.data_written + c.meta_written + c.local_writes, 0);
    assert_eq!(c.rows_read + c.rows_written + c.rows_removed + c.first_imports, 0);
    assert_eq!(c.day_indexes + c.pages + c.branches + c.data_files_read + c.data_files_written, 0);
    assert_eq!(c.journal_commits + c.local_commits + c.root_commits, 0);
    assert!(c.visited.is_empty() && c.changed.is_empty() && c.indexed.is_empty());
}

fn workload_step(root: &Path, op: &str, n: u32) {
    let role = match op {
        "seed" | "change" | "middle" | "again" | "author-idle" | "final" => "w",
        "cold" | "idle" | "receive" | "tail" | "reopen" => "r",
        _ => panic!("unsupported step"),
    };
    let timer = std::time::Instant::now();
    let mut c = client(root, role, matches!(op, "seed" | "cold"));
    let a = fact(1, 1, 1, 10, 130);
    let input = |name: &str| -> Vec<Edit> {
        unseal(b'S', &fs::read(root.join(name)).unwrap()).unwrap()
    };
    let mid = fact(3, 1, n / 2, 1, 4);
    let version = match op {
        "seed" => {
            c.sync().unwrap();
            let mut edits = input("base");
            edits.extend((0..n).map(|i| fact(3, 1, i, 1, 3)));
            put(&mut c, edits)
        }
        "change" | "again" => put(&mut c, input("delta")),
        "middle" => put(&mut c, vec![mid.clone()]),
        _ => c.sync().unwrap(),
    };
    let stats = c.store.take_counts();
    let elapsed = timer.elapsed().as_micros() as u64;
    let main = c.total(1).unwrap();
    let neighbor = c.total(2).unwrap();
    let other = c.total(3).unwrap();
    assert_eq!(c.local().unwrap(), version);
    let initial = matches!(op, "seed" | "cold" | "idle" | "author-idle");
    let last = n > 0 && matches!(op, "middle" | "tail" | "reopen" | "final");
    assert_eq!(version.number, if initial { 2 } else if last { 4 } else { 3 });
    assert_eq!((main.rows, main.qty, main.amount), (2, 15, if initial { 160 } else { 190 }));
    assert_eq!((neighbor.rows, neighbor.qty, neighbor.amount), (2, 6, 60));
    assert_eq!((other.rows, other.qty, other.amount), (n as i64, n as i64, 3 * n as i64 + i64::from(last)));
    match op {
        "seed" | "cold" => {
            assert_eq!(stats.first_imports, 1);
            assert_eq!(stats.rows_written, n as usize + 4);
            assert!(stats.data_read > 0 && stats.day_indexes == 2 + usize::from(n > 0));
        }
        "idle" | "author-idle" | "reopen" | "final" => assert_idle(&stats),
        "again" => {
            assert_eq!(stats.root_commits + stats.pages + stats.day_indexes, 0);
            assert_eq!(stats.data_read + stats.data_written + stats.meta_written, 0);
        }
        _ => {
            let key = if last { mid.0 } else { a.0 };
            assert_eq!(stats.visited, BTreeSet::from([key.leaf()]));
            assert_eq!(stats.changed, stats.visited);
            assert_eq!(stats.indexed, BTreeSet::from([key.day]));
            assert_eq!((stats.rows_removed, stats.rows_written, stats.first_imports), (1, 1, 0));
            assert!(stats.rows_read <= 256 && stats.data_read > 0);
            assert_eq!(stats.data_files_read, 1);
            assert_eq!(stats.data_files_written, usize::from(role == "w"));
            assert_eq!(stats.root_commits, usize::from(role == "w"));
        }
    }
    // Outside measurement. Read back the four exact SQLite facts independently.
    let mut proofs = Vec::new();
    for e in small() {
        let row = c.db.query_row(
            "SELECT rank,org,work,qty,amount FROM facts WHERE k=?1 AND id=?2",
            params![e.0.leaf(), e.0.row], |r| Ok(Fact {
                rank: r.get(0)?, org: r.get(1)?, work: r.get(2)?, qty: r.get(3)?, amount: r.get(4)?,
            }),
        ).unwrap();
        assert_eq!(Some(&row), if !initial && e.0 == a.0 { a.1.as_ref() } else { e.1.as_ref() });
        let page = Page { key: e.0.leaf(), rows: BTreeMap::from([(e.0.row, row)]) };
        proofs.push(hash(&encode(b'P', &page).unwrap()));
    }
    drop(c);
    let size = fs::metadata(root.join(role).join("projection.db")).unwrap().len();
    println!("V2_EVENT {}", serde_json::json!({
        "op": op, "pid": std::process::id(), "role": role, "n": n,
        "gen": version.number, "commit": version.id().unwrap(), "root": version.root,
        "proofs": proofs, "main": main, "neighbor": neighbor, "other": other,
        "stats": stats, "projection_bytes": size, "elapsed_us": elapsed
    }));
}

// Each invocation opens its own SQLite connection in a fresh OS process.
// Only accept a direct child of the test temp directory, never an arbitrary path.
#[test]
fn independent_processes_and_restarts() {
    let n = std::env::var("ANALIZ_V2_ROWS").unwrap_or_else(|_| "0".into()).parse::<u32>().unwrap();
    assert!(matches!(n, 0 | 25 | 10_000 | 100_000 | 1_000_000));
    if let Ok(name) = std::env::var("ANALIZ_V2_FIXTURE") {
        assert!(name.starts_with("analiz-v2-test-") && name.chars().all(|x| x.is_ascii_alphanumeric() || x == '-'));
        let root = std::env::temp_dir().join(name);
        assert_eq!(fs::read(root.join("test-only")).unwrap(), b"v2 synthetic");
        workload_step(&root, &std::env::var("ANALIZ_V2_STEP").unwrap(), n);
        return;
    }
    let root = fixture();
    fs::write(root.path().join("test-only"), b"v2 synthetic").unwrap();
    let base = source(&root.path().join("before"), 100);
    let changed = source(&root.path().join("after"), 130);
    let delta = changed.into_iter().filter(|edit| !base.contains(edit)).collect::<Vec<_>>();
    assert_eq!(delta, vec![fact(1, 1, 1, 10, 130)]);
    fs::write(root.path().join("base"), seal(b'S', &base).unwrap()).unwrap();
    fs::write(root.path().join("delta"), seal(b'S', &delta).unwrap()).unwrap();
    let run = |op: &str| {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", std::thread::current().name().unwrap(), "--nocapture", "--test-threads=1"])
            .env("ANALIZ_V2_FIXTURE", root.path().file_name().unwrap())
            .env("ANALIZ_V2_STEP", op);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
        let result = cmd.output().unwrap();
        let out = String::from_utf8_lossy(&result.stdout);
        assert!(result.status.success(), "{op}: {out} {}", String::from_utf8_lossy(&result.stderr));
        let event = out.lines().find_map(|s| s.split_once("V2_EVENT ")).unwrap().1;
        println!("V2_EVENT {event}");
        let row: serde_json::Value = serde_json::from_str(event).unwrap();
        assert_eq!(row["op"], op);
        row["commit"].clone()
    };
    let first = run("seed");
    assert_eq!(run("cold"), first);
    assert_eq!(run("author-idle"), first);
    for _ in 0..if n == 0 { 100 } else { 1 } {
        assert_eq!(run("idle"), first);
    }
    let new = run("change");
    assert_ne!(first, new);
    assert_eq!(run("receive"), new);
    assert_eq!(run("again"), new);
    let end = if n > 0 {
        let end = run("middle");
        assert_eq!(run("tail"), end);
        end
    } else {
        new
    };
    assert_eq!(run("reopen"), end);
    assert_eq!(run("final"), end);
}

pub(super) fn write_book(path: &Path, org: &str, qty: i64, amount: i64, next: i64) {
    write_contribution(path, org, qty, amount, next, false)
}

pub(super) fn write_contribution(path: &Path, org: &str, qty: i64, amount: i64, next: i64, duplicate: bool) {
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    let mut part = |name: &str, content: &str| {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    };
    let text = |col: char, row: u8, s: &str| {
        format!(r#"<c r="{col}{row}" t="inlineStr"><is><t>{s}</t></is></c>"#)
    };
    let mut sheet = String::from("<worksheet><sheetData>");
    for row in 1..=if duplicate { 4 } else { 3 } {
        sheet.push_str(&format!(r#"<row r="{row}">"#));
        for (a, b, c, count, sum) in [('A', 'B', 'C', qty, amount), ('D', 'E', 'F', next / 10, next)] {
            if row == 1 {
                sheet += &text(a, row, "Работа");
                sheet += &text(b, row, "Количество");
                sheet += &text(c, row, "Сумма");
            } else {
                let sum = if duplicate && row == 2 { 2*sum } else { sum };
                let count = if duplicate && row == 2 { 2*count } else { count };
                sheet += &text(a, row, if row == 2 { org } else { "Монтаж, м" });
                sheet += &format!(r#"<c r="{b}{row}"><v>{count}</v></c><c r="{c}{row}"><v>{sum}</v></c>"#);
            }
        }
        sheet += "</row>";
    }
    sheet += "</sheetData></worksheet>";
    part("xl/worksheets/sheet1.xml", &sheet);
    part("xl/workbook.xml", r#"<workbook xmlns:r="r"><sheets><sheet name="Отчёт" r:id="r1"/></sheets></workbook>"#);
    part("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="r1" Target="worksheets/sheet1.xml"/></Relationships>"#);
    zip.finish().unwrap();
}

// Deliberately narrow bridge for the synthetic two-day integer fixture only.
// No conversion of an arbitrary workbook, catalog, or real profile.
pub(super) fn source(root: &Path, amount: i64) -> Vec<Edit> {
    source_in(root, root.join("legacy"), amount)
}

pub(super) fn source_in(root: &Path, folder: PathBuf, amount: i64) -> Vec<Edit> {
    use crate::storage::shared_runtime::{PartsImportConfirmation, PartsWorkbook, Runtime};
    use analiz_import_core::{LegacyOptions, TripleMapping};

    fs::create_dir(root).unwrap();
    fs::create_dir(&folder).unwrap();
    let personal = root.join("private");
    let lease = crate::storage::AppRestoreLock::acquire_parts_only(&personal).unwrap();
    let runtime = Runtime::with_parts_only(personal, root.join("cache"), &lease).unwrap();
    runtime.grant_folder(folder.clone(), true).unwrap();
    runtime.connect(&folder).unwrap();
    let options = PartsWorkbook::Legacy {
        options: LegacyOptions {
            sheet: "xl/worksheets/sheet1.xml".into(),
            kind: "day".into(),
            start: "2024-01-06".into(),
            organizations: ["СМУ16".into(), "АВТО".into(), "ТРАК".into(), "ЦЕНТР".into()],
            period_dates: Some(vec!["2024-01-06".into(), "2024-01-07".into()]),
            mappings: Some((0..2).map(|i| TripleMapping {
                header_row: 1, work_col: 3 * i + 1, count_col: 3 * i + 2, amount_col: 3 * i + 3,
            }).collect()),
        },
    };
    let flags = PartsImportConfirmation {
        accept_updated_clients: false,
        replace_part: true, accept_other_source: true, accept_quality: true,
    };
    for (slot, org, qty, sum, next) in [(0, "СМУ16", 10, amount, 40), (1, "АВТО", 5, 60, 20)] {
        let path = root.join(format!("private-{slot}.xlsx"));
        write_book(&path, org, qty, sum, next);
        let file = path.to_str().unwrap();
        let token = runtime.status().unwrap().workspace_token;
        let id = &runtime.parts_import_sources(&token).unwrap()[slot].id;
        let review = runtime.preview_parts_import(&token, file, &options, id).unwrap();
        runtime.apply_parts_import(&token, file, &options, id, &review.review_token, &flags).unwrap();
    }
    drop(runtime);
    let local = root.join("read");
    fs::create_dir(&local).unwrap();
    let copy = Checkout::open(&folder, &local).unwrap();
    assert!(is_parts_head(&directory(&folder).unwrap(), copy.snapshot.generation()).unwrap());
    assert!(copy.snapshot.verified_digest().is_some());
    let db = copy.storage.connect().unwrap();
    let mut query = db.prepare(
        "SELECT day,slot,organization,work,count,amount FROM daily_report_part_rows
         JOIN report_data_sources ON source_id=id ORDER BY day,slot,row_no"
    ).unwrap();
    let result: Vec<Edit> = query.query_map([], |r| {
        let date: String = r.get(0)?;
        let day = match date.as_str() {
            "2024-01-06" => 1, "2024-01-07" => 2, _ => panic!("unexpected date"),
        };
        let slot: u8 = r.get(1)?;
        assert_eq!(r.get::<_, String>(2)?, if slot == 1 { "СМУ16" } else { "АВТО" });
        assert_eq!(r.get::<_, String>(3)?, "Монтаж, м");
        let count: f64 = r.get(4)?;
        let amount: f64 = r.get(5)?;
        assert!(count.fract() == 0.0 && amount.fract() == 0.0);
        Ok(fact(day, slot, 1, count as i64, amount as i64))
    }).unwrap().collect::<rusqlite::Result<_>>().unwrap();
    let mut expected = small();
    expected[0] = fact(1, 1, 1, 10, amount);
    assert_eq!(encode(b'S', &result).unwrap(), encode(b'S', &expected).unwrap());
    println!("V2_SOURCE {}", serde_json::json!({
        "head": copy.snapshot.generation(), "digest": copy.snapshot.verified_digest(), "rows": result,
    }));
    result
}

fn page_path(store: &Store, key: Key) -> PathBuf {
    let mut id = store.tip().unwrap().root.unwrap();
    for slot in key.leaf().to_be_bytes() {
        let mut node: Node = decode(b'N', &store.get(b'N', &id).unwrap()).unwrap();
        id = node.children.remove(&slot).unwrap();
    }
    store.object(b'P', &id).unwrap()
}

fn row_count(c: &Client) -> usize {
    c.db.query_row("SELECT count(*) FROM facts", [], |r| r.get(0)).unwrap()
}

#[test]
fn legacy_namespace_roles_and_private_metadata() {
    let root = fixture();
    let (w, _) = pair(root.path());
    let old = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    for name in [GUARD, HEAD] {
        let path = old.path().join(name);
        fs::copy(w.store.folder.join(name), &path).unwrap();
        assert!(head(old.path()).is_err());
        assert!(Checkout::open(old.path(), local.path()).is_err());
        fs::remove_file(path).unwrap();
    }
    assert!(head(&w.store.folder).is_err());
    assert!(Checkout::open(&w.store.folder, local.path()).is_err());
    assert!(Client::open(Store::new(&w.store.folder, identity()).unwrap(), 1, &w.store.folder, true).is_err());
    let path = w.store.folder.join(GUARD);
    for mut bad in [seal(b'H', &identity()).unwrap(), seal(b'G', &identity()).unwrap()] {
        if bad[MAGIC_V2.len()] == b'G' {
            bad[7] = 2;
            let n = bad.len() - 32;
            let digest = Sha256::digest(&bad[..n]);
            bad[n..].copy_from_slice(&digest);
        }
        fs::write(&path, bad).unwrap();
        assert!(w.store.tip().is_err());
    }
    for entry in fs::read_dir(w.store.folder.join(OBJECTS)).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap();
        let body = std::str::from_utf8(&bytes).unwrap();
        for field in ["profile", "token", "xlsx", "nonce", "path", "private", "history"] {
            assert!(!body.to_lowercase().contains(field));
        }
    }
}

#[test]
fn additions_last_deletion_duplicates_moves_and_order() {
    let root = fixture();
    let mut w = client(root.path(), "w", true);
    let mut r = client(root.path(), "r", true);
    w.sync().unwrap();
    let a = fact(1, 1, 1, 10, 100);
    let b = fact(1, 2, 1, 5, 60);
    let duplicate = fact(1, 2, 2, 5, 60);
    put(&mut w, vec![a.clone()]);
    r.sync().unwrap();
    assert_eq!(r.total(1).unwrap().amount, 100);
    put(&mut w, vec![b.clone()]);
    r.sync().unwrap();
    assert_eq!(r.total(1).unwrap().amount, 160);
    assert!(w.plan(vec![a.clone(), a.clone()]).is_err());
    assert!(w.plan(vec![fact(0, 1, 1, 1, 0)]).is_err());
    assert!(w.plan(vec![fact(2, 3, 1, 1, 0)]).is_err());
    put(&mut w, vec![duplicate.clone()]);
    r.sync().unwrap();
    assert_eq!(r.total(1).unwrap().amount, 220);
    assert_eq!(row_count(&r), 3);
    let before = w.local().unwrap();
    w.store.take_counts();
    r.store.take_counts();
    assert_eq!(put(&mut w, vec![duplicate.clone(), b.clone(), a.clone()]), before);
    let noop = w.store.take_counts();
    assert_eq!(noop.data_read + noop.data_written + noop.meta_written, 0);
    assert_eq!(noop.root_commits + noop.day_indexes, 0);
    assert_eq!(r.sync().unwrap(), before);
    assert_idle(&r.store.take_counts());

    let moved = fact(1, 2, 3, 5, 60);
    let after = put(&mut w, vec![Edit(duplicate.0, None), moved.clone()]);
    assert_ne!(after.root, before.root);
    r.sync().unwrap();
    assert_eq!(r.total(1).unwrap().amount, 220);
    let old: i64 = r.db.query_row("SELECT count(*) FROM facts WHERE id=2", [], |r| r.get(0)).unwrap();
    assert_eq!(old, 0);
    let mut missing = fact(1, 2, 5, 0, 0);
    missing.1.as_mut().unwrap().qty = None;
    missing.1.as_mut().unwrap().rank = -1;
    put(&mut w, vec![missing.clone(), fact(1, 2, 1, 7, 70), Edit(moved.0, None)]);
    r.sync().unwrap();
    assert_eq!(r.total(1).unwrap(), Totals { rows: 3, quantities: 2, amounts: 3, qty: 17, amount: 170 });
    r.store.take_counts();
    put(&mut w, vec![Edit(b.0, None), Edit(missing.0, None), fact(2, 1, 6, 7, 70)]);
    r.sync().unwrap();
    let delta = r.store.take_counts();
    assert_eq!(delta.indexed, BTreeSet::from([1, 2]));
    assert_eq!(delta.data_files_read, 1);
    assert_eq!(r.total(1).unwrap().amount, 100);
    assert_eq!(r.total(2).unwrap().amount, 70);
    put(&mut w, vec![Edit(a.0, None), Edit(Key { day: 2, source: 1, row: 6 }, None)]);
    assert!(r.sync().unwrap().root.is_none());
    assert_eq!(r.store.take_counts().data_read, 0);
    assert_eq!(row_count(&r), 0);
    assert_eq!(r.total(1).unwrap(), Totals::default());
}

#[test]
fn large_leaf_insert_front_and_remove_middle_preserve_multiplicity() {
    let root = fixture();
    let (mut w, mut r) = pair(root.path());
    let edits = (1..=1024).map(|i| fact(4, 1, i, 1, 2)).collect();
    put(&mut w, edits);
    r.sync().unwrap();
    r.store.take_counts();
    let mut first = fact(4, 1, 1500, 1, 2);
    first.1.as_mut().unwrap().rank = -1;
    put(&mut w, vec![first.clone(), Edit(fact(4, 1, 512, 1, 2).0, None)]);
    r.sync().unwrap();
    let counts = r.store.take_counts();
    assert_eq!(counts.rows_read, 256);
    assert_eq!((counts.pages, counts.rows_written, counts.rows_removed), (2, 1, 1));
    assert_eq!(r.total(4).unwrap().rows, 1024);
    assert_eq!(r.total(4).unwrap().amount, 2048);
    let order: u32 = r.db.query_row("SELECT id FROM facts ORDER BY rank,id LIMIT 1", [], |r| r.get(0)).unwrap();
    assert_eq!(order, 1500);
}

#[test]
fn competing_authors_reject_stale_parent_even_for_equal_values() {
    for (day, source) in [(1, 1), (1, 2), (2, 1)] {
        let root = fixture();
        let (w, r) = pair(root.path());
        let gate = std::sync::Arc::new(std::sync::Barrier::new(2));
        let launch = |mut client: Client, edit: Edit| {
            let gate = gate.clone();
            let plan = client.plan(vec![edit]).unwrap();
            std::thread::spawn(move || {
                gate.wait();
                let ok = client.submit(&plan).is_ok();
                (client, plan, ok)
            })
        };
        let x = launch(w, fact(1, 1, 1, 10, 130));
        let y = launch(r, fact(day, source, 1, 10, 130));
        let (mut w, p, a) = x.join().unwrap();
        let (mut r, q, b) = y.join().unwrap();
        assert_ne!(a, b);
        assert_ne!(p.id().unwrap(), q.id().unwrap());
        let (loser, stale) = if a { (&mut r, q) } else { (&mut w, p) };
        assert_eq!(loser.submit(&stale).unwrap_err(), "stale parent");
        assert_eq!(loser.local().unwrap().number, 2);
        let head = loser.sync().unwrap();
        assert_eq!(head.number, 3);
        assert_eq!(head, w.local().unwrap());
        assert_eq!(head, r.local().unwrap());
        assert_eq!(row_count(&w), 4);
        assert_eq!(w.total(1).unwrap(), r.total(1).unwrap());
        assert_eq!(w.total(2).unwrap(), r.total(2).unwrap());
    }
}

#[test]
fn pending_is_not_acknowledged_by_an_equal_competing_write() {
    let root = fixture();
    let (mut w, mut r) = pair(root.path());
    let a = fact(1, 1, 1, 10, 130);
    let plan = w.plan(vec![a.clone()]).unwrap();
    w.store.fault.set(Fault::BeforePointer);
    assert!(w.submit(&plan).is_err());
    put(&mut r, vec![a]);
    assert!(w.retry().is_err());
    assert!(w.sync().is_err());
    assert_eq!(w.total(1).unwrap().amount, 160);
    assert_eq!(pending(&w.db, &w.store).unwrap().unwrap().id().unwrap(), plan.id().unwrap());
    assert_eq!(r.total(1).unwrap().amount, 190);
    assert_eq!(r.local().unwrap().number, 3);
}

#[test]
fn publication_process_death_and_exact_retry() {
    let points = [Fault::AfterIntent, Fault::BeforePointer, Fault::LostAck,
                  Fault::BeforeLocalCommit, Fault::AfterLocalCommit];
    if let Ok(name) = std::env::var("ANALIZ_V2_CRASH") {
        assert!(name.starts_with("analiz-v2-test-") && name.chars().all(|x| x.is_ascii_alphanumeric() || x == '-'));
        let root = std::env::temp_dir().join(name);
        let data = fs::read(root.join("test-intent")).unwrap();
        let (index, intent): (usize, Intent) = unseal(b'T', &data).unwrap();
        let mut w = client(&root, "w", false);
        w.store.fault.set(points[index]);
        w.store.exit_on_fault = true;
        panic!("expected early exit, got {:?}", w.submit(&intent));
    }
    for (i, point) in points.into_iter().enumerate() {
        let root = fixture();
        let (w, mut r) = pair(root.path());
        let plan = w.plan(vec![fact(1, 1, 1, 10, 130)]).unwrap();
        let data = seal(b'T', &(i, &plan)).unwrap();
        fs::write(root.path().join("test-intent"), data).unwrap();
        drop(w);
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", std::thread::current().name().unwrap(), "--test-threads=1"])
            .env("ANALIZ_V2_CRASH", root.path().file_name().unwrap());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(75), "{point:?} {out:?}");
        let mut w = client(root.path(), "w", false);
        let committed = point == Fault::AfterLocalCommit;
        let visible = i >= 2;
        assert_eq!(w.total(1).unwrap().amount, if committed { 190 } else { 160 });
        assert_eq!(pending(&w.db, &w.store).unwrap().is_none(), committed);
        let seen = r.sync().unwrap();
        assert_eq!(seen.number, if visible { 3 } else { 2 });
        assert_eq!(r.total(1).unwrap().amount, if visible { 190 } else { 160 });
        r.store.collect().unwrap();
        if !committed {
            w.retry().unwrap();
        }
        let end = w.submit(&plan).unwrap();
        assert_eq!(end.number, 3);
        assert_eq!(r.sync().unwrap(), end);
        assert_eq!(w.total(1).unwrap().amount, 190);
        assert_eq!(r.total(1).unwrap().amount, 190);
        assert_eq!(row_count(&w), 4);
        println!("V2_CRASH {point:?} child=75 visible={} recovered={}", seen.number, end.number);
    }
}

#[test]
fn lost_ack_proven_after_skips_cleanup_and_deletion() {
    let root = fixture();
    let (mut w, mut r) = pair(root.path());
    let plan = w.plan(vec![fact(1, 1, 1, 10, 130)]).unwrap();
    w.store.fault.set(Fault::LostAck);
    assert!(w.submit(&plan).is_err());
    assert!(w.sync().is_err());
    assert_eq!(r.sync().unwrap().number, 3);
    let add = fact(3, 2, 1, 1, 12);
    put(&mut r, vec![add.clone()]);
    put(&mut r, vec![fact(1, 1, 1, 10, 150)]);
    let last = put(&mut r, vec![Edit(add.0, None)]);
    let lock = lock_publication(&r.store.folder).unwrap();
    assert!(w.store.collect().is_err());
    assert!(w.retry().is_err());
    drop(lock);
    assert!(r.store.collect().unwrap() > 0);
    w.store.take_counts();
    assert_eq!(w.retry().unwrap(), last);
    let stats = w.store.take_counts();
    assert_eq!((stats.data_files_read, stats.root_commits, stats.first_imports), (1, 0, 0));
    assert_eq!(w.total(1).unwrap().amount, 210);
    assert_eq!(w.total(3).unwrap().rows, 0);
    assert_eq!(w.submit(&plan).unwrap(), last);
    assert_eq!(r.sync().unwrap().number, 6);
}

#[test]
fn receiving_transaction_rollback_and_sqlite_full() {
    for point in [Fault::MidApply, Fault::BeforeIndex, Fault::BeforeLocalCommit, Fault::AfterLocalCommit] {
        let root = fixture();
        let (mut w, mut r) = pair(root.path());
        let old = r.local().unwrap();
        let new = put(&mut w, vec![fact(1, 1, 1, 10, 130), fact(2, 1, 1, 4, 80)]);
        r.store.fault.set(point);
        assert!(r.sync().is_err());
        drop(r);
        let mut r = client(root.path(), "r", false);
        let applied = point == Fault::AfterLocalCommit;
        assert_eq!(r.local().unwrap(), if applied { new.clone() } else { old });
        let totals = (r.total(1).unwrap().amount, r.total(2).unwrap().amount);
        assert_eq!(totals, if applied { (190, 100) } else { (160, 60) });
        assert_eq!(r.sync().unwrap(), new);
        assert_eq!(row_count(&r), 4);
    }
    let root = fixture();
    let (mut w, mut r) = pair(root.path());
    let old = r.local().unwrap();
    let new = put(&mut w, (0..2048).map(|i| fact(3, 2, i, 1, 2)).collect());
    let limit: u32 = r.db.query_row("PRAGMA max_page_count=1", [], |r| r.get(0)).unwrap();
    assert!(limit > 1);
    let failure = r.sync().unwrap_err();
    println!("V2_SQLITE_FULL {failure}");
    assert!(failure.contains("full"));
    assert_eq!(r.local().unwrap(), old);
    assert_eq!(row_count(&r), 4);
    r.db.execute_batch("PRAGMA max_page_count=10000; PRAGMA query_only=ON;").unwrap();
    assert!(r.sync().is_err());
    assert_eq!(r.local().unwrap(), old);
    r.db.execute_batch("PRAGMA query_only=OFF;").unwrap();
    assert_eq!(r.sync().unwrap(), new);
    assert_eq!(row_count(&r), 2052);
}

#[test]
fn damaged_dependencies_foreign_epoch_and_replaced_generation_fail_closed() {
    let root = fixture();
    let (mut w, mut r) = pair(root.path());
    let base = r.local().unwrap();
    let old_head = fs::read(w.store.folder.join(HEAD)).unwrap();
    let a = fact(1, 1, 1, 10, 130);
    let g3 = put(&mut w, vec![a.clone()]);
    let g4 = put(&mut w, vec![fact(2, 1, 1, 1, 5)]);
    let page = page_path(&w.store, a.0);
    let dir = &w.store.folder;
    for path in [
        dir.join(GUARD), dir.join(HEAD), w.store.object(b'C', &g3.id().unwrap()).unwrap(),
        w.store.object(b'N', g4.root.as_ref().unwrap()).unwrap(), page.clone(),
    ] {
        let moved = path.with_extension("bad");
        fs::rename(&path, &moved).unwrap();
        assert!(r.sync().is_err());
        assert_eq!(r.local().unwrap(), base);
        assert_eq!(r.total(1).unwrap().amount, 160);
        fs::rename(&moved, &path).unwrap();
    }
    let save = fs::read(&page).unwrap();
    fs::write(&page, b"broken").unwrap();
    assert!(r.sync().is_err());
    assert!(w.store.collect().is_err());
    assert_eq!(r.local().unwrap(), base);
    fs::write(&page, save).unwrap();
    assert_eq!(r.sync().unwrap(), g4);
    let guard = fs::read(dir.join(GUARD)).unwrap();
    for other in [Identity { epoch: 2, ..identity() }, Identity { database: [9;16], ..identity() }] {
        fs::write(dir.join(GUARD), seal(b'G', &other).unwrap()).unwrap();
        assert!(r.sync().is_err());
        assert_eq!(r.local().unwrap(), g4);
    }
    fs::write(dir.join(GUARD), guard).unwrap();
    fs::write(dir.join(HEAD), old_head).unwrap();
    assert_eq!(r.sync().unwrap_err(), "generation rollback");
    let mut other = g4.clone();
    other.root = g3.root;
    w.store.advance(&other).unwrap();
    assert_eq!(r.sync().unwrap_err(), "replaced generation");
    assert_eq!(r.local().unwrap(), g4);
}

#[test]
fn damaged_projection_repairs_only_proven_leaf_or_requires_fresh_copy() {
    let root = fixture();
    let (mut w, mut r) = pair(root.path());
    let a = fact(1, 1, 1, 10, 130);
    let k = a.0.leaf();
    let old = r.local().unwrap();
    r.db.execute("UPDATE facts SET amount=999 WHERE k=?1", [k]).unwrap();
    let page = page_path(&r.store, a.0);
    let save = fs::read(&page).unwrap();
    fs::write(&page, b"broken").unwrap();
    assert!(r.repair(a.0).is_err());
    fs::write(&page, save).unwrap();
    r.store.take_counts();
    assert!(r.repair(a.0).unwrap());
    assert!(!r.repair(a.0).unwrap());
    let stats = r.store.take_counts();
    assert_eq!(stats.data_files_read, 1);
    assert_eq!((stats.rows_removed, stats.rows_written, stats.day_indexes), (1, 1, 0));
    assert_eq!(r.total(1).unwrap().amount, 160);
    let stale: Vec<u8> = r.db.query_row("SELECT value FROM days WHERE day=1", [], |r| r.get(0)).unwrap();
    r.db.execute("UPDATE facts SET amount=999 WHERE k=?1", [k]).unwrap();
    let new = put(&mut w, vec![a.clone()]);
    assert!(r.sync().is_err());
    assert_eq!(r.local().unwrap(), old);
    assert!(r.repair(a.0).is_err());
    r.db.execute("UPDATE facts SET amount=100 WHERE k=?1", [k]).unwrap();
    assert_eq!(r.sync().unwrap(), new);
    r.db.execute("UPDATE days SET value=?1 WHERE day=1", [&stale]).unwrap();
    assert!(r.total(1).is_err());
    r.db.execute("UPDATE state SET marker=zeroblob(8)", []).unwrap();
    assert!(r.sync().is_err());
    drop(r);
    let store = || Store::new(&root.path().join("s"), identity()).unwrap();
    assert!(Client::open(store(), 22, &root.path().join("r"), false).is_err());
    drop(w);
    assert!(Client::open(store(), 22, &root.path().join("w"), false).is_err());
    let empty = tempfile::tempdir().unwrap();
    assert!(Client::open(store(), 22, empty.path(), false).is_err());
    let mut restored = Client::open(store(), 22, empty.path(), true).unwrap();
    assert_eq!(restored.sync().unwrap(), new);
    assert_eq!(restored.total(1).unwrap().amount, 190);
    assert_eq!(restored.store.take_counts().first_imports, 1);
    drop(restored);
    let mut restored = Client::open(store(), 22, empty.path(), false).unwrap();
    assert_eq!(restored.sync().unwrap(), new);
    assert_idle(&restored.store.take_counts());
}

#[test]
fn freeze_before_rollback_or_verify_new_epoch_transfer() {
    let root = fixture();
    let old = root.path().join("original");
    let base = source(&old, 100);
    let legacy = directory(&old.join("legacy")).unwrap();
    let original = head(&legacy).unwrap();
    let _stopped = lock_publication(&legacy).unwrap();
    let mut w = client(root.path(), "w", true);
    w.sync().unwrap();
    let cutover = put(&mut w, base.clone());
    assert_eq!(w.total(1).unwrap().amount, 160);
    w.store.freeze(&cutover).unwrap();
    let edit = fact(1, 1, 1, 10, 130);
    assert!(w.submit(&w.plan(vec![edit.clone()]).unwrap()).is_err());
    assert_eq!(head(&legacy).unwrap(), original);

    // Separate run. A later successful write makes direct rollback illegal.
    let second = fixture();
    let mut w = client(second.path(), "w", true);
    w.sync().unwrap();
    let boundary = put(&mut w, base);
    let current = put(&mut w, vec![edit]);
    assert!(w.store.freeze(&boundary).is_err());
    w.store.freeze(&current).unwrap();
    assert!(w.store.collect().is_err());
    let mut verified = client(second.path(), "r", true);
    assert_eq!(verified.sync().unwrap(), current);
    let mut export = Vec::new();
    for edit in small() {
        let k = edit.0;
        let row = verified.db.query_row(
            "SELECT rank,org,work,qty,amount FROM facts WHERE k=?1 AND id=?2",
            params![k.leaf(), k.row], |r| Ok(Fact {
                rank: r.get(0)?, org: r.get(1)?, work: r.get(2)?, qty: r.get(3)?, amount: r.get(4)?,
            }),
        ).unwrap();
        export.push(Edit(k, Some(row)));
    }
    assert_eq!(export.len(), row_count(&verified));
    assert_eq!(export, source(&root.path().join("reference"), 130));
    let other = tempfile::tempdir().unwrap();
    let private = tempfile::tempdir().unwrap();
    let next = Identity { epoch: 2, ..identity() };
    let store = Store::create(other.path(), next).unwrap();
    let mut fresh = Client::open(store, 33, private.path(), true).unwrap();
    fresh.sync().unwrap();
    let migrated = put(&mut fresh, export);
    assert_eq!(migrated.root, current.root);
    assert_ne!(migrated.identity, current.identity);
    assert_eq!(fresh.total(1).unwrap().amount, 190);
    assert_eq!(fresh.total(2).unwrap().amount, 60);
    assert_eq!(head(&legacy).unwrap(), original);
}

#[test]
fn negative_control_reads_one_extra_unchanged_leaf() {
    let root = fixture();
    let (mut w, mut r) = pair(root.path());
    let b = page_path(&w.store, small()[1].0);
    put(&mut w, vec![fact(1, 1, 1, 10, 130)]);
    r.sync().unwrap();
    let excess = r.store.read(&b, true).unwrap();
    let stats = r.store.take_counts();
    assert_eq!(stats.data_files_read, 2);
    assert_eq!(stats.pages, 1);
    println!("V2_EXTRA {}", serde_json::json!({"unexpected": excess.len(), "stats": stats}));
}
