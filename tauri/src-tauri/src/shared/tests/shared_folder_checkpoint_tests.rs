use super::*;
use crate::storage::report_parts::{self, DayPart, PartRow};
use crate::storage::shared_runtime::{Access, Runtime, WorkspaceStatus};
use serde_json::json;

fn dir(root: &Path, name: &str) -> PathBuf {
    let result = root.join(name);
    fs::create_dir(&result).unwrap();
    result
}

fn attach(runtime: &Runtime, folder: &Path) -> WorkspaceStatus {
    runtime.grant(folder.to_owned()).unwrap();
    runtime.connect(folder).unwrap()
}

struct Fixture {
    root: TempDir,
    folder: PathBuf,
    peer: Runtime,
    v4: PathBuf,
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let folder = directory(&dir(root.path(), "share")).unwrap();
    let checkout = Checkout::open(&folder, &dir(root.path(), "seed")).unwrap();
    checkout
        .storage
        .save(json!({
            "settings":{"orgNames":["North","South","West","East"],"groups":[],"catalog":[]},
            "reports":[{"id":"legacy-day","type":"day","start":"2024-01-05","end":"2024-01-05",
                "rows":[{"organization":"North","work":"Work","count":1,"amount":50}]}]
        }))
        .unwrap();
    assert_eq!(checkout.commit().unwrap(), 1);
    let peer = Runtime::new(root.path().join("owner")).unwrap();
    let status = attach(&peer, &folder);
    let preview = peer
        .preview_parts_activation(&status.workspace_token)
        .unwrap();
    let receipt = peer
        .activate_parts(&status.workspace_token, &preview, true)
        .unwrap();
    assert_eq!(receipt.status.generation, Some(2));
    assert_eq!(receipt.status.retention_limit, Some(3));
    Fixture {
        root,
        folder,
        peer,
        v4: receipt.backup_path.into(),
    }
}

