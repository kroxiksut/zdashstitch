// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

#[path = "fixed_graph/portable_update_guard.rs"]
mod portable_update_guard;

async fn request(
    app: &App,
    method: &str,
    path: &str,
    body: Option<Value>,
    expected: StatusCode,
) -> Value {
    let (status, response) = app.call(method, path, body).await;
    assert_eq!(status, expected, "{method} {path}: {response}");
    response
}

fn string(value: &Value) -> &str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("expected string: {value}"))
}

fn source_dashboard() -> Value {
    let field =
        |name: &str, kind: u32, value: Value| json!({"name":name,"type":kind,"value":value});
    let mut top = vec![field("hostids.0", 3, json!("80"))];
    for column in 0..6 {
        let name = format!("Metric {column}");
        top.extend([
            field(&format!("columns.{column}.name"), 1, json!(name)),
            field(
                &format!("columns.{column}.data"),
                0,
                json!(if column == 0 { 2 } else { 1 }),
            ),
            field(&format!("columns.{column}.item"), 1, json!(name)),
        ]);
    }
    top.extend([
        field("columns.1.min", 1, json!("0")),
        field("columns.1.max", 1, json!("100")),
        field("columns.1.display", 0, json!(3)),
        field("columns.5.decimal_places", 0, json!(0)),
        field("column", 0, json!(1)),
        field("columns.1.base_color", 1, json!("3366FF")),
        field("reference", 1, json!("FGHIJ")),
    ]);
    for (index, value) in ["25", "50", "75"].into_iter().enumerate() {
        top.extend([
            field(
                &format!("columnsthresholds.1.color.{index}"),
                1,
                json!("CC0000"),
            ),
            field(
                &format!("columnsthresholds.1.threshold.{index}"),
                1,
                json!(value),
            ),
        ]);
    }
    let mut widgets = [
        json!({"type":"tophosts","view_mode":0,"fields":top}),
        json!({"type":"item","view_mode":1,"fields":[
            field("itemid.0", 4, json!("91")), field("show.0", 0, json!(1)),
            field("show.1", 0, json!(2)), field("show.2", 0, json!(4)),
            field("units_show", 0, json!(0)), field("units_bold", 0, json!(0)),
            field("desc_bold", 0, json!(1)), field("description", 1, json!("CPU")),
        ]}),
        json!({"type":"systeminfo","view_mode":0,"fields":[]}),
        json!({"type":"clock","view_mode":1,"fields":[
            field("time_bold", 0, json!(1)), field("time_sec", 0, json!(0)),
            field("clock_type", 0, json!(1)), field("show.0", 0, json!(2)),
            field("show.1", 0, json!(3)),
        ]}),
        json!({"type":"svggraph","view_mode":1,"fields":[
            field("ds.0.hosts.0", 1, json!("Fixture *")),
            field("ds.0.items.0", 1, json!("Metric *")),
            field("ds.0.color", 1, json!("CC2200")),
            field("lefty", 0, json!(0)), field("righty", 0, json!(0)),
            field("axisx", 0, json!(0)), field("legend", 0, json!(0)),
            field("reference", 1, json!("ABCDE")),
            field("time_period.from", 1, json!("now-1h")),
            field("time_period.to", 1, json!("now")),
            field("show_hostnames", 0, json!(1)),
        ]}),
        json!({"type":"hostavail","view_mode":0,"fields":[field("interface_type.0", 0, json!(1))]}),
        json!({"type":"problemsbysv","view_mode":0,"fields":[
            field("show_type", 0, json!(1)), field("reference", 1, json!("KLMNO")),
        ]}),
        json!({"type":"problems","view_mode":0,"fields":[
            field("show", 0, json!(3)), field("show_tags", 0, json!(3)),
            field("reference", 1, json!("PQRST")),
        ]}),
    ];
    for (index, widget) in widgets.iter_mut().enumerate() {
        widget["widgetid"] = json!((100 + index).to_string());
        widget["name"] = json!("");
        widget["x"] = json!(0);
        widget["y"] = json!(6 * index);
        widget["width"] = json!(24);
        widget["height"] = json!(6);
    }
    json!({"name":"Synthetic Graph","dashboardid":"501","display_period":30,"auto_start":1,
        "private":"1","userid":"3","users":[],"userGroups":[],
        "pages":[{"dashboard_pageid":"40","name":"","display_period":0,"widgets":widgets}]})
}

