// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

#[path = "lab_p5_04_published_role_growth.rs"]
mod published_role_growth;
#[path = "lab_p5_04_role_growth_title_update.rs"]
mod role_growth_title_update;

const NEW_GRAPH_TITLE: &str = "Updated graph title";
const NEXT_GRAPH_TITLE: &str = "Updated graph title again";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 lab and three isolated synthetic hosts"]
async fn lab_p5_04_graph_repeated_cards_title_update_http() {
    let mut run = start_fixture().await;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("fixture clock")
        .as_millis();
    let connection_path = format!("/api/connections/{}", run.connection);
    let mut verified = Vec::new();
    for (count, lose_response) in [(2, false), (3, false), (2, true), (3, true)] {
        let name = format!(
            "ZDS mixed graph title {} {stamp} {count} {lose_response}",
            run.fixture.tag
        );
        let from = run.proxy.writes();
        let (mut draft, ids, items) =
            graph_and_cards_draft(&run, count, BASELINE, Sharing::Full, &name).await;
        let app = &run.app;
        confirm_sources(app, &draft, &ids, &items).await;
        let root = format!("/api/drafts/{}", draft.local_id);
        let links = format!("{root}/deployments");
        let (status, create) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
            "connection_id":run.connection, "revision":draft.revision, "name":name, "create_another":false
        }))).await;
        assert_eq!(status, StatusCode::OK, "{create}");
        let mut expected = expected_dashboard(&run.proxy, &name, &ids, BASELINE);
        run.proxy
            .expect_write("dashboard.create", expected.clone(), false);
        let result = confirm_plan(app, &root, &create, Some(&name)).await;
        assert_eq!(result["state"], "verified", "{result}");
        assert_eq!(run.proxy.writes(), from + 1);
        let deployment = plan_id(&create);
        let old_link = verify_read_back(&run, &links, &draft, deployment, &expected, count).await;
        let dashboardid = old_link["dashboard"]["dashboardid"]
            .as_str()
            .expect("lab dashboard ID");
        let before = read_dashboard(app, &run.connection, dashboardid).await;
        let update_path = format!("{root}/portable-publication/update-plan");

        if count == 2 && !lose_response {
            for (card_title, graph_width) in [("Other card title", 18), (CARDS, 20)] {
                draft = edit_page(app, &draft, NEW_GRAPH_TITLE, card_title, graph_width).await;
                confirm_sources(app, &draft, &ids, &items).await;
                let (status, rejected) = app
                    .call(
                        "POST",
                        &update_path,
                        Some(update_intent(&run, &draft, deployment)),
                    )
                    .await;
                assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
                assert!(rejected["handle"].is_null());
                assert_eq!(run.proxy.writes(), from + 1);
            }
        }
        draft = edit_page(app, &draft, NEW_GRAPH_TITLE, CARDS, 18).await;
        confirm_sources(app, &draft, &ids, &items).await;
        let intent = update_intent(&run, &draft, deployment);
        if count == 2 && !lose_response {
            reject_pre_send_faults(&run, &root, &update_path, &intent, from + 1).await;
            assert_eq!(
                read_dashboard(app, &run.connection, dashboardid).await,
                before
            );
        }

        let (status, plan) = app.call("POST", &update_path, Some(intent)).await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        assert_eq!(plan["plan"]["action"], "update_created", "{plan}");
        assert_eq!(plan["plan"]["write_requests"], 1, "{plan}");
        let operation = plan_id(&plan).to_owned();
        let page = &before["pages"][0];
        let widgets = page["widgets"].as_array().expect("published widgets");
        let ordered = old_link["dashboard"]["pages"][0]["widgets"]
            .as_array()
            .expect("slot mapping");
        let wire_widgets: Vec<_> = ordered
            .iter()
            .map(|mapping| {
                let widgetid = &mapping["widgetid"];
                let row = widgets
                    .iter()
                    .find(|row| row["widgetid"] == *widgetid)
                    .expect("mapped widget");
                if row["type"] == "svggraph" {
                    json!({"widgetid":widgetid,"name":NEW_GRAPH_TITLE})
                } else {
                    json!({"widgetid":widgetid})
                }
            })
            .collect();
        assert_eq!(wire_widgets[0]["name"], NEW_GRAPH_TITLE);
        assert!(
            wire_widgets[1..]
                .iter()
                .all(|widget| widget["name"].is_null())
        );
        run.proxy.expect_write(
            "dashboard.update",
            json!({
                "dashboardid":dashboardid,
                "pages":[{"dashboard_pageid":page["dashboard_pageid"],"widgets":wire_widgets}]
            }),
            lose_response,
        );
        let report = confirm_plan(app, &root, &plan, None).await;
        assert_eq!(run.proxy.writes(), from + 2);
        let state = if lose_response {
            assert_eq!(report["state"], "unknown_outcome", "{report}");
            check_journal(app, &operation, "unknown_outcome", 1);
            let (status, result) = app
                .call(
                    "POST",
                    &format!("{connection_path}/disconnect"),
                    Some(json!({})),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{result}");
            run.app.reopen().await;
            check_journal(&run.app, &operation, "unknown_outcome", 1);
            let (status, pending) = run.app.call("GET", &links, None).await;
            assert_eq!(status, StatusCode::OK, "{pending}");
            assert_eq!(pending["deployments"], json!([old_link]));
            assert_eq!(pending["recovery"].as_array().map(Vec::len), Some(1));
            assert_eq!(pending["recovery"][0]["operation_id"], operation);
            assert_eq!(pending["recovery"][0]["sends"], 1);
            run.proxy.hide_reads.store(false, Ordering::SeqCst);
            let (status, result) = run
                .app
                .call(
                    "POST",
                    &format!("{connection_path}/connect"),
                    Some(json!({
                        "secret":env("ZDS_MIXED_AU_PASSWORD")
                    })),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{result}");
            assert_eq!(result["profile"]["mode"], "read_only");
            reconcile(&run.app, &run.proxy, &operation, from + 2).await;
            "reconciled_verified"
        } else {
            assert_eq!(report["state"], "verified", "{report}");
            "verified"
        };
        check_journal(&run.app, &operation, state, 1);
        expected["pages"][0]["widgets"][0]["name"] = json!(NEW_GRAPH_TITLE);
        let link = verify_read_back(&run, &links, &draft, &operation, &expected, count).await;
        assert_eq!(link["deployment_id"], deployment);
        assert_eq!(link["dashboard"]["dashboardid"], dashboardid);
        assert_eq!(link["dashboard"]["pages"], old_link["dashboard"]["pages"]);
        let mut expected_snapshot = before;
        let graph = expected_snapshot["pages"][0]["widgets"]
            .as_array_mut()
            .expect("snapshot widgets")
            .iter_mut()
            .find(|row| row["type"] == "svggraph")
            .expect("graph");
        graph["name"] = json!(NEW_GRAPH_TITLE);
        let after = read_dashboard(&run.app, &run.connection, dashboardid).await;
        assert_eq!(after, expected_snapshot);
        if lose_response {
            let (status, result) = run
                .app
                .call(
                    "POST",
                    &format!("{connection_path}/enable-writes"),
                    Some(json!({
                        "confirmed":true
                    })),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{result}");
        }

        let app = &run.app;
        draft = edit_page(app, &draft, NEXT_GRAPH_TITLE, CARDS, 18).await;
        confirm_sources(app, &draft, &ids, &items).await;
        let (status, next) = app
            .call(
                "POST",
                &update_path,
                Some(update_intent(&run, &draft, deployment)),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{next}");
        let next_operation = plan_id(&next).to_owned();
        let wire_widgets: Vec<_> = ordered
            .iter()
            .enumerate()
            .map(|(index, mapping)| {
                let widgetid = &mapping["widgetid"];
                if index == 0 {
                    json!({"widgetid":widgetid,"name":NEXT_GRAPH_TITLE})
                } else {
                    json!({"widgetid":widgetid})
                }
            })
            .collect();
        run.proxy.expect_write(
            "dashboard.update",
            json!({
                "dashboardid":dashboardid,
                "pages":[{"dashboard_pageid":old_link["dashboard"]["pages"][0]["dashboard_pageid"],"widgets":wire_widgets}]
            }),
            false,
        );
        let report = confirm_plan(app, &root, &next, None).await;
        assert_eq!(report["state"], "verified", "{report}");
        assert_eq!(run.proxy.writes(), from + 3);
        check_journal(app, &next_operation, "verified", 1);
        expected["pages"][0]["widgets"][0]["name"] = json!(NEXT_GRAPH_TITLE);
        let next_link =
            verify_read_back(&run, &links, &draft, &next_operation, &expected, count).await;
        assert_eq!(next_link["deployment_id"], deployment);
        assert_eq!(next_link["dashboard"]["dashboardid"], dashboardid);
        assert_eq!(
            next_link["dashboard"]["pages"],
            old_link["dashboard"]["pages"]
        );
        let graph = expected_snapshot["pages"][0]["widgets"]
            .as_array_mut()
            .expect("snapshot widgets")
            .iter_mut()
            .find(|row| row["type"] == "svggraph")
            .expect("graph");
        graph["name"] = json!(NEXT_GRAPH_TITLE);
        assert_eq!(
            read_dashboard(app, &run.connection, dashboardid).await,
            expected_snapshot,
        );
        verified.push((links, next_link, next_operation));
    }
    let (status, result) = run
        .app
        .call(
            "POST",
            &format!("{connection_path}/disconnect"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    run.app.reopen().await;
    for (path, link, operation) in verified {
        let (status, reopened) = run.app.call("GET", &path, None).await;
        assert_eq!(status, StatusCode::OK, "{reopened}");
        assert_eq!(reopened["deployments"], json!([link]));
        assert_eq!(reopened["recovery"], json!([]));
        check_journal(&run.app, &operation, "verified", 1);
    }
    assert_eq!(run.proxy.writes(), 12);
    run.proxy_task.abort();
}

fn update_intent(run: &RunningFixture, draft: &OfflineDashboard, deployment: &str) -> Value {
    json!({
        "connection_id":run.connection,"revision":draft.revision,
        "intent":{"kind":"update_created","deployment_id":deployment}
    })
}

async fn confirm_sources(
    app: &App,
    draft: &OfflineDashboard,
    ids: &[String],
    items: &[zdashstitch_zabbix::ItemDetails],
) {
    let id = &draft.local_id;
    bind_sources(app, id, draft.revision, &ids[..2], items, None).await;
    bind_sources_for(app, id, draft.revision, &ids[2..], items, None, (0, 1)).await;
}

async fn edit_page(
    app: &App,
    draft: &OfflineDashboard,
    graph_title: &str,
    cards: &str,
    graph_width: u32,
) -> OfflineDashboard {
    let path = format!(
        "/api/library/offline-dashboards/{}/pages/page",
        draft.local_id
    );
    let (status, lease) = app
        .call(
            "POST",
            &format!("{path}/edit-session"),
            Some(json!({"take_over":false})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{lease}");
    let token = lease["token"].as_str().expect("editor lease");
    let metrics: Vec<_> = SLOTS[..2]
        .iter()
        .map(|slot| {
            json!({"catalog_id":"cards","metric_id":"probe",
               "hosts":{"role":"targets","selection":"slot","slot_id":slot}})
        })
        .collect();
    let (status, saved) = app.editor_call(&path, token, json!({
        "expected_revision":draft.revision,"page":{
            "name":"Metrics","catalogs":draft.catalog_versions,"roles":draft.bundle.project.roles,
            "widgets":[
                {"kind":"graph","widget_id":"graph","title":graph_title,"metrics":metrics,
                 "layout":{"mode":"fixed","x":0,"y":0,"w":graph_width,"h":4}},
                {"kind":"item_value","widget_id":"repeated","title":cards,"expansion":"widget_per_host",
                 "layout":{"mode":"auto","w":12,"h":4},
                 "metric":{"catalog_id":"cards","metric_id":"probe"},
                 "hosts":{"role":"targets","selection":"all"}}
            ]
        }
    })).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, released) = app
        .editor_call(&format!("{path}/edit-session/release"), token, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{released}");
    let saved = OfflineDashboardStore::new(app.storage.path().to_path_buf())
        .get(&draft.local_id)
        .expect("saved local draft")
        .expect("test draft");
    assert_eq!(saved.revision, draft.revision + 1);
    saved
}

async fn reject_pre_send_faults(
    run: &RunningFixture,
    root: &str,
    plan_path: &str,
    intent: &Value,
    sends: usize,
) {
    let app = &run.app;
    for fault in [
        MIXED_TITLE_TARGET_ALIAS,
        REPLACED_SHARED_ITEM,
        VERSION_CHANGED,
        ROLE_CHANGED,
        EDIT_DENIED,
        SHARED_TARGET,
        STALE_DASHBOARD,
    ] {
        let (status, plan) = app.call("POST", plan_path, Some(intent.clone())).await;
        assert_eq!(status, StatusCode::OK, "fault {fault}: {plan}");
        run.proxy.fault.store(fault, Ordering::SeqCst);
        let (status, rejected) = app
            .call(
                "POST",
                &format!("{root}/publication/confirm"),
                Some(json!({
                    "handle":plan["handle"],"plan_id":plan_id(&plan),"confirmed":true
                })),
            )
            .await;
        run.proxy.fault.store(CLEAN, Ordering::SeqCst);
        let journal = PublishJournal::new(app.storage.path().to_path_buf());
        if status == StatusCode::OK {
            let state = rejected["state"].as_str().expect("rejected update state");
            assert!(
                matches!(state, "failed_before_send" | "conflict"),
                "fault {fault}: {rejected}"
            );
            check_journal(app, plan_id(&plan), state, 0);
        } else {
            assert_eq!(status, StatusCode::CONFLICT, "fault {fault}: {rejected}");
            if let Ok(entry) = journal.entry(plan_id(&plan)) {
                assert_eq!(entry.sends, 0, "fault {fault}");
            }
        }
        assert_eq!(run.proxy.writes(), sends, "fault {fault}");
    }
}
