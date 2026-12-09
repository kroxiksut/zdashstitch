// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use super::copied_graph_pair_three_pages::lab_copied_composition_http_verified_create;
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
