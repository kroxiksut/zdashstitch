// SPDX-License-Identifier: MIT OR Apache-2.0

use super::shared_graph_growth::expected_fields;
use super::*;
use zdashstitch_zabbix::canonical_document;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 lab and four isolated synthetic hosts"]
async fn lab_p5_04_shared_mixed_growth_http() {
    let mut run = start_fixture().await;
    let name = format!("ZDS mixed shared growth {}", run.fixture.tag);
    let (initial, _, _) = graph_and_cards_draft(&run, 2, BASELINE, Sharing::Separate, &name).await;
    let mut bundle = initial.bundle;
    let ProjectRoot::Dashboard(root) = &mut bundle.project.root else {
        panic!("dashboard")
    };
    let mut pinned = root.pages[0].clone();
    pinned.id = "pinned".into();
    pinned.name = "Pinned".into();
    pinned.widgets.truncate(1);
    let Widget::Graph { series, .. } = &mut root.pages[0].widgets[0] else {
        panic!("graph")
    };
    series.truncate(1);
    series[0].hosts.selection = Selection::All;
    series[0].hosts.slot_id = None;
    let mut details = root.pages[0].clone();
    details.id = "details".into();
    details.name = "Details".into();
    let Widget::Graph { series, .. } = &mut details.widgets[0] else {
        panic!("graph")
    };
    series[0].metric.catalog = "cards".into();
    root.pages.extend([details, pinned]);
    let store = OfflineDashboardStore::new(run.app.storage.path().to_path_buf());
    let mut draft = store.save_imported(bundle).expect("save mixed dashboard");
    let hosts = run
        .fixture
        .hosts
        .iter()
        .chain(run.fixture.replacement_host.iter())
        .chain(&run.fixture.additional_hosts)
        .collect::<Vec<_>>();
    assert_eq!(hosts.len(), 4);
    let [graph_ids, card_ids] = ["zds.au.graph", "zds.au.item"].map(|key| {
        hosts
            .iter()
            .map(|host| host.items[key].itemid.clone())
            .collect::<Vec<_>>()
    });
    let ids = graph_ids
        .iter()
        .chain(&card_ids)
        .cloned()
        .collect::<Vec<_>>();
    let service = run.app.connections.service().expect("connections");
    let guard = service.lock().await;
    let items = guard
        .reader()
        .expect("reader")
        .items_by_ids(&ids)
        .await
        .expect("items");
    drop(guard);
    let selections = [
        ((0, 0), &graph_ids),
        ((0, 1), &card_ids),
        ((1, 0), &card_ids),
        ((1, 1), &card_ids),
        ((2, 0), &graph_ids),
    ];
    for (address, items_at_address) in selections {
        bind_sources_for(
            &run.app,
            &draft.local_id,
            draft.revision,
            &items_at_address[..2],
            &items,
            None,
            address,
        )
        .await;
    }

    let root = format!("/api/drafts/{}", draft.local_id);
    let links = format!("{root}/deployments");
    let mut original = expected_dashboard(
        &run.proxy,
        &name,
        &[
            graph_ids[0].clone(),
            graph_ids[1].clone(),
            card_ids[0].clone(),
            card_ids[1].clone(),
        ],
        BASELINE,
    );
    let mut detail = original["pages"][0].clone();
    detail["name"] = json!("Details");
    detail["widgets"][0]["fields"][1]["value"] = json!(card_ids[0]);
    detail["widgets"][0]["fields"][3]["value"] = json!(card_ids[1]);
    let mut pinned = original["pages"][0].clone();
    pinned["name"] = json!("Pinned");
    pinned["widgets"]
        .as_array_mut()
        .expect("pinned widgets")
        .truncate(1);
    original["pages"]
        .as_array_mut()
        .expect("pages")
        .extend([detail, pinned]);
    let (status, create) = run
        .app
        .call(
            "POST",
            &format!("{root}/portable-publication/plan"),
            Some(json!({
                "connection_id":run.connection, "revision":draft.revision,"name":name
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", create["code"]);
    run.proxy.expect_write("dashboard.create", original, false);
    let result = confirm_plan(&run.app, &root, &create, Some(&name)).await;
    assert_eq!(result["state"], "verified", "{}", result["code"]);
    let deployment = plan_id(&create);
    let (_, deployed) = run.app.call("GET", &links, None).await;
    let dashboardid = deployed["deployments"][0]["dashboard"]["dashboardid"]
        .as_str()
        .expect("dashboard ID");
    let mut deployment_pages = deployed["deployments"][0]["dashboard"]["pages"].clone();
    let update_url = format!("{root}/portable-publication/update-plan");
    for index in 2..4 {
        let writes = run.proxy.writes();
        let page = format!(
            "/api/library/offline-dashboards/{}/pages/page",
            draft.local_id
        );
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
        let mut growth = json!({"expected_revision":draft.revision,"role_id":"targets","operation":{"kind":"shared"}});
        let growth_url = format!("{page}/role-growth");
        let (status, review) = run
            .app
            .editor_call(&growth_url, token, growth.clone())
            .await;
        assert_eq!(status, StatusCode::OK, "{}", review["code"]);
        let affected = review["preview"]["pages"]
            .as_array()
            .expect("affected pages");
        assert_eq!(affected.len(), 2);
        for page in affected {
            assert_eq!(page["widgets"][0]["added_rows"], 1);
            assert_eq!(page["widgets"][1]["added_cards"], 1);
            assert_eq!(page["widgets"][1]["placement_changes"], false);
        }
        let new_slot = review["preview"]["added_slot"].as_str().expect("new slot");
        growth["confirmation"] = review["preview"]["fingerprint"].clone();
        assert_eq!(
            run.app.editor_call(&growth_url, token, growth).await.0,
            StatusCode::OK
        );
        assert_eq!(
            run.app
                .editor_call(&format!("{page}/edit-session/release"), token, json!({}))
                .await
                .0,
            StatusCode::OK
        );
        draft = store
            .get(&draft.local_id)
            .expect("draft load")
            .expect("draft");
        let intent = update_intent(&run, &draft, deployment);
        for (address, items_at_address) in selections.into_iter().take(3) {
            bind_growth_slot(
                &run.app,
                &draft,
                &items,
                &items_at_address[index],
                address,
                index,
            )
            .await;
        }
        let (status, missing) = run
            .app
            .call("POST", &update_url, Some(intent.clone()))
            .await;
        assert_ne!(
            status,
            StatusCode::OK,
            "every new address must be confirmed"
        );
        assert!(missing.get("handle").is_none());
        bind_growth_slot(&run.app, &draft, &items, &card_ids[index], (1, 1), index).await;
        if index == 2 {
            reject_pre_send_faults(&run, &root, &update_url, &intent, writes).await;
        } else {
            check_retention(&run, &update_url, &intent, deployment, writes).await;
        }
        let (status, plan) = run.app.call("POST", &update_url, Some(intent)).await;
        assert_eq!(status, StatusCode::OK, "{}", plan["code"]);
        assert_eq!(plan["plan"]["write_requests"], 1);
        let changes = plan["plan"]["changes"].as_array().expect("preview changes");
        assert_eq!(
            changes
                .iter()
                .filter(|change| change["kind"] == "add_widget")
                .count(),
            2
        );
        assert_eq!(
            changes
                .iter()
                .filter(|change| change["kind"] == "unchanged_widget")
                .count(),
            index * 2 + 1
        );
        let mut expected = read_dashboard(&run.app, &run.connection, dashboardid).await;
        let mut patch = Vec::new();
        for (p, mapped) in deployment_pages
            .as_array()
            .expect("mapped pages")
            .iter()
            .enumerate()
        {
            let mut page_patch = json!({"dashboard_pageid":mapped["dashboard_pageid"]});
            if p < 2 {
                let old = mapped["widgets"].as_array().expect("old widgets");
                let widgets = expected["pages"][p]["widgets"]
                    .as_array_mut()
                    .expect("remote widgets");
                let graph = widgets
                    .iter_mut()
                    .find(|widget| widget["widgetid"] == old[0]["widgetid"])
                    .expect("retained graph");
                let ids = if p == 0 { &graph_ids } else { &card_ids };
                let fields = expected_fields(&ids[..=index]);
                graph["fields"] = json!(fields);
                let mut card = widgets
                    .iter()
                    .find(|widget| widget["widgetid"] == old[1]["widgetid"])
                    .expect("retained card")
                    .clone();
                card.as_object_mut().expect("card").remove("widgetid");
                card["x"] = json!((18 + 12 * index).to_string());
                card["fields"][0]["value"] = json!(card_ids[index]);
                let mut updates = vec![json!({"widgetid":old[0]["widgetid"],"fields":fields})];
                updates.extend(
                    old.iter()
                        .skip(1)
                        .map(|widget| json!({"widgetid":widget["widgetid"]})),
                );
                updates.push(card.clone());
                page_patch["widgets"] = json!(updates);
                widgets.push(card);
            }
            patch.push(page_patch);
        }
        let lost = index == 3;
        run.proxy.expect_write(
            "dashboard.update",
            json!({"dashboardid":dashboardid,"pages":patch}),
            lost,
        );
        let operation = plan_id(&plan);
        let result = confirm_plan(&run.app, &root, &plan, None).await;
        if lost {
            assert_eq!(result["state"], "unknown_outcome", "{}", result["code"]);
            check_journal(&run.app, operation, "unknown_outcome", 1);
            let connection = format!("/api/connections/{}", run.connection);
            assert_eq!(
                run.app
                    .call("POST", &format!("{connection}/disconnect"), Some(json!({})))
                    .await
                    .0,
                StatusCode::OK
            );
            run.app.reopen().await;
            run.proxy.hide_reads.store(false, Ordering::SeqCst);
            assert_eq!(
                run.app
                    .call(
                        "POST",
                        &format!("{connection}/connect"),
                        Some(json!({"secret":env("ZDS_MIXED_AU_PASSWORD")}))
                    )
                    .await
                    .0,
                StatusCode::OK
            );
            reconcile(&run.app, &run.proxy, operation, writes + 1).await;
            check_journal(&run.app, operation, "reconciled_verified", 1);
        } else {
            assert_eq!(result["state"], "verified", "{}", result["code"]);
            check_journal(&run.app, operation, "verified", 1);
        }
        let (_, updated) = run.app.call("GET", &links, None).await;
        let updated = &updated["deployments"][0];
        assert_eq!(updated["last_operation_id"], operation);
        assert_eq!(updated["source_revision"], draft.revision);
        let pages = &updated["dashboard"]["pages"];
        for p in 0..2 {
            let old = deployment_pages[p]["widgets"]
                .as_array()
                .expect("old mapping");
            let new = pages[p]["widgets"].as_array().expect("new mapping");
            assert_eq!(new.len(), old.len() + 1);
            assert!(new.starts_with(old));
            let created = new.last().expect("new card");
            assert_eq!(created["slot_id"], new_slot);
            expected["pages"][p]["widgets"]
                .as_array_mut()
                .expect("expected widgets")
                .last_mut()
                .expect("new expected card")["widgetid"] = created["widgetid"].clone();
        }
        assert_eq!(pages[2], deployment_pages[2]);
        let observed = read_dashboard(&run.app, &run.connection, dashboardid).await;
        assert_eq!(canonical_document(&observed), canonical_document(&expected));
        assert_eq!(observed["userid"], run.fixture.userid);
        assert_eq!(observed["private"], "1");
        assert_eq!(observed["users"], json!([]));
        assert_eq!(observed["userGroups"], json!([]));
        assert_eq!(run.proxy.writes(), writes + 1);
        deployment_pages = pages.clone();
    }
    run.proxy_task.abort();
}

async fn check_retention(
    run: &RunningFixture,
    url: &str,
    intent: &Value,
    deployment: &str,
    writes: usize,
) {
    let path = run.app.storage.path().join("deployments/typed-v2.json");
    let original = std::fs::read(&path).expect("durable link");
    let mut legacy: Value = serde_json::from_slice(&original).expect("legacy link");
    let last = legacy[0]["state"]["last_operation_id"]
        .as_str()
        .expect("last update")
        .to_owned();
    legacy[0]
        .as_object_mut()
        .expect("link")
        .remove("mixed_title_baseline")
        .expect("baseline");
    std::fs::write(&path, serde_json::to_vec(&legacy).expect("legacy link"))
        .expect("write fixture");
    let (status, recovered) = run.app.call("POST", url, Some(intent.clone())).await;
    assert_eq!(status, StatusCode::OK, "{}", recovered["code"]);
    assert_eq!(run.proxy.writes(), writes);
    for operation in [deployment, &last] {
        std::fs::remove_file(
            run.app
                .storage
                .path()
                .join("journal")
                .join(format!("{operation}.jsonl")),
        )
        .expect("simulate removal after retention");
    }
    let (status, refused) = run.app.call("POST", url, Some(intent.clone())).await;
    std::fs::write(&path, original).expect("restore baseline");
    assert_ne!(status, StatusCode::OK);
    assert_eq!(
        refused["code"],
        "portable_shared_mixed_growth_missing_baseline"
    );
    assert_eq!(run.proxy.writes(), writes);
}
