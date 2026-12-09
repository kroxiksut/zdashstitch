// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use super::*;

const CONTRACT: &str = "create_copied_graph_pair_and_items_two_pages_8_0_0";
const TITLE: &str = "Verified copied two-page dashboard";
const HOSTS: [&str; 3] = ["40001", "40002", "40003"];

pub(super) fn source_two_pages(singleton_graph: bool) -> Value {
    let mut source = copied_graph_pair_and_items::source_with_cards();
    let mut singleton = source["pages"][0]["widgets"][0].clone();
    singleton["widgetid"] = json!("90350");
    singleton["name"] = json!("Details widget");
    if singleton_graph {
        singleton["type"] = json!("svggraph");
        singleton["fields"] = json!([
            {"type":"0","name":"ds.0.dataset_type","value":"0"},
            {"type":"4","name":"ds.0.itemids.0","value":"30011"},
            {"type":"1","name":"ds.0.color.0","value":"A04050"},
            {"type":"4","name":"ds.0.itemids.1","value":"30013"},
            {"type":"1","name":"ds.0.color.1","value":"1D8A50"}
        ]);
    } else {
        singleton["fields"][0]["value"] = json!("30013");
    }
    source["pages"]
        .as_array_mut()
        .expect("source pages")
        .push(json!({
            "dashboard_pageid":"90351","name":"Details","display_period":"0","widgets":[singleton]
        }));
    source
}

fn main_index(pages: &Value) -> usize {
    pages
        .as_array()
        .expect("source pages")
        .iter()
        .position(|page| {
            let widgets = page["widgets"].as_array().expect("source widgets");
            widgets.len() >= 3 && widgets.iter().any(|widget| widget["type"] == "svggraph")
        })
        .expect("page with the main graph composition")
}

pub(super) fn target_pages(source: &Value, edited: &[&str]) -> Value {
    let index = main_index(&source["pages"]);
    let mut pages = source["pages"].clone();
    pages[index]["widgets"] = expected_widgets(&json!({"pages":[pages[index]]}), edited);
    pages
}

pub(super) fn page_items(pages: &Value) -> impl Iterator<Item = &str> {
    pages
        .as_array()
        .expect("pages")
        .iter()
        .flat_map(|page| page["widgets"].as_array().expect("widgets"))
        .flat_map(|widget| widget["fields"].as_array().expect("fields"))
        .filter(|field| field["type"] == "4")
        .map(|field| string(&field["value"]))
}

pub(super) fn synthetic_hosts() -> std::collections::BTreeMap<&'static str, usize> {
    [
        ("30001", 0),
        ("30002", 1),
        ("30003", 2),
        ("30011", 0),
        ("30012", 1),
        ("30013", 2),
        ("30101", 0),
        ("30102", 1),
        ("30103", 2),
    ]
    .into_iter()
    .collect()
}

pub(super) async fn convert_composition(
    app: &App,
    connection: &str,
    source: &Value,
    template: &str,
    item_host: impl Fn(&str) -> usize,
) -> Converted {
    let choices = page_items(&source["pages"])
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|item| (item, SLOTS[item_host(item)]))
        .collect::<Vec<_>>();
    let (catalog, path, input) = prepare_conversion_slots(
        app,
        connection,
        string(&source["dashboardid"]),
        &choices,
        template,
    )
    .await;
    save_conversion(app, catalog, &path, input, main_index(&source["pages"])).await
}

async fn prepare_two_pages(
    app: &App,
    connection: &str,
    source: &Value,
    omitted: Option<usize>,
) -> (Converted, Value, Value) {
    let host = synthetic_hosts();
    let converted =
        convert_composition(app, connection, source, SYNTHETIC_TEMPLATE, |id| host[id]).await;
    let page = edit_first_graph(app, &converted).await;
    let expected = target_pages(source, &TARGET_ITEMS[..3]);
    let items = page_items(&expected).collect::<Vec<_>>();
    let hosts = items.iter().map(|id| HOSTS[host[id]]).collect::<Vec<_>>();
    prepare_publication_except(app, connection, &converted, &page, &hosts, &items, omitted).await;
    (converted, page, expected)
}

