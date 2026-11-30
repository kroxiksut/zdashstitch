// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

#[derive(Deserialize)]
pub(super) struct PatternCardFixture {
    host_names: [String; 3],
    second_expression: String,
    pub(super) second_outside_id: String,
    revised_second_expression: Option<String>,
    pub(super) revised_second_outside_id: Option<String>,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized exact-version Zabbix 8.0.0 and a three-host pattern fixture"]
async fn lab_p5_04_pattern_cards_http() {
    verify_pattern_cards(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized 8.0.0 three-host pattern and inherited LLD fixture"]
async fn lab_p5_04_pattern_lld_card_http() {
    verify_pattern_cards(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and separate populated private targets"]
async fn lab_p5_04_pattern_append_cards_http() {
    verify_append_pattern_cards(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and populated targets with inherited LLD inventory"]
async fn lab_p5_04_pattern_append_lld_card_http() {
    verify_append_pattern_cards(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and isolated sharing recipients"]
async fn lab_p5_04_pattern_access_http() {
    let run = start_fixture().await;
    let app = &run.app;
    let connection = &run.connection;
    let cards = run.fixture.pattern_cards.as_ref().expect("card fixture");
    let mask = run.fixture.pattern.as_ref().expect("pattern inventory");
    let user = run.fixture.hidden_user.as_deref().expect("sharing user");
    let group = run.fixture.hidden_group.as_deref().expect("sharing group");
    for with_lld in [false, true] {
        let title = format!("ZDS pattern access {} {with_lld}", run.fixture.tag);
        let (draft, wire, targets) = draft(
            &run,
            cards,
            &title,
            [&mask.value, &cards.second_expression],
            with_lld,
        )
        .await;
        let root = &format!("/api/drafts/{}", draft.local_id);
        confirm_patterns(
            &run,
            &draft,
            &targets,
            [&mask.outside_id, &cards.second_outside_id],
        )
        .await;
        if with_lld {
            confirm_lld(&run, &draft, &targets).await;
        }
        let (status, create) = app
            .call(
                "POST",
                &format!("{root}/portable-publication/plan"),
                Some(json!({"connection_id":connection,"revision":draft.revision,"name":title,"create_another":false})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{create}");
        run.proxy.expect_write(
            "dashboard.create",
            json!({"name":title,"private":"1","display_period":"30","auto_start":"1",
                "pages":[{"name":"Metrics","display_period":"0","widgets":wire}]}),
            false,
        );
        assert_eq!(
            confirm_plan(app, root, &create, Some(&title)).await["state"],
            "verified"
        );
        let link = &format!("{root}/deployments");
        let (status, base_link) = app.call("GET", link, None).await;
        assert_eq!(status, StatusCode::OK, "{base_link}");
        let original = &base_link["deployments"][0];
        let id = original["dashboard"]["dashboardid"]
            .as_str()
            .expect("target");
        let mut expected = read_dashboard(app, connection, id).await;
        assert_eq!(expected["userid"], run.fixture.userid);
        assert_eq!(expected["users"], json!([]));
        assert_eq!(expected["userGroups"], json!([]));
        let deployment = plan_id(&create);
        let prepare = |access: Value| async move {
            app.call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({"connection_id":connection,"revision":draft.revision,
                    "intent":{"kind":"change_access","deployment_id":deployment,"access":access}})),
            )
            .await
        };
        let share = || {
            prepare(json!({"users":[{"id":user,"permission":"read_only"}],
            "groups":[{"id":group,"permission":"read_write"}]}))
        };
        assert_eq!(
            prepare(json!({"private":false})).await.0,
            StatusCode::CONFLICT
        );
        if !with_lld {
            check_update_faults(
                app,
                &run.proxy,
                root,
                share,
                &[SHARED_TARGET, ROLE_CHANGED, EDIT_DENIED],
            )
            .await;
        }
        let (status, plan) = share().await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        assert_eq!(plan["plan"]["access_change"]["before"]["users"], json!([]));
        assert_eq!(
            plan["plan"]["access_change"]["after"]["users"],
            json!([{"id":user,"permission":"read_only"}])
        );
        expected["users"] = json!([{"userid":user,"permission":"2"}]);
        expected["userGroups"] = json!([{"usrgrpid":group,"permission":"3"}]);
        run.proxy.expect_write(
            "dashboard.update",
            json!({"dashboardid":id,
            "users":expected["users"],"userGroups":expected["userGroups"]}),
            true,
        );
        let report = confirm_plan(app, root, &plan, None).await;
        assert_eq!(report["state"], "unknown_outcome", "{report}");
        check_journal(app, plan_id(&plan), "unknown_outcome", 1);
        let sends = if with_lld { 5 } else { 2 };
        assert_eq!(run.proxy.writes(), sends);
        reconcile(app, &run.proxy, plan_id(&plan), sends).await;
        check_journal(app, plan_id(&plan), "reconciled_verified", 1);
        assert_eq!(read_dashboard(app, connection, id).await, expected);

        let (status, owner) = prepare(json!({"owner":user,"users":[]})).await;
        assert_eq!(status, StatusCode::OK, "{owner}");
        assert_eq!(owner["plan"]["access_change"]["after"]["owner"], user);
        expected["userid"] = json!(user);
        expected["users"] = json!([]);
        run.proxy.expect_write(
            "dashboard.update",
            json!({"dashboardid":id,"userid":user,"users":[]}),
            false,
        );
        let report = confirm_plan(app, root, &owner, None).await;
        assert_eq!(report["state"], "verified", "{report}");
        check_journal(app, plan_id(&owner), "verified", 1);
        assert_eq!(read_dashboard(app, connection, id).await, expected);
        let (status, updated_link) = app.call("GET", link, None).await;
        assert_eq!(status, StatusCode::OK, "{updated_link}");
        let updated = &updated_link["deployments"][0];
        assert_eq!(updated["last_operation_id"], plan_id(&owner));
        assert_eq!(
            updated["dashboard"]["pages"],
            original["dashboard"]["pages"]
        );
        assert_eq!(run.proxy.writes(), sends + 1);
    }
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    run.proxy_task.abort();
}

async fn verify_append_pattern_cards(with_lld: bool) {
    let run = start_fixture().await;
    let app = &run.app;
    let connection = &run.connection;
    let cards = run.fixture.pattern_cards.as_ref().expect("card fixture");
    let mask = run.fixture.pattern.as_ref().expect("pattern inventory");
    let suffix = if with_lld { "lld" } else { "plain" };
    let (draft, wire, targets) = draft(
        &run,
        cards,
        &format!("ZDS append cards {} {suffix}", run.fixture.tag),
        [&mask.value, &cards.second_expression],
        with_lld,
    )
    .await;
    let root = &format!("/api/drafts/{}", draft.local_id);
    let prepare = |intent: Value| async move {
        app.call(
            "POST",
            &format!("{root}/portable-publication/update-plan"),
            Some(json!({"connection_id":connection,"revision":draft.revision,"intent":intent})),
        )
        .await
    };
    let page_target = &run.fixture.panels[&format!("append-page-{suffix}")];
    let page_intent = json!({
        "kind":"append_page","dashboardid":page_target.dashboardid,"source_page_id":"page",
        "after_pageid":page_target.pageids[0],
    });
    assert_eq!(prepare(page_intent.clone()).await.0, StatusCode::CONFLICT);
    confirm_patterns(
        &run,
        &draft,
        &targets,
        [&mask.outside_id, &cards.second_outside_id],
    )
    .await;
    if with_lld {
        assert_eq!(prepare(page_intent.clone()).await.0, StatusCode::CONFLICT);
        confirm_lld(&run, &draft, &targets).await;
    }
    assert_eq!(run.proxy.writes(), 0);
    for whole_page in [true, false] {
        let target = if whole_page {
            page_target
        } else {
            &run.fixture.panels[&format!("append-widgets-{suffix}")]
        };
        let before = read_dashboard(app, connection, &target.dashboardid).await;
        assert_eq!(before["pages"][0]["widgets"][0]["type"], "svggraph");
        assert_eq!(before["pages"][0]["widgets"][1]["type"], "item");
        let mut added = wire.clone();
        let intent = if whole_page {
            page_intent.clone()
        } else {
            let selected: Vec<_> = added
                .iter_mut()
                .zip(["graph", "card-0", "card-1", "card-2"])
                .map(|(row, widget_id)| {
                    row["y"] = json!("6");
                    let x: u32 = row["x"].as_str().expect("column").parse().expect("integer");
                    json!({"widget_id":widget_id,"x":x,"y":6})
                })
                .collect();
            let mut collision = selected.clone();
            collision[0]["y"] = json!(0);
            let widget_intent = |widgets| {
                json!({
                    "kind":"append_widgets","dashboardid":target.dashboardid,"pageid":target.pageids[0],
                    "source_page_id":"page","widgets":widgets,
                })
            };
            assert_eq!(
                prepare(widget_intent(collision)).await.0,
                StatusCode::CONFLICT
            );
            widget_intent(selected)
        };
        let supports = || prepare(intent.clone());
        let faults = if whole_page {
            [STALE_DASHBOARD, STALE_SECOND_PATTERN]
        } else {
            [ROLE_CHANGED, EDIT_DENIED]
        };
        check_update_faults(app, &run.proxy, root, supports, &faults).await;
        let (status, plan) = supports().await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        assert_eq!(
            plan["plan"]["changes"].as_array().expect("diff").len(),
            4 + usize::from(whole_page)
        );
        let params = if whole_page {
            append_page_wire(&before, 1, "Metrics", &added)
        } else {
            let mut widgets: Vec<_> = before["pages"][0]["widgets"]
                .as_array()
                .expect("existing widgets")
                .iter()
                .map(|widget| json!({"widgetid":widget["widgetid"]}))
                .collect();
            widgets.extend(added.iter().cloned());
            json!({"dashboardid":target.dashboardid,"pages":[
                {"dashboard_pageid":target.pageids[0],"widgets":widgets},
                {"dashboard_pageid":target.pageids[1]},
            ]})
        };
        let lost = with_lld == whole_page;
        run.proxy.expect_write("dashboard.update", params, lost);
        let report = confirm_plan(app, root, &plan, None).await;
        let sends = if whole_page { 1 } else { 2 };
        assert_eq!(run.proxy.writes(), sends);
        if lost {
            assert_eq!(report["state"], "unknown_outcome", "{report}");
            check_journal(app, plan_id(&plan), "unknown_outcome", 1);
            assert_eq!(supports().await.0, StatusCode::CONFLICT);
            reconcile(app, &run.proxy, plan_id(&plan), sends).await;
            check_journal(app, plan_id(&plan), "reconciled_verified", 1);
        } else {
            assert_eq!(report["state"], "verified", "{report}");
            check_journal(app, plan_id(&plan), "verified", 1);
        }
        let mut after = read_dashboard(app, connection, &target.dashboardid).await;
        if whole_page {
            assert_append_page_readback(&before, &after, 1, "Metrics", &added);
            let (status, repeat) = supports().await;
            assert_eq!(status, StatusCode::OK, "{repeat}");
            assert_eq!(repeat["plan"]["repeats_append"], true);
            assert_eq!(
                app.call(
                    "POST",
                    &format!("{root}/publication/confirm"),
                    Some(json!({"handle":repeat["handle"],"plan_id":plan_id(&repeat),"confirmed":true})),
                )
                .await
                .0,
                StatusCode::CONFLICT,
            );
        } else {
            let mut found = after["pages"][0]["widgets"]
                .as_array_mut()
                .expect("widgets")
                .split_off(2);
            assert_eq!(after, before);
            let mut ids = BTreeSet::new();
            for page in before["pages"].as_array().expect("pages") {
                for widget in page["widgets"].as_array().expect("widgets") {
                    ids.insert(widget["widgetid"].as_str().expect("old ID").to_owned());
                }
            }
            for widget in &mut found {
                let id = widget
                    .as_object_mut()
                    .expect("widget")
                    .remove("widgetid")
                    .expect("new ID");
                let id = id.as_str().expect("ID");
                assert!(is_zabbix_id(id) && !id.starts_with('0') && ids.insert(id.to_owned()));
            }
            for row in found.iter_mut().chain(&mut added) {
                row["fields"]
                    .as_array_mut()
                    .expect("fields")
                    .sort_by_cached_key(Value::to_string);
            }
            assert_eq!(found, added);
        }
        assert_eq!(run.proxy.writes(), sends);
    }
    assert_eq!(
        app.call("GET", &format!("{root}/deployments"), None)
            .await
            .1["deployments"],
        json!([]),
    );
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    run.proxy_task.abort();
}

async fn verify_pattern_cards(with_lld: bool) {
    let run = start_fixture().await;
    let fixture = run.fixture.pattern_cards.as_ref().expect("card fixture");
    let pattern = run.fixture.pattern.as_ref().expect("pattern inventory");
    let revised = pattern.new_value.as_deref().expect("new first expression");
    let new_outside = pattern.new_outside_id.as_deref().expect("new match");
    let revised_second = fixture
        .revised_second_expression
        .as_deref()
        .expect("new second expression");
    let new_second_outside = fixture
        .revised_second_outside_id
        .as_deref()
        .expect("new second match");
    let mut sends = 0;
    for lost in [false, true] {
        let app = &run.app;
        let connection = &run.connection;
        let title = format!("ZDS masked cards {} {with_lld} {lost}", run.fixture.tag);
        let expressions = [&pattern.value[..], &fixture.second_expression];
        let (draft, wire, targets) = draft(&run, fixture, &title, expressions, with_lld).await;
        let root = format!("/api/drafts/{}", draft.local_id);
        let deployments = format!("{root}/deployments");
        let prepare_create = async || {
            app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
            "connection_id":connection,"revision":draft.revision,"name":title,"create_another":false,
        }))).await
        };
        assert_eq!(prepare_create().await.0, StatusCode::CONFLICT);
        assert_eq!(run.proxy.writes(), sends);
        confirm_patterns(
            &run,
            &draft,
            &targets,
            [&pattern.outside_id, &fixture.second_outside_id],
        )
        .await;
        if with_lld {
            assert_eq!(prepare_create().await.0, StatusCode::CONFLICT);
            assert_eq!(run.proxy.writes(), sends);
            confirm_lld(&run, &draft, &targets).await;
        }
        let (status, create) = prepare_create().await;
        assert_eq!(status, StatusCode::OK, "{create}");
        run.proxy.expect_write(
            "dashboard.create",
            json!({"name":title,"private":"1","display_period":"30",
                "auto_start":"1","pages":[{"name":"Metrics","display_period":"0","widgets":wire}],
            }),
            lost,
        );
        let created = confirm_plan(app, &root, &create, Some(&title)).await;
        sends += 1;
        let result = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(created["state"], result, "{created}");
        check_journal(app, plan_id(&create), result, 1);
        if lost {
            reconcile(app, &run.proxy, plan_id(&create), sends).await;
            check_journal(app, plan_id(&create), "reconciled_verified", 1);
        }
        let deployment = plan_id(&create);
        let (status, linked) = app.call("GET", &deployments, None).await;
        assert_eq!(status, StatusCode::OK, "{linked}");
        let dashboard = &linked["deployments"][0]["dashboard"];
        let dashboardid = dashboard["dashboardid"].as_str().expect("target");
        let before = read_dashboard(app, connection, dashboardid).await;
        assert_eq!(before["userid"], run.fixture.userid);
        assert_eq!(before["users"], json!([]));
        assert_eq!(before["userGroups"], json!([]));
        assert_eq!(before["private"], "1");
        assert_eq!(
            before["pages"][0]["widgets"]
                .as_array()
                .expect("widgets")
                .len(),
            4
        );

        let edited_expressions = [if lost { expressions[0] } else { revised }, revised_second];
        let edit_outside = [
            if lost {
                &pattern.outside_id
            } else {
                new_outside
            },
            new_second_outside,
        ];
        let draft = edit_expressions(app, &draft, edited_expressions, with_lld).await;
        let prepare_update = async || {
            app.call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({
                    "connection_id":connection,"revision":draft.revision,
                    "intent":{"kind":"update_created","deployment_id":deployment},
                })),
            )
            .await
        };
        assert_eq!(prepare_update().await.0, StatusCode::CONFLICT);
        assert_eq!(run.proxy.writes(), sends);
        confirm_patterns(&run, &draft, &targets, edit_outside).await;
        if !lost {
            let faults: &[u8] = if with_lld {
                &[
                    STALE_LLD_INSTANCE,
                    MISSING_LLD_PARENT,
                    STALE_REVISED_OUTSIDE_MATCH,
                    STALE_REVISED_SECOND_PATTERN,
                ]
            } else {
                &[
                    STALE_PREVIOUS_PATTERN_ITEM,
                    STALE_OUTSIDE_MATCH,
                    STALE_REVISED_OUTSIDE_MATCH,
                    STALE_SECOND_PATTERN,
                    STALE_REVISED_SECOND_PATTERN,
                    INCOMPLETE_MATCH_INVENTORY,
                    STALE_OTHER_ITEM,
                    STALE_DASHBOARD,
                    SHARED_TARGET,
                    ROLE_CHANGED,
                    EDIT_DENIED,
                    VERSION_CHANGED,
                ]
            };
            check_update_faults(app, &run.proxy, &root, prepare_update, faults).await;
        }
        let (status, update) = prepare_update().await;
        assert_eq!(status, StatusCode::OK, "{update}");
        let mut expected = before.clone();
        let page = &mut expected["pages"][0];
        let widgets = page["widgets"].as_array_mut().expect("widgets");
        let mut patches = Vec::new();
        for widget in widgets {
            let mut patch = json!({"widgetid":widget["widgetid"]});
            if widget["type"] == "svggraph" {
                for (index, expression) in edited_expressions.into_iter().enumerate() {
                    let field = widget["fields"]
                        .as_array_mut()
                        .expect("Graph fields")
                        .iter_mut()
                        .find(|field| field["name"] == format!("ds.{index}.items.0"))
                        .expect("old expression");
                    assert_eq!(field["value"], expressions[index]);
                    field["value"] = json!(expression);
                }
                patch["fields"] = widget["fields"].clone();
            }
            patches.push(patch);
        }
        run.proxy.expect_write(
            "dashboard.update",
            json!({"dashboardid":dashboardid,"pages":[
                {"dashboard_pageid":page["dashboard_pageid"],"widgets":patches}
            ]}),
            lost,
        );
        let updated = confirm_plan(app, &root, &update, None).await;
        sends += 1;
        assert_eq!(updated["state"], result, "{updated}");
        check_journal(app, plan_id(&update), result, 1);
        if lost {
            let (_, pending) = app.call("GET", &deployments, None).await;
            assert_eq!(pending["deployments"][0]["last_operation_id"], deployment);
            reconcile(app, &run.proxy, plan_id(&update), sends).await;
            check_journal(app, plan_id(&update), "reconciled_verified", 1);
        }
        let mut observed = read_dashboard(app, connection, dashboardid).await;
        sort_dashboard_fields(&mut expected);
        sort_dashboard_fields(&mut observed);
        assert_eq!(observed, expected);
        let (_, after) = app.call("GET", &deployments, None).await;
        assert_eq!(after["deployments"][0]["deployment_id"], deployment);
        assert_eq!(
            after["deployments"][0]["last_operation_id"],
            plan_id(&update)
        );
        assert_eq!(after["deployments"][0]["source_revision"], draft.revision);
        assert_eq!(
            after["deployments"][0]["dashboard"]["pages"],
            dashboard["pages"]
        );
        assert_eq!(run.proxy.writes(), sends);
    }
    let _ = run
        .app
        .call(
            "POST",
            &format!("/api/connections/{}/disconnect", run.connection),
            Some(json!({})),
        )
        .await;
    run.proxy_task.abort();
}

async fn draft(
    run: &RunningFixture,
    fixture: &PatternCardFixture,
    title: &str,
    expressions: [&str; 2],
    with_lld: bool,
) -> (OfflineDashboard, Vec<Value>, Value) {
    let hosts = [
        &run.fixture.hosts[0],
        &run.fixture.hosts[1],
        run.fixture.replacement_host.as_ref().expect("third host"),
    ];
    let mut ids = hosts.map(|host| host.items["zds.au.item"].itemid.clone());
    if with_lld {
        ids[2] = run
            .fixture
            .lld
            .as_ref()
            .expect("LLD fixture")
            .chosen_id
            .clone();
    }
    let items = {
        let service = run.app.connections.service().expect("connections");
        let guard = service.lock().await;
        let reader = guard.reader().expect("reader");
        reader.items_by_ids(&ids).await.expect("live card fixture")
    };
    let mut wire = vec![json!({"type":"svggraph","name":"Graph","x":"0","y":"0",
        "width":"18","height":"4","view_mode":"0","fields":[]})];
    let mut fields = Vec::new();
    for (dataset, (expression, color)) in expressions
        .into_iter()
        .zip(["3366AA", "AA6633"])
        .enumerate()
    {
        let data_type = format!("ds.{dataset}.dataset_type");
        fields.push(json!({"name":data_type,"field_type":0,"registry_state":"known","value":{"kind":"integer","value":1}}));
        wire[0]["fields"]
            .as_array_mut()
            .expect("Graph fields")
            .push(json!({"name":data_type,"type":"0","value":"1"}));
        let selectors = fixture
            .host_names
            .iter()
            .enumerate()
            .map(|(index, host)| (format!("ds.{dataset}.hosts.{index}"), host.as_str()))
            .chain(std::iter::once((
                format!("ds.{dataset}.items.0"),
                expression,
            )));
        for (name, value) in selectors {
            fields.push(json!({"name":name,"field_type":1,"registry_state":"known","value":{"kind":"dynamic_pattern","role":"targets","value":value}}));
            wire[0]["fields"]
                .as_array_mut()
                .expect("Graph fields")
                .push(json!({"name":name,"type":"1","value":value}));
        }
        let color_name = format!("ds.{dataset}.color");
        fields.push(json!({"name":color_name,"field_type":1,"registry_state":"known","value":{"kind":"string","value":color}}));
        wire[0]["fields"]
            .as_array_mut()
            .expect("Graph fields")
            .push(json!({"name":color_name,"type":"1","value":color}));
    }
    let mut widgets = vec![
        json!({"type":"zabbix","id":"graph","name":"Graph","widget_type":"svggraph",
        "registry_state":"known","layout":{"mode":"fixed","x":0,"y":0,"w":18,"h":4},"fields":fields}),
    ];
    let mut catalog_refs = Vec::new();
    let mut catalogs = serde_json::Map::new();
    let mut targets = Vec::new();
    {
        let service = run.app.connections.service().expect("connections");
        let guard = service.lock().await;
        let reader = guard.reader().expect("reader");
        for (index, id) in ids.iter().enumerate() {
            let item = items.iter().find(|item| item.itemid == *id).expect("card");
            let host = &fixture.host_names[index];
            let slot = format!("slot-{index}");
            let catalog = format!("metric-{index}");
            let title = format!("Item {index}");
            let x = 18 + 12 * index;
            let value_type = if item.value_type == 0 {
                "numeric_float"
            } else {
                "numeric_unsigned"
            };
            let metric = json!({"catalog":catalog,"metric":"probe"});
            let host_scope = json!({"role":"targets","selection":"slot","slot_id":slot});
            let layout = json!({"mode":"fixed","x":x,"y":0,"w":12,"h":4});
            let (template, origin, key, metric_origin, card) = if let Some(discovery) =
                &item.discovery
            {
                assert!(with_lld && index == 2);
                let lld = run.fixture.lld.as_ref().expect("LLD fixture");
                assert_eq!(discovery.parent_itemid, lld.parent_id);
                let (template, origin) = reader
                    .portable_prototype_identity(&lld.parent_id)
                    .await
                    .expect("live prototype")
                    .expect("inherited prototype");
                let alternate = lld
                    .candidates
                    .iter()
                    .find(|candidate| *candidate != id)
                    .expect("alternate instance");
                let alternate = reader
                    .items_by_ids(std::slice::from_ref(alternate))
                    .await
                    .expect("other LLD instance");
                let source_key = &alternate.first().expect("source instance").key;
                assert_ne!(source_key, &item.key);
                (
                    template,
                    origin,
                    &discovery.prototype_key,
                    "lld_prototype",
                    json!({
                        "type":"zabbix","id":format!("card-{index}"),"name":title,"widget_type":"item","registry_state":"known","layout":layout,
                        "fields":[{"name":"itemid.0","field_type":4,"registry_state":"known","value":{
                            "kind":"lld_instance","catalog":catalog,"metric":"probe","source_key":source_key,"hosts":host_scope,
                        }}],
                    }),
                )
            } else {
                assert!(!with_lld || index < 2);
                let (template, origin) = reader
                    .portable_item_identity(id)
                    .await
                    .expect("lineage")
                    .expect("inherited card");
                (
                    template,
                    origin,
                    &item.key,
                    "template_item",
                    json!({
                        "type":"item_value","id":format!("card-{index}"),"title":title,"expansion":"single",
                        "layout":layout,"metric":metric,"hosts":host_scope,
                    }),
                )
            };
            catalogs.insert(catalog.clone(), json!({"format":"zdashstitch.metrics/v1","catalog_id":catalog,
                "export_profile":"portable_with_public_keys","source":{"kind":"manual","template_uuid":template},
                "diagnostics":[],"metrics":[{"id":"probe","name":"Probe","selector":{"kind":"key","value":key},
                    "value_type":value_type,"origin":metric_origin,"units":item.units,"uuid":origin}]}));
            catalog_refs.push(json!({"id":catalog,"file":format!("metrics/{catalog}.yaml")}));
            widgets.push(card);
            wire.push(json!({"type":"item","name":title,"x":x.to_string(),"y":"0","width":"12","height":"4",
                "view_mode":"0","fields":[{"name":"itemid.0","type":"4","value":id}]}));
            targets.push(
                json!({"slot_id":slot,"host":{"hostid":item.hostid,"host":host,"name":host}}),
            );
        }
    }
    let bundle = serde_json::from_value(json!({"project":{
        "format":"zdashstitch.project/v2","project_id":"masked-cards","kind":"dashboard",
        "provenance":{"kind":"local"},"declared_compatibility":{"minimum":"8.0.0"},"catalogs":catalog_refs,
        "roles":{"targets":{"cardinality":"many","slots":["slot-0","slot-1","slot-2"]}},
        "root":{"id":"masked-cards","kind":"global","name":title,"pages":[{"id":"page","name":"Metrics","widgets":widgets}]}
    },"catalogs":catalogs})).expect("portable card bundle");
    let package = build_typed_package_bytes(&bundle).expect("portable card package");
    let draft = OfflineDashboardStore::new(run.app.storage.path().to_path_buf())
        .save_imported(read_typed_package_bytes(&package).expect("reopen card package"))
        .expect("save card draft");
    for (index, id) in ids.iter().take(if with_lld { 2 } else { 3 }).enumerate() {
        bind_sources_for(
            &run.app,
            &draft.local_id,
            draft.revision,
            std::slice::from_ref(id),
            &items,
            None,
            (0, index + 1),
        )
        .await;
    }
    (draft, wire, json!(targets))
}

async fn confirm_lld(run: &RunningFixture, draft: &OfflineDashboard, targets: &Value) {
    let lld = run.fixture.lld.as_ref().expect("LLD fixture");
    let root = format!("/api/drafts/{}", draft.local_id);
    let review = json!({"revision":draft.revision,"page_index":0,"widget_index":3,"field_index":0,
        "hostid":targets[2]["host"]["hostid"]});
    let (status, preview) = run
        .app
        .call(
            "POST",
            &format!("{root}/portable-lld-review"),
            Some(review.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let confirm = async |id: &str| {
        run.app
            .call(
                "POST",
                &format!("{root}/portable-lld-confirm"),
                Some(json!({
                    "review":review,"itemid":id,"fingerprint":preview["fingerprint"],
                })),
            )
            .await
    };
    let ordinary = &run
        .fixture
        .replacement_host
        .as_ref()
        .expect("third host")
        .items["zds.au.item"]
        .itemid;
    assert_ne!(confirm(ordinary).await.0, StatusCode::OK);
    let (status, confirmed) = confirm(&lld.chosen_id).await;
    assert_eq!(status, StatusCode::OK, "{confirmed}");
}

async fn confirm_patterns(
    run: &RunningFixture,
    draft: &OfflineDashboard,
    targets: &Value,
    outside: [&str; 2],
) {
    let root = format!("/api/drafts/{}", draft.local_id);
    for field in [1, 2, 3, 4, 7, 8, 9, 10] {
        let review = json!({"revision":draft.revision,"page_index":0,"widget_index":0,"field_index":field,"targets":targets});
        let (status, preview) = run
            .app
            .call(
                "POST",
                &format!("{root}/portable-pattern-review"),
                Some(review.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        let mask = match field {
            4 => Some(0),
            10 => Some(1),
            _ => None,
        };
        if let Some(mask) = mask {
            let matches = preview["visible_matches"]
                .as_array()
                .expect("match inventory");
            assert_eq!(
                matches.iter().filter(|row| row["selected"] == true).count(),
                3
            );
            assert!(
                matches
                    .iter()
                    .any(|row| row["itemid"] == outside[mask] && row["selected"] == false)
            );
            let (_, rejected) = run.app.call("POST", &format!("{root}/portable-pattern-confirm"), Some(json!({
                "review":review,"fingerprint":preview["fingerprint"],"acknowledge_visible_outside":false,
            }))).await;
            assert_eq!(rejected["code"], "clone_pattern_decision_required");
        }
        let (status, confirmed) = run.app.call("POST", &format!("{root}/portable-pattern-confirm"), Some(json!({
            "review":review,"fingerprint":preview["fingerprint"],"acknowledge_visible_outside":mask.is_some(),
        }))).await;
        assert_eq!(status, StatusCode::OK, "{confirmed}");
    }
}

async fn edit_expressions(
    app: &App,
    draft: &OfflineDashboard,
    expressions: [&str; 2],
    with_lld: bool,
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
    let token = lease["token"].as_str().expect("edit lease");
    let mut widgets = vec![json!({"kind":"preserved","widget_id":"graph",
            "patterns":{"ds.0.items.0":expressions[0],"ds.1.items.0":expressions[1]}})];
    widgets.extend((0..if with_lld { 2 } else { 3 }).map(|index| json!({"kind":"item_value","widget_id":format!("card-{index}"),"title":format!("Item {index}"),
        "expansion":"single","metric":{"catalog_id":format!("metric-{index}"),"metric_id":"probe"},
        "hosts":{"role":"targets","selection":"slot","slot_id":format!("slot-{index}")}})));
    if with_lld {
        widgets.push(json!({"kind":"preserved","widget_id":"card-2"}));
    }
    let (status, edited) = app.editor_call(&path, token, json!({"expected_revision":draft.revision,
        "page":{"name":"Metrics","catalogs":draft.catalog_versions,"roles":draft.bundle.project.roles,"widgets":widgets},
    })).await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    let _ = app
        .editor_call(&format!("{path}/edit-session/release"), token, json!({}))
        .await;
    OfflineDashboardStore::new(app.storage.path().to_path_buf())
        .get(&draft.local_id)
        .expect("updated card storage")
        .expect("updated card draft")
}
