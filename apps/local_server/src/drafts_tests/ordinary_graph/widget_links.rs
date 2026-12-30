// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use super::*;
use zdashstitch_zabbix::{VersionedDashboardSnapshot, canonical_document};

#[path = "create_rebind.rs"]
mod create_rebind;

const DEPLOYMENT: &str = "zds-linked-graph-fixture";
const EDITED_PAGE: usize = 0;
const EDITED_WIDGET: usize = 0;
const ITEM_CONSUMER: usize = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Observation {
    Normal,
    Reordered,
    SourceDrift,
    PeriodDriftAfterSend,
}

struct TestState {
    dashboard: Option<Value>,
    updates: usize,
    dashboardid: Option<String>,
    observation: Observation,
}

#[derive(Clone)]
struct Endpoint {
    lab: Option<Lab>,
    inventory: Arc<Mutex<Rpc>>,
    fixture: Arc<Mutex<TestState>>,
    page_count: usize,
    widget_count: usize,
    edited_widget: usize,
}

fn fields_mut(widget: &mut Value) -> &mut Vec<Value> {
    widget["fields"].as_array_mut().expect("widget fields")
}

fn normalized_observation(mut dashboard: Value, observation: Observation, sent: bool) -> Value {
    match observation {
        Observation::Reordered => {
            for page in dashboard["pages"].as_array_mut().expect("pages") {
                let widgets = page["widgets"].as_array_mut().expect("widgets");
                widgets.reverse();
                for widget in widgets {
                    fields_mut(widget).reverse();
                }
            }
        }
        Observation::SourceDrift => {
            let consumer = &mut dashboard["pages"][0]["widgets"][1];
            fields_mut(consumer)
                .iter_mut()
                .find(|field| field["name"] == "ds.0.itemids.0._reference")
                .expect("source edge")["value"] = json!("OTHER._itemid");
        }
        Observation::PeriodDriftAfterSend if sent => {
            let consumer = &mut dashboard["pages"][0]["widgets"][1];
            fields_mut(consumer)
                .iter_mut()
                .find(|field| field["name"] == "time_period._reference")
                .expect("period edge")["value"] = json!("OTHER._timeperiod");
        }
        _ => {}
    }
    dashboard
}

