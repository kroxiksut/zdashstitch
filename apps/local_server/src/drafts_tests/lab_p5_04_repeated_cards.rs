// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

// Keep declaration order distinct from lexical order to test instance identity.
const SLOTS: [&str; 3] = ["slot-z", "slot-a", "slot-m"];
const TITLE: &str = "Repeated item";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and three isolated hosts with the same inherited metric"]
async fn lab_p5_04_repeated_cards_http() {
    let mut run = start_fixture().await;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("fixture clock")
        .as_millis();
    let mut saved = Vec::new();
    for count in [2, 3] {
        let name = format!("ZDS repeated {} {stamp} {count}", run.fixture.tag);
        saved.push(verify_create(&run, count, &name).await);
    }

    let (status, _) = run
        .app
        .call(
            "POST",
            &format!("/api/connections/{}/disconnect", run.connection),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    run.app.reopen().await;
    for (path, expected) in saved {
        let (status, reopened) = run.app.call("GET", &path, None).await;
        assert_eq!(status, StatusCode::OK, "{reopened}");
        assert_eq!(reopened["deployments"], json!([expected]));
        assert_eq!(reopened["recovery"], json!([]));
    }
    assert_eq!(run.proxy.writes(), 2);
    run.proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and three isolated hosts with the same inherited metric"]
async fn lab_p5_04_repeated_cards_reconcile_after_restart_http() {
    let mut run = start_fixture().await;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("fixture clock")
        .as_millis();
    let mut saved = Vec::new();
    for (before, count) in [2, 3].into_iter().enumerate() {
        let name = format!("ZDS repeated recovery {} {stamp} {count}", run.fixture.tag);
        let itemids = repeated_sources(&run.fixture);
        let itemids = &itemids[..count];
        let (draft, items) = repeated_draft(&run.app, itemids, &SLOTS[..count], &name).await;
        bind_sources(
            &run.app,
            &draft.local_id,
            draft.revision,
            itemids,
            &items,
            None,
        )
        .await;
        let root = format!("/api/drafts/{}", draft.local_id);
        let link_path = format!("{root}/deployments");
        let prefix = format!("/api/connections/{}", run.connection);
        let (status, plan) = run
            .app
            .call(
                "POST",
                &format!("{root}/portable-publication/plan"),
                Some(
                    json!({"connection_id":run.connection, "revision":draft.revision,
                "name":name, "create_another":false}),
                ),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let operation = plan_id(&plan);
        let widgets = expect_create(&run.proxy, &name, itemids, true);
        let report = confirm_plan(&run.app, &root, &plan, Some(&name)).await;
        assert_eq!(report["state"], "unknown_outcome", "{report}");
        check_journal(&run.app, operation, "unknown_outcome", 1);
        assert_eq!(run.proxy.writes(), before + 1);
        let (status, report) = run
            .app
            .call("POST", &format!("{prefix}/disconnect"), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::OK, "{report}");
        run.app.reopen().await;

        check_journal(&run.app, operation, "unknown_outcome", 1);
        let (status, links) = run.app.call("GET", &link_path, None).await;
        assert_eq!(status, StatusCode::OK, "{links}");
        assert_eq!(links["deployments"], json!([]));
        assert_eq!(links["recovery"].as_array().map(Vec::len), Some(1));
        assert_eq!(links["recovery"][0]["operation_id"], operation);
        assert_eq!(links["recovery"][0]["state"], "unknown_outcome");
        assert_eq!(links["recovery"][0]["sends"], 1);
        run.proxy.hide_reads.store(false, Ordering::SeqCst);
        let (status, report) = run
            .app
            .call(
                "POST",
                &format!("{prefix}/connect"),
                Some(json!({"secret":env("ZDS_MIXED_AU_PASSWORD")})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{report}");
        assert_eq!(report["connected"], true, "{report}");
        assert_eq!(report["profile"]["mode"], "read_only");
        reconcile(&run.app, &run.proxy, operation, before + 1).await;
        check_journal(&run.app, operation, "reconciled_verified", 1);
        let link = verify_read_back(&run, &link_path, &draft, operation, &name, &widgets).await;
        saved.push((link_path, link, operation.to_owned()));

        if count == 2 {
            let (status, report) = run
                .app
                .call(
                    "POST",
                    &format!("{prefix}/enable-writes"),
                    Some(json!({"confirmed":true})),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{report}");
        }
    }

    let (status, report) = run
        .app
        .call(
            "POST",
            &format!("/api/connections/{}/disconnect", run.connection),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    run.app.reopen().await;
    for (path, expected, operation) in saved {
        let (status, reopened) = run.app.call("GET", &path, None).await;
        assert_eq!(status, StatusCode::OK, "{reopened}");
        assert_eq!(reopened["deployments"], json!([expected]));
        assert_eq!(reopened["recovery"], json!([]));
        check_journal(&run.app, &operation, "reconciled_verified", 1);
    }
    assert_eq!(run.proxy.writes(), 2);
    run.proxy_task.abort();
}

async fn verify_create(run: &RunningFixture, count: usize, name: &str) -> (String, Value) {
    let app = &run.app;
    let before = run.proxy.writes();
    let itemids = repeated_sources(&run.fixture);
    let itemids = &itemids[..count];
    let slots = &SLOTS[..count];
    let (draft, items) = repeated_draft(app, itemids, slots, name).await;
    let root = format!("/api/drafts/{}", draft.local_id);
    let plan_path = format!("{root}/portable-publication/plan");
    let confirm_path = format!("{root}/publication/confirm");
    let plan_body = json!({
        "connection_id":run.connection, "revision":draft.revision,
        "name":name, "create_another":false
    });
    let prepare = || app.call("POST", &plan_path, Some(plan_body.clone()));

    bind_sources(
        app,
        &draft.local_id,
        draft.revision,
        &itemids[..count - 1],
        &items,
        None,
    )
    .await;
    let (status, rejected) = prepare().await;
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    assert!(rejected["handle"].is_null());
    assert_eq!(run.proxy.writes(), before);

    bind_sources(app, &draft.local_id, draft.revision, itemids, &items, None).await;
    let mut public = plan_body.clone();
    public["access"] = json!({"private":false});
    let (status, rejected) = app.call("POST", &plan_path, Some(public)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(run.proxy.writes(), before);

    let faults: &[_] = if count == 3 {
        &[VERSION_CHANGED, HIDDEN_REPEATED_ITEM]
    } else {
        &[VERSION_CHANGED]
    };
    for &fault in faults {
        let (status, stale_plan) = prepare().await;
        assert_eq!(status, StatusCode::OK, "{stale_plan}");
        run.proxy.fault.store(fault, Ordering::SeqCst);
        let (status, rejected) = app.call("POST", &confirm_path, Some(json!({
            "handle":stale_plan["handle"], "plan_id":plan_id(&stale_plan), "confirmed":true, "name":name
        }))).await;
        run.proxy.fault.store(CLEAN, Ordering::SeqCst);
        if status == StatusCode::OK {
            assert_eq!(rejected["state"], "failed_before_send", "{rejected}");
            check_journal(app, plan_id(&stale_plan), "failed_before_send", 0);
        } else {
            assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
            assert!(
                PublishJournal::new(app.storage.path().to_path_buf())
                    .entry(plan_id(&stale_plan))
                    .is_err()
            );
        }
        assert_eq!(run.proxy.writes(), before);
    }

    let (status, plan) = prepare().await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    let mut confirmation = json!({
        "handle":plan["handle"], "plan_id":plan_id(&plan), "confirmed":false, "name":name
    });
    let (status, rejected) = app
        .call("POST", &confirm_path, Some(confirmation.clone()))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{rejected}");
    assert_eq!(rejected["code"], "confirmation_required");
    assert_eq!(run.proxy.writes(), before);

    let widgets = expect_create(&run.proxy, name, itemids, false);
    let report = confirm_plan(app, &root, &plan, Some(name)).await;
    assert_eq!(report["state"], "verified", "{report}");
    check_journal(app, plan_id(&plan), "verified", 1);
    assert_eq!(run.proxy.writes(), before + 1);

    confirmation["confirmed"] = json!(true);
    let (status, rejected) = app.call("POST", &confirm_path, Some(confirmation)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{rejected}");
    assert_eq!(rejected["code"], "plan_not_found");
    let (status, duplicate) = prepare().await;
    assert_eq!(status, StatusCode::CONFLICT, "{duplicate}");
    assert_eq!(run.proxy.writes(), before + 1);

    let link_path = format!("{root}/deployments");
    let link = verify_read_back(run, &link_path, &draft, plan_id(&plan), name, &widgets).await;
    (link_path, link)
}

fn repeated_sources(fixture: &Fixture) -> [String; 3] {
    let third = fixture
        .replacement_host
        .as_ref()
        .expect("third synthetic host");
    [&fixture.hosts[0], &fixture.hosts[1], third]
        .map(|host| host.items["zds.au.item"].itemid.clone())
}

fn expect_create(proxy: &MixedProxy, name: &str, itemids: &[String], lost: bool) -> Vec<Value> {
    let widgets: Vec<_> = itemids
        .iter()
        .enumerate()
        .map(|(index, id)| {
            json!({
                "type":"item", "name":TITLE, "x":(index * 12).to_string(),
                "y":"0", "width":"12", "height":"4", "view_mode":"0",
                "fields":[{"name":"itemid.0", "type":"4", "value":id}]
            })
        })
        .collect();
    proxy.expect_write(
        "dashboard.create",
        json!({
            "name":name, "private":"1", "display_period":"30", "auto_start":"1",
            "pages":[{"name":"Metrics", "display_period":"0", "widgets":widgets}]
        }),
        lost,
    );
    widgets
}

async fn verify_read_back(
    run: &RunningFixture,
    link_path: &str,
    draft: &OfflineDashboard,
    operation: &str,
    name: &str,
    widgets: &[Value],
) -> Value {
    let count = widgets.len();
    let (status, links) = run.app.call("GET", link_path, None).await;
    assert_eq!(status, StatusCode::OK, "{links}");
    assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
    assert_eq!(links["recovery"], json!([]));
    let link = &links["deployments"][0];
    assert_eq!(link["last_operation_id"], operation);
    assert_eq!(link["source_revision"], draft.revision);
    let id = link["dashboard"]["dashboardid"]
        .as_str()
        .expect("published dashboard");
    let observed = read_dashboard(&run.app, &run.connection, id).await;
    assert_eq!(observed["name"], name);
    assert_eq!(observed["userid"], run.fixture.userid);
    assert_eq!(observed["private"], "1");
    assert_eq!(observed["users"], json!([]));
    assert_eq!(observed["userGroups"], json!([]));
    assert_eq!(observed["pages"].as_array().map(Vec::len), Some(1));
    let page = &observed["pages"][0];
    let mapped = &link["dashboard"]["pages"][0];
    assert_eq!(mapped["logical_id"], "page");
    assert_eq!(mapped["dashboard_pageid"], page["dashboard_pageid"]);
    assert_eq!(page["widgets"].as_array().map(Vec::len), Some(count));
    assert_eq!(mapped["widgets"].as_array().map(Vec::len), Some(count));
    let mut ids = BTreeSet::new();
    for (slot, expected) in SLOTS.iter().zip(widgets) {
        let remote = page["widgets"]
            .as_array()
            .expect("read-back widgets")
            .iter()
            .find(|row| row["x"] == expected["x"])
            .expect("card at planned position");
        for field in [
            "type",
            "name",
            "x",
            "y",
            "width",
            "height",
            "view_mode",
            "fields",
        ] {
            assert_eq!(remote[field], expected[field], "{slot} {field}");
        }
        let instance = mapped["widgets"]
            .as_array()
            .expect("deployed instances")
            .iter()
            .find(|row| row["slot_id"] == *slot)
            .expect("deployed slot");
        assert_eq!(instance["logical_id"], "repeated");
        assert_eq!(instance["widgetid"], remote["widgetid"]);
        let id = instance["widgetid"].as_str().expect("published widget ID");
        assert!(is_zabbix_id(id) && ids.insert(id));
    }
    link.clone()
}

async fn repeated_draft(
    app: &App,
    itemids: &[String],
    slots: &[&str],
    name: &str,
) -> (OfflineDashboard, Vec<zdashstitch_zabbix::ItemDetails>) {
    let service = app.connections.service().expect("connections");
    let guard = service.lock().await;
    let reader = guard.reader().expect("live reader");
    let items = reader.items_by_ids(itemids).await.expect("fixture items");
    assert_eq!(items.len(), itemids.len());
    let first = &items[0];
    let (template, origin) = reader
        .portable_item_identity(&first.itemid)
        .await
        .expect("fixture lineage")
        .expect("inherited fixture metric");
    for item in &items {
        assert_eq!(item.key, first.key);
        assert_eq!(item.units, first.units);
        assert_eq!(item.value_type, first.value_type);
        assert_eq!(
            reader
                .portable_item_identity(&item.itemid)
                .await
                .expect("lineage"),
            Some((template.clone(), origin.clone()))
        );
    }
    drop(guard);
    let value_type = match first.value_type {
        0 => "numeric_float",
        3 => "numeric_unsigned",
        _ => panic!("numeric fixture"),
    };
    let bundle = serde_json::from_value(json!({"project":{
        "format":"zdashstitch.project/v2","project_id":"repeated-fixture","kind":"dashboard",
        "provenance":{"kind":"local"},"declared_compatibility":{"minimum":"8.0.0"},
        "catalogs":[{"id":"metrics","file":"metrics/metrics.yaml"}],
        "roles":{"targets":{"cardinality":"many","slots":slots}},
        "root":{"id":"repeated-fixture","kind":"global","name":name,"pages":[
            {"id":"page","name":"Metrics","widgets":[
                {"type":"item_value","id":"repeated","title":TITLE,"expansion":"widget_per_host",
                 "layout":{"mode":"auto","w":12,"h":4},
                 "metric":{"catalog":"metrics","metric":"probe"},
                 "hosts":{"role":"targets","selection":"all"}}
            ]}
        ]}
    },"catalogs":{"metrics":{"format":"zdashstitch.metrics/v1","catalog_id":"metrics",
        "export_profile":"portable_with_public_keys","source":{"kind":"manual","template_uuid":template},
        "diagnostics":[],"metrics":[{"id":"probe","name":"Probe","selector":{"kind":"key","value":first.key},
        "value_type":value_type,"origin":"template_item","units":first.units,"uuid":origin}]
    }}})).expect("repeated portable shape");
    let package = build_typed_package_bytes(&bundle).expect("build portable package");
    let draft = OfflineDashboardStore::new(app.storage.path().to_path_buf())
        .save_imported(read_typed_package_bytes(&package).expect("read portable package"))
        .expect("save repeated draft");
    (draft, items)
}
