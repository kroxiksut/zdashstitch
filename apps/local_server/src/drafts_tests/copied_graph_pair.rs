// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

#[path = "copied_graph_item_and_clocks.rs"]
mod copied_graph_item_and_clocks;

#[path = "copied_graph_pair_and_item.rs"]
mod copied_graph_pair_and_item;
#[path = "copied_graph_pair_and_items.rs"]
mod copied_graph_pair_and_items;
#[path = "copied_graph_pair_three_pages.rs"]
mod copied_graph_pair_three_pages;
#[path = "copied_graph_pair_two_pages.rs"]
mod copied_graph_pair_two_pages;

const TITLE: &str = "Verified copied graph pair";
const ORIGINAL: [&str; 6] = ["30001", "30002", "30003", "30101", "30102", "30103"];
const TARGET_HOSTS: [&str; 6] = ["40003", "40002", "40001", "40001", "40002", "40003"];
const TARGET_ITEMS: [&str; 6] = ["30003", "30012", "30001", "30101", "30102", "30103"];

fn widgets(page: &Value) -> &Value {
    &page["bundle"]["project"]["root"]["widgets"]
}

fn compare_pair_widgets(actual: &Value, expected: &Value) {
    let normalize = |pair: &Value| {
        let mut pair = pair.clone();
        for widget in pair
            .as_array_mut()
            .unwrap_or_else(|| panic!("pair widgets"))
        {
            widget
                .as_object_mut()
                .unwrap_or_else(|| panic!("widget"))
                .remove("widgetid");
            widget["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("fields"))
                .sort_by(|left, right| string(&left["name"]).cmp(string(&right["name"])));
        }
        pair
    };
    comparable(&normalize(actual), &normalize(expected));
}

pub(in super::super) fn compare_pair_pages(actual: &Value, expected: &Value) {
    let actual = actual.as_array().unwrap_or_else(|| panic!("actual pages"));
    let expected = expected
        .as_array()
        .unwrap_or_else(|| panic!("expected pages"));
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(actual["name"], expected["name"]);
        comparable(&actual["display_period"], &expected["display_period"]);
        compare_pair_widgets(&actual["widgets"], &expected["widgets"]);
    }
}

fn source_pair() -> Value {
    let mut source = synthetic_source(
        Some(json!([
            {"type":"0","name":"show_hostnames","value":"1"},
            {"type":"0","name":"legend","value":"0"}
        ])),
        false,
    );
    let second_fields = synthetic_source(
        Some(json!({"type":"0","name":"show_hostnames","value":"2"})),
        true,
    )["pages"][0]["widgets"][0]["fields"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("second graph fields"))
        .into_iter()
        .filter_map(|mut field| {
            let name = string(&field["name"]);
            if let Some(suffix) = name.strip_prefix("ds.1.") {
                field["name"] = json!(format!("ds.0.{suffix}"));
            } else if name.starts_with("ds.") {
                return None;
            }
            Some(field)
        })
        .collect::<Vec<_>>();
    source["pages"][0]["widgets"][0]["x"] = json!("30");
    source["pages"][0]["widgets"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("widgets"))
        .push(json!({
            "widgetid":"90333","type":"svggraph","name":"Untouched graph",
            "x":"2","y":"1","width":"20","height":"6","view_mode":"0","fields":second_fields
        }));
    source
}

async fn mock_pair(source: Value) -> (App, String) {
    let app = App::start(Script {
        snapshots: VecDeque::from([json!([source])]),
        list: json!({"copied_graph_fixture":true,"memory_fixture":true,"memory_two_metrics":true,
            "copied_graph_cpu":true,"exact_8_0":true,"verified_create":true,"copied_graph_pair":true}),
        methods: Vec::new(),
    }).await;
    let connection = app.connect().await;
    (app, connection)
}

async fn edit_first_graph(app: &App, converted: &Converted) -> Value {
    let path = converted.editor_path();
    let before = request(app, "GET", &path, None, StatusCode::OK).await;
    let unchanged = |page: &Value| {
        widgets(page)
            .as_array()
            .unwrap_or_else(|| panic!("widgets"))
            .iter()
            .map(|widget| {
                if widget["id"] == graph(page)["id"] {
                    json!({"id":widget["id"],"layout":widget["layout"],"name":widget["name"]})
                } else {
                    widget.clone()
                }
            })
            .collect::<Vec<_>>()
    };
    let lease = request(
        app,
        "POST",
        &format!("{path}/edit-session"),
        Some(json!({"take_over":false})),
        StatusCode::OK,
    )
    .await;
    let token = string(&lease["token"]);
    let rows = &datasets(&before)[0]["rows"];
    let mut replacement = rows[1].clone();
    replacement["metric_id"] = json!(converted.replacement);
    let reduced = save_dataset(
        app,
        &path,
        token,
        &before,
        0,
        &json!([rows[2], replacement]),
    )
    .await;
    let mut added = rows[0].clone();
    added["color"] = json!(EDITED_COLORS[2]);
    let after = save_dataset(
        app,
        &path,
        token,
        &reduced,
        0,
        &json!([rows[2], replacement, added]),
    )
    .await;
    assert_eq!(unchanged(&before), unchanged(&reduced));
    assert_eq!(unchanged(&before), unchanged(&after));
    after
}