async fn endpoint(
    State(state): State<Endpoint>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    let method = body["method"].as_str().expect("method");
    let params = &body["params"];
    if method == "dashboard.update" {
        let mut fixture = state.fixture.lock().expect("fixture");
        assert_eq!(
            params["dashboardid"].as_str(),
            fixture.dashboardid.as_deref()
        );
        assert_eq!(params.as_object().expect("params").len(), 2);
        let pages = params["pages"].as_array().expect("pages");
        assert_eq!(pages.len(), state.page_count);
        assert!(
            pages[1..]
                .iter()
                .all(|page| page.as_object().expect("page").len() == 1)
        );
        let widgets = pages[EDITED_PAGE]["widgets"].as_array().expect("widgets");
        assert_eq!(widgets.len(), state.widget_count);
        assert_eq!(
            widgets
                .iter()
                .filter(|widget| widget.get("fields").is_some())
                .count(),
            1
        );
        fixture.updates += 1;
    }
    if let Some(lab) = &state.lab {
        if method == "dashboard.create" {
            assert_eq!(params["name"], lab.name);
            assert_eq!(params["private"], "1");
            assert!(state.fixture.lock().expect("fixture").dashboardid.is_none());
        }
        let mut request = lab.client.post(lab.upstream.clone()).json(&body);
        if let Some(auth) = headers.get("authorization") {
            request = request.header("authorization", auth);
        }
        let response: Value = request
            .send()
            .await
            .expect("lab request")
            .json()
            .await
            .expect("lab JSON-RPC");
        return Json(response);
    }
    let result = match method {
        "dashboard.create" => {
            let mut fixture = state.fixture.lock().expect("fixture");
            assert!(fixture.dashboard.is_none());
            let mut dashboard = params.clone();
            dashboard["dashboardid"] = json!("400");
            dashboard["userid"] = json!("3");
            dashboard["users"] = json!([{"userid":"90","permission":"2"}]);
            dashboard["userGroups"] = json!([{"usrgrpid":"91","permission":"3"}]);
            for (p, page) in dashboard["pages"]
                .as_array_mut()
                .expect("pages")
                .iter_mut()
                .enumerate()
            {
                page["dashboard_pageid"] = json!((401 + p).to_string());
                for (i, widget) in page["widgets"]
                    .as_array_mut()
                    .expect("widgets")
                    .iter_mut()
                    .enumerate()
                {
                    widget["widgetid"] = json!((500 + p * 20 + i).to_string());
                }
            }
            fixture.dashboard = Some(dashboard);
            json!({"dashboardids":["400"]})
        }
        "dashboard.update" => {
            let mut fixture = state.fixture.lock().expect("fixture");
            let current = fixture.dashboard.as_mut().expect("dashboard");
            let old = &mut current["pages"][EDITED_PAGE]["widgets"][state.edited_widget];
            let patch = params["pages"][EDITED_PAGE]["widgets"]
                .as_array()
                .expect("widgets")
                .iter()
                .find(|widget| widget.get("fields").is_some())
                .expect("widget patch");
            assert_eq!(patch["widgetid"], old["widgetid"]);
            old["fields"] = patch["fields"].clone();
            json!({"dashboardids":["400"]})
        }
        "dashboard.get" => {
            let fixture = state.fixture.lock().expect("fixture");
            json!(
                fixture
                    .dashboard
                    .iter()
                    .map(|dashboard| {
                        normalized_observation(
                            dashboard.clone(),
                            fixture.observation,
                            fixture.updates > 0,
                        )
                    })
                    .collect::<Vec<_>>()
            )
        }
        _ => return rpc(State(state.inventory), Json(body)).await,
    };
    Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result}))
}

fn api_field(name: &str, kind: u8, value: &str) -> Value {
    json!({"name":name,"type":kind.to_string(),"value":value})
}

fn chart_rows(items: &[Value], order: &[usize]) -> Vec<Value> {
    let mut fields = vec![api_field("ds.0.dataset_type", 0, "0")];
    for (row, &item) in order.iter().enumerate() {
        fields.extend([
            api_field(&format!("ds.0.itemids.{row}"), 4, item_id(&items[item])),
            api_field(&format!("ds.0.color.{row}"), 1, "123456"),
        ]);
    }
    fields
}

fn item_id(item: &Value) -> &str {
    item["itemid"].as_str().expect("item ID")
}

fn host_id(item: &Value) -> &str {
    item["hostid"].as_str().expect("host ID")
}

type Binding = (usize, usize, usize, usize);

struct Composition {
    dashboard: Value,
    project: Value,
    bindings: Vec<Binding>,
    edited_fields: Vec<Value>,
}

