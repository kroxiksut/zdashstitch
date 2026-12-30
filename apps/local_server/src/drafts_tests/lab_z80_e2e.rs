// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

#[path = "copied_graph_rows.rs"]
mod copied_graph_rows;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

#[path = "role_growth.rs"]
mod role_growth;
#[path = "universal_graph_update.rs"]
pub(super) mod universal_graph_update;
#[path = "universal_memory.rs"]
pub(super) mod universal_memory;

const MEMORY_METRIC: &str = "Test memory used";
const MEMORY_KEY: &str = "zdashstitch.gui.memory.used";
const OTHER_TEMPLATE: &str = r#"{"zabbix_export":{"version":"8.0","templates":[{"uuid":"bdf9b7327ae34f1db3e9390f5169dfb1","template":"E2E CPU","items":[{"uuid":"0d7929bdec5b4b198fe24320e4600cab","name":"Test CPU load","key":"zdashstitch.e2e.cpu.load","value_type":"FLOAT","units":"%"}]}]}}"#;

struct Wire {
    upstream: reqwest::Url,
    client: reqwest::Client,
    title: String,
    datasets: Vec<Vec<String>>,
    appearance: Option<(&'static str, String)>,
    copied_pair_pages: Option<Value>,
    calls: StdMutex<Vec<String>>,
    source: StdMutex<Option<String>>,
    update_pages: StdMutex<Option<Value>>,
    creates: AtomicUsize,
    updates: AtomicUsize,
    stale: AtomicBool,
    lost: AtomicBool,
}

async fn forward(
    State(wire): State<Arc<Wire>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let method = string(&body["method"]);
    wire.calls
        .lock()
        .unwrap_or_else(|_| panic!("lab call history"))
        .push(method.to_owned());
    let params = &body["params"];
    let source = wire
        .source
        .lock()
        .unwrap_or_else(|_| panic!("source lock"))
        .clone();
    if method == "dashboard.get"
        && wire.copied_pair_pages.is_some()
        && wire.lost.load(SeqCst)
        && source.is_some()
    {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    match method {
        "dashboard.create" if wire.copied_pair_pages.is_some() => {
            assert_eq!(params["name"], wire.title);
            assert_eq!(params["private"], "1");
            assert!(params.get("userid").is_none());
            for list in ["users", "userGroups"] {
                assert!(params.get(list).is_none_or(|rows| rows == &json!([])));
            }
            let expected = wire
                .copied_pair_pages
                .as_ref()
                .unwrap_or_else(|| panic!("pair pages"));
            copied_graph_rows::compare_pair_pages(&params["pages"], expected);
            assert_eq!(wire.creates.fetch_add(1, SeqCst), 0);
        }
        "dashboard.create" => {
            assert_eq!(params["name"], wire.title);
            assert!(params.get("userid").is_none());
            assert_eq!(params["private"], "1");
            for list in ["users", "userGroups"] {
                assert!(params.get(list).is_none_or(|rows| rows == &json!([])));
            }
            assert_eq!(params["pages"].as_array().map(Vec::len), Some(1));
            assert_eq!(
                params["pages"][0]["widgets"].as_array().map(Vec::len),
                Some(1)
            );
            let widget = &params["pages"][0]["widgets"][0];
            assert_eq!(widget["type"], "svggraph");
            let fields = widget["fields"]
                .as_array()
                .unwrap_or_else(|| panic!("create fields"));
            assert_eq!(
                fields.len(),
                wire.datasets
                    .iter()
                    .map(|items| 1 + items.len() * 2)
                    .sum::<usize>()
                    + wire
                        .appearance
                        .as_ref()
                        .map_or(0, |(name, _)| if *name == "combo" { 2 } else { 1 })
            );
            if let Some((name, expected)) = &wire.appearance {
                let field_name = if *name == "combo" {
                    "show_hostnames"
                } else {
                    *name
                };
                assert!(fields.iter().any(|field| field["name"] == field_name
                    && (field["type"] == "0" || field["type"] == 0)
                    && field["value"] == expected.as_str()));
                if wire
                    .appearance
                    .as_ref()
                    .is_some_and(|(name, _)| *name == "combo")
                {
                    assert!(fields.iter().any(|field| field["name"] == "legend"
                        && (field["type"] == "0" || field["type"] == 0)
                        && field["value"] == "0"));
                }
            }
            for (dataset, items) in wire.datasets.iter().enumerate() {
                for (index, id) in items.iter().enumerate() {
                    let name = format!("ds.{dataset}.itemids.{index}");
                    assert!(
                        fields
                            .iter()
                            .any(|field| field["name"] == name && field["value"] == *id)
                    );
                }
            }
            assert!(source.is_none());
            assert_eq!(wire.creates.fetch_add(1, SeqCst), 0);
        }
        "dashboard.update" => {
            assert_eq!(Some(string(&params["dashboardid"])), source.as_deref());
            assert_eq!(params.as_object().map(serde_json::Map::len), Some(2));
            let expected = wire
                .update_pages
                .lock()
                .unwrap_or_else(|_| panic!("expected update lock"));
            let expected = expected
                .as_ref()
                .unwrap_or_else(|| panic!("approved update pages"));
            if wire.copied_pair_pages.is_some() {
                let canonical =
                    |pages: &Value| zdashstitch_zabbix::canonical_document(&json!({"pages":pages}));
                comparable(&canonical(&params["pages"]), &canonical(expected));
            } else {
                comparable(&params["pages"], expected);
            }
            assert_eq!(wire.updates.fetch_add(1, SeqCst), 0);
        }
        _ => assert!(zdashstitch_zabbix::read_only_allowlist().contains(&method)),
    }

    let mut request = wire.client.post(wire.upstream.clone()).json(&body);
    if let Some(auth) = headers.get(header::AUTHORIZATION) {
        request = request.header(header::AUTHORIZATION, auth);
    }
    let mut reply: Value = request
        .send()
        .await
        .unwrap_or_else(|_| panic!("lab transport"))
        .json()
        .await
        .unwrap_or_else(|_| panic!("lab JSON"));
    if method == "dashboard.create" {
        *wire.source.lock().unwrap_or_else(|_| panic!("source lock")) =
            Some(string(&reply["result"]["dashboardids"][0]).to_owned());
        if wire.copied_pair_pages.is_some() && wire.lost.load(SeqCst) {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    } else if method == "dashboard.update" && wire.lost.load(SeqCst) {
        assert_eq!(reply["result"]["dashboardids"][0], params["dashboardid"]);
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    } else if method == "dashboard.get"
        && source
            .as_ref()
            .is_some_and(|id| params["dashboardids"] == json!([id]))
    {
        if wire.lost.load(SeqCst) && wire.updates.load(SeqCst) != 0 {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        if wire.stale.load(SeqCst)
            && let Some(row) = reply["result"].get_mut(0)
        {
            row["name"] = json!("Changed after preview");
        }
    }
    Json(reply).into_response()
}

// Only JSON scalar representation differs between the update encoder and a read response.
fn comparable(got: &Value, expected: &Value) {
    match (got, expected) {
        (Value::Object(got), Value::Object(expected)) => {
            assert_eq!(got.len(), expected.len());
            for (key, value) in expected {
                comparable(&got[key], value);
            }
        }
        (Value::Array(got), Value::Array(expected)) => {
            assert_eq!(got.len(), expected.len());
            for (got, expected) in got.iter().zip(expected) {
                comparable(got, expected);
            }
        }
        (Value::Number(got), Value::String(expected)) => assert_eq!(&got.to_string(), expected),
        _ => assert_eq!(got, expected),
    }
}

impl Wire {
    async fn audit(&self, id: &str) -> Value {
        let response: Value = self
            .client
            .post(self.upstream.clone())
            .bearer_auth(env("ZDS_E2E_AUDIT"))
            .json(
                &json!({"jsonrpc":"2.0", "id":1, "method":"dashboard.get", "params":{
                    "dashboardids":[id], "output":"extend", "selectPages":"extend",
                    "selectUsers":"extend", "selectUserGroups":"extend"
                }}),
            )
            .send()
            .await
            .unwrap_or_else(|_| panic!("audit transport"))
            .json()
            .await
            .unwrap_or_else(|_| panic!("audit JSON"));
        assert_eq!(response["result"].as_array().map(Vec::len), Some(1));
        response["result"][0].clone()
    }
}

fn env(key: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| panic!("missing {key}"))
}

fn string(value: &Value) -> &str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("string response field"))
}

async fn request(
    app: &App,
    method: &str,
    path: &str,
    input: Option<Value>,
    status: StatusCode,
) -> Value {
    let (actual, response) = app.call(method, path, input).await;
    assert_eq!(
        actual, status,
        "{path}: {} (contract: {})",
        response["code"], response["params"]["contract"]
    );
    response
}

async fn connect(app: &App, connection: &str) {
    let connected = request(
        app,
        "POST",
        &format!("/api/connections/{connection}/connect"),
        Some(json!({"secret":env("ZDS_E2E_PASSWORD")})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(connected["profile"]["mode"], "read_only");
}

async fn import_catalogs(app: &App, templates: &[(&str, &str)]) -> Vec<Value> {
    let set = request(
        app,
        "POST",
        "/api/upload-sets",
        Some(json!({})),
        StatusCode::CREATED,
    )
    .await;
    let id = string(&set["id"]);
    for (name, payload) in templates {
        let mut upload = app.request(
            "POST",
            &format!("/api/uploads/{id}/files/{name}"),
            Some(payload),
        );
        upload.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        assert_eq!(app.send(upload).await.0, StatusCode::CREATED);
    }
    let root = format!("/api/library/template-import/{id}");
    let inspected = request(
        app,
        "POST",
        &format!("{root}/inspect"),
        Some(json!({})),
        StatusCode::OK,
    )
    .await;
    let inspected = inspected
        .as_array()
        .unwrap_or_else(|| panic!("template preview"));
    assert_eq!(inspected.len(), templates.len());
    assert!(inspected.iter().all(|file| file["status"] == "ready"));
    request(
        app,
        "POST",
        &format!("{root}/run"),
        Some(json!({})),
        StatusCode::OK,
    )
    .await;
    let library = request(app, "GET", "/api/library/index", None, StatusCode::OK).await;
    let catalogs = library["catalogs"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("catalogs"));
    assert_eq!(catalogs.len(), templates.len());
    catalogs
}

async fn local_draft(
    app: &App,
    templates: &[(&str, &str)],
    metric_name: &str,
    graph_title: &str,
    memory: bool,
) -> Value {
    let catalogs = import_catalogs(app, templates).await;
    let mut selected = None;
    for summary in &catalogs {
        let catalog = &summary["catalog_id"];
        let version = &summary["version"];
        let details = request(
            app,
            "GET",
            &format!("/api/library/catalogs/{}/{version}", string(catalog)),
            None,
            StatusCode::OK,
        )
        .await;
        let metrics = details["metrics"]
            .as_array()
            .unwrap_or_else(|| panic!("metrics"));
        if let Some(metric) = metrics.iter().find(|row| row["name"] == metric_name) {
            assert!(selected.is_none());
            if memory {
                assert_eq!(metric["selector"]["value"], MEMORY_KEY);
                assert_eq!(metric["units"], "B");
            }
            selected = Some((catalog, version, metric["id"].clone()));
        }
    }
    let (catalog, version, metric) = selected.unwrap_or_else(|| panic!("graph metric"));
    let mut page = json!({
        "name":"Observed", "evaluation_profile":"8.0", "catalogs":[{"catalog_id":catalog,"version":version}],
        "roles":{"sources":{"cardinality":"many","slots":["first","second"]}},
        "widgets":[{"kind":"graph","title":graph_title,"layout":{"mode":"fixed","x":1,"y":2,"w":24,"h":7},
            "metrics":[{"catalog_id":catalog,"metric_id":metric,"hosts":{"role":"sources","selection":"all"}}]}]
    });
    let created = request(
        app,
        "POST",
        "/api/library/offline-pages",
        Some(page.clone()),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(
        created["composition"]["instances"][0]["sources"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );
    let page_id = string(&created["local_id"]);
    page["roles"]["sources"]["slots"] = json!(["first", "second", "third"]);
    page["widgets"][0]["widget_id"] =
        created["bundle"]["project"]["root"]["widgets"][0]["id"].clone();
    let path = format!("/api/library/offline-pages/{page_id}");
    let lease = request(
        app,
        "POST",
        &format!("{path}/edit-session"),
        Some(json!({"take_over":false})),
        StatusCode::OK,
    )
    .await;
    let (status, edited) = app
        .editor_call(
            &path,
            string(&lease["token"]),
            json!({"expected_revision":created["revision"],"page":page}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "edit: {}", edited["code"]);
    assert_eq!(
        edited["composition"]["instances"][0]["sources"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );
    let (status, rejected) = app
        .editor_call(
            &path,
            string(&lease["token"]),
            json!({"expected_revision":created["revision"],"page":page}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "stale edit: {rejected}");
    assert_eq!(rejected["code"], "offline_page_conflict");
    let reopened = request(app, "GET", &path, None, StatusCode::OK).await;
    assert_eq!(reopened["revision"], edited["revision"]);
    assert_eq!(reopened["bundle"], edited["bundle"]);
    assert_eq!(
        reopened["composition"]["instances"][0]["sources"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );
    request(
        app,
        "POST",
        "/api/library/offline-dashboards",
        Some(json!({"name":"E2E local draft","page_ids":[page_id]})),
        StatusCode::CREATED,
    )
    .await
}

async fn memory_draft(app: &App, template: &str) -> Value {
    local_draft(
        app,
        &[("memory.yaml", template), ("other.json", OTHER_TEMPLATE)],
        MEMORY_METRIC,
        "Memory used by host",
        true,
    )
    .await
}

#[tokio::test]
async fn z80_offline_memory_draft_grows_to_three_hosts() {
    let mut app = App::start(default_script()).await;
    let template = r#"
zabbix_export:
  version: '8.0'
  templates:
    - uuid: 02735609c8974bc7bc7c607d6339cb03
      template: E2E memory
      items:
        - uuid: 2fc5c02cd2d64ee4bee52cabb3f0dd75
          name: Test memory used
          key: zdashstitch.gui.memory.used
          units: B
"#;
    let draft = memory_draft(&app, template).await;
    assert_eq!(
        draft["bundle"]["project"]["root"]["pages"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    let id = string(&draft["local_id"]);
    let export = request(
        &app,
        "POST",
        &format!("/api/library/offline-dashboards/{id}/export"),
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
        .unwrap_or_else(|e| panic!("download: {e}"));
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response
        .into_body()
        .collect()
        .await
        .unwrap_or_else(|e| panic!("download body: {e}"))
        .to_bytes();
    let set = request(
        &app,
        "POST",
        "/api/upload-sets",
        Some(json!({})),
        StatusCode::CREATED,
    )
    .await;
    let set_id = string(&set["id"]);
    let mut upload = app.request(
        "POST",
        &format!("/api/uploads/{set_id}/files/memory.zip"),
        None,
    );
    upload.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    *upload.body_mut() = Body::from(bytes);
    assert_eq!(app.send(upload).await.0, StatusCode::CREATED);
    let import_root = format!("/api/library/package-import/{set_id}");
    let preview = request(
        &app,
        "POST",
        &format!("{import_root}/inspect"),
        Some(json!({})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview[0]["outcome"]["version"], "v5");
    assert_eq!(preview[0]["outcome"]["kind"], "dashboard");
    let imported = request(
        &app,
        "POST",
        &format!("{import_root}/run"),
        Some(json!({
            "selections":[{"file":"memory.zip"}]
        })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(imported[0]["outcome"]["status"], "saved");
    let imported_id = string(&imported[0]["outcome"]["local_id"]).to_owned();
    assert_ne!(imported_id, id);
    app.reopen().await;
    let original = request(
        &app,
        "GET",
        &format!("/api/library/offline-dashboards/{id}"),
        None,
        StatusCode::OK,
    )
    .await;
    let restored = request(
        &app,
        "GET",
        &format!("/api/library/offline-dashboards/{imported_id}"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(original["bundle"], draft["bundle"]);
    assert_eq!(
        restored["bundle"]["catalogs"],
        original["bundle"]["catalogs"]
    );
    assert_eq!(
        restored["bundle"]["project"]["roles"],
        original["bundle"]["project"]["roles"]
    );
    assert_eq!(
        restored["bundle"]["project"]["root"]["pages"],
        original["bundle"]["project"]["root"]["pages"]
    );
    let restored_page_id = restored["bundle"]["project"]["root"]["pages"][0]["id"].clone();
    let changed = request(&app, "POST", &format!("/api/library/offline-dashboards/{imported_id}"), Some(json!({
        "expected_revision":restored["revision"],"name":"Imported memory copy","page_order":[restored_page_id],"append_page_ids":[]
    })), StatusCode::OK).await;
    assert_eq!(
        changed["bundle"]["project"]["root"]["name"],
        "Imported memory copy"
    );
    assert_eq!(
        changed["bundle"]["catalogs"],
        original["bundle"]["catalogs"]
    );
    let still_original = request(
        &app,
        "GET",
        &format!("/api/library/offline-dashboards/{id}"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(still_original["bundle"], original["bundle"]);
    assert!(app.methods().is_empty());
}

#[tokio::test]
async fn z80_two_memory_metrics_preserve_order_through_verified_create() {
    exercise_two_memory_metrics(false).await;
}

#[tokio::test]
async fn z80_two_memory_metrics_recover_lost_create_after_restart() {
    exercise_two_memory_metrics(true).await;
}

async fn exercise_two_memory_metrics(lost_response: bool) {
    let mut app = App::start(default_script()).await;
    let template = r#"
zabbix_export:
  version: '8.0'
  templates:
    - uuid: 02735609c8974bc7bc7c607d6339cb03
      template: E2E memory
      items:
        - uuid: 2fc5c02cd2d64ee4bee52cabb3f0dd75
          name: Test memory used
          key: zdashstitch.gui.memory.used
          units: B
        - uuid: 8fae893574e04888aa7b0910c6a73869
          name: Test memory free
          key: zdashstitch.gui.memory.free
          units: B
"#;
    let _dashboard = memory_draft(&app, template).await;
    let summaries = request(
        &app,
        "GET",
        "/api/library/offline-pages",
        None,
        StatusCode::OK,
    )
    .await;
    let id = string(&summaries[0]["local_id"]).to_owned();
    let path = format!("/api/library/offline-pages/{id}");
    let original = request(&app, "GET", &path, None, StatusCode::OK).await;
    let pin = &original["catalog_versions"][0];
    let catalog_id = string(&pin["catalog_id"]);
    let catalog = &original["bundle"]["catalogs"][catalog_id];
    let metrics = catalog["metrics"]
        .as_array()
        .unwrap_or_else(|| panic!("metrics"));
    let metric_id = |name: &str| {
        metrics
            .iter()
            .find(|row| row["name"] == name)
            .and_then(|row| row["id"].as_str())
            .unwrap_or_else(|| panic!("metric {name}"))
    };
    let used = metric_id("Test memory used");
    let free = metric_id("Test memory free");
    let lease = request(
        &app,
        "POST",
        &format!("{path}/edit-session"),
        Some(json!({"take_over":true})),
        StatusCode::OK,
    )
    .await;
    let widget = &original["bundle"]["project"]["root"]["widgets"][0];
    let content = json!({"name":"Observed","catalogs":original["catalog_versions"],"roles":original["bundle"]["project"]["roles"],
    "widgets":[{"kind":"graph","widget_id":widget["id"],"title":"Memory by host","layout":widget["layout"],"metrics":[
        {"catalog_id":catalog_id,"metric_id":free,"hosts":{"role":"sources","selection":"all"}},
        {"catalog_id":catalog_id,"metric_id":used,"hosts":{"role":"sources","selection":"all"}}
    ]}]});
    let (status, changed) = app
        .editor_call(
            &path,
            string(&lease["token"]),
            json!({
                "expected_revision":original["revision"],"page":content
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "save: {changed}");
    assert_eq!(
        changed["composition"]["instances"][0]["sources"]
            .as_array()
            .map(Vec::len),
        Some(6)
    );
    let series = &changed["bundle"]["project"]["root"]["widgets"][0]["series"];
    assert_eq!(series[0]["metric"]["metric"], free);
    assert_eq!(series[1]["metric"]["metric"], used);
    app.reopen().await;
    let reopened = request(&app, "GET", &path, None, StatusCode::OK).await;
    assert_eq!(reopened["bundle"], changed["bundle"]);
    assert_eq!(
        reopened["composition"]["instances"][0]["sources"]
            .as_array()
            .map(Vec::len),
        Some(6)
    );
    assert!(app.methods().is_empty());
    let dashboard = request(
        &app,
        "POST",
        "/api/library/offline-dashboards",
        Some(json!({
            "name":"Memory two metrics","page_ids":[id]
        })),
        StatusCode::CREATED,
    )
    .await;
    let root = format!("/api/drafts/{}", string(&dashboard["local_id"]));
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list = json!({"exact_8_0":true,"memory_fixture":true,"memory_two_metrics":true,"verified_create":true});
    let connection = app.connect().await;
    let expected = [
        ("40001", "30011"),
        ("40002", "30012"),
        ("40003", "30013"),
        ("40001", "30001"),
        ("40002", "30002"),
        ("40003", "30003"),
    ];
    for (index, (host, item)) in expected.iter().enumerate() {
        let review = json!({"revision":dashboard["revision"],"page_index":0,"widget_index":0,"field_index":index,"hostid":host});
        let evidence = request(
            &app,
            "POST",
            &format!("{root}/portable-lld-review"),
            Some(review.clone()),
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            evidence["candidates"][0]["itemid"], *item,
            "source {index}: {evidence}"
        );
        request(
            &app,
            "POST",
            &format!("{root}/portable-lld-confirm"),
            Some(json!({
                "review":review,"itemid":item,"fingerprint":evidence["fingerprint"]
            })),
            StatusCode::OK,
        )
        .await;
    }
    app.connections
        .service()
        .unwrap_or_else(|| panic!("connections"))
        .lock()
        .await
        .enable_writes(&connection, true)
        .unwrap_or_else(|e| panic!("enable writes: {e}"));
    let plan_request = json!({"connection_id":connection,"revision":dashboard["revision"],"name":"Memory two metrics"});
    for (field, value) in [
        ("memory_missing_item", json!("30012")),
        ("memory_disabled_item", json!("30011")),
        ("memory_changed_units", json!("30003")),
        ("memory_hidden_host", json!("40001")),
        ("deny_create", json!(true)),
    ] {
        let plan = request(
            &app,
            "POST",
            &format!("{root}/portable-publication/plan"),
            Some(plan_request.clone()),
            StatusCode::OK,
        )
        .await;
        app.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list[field] = value;
        let confirmation = json!({"handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true,"name":"Memory two metrics"});
        let blocked = request(
            &app,
            "POST",
            &format!("{root}/publication/confirm"),
            Some(confirmation),
            StatusCode::OK,
        )
        .await;
        assert_eq!(blocked["state"], "failed_before_send", "{field}: {blocked}");
        assert_reads_only(&app.methods());
        app.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list[field] = Value::Null;
    }
    let plan = request(
        &app,
        "POST",
        &format!("{root}/portable-publication/plan"),
        Some(plan_request),
        StatusCode::OK,
    )
    .await;
    if lost_response {
        let mut script = app
            .script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        script.list["memory_drop_create_response"] = json!(true);
        script.list["memory_hide_readback"] = json!(true);
    }
    let result = request(&app, "POST", &format!("{root}/publication/confirm"), Some(json!({
        "handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true,"name":"Memory two metrics"
    })), StatusCode::OK).await;
    assert_eq!(
        result["state"],
        if lost_response {
            "unknown_outcome"
        } else {
            "verified"
        },
        "{result}"
    );
    assert!(result["record_error"].is_null(), "{result}");
    let created = app
        .script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["created"]
        .clone();
    let fields = created["pages"][0]["widgets"][0]["fields"]
        .as_array()
        .unwrap_or_else(|| panic!("graph fields"));
    for (index, (_, item)) in expected.iter().enumerate() {
        assert!(fields.iter().any(
            |field| field["name"] == format!("ds.0.itemids.{index}") && field["value"] == *item
        ));
    }
    assert_eq!(
        app.methods()
            .iter()
            .filter(|method| *method == "dashboard.create")
            .count(),
        1
    );
    if lost_response {
        let operation = string(&result["operation_id"]);
        let journal = format!("/api/publication/journal/{operation}");
        let before = request(&app, "GET", &journal, None, StatusCode::OK).await;
        assert_eq!(before["sends"], 1);
        let links = request(
            &app,
            "GET",
            &format!("{root}/deployments"),
            None,
            StatusCode::OK,
        )
        .await;
        assert_eq!(links["deployments"].as_array().map(Vec::len), Some(0));
        app.reopen().await;
        {
            let mut script = app
                .script
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            script.list["memory_hide_readback"] = json!(false);
            script.list["memory_drop_create_response"] = json!(false);
            script.list["memory_show_created"] = json!(true);
        }
        request(
            &app,
            "POST",
            &format!("/api/connections/{connection}/connect"),
            Some(json!({"secret": TOKEN})),
            StatusCode::OK,
        )
        .await;
        let reopened = request(&app, "GET", &journal, None, StatusCode::OK).await;
        assert_eq!(reopened["state"], "unknown_outcome");
        assert_eq!(reopened["sends"], 1);
        let recovered = request(
            &app,
            "POST",
            &format!("{journal}/reconcile"),
            Some(json!({})),
            StatusCode::OK,
        )
        .await;
        assert_eq!(recovered["state"], "reconciled_verified", "{recovered}");
        assert_eq!(recovered["entry"]["sends"], 1);
        assert!(recovered["record_error"].is_null());
        let links = request(
            &app,
            "GET",
            &format!("{root}/deployments"),
            None,
            StatusCode::OK,
        )
        .await;
        assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
        assert_eq!(links["deployments"][0]["dashboard"]["dashboardid"], "99999");
        assert_eq!(
            app.methods()
                .iter()
                .filter(|method| *method == "dashboard.create")
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn z80_offline_two_catalogs_keep_three_hosts_across_dashboard_pages() {
    exercise_two_catalogs(false).await;
}

#[tokio::test]
async fn z80_imported_two_catalogs_recover_lost_create_after_restart() {
    exercise_two_catalogs(true).await;
}

async fn exercise_two_catalogs(lost_response: bool) {
    let mut app = App::start(default_script()).await;
    let template = r#"
zabbix_export:
  version: '8.0'
  templates:
    - uuid: 02735609c8974bc7bc7c607d6339cb03
      template: E2E memory
      items:
        - uuid: 2fc5c02cd2d64ee4bee52cabb3f0dd75
          name: Test memory used
          key: zdashstitch.gui.memory.used
          units: B
"#;
    let _memory_dashboard = memory_draft(&app, template).await;
    let pages = request(
        &app,
        "GET",
        "/api/library/offline-pages",
        None,
        StatusCode::OK,
    )
    .await;
    let memory_page_id = string(&pages[0]["local_id"]);
    let library = request(&app, "GET", "/api/library/index", None, StatusCode::OK).await;
    let mut cpu = None;
    for summary in library["catalogs"]
        .as_array()
        .unwrap_or_else(|| panic!("catalogs"))
    {
        let detail = request(
            &app,
            "GET",
            &format!(
                "/api/library/catalogs/{}/{}",
                string(&summary["catalog_id"]),
                summary["version"]
            ),
            None,
            StatusCode::OK,
        )
        .await;
        if let Some(metric) = detail["metrics"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["name"] == "Test CPU load"))
        {
            cpu = Some((
                summary["catalog_id"].clone(),
                summary["version"].clone(),
                metric["id"].clone(),
            ));
        }
    }
    let (catalog, version, metric) = cpu.unwrap_or_else(|| panic!("CPU catalog"));
    let cpu_page = request(&app, "POST", "/api/library/offline-pages", Some(json!({
        "name":"CPU","evaluation_profile":"8.0","catalogs":[{"catalog_id":catalog,"version":version}],
        "roles":{"sources":{"cardinality":"many","slots":["first","second","third"]}},
        "widgets":[{"kind":"graph","title":"CPU by host","layout":{"mode":"fixed","x":1,"y":2,"w":24,"h":7},
            "metrics":[{"catalog_id":catalog,"metric_id":metric,"hosts":{"role":"sources","selection":"all"}}]}]
    })), StatusCode::CREATED).await;
    assert_eq!(
        cpu_page["composition"]["instances"][0]["sources"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );
    let dashboard = request(
        &app,
        "POST",
        "/api/library/offline-dashboards",
        Some(json!({
            "name":"Memory and CPU","page_ids":[memory_page_id,cpu_page["local_id"]]
        })),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(
        dashboard["bundle"]["catalogs"]
            .as_object()
            .map(serde_json::Map::len),
        Some(2)
    );
    assert_eq!(
        dashboard["bundle"]["project"]["roles"]["sources"]["slots"],
        json!(["first", "second", "third"])
    );
    let id = string(&dashboard["local_id"]).to_owned();
    let pages = dashboard["bundle"]["project"]["root"]["pages"]
        .as_array()
        .unwrap_or_else(|| panic!("dashboard pages"));
    assert_eq!(pages.len(), 2);
    let order = [pages[1]["id"].clone(), pages[0]["id"].clone()];
    let changed = request(&app, "POST", &format!("/api/library/offline-dashboards/{id}"), Some(json!({
        "expected_revision":dashboard["revision"],"name":"Memory and CPU","page_order":order,"append_page_ids":[]
    })), StatusCode::OK).await;
    assert_eq!(
        changed["bundle"]["project"]["root"]["pages"][0]["name"],
        "CPU"
    );
    app.reopen().await;
    let reopened = request(
        &app,
        "GET",
        &format!("/api/library/offline-dashboards/{id}"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(reopened["bundle"], changed["bundle"]);
    assert_eq!(
        reopened["bundle"]["project"]["root"]["pages"][1]["name"],
        "Observed"
    );
    let store = zdashstitch_application::offline_dashboards::OfflineDashboardStore::new(
        app.storage.path().to_path_buf(),
    );
    let package = store
        .export_package(&id)
        .unwrap_or_else(|e| panic!("export: {e}"))
        .unwrap_or_else(|| panic!("missing dashboard"));
    let bundle = read_typed_package_bytes(&package).unwrap_or_else(|e| panic!("package: {e}"));
    let copy = store
        .save_imported(bundle)
        .unwrap_or_else(|e| panic!("import copy: {e}"));
    assert_ne!(copy.local_id, id);
    let copy = serde_json::to_value(copy).unwrap_or_else(|e| panic!("copy: {e}"));
    assert_eq!(copy["bundle"]["catalogs"], reopened["bundle"]["catalogs"]);
    assert_eq!(
        copy["bundle"]["project"]["roles"],
        reopened["bundle"]["project"]["roles"]
    );
    assert_eq!(
        copy["bundle"]["project"]["root"]["pages"],
        reopened["bundle"]["project"]["root"]["pages"]
    );
    let copy_id = string(&copy["local_id"]).to_owned();
    let page_id = string(&copy["bundle"]["project"]["root"]["pages"][0]["id"]);
    let page_path = format!("/api/library/offline-dashboards/{copy_id}/pages/{page_id}");
    let page = request(&app, "GET", &page_path, None, StatusCode::OK).await;
    let lease = request(
        &app,
        "POST",
        &format!("{page_path}/edit-session"),
        Some(json!({"take_over":false})),
        StatusCode::OK,
    )
    .await;
    let widget = &page["bundle"]["project"]["root"]["widgets"][0];
    let series = &widget["series"][0];
    let input = json!({
        "expected_revision":page["revision"],
        "page":{
            "name":"CPU edited after import", "catalogs":[], "roles":page["bundle"]["project"]["roles"],
            "widgets":[{"kind":"graph", "widget_id":widget["id"], "title":"CPU edited",
                "layout":widget["layout"], "metrics":[{"catalog_id":series["metric"]["catalog"],
                "metric_id":series["metric"]["metric"], "hosts":series["hosts"]}]}]
        }
    });
    let (status, edited) = app
        .editor_call(&page_path, string(&lease["token"]), input)
        .await;
    assert_eq!(status, StatusCode::OK, "edit imported page: {edited}");
    assert_eq!(edited["bundle"]["catalogs"], page["bundle"]["catalogs"]);
    assert_eq!(edited["embedded_catalogs"], page["embedded_catalogs"]);
    assert_eq!(
        edited["composition"]["instances"][0]["sources"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );
    app.reopen().await;
    let copy_path = format!("/api/library/offline-dashboards/{copy_id}");
    let mut copy_reopened = request(&app, "GET", &copy_path, None, StatusCode::OK).await;
    assert_eq!(
        copy_reopened["bundle"]["project"]["root"]["pages"][0]["name"],
        "CPU edited after import"
    );
    assert_eq!(
        copy_reopened["bundle"]["project"]["root"]["pages"][1],
        copy["bundle"]["project"]["root"]["pages"][1]
    );
    assert_eq!(
        copy_reopened["bundle"]["catalogs"],
        copy["bundle"]["catalogs"]
    );
    let original = request(
        &app,
        "GET",
        &format!("/api/library/offline-dashboards/{id}"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(original["bundle"], reopened["bundle"]);
    assert!(app.methods().is_empty());

    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list = json!({"exact_8_0":true,"memory_fixture":true,"memory_two_catalogs":true,"verified_create":true});
    let connection = app.connect().await;
    let root = format!("/api/drafts/{copy_id}");
    for (page_index, items) in [
        (0, ["30101", "30102", "30103"]),
        (1, ["30001", "30002", "30003"]),
    ] {
        for (field_index, (host, item)) in ["40001", "40002", "40003"]
            .into_iter()
            .zip(items)
            .enumerate()
        {
            let review = json!({"revision":copy_reopened["revision"],"page_index":page_index,"widget_index":0,"field_index":field_index,"hostid":host});
            let evidence = request(
                &app,
                "POST",
                &format!("{root}/portable-lld-review"),
                Some(review.clone()),
                StatusCode::OK,
            )
            .await;
            assert!(
                evidence["candidates"]
                    .as_array()
                    .is_some_and(|candidates| candidates
                        .iter()
                        .any(|candidate| candidate["itemid"] == item)),
                "{evidence}"
            );
            request(
                &app,
                "POST",
                &format!("{root}/portable-lld-confirm"),
                Some(json!({"review":review,"itemid":item,"fingerprint":evidence["fingerprint"]})),
                StatusCode::OK,
            )
            .await;
        }
    }
    app.connections
        .service()
        .unwrap_or_else(|| panic!("connections"))
        .lock()
        .await
        .enable_writes(&connection, true)
        .unwrap_or_else(|e| panic!("enable writes: {e}"));
    let prior_plan = request(&app, "POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":connection,"revision":copy_reopened["revision"],"name":"Memory and CPU imported"
    })), StatusCode::OK).await;
    let page_before = request(&app, "GET", &page_path, None, StatusCode::OK).await;
    let lease = request(
        &app,
        "POST",
        &format!("{page_path}/edit-session"),
        Some(json!({"take_over":false})),
        StatusCode::OK,
    )
    .await;
    let widget = &page_before["bundle"]["project"]["root"]["widgets"][0];
    let series = &widget["series"][0];
    let input = json!({"expected_revision":page_before["revision"],"page":{
        "name":page_before["bundle"]["project"]["root"]["name"],"catalogs":[],"roles":page_before["bundle"]["project"]["roles"],
        "widgets":[{"kind":"graph","widget_id":widget["id"],"title":"CPU renamed after planning","layout":widget["layout"],
            "metrics":[{"catalog_id":series["metric"]["catalog"],"metric_id":series["metric"]["metric"],"hosts":series["hosts"]}]}]
    }});
    let (status, edited_after_plan) = app
        .editor_call(&page_path, string(&lease["token"]), input)
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "edit after plan: {edited_after_plan}"
    );
    let refused = request(&app, "POST", &format!("{root}/publication/confirm"), Some(json!({
        "handle":prior_plan["handle"],"plan_id":prior_plan["plan"]["plan_id"],"confirmed":true,"name":"Memory and CPU imported"
    })), StatusCode::OK).await;
    assert_eq!(refused["state"], "failed_before_send", "{refused}");
    assert_reads_only(&app.methods());
    copy_reopened = request(&app, "GET", &copy_path, None, StatusCode::OK).await;
    let unchanged = request(&app, "POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":connection,"revision":copy_reopened["revision"],"name":"Memory and CPU imported"
    })), StatusCode::OK).await;
    request(
        &app,
        "POST",
        &format!("{root}/publication/discard"),
        Some(json!({"handle":unchanged["handle"]})),
        StatusCode::OK,
    )
    .await;
    let memory = &copy_reopened["bundle"]["project"]["root"]["pages"][1]["widgets"][0]["series"][0]
        ["metric"];
    let cpu = series["metric"].clone();
    let mut change_metric = json!({"expected_revision":edited_after_plan["revision"],"page":{
        "name":edited_after_plan["bundle"]["project"]["root"]["name"],"catalogs":[],"roles":edited_after_plan["bundle"]["project"]["roles"],
        "widgets":[{"kind":"graph","widget_id":widget["id"],"title":"CPU renamed after planning","layout":widget["layout"],
            "metrics":[{"catalog_id":memory["catalog"],"metric_id":memory["metric"],"hosts":series["hosts"]}]}]
    }});
    let (status, changed_source) = app
        .editor_call(&page_path, string(&lease["token"]), change_metric.clone())
        .await;
    assert_eq!(status, StatusCode::OK, "change source: {changed_source}");
    let (status, blocked) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":connection,"revision":changed_source["revision"],"name":"Memory and CPU imported"
    }))).await;
    assert_eq!(status, StatusCode::CONFLICT, "changed source: {blocked}");
    assert_eq!(blocked["code"], "portable_lld_review_changed", "{blocked}");
    assert_reads_only(&app.methods());
    change_metric["expected_revision"] = changed_source["revision"].clone();
    change_metric["page"]["widgets"][0]["metrics"][0]["catalog_id"] = cpu["catalog"].clone();
    change_metric["page"]["widgets"][0]["metrics"][0]["metric_id"] = cpu["metric"].clone();
    let (status, restored_source) = app
        .editor_call(&page_path, string(&lease["token"]), change_metric)
        .await;
    assert_eq!(status, StatusCode::OK, "restore source: {restored_source}");
    copy_reopened = request(&app, "GET", &copy_path, None, StatusCode::OK).await;
    // Returning to the exact source allows reuse only after fresh evidence is
    // compared; subsequent failures below verify it again before any send.
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["memory_disabled_item"] = json!("30102");
    let (status, changed_remote) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":connection,"revision":copy_reopened["revision"],"name":"Memory and CPU imported"
    }))).await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "stale source after restore: {changed_remote}"
    );
    assert_eq!(
        changed_remote["code"], "portable_lld_review_changed",
        "{changed_remote}"
    );
    assert_reads_only(&app.methods());
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["memory_disabled_item"] = Value::Null;
    let plan_input = json!({"connection_id":connection,"revision":copy_reopened["revision"],"name":"Memory and CPU imported"});
    for (field, value) in [
        ("memory_missing_item", json!("30102")),
        ("memory_disabled_item", json!("30102")),
        ("memory_unknown_status", json!("30102")),
        ("memory_changed_units", json!("30102")),
        ("memory_changed_key", json!("30102")),
        ("memory_changed_type", json!("30102")),
        ("memory_changed_uuid", json!(true)),
        ("memory_hidden_host", json!("40002")),
        ("deny_create", json!(true)),
    ] {
        let stale = request(
            &app,
            "POST",
            &format!("{root}/portable-publication/plan"),
            Some(plan_input.clone()),
            StatusCode::OK,
        )
        .await;
        app.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list[field] = value;
        let refused = request(&app, "POST", &format!("{root}/publication/confirm"), Some(json!({"handle":stale["handle"],"plan_id":stale["plan"]["plan_id"],"confirmed":true,"name":"Memory and CPU imported"})), StatusCode::OK).await;
        assert_eq!(refused["state"], "failed_before_send", "{field}: {refused}");
        assert_reads_only(&app.methods());
        app.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list[field] = Value::Null;
    }
    let plan = request(
        &app,
        "POST",
        &format!("{root}/portable-publication/plan"),
        Some(plan_input),
        StatusCode::OK,
    )
    .await;
    assert_reads_only(&app.methods());
    if lost_response {
        let mut script = app
            .script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        script.list["memory_drop_create_response"] = json!(true);
        script.list["memory_hide_readback"] = json!(true);
    }
    let result = request(&app, "POST", &format!("{root}/publication/confirm"), Some(json!({"handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true,"name":"Memory and CPU imported"})), StatusCode::OK).await;
    assert_eq!(
        result["state"],
        if lost_response {
            "unknown_outcome"
        } else {
            "verified"
        },
        "{result}"
    );
    let created = app
        .script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["created"]
        .clone();
    for (page, items) in [
        (0, ["30101", "30102", "30103"]),
        (1, ["30001", "30002", "30003"]),
    ] {
        let fields = created["pages"][page]["widgets"][0]["fields"]
            .as_array()
            .unwrap_or_else(|| panic!("graph fields"));
        for (index, item) in items.into_iter().enumerate() {
            assert!(
                fields
                    .iter()
                    .any(|field| field["name"] == format!("ds.0.itemids.{index}")
                        && field["value"] == item)
            );
        }
    }
    assert_eq!(
        app.methods()
            .iter()
            .filter(|method| *method == "dashboard.create")
            .count(),
        1
    );
    if lost_response {
        let operation = string(&result["operation_id"]);
        let journal = format!("/api/publication/journal/{operation}");
        let before = request(&app, "GET", &journal, None, StatusCode::OK).await;
        assert_eq!(before["sends"], 1);
        app.reopen().await;
        {
            let mut script = app
                .script
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            script.list["memory_drop_create_response"] = json!(false);
            script.list["memory_hide_readback"] = json!(false);
            script.list["memory_show_created"] = json!(true);
        }
        request(
            &app,
            "POST",
            &format!("/api/connections/{connection}/connect"),
            Some(json!({"secret": TOKEN})),
            StatusCode::OK,
        )
        .await;
        let outcome = request(
            &app,
            "POST",
            &format!("{journal}/reconcile"),
            Some(json!({})),
            StatusCode::OK,
        )
        .await;
        assert_eq!(outcome["state"], "reconciled_verified", "{outcome}");
        assert_eq!(outcome["entry"]["sends"], 1);
        let (status, blocked) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
            "connection_id":connection,"revision":copy_reopened["revision"],"name":"Memory and CPU imported","create_another":false
        }))).await;
        assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
        assert_eq!(blocked["params"]["reason"], "connection_changed");
        assert_eq!(
            app.methods()
                .iter()
                .filter(|method| *method == "dashboard.create")
                .count(),
            1
        );
        app.connections
            .service()
            .unwrap_or_else(|| panic!("connections"))
            .lock()
            .await
            .enable_writes(&connection, true)
            .unwrap_or_else(|e| panic!("enable writes after reconnect: {e}"));
    }
    let links = request(
        &app,
        "GET",
        &format!("{root}/deployments"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        links["deployments"][0]["source_revision"],
        copy_reopened["revision"]
    );
    let (status, repeated) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":connection,"revision":copy_reopened["revision"],"name":"Memory and CPU imported","create_another":false
    }))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{repeated}");
    assert_eq!(repeated["code"], "portable_already_deployed", "{repeated}");
    app.reopen().await;
    let reopened_links = request(
        &app,
        "GET",
        &format!("{root}/deployments"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(reopened_links["deployments"], links["deployments"]);
    assert_eq!(
        app.methods()
            .iter()
            .filter(|method| *method == "dashboard.create")
            .count(),
        1
    );
}

#[tokio::test]
async fn z80_memory_draft_cannot_publish_without_verified_bindings() {
    let app = App::start(default_script()).await;
    let template = r#"
zabbix_export:
  version: '8.0'
  templates:
    - uuid: 02735609c8974bc7bc7c607d6339cb03
      template: E2E memory
      items:
        - uuid: 2fc5c02cd2d64ee4bee52cabb3f0dd75
          name: Test memory used
          key: zdashstitch.gui.memory.used
          units: B
"#;
    let draft = memory_draft(&app, template).await;
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list = json!({"exact_8_0":true});
    let connection = app.connect().await;
    let path = format!(
        "/api/drafts/{}/portable-publication/plan",
        string(&draft["local_id"])
    );
    let body =
        json!({"connection_id":connection,"revision":draft["revision"],"name":"Memory test"});
    let (status, blocked) = app.call("POST", &path, Some(body.clone())).await;
    assert_ne!(status, StatusCode::OK, "read-only: {blocked}");
    assert!(blocked.get("handle").is_none());
    assert_reads_only(&app.methods());

    app.connections
        .service()
        .unwrap_or_else(|| panic!("connections"))
        .lock()
        .await
        .enable_writes(&connection, true)
        .unwrap_or_else(|e| panic!("enable writes: {e}"));
    let mut stale_body = body.clone();
    stale_body["revision"] = json!(999999);
    let (status, stale) = app.call("POST", &path, Some(stale_body)).await;
    assert_eq!(status, StatusCode::CONFLICT, "stale draft: {stale}");
    assert!(stale.get("handle").is_none());
    assert_reads_only(&app.methods());
    let (status, blocked) = app.call("POST", &path, Some(body)).await;
    assert_eq!(status, StatusCode::CONFLICT, "missing bindings: {blocked}");
    assert_eq!(blocked["code"], "portable_lld_binding_missing");
    assert!(blocked.get("handle").is_none());
    assert_reads_only(&app.methods());
}

#[tokio::test]
async fn z80_memory_bindings_are_rechecked_before_publication() {
    exercise_memory_publication(false).await;
}

#[tokio::test]
async fn z80_memory_create_recovers_lost_response_after_restart() {
    exercise_memory_publication(true).await;
}

async fn exercise_memory_publication(lost_response: bool) {
    let mut app = App::start(default_script()).await;
    let template = r#"
zabbix_export:
  version: '8.0'
  templates:
    - uuid: 02735609c8974bc7bc7c607d6339cb03
      template: E2E memory
      items:
        - uuid: 2fc5c02cd2d64ee4bee52cabb3f0dd75
          name: Test memory used
          key: zdashstitch.gui.memory.used
          units: B
"#;
    let draft = memory_draft(&app, template).await;
    let local_id = string(&draft["local_id"]);
    let root = format!("/api/drafts/{local_id}");
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list = json!({"exact_8_0":true,"memory_fixture":true});
    let connection = app.connect().await;
    for (index, (host, item)) in [("40001", "30001"), ("40002", "30002"), ("40003", "30003")]
        .iter()
        .enumerate()
    {
        let review = json!({"revision":draft["revision"],"page_index":0,"widget_index":0,"field_index":index,"hostid":host});
        for field in ["memory_disabled_item", "memory_unknown_status"] {
            app.script
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .list[field] = json!(item);
            let (status, disabled) = app
                .call(
                    "POST",
                    &format!("{root}/portable-lld-review"),
                    Some(review.clone()),
                )
                .await;
            assert_eq!(
                status,
                StatusCode::CONFLICT,
                "{field} review {index}: {disabled}"
            );
            assert_eq!(
                disabled["code"],
                if field == "memory_disabled_item" {
                    "portable_lld_review_incompatible"
                } else {
                    "portable_lld_inventory_truncated"
                },
                "{field} item must not be offered"
            );
            app.script
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .list[field] = Value::Null;
        }
        let (status, evidence) = app
            .call(
                "POST",
                &format!("{root}/portable-lld-review"),
                Some(review.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "review {index}: {evidence}");
        assert_eq!(evidence["candidates"][0]["itemid"], *item);
        for invalid in [
            json!({"review":review,"itemid":"39999","fingerprint":evidence["fingerprint"]}),
            json!({"review":review,"itemid":item,"fingerprint":"stale-fingerprint"}),
        ] {
            let (status, blocked) = app
                .call(
                    "POST",
                    &format!("{root}/portable-lld-confirm"),
                    Some(invalid),
                )
                .await;
            assert_eq!(
                status,
                StatusCode::CONFLICT,
                "invalid source {index}: {blocked}"
            );
            assert_eq!(blocked["code"], "portable_lld_review_changed");
            assert_reads_only(&app.methods());
        }
        let (status, saved) = app
            .call(
                "POST",
                &format!("{root}/portable-lld-confirm"),
                Some(json!({
                    "review":review,"itemid":item,"fingerprint":evidence["fingerprint"]
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "confirm {index}: {saved}");
    }
    app.reopen().await;
    let (status, connected) = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/connect"),
            Some(json!({"secret": TOKEN})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "reconnect: {connected}");
    let (status, reopened) = app.call("GET", &root, None).await;
    assert_eq!(status, StatusCode::OK, "reopen: {reopened}");
    assert_eq!(reopened["dashboard"]["revision"], draft["revision"]);
    for (index, (host, item)) in [("40001", "30001"), ("40002", "30002"), ("40003", "30003")]
        .iter()
        .enumerate()
    {
        let (status, saved) = app
            .call(
                "POST",
                &format!("{root}/portable-lld-reopen"),
                Some(json!({
                    "revision":draft["revision"],"page_index":0,"widget_index":0,"field_index":index
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "reopen binding {index}: {saved}");
        assert_eq!(saved["hostid"], *host);
        assert_eq!(saved["itemid"], *item);
        assert_eq!(saved["review"]["candidates"][0]["itemid"], *item);
    }
    let service =
        zdashstitch_application::workcopy::WorkcopyService::new(app.storage.path().to_path_buf());
    let connection_service = app
        .connections
        .service()
        .unwrap_or_else(|| panic!("connections"));
    let guard = connection_service.lock().await;
    let reader = guard.reader().unwrap_or_else(|| panic!("reader"));
    let revision = draft["revision"].as_u64().unwrap_or_default();
    let evidence = service
        .verify_portable_lld_for_plan(reader, local_id, revision)
        .await
        .unwrap_or_else(|e| panic!("verify bindings: {e}"));
    for (field, value) in [
        ("memory_missing_item", "30002"),
        ("memory_changed_units", "30003"),
        ("memory_hidden_host", "40001"),
        ("memory_disabled_item", "30001"),
        ("memory_unknown_status", "30001"),
    ] {
        app.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list[field] = json!(value);
        assert!(
            service
                .revalidate_portable_lld_for_plan(reader, &evidence)
                .await
                .is_err(),
            "{field} must invalidate evidence"
        );
        app.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list[field] = Value::Null;
    }
    assert!(
        service
            .revalidate_portable_lld_for_plan(reader, &evidence)
            .await
            .is_ok()
    );
    drop(guard);
    connection_service
        .lock()
        .await
        .enable_writes(&connection, true)
        .unwrap_or_else(|e| panic!("enable writes: {e}"));
    for (field, value) in [
        ("memory_missing_item", "30002"),
        ("memory_changed_units", "30003"),
        ("memory_hidden_host", "40001"),
        ("memory_disabled_item", "30001"),
        ("memory_unknown_status", "30001"),
    ] {
        let (status, plan) = app
            .call(
                "POST",
                &format!("{root}/portable-publication/plan"),
                Some(json!({
                    "connection_id":connection,"revision":revision,"name":"Memory protected test"
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "plan: {plan}");
        app.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list[field] = json!(value);
        let (status, result) = app.call("POST", &format!("{root}/publication/confirm"), Some(json!({
            "handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true,"name":"Memory protected test"
        }))).await;
        assert_eq!(status, StatusCode::OK, "confirmation: {result}");
        assert_eq!(result["state"], "failed_before_send", "{field}: {result}");
        assert_reads_only(&app.methods());
        app.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list[field] = Value::Null;
    }
    assert_reads_only(&app.methods());
    let (status, plan) = app
        .call(
            "POST",
            &format!("{root}/portable-publication/plan"),
            Some(json!({
                "connection_id":connection,"revision":revision,"name":"Memory protected test"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "permission plan: {plan}");
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["deny_create"] = json!(true);
    let (status, denied) = app.call("POST", &format!("{root}/publication/confirm"), Some(json!({
        "handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true,"name":"Memory protected test"
    }))).await;
    assert_eq!(status, StatusCode::OK, "permission confirmation: {denied}");
    assert_eq!(denied["state"], "failed_before_send");
    assert_reads_only(&app.methods());
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["deny_create"] = Value::Null;
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["verified_create"] = json!(true);
    if lost_response {
        let mut script = app
            .script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        script.list["memory_drop_create_response"] = json!(true);
        script.list["memory_hide_readback"] = json!(true);
    }
    let (status, plan) = app
        .call(
            "POST",
            &format!("{root}/portable-publication/plan"),
            Some(json!({
                "connection_id":connection,"revision":revision,"name":"Memory protected test"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "fresh plan: {plan}");
    let confirmation = json!({"handle":plan["handle"],"plan_id":plan["plan"]["plan_id"],"confirmed":true,"name":"Memory protected test"});
    let (status, result) = app
        .call(
            "POST",
            &format!("{root}/publication/confirm"),
            Some(confirmation.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "confirmation: {result}");
    assert_eq!(
        result["state"],
        if lost_response {
            "unknown_outcome"
        } else {
            "verified"
        },
        "{result}"
    );
    assert!(result["record_error"].is_null(), "{result}");
    assert_eq!(
        app.methods()
            .iter()
            .filter(|method| *method == "dashboard.create")
            .count(),
        1
    );
    let created = app
        .script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["created"]
        .clone();
    let fields = created["pages"][0]["widgets"][0]["fields"]
        .as_array()
        .unwrap_or_else(|| panic!("created fields"));
    for (index, item) in ["30001", "30002", "30003"].iter().enumerate() {
        assert!(fields.iter().any(
            |field| field["name"] == format!("ds.0.itemids.{index}") && field["value"] == *item
        ));
    }
    if lost_response {
        let operation = string(&result["operation_id"]);
        let journal_path = format!("/api/publication/journal/{operation}");
        let (status, before) = app.call("GET", &journal_path, None).await;
        assert_eq!(status, StatusCode::OK, "journal: {before}");
        assert_eq!(before["sends"], 1);
        let (status, links) = app.call("GET", &format!("{root}/deployments"), None).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "deployments before reconciliation: {links}"
        );
        assert_eq!(links["deployments"].as_array().map(Vec::len), Some(0));
        app.reopen().await;
        {
            let mut script = app
                .script
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            script.list["memory_drop_create_response"] = json!(false);
            script.list["memory_hide_readback"] = json!(false);
            script.list["memory_show_created"] = json!(true);
        }
        let (status, connected) = app
            .call(
                "POST",
                &format!("/api/connections/{connection}/connect"),
                Some(json!({"secret": TOKEN})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "reconnect: {connected}");
        let (status, reopened) = app.call("GET", &journal_path, None).await;
        assert_eq!(status, StatusCode::OK, "journal reopen: {reopened}");
        assert_eq!(reopened["state"], "unknown_outcome");
        assert_eq!(reopened["sends"], 1);
        let (status, recovered) = app
            .call(
                "POST",
                &format!("{journal_path}/reconcile"),
                Some(json!({})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "reconcile: {recovered}");
        assert_eq!(recovered["state"], "reconciled_verified", "{recovered}");
        assert_eq!(recovered["entry"]["sends"], 1);
        assert!(recovered["record_error"].is_null(), "{recovered}");
        let service = app
            .connections
            .service()
            .unwrap_or_else(|| panic!("connections"));
        service
            .lock()
            .await
            .enable_writes(&connection, true)
            .unwrap_or_else(|e| panic!("enable writes: {e}"));
    }
    let (status, links) = app.call("GET", &format!("{root}/deployments"), None).await;
    assert_eq!(status, StatusCode::OK, "deployments: {links}");
    assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
    assert_eq!(links["deployments"][0]["dashboard"]["dashboardid"], "99999");
    assert_eq!(links["deployments"][0]["source_revision"], revision);
    assert_eq!(
        links["deployments"][0]["dashboard"]["pages"][0]["widgets"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    let (status, _) = app
        .call(
            "POST",
            &format!("{root}/publication/confirm"),
            Some(confirmation),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        app.methods()
            .iter()
            .filter(|method| *method == "dashboard.create")
            .count(),
        1
    );
    let (status, repeated) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":connection,"revision":revision,"name":"Memory protected test","create_another":false
    }))).await;
    assert_eq!(status, StatusCode::CONFLICT, "repeat create: {repeated}");
    assert_eq!(repeated["code"], "portable_already_deployed");
    assert_eq!(
        app.methods()
            .iter()
            .filter(|method| *method == "dashboard.create")
            .count(),
        1
    );
    app.reopen().await;
    let (status, reopened_links) = app.call("GET", &format!("{root}/deployments"), None).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "reopened deployments: {reopened_links}"
    );
    assert_eq!(reopened_links["deployments"], links["deployments"]);
}

fn confirm(plan: &Value) -> Value {
    json!({"handle":plan["handle"], "plan_id":plan["plan"]["plan_id"], "confirmed":true})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the dedicated 8.0.0 lab account, 4 synthetic hosts and corresponding template export"]
async fn lab_z80_import_graph_replace_and_reconcile_http() {
    assert_eq!(env("ZDS_E2E_ACK"), "private-create-and-replace");
    run_lab(false, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires exact 8.0.0, a lab account, the YAML memory template export and 3 synthetic hosts"]
async fn lab_z80_import_memory_graph_and_create_http() {
    assert_eq!(env("ZDS_E2E_ACK"), "private-create-memory");
    run_lab(true, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires exact 8.0.0, a lab account, a memory/CPU template and 3 synthetic hosts"]
async fn lab_z80_import_memory_cpu_graph_and_create_http() {
    assert_eq!(env("ZDS_E2E_ACK"), "private-create-memory-cpu");
    run_lab(true, true).await;
}

async fn run_lab(memory: bool, two_metrics: bool) {
    let upstream = reqwest::Url::parse(&env("ZDS_E2E_URL")).unwrap_or_else(|_| panic!("lab URL"));
    assert_eq!(upstream.host_str(), Some("127.0.0.1"));
    assert_eq!(upstream.path(), "/zabbix/api_jsonrpc.php");
    assert_eq!(upstream.scheme(), "http");
    assert!(upstream.username().is_empty() && upstream.password().is_none());
    assert!(upstream.query().is_none() && upstream.fragment().is_none());
    let title = env("ZDS_E2E_TITLE");
    assert!(title.starts_with("ZDashstitch Z80-E2E "));
    let host_list = env("ZDS_E2E_HOSTS");
    let item_list = env("ZDS_E2E_ITEMS");
    let hosts: Vec<_> = host_list.split(',').collect();
    let items: Vec<_> = item_list.split(',').collect();
    assert_eq!(hosts.len(), if memory { 3 } else { 4 });
    assert_eq!(items.len(), if two_metrics { 6 } else { hosts.len() });
    for ids in [&hosts, &items] {
        assert_eq!(
            ids.iter().collect::<std::collections::BTreeSet<_>>().len(),
            ids.len()
        );
    }
    assert!(
        hosts
            .iter()
            .chain(&items)
            .all(|id| zdashstitch_zabbix::is_zabbix_id(id))
    );
    let wire = Arc::new(Wire {
        upstream,
        title: title.clone(),
        datasets: vec![
            items
                .iter()
                .take(if two_metrics { 6 } else { 3 })
                .map(|item| (*item).to_owned())
                .collect(),
        ],
        appearance: None,
        copied_pair_pages: None,
        calls: StdMutex::new(Vec::new()),
        client: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(12))
            .build()
            .unwrap_or_else(|_| panic!("lab client")),
        source: StdMutex::new(None),
        update_pages: StdMutex::new(None),
        creates: AtomicUsize::new(0),
        updates: AtomicUsize::new(0),
        stale: AtomicBool::new(false),
        lost: AtomicBool::new(false),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|_| panic!("observer bind"));
    let address = format!(
        "http://{}/zabbix",
        listener
            .local_addr()
            .unwrap_or_else(|_| panic!("observer port"))
    );
    let proxy = Router::new()
        .route("/zabbix/api_jsonrpc.php", post(forward))
        .with_state(wire.clone());
    let proxy_task = tokio::spawn(async move { axum::serve(listener, proxy).await });
    let mut app = App::start(default_script()).await;
    let template = env("ZDS_E2E_TEMPLATE");
    let mut draft = if memory {
        memory_draft(&app, &template).await
    } else {
        local_draft(
            &app,
            &[("e2e.json", &template)],
            "E2E count",
            "E2E count by host",
            false,
        )
        .await
    };
    if two_metrics {
        let summaries = request(
            &app,
            "GET",
            "/api/library/offline-pages",
            None,
            StatusCode::OK,
        )
        .await;
        let page_path = format!(
            "/api/library/offline-pages/{}",
            string(&summaries[0]["local_id"])
        );
        let original = request(&app, "GET", &page_path, None, StatusCode::OK).await;
        let catalog_id = string(&original["catalog_versions"][0]["catalog_id"]);
        let metrics = original["bundle"]["catalogs"][catalog_id]["metrics"]
            .as_array()
            .unwrap_or_else(|| panic!("metrics"));
        let metric_id = |name: &str| {
            metrics
                .iter()
                .find(|row| row["name"] == name)
                .and_then(|row| row["id"].as_str())
                .unwrap_or_else(|| panic!("metric {name}"))
        };
        let lease = request(
            &app,
            "POST",
            &format!("{page_path}/edit-session"),
            Some(json!({"take_over":true})),
            StatusCode::OK,
        )
        .await;
        let widget = &original["bundle"]["project"]["root"]["widgets"][0];
        let page = json!({"name":"Observed","catalogs":original["catalog_versions"],"roles":original["bundle"]["project"]["roles"],
        "widgets":[{"kind":"graph","widget_id":widget["id"],"title":"Memory and CPU by host","layout":widget["layout"],"metrics":[
            {"catalog_id":catalog_id,"metric_id":metric_id("Test memory used"),"hosts":{"role":"sources","selection":"all"}},
            {"catalog_id":catalog_id,"metric_id":metric_id("Test CPU load"),"hosts":{"role":"sources","selection":"slot","slot_id":"first"}},
            {"catalog_id":catalog_id,"metric_id":metric_id("Test CPU load"),"hosts":{"role":"sources","selection":"slot","slot_id":"second"}},
            {"catalog_id":catalog_id,"metric_id":metric_id("Test CPU load"),"hosts":{"role":"sources","selection":"slot","slot_id":"third"}}
        ]}]});
        let (status, changed) = app
            .editor_call(
                &page_path,
                string(&lease["token"]),
                json!({"expected_revision":original["revision"],"page":page}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "save: {}", changed["code"]);
        let rows = &changed["composition"]["instances"][0]["sources"];
        assert_eq!(
            rows,
            &json!(["Test memory used", "Test CPU load"].into_iter().flat_map(|name| {
                ["first", "second", "third"].map(|slot| {
                    json!({"catalog_id":catalog_id,"metric_id":metric_id(name),"role":"sources","slot_id":slot})
                })
            }).collect::<Vec<_>>())
        );
        app.reopen().await;
        let reopened = request(&app, "GET", &page_path, None, StatusCode::OK).await;
        assert_eq!(reopened["bundle"], changed["bundle"]);
        assert_eq!(reopened["composition"]["instances"][0]["sources"], *rows);
        draft = request(
            &app,
            "POST",
            "/api/library/offline-dashboards",
            Some(json!({"name":"Memory and CPU","page_ids":[summaries[0]["local_id"]]})),
            StatusCode::CREATED,
        )
        .await;
    }
    assert!(app.methods().is_empty());
    println!("Imported template through Axum and extended offline graph from two to three slots");
    let profile = request(
        &app,
        "POST",
        "/api/connections",
        Some(json!({"name":"E2E lab","address":address,
        "auth":{"method":"password","username":env("ZDS_E2E_USER")},"trust":{"kind":"system"}})),
        StatusCode::CREATED,
    )
    .await;
    let connection = string(&profile["local_id"]);
    connect(&app, connection).await;
    let draft_path = format!("/api/drafts/{}", string(&draft["local_id"]));
    for (index, item) in items
        .iter()
        .take(if two_metrics { 6 } else { 3 })
        .enumerate()
    {
        let host = hosts[index % 3];
        let review = json!({"revision":draft["revision"],"page_index":0,"widget_index":0,"field_index":index,"hostid":host});
        let evidence = request(
            &app,
            "POST",
            &format!("{draft_path}/portable-lld-review"),
            Some(review.clone()),
            StatusCode::OK,
        )
        .await;
        request(
            &app,
            "POST",
            &format!("{draft_path}/portable-lld-confirm"),
            Some(json!({"review":review,
            "itemid":item,"fingerprint":evidence["fingerprint"]})),
            StatusCode::OK,
        )
        .await;
    }
    request(
        &app,
        "POST",
        &format!("/api/connections/{connection}/enable-writes"),
        Some(json!({"confirmed":true})),
        StatusCode::OK,
    )
    .await;
    let plan = request(&app, "POST", &format!("{draft_path}/portable-publication/plan"), Some(json!({
        "connection_id":connection,"revision":draft["revision"],"name":title,"create_another":false
    })), StatusCode::OK).await;
    assert_eq!(plan["plan"]["api_method"], "dashboard.create");
    assert_eq!(plan["plan"]["write_requests"], 1);
    assert_eq!(wire.creates.load(SeqCst), 0);
    let mut create = confirm(&plan);
    create["name"] = json!(title);
    let confirm_url = format!("{draft_path}/publication/confirm");
    let mut unconfirmed = create.clone();
    unconfirmed["confirmed"] = json!(false);
    let blocked = request(
        &app,
        "POST",
        &confirm_url,
        Some(unconfirmed),
        StatusCode::BAD_REQUEST,
    )
    .await;
    assert_eq!(blocked["code"], "confirmation_required");
    assert_eq!(wire.creates.load(SeqCst), 0);
    let created = request(
        &app,
        "POST",
        &confirm_url,
        Some(create.clone()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(created["state"], "verified", "{}", created["code"]);
    assert!(created["record_error"].is_null());
    let replay = request(
        &app,
        "POST",
        &confirm_url,
        Some(create),
        StatusCode::NOT_FOUND,
    )
    .await;
    assert_eq!(replay["code"], "plan_not_found");
    assert_eq!(wire.creates.load(SeqCst), 1);
    let source = wire
        .source
        .lock()
        .unwrap_or_else(|_| panic!("source lock"))
        .clone()
        .unwrap_or_else(|| panic!("created scenario panel"));
    let base = wire.audit(&source).await;
    assert_eq!(base["name"], title);
    assert_eq!(base["userid"], env("ZDS_E2E_OWNER"));
    assert_eq!(base["private"], "1");
    assert_eq!(base["users"], json!([]));
    assert_eq!(base["userGroups"], json!([]));
    assert_eq!(base["pages"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        base["pages"][0]["widgets"].as_array().map(Vec::len),
        Some(1)
    );
    let widget = &base["pages"][0]["widgets"][0];
    assert_eq!(widget["type"], "svggraph");
    let fields = widget["fields"]
        .as_array()
        .unwrap_or_else(|| panic!("Graph fields"));
    for (index, item) in items
        .iter()
        .take(if two_metrics { 6 } else { 3 })
        .enumerate()
    {
        let name = format!("ds.0.itemids.{index}");
        assert!(
            fields
                .iter()
                .any(|field| field["name"] == name && field["value"] == *item)
        );
    }
    println!(
        "Verified one private create with {} bound rows and independent read-back",
        wire.datasets[0].len()
    );
    if memory {
        assert_eq!(
            widget["name"],
            if two_metrics {
                "Memory and CPU by host"
            } else {
                "Memory used by host"
            }
        );
        assert_eq!(wire.updates.load(SeqCst), 0);
        proxy_task.abort();
        return;
    }

    let imported = request(
        &app,
        "POST",
        &format!("/api/server/{connection}/dashboards/{source}/import"),
        Some(json!({"scope":"dashboard"})),
        StatusCode::CREATED,
    )
    .await;
    let workcopy = format!("/api/drafts/{}", string(&imported["local_id"]));
    let preview = request(
        &app,
        "POST",
        &format!("{workcopy}/replace-host/calculate"),
        Some(json!({
            "source_hostid":hosts[2],"target_hostid":hosts[3],"scope":{"kind":"dashboard"}
        })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["changes"].as_array().map(Vec::len), Some(1));
    let input = json!({"action":"update_source", "revision":preview["revision"],
        "base_fingerprint":preview["base_fingerprint"], "local_fingerprint":preview["local_fingerprint"]});
    let url = format!("{workcopy}/publication/plan");
    let submit = format!("{workcopy}/publication/confirm");
    let held = request(&app, "POST", &url, Some(input.clone()), StatusCode::OK).await;
    wire.stale.store(true, SeqCst);
    let blocked = request(&app, "POST", &submit, Some(confirm(&held)), StatusCode::OK).await;
    wire.stale.store(false, SeqCst);
    assert_eq!(blocked["state"], "conflict");
    assert_eq!(blocked["sent"], false);
    assert_eq!(wire.updates.load(SeqCst), 0);
    assert_eq!(wire.audit(&source).await, base);

    let held = request(&app, "POST", &url, Some(input), StatusCode::OK).await;
    assert_eq!(held["plan"]["api_method"], "dashboard.update");
    assert_eq!(held["plan"]["write_requests"], 1);
    assert_eq!(held["plan"]["replacement_count"], 1);
    let mut expected = base.clone();
    let row = expected["pages"][0]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("Graph fields"))
        .iter_mut()
        .find(|field| field["name"] == "ds.0.itemids.2")
        .unwrap_or_else(|| panic!("replaced row"));
    row["value"] = json!(items[3]);
    *wire
        .update_pages
        .lock()
        .unwrap_or_else(|_| panic!("expected update lock")) = Some(expected["pages"].clone());
    let rows = expected["pages"][0]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("Graph fields"));
    let index = rows
        .iter()
        .position(|field| field["name"] == "ds.0.itemids.2")
        .unwrap_or_else(|| panic!("replacement index"));
    let changed = rows.remove(index);
    rows.push(changed);
    wire.lost.store(true, SeqCst);
    let unknown = request(&app, "POST", &submit, Some(confirm(&held)), StatusCode::OK).await;
    assert_eq!(unknown["state"], "unknown_outcome", "{}", unknown["code"]);
    assert_eq!(unknown["sent"], true);
    assert!(unknown["base_advanced"].is_null());
    assert_eq!(wire.updates.load(SeqCst), 1);
    let entry_path = format!(
        "/api/publication/journal/{}",
        string(&held["plan"]["plan_id"])
    );
    let before_restart = request(&app, "GET", &entry_path, None, StatusCode::OK).await;
    assert_eq!(before_restart["state"], "unknown_outcome");
    assert_eq!(before_restart["sends"], 1);
    app.reopen().await;
    connect(&app, connection).await;
    let reopened = request(&app, "GET", &entry_path, None, StatusCode::OK).await;
    assert_eq!(reopened, before_restart);
    request(
        &app,
        "POST",
        &submit,
        Some(confirm(&held)),
        StatusCode::NOT_FOUND,
    )
    .await;
    wire.lost.store(false, SeqCst);
    let reconcile = format!("{entry_path}/reconcile");
    let recovered = request(&app, "POST", &reconcile, Some(json!({})), StatusCode::OK).await;
    assert_eq!(recovered["state"], "reconciled_verified");
    assert_eq!(
        recovered["base_advanced"]["base_fingerprint"],
        held["plan"]["expected_fingerprint"]
    );
    request(
        &app,
        "POST",
        &reconcile,
        Some(json!({})),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(wire.audit(&source).await, expected);
    assert_eq!(wire.creates.load(SeqCst), 1);
    assert_eq!(wire.updates.load(SeqCst), 1);
    println!(
        "Same panel reopened and replaced: stale blocked, one update, durable read-only recovery, independent full read-back"
    );
    proxy_task.abort();
}