async fn prepare_pair(app: &App, connection: &str) -> (Converted, Value) {
    let converted = convert(app, connection, "90110", &ORIGINAL, SYNTHETIC_TEMPLATE).await;
    let page = edit_first_graph(app, &converted).await;
    prepare_publication(
        app,
        connection,
        &converted,
        &page,
        &TARGET_HOSTS,
        &TARGET_ITEMS,
    )
    .await;
    (converted, page)
}

fn set(app: &App, key: &str, value: Value) {
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list[key] = value;
}

async fn reject_replay(app: &App, converted: &Converted, plan: &Value, title: &str) {
    let mut replay = confirm(plan);
    replay["name"] = json!(title);
    let response = request(
        app,
        "POST",
        &format!("{}/publication/confirm", converted.draft_path()),
        Some(replay),
        StatusCode::NOT_FOUND,
    )
    .await;
    assert_eq!(response["code"], "plan_not_found");
}

fn assert_one_create(app: &App) {
    let writes: Vec<_> = app
        .methods()
        .into_iter()
        .filter(|method| !zdashstitch_zabbix::read_only_allowlist().contains(&method.as_str()))
        .collect();
    assert_eq!(writes, ["dashboard.create"]);
}

#[tokio::test]
async fn copied_graph_pair_checks_both_sources_and_publishes_once() {
    let source = source_pair();
    let (app, connection) = mock_pair(source.clone()).await;
    let (converted, page) = prepare_pair(&app, &connection).await;
    for (field, value) in [
        ("memory_missing_item", json!("30103")),
        ("deny_create", json!(true)),
        ("copied_pair_name_conflict", json!(true)),
    ] {
        let verified = plan(&app, &connection, &converted, &page, TITLE).await;
        set(&app, field, value);
        assert_eq!(
            send(&app, &converted, &verified, TITLE).await["state"],
            "failed_before_send"
        );
        assert_reads_only(&app.methods());
        set(&app, field, Value::Null);
    }

    set(&app, "copied_pair_reorder_fields", json!(true));
    let verified = plan(&app, &connection, &converted, &page, TITLE).await;
    reject_unconfirmed(&app, &converted, &verified, TITLE).await;
    let result = send(&app, &converted, &verified, TITLE).await;
    assert_eq!(result["state"], "verified", "{result}");
    reject_replay(&app, &converted, &verified, TITLE).await;
    assert_one_create(&app);
    let script = app
        .script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(script.snapshots.front(), Some(&json!([source])));
    compare_pair_widgets(
        &script.list["created"]["pages"][0]["widgets"],
        &expected_widgets(&source, &TARGET_ITEMS[..3]),
    );
}

