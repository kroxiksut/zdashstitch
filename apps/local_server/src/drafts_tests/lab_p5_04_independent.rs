// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires two synthetic exported templates and distinct monitored hosts on Zabbix 8.0.0"]
async fn lab_p5_04_independent_roles_http() {
    verify_independent_roles(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires exact Zabbix 8.0.0 and a dedicated witness for synthetic host status"]
async fn lab_p5_04_independent_roles_disabled_source_http() {
    verify_independent_roles(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires two synthetic multi-metric templates and six monitored hosts on Zabbix 8.0.0"]
async fn lab_p5_04_independent_role_expansion_http() {
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = start_fixture().await;
    let roles = fixture.independent_roles.as_ref().expect("two roles");
    let catalogs = import_role_catalogs(&app, roles).await;
    let ids: Vec<_> = roles
        .iter()
        .flat_map(|role| {
            role.item_ids.iter().chain(
                role.alternate_ids
                    .as_ref()
                    .expect("alternate fixture metric"),
            )
        })
        .cloned()
        .collect();
    let items = {
        let service = app.connections.service().expect("connections");
        service
            .lock()
            .await
            .reader()
            .expect("reader")
            .items_by_ids(&ids)
            .await
            .expect("items")
    };
    let title = format!(
        "ZDS independent expansion {} {}",
        fixture.tag,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis()
    );
    let mut current = author_role_dashboard(&app, roles, &catalogs, &title).await;
    let id = current["local_id"].as_str().expect("draft").to_owned();
    let mut revision = current["revision"].as_u64().expect("revision");
    let root = format!("/api/drafts/{id}");
    for (page, role) in roles.iter().enumerate() {
        bind_sources_for(
            &app,
            &id,
            revision,
            &role.item_ids[..2],
            &items,
            None,
            (page, 0),
        )
        .await;
        bind_sources_for(
            &app,
            &id,
            revision,
            &role.item_ids[..1],
            &items,
            None,
            (page, 1),
        )
        .await;
    }
    let (status, create) = app
        .call(
            "POST",
            &format!("{root}/portable-publication/plan"),
            Some(json!({
                "connection_id":connection,"revision":revision,"name":title,"create_another":false
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{create}");
    let requested = json!({"name":title,"private":"1","display_period":"30","auto_start":"1",
            "pages":[role_page(&roles[0], &[roles[0].item_ids[0].clone(),roles[0].item_ids[1].clone()]),
                     role_page(&roles[1], &[roles[1].item_ids[0].clone(),roles[1].item_ids[1].clone()])]});
    proxy.expect_write("dashboard.create", requested, false);
    let result = confirm_plan(&app, &root, &create, Some(&title)).await;
    assert_eq!(result["state"], "verified", "{result}");
    let deployment = plan_id(&create);
    let (status, links) = app.call("GET", &format!("{root}/deployments"), None).await;
    assert_eq!(status, StatusCode::OK, "{links}");
    let linked = &links["deployments"][0];
    let dashboardid = linked["dashboard"]["dashboardid"]
        .as_str()
        .expect("dashboard");
    for (selected, lost) in [false, true].into_iter().enumerate() {
        let before = read_dashboard(&app, &connection, dashboardid).await;
        let page = &current["bundle"]["project"]["root"]["pages"][selected];
        let pageid = page["id"].as_str().expect("page id");
        let graphid = page["widgets"][0]["id"].as_str().expect("graph id");
        let item_widget_id = page["widgets"][1]["id"].as_str().expect("item widget id");
        let role = &roles[selected];
        let catalog = catalogs[selected]["catalog_id"].as_str().expect("catalog");
        let (status, detail) = app
            .call(
                "GET",
                &format!(
                    "/api/library/catalogs/{catalog}/{}",
                    catalogs[selected]["version"]
                ),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        let metric = page["widgets"][0]["series"][0]["metric"]["metric"]
            .as_str()
            .expect("initial metric");
        let itemid = &role
            .alternate_ids
            .as_ref()
            .expect("alternate fixture metric")[2];
        let alternate = items
            .iter()
            .find(|item| item.itemid == *itemid)
            .expect("alternate item");
        let alternate_metric = detail["metrics"]
            .as_array()
            .expect("metrics")
            .iter()
            .find(|row| row["selector"]["value"] == alternate.key)
            .and_then(|row| row["id"].as_str())
            .expect("alternate metric");
        assert_ne!(alternate_metric, metric);
        let slots = [
            format!("{}-a", role.role),
            format!("{}-b", role.role),
            format!("{}-c", role.role),
        ];
        let host = |i| json!({"role":role.role,"selection":"slot","slot_id":slots[i]});
        let mut role_map = current["bundle"]["project"]["roles"].clone();
        role_map[&role.role]["slots"] = json!(slots);
        let edit_path = format!("/api/library/offline-dashboards/{id}/pages/{pageid}");
        let (status, lease) = app
            .call(
                "POST",
                &format!("{edit_path}/edit-session"),
                Some(json!({"take_over":false})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{lease}");
        let token = lease["token"].as_str().expect("lease");
        let (status, edited) = app.editor_call(&edit_path,token,json!({"expected_revision":revision,"page":{
            "name":role.label,"catalogs":current["catalog_versions"],"roles":role_map,
            "widgets":[{"kind":"graph","widget_id":graphid,"title":format!("{} Graph",role.label),
                "layout":{"mode":"auto","w":18,"h":4},
                "metrics":[{"catalog_id":catalog,"metric_id":metric,"hosts":host(0)},
                           {"catalog_id":catalog,"metric_id":metric,"hosts":host(1)},
                           {"catalog_id":catalog,"metric_id":alternate_metric,"hosts":host(2)}]},
                {"kind":"item_value","widget_id":item_widget_id,"title":format!("{} Item",role.label),"expansion":"single",
                 "layout":{"mode":"auto","w":12,"h":4},
                 "metric":{"catalog_id":catalog,"metric_id":metric},"hosts":host(0)}]
        }})).await;
        assert_eq!(status, StatusCode::OK, "{edited}");
        let _ = app
            .editor_call(
                &format!("{edit_path}/edit-session/release"),
                token,
                json!({}),
            )
            .await;
        let new_revision = edited["revision"].as_u64().expect("new revision");
        // Only the newly added source is confirmed. The plan must recheck
        // the other sources, including an already expanded adjacent role.
        let hostid = &alternate.hostid;
        let review = json!({"revision":new_revision,"page_index":selected,"widget_index":0,"field_index":2,"hostid":hostid});
        let (status, preview) = app
            .call(
                "POST",
                &format!("{root}/portable-lld-review"),
                Some(review.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        let (status, confirmed) = app
            .call(
                "POST",
                &format!("{root}/portable-lld-confirm"),
                Some(json!({"review":review,"itemid":itemid,"fingerprint":preview["fingerprint"]})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{confirmed}");
        let prepare = async || {
            app.call("POST",&format!("{root}/portable-publication/update-plan"),Some(json!({
            "connection_id":connection,"revision":new_revision,"intent":{"kind":"update_created","deployment_id":deployment}
        }))).await
        };
        if selected == 0 {
            check_update_faults(
                &app,
                &proxy,
                &root,
                prepare,
                &[
                    STALE_DASHBOARD,
                    SHARED_TARGET,
                    STALE_ITEM,
                    STALE_OTHER_ITEM,
                    EDIT_DENIED,
                    ROLE_CHANGED,
                    VERSION_CHANGED,
                ],
            )
            .await;
        } else {
            check_update_faults(
                &app,
                &proxy,
                &root,
                prepare,
                &[STALE_PREVIOUS_INDEPENDENT_ALTERNATE],
            )
            .await;
        }
        let (status, update) = prepare().await;
        assert_eq!(status, StatusCode::OK, "{update}");
        assert_eq!(update["plan"]["removes_content"], false);
        let mut expected = before.clone();
        let graph = &mut expected["pages"][selected]["widgets"][0];
        graph["fields"].as_array_mut().expect("fields").extend([
            json!({"type":"4","name":"ds.0.itemids.2","value":itemid}),
            json!({"type":"1","name":"ds.0.color.2","value":"00B85C"}),
        ]);
        let mut pages: Vec<_> = before["pages"]
            .as_array()
            .expect("pages")
            .iter()
            .map(|p| json!({"dashboard_pageid":p["dashboard_pageid"]}))
            .collect();
        pages[selected]["widgets"] = json!([
            {"widgetid":graph["widgetid"],"fields":graph["fields"]},
            {"widgetid":before["pages"][selected]["widgets"][1]["widgetid"]}
        ]);
        proxy.expect_write(
            "dashboard.update",
            json!({"dashboardid":dashboardid,"pages":pages}),
            lost,
        );
        let result = confirm_plan(&app, &root, &update, None).await;
        let state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(result["state"], state, "{result}");
        check_journal(&app, plan_id(&update), state, 1);
        let sends = proxy.writes();
        if lost {
            reconcile(&app, &proxy, plan_id(&update), sends).await;
        }
        let after = read_dashboard(&app, &connection, dashboardid).await;
        assert_eq!(after["pages"][1 - selected], before["pages"][1 - selected]);
        assert_eq!(canonical_document(&after), canonical_document(&expected));
        let (status, links) = app.call("GET", &format!("{root}/deployments"), None).await;
        assert_eq!(status, StatusCode::OK, "{links}");
        assert_eq!(links["deployments"][0]["source_revision"], new_revision);
        assert_eq!(
            links["deployments"][0]["dashboard"]["pages"],
            linked["dashboard"]["pages"]
        );
        assert_eq!(proxy.writes(), sends);
        let (status, updated_draft) = app
            .call(
                "GET",
                &format!("/api/library/offline-dashboards/{id}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{updated_draft}");
        assert_eq!(updated_draft["revision"], new_revision);
        current = updated_draft;
        revision = new_revision;
    }
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
}

async fn verify_independent_roles(disable_old: bool) {
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = start_fixture().await;
    let witness = disable_old.then(|| env("ZDS_ROLE_FIXTURE_WITNESS"));
    let roles = fixture
        .independent_roles
        .as_ref()
        .expect("two independent roles");
    let catalogs = import_role_catalogs(&app, roles).await;
    let ids: Vec<_> = roles
        .iter()
        .flat_map(|role| role.item_ids.iter().cloned())
        .collect();
    let items = {
        let service = app.connections.service().expect("connections");
        service
            .lock()
            .await
            .reader()
            .expect("reader")
            .items_by_ids(&ids)
            .await
            .expect("live role items")
    };
    assert_eq!(items.len(), 6);
    assert_eq!(
        items
            .iter()
            .map(|item| &item.hostid)
            .collect::<BTreeSet<_>>()
            .len(),
        6
    );
    for (selected, lost) in [false, true].into_iter().enumerate() {
        let start_writes = proxy.writes();
        let title = format!(
            "ZDS independent roles {} HTTP {selected} {}",
            fixture.tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("lab clock")
                .as_millis()
        );
        let draft = author_role_dashboard(&app, roles, &catalogs, &title).await;
        let id = draft["local_id"].as_str().expect("dashboard draft ID");
        let revision = draft["revision"].as_u64().expect("dashboard revision");
        let root = format!("/api/drafts/{id}");
        let links_path = format!("{root}/deployments");
        let choices = |page: usize, replace_first: bool| {
            [
                roles[page].item_ids[if replace_first { 2 } else { 0 }].clone(),
                roles[page].item_ids[1].clone(),
            ]
        };
        let bind_page = async |page, selected_ids: [String; 2]| {
            bind_sources_for(&app, id, revision, &selected_ids, &items, None, (page, 0)).await;
            bind_sources_for(
                &app,
                id,
                revision,
                &selected_ids[..1],
                &items,
                None,
                (page, 1),
            )
            .await;
        };
        for page in 0..2 {
            bind_page(page, choices(page, false)).await;
        }
        let prepare_create = async |access: Option<Value>| {
            let mut body = json!({"connection_id":connection,"revision":revision,
                "name":title,"create_another":false});
            if let Some(access) = access {
                body["access"] = access;
            }
            app.call(
                "POST",
                &format!("{root}/portable-publication/plan"),
                Some(body),
            )
            .await
        };
        let (status, refused) = prepare_create(Some(json!({"private":false}))).await;
        assert_eq!(status, StatusCode::CONFLICT, "{refused}");
        assert_eq!(proxy.writes(), start_writes);
        let (status, creation) = prepare_create(None).await;
        assert_eq!(status, StatusCode::OK, "{creation}");
        let requested = json!({"name":title,"private":"1","display_period":"30","auto_start":"1",
            "pages":[role_page(&roles[0], &choices(0, false)), role_page(&roles[1], &choices(1, false))],
        });
        proxy.expect_write("dashboard.create", requested.clone(), lost);
        let result = confirm_plan(&app, &root, &creation, Some(&title)).await;
        let expected_state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(result["state"], expected_state, "{result}");
        check_journal(&app, plan_id(&creation), expected_state, 1);
        assert_eq!(proxy.writes(), start_writes + 1);
        if lost {
            assert_eq!(prepare_create(None).await.0, StatusCode::CONFLICT);
            reconcile(&app, &proxy, plan_id(&creation), start_writes + 1).await;
            check_journal(&app, plan_id(&creation), "reconciled_verified", 1);
        }
        let (status, initial) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK, "{initial}");
        let [linked] = initial["deployments"]
            .as_array()
            .expect("deployments")
            .as_slice()
        else {
            panic!("one linked dashboard");
        };
        let deployment_id = plan_id(&creation);
        assert_eq!(linked["deployment_id"], deployment_id);
        let dashboardid = linked["dashboard"]["dashboardid"]
            .as_str()
            .expect("created dashboard ID");
        let before = read_dashboard(&app, &connection, dashboardid).await;
        assert_eq!(before["userid"], fixture.userid);
        assert_eq!(before["private"], "1");
        assert_eq!(before["users"], json!([]));
        assert_eq!(before["userGroups"], json!([]));
        assert_composition_content(before.clone(), requested);
        assert_independent_deployment(linked, &draft, &before);

        let host_scope = |page: usize, index: usize| {
            let hostid = &items
                .iter()
                .find(|item| item.itemid == roles[page].item_ids[index])
                .expect("fixture host item")
                .hostid;
            (
                hostid.as_str(),
                format!("{}-{}-{index}", fixture.username, roles[page].role),
            )
        };
        let (old_host, old_name) = host_scope(selected, 0);
        if let Some(witness) = &witness {
            set_fixture_host_status(&proxy, witness, old_host, &old_name, ("0", "1")).await;
        }
        bind_page(selected, choices(selected, true)).await;
        let prepare_update = async || {
            app.call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({
                    "connection_id":connection,"revision":revision,
                    "intent":{"kind":"update_created","deployment_id":deployment_id},
                })),
            )
            .await
        };
        if !lost {
            if let Some(witness) = &witness {
                proxy.fault.store(HIDDEN_ROLE_PREDECESSOR, Ordering::SeqCst);
                let (status, missing) = prepare_update().await;
                proxy.fault.store(CLEAN, Ordering::SeqCst);
                assert_eq!(status, StatusCode::CONFLICT, "{missing}");
                assert_eq!(proxy.writes(), start_writes + 1);

                let (kept_host, kept_name) = host_scope(1 - selected, 1);
                set_fixture_host_status(&proxy, witness, kept_host, &kept_name, ("0", "1")).await;
                let (status, unrelated) = prepare_update().await;
                assert_eq!(status, StatusCode::CONFLICT, "{unrelated}");
                assert_eq!(proxy.writes(), start_writes + 1);
                set_fixture_host_status(&proxy, witness, kept_host, &kept_name, ("1", "0")).await;

                let (status, stale) = prepare_update().await;
                assert_eq!(status, StatusCode::OK, "{stale}");
                set_fixture_host_status(&proxy, witness, old_host, &old_name, ("1", "0")).await;
                let refused = confirm_plan(&app, &root, &stale, None).await;
                assert_eq!(refused["state"], "failed_before_send", "{refused}");
                check_journal(&app, plan_id(&stale), "failed_before_send", 0);
                assert_eq!(proxy.writes(), start_writes + 1);
                set_fixture_host_status(&proxy, witness, old_host, &old_name, ("0", "1")).await;
            }
            check_update_faults(
                &app,
                &proxy,
                &root,
                prepare_update,
                &[
                    STALE_DASHBOARD,
                    SHARED_TARGET,
                    STALE_ITEM,
                    STALE_OTHER_ITEM,
                    STALE_ROLE_REPLACEMENT,
                    EDIT_DENIED,
                    ROLE_CHANGED,
                    VERSION_CHANGED,
                ],
            )
            .await;
        }
        let (status, update) = prepare_update().await;
        assert_eq!(status, StatusCode::OK, "{update}");
        let changes = update["plan"]["changes"].as_array().expect("focused diff");
        assert_eq!(changes.len(), 2);
        assert!(
            changes
                .iter()
                .all(|row| row["page"] == roles[selected].label)
        );
        assert_eq!(update["plan"]["removes_content"], false);
        let desired = role_page(&roles[selected], &choices(selected, true));
        let mut expected = before.clone();
        let mut pages: Vec<_> = before["pages"]
            .as_array()
            .expect("two pages")
            .iter()
            .map(|page| json!({"dashboard_pageid":page["dashboard_pageid"]}))
            .collect();
        let mut patches = Vec::new();
        for (widget, desired) in expected["pages"][selected]["widgets"]
            .as_array_mut()
            .expect("Graph and Item")
            .iter_mut()
            .zip(desired["widgets"].as_array().expect("wanted mapping"))
        {
            widget["fields"] = desired["fields"].clone();
            patches.push(json!({"widgetid":widget["widgetid"],"fields":widget["fields"]}));
        }
        pages[selected]["widgets"] = json!(patches);
        proxy.expect_write(
            "dashboard.update",
            json!({"dashboardid":dashboardid,"pages":pages}),
            lost,
        );
        let result = confirm_plan(&app, &root, &update, None).await;
        assert_eq!(result["state"], expected_state, "{result}");
        check_journal(&app, plan_id(&update), expected_state, 1);
        let sends = start_writes + 2;
        if lost {
            assert_eq!(prepare_update().await.0, StatusCode::CONFLICT);
            let (status, links) = app.call("GET", &links_path, None).await;
            assert_eq!(status, StatusCode::OK, "{links}");
            assert_eq!(links["deployments"][0]["last_operation_id"], deployment_id);
            reconcile(&app, &proxy, plan_id(&update), sends).await;
            check_journal(&app, plan_id(&update), "reconciled_verified", 1);
        }
        assert_eq!(proxy.writes(), sends);
        let after = read_dashboard(&app, &connection, dashboardid).await;
        assert_eq!(after["pages"][1 - selected], before["pages"][1 - selected]);
        assert_eq!(canonical_document(&after), canonical_document(&expected));
        let (status, links) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK, "{links}");
        let updated_link = &links["deployments"][0];
        assert_eq!(updated_link["deployment_id"], deployment_id);
        assert_eq!(updated_link["last_operation_id"], plan_id(&update));
        assert_eq!(
            updated_link["dashboard"]["pages"],
            linked["dashboard"]["pages"]
        );
        assert_independent_deployment(updated_link, &draft, &after);
        let (status, persisted) = app
            .call(
                "GET",
                &format!("/api/library/offline-dashboards/{id}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(persisted, draft);
        if let Some(witness) = &witness {
            set_fixture_host_status(&proxy, witness, old_host, &old_name, ("1", "0")).await;
        }
    }
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
    println!(
        "Independent roles: two template exports through local HTTP, automatically placed pages, verified and reconciled Create and focused Update"
    );
}

async fn set_fixture_host_status(
    proxy: &MixedProxy,
    witness: &str,
    hostid: &str,
    host: &str,
    (before, after): (&str, &str),
) {
    let call = async |method, params| {
        let reply: Value = proxy
            .client
            .post(proxy.upstream.clone())
            .bearer_auth(witness)
            .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .send()
            .await
            .expect("fixture host RPC")
            .json()
            .await
            .expect("fixture host reply");
        assert!(reply.get("error").is_none(), "witness rejected {method}");
        reply["result"].clone()
    };
    let status = async |expected| {
        let observed = call(
            "host.get",
            json!({"hostids":[hostid],"output":["hostid","host","status"]}),
        )
        .await;
        assert_eq!(
            observed,
            json!([{"hostid":hostid,"host":host,"status":expected}])
        );
    };
    status(before).await;
    let updated = call("host.update", json!({"hostid":hostid,"status":after})).await;
    assert_eq!(updated["hostids"], json!([hostid]));
    status(after).await;
}

async fn import_role_catalogs(app: &App, roles: &[IndependentRoleFixture; 2]) -> [Value; 2] {
    let (status, set) = app.call("POST", "/api/upload-sets", Some(json!({}))).await;
    assert_eq!(status, StatusCode::CREATED, "{set}");
    let upload_id = set["id"].as_str().expect("upload set");
    let fixture_file = env("ZDS_MIXED_AU_FIXTURE");
    let directory = std::path::Path::new(&fixture_file)
        .parent()
        .expect("fixture directory");
    for role in roles {
        let bytes =
            std::fs::read_to_string(directory.join(&role.file)).expect("live template export file");
        let mut request = app.request(
            "POST",
            &format!("/api/uploads/{upload_id}/files/{}", role.file),
            Some(&bytes),
        );
        request.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        assert_eq!(app.send(request).await.0, StatusCode::CREATED);
    }
    let path = format!("/api/library/template-import/{upload_id}");
    let (status, preview) = app
        .call("POST", &format!("{path}/inspect"), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview.as_array().map(Vec::len), Some(2));
    let (status, imported) = app
        .call("POST", &format!("{path}/run"), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{imported}");
    let imported = imported.as_array().expect("two template summary rows");
    assert_eq!(imported.len(), 2);
    roles.each_ref().map(|role| {
        imported
            .iter()
            .find(|row| {
                row["name"]
                    .as_str()
                    .is_some_and(|name| name.contains(&role.label))
            })
            .expect("role template catalog")
            .clone()
    })
}

async fn author_role_dashboard(
    app: &App,
    roles: &[IndependentRoleFixture; 2],
    catalogs: &[Value; 2],
    name: &str,
) -> Value {
    let mut pages = Vec::new();
    for (role, catalog) in roles.iter().zip(catalogs) {
        let catalog_id = catalog["catalog_id"].as_str().expect("imported catalog ID");
        let catalog_version = catalog["version"].as_u64().expect("catalog version");
        let (status, detail) = app
            .call(
                "GET",
                &format!("/api/library/catalogs/{catalog_id}/{catalog_version}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        let metrics = detail["metrics"].as_array().expect("catalog metrics");
        let metric = if let [metric] = metrics.as_slice() {
            metric
        } else {
            metrics
                .iter()
                .find(|row| {
                    row["selector"]["value"]
                        .as_str()
                        .is_some_and(|key| key.ends_with(".primary"))
                })
                .expect("primary fixture metric")
        };
        let metric_id = metric["id"].as_str().expect("metric ID");
        let slots = [format!("{}-a", role.role), format!("{}-b", role.role)];
        let host_ref =
            |index: usize| json!({"role":role.role,"selection":"slot","slot_id":slots[index]});
        let (status, page) = app.call("POST", "/api/library/offline-pages", Some(json!({
            "name":role.label,"evaluation_profile":"8.0",
            "catalogs":[{"catalog_id":catalog_id,"version":catalog_version}],
            "roles":{(role.role.clone()):{"cardinality":"many","slots":slots}},
            "widgets":[
                {"kind":"graph","title":format!("{} Graph",role.label),
                 "layout":{"mode":"auto","w":18,"h":4},
                 "metrics":[{"catalog_id":catalog_id,"metric_id":metric_id,"hosts":host_ref(0)},
                            {"catalog_id":catalog_id,"metric_id":metric_id,"hosts":host_ref(1)}]},
                {"kind":"item_value","title":format!("{} Item",role.label),"expansion":"single",
                 "layout":{"mode":"auto","w":12,"h":4},
                 "metric":{"catalog_id":catalog_id,"metric_id":metric_id},"hosts":host_ref(0)}
            ],
        }))).await;
        assert_eq!(status, StatusCode::CREATED, "{page}");
        let series = page["bundle"]["project"]["root"]["widgets"][0]["series"]
            .as_array()
            .expect("two ordered Graph rows");
        assert_eq!(series.len(), 2);
        assert_eq!(series[0]["metric"], series[1]["metric"]);
        assert_ne!(series[0]["hosts"]["slot_id"], series[1]["hosts"]["slot_id"]);
        pages.push(
            page["local_id"]
                .as_str()
                .expect("authored page ID")
                .to_owned(),
        );
    }
    let (status, draft) = app
        .call(
            "POST",
            "/api/library/offline-dashboards",
            Some(json!({
                "name":name,"page_ids":pages,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{draft}");
    assert_eq!(
        draft["bundle"]["project"]["roles"]
            .as_object()
            .map(serde_json::Map::len),
        Some(2)
    );
    draft
}

fn role_page(role: &IndependentRoleFixture, ids: &[String; 2]) -> Value {
    json!({"name":role.label,"display_period":"0","widgets":[
        {"type":"svggraph","name":format!("{} Graph",role.label),"x":"0","y":"0","width":"18","height":"4","view_mode":"0",
         "fields":[{"type":"0","name":"ds.0.dataset_type","value":"0"},
            {"type":"4","name":"ds.0.itemids.0","value":ids[0]},{"type":"1","name":"ds.0.color.0","value":"FF0000"},
            {"type":"4","name":"ds.0.itemids.1","value":ids[1]},{"type":"1","name":"ds.0.color.1","value":"0040FF"}]},
        {"type":"item","name":format!("{} Item",role.label),"x":"18","y":"0","width":"12","height":"4","view_mode":"0",
         "fields":[{"type":"4","name":"itemid.0","value":ids[0]}]},
    ]})
}

fn assert_independent_deployment(link: &Value, draft: &Value, dashboard: &Value) {
    assert_eq!(link["source_revision"], draft["revision"]);
    assert_eq!(link["dashboard"]["dashboardid"], dashboard["dashboardid"]);
    for (index, page) in link["dashboard"]["pages"]
        .as_array()
        .expect("mapped pages")
        .iter()
        .enumerate()
    {
        let local = &draft["bundle"]["project"]["root"]["pages"][index];
        let remote = &dashboard["pages"][index];
        assert_eq!(page["logical_id"], local["id"]);
        assert_eq!(page["dashboard_pageid"], remote["dashboard_pageid"]);
        let widgets = page["widgets"].as_array().expect("mapped widgets");
        assert_eq!(widgets.len(), 2);
        for (slot, widget) in widgets.iter().enumerate() {
            assert_eq!(widget["logical_id"], local["widgets"][slot]["id"]);
            assert_eq!(widget["widgetid"], remote["widgets"][slot]["widgetid"]);
        }
    }
}
