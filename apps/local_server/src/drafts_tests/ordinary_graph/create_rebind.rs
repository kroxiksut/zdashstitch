// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use super::*;
use axum::response::{IntoResponse, Response};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use zdashstitch_application::catalog_library::{CatalogLibrary, inspect_template_file};
use zdashstitch_core::formats::{MetricOrigin, SourceKind};

const ITEM_EDGE: &str = "ds.0.itemids.0._reference";
const PERIOD_EDGE: &str = "time_period._reference";

struct Wire {
    lab: Option<Lab>,
    source: Value,
    inventory: Arc<Mutex<Rpc>>,
    created: Mutex<Option<Value>>,
    creates: AtomicUsize,
    updates: AtomicUsize,
    lose_response: AtomicBool,
    hide_reads: AtomicBool,
    partial_read: AtomicBool,
    missing_item: AtomicBool,
    dropped_item: String,
    remote_edit: Mutex<Option<(usize, &'static str, &'static str)>>,
    remote_renamed: AtomicBool,
    deny_edit: AtomicBool,
    other_linked_page: Option<usize>,
    second_update_page: Option<usize>,
}

fn consumer_on_page(dashboard: &mut Value, page: usize) -> &mut Value {
    dashboard["pages"][page]["widgets"]
        .as_array_mut()
        .expect("widgets")
        .iter_mut()
        .find(|widget| {
            widget["fields"]
                .as_array()
                .expect("fields")
                .iter()
                .any(|field| field["name"] == ITEM_EDGE)
        })
        .expect("consumer")
}

fn change_edge(dashboard: &mut Value, name: &str, value: &str) {
    change_edge_on_page(dashboard, 0, name, value);
}

fn change_edge_on_page(dashboard: &mut Value, page: usize, name: &str, value: &str) {
    fields_mut(consumer_on_page(dashboard, page))
        .iter_mut()
        .find(|field| field["name"] == name)
        .expect("edge")["value"] = json!(value);
}

fn assigned(mut dashboard: Value, id: u32) -> Value {
    dashboard["dashboardid"] = json!(id.to_string());
    dashboard["userid"] = json!("3");
    dashboard["users"] = json!([]);
    dashboard["userGroups"] = json!([]);
    let mut next = id + 1;
    for page in dashboard["pages"].as_array_mut().expect("pages") {
        page["dashboard_pageid"] = json!(next.to_string());
        next += 1;
        for widget in page["widgets"].as_array_mut().expect("widgets") {
            widget["widgetid"] = json!(next.to_string());
            next += 1;
        }
    }
    dashboard
}

async fn wire_rpc(
    State(wire): State<Arc<Wire>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let params = &body["params"];
    let method = body["method"].as_str().expect("method");
    let write = match method {
        "dashboard.create" => {
            assert_eq!(wire.creates.fetch_add(1, SeqCst), 0);
            assert_eq!(params["private"], "1");
            true
        }
        "dashboard.update" => {
            assert_eq!(wire.updates.fetch_add(1, SeqCst), 0);
            assert_eq!(params.as_object().expect("update payload").len(), 2);
            for (index, page) in params["pages"]
                .as_array()
                .expect("pages")
                .iter()
                .enumerate()
            {
                assert!(page["dashboard_pageid"].is_string());
                if index == 0 || Some(index) == wire.second_update_page {
                    let widgets = page["widgets"].as_array().expect("remote widgets");
                    let source = wire.source["pages"][index]["widgets"]
                        .as_array()
                        .expect("source widgets");
                    assert_eq!(widgets.len(), source.len());
                    assert_eq!(
                        widgets
                            .iter()
                            .filter(|widget| widget.get("fields").is_some())
                            .count(),
                        1
                    );
                } else {
                    assert_eq!(page.as_object().expect("page").len(), 1);
                }
            }
            true
        }
        _ => false,
    };
    let mut result = if method == "dashboard.get"
        && (wire.hide_reads.load(SeqCst)
            || params["editable"] == true && wire.deny_edit.load(SeqCst))
    {
        json!([])
    } else if let Some(lab) = &wire.lab {
        let mut request = lab.client.post(lab.upstream.clone()).json(&body);
        if let Some(auth) = headers.get("authorization") {
            request = request.header("authorization", auth);
        }
        let response: Value = request
            .send()
            .await
            .expect("lab RPC")
            .json()
            .await
            .expect("lab response");
        if response.get("error").is_some() {
            return Json(response).into_response();
        }
        response["result"].clone()
    } else {
        match method {
            "dashboard.get" => {
                let created = wire.created.lock().expect("created");
                json!(
                    std::iter::once(&wire.source)
                        .chain(created.iter())
                        .filter(|dashboard| {
                            params["dashboardids"]
                                .as_array()
                                .is_none_or(|ids| ids.contains(&dashboard["dashboardid"]))
                                && params["filter"]["name"]
                                    .as_array()
                                    .is_none_or(|names| names.contains(&dashboard["name"]))
                        })
                        .collect::<Vec<_>>()
                )
            }
            "dashboard.create" => {
                *wire.created.lock().expect("created") = Some(assigned(params.clone(), 400));
                json!({"dashboardids":["400"]})
            }
            "dashboard.update" => {
                let mut created = wire.created.lock().expect("created");
                for (index, page) in params["pages"]
                    .as_array()
                    .expect("pages")
                    .iter()
                    .enumerate()
                {
                    if let Some(widgets) = page["widgets"].as_array() {
                        let remote = consumer_on_page(created.as_mut().expect("dashboard"), index);
                        let patch = widgets
                            .iter()
                            .find(|widget| widget["widgetid"] == remote["widgetid"])
                            .expect("patch");
                        remote["fields"] = patch["fields"].clone();
                    }
                }
                json!({"dashboardids":[params["dashboardid"]]})
            }
            _ => rpc(State(wire.inventory.clone()), Json(body.clone()))
                .await
                .0["result"]
                .clone(),
        }
    };
    if method == "item.get"
        && wire.missing_item.load(SeqCst)
        && let Some(items) = result.as_array_mut()
    {
        items.retain(|item| item["itemid"] != wire.dropped_item);
    }
    if method == "dashboard.get"
        && let Some(dashboards) = result.as_array_mut()
    {
        for dashboard in dashboards {
            if dashboard["name"] != wire.source["name"] && dashboard.get("pages").is_some() {
                if wire.remote_renamed.load(SeqCst) {
                    dashboard["name"] = json!("Edited on server");
                }
                if let Some((page, edge, value)) =
                    *wire.remote_edit.lock().expect("concurrent edit")
                {
                    change_edge_on_page(dashboard, page, edge, value);
                }
                if wire.partial_read.load(SeqCst)
                    && let Some(page) = dashboard["pages"].as_array_mut().expect("pages").last_mut()
                {
                    page["widgets"].as_array_mut().expect("widgets").pop();
                }
                if wire.lab.is_none() {
                    *dashboard =
                        normalized_observation(dashboard.clone(), Observation::Reordered, false);
                }
            }
        }
    }
    if write && wire.lose_response.swap(false, SeqCst) {
        wire.hide_reads.store(true, SeqCst);
        return StatusCode::BAD_GATEWAY.into_response();
    }
    Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result})).into_response()
}

