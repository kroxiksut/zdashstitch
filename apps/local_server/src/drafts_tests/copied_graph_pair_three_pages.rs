// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use super::copied_graph_pair_two_pages::{
    assigned_ids, convert_composition, page_items, reverse_draft_pages, source_two_pages,
    synthetic_hosts, target_pages,
};
use super::*;

const CONTRACT: &str = "create_copied_graph_pair_and_items_three_pages_8_0_0";
const TITLE: &str = "Verified copied three-page dashboard";
const HOSTS: [&str; 3] = ["40001", "40002", "40003"];

fn source_three_pages() -> Value {
    let mut source = source_two_pages(true);
    let mut first = source["pages"][0]["widgets"][0].clone();
    first["widgetid"] = json!("90371");
    first["name"] = json!("Shared memory reading");
    first["fields"][0]["value"] = json!("30001");
    let mut second = first.clone();
    second["widgetid"] = json!("90372");
    second["name"] = json!("Shared CPU reading");
    second["x"] = json!("20");
    second["fields"][0]["value"] = json!("30101");
    source["pages"].as_array_mut().expect("pages").push(json!({
        "dashboard_pageid":"90370","name":"Readings","display_period":"0","widgets":[first, second]
    }));
    source
}

async fn convert_all(app: &App, connection: &str, source: &Value) -> Converted {
    let hosts = synthetic_hosts();
    convert_composition(app, connection, source, SYNTHETIC_TEMPLATE, |id| hosts[id]).await
}

