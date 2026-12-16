// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use std::collections::BTreeMap;
use zdashstitch_zabbix::{Authentication, ZabbixClient, ZabbixEndpoint};

#[derive(Clone, Copy)]
enum SourceDashboard {
    Composite,
    GlobalView,
    GlobalViewAdmin,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 fixture with two pages and four dedicated hosts"]
async fn lab_z80_save_copy_with_added_card_recovers_without_resend() {
    save_copy_with_additions(false, true, true, SourceDashboard::Composite).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 fixture with two pages and dedicated hosts"]
async fn lab_z80_save_copy_with_added_graph() {
    save_copy_with_additions(true, false, false, SourceDashboard::Composite).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 fixture with two pages and dedicated hosts"]
async fn lab_z80_save_copy_with_added_graph_and_card_recovers_without_resend() {
    save_copy_with_additions(true, true, true, SourceDashboard::Composite).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 Global view fixture with isolated enabled hosts"]
async fn lab_z80_global_view_copy_with_graph() {
    save_copy_with_additions(true, false, false, SourceDashboard::GlobalView).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 Global view fixture with isolated enabled hosts"]
async fn lab_z80_global_view_copy_with_card() {
    save_copy_with_additions(false, true, false, SourceDashboard::GlobalView).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 Global view fixture with isolated enabled hosts"]
async fn lab_z80_global_view_copy_with_graph_and_card_recovers_without_resend() {
    save_copy_with_additions(true, true, true, SourceDashboard::GlobalView).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 Global view fixture and scoped Admin account"]
async fn lab_z80_global_view_copy_admin_blocks_unproven_inventory() {
    save_copy_with_additions(true, true, false, SourceDashboard::GlobalViewAdmin).await;
}

async fn save_copy_with_additions(
    graph: bool,
    card: bool,
    lose_response: bool,
    source_dashboard: SourceDashboard,
) {
    let global_view = !matches!(source_dashboard, SourceDashboard::Composite);
    let scoped_admin = matches!(source_dashboard, SourceDashboard::GlobalViewAdmin);
    let (mut app, lab, proxy_task, connection, fixture) = connect_lab(FixtureKind::Composite).await;
    assert!(if global_view {
        fixture["mode"] == "global-view"
    } else {
        matches!(
            fixture["mode"].as_str(),
            Some("added-card" | "added-widgets")
        )
    });
    if global_view {
        assert_eq!(fixture["super_admin"], !scoped_admin);
    }
    let address = ZabbixEndpoint::parse(lab.upstream.as_str())
        .unwrap_or_else(|_| panic!("lab loopback endpoint"));
    let observer = ZabbixClient::new(address)
        .unwrap_or_else(|_| panic!("lab observer"))
        .authenticate(Authentication::UsernamePassword {
            username: env("ZDS_CLONE_USER"),
            password: env("ZDS_CLONE_PASSWORD").into(),
        })
        .await
        .unwrap_or_else(|_| panic!("independent lab authentication"));
    assert_eq!(observer.capabilities().version.to_string(), "8.0.0");
    let before = observer
        .dashboard_snapshot(&connection, &lab.source)
        .await
        .unwrap_or_else(|_| panic!("independent source read"))
        .unwrap_or_else(|| panic!("missing source"));
    let root = before.raw_api_document();
    let target_page = if global_view { 0 } else { 1 };
    let source_widget_count = if global_view { 8 } else { 3 };
    assert_eq!(
        root["pages"].as_array().map(Vec::len),
        Some(target_page + 1)
    );
    if global_view {
        assert!(
            zdashstitch_zabbix::eight_zero_clone_create_requirements(&before, "Plain clone")
                .is_err()
        );
        assert!(
            zdashstitch_zabbix::eight_zero_copy_additions_requirements(&before, "Edited copy")
                .is_ok()
        );
        let types: Vec<_> = root["pages"][0]["widgets"]
            .as_array()
            .unwrap_or_else(|| panic!("Global view widgets"))
            .iter()
            .map(|w| w["type"].as_str().unwrap_or_else(|| panic!("widget type")))
            .collect();
        assert_eq!(
            types,
            [
                "tophosts",
                "item",
                "systeminfo",
                "clock",
                "svggraph",
                "hostavail",
                "problemsbysv",
                "problems"
            ]
        );
    } else {
        assert_eq!(
            root["pages"][0]["widgets"].as_array().map(Vec::len),
            Some(2)
        );
        assert_eq!(
            root["pages"][1]["widgets"].as_array().map(Vec::len),
            Some(1)
        );
    }
    let (status, imported) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/{}/import", lab.source),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "import: {}", imported["code"]);
    let local_id = imported["local_id"]
        .as_str()
        .unwrap_or_else(|| panic!("draft"));
    let draft = format!("/api/drafts/{local_id}");
    let publication = format!("{draft}/publication");
    let copy_source = format!("{publication}/copy-source");
    let plan = format!("{publication}/plan");
    let confirm = format!("{publication}/confirm");
    let blueprint = format!("{draft}/reusable-blueprint");

    let page = &root["pages"][target_page]["dashboard_pageid"];
    let mut added = Vec::new();
    if graph {
        let placement = match (global_view, card) {
            (true, true) => Placement {
                overlap: (0, 0),
                target: (0, 11),
                width: 24,
            },
            (true, false) => Placement {
                overlap: (0, 0),
                target: (51, 4),
                width: 21,
            },
            (false, _) => Placement {
                overlap: (0, 0),
                target: (48, 0),
                width: 24,
            },
        };
        added.push(insert_graph(&app, &blueprint, page, &fixture, placement).await);
    }
    if card {
        added.push(insert_card(&app, &blueprint, page, &fixture, graph, global_view).await);
    }
    let enable = async |app: &App| {
        let (status, enabled) = app
            .call(
                "POST",
                &format!("/api/connections/{connection}/enable-writes"),
                Some(json!({"confirmed":true})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "enable writes: {}", enabled["code"]);
    };
    let (status, mut request) = app.call("GET", &copy_source, None).await;
    assert_eq!(status, StatusCode::OK, "copy source: {}", request["code"]);
    assert_eq!(
        Some(&request["revision"]),
        added.last().map(|(saved, _)| &saved["revision"])
    );
    assert_ne!(request["base_fingerprint"], request["local_fingerprint"]);
    request["action"] = json!("save_as_copy");
    let suffix = match (graph, card) {
        (true, true) => "Graph and card",
        (true, false) => "Graph",
        (false, _) => "Card",
    };
    request["name"] = json!(format!("{} {suffix} HTTP restored", lab.title));
    request["restore_source_access"] = json!(true);
    let confirmation = |held: &Value| {
        json!({"handle":held["handle"],"plan_id":held["plan"]["plan_id"],"name":request["name"],
            "confirmed":true,"acknowledge_public_access":held["plan"]["private"] == false})
    };
    enable(&app).await;
    let expired = if scoped_admin {
        None
    } else {
        Some(composite_plan(&app, &plan, &request).await)
    };
    restart(&mut app, &connection).await;
    let (status, reopened) = app.call("GET", &draft, None).await;
    assert_eq!(status, StatusCode::OK);
    for (index, (saved, expected)) in added.iter().enumerate() {
        let existing = if global_view { 8 } else { 1 };
        let reopened_widget = &reopened["pages"][target_page]["widgets"][index + existing];
        assert_eq!(reopened_widget["id"], saved["widget"]["id"]);
        assert_eq!(reopened_widget["type"], expected["type"]);
        assert_eq!(reopened_widget["name"], expected["name"]);
        assert!(reopened_widget["unbound_sources"].is_null());
    }
    let (status, persisted) = app.call("GET", &copy_source, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(persisted["revision"], request["revision"]);
    assert_eq!(persisted["local_fingerprint"], request["local_fingerprint"]);
    enable(&app).await;
    let Some(expired) = expired else {
        assert_global_view_inventory_block(&app, &lab, &plan, &request).await;
        let after = observer
            .dashboard_snapshot(&connection, &lab.source)
            .await
            .unwrap_or_else(|_| panic!("independent source reread"))
            .unwrap_or_else(|| panic!("missing source after blocked preview"));
        assert_eq!(after.fingerprint(), before.fingerprint());
        proxy_task.abort();
        return;
    };
    assert_eq!(
        app.call("POST", &confirm, Some(confirmation(&expired)))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    let mut taken = request.clone();
    taken["name"] = root["name"].clone();
    assert_eq!(
        app.call("POST", &plan, Some(taken)).await.0,
        StatusCode::CONFLICT
    );
    let assert_refused = async |held: &Value, evidence: &str| {
        let (status, refused) = app.call("POST", &confirm, Some(confirmation(held))).await;
        assert_eq!(status, StatusCode::OK, "confirmation: {}", refused["code"]);
        assert_eq!(refused["state"], "failed_before_send");
        assert_eq!(refused["sent"], false);
        assert_eq!(refused["evidence"], evidence);
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    };
    let mut faults = vec![(5, "source_changed")];
    if card {
        faults.extend([
            (41, "dashboard_create_permission_unverified"),
            (42, "dashboard_create_permission_unverified"),
        ]);
    }
    if graph {
        faults.extend([
            (43, "dashboard_create_permission_unverified"),
            (44, "dashboard_create_permission_unverified"),
        ]);
    }
    if global_view {
        faults.extend([
            (6, "dashboard_create_permission_unverified"),
            (10, "dashboard_create_permission_unverified"),
            (45, "dashboard_create_permission_unverified"),
            (46, "dashboard_create_permission_unverified"),
            (47, "dashboard_create_permission_unverified"),
        ]);
    }
    for (fault, evidence) in faults {
        let held = composite_plan(&app, &plan, &request).await;
        lab.changed_evidence.store(fault, Ordering::SeqCst);
        assert_refused(&held, evidence).await;
        lab.changed_evidence.store(0, Ordering::SeqCst);
    }
    if global_view && let Some(control) = fixture["control"].as_object() {
        assert!(
            lab.title
                .starts_with("ZDashstitch Composite Clone Admin Probe ")
        );
        let role_rules = |status| {
            json!({"roleid":control["role"],"rules":{
                "api.access":1,"api.mode":0,"api":[],
                "actions":[{"name":"edit_dashboards","status":status}]
            }})
        };
        for (method, revoke, restore) in [
            (
                "host.update",
                json!({"hostid":fixture["base_host"],"status":1}),
                json!({"hostid":fixture["base_host"],"status":0}),
            ),
            (
                "item.update",
                json!({"itemid":fixture["top_item"],"units":"changed"}),
                json!({"itemid":fixture["top_item"],"units":"B"}),
            ),
            ("role.update", role_rules(0), role_rules(1)),
        ] {
            let held = composite_plan(&app, &plan, &request).await;
            change_isolated_fixture(&lab, method, revoke).await;
            let (status, outcome) = app.call("POST", &confirm, Some(confirmation(&held))).await;
            change_isolated_fixture(&lab, method, restore).await;
            assert_eq!(status, StatusCode::OK, "live change: {method}");
            assert_eq!(
                outcome["state"], "failed_before_send",
                "live change: {method}"
            );
            assert_eq!(outcome["sent"], false);
            assert_eq!(
                outcome["evidence"],
                "dashboard_create_permission_unverified"
            );
            assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
            eprintln!("Verified zero sends after a live isolated {method}");
        }
    }
    let held = composite_plan(&app, &plan, &request).await;
    lab.role_revoked.store(true, Ordering::SeqCst);
    assert_refused(&held, "dashboard_create_permission_unverified").await;
    lab.role_revoked.store(false, Ordering::SeqCst);
    let held = composite_plan(&app, &plan, &request).await;
    lab.stale.store(true, Ordering::SeqCst);
    assert_refused(&held, "source_changed").await;
    lab.stale.store(false, Ordering::SeqCst);
    let held = composite_plan(&app, &plan, &request).await;
    assert_eq!(held["plan"]["write_requests"], 1);
    assert_eq!(
        held["plan"]["widget_count"],
        source_widget_count + added.len()
    );
    assert_eq!(held["plan"]["access"]["owner"], root["userid"]);
    lab.drop_response.store(lose_response, Ordering::SeqCst);
    let (status, outcome) = app.call("POST", &confirm, Some(confirmation(&held))).await;
    assert_eq!(status, StatusCode::OK, "confirmation: {}", outcome["code"]);
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
    if lose_response {
        assert_eq!(
            outcome["state"], "unknown_outcome",
            "lost reply: {}",
            outcome["evidence"]
        );
        lab.hide_copy.store(false, Ordering::SeqCst);
        restart(&mut app, &connection).await;
        let operation = &held["plan"]["plan_id"];
        if global_view {
            lab.changed_evidence.store(48, Ordering::SeqCst);
        }
        composite_reconcile(&app, operation).await;
        composite_reconcile(&app, operation).await;
        lab.changed_evidence.store(0, Ordering::SeqCst);
    } else {
        assert_eq!(
            outcome["state"], "verified",
            "read-back: {}",
            outcome["evidence"]
        );
    }
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);

    let name = request["name"]
        .as_str()
        .unwrap_or_else(|| panic!("target name"));
    let observed = observer
        .dashboards_named(&connection, name)
        .await
        .unwrap_or_else(|_| panic!("independent destination inventory"));
    let [copy] = observed.dashboards.as_slice() else {
        panic!("expected exactly one copy")
    };
    if global_view {
        let widgets = copy.raw_api_document()["pages"][0]["widgets"]
            .as_array()
            .unwrap_or_else(|| panic!("destination widgets"));
        eprintln!(
            "Zabbix 8.0.0 dashboard.get widget rows follow grid order: {}",
            widgets.iter().map(grid_position).is_sorted()
        );
    }
    let source_after = observer
        .dashboard_snapshot(&connection, &lab.source)
        .await
        .unwrap_or_else(|_| panic!("independent source reread"))
        .unwrap_or_else(|| panic!("missing source after publication"));
    assert_eq!(source_after.fingerprint(), before.fingerprint());
    assert_eq!(
        copy.dashboard_access_state(),
        before.dashboard_access_state()
    );
    assert_ne!(copy.dashboard_id(), before.dashboard_id());
    let (page_ids, widget_ids, contents) =
        independent_contents(copy.raw_api_document().clone(), global_view);
    let (source_pages, source_widgets, mut expected) =
        independent_contents(root.clone(), global_view);
    assert!(page_ids.is_disjoint(&source_pages));
    assert!(widget_ids.is_disjoint(&source_widgets));
    expected["name"] = request["name"].clone();
    let widgets = expected["pages"][target_page]["widgets"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("destination widgets"));
    widgets.extend(added.into_iter().map(|(_, expected)| expected));
    widgets.sort_by_key(grid_position);
    if global_view {
        let source_types: Vec<_> = root["pages"][0]["widgets"]
            .as_array()
            .unwrap_or_else(|| panic!("source widgets"))
            .iter()
            .map(|widget| &widget["type"])
            .collect();
        let original_types: Vec<_> = widgets
            .iter()
            .filter(|widget| {
                !matches!(
                    widget["name"].as_str(),
                    Some("Added Graph" | "Added Item value")
                )
            })
            .map(|widget| &widget["type"])
            .collect();
        assert_eq!(source_types, original_types);
        assert_eq!(
            widgets[7]["name"],
            if card {
                "Added Item value"
            } else {
                "Added Graph"
            }
        );
    }
    assert!(contents == expected, "independent copy content differs");
    proxy_task.abort();
}

async fn assert_global_view_inventory_block(app: &App, lab: &Lab, plan: &str, request: &Value) {
    for restore in [false, true] {
        let mut request = request.clone();
        request["restore_source_access"] = json!(restore);
        let (status, blocked) = app.call("POST", plan, Some(request)).await;
        assert_eq!(status, StatusCode::CONFLICT, "preview: {}", blocked["code"]);
        assert_eq!(blocked["code"], "write_contract_unverified");
        assert_eq!(blocked["params"]["contract"], "clone_dashboard_8_0_0");
        assert_eq!(blocked["params"]["reason"], "global_view_graph_inventory");
        assert!(blocked.get("handle").is_none());
    }
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
}

async fn change_isolated_fixture(lab: &Lab, method: &str, params: Value) {
    let response: Value = lab
        .client
        .post(lab.upstream.clone())
        .bearer_auth(env("ZDS_CLONE_GLOBAL_VIEW_CONTROL"))
        .json(&json!({"jsonrpc":"2.0","method":method,"params":params,"id":1}))
        .send()
        .await
        .unwrap_or_else(|_| panic!("isolated fixture RPC transport"))
        .json()
        .await
        .unwrap_or_else(|_| panic!("isolated fixture RPC envelope"));
    assert!(response["result"].is_object(), "isolated {method} failed");
}

pub(super) async fn insert_card(
    app: &App,
    endpoint: &str,
    page: &Value,
    fixture: &Value,
    graph_already_added: bool,
    global_view: bool,
) -> (Value, Value) {
    let rows = [
        json!({"hostid":fixture["added_host"], "itemid":fixture["added_item"],
        "key_":fixture["added_key"], "value_type":"3", "units":"B"}),
    ];
    let placement = if global_view {
        Placement {
            overlap: if graph_already_added { (0, 11) } else { (0, 0) },
            target: (51, 4),
            width: 21,
        }
    } else {
        Placement {
            overlap: (if graph_already_added { 48 } else { 0 }, 0),
            target: (24, 0),
            width: 24,
        }
    };
    insert_widget(app, endpoint, page, "item", &rows, placement, None).await
}

pub(super) async fn insert_graph(
    app: &App,
    endpoint: &str,
    page: &Value,
    fixture: &Value,
    placement: Placement,
) -> (Value, Value) {
    let rows = fixture["graph_rows"]
        .as_array()
        .unwrap_or_else(|| panic!("graph rows"));
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["key_"], rows[1]["key_"]);
    assert_ne!(rows[1]["key_"], rows[2]["key_"]);
    assert_eq!(
        rows.iter()
            .map(|row| row["hostid"]
                .as_str()
                .unwrap_or_else(|| panic!("graph host")))
            .collect::<BTreeSet<_>>()
            .len(),
        3
    );
    insert_widget(
        app,
        endpoint,
        page,
        "svggraph",
        rows,
        placement,
        Some(
            fixture
                .get("host_without_graph_metric")
                .unwrap_or(&fixture["added_host"]),
        ),
    )
    .await
}

pub(super) struct Placement {
    pub(super) overlap: (u32, u32),
    pub(super) target: (u32, u32),
    pub(super) width: u32,
}

async fn insert_widget(
    app: &App,
    endpoint: &str,
    page: &Value,
    kind: &str,
    rows: &[Value],
    Placement {
        overlap,
        target,
        width,
    }: Placement,
    host_without_first_metric: Option<&Value>,
) -> (Value, Value) {
    let graph = kind == "svggraph";
    let (blueprint_id, name) = if graph {
        ("91c0d2e4-6a1b-4f3c-8e5d-7b9a0c1d2e4f", "Added Graph")
    } else {
        ("91c0d2e4-6a1b-4f3c-8e5d-7b9a0c1d2e3f", "Added Item value")
    };
    let items = rows
        .iter()
        .map(|row| {
            let key = row["key_"].as_str().unwrap_or_else(|| panic!("item key"));
            (
                key,
                json!({"name":key,"key":key,
            "value_type": if row["value_type"] == "0" { "FLOAT" } else { "UNSIGNED" },
            "units":row["units"]}),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let templates = inspect_template_file(
        "blueprint-lab.json",
        &serde_json::to_vec(&json!({"zabbix_export":{"version":"8.0","templates":[
            {"template":name,"items":items.into_values().collect::<Vec<_>>()}
        ]}}))
        .unwrap_or_else(|_| panic!("catalog fixture")),
    )
    .unwrap_or_else(|| panic!("known format"))
    .unwrap_or_else(|_| panic!("catalog"));
    let catalog = &templates[0].catalog;
    let (mut role_specs, mut metric_specs, mut fields, mut expected_fields) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut roles = serde_json::Map::new();
    let mut metrics = serde_json::Map::new();
    if graph {
        fields.push(
            json!({"name":"ds.0.dataset_type","field_type":0,"value":{"kind":"integer","value":0}}),
        );
        expected_fields.push(json!({"name":"ds.0.dataset_type","type":"0","value":"0"}));
    }
    for (index, row) in rows.iter().enumerate() {
        let role = format!("host_{}", index + 1);
        let metric = format!("metric_{}", index + 1);
        let field = if graph {
            format!("ds.0.itemids.{index}")
        } else {
            "itemid.0".to_owned()
        };
        let selected = catalog.metrics.iter().find(|candidate| {
            matches!(&candidate.selector, zdashstitch_core::formats::MetricSelector::Key(key) if row["key_"] == key.as_str())
        }).unwrap_or_else(|| panic!("catalog key"));
        role_specs.push(json!({"param":role,"cardinality":"one"}));
        metric_specs.push(json!({"param":metric,"units":row["units"],
            "value_type":if row["value_type"] == "0" { "numeric_float" } else { "numeric_unsigned" }}));
        roles.insert(role.clone(), json!({"host":row["hostid"],"slots":{}}));
        metrics.insert(
            metric.clone(),
            json!({"catalog_id":catalog.catalog_id,"version":1,"metric_id":selected.id}),
        );
        fields.push(json!({"name":field,"field_type":4,
            "value":{"kind":"metric","role":format!("${role}"),"selection":"one","metric":format!("${metric}")}}));
        expected_fields.push(json!({"name":field,"type":"4","value":row["itemid"]}));
        if graph {
            let color_field = format!("ds.0.color.{index}");
            let color = ["CC0000", "00AA66", "3366FF"][index];
            fields.push(
                json!({"name":color_field,"field_type":1,"value":{"kind":"string","value":color}}),
            );
            expected_fields.push(json!({"name":color_field,"type":"1","value":color}));
        }
    }
    CatalogLibrary::new(app.storage.path().to_owned())
        .save(templates)
        .unwrap_or_else(|_| panic!("catalog save"));
    let (status, asset) = app.call("POST", "/api/library/reusable", Some(json!({
        "kind":"widget_blueprint","document":{
            "format":"zdashstitch.widget-blueprint/v1","blueprint_id":blueprint_id,
            "version":1,"adapter":"8.0","name":name,"widget_type":kind,
            "default_size":{"width":width,"height":6},"parameters":{"roles":role_specs,"metrics":metric_specs},
            "fields":fields
        }
    }))).await;
    assert_eq!(status, StatusCode::CREATED, "blueprint: {}", asset["code"]);
    let (_, state) = app.call("GET", endpoint, None).await;
    let mut add = json!({
        "expected_revision":state["revision"],"blueprint_id":asset["asset"]["document"]["blueprint_id"],"blueprint_revision":asset["revision"],
        "page_id":page,"x":overlap.0,"y":overlap.1,"roles":roles,"metrics":metrics
    });
    let (status, overlap) = app
        .call("POST", endpoint, Some(json!({"action":add})))
        .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "overlap: {}",
        overlap["code"]
    );
    assert_eq!(overlap["code"], "reusable_blueprint_placement");
    add["x"] = json!(target.0);
    add["y"] = json!(target.1);
    if let Some(host) = host_without_first_metric {
        let mut missing = add.clone();
        missing["roles"]["host_1"]["host"] = host.clone();
        let (status, preview) = app
            .call("POST", endpoint, Some(json!({"action":missing})))
            .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "preview without metric: {}",
            preview["code"]
        );
        assert_eq!(preview["code"], "source_binding_required");
    }
    let (status, preview) = app
        .call("POST", endpoint, Some(json!({"action":add})))
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "preview insertion: {}",
        preview["code"]
    );
    assert_eq!(preview["unresolved"], json!([]));
    let (status, saved) = app
        .call(
            "POST",
            endpoint,
            Some(json!({
                "action":add,"approved_fingerprint":preview["fingerprint"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "save insertion: {}", saved["code"]);
    expected_fields.sort_by_cached_key(|field| field["name"].to_string());
    let expected = json!({"type":kind,"name":name,"view_mode":"0","x":target.0.to_string(),"y":target.1.to_string(),
        "width":width.to_string(),"height":"6","fields":expected_fields});
    (saved, expected)
}

fn independent_contents(
    mut raw: Value,
    global_view: bool,
) -> (BTreeSet<String>, BTreeSet<String>, Value) {
    let mut pages = BTreeSet::new();
    let mut widgets = BTreeSet::new();
    let dashboard = raw.as_object_mut().unwrap_or_else(|| panic!("dashboard"));
    dashboard.remove("dashboardid");
    dashboard.remove("uuid");
    // Sharing rows can be reinserted in a different order by Zabbix.
    for (field, recipient) in [("users", "userid"), ("userGroups", "usrgrpid")] {
        if let Some(entries) = dashboard.get_mut(field).and_then(Value::as_array_mut) {
            entries.sort_by_cached_key(|entry| entry[recipient].to_string());
        }
    }
    for page in raw["pages"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("pages"))
    {
        let id = page["dashboard_pageid"]
            .as_str()
            .unwrap_or_else(|| panic!("page ID"));
        assert!(pages.insert(id.to_owned()));
        page.as_object_mut()
            .unwrap_or_else(|| panic!("page"))
            .remove("dashboard_pageid");
        let list = page["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"));
        for widget in list.iter_mut() {
            let id = widget["widgetid"]
                .as_str()
                .unwrap_or_else(|| panic!("widget ID"));
            assert!(widgets.insert(id.to_owned()));
            widget
                .as_object_mut()
                .unwrap_or_else(|| panic!("widget"))
                .remove("widgetid");
            widget["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("fields"))
                .sort_by_cached_key(|field| field["name"].to_string());
        }
        if global_view {
            assert!(
                list.iter()
                    .map(grid_position)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == list.len()
            );
        }
        list.sort_by_key(grid_position);
    }
    (pages, widgets, raw)
}

fn grid_position(widget: &Value) -> (u32, u32) {
    let coordinate = |key| {
        widget[key]
            .as_str()
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or_else(|| panic!("widget grid coordinate"))
    };
    (coordinate("y"), coordinate("x"))
}