async fn get_api(app: &App, path: &str) -> Value {
    let (status, response) = app.call("GET", path, None).await;
    assert_eq!(status, StatusCode::OK, "{path}: {response}");
    response
}

async fn copy_to_draft(app: &App, connection: &str, source: &str, items: &[Value]) -> Value {
    let template = json!({"zabbix_export":{"version":"8.0","templates":[{
        "uuid":"02735609c8974bc7bc7c607d6339cb03","template":"Linked Graph test",
        "items":items.iter().enumerate().map(|(index, item)| json!({
            "uuid":format!("{:032x}", index + 1),"name":item["name"],"key":item["key_"],"value_type":"UNSIGNED",
        })).collect::<Vec<_>>()
    }]}});
    let mut catalogs = inspect_template_file("linked-graph.json", template.to_string().as_bytes())
        .expect("template syntax")
        .expect("catalog fixture");
    let catalog = &mut catalogs[0].catalog;
    catalog.source.kind = SourceKind::Manual;
    catalog.source.template_uuid = None;
    catalog.source.export_format_version = None;
    for metric in &mut catalog.metrics {
        metric.origin = MetricOrigin::HostItem;
        metric.uuid = None;
    }
    CatalogLibrary::new(app.storage.path().to_path_buf())
        .save(catalogs)
        .expect("catalog");
    let imported = post_api(
        app,
        &format!("/api/server/{connection}/dashboards/{source}/import"),
        json!({"scope":"dashboard"}),
        StatusCode::CREATED,
    )
    .await;
    let path = format!(
        "/api/drafts/{}/portable-bindings",
        imported["local_id"].as_str().expect("copy")
    );
    let setup = get_api(app, &path).await;
    let choices: Vec<_> = setup["items"].as_array().expect("source items").iter().map(|row| {
        let candidate = &row["candidates"][0];
        let item = items.iter().find(|item| item["itemid"] == row["itemid"]).expect("item");
        json!({"itemid":row["itemid"],"catalog":candidate["catalog"],"metric":candidate["metric"],
            "role":"hosts","slot":format!("node-{}", host_id(item))})
    }).collect();
    assert_eq!(choices.len(), items.len());
    post_api(
        app,
        &path,
        json!({
            "revision":setup["revision"],"catalogs":setup["catalogs"],"choices":choices,
        }),
        StatusCode::OK,
    )
    .await
}

