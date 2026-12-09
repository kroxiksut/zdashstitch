// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

const TITLE: &str = "Verified copied graphs and Item value cards";
const CONTRACT: &str = "create_copied_graph_pair_and_items_8_0_0";

pub(super) fn source_with_cards() -> Value {
    let mut source = source_pair();
    let widgets = source["pages"][0]["widgets"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("widgets"));
    for (position, id, rect) in [
        (0, "30102", [54, 1]),
        (2, "30102", [54, 5]),
        (4, "30011", [54, 9]),
    ] {
        widgets.insert(position, json!({
            "widgetid":(90334 + position).to_string(),"type":"item","name":format!("Card {position}"),
            "x":rect[0].to_string(),"y":rect[1].to_string(),"width":"12","height":"4","view_mode":"0",
            "fields":[{"type":"4","name":"itemid.0","value":id}]
        }));
    }
    source
}

async fn prepare_cards(app: &App, connection: &str, omitted: Option<usize>) -> (Converted, Value) {
    let mut originals = ORIGINAL.to_vec();
    originals.push("30011");
    let converted = convert(app, connection, "90110", &originals, SYNTHETIC_TEMPLATE).await;
    let page = edit_first_graph(app, &converted).await;
    let mut items = TARGET_ITEMS.to_vec();
    let mut hosts = TARGET_HOSTS.to_vec();
    for (index, host, item) in [
        (0, "40002", "30102"),
        (4, "40002", "30102"),
        (8, "40001", "30011"),
    ] {
        items.insert(index, item);
        hosts.insert(index, host);
    }
    prepare_publication_except(app, connection, &converted, &page, &hosts, &items, omitted).await;
    (converted, page)
}

#[tokio::test]
async fn copied_graph_pair_and_items_requires_each_widget_binding_even_when_item_ids_match() {
    // Both shared cards and the second graph use 30102 at distinct addresses.
    for omitted in [0, 1, 4, 6, 8] {
        let (app, connection) = mock_pair(source_with_cards()).await;
        let (converted, page) = prepare_cards(&app, &connection, Some(omitted)).await;
        let rejected = request(
            &app, "POST", &format!("{}/portable-publication/plan", converted.draft_path()),
            Some(json!({"connection_id":connection,"revision":page["revision"],"name":TITLE,"create_another":false})),
            StatusCode::CONFLICT,
        )
        .await;
        assert_eq!(rejected["code"], "portable_lld_binding_missing");
        assert!(rejected.get("handle").is_none());
        assert_reads_only(&app.methods());
    }
}

#[tokio::test]
async fn copied_graph_pair_and_items_rechecks_all_sources_rights_and_conflict_before_send() {
    let source = source_with_cards();
    let (mut app, connection) = mock_pair(source.clone()).await;
    let (converted, page) = prepare_cards(&app, &connection, None).await;
    for (field, value) in [
        ("memory_missing_item", json!("30012")),
        ("memory_missing_item", json!("30103")),
        ("memory_missing_item", json!("30102")),
        ("memory_missing_item", json!("30011")),
        ("deny_create", json!(true)),
        ("copied_pair_name_conflict", json!(true)),
    ] {
        let verified = plan(&app, &connection, &converted, &page, TITLE).await;
        assert_eq!(verified["plan"]["contracts"], json!([CONTRACT]));
        set(&app, field, value);
        assert_eq!(
            send(&app, &converted, &verified, TITLE).await["state"],
            "failed_before_send"
        );
        reject_replay(&app, &converted, &verified, TITLE).await;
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
    {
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
    app.reopen().await;
    assert_eq!(
        request(&app, "GET", &converted.editor_path(), None, StatusCode::OK).await,
        page
    );
}

#[tokio::test]
async fn copied_graph_pair_and_items_detects_mismatch_of_each_widget_and_order() {
    for (fault, value) in [
        (
            "copied_pair_readback_patch",
            json!(["/pages/0/widgets/0/fields/0/value", "30103"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/0/widgets/1/fields/2/value", "115577"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/0/widgets/2/y", "6"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/0/widgets/3/name", "Other graph"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/0/widgets/4/name", "Other card"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/0/widgets/4/widgetid", "999995"]),
        ),
        ("copied_pair_swap_widgets", json!(true)),
    ] {
        let (app, connection) = mock_pair(source_with_cards()).await;
        let (converted, page) = prepare_cards(&app, &connection, None).await;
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
async fn copied_graph_pair_and_items_rejects_stale_draft_and_shared_access() {
    let (app, connection) = mock_pair(source_with_cards()).await;
    let (converted, page) = prepare_cards(&app, &connection, None).await;
    assert_stale_draft_and_public_access_fail(&app, &connection, &converted, &page, TITLE).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires isolated Zabbix 8.0.0 copied graph pair, two to four direct cards and dedicated Admin token"]
async fn lab_copied_graph_pair_and_items_http_verified_create() {
    let count = env("ZDS_COPY_GRAPH_WIDGET_COUNT")
        .parse::<usize>()
        .unwrap_or_else(|_| panic!("lab widget count"));
    assert!((4..=6).contains(&count));
    lab_copied_graphs_http_verified_create(
        "private-copied-graph-pair-and-items-create",
        count,
        CONTRACT,
    )
    .await;
}
