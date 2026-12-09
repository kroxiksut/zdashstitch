// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 lab and three isolated synthetic hosts"]
async fn lab_p5_04_role_growth_then_repeated_title_update_http() {
    let mut run = start_fixture().await;
    let name = format!("ZDS growth and title {}", run.fixture.tag);
    let (start, mut ids, mut items) =
        graph_and_cards_draft(&run, 2, BASELINE, Sharing::Full, &name).await;
    let added_item = run
        .fixture
        .replacement_host
        .as_ref()
        .expect("third synthetic host")
        .items["zds.au.item"]
        .itemid
        .clone();
    let service = run.app.connections.service().expect("connections");
    let guard = service.lock().await;
    let mut added_details = guard
        .reader()
        .expect("live reader")
        .items_by_ids(std::slice::from_ref(&added_item))
        .await
        .expect("third metric");
    assert_eq!(added_details.len(), 1);
    assert_eq!(added_details[0].itemid, added_item);
    items.append(&mut added_details);
    ids.push(added_item);
    drop(guard);

    let local = format!("/api/library/offline-dashboards/{}", start.local_id);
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
    let mut body = json!({"expected_revision":start.revision,"role_id":"targets","operation":{"kind":"shared"}});
    let (status, checked) = run.app.editor_call(&growth_url, token, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{}", checked["code"]);
    let preview = &checked["preview"];
    assert!(checked.get("page").is_none());
    assert_eq!(preview["role_id"], "targets");
    assert_eq!(preview["pages"].as_array().map(Vec::len), Some(1));
    assert_eq!(preview["pages"][0]["id"], "page");
    assert_eq!(
        preview["pages"][0]["widgets"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(preview["pages"][0]["widgets"][0]["id"], "repeated");
    assert_eq!(preview["pages"][0]["widgets"][0]["added_cards"], 1);
    assert_eq!(
        preview["pages"][0]["widgets"][0]["placement_changes"],
        false
    );
    let added_slot = preview["added_slot"].as_str().expect("added slot");
    let slots = [SLOTS[0], SLOTS[1], added_slot];
    body["confirmation"] = preview["fingerprint"].clone();
    let (status, committed) = run.app.editor_call(&growth_url, token, body).await;
    assert_eq!(status, StatusCode::OK, "{}", committed["code"]);
    assert_eq!(committed["page"]["composition"]["instance_count"], 4);
    assert_eq!(committed["page"]["composition"]["source_count"], 5);
    assert_eq!(run.proxy.writes(), 0);

    reopen_for_title_update(&mut run).await;
    let (status, reopened) = run.app.call("GET", &local, None).await;
    assert_eq!(status, StatusCode::OK, "{}", reopened["code"]);
    let mut draft: OfflineDashboard = serde_json::from_value(reopened).expect("reopened dashboard");
    assert_eq!(draft.revision, start.revision + 1);
    assert_eq!(draft.bundle.catalogs, start.bundle.catalogs);
    assert_eq!(draft.bundle.project.root, start.bundle.project.root);
    assert_eq!(
        draft.bundle.project.roles["targets"]
            .slots
            .as_deref()
            .expect("saved slots"),
        slots
    );

    confirm_sources(&run.app, &draft, &ids, &items).await;
    let root = format!("/api/drafts/{}", draft.local_id);
    let (status, create) = run.app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":run.connection, "revision":draft.revision, "name":name, "create_another":false
    }))).await;
    assert_eq!(status, StatusCode::OK, "{}", create["code"]);
    let mut expected = expected_dashboard(&run.proxy, &name, &ids, BASELINE);
    run.proxy
        .expect_write("dashboard.create", expected.clone(), false);
    let created = confirm_plan(&run.app, &root, &create, Some(&name)).await;
    assert_eq!(created["state"], "verified", "{}", created["code"]);
    assert_eq!(run.proxy.writes(), 1);
    let deployment = plan_id(&create);
    let links = format!("{root}/deployments");
    let original =
        verify_read_back_for_slots(&run, &links, &draft, deployment, &expected, &slots).await;
    let dashboardid = original["dashboard"]["dashboardid"]
        .as_str()
        .expect("published dashboard");
    let mut snapshot = read_dashboard(&run.app, &run.connection, dashboardid).await;
    let mapped_page = &original["dashboard"]["pages"][0];
    let update_url = format!("{root}/portable-publication/update-plan");

    for (index, title) in [NEW_GRAPH_TITLE, NEXT_GRAPH_TITLE].into_iter().enumerate() {
        draft = edit_page(&run.app, &draft, title, CARDS, 18).await;
        confirm_sources(&run.app, &draft, &ids, &items).await;
        let (status, plan) = run
            .app
            .call(
                "POST",
                &update_url,
                Some(update_intent(&run, &draft, deployment)),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{}", plan["code"]);
        assert_eq!(plan["plan"]["write_requests"], 1);
        let fields = mapped_page["widgets"]
            .as_array()
            .expect("mapped widgets")
            .iter()
            .map(|widget| {
                if widget["logical_id"] == "graph" {
                    json!({"widgetid":widget["widgetid"],"name":title})
                } else {
                    json!({"widgetid":widget["widgetid"]})
                }
            })
            .collect::<Vec<_>>();
        run.proxy.expect_write(
            "dashboard.update",
            json!({
                "dashboardid":dashboardid,
                "pages":[{"dashboard_pageid":mapped_page["dashboard_pageid"],"widgets":fields}]
            }),
            false,
        );
        let verified = confirm_plan(&run.app, &root, &plan, None).await;
        assert_eq!(verified["state"], "verified", "{}", verified["code"]);
        let operation = plan_id(&plan);
        assert_eq!(run.proxy.writes(), index + 2);
        check_journal(&run.app, operation, "verified", 1);
        expected["pages"][0]["widgets"][0]["name"] = json!(title);
        let updated =
            verify_read_back_for_slots(&run, &links, &draft, operation, &expected, &slots).await;
        assert_eq!(updated["deployment_id"], deployment);
        assert_eq!(
            updated["dashboard"]["pages"],
            original["dashboard"]["pages"]
        );
        let graph = snapshot["pages"][0]["widgets"]
            .as_array_mut()
            .expect("widgets")
            .iter_mut()
            .find(|widget| widget["type"] == "svggraph")
            .expect("graph");
        graph["name"] = json!(title);
        assert_eq!(
            read_dashboard(&run.app, &run.connection, dashboardid).await,
            snapshot
        );

        if index == 0 {
            reopen_for_title_update(&mut run).await;
            let (status, reopened) = run.app.call("GET", &links, None).await;
            assert_eq!(status, StatusCode::OK, "{}", reopened["code"]);
            assert_eq!(reopened["deployments"], json!([updated]));
        }
    }
    assert_eq!(run.proxy.writes(), 3);
    run.proxy_task.abort();
}

async fn reopen_for_title_update(run: &mut RunningFixture) {
    let path = format!("/api/connections/{}", run.connection);
    let (status, disconnected) = run
        .app
        .call("POST", &format!("{path}/disconnect"), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{}", disconnected["code"]);
    run.app.reopen().await;
    let (status, connected) = run
        .app
        .call(
            "POST",
            &format!("{path}/connect"),
            Some(json!({"secret":env("ZDS_MIXED_AU_PASSWORD")})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", connected["code"]);
    assert_eq!(connected["profile"]["mode"], "read_only");
    let (status, enabled) = run
        .app
        .call(
            "POST",
            &format!("{path}/enable-writes"),
            Some(json!({"confirmed":true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", enabled["code"]);
}