fn prepared(f: &Fixture, directory: &Path) -> (Checkout, Publication) {
    let current = Checkout::open(&f.folder, directory).unwrap();
    let candidate = current.fork(directory).unwrap();
    let mut conn = candidate.storage.connect().unwrap();
    let id: String = conn
        .query_row(
            "SELECT id FROM report_data_sources WHERE slot=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let revision = candidate.storage.revision().unwrap();
    report_parts::apply_day_part(
        &mut conn,
        revision,
        &DayPart {
            day: "2024-01-06",
            source_id: &id,
            file_sha256: [1; 32],
            organizations: &["North"],
            rows: &[PartRow {
                organization: "North",
                work: "Work",
                count: Some(10.),
                amount: Some(130.),
            }],
        },
        false,
    )
    .unwrap();
    drop(conn);
    let publication = candidate
        .snapshot
        .prepare_publication(&candidate.storage)
        .unwrap();
    (candidate, publication)
}

fn append(
    peer: &Runtime,
    day: &str,
    count: Option<f64>,
    amount: Option<f64>,
) -> Result<(), String> {
    let status = peer.sync()?;
    let token = Some(status.workspace_token.as_str());
    let (source, revision) = peer.execute(token, Access::Read, |store| {
        let id: String = store
            .connect()?
            .query_row(
                "SELECT id FROM report_data_sources WHERE slot=2",
                [],
                |row| row.get(0),
            )
            .map_err(err)?;
        Ok((id, store.revision()?))
    })?;
    peer.apply_shared_day_part(
        token,
        revision,
        &DayPart {
            day,
            source_id: &source,
            file_sha256: [day.as_bytes()[9]; 32],
            organizations: &["North"],
            rows: &[PartRow {
                organization: "North",
                work: "Work",
                count,
                amount,
            }],
        },
        false,
    )?;
    Ok(())
}

#[test]
fn pending_gate_survives_exit_before_local_journal() {
    let f = fixture();
    let local = dir(f.root.path(), "first");
    let (_candidate, publication) = prepared(&f, &local);
    let locked = lock_publication(&f.folder).unwrap();
    assert!(publication.admit_parts(None).is_err());
    assert!(read(&f.folder).unwrap().unwrap().pin.is_none());
    drop(locked);

    publication.admit_parts(None).unwrap();
    let expected = read(&f.folder).unwrap().unwrap();
    assert!(expected.pin.is_some());
    drop(publication);
    assert!(!local.join(PENDING).exists());

    let restarted = Runtime::new(f.root.path().join("second-profile")).unwrap();
    let status = attach(&restarted, &f.folder);
    assert!(restarted
        .set_snapshot_retention(&status.workspace_token, true)
        .unwrap_err()
        .contains("незавершённая"));
    assert!(append(&restarted, "2024-01-07", Some(1.), Some(1.)).is_err());
    assert_eq!(read(&f.folder).unwrap().unwrap(), expected);
    assert_eq!(head(&f.folder).unwrap(), 2);
}

#[test]
fn checkpoint_prunes_with_faults_and_lost_ack_without_republication() {
    let f = fixture();
    let local = dir(f.root.path(), "offline-staging");
    let offline_profile = f.root.path().join("offline-profile");
    let author = Runtime::new(offline_profile.clone()).unwrap();
    assert_eq!(attach(&author, &f.folder).generation, Some(2));
    let (candidate, publication) = prepared(&f, &local);
    publication.admit_parts(None).unwrap();
    let folder_key = hex_digest(Sha256::digest(f.folder.to_string_lossy().as_bytes()).into());
    let cache = offline_profile
        .join("private-workspace/shared-cache")
        .join(folder_key);
    let journal = dir(&cache, "pending");
    candidate
        .storage
        .backup_sqlite_verified(&journal.join("working.sqlite3"))
        .unwrap();
    publication.persist(&journal).unwrap();
    assert_eq!(publication.publish().unwrap(), 3);
    // The local pending is deliberately kept as if the reply were lost.
    assert!(journal.join(PENDING).exists());
    drop(author);
    for (day, count, amount) in [
        ("2024-01-06", Some(10.), Some(60.)),
        ("2024-01-07", None, Some(60.)),
        ("2024-01-08", Some(5.), None),
        ("2024-01-09", Some(0.), Some(0.)),
        ("2024-01-10", Some(3.), Some(25.)),
    ] {
        append(&f.peer, day, count, amount).unwrap();
    }
    let current = generation_digest(&f.folder, 8).unwrap().unwrap();
    let removed_bytes: u64 = (3..=5)
        .map(|n| fs::metadata(path(&f.folder, n)).unwrap().len())
        .sum();
    let v4 = fs::read(&f.v4).unwrap();
    let base = fs::read(path(&f.folder, 1)).unwrap();
    let genesis = fs::read(path(&f.folder, 2)).unwrap();
    let head_bytes = fs::read(path(&f.folder, 8)).unwrap();
    let lock = lock_publication(&f.folder).unwrap();
    assert_eq!(
        prune_with(
            &f.folder,
            8,
            Some(&current),
            || Err("before checkpoint".into()),
            || Ok(()),
            |_| Ok(())
        )
        .unwrap_err(),
        "before checkpoint"
    );
    assert!(path(&f.folder, 3).is_file());
    assert!(read(&f.folder).unwrap().unwrap().archive.is_empty());
    assert_eq!(
        prune_with(
            &f.folder,
            8,
            Some(&current),
            || Ok(()),
            || Err("after checkpoint".into()),
            |_| Ok(())
        )
        .unwrap_err(),
        "after checkpoint"
    );
    assert!(path(&f.folder, 3).is_file());
    assert_eq!(read(&f.folder).unwrap().unwrap().archive.len(), 3);
    assert_eq!(
        prune_with(
            &f.folder,
            8,
            Some(&current),
            || Ok(()),
            || Ok(()),
            |_| Err("partial prune".into())
        )
        .unwrap_err(),
        "partial prune"
    );
    assert!(!path(&f.folder, 3).exists());
    assert!(path(&f.folder, 4).is_file());
    let cold = dir(f.root.path(), "cold");
    assert!(Checkout::open(&f.folder, &cold).is_ok());
    drop(lock);

    let cold_peer = Runtime::new(f.root.path().join("cold-peer")).unwrap();
    let status = attach(&cold_peer, &f.folder);
    assert!(
        cold_peer
            .set_snapshot_retention(&status.workspace_token, true)
            .unwrap()
            .retention_enabled
    );
    assert_eq!(
        (3..=8)
            .filter(|&n| path(&f.folder, n).is_file())
            .collect::<Vec<_>>(),
        vec![6, 7, 8]
    );
    println!("Pruned generations 3–5 ({removed_bytes} snapshot bytes); kept 6–8 plus legacy/activation anchors 1–2.");
    assert_eq!(
        Publication::resume(&f.folder, &journal)
            .unwrap()
            .publish()
            .unwrap(),
        3
    );
    let restarted = Runtime::new(offline_profile).unwrap();
    let recovered = restarted.sync().unwrap();
    assert!(recovered.available && !recovered.pending);
    assert_eq!(recovered.generation, Some(8));
    assert!(!journal.exists());
    assert_eq!(head(&f.folder).unwrap(), 8);
    assert_eq!(fs::read(path(&f.folder, 8)).unwrap(), head_bytes);
    assert_eq!(fs::read(path(&f.folder, 1)).unwrap(), base);
    assert_eq!(fs::read(path(&f.folder, 2)).unwrap(), genesis);
    assert_eq!(fs::read(&f.v4).unwrap(), v4);

    let status = cold_peer.status().unwrap();
    cold_peer.execute(Some(&status.workspace_token), Access::Read, |store| {
        let conn = store.connect()?;
        let total: f64 = conn.query_row(
            "SELECT sum(amount) FROM daily_report_part_rows WHERE day='2024-01-06'", [], |r| r.get(0),
        ).map_err(err)?;
        assert_eq!(total, 190.);
        let mut stmt = conn.prepare(
            "SELECT count,amount FROM daily_report_part_rows WHERE day BETWEEN '2024-01-07' AND '2024-01-09' ORDER BY day"
        ).map_err(err)?;
        let partials: Vec<(Option<f64>, Option<f64>)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err)?.collect::<Result<_,_>>().map_err(err)?;
        assert_eq!(partials, vec![(None, Some(60.)), (Some(5.), None), (Some(0.), Some(0.))]);
        Ok(())
    }).unwrap();

    let returned = dir(f.root.path(), "separate-v4");
    let restored = Checkout::empty_successor(&returned, &cold, 0, None, false).unwrap();
    let expected = f
        .peer
        .execute(
            Some(&f.peer.status().unwrap().workspace_token),
            Access::Read,
            |store| Ok(store.restore_preview(&f.v4)?.verification),
        )
        .unwrap();
    let verifier = Storage::new(f.root.path().join("return-verifier")).unwrap();
    verifier
        .restore_verified_copy(&f.v4, &expected, &restored.storage.db_path())
        .unwrap();
    assert_eq!(restored.commit().unwrap(), 1);
    let independent = Checkout::open(&returned, &cold).unwrap();
    assert_eq!(
        independent.storage.load().unwrap()["reports"][0]["id"],
        "legacy-day"
    );
    assert_eq!(fs::read(path(&f.folder, 8)).unwrap(), head_bytes);

    let reset = cold_peer.preview_reset(&status.workspace_token).unwrap();
    assert_eq!(
        cold_peer
            .reset_shared(&status.workspace_token, &reset)
            .unwrap()
            .generation,
        Some(9)
    );
    assert_eq!(head_with_format(&f.folder).unwrap(), (9, true));
    assert!(Checkout::open(&f.folder, &cold).is_ok());
    assert_eq!(fs::read(path(&f.folder, 2)).unwrap(), genesis);
}

#[test]
fn damaged_or_foreign_control_refuses_prune_and_admission() {
    let f = fixture();
    let other = fixture();
    let local = dir(f.root.path(), "candidate");
    let (_candidate, pending) = prepared(&f, &local);
    let control = f.folder.join(CONTROL);
    fs::copy(other.folder.join(CONTROL), &control).unwrap();
    assert!(pending.admit_parts(None).is_err());
    let expected = generation_digest(&f.folder, 2).unwrap().unwrap();
    let lock = lock_publication(&f.folder).unwrap();
    assert!(prune(&f.folder, 2, Some(&expected)).is_err());
    assert!(path(&f.folder, 1).is_file());
    assert!(path(&f.folder, 2).is_file());
    drop(lock);
    fs::write(&control, b"bad").unwrap();
    assert!(pending.admit_parts(None).is_err());
    assert_eq!(head(&f.folder).unwrap(), 2);
}