fn composition(name: &str, items: &[Value], large: bool, rebind: bool) -> Composition {
    let page_count = if large { 6 } else { 1 };
    let widget_count = widget_count(large, rebind);
    let mut dashboard_pages = Vec::new();
    let mut draft_pages = Vec::new();
    let mut bindings = Vec::new();
    let mut edited_fields = Vec::new();
    for page in 0..page_count {
        let mut dashboard_widgets = Vec::new();
        let mut draft_widgets = Vec::new();
        let page_name = format!("Operations {}", page + 1);
        for widget in 0..widget_count {
            let (x, y) = (widget % 3 * 20, widget / 3 * 6);
            let title = format!("Metric overview {}", widget + 1);
            let logical_id = format!("widget-{page}-{widget}");
            let (kind, before, proposed) = match (page, widget) {
                (EDITED_PAGE, EDITED_WIDGET) => {
                    let mut before = chart_rows(items, &[0, 1, 2]);
                    before.push(api_field("reference", 1, "PRIOD"));
                    let after = if rebind {
                        before.clone()
                    } else {
                        let mut after = chart_rows(items, &[8, 7, 6, 5, 4, 3, 2, 1, 0]);
                        after.push(api_field("reference", 1, "PRIOD"));
                        edited_fields.clone_from(&after);
                        after
                    };
                    ("svggraph", before, after)
                }
                (0, 1) => {
                    let fields = vec![
                        api_field("time_period._reference", 1, "PRIOD._timeperiod"),
                        api_field("ds.0.dataset_type", 0, "0"),
                        api_field("ds.0.itemids.0._reference", 1, "PRIOD._itemid"),
                        api_field("ds.0.color.0", 1, "FEDCBA"),
                    ];
                    let mut after = fields.clone();
                    if rebind {
                        after[2]["value"] = json!("ITEMS._itemid");
                        edited_fields.clone_from(&after);
                    }
                    ("svggraph", fields, after)
                }
                (0, 2) if rebind => {
                    let mut fields = chart_rows(items, &[3, 4]);
                    fields.push(api_field("reference", 1, "ITEMS"));
                    ("svggraph", fields.clone(), fields)
                }
                (_, 0..=2) => {
                    let fields = chart_rows(items, &[0, 1]);
                    ("svggraph", fields.clone(), fields)
                }
                _ => {
                    let fields = vec![api_field("itemid.0", 4, item_id(&items[widget]))];
                    ("item", fields.clone(), fields)
                }
            };
            let fields: Vec<_> = proposed.iter().enumerate().map(|(i, field)| {
                let value = field["value"].as_str().expect("value");
                let (kind, field_value) = match field["type"].as_str().expect("type") {
                    "0" => (0, json!({"kind":"integer","value":value.parse::<u16>().expect("integer")})),
                    "1" => (1, json!({"kind":"string","value":value})),
                    "4" => {
                        let item = items.iter().position(|item| item_id(item) == value).expect("item");
                        bindings.push((page, widget, i, item));
                        (4, json!({"kind":"metric","catalog":"fixture","metric":format!("metric-{item}"),
                            "hosts":{"role":"targets","selection":"slot","slot_id":format!("node-{}",host_id(&items[item]))}}))
                    }
                    _ => panic!("unexpected field"),
                };
                json!({"name":field["name"],"field_type":kind,"registry_state":"known","value":field_value})
            }).collect();
            dashboard_widgets.push(
                json!({"type":kind,"name":title,"x":x.to_string(),"y":y.to_string(),
                "width":"18","height":"4","view_mode":"0","fields":before}),
            );
            draft_widgets.push(json!({"type":"zabbix","widget_type":kind,"id":logical_id,"name":title,
                "registry_state":"known","fields":fields,"layout":{"mode":"fixed","x":x,"y":y,"w":18,"h":4}}));
        }
        dashboard_pages
            .push(json!({"name":page_name,"display_period":"0","widgets":dashboard_widgets}));
        draft_pages
            .push(json!({"id":format!("page-{page}"),"name":page_name,"widgets":draft_widgets}));
    }
    let slots: std::collections::BTreeSet<_> = items
        .iter()
        .map(|item| format!("node-{}", host_id(item)))
        .collect();
    let metrics: Vec<_> = items.iter().enumerate().map(|(item, row)| json!({
        "id":format!("metric-{item}"),"name":row["name"],"selector":{"kind":"key","value":row["key_"]},
        "value_type":"numeric_unsigned","origin":"host_item","units":""
    })).collect();
    Composition {
        dashboard: json!({"name":name,"display_period":"30","auto_start":"1","private":"1","pages":dashboard_pages}),
        project: json!({"project":{
            "format":"zdashstitch.project/v5","project_id":"linked-graph","kind":"dashboard",
            "provenance":{"kind":"local"},"declared_compatibility":{"minimum":"8.0.0"},
            "catalogs":[{"id":"fixture","file":"metrics/fixture.yaml"}],
            "roles":{"targets":{"cardinality":"many","slots":slots}},
            "root":{"id":"linked-graph","kind":"global","name":name,"pages":draft_pages}
        },"catalogs":{"fixture":{"format":"zdashstitch.metrics/v1","catalog_id":"fixture",
            "export_profile":"portable_with_public_keys","source":{"kind":"manual"},"metrics":metrics,"diagnostics":[]}}}),
        bindings,
        edited_fields,
    }
}

