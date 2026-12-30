// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use super::{App, Json, Router, State, StatusCode, Value, default_script, json, post};
use axum::http::HeaderMap;
use std::sync::{Arc, Mutex};
use zdashstitch_application::offline_dashboards::OfflineDashboardStore;

#[path = "ordinary_graph/widget_links.rs"]
mod widget_links;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    PartialItems,
    Access,
    Target,
    Sibling,
    Acl,
    Version,
}

struct Rpc {
    items: Vec<Value>,
    dashboard: Option<Value>,
    writes: usize,
    fault: Fault,
}

#[derive(Clone)]
struct Lab {
    upstream: reqwest::Url,
    client: reqwest::Client,
    items: Vec<Value>,
    name: String,
    username: String,
    password: String,
}

async fn forward(
    State((lab, fixture)): State<(Lab, Arc<Mutex<Rpc>>)>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    match body["method"].as_str().expect("RPC method") {
        "dashboard.create" => {
            assert_eq!(body["params"]["name"], lab.name);
            assert_eq!(body["params"]["private"], "1");
            fixture.lock().expect("fixture").writes += 1;
        }
        "dashboard.update" => {
            let params = &body["params"];
            assert_eq!(params.as_object().expect("update params").len(), 2);
            assert_eq!(params["pages"][0].as_object().expect("other page").len(), 1);
            let widgets = params["pages"][1]["widgets"]
                .as_array()
                .expect("edited page");
            assert_eq!(widgets.len(), 2);
            assert_eq!(
                widgets
                    .iter()
                    .filter(|widget| widget.get("fields").is_some())
                    .count(),
                1
            );
            fixture.lock().expect("fixture").writes += 1;
        }
        _ => {}
    }
    let mut request = lab.client.post(lab.upstream).json(&body);
    if let Some(auth) = headers.get("authorization") {
        request = request.header("authorization", auth);
    }
    let response = request
        .send()
        .await
        .expect("lab RPC")
        .json()
        .await
        .expect("lab JSON-RPC response");
    Json(response)
}

