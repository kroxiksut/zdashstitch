// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use zdashstitch_core::formats::{MetricOrigin, MetricSelector, ProjectRoot, Selection, Widget};

#[path = "lab_p5_04_shared_graph_growth.rs"]
mod shared_graph_growth;
#[path = "lab_p5_04_shared_mixed_growth.rs"]
mod shared_mixed_growth;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 lab and four isolated synthetic hosts"]
async fn lab_p5_04_published_role_growth_http() {
    published_role_growth(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 lab with four live isolated LLD hosts"]
async fn lab_p5_04_published_lld_growth_http() {
    published_role_growth(true).await;
}

async fn published_role_growth(lld: bool) {
    let mut run = start_fixture().await;
    assert_eq!(lld, run.fixture.lld_growth.is_some());
    for lose_response in [false, true] {
        let name = format!(
            "ZDS published {} growth {} {lose_response}",
            if lld { "LLD" } else { "role" },
            run.fixture.tag
        );
        let previous_writes = run.proxy.writes();
        let (initial, mut ids, mut items) =
            graph_and_cards_draft(&run, 2, BASELINE, Sharing::Full, &name).await;
        let mut bundle = initial.bundle;
        if let Some(fixture) = &run.fixture.lld_growth {
            let catalog = bundle.catalogs.get_mut("cards").expect("catalog");
            catalog.source.template_uuid = Some(fixture.template_uuid.clone());
            let metric = &mut catalog.metrics[0];
            metric.origin = MetricOrigin::LldPrototype;
            metric.uuid = Some(fixture.prototype_uuid.clone());
            metric.selector = MetricSelector::Key(fixture.prototype_key.clone());
            items = read_growth_items(&run, &fixture.itemids[..2]).await;
            ids = fixture.itemids[..2]
                .iter()
                .cycle()
                .take(4)
                .cloned()
                .collect();
            assert_ne!(
                items[0].key, items[1].key,
                "distinct concrete discovery keys"
            );
        }
        let ProjectRoot::Dashboard(root) = &mut bundle.project.root else {
            panic!("dashboard");
        };
        let Widget::Graph { series, .. } = &mut root.pages[0].widgets[0] else {
            panic!("graph");
        };
        series.truncate(1);
        series[0].hosts.selection = Selection::All;
        series[0].hosts.slot_id = None;
        let mut draft = OfflineDashboardStore::new(run.app.storage.path().to_path_buf())
            .save_imported(bundle)
            .expect("save dashboard using the whole role");
        confirm_sources(&run.app, &draft, &ids, &items).await;
        let root = format!("/api/drafts/{}", draft.local_id);
        let links = format!("{root}/deployments");
        let (status, create) = run.app.call(
            "POST", &format!("{root}/portable-publication/plan"), Some(json!({
                "connection_id":run.connection, "revision":draft.revision, "name":name, "create_another":false
            })),
        ).await;
        assert_eq!(status, StatusCode::OK, "{}", create["code"]);
        let expected = expected_dashboard(&run.proxy, &name, &ids, BASELINE);
        run.proxy
            .expect_write("dashboard.create", expected.clone(), false);
        assert_eq!(
            confirm_plan(&run.app, &root, &create, Some(&name)).await["state"],
            "verified"
        );
        let deployment = plan_id(&create);
        let original = verify_read_back(&run, &links, &draft, deployment, &expected, 2).await;
        let dashboardid = original["dashboard"]["dashboardid"]
            .as_str()
            .expect("linked ID");
        let before = read_dashboard(&run.app, &run.connection, dashboardid).await;

        let old_revision = draft.revision;
        let local = format!("/api/library/offline-dashboards/{}", draft.local_id);
        let page = format!("{local}/pages/page");
        let growth_url = format!("{page}/role-growth");
        let (status, lease) = run
            .app
            .call(
                "POST",
                &format!("{page}/edit-session"),
                Some(json!({"take_over":false})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{}", lease["code"]);
        let token = lease["token"].as_str().expect("editor lease");
        let mut body = json!({"expected_revision":old_revision,"role_id":"targets","operation":{"kind":"shared"}});
        let (status, review) = run.app.editor_call(&growth_url, token, body.clone()).await;
        assert_eq!(status, StatusCode::OK, "{}", review["code"]);
        assert!(review.get("page").is_none());
        let preview = &review["preview"];
        assert_eq!(
            preview["pages"][0]["widgets"],
            json!([
                {"id":"graph","name":"Graph","added_rows":1,"added_cards":0,"placement_changes":false},
                {"id":"repeated","name":CARDS,"added_rows":0,"added_cards":1,"placement_changes":false},
            ])
        );
        let added_slot = preview["added_slot"].as_str().expect("added slot");
        let slots = [SLOTS[0], SLOTS[1], added_slot];
        body["confirmation"] = preview["fingerprint"].clone();
        let (status, committed) = run.app.editor_call(&growth_url, token, body.clone()).await;
        assert_eq!(status, StatusCode::OK, "{}", committed["code"]);
        assert_eq!(committed["page"]["composition"]["source_count"], 6);
        let (status, stale) = run.app.editor_call(&growth_url, token, body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{}", stale["code"]);
        let (status, released) = run
            .app
            .editor_call(&format!("{page}/edit-session/release"), token, json!({}))
            .await;
        assert_eq!(status, StatusCode::OK, "{}", released["code"]);
        let (status, saved) = run.app.call("GET", &local, None).await;
        assert_eq!(status, StatusCode::OK, "{}", saved["code"]);
        draft = serde_json::from_value(saved).expect("updated local dashboard");
        assert_eq!(draft.revision, old_revision + 1);
        let update_path = format!("{root}/portable-publication/update-plan");
        let intent = update_intent(&run, &draft, deployment);
        let mut stale_intent = intent.clone();
        stale_intent["revision"] = json!(old_revision);
        let (status, stale) = run.app.call("POST", &update_path, Some(stale_intent)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{}", stale["code"]);
        let (status, missing) = run
            .app
            .call("POST", &update_path, Some(intent.clone()))
            .await;
        assert_ne!(status, StatusCode::OK, "missing new addresses");
        assert!(missing.get("handle").is_none());
        assert_eq!(run.proxy.writes(), previous_writes + 1);

        let third = growth_item_id(&run, 2);
        let added = read_growth_items(&run, std::slice::from_ref(third)).await;
        assert_eq!(added.len(), 1);
        items.extend(added);
        let desired_ids = [ids[0].clone(), ids[1].clone(), third.clone()];
        bind_growth_slot(&run.app, &draft, &items, third, (0, 0), 2).await;
        let (status, missing) = run
            .app
            .call("POST", &update_path, Some(intent.clone()))
            .await;
        assert_ne!(status, StatusCode::OK, "card confirmation is independent");
        assert!(missing.get("handle").is_none());
        bind_growth_slot(&run.app, &draft, &items, third, (0, 1), 2).await;

        if !lose_response {
            reject_pre_send_faults(&run, &root, &update_path, &intent, previous_writes + 1).await;
            if lld {
                reject_stale_discovery(&run, &root, &update_path, &intent).await;
            }
            assert_eq!(
                read_dashboard(&run.app, &run.connection, dashboardid).await,
                before
            );
        }
        let (status, plan) = run
            .app
            .call("POST", &update_path, Some(intent.clone()))
            .await;
        assert_eq!(status, StatusCode::OK, "{}", plan["code"]);
        assert_eq!(plan["plan"]["write_requests"], 1);
        let changes = plan["plan"]["changes"]
            .as_array()
            .expect("published growth changes");
        assert_eq!(changes.len(), 3);
        assert_eq!(changes[0]["name"], "ds.0.itemids.2");
        assert_eq!(changes[1]["kind"], "add_widget");
        assert_eq!(changes[1]["name"], CARDS);
        assert_eq!(changes[2]["name"], "itemid.0");
        assert_eq!(changes[0]["after"], changes[2]["after"]);
        assert!(
            changes[0]["after"]
                .as_str()
                .is_some_and(|text| text.contains(" / "))
        );

        let mut expected = expected_dashboard(
            &run.proxy,
            &name,
            &[
                ids[0].clone(),
                ids[1].clone(),
                desired_ids[0].clone(),
                desired_ids[1].clone(),
                desired_ids[2].clone(),
            ],
            BASELINE,
        );
        expected["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .expect("graph fields")
            .extend([
                json!({"type":"4","name":"ds.0.itemids.2","value":third}),
                json!({"type":"1","name":"ds.0.color.2","value":"00B85C"}),
            ]);
        let mapped = &original["dashboard"]["pages"][0];
        let old = &mapped["widgets"];
        run.proxy.expect_write("dashboard.update",json!({
            "dashboardid": dashboardid,
            "pages":[{"dashboard_pageid":mapped["dashboard_pageid"],"widgets":[
                {"widgetid":old[0]["widgetid"],"fields":expected["pages"][0]["widgets"][0]["fields"]},
                {"widgetid":old[1]["widgetid"]},
                {"widgetid":old[2]["widgetid"]},
                expected["pages"][0]["widgets"][3],
            ]}]
        }), lose_response);
        let operation = plan_id(&plan);
        let report = confirm_plan(&run.app, &root, &plan, None).await;
        let state = if lose_response {
            assert_eq!(report["state"], "unknown_outcome", "{}", report["code"]);
            check_journal(&run.app, operation, "unknown_outcome", 1);
            let connection = format!("/api/connections/{}", run.connection);
            let (status, disconnected) = run
                .app
                .call("POST", &format!("{connection}/disconnect"), Some(json!({})))
                .await;
            assert_eq!(status, StatusCode::OK, "{}", disconnected["code"]);
            run.app.reopen().await;
            let (status, pending) = run.app.call("GET", &links, None).await;
            assert_eq!(status, StatusCode::OK, "{}", pending["code"]);
            assert_eq!(pending["deployments"], json!([original]));
            assert_eq!(pending["recovery"][0]["operation_id"], operation);
            run.proxy.hide_reads.store(false, Ordering::SeqCst);
            let (status, connected) = run
                .app
                .call(
                    "POST",
                    &format!("{connection}/connect"),
                    Some(json!({"secret":env("ZDS_MIXED_AU_PASSWORD")})),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{}", connected["code"]);
            assert_eq!(connected["profile"]["mode"], "read_only");
            reconcile(&run.app, &run.proxy, operation, previous_writes + 2).await;
            enable_lab_writes(&run).await;
            "reconciled_verified"
        } else {
            assert_eq!(report["state"], "verified", "{}", report["code"]);
            "verified"
        };
        check_journal(&run.app, operation, state, 1);
        let updated =
            verify_read_back_for_slots(&run, &links, &draft, operation, &expected, &slots).await;
        assert_eq!(updated["deployment_id"], deployment);
        assert_eq!(updated["dashboard"]["dashboardid"], dashboardid);
        assert_eq!(
            updated["dashboard"]["pages"][0]["dashboard_pageid"],
            mapped["dashboard_pageid"]
        );
        let widgets = updated["dashboard"]["pages"][0]["widgets"]
            .as_array()
            .expect("four deployed widgets");
        assert_eq!(&widgets[..3], old.as_array().expect("original IDs"));
        assert_eq!(widgets[3]["slot_id"], added_slot);
        let (status, repeat) = run.app.call("POST", &update_path, Some(intent)).await;
        assert_ne!(status, StatusCode::OK, "linked growth must not repeat");
        assert!(repeat.get("handle").is_none());
        assert_eq!(run.proxy.writes(), previous_writes + 2);
        if !lose_response {
            // Exercise a link created before growing a role persisted the next
            // bundle proof. Its verified 2-to-3 journal record still exists.
            let path = run
                .app
                .storage
                .path()
                .join("deployments")
                .join("typed-v2.json");
            let mut stored: Value =
                serde_json::from_slice(&std::fs::read(&path).expect("deployment storage"))
                    .expect("deployed links");
            let entries = stored.as_array_mut().expect("deployment entries");
            let entry = entries
                .iter_mut()
                .find(|entry| entry["state"]["deployment_id"] == deployment)
                .expect("linked deployment");
            assert!(
                entry
                    .as_object_mut()
                    .expect("stored deployment")
                    .remove("mixed_title_baseline")
                    .is_some()
            );
            std::fs::write(&path, serde_json::to_vec(&stored).expect("serialize links"))
                .expect("write legacy-link fixture");
        }
        grow_to_four(
            &mut run,
            draft,
            &name,
            &slots,
            &desired_ids,
            &updated,
            !lose_response,
        )
        .await;
    }
    run.proxy_task.abort();
}

fn growth_item_id(run: &RunningFixture, index: usize) -> &String {
    if let Some(fixture) = &run.fixture.lld_growth {
        return &fixture.itemids[index];
    }
    let host = match index {
        2 => run.fixture.replacement_host.as_ref(),
        3 => run.fixture.additional_hosts.first(),
        _ => None,
    }
    .expect("growth fixture host");
    &host.items["zds.au.item"].itemid
}

async fn read_growth_items(
    run: &RunningFixture,
    ids: &[String],
) -> Vec<zdashstitch_zabbix::ItemDetails> {
    let service = run.app.connections.service().expect("connections");
    let guard = service.lock().await;
    guard
        .reader()
        .expect("live reader")
        .items_by_ids(ids)
        .await
        .expect("growth items")
}

async fn reject_stale_discovery(run: &RunningFixture, root: &str, path: &str, intent: &Value) {
    let writes = run.proxy.writes();
    for fault in [STALE_LLD_INSTANCE, MISSING_LLD_PARENT] {
        run.proxy.fault.store(fault, Ordering::SeqCst);
        let (status, rejected) = run.app.call("POST", path, Some(intent.clone())).await;
        run.proxy.fault.store(CLEAN, Ordering::SeqCst);
        assert_eq!(status, StatusCode::CONFLICT, "fault {fault}: {rejected}");
        assert!(rejected.get("handle").is_none());
        let (status, plan) = run.app.call("POST", path, Some(intent.clone())).await;
        assert_eq!(status, StatusCode::OK, "{}", plan["code"]);
        run.proxy.fault.store(fault, Ordering::SeqCst);
        let (status, rejected) = run
            .app
            .call(
                "POST",
                &format!("{root}/publication/confirm"),
                Some(json!({"handle":plan["handle"],"plan_id":plan_id(&plan),"confirmed":true})),
            )
            .await;
        run.proxy.fault.store(CLEAN, Ordering::SeqCst);
        assert_eq!(status, StatusCode::CONFLICT, "fault {fault}: {rejected}");
        assert_eq!(run.proxy.writes(), writes);
    }
}

async fn grow_to_four(
    run: &mut RunningFixture,
    mut draft: OfflineDashboard,
    name: &str,
    slots: &[&str],
    current: &[String; 3],
    updated: &Value,
    lose_response: bool,
) {
    let writes = run.proxy.writes();
    let original = &updated["dashboard"];
    let dashboardid = original["dashboardid"].as_str().expect("linked ID");
    let deployment = updated["deployment_id"].as_str().expect("deployment");
    let root = format!("/api/drafts/{}", draft.local_id);
    let links = format!("{root}/deployments");
    let local = format!("/api/library/offline-dashboards/{}", draft.local_id);
    let page = format!("{local}/pages/page");
    let growth_url = format!("{page}/role-growth");
    let (status, lease) = run
        .app
        .call(
            "POST",
            &format!("{page}/edit-session"),
            Some(json!({"take_over":false})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", lease["code"]);
    let token = lease["token"].as_str().expect("editor lease");
    let mut body = json!({"expected_revision":draft.revision,"role_id":"targets","operation":{"kind":"shared"}});
    let (status, review) = run.app.editor_call(&growth_url, token, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{}", review["code"]);
    assert_eq!(
        review["preview"]["pages"][0]["widgets"],
        json!([
            {"id":"graph","name":"Graph","added_rows":1,"added_cards":0,"placement_changes":false},
            {"id":"repeated","name":CARDS,"added_rows":0,"added_cards":1,"placement_changes":false},
        ])
    );
    let new_slot = review["preview"]["added_slot"]
        .as_str()
        .expect("added slot");
    let slots: Vec<_> = slots.iter().copied().chain([new_slot]).collect();
    body["confirmation"] = review["preview"]["fingerprint"].clone();
    let (status, committed) = run.app.editor_call(&growth_url, token, body).await;
    assert_eq!(status, StatusCode::OK, "{}", committed["code"]);
    assert_eq!(committed["page"]["composition"]["source_count"], 8);
    let (status, _) = run
        .app
        .editor_call(&format!("{page}/edit-session/release"), token, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, saved) = run.app.call("GET", &local, None).await;
    assert_eq!(status, StatusCode::OK, "{}", saved["code"]);
    draft = serde_json::from_value(saved).expect("grown draft");
    let update_path = format!("{root}/portable-publication/update-plan");
    let intent = update_intent(run, &draft, deployment);
    let fourth = growth_item_id(run, 3);
    let desired: Vec<_> = current.iter().cloned().chain([fourth.clone()]).collect();
    let service = run.app.connections.service().expect("connections");
    let guard = service.lock().await;
    let items = guard
        .reader()
        .expect("live reader")
        .items_by_ids(&desired)
        .await
        .expect("metrics");
    drop(guard);
    bind_growth_slot(&run.app, &draft, &items, fourth, (0, 0), 3).await;
    let (status, missing) = run
        .app
        .call("POST", &update_path, Some(intent.clone()))
        .await;
    assert_ne!(status, StatusCode::OK);
    assert!(missing.get("handle").is_none());
    assert_eq!(run.proxy.writes(), writes);
    bind_growth_slot(&run.app, &draft, &items, fourth, (0, 1), 3).await;
    if !lose_response {
        let before = read_dashboard(&run.app, &run.connection, dashboardid).await;
        reject_pre_send_faults(run, &root, &update_path, &intent, writes).await;
        assert_eq!(
            read_dashboard(&run.app, &run.connection, dashboardid).await,
            before
        );
    }
    let (status, plan) = run.app.call("POST", &update_path, Some(intent)).await;
    assert_eq!(status, StatusCode::OK, "{}", plan["code"]);
    assert_eq!(plan["plan"]["write_requests"], 1);
    assert_eq!(plan["plan"]["changes"][0]["name"], "ds.0.itemids.3");
    let mut expected = expected_dashboard(
        &run.proxy,
        name,
        &current[..2]
            .iter()
            .cloned()
            .chain(desired.iter().cloned())
            .collect::<Vec<_>>(),
        Geometry {
            card_positions: &[[18, 0], [30, 0], [42, 0], [54, 0]],
            ..BASELINE
        },
    );
    expected["pages"][0]["widgets"][0]["fields"]
        .as_array_mut()
        .expect("fields")
        .extend([
            json!({"type":"4","name":"ds.0.itemids.2","value":current[2]}),
            json!({"type":"1","name":"ds.0.color.2","value":"00B85C"}),
            json!({"type":"4","name":"ds.0.itemids.3","value":fourth}),
            json!({"type":"1","name":"ds.0.color.3","value":"BF00FF"}),
        ]);
    let mapped = &original["pages"][0];
    let old = mapped["widgets"].as_array().expect("widget IDs");
    let updates: Vec<_> = [json!({"widgetid":old[0]["widgetid"],"fields":expected["pages"][0]["widgets"][0]["fields"]})]
        .into_iter().chain(old[1..].iter().map(|card| json!({"widgetid":card["widgetid"]})))
        .chain([expected["pages"][0]["widgets"][4].clone()]).collect();
    run.proxy.expect_write(
        "dashboard.update",
        json!({
            "dashboardid":dashboardid,
            "pages":[{"dashboard_pageid":mapped["dashboard_pageid"],"widgets":updates}],
        }),
        lose_response,
    );
    let operation = plan_id(&plan);
    let report = confirm_plan(&run.app, &root, &plan, None).await;
    let state = if lose_response {
        assert_eq!(report["state"], "unknown_outcome", "{}", report["code"]);
        check_journal(&run.app, operation, "unknown_outcome", 1);
        let connection = format!("/api/connections/{}", run.connection);
        let (status, _) = run
            .app
            .call("POST", &format!("{connection}/disconnect"), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::OK);
        run.app.reopen().await;
        let (status, pending) = run.app.call("GET", &links, None).await;
        assert_eq!(status, StatusCode::OK, "{}", pending["code"]);
        assert_eq!(pending["deployments"], json!([updated]));
        assert_eq!(pending["recovery"][0]["operation_id"], operation);
        run.proxy.hide_reads.store(false, Ordering::SeqCst);
        let (status, _) = run
            .app
            .call(
                "POST",
                &format!("{connection}/connect"),
                Some(json!({"secret":env("ZDS_MIXED_AU_PASSWORD")})),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        reconcile(&run.app, &run.proxy, operation, writes + 1).await;
        enable_lab_writes(run).await;
        "reconciled_verified"
    } else {
        assert_eq!(report["state"], "verified", "{}", report["code"]);
        "verified"
    };
    check_journal(&run.app, operation, state, 1);
    let updated =
        verify_read_back_for_slots(run, &links, &draft, operation, &expected, &slots).await;
    assert_eq!(updated["deployment_id"], deployment);
    assert_eq!(updated["dashboard"]["dashboardid"], dashboardid);
    assert_eq!(
        updated["dashboard"]["pages"][0]["dashboard_pageid"],
        mapped["dashboard_pageid"]
    );
    let widgets = updated["dashboard"]["pages"][0]["widgets"]
        .as_array()
        .expect("five widget IDs");
    assert_eq!(&widgets[..4], old);
    assert_eq!(widgets[4]["slot_id"], new_slot);
    assert_eq!(run.proxy.writes(), writes + 1);
}

async fn enable_lab_writes(run: &RunningFixture) {
    let (status, enabled) = run
        .app
        .call(
            "POST",
            &format!("/api/connections/{}/enable-writes", run.connection),
            Some(json!({"confirmed":true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", enabled["code"]);
}

async fn bind_growth_slot(
    app: &App,
    draft: &OfflineDashboard,
    items: &[zdashstitch_zabbix::ItemDetails],
    itemid: &str,
    (page_index, widget_index): (usize, usize),
    index: usize,
) {
    let host = items
        .iter()
        .find(|row| row.itemid == itemid)
        .expect("fixture item");
    let root = format!("/api/drafts/{}", draft.local_id);
    let review = json!({"revision":draft.revision,"page_index":page_index,"widget_index":widget_index,
        "field_index":index,"hostid":host.hostid});
    let (status, observed) = app
        .call(
            "POST",
            &format!("{root}/portable-lld-review"),
            Some(review.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", observed["code"]);
    let (status, confirmed) = app
        .call(
            "POST",
            &format!("{root}/portable-lld-confirm"),
            Some(json!({
                "review":review,"itemid":itemid,"fingerprint":observed["fingerprint"],
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", confirmed["code"]);
}
