use super::*;

#[test]
fn personal_reports_transfer_only_after_review_and_leave_source_unchanged() {
    let (_root, runtime) = runtime_fixture();
    let private = runtime.status().unwrap();
    runtime.execute(Some(&private.workspace_token), Access::Write, |store| {
        store.save(json!({"reports":[
            {"id":"local-day-1","type":"day","start":"2024-02-28","end":"2024-02-28",
             "desktopFolder":"C:\\personal\\excel","rows":[{"organization":"A","work":"Форсунка","count":2,"amount":300}]},
            {"id":"local-day-2","type":"day","start":"2024-02-29","end":"2024-02-29","rows":[]}
        ],"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}}))
    }).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let shared = connect(&runtime, folder.path());
    let preview = runtime
        .preview_personal_transfer(Some(&shared.workspace_token), 0)
        .unwrap();
    assert_eq!(preview.total_reports, 2);
    assert_eq!(preview.rows.len(), 2);
    assert!(preview.rows.iter().all(|r| r.status == "ready"));
    let receipt = runtime
        .apply_personal_transfer(
            Some(&shared.workspace_token),
            preview.source_revision,
            preview.target_revision,
            vec!["local-day-1".into(), "local-day-2".into()],
        )
        .unwrap();
    assert_eq!(receipt.imported, 2);
    assert!(std::path::Path::new(&receipt.backup_path).exists());
    assert_eq!(runtime.status().unwrap().generation, Some(1));
    let team_data = read(&runtime, &shared.workspace_token);
    assert_eq!(team_data["reports"].as_array().unwrap().len(), 2);
    assert!(team_data["reports"][0].get("desktopFolder").is_none());
    assert_eq!(
        team_data["settings"]["orgNames"],
        json!(["A", "B", "C", "D"]),
        "a new empty team must inherit the organization names needed for its first reports"
    );
    assert_eq!(
        team_data["settings"]["groups"],
        json!([]),
        "personal group definitions must not be published implicitly"
    );
    let post = runtime
        .preview_personal_transfer(Some(&shared.workspace_token), 0)
        .unwrap();
    assert!(post.rows.iter().all(|r| r.status == "duplicate"));
    assert!(runtime
        .apply_personal_transfer(
            Some(&shared.workspace_token),
            post.source_revision,
            post.target_revision,
            vec!["local-day-1".into()]
        )
        .is_err());
    assert_eq!(runtime.status().unwrap().generation, Some(1));
    let private = runtime.disconnect(Some(&shared.workspace_token)).unwrap();
    let originals = read(&runtime, &private.workspace_token);
    assert_eq!(originals["reports"].as_array().unwrap().len(), 2);
    assert!(originals["reports"][0].get("desktopFolder").is_some());
}

#[test]
fn shared_reports_transfer_selected_period_to_personal_without_publication() {
    let (_root, runtime) = runtime_fixture();
    let personal = runtime.status().unwrap();
    runtime
        .execute(Some(&personal.workspace_token), Access::Write, |store| {
            store.save(data("personal"))
        })
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let team = connect(&runtime, folder.path());
    runtime.execute(Some(&team.workspace_token), Access::Write, |store| {
        store.save(json!({"reports":[
            {"id":"out-of-range","type":"day","start":"2024-02-27","end":"2024-02-27","rows":[]},
            {"id":"new","type":"day","start":"2024-02-28","end":"2024-02-28",
             "desktopFolder":"C:\\share-origin\\excel","rows":[{"organization":"A","work":"Service","count":2,"amount":null}]},
            {"id":"conflict","type":"day","start":"2024-02-29","end":"2024-02-29","rows":[]}
        ],"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}}))
    }).unwrap();
    let before = read(&runtime, &team.workspace_token);
    let invalid = TransferPeriod {
        from: "2024-02-30".into(),
        to: "2024-03-01".into(),
    };
    assert!(runtime
        .preview_report_transfer(
            Some(&team.workspace_token),
            0,
            TransferDirection::ToPersonal,
            Some(&invalid)
        )
        .is_err());
    let period = TransferPeriod {
        from: "2024-02-28".into(),
        to: "2024-02-29".into(),
    };
    let review = runtime
        .preview_report_transfer(
            Some(&team.workspace_token),
            0,
            TransferDirection::ToPersonal,
            Some(&period),
        )
        .unwrap();
    assert_eq!(review.total_reports, 2);
    assert_eq!(
        review
            .rows
            .iter()
            .map(|r| (r.id.as_str(), r.status.as_str()))
            .collect::<Vec<_>>(),
        [("new", "ready"), ("conflict", "conflict")]
    );
    assert!(runtime
        .apply_report_transfer(
            Some(&team.workspace_token),
            review.source_revision,
            review.target_revision,
            vec!["new".into(), "conflict".into()],
            TransferDirection::ToPersonal
        )
        .is_err());
    let receipt = runtime
        .apply_report_transfer(
            Some(&team.workspace_token),
            review.source_revision,
            review.target_revision,
            vec!["new".into()],
            TransferDirection::ToPersonal,
        )
        .unwrap();
    assert_eq!(receipt.imported, 1);
    let backup = rusqlite::Connection::open_with_flags(
        &receipt.backup_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    assert_eq!(
        backup
            .query_row("SELECT id FROM reports", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "personal"
    );
    assert_eq!(runtime.status().unwrap().generation, Some(1));
    assert_eq!(read(&runtime, &team.workspace_token), before);
    let repeat = runtime
        .preview_report_transfer(
            Some(&team.workspace_token),
            0,
            TransferDirection::ToPersonal,
            Some(&period),
        )
        .unwrap();
    assert_eq!(repeat.rows[0].status, "duplicate");
    for target_revision in [review.target_revision, repeat.target_revision] {
        assert!(runtime
            .apply_report_transfer(
                Some(&team.workspace_token),
                repeat.source_revision,
                target_revision,
                vec!["new".into()],
                TransferDirection::ToPersonal
            )
            .is_err());
    }
    let private = runtime.disconnect(Some(&team.workspace_token)).unwrap();
    let after = read(&runtime, &private.workspace_token);
    let reports = after["reports"].as_array().unwrap();
    assert_eq!(reports.len(), 2);
    let moved = reports.iter().find(|r| r["id"] == "new").unwrap();
    assert!(moved.get("desktopFolder").is_none());
    assert!(moved["rows"][0]["amount"].is_null());
    assert_eq!(after["settings"]["orgNames"], json!(["A", "B", "C", "D"]));
}

#[test]
fn shared_report_transfer_rejects_a_review_after_another_client_publishes() {
    let (root, reader) = runtime_fixture();
    let (_peer_root, peer) = runtime_fixture();
    let folder = tempfile::tempdir().unwrap();
    let peer_team = connect(&peer, folder.path());
    peer.execute(Some(&peer_team.workspace_token), Access::Write, |store| {
        store.save(data("reviewed"))
    })
    .unwrap();
    let team = connect(&reader, folder.path());
    let review = reader
        .preview_report_transfer(
            Some(&team.workspace_token),
            0,
            TransferDirection::ToPersonal,
            None,
        )
        .unwrap();
    peer.execute(Some(&peer_team.workspace_token), Access::Write, |store| {
        store.save(data("changed"))
    })
    .unwrap();
    let error = reader
        .apply_report_transfer(
            Some(&team.workspace_token),
            review.source_revision,
            review.target_revision,
            vec!["reviewed".into()],
            TransferDirection::ToPersonal,
        )
        .unwrap_err();
    assert!(error.contains("Общая база обновилась"), "{error}");
    assert!(!root
        .path()
        .join("private-workspace")
        .join("transfer-backups")
        .exists());
    let current = reader.status().unwrap();
    let personal = reader.disconnect(Some(&current.workspace_token)).unwrap();
    assert_eq!(
        read(&reader, &personal.workspace_token)["reports"],
        json!([])
    );
}
#[test]
fn personal_transfer_rejects_conflicts_and_stale_reviews_without_writing() {
    let (_root, runtime) = runtime_fixture();
    let private = runtime.status().unwrap();
    runtime
        .execute(Some(&private.workspace_token), Access::Write, |s| {
            s.save(data("personal"))
        })
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let team = connect(&runtime, folder.path());
    let preview = runtime
        .preview_personal_transfer(Some(&team.workspace_token), 0)
        .unwrap();
    let selected = vec!["personal".to_string()];
    assert!(
        runtime
            .apply_personal_transfer(
                Some(&private.workspace_token),
                preview.source_revision,
                preview.target_revision,
                selected.clone()
            )
            .is_err(),
        "stale personal mode token must not authorize transfer"
    );
    runtime
        .execute(Some(&team.workspace_token), Access::Write, |s| {
            s.save(data("shared"))
        })
        .unwrap();
    assert!(
        runtime
            .apply_personal_transfer(
                Some(&team.workspace_token),
                preview.source_revision,
                preview.target_revision,
                selected.clone()
            )
            .is_err(),
        "stale destination revision must not publish"
    );
    let conflict = runtime
        .preview_personal_transfer(Some(&team.workspace_token), 0)
        .unwrap();
    assert_eq!(conflict.rows[0].status, "conflict");
    assert!(
        runtime
            .apply_personal_transfer(
                Some(&team.workspace_token),
                conflict.source_revision,
                conflict.target_revision,
                selected
            )
            .is_err(),
        "cross-id overlapping date must not silently replace"
    );
    assert_eq!(runtime.status().unwrap().generation, Some(1));
    assert_eq!(
        read(&runtime, &team.workspace_token)["reports"][0]["id"],
        "shared"
    );
}
#[test]
fn personal_transfer_publishes_to_a_second_client_without_reimporting_excel() {
    let (_root, first) = runtime_fixture();
    let (_root2, second) = runtime_fixture();
    let private = first.status().unwrap();
    first
        .execute(Some(&private.workspace_token), Access::Write, |s| {
            s.save(data("from-excel"))
        })
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let team = connect(&first, folder.path());
    let stale = connect(&second, folder.path());
    let preview = first
        .preview_personal_transfer(Some(&team.workspace_token), 0)
        .unwrap();
    first
        .apply_personal_transfer(
            Some(&team.workspace_token),
            preview.source_revision,
            preview.target_revision,
            vec!["from-excel".into()],
        )
        .unwrap();
    assert!(second
        .execute(Some(&stale.workspace_token), Access::Read, |s| s.load())
        .is_err());
    let fresh = second.sync().unwrap();
    assert_eq!(
        read(&second, &fresh.workspace_token)["reports"][0]["id"],
        "from-excel"
    );
}

#[test]
fn personal_transfer_keeps_linked_wide_records_together_and_rebuilds_rows() {
    let (_root, runtime) = runtime_fixture();
    let initial = runtime.status().unwrap();
    runtime
        .execute(Some(&initial.workspace_token), Access::Write, |s| {
            s.save(json!({
        "reports":[
            {"id":"wide-parent","type":"day","start":"2024-03-01","end":"2024-03-01","rows":[
                {"organization":"A","work":"Ремонт форсунок","count":2.5,"amount":300.75}
            ]},
            {"id":"wide-child","type":"day","start":"2024-03-01","end":"2024-03-01","rows":[
                {"organization":"B","work":"Ремонт ТНВД","count":3,"amount":390}
            ]}
        ],"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}
    }))
        })
        .unwrap();
    {
        let state = runtime.state.read().unwrap();
        state.personal.connect().unwrap().execute(
            "INSERT INTO report_source_diagnostic_links(report_id,anchor_id) VALUES('wide-child','wide-parent')",[]
        ).unwrap();
    }
    let folder = tempfile::tempdir().unwrap();
    let shared = connect(&runtime, folder.path());
    let preview = runtime
        .preview_personal_transfer(Some(&shared.workspace_token), 0)
        .unwrap();
    assert_eq!(preview.rows.len(), 2);
    assert!(runtime
        .apply_personal_transfer(
            Some(&shared.workspace_token),
            preview.source_revision,
            preview.target_revision,
            vec!["wide-child".into()]
        )
        .unwrap_err()
        .contains("исходный диагностический отчёт"));
    assert_eq!(runtime.status().unwrap().generation, Some(0));
    runtime
        .apply_personal_transfer(
            Some(&shared.workspace_token),
            preview.source_revision,
            preview.target_revision,
            vec!["wide-child".into(), "wide-parent".into()],
        )
        .unwrap();
    let state = runtime.state.read().unwrap();
    let conn = state.checkout.as_ref().unwrap().storage.connect().unwrap();
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM report_rows WHERE report_id IN ('wide-child','wide-parent')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 2);
    let links:i64=conn.query_row("SELECT COUNT(*) FROM report_source_diagnostic_links WHERE report_id='wide-child' AND anchor_id='wide-parent'",[],|r|r.get(0)).unwrap();
    assert_eq!(links, 1);
}

#[test]
fn personal_transfer_does_not_block_different_report_types_with_overlapping_dates() {
    let (_root, runtime) = runtime_fixture();
    let personal = runtime.status().unwrap();
    runtime
        .execute(Some(&personal.workspace_token), Access::Write, |store| {
            store.save(data("individual-day"))
        })
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let shared = connect(&runtime, folder.path());
    runtime
        .execute(Some(&shared.workspace_token), Access::Write, |store| {
            store.save(json!({"reports":[{
            "id":"existing-week","type":"week","start":"2024-02-26",
            "end":"2024-03-03","rows":[]
        }],"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}}))
        })
        .unwrap();
    let page = runtime
        .preview_personal_transfer(Some(&shared.workspace_token), 0)
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].status, "ready");
    runtime
        .apply_personal_transfer(
            Some(&shared.workspace_token),
            page.source_revision,
            page.target_revision,
            vec!["individual-day".into()],
        )
        .unwrap();
    let ids = read(&runtime, &shared.workspace_token)["reports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&"existing-week".to_string()));
    assert!(ids.contains(&"individual-day".to_string()));
}

#[test]
fn personal_transfer_blocks_an_unknown_organization_without_changing_team_data() {
    let (_root, runtime) = runtime_fixture();
    let personal = runtime.status().unwrap();
    runtime
        .execute(Some(&personal.workspace_token), Access::Write, |store| {
            store.save(json!({"reports":[{"id":"local-a","type":"day",
            "start":"2024-02-28","end":"2024-02-28",
            "rows":[{"organization":"A","work":"Ремонт","count":1,"amount":100}]
        }],"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}}))
        })
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let team = connect(&runtime, folder.path());
    runtime
        .execute(Some(&team.workspace_token), Access::Write, |store| {
            store.save(json!({"reports":[{"id":"team-x","type":"day",
            "start":"2024-03-01","end":"2024-03-01","rows":[]
        }],"settings":{"orgNames":["X","Y","Z","W"],"groups":[],"catalog":[]}}))
        })
        .unwrap();
    let before = runtime.status().unwrap().generation;
    let preview = runtime
        .preview_personal_transfer(Some(&team.workspace_token), 0)
        .unwrap();
    assert_eq!(preview.rows[0].status, "organization_conflict");
    assert!(preview.organization_warning.is_some());
    let error = runtime
        .apply_personal_transfer(
            Some(&team.workspace_token),
            preview.source_revision,
            preview.target_revision,
            vec!["local-a".into()],
        )
        .unwrap_err();
    assert!(error.contains("Подразделение"), "{error}");
    assert_eq!(runtime.status().unwrap().generation, before);
    let data = read(&runtime, &team.workspace_token);
    assert_eq!(data["reports"].as_array().unwrap().len(), 1);
    assert_eq!(data["settings"]["orgNames"], json!(["X", "Y", "Z", "W"]));
}

#[test]
fn personal_transfer_reads_fifty_reports_per_page_and_keeps_the_write_cap() {
    let (_root, runtime) = runtime_fixture();
    let personal = runtime.status().unwrap();
    let start = chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let reports: Vec<_> = (0..103)
        .map(|index| {
            let day = (start + chrono::Duration::days(index)).to_string();
            json!({"id":format!("report-{index}"),"type":"day","start":day,"end":day,"rows":[]})
        })
        .collect();
    runtime
        .execute(Some(&personal.workspace_token), Access::Write, |store| {
            store.save(json!({
        "reports": reports,"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}
    }))
        })
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let team = connect(&runtime, folder.path());

    let first = runtime
        .preview_personal_transfer(Some(&team.workspace_token), 0)
        .unwrap();
    assert_eq!(
        (
            first.page_size,
            first.total_reports,
            first.rows.len(),
            first.has_next
        ),
        (50, 103, 50, true)
    );
    let last = runtime
        .preview_personal_transfer(Some(&team.workspace_token), 2)
        .unwrap();
    assert_eq!(
        last.rows
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["report-100", "report-101", "report-102"]
    );
    assert!(!last.has_next);
    let empty = runtime
        .preview_personal_transfer(Some(&team.workspace_token), 3)
        .unwrap();
    assert!(empty.rows.is_empty());
    assert!(!empty.has_next);

    let too_many = first
        .rows
        .iter()
        .take(26)
        .map(|row| row.id.clone())
        .collect();
    let result = runtime.apply_personal_transfer(
        Some(&team.workspace_token),
        first.source_revision,
        first.target_revision,
        too_many,
    );
    assert!(result.unwrap_err().contains("от 1 до 25"));
    assert!(read(&runtime, &team.workspace_token)["reports"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn personal_wide_source_anchor_can_be_moved_before_linked_followup_batch() {
    let (_root, runtime) = runtime_fixture();
    let personal = runtime.status().unwrap();
    runtime
        .execute(Some(&personal.workspace_token), Access::Write, |s| {
            s.save(json!({
                "reports":[
                  {"id":"source-anchor","type":"day","start":"2024-04-01","end":"2024-04-01",
                   "rows":[{"organization":"A","work":"Контроль","count":1,"amount":1}]},
                  {"id":"linked-day","type":"day","start":"2024-04-02","end":"2024-04-02",
                   "rows":[{"organization":"A","work":"Контроль","count":1,"amount":1}]}
                ],"settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}
            }))
        })
        .unwrap();
    {
        let state = runtime.state.read().unwrap();
        state.personal.connect().unwrap().execute(
            "INSERT INTO report_source_diagnostic_links(report_id,anchor_id) VALUES('linked-day','source-anchor')",[]
        ).unwrap();
    }
    let folder = tempfile::tempdir().unwrap();
    let team = connect(&runtime, folder.path());
    let first = runtime
        .preview_personal_transfer(Some(&team.workspace_token), 0)
        .unwrap();
    runtime
        .apply_personal_transfer(
            Some(&team.workspace_token),
            first.source_revision,
            first.target_revision,
            vec!["source-anchor".into()],
        )
        .unwrap();
    let second = runtime
        .preview_personal_transfer(Some(&team.workspace_token), 0)
        .unwrap();
    assert_eq!(
        second
            .rows
            .iter()
            .find(|r| r.id == "source-anchor")
            .unwrap()
            .status,
        "duplicate"
    );
    runtime
        .apply_personal_transfer(
            Some(&team.workspace_token),
            second.source_revision,
            second.target_revision,
            vec!["linked-day".into()],
        )
        .unwrap();
    let state = runtime.state.read().unwrap();
    let connection = state.checkout.as_ref().unwrap().storage.connect().unwrap();
    let refs:i64=connection.query_row(
        "SELECT count(*) FROM report_source_diagnostic_links WHERE report_id='linked-day' AND anchor_id='source-anchor'",
        [],|r|r.get(0)
    ).unwrap();
    assert_eq!(refs, 1);
}