async fn rpc(State(state): State<Arc<Mutex<Rpc>>>, Json(body): Json<Value>) -> Json<Value> {
    let mut state = state.lock().expect("RPC state");
    let params = &body["params"];
    let includes = |key: &str, value: &Value| {
        params[key]
            .as_array()
            .is_none_or(|values| values.contains(value))
    };
    let result = match body["method"].as_str().expect("method") {
        "apiinfo.version" => json!(if state.fault == Fault::Version {
            "8.0.1"
        } else {
            "8.0.0"
        }),
        "user.login" => json!("synthetic-session"),
        "user.get" => json!([{"userid":"3"}]),
        "hostgroup.get" | "templategroup.get" | "template.get" | "graph.get" | "usergroup.get" => {
            assert_eq!(params["limit"], 1);
            json!([])
        }
        "user.checkAuthentication" => {
            json!({"userid":"3","roleid":"9","type":2,"username":"fixture"})
        }
        "user.logout" => json!(true),
        "role.get" => json!([{"roleid":"9","type":"2","rules":{"api.access":"1","api.mode":"0",
            "api":[],"actions":[{"name":"edit_dashboards","status":"1"}]}}]),
        "host.get" => json!(
            (101..=105)
                .map(|id| id.to_string())
                .filter(|id| includes("hostids", &json!(id)))
                .map(|id| json!({"hostid":id,"host":format!("synthetic-{id}"),
                "name":format!("Synthetic {id}"),"status":"0"}))
                .collect::<Vec<_>>()
        ),
        "item.get" => {
            let mut rows: Vec<_> = state
                .items
                .iter()
                .filter(|item| {
                    includes("itemids", &item["itemid"])
                        && includes("hostids", &item["hostid"])
                        && ["key_", "name"].iter().all(|field| {
                            params["filter"]
                                .get(field)
                                .is_none_or(|value| item[field] == *value)
                        })
                })
                .collect();
            if params["countOutput"] == true {
                json!(rows.len().to_string())
            } else {
                if state.fault == Fault::PartialItems
                    && params["output"]
                        == json!([
                            "itemid",
                            "hostid",
                            "key_",
                            "value_type",
                            "units",
                            "status",
                            "flags"
                        ])
                {
                    rows.retain(|row| row["itemid"] != "205");
                }
                json!(rows)
            }
        }
        "dashboard.get" if params["editable"] == true && state.fault == Fault::Access => json!([]),
        "dashboard.get" => {
            let mut dashboard = state.dashboard.clone().filter(|dashboard| {
                includes("dashboardids", &dashboard["dashboardid"])
                    && params["filter"]["name"]
                        .as_array()
                        .is_none_or(|names| names.contains(&dashboard["name"]))
            });
            if state.fault == Fault::Target
                && let Some(dashboard) = &mut dashboard
            {
                dashboard["pages"][0]["name"] = json!("Edited elsewhere");
            }
            if let Some(dashboard) = &mut dashboard {
                match state.fault {
                    Fault::Sibling => {
                        dashboard["pages"][1]["widgets"][1]["x"] = json!("20");
                    }
                    Fault::Acl => dashboard["users"] = json!([{"userid":"90","permission":"2"}]),
                    _ => {}
                }
            }
            json!(dashboard.into_iter().collect::<Vec<_>>())
        }
        "dashboard.create" => {
            assert!(state.dashboard.is_none());
            assert_eq!(params["private"], "1");
            let mut dashboard = params.clone();
            dashboard["dashboardid"] = json!("400");
            dashboard["userid"] = json!("3");
            dashboard["users"] = json!([]);
            dashboard["userGroups"] = json!([]);
            for (page_index, page) in dashboard["pages"]
                .as_array_mut()
                .expect("pages")
                .iter_mut()
                .enumerate()
            {
                page["dashboard_pageid"] = json!((401 + page_index).to_string());
                for (index, widget) in page["widgets"]
                    .as_array_mut()
                    .expect("widgets")
                    .iter_mut()
                    .enumerate()
                {
                    widget["widgetid"] = json!((410 + page_index * 10 + index).to_string());
                    widget["fields"].as_array_mut().expect("fields").reverse();
                }
            }
            state.dashboard = Some(dashboard);
            state.writes += 1;
            json!({"dashboardids":["400"]})
        }
        "dashboard.update" => {
            assert_eq!(params["dashboardid"], "400");
            assert_eq!(params["pages"][0]["dashboard_pageid"], "401");
            for key in ["userid", "private", "users", "userGroups"] {
                assert!(params.get(key).is_none());
            }
            let dashboard = state.dashboard.as_mut().expect("created dashboard");
            if dashboard["pages"].as_array().expect("pages").len() == 2 {
                assert_eq!(params["pages"][0], json!({"dashboard_pageid":"401"}));
                assert_eq!(params["pages"][1]["dashboard_pageid"], "402");
                assert_eq!(params["pages"][1]["widgets"][1], json!({"widgetid":"421"}));
                assert!(params.get("name").is_none());
                let patch = &params["pages"][1]["widgets"][0];
                assert_eq!(patch.as_object().expect("widget patch").len(), 3);
                assert_eq!(patch["widgetid"], "420");
                let widget = &mut dashboard["pages"][1]["widgets"][0];
                widget["name"] = patch["name"].clone();
                widget["fields"] = patch["fields"].clone();
                widget["fields"].as_array_mut().expect("fields").reverse();
            } else {
                assert_eq!(params["pages"][0]["widgets"][0]["widgetid"], "410");
                dashboard["name"] = params["name"].clone();
                dashboard["pages"][0]["name"] = params["pages"][0]["name"].clone();
                let mut widget = params["pages"][0]["widgets"][0].clone();
                widget["fields"].as_array_mut().expect("fields").reverse();
                dashboard["pages"][0]["widgets"][0] = widget;
            }
            state.writes += 1;
            json!({"dashboardids":["400"]})
        }
        method => panic!("unexpected RPC {method}"),
    };
    Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result}))
}

async fn post_api(app: &App, path: &str, body: Value, expected: StatusCode) -> Value {
    let (status, response) = app.call("POST", path, Some(body)).await;
    assert_eq!(status, expected, "{path}: {response}");
    response
}

#[tokio::test]
async fn ordinary_graph_create_and_update_recheck_large_explicit_inventory() {
    ordinary_graph_update(false, false, None).await;
}

