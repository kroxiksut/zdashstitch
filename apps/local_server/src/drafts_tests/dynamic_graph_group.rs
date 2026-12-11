// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering::SeqCst};

use super::*;
use zdashstitch_application::{
    PublishJournal,
    offline_dashboards::{OfflineDashboard, OfflineDashboardStore},
};
use zdashstitch_core::formats::{ProjectRoot, ZabbixWidgetFieldValue};

const CLEAN: u8 = 0;
const HOST_HIDDEN: u8 = 1;
const ITEM_HIDDEN: u8 = 2;
const OUTSIDE_HOST: u8 = 3;
const COUNT_MISMATCH: u8 = 4;
const ITEM_ADDED: u8 = 5;
const ACCESS_LOST: u8 = 6;
const LOST: u8 = 7;
const PROVIDER_ITEM_HIDDEN: u8 = 8;
const VERSION_CHANGED: u8 = 9;
const LLD_INSTANCE_LOST: u8 = 10;
const LLD_RECLASSIFIED: u8 = 11;
const LLD_PROTOTYPE_DISABLED: u8 = 12;
const LLD_PROTOTYPE_ORIGIN_CHANGED: u8 = 13;
const LLD_HOST_CHANGED: u8 = 14;
const LLD_SECOND_INSTANCE_LOST: u8 = 15;
const UPDATE_TARGET_CHANGED: u8 = 16;
const UPDATE_EDIT_DENIED: u8 = 17;
const UPDATE_LOST: u8 = 18;
const GROWTH_UPDATE_LOST: u8 = 19;

struct Wire {
    upstream: reqwest::Url,
    client: reqwest::Client,
    host_ids: Vec<String>,
    outside_host: Value,
    itemids: Vec<String>,
    provider_itemids: Vec<String>,
    lld_itemids: Vec<String>,
    lld_fault_hits: AtomicUsize,
    sent: AtomicUsize,
    fault: AtomicU8,
    hide_source: AtomicU8,
    source: String,
    expected: StdMutex<Option<Value>>,
    expected_update: StdMutex<Option<Value>>,
    updates: AtomicUsize,
}

async fn forward(
    State(wire): State<Arc<Wire>>,
    headers: HeaderMap,
    Json(request): Json<Value>,
) -> Response {
    let method = request["method"].as_str().expect("RPC method");
    let params = &request["params"];
    let fault = wire.fault.load(SeqCst);
    if method == "dashboard.create" {
        let expected = wire
            .expected
            .lock()
            .expect("write fixture")
            .take()
            .expect("one explicit write");
        assert_eq!(*params, expected);
        assert!(matches!(fault, CLEAN | LOST));
        wire.sent.fetch_add(1, SeqCst);
    } else if method == "dashboard.update" {
        let expected = wire
            .expected_update
            .lock()
            .expect("update fixture")
            .take()
            .expect("one explicit update");
        assert_eq!(*params, expected);
        assert!(matches!(fault, CLEAN | UPDATE_LOST | GROWTH_UPDATE_LOST));
        wire.updates.fetch_add(1, SeqCst);
    } else {
        assert!(zdashstitch_zabbix::read_only_allowlist().contains(&method));
    }
    if method == "dashboard.get"
        && (wire.hide_source.load(SeqCst) != 0 && params["dashboardids"] == json!([wire.source])
            || fault == LOST && wire.sent.load(SeqCst) != 0
            || fault == UPDATE_LOST && wire.updates.load(SeqCst) != 0
            || fault == GROWTH_UPDATE_LOST && wire.updates.load(SeqCst) > 1)
    {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let mut next = wire.client.post(wire.upstream.clone()).json(&request);
    if let Some(auth) = headers.get(header::AUTHORIZATION) {
        next = next.header(header::AUTHORIZATION, auth);
    }
    let mut reply: Value = next
        .send()
        .await
        .expect("lab transport")
        .json()
        .await
        .expect("lab response");
    let searching = params.get("search").is_some();
    let host_mask = params["search"]["name"].is_array();
    let count = params["countOutput"] == true;
    match (fault, method) {
        (
            LLD_INSTANCE_LOST | LLD_SECOND_INSTANCE_LOST | LLD_RECLASSIFIED | LLD_HOST_CHANGED,
            "item.get",
        ) if params.get("itemids").is_some() && !searching => {
            for item in reply["result"].as_array_mut().expect("item list") {
                let affected = usize::from(fault == LLD_SECOND_INSTANCE_LOST);
                if wire
                    .lld_itemids
                    .get(affected)
                    .is_some_and(|id| item["itemid"] == id.as_str())
                {
                    wire.lld_fault_hits.fetch_add(1, SeqCst);
                    match fault {
                        LLD_INSTANCE_LOST | LLD_SECOND_INSTANCE_LOST => {
                            item["discoveryData"]["status"] = json!("1")
                        }
                        LLD_RECLASSIFIED => item["flags"] = json!("0"),
                        _ => item["hostid"] = json!("987654321"),
                    }
                }
            }
        }
        (LLD_PROTOTYPE_DISABLED | LLD_PROTOTYPE_ORIGIN_CHANGED, "itemprototype.get")
            if params["output"].is_array() =>
        {
            let rows = reply["result"].as_array_mut().expect("prototype list");
            let contains_field = |field| {
                params["output"]
                    .as_array()
                    .expect("output fields")
                    .contains(&json!(field))
            };
            for prototype in rows {
                if fault == LLD_PROTOTYPE_DISABLED && contains_field("discover") {
                    wire.lld_fault_hits.fetch_add(1, SeqCst);
                    prototype["discover"] = json!("1");
                }
                if fault == LLD_PROTOTYPE_ORIGIN_CHANGED
                    && contains_field("uuid")
                    && prototype["templateid"] == "0"
                {
                    wire.lld_fault_hits.fetch_add(1, SeqCst);
                    prototype["uuid"] = json!("f".repeat(32));
                }
            }
        }
        (PROVIDER_ITEM_HIDDEN, "item.get") if params.get("itemids").is_some() && !searching => {
            let hidden = wire.provider_itemids.last().expect("provider item");
            reply["result"]
                .as_array_mut()
                .expect("item list")
                .retain(|row| row["itemid"].as_str() != Some(hidden));
        }
        (VERSION_CHANGED, "apiinfo.version") => reply["result"] = json!("8.0.1"),
        (UPDATE_TARGET_CHANGED, "dashboard.get") if params["selectPages"].is_string() => {
            for dashboard in reply["result"].as_array_mut().expect("dashboard list") {
                dashboard["pages"][1]["display_period"] = json!("120");
            }
        }
        (UPDATE_EDIT_DENIED, "dashboard.get") if params["editable"] == true => {
            reply["result"] = json!([]);
        }
        (HOST_HIDDEN, "host.get") if params.get("hostids").is_some() && !count => {
            reply["result"]
                .as_array_mut()
                .expect("host list")
                .retain(|row| row["hostid"] != wire.host_ids[0]);
        }
        (ITEM_HIDDEN, "item.get") if searching => {
            if count {
                let result = reply["result"]
                    .as_str()
                    .expect("count")
                    .parse::<usize>()
                    .expect("integer");
                if result > 0 {
                    reply["result"] = json!((result - 1).to_string());
                }
            } else {
                reply["result"]
                    .as_array_mut()
                    .expect("item list")
                    .retain(|row| row["itemid"] != wire.itemids[0]);
            }
        }
        (ITEM_ADDED, "item.get") if searching && !count => {
            let rows = reply["result"].as_array_mut().expect("item list");
            if let Some(first) = rows.first().cloned() {
                let mut new = first;
                new["itemid"] = json!("987654321");
                rows.push(new);
            }
        }
        (ITEM_ADDED, "item.get") if searching && count => {
            let result = reply["result"]
                .as_str()
                .expect("count")
                .parse::<usize>()
                .expect("integer");
            if result > 0 {
                reply["result"] = json!((result + 1).to_string());
            }
        }
        (OUTSIDE_HOST, "host.get") if host_mask => {
            if count {
                let result = reply["result"]
                    .as_str()
                    .expect("count")
                    .parse::<usize>()
                    .expect("integer");
                reply["result"] = json!((result + 1).to_string());
            } else {
                reply["result"]
                    .as_array_mut()
                    .expect("host list")
                    .push(wire.outside_host.clone());
            }
        }
        (COUNT_MISMATCH, "host.get") if searching && count => {
            reply["result"] = json!("5001");
        }
        (ACCESS_LOST, "role.get") => {
            for role in reply["result"].as_array_mut().expect("role list") {
                role["rules"]["api.access"] = json!("0");
            }
        }
        (LOST, "dashboard.create") | (UPDATE_LOST | GROWTH_UPDATE_LOST, "dashboard.update") => {
            assert_eq!(
                reply["result"]["dashboardids"].as_array().map(Vec::len),
                Some(1)
            );
            return StatusCode::BAD_GATEWAY.into_response();
        }
        _ => {}
    }
    Json(reply).into_response()
}

fn setting(key: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| panic!("missing laboratory setting {key}"))
}