async fn bind(app: &App, root: &str, revision: &Value, items: &[Value], source_count: usize) {
    let sources = get_api(app, &format!("{root}/portable-sources?revision={revision}")).await;
    let sources = sources.as_array().expect("source addresses");
    assert_eq!(sources.len(), source_count);
    for source in sources {
        let item = items
            .iter()
            .find(|item| item["name"] == source["metric_name"])
            .expect("source item by fixture metric name");
        let input = json!({"revision":revision,"page_index":source["page_index"],
            "widget_index":source["widget_index"],"field_index":source["field_index"],"hostid":item["hostid"]});
        let review = post_api(
            app,
            &format!("{root}/portable-lld-review"),
            input.clone(),
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            review["candidates"][0]["itemid"], item["itemid"],
            "{source}"
        );
        post_api(
            app,
            &format!("{root}/portable-lld-confirm"),
            json!({
                "review":input,"itemid":item["itemid"],"fingerprint":review["fingerprint"],
            }),
            StatusCode::OK,
        )
        .await;
    }
}

async fn reconnect(app: &App, connection: &str, password: &str) {
    let path = format!("/api/connections/{connection}");
    post_api(
        app,
        &format!("{path}/connect"),
        json!({"secret":password}),
        StatusCode::OK,
    )
    .await;
    post_api(
        app,
        &format!("{path}/enable-writes"),
        json!({"confirmed":true}),
        StatusCode::OK,
    )
    .await;
}