#[tokio::test]
async fn copied_graph_pair_two_pages_requires_each_page_confirmation() {
    for (singleton_graph, omitted) in [(false, 0), (false, 9), (true, 0), (true, 10)] {
        let source = source_two_pages(singleton_graph);
        let (app, connection) = mock_pair(source.clone()).await;
        let (converted, page, _) =
            prepare_two_pages(&app, &connection, &source, Some(omitted)).await;
        let result = request(&app, "POST", &format!("{}/portable-publication/plan", converted.draft_path()),
            Some(json!({"connection_id":connection,"revision":page["revision"],"name":TITLE,"create_another":false})),
            StatusCode::CONFLICT).await;
        assert_eq!(result["code"], "portable_lld_binding_missing");
        assert!(result.get("handle").is_none());
        assert_reads_only(&app.methods());
    }
}

#[tokio::test]
async fn copied_graph_pair_two_pages_rechecks_sources_on_each_page_and_sends_once() {
    for singleton_graph in [false, true] {
        let source = source_two_pages(singleton_graph);
        let (mut app, connection) = mock_pair(source.clone()).await;
        let (converted, page, expected) = prepare_two_pages(&app, &connection, &source, None).await;
        for (key, value) in [
            ("memory_missing_item", json!("30103")),
            ("memory_missing_item", json!("30013")),
            ("deny_create", json!(true)),
            ("copied_pair_name_conflict", json!(true)),
        ] {
            let verified = plan(&app, &connection, &converted, &page, TITLE).await;
            assert_eq!(verified["plan"]["contracts"], json!([CONTRACT]));
            set(&app, key, value);
            assert_eq!(
                send(&app, &converted, &verified, TITLE).await["state"],
                "failed_before_send"
            );
            reject_replay(&app, &converted, &verified, TITLE).await;
            assert_reads_only(&app.methods());
            set(&app, key, Value::Null);
        }
        set(&app, "copied_pair_reorder_fields", json!(true));
        let verified = plan(&app, &connection, &converted, &page, TITLE).await;
        reject_unconfirmed(&app, &converted, &verified, TITLE).await;
        assert_reads_only(&app.methods());
        let result = send(&app, &converted, &verified, TITLE).await;
        assert_eq!(result["state"], "verified", "{result}");
        reject_replay(&app, &converted, &verified, TITLE).await;
        assert_one_create(&app);
        {
            let script = app
                .script
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(script.snapshots.front(), Some(&json!([source])));
            compare_pair_pages(&script.list["created"]["pages"], &expected);
        }
        app.reopen().await;
        assert_eq!(
            request(&app, "GET", &converted.editor_path(), None, StatusCode::OK).await,
            page
        );
    }
}

#[tokio::test]
async fn copied_graph_pair_two_pages_rejects_mismatch_and_consumes_plan() {
    for (fault, value) in [
        (
            "copied_pair_readback_patch",
            json!(["/pages/0/name", "Other main"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/1/name", "Other details"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/0/widgets/1/fields/2/value", "115577"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/1/widgets/0/fields/0/value", "30012"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/1/widgets/0/y", "6"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/1/widgets/0/widgetid", "999992"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/1/dashboard_pageid", "999991"]),
        ),
        ("copied_pair_readback_patch", json!(["/userid", "87"])),
        ("copied_pair_readback_patch", json!(["/private", "0"])),
        (
            "copied_pair_readback_patch",
            json!(["/userGroups", [{"usrgrpid":"72","permission":"2"}]]),
        ),
        ("copied_pair_swap_widgets", json!(true)),
        ("copied_pair_swap_pages", json!(true)),
    ] {
        let source = source_two_pages(false);
        let (app, connection) = mock_pair(source.clone()).await;
        let (converted, page, _) = prepare_two_pages(&app, &connection, &source, None).await;
        let verified = plan(&app, &connection, &converted, &page, TITLE).await;
        set(&app, fault, value);
        let result = send(&app, &converted, &verified, TITLE).await;
        assert_eq!(
            result["state"], "failed_after_response",
            "{fault}: {result}"
        );
        assert_eq!(result["evidence"], "read_back_mismatch");
        assert_eq!(result["entry"]["sends"], 1);
        reject_replay(&app, &converted, &verified, TITLE).await;
        assert_one_create(&app);
    }
}

