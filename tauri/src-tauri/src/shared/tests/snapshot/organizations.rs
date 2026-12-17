use super::*;

#[test]
fn shared_group_members_baseline_blocks_the_user_save() {
    let (_root, folder, runtime, workspace) = daily_analysis_fixture();
    prepare_management_settings(&runtime, &workspace);
    let token = Some(workspace.workspace_token.as_str());
    let (revision, handle) = runtime
        .execute(token, Access::Read, |store| {
            let handle = store
                .connect()?
                .query_row(
                    "SELECT handle FROM management_groups WHERE id='g'",
                    [],
                    |row| row.get(0),
                )
                .map_err(err)?;
            Ok((store.revision()?, handle))
        })
        .unwrap();
    let before = read_head(&folder).unwrap();
    let error = runtime
        .execute(token, Access::Write, |store| {
            store.unified_save_group(revision, Some(handle), "g", "Группа", &["Объём".into()])
        })
        .unwrap_err();
    println!("legacy group save on ANALIZ04: {error}");
    assert!(error.contains("только для чтения"));
    assert_eq!(read_head(&folder).unwrap(), before);
}

#[test]
fn shared_group_members_publish_narrowly_and_refuse_pruning() {
    use crate::storage::shared_runtime::ReportIndependentEdit::*;
    let (root, folder, runtime, workspace) = daily_analysis_fixture_with_parts(|conn| {
        for (slot, count, amount, work, issues) in [
            (1, Some(15.), 130., "Работа", None),
            (
                2,
                None,
                60.,
                "Объём",
                Some(r#"[{"kind":"mismatch","reason":"Тестовое замечание источника B"}]"#),
            ),
        ] {
            let id: String = conn
                .query_row(
                    "SELECT id FROM report_data_sources WHERE slot=?1",
                    [slot],
                    |r| r.get(0),
                )
                .map_err(err)?;
            let part = DayPart {
                day: DAY,
                source_id: &id,
                file_sha256: [slot; 32],
                organizations: &["Север"],
                rows: &[],
            };
            report_parts::apply_day_part_with_rows(
                conn,
                read_model::revision(conn)?,
                &part,
                true,
                issues,
                None,
                |visit| {
                    visit(PartRow {
                        organization: "Север",
                        work,
                        count,
                        amount: Some(amount),
                    })
                },
            )?;
        }
        Ok(())
    });
    let token = Some(workspace.workspace_token.as_str());
    prepare_management_settings(&runtime, &workspace);
    let revision = || {
        runtime
            .execute(token, Access::Read, |store| store.revision())
            .unwrap()
    };
    let handle = |id: &str| {
        runtime
            .execute(token, Access::Read, |store| {
                store
                    .connect()?
                    .query_row(
                        "SELECT handle FROM management_groups WHERE id=?1",
                        [id],
                        |r| r.get::<_, i64>(0),
                    )
                    .map_err(err)
            })
            .unwrap()
    };
    let read = |client: &Runtime, token: Option<&str>| {
        client
            .execute(token, Access::Read, |store| {
                let conn = store.connect()?;
                let quality: String = conn
                    .query_row(
                        "SELECT issues FROM daily_report_part_quality WHERE day=?1",
                        [DAY],
                        |r| r.get(0),
                    )
                    .map_err(err)?;
                Ok((
                    store.load()?["settings"].clone(),
                    stored_parts_and_reports(&conn)?,
                    quality,
                ))
            })
            .unwrap()
    };
    let save = |client: &Runtime,
                token: Option<&str>,
                rev,
                group,
                id: &str,
                name: &str,
                works: &[&str]| {
        client.edit_report_independent_settings(
            token,
            rev,
            SaveGroupMembers {
                handle: group,
                id: id.into(),
                name: name.into(),
                works: works.iter().map(|work| (*work).into()).collect(),
            },
        )
    };

    runtime
        .edit_report_independent_settings(
            token,
            revision(),
            CreateEmptyGroup {
                id: "donor".into(),
                name: "Группа-источник".into(),
            },
        )
        .unwrap();
    save(
        &runtime,
        token,
        revision(),
        handle("donor"),
        "donor",
        "Группа-источник",
        &["Распил"],
    )
    .unwrap();
    runtime
        .edit_report_independent_settings(
            token,
            revision(),
            AddCatalogEntry {
                work: "Услуга из справочника".into(),
                organization: Some("Север".into()),
            },
        )
        .unwrap();
    let group = handle("g");
    let before = read(&runtime, token);
    let published = read_head(&folder).unwrap();
    let rev = revision();
    assert!(save(
        &runtime,
        Some("stale"),
        rev,
        group,
        "g",
        "Группа",
        &["Работа"]
    )
    .unwrap_err()
    .contains("Выбранная база изменилась"));
    assert!(
        save(&runtime, token, rev - 1, group, "g", "Группа", &["Работа"])
            .unwrap_err()
            .contains("Stale storage revision")
    );
    assert!(save(
        &runtime,
        token,
        rev,
        group,
        "g",
        "Группа",
        &["Работа", "Распил"]
    )
    .unwrap_err()
    .contains("удалению другой группы"));
    assert_eq!(revision(), rev);
    assert_eq!(read_head(&folder).unwrap(), published);
    assert_eq!(read(&runtime, token), before);
    assert!(!runtime.status().unwrap().pending);

    save(
        &runtime,
        token,
        rev,
        group,
        "g",
        "Группа",
        &["Работа", "Услуга из справочника"],
    )
    .unwrap();
    assert_eq!(
        read_head(&folder).unwrap().unwrap().number,
        published.unwrap().number + 1
    );
    let (mut settings, reports, quality) = before;
    let groups = settings["groups"].as_array_mut().unwrap();
    groups.iter_mut().find(|item| item["id"] == "g").unwrap()["works"] =
        json!(["Работа", "Услуга из справочника"]);
    assert_eq!(read(&runtime, token), (settings, reports, quality));

    runtime
        .edit_report_independent_settings(
            token,
            revision(),
            CreateGroupUnder {
                id: "child".into(),
                name: "Подгруппа".into(),
                parent: Some(group),
            },
        )
        .unwrap();
    let child = handle("child");
    let before = read(&runtime, token);
    let published = read_head(&folder).unwrap();
    save(
        &runtime,
        token,
        revision(),
        child,
        "child",
        "Подгруппа",
        &["Объём"],
    )
    .unwrap();
    let after = read_head(&folder).unwrap();
    assert_eq!(
        after.as_ref().unwrap().number,
        published.unwrap().number + 1
    );
    let (mut settings, reports, quality) = before;
    settings["groups"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["id"] == "child")
        .unwrap()["works"] = json!(["Объём"]);
    assert_eq!(
        read(&runtime, token),
        (settings.clone(), reports.clone(), quality.clone())
    );
    assert!(quality.contains("Тестовое замечание источника B"));
    let current = revision();
    let assign = || AssignWorks {
        works: vec!["Объём".into()],
        group: Some(group),
    };
    let unassign = || AssignWorks {
        works: vec!["Объём".into()],
        group: None,
    };
    // A group with a parent link can exist without members. This keeps it
    // present when moving the last work, and preserves every unrelated group.
    let edited = runtime
        .edit_report_independent_settings(token, current, assign())
        .unwrap();
    assert!(runtime
        .edit_report_independent_settings(token, current, unassign())
        .is_err());
    assert_eq!(
        read_head(&folder).unwrap().unwrap().number,
        after.as_ref().unwrap().number + 1
    );
    let mut expected = (settings, reports, quality);
    let groups = expected.0["groups"].as_array_mut().unwrap();
    groups
        .iter_mut()
        .find(|item| item["id"] == "child")
        .unwrap()["works"] = json!([]);
    groups.iter_mut().find(|item| item["id"] == "g").unwrap()["works"] =
        json!(["Работа", "Услуга из справочника", "Объём"]);
    assert_eq!(read(&runtime, token), expected);
    let after = read_head(&folder).unwrap();

    let peer = Runtime::new(root.path().join("group-members-peer")).unwrap();
    let observer = connect_runtime(&peer, &folder);
    assert_eq!(read(&peer, Some(&observer.workspace_token)), expected);
    peer.execute(
        Some(&observer.workspace_token),
        Access::CachedIndex,
        |store| {
            let revision = store.revision()?;
            store.index_unified_startup_page(
                revision,
                "day".into(),
                None,
                20,
                &crate::storage::ManagementJob::new(),
            )?;
            store.analysis_index_settings(revision)
        },
    )
    .unwrap();
    peer.execute(Some(&observer.workspace_token), Access::Read, |store| {
        let query = serde_json::from_value(json!({
            "revision":store.revision()?,"data":{},"organizations":["Север"],
            "base":{"from":DAY,"to":DAY},"current":{"from":DAY,"to":DAY}
        }))
        .unwrap();
        let total = store
            .analysis_daily_summary(&query, &[], &[], None)
            .map_err(String::from)?
            .current
            .available_total;
        assert_eq!((total.amount, total.count), (Some(190.), Some(15.)));
        Ok(())
    })
    .unwrap();

    let lock = lock_publication(&folder).unwrap();
    assert!(save(
        &runtime,
        token,
        edited.revision,
        child,
        "child",
        "Подгруппа",
        &[]
    )
    .unwrap_err()
    .contains("пока не подтверждены"));
    assert!(runtime.status().unwrap().pending);
    assert_eq!(read_head(&folder).unwrap(), after);
    assert_eq!(read(&peer, Some(&observer.workspace_token)), expected);
    drop(lock);
    let pending = runtime.status().unwrap();
    let restored = runtime
        .discard_pending(Some(&pending.workspace_token))
        .unwrap();
    assert!(restored.available && !restored.pending);
    assert_eq!(read_head(&folder).unwrap(), after);
    assert_eq!(read(&runtime, Some(&restored.workspace_token)), expected);

    let peer_token = Some(observer.workspace_token.as_str());
    prepare_management_settings(&peer, &observer);
    let (peer_revision, peer_child) = peer
        .execute(peer_token, Access::Read, |store| {
            let handle = store
                .connect()?
                .query_row(
                    "SELECT handle FROM management_groups WHERE id='child'",
                    [],
                    |r| r.get(0),
                )
                .map_err(err)?;
            Ok((store.revision()?, handle))
        })
        .unwrap();
    peer.edit_report_independent_settings(
        peer_token,
        peer_revision,
        RenameGroup {
            handle: peer_child,
            name: "Обновлена вторым клиентом".into(),
        },
    )
    .unwrap();
    let winner = read_head(&folder).unwrap();
    assert!(save(
        &runtime,
        Some(&restored.workspace_token),
        edited.revision,
        child,
        "child",
        "Подгруппа",
        &[]
    )
    .unwrap_err()
    .contains("Общая база обновилась"));
    assert_eq!(read_head(&folder).unwrap(), winner);
}

#[test]
fn shared_ab_organization_rename_publishes_one_verified_generation() {
    let (root, folder, runtime, status) = daily_analysis_fixture_with_parts(|conn| {
        let b: String = conn
            .query_row("SELECT id FROM report_data_sources WHERE slot=2", [], |r| {
                r.get(0)
            })
            .map_err(err)?;
        let part = DayPart {
            day: DAY,
            source_id: &b,
            file_sha256: [2; 32],
            organizations: &["Север", "Юг"],
            rows: &[],
        };
        report_parts::apply_day_part_with_rows(
            conn,
            read_model::revision(conn)?,
            &part,
            true,
            Some(
                r#"[{"kind":"missing","reason":"В B нет количества","organization":"Север","source_row":18}]"#,
            ),
            None,
            |visit| {
                visit(PartRow {
                    organization: "Север",
                    work: "Работа",
                    count: None,
                    amount: Some(60.),
                })
            },
        )?;
        let a: String = conn
            .query_row("SELECT id FROM report_data_sources WHERE slot=1", [], |r| {
                r.get(0)
            })
            .map_err(err)?;
        apply_day_part(
            conn,
            read_model::revision(conn)?,
            &DayPart {
                day: DAY,
                source_id: &a,
                file_sha256: [1; 32],
                organizations: &["Север", "Юг"],
                rows: &[PartRow {
                    organization: "Север",
                    work: "Работа",
                    count: Some(15.),
                    amount: Some(130.),
                }],
            },
            true,
        )?;
        Ok(())
    });
    let lease =
        crate::storage::AppRestoreLock::acquire(&directory_at(root.path(), "local-profile"))
            .unwrap();
    let peer = Runtime::new(root.path().join("peer-rename")).unwrap();
    let peer_before = connect_runtime(&peer, &folder);
    let token = Some(status.workspace_token.as_str());
    let identity = |c: &Connection| {
        c.query_row(
        "SELECT json_array((SELECT report_id FROM composed_report_days WHERE day=?1),
          (SELECT json_group_array(id) FROM (SELECT id FROM report_data_sources ORDER BY slot)),
          (SELECT json_group_array(hex(file_sha256)) FROM (SELECT file_sha256 FROM daily_report_parts ORDER BY day,source_id)))",
        [DAY], |r| r.get::<_, String>(0)).map_err(err)
    };
    let (revision, original, original_identity) = runtime
        .execute(token, Access::Read, |store| {
            let c = store.connect()?;
            Ok((
                store.revision()?,
                stored_parts_and_reports(&c)?,
                identity(&c)?,
            ))
        })
        .unwrap();
    let head = read_head(&folder).unwrap().unwrap();
    let names = ["Юг".into(), "Север".into(), "Запад".into(), "Восток".into()];
    let reserved = root
        .path()
        .canonicalize()
        .unwrap()
        .join("before-rename.sqlite3");
    let run = |expected, names: &[String], backup: &Path| {
        runtime.rename_organizations(
            &lease,
            token,
            expected,
            names,
            backup,
            &crate::storage::ManagementJob::new(),
        )
    };
    assert!(run(revision - 1, &names, &reserved).is_err());
    assert!(run(
        revision,
        &["Юг".into(), "юг".into(), "Запад".into(), "Восток".into()],
        &reserved
    )
    .is_err());
    assert!(!reserved.exists());
    assert_eq!(read_head(&folder).unwrap(), Some(head));

    let receipt = run(revision, &names, &reserved).unwrap();
    let published = read_head(&folder).unwrap().unwrap();
    assert_eq!(published.number, head.number + 1);
    assert_eq!(published.format, head.format);
    let backup_bytes = fs::read(&reserved).unwrap();
    let backup =
        Connection::open_with_flags(&reserved, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(read_model::revision(&backup).unwrap(), revision);
    assert_eq!(stored_parts_and_reports(&backup).unwrap(), original);
    drop(backup);
    let peer_after = peer.sync().unwrap();
    assert_ne!(peer_before.workspace_token, peer_after.workspace_token);
    assert_eq!(peer_after.generation, Some(published.number));
    peer.execute(Some(&peer_after.workspace_token), Access::Read, |store| {
        let c = store.connect()?;
        validate_parts(&c)?;
        assert_eq!(store.revision()?, receipt.revision);
        assert_eq!(identity(&c)?, original_identity);
        let report: String = c.query_row(
            "SELECT CAST(json AS TEXT) FROM reports WHERE id='legacy-week'", [], |r| r.get(0)).map_err(err)?;
        assert_eq!(serde_json::from_str::<serde_json::Value>(&report).map_err(err)?["rows"][0]["organization"], "Юг");
        let metrics: (f64, f64, i64) = c.query_row(
            "SELECT SUM(amount),SUM(count),COUNT(*)-COUNT(count) FROM daily_report_part_rows WHERE day=?1 AND organization='Юг'",
            [DAY], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(err)?;
        assert_eq!(metrics, (190., 15., 1));
        for (slot, count, amount) in [(1, Some(15.), 130.), (2, None, 60.)] {
            let hash: Vec<u8> = c.query_row(
                "SELECT p.content_sha256 FROM daily_report_parts p JOIN report_data_sources s ON s.id=p.source_id
                 WHERE p.day=?1 AND s.slot=?2",
                rusqlite::params![DAY,slot], |r| r.get(0)).map_err(err)?;
            let payload = serde_json::to_vec(&(["Север","Юг"], [
                PartRow { organization: "Юг", work: "Работа", count, amount: Some(amount) }
            ])).map_err(err)?;
            assert_eq!(hash.as_slice(), Sha256::digest(payload).as_slice());
        }
        let issues: String = c.query_row(
            "SELECT issues FROM daily_report_part_quality WHERE day=?1", [DAY], |r| r.get(0)).map_err(err)?;
        let issue = &serde_json::from_str::<serde_json::Value>(&issues).map_err(err)?[0];
        assert_eq!(issue["reason"], "В B нет количества");
        assert_eq!(issue["organization"], "Юг");
        assert_eq!(issue["source_row"], 18);
        Ok(())
    }).unwrap();

    let next_backup = reserved.with_file_name("before-second-rename.sqlite3");
    let active = runtime.status().unwrap();
    let lock = lock_publication(&folder).unwrap();
    let other_names = ["Север".into(), "Юг".into(), "Запад".into(), "Восток".into()];
    let job = crate::storage::ManagementJob::new();
    assert!(runtime
        .rename_organizations(
            &lease,
            Some(&active.workspace_token),
            receipt.revision,
            &other_names,
            &next_backup,
            &job
        )
        .is_err());
    assert!(runtime.status().unwrap().pending);
    let refused_backup = reserved.with_file_name("refused-pending.sqlite3");
    let pending = runtime.status().unwrap();
    assert!(runtime
        .rename_organizations(
            &lease,
            Some(&pending.workspace_token),
            receipt.revision,
            &other_names,
            &refused_backup,
            &job
        )
        .unwrap_err()
        .contains("Публикация не подтверждена"));
    assert!(!refused_backup.exists());
    assert_eq!(read_head(&folder).unwrap(), Some(published));
    assert_eq!(fs::read(&reserved).unwrap(), backup_bytes);
    drop(lock);
    runtime
        .discard_pending(Some(&pending.workspace_token))
        .unwrap();
}
