use super::*;
use crate::storage::shared_runtime::ReviewedWorkspace;

#[test]
fn personal_ab_group_and_catalog_edits_keep_reports_parts_and_the_legacy_archive() {
    use shared_runtime::{Access, ReportIndependentEdit::*};

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut old_data = payload(100, "Исходное имя");
    old_data["settings"]["groups"] =
        json!([{"id":"group","name":"Исходная группа","works":["Ремонт"]}]);
    old_data["settings"]["catalog"] = json!([{"work":"Исходная услуга","organization":"СМУ16"}]);
    v6_with_compound_day_from(root, old_data.clone());
    let archive = fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(RETAINED_PREFIX)
        })
        .unwrap();
    let archive_bytes = fs::read(&archive).unwrap();
    assert_eq!(inspect(&archive).unwrap().schema, 4);
    let live = root.join(LIVE);
    let (lease, _, runtime) = ordinary_runtime(root);
    prepare_like_frontend(&runtime);
    let token = runtime.status().unwrap().workspace_token;
    let read = |runtime: &shared_runtime::Runtime, token: &str| {
        runtime
            .execute(Some(token), Access::PersonalOnly, |store| {
                let doc = store.load()?;
                let c = store.connect()?;
                type StoredPart = (
                    String,
                    Vec<u8>,
                    Vec<u8>,
                    Option<f64>,
                    Option<f64>,
                    Option<String>,
                );
                let parts: Vec<StoredPart> = c.prepare(
            "SELECT p.source_id,p.file_sha256,p.content_sha256,r.count,r.amount,q.issues
             FROM daily_report_parts p JOIN daily_report_part_rows r USING(day,source_id)
             LEFT JOIN daily_report_part_quality q USING(day,source_id)
             ORDER BY p.source_id,r.row_no"
        ).map_err(err)?.query_map([], |row|
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?))
        ).map_err(err)?.collect::<Result<_, _>>().map_err(err)?;
                Ok((doc["settings"].clone(), doc["reports"].clone(), parts))
            })
            .unwrap()
    };
    let (mut expected, reports, parts) = read(&runtime, &token);
    assert_eq!(expected["orgNames"], old_data["settings"]["orgNames"]);
    assert_eq!(reports.as_array().unwrap().len(), 2);
    assert!(reports
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == "day" && r["rows"][0]["amount"].as_f64() == Some(100.)));
    assert!(reports
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["amount"].as_f64() == Some(190.)));
    assert_eq!(parts.len(), 2);
    assert!(parts
        .iter()
        .any(|part| part.3 == Some(15.) && part.4 == Some(130.)));
    assert!(parts.iter().any(|part| part.3.is_none()
        && part.4 == Some(60.)
        && part
            .5
            .as_deref()
            .is_some_and(|issues| issues.contains("Количество в B не указано"))));

    let (revision, group, catalog): (i64, i64, i64) = runtime
        .execute(Some(&token), Access::Read, |store| {
            let c = store.connect()?;
            Ok((
                store.revision()?,
                c.query_row(
                    "SELECT handle FROM management_groups WHERE id='group'",
                    [],
                    |r| r.get(0),
                )
                .map_err(err)?,
                c.query_row(
                    "SELECT handle FROM management_catalog WHERE work='Исходная услуга'",
                    [],
                    |r| r.get(0),
                )
                .map_err(err)?,
            ))
        })
        .unwrap();
    let rename = || RenameGroup {
        handle: group,
        name: "Новая группа".into(),
    };
    let edit = |workspace: &str, revision, action| {
        runtime.edit_personal_ab_settings(&lease, workspace, revision, action, |store| {
            if store.root().canonicalize().map_err(err)? != root.canonicalize().map_err(err)? {
                return Err("wrong fixture profile".into());
            }
            Ok(())
        })
    };
    assert!(edit("obsolete", revision, rename()).is_err());
    assert!(edit(&token, revision - 1, rename()).is_err());
    assert!(runtime
        .edit_personal_ab_settings(&lease, &token, revision, rename(), |_| Err(
            "wrong fixture profile".into()
        ))
        .unwrap_err()
        .contains("wrong fixture profile"));
    let other_profile = tempfile::tempdir().unwrap();
    let other_lease = AppRestoreLock::acquire(other_profile.path()).unwrap();
    assert!(runtime
        .edit_personal_ab_settings(&other_lease, &token, revision, rename(), |_| panic!(
            "another profile's lease was accepted"
        ))
        .is_err());
    for access in [Access::Write, Access::ManualPeriodWrite, Access::Local] {
        assert!(runtime
            .execute::<()>(Some(&token), access, |_| panic!("general write opened"))
            .is_err());
    }
    let pending = runtime
        .execute(Some(&token), Access::PersonalOnly, |store| {
            lease.review_smoke_personal_switch(store, "settings-back", true)
        })
        .unwrap();
    lease.confirm_personal_switch(&pending).unwrap();
    assert!(edit(&token, revision, rename())
        .unwrap_err()
        .contains("подтверждённое переключение"));
    assert!(lease.cancel_owned_personal_switch(&pending).unwrap());
    lease
        .install_update(|| {
            assert!(edit(&token, revision, rename())
                .unwrap_err()
                .contains("установки обновления"));
            Ok(())
        })
        .unwrap();
    let writer = Connection::open(&live).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(edit(&token, revision, rename()).is_err());
    writer.execute_batch("ROLLBACK").unwrap();
    drop(writer);
    assert_eq!(
        read(&runtime, &token),
        (expected.clone(), reports.clone(), parts.clone())
    );
    assert_eq!(
        runtime
            .execute(Some(&token), Access::Read, Storage::revision)
            .unwrap(),
        revision
    );

    let renamed = edit(&token, revision, rename()).unwrap();
    let updated = edit(
        &token,
        renamed.revision,
        UpdateCatalogEntry {
            handle: catalog,
            work: "Уточнённая услуга".into(),
            organization: Some("ТРАК".into()),
        },
    )
    .unwrap();
    let added = edit(
        &token,
        updated.revision,
        AddCatalogEntry {
            work: "Новая услуга".into(),
            organization: None,
        },
    )
    .unwrap();
    assert!(
        renamed.revision > revision
            && updated.revision > renamed.revision
            && added.revision > updated.revision
    );
    expected["groups"][0]["name"] = json!("Новая группа");
    expected["catalog"][0] = json!({"work":"Уточнённая услуга","organization":"ТРАК"});
    expected["catalog"]
        .as_array_mut()
        .unwrap()
        .push(json!({"work":"Новая услуга"}));

    let create = || CreateGroupWithMembers {
        id: "new-group".into(),
        name: "Вторая группа".into(),
        works: vec!["Нагрузка".into()],
    };
    let created = edit(&token, added.revision, create()).unwrap();
    assert!(edit(&token, added.revision, create())
        .unwrap_err()
        .contains("Stale storage revision"));
    let handle = |id| {
        runtime
            .execute(Some(&token), Access::Read, |store| {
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
    let other_group = handle("new-group");
    let assign = || AssignWorks {
        works: vec!["Ремонт".into()],
        group: Some(other_group),
    };
    let before = read(&runtime, &token);
    assert!(edit(&token, created.revision, assign())
        .unwrap_err()
        .contains("удалению другой группы"));
    assert!(edit(
        &token,
        created.revision,
        AssignWorks {
            works: vec!["Нагрузка".into()],
            group: None
        }
    )
    .unwrap_err()
    .contains("удалению другой группы"));
    assert_eq!(read(&runtime, &token), before);

    let saved = edit(
        &token,
        created.revision,
        SaveGroupMembers {
            handle: group,
            id: "group".into(),
            name: "Новая группа".into(),
            works: vec![],
        },
    )
    .unwrap();
    let assigned = edit(&token, saved.revision, assign()).unwrap();
    assert!(edit(&token, saved.revision, assign()).is_err());
    let after_assignment = read(&runtime, &token);
    let repeated = edit(&token, assigned.revision, assign()).unwrap();
    assert_eq!(read(&runtime, &token), after_assignment);

    let child = edit(
        &token,
        repeated.revision,
        CreateGroupUnder {
            id: "child".into(),
            name: "Подгруппа".into(),
            parent: Some(other_group),
        },
    )
    .unwrap();
    let child_group = handle("child");
    let before_cycle = read(&runtime, &token);
    assert!(edit(
        &token,
        child.revision,
        MoveGroup {
            group: other_group,
            parent: Some(child_group)
        }
    )
    .is_err());
    assert_eq!(read(&runtime, &token), before_cycle);
    let moved = edit(
        &token,
        child.revision,
        MoveGroup {
            group: child_group,
            parent: Some(group),
        },
    )
    .unwrap();
    expected["groups"][0]["works"] = json!([]);
    expected["groups"].as_array_mut().unwrap().extend([
        json!({"id":"new-group","name":"Вторая группа","works":["Нагрузка","Ремонт"]}),
        json!({"id":"child","name":"Подгруппа","works":[]}),
    ]);
    expected["workGroupTreeParents"] = json!([{"child":"child","parent":"group"}]);
    assert_eq!(prepare_like_frontend(&runtime).0, moved.revision);
    runtime.execute(Some(&token), Access::Read, |store| {
        let query = serde_json::from_value(json!({
            "revision":moved.revision,"data":{},"organizations":["СМУ16"],
            "base":{"from":"2024-01-02","to":"2024-01-02"},"current":{"from":"2024-01-02","to":"2024-01-02"}
        })).unwrap();
        let total = store.analysis_daily_summary(&query, &[], &[], None).map_err(String::from)?.current.available_total;
        assert_eq!((total.amount, total.count), (Some(190.), Some(15.)));
        Ok(())
    }).unwrap();

    drop(runtime);
    drop(lease);
    let (_lease, restored, reopened) = ordinary_runtime(root);
    assert!(restored.is_none());
    let reopened_token = reopened.status().unwrap().workspace_token;
    assert_eq!(read(&reopened, &reopened_token), (expected, reports, parts));
    assert_eq!(fs::read(&archive).unwrap(), archive_bytes);
}

#[test]
fn ordinary_personal_group_removal_and_file_replacement_preserve_report_data() {
    use shared_runtime::{Access, ReportIndependentEdit};

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut original = payload(100, "Исходное имя");
    original["settings"]["groups"] = json!([
        {"id":"flat","name":"Плоская","works":["Исходная работа"]},
        {"id":"root","name":"Корневая","works":["Ремонт"]},
        {"id":"sibling","name":"Соседняя","works":["Соседняя работа"]},
    ]);
    original["settings"]["catalog"] = json!([{"work":"Справочная работа","organization":"СМУ16"}]);
    v6_with_compound_day_from(root, original.clone());
    let (lease, _, runtime) = ordinary_runtime(root);
    prepare_like_frontend(&runtime);
    let workspace = runtime.status().unwrap().workspace_token;
    let token = Some(workspace.as_str());
    let read = |sql: &str| {
        runtime
            .execute(token, Access::Read, |store| {
                store
                    .connect()?
                    .query_row(sql, [], |row| row.get::<_, String>(0))
                    .map_err(err)
            })
            .unwrap()
    };
    let source_facts = || {
        (
        read("SELECT json_group_array(json_array(id,CAST(json AS TEXT))) FROM (SELECT id,json FROM reports ORDER BY id)"),
        read("SELECT json_group_array(json_array(p.source_id,hex(p.file_sha256),hex(p.content_sha256),r.count,r.amount,q.issues))
              FROM daily_report_parts p JOIN daily_report_part_rows r USING(day,source_id)
              LEFT JOIN daily_report_part_quality q USING(day,source_id)"),
    )
    };
    let facts = source_facts();
    let payload = || runtime.execute(token, Access::Read, Storage::load).unwrap();
    let revision = || {
        runtime
            .execute(token, Access::Read, Storage::revision)
            .unwrap()
    };
    let handle = |id| {
        runtime
            .execute(token, Access::Read, |store| {
                store
                    .connect()?
                    .query_row(
                        "SELECT handle FROM management_groups WHERE id=?1",
                        [id],
                        |row| row.get::<_, i64>(0),
                    )
                    .map_err(err)
            })
            .unwrap()
    };

    let flat = handle("flat");
    assert!(runtime
        .delete_personal_workspace_flat_group(&lease, Some("other"), revision(), flat)
        .is_err());
    assert!(runtime
        .delete_personal_workspace_flat_group(&lease, token, revision() - 1, flat)
        .is_err());
    runtime
        .delete_personal_workspace_flat_group(&lease, token, revision(), flat)
        .unwrap();
    let branch = handle("root");
    runtime
        .edit_personal_ab_settings(
            &lease,
            &workspace,
            revision(),
            ReportIndependentEdit::CreateGroupUnder {
                id: "child".into(),
                name: "Подгруппа".into(),
                parent: Some(branch),
            },
            |_| Ok(()),
        )
        .unwrap();
    let edit = |confirmed| GroupTreeEdit::Delete {
        group: branch,
        delete_descendants: false,
        confirmed,
    };
    assert!(runtime
        .delete_workspace_group_tree(&lease, token, revision(), edit(false), None)
        .is_err());
    runtime
        .delete_workspace_group_tree(&lease, token, revision(), edit(true), None)
        .unwrap();
    let sorted_ids =
        || read("SELECT group_concat(id,',') FROM (SELECT id FROM management_groups ORDER BY id)");
    assert_eq!(sorted_ids(), "child,sibling");
    assert_eq!(payload()["settings"]["workGroupTreeParents"], json!([]));
    let child = handle("child");
    let initial = revision();
    assert!(runtime
        .delete_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: initial,
                generation: None
            },
            Some(&[child]),
            2,
            None,
            true
        )
        .is_err());
    assert!(runtime
        .delete_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: initial,
                generation: None
            },
            Some(&[i64::MAX]),
            1,
            None,
            true
        )
        .is_err());
    assert_eq!(revision(), initial);
    runtime
        .delete_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: initial,
                generation: None,
            },
            Some(&[child]),
            1,
            None,
            true,
        )
        .unwrap();
    assert_eq!(sorted_ids(), "sibling");

    let source = root.join("new-groups.json");
    let export = |id: &str| {
        json!({
        "format":"work-groups","version":1,"groups":[{"id":id,"name":"Новая группа","works":["Ремонт"]}]
    }).to_string()
    };
    fs::write(&source, export("replacement")).unwrap();
    let preview = |path: &Path| {
        let expected = revision();
        runtime
            .execute(token, Access::Read, |store| {
                store.unified_groups_preview(expected, path)
            })
            .unwrap()
    };
    let review = preview(&source);
    assert!(review.requires_backup);
    let recovery = root.join("group-import-backups");
    let before_import = payload();
    let pending = runtime
        .execute(token, Access::PersonalOnly, |store| {
            lease.review_smoke_personal_switch(store, "group-recovery", true)
        })
        .unwrap();
    lease.confirm_personal_switch(&pending).unwrap();
    assert!(runtime
        .import_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: revision(),
                generation: None
            },
            &source,
            &review.hash,
            true,
            Some(&recovery)
        )
        .is_err());
    assert!(runtime
        .delete_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: revision(),
                generation: None
            },
            None,
            1,
            None,
            true
        )
        .is_err());
    assert!(!recovery.exists());
    assert!(lease.cancel_owned_personal_switch(&pending).unwrap());

    fs::write(&source, export("changed")).unwrap();
    assert!(runtime
        .import_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: revision(),
                generation: None
            },
            &source,
            &review.hash,
            true,
            Some(&recovery)
        )
        .is_err());
    fs::write(&source, export("replacement")).unwrap();
    assert!(runtime
        .import_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: revision(),
                generation: None
            },
            &source,
            &review.hash,
            false,
            Some(&recovery)
        )
        .is_err());
    fs::write(&recovery, b"blocked destination").unwrap();
    assert!(runtime
        .import_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: revision(),
                generation: None
            },
            &source,
            &review.hash,
            true,
            Some(&recovery)
        )
        .is_err());
    assert_eq!(payload(), before_import);
    assert_eq!(source_facts(), facts);
    fs::remove_file(&recovery).unwrap();

    let conn = Connection::open(root.join(LIVE)).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fixture_failed_group_import BEFORE INSERT ON kv
        WHEN NEW.name='settings' BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
    )
    .unwrap();
    assert!(runtime
        .import_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: revision(),
                generation: None
            },
            &source,
            &review.hash,
            true,
            Some(&recovery)
        )
        .is_err());
    conn.execute_batch("DROP TRIGGER fixture_failed_group_import")
        .unwrap();
    drop(conn);
    assert_eq!(payload(), before_import);
    assert_eq!(fs::read_dir(&recovery).unwrap().count(), 0);

    let (receipt, path) = runtime
        .import_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: revision(),
                generation: None,
            },
            &source,
            &review.hash,
            true,
            Some(&recovery),
        )
        .unwrap();
    let backup = path.unwrap();
    assert_eq!(sorted_ids(), "replacement");
    assert_eq!(source_facts(), facts);
    let restore = preview(&backup);
    assert_eq!(restore.groups, 1);
    assert!(runtime
        .import_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: receipt.revision - 1,
                generation: None
            },
            &backup,
            &restore.hash,
            true,
            None
        )
        .is_err());
    runtime
        .import_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision: receipt.revision,
                generation: None,
            },
            &backup,
            &restore.hash,
            true,
            None,
        )
        .unwrap();
    assert_eq!(
        payload()["settings"]["groups"],
        before_import["settings"]["groups"]
    );
    assert_eq!(
        payload()["settings"]["catalog"],
        original["settings"]["catalog"]
    );
    assert_eq!(source_facts(), facts);
    assert!(backup.is_file());
}

