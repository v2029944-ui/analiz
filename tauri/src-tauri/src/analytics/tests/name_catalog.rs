use super::*;

fn catalog_stats(store: &Storage) -> Value {
    json!(store.analysis_cache_diagnostics())["catalog"].clone()
}

fn reports(first: &str, second: &str) -> Value {
    json!({
        "reports": [
            {"id":"one","type":"day","start":"2024-01-01","end":"2024-01-01","rows":[
                {"organization":"A","work":first,"count":1,"amount":1}]},
            {"id":"two","type":"day","start":"2024-01-02","end":"2024-01-02","rows":[
                {"organization":"A","work":second,"count":2,"amount":null}]}
        ],
        "settings":{"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}
    })
}

#[test]
fn picker_reuses_names_across_search_and_pages_and_refreshes_after_indexing_or_writes() {
    let root = tempfile::tempdir().unwrap();
    let store = Storage::new(root.path().to_owned()).unwrap();
    store.save(reports("Первый", "Второй")).unwrap();
    let revision = store.revision().unwrap();
    store.analysis_index_settings(revision).unwrap();
    // Model a checkout whose second report has not had its rows indexed yet.
    store
        .connect()
        .unwrap()
        .execute("DELETE FROM report_rows WHERE report_id='two'", [])
        .unwrap();

    let metadata = store.unified_name_options(revision, "", None, 1).unwrap();
    assert_eq!(metadata.total_rows, 1);
    assert!(store
        .unified_work_picker_at_page(revision, "", None, 0, 50)
        .unwrap()
        .rows
        .is_empty());
    let peer = Storage::new(root.path().to_owned()).unwrap();
    assert_eq!(catalog_stats(&peer)["misses"], 1);
    assert_eq!(
        peer.unified_work_picker_at_page(revision, "ПЕРВ", None, 0, 1)
            .unwrap()
            .rows[0]
            .name,
        "Первый"
    );
    assert_eq!(
        store
            .unified_work_picker_at_page(revision, "новый", None, 0, 50)
            .unwrap()
            .total_rows,
        0
    );
    assert_eq!(catalog_stats(&store)["hits"], 3);
    assert_eq!(catalog_stats(&store)["misses"], 1);

    // Publishing the raw index changes the catalog without incrementing the
    // logical revision. Use a second SQLite handle to catch stale caches.
    peer.analysis_index_report("two", revision).unwrap();
    assert_eq!(peer.revision().unwrap(), revision);
    let first = store
        .unified_work_picker_at_page(revision, "й", None, 0, 1)
        .unwrap();
    assert_eq!(first.total_rows, 2);
    assert_eq!(first.rows[0].name, "Второй");
    assert_eq!(catalog_stats(&store)["misses"], 2);
    assert_eq!(catalog_stats(&store)["evictions"], 1);
    assert_eq!(
        store
            .unified_work_picker_at_page(revision, "й", None, 1, 1)
            .unwrap()
            .rows[0]
            .name,
        "Первый"
    );
    assert_eq!(catalog_stats(&store)["hits"], 4);

    peer.save(reports("Замена", "Второй")).unwrap();
    let new_revision = peer.revision().unwrap();
    assert!(store
        .unified_work_picker_at_page(revision, "", None, 0, 50)
        .is_err());
    peer.analysis_index_report("one", new_revision).unwrap();
    peer.analysis_index_settings(new_revision).unwrap();
    assert_eq!(
        store
            .unified_work_picker_at_page(new_revision, "Первый", None, 0, 50)
            .unwrap()
            .total_rows,
        0
    );
    assert_eq!(
        store
            .unified_work_picker_at_page(new_revision, "Замена", None, 0, 50)
            .unwrap()
            .rows[0]
            .name,
        "Замена"
    );
}

#[test]
fn flat_picker_shows_groups_first_and_uses_matching_standalone_works_as_a_fallback() {
    let root = tempfile::tempdir().unwrap();
    let store = Storage::new(root.path().to_owned()).unwrap();
    let mut data = reports("Монтаж на площадке", "Наладка");
    data["settings"]["groups"] =
        json!([{"id":"assembly","name":"Монтажные работы","works":["Работа в группе"]}]);
    store.save(data).unwrap();
    let revision = store.revision().unwrap();
    store.analysis_index_settings(revision).unwrap();

    for query in ["", "МОНТАЖ"] {
        let results = store
            .unified_work_picker_at_page(revision, query, None, 0, 50)
            .unwrap();
        assert_eq!(results.total_rows, 1);
        assert_eq!(results.rows[0].key, "group:assembly");
        assert!(results.rows[0].has_children);
    }

    let results = store
        .unified_work_picker_at_page(revision, "площадке", None, 0, 50)
        .unwrap();
    assert_eq!(results.total_rows, 1);
    assert_eq!(results.rows[0].key, "work:Монтаж на площадке");
    let members = store
        .unified_work_picker_at_page(revision, "", Some("group:assembly"), 0, 50)
        .unwrap();
    assert_eq!(members.total_rows, 1);
    assert_eq!(members.rows[0].key, "work:Работа в группе");
}