async fn reconnect(app: &App, connection: &str) {
    let response = request(
        app,
        "POST",
        &format!("/api/connections/{connection}/connect"),
        Some(json!({"secret":TOKEN})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(response["profile"]["mode"], "read_only");
}

async fn prepare(
    app: &App,
    connection: &str,
    source: &Value,
    omitted: Option<usize>,
) -> (Converted, Value, Value) {
    let hosts = synthetic_hosts();
    let converted = convert_all(app, connection, source).await;
    let page = edit_first_graph(app, &converted).await;
    let expected = target_pages(source, &TARGET_ITEMS[..3]);
    let items = page_items(&expected).collect::<Vec<_>>();
    let hosts = items.iter().map(|id| HOSTS[hosts[id]]).collect::<Vec<_>>();
    prepare_publication_except(app, connection, &converted, &page, &hosts, &items, omitted).await;
    (converted, page, expected)
}

async fn assert_blocked(
    app: &App,
    connection: &str,
    converted: &Converted,
    page: &Value,
    code: &str,
) -> Value {
    let outcome = request(app, "POST", &format!("{}/portable-publication/plan", converted.draft_path()),
        Some(json!({"connection_id":connection,"revision":page["revision"],"name":TITLE,"create_another":false})),
        StatusCode::CONFLICT).await;
    assert_eq!(outcome["code"], code, "{outcome}");
    assert!(outcome.get("handle").is_none());
    outcome
}

async fn sources(app: &App, converted: &Converted, page: &Value) -> Vec<Value> {
    request(
        app,
        "GET",
        &format!(
            "{}/portable-sources?revision={}",
            converted.draft_path(),
            page["revision"]
        ),
        None,
        StatusCode::OK,
    )
    .await
    .as_array()
    .expect("source entries")
    .clone()
}

fn address(page: &Value, entry: &Value) -> Value {
    json!({"revision":page["revision"],"page_index":entry["page_index"],
        "widget_index":entry["widget_index"],"field_index":entry["field_index"]})
}

#[tokio::test]
async fn copied_graph_pair_three_pages_requires_each_source_address() {
    for page_index in 0..3 {
        let source = source_three_pages();
        let prior_pages = source["pages"].as_array().expect("pages")[..page_index].to_vec();
        let omitted = page_items(&json!(prior_pages)).count();
        let (app, connection) = mock_pair(source.clone()).await;
        let (converted, page, _) = prepare(&app, &connection, &source, Some(omitted)).await;
        let entries = sources(&app, &converted, &page).await;
        let entry = &entries[omitted];
        assert_eq!(entry["page_index"], page_index);
        assert!(
            entry["widget_name"]
                .as_str()
                .is_some_and(|name| !name.is_empty())
        );
        assert!(
            entry["metric_name"]
                .as_str()
                .is_some_and(|name| !name.is_empty())
        );
        let blocked = assert_blocked(
            &app,
            &connection,
            &converted,
            &page,
            "portable_lld_binding_missing",
        )
        .await;
        assert_eq!(
            blocked["params"]["page_number"],
            (page_index + 1).to_string()
        );
        assert_eq!(
            blocked["params"]["widget_number"],
            (entry["widget_index"].as_u64().expect("position") + 1).to_string()
        );
        assert_eq!(
            blocked["params"]["field_number"],
            (entry["field_index"].as_u64().expect("position") + 1).to_string()
        );
        assert_reads_only(&app.methods());
    }
}

#[tokio::test]
async fn copied_graph_pair_three_pages_binds_reviews_to_host_and_address() {
    let source = source_three_pages();
    let (app, connection) = mock_pair(source.clone()).await;
    let (converted, page, _) = prepare(&app, &connection, &source, None).await;
    let entries = sources(&app, &converted, &page).await;
    let path = converted.draft_path();
    let mut reading = address(&page, &entries[entries.len() - 2]);
    reading["hostid"] = json!(HOSTS[0]);
    let mut wrong_host = reading.clone();
    wrong_host["hostid"] = json!(HOSTS[1]);
    let query = format!("{path}/portable-lld-review");
    let other = request(&app, "POST", &query, Some(wrong_host), StatusCode::OK).await;
    let chosen = request(&app, "POST", &query, Some(reading.clone()), StatusCode::OK).await;
    assert_eq!(other["candidates"][0]["itemid"], "30002");
    assert_eq!(chosen["candidates"][0]["itemid"], "30001");
    let main_graph_row = entries
        .iter()
        .find(|entry| entry["page_index"] == 0 && entry["field_name"] == "ds.0.itemids.2")
        .expect("shared row");
    let mut shared_row = address(&page, main_graph_row);
    shared_row["hostid"] = json!(HOSTS[0]);
    let shared = request(&app, "POST", &query, Some(shared_row), StatusCode::OK).await;
    assert_eq!(shared["candidates"][0]["itemid"], "30001");
    for evidence in [&other, &shared] {
        assert_ne!(chosen["fingerprint"], evidence["fingerprint"]);
        let rejected = request(
            &app,
            "POST",
            &format!("{path}/portable-lld-confirm"),
            Some(json!({
                "review":reading,"itemid":"30001","fingerprint":evidence["fingerprint"]
            })),
            StatusCode::CONFLICT,
        )
        .await;
        assert_eq!(rejected["code"], "portable_lld_review_changed");
    }
    assert_reads_only(&app.methods());
}

#[tokio::test]
async fn copied_graph_pair_three_pages_transfers_unchanged_sources_after_restart() {
    let source = source_three_pages();
    let (mut app, connection) = mock_pair(source.clone()).await;
    let converted = convert_all(&app, &connection, &source).await;
    let revision = request(&app, "GET", &converted.editor_path(), None, StatusCode::OK).await;
    let before = page_items(&source["pages"]).collect::<Vec<_>>();
    let hosts = synthetic_hosts();
    let target_hosts = before.iter().map(|id| HOSTS[hosts[id]]).collect::<Vec<_>>();
    prepare_publication(
        &app,
        &connection,
        &converted,
        &revision,
        &target_hosts,
        &before,
    )
    .await;

    let page = edit_first_graph(&app, &converted).await;
    app.reopen().await;
    assert_eq!(
        request(&app, "GET", &converted.editor_path(), None, StatusCode::OK).await,
        page
    );
    reconnect(&app, &connection).await;
    request(
        &app,
        "POST",
        &format!("/api/connections/{connection}/enable-writes"),
        Some(json!({"confirmed":true})),
        StatusCode::OK,
    )
    .await;
    let expected = target_pages(&source, &TARGET_ITEMS[..3]);
    let items = page_items(&expected).collect::<Vec<_>>();
    reopen_unchanged_sources_and_confirm_changes(
        &app,
        &converted,
        &page,
        &before,
        &items,
        |item| HOSTS[hosts[item]],
    )
    .await;
    let verified = plan(&app, &connection, &converted, &page, TITLE).await;
    assert_eq!(verified["plan"]["contracts"], json!([CONTRACT]));
    assert_reads_only(&app.methods());
}

async fn reopen_unchanged_sources_and_confirm_changes<'a>(
    app: &App,
    converted: &Converted,
    page: &Value,
    before: &[&str],
    items: &[&str],
    host_for: impl Fn(&str) -> &'a str,
) {
    let path = converted.draft_path();
    let entries = sources(app, converted, page).await;
    assert_eq!(items.len(), entries.len());
    assert_eq!(items.len(), before.len());
    for ((entry, itemid), previous_item) in entries.iter().zip(items).zip(before) {
        let hostid = host_for(itemid);
        let mut target = address(page, entry);
        let reopened = request(
            app,
            "POST",
            &format!("{path}/portable-lld-reopen"),
            Some(target.clone()),
            if itemid == previous_item {
                StatusCode::OK
            } else {
                StatusCode::CONFLICT
            },
        )
        .await;
        if itemid == previous_item {
            assert_eq!(reopened["itemid"], *itemid);
            assert_eq!(reopened["hostid"], hostid);
            continue;
        }
        assert!(matches!(
            reopened["code"].as_str(),
            Some("portable_lld_review_changed" | "portable_lld_binding_missing")
        ));
        target["hostid"] = json!(hostid);
        let evidence = request(
            app,
            "POST",
            &format!("{path}/portable-lld-review"),
            Some(target.clone()),
            StatusCode::OK,
        )
        .await;
        assert_eq!(evidence["candidates"][0]["itemid"], *itemid);
        request(
            app,
            "POST",
            &format!("{path}/portable-lld-confirm"),
            Some(json!({
                "review":target,"itemid":itemid,"fingerprint":evidence["fingerprint"]
            })),
            StatusCode::OK,
        )
        .await;
    }
}

#[tokio::test]
async fn copied_graph_pair_three_pages_rejects_stale_revision_and_shared_access() {
    let source = source_three_pages();
    let (app, connection) = mock_pair(source.clone()).await;
    let (converted, page, _) = prepare(&app, &connection, &source, None).await;
    assert_stale_draft_and_public_access_fail(&app, &connection, &converted, &page, TITLE).await;
}

#[tokio::test]
async fn copied_graph_pair_three_pages_rechecks_all_pages_and_reconciles_once() {
    let source = source_three_pages();
    let (mut app, connection) = mock_pair(source.clone()).await;
    let (converted, mut page, mut expected) = prepare(&app, &connection, &source, None).await;
    for (condition, value) in [
        ("memory_missing_item", json!("30012")),
        ("memory_missing_item", json!("30013")),
        ("memory_missing_item", json!("30101")),
        ("deny_create", json!(true)),
        ("copied_pair_name_conflict", json!(true)),
    ] {
        let verified = plan(&app, &connection, &converted, &page, TITLE).await;
        set(&app, condition, value);
        assert_eq!(
            send(&app, &converted, &verified, TITLE).await["state"],
            "failed_before_send"
        );
        reject_replay(&app, &converted, &verified, TITLE).await;
        assert_reads_only(&app.methods());
        set(&app, condition, Value::Null);
    }
    let verified = plan(&app, &connection, &converted, &page, TITLE).await;
    page = reverse_draft_pages(&app, &converted, &page).await;
    let mut confirmation = confirm(&verified);
    confirmation["name"] = json!(TITLE);
    let (_, refused) = app
        .call(
            "POST",
            &format!("{}/publication/confirm", converted.draft_path()),
            Some(confirmation),
        )
        .await;
    assert!(
        refused["params"]["reason"] == "draft_changed" || refused["invalidated"] == "draft_changed"
    );
    assert_reads_only(&app.methods());

    expected.as_array_mut().expect("pages").reverse();
    set(&app, "copied_pair_source_unavailable", json!(true));
    let items = page_items(&expected).collect::<Vec<_>>();
    let lookup = synthetic_hosts();
    let hosts = items.iter().map(|id| HOSTS[lookup[id]]).collect::<Vec<_>>();
    prepare_publication(&app, &connection, &converted, &page, &hosts, &items).await;
    let verified = plan(&app, &connection, &converted, &page, TITLE).await;
    assert_eq!(verified["plan"]["contracts"], json!([CONTRACT]));
    set(&app, "memory_drop_create_response", json!(true));
    set(&app, "copied_pair_reorder_fields", json!(true));
    let result = send(&app, &converted, &verified, TITLE).await;
    assert_eq!(result["state"], "unknown_outcome", "{result}");
    reject_replay(&app, &converted, &verified, TITLE).await;
    assert_one_create(&app);
    let journal = format!(
        "/api/publication/journal/{}",
        string(&result["operation_id"])
    );
    assert_eq!(
        request(&app, "GET", &journal, None, StatusCode::OK).await["sends"],
        1
    );
    let blocked = assert_blocked(&app, &connection, &converted, &page, "target_blocked").await;
    assert_eq!(blocked["params"]["operation_id"], result["operation_id"]);
    app.reopen().await;
    reconnect(&app, &connection).await;
    set(&app, "memory_show_created", json!(true));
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
    assert!(recovered["record_error"].is_null(), "{recovered}");
    let check = format!(
        "{}/deployments/{}/check",
        converted.draft_path(),
        string(&result["operation_id"])
    );
    set(&app, "copied_pair_reorder_fields", json!(false));
    assert_eq!(
        request(&app, "GET", &check, None, StatusCode::OK).await["state"],
        "current"
    );
    set(&app, "copied_pair_swap_pages", json!(true));
    assert_eq!(
        request(&app, "GET", &check, None, StatusCode::OK).await["state"],
        "changed"
    );
    assert_one_create(&app);
    let script = app
        .script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(script.snapshots.front(), Some(&json!([source])));
    compare_pair_pages(&script.list["created"]["pages"], &expected);
}

#[tokio::test]
async fn copied_graph_pair_three_pages_rejects_order_and_untouched_page_drift() {
    for (key, value) in [
        ("copied_pair_swap_pages", json!(true)),
        ("copied_pair_swap_widgets", json!(true)),
        (
            "copied_pair_readback_patch",
            json!(["/pages/1/widgets/0/fields/1/value", "30012"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/2/widgets/0/fields/0/value", "30003"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/2/widgets/1/y", "8"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/2/widgets/1/widgetid", "997992"]),
        ),
    ] {
        let source = source_three_pages();
        let (app, connection) = mock_pair(source.clone()).await;
        let (converted, page, _) = prepare(&app, &connection, &source, None).await;
        let verified = plan(&app, &connection, &converted, &page, TITLE).await;
        set(&app, key, value);
        let result = send(&app, &converted, &verified, TITLE).await;
        assert_eq!(result["state"], "failed_after_response", "{result}");
        assert_eq!(result["evidence"], "read_back_mismatch");
        assert_eq!(result["entry"]["sends"], 1);
        reject_replay(&app, &converted, &verified, TITLE).await;
        assert_one_create(&app);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires isolated Zabbix 8.0.0 three-page source, dedicated Admin token and independent auditor"]
async fn lab_copied_graph_pair_three_pages_http_verified_create() {
    lab_copied_composition_http_verified_create(
        "private-copied-graph-pair-three-pages-create",
        CONTRACT,
    )
    .await;
}

pub(super) async fn lab_copied_composition_http_verified_create(ack: &str, contract: &str) {
    lab_copied_composition_http(ack, contract, false).await;
}

pub(super) async fn lab_copied_composition_http(ack: &str, contract: &str, linked_update: bool) {
    assert_eq!(env("ZDS_COPY_GRAPH_ACK"), ack);
    let upstream = reqwest::Url::parse(&env("ZDS_COPY_GRAPH_URL")).expect("lab URL");
    assert_eq!(upstream.host_str(), Some("127.0.0.1"));
    assert_eq!(upstream.path(), "/zabbix/api_jsonrpc.php");
    assert!(upstream.username().is_empty() && upstream.password().is_none());
    let title = env("ZDS_COPY_GRAPH_TITLE");
    assert!(title.starts_with("ZDashstitch Z80 copied rows "));
    let source_id = env("ZDS_COPY_GRAPH_SOURCE");
    let source: Value =
        serde_json::from_str(&env("ZDS_COPY_GRAPH_PAIR_SOURCE")).expect("source pages");
    let host_ids = env("ZDS_COPY_GRAPH_HOSTS");
    let hosts = host_ids.split(',').collect::<Vec<_>>();
    let primary_ids = env("ZDS_COPY_GRAPH_PRIMARY_ITEMS");
    let primary = primary_ids.split(',').collect::<Vec<_>>();
    let replacement = env("ZDS_COPY_GRAPH_REPLACEMENT");
    let item_hosts: std::collections::BTreeMap<String, usize> =
        serde_json::from_str(&env("ZDS_COPY_GRAPH_ITEM_HOSTS")).expect("lab item host positions");
    assert_eq!(hosts.len(), 3);
    assert_eq!(primary.len(), 3);
    assert!(item_hosts.values().all(|index| *index < hosts.len()));
    assert!(
        hosts
            .iter()
            .chain(&primary)
            .copied()
            .chain(item_hosts.keys().map(String::as_str))
            .chain([replacement.as_str(), source_id.as_str()])
            .all(zdashstitch_zabbix::is_zabbix_id)
    );

    let mut expected = target_pages(&source, &[primary[2], &replacement, primary[0]]);
    let reverse_locally = env("ZDS_COPY_GRAPH_REVERSE_LOCALLY") == "1";
    let transfer = env("ZDS_COPY_GRAPH_TRANSFER") == "1";
    assert!(!transfer || !reverse_locally);
    if reverse_locally {
        expected.as_array_mut().expect("expected pages").reverse();
    }
    let reconcile = env("ZDS_COPY_GRAPH_RECONCILE") == "1";
    let wire = Arc::new(Wire {
        upstream,
        title: title.clone(),
        datasets: Vec::new(),
        appearance: None,
        copied_pair_pages: Some(expected.clone()),
        calls: StdMutex::new(Vec::new()),
        client: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(12))
            .build()
            .expect("lab client"),
        source: StdMutex::new(None),
        update_pages: StdMutex::new(None),
        creates: AtomicUsize::new(0),
        updates: AtomicUsize::new(0),
        stale: AtomicBool::new(false),
        lost: AtomicBool::new(reconcile),
    });
    let original = wire.audit(&source_id).await;
    assert_eq!(original, source);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("lab proxy");
    let address = format!(
        "http://{}/zabbix",
        listener.local_addr().expect("proxy address")
    );
    let proxy = Router::new()
        .route("/zabbix/api_jsonrpc.php", post(forward))
        .with_state(wire.clone());
    let server = tokio::spawn(async move { axum::serve(listener, proxy).await });
    let mut app = App::start(default_script()).await;
    let profile = request(&app, "POST", "/api/connections", Some(json!({
        "name":"Copied three pages lab","address":address,"auth":{"method":"api_token","store_token":false},
        "trust":{"kind":"system"},"confirm_plain_http_token_storage":true
    })), StatusCode::CREATED).await;
    let connection = string(&profile["local_id"]);
    let connect_lab = async |app: &App| {
        let state = request(
            app,
            "POST",
            &format!("/api/connections/{connection}/connect"),
            Some(json!({"secret":env("ZDS_COPY_GRAPH_TOKEN")})),
            StatusCode::OK,
        )
        .await;
        assert_eq!(state["profile"]["mode"], "read_only");
    };
    connect_lab(&app).await;
    let converted = convert_composition(
        &app,
        connection,
        &source,
        &env("ZDS_COPY_GRAPH_TEMPLATE"),
        |item| item_hosts[item],
    )
    .await;
    let original_items = page_items(&source["pages"]).collect::<Vec<_>>();
    if linked_update {
        super::copied_graph_item_and_clocks::rename_local(&app, &converted, &title).await;
    }
    if transfer {
        let before = request(&app, "GET", &converted.editor_path(), None, StatusCode::OK).await;
        let original_hosts = original_items
            .iter()
            .map(|id| hosts[item_hosts[*id]])
            .collect::<Vec<_>>();
        prepare_publication(
            &app,
            connection,
            &converted,
            &before,
            &original_hosts,
            &original_items,
        )
        .await;
    }
    let mut page = edit_first_graph(&app, &converted).await;
    let dashboard_path = format!("/api/library/offline-dashboards/{}", converted.id);
    if reverse_locally {
        page = reverse_draft_pages(&app, &converted, &page).await;
    }
    let saved = request(&app, "GET", &dashboard_path, None, StatusCode::OK).await;
    app.reopen().await;
    assert_eq!(
        request(&app, "GET", &dashboard_path, None, StatusCode::OK).await,
        saved
    );
    assert_eq!(
        request(&app, "GET", &converted.editor_path(), None, StatusCode::OK).await,
        page
    );
    connect_lab(&app).await;
    let items = page_items(&expected).collect::<Vec<_>>();
    if transfer {
        request(
            &app,
            "POST",
            &format!("/api/connections/{connection}/enable-writes"),
            Some(json!({"confirmed":true})),
            StatusCode::OK,
        )
        .await;
        reopen_unchanged_sources_and_confirm_changes(
            &app,
            &converted,
            &page,
            &original_items,
            &items,
            |id| hosts[item_hosts[id]],
        )
        .await;
    } else {
        let target_hosts = items
            .iter()
            .map(|id| hosts[item_hosts[*id]])
            .collect::<Vec<_>>();
        prepare_publication(&app, connection, &converted, &page, &target_hosts, &items).await;
    }
    let verified = plan(&app, connection, &converted, &page, &title).await;
    assert_eq!(verified["plan"]["contracts"], json!([contract]));
    reject_unconfirmed(&app, &converted, &verified, &title).await;
    assert_eq!(wire.creates.load(SeqCst), 0);
    let result = send(&app, &converted, &verified, &title).await;
    reject_replay(&app, &converted, &verified, &title).await;
    if reconcile {
        assert_eq!(result["state"], "unknown_outcome", "{result}");
        let journal = format!(
            "/api/publication/journal/{}",
            string(&result["operation_id"])
        );
        assert_eq!(
            request(&app, "GET", &journal, None, StatusCode::OK).await["sends"],
            1
        );
        app.reopen().await;
        wire.lost.store(false, SeqCst);
        connect_lab(&app).await;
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
        assert!(recovered["record_error"].is_null(), "{recovered}");
    } else {
        assert_eq!(result["state"], "verified", "{result}");
    }
    assert_eq!(wire.creates.load(SeqCst), 1);
    assert_eq!(wire.updates.load(SeqCst), 0);
    let created = wire
        .source
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .expect("created dashboard");
    assert_ne!(source_id, created);
    let observed = wire.audit(&created).await;
    assert_eq!(observed["dashboardid"], created);
    assert_eq!(observed["name"], title);
    assert_eq!(observed["userid"], original["userid"]);
    assert_eq!(observed["private"], "1");
    assert_eq!(observed["users"], json!([]));
    assert_eq!(observed["userGroups"], json!([]));
    assert_eq!(observed["display_period"], "30");
    assert_eq!(observed["auto_start"], "1");
    compare_pair_pages(&observed["pages"], &expected);
    let (original_pages, original_widgets) = assigned_ids(&original);
    let (observed_pages, observed_widgets) = assigned_ids(&observed);
    assert!(original_pages.is_disjoint(&observed_pages));
    assert!(original_widgets.is_disjoint(&observed_widgets));
    if linked_update {
        super::copied_graph_item_and_clocks::lab_update(
            &app,
            connection,
            &converted,
            &wire,
            &observed,
            &items,
            |id| hosts[item_hosts[id]],
        )
        .await;
    }
    assert_eq!(wire.audit(&source_id).await, original);
    server.abort();
}