#[test]
fn ordinary_personal_group_import_refuses_a_recovery_copy_that_cannot_restore_exact_groups() {
    use shared_runtime::Access;

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut original = payload(100, "Исходное имя");
    original["settings"]["groups"] = json!([{
        "id":"legacy","name":" Старое имя ","works":["Ремонт"]
    }]);
    v6_with_compound_day_from(root, original);
    let (lease, _, runtime) = ordinary_runtime(root);
    let (revision, _) = prepare_like_frontend(&runtime);
    let workspace = runtime.status().unwrap().workspace_token;
    let token = Some(workspace.as_str());
    let source = root.join("replacement.json");
    fs::write(&source, r#"{"format":"work-groups","version":1,"groups":[{"id":"new","name":"Новая","works":["Ремонт"]}]}"#).unwrap();
    let reviewed = runtime
        .execute(token, Access::Read, |store| {
            store.unified_groups_preview(revision, &source)
        })
        .unwrap();
    assert!(reviewed.requires_backup);
    let before = protected_rows(&root.join(LIVE));
    let recovery = root.join("recovery");
    let denied = runtime
        .import_workspace_groups_reviewed(
            &lease,
            ReviewedWorkspace {
                workspace: token,
                revision,
                generation: None,
            },
            &source,
            &reviewed.hash,
            true,
            Some(&recovery),
        )
        .unwrap_err();
    assert!(
        denied.contains("нельзя точно восстановить из JSON"),
        "{denied}"
    );
    assert_eq!(protected_rows(&root.join(LIVE)), before);
    assert_eq!(fs::read_dir(&recovery).unwrap().count(), 0);
}
