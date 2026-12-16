// SPDX-License-Identifier: MIT OR Apache-2.0

use super::added_card::{Placement, insert_card, insert_graph};
use super::*;
use zdashstitch_zabbix::{Authentication, ZabbixClient, ZabbixEndpoint};

#[path = "portable_fixed.rs"]
#[allow(clippy::expect_used)]
mod portable_fixed;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 Global view fixture and isolated Admin and Super Admin"]
async fn lab_z80_fixed_graph_admin_keeps_visible_rows_and_recovers_without_resend() {
    fixed_graph_copy(false, false, false, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 fixed Graph fixture and isolated Admin and Super Admin"]
async fn lab_z80_fixed_graph_with_added_graph() {
    fixed_graph_copy(true, false, false, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 fixed Graph fixture and isolated Admin and Super Admin"]
async fn lab_z80_fixed_graph_with_added_item() {
    fixed_graph_copy(false, true, false, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 fixed Graph fixture and isolated Admin and Super Admin"]
async fn lab_z80_fixed_graph_with_added_graph_and_item() {
    fixed_graph_copy(true, true, false, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 fixed Graph fixture and isolated Admin and Super Admin"]
async fn lab_z80_fixed_graph_replaces_host_with_both_added_widgets() {
    fixed_graph_copy(true, true, true, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 fixed Graph fixture and isolated Admin and Super Admin"]
async fn lab_z80_fixed_graph_replaces_top_hosts_with_both_added_widgets() {
    fixed_graph_copy(true, true, true, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 synthetic dependent fixture"]
async fn lab_z80_fixed_graph_replaces_dependent_top_hosts() {
    require_dependent_fixture();
    fixed_graph_copy(true, true, true, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 synthetic dependent fixture for explicit retention"]
async fn lab_z80_fixed_graph_keeps_dependent_top_hosts() {
    require_dependent_fixture();
    fixed_graph_copy(true, true, true, false).await;
}

fn require_dependent_fixture() {
    let fixture: Value = serde_json::from_str(&env("ZDS_CLONE_FIXTURE"))
        .unwrap_or_else(|_| panic!("missing synthetic dependent fixture"));
    assert_eq!(fixture["dependent_top"], true);
}

async fn fixed_graph_copy(add_graph: bool, add_item: bool, replace: bool, replace_top: bool) {
    let (mut app, lab, proxy_task, connection, fixture) = connect_lab(FixtureKind::Composite).await;
    assert_eq!(fixture["mode"], "global-view");
    assert_eq!(fixture["fixed_graph"], true);
    let profile = format!("/api/connections/{connection}");
    let observer = ZabbixClient::new(
        ZabbixEndpoint::parse(lab.upstream.as_str()).unwrap_or_else(|_| panic!("lab endpoint")),
    )
    .unwrap_or_else(|_| panic!("lab client"))
    .authenticate(Authentication::UsernamePassword {
        username: env("ZDS_FIXED_OBSERVER_USER"),
        password: env("ZDS_FIXED_OBSERVER_PASSWORD").into(),
    })
    .await
    .unwrap_or_else(|_| panic!("independent Super Admin login"));
    assert_eq!(observer.capabilities().version.to_string(), "8.0.0");
    let before = observer
        .dashboard_snapshot(&connection, &lab.source)
        .await
        .unwrap_or_else(|_| panic!("independent source"))
        .unwrap_or_else(|| panic!("missing source"));
    let (status, imported) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/{}/import", lab.source),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "import: {}", imported["code"]);
    let id = imported["local_id"]
        .as_str()
        .unwrap_or_else(|| panic!("workcopy ID"));
    let fixed = format!("/api/server/{connection}/drafts/{id}/fixed-graph");
    let publication = format!("/api/drafts/{id}/publication");
    let source = format!("{publication}/copy-source");
    let plan = format!("{publication}/plan");
    let confirm = format!("{publication}/confirm");
    let draft = format!("/api/drafts/{id}");
    let blueprint = format!("{draft}/reusable-blueprint");
    let replace_host = format!("{draft}/replace-host");
    let page = &before.raw_api_document()["pages"][0]["dashboard_pageid"];
    let suffix = match (add_graph, add_item, replace) {
        (_, _, true) if replace_top && fixture["dependent_top"] == true => {
            " with dependent Top hosts replacement"
        }
        (_, _, true) if replace_top => " with Top hosts replacement",
        (_, _, true) => " with host replacement",
        (true, true, false) => " with Graph and Item value",
        (true, false, false) => " with Graph",
        (false, true, false) => " with Item value",
        (false, false, false) => "",
    };
    let target = format!("{} HTTP fixed{suffix}", lab.title);
    let enable = async |app: &App| {
        let (status, result) = app
            .call(
                "POST",
                &format!("{profile}/enable-writes"),
                Some(json!({"confirmed":true})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "enable writes: {}", result["code"]);
    };
    let request = async |app: &App| {
        let (status, mut request) = app.call("GET", &source, None).await;
        assert_eq!(status, StatusCode::OK, "copy source: {}", request["code"]);
        request["action"] = json!("save_as_copy");
        request["name"] = json!(target);
        request["restore_source_access"] = json!(false);
        request
    };
    let confirmation = |held: &Value| json!({"handle":held["handle"], "plan_id":held["plan"]["plan_id"], "name":target, "confirmed":true});
    enable(&app).await;
    let (status, _) = app.call("POST", &plan, Some(request(&app).await)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);

    let calculate = async |app: &App| {
        let (status, preview) = app
            .call(
                "POST",
                &format!("{replace_host}/calculate"),
                Some(json!({
                    "source_hostid":fixture["old_host"], "target_hostid":fixture["new_host"],
                    "scope":{"kind":"dashboard"}
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "calculate: {}", preview["code"]);
        preview
    };
    let confirm_kept = async |app: &App, preview: &Value| {
        let (status, preview) = app
            .call(
                "POST",
                &format!("{replace_host}/confirm-kept"),
                Some(json!({"digest":preview["kept_on_source"]["digest"]})),
            )
            .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "confirm retained Top hosts: {}",
            preview["code"]
        );
        preview
    };
    let keep_top_hosts = async |app: &App, preview: &Value| {
        let row = preview["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["widget_type"] == "tophosts")
            .unwrap_or_else(|| panic!("Top hosts row"));
        let preview = if row["state"] == "kept_on_source" {
            preview.clone()
        } else {
            let (status, kept) = app
                .call(
                    "POST",
                    &format!("{replace_host}/decide"),
                    Some(json!({
                        "key":row["key"],"decision":{"kind":"keep_on_source"}
                    })),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "keep Top hosts: {}", kept["code"]);
            kept
        };
        assert!(
            preview["kept_on_source"]["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|entry| entry["widget_type"] == "tophosts")
        );
        preview
    };
    if replace {
        let base = calculate(&app).await;
        assert_eq!(base["changes"].as_array().map(Vec::len), Some(1));
        assert_eq!(base["diff"]["summary"]["fields"]["changed"], 1);
    }

    let mut added = Vec::new();
    if add_item && !add_graph {
        added.push(insert_card(&app, &blueprint, page, &fixture, false, true).await);
    }
    let (status, review) = app.call("GET", &fixed, None).await;
    assert_eq!(status, StatusCode::OK, "visible review: {}", review["code"]);
    let rows = review["review"]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("visible rows"));
    assert_eq!(
        rows.iter()
            .map(|row| row["item_id"].clone())
            .collect::<Vec<_>>(),
        fixture["visible"].as_array().cloned().unwrap_or_default()
    );
    assert_eq!(
        rows.iter()
            .map(|row| row["host_id"].as_str())
            .collect::<BTreeSet<_>>()
            .len(),
        2
    );
    assert_eq!(
        rows.iter()
            .take(3)
            .map(|row| row["units"].clone())
            .collect::<Vec<_>>(),
        [json!("%"), json!("B"), json!("s")]
    );
    let selection = |item_ids| {
        json!({"revision":review["revision"], "selection":{
            "fingerprint":review["review"]["fingerprint"], "item_ids":item_ids
        }})
    };
    let (status, refused) = app
        .call("POST", &fixed, Some(selection(json!([fixture["hidden"]]))))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refused["code"], "fixed_graph_selection_changed");
    let (status, _) = app
        .call(
            "POST",
            &fixed,
            Some(json!({"revision": review["revision"]})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    lab.changed_evidence.store(10, Ordering::SeqCst);
    let (status, incomplete) = app.call("GET", &fixed, None).await;
    lab.changed_evidence.store(0, Ordering::SeqCst);
    assert_eq!(status, StatusCode::OK);
    assert!(incomplete["review"].is_null());
    let chosen = json!([rows[1]["item_id"], rows[0]["item_id"]]);
    let (status, saved) = app
        .call("POST", &fixed, Some(selection(chosen.clone())))
        .await;
    assert_eq!(status, StatusCode::OK, "save selection: {}", saved["code"]);
    assert_eq!(saved["saved_count"], 2);
    if add_graph {
        added.push(
            insert_graph(
                &app,
                &blueprint,
                page,
                &fixture,
                Placement {
                    overlap: (0, 0),
                    target: (0, 11),
                    width: 24,
                },
            )
            .await,
        );
    }
    if add_item && add_graph {
        added.push(insert_card(&app, &blueprint, page, &fixture, true, true).await);
    }
    let (status, composed) = app.call("GET", &fixed, None).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "composed review: {}",
        composed["code"]
    );
    assert_eq!(composed["selected_item_ids"], chosen);
    if replace && !replace_top {
        let (status, stale) = app.call("GET", &replace_host, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(stale["changes"], json!([]));
        assert_eq!(app.call("GET", &source, None).await.0, StatusCode::CONFLICT);
        lab.changed_evidence.store(52, Ordering::SeqCst);
        let ambiguous = calculate(&app).await;
        let row = ambiguous["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["match"] == "ambiguous")
            .unwrap_or_else(|| panic!("ambiguous row"));
        assert!(row["target"].is_null());
        assert_eq!(ambiguous["changes"].as_array().map(Vec::len), Some(3));
        confirm_kept(&app, &keep_top_hosts(&app, &ambiguous).await).await;
        assert_eq!(
            app.call("POST", &plan, Some(request(&app).await)).await.0,
            StatusCode::CONFLICT
        );
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        let (status, explicit) = app.call("POST", &format!("{replace_host}/decide"), Some(json!({
            "key":row["key"],"decision":{"kind":"choose_candidate","itemid":fixture["replacement_rows"][0]["new"]}
        }))).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "explicit candidate choice: {}",
            explicit["code"]
        );
        assert_eq!(explicit["changes"].as_array().map(Vec::len), Some(4));
        let decision_seq = explicit["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["key"] == row["key"])
            .and_then(|item| item["decision_seq"].as_u64())
            .unwrap_or_else(|| panic!("decision sequence"));
        let (status, _) = app
            .call(
                "POST",
                &fixed,
                Some(json!({"revision":explicit["revision"],"selection":{
                    "fingerprint":review["review"]["fingerprint"],
                    "item_ids":[rows[0]["item_id"],rows[1]["item_id"]]
                }})),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(app.call("GET", &source, None).await.0, StatusCode::CONFLICT);
        assert_eq!(
            app.call("GET", &replace_host, None).await.1["changes"],
            json!([])
        );
        let (status, reordered) = app.call("GET", &fixed, None).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = app
            .call(
                "POST",
                &fixed,
                Some(json!({
                    "revision":reordered["revision"],"selection":{
                        "fingerprint":review["review"]["fingerprint"],"item_ids":chosen
                    }
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(app.call("GET", &source, None).await.0, StatusCode::CONFLICT);
        let rechecked = calculate(&app).await;
        assert_eq!(rechecked["changes"].as_array().map(Vec::len), Some(3));
        assert_eq!(rechecked["kept_on_source"]["confirmed"], false);
        let (_, history) = app
            .call("GET", &format!("{replace_host}/history"), None)
            .await;
        let reported = history["operations"]
            .as_array()
            .unwrap_or_else(|| panic!("operation history"));
        assert!(
            reported
                .iter()
                .all(|op| op["seq"] != decision_seq || op["op"] != "replace_host_decision")
        );
        lab.changed_evidence.store(0, Ordering::SeqCst);
        let recalculated = keep_top_hosts(&app, &calculate(&app).await).await;
        assert!(
            recalculated["kept_on_source"]["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|entry| entry["widget_type"] == "tophosts")
        );
        assert_eq!(
            recalculated["changes"].as_array().map(Vec::len),
            Some(4),
            "{:?}",
            recalculated["report"]
        );
        assert_eq!(
            app.call("POST", &plan, Some(request(&app).await)).await.0,
            StatusCode::CONFLICT
        );
        let checked = confirm_kept(&app, &recalculated).await;
        let seq = checked["operation"]["seq"].as_u64().unwrap_or_default();
        let held = composite_plan(&app, &plan, &request(&app).await).await;
        let (status, _) = app
            .call(
                "POST",
                &format!("{replace_host}/operations/{seq}/remove"),
                Some(json!({})),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_added_widgets(&app, &draft, &added).await;
        assert_eq!(
            app.call("GET", &fixed, None).await.1["selected_item_ids"],
            chosen
        );
        let (status, invalidated) = app.call("POST", &confirm, Some(confirmation(&held))).await;
        assert!(status.is_client_error() || invalidated["state"] == "failed_before_send");
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        confirm_kept(&app, &keep_top_hosts(&app, &calculate(&app).await).await).await;
    }
    if replace_top {
        let target_column = &fixture["top_column_target"];
        change(&lab, "item.update", json!({
            "itemid":target_column,
            "preprocessing":[{"type":1,"params":"2","error_handler":0,"error_handler_params":""}]
        })).await;
        let unsupported = calculate(&app).await;
        change(
            &lab,
            "item.update",
            json!({"itemid":target_column,"preprocessing":[]}),
        )
        .await;
        assert!(
            unsupported["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|row| row["widget_type"] == "tophosts"
                    && row["target"].is_null()
                    && row["reasons"] == json!(["top_hosts_columns_unsupported"]))
        );
        assert_eq!(
            app.call("POST", &plan, Some(request(&app).await)).await.0,
            StatusCode::CONFLICT
        );
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        let reviewed = calculate(&app).await;
        assert_top_hosts_proposed(&reviewed, &fixture);
        let kept = keep_top_hosts(&app, &reviewed).await;
        assert_eq!(kept["changes"].as_array().map(Vec::len), Some(4));
        assert_eq!(
            app.call("POST", &plan, Some(request(&app).await)).await.0,
            StatusCode::CONFLICT
        );
        let kept = confirm_kept(&app, &kept).await;
        composite_plan(&app, &plan, &request(&app).await).await;
        let seq = kept["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["widget_type"] == "tophosts")
            .and_then(|row| row["decision_seq"].as_u64())
            .unwrap_or_else(|| panic!("Top hosts keep decision"));
        assert_eq!(
            app.call(
                "POST",
                &format!("{replace_host}/operations/{seq}/remove"),
                Some(json!({}))
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_top_hosts_proposed(&app.call("GET", &replace_host, None).await.1, &fixture);
    }
    let (status, composed) = app.call("GET", &fixed, None).await;
    assert_eq!(status, StatusCode::OK);
    let fixed_request = request(&app).await;
    let before_restore = composite_plan(&app, &plan, &fixed_request).await;
    assert_eq!(before_restore["plan"]["widget_count"], 8 + added.len());
    if composed["revision"] != saved["revision"] {
        let (status, _) = app
            .call(
                "POST",
                &fixed,
                Some(json!({"revision":saved["revision"],"selection":null})),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
    }
    let (status, dynamic) = app
        .call(
            "POST",
            &fixed,
            Some(json!({"revision":composed["revision"],"selection":null})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "restore mask: {}", dynamic["code"]);
    assert_eq!(dynamic["saved_count"], 0);
    let (status, invalidated) = app
        .call("POST", &confirm, Some(confirmation(&before_restore)))
        .await;
    assert!(
        status.is_client_error()
            || (status == StatusCode::OK && invalidated["state"] == "failed_before_send")
    );
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    assert_added_widgets(&app, &draft, &added).await;
    if replace {
        let (status, stale) = app.call("GET", &replace_host, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(stale["changes"], json!([]));
        assert_eq!(app.call("GET", &source, None).await.0, StatusCode::CONFLICT);
    } else {
        let dynamic_request = request(&app).await;
        assert_ne!(
            dynamic_request["local_fingerprint"],
            fixed_request["local_fingerprint"]
        );
        assert_eq!(
            app.call("POST", &plan, Some(dynamic_request)).await.0,
            StatusCode::CONFLICT
        );
    }
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    let (status, saved) = app
        .call(
            "POST",
            &fixed,
            Some(json!({"revision":dynamic["revision"],"selection":{
                "fingerprint":dynamic["review"]["fingerprint"],"item_ids":chosen
            }})),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "explicitly select again: {}",
        saved["code"]
    );
    restart(&mut app, &connection).await;
    let (status, reopened) = app.call("GET", &fixed, None).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "reopen selection: {}",
        reopened["code"]
    );
    assert_eq!(reopened["selected_item_ids"], chosen);
    assert_eq!(reopened["review"], review["review"]);
    assert_eq!(reopened["revision"], saved["revision"]);
    assert_added_widgets(&app, &draft, &added).await;
    if replace {
        assert_eq!(app.call("GET", &source, None).await.0, StatusCode::CONFLICT);
        let checked = calculate(&app).await;
        let checked = if replace_top {
            assert_top_hosts_proposed(&checked, &fixture);
            checked
        } else {
            confirm_kept(&app, &keep_top_hosts(&app, &checked).await).await
        };
        restart(&mut app, &connection).await;
        let (status, reopened) = app.call("GET", &replace_host, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(reopened["changes"], checked["changes"]);
        assert_eq!(reopened["kept_on_source"]["confirmed"], !replace_top);
    }

    let (status, configured) = app.call("GET", &profile, None).await;
    assert_eq!(status, StatusCode::OK);
    let switch = async |username: String, password: String| {
        let (status, updated) = app
            .call(
                "PUT",
                &profile,
                Some(json!({
                "name":configured["name"], "address":configured["endpoint_display"],
                        "auth":{"method":"password","username":username}, "trust":{"kind":"system"}
                    })),
            )
            .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "profile update: {}",
            updated["code"]
        );
        let (status, connected) = app
            .call(
                "POST",
                &format!("{profile}/connect"),
                Some(json!({"secret":password})),
            )
            .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "switch account: {}",
            connected["code"]
        );
    };
    enable(&app).await;
    let before_switch = composite_plan(&app, &plan, &request(&app).await).await;
    switch(
        env("ZDS_FIXED_OBSERVER_USER"),
        env("ZDS_FIXED_OBSERVER_PASSWORD"),
    )
    .await;
    let (status, foreign) = app.call("GET", &fixed, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(foreign["review"].is_null());
    let (status, _) = app
        .call("POST", &confirm, Some(confirmation(&before_switch)))
        .await;
    assert!(status.is_client_error());
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    switch(env("ZDS_CLONE_USER"), env("ZDS_CLONE_PASSWORD")).await;
    enable(&app).await;
    let request = request(&app).await;
    assert_ne!(request["base_fingerprint"], request["local_fingerprint"]);
    let mut restore = request.clone();
    restore["restore_source_access"] = json!(true);
    let (status, refusal) = app.call("POST", &plan, Some(restore)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refusal["code"], "fixed_graph_private_required");
    if replace {
        let mut taken = request.clone();
        taken["name"] = before.raw_api_document()["name"].clone();
        assert_eq!(
            app.call("POST", &plan, Some(taken)).await.0,
            StatusCode::CONFLICT
        );
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    }
    let held = composite_plan(&app, &plan, &request).await;
    lab.changed_evidence.store(10, Ordering::SeqCst);
    let (status, outcome) = app.call("POST", &confirm, Some(confirmation(&held))).await;
    lab.changed_evidence.store(0, Ordering::SeqCst);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(outcome["state"], "failed_before_send");
    assert_eq!(
        outcome["evidence"],
        if replace {
            "bindings_changed"
        } else {
            "dashboard_create_permission_unverified"
        }
    );
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);

    let mut changes = vec![
        (
            "item.update",
            json!({"itemid":rows[1]["item_id"],"status":1}),
            json!({"itemid":rows[1]["item_id"],"status":0}),
            "dashboard_create_permission_unverified",
        ),
        (
            "item.update",
            json!({"itemid":rows[2]["item_id"],"units":"ms"}),
            json!({"itemid":rows[2]["item_id"],"units":rows[2]["units"]}),
            "dashboard_create_permission_unverified",
        ),
        (
            "role.update",
            json!({"roleid":fixture["admin_role"],"rules":{"actions":[{"name":"edit_dashboards","status":0}]}}),
            json!({"roleid":fixture["admin_role"],"rules":{"actions":[{"name":"edit_dashboards","status":1}]}}),
            "dashboard_create_permission_unverified",
        ),
        (
            "dashboard.update",
            json!({"dashboardid":lab.source,"name":format!("{} changed", lab.title)}),
            json!({"dashboardid":lab.source,"name":before.raw_api_document()["name"]}),
            "source_changed",
        ),
    ];
    if add_graph || add_item {
        let (itemid, hostid) = if add_graph {
            (
                &fixture["graph_rows"][0]["itemid"],
                &fixture["graph_rows"][0]["hostid"],
            )
        } else {
            (&fixture["added_item"], &fixture["added_host"])
        };
        changes.extend([
            (
                "item.update",
                json!({"itemid":itemid,"status":1}),
                json!({"itemid":itemid,"status":0}),
                "dashboard_create_permission_unverified",
            ),
            (
                "host.update",
                json!({"hostid":hostid,"groups":[{"groupid":fixture["hidden_group"]}]}),
                json!({"hostid":hostid,"groups":[{"groupid":fixture["read_group"]}]}),
                "dashboard_create_permission_unverified",
            ),
        ]);
    }
    if replace_top && fixture["dependent_top"] == true {
        let chain = &fixture["dependent_chain"];
        assert!(chain["direct_leaf"].is_string());
        changes.extend([
            (
                "item.update",
                json!({"itemid":chain["root"],"status":1}),
                json!({"itemid":chain["root"],"status":0}),
                "bindings_changed",
            ),
            (
                "item.update",
                json!({"itemid":chain["middle"],"master_itemid":chain["alternate_root"]}),
                json!({"itemid":chain["middle"],"master_itemid":chain["root"]}),
                "bindings_changed",
            ),
            (
                "item.update",
                json!({"itemid":chain["direct_leaf"],"preprocessing":[
                    {"type":12,"params":"$.bytes","error_handler":1,"error_handler_params":""},
                    {"type":1,"params":"2048","error_handler":0,"error_handler_params":""}
                ]}),
                json!({"itemid":chain["direct_leaf"],"preprocessing":[
                    {"type":12,"params":"$.bytes","error_handler":0,"error_handler_params":""},
                    {"type":1,"params":"1024","error_handler":0,"error_handler_params":""}
                ]}),
                "bindings_changed",
            ),
        ]);
    }
    if replace {
        let target = &fixture["replacement_rows"][0]["new"];
        changes.extend([
            (
                "item.update",
                json!({"itemid":target,"status":1}),
                json!({"itemid":target,"status":0}),
                "bindings_changed",
            ),
            (
                "host.update",
                json!({"hostid":fixture["new_host"],"status":1}),
                json!({"hostid":fixture["new_host"],"status":0}),
                "dashboard_create_permission_unverified",
            ),
            (
                "host.update",
                json!({"hostid":fixture["new_host"],"groups":[{"groupid":fixture["hidden_group"]}]}),
                json!({"hostid":fixture["new_host"],"groups":[{"groupid":fixture["read_group"]}]}),
                "bindings_changed",
            ),
        ]);
    }
    if replace_top {
        changes.extend([
            (
                "item.update",
                json!({"itemid":fixture["top_column_target"],"status":1}),
                json!({"itemid":fixture["top_column_target"],"status":0}),
                "bindings_changed",
            ),
            (
                "item.update",
                json!({"itemid":fixture["ambiguous_item"],"status":0}),
                json!({"itemid":fixture["ambiguous_item"],"status":1}),
                "bindings_changed",
            ),
            (
                "item.update",
                json!({"itemid":fixture["top_column_target"],"units":"ms"}),
                json!({"itemid":fixture["top_column_target"],"units":"B"}),
                "bindings_changed",
            ),
        ]);
    }
    for (method, drift, restore, expected) in changes {
        let held = composite_plan(&app, &plan, &request).await;
        change(&lab, method, drift).await;
        let (status, outcome) = app.call("POST", &confirm, Some(confirmation(&held))).await;
        change(&lab, method, restore).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(outcome["state"], "failed_before_send");
        assert!(
            outcome["evidence"] == expected
                || replace
                    && expected == "dashboard_create_permission_unverified"
                    && outcome["evidence"] == "bindings_changed",
            "{} {}",
            method,
            outcome["evidence"]
        );
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    }

    if replace_top {
        let held = composite_plan(&app, &plan, &request).await;
        lab.changed_evidence.store(60, Ordering::SeqCst);
        let (status, outcome) = app.call("POST", &confirm, Some(confirmation(&held))).await;
        assert_eq!(lab.changed_evidence.swap(0, Ordering::SeqCst), 62);
        assert_eq!(status, StatusCode::OK);
        assert_eq!(outcome["state"], "failed_before_send");
        assert_eq!(
            outcome["evidence"],
            "dashboard_create_permission_unverified"
        );
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    }

    let held = composite_plan(&app, &plan, &request).await;
    assert_eq!(held["plan"]["write_requests"], 1);
    assert_eq!(held["plan"]["widget_count"], 8 + added.len());
    lab.drop_response.store(true, Ordering::SeqCst);
    let (status, outcome) = app.call("POST", &confirm, Some(confirmation(&held))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(outcome["state"], "unknown_outcome");
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
    lab.hide_copy.store(false, Ordering::SeqCst);
    restart(&mut app, &connection).await;
    composite_reconcile(&app, &held["plan"]["plan_id"]).await;
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);

    let result = observer
        .dashboards_named(&connection, &target)
        .await
        .unwrap_or_else(|_| panic!("independent destination list"));
    let [copy] = result.dashboards.as_slice() else {
        panic!("expected exactly one target");
    };
    assert_ne!(copy.dashboard_id(), before.dashboard_id());
    let access = copy
        .dashboard_access_state()
        .unwrap_or_else(|| panic!("target access"));
    assert!(access.private);
    assert_eq!(access.owner, fixture["owner"].as_str().unwrap_or_default());
    assert!(access.users.is_empty() && access.groups.is_empty());
    let mut wanted = before.raw_api_document().clone();
    wanted["name"] = json!(target);
    let graph = wanted["pages"][0]["widgets"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("source widgets"))
        .iter_mut()
        .find(|widget| widget["type"] == "svggraph")
        .unwrap_or_else(|| panic!("source Graph"));
    let fields = graph["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("source fields"));
    fields.retain(|field| {
        !field["name"]
            .as_str()
            .unwrap_or_default()
            .starts_with("ds.0.")
    });
    fields.push(json!({"name":"ds.0.dataset_type","type":"0","value":"0"}));
    for (index, row) in rows[..2].iter().enumerate() {
        fields.push(
            json!({"name":format!("ds.0.itemids.{index}"),"type":"4","value":row["item_id"]}),
        );
        fields.push(json!({"name":format!("ds.0.color.{index}"),"type":"1","value":row["color"]}));
    }
    wanted["pages"][0]["widgets"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("expected widgets"))
        .extend(added.into_iter().map(|(_, widget)| widget));
    if replace {
        for widget in wanted["pages"][0]["widgets"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            let top = replace_top && widget["type"] == "tophosts";
            for field in widget["fields"].as_array_mut().into_iter().flatten() {
                if top && field["name"] == "hostids.0" {
                    field["value"] = fixture["new_host"].clone();
                }
                if (field["type"] == "4" || field["type"] == 4)
                    && let Some(row) = fixture["replacement_rows"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|row| row["old"] == field["value"])
                {
                    field["value"] = row["new"].clone();
                }
            }
        }
    }
    let (old_pages, old_widgets, wanted) = independent_contents(wanted);
    let (new_pages, new_widgets, observed) = independent_contents(copy.raw_api_document().clone());
    assert_eq!(new_pages.len(), 1);
    assert_eq!(
        new_widgets.len(),
        8 + usize::from(add_graph) + usize::from(add_item)
    );
    assert!(old_pages.is_disjoint(&new_pages) && old_widgets.is_disjoint(&new_widgets));
    assert_eq!(wanted, observed);
    let after = observer
        .dashboard_snapshot(&connection, &lab.source)
        .await
        .unwrap_or_else(|_| panic!("source reread"))
        .unwrap_or_else(|| panic!("source remains"));
    assert_eq!(before.fingerprint(), after.fingerprint());
    proxy_task.abort();
}

fn assert_top_hosts_proposed(preview: &Value, fixture: &Value) {
    assert_eq!(
        preview["changes"].as_array().map(Vec::len),
        Some(5),
        "{}",
        preview["report"]
    );
    let row = preview["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["widget_type"] == "tophosts")
        .unwrap_or_else(|| panic!("Top hosts row"));
    assert_eq!(row["key"]["field"], "hostids.0");
    assert_eq!(row["source"]["hostid"], fixture["old_host"]);
    assert_eq!(row["target"]["hostid"], fixture["new_host"]);
    assert_eq!(row["reasons"], json!(["top_hosts_columns_verified"]));
}

async fn assert_added_widgets(app: &App, draft: &str, added: &[(Value, Value)]) {
    let (status, detail) = app.call("GET", draft, None).await;
    assert_eq!(status, StatusCode::OK);
    let widgets = detail["pages"][0]["widgets"]
        .as_array()
        .unwrap_or_else(|| panic!("draft widgets"));
    assert_eq!(widgets.len(), 8 + added.len());
    for (saved, expected) in added {
        let widget = widgets
            .iter()
            .find(|widget| widget["id"] == saved["widget"]["id"])
            .unwrap_or_else(|| panic!("saved widget not found"));
        assert_eq!(widget["type"], expected["type"]);
        assert_eq!(widget["name"], expected["name"]);
        assert!(widget["unbound_sources"].is_null());
    }
}

async fn change(lab: &Lab, method: &str, params: Value) {
    let response: Value = lab
        .client
        .post(lab.upstream.clone())
        .bearer_auth(env("ZDS_FIXED_CONTROL"))
        .json(&json!({"jsonrpc":"2.0","method":method,"params":params,"id":1}))
        .send()
        .await
        .unwrap_or_else(|_| panic!("lab edit transport"))
        .json()
        .await
        .unwrap_or_else(|_| panic!("lab edit envelope"));
    assert!(response["result"].is_object(), "isolated {method} denied");
}

fn independent_contents(mut raw: Value) -> (BTreeSet<String>, BTreeSet<String>, Value) {
    let root = raw
        .as_object_mut()
        .unwrap_or_else(|| panic!("dashboard object"));
    root.remove("dashboardid");
    root.remove("uuid");
    let mut page_ids = BTreeSet::new();
    let mut widget_ids = BTreeSet::new();
    for page in raw["pages"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("pages"))
    {
        let page = page.as_object_mut().unwrap_or_else(|| panic!("page"));
        assert!(
            page_ids.insert(
                page.remove("dashboard_pageid")
                    .unwrap_or(Value::Null)
                    .to_string()
            )
        );
        let widgets = page["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"));
        for widget in widgets.iter_mut() {
            if let Some(id) = widget
                .as_object_mut()
                .unwrap_or_else(|| panic!("widget"))
                .remove("widgetid")
            {
                assert!(id.as_str().is_some_and(|id| !id.is_empty()));
                assert!(widget_ids.insert(id.to_string()));
            }
            let fields = widget["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("fields"));
            for field in fields.iter_mut() {
                if let Some(kind) = field["type"].as_u64() {
                    field["type"] = json!(kind.to_string());
                }
            }
            fields.sort_by_cached_key(|field| field["name"].to_string());
        }
        widgets.sort_by_key(|widget| {
            let position = |name| {
                widget[name]
                    .as_str()
                    .and_then(|value| value.parse::<u32>().ok())
                    .unwrap_or_default()
            };
            (position("y"), position("x"))
        });
    }
    (page_ids, widget_ids, raw)
}
