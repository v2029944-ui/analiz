use super::*;
use crate::storage::report_parts::{DayPart, PartRow};
use crate::storage::shared_runtime::ReviewedWorkspace;
use crate::storage::shared_runtime::{Access, Runtime};
use serde_json::{json, Value};
use std::collections::BTreeMap;

struct Fixture {
    root: TempDir,
    review: SharedReturnReview,
    operation: PathBuf,
    local_revision: i64,
    legacy: Value,
}

impl Fixture {
    fn publish(&self) -> Result<SharedReturnReceipt, String> {
        publish_shared_return(&self.review, &self.operation, self.local_revision)
    }

    fn publish_with(
        &self,
        before: impl FnOnce() -> Result<(), String>,
        after: impl FnOnce() -> Result<(), String>,
    ) -> Result<SharedReturnReceipt, String> {
        publish_return_with(
            &self.review,
            &self.operation,
            self.local_revision,
            before,
            after,
        )
    }
}

fn subdir(parent: &Path, name: &str) -> PathBuf {
    let path = parent.join(name);
    fs::create_dir(&path).unwrap();
    path
}

fn fingerprints(folder: &Path) -> BTreeMap<String, [u8; 32]> {
    fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().into_string().unwrap(),
                Sha256::digest(fs::read(entry.path()).unwrap()).into(),
            )
        })
        .collect()
}

fn fixture() -> Fixture {
    fixture_with_local_rule(false)
}

fn fixture_with_local_rule(configure_rule: bool) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let origin = subdir(&base, "original");
    let destination = subdir(&base, "returned");
    let operation = subdir(&base, "operation");
    let scratch = subdir(&base, "seed");
    let checkout = Checkout::open(&origin, &scratch).unwrap();
    checkout
        .storage
        .save(json!({
            "reports":[
                {"id":"day","type":"day","start":"2024-01-05","end":"2024-01-05",
                 "rows":[{"organization":"North","work":"Work","count":5,"amount":50}]},
                {"id":"week","type":"week","start":"2024-01-01","end":"2024-01-07",
                 "rows":[{"organization":"South","work":"Archive","count":1,"amount":9000}]}
            ],
            "settings":{"orgNames":["North","South","West","East"],
                        "groups":[{"id":"g","name":"Original group","works":["Work"]}],
                        "catalog":[{"work":"Work","organization":"North"}]}
        }))
        .unwrap();
    let legacy = checkout.storage.load().unwrap();
    assert_eq!(checkout.commit().unwrap(), 1);
    let owner = Runtime::new(base.join("owner")).unwrap();
    owner.grant(origin.clone()).unwrap();
    let status = owner.connect(&origin).unwrap();
    if configure_rule {
        let excel = subdir(&base, "excel");
        fs::write(excel.join("rule.xlsx"), b"Synthetic checked file metadata").unwrap();
        let token = Some(status.workspace_token.as_str());
        owner
            .execute(token, Access::Local, |store| {
                store.set_folder(excel.to_string_lossy().into_owned())
            })
            .unwrap();
        let listing = owner
            .execute(token, Access::Read, Storage::list_excel)
            .unwrap();
        owner
            .execute(token, Access::Local, |store| {
                store.set_rule_checked(
                    "rule.xlsx".into(),
                    serde_json::from_value(json!({
                        "type":"day", "format":"legacy", "start":"2024-02-01", "sheet":""
                    }))
                    .unwrap(),
                    listing["revision"].as_i64().unwrap(),
                    listing["folder"].as_str().unwrap().into(),
                    listing["files"][0]["nativeSignature"]
                        .as_str()
                        .unwrap()
                        .into(),
                )
            })
            .unwrap();
        assert_eq!(owner.status().unwrap().generation, Some(1));
    }
    let activation = owner
        .preview_parts_activation(&status.workspace_token)
        .unwrap();
    let receipt = owner
        .activate_parts(&status.workspace_token, &activation, true)
        .unwrap();
    let activation_backup = PathBuf::from(receipt.backup_path).canonicalize().unwrap();
    let activation_verification = Storage::new(base.join("verifier"))
        .unwrap()
        .restore_preview(&activation_backup)
        .unwrap()
        .verification;
    let mut status = receipt.status;
    for (slot, amount) in [(1, 130.), (2, 60.)] {
        let (id, revision) = owner
            .execute(Some(&status.workspace_token), Access::Read, |store| {
                let id: String = store
                    .connect()?
                    .query_row(
                        "SELECT id FROM report_data_sources WHERE slot=?1",
                        [slot],
                        |row| row.get(0),
                    )
                    .map_err(err)?;
                Ok((id, store.revision()?))
            })
            .unwrap();
        owner
            .apply_shared_day_part(
                Some(&status.workspace_token),
                revision,
                &DayPart {
                    day: "2024-01-08",
                    source_id: &id,
                    file_sha256: [slot as u8; 32],
                    organizations: &["North"],
                    rows: &[PartRow {
                        organization: "North",
                        work: "Work",
                        count: if slot == 1 { Some(15.) } else { None },
                        amount: Some(amount),
                    }],
                },
                false,
            )
            .unwrap();
        status = owner.status().unwrap();
    }
    let generation = status.generation.unwrap();
    let revision = owner
        .execute(Some(&status.workspace_token), Access::Read, |store| {
            store.revision()
        })
        .unwrap();
    let review = SharedReturnReview {
        digest: generation_digest(&origin, generation).unwrap().unwrap(),
        source: origin,
        destination,
        activation_backup,
        activation_verification,
        generation,
        local_revision: revision,
    };
    Fixture {
        root,
        review,
        operation,
        local_revision: revision,
        legacy,
    }
}

