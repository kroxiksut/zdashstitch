// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use crate::drafts::publication::history_pagination_tests::{
    corrupt_history_tail, write_history_entry,
};
use zdashstitch_application::offline_pages::OfflinePageStore;
use zdashstitch_core::formats::{CatalogReference, ProjectRoot, build_typed_package_bytes};

#[tokio::test]
async fn portable_history_http_reopens_and_pages_equal_timestamps_by_draft() {
    use std::{
        fs,
        path::Path,
        time::{SystemTime, UNIX_EPOCH},
    };
    use zdashstitch_core::formats::load_typed_project_file;

    let mut app = App::start(default_script()).await;
    let store = OfflinePageStore::new(app.storage.path().to_path_buf());
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap_or_else(|| panic!("workspace root"));
    let clock = root.join("examples/clock-page-v2.yaml");
    let bundle = load_typed_project_file(&clock).unwrap_or_else(|error| panic!("page: {error}"));
    let page = store
        .save_imported(bundle)
        .unwrap_or_else(|error| panic!("page draft: {error}"));
    let create = async |name| {
        let (status, draft) = app
            .call(
                "POST",
                "/api/library/offline-dashboards",
                Some(json!({"name":name,"page_ids":[page.local_id]})),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{draft}");
        draft["local_id"].as_str().unwrap_or_default().to_owned()
    };
    let first = create("First synthetic dashboard").await;
    let second = create("Second synthetic dashboard").await;
    assert_ne!(first, second);

    let path = format!("/api/drafts/{first}/deployments");
    let other = format!("/api/drafts/{second}/deployments");
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let at = u64::try_from(at).unwrap_or_default();
    let journal = app.storage.path().join("journal");
    assert!(fs::create_dir(&journal).is_ok());
    let expected: Vec<_> = (0..153)
        .map(|index| write_history_entry(&journal, index, &first, at))
        .rev()
        .collect();
    let other_id = write_history_entry(&journal, 999, &second, at);

    app.reopen().await;
    assert_eq!(
        app.call("GET", "/api/publication/journal", None).await.0,
        StatusCode::OK
    );
    let ids = |body: &Value| -> Vec<String> {
        body["history"]["items"]
            .as_array()
            .unwrap_or_else(|| panic!("history: {body}"))
            .iter()
            .map(|item| item["operation_id"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    let (status, initial) = app.call("GET", &path, None).await;
    assert_eq!(status, StatusCode::OK, "{initial}");
    assert_eq!(ids(&initial), expected[..50]);
    assert_eq!(initial["history"]["damaged"], false);
    for item in initial["history"]["items"].as_array().into_iter().flatten() {
        assert_rfc3339_utc(&item["confirmed_at"]);
        assert_eq!(
            item["confirmed_at"],
            initial["history"]["items"][0]["confirmed_at"]
        );
    }
    let (status, other_initial) = app.call("GET", &other, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&other_initial), [other_id.as_str()]);
    corrupt_history_tail(&journal, &other_id);

    let cursor = initial["history"]["next_cursor"]
        .as_str()
        .unwrap_or_default();
    let (status, page) = app
        .call("GET", &format!("{path}?limit=100&cursor={cursor}"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&page), expected[50..150]);
    assert_eq!(page["history"]["damaged"], false);
    let second_cursor = page["history"]["next_cursor"].as_str().unwrap_or_default();
    let (status, final_page) = app
        .call(
            "GET",
            &format!("{path}?limit=100&cursor={second_cursor}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&final_page), expected[150..]);
    assert!(final_page["history"]["next_cursor"].is_null());
    let (status, other_damaged) = app.call("GET", &other, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(ids(&other_damaged).is_empty());
    assert_eq!(other_damaged["history"]["damaged"], true);

    assert!(fs::write(journal.join("zds-unknown.jsonl"), "invalid\n").is_ok());
    let (_, unknown) = app.call("GET", &path, None).await;
    assert_eq!(unknown["history"]["damaged"], true);
    for query in ["limit=0", "limit=101", "cursor=bad%3A%2E%2E%2Fbad"] {
        assert_eq!(
            app.call("GET", &format!("{path}?{query}"), None).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    assert!(app.methods().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn portable_dashboard_rotation_is_preserved_by_conversion_and_local_edits() {
    let source = json!({
        "dashboardid":"90110", "name":"Synthetic dashboard", "userid":"3", "private":"1",
        "display_period":"120", "auto_start":"0", "users":[], "userGroups":[],
        "pages":[{"dashboard_pageid":"90331", "name":"Page", "display_period":"0", "widgets":[]}]
    });
    let app = App::start(Script {
        snapshots: VecDeque::from([json!([source])]),
        list: json!({"exact_8_0":true}),
        methods: Vec::new(),
    })
    .await;
    let connection = app.connect().await;
    let (status, workcopy) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/90110/import"),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{workcopy}");
    let workcopy_path = format!(
        "/api/drafts/{}",
        workcopy["local_id"].as_str().unwrap_or_default()
    );
    let before_methods = app.methods();
    let (status, preview) = app
        .call("GET", &format!("{workcopy_path}/portable-preview"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["ready"], true, "{preview}");
    let (status, converted) = app
        .call(
            "POST",
            &format!("{workcopy_path}/make-portable"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{converted}");
    let local_id = converted["local_id"].as_str().unwrap_or_default();
    let local = format!("/api/library/offline-dashboards/{local_id}");
    let (status, loaded) = app
        .call("GET", &format!("/api/drafts/{local_id}"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{loaded}");
    let draft = &loaded["dashboard"];
    let project = &draft["bundle"]["project"];
    let rotation = json!({"auto_start":false, "display_period":120});
    assert_eq!(project["format"], "zdashstitch.project/v4");
    assert_eq!(project["root"]["pages"][0]["display_period"], 0);
    assert_eq!(project["root"]["rotation"], rotation);
    let (status, updated) = app.call("POST", &local, Some(json!({"expected_revision":draft["revision"], "name":"Renamed draft", "page_order":[project["root"]["pages"][0]["id"]], "append_page_ids":[]}))).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["bundle"]["project"]["root"]["rotation"], rotation);
    let changed = json!({"auto_start":true, "display_period":600});
    let (status, updated) = app.call("POST", &local, Some(json!({"expected_revision":updated["revision"], "name":"Renamed draft", "page_order":[project["root"]["pages"][0]["id"]], "append_page_ids":[], "rotation":changed}))).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["bundle"]["project"]["root"]["rotation"], changed);
    assert_eq!(
        app.methods(),
        before_methods,
        "conversion and draft edits are local-only"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(clippy::expect_used)]
async fn portable_page_period_survives_copy_library_and_composition_with_v2() {
    use zdashstitch_application::{
        offline_dashboards::{OfflineDashboardStore, UpdateDashboard},
        offline_pages::{CreatePage, UpdatePage},
        page_library::PageLibrary,
    };
    use zdashstitch_core::formats::{
        TypedProject, TypedProjectFormat, from_yaml_str, read_typed_package_bytes,
    };

    let remote = json!({
        "dashboardid":"90110", "name":"Source", "userid":"3", "private":"1",
        "display_period":"120", "auto_start":"0", "users":[], "userGroups":[],
        "pages":[{"dashboard_pageid":"90331", "name":"Details", "display_period":"60", "widgets":[]}]
    });
    let app = App::start(Script {
        snapshots: VecDeque::from([json!([remote])]),
        list: json!({"exact_8_0":true}),
        methods: Vec::new(),
    })
    .await;
    let connection = app.connect().await;
    let (status, workcopy) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/90110/import"),
            Some(json!({"scope":"page","dashboard_pageid":"90331","name":"Details"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{workcopy}");
    let path = format!(
        "/api/drafts/{}/make-portable",
        workcopy["local_id"].as_str().expect("copy")
    );
    let (status, converted) = app.call("POST", &path, Some(json!({}))).await;
    assert_eq!(status, StatusCode::CREATED, "{converted}");
    let id = converted["local_id"].as_str().expect("page ID");
    let storage = app.storage.path().to_path_buf();
    let pages = OfflinePageStore::new(storage.clone());
    let page = pages.get(id).expect("storage").expect("page");
    let ProjectRoot::Page(root) = &page.bundle.project.root else {
        panic!("page")
    };
    assert_eq!(root.display_period, Some(60));
    assert_eq!(page.bundle.project.format, TypedProjectFormat::V4);
    let yaml = pages.export_yaml(id).expect("YAML").expect("file");
    assert_eq!(
        from_yaml_str::<TypedProject>(std::str::from_utf8(&yaml).expect("utf8")).expect("parse"),
        page.bundle.project
    );
    let zip = pages.export_package(id).expect("ZIP").expect("file");
    assert_eq!(read_typed_package_bytes(&zip).expect("parse"), page.bundle);

    let updated = pages
        .update(
            id,
            UpdatePage {
                expected_revision: page.revision,
                confirmed_widget_removals: Vec::new(),
                page: CreatePage {
                    name: "Renamed Details".into(),
                    display_period: None,
                    evaluation_profile: None,
                    catalogs: Vec::new(),
                    roles: Default::default(),
                    widgets: Vec::new(),
                },
            },
        )
        .expect("edit with legacy request");
    let ProjectRoot::Page(root) = &updated.bundle.project.root else {
        panic!("page")
    };
    assert_eq!(root.display_period, Some(60));

    let library = PageLibrary::new(storage.clone());
    let saved = library.save_draft(id).expect("library");
    let dashboards = OfflineDashboardStore::new(storage);
    let old = dashboards
        .save_imported(
            serde_json::from_value(json!({
                "project":{"format":"zdashstitch.project/v2","project_id":"old","kind":"dashboard",
                    "provenance":{"kind":"local"},"declared_compatibility":{"minimum":"8.0.0"},
                    "catalogs":[],"roles":{},"root":{"id":"old","kind":"global","name":"Old",
                        "pages":[{"id":"old-page","name":"Existing","widgets":[]}]}},
                "catalogs":{}
            }))
            .expect("v2 fixture"),
        )
        .expect("save v2");
    let composed = dashboards
        .update(
            &old.local_id,
            UpdateDashboard {
                expected_revision: old.revision,
                name: "Old with transferred page".into(),
                page_order: vec!["old-page".into()],
                append_page_ids: vec![saved.library_id],
                rotation: None,
            },
        )
        .expect("compose");
    let ProjectRoot::Dashboard(root) = &composed.bundle.project.root else {
        panic!("dashboard")
    };
    assert_eq!(composed.bundle.project.format, TypedProjectFormat::V4);
    assert_eq!(root.rotation, None);
    assert_eq!(root.pages[0].display_period, None);
    assert_eq!(root.pages[1].display_period, Some(60));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn portable_source_addresses_and_host_confirmation_use_saved_revision() {
    let app = App::start(Script {
        list: json!({}),
        ..default_script()
    })
    .await;
    let _connection = app.connect().await;
    let bundle = serde_json::from_value(json!({
        "project":{"format":"zdashstitch.project/v2","project_id":"sample","kind":"dashboard",
            "provenance":{"kind":"local"},"declared_compatibility":{"minimum":"7.4.0"},
            "catalogs":[{"id":"metrics","file":"metrics/metrics.yaml"}],
            "roles":{"hosts":{"cardinality":"many","slots":["first","second"]}},
            "root":{"id":"sample","kind":"global","name":"Sample","pages":[{"id":"page","name":"Page","widgets":[
                {"type":"graph","id":"graph","title":"Two rows","expansion":"series_per_host","series":[
                    {"metric":{"catalog":"metrics","metric":"rate"},"hosts":{"role":"hosts","selection":"all"}}
                ],"layout":{"mode":"fixed","x":0,"y":0,"w":18,"h":4}},
                {"type":"zabbix","id":"item","name":"Item","widget_type":"item","registry_state":"known",
                    "layout":{"mode":"fixed","x":18,"y":0,"w":18,"h":4},"fields":[
                        {"name":"override_hostid.0","field_type":3,"registry_state":"known",
                        "value":{"kind":"host","role":"hosts","selection":"slot","slot_id":"first"}}]}
            ]}]}},
        "catalogs":{"metrics":{"format":"zdashstitch.metrics/v1","catalog_id":"metrics",
            "export_profile":"portable_with_public_keys","source":{"kind":"manual"},"diagnostics":[],"metrics":[{
                "id":"rate","name":"Rate","selector":{"kind":"key","value":"synthetic.rate"},
                "value_type":"numeric_float","units":"","origin":"host_item"}]}}
    })).unwrap_or_else(|error| panic!("dashboard fixture: {error}"));
    let draft = zdashstitch_application::offline_dashboards::OfflineDashboardStore::new(
        app.storage.path().into(),
    )
    .save_imported(bundle)
    .unwrap_or_else(|error| panic!("saved fixture: {error}"));
    let url = format!("/api/drafts/{}", draft.local_id);
    let before = app.methods();
    let (status, listed) = app
        .call(
            "GET",
            &format!("{url}/portable-sources?revision={}", draft.revision),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed.as_array().map(Vec::len), Some(3));
    assert_eq!(listed[0]["slot"], "first");
    assert_eq!(listed[1]["slot"], "second");
    assert_eq!(listed[2]["field_name"], "override_hostid.0");
    assert!(listed[2]["metric_name"].is_null());
    assert_eq!(app.methods(), before);
    let (status, _) = app
        .call(
            "GET",
            &format!("{url}/portable-sources?revision={}", draft.revision + 1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let row = |widget, field| json!({"revision":draft.revision,"page_index":0,"widget_index":widget,"field_index":field,"hostid":"40001"});
    for (widget, field, candidate) in [(0, 0, Some("30001")), (1, 0, None)] {
        let request = row(widget, field);
        let (status, preview) = app
            .call(
                "POST",
                &format!("{url}/portable-lld-review"),
                Some(request.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        if candidate.is_none() {
            assert_eq!(preview["host"]["hostid"], "40001");
            let (status, _) = app
                .call(
                    "POST",
                    &format!("{url}/portable-lld-confirm"),
                    Some(json!({
                        "review":request,"itemid":"30001","fingerprint":preview["fingerprint"],
                    })),
                )
                .await;
            assert_eq!(status, StatusCode::CONFLICT);
        } else {
            assert_eq!(preview["candidates"][0]["itemid"].as_str(), candidate);
        }
        let (status, saved) = app
            .call(
                "POST",
                &format!("{url}/portable-lld-confirm"),
                Some(json!({
                    "review":request,"itemid":candidate,"fingerprint":preview["fingerprint"],
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
    }
    let (status, updated) = app
        .call(
            "POST",
            &format!("/api/library/offline-dashboards/{}", draft.local_id),
            Some(
                json!({"expected_revision":draft.revision,"name":"Renamed draft",
            "page_order":["page"],"append_page_ids":[]}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    let next_revision = updated["revision"]
        .as_u64()
        .unwrap_or_else(|| panic!("revision"));
    let changed = json!({"revision":next_revision,"page_index":0,"widget_index":1,"field_index":0});
    app.script.lock().unwrap_or_else(|_| panic!("script")).list["pattern_host_changed"] =
        json!(true);
    let (status, _) = app
        .call("POST", &format!("{url}/portable-lld-reopen"), Some(changed))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    app.script.lock().unwrap_or_else(|_| panic!("script")).list["pattern_host_changed"] =
        json!(false);
    for widget in 0..=1 {
        let (status, reopened) = app.call("POST", &format!("{url}/portable-lld-reopen"),
            Some(json!({"revision":next_revision,"page_index":0,"widget_index":widget,"field_index":0}))).await;
        assert_eq!(status, StatusCode::OK, "{reopened}");
    }
    let reopen = json!({"revision":next_revision,"page_index":0,"widget_index":1,"field_index":0});
    let (status, reopened) = app
        .call(
            "POST",
            &format!("{url}/portable-lld-reopen"),
            Some(reopen.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(reopened["itemid"].is_null());
    app.script.lock().unwrap_or_else(|_| panic!("script")).list["pattern_host_changed"] =
        json!(true);
    let (status, _) = app
        .call("POST", &format!("{url}/portable-lld-reopen"), Some(reopen))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        app.methods()
            .iter()
            .all(|name| name != "dashboard.create" && name != "dashboard.update")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn portable_8_0_composes_versioned_snapshot_local_and_file_pages() {
    let page = json!({
        "dashboard_pageid":"70331", "name":"Snapshot page", "sortorder":"0",
        "widgets":[
            {"widgetid":"71511","type":"item","name":"Provider","x":"0","y":"0","width":"12","height":"4",
                "fields":[{"name":"reference","type":1,"value":"ABCDE"}]},
            {"widgetid":"71512","type":"svggraph","name":"Graph","x":"12","y":"0","width":"12","height":"4",
                "fields":[
                    {"name":"ds.0.override_hostid._reference","type":1,"value":"ABCDE._hostid"},
                    {"name":"ds.0.invert_values","type":0,"value":"1"}
                ]}
        ]
    });
    let mut unknown = page.clone();
    unknown["dashboard_pageid"] = json!("70332");
    unknown["sortorder"] = json!("1");
    unknown["widgets"][1]["fields"][1]["name"] = json!("vendor.unknown");
    let source = json!({
        "dashboardid":"70110","name":"Synthetic dashboard","userid":"3","private":"1",
        "display_period":"30","auto_start":"0","users":[],"userGroups":[],
        "pages":[page, unknown]
    });
    let app = App::start(Script {
        snapshots: VecDeque::from([json!([source])]),
        list: json!({"clone_8_0":true}),
        methods: Vec::new(),
    })
    .await;
    let connection = app.connect().await;
    let (status, imported) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/70110/import"),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{imported}");
    let id = imported["local_id"].as_str().unwrap_or_default();
    let draft_path = format!("/api/drafts/{id}");
    let (_, before) = app.call("GET", &draft_path, None).await;
    let before_methods = app.methods();
    let (status, preview) = app
        .call("GET", &format!("{draft_path}/portable-preview"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["ready"], false);
    let field_blocker = "portable_conversion_field_unsupported";
    assert_eq!(preview["blocker"], field_blocker);
    let (status, rejected) = app
        .call(
            "POST",
            &format!("{draft_path}/make-portable"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(rejected["code"], field_blocker);
    let library_path = format!("/api/library/pages/from-workcopy/{id}/pages");
    let (status, blocked) = app
        .call("POST", &format!("{library_path}/70332"), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
    assert_eq!(blocked["code"], "portable_conversion_field_unsupported");
    let (status, saved) = app
        .call("POST", &format!("{library_path}/70331"), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    let library_id = saved["library_id"].as_str().unwrap_or_default();

    let library =
        zdashstitch_application::page_library::PageLibrary::new(app.storage.path().to_owned());
    let library_page = library
        .get(library_id)
        .unwrap_or_else(|err| panic!("library: {err}"))
        .unwrap_or_else(|| panic!("library page missing"));
    let mut file_bundle = library_page.bundle.clone();
    let metrics = inspect_template_file(
        "file.json",
        br#"{"zabbix_export":{"version":"8.0","templates":[{"template":"File metrics","items":[{"name":"Document","key":"test.document","value_type":"JSON"}]}]}}"#,
    )
    .unwrap_or_else(|| panic!("extension"))
    .unwrap_or_else(|err| panic!("catalog: {err}"));
    let catalog = metrics[0].catalog.clone();
    let catalog_id = catalog.catalog_id.clone();
    file_bundle.project.catalogs.push(CatalogReference {
        id: catalog_id.clone(),
        file: format!("metrics/{catalog_id}.yaml"),
    });
    file_bundle.catalogs.insert(catalog_id.clone(), catalog);
    let ProjectRoot::Page(file_page) = &mut file_bundle.project.root else {
        panic!("page root")
    };
    file_page.name = "File page".into();
    let bytes =
        build_typed_package_bytes(&file_bundle).unwrap_or_else(|err| panic!("package: {err}"));
    let parsed =
        read_typed_package_bytes(&bytes).unwrap_or_else(|err| panic!("package import: {err}"));
    let page_store = OfflinePageStore::new(app.storage.path().to_owned());
    let file = page_store
        .save_imported(parsed)
        .unwrap_or_else(|err| panic!("file page: {err}"));
    let mut older = file_bundle.clone();
    older.project.declared_compatibility.minimum = zdashstitch_core::Version::new(7, 4, 0);
    let ProjectRoot::Page(older_page) = &mut older.project.root else {
        panic!("page root")
    };
    older_page.widgets.clear();
    let older = page_store
        .save_imported(older)
        .unwrap_or_else(|err| panic!("older page: {err}"));
    let mut opaque = file_bundle;
    let ProjectRoot::Page(opaque_page) = &mut opaque.project.root else {
        panic!("page root")
    };
    let zdashstitch_core::formats::Widget::Zabbix { fields, .. } = &mut opaque_page.widgets[1]
    else {
        panic!("generic widget")
    };
    fields[1].name = "vendor.not_in_registry".into();
    let opaque = page_store
        .save_imported(opaque)
        .unwrap_or_else(|err| panic!("opaque page: {err}"));
    let local_metrics = inspect_template_file(
        "local.json",
        br#"{"zabbix_export":{"version":"7.4","templates":[{"template":"Local metrics","items":[{"name":"Number","key":"test.number","value_type":"FLOAT"}]}]}}"#,
    )
    .unwrap_or_else(|| panic!("extension"))
    .unwrap_or_else(|err| panic!("catalog: {err}"));
    let local_catalog = local_metrics[0].catalog.catalog_id.clone();
    let local_metric = local_metrics[0].catalog.metrics[0].id.clone();
    CatalogLibrary::new(app.storage.path().to_owned())
        .save(local_metrics)
        .unwrap_or_else(|err| panic!("catalog save: {err}"));
    let (status, local) = app
        .call(
            "POST",
            "/api/library/offline-pages",
            Some(json!({
                "name":"Local page",
                "evaluation_profile":"8.0",
                "catalogs":[{"catalog_id":local_catalog,"version":1}],
                "roles":{"source":{"cardinality":"one","slots":["node-a"]}},
                "widgets":[{"kind":"item_value","title":"Item","metric":{"catalog_id":local_catalog,"metric_id":local_metric},
                    "hosts":{"role":"source","selection":"one"},"expansion":"single"}]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{local}");
    let local_id = local["local_id"].as_str().unwrap_or_default();
    let dashboard_path = "/api/library/offline-dashboards";
    for incompatible in [&older.local_id, &opaque.local_id] {
        let (status, rejected) = app
            .call(
                "POST",
                dashboard_path,
                Some(json!({"name":"Rejected","page_ids":[library_id,incompatible]})),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
        assert_eq!(rejected["code"], "offline_dashboard_sources_conflict");
    }
    let (status, assembled) = app
        .call(
            "POST",
            dashboard_path,
            Some(json!({"name":"Assembled","page_ids":[library_id, &file.local_id, local_id]})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{assembled}");
    let dashboard_id = assembled["local_id"].as_str().unwrap_or_default();
    let (_, reopened) = app
        .call("GET", &format!("{dashboard_path}/{dashboard_id}"), None)
        .await;
    assert_eq!(reopened, assembled);
    let store = zdashstitch_application::offline_dashboards::OfflineDashboardStore::new(
        app.storage.path().to_owned(),
    );
    let exported = store
        .export_package(dashboard_id)
        .unwrap_or_else(|err| panic!("export: {err}"))
        .unwrap_or_else(|| panic!("dashboard missing"));
    let exported =
        read_typed_package_bytes(&exported).unwrap_or_else(|err| panic!("reopen: {err}"));
    let ProjectRoot::Dashboard(root) = &exported.project.root else {
        panic!("dashboard root")
    };
    assert_eq!(
        root.pages
            .iter()
            .map(|page| page.name.as_str())
            .collect::<Vec<_>>(),
        ["Snapshot page", "File page", "Local page"]
    );
    assert_eq!(
        exported.catalogs[&catalog_id],
        file.bundle.catalogs[&catalog_id]
    );
    assert!(exported.catalogs.contains_key(&local_catalog));
    let doc = serde_json::to_value(&exported).unwrap_or_default();
    for (index, provider) in ["ABCDE", "R0000"].into_iter().enumerate() {
        let widgets = &doc["project"]["root"]["pages"][index]["widgets"];
        assert_eq!(widgets[0]["fields"][0]["value"]["value"], provider);
        assert_eq!(
            widgets[1]["fields"][0]["value"]["value"],
            format!("{provider}._hostid")
        );
        assert_eq!(widgets[1]["fields"][1]["value"]["value"], 1);
    }
    assert!(!doc.to_string().contains("71511"));
    assert_eq!(app.call("GET", &draft_path, None).await.1, before);
    assert_eq!(app.methods(), before_methods);
    assert_eq!(
        library
            .get(library_id)
            .unwrap_or_default()
            .map(|stored| stored.bundle),
        Some(library_page.bundle)
    );

    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["exact_8_0"] = json!(true);
    let publication_connection = app.connect().await;
    let connection_service = app
        .connections
        .service()
        .unwrap_or_else(|| panic!("connections"));
    connection_service
        .lock()
        .await
        .enable_writes(&publication_connection, true)
        .unwrap_or_else(|err| panic!("enable writes: {err}"));
    let before_methods = app.methods();
    let (status, blocked) = app
        .call(
            "POST",
            &format!("/api/drafts/{dashboard_id}/portable-publication/plan"),
            Some(json!({
                "connection_id": publication_connection,
                "revision": assembled["revision"],
                "name": "Synthetic mixed panel"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
    assert_eq!(blocked["code"], "portable_create_item_unverified");
    assert_eq!(app.methods(), before_methods);
}
