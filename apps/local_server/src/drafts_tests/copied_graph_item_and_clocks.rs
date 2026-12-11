// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use super::copied_graph_pair_three_pages::{
    lab_copied_composition_http, lab_copied_composition_http_verified_create,
};
use super::copied_graph_pair_two_pages::{
    convert_composition, page_items, reverse_draft_pages, synthetic_hosts, target_pages,
};
use super::*;

const CONTRACT: &str = "create_copied_graph_item_and_clocks_8_0_0";
const TITLE: &str = "Verified copied dashboard with clocks";
const HOSTS: [&str; 3] = ["40001", "40002", "40003"];

fn source() -> Value {
    let mut source = synthetic_source(None, false);
    let clock = |id, x, fields| {
        json!({
            "type":"clock","name":"Clock","widgetid":id,"x":x,"y":"1",
            "width":"10","height":"3","view_mode":"0","fields":fields
        })
    };
    source["pages"][0]["widgets"]
        .as_array_mut()
        .expect("main widgets")
        .extend([
            clock("90334", "23", json!([])),
            json!({"type":"item","name":"Free memory","widgetid":"90335",
            "x":"35","y":"1","width":"12","height":"3","view_mode":"0",
            "fields":[{"name":"itemid.0","type":"4","value":"30011"}]}),
        ]);
    source["pages"].as_array_mut().expect("pages").push(json!({
        "dashboard_pageid":"90351","name":"Time","display_period":"0",
        "widgets":[clock("90352", "0", json!([{"type":"0","name":"clock_type","value":"1"}]))]
    }));
    source
}

async fn prepare(
    app: &App,
    connection: &str,
    source: &Value,
    omitted: Option<usize>,
) -> (Converted, Value, Value) {
    let lookup = synthetic_hosts();
    let converted =
        convert_composition(app, connection, source, SYNTHETIC_TEMPLATE, |id| lookup[id]).await;
    let page = edit_first_graph(app, &converted).await;
    let expected = target_pages(source, &TARGET_ITEMS[..3]);
    let items = page_items(&expected).collect::<Vec<_>>();
    let hosts = items.iter().map(|id| HOSTS[lookup[id]]).collect::<Vec<_>>();
    prepare_publication_except(app, connection, &converted, &page, &hosts, &items, omitted).await;
    (converted, page, expected)
}

async fn plan_response(
    app: &App,
    connection: &str,
    converted: &Converted,
    page: &Value,
) -> (StatusCode, Value) {
    app.call("POST", &format!("{}/portable-publication/plan", converted.draft_path()),
        Some(json!({"connection_id":connection,"revision":page["revision"],"name":TITLE,"create_another":false}))).await
}

#[tokio::test]
async fn copied_clocks_create_locates_unverified_widget_and_missing_source() {
    let source = source();
    let mut invalid = source.clone();
    invalid["pages"][1]["widgets"][0]["fields"][0]["value"] = json!("2");
    let (app, connection) = mock_pair(invalid.clone()).await;
    let (converted, page, _) = prepare(&app, &connection, &invalid, None).await;
    let (status, blocked) = plan_response(&app, &connection, &converted, &page).await;
    assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
    assert_eq!(blocked["code"], "portable_copied_widget_unverified");
    assert_eq!(blocked["params"]["page_number"], "2");
    assert_eq!(blocked["params"]["widget_number"], "1");
    assert_eq!(blocked["params"]["reason"], "clock");
    assert!(blocked.get("handle").is_none());
    assert_reads_only(&app.methods());

    let (app, connection) = mock_pair(source.clone()).await;
    let (converted, page, _) = prepare(&app, &connection, &source, Some(3)).await;
    let (status, blocked) = plan_response(&app, &connection, &converted, &page).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(blocked["code"], "portable_lld_binding_missing");
    assert_eq!(blocked["params"]["page_number"], "1");
    assert_eq!(blocked["params"]["widget_number"], "3");
    assert_reads_only(&app.methods());
}