#[tokio::test]
async fn ordinary_graph_linked_update_preserves_siblings() {
    ordinary_graph_update(true, false, None).await;
}

#[tokio::test]
async fn ordinary_graph_linked_update_preserves_item_cards() {
    ordinary_graph_update(true, true, None).await;
}

#[tokio::test]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and dedicated ordinary items"]
async fn lab_z80_ordinary_graph_linked_update_preserves_siblings() {
    lab_ordinary_graph_update(false).await;
}

#[tokio::test]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and dedicated ordinary items"]
async fn lab_z80_ordinary_graph_linked_update_preserves_item_cards() {
    lab_ordinary_graph_update(true).await;
}

async fn lab_ordinary_graph_update(mixed: bool) {
    ordinary_graph_update(true, mixed, Some(ordinary_lab_settings())).await;
}

fn ordinary_lab_settings() -> Lab {
    let env = |name| std::env::var(name).expect("laboratory environment");
    assert_eq!(env("ZDS_ORDINARY_LINKED_ACK"), "z80-private-update");
    let upstream = reqwest::Url::parse(&env("ZDS_ORDINARY_LINKED_URL")).expect("lab URL");
    assert_eq!(upstream.host_str(), Some("127.0.0.1"));
    assert!(upstream.username().is_empty() && upstream.password().is_none());
    assert!(upstream.path().ends_with("/api_jsonrpc.php"));
    let name = env("ZDS_ORDINARY_LINKED_NAME");
    assert!(name.starts_with("ZDashstitch Z80 ordinary linked "));
    let items =
        serde_json::from_str::<Vec<Value>>(&env("ZDS_ORDINARY_LINKED_ITEMS")).expect("lab items");
    assert_eq!(items.len(), 10);
    Lab {
        upstream,
        client: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("lab client"),
        items,
        name,
        username: env("ZDS_ORDINARY_LINKED_USER"),
        password: env("ZDS_ORDINARY_LINKED_PASSWORD"),
    }
}

