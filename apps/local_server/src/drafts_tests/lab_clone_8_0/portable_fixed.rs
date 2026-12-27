// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use zdashstitch_application::offline_dashboards::OfflineDashboardStore;
use zdashstitch_core::formats::{
    ProjectRoot, Widget, build_typed_package_bytes, read_typed_package_bytes,
};

fn as_str(value: &Value) -> &str {
    value.as_str().unwrap_or_else(|| panic!("fixture string"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires isolated source and rebound target hosts on the authorized Zabbix 8.0.0 lab"]
async fn lab_z80_portable_fixed_global_view_create() {
    fixed_global_view_flow(false, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires isolated Zabbix 8.0.0 lab fixture and the separate Update lab build"]
async fn lab_z80_portable_fixed_global_view_update() {
    fixed_global_view_flow(true, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires isolated Zabbix 8.0.0 lab fixture and separate Append contract build"]
async fn lab_z80_portable_fixed_global_view_append() {
    fixed_global_view_flow(true, true).await;
}

async fn fixed_global_view_flow(update: bool, append: bool) {
    let (mut app, lab, proxy_task, connection, fixture) = connect_lab(FixtureKind::Composite).await;
    assert_eq!(fixture["mode"], "global-view");
    assert_eq!(fixture["portable_fixed"], true);
    let template_metrics = fixture["template_metrics"] == true;
    let clickhouse_reference = fixture["clickhouse_reference"] == true;
    assert_eq!(fixture["portable_update"].is_object(), update);
    if update {
        assert!((!template_metrics || clickhouse_reference) && fixture["active_agent"] != true);
    }
    let inputs = fixture["portable_items"]
        .as_array()
        .unwrap_or_else(|| panic!("isolated item pairs"));
    assert_eq!(inputs.len(), 3);
    let targets = fixture["portable_hosts"]
        .as_object()
        .unwrap_or_else(|| panic!("isolated host pairs"));
    let source_host = as_str(&fixture["top_source"]);
    let target_host = &targets[source_host];
    assert_ne!(target_host, source_host);
    let observer = ZabbixClient::new(
        ZabbixEndpoint::parse(lab.upstream.as_str()).unwrap_or_else(|_| panic!("lab endpoint")),
    )
    .unwrap_or_else(|_| panic!("lab client"))
    .authenticate(Authentication::UsernamePassword {
        username: env("ZDS_FIXED_OBSERVER_USER"),
        password: env("ZDS_FIXED_OBSERVER_PASSWORD").into(),
    })
    .await
    .unwrap_or_else(|_| panic!("independent lab observer"));
    assert_eq!(observer.capabilities().version.to_string(), "8.0.0");
    let original = observer
        .dashboard_snapshot(&connection, &lab.source)
        .await
        .unwrap_or_else(|_| panic!("source read"))
        .unwrap_or_else(|| panic!("source fixture"));
    let (status, copy) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/{}/import", lab.source),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "import: {}", copy["code"]);
    let copy_id = as_str(&copy["local_id"]);
    let fixed = format!("/api/server/{connection}/drafts/{copy_id}/fixed-graph");
    let (status, review) = app.call("GET", &fixed, None).await;
    assert_eq!(status, StatusCode::OK, "review: {}", review["code"]);
    assert!(
        review["review"]["fingerprint"].is_string(),
        "source matches are incomplete"
    );
    let chosen = [&inputs[1]["source"], &inputs[0]["source"]];
    let (status, saved) = app.call("POST", &fixed, Some(json!({
        "revision":review["revision"], "selection":{"fingerprint":review["review"]["fingerprint"],"item_ids":chosen}
    }))).await;
    assert_eq!(status, StatusCode::OK, "selection: {}", saved["code"]);
    let catalog_id = |row: &Value| {
        row["catalog"]
            .as_str()
            .unwrap_or("fixed-metrics")
            .to_owned()
    };
    let mut catalogs = serde_json::Map::<String, Value>::new();
    for (index, row) in inputs.iter().enumerate() {
        let id = catalog_id(row);
        let inherited = row["template_uuid"].is_string();
        let source = if inherited {
            json!({"kind":"template_export","export_format_version":"8.0",
                "template_uuid":row["template_uuid"]})
        } else {
            json!({"kind":"manual"})
        };
        let catalog = catalogs.entry(id.clone()).or_insert_with(|| json!({
            "format":"zdashstitch.metrics/v2","catalog_id":id,"export_profile":"portable_with_public_keys",
            "source":source,"diagnostics":[],"metrics":[]
        }));
        let metrics = catalog["metrics"].as_array_mut().expect("metrics");
        if metrics
            .iter()
            .any(|metric| metric["selector"]["value"] == row["key"])
        {
            continue;
        }
        let mut metric = json!({
            "id":format!("metric-{index}"),"name":row["name"],"selector":{"kind":"key","value":row["key"]},
            "value_type":row["value_type"],"units":row["units"],
            "origin":if inherited {"template_item"} else {"host_item"}
        });
        if inherited {
            metric["uuid"] = row["item_uuid"].clone();
        }
        metrics.push(metric);
    }
    if let Some(metric) = fixture["portable_update"]["distinct_metric"].as_object() {
        let catalog = fixture["portable_update"]["distinct_catalog"]
            .as_str()
            .unwrap_or("fixed-metrics");
        catalogs.get_mut(catalog).expect("selected metric catalog")["metrics"]
            .as_array_mut()
            .expect("manual metrics")
            .push(Value::Object(metric.clone()));
    }
    let slot = |host: &Value| {
        format!(
            "node-{}",
            targets
                .keys()
                .position(|key| key == as_str(host))
                .unwrap_or_else(|| panic!("source host"))
        )
    };
    let choices: Vec<_> = inputs.iter().map(|row| {
        let catalog = catalog_id(row);
        json!({
            "itemid":row["source"],"catalog":catalog,
            "metric":catalogs[&catalog]["metrics"].as_array().expect("metrics").iter()
                .find(|metric| metric["selector"]["value"] == row["key"]).expect("catalog metric")["id"],
            "role":"nodes","slot":slot(&row["host"]),
        })
    }).collect();
    let conversion = format!("/api/drafts/{copy_id}/portable-bindings");
    let store = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    let conversion_body = json!({
        "revision":saved["revision"],
        "catalogs":catalogs,
        "choices":choices,"hosts":[{"hostid":source_host,"role":"nodes","slot":slot(&fixture["top_source"])}]
    });
    if template_metrics {
        let drafts_before = store.summaries().expect("local dashboards").len();
        let first = as_str(&choices[0]["catalog"]);
        let second = as_str(&choices[1]["catalog"]);
        let mut incompatible = conversion_body.clone();
        let other_uuid = incompatible["catalogs"][second]["source"]["template_uuid"].clone();
        let other_metric = incompatible["catalogs"][second]["metrics"][0]["uuid"].clone();
        incompatible["catalogs"][first]["source"]["template_uuid"] = other_uuid;
        incompatible["catalogs"][first]["metrics"][0]["uuid"] = other_metric;
        let (status, refused) = app.call("POST", &conversion, Some(incompatible)).await;
        assert_eq!(
            status,
            StatusCode::CONFLICT,
            "unrelated template accepted: {}",
            refused["code"]
        );
        assert!(refused["local_id"].is_null());
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        for mode in [103, 104] {
            lab.changed_evidence.store(mode, Ordering::SeqCst);
            let (status, refused) = app
                .call("POST", &conversion, Some(conversion_body.clone()))
                .await;
            lab.changed_evidence.store(0, Ordering::SeqCst);
            assert_eq!(
                status,
                StatusCode::CONFLICT,
                "inconsistent source ancestry accepted: {}",
                refused["code"]
            );
            assert!(refused["local_id"].is_null());
            assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        }
        assert_eq!(
            store.summaries().expect("local dashboards").len(),
            drafts_before
        );
    }
    let (status, portable) = app.call("POST", &conversion, Some(conversion_body)).await;
    assert_eq!(status, StatusCode::OK, "convert: {}", portable["code"]);
    let converted = store
        .get(as_str(&portable["local_id"]))
        .unwrap_or_else(|_| panic!("draft lookup"))
        .unwrap_or_else(|| panic!("converted draft"));
    let package =
        build_typed_package_bytes(&converted.bundle).unwrap_or_else(|_| panic!("portable ZIP"));
    let imported = if fixture["portable_update"]["growth"] == true {
        converted
    } else {
        store
            .save_imported(
                read_typed_package_bytes(&package)
                    .unwrap_or_else(|_| panic!("portable ZIP import")),
            )
            .unwrap_or_else(|_| panic!("save independent imported draft"))
    };
    let contract = if clickhouse_reference {
        "create_portable_fixed_global_view_clickhouse_reference_8_0_0"
    } else if template_metrics {
        "create_portable_fixed_global_view_template_metrics_8_0_0"
    } else if fixture["active_agent"] == true {
        "create_portable_fixed_global_view_active_agent_8_0_0"
    } else {
        "create_portable_fixed_global_view_8_0_0"
    };
    let document = serde_json::to_value(&imported.bundle.project)
        .unwrap_or_else(|_| panic!("portable project document"));
    assert_eq!(document["format"], "zdashstitch.project/v5");
    let widgets = document["root"]["pages"][0]["widgets"]
        .as_array()
        .unwrap_or_else(|| panic!("portable widgets"));
    let root = format!("/api/drafts/{}", imported.local_id);
    let profile = format!("/api/connections/{connection}");
    let connect = async |app: &App| {
        let (status, _) = app
            .call(
                "POST",
                &format!("{profile}/connect"),
                Some(json!({"secret":env("ZDS_CLONE_PASSWORD")})),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    };
    app.reopen().await;
    connect(&app).await;
    let (status, enabled) = app
        .call(
            "POST",
            &format!("{profile}/enable-writes"),
            Some(json!({"confirmed":true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "writes: {}", enabled["code"]);
    if update {
        let service = app.connections.service().expect("connections");
        let service = service.lock().await;
        assert!(
            service
                .portable_writer()
                .expect("lab writer")
                .portable_fixed_update_contract_ready()
        );
    }
    let name = format!("{} HTTP portable fixed", lab.title);
    let plan_path = format!("{root}/portable-publication/plan");
    let plan_body = json!({"revision":imported.revision,"connection_id":connection,"name":name,"create_another":false});
    let plan = async |app: &App| app.call("POST", &plan_path, Some(plan_body.clone())).await;
    let confirm = async |app: &App, preview: &Value| {
        app.call("POST", &format!("{root}/publication/confirm"), Some(json!({
            "handle":preview["handle"],"plan_id":preview["plan"]["plan_id"],"name":name,"confirmed":true
        }))).await
    };
    assert_eq!(plan(&app).await.0, StatusCode::CONFLICT);
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    let mut expected = Vec::new();
    for (widget_index, widget) in widgets.iter().enumerate() {
        let mut expected_fields = Vec::new();
        for (field_index, field) in widget["fields"]
            .as_array()
            .unwrap_or_else(|| panic!("portable fields"))
            .iter()
            .enumerate()
        {
            let value = &field["value"];
            let kind = as_str(&value["kind"]);
            let target = match kind {
                "host" => Some((target_host.clone(), Value::Null)),
                "metric" => {
                    let metric = catalogs[as_str(&value["catalog"])]["metrics"]
                        .as_array()
                        .expect("metrics")
                        .iter()
                        .find(|metric| metric["id"] == value["metric"])
                        .unwrap_or_else(|| panic!("metric"));
                    let host_slot = &value["hosts"]["slot_id"];
                    let row = inputs
                        .iter()
                        .find(|row| {
                            row["key"] == metric["selector"]["value"]
                                && slot(&row["host"]) == host_slot.as_str().unwrap_or_default()
                        })
                        .unwrap_or_else(|| panic!("target item"));
                    Some((targets[as_str(&row["host"])].clone(), row["target"].clone()))
                }
                _ => None,
            };
            let field_value = if let Some((host, item)) = target {
                let review = json!({"revision":imported.revision,"page_index":0,"widget_index":widget_index,"field_index":field_index,"hostid":host});
                let (status, result) = app
                    .call(
                        "POST",
                        &format!("{root}/portable-lld-review"),
                        Some(review.clone()),
                    )
                    .await;
                assert_eq!(status, StatusCode::OK, "target review: {}", result["code"]);
                let (status, result) = app
                    .call(
                        "POST",
                        &format!("{root}/portable-lld-confirm"),
                        Some(json!({
                            "review":review,"itemid":item,"fingerprint":result["fingerprint"]
                        })),
                    )
                    .await;
                assert_eq!(status, StatusCode::OK, "target confirm: {}", result["code"]);
                if item.is_null() { host } else { item }
            } else if let Some(integer) = value["value"].as_i64() {
                json!(integer.to_string())
            } else {
                value["value"].clone()
            };
            expected_fields.push(json!({"name":field["name"],"type":field["field_type"].to_string(),"value":field_value}));
        }
        expected_fields.sort_by_cached_key(|field| field["name"].to_string());
        expected.push(json!({
            "type":widget["widget_type"],"name":widget["name"],
            "x":widget["layout"]["x"].to_string(),"y":widget["layout"]["y"].to_string(),
            "width":widget["layout"]["w"].to_string(),"height":widget["layout"]["h"].to_string(),
            "view_mode":if widget["header"] == "hidden" {"1"} else {"0"},"fields":expected_fields
        }));
    }
    let draft_plan = async |app: &App, phase: &str| {
        let (status, result) = plan(app).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{phase} plan: {} {:?}",
            result["code"],
            result["params"]
        );
        assert_eq!(result["plan"]["write_requests"], 1);
        assert_eq!(result["plan"]["contracts"], json!([contract]));
        result
    };
    let mut public = plan_body.clone();
    public["access"] = json!({"private":false});
    let (status, rejected) = app.call("POST", &plan_path, Some(public)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(rejected["handle"].is_null());
    for mode in [101, 102] {
        lab.changed_evidence.store(mode, Ordering::SeqCst);
        let (status, rejected) = plan(&app).await;
        lab.changed_evidence.store(0, Ordering::SeqCst);
        assert_eq!(
            status,
            StatusCode::CONFLICT,
            "inconsistent target inventory accepted"
        );
        assert!(rejected["handle"].is_null());
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    }
    for (phase, item, edit, restore) in [
        (
            "item units drift",
            if clickhouse_reference {
                &fixture["reference_lineage"]["prior"]["parent"]
            } else if template_metrics {
                &fixture["agent_parent"]
            } else {
                &inputs[0]["target"]
            },
            json!({"units":"ms"}),
            json!({"units": inputs[usize::from(clickhouse_reference)]["units"]}),
        ),
        (
            "duplicate Top hosts column",
            &fixture["duplicate_column"],
            json!({"status":0}),
            json!({"status":1}),
        ),
        (
            "disabled Top hosts column",
            &fixture["last_top_column"],
            json!({"status":1}),
            json!({"status":0}),
        ),
    ] {
        let preview = draft_plan(&app, phase).await;
        let params = |mut value: Value| {
            value["itemid"] = item.clone();
            value
        };
        change(&lab, "item.update", params(edit)).await;
        let (_status, refused) = confirm(&app, &preview).await;
        change(&lab, "item.update", params(restore)).await;
        assert_ne!(refused["state"], "verified");
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    }
    if template_metrics {
        let preview = draft_plan(&app, "proxy assignment drift").await;
        lab.changed_evidence.store(105, Ordering::SeqCst);
        let (_, refused) = confirm(&app, &preview).await;
        lab.changed_evidence.store(0, Ordering::SeqCst);
        assert_ne!(refused["state"], "verified");
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        if clickhouse_reference {
            for mode in [106, 107, 108] {
                let preview = draft_plan(&app, "ClickHouse source identity drift").await;
                lab.changed_evidence.store(mode, Ordering::SeqCst);
                let (_, refused) = confirm(&app, &preview).await;
                lab.changed_evidence.store(0, Ordering::SeqCst);
                assert_ne!(refused["state"], "verified");
                assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
            }
        }
        if !clickhouse_reference {
            let preview = draft_plan(&app, "HTTP master preprocessing drift").await;
            change(&lab, "item.update", json!({
            "itemid":fixture["http_parent"],
            "preprocessing":[{"type":12,"params":"$.alternative","error_handler":0,"error_handler_params":""}]
        })).await;
            let (_, refused) = confirm(&app, &preview).await;
            assert_ne!(refused["state"], "verified");
            assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
            change(&lab, "item.update", json!({
            "itemid":fixture["http_parent"],
            "preprocessing":[{"type":12,"params":"$.data","error_handler":0,"error_handler_params":""}]
        })).await;
            let preview = draft_plan(&app, "HTTP master body drift").await;
            change(
                &lab,
                "item.update",
                json!({
                    "itemid":fixture["http_parent"],"posts":"synthetic body"
                }),
            )
            .await;
            let (_, refused) = confirm(&app, &preview).await;
            assert_ne!(refused["state"], "verified");
            assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
            change(
                &lab,
                "item.update",
                json!({
                    "itemid":fixture["http_parent"],"posts":""
                }),
            )
            .await;
            let preview = draft_plan(&app, "HTTP master timeout drift").await;
            let timeout = as_str(&fixture["http_timeout"]);
            change(
                &lab,
                "item.update",
                json!({
                    "itemid":fixture["http_parent"],"timeout":if timeout.is_empty() {"3s"} else {""}
                }),
            )
            .await;
            let (_, refused) = confirm(&app, &preview).await;
            assert_ne!(refused["state"], "verified");
            assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
            change(
                &lab,
                "item.update",
                json!({
                    "itemid":fixture["http_parent"],"timeout":timeout
                }),
            )
            .await;
        }
        let preview = draft_plan(&app, "template rights drift").await;
        let rights = |permission| {
            json!({
                "usrgrpid":fixture["admin_group"],
                "templategroup_rights":[{"id":fixture["template_group"],"permission":permission}]
            })
        };
        change(&lab, "usergroup.update", rights(0)).await;
        let (_, refused) = confirm(&app, &preview).await;
        assert_ne!(refused["state"], "verified");
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        change(&lab, "usergroup.update", rights(2)).await;
    }
    for (method, edit, restore) in [
        (
            "host.update",
            json!({"hostid":target_host,"status":1}),
            json!({"hostid":target_host,"status":0}),
        ),
        (
            "role.update",
            json!({"roleid":fixture["admin_role"],"rules":{"actions":[{"name":"edit_dashboards","status":0}]}}),
            json!({"roleid":fixture["admin_role"],"rules":{"actions":[{"name":"edit_dashboards","status":1}]}}),
        ),
    ] {
        let preview = draft_plan(&app, method).await;
        change(&lab, method, edit).await;
        let (_, refused) = confirm(&app, &preview).await;
        change(&lab, method, restore).await;
        assert_ne!(refused["state"], "verified");
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    }
    let preview = draft_plan(&app, "private Create and reconciliation").await;
    let lose_response = fixture["reference_ack"] != true;
    lab.drop_response.store(lose_response, Ordering::SeqCst);
    let (status, unknown) = confirm(&app, &preview).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        unknown["state"],
        if lose_response {
            "unknown_outcome"
        } else {
            "verified"
        }
    );
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
    assert_eq!(confirm(&app, &preview).await.0, StatusCode::NOT_FOUND);
    lab.hide_copy.store(false, Ordering::SeqCst);
    app.reopen().await;
    connect(&app).await;
    let reconcile = format!(
        "/api/publication/journal/{}/reconcile",
        as_str(&preview["plan"]["plan_id"])
    );
    for _ in 0..if lose_response { 2 } else { 0 } {
        let (status, _) = app.call("POST", &reconcile, Some(json!({}))).await;
        assert_eq!(status, StatusCode::OK, "read-only reconciliation");
    }
    let (status, links) = app.call("GET", &format!("{root}/deployments"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
    assert_eq!(links["recovery"], json!([]));
    let id = as_str(&links["deployments"][0]["dashboard"]["dashboardid"]);
    assert_ne!(id, lab.source);
    let mut created = observer
        .dashboard_snapshot(&connection, id)
        .await
        .unwrap_or_else(|_| panic!("read-back"))
        .unwrap_or_else(|| panic!("created lab dashboard"));
    let raw = created.raw_api_document();
    assert_eq!(raw["name"], name);
    assert_eq!(raw["private"], "1");
    assert_eq!(raw["userid"], fixture["owner"]);
    assert_eq!(raw["users"], json!([]));
    assert_eq!(raw["userGroups"], json!([]));
    assert_eq!(raw["auto_start"], "1");
    assert_eq!(raw["display_period"], "30");
    assert_eq!(raw["pages"][0]["display_period"], "0");
    assert_eq!(raw["pages"][0]["name"], "");
    let mut actual = raw["pages"][0]["widgets"]
        .as_array()
        .unwrap_or_else(|| panic!("read-back widgets"))
        .clone();
    for widget in &mut actual {
        widget
            .as_object_mut()
            .unwrap_or_else(|| panic!("widget"))
            .remove("widgetid");
        widget["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .sort_by_cached_key(|field| field["name"].to_string());
    }
    for widgets in [&mut actual, &mut expected] {
        widgets.sort_by_cached_key(|widget| (widget["y"].to_string(), widget["x"].to_string()));
    }
    assert_eq!(actual, expected, "complete widget read-back");
    let (status, _) = app
        .call(
            "POST",
            &format!("{profile}/enable-writes"),
            Some(json!({"confirmed":true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let deployment = &links["deployments"][0]["deployment_id"];
    let update_url = format!("{root}/portable-publication/update-plan");
    for intent in [
        json!({"kind":"change_access","deployment_id":deployment,"access":{"private":false}}),
        json!({"kind":"update_created","deployment_id":deployment}),
    ] {
        let (status, rejected) = app
            .call(
                "POST",
                &update_url,
                Some(json!({
                    "connection_id":connection,"revision":imported.revision,"intent":intent
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(
            rejected["params"]["contract"],
            "update_portable_fixed_global_view_8_0_0"
        );
        assert!(rejected["handle"].is_null());
    }
    let mut other_bundle = imported.bundle.clone();
    let ProjectRoot::Dashboard(other) = &mut other_bundle.project.root else {
        panic!("dashboard draft");
    };
    let other_page = &mut other.pages[0];
    other_page.widgets.retain(
        |widget| matches!(widget, Widget::Zabbix { widget_type, .. } if widget_type == "clock"),
    );
    let [Widget::Zabbix { header, .. }] = other_page.widgets.as_mut_slice() else {
        panic!("independent clock");
    };
    *header = None;
    let other_page_id = other_page.id.clone();
    let other_draft = store
        .save_imported(other_bundle)
        .unwrap_or_else(|_| panic!("independent append source"));
    let (status, rejected) = app.call("POST", &format!("/api/drafts/{}/portable-publication/update-plan", other_draft.local_id),
        Some(json!({
            "connection_id":connection,"revision":other_draft.revision,
            "intent":{"kind":"append_page","dashboardid":id,
                "after_pageid":raw["pages"][0]["dashboard_pageid"],"source_page_id":other_page_id}
        }))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        rejected["params"]["contract"],
        "update_portable_fixed_global_view_8_0_0"
    );
    assert!(rejected["handle"].is_null());
    let after_refusals = observer
        .dashboard_snapshot(&connection, id)
        .await
        .unwrap_or_else(|_| panic!("target read"))
        .unwrap_or_else(|| panic!("target fixture"));
    assert_eq!(created.fingerprint(), after_refusals.fingerprint());
    let after = observer
        .dashboard_snapshot(&connection, &lab.source)
        .await
        .unwrap_or_else(|_| panic!("source read"))
        .unwrap_or_else(|| panic!("source fixture"));
    assert_eq!(original.fingerprint(), after.fingerprint());
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
    let append_operation = if append {
        let (after_append, operation) = super::super::portable_fixed_update::append_clock(
            &mut app,
            &lab,
            &observer,
            &connection,
            &imported.bundle,
            &imported.local_id,
            &links["deployments"][0],
            &created,
        )
        .await;
        created = after_append;
        Some(operation)
    } else {
        None
    };
    if update {
        use super::super::portable_fixed_update::{self, UpdateCase};
        portable_fixed_update::exercise(UpdateCase {
            app: &mut app,
            lab: &lab,
            observer: &observer,
            connection: &connection,
            local_id: &imported.local_id,
            revision: imported.revision,
            widgets,
            deployment: &links["deployments"][0],
            before: &created,
        })
        .await;
        let after_update = observer
            .dashboard_snapshot(&connection, &lab.source)
            .await
            .expect("source read after Update")
            .expect("source fixture after Update");
        assert_eq!(original.fingerprint(), after_update.fingerprint());
        if let Some(operation) = append_operation {
            let (_, before_reconcile) = app.call("GET", &format!("{root}/deployments"), None).await;
            assert_eq!(
                app.call(
                    "POST",
                    &format!("/api/publication/journal/{operation}/reconcile"),
                    Some(json!({}))
                )
                .await
                .0,
                StatusCode::OK
            );
            let (_, after_reconcile) = app.call("GET", &format!("{root}/deployments"), None).await;
            assert_eq!(
                before_reconcile["deployments"],
                after_reconcile["deployments"]
            );
            assert_eq!(after_reconcile["recovery"], json!([]));
            assert_eq!(lab.sends.load(Ordering::SeqCst), 3);
        }
    }
    proxy_task.abort();
}