fn no_snapshot(f: &Fixture) {
    assert_eq!(head(&f.review.destination).unwrap(), 0);
    assert!(only_lock(&f.review.destination).unwrap());
}

#[test]
fn returns_exact_shared_data_and_keeps_source_and_v6_backup() {
    let f = fixture();
    let source = fingerprints(&f.review.source);
    let v4 = Sha256::digest(fs::read(&f.review.activation_backup).unwrap());
    let receipt = f.publish().unwrap();
    let new_cache = subdir(f.root.path(), "reopened");
    let checkout = Checkout::open(&f.review.destination, &new_cache).unwrap();
    assert_eq!(checkout.storage.load().unwrap(), f.legacy);
    assert_eq!(checkout.storage.revision().unwrap(), receipt.revision);
    let mut magic = [0; 8];
    open_regular(&path(&f.review.destination, receipt.generation))
        .unwrap()
        .read_exact(&mut magic)
        .unwrap();
    assert_eq!(&magic, MAGIC);
    assert!(!checkout.storage.parts_checkout);

    let conn =
        Connection::open_with_flags(&receipt.v6_backup, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let amounts: (f64, f64) = conn
        .query_row(
            "SELECT sum(CASE s.slot WHEN 1 THEN r.amount END),
                sum(CASE s.slot WHEN 2 THEN r.amount END)
         FROM daily_report_part_rows r JOIN report_data_sources s ON s.id=r.source_id",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(amounts, (130., 60.));
    let published = Checkout::open(&f.review.source, &new_cache).unwrap();
    assert_eq!(
        read_model::revision(&conn).unwrap(),
        published.storage.revision().unwrap()
    );
    assert_eq!(fingerprints(&f.review.source), source);
    assert_eq!(
        Sha256::digest(fs::read(&f.review.activation_backup).unwrap()),
        v4
    );
    if let Some(stock) = std::env::var_os("F32_RETURN_STOCK_TEST") {
        let evidence = json!({"legacy": f.legacy, "legacyRevision": receipt.revision});
        fs::write(
            f.root.path().join("evidence.json"),
            serde_json::to_vec(&evidence).unwrap(),
        )
        .unwrap();
        assert!(std::process::Command::new(stock)
            .arg("published_1_13_16_reconnects_and_writes_only_restored_legacy")
            .arg("--nocapture")
            .env("F32_RETURN_FIXTURE", f.root.path())
            .status()
            .unwrap()
            .success());
        let after = Checkout::open(&f.review.destination, &new_cache).unwrap();
        let loaded = after.storage.load().unwrap();
        assert_eq!(loaded["reports"], f.legacy["reports"]);
        assert_eq!(
            loaded["settings"]["groups"][0],
            f.legacy["settings"]["groups"][0]
        );
        assert_eq!(loaded["settings"]["groups"][1]["id"], "old-added");
        assert_eq!(head_with_format(&f.review.destination).unwrap(), (2, false));
        assert_eq!(fingerprints(&f.review.source), source);
        let occupied = fingerprints(&f.review.destination);
        assert!(f.publish().unwrap_err().contains("обновилась"));
        assert_eq!(fingerprints(&f.review.destination), occupied);
    }
}

#[test]
fn rejects_stale_review_corrupt_or_unrelated_backup_without_publishing() {
    let mut f = fixture();
    let source = fingerprints(&f.review.source);
    let original = f.review.clone();
    f.review.local_revision -= 1;
    assert!(f.publish().unwrap_err().contains("Ревизия"));
    f.review = original.clone();
    f.review.generation -= 1;
    assert!(f.publish().unwrap_err().contains("поколение"));
    f.review = original.clone();
    f.review.digest = "0".repeat(64);
    assert!(f.publish().unwrap_err().contains("Контрольная сумма"));
    f.review = original.clone();
    f.review.activation_verification = "0".repeat(64);
    assert!(f.publish().unwrap_err().contains("резерв v4 изменился"));

    let other = Storage::new(f.root.path().join("different")).unwrap();
    other
        .save(json!({"reports":[],"settings":f.legacy["settings"]}))
        .unwrap();
    let other_path = f.root.path().join("other.sqlite3");
    other.backup_sqlite_verified(&other_path).unwrap();
    f.review.activation_verification = other.restore_preview(&other_path).unwrap().verification;
    f.review.activation_backup = other_path.canonicalize().unwrap();
    assert!(f.publish().unwrap_err().contains("до активации"));

    let bad = f.root.path().join("corrupt.sqlite3");
    fs::write(&bad, b"bad SQLite").unwrap();
    f.review = original;
    f.review.activation_backup = bad.canonicalize().unwrap();
    assert!(f.publish().is_err());
    no_snapshot(&f);
    assert_eq!(fingerprints(&f.review.source), source);
    assert!(!f.operation.join(READY).exists());
}

#[test]
fn return_keeps_published_revisions_when_local_excel_rules_advance_the_checkout() {
    let f = fixture_with_local_rule(true);
    let original = fingerprints(&f.review.source);
    let backup = fs::read(&f.review.activation_backup).unwrap();
    let preceding = bounded_legacy_revision(&f, 1);
    let reserve = Connection::open_with_flags(
        &f.review.activation_backup,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    assert!(read_model::revision(&reserve).unwrap() > preceding);
    drop(reserve);

    // Runtime restores the owner's local config after opening the published v6.
    let checkout = Checkout::open(&f.review.source, &f.operation).unwrap();
    let published_revision = checkout.storage.revision().unwrap();
    let owner = Runtime::new(f.root.path().join("owner")).unwrap();
    let token = owner.status().unwrap().workspace_token;
    let current_revision = || {
        owner
            .execute(Some(&token), Access::Read, Storage::revision)
            .unwrap()
    };
    let local_before = current_revision();
    assert_ne!(local_before, published_revision);
    let rules = owner
        .execute(Some(&token), Access::Read, Storage::list_excel)
        .unwrap();
    assert_eq!(rules["rules"]["rule.xlsx"]["start"], "2024-02-01");

    let review = || {
        let context = owner
            .preview_shared_return(&token, current_revision())
            .unwrap();
        owner
            .review_shared_return(
                &token,
                &context,
                &f.review.destination,
                &f.review.activation_backup,
            )
            .unwrap()
    };
    let stale = review();
    owner
        .execute(Some(&token), Access::Local, |store| {
            store.set_folder(rules["folder"].as_str().unwrap().into())
        })
        .unwrap();
    assert!(current_revision() > local_before);
    assert!(owner
        .publish_reviewed_shared_return(&token, &stale)
        .is_err());
    let reviewed = review();
    assert_eq!(
        serde_json::to_value(&reviewed).unwrap()["revision"],
        current_revision()
    );
    let foreign = SharedReturnReview {
        source: subdir(f.root.path(), "foreign").canonicalize().unwrap(),
        ..reviewed.clone()
    };
    assert!(owner
        .publish_reviewed_shared_return(&token, &foreign)
        .is_err());

    let snapshot = path(&f.review.source, reviewed.generation);
    let original_snapshot = fs::read(&snapshot).unwrap();
    let mut damaged = original_snapshot.clone();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(&snapshot, damaged).unwrap();
    assert!(owner
        .publish_reviewed_shared_return(&token, &reviewed)
        .is_err());
    fs::write(&snapshot, original_snapshot).unwrap();
    no_snapshot(&f);

    let receipt = owner
        .publish_reviewed_shared_return(&token, &reviewed)
        .unwrap();
    assert_eq!(receipt.revision, preceding);
    assert_eq!(
        fs::read(path(&f.review.destination, 1)).unwrap(),
        fs::read(path(&f.review.source, 1)).unwrap()
    );
    let v6 =
        Connection::open_with_flags(&receipt.v6_backup, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(read_model::revision(&v6).unwrap(), published_revision);
    let query = "SELECT sum(count),sum(amount),sum(count IS NULL) FROM daily_report_part_rows";
    let totals: (f64, f64, i64) = v6
        .query_row(query, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap();
    assert_eq!(totals, (15., 190., 1));
    assert_eq!(
        owner
            .publish_reviewed_shared_return(&token, &reviewed)
            .unwrap(),
        receipt
    );
    assert_eq!(fingerprints(&f.review.source), original);
    assert_eq!(fs::read(&f.review.activation_backup).unwrap(), backup);
    assert_eq!(
        owner
            .execute(Some(&token), Access::Read, Storage::list_excel)
            .unwrap()["rules"],
        rules["rules"]
    );
}

fn bounded_legacy_revision(f: &Fixture, generation: u64) -> i64 {
    let mut file = open_regular(&path(&f.review.source, generation)).unwrap();
    let (digest, reset) = snapshot_header(&mut file, generation).unwrap();
    let mut payload = NamedTempFile::new_in(&f.operation).unwrap();
    assert_eq!(
        transfer_snapshot(&mut file, payload.as_file_mut(), reset).unwrap(),
        digest
    );
    let payload = payload.into_temp_path();
    let conn = Connection::open_with_flags(&payload, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    read_model::revision(&conn).unwrap()
}

#[test]
fn occupied_destination_and_busy_source_leave_data_unchanged() {
    let f = fixture();
    let source = fingerprints(&f.review.source);
    fs::write(f.review.destination.join("occupied.txt"), b"existing").unwrap();
    let occupied = fingerprints(&f.review.destination);
    assert!(f.publish().unwrap_err().contains("пустую"));
    assert_eq!(fingerprints(&f.review.destination), occupied);

    fs::remove_file(f.review.destination.join("occupied.txt")).unwrap();
    let writer = lock_publication(&f.review.source).unwrap();
    assert!(f.publish().is_err());
    drop(writer);
    no_snapshot(&f);
    assert_eq!(fingerprints(&f.review.source), source);
}

#[test]
fn interruption_and_lost_ack_retry_the_same_publication() {
    let f = fixture();
    let source = fingerprints(&f.review.source);
    let error = f
        .publish_with(|| Err("interrupted".into()), || Ok(()))
        .unwrap_err();
    assert_eq!(error, "interrupted");
    no_snapshot(&f);
    let private_backup = f.operation.join(READY).join(V6);
    let v6 = Sha256::digest(fs::read(&private_backup).unwrap());
    let error = f
        .publish_with(|| Ok(()), || Err("reply lost".into()))
        .unwrap_err();
    assert_eq!(error, "reply lost");
    let published = fingerprints(&f.review.destination);
    let proof = f
        .publish_with(
            || panic!("must not publish again"),
            || panic!("must not publish again"),
        )
        .unwrap();
    assert_eq!(proof.generation, 1);
    assert_eq!(proof.v6_backup, private_backup);
    assert_eq!(fingerprints(&f.review.destination), published);
    assert_eq!(fingerprints(&f.review.source), source);
    assert_eq!(Sha256::digest(fs::read(&proof.v6_backup).unwrap()), v6);

    let unrelated = subdir(f.root.path(), "another-operation");
    assert!(
        publish_shared_return(&f.review, &unrelated, f.review.local_revision)
            .unwrap_err()
            .contains("пустую")
    );
    assert_eq!(fingerprints(&f.review.destination), published);
}

#[test]
fn corrupted_kept_v6_backup_blocks_retry() {
    let f = fixture();
    f.publish_with(|| Err("interrupted".into()), || Ok(()))
        .unwrap_err();
    let kept = f.operation.join(READY).join(V6);
    fs::write(kept, b"bad SQLite").unwrap();
    assert!(f.publish().is_err());
    no_snapshot(&f);
}

#[test]
fn changed_backup_or_second_clients_new_head_invalidates_prepared_return() {
    let f = fixture();
    f.publish_with(|| Err("interrupted".into()), || Ok(()))
        .unwrap_err();
    let original_backup = fs::read(&f.review.activation_backup).unwrap();
    fs::write(&f.review.activation_backup, b"invalid replacement").unwrap();
    assert!(f.publish().is_err());
    no_snapshot(&f);
    fs::write(&f.review.activation_backup, original_backup).unwrap();

    let peer = Runtime::new(f.root.path().join("peer")).unwrap();
    peer.grant(f.review.source.clone()).unwrap();
    let status = peer.connect(&f.review.source).unwrap();
    let (source_id, peer_revision): (String, i64) = peer
        .execute(Some(&status.workspace_token), Access::Read, |store| {
            let id = store
                .connect()?
                .query_row(
                    "SELECT id FROM report_data_sources WHERE slot=1",
                    [],
                    |row| row.get(0),
                )
                .map_err(err)?;
            Ok((id, store.revision()?))
        })
        .unwrap();
    peer.apply_shared_day_part(
        Some(&status.workspace_token),
        peer_revision,
        &DayPart {
            day: "2024-01-08",
            source_id: &source_id,
            file_sha256: [3; 32],
            organizations: &["North"],
            rows: &[PartRow {
                organization: "North",
                work: "Work",
                count: Some(2.),
                amount: Some(135.),
            }],
        },
        false,
    )
    .unwrap();
    assert_eq!(head(&f.review.source).unwrap(), f.review.generation + 1);
    let latest = fingerprints(&f.review.source);
    assert!(f.publish().unwrap_err().contains("поколение"));
    no_snapshot(&f);
    assert_eq!(fingerprints(&f.review.source), latest);
}

#[test]
fn unexpected_file_after_interruption_is_left_in_place() {
    let f = fixture();
    f.publish_with(|| Err("interrupted".into()), || Ok(()))
        .unwrap_err();
    let unknown = f.review.destination.join("unknown-staged-file");
    fs::write(&unknown, b"could belong to another tool").unwrap();
    let contents = fingerprints(&f.review.destination);
    assert!(f.publish().unwrap_err().contains("пустую"));
    assert_eq!(fingerprints(&f.review.destination), contents);
    assert_eq!(head(&f.review.destination).unwrap(), 0);
}

#[test]
fn runtime_return_preserves_managed_f32_and_retries_the_same_destination() {
    let f = fixture();
    let owner = Runtime::new(f.root.path().join("reviewing-owner")).unwrap();
    owner.grant(f.review.source.clone()).unwrap();
    let workspace = owner.connect(&f.review.source).unwrap();
    let token = &workspace.workspace_token;
    let current = owner
        .preview_shared_return(token, f.review.local_revision)
        .unwrap();
    assert_eq!(current.digest, f.review.digest);
    assert!(owner
        .preview_shared_return(token, f.review.local_revision - 1)
        .is_err());
    let impostor = f.root.path().join("different.sqlite3");
    let separate = Storage::new(f.root.path().join("different-profile")).unwrap();
    separate.backup_sqlite_verified(&impostor).unwrap();
    assert!(owner
        .review_shared_return(token, &current, &f.review.destination, &impostor)
        .is_err());
    let source = fingerprints(&f.review.source);
    let backup = fs::read(&f.review.activation_backup).unwrap();
    let review = owner
        .review_shared_return(
            token,
            &current,
            &f.review.destination,
            &f.review.activation_backup,
        )
        .unwrap();
    assert_eq!(review, f.review);
    assert!(owner
        .publish_reviewed_shared_return("another-workspace", &review)
        .is_err());
    no_snapshot(&f);
    let management_names = [
        ".analiz-parts-retention-required",
        ".analiz-parts-retention-control",
    ];
    for name in management_names {
        fs::rename(f.review.source.join(name), f.operation.join(name)).unwrap();
    }
    assert!(owner
        .publish_reviewed_shared_return(token, &review)
        .is_err());
    assert!(
        publish_shared_return(&review, &f.operation, f.review.local_revision)
            .unwrap_err()
            .contains("Контрольная запись")
    );
    no_snapshot(&f);
    for name in management_names {
        fs::rename(f.operation.join(name), f.review.source.join(name)).unwrap();
    }
    let receipt = owner
        .publish_reviewed_shared_return(token, &review)
        .unwrap();
    assert_eq!(
        owner
            .publish_reviewed_shared_return(token, &review)
            .unwrap(),
        receipt
    );
    assert_eq!(owner.status().unwrap().folder, workspace.folder);
    drop(owner);
    let resumed = Runtime::new(f.root.path().join("reviewing-owner")).unwrap();
    let resumed_token = resumed.status().unwrap().workspace_token;
    assert_eq!(
        resumed
            .publish_reviewed_shared_return(&resumed_token, &review)
            .unwrap(),
        receipt
    );
    assert_eq!(fingerprints(&f.review.source), source);
    assert_eq!(fs::read(&f.review.activation_backup).unwrap(), backup);
    let observer = Runtime::new(f.root.path().join("returned-observer")).unwrap();
    observer.grant(f.review.destination.clone()).unwrap();
    let restored = observer.connect(&f.review.destination).unwrap();
    assert_eq!(restored.generation, Some(1));
    assert!(!restored.report_parts);
    assert_eq!(
        observer
            .execute(Some(&restored.workspace_token), Access::Read, Storage::load)
            .unwrap(),
        f.legacy
    );
}

#[test]
fn reviewed_shared_deletions_and_group_exchange_survive_checkpoint_restart_and_return() {
    use crate::storage::shared_runtime::ReportIndependentEdit;
    use crate::storage::{
        AppRestoreLock, GroupTreeEdit, ManagementJob, MetricImport, UnifiedReportDeletion,
    };

    let f = fixture();
    let origin = &f.review.source;
    let profile = f.root.path().join("owner");
    let owner = Runtime::new(profile.clone()).unwrap();
    let lease = AppRestoreLock::acquire(&profile).unwrap();
    let base = owner.status().unwrap();
    let activation_reserve = fs::read(&f.review.activation_backup).unwrap();
    let activation_snapshot = fs::read(path(origin, 2)).unwrap();
    let peer_profile = f.root.path().join("peer");
    let peer = Runtime::new(peer_profile.clone()).unwrap();
    peer.grant(origin.clone()).unwrap();
    let peer_base = peer.connect(origin).unwrap();

    let read = |sql: &str| {
        let context = owner.status().unwrap();
        owner
            .execute(Some(&context.workspace_token), Access::Read, |store| {
                store
                    .connect()?
                    .query_row(sql, [], |row| row.get::<_, String>(0))
                    .map_err(err)
            })
            .unwrap()
    };
    let revision = || {
        let context = owner.status().unwrap();
        owner
            .execute(
                Some(&context.workspace_token),
                Access::Read,
                Storage::revision,
            )
            .unwrap()
    };
    let snapshot = |store: &Storage| {
        store.connect()?.query_row(
            "SELECT json_group_array(json_array(slot,id,name,day,hex(file_sha256),hex(content_sha256),
                organization,work,count,amount,issues))
             FROM (SELECT s.slot,s.id,s.name,p.day,p.file_sha256,p.content_sha256,r.organization,r.work,
                          r.count,r.amount,q.issues
                   FROM daily_report_parts p JOIN report_data_sources s ON s.id=p.source_id
                   JOIN daily_report_part_rows r USING(day,source_id)
                   LEFT JOIN daily_report_part_quality q USING(day,source_id)
                   WHERE p.day='2024-01-08' ORDER BY s.slot,r.organization,r.work)", [],
            |row| row.get::<_, String>(0),
        ).map_err(err)
    };
    let preserved = owner
        .execute(Some(&base.workspace_token), Access::Read, snapshot)
        .unwrap();
    let frozen: Value = serde_json::from_str(&preserved).unwrap();
    assert_eq!(
        (frozen[0][8].as_f64(), frozen[0][9].as_f64()),
        (Some(15.), Some(130.))
    );
    assert_eq!(
        (frozen[1][8].as_f64(), frozen[1][9].as_f64()),
        (None, Some(60.))
    );
    let settings = "SELECT json_remove(CAST(json AS TEXT),'$.groups','$.workGroupTreeParents') FROM kv WHERE name='settings'";
    let before_settings = read(settings);
    let job = ManagementJob::new();
    let first = base.generation.unwrap();
    let metric_file = f.root.path().join("metrics.json");
    fs::write(
        &metric_file,
        json!({
            "kind":"labor","id":"existing-metric","start":"2024-01-08","end":"2024-01-08",
            "sourceName":"metrics.xlsx",
            "rows":[{"organization":"North","dimension":"Work","values":{"hours":2,"units":3}}]
        })
        .to_string(),
    )
    .unwrap();
    let metric = MetricImport::Json {
        source: metric_file.to_str().unwrap(),
    };
    let metric_review = owner
        .preview_metric_import(Some(&base.workspace_token), metric)
        .unwrap();
    owner
        .apply_metric_import(
            Some(&base.workspace_token),
            metric,
            &metric_review.review_token,
        )
        .unwrap();
    let metric_query = "SELECT group_concat(metric||':'||value,',') FROM metric_report_values WHERE report_id='existing-metric'";
    let metric_before = read(metric_query);
    let mut expect = first + 1;

    let source = frozen[0][1].as_str().unwrap();
    owner
        .apply_shared_day_part(
            Some(&base.workspace_token),
            revision(),
            &DayPart {
                day: "2024-01-09",
                source_id: source,
                file_sha256: [3; 32],
                organizations: &["North"],
                rows: &[PartRow {
                    organization: "North",
                    work: "Work",
                    count: Some(0.),
                    amount: Some(0.),
                }],
            },
            false,
        )
        .unwrap();
    expect += 1;
    assert_eq!(head(origin).unwrap(), expect);
    let day = read("SELECT report_id FROM composed_report_days WHERE day='2024-01-09'");
    let scope = UnifiedReportDeletion::Selected {
        ids: vec![day.clone()],
    };
    let context = owner.status().unwrap();
    let current_revision = revision();
    let token = Some(context.workspace_token.as_str());
    owner
        .execute(token, Access::Read, |store| {
            store.prepare_management_bootstrap()?;
            for kind in ["day", "week", "month"] {
                store.index_unified_startup_page(
                    current_revision,
                    kind.into(),
                    None,
                    20,
                    &ManagementJob::new(),
                )?;
            }
            Ok(())
        })
        .unwrap();
    assert!(owner
        .delete_workspace_reports_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: current_revision,
                generation: Some(expect),
            },
            &scope,
            2,
            &job
        )
        .is_err());
    assert!(owner
        .delete_workspace_report_reviewed(
            &lease,
            token,
            current_revision - 1,
            Some(expect),
            day.clone(),
            &job
        )
        .is_err());
    assert!(owner
        .delete_workspace_report_reviewed(&lease, token, current_revision, None, day.clone(), &job)
        .is_err());
    assert!(owner
        .delete_workspace_report_reviewed(
            &lease,
            token,
            current_revision,
            Some(expect - 1),
            day.clone(),
            &job
        )
        .is_err());
    assert!(peer
        .delete_workspace_report_reviewed(
            &lease,
            Some(&peer_base.workspace_token),
            current_revision,
            peer_base.generation,
            day.clone(),
            &job
        )
        .is_err());
    assert_eq!(head(origin).unwrap(), expect);
    let stale_generation = peer.status().unwrap().generation.unwrap();
    assert_eq!(stale_generation, expect);
    let stale_digest = generation_digest(origin, stale_generation)
        .unwrap()
        .unwrap();
    drop(peer);
    let receipt = owner
        .delete_workspace_report_reviewed(&lease, token, current_revision, Some(expect), day, &job)
        .unwrap();
    assert!(receipt.revision > current_revision);
    expect += 1;
    assert_eq!(head(origin).unwrap(), expect);
    assert_eq!(
        read("SELECT CAST(count(*) AS TEXT) FROM daily_report_parts WHERE day='2024-01-09'"),
        "0"
    );
    assert_eq!(
        read("SELECT CAST(count(*) AS TEXT) FROM daily_report_part_rows WHERE day='2024-01-09'"),
        "0"
    );
    assert_eq!(
        read("SELECT CAST(count(*) AS TEXT) FROM pragma_foreign_key_check"),
        "0"
    );
    assert_eq!(
        read("SELECT CAST(count(*) AS TEXT) FROM reports WHERE id IN ('week','day')"),
        "2"
    );

    let context = owner.status().unwrap();
    let token = Some(context.workspace_token.as_str());
    let group_handle = |id| {
        read(&format!(
            "SELECT CAST(handle AS TEXT) FROM management_groups WHERE id='{id}'"
        ))
        .parse::<i64>()
        .unwrap()
    };
    owner
        .edit_report_independent_settings(
            token,
            revision(),
            ReportIndependentEdit::CreateEmptyGroup {
                id: "flat".into(),
                name: "flat".into(),
            },
        )
        .unwrap();
    expect += 1;
    owner
        .delete_workspace_flat_group(
            &lease,
            token,
            revision(),
            Some(expect),
            group_handle("flat"),
        )
        .unwrap();
    expect += 1;
    for id in ["root", "selected"] {
        owner
            .edit_report_independent_settings(
                token,
                revision(),
                ReportIndependentEdit::CreateGroupUnder {
                    id: id.into(),
                    name: id.into(),
                    parent: None,
                },
            )
            .unwrap();
        expect += 1;
    }
    let root = group_handle("root");
    owner
        .edit_report_independent_settings(
            token,
            revision(),
            ReportIndependentEdit::CreateGroupUnder {
                id: "leaf".into(),
                name: "leaf".into(),
                parent: Some(root),
            },
        )
        .unwrap();
    expect += 1;
    let root = group_handle("root");
    let deletion = |confirmed| GroupTreeEdit::Delete {
        group: root,
        delete_descendants: false,
        confirmed,
    };
    assert!(owner
        .delete_workspace_group_tree_reviewed(
            &lease,
            token,
            revision(),
            Some(expect),
            deletion(false),
            None
        )
        .is_err());
    assert_eq!(head(origin).unwrap(), expect);
    owner
        .delete_workspace_group_tree_reviewed(
            &lease,
            token,
            revision(),
            Some(expect),
            deletion(true),
            None,
        )
        .unwrap();
    expect += 1;
    owner
        .delete_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: revision(),
                generation: Some(expect),
            },
            Some(&[group_handle("selected")]),
            1,
            None,
            true,
        )
        .unwrap();
    expect += 1;
    assert_eq!(
        read("SELECT group_concat(id,',') FROM (SELECT id FROM management_groups ORDER BY id)"),
        "g,leaf"
    );

    let source = f.root.path().join("replacement.json");
    let group_doc = json!({"format":"work-groups","version":1,
        "groups":[{"id":"replacement","name":"Replacement","works":["Work"]}]});
    let source_bytes = serde_json::to_vec(&group_doc).unwrap();
    fs::write(&source, &source_bytes).unwrap();
    let expected_revision = revision();
    let review = owner
        .execute(token, Access::Read, |store| {
            store.unified_groups_preview(expected_revision, &source)
        })
        .unwrap();
    let recovery = f.root.path().join("group-reserves");
    let apply = |confirmed: bool| {
        owner.import_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: expected_revision,
                generation: Some(expect),
            },
            &source,
            &review.hash,
            confirmed,
            Some(&recovery),
        )
    };
    assert!(apply(false).is_err());
    fs::write(&source, b"truncated").unwrap();
    assert!(apply(true).is_err());
    fs::write(&source, &source_bytes).unwrap();
    fs::write(&recovery, b"blocked backup location").unwrap();
    assert!(apply(true).is_err());
    assert_eq!(head(origin).unwrap(), expect);
    assert_eq!(revision(), expected_revision);
    fs::remove_file(&recovery).unwrap();
    let (_, backup) = apply(true).unwrap();
    let backup = backup.unwrap();
    let backup_bytes = fs::read(&backup).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&backup_bytes).unwrap()["groups"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    expect += 1;
    assert_eq!(head(origin).unwrap(), expect);
    assert_eq!(
        read("SELECT group_concat(id,',') FROM management_groups"),
        "replacement"
    );
    assert_eq!(read(settings), before_settings);
    assert_eq!(read(metric_query), metric_before);
    assert_eq!(
        owner.execute(token, Access::Read, snapshot).unwrap(),
        preserved
    );

    assert!(path(origin, first).is_file());
    assert!(
        owner
            .set_snapshot_retention(&owner.status().unwrap().workspace_token, true)
            .unwrap()
            .retention_enabled
    );
    assert!(!path(origin, first).exists());
    let after = owner.status().unwrap();
    let generation = after.generation.unwrap();
    assert_eq!(generation, expect);
    assert!(!path(origin, stale_generation).exists());
    assert_eq!(
        generation_digest(origin, stale_generation).unwrap(),
        Some(stale_digest)
    );
    let observer = Runtime::new(peer_profile).unwrap();
    let observed = observer.sync().unwrap();
    assert_eq!(observed.generation, Some(generation));
    assert_eq!(
        observer
            .execute(Some(&observed.workspace_token), Access::Read, snapshot)
            .unwrap(),
        preserved
    );
    let final_revision = revision();
    let preview = owner
        .preview_shared_return(&after.workspace_token, final_revision)
        .unwrap();
    let review = owner
        .review_shared_return(
            &after.workspace_token,
            &preview,
            &f.review.destination,
            &f.review.activation_backup,
        )
        .unwrap();
    let returned = owner
        .publish_reviewed_shared_return(&after.workspace_token, &review)
        .unwrap();
    assert_eq!(head_with_format(&f.review.destination).unwrap(), (1, false));
    assert_eq!(
        Checkout::open(&f.review.destination, &f.operation)
            .unwrap()
            .storage
            .load()
            .unwrap(),
        f.legacy
    );
    let archive =
        Connection::open_with_flags(&returned.v6_backup, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        crate::storage::read_model::revision(&archive).unwrap(),
        final_revision
    );
    let total: (f64, f64) = archive
        .query_row(
            "SELECT sum(count),sum(amount) FROM daily_report_part_rows WHERE day='2024-01-08'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(total, (15., 190.));
    assert_eq!(head(origin).unwrap(), generation);
    assert_eq!(fs::read(path(origin, 2)).unwrap(), activation_snapshot);
    assert_eq!(
        fs::read(&f.review.activation_backup).unwrap(),
        activation_reserve
    );
    assert_eq!(fs::read(&backup).unwrap(), backup_bytes);
    drop(archive);
    drop(observer);
    drop(owner);
    drop(lease);

    let original_files = fingerprints(origin);
    let control = ".analiz-parts-retention-control";
    let required = ".analiz-parts-retention-required";
    let policy = ".analiz-retention-policy.json";
    let parked = f.root.path().join("retained-complete-copy");
    fs::rename(origin, &parked).unwrap();
    fs::create_dir(origin).unwrap();
    let copy = |target: &Path, include_control| {
        for name in original_files.keys().filter(|name| {
            name.starts_with("analiz-generation-")
                || name.as_str() == required
                || name.as_str() == policy
                || (include_control && name.as_str() == control)
        }) {
            fs::copy(parked.join(name), target.join(name)).unwrap();
        }
    };
    let cold = |profile: &str, folder: &Path| {
        let runtime = Runtime::new(f.root.path().join(profile)).unwrap();
        assert_eq!(runtime.status().unwrap().mode, "personal");
        runtime.grant(folder.to_owned()).unwrap();
        let result = runtime.connect(folder);
        (runtime, result)
    };
    copy(origin, false);
    let incomplete = fingerprints(origin);
    let (blocked, result) = cold("incomplete-cold-profile", origin);
    assert!(result.unwrap_err().contains("контрольную запись"));
    assert_eq!(blocked.status().unwrap().mode, "personal");
    assert_eq!(fingerprints(origin), incomplete);
    assert_eq!(head(origin).unwrap(), generation);
    fs::copy(parked.join(control), origin.join(control)).unwrap();

    let restored = fingerprints(origin);
    let (fresh, result) = cold("complete-cold-profile", origin);
    let recreated = result.unwrap();
    assert_eq!(recreated.generation, Some(generation));
    assert_eq!(
        fresh
            .execute(Some(&recreated.workspace_token), Access::Read, snapshot)
            .unwrap(),
        preserved
    );
    assert_eq!(fingerprints(origin), restored);

    let other = subdir(f.root.path(), "other-path");
    copy(&other, true);
    let moved = fingerprints(&other);
    assert_eq!(moved, restored);
    assert!(cold("different-path-profile", &other)
        .1
        .unwrap_err()
        .contains("контрольную запись"));
    assert_eq!(fingerprints(&other), moved);
    assert_eq!(fingerprints(&parked), original_files);
}

#[test]
fn damaged_group_reserve_cannot_publish_an_admitted_change() {
    use crate::storage::management::verify_group_recovery;

    let f = fixture();
    let checkout = Checkout::open(&f.review.source, &f.operation).unwrap();
    let before = checkout.snapshot.generation();
    let candidate = checkout.fork(&f.operation).unwrap();
    candidate.storage.prepare_management_bootstrap().unwrap();
    let group = candidate
        .storage
        .connect()
        .unwrap()
        .query_row(
            "SELECT handle FROM management_groups WHERE id='g'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap();
    candidate
        .storage
        .unified_delete_groups(
            candidate.storage.revision().unwrap(),
            Some(&[group]),
            1,
            None,
            true,
        )
        .unwrap();
    let reserve = f.operation.join("groups.json");
    let bytes = br#"{"format":"work-groups","version":1,"groups":[{"id":"g","name":"Original group","works":["Work"]}]}"#;
    fs::write(&reserve, bytes).unwrap();
    let mut publication = candidate
        .snapshot
        .prepare_publication(&candidate.storage)
        .unwrap();
    publication.replacement_backup = Some(ReplacementBackup {
        verification: verify_group_recovery(&reserve).unwrap(),
        path: reserve.clone(),
    });
    let control = f.review.source.join(".analiz-parts-retention-control");
    let before_admission = fs::read(&control).unwrap();
    fs::write(
        &reserve,
        br#"{"format":"work-groups","version":1,"groups":[]}"#,
    )
    .unwrap();
    assert!(publication.admit_parts(None).is_err());
    assert_eq!(fs::read(&control).unwrap(), before_admission);
    assert_eq!(head(&f.review.source).unwrap(), before);
    fs::write(&reserve, bytes).unwrap();
    publication.admit_parts(None).unwrap();
    let journal = subdir(&f.operation, "pending");
    publication.persist(&journal).unwrap();
    let peer = Runtime::new(f.root.path().join("competing-peer")).unwrap();
    peer.grant(f.review.source.clone()).unwrap();
    let peer_context = peer.connect(&f.review.source).unwrap();
    assert!(peer
        .set_snapshot_retention(&peer_context.workspace_token, true)
        .unwrap_err()
        .contains("незавершённая"));
    fs::write(&reserve, bytes.split_at(bytes.len() / 2).0).unwrap();
    assert!(publication.publish().is_err());
    fs::write(
        &reserve,
        br#"{"format":"work-groups","version":1,"groups":[]}"#,
    )
    .unwrap();
    assert!(publication.publish().is_err());
    assert_eq!(head(&f.review.source).unwrap(), before);
    fs::write(&reserve, bytes).unwrap();
    assert_eq!(publication.publish().unwrap(), before + 1);
    assert_eq!(publication.publish().unwrap(), before + 1);
}