fn widget_count(large: bool, rebind: bool) -> usize {
    if large {
        7
    } else if rebind {
        3
    } else {
        2
    }
}

async fn rpc_call(
    client: &reqwest::Client,
    endpoint: &str,
    token: Option<&str>,
    method: &str,
    params: Value,
) -> Value {
    let mut request = client
        .post(endpoint)
        .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response: Value = request
        .send()
        .await
        .expect("RPC request")
        .json()
        .await
        .expect("RPC response");
    assert!(
        response.get("error").is_none(),
        "{method} returned a JSON-RPC error"
    );
    response["result"].clone()
}

fn install_deployment(
    app: &App,
    draft: &Value,
    snapshot: &VersionedDashboardSnapshot,
    identity: &zdashstitch_zabbix::ServerIdentity,
) {
    let raw = snapshot.raw_api_document();
    let pages: Vec<_> = raw["pages"].as_array().expect("pages").iter().enumerate().map(|(p, page)| {
        let widgets: Vec<_> = page["widgets"].as_array().expect("widgets").iter().map(|widget| {
            // Fixture coordinates encode the logical order, independently of array order.
            let coordinate = |key| widget[key].as_str().expect("coordinate").parse::<usize>().expect("coordinate value");
            let index = coordinate("y") / 6 * 3 + coordinate("x") / 20;
            json!({"logical_id":format!("widget-{p}-{index}"),"widgetid":widget["widgetid"]})
        }).collect();
        let mut widgets = widgets;
        widgets.sort_by_cached_key(|widget| widget["logical_id"].as_str().unwrap_or_default().to_owned());
        json!({"logical_id":format!("page-{p}"),"dashboard_pageid":page["dashboard_pageid"],"widgets":widgets})
    }).collect();
    let entry = json!([{"state":{
        "format":"zdashstitch.deployment-state/v2","storage_scope":"local_only",
        "project_id":draft["local_id"],"root_id":draft["local_id"],"deployment_id":DEPLOYMENT,
        "source_revision":draft["revision"],"connection_id":snapshot.connection_id(),
        "adapter_id":snapshot.adapter_id(),"target_server_version":"8.0.0",
        "server_identity_fingerprint":identity.fingerprint(),"status":"verified",
        "last_verified_at":"2026-12-11T00:00:00Z","last_operation_id":DEPLOYMENT,"dashboard_name":raw["name"],
        "dashboard":{"logical_id":draft["local_id"],"dashboardid":raw["dashboardid"],"fingerprint":snapshot.fingerprint(),"pages":pages}
    },"endpoint_fingerprint":identity.endpoint_fingerprint(),"raw_snapshot":raw}]);
    // Fixture-only setup for an existing deployment. All plan checks and the
    // write admission run through the same HTTP handlers as an actual Update.
    let directory = app.storage.path().join("deployments");
    std::fs::create_dir_all(&directory).expect("deployment fixture directory");
    std::fs::write(directory.join("typed-v2.json"), entry.to_string()).expect("deployment fixture");
}

#[tokio::test]
async fn ordinary_graph_rows_preserve_period_and_item_source_links() {
    exercise(false, None, false, false).await;
}

#[tokio::test]
async fn ordinary_graph_rows_check_a_large_dashboard_and_refuse_changed_readback() {
    exercise(true, None, false, false).await;
    exercise(true, None, true, false).await;
}

#[tokio::test]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and dedicated ordinary items"]
async fn lab_z80_ordinary_linked_widgets_preserve_period_and_item_source_links() {
    exercise(false, Some(ordinary_lab_settings()), false, false).await;
}