async fn ordinary_graph_update(multi: bool, mixed: bool, lab: Option<Lab>) {
    let items: Vec<_> = (0..10).map(|index| json!({
        "itemid":(201 + index).to_string(),"hostid":(101 + if mixed && index < 7 {index % 2} else {index % 5}).to_string(),
        "key_":format!("synthetic.metric{index}"),"name":format!("Synthetic metric {index}"),
            "value_type":"3","units":"","templateid":"0","status":"0","state":"0","flags":"0","discoveryData":[],
            "hosts":[{"hostid":(101 + if mixed && index < 7 {index % 2} else {index % 5}).to_string(),"name":format!("Synthetic {}", 101 + if mixed && index < 7 {index % 2} else {index % 5})}]
    })).collect();
    let items = lab.as_ref().map_or(items, |lab| lab.items.clone());
    let fixture = Arc::new(Mutex::new(Rpc {
        items: items.clone(),
        dashboard: None,
        writes: 0,
        fault: Fault::None,
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("test listener");
    let endpoint = listener.local_addr().expect("test endpoint");
    let router = if let Some(lab) = &lab {
        Router::new()
            .route("/api_jsonrpc.php", post(forward))
            .with_state((lab.clone(), fixture.clone()))
    } else {
        Router::new()
            .route("/api_jsonrpc.php", post(rpc))
            .with_state(fixture.clone())
    };
    tokio::spawn(async move {
        axum::serve(listener, router).await.expect("RPC server");
    });
    let app = App::start(default_script()).await;
    let username = lab.as_ref().map_or("fixture", |lab| lab.username.as_str());
    let password = lab.as_ref().map_or("fixture", |lab| lab.password.as_str());
    let name = lab.as_ref().map_or("Graph", |lab| lab.name.as_str());
    let profile = post_api(
        &app,
        "/api/connections",
        json!({
            "name":"Synthetic Graph","address":format!("http://{endpoint}"),
            "auth":{"method":"password","username":username},"trust":{"kind":"system"}
        }),
        StatusCode::CREATED,
    )
    .await;
    let connection = profile["local_id"].as_str().expect("profile");
    let connection_path = format!("/api/connections/{connection}");
    let connected = post_api(
        &app,
        &format!("{connection_path}/connect"),
        json!({"secret":password}),
        StatusCode::OK,
    )
    .await;
    assert!(
        app.connections
            .service()
            .expect("connections")
            .lock()
            .await
            .reader()
            .is_some(),
        "connection outcome: {connected}"
    );
    post_api(
        &app,
        &format!("{connection_path}/enable-writes"),
        json!({"confirmed":true}),
        StatusCode::OK,
    )
    .await;

    let hosts = |index: usize| {
        let host_id = &items[index]["hostid"];
        json!({"role":"targets","selection":"slot","slot_id":format!("node-{}", host_id.as_str().expect("host ID"))})
    };
    let series: Vec<_> = (0..8).map(|index| json!({
        "metric":{"catalog":"fixture","metric":format!("metric-{index}")},"hosts":hosts(index)
    })).collect();
    let metrics: Vec<_> = items.iter().enumerate().map(|(index, item)| json!({
        "id":format!("metric-{index}"),"name":item["name"],"selector":{"kind":"key","value":item["key_"]},
        "value_type":"numeric_unsigned","origin":"host_item","units":""
    })).collect();
    let slots: std::collections::BTreeSet<_> = items
        .iter()
        .map(|item| format!("node-{}", item["hostid"].as_str().expect("host ID")))
        .collect();
    let roles = json!({"targets":{"cardinality":"many","slots":slots}});
    let page_index = usize::from(multi);
    let sibling = |id, x| {
        json!({
            "type":"graph","id":id,"title":"Retained","expansion":"series_per_host",
            "series":series[..2],"layout":{"mode":"fixed","x":x,"y":0,"w":18,"h":4}
        })
    };
    let first = json!({"type":"graph","id":"graph","title":"Graph","expansion":"series_per_host",
        "series":if mixed { &series[4..6] } else { &series[..] },"layout":{"mode":"fixed","x":0,"y":0,"w":18,"h":4}});
    let card = |id, index, x| {
        json!({
            "type":"item_value","id":id,"title":"Card","expansion":"single",
            "metric":{"catalog":"fixture","metric":format!("metric-{index}")},"hosts":hosts(index),
            "layout":{"mode":"fixed","x":x,"y":0,"w":12,"h":4}
        })
    };
    let pages = if mixed {
        json!([
            {"id":"previous","name":"Retained page","widgets":[sibling("retained-page-graph", 0),card("card-a",2,18),card("card-b",3,30)]},
            {"id":"page","name":"Graph","widgets":[first,card("retained-card",6,18)]}
        ])
    } else if multi {
        json!([
            {"id":"previous","name":"Retained page","widgets":[sibling("retained-page-graph", 0)]},
            {"id":"page","name":"Graph","widgets":[first,sibling("retained-graph", 18)]}
        ])
    } else {
        json!([{"id":"page","name":"Graph","widgets":[first]}])
    };
    let draft = serde_json::from_value(json!({"project":{
        "format":"zdashstitch.project/v5","project_id":"synthetic-graph","kind":"dashboard",
        "provenance":{"kind":"local"},"declared_compatibility":{"minimum":"8.0.0"},
        "catalogs":[{"id":"fixture","file":"metrics/fixture.yaml"}],"roles":roles,
        "root":{"id":"synthetic-graph","kind":"global","name":name,"pages":pages}
    },"catalogs":{"fixture":{"format":"zdashstitch.metrics/v1","catalog_id":"fixture",
        "export_profile":"portable_with_public_keys","source":{"kind":"manual"},"metrics":metrics,"diagnostics":[]}}}))
        .expect("project fixture");
    let store = OfflineDashboardStore::new(app.storage.path().into());
    let draft = store.save_imported(draft).expect("save fixture");
    let root = format!("/api/drafts/{}", draft.local_id);
    let bind = async |revision, page_index, widget_index, order: &[usize]| {
        for (field_index, &index) in order.iter().enumerate() {
            let item = &items[index];
            let review = json!({"revision":revision,"page_index":page_index,"widget_index":widget_index,
                                "field_index":field_index,"hostid":item["hostid"]});
            let choice = post_api(
                &app,
                &format!("{root}/portable-lld-review"),
                review.clone(),
                StatusCode::OK,
            )
            .await;
            post_api(
                &app,
                &format!("{root}/portable-lld-confirm"),
                json!({
                    "review":review,"itemid":item["itemid"],"fingerprint":choice["fingerprint"]
                }),
                StatusCode::OK,
            )
            .await;
        }
    };
    let bindings = async |revision, order: &[usize]| {
        bind(revision, page_index, 0, order).await;
        if multi {
            bind(revision, 0, 0, &[0, 1]).await;
            if mixed {
                bind(revision, 0, 1, &[2]).await;
                bind(revision, 0, 2, &[3]).await;
                bind(revision, 1, 1, &[6]).await;
            } else {
                bind(revision, 1, 1, &[0, 1]).await;
            }
        }
    };
    let confirm = async |plan: &Value, name: Option<&str>| {
        let mut body =
            json!({"handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true});
        if let Some(name) = name {
            body["name"] = json!(name);
        }
        app.call("POST", &format!("{root}/publication/confirm"), Some(body))
            .await
    };
    let create = async || {
        post_api(
            &app,
            &format!("{root}/portable-publication/plan"),
            json!({
                "connection_id":connection,"revision":draft.revision,"name":name
            }),
            StatusCode::OK,
        )
        .await
    };
    let initial_order: Vec<_> = if mixed { vec![4, 5] } else { (0..8).collect() };
    bindings(draft.revision, &initial_order).await;
    if lab.is_none() {
        let stale = create().await;
        fixture.lock().expect("RPC state").fault = Fault::PartialItems;
        let (status, refusal) = confirm(&stale, Some(name)).await;
        assert!(
            (status == StatusCode::CONFLICT && refusal["code"] == "portable_lld_review_changed")
                || (status == StatusCode::OK && refusal["state"] == "failed_before_send"),
            "{refusal}"
        );
        fixture.lock().expect("RPC state").fault = Fault::None;
        assert_eq!(fixture.lock().expect("RPC state").writes, 0);
    }
    let (status, created) = confirm(&create().await, Some(name)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["state"], "verified", "{created}");
    let (_, deployment) = app.call("GET", &format!("{root}/deployments"), None).await;
    let link = &deployment["deployments"][0];
    let dashboardid = link["dashboard"]["dashboardid"]
        .as_str()
        .expect("dashboard ID");
    let widgetid = link["dashboard"]["pages"][page_index]["widgets"][0]["widgetid"]
        .as_str()
        .expect("graph ID");
    let audit = async || {
        let service = app.connections.service().expect("connections");
        let service = service.lock().await;
        let reader = service.reader().expect("reader");
        assert_eq!(reader.capabilities().version.to_string(), "8.0.0");
        let dashboard = reader
            .dashboard_snapshot(connection, dashboardid)
            .await
            .expect("audit read")
            .expect("audit dashboard");
        assert_eq!(
            dashboard.raw_api_document()["userid"],
            reader.identity().account_userid()
        );
        zdashstitch_zabbix::canonical_document(dashboard.raw_api_document())
    };
    let check_rows = |dashboard: &Value, order: &[usize]| {
        assert_eq!(dashboard["private"], "1");
        assert_eq!(dashboard["users"], json!([]));
        assert_eq!(dashboard["userGroups"], json!([]));
        let widget = dashboard["pages"][page_index]["widgets"]
            .as_array()
            .expect("widgets")
            .iter()
            .find(|widget| widget["widgetid"] == widgetid)
            .expect("retained graph ID");
        let fields = widget["fields"].as_array().expect("fields");
        assert_eq!(fields.len(), 1 + order.len() * 2);
        for (row, &index) in order.iter().enumerate() {
            assert!(
                fields
                    .iter()
                    .any(|field| field["name"] == format!("ds.0.itemids.{row}")
                        && field["value"] == items[index]["itemid"])
            );
        }
    };
    let baseline = audit().await;
    check_rows(&baseline, &initial_order);
    let mut current = draft.revision;
    for (iteration, updated_order) in [&[9, 8, 7, 6, 5, 4, 3, 2, 1][..], &[5, 0][..]]
        .into_iter()
        .enumerate()
    {
        let choices: Vec<_> = updated_order.iter().map(|&index| json!({
            "catalog_id":"fixture","metric_id":format!("metric-{index}"),"hosts":hosts(index),"color":"#654321"
        })).collect();
        let mut widgets = vec![json!({"kind":"graph",
              "widget_id":"graph","title":format!("Graph update {iteration}"),"metrics":choices,
              "layout":{"mode":"fixed","x":0,"y":0,"w":18,"h":4}})];
        if mixed {
            widgets.push(json!({"kind":"item_value","widget_id":"retained-card","title":"Card",
                "expansion":"single","metric":{"catalog_id":"fixture","metric_id":"metric-6"},"hosts":hosts(6),
                "layout":{"mode":"fixed","x":18,"y":0,"w":12,"h":4}}));
        } else if multi {
            let metrics: Vec<_> = (0..2).map(|index| json!({
                "catalog_id":"fixture","metric_id":format!("metric-{index}"),"hosts":hosts(index)
            })).collect();
            widgets.push(
                json!({"kind":"graph","widget_id":"retained-graph","title":"Retained",
                "metrics":metrics,"layout":{"mode":"fixed","x":18,"y":0,"w":18,"h":4}}),
            );
        }
        let edit = serde_json::from_value(json!({"expected_revision":current,"page":{
            "name":"Graph","catalogs":draft.catalog_versions,"roles":roles,"widgets":widgets
        }}))
        .expect("edit");
        let page_id = &link["dashboard"]["pages"][page_index]["logical_id"]
            .as_str()
            .expect("page ID");
        store
            .update_page(&draft.local_id, page_id, edit)
            .expect("save edit");
        current = store
            .get(&draft.local_id)
            .expect("draft")
            .expect("present")
            .revision;
        bindings(current, updated_order).await;
        let update = async || {
            post_api(&app, &format!("{root}/portable-publication/update-plan"), json!({
            "connection_id":connection,"revision":current,"intent":{"kind":"update_created","deployment_id":link["deployment_id"]}
        }), StatusCode::OK).await
        };
        if iteration == 0 && lab.is_none() {
            let mut faults = vec![
                (Fault::Access, "failed_before_send"),
                (Fault::Target, "conflict"),
                (Fault::Version, "failed_before_send"),
                (Fault::PartialItems, "failed_before_send"),
            ];
            if multi {
                faults.extend([(Fault::Sibling, "conflict"), (Fault::Acl, "conflict")]);
            }
            for (fault, outcome) in faults {
                let plan = update().await;
                fixture.lock().expect("RPC state").fault = fault;
                let (status, refusal) = confirm(&plan, None).await;
                assert!(
                    (status == StatusCode::OK && refusal["state"] == outcome)
                        || (matches!(fault, Fault::PartialItems | Fault::Version)
                            && status == StatusCode::CONFLICT
                            && refusal["code"] == "portable_lld_review_changed"),
                    "{fault:?}: {refusal}"
                );
                fixture.lock().expect("RPC state").fault = Fault::None;
                assert_eq!(fixture.lock().expect("RPC state").writes, 1);
            }
        }
        let plan = update().await;
        if iteration == 1 {
            assert!(
                plan["plan"]["changes"]
                    .as_array()
                    .expect("changes")
                    .iter()
                    .any(|change| {
                        change["name"] == "ds.0.itemids.8"
                            && change["before"].is_string()
                            && change["after"] == ""
                    })
            );
        }
        let (status, updated) = confirm(&plan, None).await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["state"], "verified", "{updated}");
        let observed = audit().await;
        check_rows(&observed, updated_order);
        if multi {
            let mask_changed_graph = |mut dashboard: Value| {
                let widget = dashboard["pages"][page_index]["widgets"]
                    .as_array_mut()
                    .expect("widgets")
                    .iter_mut()
                    .find(|widget| widget["widgetid"] == widgetid)
                    .expect("retained graph ID");
                widget["fields"] = Value::Null;
                widget["name"] = Value::Null;
                dashboard
            };
            assert_eq!(
                mask_changed_graph(observed),
                mask_changed_graph(baseline.clone())
            );
        }
        assert_eq!(fixture.lock().expect("RPC state").writes, iteration + 2);
    }
}