pub(super) fn is_inventory_request(method: &str, params: &Value) -> bool {
    match method {
        "host.get" => params["search"]["name"].is_array() || params["hostids"].is_array(),
        "item.get" => {
            params["search"]["name_resolved"].is_array()
                || (params["itemids"].is_array() && params["selectHosts"].is_array())
        }
        _ => false,
    }
}

pub(super) fn inventory(script: &Value, method: &str, params: &Value) -> Value {
    match method {
        "host.get" => {
            if params.get("hostids").is_none() {
                assert_eq!(params["search"]["name"], json!(["Fixture *"]));
            } else if params["output"] == json!(["hostid", "status"]) {
                assert_eq!(params["hostids"], json!(["80", "81"]));
            }
            if params["countOutput"] == true {
                return json!("2");
            }
            let hosts = json!([
                {"hostid":"80","host":"fixture-a","name":"Fixture A","status":"0"},
                {"hostid":"81","host":"fixture-b","name":"Fixture B","status":"0"}
            ]);
            if let Some(ids) = params["hostids"].as_array() {
                return json!(
                    hosts
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|host| ids.contains(&host["hostid"]))
                        .collect::<Vec<_>>()
                );
            }
            hosts
        }
        "item.get" => {
            if params.get("search").is_some() {
                assert_eq!(params["hostids"], json!(["80", "81"]));
                assert_eq!(params["search"]["name_resolved"], json!(["Metric *"]));
            }
            if params["countOutput"] == true {
                return json!(if script["incomplete"] == true {
                    "4"
                } else {
                    "3"
                });
            }
            let rows = [
                ("91", "80", "Metric A CPU", "cpu", "%", "0"),
                ("92", "81", "Metric B latency", "latency", "s", "0"),
                ("93", "80", "Metric C memory", "memory", "B", "3"),
            ];
            json!(rows.into_iter().filter(|(id, _, _, _, _, _)| {
                params["itemids"].as_array().is_none_or(|ids| ids.contains(&json!(id)))
            }).map(|(id, host, name, key, units, value_type)| json!({
                "itemid":id,"hostid":host,"name":name,"name_resolved":name,
                "key_":format!("synthetic.metric[{key}]"),"units":units,
                "value_type":value_type,"status":"0","flags":"0","templateid":"0","itemDiscovery":[]
            })).collect::<Vec<_>>())
        }
        _ => panic!("unexpected inventory method: {method}"),
    }
}

fn selection(review: &Value, ids: &[&str]) -> Value {
    json!({"revision":review["revision"],"selection":{
        "fingerprint":review["review"]["fingerprint"],"item_ids":ids
    }})
}

