use super::*;

#[test]
fn move_group_in_active_parts_changes_only_parent_and_derived_groups() {
    use crate::storage::{shared_runtime::ReportIndependentEdit::*, DailySummaryRequest};

    let (root, folder, writer, workspace) = daily_analysis_fixture();
    let token = Some(workspace.workspace_token.as_str());
    prepare_management_settings(&writer, &workspace);
    let revision = || {
        writer
            .execute(token, Access::Read, |store| store.revision())
            .unwrap()
    };
    let handle = |id: &str| {
        writer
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
    writer
        .edit_report_independent_settings(
            token,
            revision(),
            CreateEmptyGroup {
                id: "parent".into(),
                name: "Новый родитель".into(),
            },
        )
        .unwrap();
    let group = handle("g");
    let previous_revision = revision();
    writer
        .edit_report_independent_settings(
            token,
            previous_revision,
            CreateGroupUnder {
                id: "child".into(),
                name: "Вложенная группа".into(),
                parent: Some(group),
            },
        )
        .unwrap();
    let (parent, child) = (handle("parent"), handle("child"));
    let current_revision = revision();
    let initial = read_head(&folder).unwrap().unwrap();
    let reader = Runtime::new(root.path().join("group-move-reader")).unwrap();
    let reader_before = connect_runtime(&reader, &folder);
    assert_eq!(reader_before.generation, Some(initial.number));

    let snapshot = |runtime: &Runtime, status: &WorkspaceStatus, moved: bool| {
        let token = Some(status.workspace_token.as_str());
        runtime
            .execute(token, Access::CachedIndex, |store| {
                let revision = store.revision()?;
                let job = crate::storage::ManagementJob::new();
                store.index_unified_startup_page(revision, "day".into(), None, 20, &job)?;
                store.analysis_index_settings(revision)
            })
            .unwrap();
        runtime
            .execute(token, Access::Read, |store| {
                let revision = store.revision()?;
                let conn = store.connect()?;
                let source = |slot| {
                    conn.query_row(
                        "SELECT id FROM report_data_sources WHERE slot=?1",
                        [slot],
                        |row| row.get::<_, String>(0),
                    )
                    .map_err(err)
                };
                for (source_id, amount) in [
                    (None, 190.),
                    (Some(source(1)?), 130.),
                    (Some(source(2)?), 60.),
                ] {
                    let request: DailySummaryRequest = serde_json::from_value(json!({
                    "revision":revision,"data":{"source_id":source_id},"organizations":["Север"],
                    "base":{"from":DAY,"to":DAY},"current":{"from":DAY,"to":DAY}
                })).unwrap();
                    let summary = store.analysis_daily_summary(&request, &[], &[], None)?;
                    assert_eq!(summary.base.total.amount, Some(amount));
                    let grouped = store.analysis_daily_summary(
                        &request,
                        &["Новый родитель".into()],
                        &[],
                        None,
                    )?;
                    assert_eq!(
                        grouped.base.available_total.amount,
                        Some(if moved { amount } else { 0. })
                    );
                }
                Ok((
                    store.load()?["settings"].clone(),
                    stored_parts_and_reports(&conn)?,
                ))
            })
            .unwrap()
    };
    let (mut expected_settings, parts) = snapshot(&reader, &reader_before, false);
    let move_to = |rev, parent| {
        writer.edit_report_independent_settings(
            token,
            rev,
            MoveGroup {
                group,
                parent: Some(parent),
            },
        )
    };
    assert!(move_to(previous_revision, parent).is_err());
    assert_eq!(revision(), current_revision);
    assert_eq!(read_head(&folder).unwrap(), Some(initial));
    assert!(!writer.status().unwrap().pending);

    let moved = move_to(current_revision, parent).unwrap();
    let latest = read_head(&folder).unwrap().unwrap();
    assert_eq!(
        (latest.format, latest.number),
        (Format::Parts, initial.number + 1)
    );
    assert_eq!(
        move_to(current_revision, parent).unwrap_err(),
        "Stale storage revision; refresh the selection."
    );
    assert!(move_to(moved.revision, child).unwrap_err().contains("цикл"));
    assert_eq!(revision(), moved.revision);
    assert!(!writer.status().unwrap().pending);
    let received = reader.sync().unwrap();
    assert_eq!(received.generation, Some(latest.number));
    expected_settings["workGroupTreeParents"]
        .as_array_mut()
        .unwrap()
        .push(json!({"child":"g","parent":"parent"}));
    assert_eq!(
        snapshot(&reader, &received, true),
        (expected_settings, parts)
    );

    let blocked = writer.execute::<()>(token, Access::Write, |_| panic!("generic writer admitted"));
    assert!(blocked.unwrap_err().contains("только для чтения"));
    assert_eq!(read_head(&folder).unwrap(), Some(latest));
}

#[test]
fn report_independent_edits_publish_without_touching_parts_or_reports() {
    use crate::storage::{shared_runtime::ReportIndependentEdit::*, DailySummaryRequest};

    fn read_data(
        runtime: &Runtime,
        token: &str,
    ) -> (Vec<Vec<rusqlite::types::Value>>, Vec<String>) {
        runtime
            .execute(Some(token), Access::Read, |store| {
                let conn = store.connect()?;
                let stored = stored_parts_and_reports(&conn)?;
                let revision = store.revision()?;
                let source_ids = runtime_source_ids(&conn)?;
                let group_name: String = conn
                    .query_row("SELECT name FROM management_groups WHERE id='g'", [], |r| {
                        r.get(0)
                    })
                    .map_err(err)?;
                let mut measures = Vec::new();
                for (source_id, amount, present) in [
                    (None, 190., true),
                    (Some(source_ids[0].clone()), 130., true),
                    (Some(source_ids[1].clone()), 60., false),
                ] {
                    let request: DailySummaryRequest = serde_json::from_value(json!({
                    "revision":revision,"data":{"source_id":source_id},"organizations":["Север"],
                    "base":{"from":DAY,"to":DAY},"current":{"from":"2024-01-22","to":"2024-01-22"}
                })).unwrap();
                    let result = store.analysis_daily_summary(&request, &[], &[], None)?;
                    assert_eq!(result.base.total.amount, Some(amount));
                    let group = store.analysis_daily_summary(
                        &request,
                        std::slice::from_ref(&group_name),
                        &[],
                        None,
                    )?;
                    assert_eq!(group.base.total.amount, Some(amount));
                    assert_eq!(result.current.available_reports, i64::from(present));
                    assert_eq!(result.current.total.amount, None);
                    if present {
                        assert_eq!(result.current.available_total.amount, Some(20.));
                        assert_eq!(
                            result.current.available_total.partial_average_quantity,
                            Some(2.)
                        );
                    } else {
                        assert_eq!(result.current.available_total.amount, None);
                    }
                    measures.push(serde_json::to_string(&(result.base, result.current)).unwrap());
                }
                Ok((stored, measures))
            })
            .unwrap()
    }

    fn runtime_source_ids(conn: &Connection) -> Result<Vec<String>, String> {
        let mut stmt = conn
            .prepare("SELECT id FROM report_data_sources ORDER BY slot")
            .map_err(err)?;
        let rows = stmt.query_map([], |r| r.get(0)).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }

    let (root, folder, runtime, workspace) = daily_analysis_fixture();
    prepare_management_settings(&runtime, &workspace);
    let token = workspace.workspace_token.as_str();
    let before = read_data(&runtime, token);
    let initial = read_head(&folder).unwrap().unwrap();
    let blocker = runtime.execute::<()>(Some(token), Access::Write, |_| {
        panic!("generic writer admitted")
    });
    assert!(blocker.unwrap_err().contains("только для чтения"));
    let revision = || {
        runtime
            .execute(Some(token), Access::Read, |s| s.revision())
            .unwrap()
    };
    assert!(runtime
        .edit_report_independent_settings(
            Some(token),
            revision() - 1,
            CreateEmptyGroup {
                id: "stale".into(),
                name: "Устаревшая группа".into(),
            }
        )
        .is_err());
    assert!(runtime
        .edit_report_independent_settings(
            Some(token),
            revision(),
            CreateEmptyGroup {
                id: "invalid".into(),
                name: " ".into(),
            }
        )
        .is_err());
    assert_eq!(read_head(&folder).unwrap(), Some(initial));

    runtime
        .edit_report_independent_settings(
            Some(token),
            revision(),
            CreateEmptyGroup {
                id: "new-group".into(),
                name: "Новая группа".into(),
            },
        )
        .unwrap();
    let group = runtime
        .execute(Some(token), Access::Read, |store| {
            store
                .connect()?
                .query_row(
                    "SELECT handle FROM management_groups WHERE id='new-group'",
                    [],
                    |r| r.get(0),
                )
                .map_err(err)
        })
        .unwrap();
    runtime
        .edit_report_independent_settings(
            Some(token),
            revision(),
            CreateGroupUnder {
                id: "child".into(),
                name: "Подгруппа".into(),
                parent: Some(group),
            },
        )
        .unwrap();
    let existing_group = runtime
        .execute(Some(token), Access::Read, |store| {
            store
                .connect()?
                .query_row(
                    "SELECT handle FROM management_groups WHERE id='g'",
                    [],
                    |r| r.get(0),
                )
                .map_err(err)
        })
        .unwrap();
    runtime
        .edit_report_independent_settings(
            Some(token),
            revision(),
            RenameGroup {
                handle: existing_group,
                name: "Новое имя".into(),
            },
        )
        .unwrap();
    runtime
        .edit_report_independent_settings(
            Some(token),
            revision(),
            AddCatalogEntry {
                work: "Ручная услуга".into(),
                organization: Some("Север".into()),
            },
        )
        .unwrap();

    let workbook = root.path().join("add-catalog.xlsx");
    {
        use std::io::Write;
        use zip::{write::SimpleFileOptions, ZipWriter};
        let mut zip = ZipWriter::new(File::create(&workbook).unwrap());
        for (path, xml) in [
            (
                "xl/workbook.xml",
                r#"<workbook xmlns:r="r"><sheets><sheet name="Каталог" r:id="r1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="r1" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet><sheetData>
              <row r="1"><c r="A1" t="inlineStr"><is><t>Подразделение</t></is></c><c r="B1" t="inlineStr"><is><t>Услуга</t></is></c></row>
              <row r="2"><c r="A2" t="inlineStr"><is><t>Север</t></is></c><c r="B2" t="inlineStr"><is><t>Услуга из Excel</t></is></c></row>
              </sheetData></worksheet>"#,
            ),
        ] {
            zip.start_file(path, SimpleFileOptions::default()).unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }
    let hash = runtime
        .execute(Some(token), Access::Read, |store| {
            store
                .unified_catalog_preview(store.revision()?, &workbook)
                .map(|preview| preview.hash)
        })
        .unwrap();
    let saved = read_head(&folder).unwrap().unwrap();
    assert!(runtime
        .add_catalog_from_workbook(Some(token), revision(), &workbook, &hash, false)
        .is_err());
    assert!(runtime
        .add_catalog_from_workbook(Some(token), revision(), &workbook, "changed", true)
        .is_err());
    assert_eq!(read_head(&folder).unwrap(), Some(saved));
    assert_eq!(
        runtime
            .add_catalog_from_workbook(Some(token), revision(), &workbook, &hash, true)
            .unwrap()
            .added,
        1
    );

    let latest = read_head(&folder).unwrap().unwrap();
    assert_eq!(
        (latest.format, latest.number),
        (Format::Parts, initial.number + 5)
    );
    assert!(snapshot_header(
        &mut open_regular(&path(&folder, latest.number)).unwrap(),
        latest.number
    )
    .is_err());
    runtime
        .execute(Some(token), Access::CachedIndex, |store| {
            store.analysis_index_settings(store.revision()?)
        })
        .unwrap();
    assert_eq!(read_data(&runtime, token), before);

    let peer = Runtime::new(root.path().join("settings-peer")).unwrap();
    let peer_state = connect_runtime(&peer, &folder);
    peer.execute(Some(&peer_state.workspace_token), Access::Read, |store| {
        let settings = &store.load()?["settings"];
        let groups = settings["groups"].as_array().unwrap();
        assert!(groups.iter().any(|g| g["id"] == "new-group"));
        assert!(groups.iter().any(|g| g["id"] == "child"));
        let renamed = groups.iter().find(|g| g["id"] == "g").unwrap();
        assert_eq!(renamed["name"], "Новое имя");
        assert_eq!(renamed["works"], json!(["Работа", "Объём"]));
        let catalog = settings["catalog"].as_array().unwrap();
        for work in ["Ручная услуга", "Услуга из Excel"] {
            assert!(catalog.iter().any(|entry| entry["work"] == work));
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn report_independent_pending_preserves_the_winning_generation() {
    use crate::storage::shared_runtime::ReportIndependentEdit::AddCatalogEntry;
    let (root, folder, writer, workspace) = daily_analysis_fixture();
    let profile = root.path().join("settings-loser");
    let loser = Runtime::new(profile.clone()).unwrap();
    let other = connect_runtime(&loser, &folder);
    prepare_management_settings(&writer, &workspace);
    prepare_management_settings(&loser, &other);
    let before = read_head(&folder).unwrap().unwrap();
    let lock = lock_publication(&folder).unwrap();
    for (client, status, work) in [
        (&writer, &workspace, "Выигравшая услуга"),
        (&loser, &other, "Конфликтующая услуга"),
    ] {
        let token = Some(status.workspace_token.as_str());
        let revision = client
            .execute_cached_read(token, None, |store| Ok(store.revision()?))
            .unwrap();
        let error = client
            .edit_report_independent_settings(
                token,
                revision,
                AddCatalogEntry {
                    work: work.into(),
                    organization: None,
                },
            )
            .unwrap_err();
        assert!(error.contains("пока не подтверждены"), "{error}");
        assert!(client.status().unwrap().pending);
    }
    assert_eq!(read_head(&folder).unwrap(), Some(before));
    drop(lock);
    assert!(writer.sync().unwrap().available);
    let winner = read_head(&folder).unwrap().unwrap();
    assert_eq!(winner.number, before.number + 1);
    drop(loser);
    let loser = Runtime::new(profile.clone()).unwrap();
    let conflict = loser.sync().unwrap();
    assert!(!conflict.available && conflict.pending);
    assert!(runtime_pending(&profile).join("working.sqlite3").exists());
    assert_eq!(read_head(&folder).unwrap(), Some(winner));
}

#[test]
fn shared_metric_and_catalog_edits_publish_only_reviewed_metadata() {
    use crate::storage::{shared_runtime::ReportIndependentEdit::*, MetricImport};

    let (root, folder, writer, workspace) = daily_analysis_fixture();
    let token = Some(workspace.workspace_token.as_str());
    let revision = || {
        writer
            .execute(token, Access::Read, |store| store.revision())
            .unwrap()
    };
    prepare_management_settings(&writer, &workspace);
    for work in ["Контрольная услуга", "Другая услуга"] {
        writer
            .edit_report_independent_settings(
                token,
                revision(),
                AddCatalogEntry {
                    work: work.into(),
                    organization: Some("Север".into()),
                },
            )
            .unwrap();
    }

    let (before, mut settings, handle) = writer
        .execute(token, Access::Read, |store| {
            let conn = store.connect()?;
            let handle: i64 = conn
                .query_row(
                    "SELECT handle FROM management_catalog WHERE work='Контрольная услуга'",
                    [],
                    |row| row.get(0),
                )
                .map_err(err)?;
            Ok((
                stored_parts_and_reports(&conn)?,
                store.load()?["settings"].clone(),
                handle,
            ))
        })
        .unwrap();
    let entry = settings["catalog"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["work"] == "Контрольная услуга")
        .unwrap();
    entry["work"] = json!("Уточнённая услуга");
    entry["organization"] = json!("Запад");

    let initial = read_head(&folder).unwrap().unwrap();
    let edit = |handle| UpdateCatalogEntry {
        handle,
        work: "Уточнённая услуга".into(),
        organization: Some("Запад".into()),
    };
    assert!(writer
        .edit_report_independent_settings(token, revision() - 1, edit(handle))
        .is_err());
    assert!(writer
        .edit_report_independent_settings(token, revision(), edit(i64::MAX))
        .is_err());
    assert!(writer
        .execute::<()>(token, Access::Write, |_| panic!("generic write admitted"))
        .unwrap_err()
        .contains("только для чтения"));

    let source = metric_json(root.path(), "reviewed", 2.);
    let json = MetricImport::Json {
        source: source.to_str().unwrap(),
    };
    let workbook = root.path().join("work-hours.xlsx");
    crate::storage::metric_xlsx::tests::book(&workbook, "Часы", "8", false);
    let xlsx = |day| MetricImport::Xlsx {
        source: workbook.to_str().unwrap(),
        profile: "labor_simple",
        start: day,
        end: day,
    };
    let json_review = writer.preview_metric_import(token, json).unwrap();
    assert_eq!(json_review.values["hours"], Some(2.));
    assert_eq!(read_head(&folder).unwrap(), Some(initial));
    writer
        .edit_report_independent_settings(token, revision(), edit(handle))
        .unwrap();
    let edited = read_head(&folder).unwrap().unwrap();
    assert_eq!(
        (edited.format, edited.number),
        (Format::Parts, initial.number + 1)
    );
    assert!(writer
        .apply_metric_import(token, json, &json_review.review_token)
        .unwrap_err()
        .contains("preview again"));

    let observer_profile = root.path().join("metric-observer");
    let observer = Runtime::new(observer_profile.clone()).unwrap();
    let observer_workspace = connect_runtime(&observer, &folder);
    let observer_token = Some(observer_workspace.workspace_token.as_str());
    let json_review = writer.preview_metric_import(token, json).unwrap();
    assert!(observer
        .apply_metric_import(observer_token, json, &json_review.review_token)
        .unwrap_err()
        .contains("preview again"));
    metric_json(root.path(), "reviewed", 5.);
    assert!(writer
        .apply_metric_import(token, json, &json_review.review_token)
        .unwrap_err()
        .contains("preview again"));
    metric_json(root.path(), "reviewed", 2.);
    assert_eq!(read_head(&folder).unwrap(), Some(edited));

    let xlsx_review = writer
        .preview_metric_import(token, xlsx("2026-11-19"))
        .unwrap();
    assert_eq!(xlsx_review.values["hours"], Some(12.));
    assert_eq!(
        writer
            .apply_metric_import(token, json, &json_review.review_token)
            .unwrap()
            .row_count,
        1
    );
    let added_json = read_head(&folder).unwrap().unwrap();
    assert_eq!(added_json.number, edited.number + 1);
    assert!(writer
        .apply_metric_import(token, xlsx("2026-11-19"), &xlsx_review.review_token)
        .unwrap_err()
        .contains("preview again"));
    let xlsx_review = writer
        .preview_metric_import(token, xlsx("2026-11-19"))
        .unwrap();
    assert!(writer
        .apply_metric_import(token, xlsx("2026-11-20"), &xlsx_review.review_token)
        .unwrap_err()
        .contains("preview again"));
    assert_eq!(read_head(&folder).unwrap(), Some(added_json));
    assert_eq!(
        writer
            .apply_metric_import(token, xlsx("2026-11-19"), &xlsx_review.review_token)
            .unwrap()
            .row_count,
        2
    );
    let final_head = read_head(&folder).unwrap().unwrap();
    assert_eq!(
        (final_head.format, final_head.number),
        (Format::Parts, added_json.number + 1)
    );
    assert!(writer
        .preview_metric_import(token, json)
        .unwrap_err()
        .contains("Report ID already exists"));
    let mut duplicate: serde_json::Value =
        serde_json::from_slice(&fs::read(&source).unwrap()).unwrap();
    duplicate["id"] = json!("different-id");
    fs::write(&source, duplicate.to_string()).unwrap();
    assert!(writer
        .preview_metric_import(token, json)
        .unwrap_err()
        .contains("Overlapping period"));
    assert!(writer
        .apply_metric_import(token, xlsx("2026-11-19"), &xlsx_review.review_token)
        .is_err());
    assert_eq!(read_head(&folder).unwrap(), Some(final_head));

    // Reopen the observer's profile and compare both real checkouts.
    drop(observer);
    let observer = Runtime::new(observer_profile).unwrap();
    let observer_workspace = observer.sync().unwrap();
    assert_eq!(observer_workspace.generation, Some(final_head.number));
    for (client, state) in [(&writer, &workspace), (&observer, &observer_workspace)] {
        assert_composed(client, state, 2, 190.);
        client
            .execute(Some(&state.workspace_token), Access::Read, |store| {
                assert_eq!(stored_parts_and_reports(&store.connect()?)?, before);
                assert_eq!(store.load()?["settings"], settings);
                let metrics = store.metric_summary("labor", "2026-11-18", "2026-11-19")?;
                assert_eq!((metrics.report_count, metrics.row_count), (2, 3));
                assert_eq!(metrics.values["hours"], Some(14.));
                assert_eq!(metrics.values["units"], Some(22.));
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn shared_metric_pending_cannot_replace_a_winning_generation() {
    use crate::storage::MetricImport;

    let (root, folder, writer, workspace) = daily_analysis_fixture();
    let other_profile = root.path().join("metric-loser");
    let loser = Runtime::new(other_profile.clone()).unwrap();
    let other = connect_runtime(&loser, &folder);
    let before = read_head(&folder).unwrap().unwrap();
    let lock = lock_publication(&folder).unwrap();
    for (client, state, id) in [(&writer, &workspace, "winning"), (&loser, &other, "losing")] {
        let token = Some(state.workspace_token.as_str());
        let file = metric_json(root.path(), id, 2.);
        let input = MetricImport::Json {
            source: file.to_str().unwrap(),
        };
        let review = client.preview_metric_import(token, input).unwrap();
        assert!(client
            .apply_metric_import(token, input, &review.review_token)
            .unwrap_err()
            .contains("пока не подтверждены"));
        assert!(client.status().unwrap().pending);
    }
    assert_eq!(read_head(&folder).unwrap(), Some(before));
    drop(lock);
    assert!(writer.sync().unwrap().available);
    let winner = read_head(&folder).unwrap().unwrap();
    assert_eq!(winner.number, before.number + 1);

    drop(loser);
    let loser = Runtime::new(other_profile.clone()).unwrap();
    let conflict = loser.sync().unwrap();
    assert!(!conflict.available && conflict.pending);
    assert!(runtime_pending(&other_profile)
        .join("working.sqlite3")
        .exists());
    let refreshed = loser
        .discard_pending(Some(&conflict.workspace_token))
        .unwrap();
    assert!(refreshed.available && !refreshed.pending);
    loser
        .execute(Some(&refreshed.workspace_token), Access::Read, |store| {
            let conn = store.connect()?;
            let id: String = conn
                .query_row("SELECT id FROM metric_report_docs", [], |row| row.get(0))
                .map_err(err)?;
            assert_eq!(id, "winning");
            let metrics = store.metric_summary("labor", "2026-11-18", "2026-11-18")?;
            assert_eq!((metrics.report_count, metrics.row_count), (1, 1));
            Ok(())
        })
        .unwrap();
    assert_composed(&loser, &refreshed, 2, 190.);
    assert_eq!(read_head(&folder).unwrap(), Some(winner));
}

#[test]
fn shared_metric_route_keeps_legacy_preview_and_apply() {
    use crate::storage::MetricImport;

    let (root, folder, head) = fixture();
    let writer = Runtime::new(root.path().join("legacy-metrics")).unwrap();
    let personal = writer.status().unwrap();
    let file = metric_json(root.path(), "legacy", 2.);
    let input = MetricImport::Json {
        source: file.to_str().unwrap(),
    };
    let personal_token = Some(personal.workspace_token.as_str());
    let review = writer.preview_metric_import(personal_token, input).unwrap();
    writer
        .apply_metric_import(personal_token, input, &review.review_token)
        .unwrap();
    assert_eq!(read_head(&folder).unwrap(), Some(head));

    let shared = connect_runtime(&writer, &folder);
    let shared_token = Some(shared.workspace_token.as_str());
    let review = writer.preview_metric_import(shared_token, input).unwrap();
    writer
        .apply_metric_import(shared_token, input, &review.review_token)
        .unwrap();
    let visible = read_head(&folder).unwrap().unwrap();
    assert_eq!(
        (visible.format, visible.number),
        (Format::Legacy, head.number + 1)
    );
}

#[test]
fn report_independent_edit_also_works_in_both_legacy_modes() {
    use crate::storage::shared_runtime::ReportIndependentEdit::CreateEmptyGroup;
    let (root, folder, head) = fixture();
    let runtime = Runtime::new(root.path().join("legacy-settings")).unwrap();
    let edit = || CreateEmptyGroup {
        id: "new".into(),
        name: "Новая группа".into(),
    };
    let personal = runtime.status().unwrap();
    prepare_management_settings(&runtime, &personal);
    let token = Some(personal.workspace_token.as_str());
    let revision = runtime
        .execute(token, Access::Read, |store| store.revision())
        .unwrap();
    runtime
        .edit_report_independent_settings(token, revision, edit())
        .unwrap();
    assert_eq!(read_head(&folder).unwrap(), Some(head));

    let shared = connect_runtime(&runtime, &folder);
    prepare_management_settings(&runtime, &shared);
    let token = Some(shared.workspace_token.as_str());
    let revision = runtime
        .execute(token, Access::Read, |store| store.revision())
        .unwrap();
    runtime
        .edit_report_independent_settings(token, revision, edit())
        .unwrap();
    let latest = read_head(&folder).unwrap().unwrap();
    assert_eq!(
        (latest.format, latest.number),
        (Format::Legacy, head.number + 1)
    );
}