#[tokio::test]
async fn copied_clocks_create_rechecks_and_recovers_without_resending() {
    let source = source();
    let (mut app, connection) = mock_pair(source.clone()).await;
    let (converted, mut page, mut expected) = prepare(&app, &connection, &source, None).await;
    let access = request(&app, "POST", &format!("{}/portable-publication/plan", converted.draft_path()),
        Some(json!({"connection_id":connection,"revision":page["revision"],"name":TITLE,"create_another":false,
            "access":{"private":false}})), StatusCode::CONFLICT).await;
    assert_eq!(access["code"], "write_contract_unverified");
    for (condition, value) in [
        ("memory_missing_item", json!("30012")),
        ("memory_missing_item", json!("30011")),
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
    reject_unconfirmed(&app, &converted, &verified, TITLE).await;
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

    app.reopen().await;
    request(
        &app,
        "POST",
        &format!("/api/connections/{connection}/connect"),
        Some(json!({"secret":TOKEN})),
        StatusCode::OK,
    )
    .await;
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
async fn copied_clocks_create_rejects_mismatched_independent_reads() {
    for (key, value) in [
        ("copied_pair_swap_pages", json!(true)),
        ("copied_pair_swap_widgets", json!(true)),
        (
            "copied_pair_readback_patch",
            json!(["/pages/1/widgets/0/fields", []]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/1/widgets/0/fields/0/type", "1"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/1/widgets/0/fields/0/name", "unknown"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/1/widgets/0/fields/0/value", "0"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/1/widgets/0/fields", [
                {"type":"0","name":"clock_type","value":"1"},
                {"type":"0","name":"clock_type","value":"1"}
            ]]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/1/widgets/0/y", "6"]),
        ),
        ("copied_pair_readback_patch", json!(["/userid", "87"])),
        ("copied_pair_readback_patch", json!(["/private", "0"])),
    ] {
        let source = source();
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
#[ignore = "requires isolated Zabbix 8.0.0 source with clocks, dedicated Admin token and independent auditor"]
async fn lab_copied_clocks_http_verified_create() {
    lab_copied_composition_http_verified_create(
        "private-copied-graph-item-and-clocks-create",
        CONTRACT,
    )
    .await;
}

pub(super) async fn rename_local(app: &App, converted: &Converted, name: &str) -> Value {
    let path = format!("/api/library/offline-dashboards/{}", converted.id);
    let draft = request(app, "GET", &path, None, StatusCode::OK).await;
    let root = &draft["bundle"]["project"]["root"];
    let order = root["pages"]
        .as_array()
        .expect("pages")
        .iter()
        .map(|page| &page["id"])
        .collect::<Vec<_>>();
    request(
        app,
        "POST",
        &path,
        Some(json!({
            "expected_revision":draft["revision"],"name":name,
            "page_order":order,"append_page_ids":[]
        })),
        StatusCode::OK,
    )
    .await
}

async fn prepare_update<'a>(
    app: &App,
    connection: &str,
    converted: &Converted,
    items: &[&str],
    host_for: impl Fn(&str) -> &'a str,
) -> Value {
    let path = converted.editor_path();
    let before = request(app, "GET", &path, None, StatusCode::OK).await;
    let lease = request(
        app,
        "POST",
        &format!("{path}/edit-session"),
        Some(json!({"take_over":true})),
        StatusCode::OK,
    )
    .await;
    let rows = datasets(&before)[0]["rows"].as_array().expect("graph rows");
    assert_eq!(rows.len(), 3);
    let after = save_dataset(
        app,
        &path,
        string(&lease["token"]),
        &before,
        0,
        &json!(&rows[..2]),
    )
    .await;
    let [first, second, _, card] = items else {
        panic!("three graph items and a card");
    };
    let items = [*first, *second, *card];
    let hosts = items.map(host_for);
    prepare_publication(app, connection, converted, &after, &hosts, &items).await;
    let deployments = request(
        app,
        "GET",
        &format!("{}/deployments", converted.draft_path()),
        None,
        StatusCode::OK,
    )
    .await;
    json!({
        "connection_id":connection,
        "revision":after["revision"],
        "intent":{"kind":"update_created","deployment_id":deployments["deployments"][0]["deployment_id"]}
    })
}

async fn update_plan(app: &App, converted: &Converted, input: &Value) -> Value {
    let plan = request(
        app,
        "POST",
        &format!(
            "{}/portable-publication/update-plan",
            converted.draft_path()
        ),
        Some(input.clone()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(plan["plan"]["api_method"], "dashboard.update");
    assert_eq!(plan["plan"]["write_requests"], 1);
    for field in ["ds.0.itemids.2", "ds.0.color.2"] {
        assert!(
            plan["plan"]["changes"]
                .as_array()
                .expect("changes")
                .iter()
                .any(|change| change["name"] == field
                    && change["before"].is_string()
                    && change["after"] == "")
        );
    }
    plan
}

async fn send_update(app: &App, converted: &Converted, plan: &Value) -> Value {
    request(
        app,
        "POST",
        &format!("{}/publication/confirm", converted.draft_path()),
        Some(confirm(plan)),
        StatusCode::OK,
    )
    .await
}

fn shortened_graph(mut baseline: Value) -> Value {
    let graph = baseline["pages"][0]["widgets"]
        .as_array_mut()
        .expect("main page")
        .iter_mut()
        .find(|widget| widget["type"] == "svggraph")
        .expect("stored graph");
    let fields = graph["fields"].as_array_mut().expect("stored fields");
    assert_eq!(fields.len(), 7);
    fields.retain(|field| !matches!(string(&field["name"]), "ds.0.itemids.2" | "ds.0.color.2"));
    zdashstitch_zabbix::canonical_document(&baseline)
}

#[tokio::test]
async fn copied_clocks_linked_update_preserves_card_and_clocks() {
    let source = source();
    let (app, connection) = mock_pair(source.clone()).await;
    let lookup = synthetic_hosts();
    let converted = convert_composition(&app, &connection, &source, SYNTHETIC_TEMPLATE, |id| {
        lookup[id]
    })
    .await;
    rename_local(&app, &converted, TITLE).await;
    let page = edit_first_graph(&app, &converted).await;
    let expected = target_pages(&source, &TARGET_ITEMS[..3]);
    let items = page_items(&expected).collect::<Vec<_>>();
    let hosts = items.iter().map(|id| HOSTS[lookup[id]]).collect::<Vec<_>>();
    prepare_publication(&app, &connection, &converted, &page, &hosts, &items).await;
    let create = plan(&app, &connection, &converted, &page, TITLE).await;
    let created = send(&app, &converted, &create, TITLE).await;
    assert_eq!(created["state"], "verified");
    let audit = || app.script.lock().expect("fixture").list["created"].clone();
    let baseline = audit();
    assert_ne!(baseline["name"], source["name"]);
    assert_eq!(baseline["name"], TITLE);
    assert_eq!(baseline["pages"][0]["widgets"][1]["type"], "clock");
    assert_eq!(baseline["pages"][0]["widgets"][2]["type"], "item");
    assert_eq!(
        baseline["pages"][1]["widgets"][0]["fields"][0]["value"],
        "1"
    );
    let mut input = prepare_update(&app, &connection, &converted, &items, |id| {
        HOSTS[lookup[id]]
    })
    .await;
    set(&app, "copied_clocks_linked_update", json!(true));

    let retained = [items[0], items[1], items[3]];
    let hosts = retained.map(|id| HOSTS[lookup[id]]);
    let renamed = rename_local(&app, &converted, "Attempted dashboard rename").await;
    prepare_publication(&app, &connection, &converted, &renamed, &hosts, &retained).await;
    input["revision"] = renamed["revision"].clone();
    let (status, refused) = app
        .call(
            "POST",
            &format!(
                "{}/portable-publication/update-plan",
                converted.draft_path()
            ),
            Some(input.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(refused.get("handle").is_none());
    assert_eq!(audit(), baseline);
    assert_one_create(&app);
    let restored = rename_local(&app, &converted, TITLE).await;
    prepare_publication(&app, &connection, &converted, &restored, &hosts, &retained).await;
    input["revision"] = restored["revision"].clone();

    let verified = update_plan(&app, &converted, &input).await;
    set(
        &app,
        "copied_pair_readback_patch",
        json!(["/pages/1/widgets/0/fields", []]),
    );
    let conflict = send_update(&app, &converted, &verified).await;
    assert_eq!(conflict["state"], "conflict", "{conflict}");
    assert_eq!(conflict["entry"]["sends"], 0);
    set(&app, "copied_pair_readback_patch", Value::Null);

    let verified = update_plan(&app, &converted, &input).await;
    set(&app, "memory_missing_item", json!(items[2]));
    let refused = send_update(&app, &converted, &verified).await;
    assert_eq!(refused["state"], "failed_before_send", "{refused}");
    assert_eq!(refused["entry"]["sends"], 0);
    set(&app, "memory_missing_item", Value::Null);
    assert_eq!(audit(), baseline);
    assert_one_create(&app);

    let updated = send_update(
        &app,
        &converted,
        &update_plan(&app, &converted, &input).await,
    )
    .await;
    assert_eq!(updated["state"], "verified", "{updated}");
    assert_eq!(updated["entry"]["sends"], 1);
    assert!(updated["record_error"].is_null(), "{updated}");
    let deployments = request(
        &app,
        "GET",
        &format!("{}/deployments", converted.draft_path()),
        None,
        StatusCode::OK,
    )
    .await;
    let [link] = deployments["deployments"]
        .as_array()
        .expect("deployment list")
        .as_slice()
    else {
        panic!("one linked deployment");
    };
    assert_eq!(link["deployment_id"], input["intent"]["deployment_id"]);
    assert_eq!(link["last_operation_id"], updated["operation_id"]);
    assert_eq!(link["source_revision"], input["revision"]);
    assert_eq!(
        zdashstitch_zabbix::canonical_document(&audit()),
        shortened_graph(baseline)
    );

    assert_eq!(audit()["name"], TITLE);
    assert_eq!(
        app.methods()
            .iter()
            .filter(|method| *method == "dashboard.update")
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires isolated Zabbix 8.0.0 source with clocks, dedicated Admin token and independent auditor"]
async fn lab_copied_clocks_http_verified_linked_update() {
    lab_copied_composition_http(
        "private-copied-graph-item-and-clocks-update",
        CONTRACT,
        true,
    )
    .await;
}

pub(super) async fn lab_update<'a>(
    app: &App,
    connection: &str,
    converted: &Converted,
    wire: &Wire,
    baseline: &Value,
    items: &[&str],
    host_for: impl Fn(&str) -> &'a str,
) {
    let input = prepare_update(app, connection, converted, items, host_for).await;
    let dashboard_id = string(&baseline["dashboardid"]);
    let expected = shortened_graph(baseline.clone());
    let mut pages = baseline["pages"]
        .as_array()
        .expect("pages")
        .iter()
        .map(|page| json!({"dashboard_pageid":page["dashboard_pageid"]}))
        .collect::<Vec<_>>();
    let mut widgets = baseline["pages"][0]["widgets"]
        .as_array()
        .expect("widgets")
        .iter()
        .map(|widget| json!({"widgetid":widget["widgetid"]}))
        .collect::<Vec<_>>();
    let graph = expected["pages"][0]["widgets"]
        .as_array()
        .expect("expected widgets")
        .iter()
        .find(|widget| widget["type"] == "svggraph")
        .expect("expected graph");
    let patch = widgets
        .iter_mut()
        .find(|widget| widget["widgetid"] == graph["widgetid"])
        .expect("matching ID");
    patch["fields"] = graph["fields"].clone();
    pages[0]["widgets"] = json!(widgets);
    *wire.update_pages.lock().expect("expected update") = Some(json!(pages));
    let verified = update_plan(app, converted, &input).await;

    let clock_id = &baseline["pages"][1]["widgets"][0]["widgetid"];
    let change_clock = async |name: &Value| {
        let response: Value = wire
            .client
            .post(wire.upstream.clone())
            .bearer_auth(env("ZDS_COPY_GRAPH_TOKEN"))
            .json(
                &json!({"jsonrpc":"2.0","id":1,"method":"dashboard.update","params":{
                    "dashboardid":dashboard_id,"pages":[
                        {"dashboard_pageid":baseline["pages"][0]["dashboard_pageid"]},
                        {"dashboard_pageid":baseline["pages"][1]["dashboard_pageid"],
                            "widgets":[{"widgetid":clock_id,"name":name}]}
                    ]
                }}),
            )
            .send()
            .await
            .expect("clock drift transport")
            .json()
            .await
            .expect("clock drift RPC");
        assert_eq!(response["result"]["dashboardids"][0], dashboard_id);
    };
    let changed_name = json!("Lab clock edited independently");
    change_clock(&changed_name).await;
    let observed_drift = wire.audit(dashboard_id).await;
    let conflict = send_update(app, converted, &verified).await;
    change_clock(&baseline["pages"][1]["widgets"][0]["name"]).await;
    assert_eq!(
        observed_drift["pages"][1]["widgets"][0]["name"],
        changed_name
    );
    assert_eq!(conflict["state"], "conflict", "{conflict}");
    assert_eq!(conflict["entry"]["sends"], 0);
    assert_eq!(wire.updates.load(SeqCst), 0);

    let verified = update_plan(app, converted, &input).await;
    let removed_item = &items[2];
    assert_eq!(env("ZDS_COPY_GRAPH_DRIFT_ITEM"), *removed_item);
    let set_obsolete_item_status = async |status| {
        let response: Value = wire
            .client
            .post(wire.upstream.clone())
            .bearer_auth(env("ZDS_COPY_GRAPH_FIXTURE_ADMIN"))
            .json(
                &json!({"jsonrpc":"2.0","id":1,"method":"item.update","params":{
                    "itemid":removed_item,"status":status
                }}),
            )
            .send()
            .await
            .expect("item drift transport")
            .json()
            .await
            .expect("item drift RPC");
        assert_eq!(response["result"]["itemids"][0], *removed_item);
    };
    set_obsolete_item_status(1).await;
    let refused = send_update(app, converted, &verified).await;
    set_obsolete_item_status(0).await;
    assert_eq!(refused["state"], "failed_before_send", "{refused}");
    assert_eq!(refused["entry"]["sends"], 0);
    assert_eq!(wire.updates.load(SeqCst), 0);

    let updated = send_update(app, converted, &update_plan(app, converted, &input).await).await;
    assert_eq!(updated["state"], "verified", "{updated}");
    assert_eq!(updated["entry"]["sends"], 1);
    assert_eq!(wire.updates.load(SeqCst), 1);
    assert_eq!(
        zdashstitch_zabbix::canonical_document(&wire.audit(dashboard_id).await),
        expected
    );
}
