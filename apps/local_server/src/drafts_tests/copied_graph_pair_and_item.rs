// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

const TITLE: &str = "Verified copied graphs and Item value";
const CONTRACT: &str = "create_copied_graph_pair_and_item_8_0_0";

fn source_with_card(card: &str, position: usize) -> Value {
    let mut source = source_pair();
    source["pages"][0]["widgets"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("widgets"))
        .insert(
            position,
            json!({
                "widgetid":"90334","type":"item","name":"Copied Item value",
                "x":"54","y":"1","width":"12","height":"4","view_mode":"0",
                "fields":[{"type":"4","name":"itemid.0","value":card}]
            }),
        );
    source
}

async fn prepare_mixed(
    app: &App,
    connection: &str,
    card: &str,
    position: usize,
    omitted: Option<usize>,
) -> (Converted, Value) {
    let mut originals = ORIGINAL.to_vec();
    if !originals.contains(&card) {
        originals.push(card);
    }
    let converted = convert(app, connection, "90110", &originals, SYNTHETIC_TEMPLATE).await;
    let page = edit_first_graph(app, &converted).await;
    let mut items = TARGET_ITEMS.to_vec();
    let mut hosts = TARGET_HOSTS.to_vec();
    items.insert(position * 3, card);
    hosts.insert(
        position * 3,
        if card == "30102" { "40002" } else { "40001" },
    );
    prepare_publication_except(app, connection, &converted, &page, &hosts, &items, omitted).await;
    (converted, page)
}

#[tokio::test]
async fn copied_graph_pair_and_item_requires_separate_confirmed_sources() {
    // The card and second graph refer to the same API item. Each address still
    // needs confirmation, so proving one cannot fill in the omitted binding.
    for omitted in [0, 5] {
        let (app, connection) = mock_pair(source_with_card("30102", 0)).await;
        let (converted, page) = prepare_mixed(&app, &connection, "30102", 0, Some(omitted)).await;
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
async fn copied_graph_pair_and_item_rechecks_sources_rights_and_conflict_before_send() {
    let source = source_with_card("30011", 1);
    let (mut app, connection) = mock_pair(source.clone()).await;
    let (converted, page) = prepare_mixed(&app, &connection, "30011", 1, None).await;
    let (converted, page) = (&converted, &page);
    for (field, value) in [
        ("memory_missing_item", json!("30011")),
        ("memory_missing_item", json!("30103")),
        ("deny_create", json!(true)),
        ("copied_pair_name_conflict", json!(true)),
    ] {
        let verified = plan(&app, &connection, converted, page, TITLE).await;
        assert_eq!(verified["plan"]["contracts"], json!([CONTRACT]));
        set(&app, field, value);
        assert_eq!(
            send(&app, converted, &verified, TITLE).await["state"],
            "failed_before_send"
        );
        assert_reads_only(&app.methods());
        set(&app, field, Value::Null);
    }

    // Field serialization can differ while its typed names and values agree.
    set(&app, "copied_pair_reorder_fields", json!(true));
    let verified = plan(&app, &connection, converted, page, TITLE).await;
    reject_unconfirmed(&app, converted, &verified, TITLE).await;
    let result = send(&app, converted, &verified, TITLE).await;
    assert_eq!(result["state"], "verified", "{result}");
    reject_replay(&app, converted, &verified, TITLE).await;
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
        *page
    );
}

#[tokio::test]
async fn copied_graph_pair_and_item_rejects_mismatch_of_each_widget_and_order() {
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
            json!(["/pages/0/widgets/2/fields/0/value", "30101"]),
        ),
        (
            "copied_pair_readback_patch",
            json!(["/pages/0/widgets/2/widgetid", "999995"]),
        ),
        ("copied_pair_swap_widgets", json!(true)),
    ] {
        let (app, connection) = mock_pair(source_with_card("30102", 2)).await;
        let (converted, page) = prepare_mixed(&app, &connection, "30102", 2, None).await;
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
async fn copied_graph_pair_and_item_rejects_stale_draft_and_shared_access() {
    let (app, connection) = mock_pair(source_with_card("30011", 0)).await;
    let (converted, page) = prepare_mixed(&app, &connection, "30011", 0, None).await;
    assert_stale_draft_and_public_access_fail(&app, &connection, &converted, &page, TITLE).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated Zabbix 8.0.0 copied graph pair, direct card and dedicated Admin token"]
async fn lab_copied_graph_pair_and_item_http_verified_create() {
    lab_copied_graphs_http_verified_create(
        "private-copied-graph-pair-and-item-create",
        3,
        CONTRACT,
    )
    .await;
}