async fn reconcile(app: &App, operation: &str) {
    let recovered = post_api(
        app,
        &format!("/api/publication/journal/{operation}/reconcile"),
        json!({}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(recovered["state"], "reconciled_verified", "{recovered}");
    assert_eq!(recovered["entry"]["sends"], 1);
    assert!(recovered["record_error"].is_null(), "{recovered}");
}

async fn read_dashboard(client: &reqwest::Client, url: &str, token: &str, id: &str) -> Value {
    rpc_call(client, url, Some(token), "dashboard.get", json!({
        "dashboardids":[id],"output":"extend","selectPages":"extend","selectUsers":"extend","selectUserGroups":"extend"
    })).await[0].clone()
}

fn sort_observation(mut dashboard: Value) -> Value {
    for page in dashboard["pages"].as_array_mut().expect("pages") {
        let widgets = page["widgets"].as_array_mut().expect("widgets");
        widgets.sort_by_cached_key(|widget| (widget["y"].to_string(), widget["x"].to_string()));
    }
    canonical_document(&dashboard)
}

#[tokio::test]
async fn copied_linked_graph_create_and_rebind_recover_without_resend() {
    exercise_flow(None, Shape::Original).await;
}

#[tokio::test]
async fn expanded_linked_graph_create_and_rebind_recover_without_resend() {
    exercise_flow(None, Shape::Expanded).await;
}

#[tokio::test]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and dedicated ordinary items"]
async fn lab_z80_copied_linked_graph_create_and_rebind_recover_without_resend() {
    exercise_flow(Some(ordinary_lab_settings()), Shape::Original).await;
}

#[tokio::test]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and dedicated ordinary items"]
async fn lab_z80_expanded_linked_graph_create_and_rebind_recover_without_resend() {
    exercise_flow(Some(ordinary_lab_settings()), Shape::Expanded).await;
}

#[tokio::test]
async fn multiple_linked_graph_groups_create_and_rebind_recover_without_resend() {
    exercise_flow(None, Shape::MultipleGroups).await;
}

#[tokio::test]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and dedicated ordinary items"]
async fn lab_z80_multiple_linked_graph_groups_create_and_rebind_recover_without_resend() {
    exercise_flow(Some(ordinary_lab_settings()), Shape::MultipleGroups).await;
}

#[tokio::test]
async fn four_page_linked_graphs_create_and_rebind_recover_without_resend() {
    exercise_flow(None, Shape::FourPages).await;
}

#[tokio::test]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and dedicated ordinary items"]
async fn lab_z80_four_page_linked_graphs_create_and_rebind_recover_without_resend() {
    exercise_flow(Some(ordinary_lab_settings()), Shape::FourPages).await;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Original,
    Expanded,
    MultipleGroups,
    FourPages,
}

fn expanded_source(source: &mut Value, items: &[Value]) {
    let widgets = source["pages"][0]["widgets"]
        .as_array_mut()
        .expect("widgets");
    for (provider, order) in [(0, &[0, 1, 2, 3, 4, 5, 6, 7][..]), (2, &[3, 7, 8][..])] {
        let fields = fields_mut(&mut widgets[provider]);
        let reference = fields
            .iter()
            .find(|field| field["name"] == "reference")
            .expect("provider definition")
            .clone();
        *fields = chart_rows(items, order);
        fields.push(reference);
    }
    let card = |x, y, item| {
        json!({"type":"item","name":"Reading","x":x,"y":y,
        "width":"18","height":"4","view_mode":"0","fields":[api_field("itemid.0", 4, item_id(&items[item]))]})
    };
    widgets.push(card("0", "6", 6));
    let mut chart = widgets[0].clone();
    chart["fields"] = json!(chart_rows(items, &[1, 5]));
    source["pages"].as_array_mut().expect("pages").push(json!({
        "name":"Independent readings","display_period":"0","widgets":[chart,card("20", "0", 8),card("40", "0", 9)]
    }));
    let provider_items = &items[..8];
    assert!(
        provider_items.iter().enumerate().any(|(index, item)| {
            provider_items[..index]
                .iter()
                .any(|other| host_id(item) == host_id(other))
        }),
        "fixture needs several metrics on the same host"
    );
}

fn add_linked_groups(source: &mut Value, items: &[Value]) {
    let pages = source["pages"].as_array_mut().expect("pages");
    let widgets = pages[0]["widgets"].as_array_mut().expect("first page");
    let provider_template = widgets[0].clone();
    let consumer_template = widgets[1].clone();
    let provide = |x: &str, y: &str, code: &str, order: &[usize]| {
        let mut provider = provider_template.clone();
        provider["x"] = json!(x);
        provider["y"] = json!(y);
        provider["name"] = json!(format!("Source {code}"));
        let mut rows = chart_rows(items, order);
        rows.push(api_field("reference", 1, code));
        provider["fields"] = json!(rows);
        provider
    };
    let consume = |x: &str, y: &str, name: &str, code: &str| {
        let mut consumer = consumer_template.clone();
        consumer["x"] = json!(x);
        consumer["y"] = json!(y);
        consumer["name"] = json!(name);
        for field in fields_mut(&mut consumer) {
            match field["name"].as_str() {
                Some(ITEM_EDGE) => field["value"] = json!(format!("{code}._itemid")),
                Some(PERIOD_EDGE) => field["value"] = json!(format!("{code}._timeperiod")),
                _ => {}
            }
        }
        consumer
    };
    widgets.extend([
        consume("20", "6", "Shared supplier consumer", "PRIOD"),
        provide("40", "6", "LOCAL", &[1, 5]),
        consume("0", "12", "Independent local consumer", "LOCAL"),
    ]);
    pages.push(json!({"name":"Linked readings","display_period":"0","widgets":[]}));
    for (index, (shared, independent)) in [
        ("THIRD", "EXTRA"),
        ("FOURT", "OTHER"),
        ("FIFTH", "SPARE"),
        ("SIXTH", "FINAL"),
    ]
    .into_iter()
    .enumerate()
    {
        let page = index / 2 + 1;
        let row = index % 2 * 12 + if page == 1 { 6 } else { 0 };
        let next = (row + 6).to_string();
        let row = row.to_string();
        pages[page]["widgets"]
            .as_array_mut()
            .expect("group page")
            .extend([
                provide("0", &row, shared, &[0, 3, 5]),
                consume("20", &row, "First group consumer", shared),
                consume("40", &row, "Second group consumer", shared),
                provide("0", &next, independent, &[4, 6]),
                consume("20", &next, "Independent group consumer", independent),
            ]);
    }
}

async fn exercise_flow(lab: Option<Lab>, shape: Shape) {
    let expanded = shape != Shape::Original;
    let item_count = if expanded { 10 } else { 5 };
    let items = lab.as_ref().map_or_else(|| {
        (0..item_count).map(|i| {
            let host = (101 + i % 5).to_string();
            json!({"itemid":(201 + i).to_string(),"hostid":host,"key_":format!("synthetic.metric{i}"),
                "name":format!("Synthetic metric {i}"),"value_type":"3","units":"","templateid":"0",
                "status":"0","flags":"0","discoveryData":[],"hosts":[{"hostid":host,"name":format!("Synthetic {host}")}]})
        }).collect()
    }, |lab| lab.items[..item_count].to_vec());
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("HTTP client");
    let (username, password, name) =
        lab.as_ref()
            .map_or(("fixture", "fixture", "Linked Graph recovered"), |lab| {
                (
                    lab.username.as_str(),
                    lab.password.as_str(),
                    lab.name.as_str(),
                )
            });
    let source_name = format!("{name} source");
    let mut source_params = composition(&source_name, &items, false, true).dashboard;
    if expanded {
        expanded_source(&mut source_params, &items);
    }
    if matches!(shape, Shape::MultipleGroups | Shape::FourPages) {
        add_linked_groups(&mut source_params, &items);
    }
    if shape == Shape::FourPages {
        let last = source_params["pages"][2]["widgets"]
            .as_array_mut()
            .expect("linked groups")
            .split_off(5);
        source_params["pages"]
            .as_array_mut()
            .expect("pages")
            .push(json!({
                "name":"Fourth page","display_period":"0","widgets":last
            }));
    }
    let direct = if let Some(lab) = &lab {
        let url = lab.upstream.as_str();
        assert_eq!(
            rpc_call(&client, url, None, "apiinfo.version", json!({})).await,
            "8.0.0"
        );
        let login = json!({"username":username,"password":password});
        let author = rpc_call(&client, url, None, "user.login", login.clone()).await;
        let auditor = rpc_call(&client, url, None, "user.login", login).await;
        let source = rpc_call(
            &client,
            url,
            author.as_str(),
            "dashboard.create",
            source_params.clone(),
        )
        .await;
        rpc_call(&client, url, author.as_str(), "user.logout", json!([])).await;
        Some((url, auditor, source["dashboardids"][0].clone()))
    } else {
        None
    };
    let source = if let Some((url, token, id)) = &direct {
        read_dashboard(
            &client,
            url,
            token.as_str().expect("session"),
            id.as_str().expect("source"),
        )
        .await
    } else {
        assigned(source_params, 500)
    };
    let (page_count, widget_count, source_count, definitions, edges) = match shape {
        Shape::Original => (1, 3, 5, 2, 2),
        Shape::Expanded => (2, 7, 16, 2, 2),
        Shape::MultipleGroups => (3, 30, 38, 11, 30),
        Shape::FourPages => (4, 30, 38, 11, 30),
    };
    let fields = source["pages"]
        .as_array()
        .expect("source pages")
        .iter()
        .flat_map(|page| page["widgets"].as_array().expect("source widgets"))
        .flat_map(|widget| widget["fields"].as_array().expect("source fields"));
    let references = fields
        .filter_map(|field| field["name"].as_str())
        .filter(|name| *name == "reference" || name.ends_with("._reference"));
    let (providers, consumers): (Vec<_>, Vec<_>) =
        references.partition(|name| *name == "reference");
    assert_eq!((providers.len(), consumers.len()), (definitions, edges));
    let wire = Arc::new(Wire {
        lab: lab.clone(),
        source: source.clone(),
        inventory: Arc::new(Mutex::new(Rpc {
            items: items.clone(),
            dashboard: None,
            writes: 0,
            fault: Fault::None,
        })),
        created: Mutex::new(None),
        creates: AtomicUsize::new(0),
        updates: AtomicUsize::new(0),
        lose_response: AtomicBool::new(false),
        hide_reads: AtomicBool::new(false),
        partial_read: AtomicBool::new(false),
        missing_item: AtomicBool::new(false),
        dropped_item: item_id(items.last().expect("item")).to_owned(),
        remote_edit: Mutex::new(None),
        remote_renamed: AtomicBool::new(false),
        deny_edit: AtomicBool::new(false),
        other_linked_page: matches!(shape, Shape::MultipleGroups | Shape::FourPages)
            .then_some(page_count - 1),
        second_update_page: (shape == Shape::FourPages).then_some(page_count - 1),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listener");
    let address = format!("http://{}", listener.local_addr().expect("proxy address"));
    let router = Router::new()
        .route("/api_jsonrpc.php", post(wire_rpc))
        .with_state(wire.clone());
    let task = tokio::spawn(async move { axum::serve(listener, router).await.expect("proxy") });
    let mut app = App::start(default_script()).await;
    let profile = post_api(&app, "/api/connections", json!({
        "name":"Linked Graph test","address":address,"auth":{"method":"password","username":username},
        "trust":{"kind":"system"}
    }), StatusCode::CREATED).await;
    let connection = profile["local_id"].as_str().expect("connection");
    reconnect(&app, connection, password).await;
    let saved = copy_to_draft(
        &app,
        connection,
        source["dashboardid"].as_str().expect("source"),
        &items,
    )
    .await;
    let local_id = saved["local_id"].as_str().expect("draft");
    let root = format!("/api/drafts/{local_id}");
    let library_path = format!("/api/library/offline-dashboards/{local_id}");
    let dashboard = get_api(&app, &library_path).await;
    let local_pages = dashboard["bundle"]["project"]["root"]["pages"]
        .as_array()
        .expect("local pages");
    let page_ids: Vec<_> = local_pages.iter().map(|page| &page["id"]).collect();
    let draft_name = if shape == Shape::FourPages {
        "Distinct local draft"
    } else {
        name
    };
    let renamed = post_api(
        &app,
        &library_path,
        json!({
            "expected_revision":dashboard["revision"],"name":draft_name,"page_order":page_ids,
            "append_page_ids":[],"rotation":dashboard["bundle"]["project"]["root"]["rotation"],
        }),
        StatusCode::OK,
    )
    .await;
    app.reopen().await;
    assert_eq!(get_api(&app, &library_path).await, renamed);
    reconnect(&app, connection, password).await;
    bind(&app, &root, &renamed["revision"], &items, source_count).await;

    let create = post_api(&app, &format!("{root}/portable-publication/plan"), json!({
        "connection_id":connection,"revision":renamed["revision"],"name":name,"create_another":false
    }), StatusCode::OK).await;
    assert_eq!(create["plan"]["write_requests"], 1);
    assert_eq!(create["plan"]["api_method"], "dashboard.create");
    assert_eq!(create["plan"]["page_count"], page_count);
    assert_eq!(create["plan"]["widget_count"], widget_count);
    let confirm_path = format!("{root}/publication/confirm");
    let create_id = create["plan"]["plan_id"].as_str().expect("create plan");
    let confirmation = json!({
        "handle":create["handle"],"plan_id":create_id,"confirmed":true,"name":name
    });
    wire.lose_response.store(true, SeqCst);
    let lost = post_api(&app, &confirm_path, confirmation.clone(), StatusCode::OK).await;
    assert_eq!(lost["state"], "unknown_outcome", "{lost}");
    let (status, retry) = app.call("POST", &confirm_path, Some(confirmation)).await;
    assert!(status.is_client_error(), "{retry}");
    assert_eq!(wire.creates.load(SeqCst), 1);
    app.reopen().await;
    reconnect(&app, connection, password).await;
    wire.hide_reads.store(false, SeqCst);
    let deployments_path = format!("{root}/deployments");
    if expanded {
        wire.partial_read.store(true, SeqCst);
        let partial = post_api(
            &app,
            &format!("/api/publication/journal/{create_id}/reconcile"),
            json!({}),
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            partial["entry"]["state"], "manual_check_required",
            "{partial}"
        );
        assert_eq!(partial["entry"]["sends"], 1);
        assert_eq!(
            get_api(&app, &deployments_path).await["deployments"],
            json!([])
        );
        wire.partial_read.store(false, SeqCst);
    }
    reconcile(&app, create_id).await;
    let deployments = get_api(&app, &deployments_path).await;
    let deployment = &deployments["deployments"][0];
    assert_eq!(deployment["deployment_id"], create_id, "{deployments}");
    let dashboardid = deployment["dashboard"]["dashboardid"]
        .as_str()
        .expect("mapped dashboard");
    assert_ne!(source["dashboardid"], dashboardid);
    let audit = async || {
        if let Some((url, token, _)) = &direct {
            read_dashboard(
                &client,
                url,
                token.as_str().expect("audit session"),
                dashboardid,
            )
            .await
        } else {
            wire.created
                .lock()
                .expect("created")
                .clone()
                .expect("created dashboard")
        }
    };
    let before = audit().await;
    let page_path = format!(
        "{library_path}/pages/{}",
        page_ids[0].as_str().expect("page")
    );
    let page = get_api(&app, &page_path).await;
    let mapping = &deployment["dashboard"]["pages"];
    let mut expected = expected_copy(&source, &before, mapping, local_pages, name);
    assert_eq!(sort_observation(before), sort_observation(expected.clone()));

    let edited = edit_source(&app, &page_path, &page, "Metric overview 3").await;
    let edited = if let Some(index) = wire.second_update_page {
        let path = format!(
            "{library_path}/pages/{}",
            page_ids[index].as_str().expect("page ID")
        );
        let page = get_api(&app, &path).await;
        edit_source(&app, &path, &page, "Source FINAL").await
    } else {
        edited
    };
    app.reopen().await;
    let current = get_api(&app, &library_path).await;
    assert_eq!(current["revision"], edited["revision"]);
    reconnect(&app, connection, password).await;
    let revision = if shape == Shape::FourPages {
        let update_path = format!("{root}/portable-publication/update-plan");
        let blocked = async |revision: &Value| {
            let (status, response) = app
                .call(
                    "POST",
                    &update_path,
                    Some(json!({
                        "connection_id":connection,"revision":revision,
                        "intent":{"kind":"update_created","deployment_id":create_id}
                    })),
                )
                .await;
            assert!(status.is_client_error(), "{response}");
            assert_eq!(wire.updates.load(SeqCst), 0);
        };
        if lab.is_none() {
            let path = app.storage.path().join("deployments/typed-v2.json");
            let verified = std::fs::read(&path).expect("verified deployment file");
            let mut legacy: Value = serde_json::from_slice(&verified).expect("deployment file");
            assert_eq!(legacy[0]["created_from_draft_name"], draft_name);
            assert!(deployment.get("created_from_draft_name").is_none());
            // Read old links, while still requiring equal names for a row update.
            legacy[0]
                .as_object_mut()
                .expect("link")
                .remove("created_from_draft_name");
            std::fs::write(&path, legacy.to_string()).expect("old deployment fixture");
            assert_eq!(get_api(&app, &deployments_path).await, deployments);
            blocked(&current["revision"]).await;
            std::fs::write(&path, "[]").expect("missing deployment fixture");
            blocked(&current["revision"]).await;
            std::fs::write(&path, verified).expect("restore deployment fixture");
        }
        let rename = async |revision: &Value, title| {
            post_api(&app, &library_path, json!({
                "expected_revision":revision,"name":title,"page_order":page_ids,
                "append_page_ids":[],"rotation":current["bundle"]["project"]["root"]["rotation"],
            }), StatusCode::OK).await
        };
        // Even a rename to the actual target name is a local edit after Create.
        let renamed = rename(&current["revision"], name).await;
        blocked(&renamed["revision"]).await;
        let revision = rename(&renamed["revision"], draft_name).await["revision"].clone();
        wire.remote_renamed.store(true, SeqCst);
        blocked(&revision).await;
        wire.remote_renamed.store(false, SeqCst);
        revision
    } else {
        edited["revision"].clone()
    };
    bind(&app, &root, &revision, &items, source_count).await;
    let update_id = update_rebind(
        &mut app, &wire, &root, connection, password, &revision, create_id,
    )
    .await;
    let deployments = get_api(&app, &deployments_path).await;
    assert_eq!(
        deployments["deployments"][0]["last_operation_id"], update_id,
        "{deployments}"
    );
    assert_eq!(
        &deployments["deployments"][0]["dashboard"]["pages"],
        mapping
    );
    change_edge(&mut expected, ITEM_EDGE, "ITEMS._itemid");
    if let Some(index) = wire.second_update_page {
        change_edge_on_page(&mut expected, index, ITEM_EDGE, "FINAL._itemid");
    }
    assert_eq!(sort_observation(audit().await), sort_observation(expected));
    if let Some((url, token, source_id)) = &direct {
        let token = token.as_str().expect("audit session");
        assert_eq!(
            source,
            read_dashboard(&client, url, token, source_id.as_str().expect("source ID")).await
        );
        if matches!(shape, Shape::Expanded | Shape::FourPages) {
            let ids = json!([source_id, dashboardid]);
            let removed =
                rpc_call(&client, url, Some(token), "dashboard.delete", ids.clone()).await;
            assert_eq!(
                removed["dashboardids"]
                    .as_array()
                    .expect("deleted IDs")
                    .len(),
                2
            );
            assert_eq!(
                rpc_call(
                    &client,
                    url,
                    Some(token),
                    "dashboard.get",
                    json!({"dashboardids":ids})
                )
                .await,
                json!([]),
            );
        }
        rpc_call(&client, url, Some(token), "user.logout", json!([])).await;
    }
    post_api(
        &app,
        &format!("/api/connections/{connection}/disconnect"),
        json!({}),
        StatusCode::OK,
    )
    .await;
    task.abort();
}

fn expected_copy(
    source: &Value,
    before: &Value,
    mapping: &Value,
    local_pages: &[Value],
    name: &str,
) -> Value {
    let mut expected = source.clone();
    expected["name"] = json!(name);
    expected["dashboardid"] = before["dashboardid"].clone();
    assert_eq!(
        mapping.as_array().expect("mapped pages").len(),
        local_pages.len()
    );
    for (page_index, local) in local_pages.iter().enumerate() {
        let server = &before["pages"][page_index];
        let mapping = &mapping[page_index];
        let expected = &mut expected["pages"][page_index];
        assert_eq!(mapping["logical_id"], local["id"]);
        assert_eq!(mapping["dashboard_pageid"], server["dashboard_pageid"]);
        assert_ne!(server["dashboard_pageid"], expected["dashboard_pageid"]);
        expected["dashboard_pageid"] = server["dashboard_pageid"].clone();
        let widgets = local["widgets"].as_array().expect("draft widgets");
        assert_eq!(
            mapping["widgets"].as_array().expect("mapped widgets").len(),
            widgets.len()
        );
        for (index, widget) in widgets.iter().enumerate() {
            let remote = server["widgets"]
                .as_array()
                .expect("remote widgets")
                .iter()
                .find(|remote| {
                    ["x", "y"].iter().all(|key| {
                        remote[key]
                            .as_str()
                            .and_then(|value| value.parse::<u64>().ok())
                            == widget["layout"][key].as_u64()
                    })
                })
                .expect("geometry");
            let source_widget = expected["widgets"]
                .as_array_mut()
                .expect("source widgets")
                .iter_mut()
                .find(|widget| widget["x"] == remote["x"] && widget["y"] == remote["y"])
                .expect("source geometry");
            assert_eq!(mapping["widgets"][index]["logical_id"], widget["id"]);
            assert_eq!(mapping["widgets"][index]["widgetid"], remote["widgetid"]);
            assert_ne!(remote["widgetid"], source_widget["widgetid"]);
            source_widget["widgetid"] = remote["widgetid"].clone();
        }
    }
    assert_eq!(before["userid"], source["userid"]);
    assert_eq!(before["private"], "1");
    assert_eq!(before["users"], json!([]));
    assert_eq!(before["userGroups"], json!([]));
    expected
}

async fn edit_source(app: &App, path: &str, page: &Value, title: &str) -> Value {
    let widgets = page["bundle"]["project"]["root"]["widgets"]
        .as_array()
        .expect("draft widgets");
    let (index, row) = widgets
        .iter()
        .enumerate()
        .find_map(|(index, widget)| {
            let row = &page["copied_graph_rows"][widget["id"].as_str().expect("widget")];
            (row["state"] == "linked_item").then_some((index, row))
        })
        .expect("linked editor");
    let selected = row["sources"]
        .as_array()
        .expect("available providers")
        .iter()
        .find(|provider| provider["title"] == title)
        .expect("second provider");
    let lease = post_api(
        app,
        &format!("{path}/edit-session"),
        json!({"take_over":false}),
        StatusCode::OK,
    )
    .await;
    let mut edit = json!({"expected_revision":page["revision"],"page":{
        "name":page["bundle"]["project"]["root"]["name"],"catalogs":page["catalog_versions"],
        "roles":page["bundle"]["project"]["roles"],"widgets":widgets.iter().map(|widget| {
            json!({"kind":"preserved","widget_id":widget["id"],"layout":widget["layout"]})
        }).collect::<Vec<_>>(),
    }});
    edit["page"]["widgets"][index]["graph_item_source_widget_id"] = selected["widget_id"].clone();
    let (status, edited) = app
        .editor_call(path, lease["token"].as_str().expect("lease"), edit)
        .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    edited
}

async fn update_rebind(
    app: &mut App,
    wire: &Wire,
    root: &str,
    connection: &str,
    password: &str,
    revision: &Value,
    deployment: &str,
) -> String {
    let plan_path = format!("{root}/portable-publication/update-plan");
    let confirm_path = format!("{root}/publication/confirm");
    let update_input = json!({"connection_id":connection,"revision":revision,
        "intent":{"kind":"update_created","deployment_id":deployment}});
    if wire.second_update_page.is_some() {
        let plan = post_api(app, &plan_path, update_input.clone(), StatusCode::OK).await;
        wire.remote_renamed.store(true, SeqCst);
        let blocked = post_api(
            app,
            &confirm_path,
            json!({
                "handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true
            }),
            StatusCode::OK,
        )
        .await;
        wire.remote_renamed.store(false, SeqCst);
        assert_eq!(blocked["state"], "conflict", "{blocked}");
        let id = blocked["operation_id"]
            .as_str()
            .expect("conflict operation");
        assert_eq!(
            get_api(app, &format!("/api/publication/journal/{id}")).await["sends"],
            0
        );
        let plan = post_api(app, &plan_path, update_input.clone(), StatusCode::OK).await;
        wire.deny_edit.store(true, SeqCst);
        let blocked = post_api(
            app,
            &confirm_path,
            json!({
                "handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true
            }),
            StatusCode::OK,
        )
        .await;
        wire.deny_edit.store(false, SeqCst);
        assert_eq!(blocked["state"], "failed_before_send", "{blocked}");
        let id = blocked["operation_id"]
            .as_str()
            .expect("permission failure operation");
        assert_eq!(
            get_api(app, &format!("/api/publication/journal/{id}")).await["sends"],
            0
        );
    }
    let conflicts = [
        Some((0, ITEM_EDGE, "OTHER._itemid")),
        Some((0, PERIOD_EDGE, "PRIOD._itemid")),
        wire.other_linked_page
            .map(|page| (page, ITEM_EDGE, "FINAL._itemid")),
        wire.other_linked_page
            .map(|page| (page, ITEM_EDGE, "PRIOD._itemid")),
    ];
    for (page, field, value) in conflicts.into_iter().flatten() {
        let plan = post_api(app, &plan_path, update_input.clone(), StatusCode::OK).await;
        *wire.remote_edit.lock().expect("edit") = Some((page, field, value));
        let blocked = post_api(
            app,
            &confirm_path,
            json!({
                "handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true
            }),
            StatusCode::OK,
        )
        .await;
        *wire.remote_edit.lock().expect("edit") = None;
        assert_eq!(blocked["state"], "conflict", "{blocked}");
        let id = blocked["operation_id"]
            .as_str()
            .expect("conflict operation");
        assert_eq!(
            get_api(app, &format!("/api/publication/journal/{id}")).await["sends"],
            0
        );
    }
    let plan = post_api(app, &plan_path, update_input.clone(), StatusCode::OK).await;
    wire.missing_item.store(true, SeqCst);
    let blocked = post_api(
        app,
        &confirm_path,
        json!({
            "handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true
        }),
        StatusCode::CONFLICT,
    )
    .await;
    wire.missing_item.store(false, SeqCst);
    assert_eq!(blocked["code"], "portable_lld_review_invalid", "{blocked}");
    assert_eq!(wire.updates.load(SeqCst), 0);
    let plan = post_api(app, &plan_path, update_input.clone(), StatusCode::OK).await;
    let update_id = plan["plan"]["plan_id"].as_str().expect("update plan");
    let changes = plan["plan"]["changes"].as_array().expect("diff");
    assert_eq!(
        changes.len(),
        1 + usize::from(wire.second_update_page.is_some())
    );
    assert_eq!(changes[0]["name"], ITEM_EDGE);
    assert_eq!(changes[0]["before"], "PRIOD._itemid");
    assert_eq!(changes[0]["after"], "ITEMS._itemid");
    if wire.second_update_page.is_some() {
        assert_eq!(changes[1]["name"], ITEM_EDGE);
        assert_eq!(changes[1]["before"], "SIXTH._itemid");
        assert_eq!(changes[1]["after"], "FINAL._itemid");
    }
    let confirmation = json!({
        "handle":plan["handle"],"plan_id":update_id,"confirmed":true
    });
    wire.lose_response.store(true, SeqCst);
    let lost = post_api(app, &confirm_path, confirmation.clone(), StatusCode::OK).await;
    assert_eq!(lost["state"], "unknown_outcome", "{lost}");
    let (status, retry) = app.call("POST", &confirm_path, Some(confirmation)).await;
    assert!(status.is_client_error(), "{retry}");
    app.reopen().await;
    reconnect(app, connection, password).await;
    wire.hide_reads.store(false, SeqCst);
    reconcile(app, update_id).await;
    assert_eq!(wire.creates.load(SeqCst), 1);
    assert_eq!(wire.updates.load(SeqCst), 1);
    update_id.to_owned()
}