#[tokio::test]
async fn copied_graph_pair_rejects_readback_changes_in_either_widget_or_order() {
    for (fault, value) in [
        (
            "copied_pair_readback_patch",
            json!(["/pages/0/widgets/0/fields/2/value", "115577"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/0/widgets/1/x", "1"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/0/widgets/1/fields/1/value", "30999"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/0/widgets/1/widgetid", "999992"]),
        ),
        ("copied_pair_swap_widgets", json!(true)),
        ("copied_pair_swap_rows", json!(true)),
    ] {
        let (app, connection) = mock_pair(source_pair()).await;
        let (converted, page) = prepare_pair(&app, &connection).await;
        let verified = plan(&app, &connection, &converted, &page, TITLE).await;
        set(&app, fault, value);
        let result = send(&app, &converted, &verified, TITLE).await;
        assert_eq!(result["state"], "failed_after_response", "{result}");
        assert_eq!(result["evidence"], "read_back_mismatch");
        assert_eq!(result["entry"]["sends"], 1);
        reject_replay(&app, &converted, &verified, TITLE).await;
        assert_one_create(&app);
    }
}

#[tokio::test]
async fn copied_graph_pair_stale_draft_and_public_access_fail_before_send() {
    let (app, connection) = mock_pair(source_pair()).await;
    let (converted, page) = prepare_pair(&app, &connection).await;
    assert_stale_draft_and_public_access_fail(&app, &connection, &converted, &page, TITLE).await;
}

async fn assert_stale_draft_and_public_access_fail(
    app: &App,
    connection: &str,
    converted: &Converted,
    page: &Value,
    title: &str,
) {
    let plan_path = format!("{}/portable-publication/plan", converted.draft_path());
    let access = request(app, "POST", &plan_path, Some(json!({
        "connection_id":connection,"revision":page["revision"],"name":title,"create_another":false,
        "access":{"private":false}
    })), StatusCode::CONFLICT).await;
    assert_eq!(access["code"], "write_contract_unverified");
    let verified = plan(app, connection, converted, page, title).await;
    let path = converted.editor_path();
    let lease = request(
        app,
        "POST",
        &format!("{path}/edit-session"),
        Some(json!({"take_over":true})),
        StatusCode::OK,
    )
    .await;
    let mut rows = datasets(page)[0]["rows"].clone();
    rows[0]["color"] = json!("ABCDEF");
    save_dataset(app, &path, string(&lease["token"]), page, 0, &rows).await;
    let mut confirmation = confirm(&verified);
    confirmation["name"] = json!(title);
    let (status, result) = app
        .call(
            "POST",
            &format!("{}/publication/confirm", converted.draft_path()),
            Some(confirmation),
        )
        .await;
    assert!(
        matches!(status, StatusCode::CONFLICT | StatusCode::OK),
        "{result}"
    );
    assert!(
        result["params"]["reason"] == "draft_changed" || result["invalidated"] == "draft_changed",
        "{result}"
    );
    assert_reads_only(&app.methods());
}

fn expected_widgets(source: &Value, edited_items: &[&str]) -> Value {
    let mut expected = source["pages"][0]["widgets"].clone();
    let graph = expected
        .as_array_mut()
        .and_then(|widgets| {
            widgets
                .iter_mut()
                .find(|widget| widget["type"] == "svggraph")
        })
        .unwrap_or_else(|| panic!("first graph"));
    let fields = graph["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("raw fields"));
    for (index, (id, color)) in edited_items.iter().zip(EDITED_COLORS).enumerate() {
        for (kind, value) in [("itemids", *id), ("color", color)] {
            let name = format!("ds.0.{kind}.{index}");
            fields
                .iter_mut()
                .find(|field| field["name"] == name)
                .unwrap_or_else(|| panic!("field {name}"))["value"] = json!(value);
        }
    }
    expected
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated Zabbix 8.0.0 graph pair and dedicated Admin token"]
async fn lab_copied_graph_pair_http_verified_create() {
    lab_copied_graphs_http_verified_create(
        "private-copied-graph-pair-create",
        2,
        "create_copied_graph_pair_8_0_0",
    )
    .await;
}

async fn lab_copied_graphs_http_verified_create(
    acknowledgement: &str,
    count: usize,
    contract: &str,
) {
    assert_eq!(env("ZDS_COPY_GRAPH_ACK"), acknowledgement);
    let upstream =
        reqwest::Url::parse(&env("ZDS_COPY_GRAPH_URL")).unwrap_or_else(|_| panic!("lab URL"));
    assert_eq!(upstream.host_str(), Some("127.0.0.1"));
    assert_eq!(upstream.path(), "/zabbix/api_jsonrpc.php");
    assert!(upstream.username().is_empty() && upstream.password().is_none());
    let title = env("ZDS_COPY_GRAPH_TITLE");
    assert!(title.starts_with("ZDashstitch Z80 copied rows "));
    let source = env("ZDS_COPY_GRAPH_SOURCE");
    let host_ids = env("ZDS_COPY_GRAPH_HOSTS");
    let item_ids = env("ZDS_COPY_GRAPH_SOURCE_ITEMS");
    let replacement = env("ZDS_COPY_GRAPH_REPLACEMENT");
    let hosts: Vec<_> = host_ids.split(',').collect();
    let original_items: Vec<_> = item_ids.split(',').collect();
    assert_eq!(hosts.len(), 3);
    assert!((6..=if count > 2 { 7 } else { 6 }).contains(&original_items.len()));
    assert!(
        hosts
            .iter()
            .chain(&original_items)
            .chain([&replacement.as_str(), &source.as_str()])
            .all(|id| zdashstitch_zabbix::is_zabbix_id(id))
    );
    let source_shape: Value = serde_json::from_str(&env("ZDS_COPY_GRAPH_PAIR_SOURCE"))
        .unwrap_or_else(|_| panic!("lab source shape"));
    assert_eq!(
        source_shape["pages"][0]["widgets"].as_array().map(Vec::len),
        Some(count)
    );
    let edited = [original_items[2], &replacement, original_items[0]];
    let expected = expected_widgets(&source_shape, &edited);
    let wire = Arc::new(Wire {
        upstream,
        title: title.clone(),
        datasets: Vec::new(),
        appearance: None,
        copied_pair_pages: Some(json!([{
            "name":source_shape["pages"][0]["name"],"display_period":"0","widgets":expected
        }])),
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
    let original = wire.audit(&source).await;
    compare_pair_widgets(
        &original["pages"][0]["widgets"],
        &source_shape["pages"][0]["widgets"],
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|_| panic!("lab proxy"));
    let address = format!(
        "http://{}/zabbix",
        listener
            .local_addr()
            .unwrap_or_else(|_| panic!("proxy address"))
    );
    let proxy = Router::new()
        .route("/zabbix/api_jsonrpc.php", post(forward))
        .with_state(wire.clone());
    let task = tokio::spawn(async move { axum::serve(listener, proxy).await });
    let mut app = App::start(default_script()).await;
    let profile = request(&app, "POST", "/api/connections", Some(json!({
        "name":"Copied graph pair lab","address":address,"auth":{"method":"api_token","store_token":false},
        "trust":{"kind":"system"},"confirm_plain_http_token_storage":true
    })), StatusCode::CREATED).await;
    let connection = string(&profile["local_id"]);
    let connect_lab = async |app: &App| {
        request(
            app,
            "POST",
            &format!("/api/connections/{connection}/connect"),
            Some(json!({"secret":env("ZDS_COPY_GRAPH_TOKEN")})),
            StatusCode::OK,
        )
        .await
    };
    assert_eq!(connect_lab(&app).await["profile"]["mode"], "read_only");
    let converted = convert(
        &app,
        connection,
        &source,
        &original_items,
        &env("ZDS_COPY_GRAPH_TEMPLATE"),
    )
    .await;
    let page = edit_first_graph(&app, &converted).await;
    app.reopen().await;
    assert_eq!(
        request(&app, "GET", &converted.editor_path(), None, StatusCode::OK).await,
        page
    );
    assert_eq!(connect_lab(&app).await["profile"]["mode"], "read_only");

    let mut target_items = Vec::new();
    let mut target_hosts = Vec::new();
    for fields in expected
        .as_array()
        .unwrap_or_else(|| panic!("widgets"))
        .iter()
        .map(|widget| {
            widget["fields"]
                .as_array()
                .unwrap_or_else(|| panic!("fields"))
        })
    {
        for field in fields.iter().filter(|field| field["type"] == "4") {
            let id = string(&field["value"]);
            let host = if id == replacement {
                hosts[1]
            } else {
                let position = original_items
                    .iter()
                    .position(|item| *item == id)
                    .unwrap_or_else(|| panic!("fixture item"));
                hosts[position % hosts.len()]
            };
            target_items.push(id);
            target_hosts.push(host);
        }
    }
    prepare_publication(
        &app,
        connection,
        &converted,
        &page,
        &target_hosts,
        &target_items,
    )
    .await;
    let verified = plan(&app, connection, &converted, &page, &title).await;
    assert_eq!(verified["plan"]["contracts"], json!([contract]));
    reject_unconfirmed(&app, &converted, &verified, &title).await;
    assert_eq!(wire.creates.load(SeqCst), 0);
    let result = send(&app, &converted, &verified, &title).await;
    assert_eq!(result["state"], "verified", "{result}");
    reject_replay(&app, &converted, &verified, &title).await;
    assert_eq!(wire.creates.load(SeqCst), 1);
    assert_eq!(wire.updates.load(SeqCst), 0);
    let created = wire
        .source
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| panic!("created dashboard"));
    assert_ne!(source, created);
    let observed = wire.audit(&created).await;
    assert_eq!(observed["name"], title);
    assert_eq!(observed["userid"], original["userid"]);
    assert_eq!(observed["private"], "1");
    assert_eq!(observed["users"], json!([]));
    assert_eq!(observed["userGroups"], json!([]));
    assert_eq!(observed["display_period"], "30");
    assert_eq!(observed["auto_start"], "1");
    assert_eq!(observed["pages"].as_array().map(Vec::len), Some(1));
    let observed_page = &observed["pages"][0];
    assert_eq!(observed_page["name"], original["pages"][0]["name"]);
    assert_eq!(observed_page["display_period"], "0");
    assert_ne!(
        observed_page["dashboard_pageid"],
        original["pages"][0]["dashboard_pageid"]
    );
    compare_pair_widgets(&observed_page["widgets"], &expected);
    let ids = observed_page["widgets"]
        .as_array()
        .unwrap_or_else(|| panic!("observed widgets"))
        .iter()
        .map(|widget| string(&widget["widgetid"]))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), count);
    assert_eq!(wire.audit(&source).await, original);
    task.abort();
}