#[tokio::test]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and dedicated ordinary items"]
async fn lab_z80_ordinary_linked_widgets_preserve_a_large_dashboard() {
    exercise(true, Some(ordinary_lab_settings()), false, false).await;
}

#[tokio::test]
async fn ordinary_graph_rebinds_item_source_and_rejects_source_drift() {
    exercise(false, None, false, true).await;
}

#[tokio::test]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and dedicated ordinary items"]
async fn lab_z80_ordinary_graph_rebinds_item_source() {
    exercise(false, Some(ordinary_lab_settings()), false, true).await;
}

async fn exercise(large: bool, lab: Option<Lab>, corrupt_readback: bool, rebind: bool) {
    let items = lab.as_ref().map_or_else(|| {
        (0..10).map(|i| {
            let host = (101 + i % 5).to_string();
            json!({"itemid":(201 + i).to_string(),"hostid":host,"key_":format!("synthetic.metric{i}"),
                "name":format!("Synthetic metric {i}"),"value_type":"3","units":"","templateid":"0",
                "status":"0","state":"0","flags":"0","discoveryData":[],"hosts":[{"hostid":host,"name":format!("Synthetic {host}")}]})
        }).collect()
    }, |lab| lab.items.clone());
    let fixture = Arc::new(Mutex::new(TestState {
        dashboard: None,
        updates: 0,
        dashboardid: None,
        observation: Observation::Normal,
    }));
    let inventory = Arc::new(Mutex::new(Rpc {
        items: items.clone(),
        dashboard: None,
        writes: 0,
        fault: Fault::None,
    }));
    let edited_widget = if rebind { ITEM_CONSUMER } else { EDITED_WIDGET };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listener");
    let address = listener.local_addr().expect("address");
    let url = format!("http://{address}/api_jsonrpc.php");
    let router = Router::new()
        .route("/api_jsonrpc.php", post(endpoint))
        .with_state(Endpoint {
            lab: lab.clone(),
            fixture: fixture.clone(),
            page_count: if large { 6 } else { 1 },
            widget_count: widget_count(large, rebind),
            edited_widget,
            inventory: inventory.clone(),
        });
    tokio::spawn(async move { axum::serve(listener, router).await.expect("RPC endpoint") });
    let app = App::start(default_script()).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("RPC client");
    let username = lab.as_ref().map_or("fixture", |lab| &lab.username);
    let password = lab.as_ref().map_or("fixture", |lab| &lab.password);
    let name = lab
        .as_ref()
        .map_or("Linked ordinary Graph", |lab| &lab.name);
    let version = rpc_call(&client, &url, None, "apiinfo.version", json!({})).await;
    assert_eq!(version, "8.0.0");
    let token = rpc_call(
        &client,
        &url,
        None,
        "user.login",
        json!({"username":username,"password":password}),
    )
    .await;
    let token = token.as_str().expect("fixture session");
    let shape = composition(name, &items, large, rebind);
    let created = rpc_call(
        &client,
        &url,
        Some(token),
        "dashboard.create",
        shape.dashboard,
    )
    .await;
    let dashboardid = created["dashboardids"][0]
        .as_str()
        .expect("fixture dashboard ID");
    fixture.lock().expect("fixture").dashboardid = Some(dashboardid.to_owned());
    let profile = post_api(
        &app,
        "/api/connections",
        json!({
            "name":"Synthetic Graph","address":format!("http://{address}"),
            "auth":{"method":"password","username":username},"trust":{"kind":"system"}
        }),
        StatusCode::CREATED,
    )
    .await;
    let connection = profile["local_id"].as_str().expect("connection ID");
    let connection_path = format!("/api/connections/{connection}");
    post_api(
        &app,
        &format!("{connection_path}/connect"),
        json!({"secret":password}),
        StatusCode::OK,
    )
    .await;
    post_api(
        &app,
        &format!("{connection_path}/enable-writes"),
        json!({"confirmed":true}),
        StatusCode::OK,
    )
    .await;
    let store = OfflineDashboardStore::new(app.storage.path().to_owned());
    let draft = store
        .save_imported(serde_json::from_value(shape.project).expect("project"))
        .expect("save draft");
    let root = format!("/api/drafts/{}", draft.local_id);
    let audit = async || {
        let target = lab
            .as_ref()
            .map_or(url.as_str(), |lab| lab.upstream.as_str());
        rpc_call(&client, target, Some(token), "dashboard.get", json!({
            "dashboardids":[dashboardid],"output":"extend","selectPages":"extend","selectUsers":"extend","selectUserGroups":"extend"
        })).await[0].clone()
    };
    let baseline = audit().await;
    {
        let service = app.connections.service().expect("connections");
        let service = service.lock().await;
        let reader = service.reader().expect("reader");
        let snapshot = reader
            .dashboard_snapshot(connection, dashboardid)
            .await
            .expect("snapshot")
            .expect("present dashboard");
        assert_eq!(baseline["userid"], reader.identity().account_userid());
        install_deployment(
            &app,
            &json!({"local_id":draft.local_id,"revision":draft.revision}),
            &snapshot,
            reader.identity(),
        );
    }
    for (page, widget, field, item) in shape.bindings {
        let review = json!({"revision":draft.revision,"page_index":page,"widget_index":widget,
            "field_index":field,"hostid":items[item]["hostid"]});
        let candidate = post_api(
            &app,
            &format!("{root}/portable-lld-review"),
            review.clone(),
            StatusCode::OK,
        )
        .await;
        post_api(&app, &format!("{root}/portable-lld-confirm"), json!({
            "review":review,"itemid":items[item]["itemid"],"fingerprint":candidate["fingerprint"]
        }), StatusCode::OK).await;
    }
    let plan = async || {
        post_api(
            &app,
            &format!("{root}/portable-publication/update-plan"),
            json!({
                "connection_id":connection,"revision":draft.revision,
                "intent":{"kind":"update_created","deployment_id":DEPLOYMENT}
            }),
            StatusCode::OK,
        )
        .await
    };
    let confirm_status = async |plan: Value, status| {
        post_api(
            &app,
            &format!("{root}/publication/confirm"),
            json!({
                "handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true
            }),
            status,
        )
        .await
    };
    let confirm = async |plan| confirm_status(plan, StatusCode::OK).await;
    let before_drift = plan().await;
    let rejection = if let Some(lab) = &lab {
        let consumer = &baseline["pages"][0]["widgets"][1];
        let saved = consumer["fields"].clone();
        let set_fields = async |fields: Value| {
            let mut pages: Vec<_> = baseline["pages"]
                .as_array()
                .expect("pages")
                .iter()
                .map(|page| json!({"dashboard_pageid":page["dashboard_pageid"]}))
                .collect();
            pages[0]["widgets"] = json!(
                baseline["pages"][0]["widgets"]
                    .as_array()
                    .expect("widgets")
                    .iter()
                    .map(|widget| {
                        if widget["widgetid"] == consumer["widgetid"] {
                            json!({"widgetid":widget["widgetid"],"fields":fields})
                        } else {
                            json!({"widgetid":widget["widgetid"]})
                        }
                    })
                    .collect::<Vec<_>>()
            );
            rpc_call(
                &client,
                lab.upstream.as_str(),
                Some(token),
                "dashboard.update",
                json!({"dashboardid":dashboardid,"pages":pages}),
            )
            .await;
        };
        let mut drift = saved.clone();
        let edge = drift
            .as_array_mut()
            .expect("consumer fields")
            .iter_mut()
            .find(|field| field["name"] == "ds.0.itemids.0._reference")
            .expect("source edge");
        edge["value"] = json!("OTHER._itemid");
        set_fields(drift).await;
        let rejected = confirm(before_drift).await;
        set_fields(saved).await;
        rejected
    } else {
        fixture.lock().expect("fixture").observation = Observation::SourceDrift;
        let rejected = confirm(before_drift).await;
        fixture.lock().expect("fixture").observation = Observation::Reordered;
        rejected
    };
    assert_eq!(rejection["state"], "conflict", "{rejection}");
    let rejected_operation = rejection["operation_id"]
        .as_str()
        .expect("rejected operation ID");
    let rejected_journal = format!("/api/publication/journal/{rejected_operation}");
    assert_eq!(app.call("GET", &rejected_journal, None).await.1["sends"], 0);
    assert_eq!(fixture.lock().expect("fixture").updates, 0);
    let ready = plan().await;
    let changes = ready["plan"]["changes"].as_array().expect("changes");
    let ready = if rebind {
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0]["name"], "ds.0.itemids.0._reference");
        assert_eq!(changes[0]["before"], "PRIOD._itemid");
        assert_eq!(changes[0]["after"], "ITEMS._itemid");
        if lab.is_none() {
            inventory.lock().expect("inventory").items.remove(3);
        }
        let changed = if let Some(lab) = &lab {
            let admin_endpoint = lab.upstream.as_str();
            rpc_call(
                &client,
                admin_endpoint,
                Some(token),
                "item.update",
                json!({"itemid":items[3]["itemid"],"status":1}),
            )
            .await;
            let failure = confirm_status(ready, StatusCode::CONFLICT).await;
            rpc_call(
                &client,
                admin_endpoint,
                Some(token),
                "item.update",
                json!({"itemid":items[3]["itemid"],"status":0}),
            )
            .await;
            failure
        } else {
            let failure = confirm_status(ready, StatusCode::CONFLICT).await;
            inventory
                .lock()
                .expect("inventory")
                .items
                .insert(3, items[3].clone());
            failure
        };
        assert_eq!(changed["code"], "portable_lld_review_changed", "{changed}");
        assert_eq!(fixture.lock().expect("fixture").updates, 0);
        if lab.is_none() {
            let ready = plan().await;
            inventory.lock().expect("inventory").fault = Fault::PartialItems;
            let failure = confirm(ready).await;
            inventory.lock().expect("inventory").fault = Fault::None;
            assert_eq!(failure["state"], "failed_before_send", "{failure}");
            assert_eq!(fixture.lock().expect("fixture").updates, 0);
            let journal = format!(
                "/api/publication/journal/{}",
                failure["operation_id"].as_str().expect("operation ID")
            );
            assert_eq!(app.call("GET", &journal, None).await.1["sends"], 0);
        }
        plan().await
    } else {
        assert!(
            changes
                .iter()
                .any(|change| change["name"] == "ds.0.itemids.8")
        );
        assert!(changes.iter().all(|change| {
            !change["name"]
                .as_str()
                .is_some_and(|name| name == "reference" || name.ends_with("._reference"))
        }));
        ready
    };
    fixture.lock().expect("fixture").observation = if corrupt_readback {
        Observation::PeriodDriftAfterSend
    } else if lab.is_none() {
        Observation::Reordered
    } else {
        Observation::Normal
    };
    let update = confirm(ready).await;
    assert_eq!(fixture.lock().expect("fixture").updates, 1);
    let operation = update["operation_id"].as_str().expect("operation ID");
    let journal = format!("/api/publication/journal/{operation}");
    assert_eq!(app.call("GET", &journal, None).await.1["sends"], 1);
    if corrupt_readback {
        assert_eq!(update["state"], "failed_after_response", "{update}");
    } else {
        assert_eq!(update["state"], "verified", "{update}");
        assert!(update["record_error"].is_null(), "{update}");
    }
    let mut expected = baseline;
    expected["pages"][EDITED_PAGE]["widgets"][edited_widget]["fields"] = json!(shape.edited_fields);
    fixture.lock().expect("fixture").observation = Observation::Normal;
    assert_eq!(
        canonical_document(&audit().await),
        canonical_document(&expected)
    );
    rpc_call(&client, &url, Some(token), "user.logout", json!([])).await;
}