#[tokio::test]
async fn fixed_graph_selection_changes_and_reopens_under_revision_and_inventory_checks() {
    let mut app = App::start(Script {
        snapshots: VecDeque::from([json!([source_dashboard()])]),
        list: json!({"fixed_graph_fixture":true,"memory_fixture":true,"exact_8_0":true}),
        methods: Vec::new(),
    })
    .await;
    let connection = app.connect().await;
    let imported = request(
        &app,
        "POST",
        &format!("/api/server/{connection}/dashboards/501/import"),
        Some(json!({"scope":"dashboard"})),
        StatusCode::CREATED,
    )
    .await;
    let path = format!(
        "/api/server/{connection}/drafts/{}/fixed-graph",
        string(&imported["local_id"])
    );
    let initial = request(&app, "GET", &path, None, StatusCode::OK).await;
    assert_eq!(initial["saved_count"], 0);
    assert_eq!(initial["selected_item_ids"], json!([]));
    let rows = initial["review"]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("missing review rows: {initial}"));
    let inventory = rows
        .iter()
        .map(|row| {
            (
                string(&row["item_id"]),
                string(&row["host_name"]),
                string(&row["name"]),
                string(&row["units"]),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        inventory,
        [
            ("91", "Fixture A", "Metric A CPU", "%"),
            ("92", "Fixture B", "Metric B latency", "s"),
            ("93", "Fixture A", "Metric C memory", "B"),
        ]
    );
    for invalid in [
        selection(&initial, &["92", "92"]),
        selection(&initial, &["999"]),
    ] {
        let denied = request(&app, "POST", &path, Some(invalid), StatusCode::CONFLICT).await;
        assert_eq!(denied["code"], "fixed_graph_selection_changed");
    }
    let first = selection(&initial, &["92", "91"]);
    let saved = request(&app, "POST", &path, Some(first.clone()), StatusCode::OK).await;
    assert_eq!(
        saved["revision"].as_u64(),
        initial["revision"].as_u64().map(|revision| revision + 1)
    );
    assert_eq!(saved["saved_count"], 2);
    assert_eq!(saved["selected_item_ids"], first["selection"]["item_ids"]);
    let local_id = string(&imported["local_id"]);
    let draft_path = format!("/api/drafts/{local_id}");
    let methods_before_conversion = app.methods();
    let preview = request(
        &app,
        "GET",
        &format!("{draft_path}/portable-preview"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["ready"], false);
    assert_eq!(preview["inventory"]["item_fields"], 3);
    assert_eq!(preview["inventory"]["item_pattern_fields"], 0);
    for (method, path, body) in [
        ("POST", format!("{draft_path}/make-portable"), None),
        (
            "GET",
            format!("{draft_path}/pages/40/portable-preview"),
            None,
        ),
    ] {
        let denied = request(&app, method, &path, body, StatusCode::CONFLICT).await;
        assert_eq!(
            denied,
            json!({"code":"fixed_graph_unavailable","params":{}})
        );
    }
    let (status, denied) = app
        .call(
            "POST",
            &format!("/api/library/pages/from-workcopy/{local_id}/pages/40"),
            None,
        )
        .await;
    assert!(!status.is_success(), "{denied}");
    assert_eq!(denied["code"], "fixed_graph_unavailable");
    assert_eq!(app.methods(), methods_before_conversion);
    assert_eq!(
        request(&app, "GET", &path, None, StatusCode::OK).await,
        saved
    );
    let stale = request(&app, "POST", &path, Some(first), StatusCode::CONFLICT).await;
    assert_eq!(stale["code"], "workcopy_changed_concurrently");

    let edited_selection = selection(&saved, &["93", "92"]);
    let edited = request(
        &app,
        "POST",
        &path,
        Some(edited_selection.clone()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        edited["revision"].as_u64(),
        saved["revision"].as_u64().map(|revision| revision + 1)
    );
    assert_eq!(edited["saved_count"], 2);
    assert_eq!(
        edited["selected_item_ids"],
        edited_selection["selection"]["item_ids"]
    );

    app.reopen().await;
    let connection_path = format!("/api/connections/{connection}/connect");
    request(
        &app,
        "POST",
        &connection_path,
        Some(json!({"secret":TOKEN})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        request(&app, "GET", &path, None, StatusCode::OK).await,
        edited
    );

    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["incomplete"] = json!(true);
    let unavailable = request(&app, "GET", &path, None, StatusCode::OK).await;
    assert_eq!(unavailable["revision"], edited["revision"]);
    assert_eq!(unavailable["saved_count"], 2);
    assert_eq!(unavailable["selected_item_ids"], json!([]));
    assert!(unavailable["review"].is_null());
    let refused = request(
        &app,
        "POST",
        &path,
        Some(selection(&edited, &["91"])),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(refused["code"], "fixed_graph_selection_changed");
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["incomplete"] = json!(false);
    assert_eq!(
        request(&app, "GET", &path, None, StatusCode::OK).await,
        edited
    );

    let cleared = request(
        &app,
        "POST",
        &path,
        Some(json!({"revision":edited["revision"],"selection":null})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(cleared["saved_count"], 0);
    assert_eq!(cleared["selected_item_ids"], json!([]));
    assert_eq!(cleared["review"], initial["review"]);
    app.reopen().await;
    request(
        &app,
        "POST",
        &connection_path,
        Some(json!({"secret":TOKEN})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        request(&app, "GET", &path, None, StatusCode::OK).await,
        cleared
    );
    assert_reads_only(&app.methods());
}

#[tokio::test]
#[allow(clippy::expect_used)]
async fn fixed_graph_ports_fresh_rows_with_headers_and_requires_target_binding_after_import() {
    use zdashstitch_application::catalog_library::ImportedTemplate;

    let mut app = App::start(Script {
        snapshots: VecDeque::from([json!([source_dashboard()])]),
        list: json!({"fixed_graph_fixture":true,"memory_fixture":true,"exact_8_0":true}),
        methods: Vec::new(),
    })
    .await;
    let catalog = serde_json::from_value(json!({
        "format":"zdashstitch.metrics/v2","catalog_id":"fixed-graph-test",
        "export_profile":"portable_with_public_keys",
        "source":{"kind":"manual","template_name":"Fixed graph test"},"diagnostics":[],
        "metrics":[
            {"id":"cpu","name":"CPU","selector":{"kind":"key","value":"synthetic.metric[cpu]"},
                "units":"%","value_type":"numeric_float","origin":"host_item"},
            {"id":"latency","name":"Latency","selector":{"kind":"key","value":"synthetic.metric[latency]"},
                "units":"s","value_type":"numeric_float","origin":"host_item"},
            {"id":"requests","name":"Requests","selector":{"kind":"key","value":"synthetic.metric[requests]"},
                "units":"requests","value_type":"numeric_unsigned","origin":"host_item"}
        ]
    }))
    .expect("catalog for the two host items returned by the mock");
    CatalogLibrary::new(app.storage.path().to_path_buf())
        .save(vec![ImportedTemplate {
            catalog,
            template_key: "Fixed graph test".to_owned(),
            dependencies: Vec::new(),
            discovery_rules: Vec::new(),
            omitted_template_dashboards: 0,
            preview_hints: Default::default(),
        }])
        .unwrap_or_else(|error| panic!("catalog: {error}"));
    let connection = app.connect().await;
    let copy = request(
        &app,
        "POST",
        &format!("/api/server/{connection}/dashboards/501/import"),
        Some(json!({"scope":"dashboard"})),
        StatusCode::CREATED,
    )
    .await;
    let id = string(&copy["local_id"]);
    let fixed = format!("/api/server/{connection}/drafts/{id}/fixed-graph");
    let initial = request(&app, "GET", &fixed, None, StatusCode::OK).await;
    let saved = request(
        &app,
        "POST",
        &fixed,
        Some(selection(&initial, &["92", "91"])),
        StatusCode::OK,
    )
    .await;
    let bindings = format!("/api/drafts/{id}/portable-bindings");
    let setup = request(&app, "GET", &bindings, None, StatusCode::OK).await;
    assert_eq!(setup["fixed_graph"], true);
    assert_eq!(setup["patterns"], json!([]));
    let items = setup["items"].as_array().unwrap_or_else(|| panic!("items"));
    assert_eq!(items.len(), 2);
    let choices = items.iter().map(|item| {
        let candidate = &item["candidates"][0];
        assert!(candidate["metric"].is_string(), "missing fixture binding: {item}");
        json!({"itemid":item["itemid"],"catalog":candidate["catalog"],"metric":candidate["metric"],
            "role":"nodes","slot":if item["hostid"] == "80" { "first" } else { "second" }})
    }).collect::<Vec<_>>();
    let input = json!({"revision": setup["revision"], "catalogs": setup["catalogs"], "choices": choices,
        "hosts": [{"hostid":"80","role":"nodes","slot":"first"}]});
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["incomplete"] = json!(true);
    let rejected = request(
        &app,
        "POST",
        &bindings,
        Some(input.clone()),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(rejected["code"], "fixed_graph_selection_changed");
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["incomplete"] = json!(false);

    let mut unexpected = source_dashboard();
    unexpected["pages"][0]["widgets"][4]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fixture fields"))
        .push(json!({"type":1,"name":"unexpected","value":"synthetic-sensitive-marker"}));
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .snapshots = VecDeque::from([json!([unexpected])]);
    let drifted = request(
        &app,
        "POST",
        &bindings,
        Some(input.clone()),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(
        drifted,
        json!({"code":"fixed_graph_selection_changed","params":{}})
    );
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .snapshots = VecDeque::from([json!([source_dashboard()])]);

    let mut wrong_units = input.clone();
    let catalog = string(&input["choices"][0]["catalog"]);
    wrong_units["catalogs"][catalog]["metrics"][0]["units"] = json!("wrong");
    let denied = request(
        &app,
        "POST",
        &bindings,
        Some(wrong_units),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(denied["code"], "portable_conversion_binding_required");

    let result = request(&app, "POST", &bindings, Some(input), StatusCode::OK).await;
    assert_eq!(
        request(&app, "GET", &fixed, None, StatusCode::OK).await,
        saved
    );
    let draft_id = string(&result["local_id"]);
    let portable_path = format!("/api/library/offline-dashboards/{draft_id}");
    let draft = request(&app, "GET", &portable_path, None, StatusCode::OK).await;
    let project = &draft["bundle"]["project"];
    assert_eq!(project["format"], "zdashstitch.project/v5");
    let page = &project["root"]["pages"][0];
    assert_eq!(page["name"], "");
    let widgets = page["widgets"]
        .as_array()
        .unwrap_or_else(|| panic!("widgets"));
    assert_eq!(widgets.len(), 8);
    let graph = widgets
        .iter()
        .find(|widget| widget["widget_type"] == "svggraph")
        .unwrap_or_else(|| panic!("graph"));
    assert_eq!(graph["header"], "hidden");
    for kind in ["item", "clock"] {
        assert!(
            widgets
                .iter()
                .any(|widget| widget["widget_type"] == kind && widget["header"] == "hidden")
        );
    }
    let fields = graph["fields"]
        .as_array()
        .unwrap_or_else(|| panic!("graph fields"));
    let field = |name| {
        &fields
            .iter()
            .find(|field| field["name"] == name)
            .unwrap_or_else(|| panic!("field {name}"))["value"]
    };
    assert_eq!(field("ds.0.itemids.0")["hosts"]["slot_id"], "first");
    assert_eq!(field("ds.0.itemids.1")["hosts"]["slot_id"], "second");
    assert_eq!(
        field("ds.0.color.0")["value"],
        initial["review"]["rows"][0]["color"]
    );
    assert_eq!(
        field("ds.0.color.1")["value"],
        initial["review"]["rows"][1]["color"]
    );
    assert_eq!(field("axisx")["value"], 0);
    assert_eq!(field("time_period.from")["value"], "now-1h");
    assert!(
        !fields
            .iter()
            .any(|field| field["value"]["kind"] == "dynamic_pattern")
    );

    let bundle: TypedPortableBundle = serde_json::from_value(draft["bundle"].clone())
        .unwrap_or_else(|error| panic!("portable structure: {error}"));
    let export = request(
        &app,
        "POST",
        &format!("{portable_path}/export"),
        None,
        StatusCode::CREATED,
    )
    .await;
    let download = format!("/api/downloads/{}", string(&export["id"]));
    let response = app
        .router
        .clone()
        .oneshot(app.request("GET", &download, None))
        .await
        .unwrap_or_else(|error| panic!("download: {error}"));
    assert_eq!(response.status(), StatusCode::OK);
    let zip = response
        .into_body()
        .collect()
        .await
        .unwrap_or_else(|error| panic!("ZIP body: {error}"))
        .to_bytes();
    let package = read_typed_package_bytes(&zip).unwrap_or_else(|error| panic!("ZIP: {error}"));
    assert_eq!(package, bundle);
    let content =
        serde_json::to_string(&package).unwrap_or_else(|error| panic!("ZIP content: {error}"));
    for source in [
        "80",
        "81",
        "91",
        "92",
        "93",
        "501",
        "synthetic-sensitive-marker",
    ] {
        assert!(
            !content
                .split(|ch: char| !ch.is_ascii_alphanumeric())
                .any(|word| word == source)
        );
    }
    let imported = zdashstitch_application::offline_dashboards::OfflineDashboardStore::new(
        app.storage.path().to_path_buf(),
    )
    .save_imported(package)
    .unwrap_or_else(|error| panic!("import: {error}"));
    app.reopen().await;
    let reopened = request(
        &app,
        "GET",
        &format!("/api/library/offline-dashboards/{}", imported.local_id),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(reopened["bundle"]["project"]["root"]["pages"][0], *page);
    let sources = request(
        &app,
        "GET",
        &format!(
            "/api/drafts/{}/portable-sources?revision={}",
            imported.local_id, imported.revision
        ),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(sources.as_array().map(Vec::len), Some(4));
    assert!(!sources.to_string().contains("\"itemid\""));

    // The verified fixed conversion retains all unchanged Graph settings while
    // allowing a third explicitly named slot to be added in its local editor.
    let editor = format!("{portable_path}/pages/{}", string(&page["id"]));
    let current = request(&app, "GET", &editor, None, StatusCode::OK).await;
    let graph_id = string(&graph["id"]);
    let inspected = &current["copied_graph_rows"][graph_id];
    assert_eq!(inspected["state"], "editable", "{}", inspected["reason"]);
    let mut datasets = inspected["datasets"].clone();
    let rows = datasets[0]["rows"]
        .as_array_mut()
        .expect("fixed Graph rows");
    assert_eq!(rows.len(), 2);
    let mut extra = rows[1].clone();
    assert!(rows.iter().all(|row| row["metric_id"] != "requests"));
    extra["metric_id"] = json!("requests");
    extra["hosts"]["slot_id"] = json!("third");
    extra["color"] = json!("00AA77");
    rows.push(extra);
    let mut roles = project["roles"].clone();
    roles["nodes"]["slots"]
        .as_array_mut()
        .expect("named slots")
        .push(json!("third"));
    let choices = widgets
        .iter()
        .map(|widget| {
            let mut choice = json!({"kind":"preserved","widget_id":widget["id"]});
            if widget["id"] == graph_id {
                choice["graph_rows"] = datasets.clone();
            }
            choice
        })
        .collect::<Vec<_>>();
    let lease = request(
        &app,
        "POST",
        &format!("{editor}/edit-session"),
        Some(json!({"take_over":false})),
        StatusCode::OK,
    )
    .await;
    let token = string(&lease["token"]);
    let (status, grown) = app
        .editor_call(
            &editor,
            token,
            json!({
                "expected_revision":current["revision"],"page":{"name":page["name"],
                    "display_period":page["display_period"],"catalogs":draft["catalog_versions"],
                    "roles":roles,"widgets":choices}
            }),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "growth editor: {} {:?}",
        grown["code"],
        grown["params"]
    );
    assert_eq!(grown["copied_graph_rows"][graph_id]["datasets"], datasets);
    let grown_widgets = grown["bundle"]["project"]["root"]["widgets"]
        .as_array()
        .expect("widgets");
    for (before, after) in widgets.iter().zip(grown_widgets) {
        if before["id"] != graph_id {
            assert_eq!(before, after);
        } else {
            let settings = |widget: &Value| {
                widget["fields"]
                    .as_array()
                    .expect("fields")
                    .iter()
                    .filter(|field| {
                        !string(&field["name"]).starts_with("ds.0.itemids.")
                            && !string(&field["name"]).starts_with("ds.0.color.")
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            };
            assert_eq!(settings(before), settings(after));
        }
    }
    app.reopen().await;
    let reopened = request(&app, "GET", &editor, None, StatusCode::OK).await;
    assert_eq!(
        reopened["copied_graph_rows"][graph_id]["datasets"],
        datasets
    );
    assert_reads_only(&app.methods());
}
