// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use zdashstitch_core::formats::{GraphSeries, Layout};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 lab and four isolated synthetic hosts"]
async fn lab_p5_04_shared_graph_growth_http() {
    let mut run = start_fixture().await;
    for (count, shared_page) in [(2, true), (2, false), (3, false), (4, false)] {
        exercise(&mut run, count, shared_page).await;
    }
    run.proxy_task.abort();
}

async fn exercise(run: &mut RunningFixture, count: usize, shared_page: bool) {
    let name = format!(
        "ZDS shared graphs {} {count} {shared_page}",
        run.fixture.tag
    );
    let (initial, _, _) = graph_and_cards_draft(run, 2, BASELINE, Sharing::Separate, &name).await;
    let mut bundle = initial.bundle;
    let ProjectRoot::Dashboard(root) = &mut bundle.project.root else {
        panic!("dashboard")
    };
    let mut first = root.pages[0].widgets[0].clone();
    let Widget::Graph { series, .. } = &mut first else {
        panic!("graph")
    };
    let pinned_series = series.clone();
    series.truncate(1);
    series[0].hosts.selection = Selection::All;
    series[0].hosts.slot_id = None;
    let mut second_series = series[0].clone();
    second_series.metric.catalog = "cards".into();
    let keep_on_first_page = count == 3;
    let pinned = graph(
        "pinned",
        "Pinned",
        if keep_on_first_page { 10 } else { 0 },
        pinned_series,
    );
    let first_series = series[0].clone();
    let page = &mut root.pages[0];
    page.widgets = vec![first];
    let mut addresses = vec![(0, 0)];
    for g in 1..count {
        let on_first_page = (g == 1 && shared_page) || g == 3;
        let source = if g % 2 == 0 {
            &first_series
        } else {
            &second_series
        };
        let widget = graph(
            &format!("graph-{g}"),
            &format!("Metric {g}"),
            if on_first_page { 5 } else { 0 },
            vec![source.clone()],
        );
        if on_first_page {
            let widgets = &mut root.pages[0].widgets;
            addresses.push((0, widgets.len()));
            widgets.push(widget);
        } else {
            let mut detail = root.pages[0].clone();
            detail.id = format!("detail-{g}");
            detail.name = format!("Details {g}");
            detail.widgets = vec![widget];
            addresses.push((root.pages.len(), 0));
            root.pages.push(detail);
        }
    }
    let affected_pages = root.pages.len();
    let untouched = if keep_on_first_page {
        let widgets = &mut root.pages[0].widgets;
        let address = (0, widgets.len());
        widgets.push(pinned);
        address
    } else {
        let mut untouched = root.pages[0].clone();
        untouched.id = "untouched".into();
        untouched.name = "Untouched".into();
        untouched.widgets = vec![pinned];
        root.pages.push(untouched);
        (affected_pages, 0)
    };
    let mut draft = OfflineDashboardStore::new(run.app.storage.path().to_path_buf())
        .save_imported(bundle)
        .expect("save graphs");
    let hosts: Vec<_> = run
        .fixture
        .hosts
        .iter()
        .chain(run.fixture.replacement_host.iter())
        .chain(&run.fixture.additional_hosts)
        .take(4)
        .collect();
    assert_eq!(hosts.len(), 4);
    let groups = ["zds.au.graph", "zds.au.item"].map(|key| {
        hosts
            .iter()
            .map(|host| host.items[key].itemid.clone())
            .collect::<Vec<_>>()
    });
    let ids = groups.iter().flatten().cloned().collect::<Vec<_>>();
    let service = run.app.connections.service().expect("connections");
    let guard = service.lock().await;
    let items = guard
        .reader()
        .expect("reader")
        .items_by_ids(&ids)
        .await
        .expect("sources");
    drop(guard);
    let root = format!("/api/drafts/{}", draft.local_id);
    let links = format!("{root}/deployments");
    let create_body =
        json!({"connection_id":run.connection, "revision":draft.revision,"name":name});
    for (index, address) in addresses.iter().copied().chain([untouched]).enumerate() {
        let group = if index == count { 0 } else { index % 2 };
        bind_sources_for(
            &run.app,
            &draft.local_id,
            draft.revision,
            &groups[group][..2],
            &items,
            None,
            address,
        )
        .await;
    }
    let (status, plan) = run
        .app
        .call(
            "POST",
            &format!("{root}/portable-publication/plan"),
            Some(create_body),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", plan["code"]);
    let [cpu, _] = run.proxy.widget_rows(0);
    let mut pinned = cpu.clone();
    pinned["name"] = json!("Pinned");
    let mut pages = vec![json!({"name":"Metrics","display_period":"0","widgets":[cpu.clone()]})];
    for (g, &(p, w)) in addresses.iter().enumerate().skip(1) {
        let mut graph = cpu.clone();
        graph["name"] = json!(format!("Metric {g}"));
        graph["y"] = json!(if w == 0 { "0" } else { "5" });
        graph["fields"] = json!(expected_fields(&groups[g % 2][..2]));
        if let Some(page) = pages.get_mut(p) {
            page["widgets"].as_array_mut().expect("widgets").push(graph);
        } else {
            pages.push(
                json!({"name":format!("Details {g}"),"display_period":"0","widgets":[graph]}),
            );
        }
    }
    if keep_on_first_page {
        pinned["y"] = json!("10");
        pages[0]["widgets"]
            .as_array_mut()
            .expect("widgets")
            .push(pinned);
    } else {
        pages.push(json!({"name":"Untouched","display_period":"0","widgets":[pinned]}));
    }
    let create =
        json!({"name":name,"private":"1","display_period":"30","auto_start":"1","pages":pages});
    run.proxy.expect_write("dashboard.create", create, false);
    let created = confirm_plan(&run.app, &root, &plan, Some(&name)).await;
    assert_eq!(created["state"], "verified", "{}", created["code"]);
    let deployment = plan_id(&plan);
    let (_, deployed) = run.app.call("GET", &links, None).await;
    let original = &deployed["deployments"][0]["dashboard"];
    let dashboardid = original["dashboardid"].as_str().expect("dashboard ID");
    let original_pages = original["pages"].as_array().expect("page IDs");
    let update_url = format!("{root}/portable-publication/update-plan");
    for index in 2..4 {
        let writes = run.proxy.writes();
        let growth = format!(
            "/api/library/offline-dashboards/{}/pages/page",
            draft.local_id
        );
        let (status, lease) = run
            .app
            .call(
                "POST",
                &format!("{growth}/edit-session"),
                Some(json!({"take_over":false})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{}", lease["code"]);
        let token = lease["token"].as_str().expect("editor lease");
        let mut body = json!({"expected_revision":draft.revision,"role_id":"targets","operation":{"kind":"shared"}});
        let growth_url = format!("{growth}/role-growth");
        let (status, review) = run.app.editor_call(&growth_url, token, body.clone()).await;
        assert_eq!(status, StatusCode::OK, "{}", review["code"]);
        let pages = review["preview"]["pages"]
            .as_array()
            .expect("affected pages");
        assert_eq!(pages.len(), affected_pages);
        let changes: Vec<_> = pages
            .iter()
            .flat_map(|page| page["widgets"].as_array().expect("changes"))
            .collect();
        assert_eq!(changes.len(), count);
        assert_eq!(changes[0]["id"], "graph");
        for g in 1..count {
            assert!(
                changes
                    .iter()
                    .any(|change| change["id"] == format!("graph-{g}"))
            );
        }
        assert!(changes.iter().all(|change| change["added_rows"] == 1
            && change["added_cards"] == 0
            && change["placement_changes"] == false));
        body["confirmation"] = review["preview"]["fingerprint"].clone();
        let (status, saved) = run.app.editor_call(&growth_url, token, body).await;
        assert_eq!(status, StatusCode::OK, "{}", saved["code"]);
        let (status, _) = run
            .app
            .editor_call(&format!("{growth}/edit-session/release"), token, json!({}))
            .await;
        assert_eq!(status, StatusCode::OK);
        draft = OfflineDashboardStore::new(run.app.storage.path().to_path_buf())
            .get(&draft.local_id)
            .expect("read draft")
            .expect("grown draft");
        let intent = update_intent(run, &draft, deployment);
        bind_growth_slot(&run.app, &draft, &items, &groups[0][index], (0, 0), index).await;
        let (status, missing) = run
            .app
            .call("POST", &update_url, Some(intent.clone()))
            .await;
        assert_ne!(
            status,
            StatusCode::OK,
            "second graph confirmations are independent"
        );
        assert!(missing.get("handle").is_none());
        if index == 2 && shared_page {
            for (g, &address) in addresses.iter().enumerate().skip(1) {
                bind_growth_slot(&run.app, &draft, &items, &groups[g % 2][3], address, index).await;
            }
            let (status, mismatch) = run
                .app
                .call("POST", &update_url, Some(intent.clone()))
                .await;
            assert_ne!(
                status,
                StatusCode::OK,
                "a shared slot cannot resolve to different hosts"
            );
            assert!(mismatch.get("handle").is_none());
            assert_eq!(run.proxy.writes(), writes);
        }
        for (g, &address) in addresses.iter().enumerate().skip(1) {
            bind_growth_slot(
                &run.app,
                &draft,
                &items,
                &groups[g % 2][index],
                address,
                index,
            )
            .await;
        }
        let before = read_dashboard(&run.app, &run.connection, dashboardid).await;
        if index == 2 && shared_page {
            reject_pre_send_faults(run, &root, &update_url, &intent, writes).await;
        }
        let (status, plan) = run
            .app
            .call("POST", &update_url, Some(intent.clone()))
            .await;
        assert_eq!(status, StatusCode::OK, "{}", plan["code"]);
        assert_eq!(plan["plan"]["write_requests"], 1);
        assert_eq!(
            plan["plan"]["changes"].as_array().map(Vec::len),
            Some(count)
        );
        let mut expected = before.clone();
        let mut patch = Vec::new();
        for (p, mapped) in original_pages.iter().enumerate() {
            let mut page_patch = json!({"dashboard_pageid":mapped["dashboard_pageid"]});
            if p < affected_pages {
                let mut widgets = Vec::new();
                for (w, mapped) in mapped["widgets"]
                    .as_array()
                    .expect("widget IDs")
                    .iter()
                    .enumerate()
                {
                    if (p, w) == untouched {
                        widgets.push(json!({"widgetid":mapped["widgetid"]}));
                        continue;
                    }
                    let group = addresses
                        .iter()
                        .position(|&address| address == (p, w))
                        .expect("affected widget")
                        % 2;
                    let widget = expected["pages"][p]["widgets"]
                        .as_array_mut()
                        .expect("widgets")
                        .iter_mut()
                        .find(|widget| widget["widgetid"] == mapped["widgetid"])
                        .expect("linked graph");
                    let mut fields = expected_fields(&groups[group][..=index]);
                    widget["fields"] = json!(fields);
                    widgets.push(
                        json!({"widgetid":mapped["widgetid"],"fields":std::mem::take(&mut fields)}),
                    );
                }
                page_patch["widgets"] = json!(widgets);
            }
            patch.push(page_patch);
        }
        let lost = (index == 3) == shared_page;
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
            let (status, _) = run
                .app
                .call("POST", &format!("{connection}/disconnect"), Some(json!({})))
                .await;
            assert_eq!(status, StatusCode::OK);
            run.app.reopen().await;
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
            check_journal(&run.app, operation, "reconciled_verified", 1);
            enable_lab_writes(run).await;
        } else {
            assert_eq!(result["state"], "verified", "{}", result["code"]);
            check_journal(&run.app, operation, "verified", 1);
        }
        let observed = read_dashboard(&run.app, &run.connection, dashboardid).await;
        assert_eq!(canonical_document(&observed), canonical_document(&expected));
        assert_eq!(observed["userid"], run.fixture.userid);
        assert_eq!(observed["private"], "1");
        assert_eq!(observed["users"], json!([]));
        assert_eq!(observed["userGroups"], json!([]));
        let (_, updated) = run.app.call("GET", &links, None).await;
        assert_eq!(updated["deployments"][0]["last_operation_id"], operation);
        assert_eq!(updated["deployments"][0]["source_revision"], draft.revision);
        assert_eq!(
            updated["deployments"][0]["dashboard"]["pages"],
            original["pages"]
        );
        assert_eq!(run.proxy.writes(), writes + 1);
    }
}

fn graph(id: &str, title: &str, y: u16, series: Vec<GraphSeries>) -> Widget {
    let value = json!({"type":"graph","id":id,"title":title,"expansion":"series_per_host",
        "layout":Layout::Fixed { x: 0, y, w: 18, h: 4 },"series":series});
    serde_json::from_value(value).expect("graph")
}

pub(super) fn expected_fields(ids: &[String]) -> Vec<Value> {
    std::iter::once(json!({"type":"0","name":"ds.0.dataset_type","value":"0"}))
        .chain(
            ids.iter()
                .zip(["FF0000", "0040FF", "00B85C", "BF00FF"])
                .enumerate()
                .flat_map(|(i, (id, color))| {
                    [
                        json!({"type":"4","name":format!("ds.0.itemids.{i}"),"value":id}),
                        json!({"type":"1","name":format!("ds.0.color.{i}"),"value":color}),
                    ]
                }),
        )
        .collect()
}