#[tokio::test]
async fn copied_graph_pair_two_pages_rejects_stale_revision_and_shared_access() {
    let source = source_two_pages(false);
    let (app, connection) = mock_pair(source.clone()).await;
    let (converted, page, _) = prepare_two_pages(&app, &connection, &source, None).await;
    assert_stale_draft_and_public_access_fail(&app, &connection, &converted, &page, TITLE).await;
}

pub(super) async fn reverse_draft_pages(app: &App, converted: &Converted, page: &Value) -> Value {
    let path = format!("/api/library/offline-dashboards/{}", converted.id);
    let dashboard = request(app, "GET", &path, None, StatusCode::OK).await;
    let root = &dashboard["bundle"]["project"]["root"];
    let order = root["pages"]
        .as_array()
        .expect("draft pages")
        .iter()
        .rev()
        .map(|page| &page["id"])
        .collect::<Vec<_>>();
    let saved = request(
        app,
        "POST",
        &path,
        Some(json!({"expected_revision":page["revision"],
        "name":root["name"],"page_order":order,"append_page_ids":[]})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        saved["bundle"]["project"]["root"]["pages"][0]["id"],
        *order[0]
    );
    request(app, "GET", &converted.editor_path(), None, StatusCode::OK).await
}

#[tokio::test]
async fn copied_graph_pair_two_pages_invalidates_plan_when_draft_pages_are_reordered() {
    let source = source_two_pages(true);
    let (app, connection) = mock_pair(source.clone()).await;
    let (converted, page, _) = prepare_two_pages(&app, &connection, &source, None).await;
    let verified = plan(&app, &connection, &converted, &page, TITLE).await;
    let reordered = reverse_draft_pages(&app, &converted, &page).await;
    assert_ne!(page["revision"], reordered["revision"]);
    let mut confirmation = confirm(&verified);
    confirmation["name"] = json!(TITLE);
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires isolated Zabbix 8.0.0 two-page dashboard, dedicated Admin token and independent auditor"]
async fn lab_copied_graph_pair_two_pages_http_verified_create() {
    assert_eq!(
        env("ZDS_COPY_GRAPH_ACK"),
        "private-copied-graph-pair-two-pages-create"
    );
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
        serde_json::from_str(&env("ZDS_COPY_GRAPH_ITEM_HOSTS"))
            .expect("lab item to host positions");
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
    if reverse_locally {
        expected.as_array_mut().expect("expected pages").reverse();
    }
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
        lost: AtomicBool::new(false),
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
        "name":"Copied two pages lab","address":address,"auth":{"method":"api_token","store_token":false},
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
    let converted = convert_composition(
        &app,
        connection,
        &source,
        &env("ZDS_COPY_GRAPH_TEMPLATE"),
        |item| item_hosts[item],
    )
    .await;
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
    assert_eq!(connect_lab(&app).await["profile"]["mode"], "read_only");

    let items = page_items(&expected).collect::<Vec<_>>();
    let target_hosts = items
        .iter()
        .map(|id| hosts[item_hosts[*id]])
        .collect::<Vec<_>>();
    prepare_publication(&app, connection, &converted, &page, &target_hosts, &items).await;
    let verified = plan(&app, connection, &converted, &page, &title).await;
    assert_eq!(verified["plan"]["contracts"], json!([CONTRACT]));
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
    assert_eq!(wire.audit(&source_id).await, original);
    server.abort();
}

pub(super) fn assigned_ids(
    dashboard: &Value,
) -> (
    std::collections::BTreeSet<&str>,
    std::collections::BTreeSet<&str>,
) {
    let pages = dashboard["pages"].as_array().expect("audited pages");
    let page_ids = pages
        .iter()
        .map(|page| string(&page["dashboard_pageid"]))
        .collect::<std::collections::BTreeSet<_>>();
    let widgets = pages
        .iter()
        .flat_map(|page| page["widgets"].as_array().expect("audited widgets"))
        .map(|widget| string(&widget["widgetid"]))
        .collect::<Vec<_>>();
    let widget_ids = widgets
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(page_ids.len(), pages.len());
    assert_eq!(widget_ids.len(), widgets.len());
    assert!(
        page_ids
            .iter()
            .chain(&widget_ids)
            .all(|id| zdashstitch_zabbix::is_zabbix_id(id))
    );
    (page_ids, widget_ids)
}