async fn post_api(app: &App, path: &str, body: Value, expected: StatusCode) -> Value {
    let (status, response) = app.call("POST", path, Some(body)).await;
    assert_eq!(
        status, expected,
        "{path}: {} {}",
        response["code"], response["params"]["contract"]
    );
    response
}

async fn audit(wire: &Wire, id: &str) -> Value {
    let reply: Value = wire.client.post(wire.upstream.clone()).bearer_auth(setting("ZDS_DYNAMIC_AUDIT"))
        .json(&json!({"jsonrpc":"2.0","id":9,"method":"dashboard.get","params":{
            "dashboardids":[id],"output":"extend","selectPages":"extend","selectUsers":"extend","selectUserGroups":"extend"
        }})).send().await.expect("independent read").json().await.expect("independent JSON");
    assert_eq!(reply["result"].as_array().map(Vec::len), Some(1));
    reply["result"][0].clone()
}

fn mask_confirmation(review: Value, fingerprint: &Value, outside: bool) -> Value {
    json!({"review":review,"fingerprint":fingerprint,"acknowledge_visible_outside":outside})
}

fn dashboard_content(document: &Value) -> Value {
    let mut pages = document["pages"].clone();
    for page in pages.as_array_mut().expect("pages") {
        page.as_object_mut()
            .expect("page")
            .remove("dashboard_pageid");
        for widget in page["widgets"].as_array_mut().expect("widgets") {
            widget.as_object_mut().expect("widget").remove("widgetid");
            widget["fields"]
                .as_array_mut()
                .expect("fields")
                .sort_by_cached_key(Value::to_string);
        }
    }
    json!({"name":document["name"],"display_period":document["display_period"],
        "auto_start":document["auto_start"],"private":document["private"],"pages":pages})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized exact Zabbix 8.0.0 lab and isolated dynamic Graph fixtures"]
async fn lab_dynamic_graph_group_http() {
    lab_pattern_copy(false, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized exact Zabbix 8.0.0 lab and an isolated linked-period fixture"]
async fn lab_linked_period_pattern_copy_http() {
    lab_pattern_copy(true, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized exact Zabbix 8.0.0 lab and an isolated linked-period fixture"]
async fn lab_linked_period_pattern_update_http() {
    lab_pattern_copy(true, true).await;
}

async fn run_grouped_client(app: &App, local_id: &str, action: Value) -> Value {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", PORT))
        .await
        .expect("client test listener");
    let address = format!("http://{}", listener.local_addr().expect("client address"));
    let router = app.router.clone();
    let server = tokio::spawn(async move { axum::serve(listener, router).await });
    let scratch = tempfile::tempdir_in(app.storage.path()).expect("client result directory");
    let result_path = scratch.path().join("result.json");
    let request = json!({
        "address":address,
        "cookie":app.cookie, "id":local_id, "resultPath":result_path, "action":action
    });
    let result = tokio::task::spawn_blocking(move || {
        std::process::Command::new("node")
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui"))
            .args([
                "node_modules/vitest/vitest.mjs",
                "run",
                "tests/portable-binding-http.test.ts",
                "--no-color",
            ])
            .env("ZDS_GROUPED_CLIENT", request.to_string())
            .env_remove("ZDS_DYNAMIC_TOKEN")
            .env_remove("ZDS_DYNAMIC_AUDIT")
            .output()
    })
    .await
    .expect("client runner")
    .expect("Node and the installed UI dependencies");
    server.abort();
    let _ = server.await;
    assert!(
        result.status.success(),
        "grouped client test failed:\n{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    let bytes = std::fs::read(result_path).expect("client response");
    serde_json::from_slice(&bytes).expect("client JSON")
}

async fn lab_pattern_copy(linked_period: bool, linked_update: bool) {
    let acknowledgement = if linked_period {
        "isolated-z80-linked-period"
    } else {
        "isolated-z80-pattern-group"
    };
    assert_eq!(setting("ZDS_DYNAMIC_ACK"), acknowledgement);
    let fixture: Value =
        serde_json::from_str(&setting("ZDS_DYNAMIC_FIXTURE")).expect("fixture metadata");
    let strings = |value: &Value| {
        serde_json::from_value::<Vec<String>>(value.clone()).expect("fixture ID list")
    };
    let use_client = fixture["grouped_client"] == true;
    assert!(!use_client || linked_update);
    let distinct_roles = fixture["target_explicit_itemids"].is_array();
    let provider_items = if distinct_roles {
        strings(&fixture["target_explicit_itemids"])
    } else if linked_period {
        strings(&fixture["explicit_itemids"])
    } else {
        Vec::new()
    };
    let wire = Arc::new(Wire {
        upstream: reqwest::Url::parse(&setting("ZDS_DYNAMIC_URL")).expect("lab upstream"),
        client: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("lab transport"),
        source: fixture["source"].as_str().expect("source").to_owned(),
        host_ids: strings(&fixture["hostids"]),
        outside_host: fixture["outside"].clone(),
        itemids: strings(&fixture["itemids"]),
        provider_itemids: provider_items,
        lld_itemids: if fixture["lld_target_itemids"].is_array() {
            strings(&fixture["lld_target_itemids"])
        } else {
            fixture["lld_target_itemid"]
                .as_str()
                .map(str::to_owned)
                .into_iter()
                .collect()
        },
        lld_fault_hits: AtomicUsize::new(0),
        sent: AtomicUsize::new(0),
        fault: AtomicU8::new(CLEAN),
        hide_source: AtomicU8::new(0),
        expected: StdMutex::new(None),
        expected_update: StdMutex::new(None),
        updates: AtomicUsize::new(0),
    });
    assert_eq!(wire.upstream.host_str(), Some("127.0.0.1"));
    assert!(wire.upstream.username().is_empty() && wire.upstream.password().is_none());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("fixture proxy");
    let address = format!(
        "http://{}/zabbix",
        listener.local_addr().expect("proxy address")
    );
    let proxy = Router::new()
        .route("/zabbix/api_jsonrpc.php", post(forward))
        .with_state(wire.clone());
    let task = tokio::spawn(async move { axum::serve(listener, proxy).await });
    let mut app = App::start(default_script()).await;
    let profile = post_api(
        &app,
        "/api/connections",
        json!({
            "name":"Dynamic Graph fixture","address":address,
        "auth":{"method":"api_token","store_token":false},"trust":{"kind":"system"},
        "confirm_plain_http_token_storage":true
        }),
        StatusCode::CREATED,
    )
    .await;
    let connection = profile["local_id"].as_str().expect("profile identifier");
    let connect = format!("/api/connections/{connection}/connect");
    post_api(
        &app,
        &connect,
        json!({"secret":setting("ZDS_DYNAMIC_TOKEN")}),
        StatusCode::OK,
    )
    .await;
    post_api(
        &app,
        &format!("/api/connections/{connection}/enable-writes"),
        json!({"confirmed":true}),
        StatusCode::OK,
    )
    .await;
    let source = audit(&wire, &wire.source).await;
    let copy = post_api(
        &app,
        &format!("/api/server/{connection}/dashboards/{}/import", wire.source),
        json!({"scope":"dashboard"}),
        StatusCode::CREATED,
    )
    .await;
    let binding = format!(
        "/api/drafts/{}/portable-bindings",
        copy["local_id"].as_str().expect("workcopy")
    );
    if linked_period {
        let mut template = format!(
            r#"zabbix_export:
  version: '8.0'
  templates:
    - uuid: {}
      template: Period copy test
      items:
        - uuid: {}
          name: Explicit metric
          key: period.explicit
"#,
            fixture["template_uuid"].as_str().expect("template UUID"),
            fixture["item_uuid"].as_str().expect("item UUID"),
        );
        if !wire.lld_itemids.is_empty() {
            template.push_str(&format!(
                r#"      discovery_rules:
        - uuid: {}
          name: Test discovery
          key: period.discovery
          item_prototypes:
            - uuid: {}
              name: 'Period prototype {{#INSTANCE}}'
              key: 'period.discovered[{{#INSTANCE}}]'
"#,
                fixture["lld_rule_uuid"].as_str().expect("rule UUID"),
                fixture["lld_prototype_uuid"]
                    .as_str()
                    .expect("prototype UUID"),
            ));
            if let Some(uuid) = fixture["lld_second_prototype_uuid"].as_str() {
                template.push_str(&format!(
                    r#"            - uuid: {uuid}
              name: 'Period secondary prototype {{#INSTANCE}}'
              key: 'period.secondary[{{#INSTANCE}}]'
"#,
                ));
            }
        }
        let catalog = inspect_template_file("period-test.yaml", template.as_bytes())
            .expect("catalog fixture")
            .expect("catalog items");
        CatalogLibrary::new(app.storage.path().to_path_buf())
            .save(catalog)
            .expect("catalog save");
    }
    let (status, setup) = app.call("GET", &binding, None).await;
    assert_eq!(status, StatusCode::OK);
    let widget_index = usize::from(linked_period);
    let patterns: Vec<_> = setup["patterns"]
        .as_array()
        .expect("masks listed")
        .iter()
        .map(|row| json!({"page_index":0,"widget_index":widget_index,"field_name":row["field_name"],"role":"targets"}))
        .collect();
    let mut conversion = json!({
        "revision":setup["revision"],"catalogs":{},"choices":[],"patterns":patterns
    });
    if linked_period {
        let choices = strings(&fixture["explicit_itemids"]);
        conversion["choices"] =
            json!(choices.iter().enumerate().map(|(index, id)| {
            let row = setup["items"].as_array().expect("source items").iter()
                .find(|row| row["itemid"] == id.as_str()).expect("source item");
            let candidate = &row["candidates"][0];
            assert!(candidate["metric"].is_string());
            json!({"itemid":id,"catalog":candidate["catalog"],"metric":candidate["metric"],
                "role":if distinct_roles {"provider"} else {"targets"},
                "slot":format!("target-{}",index+1)})
        }).collect::<Vec<_>>());
        conversion["catalogs"] = setup["catalogs"].clone();
    }
    let converted = post_api(&app, &binding, conversion, StatusCode::OK).await;
    let store = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    let saved = store
        .get(converted["local_id"].as_str().expect("draft"))
        .expect("convert")
        .expect("saved");
    let slots: Vec<_> = (1..=wire.host_ids.len())
        .map(|n| format!("target-{n}"))
        .collect();
    assert_eq!(
        saved
            .bundle
            .project
            .roles
            .get("targets")
            .expect("mask role")
            .slots
            .is_some(),
        linked_period && !distinct_roles
    );
    let ProjectRoot::Dashboard(dashboard) = &saved.bundle.project.root else {
        panic!("dashboard draft")
    };
    let zdashstitch_core::formats::Widget::Zabbix { fields, .. } =
        &dashboard.pages[0].widgets[widget_index]
    else {
        panic!("graph")
    };
    let addresses: Vec<_> = fields
        .iter()
        .enumerate()
        .filter(|(_, field)| matches!(field.value, ZabbixWidgetFieldValue::DynamicPattern { .. }))
        .map(|(i, f)| (i, f.name.clone()))
        .collect();
    let local = format!("/api/drafts/{}", saved.local_id);
    let name = fixture["target"].as_str().expect("target name");
    let prepare = format!("{local}/portable-publication/plan");
    let plan_request = json!({"connection_id":connection,"revision":saved.revision,"name":name,"create_another":false});
    post_api(&app, &prepare, plan_request.clone(), StatusCode::CONFLICT).await;
    if linked_period {
        assert_eq!(dashboard.pages.len(), 2);
        let sets = fixture["datasets"].as_u64().unwrap_or(2);
        assert_eq!(
            addresses.len() as u64,
            3 * sets + if fixture["overlays"] == true { 3 } else { 0 }
        );
        assert!(fields.iter().any(|field| field.name == "time_period._reference"
            && matches!(&field.value, ZabbixWidgetFieldValue::String { value } if value == "PERIO._timeperiod")));
        if !wire.lld_itemids.is_empty() {
            let expected_period = fixture["expected"]["pages"][1]["display_period"]
                .as_str()
                .expect("clock page display period")
                .parse::<u32>()
                .expect("numeric period");
            assert_eq!(
                dashboard.pages[1].display_period.unwrap_or(0),
                expected_period
            );
            let zdashstitch_core::formats::Widget::Zabbix { fields, .. } =
                &dashboard.pages[0].widgets[0]
            else {
                panic!("period provider")
            };
            let instances = fields
                .iter()
                .filter_map(|field| match &field.value {
                    ZabbixWidgetFieldValue::LldInstance { source_key, .. } => {
                        Some(source_key.as_str())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            let source_keys = if fixture["lld_source_keys"].is_array() {
                strings(&fixture["lld_source_keys"])
            } else {
                vec![
                    fixture["lld_source_key"]
                        .as_str()
                        .expect("source key")
                        .to_owned(),
                ]
            };
            assert_eq!(instances, source_keys);
        }
        let provider_hosts = if distinct_roles {
            strings(&fixture["provider_hostids"])
        } else {
            wire.host_ids.clone()
        };
        let (status, sources) = app
            .call(
                "GET",
                &format!("{local}/portable-sources?revision={}", saved.revision),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        let sources = sources.as_array().expect("provider bindings");
        assert_eq!(sources.len(), wire.provider_itemids.len());
        let mut provider_fingerprints = std::collections::BTreeSet::new();
        for (index, (address, itemid)) in sources
            .iter()
            .zip(&wire.provider_itemids)
            .enumerate()
            .filter(|_| !use_client)
        {
            let review = json!({"revision":saved.revision,"page_index":address["page_index"],"widget_index":address["widget_index"],
                "field_index":address["field_index"],"hostid":provider_hosts[index]});
            let evidence = post_api(
                &app,
                &format!("{local}/portable-lld-review"),
                review.clone(),
                StatusCode::OK,
            )
            .await;
            assert!(
                evidence["candidates"]
                    .as_array()
                    .expect("item candidates")
                    .iter()
                    .any(|candidate| candidate["itemid"].as_str() == Some(itemid))
            );
            if wire.lld_itemids.contains(itemid) {
                assert!(
                    evidence["candidates"]
                        .as_array()
                        .expect("LLD candidates")
                        .len()
                        >= 2
                );
                post_api(
                    &app,
                    &format!("{local}/portable-lld-confirm"),
                    json!({"review":review,"fingerprint":evidence["fingerprint"],"itemid":null}),
                    StatusCode::CONFLICT,
                )
                .await;
            }
            assert!(
                provider_fingerprints.insert(
                    evidence["fingerprint"]
                        .as_str()
                        .expect("provider proof")
                        .to_owned()
                )
            );
            post_api(
                &app,
                &format!("{local}/portable-lld-confirm"),
                json!({"review":review,"fingerprint":evidence["fingerprint"],"itemid":itemid}),
                StatusCode::OK,
            )
            .await;
        }
        post_api(&app, &prepare, plan_request.clone(), StatusCode::CONFLICT).await;
        if use_client {
            let other = post_api(
                &app,
                "/api/connections",
                json!({
                    "name":"Other authenticated fixture","address":address,
                    "auth":{"method":"api_token","store_token":false},"trust":{"kind":"system"},
                    "confirm_plain_http_token_storage":true
                }),
                StatusCode::CREATED,
            )
            .await;
            let other = other["local_id"].as_str().expect("another connection");
            let proof = run_grouped_client(&app, &saved.local_id, json!({
                "kind":"review","provider":provider_hosts,"items":wire.provider_itemids,"targets":wire.host_ids,
                "create":{"connection_id":connection,"revision":saved.revision,"name":name},
                "otherConnection":other,
            })).await;
            let connected = post_api(
                &app,
                &format!("/api/connections/{other}/connect"),
                json!({"secret":setting("ZDS_DYNAMIC_AUDIT")}),
                StatusCode::OK,
            )
            .await;
            assert_eq!(connected["connected"], true);
            run_grouped_client(
                &app,
                &saved.local_id,
                json!({
                    "kind":"reject_foreign","binding":proof["binding"],"itemid":proof["itemid"],
                }),
            )
            .await;
            assert_eq!(wire.sent.load(SeqCst), 0);
            let connected = post_api(
                &app,
                &connect,
                json!({"secret":setting("ZDS_DYNAMIC_TOKEN")}),
                StatusCode::OK,
            )
            .await;
            assert_eq!(connected["connected"], true);
            post_api(
                &app,
                &format!("/api/connections/{connection}/enable-writes"),
                json!({"confirmed":true}),
                StatusCode::OK,
            )
            .await;
        }
    }
    let targets: Vec<_> = slots
        .iter()
        .zip(&wire.host_ids)
        .map(|(slot, id)| json!({"slot_id":slot,"host":{"hostid":id,"host":"","name":""}}))
        .collect();
    let mut fingerprints = std::collections::BTreeSet::new();
    let lost = fixture["lose_response"]
        .as_bool()
        .unwrap_or(linked_period || fixture["paired"] == true);
    let review_request = |field| json!({"revision":saved.revision,"page_index":0,"widget_index":widget_index,"field_index":field,"targets":targets});
    let mut outside_item_by_set = Vec::new();
    for (field, field_name) in addresses.iter().filter(|_| !use_client) {
        let review = review_request(*field);
        let preview = post_api(
            &app,
            &format!("{local}/portable-pattern-review"),
            review.clone(),
            StatusCode::OK,
        )
        .await;
        assert!(
            fingerprints.insert(
                preview["fingerprint"]
                    .as_str()
                    .expect("review hash")
                    .to_owned()
            )
        );
        let mut decision = mask_confirmation(review, &preview["fingerprint"], false);
        if linked_period {
            let matches = preview["visible_matches"]
                .as_array()
                .expect("complete mask matches");
            let selected: Vec<_> = matches
                .iter()
                .filter(|item| item["selected"] == true)
                .collect();
            assert_eq!(
                selected.len(),
                if field_name.contains(".items.") || field_name == "or.0.hosts.0" {
                    2
                } else {
                    1
                }
            );
            let visible_outside: Vec<_> = matches
                .iter()
                .filter(|item| item["selected"] == false)
                .collect();
            if field_name == "ds.0.items.0"
                && (fixture["outside_item"].is_string() || fixture["outside_items"].is_array())
            {
                let expected = if fixture["outside_items"].is_array() {
                    strings(&fixture["outside_items"])
                } else {
                    vec![
                        fixture["outside_item"]
                            .as_str()
                            .expect("outside item")
                            .to_owned(),
                    ]
                };
                let observed: std::collections::BTreeSet<_> = visible_outside
                    .iter()
                    .map(|row| row["itemid"].as_str().expect("outside item"))
                    .collect();
                assert_eq!(observed, expected.iter().map(String::as_str).collect());
                post_api(
                    &app,
                    &format!("{local}/portable-pattern-confirm"),
                    decision.clone(),
                    StatusCode::CONFLICT,
                )
                .await;
                decision["acknowledge_visible_outside"] = json!(true);
            } else {
                assert!(visible_outside.is_empty());
            }
            if fixture["overlays"] == true && field_name == "problemhosts.0" {
                assert_eq!(selected[0]["hostid"], fixture["problem_hostid"]);
            }
        } else if field_name.contains(".items.") {
            let outside = preview["visible_matches"]
                .as_array()
                .expect("visible rows")
                .iter()
                .find(|row| row["selected"] == false)
                .expect("outside item match");
            outside_item_by_set.push(outside["itemid"].clone());
            post_api(
                &app,
                &format!("{local}/portable-pattern-confirm"),
                decision.clone(),
                StatusCode::CONFLICT,
            )
            .await;
            decision["acknowledge_visible_outside"] = json!(true);
        }
        post_api(
            &app,
            &format!("{local}/portable-pattern-confirm"),
            decision,
            StatusCode::OK,
        )
        .await;
    }
    if linked_period {
        let mut stale = plan_request.clone();
        stale["revision"] = json!(saved.revision + 1);
        post_api(&app, &prepare, stale, StatusCode::CONFLICT).await;
        if distinct_roles {
            app.reopen().await;
            post_api(
                &app,
                &connect,
                json!({"secret":setting("ZDS_DYNAMIC_TOKEN")}),
                StatusCode::OK,
            )
            .await;
            post_api(
                &app,
                &format!("/api/connections/{connection}/enable-writes"),
                json!({"confirmed":true}),
                StatusCode::OK,
            )
            .await;
            let reopened = store
                .get(&saved.local_id)
                .expect("reopen")
                .expect("saved draft");
            assert_eq!(reopened.revision, saved.revision);
            assert_eq!(reopened.bundle, saved.bundle);
        }
    } else if lost {
        assert_eq!(outside_item_by_set.len(), 2);
        assert_eq!(outside_item_by_set[0], outside_item_by_set[1]);
    } else {
        // Acknowledging an outside match never grants that host a target slot.
        let field = addresses
            .iter()
            .find(|(_, name)| name.contains(".hosts.0"))
            .expect("host mask")
            .0;
        let review = review_request(field);
        for (fault, status) in [
            (OUTSIDE_HOST, StatusCode::CONFLICT),
            (CLEAN, StatusCode::OK),
        ] {
            wire.fault.store(fault, SeqCst);
            let preview = post_api(
                &app,
                &format!("{local}/portable-pattern-review"),
                review.clone(),
                StatusCode::OK,
            )
            .await;
            post_api(
                &app,
                &format!("{local}/portable-pattern-confirm"),
                mask_confirmation(review.clone(), &preview["fingerprint"], true),
                StatusCode::OK,
            )
            .await;
            post_api(&app, &prepare, plan_request.clone(), status).await;
            assert_eq!(wire.sent.load(SeqCst), 0);
        }
    }
    // The portable draft remains publishable when the source becomes unavailable.
    wire.hide_source.store(1, SeqCst);
    let mut faults = vec![
        HOST_HIDDEN,
        ITEM_HIDDEN,
        OUTSIDE_HOST,
        COUNT_MISMATCH,
        ITEM_ADDED,
        ACCESS_LOST,
    ];
    if linked_period {
        faults.extend([PROVIDER_ITEM_HIDDEN, VERSION_CHANGED]);
    }
    if !wire.lld_itemids.is_empty() {
        for fault in [LLD_PROTOTYPE_DISABLED, LLD_RECLASSIFIED] {
            wire.lld_fault_hits.store(0, SeqCst);
            wire.fault.store(fault, SeqCst);
            post_api(&app, &prepare, plan_request.clone(), StatusCode::CONFLICT).await;
            assert!(wire.lld_fault_hits.load(SeqCst) > 0, "plan fault {fault}");
            assert_eq!(wire.sent.load(SeqCst), 0);
            wire.fault.store(CLEAN, SeqCst);
        }
        faults.extend([
            LLD_INSTANCE_LOST,
            LLD_RECLASSIFIED,
            LLD_PROTOTYPE_DISABLED,
            LLD_PROTOTYPE_ORIGIN_CHANGED,
            LLD_HOST_CHANGED,
        ]);
        if wire.lld_itemids.len() == 2 {
            faults.push(LLD_SECOND_INSTANCE_LOST);
        }
    }
    for fault in faults.into_iter().filter(|_| !linked_update) {
        let plan = post_api(&app, &prepare, plan_request.clone(), StatusCode::OK).await;
        wire.lld_fault_hits.store(0, SeqCst);
        wire.fault.store(fault, SeqCst);
        let request = json!({"handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true,"name":name});
        let (_, report) = app
            .call(
                "POST",
                &format!("{local}/publication/confirm"),
                Some(request),
            )
            .await;
        assert!(report["state"] != "verified");
        if fault >= LLD_INSTANCE_LOST {
            assert!(
                wire.lld_fault_hits.load(SeqCst) > 0,
                "confirm fault {fault}"
            );
        }
        assert_eq!(wire.sent.load(SeqCst), 0);
        wire.fault.store(CLEAN, SeqCst);
    }
    let plan = if use_client {
        run_grouped_client(
            &app,
            &saved.local_id,
            json!({"kind":"create","input":plan_request}),
        )
        .await
    } else {
        post_api(&app, &prepare, plan_request, StatusCode::OK).await
    };
    if linked_period {
        assert_eq!(
            plan["plan"]["contracts"],
            json!(["create_copied_graph_period_patterns_and_clock_8_0_0"])
        );
    }
    let operation = plan["plan"]["plan_id"].as_str().expect("plan id");
    let mut expected = fixture["expected"].clone();
    expected["name"] = json!(name);
    *wire.expected.lock().expect("write fixture") = Some(expected.clone());
    if lost {
        wire.fault.store(LOST, SeqCst);
    }
    let confirm = json!({"handle":plan["handle"],"plan_id":operation,"confirmed":true,"name":name});
    let result = if use_client {
        run_grouped_client(
            &app,
            &saved.local_id,
            json!({"kind":"confirm","input":confirm}),
        )
        .await
    } else {
        post_api(
            &app,
            &format!("{local}/publication/confirm"),
            confirm.clone(),
            StatusCode::OK,
        )
        .await
    };
    let state = if lost { "unknown_outcome" } else { "verified" };
    assert_eq!(result["state"], state);
    assert_eq!(wire.sent.load(SeqCst), 1);
    let _ = app
        .call(
            "POST",
            &format!("{local}/publication/confirm"),
            Some(confirm),
        )
        .await;
    assert_eq!(wire.sent.load(SeqCst), 1);
    if lost {
        app.reopen().await;
        wire.fault.store(CLEAN, SeqCst);
        post_api(
            &app,
            &connect,
            json!({"secret":setting("ZDS_DYNAMIC_TOKEN")}),
            StatusCode::OK,
        )
        .await;
        let checked = post_api(
            &app,
            &format!("/api/publication/journal/{operation}/reconcile"),
            json!({}),
            StatusCode::OK,
        )
        .await;
        assert_eq!(checked["state"], "reconciled_verified");
    }
    let journal = PublishJournal::new(app.storage.path().to_path_buf());
    assert_eq!(journal.entry(operation).expect("durable journal").sends, 1);
    assert_eq!(wire.sent.load(SeqCst), 1);
    let (status, deployments) = app.call("GET", &format!("{local}/deployments"), None).await;
    assert_eq!(status, StatusCode::OK);
    let dashboard_id = deployments["deployments"][0]["dashboard"]["dashboardid"]
        .as_str()
        .expect("target ID");
    let observed = audit(&wire, dashboard_id).await;
    assert_ne!(observed["dashboardid"], source["dashboardid"]);
    for (new_page, old_page) in observed["pages"]
        .as_array()
        .expect("target pages")
        .iter()
        .zip(source["pages"].as_array().expect("source pages"))
    {
        assert_ne!(new_page["dashboard_pageid"], old_page["dashboard_pageid"]);
        for (new_widget, old_widget) in new_page["widgets"]
            .as_array()
            .expect("target widgets")
            .iter()
            .zip(old_page["widgets"].as_array().expect("source widgets"))
        {
            assert_ne!(new_widget["widgetid"], old_widget["widgetid"]);
        }
    }
    assert_eq!(observed["userid"], fixture["owner"]);
    assert_eq!(observed["private"], "1");
    assert_eq!(observed["users"], json!([]));
    assert_eq!(observed["userGroups"], json!([]));
    assert_eq!(dashboard_content(&observed), dashboard_content(&expected));
    if linked_update {
        update_linked_period_panel(
            &mut app,
            &wire,
            connection,
            &fixture,
            &saved,
            &deployments["deployments"][0],
            observed,
        )
        .await;
    }
    assert_eq!(source, audit(&wire, &wire.source).await);
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            None,
        )
        .await;
    task.abort();
}

async fn update_linked_period_panel(
    app: &mut App,
    wire: &Wire,
    connection: &str,
    fixture: &Value,
    saved: &OfflineDashboard,
    deployment: &Value,
    before: Value,
) {
    let local = format!("/api/drafts/{}", saved.local_id);
    let dashboard_path = format!("/api/library/offline-dashboards/{}", saved.local_id);
    let use_client = fixture["grouped_client"] == true;
    let second_lld = fixture["replacement_second_itemid"].is_string();
    let plan_path = format!("{local}/portable-publication/update-plan");
    let update_request = |revision| {
        json!({
            "connection_id":connection,"revision":revision,
            "intent":{"kind":"update_created","deployment_id":deployment["deployment_id"]}
        })
    };
    let store = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    let ProjectRoot::Dashboard(root) = &saved.bundle.project.root else {
        panic!("dashboard draft");
    };
    if let Some(itemid) = fixture["same_host_lld_itemid"]
        .as_str()
        .filter(|_| !second_lld)
    {
        assert_ne!(before["name"], root.name);
        let revision = saved.revision;
        let (status, sources) = app
            .call(
                "GET",
                &format!("{local}/portable-sources?revision={revision}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        let address = &sources[0];
        let review = json!({
            "revision":revision,"page_index":address["page_index"],"widget_index":address["widget_index"],
            "field_index":address["field_index"],"hostid":fixture["provider_hostids"][0]
        });
        let visible = post_api(
            app,
            &format!("{local}/portable-lld-review"),
            review.clone(),
            StatusCode::OK,
        )
        .await;
        post_api(
            app,
            &format!("{local}/portable-lld-confirm"),
            json!({
                "review":review,"fingerprint":visible["fingerprint"],"itemid":itemid
            }),
            StatusCode::OK,
        )
        .await;
        let plan = post_api(app, &plan_path, update_request(revision), StatusCode::OK).await;
        let changes = plan["plan"]["changes"]
            .as_array()
            .expect("binding-only preview");
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0]["name"], "ds.0.itemids.0");
        assert_eq!(wire.updates.load(SeqCst), 0);
    }
    let new_name = format!(
        "{} replacement",
        fixture["target"].as_str().expect("target name")
    );
    post_api(
        app,
        &dashboard_path,
        json!({
            "expected_revision":saved.revision,"name":new_name,
            "page_order":root.pages.iter().map(|page| &page.id).collect::<Vec<_>>(),
            "append_page_ids":[],"rotation":root.rotation,
        }),
        StatusCode::OK,
    )
    .await;
    let page = &root.pages[0];
    let page_path = format!("{dashboard_path}/pages/{}", page.id);
    let lease = post_api(
        app,
        &format!("{page_path}/edit-session"),
        json!({"take_over":false}),
        StatusCode::OK,
    )
    .await;
    let token = lease["token"].as_str().expect("editor lease");
    let patterns = json!({
        "ds.0.hosts.0":fixture["replacement_host_name"],
        "problemhosts.0":fixture["replacement_host_name"],
        "ds.0.items.0":fixture["new_mask"],
        "or.0.items.0":fixture["new_mask"]
    });
    let (status, response) = app
        .editor_call(
            &page_path,
            token,
            json!({
                "expected_revision":saved.revision+1,
                "page":{"name":page.name,"display_period":page.display_period,
                    "catalogs":saved.catalog_versions,"roles":saved.bundle.project.roles,
                    "widgets":[
                        {"kind":"preserved","widget_id":page.widgets[0].id()},
                        {"kind":"preserved","widget_id":page.widgets[1].id(),"patterns":patterns}
                    ]}
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let (status, _) = app
        .editor_call(
            &format!("{page_path}/edit-session/release"),
            token,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let edited = store
        .get(&saved.local_id)
        .expect("draft")
        .expect("saved edit");
    let revision = edited.revision;
    assert_eq!(revision, saved.revision + 2);
    let request = update_request(revision);
    let mut stale = request.clone();
    stale["revision"] = json!(revision - 1);
    post_api(app, &plan_path, stale, StatusCode::CONFLICT).await;
    post_api(app, &plan_path, request.clone(), StatusCode::CONFLICT).await;

    if use_client {
        let second_item = if second_lld {
            &fixture["replacement_second_itemid"]
        } else {
            &fixture["target_explicit_itemids"][1]
        };
        run_grouped_client(
            app,
            &saved.local_id,
            json!({
                "kind":"review",
                "provider":[fixture["replacement_hostid"],fixture["provider_hostids"][1]],
                "items":[fixture["replacement_itemid"],second_item],
                "targets":[fixture["replacement_hostid"],fixture["hostids"][1]]
            }),
        )
        .await;
    }

    let (status, sources) = app
        .call(
            "GET",
            &format!("{local}/portable-sources?revision={revision}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    for (index, address) in sources
        .as_array()
        .expect("provider fields")
        .iter()
        .enumerate()
        .filter(|_| !use_client)
    {
        let hostid = if index == 0 {
            &fixture["replacement_hostid"]
        } else {
            &fixture["provider_hostids"][1]
        };
        let itemid = match (index, second_lld) {
            (0, _) => &fixture["replacement_itemid"],
            (1, true) => &fixture["replacement_second_itemid"],
            _ => &fixture["target_explicit_itemids"][1],
        };
        let review = json!({
            "revision":revision,"page_index":address["page_index"],"widget_index":address["widget_index"],
            "field_index":address["field_index"],"hostid":hostid
        });
        let visible = post_api(
            app,
            &format!("{local}/portable-lld-review"),
            review.clone(),
            StatusCode::OK,
        )
        .await;
        assert!(
            visible["candidates"]
                .as_array()
                .expect("source candidates")
                .iter()
                .any(|row| row["itemid"] == *itemid)
        );
        if index == 0 || second_lld {
            assert!(
                visible["candidates"]
                    .as_array()
                    .expect("LLD candidates")
                    .len()
                    >= 2
            );
            post_api(
                app,
                &format!("{local}/portable-lld-confirm"),
                json!({
                    "review":review,"fingerprint":visible["fingerprint"],"itemid":null
                }),
                StatusCode::CONFLICT,
            )
            .await;
        }
        post_api(
            app,
            &format!("{local}/portable-lld-confirm"),
            json!({
                "review":review,"fingerprint":visible["fingerprint"],"itemid":itemid
            }),
            StatusCode::OK,
        )
        .await;
    }

    let ProjectRoot::Dashboard(root) = &edited.bundle.project.root else {
        panic!("edited dashboard");
    };
    let zdashstitch_core::formats::Widget::Zabbix { fields, .. } = &root.pages[0].widgets[1] else {
        panic!("linked consumer");
    };
    let targets = json!([
        {"slot_id":"target-1","host":{"hostid":fixture["replacement_hostid"],"host":"","name":""}},
        {"slot_id":"target-2","host":{"hostid":fixture["hostids"][1],"host":"","name":""}},
    ]);
    for (field_index, field) in fields.iter().enumerate() {
        if use_client || !matches!(field.value, ZabbixWidgetFieldValue::DynamicPattern { .. }) {
            continue;
        }
        let review = json!({"revision":revision,"page_index":0,"widget_index":1,"field_index":field_index,"targets":targets});
        let visible = post_api(
            app,
            &format!("{local}/portable-pattern-review"),
            review.clone(),
            StatusCode::OK,
        )
        .await;
        let outside = visible["visible_matches"]
            .as_array()
            .expect("visible matches")
            .iter()
            .any(|row| row["selected"] == false);
        post_api(
            app,
            &format!("{local}/portable-pattern-confirm"),
            mask_confirmation(review, &visible["fingerprint"], outside),
            StatusCode::OK,
        )
        .await;
    }
    let confirm_path = format!("{local}/publication/confirm");
    let confirmation = |plan: &Value| json!({"handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true});
    let journal = PublishJournal::new(app.storage.path().to_path_buf());
    let faults: &[u8] = if second_lld {
        &[LLD_SECOND_INSTANCE_LOST]
    } else {
        &[
            UPDATE_TARGET_CHANGED,
            UPDATE_EDIT_DENIED,
            VERSION_CHANGED,
            ITEM_ADDED,
            LLD_INSTANCE_LOST,
        ]
    };
    for &fault in faults {
        let plan = post_api(app, &plan_path, request.clone(), StatusCode::OK).await;
        wire.lld_fault_hits.store(0, SeqCst);
        wire.fault.store(fault, SeqCst);
        let (status, report) = app
            .call("POST", &confirm_path, Some(confirmation(&plan)))
            .await;
        wire.fault.store(CLEAN, SeqCst);
        let id = plan["plan"]["plan_id"].as_str().expect("update plan ID");
        if status == StatusCode::OK {
            assert!(
                matches!(
                    report["state"].as_str(),
                    Some("conflict" | "failed_before_send")
                ),
                "fault {fault}"
            );
            assert_eq!(journal.entry(id).expect("blocked update").sends, 0);
        } else {
            assert_eq!(status, StatusCode::CONFLICT, "fault {fault}");
            assert!(journal.entry(id).is_err());
        }
        if matches!(fault, LLD_INSTANCE_LOST | LLD_SECOND_INSTANCE_LOST) {
            assert!(wire.lld_fault_hits.load(SeqCst) > 0, "fault {fault}");
        }
        assert_eq!(wire.updates.load(SeqCst), 0, "fault {fault}");
    }

    let dashboardid = before["dashboardid"].as_str().expect("prior dashboard ID");
    assert_eq!(audit(wire, dashboardid).await, before);
    let plan = if use_client {
        run_grouped_client(
            app,
            &saved.local_id,
            json!({"kind":"update","input":request}),
        )
        .await
    } else {
        post_api(app, &plan_path, request, StatusCode::OK).await
    };
    assert_eq!(plan["plan"]["action"], "update_created");
    assert_eq!(plan["plan"]["write_requests"], 1);
    let changes = plan["plan"]["changes"].as_array().expect("preview changes");
    assert_eq!(changes.len(), 6 + usize::from(second_lld));
    assert!(changes.iter().any(|change| change["kind"] == "name"
        && change["before"] == before["name"]
        && change["after"] == new_name));
    assert!(changes.iter().any(|change| {
        change["name"] == "ds.0.itemids.0"
            && change["after"].as_str().is_some_and(|label| {
                label.starts_with(
                    fixture["replacement_host_name"]
                        .as_str()
                        .expect("replacement host name"),
                )
            })
    }));

    let mut expected = before.clone();
    expected["name"] = json!(new_name);
    let widgets = expected["pages"][0]["widgets"]
        .as_array_mut()
        .expect("existing graph pair");
    for (index, widget) in widgets.iter_mut().enumerate() {
        for field in widget["fields"].as_array_mut().expect("widget fields") {
            if index == 0 && field["name"] == "ds.0.itemids.0" {
                field["value"] = fixture["replacement_itemid"].clone();
            } else if index == 0 && second_lld && field["name"] == "ds.0.itemids.1" {
                field["value"] = fixture["replacement_second_itemid"].clone();
            } else if index == 1
                && let Some(value) = field["name"].as_str().and_then(|key| patterns.get(key))
            {
                field["value"] = value.clone();
            }
        }
    }
    let widget_patches: Vec<_> = widgets
        .iter()
        .map(|widget| json!({"widgetid":widget["widgetid"],"fields":widget["fields"]}))
        .collect();
    *wire.expected_update.lock().expect("expected write") = Some(json!({
        "dashboardid":dashboardid,"name":new_name,"pages":[
            {"dashboard_pageid":before["pages"][0]["dashboard_pageid"],"widgets":widget_patches},
            {"dashboard_pageid":before["pages"][1]["dashboard_pageid"]},
        ]
    }));

    let id = plan["plan"]["plan_id"].as_str().expect("update ID");
    let lost = fixture["lose_update"].as_bool().unwrap_or(true);
    if lost {
        wire.fault.store(UPDATE_LOST, SeqCst);
    }
    let report = if use_client {
        run_grouped_client(
            app,
            &saved.local_id,
            json!({"kind":"confirm","input":confirmation(&plan)}),
        )
        .await
    } else {
        post_api(app, &confirm_path, confirmation(&plan), StatusCode::OK).await
    };
    let initial_state = if lost { "unknown_outcome" } else { "verified" };
    assert_eq!(report["state"], initial_state, "{report}");
    assert_eq!(journal.entry(id).expect("durable update").sends, 1);
    let _ = app
        .call("POST", &confirm_path, Some(confirmation(&plan)))
        .await;
    if lost {
        app.reopen().await;
        wire.fault.store(CLEAN, SeqCst);
        post_api(
            app,
            &format!("/api/connections/{connection}/connect"),
            json!({"secret":setting("ZDS_DYNAMIC_TOKEN")}),
            StatusCode::OK,
        )
        .await;
        let reconciled = post_api(
            app,
            &format!("/api/publication/journal/{id}/reconcile"),
            json!({}),
            StatusCode::OK,
        )
        .await;
        assert_eq!(reconciled["state"], "reconciled_verified");
    }
    assert_eq!(journal.entry(id).expect("reconciled update").sends, 1);
    assert_eq!(wire.updates.load(SeqCst), 1);
    let (status, deployments) = app.call("GET", &format!("{local}/deployments"), None).await;
    assert_eq!(status, StatusCode::OK);
    let updated = &deployments["deployments"][0];
    assert_eq!(updated["deployment_id"], deployment["deployment_id"]);
    assert_eq!(updated["last_operation_id"], id);
    assert_eq!(updated["source_revision"], revision);
    assert_eq!(
        updated["dashboard"]["pages"],
        deployment["dashboard"]["pages"]
    );
    let mut observed = audit(wire, dashboardid).await;
    for snapshot in [&mut observed, &mut expected] {
        for page in snapshot["pages"].as_array_mut().expect("pages") {
            for widget in page["widgets"].as_array_mut().expect("widgets") {
                widget["fields"]
                    .as_array_mut()
                    .expect("fields")
                    .sort_by_cached_key(Value::to_string);
            }
        }
    }
    assert_eq!(observed, expected);
    if fixture["grow_linked"] == true || fixture["grow_linked"] == "both" {
        grow_linked_period_panel(app, wire, connection, fixture, &edited, updated, observed).await;
    }
}

async fn grow_linked_period_panel(
    app: &App,
    wire: &Wire,
    connection: &str,
    fixture: &Value,
    draft: &OfflineDashboard,
    deployment: &Value,
    baseline: Value,
) {
    let local = format!("/api/drafts/{}", draft.local_id);
    let ProjectRoot::Dashboard(root) = &draft.bundle.project.root else {
        panic!("dashboard draft")
    };
    let page = format!(
        "/api/library/offline-dashboards/{}/pages/{}",
        draft.local_id, root.pages[0].id
    );
    let lease = post_api(
        app,
        &format!("{page}/edit-session"),
        json!({"take_over":false}),
        StatusCode::OK,
    )
    .await;
    let token = lease["token"].as_str().expect("growth edit lease");
    let path = format!("{page}/role-growth");
    let both = fixture["grow_linked"] == "both";
    let mut grow = json!({"expected_revision":draft.revision,"role_id":"provider","operation":{"kind":"shared"}});
    if both {
        for invalid in [
            "*",
            "",
            fixture["replacement_host_name"]
                .as_str()
                .expect("existing host"),
        ] {
            let mut request = grow.clone();
            request["operation"] = json!({"kind":"linked_period","consumer_host":invalid});
            assert_eq!(
                app.editor_call(&path, token, request).await.0,
                StatusCode::CONFLICT
            );
        }
        grow["operation"] =
            json!({"kind":"linked_period","consumer_host":fixture["added_host_name"]});
    }
    let (status, preview) = app.editor_call(&path, token, grow.clone()).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(
        preview["preview"]["pages"][0]["widgets"][0]["added_rows"],
        1
    );
    assert_eq!(
        preview["preview"]["pages"][0]["widgets"]
            .as_array()
            .map(Vec::len),
        Some(1 + usize::from(both))
    );
    if both {
        assert_eq!(
            preview["preview"]["pages"][0]["widgets"][1]["added_host_pattern"],
            fixture["added_host_name"]
        );
    }
    grow["confirmation"] = json!("invalid");
    assert_eq!(
        app.editor_call(&path, token, grow.clone()).await.0,
        StatusCode::CONFLICT
    );
    grow["confirmation"] = preview["preview"]["fingerprint"].clone();
    assert_eq!(
        app.editor_call(&path, token, grow.clone()).await.0,
        StatusCode::OK
    );
    assert_eq!(
        app.editor_call(&path, token, grow).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.editor_call(&format!("{page}/edit-session/release"), token, json!({}))
            .await
            .0,
        StatusCode::OK
    );

    let revision = draft.revision + 1;
    let input = json!({"connection_id":connection,"revision":revision,
        "intent":{"kind":"update_created","deployment_id":deployment["deployment_id"]}});
    let path = format!("{local}/portable-publication/update-plan");
    post_api(app, &path, input.clone(), StatusCode::CONFLICT).await;
    let mut targets = vec![
        fixture["replacement_hostid"].clone(),
        fixture["hostids"][1].clone(),
    ];
    if both {
        targets.push(fixture["provider_hostids"][0].clone());
    }
    let mut review = json!({
        "kind":"review","provider":[fixture["replacement_hostid"],fixture["provider_hostids"][1],fixture["provider_hostids"][0]],
        "items":[fixture["replacement_itemid"],fixture["target_explicit_itemids"][1],fixture["lld_target_itemid"]],
        "targets":targets
    });
    if both {
        review["addedHost"] =
            json!({"id":fixture["provider_hostids"][0], "name":fixture["added_host_name"]});
    }
    run_grouped_client(app, &draft.local_id, review).await;
    post_api(app, &format!("{local}/portable-publication/plan"), json!({
        "connection_id":connection,"revision":revision,"name":fixture["target"],"create_another":true
    }), StatusCode::CONFLICT).await;
    let plan =
        run_grouped_client(app, &draft.local_id, json!({"kind":"update","input":input})).await;
    let request = |plan: &Value| json!({"handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true});
    let changes = plan["plan"]["changes"]
        .as_array()
        .expect("additions in preview");
    assert_eq!(changes.len(), 2 + usize::from(both));
    assert!(
        changes
            .iter()
            .all(|change| change["kind"] == "field" && change["before"].is_null())
    );
    assert!(
        changes
            .iter()
            .any(|change| change["name"] == "ds.0.itemids.2")
    );
    if both {
        assert!(changes.iter().any(|change| change["name"] == "ds.0.hosts.2"
            && change["after"] == fixture["added_host_name"]));
    }
    let confirm_path = format!("{local}/publication/confirm");
    wire.lld_fault_hits.store(0, SeqCst);
    wire.fault.store(LLD_INSTANCE_LOST, SeqCst);
    let (_, blocked) = app.call("POST", &confirm_path, Some(request(&plan))).await;
    wire.fault.store(CLEAN, SeqCst);
    assert_ne!(blocked["state"], "verified");
    assert!(wire.lld_fault_hits.load(SeqCst) > 0);
    assert_eq!(wire.updates.load(SeqCst), 1);
    if both {
        for fault in [
            UPDATE_TARGET_CHANGED,
            UPDATE_EDIT_DENIED,
            VERSION_CHANGED,
            ITEM_ADDED,
        ] {
            let plan = post_api(app, &path, input.clone(), StatusCode::OK).await;
            wire.fault.store(fault, SeqCst);
            let (_, result) = app.call("POST", &confirm_path, Some(request(&plan))).await;
            wire.fault.store(CLEAN, SeqCst);
            assert_ne!(result["state"], "verified", "fault {fault}");
            assert_eq!(wire.updates.load(SeqCst), 1, "fault {fault}");
        }
    }

    let dashboard_id = baseline["dashboardid"].as_str().expect("linked dashboard");
    let mut expected = baseline.clone();
    let fields = expected["pages"][0]["widgets"][0]["fields"]
        .as_array_mut()
        .expect("provider fields");
    let color = fields
        .iter()
        .find(|field| field["name"] == "ds.0.color.0")
        .expect("existing color");
    let added = [
        json!({"type":"4","name":"ds.0.itemids.2","value":fixture["lld_target_itemid"]}),
        json!({"type":"1","name":"ds.0.color.2","value":color["value"]}),
    ];
    fields.extend(added);
    // The writer uses the current server's serialization followed by the two additions.
    let latest = audit(wire, dashboard_id).await;
    let mut wire_fields = latest["pages"][0]["widgets"][0]["fields"]
        .as_array()
        .expect("wire fields")
        .clone();
    wire_fields.extend(fields[fields.len() - 2..].iter().cloned());
    let mut consumer_patch = json!({"widgetid":baseline["pages"][0]["widgets"][1]["widgetid"]});
    if both {
        let host = json!({"type":"1","name":"ds.0.hosts.2","value":fixture["added_host_name"]});
        expected["pages"][0]["widgets"][1]["fields"]
            .as_array_mut()
            .expect("consumer fields")
            .push(host.clone());
        let mut fields = latest["pages"][0]["widgets"][1]["fields"]
            .as_array()
            .expect("consumer wire fields")
            .clone();
        fields.push(host);
        consumer_patch["fields"] = json!(fields);
    }
    *wire
        .expected_update
        .lock()
        .expect("additional update fixture") = Some(json!({
        "dashboardid":dashboard_id,
        "pages":[
            {"dashboard_pageid":baseline["pages"][0]["dashboard_pageid"],"widgets":[
                {"widgetid":baseline["pages"][0]["widgets"][0]["widgetid"],"fields":wire_fields},
                consumer_patch
            ]},
            {"dashboard_pageid":baseline["pages"][1]["dashboard_pageid"]}
        ]
    }));
    let plan =
        run_grouped_client(app, &draft.local_id, json!({"kind":"update","input":input})).await;
    let confirm = request(&plan);
    if both {
        wire.fault.store(GROWTH_UPDATE_LOST, SeqCst);
    }
    let report = run_grouped_client(
        app,
        &draft.local_id,
        json!({"kind":"confirm","input":confirm}),
    )
    .await;
    assert_eq!(
        report["state"],
        if both { "unknown_outcome" } else { "verified" },
        "{report}"
    );
    let journal = PublishJournal::new(app.storage.path().to_path_buf());
    let operation = plan["plan"]["plan_id"].as_str().expect("growth operation");
    assert_eq!(journal.entry(operation).expect("growth journal").sends, 1);
    let _ = app.call("POST", &confirm_path, Some(confirm)).await;
    if both {
        wire.fault.store(CLEAN, SeqCst);
        let reconciled = post_api(
            app,
            &format!("/api/publication/journal/{operation}/reconcile"),
            json!({}),
            StatusCode::OK,
        )
        .await;
        assert_eq!(reconciled["state"], "reconciled_verified");
        assert_eq!(
            journal.entry(operation).expect("reconciled growth").sends,
            1
        );
    }
    assert_eq!(wire.updates.load(SeqCst), 2);
    let mut observed = audit(wire, dashboard_id).await;
    for snapshot in [&mut observed, &mut expected] {
        for page in snapshot["pages"].as_array_mut().expect("pages") {
            for widget in page["widgets"].as_array_mut().expect("widgets") {
                widget["fields"]
                    .as_array_mut()
                    .expect("fields")
                    .sort_by_cached_key(Value::to_string);
            }
        }
    }
    assert_eq!(observed, expected);
}
