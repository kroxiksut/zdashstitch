// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use zdashstitch_zabbix::{ReadOnlyGateway, VersionedDashboardSnapshot, canonical_document};

const MISSING_ITEM: usize = 110;
const CHANGED_UNITS: usize = 111;
const CHANGED_TARGET: usize = 112;
const CHANGED_VERSION: usize = 113;
const LOST_EDITABLE: usize = 114;
const CHANGED_KEY: usize = 115;
const CHANGED_VALUE_TYPE: usize = 116;
const OLD_REFERENCE_IDENTITY: usize = 118;
const NEW_REFERENCE_IDENTITY: usize = 119;
const CHANGED_OWNER: usize = 120;
const CHANGED_WIDGET_ID: usize = 121;
const NEW_MASTER_PARENT_UUID: usize = 122;
const NEW_MASTER_PARENT_OWNER: usize = 123;

pub(super) struct ExpectedUpdate {
    payload: Value,
    new_item: Value,
    old_reference_parent: Value,
    new_reference_parent: Value,
    editable_reads: usize,
    before_send_count: usize,
}

pub(super) fn check_write(lab: &Lab, payload: &Value) -> bool {
    let active = lab.fixed_update.lock().expect("Update scope");
    let Some(active) = active.as_ref() else {
        return false;
    };
    assert_eq!(
        lab.sends.load(Ordering::SeqCst),
        active.before_send_count,
        "one Update after the preceding verified operation"
    );
    assert_ne!(payload["dashboardid"], lab.source);
    assert_eq!(
        canonical_document(payload),
        canonical_document(&active.payload)
    );
    true
}

pub(super) fn is_target_read(lab: &Lab, parameters: &Value) -> bool {
    lab.fixed_update
        .lock()
        .expect("Update scope")
        .as_ref()
        .is_some_and(|scope| parameters["dashboardids"] == json!([scope.payload["dashboardid"]]))
}

pub(super) fn observe_read(lab: &Lab, method: &str, parameters: &Value, response: &mut Value) {
    let mut active = lab.fixed_update.lock().expect("Update scope");
    let Some(active) = active.as_mut() else {
        return;
    };
    let fault = lab.changed_evidence.load(Ordering::SeqCst);
    if method == "apiinfo.version" && fault == CHANGED_VERSION {
        response["result"] = json!("8.0.1");
    }
    if method == "item.get"
        && let Some(items) = response["result"].as_array_mut()
    {
        let changed_parent = match fault {
            OLD_REFERENCE_IDENTITY => &active.old_reference_parent,
            NEW_REFERENCE_IDENTITY => &active.new_reference_parent,
            _ => &Value::Null,
        };
        if !changed_parent.is_null() {
            for item in items
                .iter_mut()
                .filter(|item| item["itemid"] == *changed_parent && item.get("uuid").is_some())
            {
                item["uuid"] = json!("fe000000000000000000000000000000");
            }
        }
        if fault == MISSING_ITEM {
            items.retain(|item| item["itemid"] != active.new_item);
        } else if let Some(item) = items
            .iter_mut()
            .find(|item| item["itemid"] == active.new_item)
        {
            match fault {
                CHANGED_UNITS => item["units"] = json!("synthetic-drift"),
                CHANGED_KEY => item["key_"] = json!("synthetic.drift"),
                CHANGED_VALUE_TYPE if item["value_type"] == "0" => {
                    item["value_type"] = json!("3");
                }
                CHANGED_VALUE_TYPE => item["value_type"] = json!("0"),
                _ => {}
            }
        }
    }
    if method != "dashboard.get"
        || parameters["dashboardids"] != json!([active.payload["dashboardid"]])
    {
        return;
    }
    if parameters["editable"] == true {
        if fault == LOST_EDITABLE && active.editable_reads > 0 {
            response["result"] = json!([]);
        }
        active.editable_reads += 1;
        return;
    }
    for dashboard in response["result"].as_array_mut().into_iter().flatten() {
        match fault {
            CHANGED_TARGET => dashboard["name"] = json!("Externally edited synthetic title"),
            CHANGED_OWNER => dashboard["userid"] = json!("999999"),
            CHANGED_WIDGET_ID => dashboard["pages"][0]["widgets"][0]["widgetid"] = json!("999999"),
            _ => {}
        }
        for page in dashboard["pages"].as_array_mut().into_iter().flatten() {
            if let Some(widgets) = page["widgets"].as_array_mut() {
                widgets.reverse();
                for widget in widgets {
                    if let Some(fields) = widget["fields"].as_array_mut() {
                        fields.reverse();
                    }
                }
            }
        }
    }
}

pub(super) struct UpdateCase<'a> {
    pub app: &'a mut App,
    pub lab: &'a Lab,
    pub observer: &'a ReadOnlyGateway,
    pub connection: &'a str,
    pub local_id: &'a str,
    pub revision: u64,
    pub widgets: &'a [Value],
    pub deployment: &'a Value,
    pub before: &'a VersionedDashboardSnapshot,
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn append_clock(
    app: &mut App,
    lab: &Lab,
    observer: &ReadOnlyGateway,
    connection: &str,
    bundle: &zdashstitch_core::formats::TypedPortableBundle,
    local_id: &str,
    deployment: &Value,
    before: &VersionedDashboardSnapshot,
) -> (VersionedDashboardSnapshot, String) {
    use zdashstitch_application::offline_pages::OfflinePageStore;
    use zdashstitch_core::formats::{Layout, ProjectKind, ProjectProvenance, ProjectRoot, Widget};
    let mut source = bundle.clone();
    let ProjectRoot::Dashboard(root) = &source.project.root else {
        panic!("dashboard")
    };
    let mut page = root.pages[0].clone();
    page.name = "Clock page".into();
    page.display_period = None;
    page.widgets.retain(
        |widget| matches!(widget, Widget::Zabbix {widget_type,..} if widget_type == "clock"),
    );
    let [
        Widget::Zabbix {
            name,
            fields,
            header,
            layout,
            ..
        },
    ] = page.widgets.as_mut_slice()
    else {
        panic!("Clock")
    };
    *name = "Clock".into();
    *header = None;
    fields.clear();
    *layout = Layout::Fixed {
        x: 0,
        y: 0,
        w: 18,
        h: 4,
    };
    source.project.kind = ProjectKind::Page;
    source.project.provenance = ProjectProvenance::Local;
    source.project.catalogs.clear();
    source.project.roles.clear();
    source.catalogs.clear();
    source.project.root = ProjectRoot::Page(page);
    let store = OfflinePageStore::new(app.storage.path().to_owned());
    let draft = store
        .save_imported(source)
        .expect("independent Clock draft");
    let root = format!("/api/drafts/{}", draft.local_id);
    let target = before.dashboard_id();
    let anchor = &before.raw_api_document()["pages"][0]["dashboard_pageid"];
    let input = json!({"revision":draft.revision,"connection_id":connection,
        "intent":{"kind":"append_page","dashboardid":target,"after_pageid":anchor}});
    let plan_path = format!("{root}/portable-publication/update-plan");
    let confirm_path = format!("{root}/publication/confirm");
    let preview = async |app: &App| {
        let (status, result) = app.call("POST", &plan_path, Some(input.clone())).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "Append plan: {} {:?}",
            result["code"],
            result["params"]
        );
        assert_eq!(result["plan"]["write_requests"], 1);
        result
    };
    let confirm = async |app: &App, plan: &Value| {
        app.call(
            "POST",
            &confirm_path,
            Some(json!({
                "confirmed":true,"handle":plan["handle"],"plan_id":plan["plan"]["plan_id"]
            })),
        )
        .await
    };
    let mut no_anchor = input.clone();
    no_anchor["intent"]["after_pageid"] = Value::Null;
    assert_eq!(
        app.call("POST", &plan_path, Some(no_anchor)).await.0,
        StatusCode::CONFLICT
    );
    let mut wrong_anchor = input.clone();
    wrong_anchor["intent"]["after_pageid"] = json!("999999999");
    assert_eq!(
        app.call("POST", &plan_path, Some(wrong_anchor)).await.0,
        StatusCode::CONFLICT
    );
    let added = json!({"name":"Clock page","display_period":"0","widgets":[{
        "type":"clock","name":"Clock","x":"0","y":"0","width":"18","height":"4","view_mode":"0","fields":[]
    }]});
    *lab.fixed_update.lock().expect("Append scope") = Some(ExpectedUpdate {
        payload: json!({"dashboardid":target,"pages":[{"dashboard_pageid":anchor},added]}),
        new_item: Value::Null,
        old_reference_parent: Value::Null,
        new_reference_parent: Value::Null,
        editable_reads: 0,
        before_send_count: 1,
    });
    for fault in [CHANGED_TARGET, CHANGED_VERSION, LOST_EDITABLE] {
        let plan = preview(app).await;
        lab.fixed_update
            .lock()
            .expect("Append scope")
            .as_mut()
            .expect("scope")
            .editable_reads = 0;
        lab.changed_evidence.store(fault, Ordering::SeqCst);
        let (_, result) = confirm(app, &plan).await;
        lab.changed_evidence.store(0, Ordering::SeqCst);
        assert_ne!(result["state"], "verified");
        assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
    }
    let plan = preview(app).await;
    lab.role_revoked.store(true, Ordering::SeqCst);
    let (_, refused) = confirm(app, &plan).await;
    lab.role_revoked.store(false, Ordering::SeqCst);
    assert_ne!(refused["state"], "verified");
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
    let plan = preview(app).await;
    let lost = lab.extended.as_ref().expect("fixture")["portable_update"]["lost_ack"] == true;
    lab.drop_response.store(lost, Ordering::SeqCst);
    let (status, report) = confirm(app, &plan).await;
    assert_eq!(status, StatusCode::OK, "Append: {}", report["code"]);
    assert_eq!(
        report["state"],
        if lost { "unknown_outcome" } else { "verified" }
    );
    assert_eq!(lab.sends.load(Ordering::SeqCst), 2);
    if lost {
        lab.hide_copy.store(false, Ordering::SeqCst);
        app.reopen().await;
        let (status, _) = app
            .call(
                "POST",
                &format!("/api/connections/{connection}/connect"),
                Some(json!({"secret":env("ZDS_CLONE_PASSWORD")})),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        let (_, target_recovery) = app
            .call("GET", &format!("/api/drafts/{local_id}/deployments"), None)
            .await;
        assert_eq!(
            target_recovery["recovery"].as_array().map(Vec::len),
            Some(1)
        );
        let operation = plan["plan"]["plan_id"].as_str().expect("plan id");
        for _ in 0..2 {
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
        }
        assert_eq!(
            app.call(
                "POST",
                &format!("/api/connections/{connection}/enable-writes"),
                Some(json!({"confirmed":true}))
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    let (status, linked) = app
        .call("GET", &format!("/api/drafts/{local_id}/deployments"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(linked["recovery"], json!([]));
    let projected = &linked["deployments"][0];
    for key in ["deployment_id", "project_id", "root_id", "source_revision"] {
        assert_eq!(projected[key], deployment[key], "{key}");
    }
    assert_eq!(
        projected["dashboard"]["pages"],
        deployment["dashboard"]["pages"]
    );
    assert_eq!(projected["last_operation_id"], plan["plan"]["plan_id"]);
    let actual = observer
        .dashboard_snapshot(connection, target)
        .await
        .expect("readback")
        .expect("target");
    let mut raw = actual.raw_api_document().clone();
    assert_eq!(raw["pages"].as_array().map(Vec::len), Some(2));
    let mut observed_clock = raw["pages"]
        .as_array_mut()
        .expect("pages")
        .pop()
        .expect("Clock page");
    assert_ne!(observed_clock["dashboard_pageid"], *anchor);
    observed_clock
        .as_object_mut()
        .expect("page")
        .remove("dashboard_pageid")
        .expect("allocated page id");
    observed_clock["widgets"][0]
        .as_object_mut()
        .expect("widget")
        .remove("widgetid")
        .expect("allocated widget id");
    assert_eq!(
        canonical_document(&observed_clock),
        canonical_document(&added)
    );
    assert_eq!(
        canonical_document(&raw),
        canonical_document(before.raw_api_document())
    );
    assert_eq!(
        app.call("POST", &plan_path, Some(input)).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(lab.sends.load(Ordering::SeqCst), 2);
    (
        actual,
        plan["plan"]["plan_id"]
            .as_str()
            .expect("Append operation ID")
            .to_owned(),
    )
}

#[allow(clippy::too_many_arguments)]
async fn grow_draft(
    app: &App,
    local_id: &str,
    revision: u64,
    graph_id: &str,
    external_field: &str,
    options: &Value,
    target: &Value,
    update_intent: &Value,
) -> u64 {
    let local = format!("/api/library/offline-dashboards/{local_id}");
    let root = format!("/api/drafts/{local_id}");
    let (_, dashboard) = app.call("GET", &local, None).await;
    let page = &dashboard["bundle"]["project"]["root"]["pages"][0];
    let page_path = format!("{local}/pages/{}", page["id"].as_str().expect("page ID"));
    let (status, view) = app.call("GET", &page_path, None).await;
    assert_eq!(status, StatusCode::OK);
    let inspected = &view["copied_graph_rows"][graph_id];
    assert_eq!(
        inspected["state"], "editable",
        "fixed Graph editor: {}",
        inspected["reason"]
    );
    let mut datasets = inspected["datasets"].clone();
    assert_eq!(datasets.as_array().map(Vec::len), Some(1));
    let rows = datasets[0]["rows"]
        .as_array_mut()
        .expect("explicit Graph rows");
    assert_eq!(rows.len(), 2);
    let index = usize::from(external_field.ends_with(".1"));
    let mut added = rows[index].clone();
    added["hosts"]["slot_id"] = json!("node-growth");
    added["color"] = json!("00AA77");
    if let Some(metric) = options["distinct_metric"]["id"].as_str() {
        assert_ne!(added["metric_id"], metric);
        added["metric_id"] = json!(metric);
    }
    rows.push(added);
    let mut roles = dashboard["bundle"]["project"]["roles"].clone();
    roles["nodes"]["slots"]
        .as_array_mut()
        .expect("named slots")
        .push(json!("node-growth"));
    let widgets = page["widgets"]
        .as_array()
        .expect("widgets")
        .iter()
        .map(|widget| {
            let mut choice = json!({"kind":"preserved","widget_id":widget["id"]});
            if widget["id"] == graph_id {
                choice["graph_rows"] = datasets.clone();
            }
            choice
        })
        .collect::<Vec<_>>();
    let (_, lease) = app
        .call(
            "POST",
            &format!("{page_path}/edit-session"),
            Some(json!({"take_over":false})),
        )
        .await;
    let token = lease["token"].as_str().expect("editor lease");
    let (status, edited) = app.editor_call(&page_path, token, json!({
        "expected_revision":revision,"page":{"name":page["name"],
            "display_period":page["display_period"],"catalogs":dashboard["catalog_versions"],
            "roles":roles,"widgets":widgets}
    })).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "growth edit: {} {:?}",
        edited["code"],
        edited["params"]
    );
    let revision = edited["revision"].as_u64().expect("grown revision");
    assert_eq!(
        app.editor_call(
            &format!("{page_path}/edit-session/release"),
            token,
            json!({})
        )
        .await
        .0,
        StatusCode::OK
    );
    let mut unbound = update_intent.clone();
    unbound["revision"] = json!(revision);
    let (status, response) = app
        .call(
            "POST",
            &format!("{root}/portable-publication/update-plan"),
            Some(unbound),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "unconfirmed growth plan: {}",
        response["code"]
    );
    assert!(response["handle"].is_null());
    let (status, reopened) = app.call("GET", &page_path, None).await;
    assert_eq!(status, StatusCode::OK);
    let inspected = &reopened["copied_graph_rows"][graph_id];
    assert_eq!(inspected["state"], "editable");
    assert_eq!(inspected["datasets"], datasets);
    let prior = target["pages"][0]["widgets"]
        .as_array()
        .expect("target widgets");
    let top = prior
        .iter()
        .find(|widget| widget["type"] == "tophosts")
        .expect("Top hosts");
    let top_host = top["fields"]
        .as_array()
        .expect("Top fields")
        .iter()
        .find(|field| field["name"] == "hostids.0")
        .expect("Top host")["value"]
        .clone();
    for (widget_index, widget) in reopened["bundle"]["project"]["root"]["widgets"]
        .as_array()
        .expect("reopened widgets")
        .iter()
        .enumerate()
    {
        let existing = prior
            .iter()
            .find(|candidate| candidate["type"] == widget["widget_type"])
            .expect("target widget");
        for (field_index, field) in widget["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .enumerate()
        {
            let item = if field["name"] == "ds.0.itemids.2" {
                options["itemid"].clone()
            } else if field["value"]["kind"] == "metric" {
                existing["fields"]
                    .as_array()
                    .expect("wire fields")
                    .iter()
                    .find(|candidate| candidate["name"] == field["name"])
                    .expect("retained field")["value"]
                    .clone()
            } else if field["value"]["kind"] == "host" {
                Value::Null
            } else {
                continue;
            };
            let host = if field["name"] == "ds.0.itemids.2" {
                options["hostid"].clone()
            } else if item.is_null() || item != options["old_itemid"] {
                top_host.clone()
            } else {
                options["old_hostid"].clone()
            };
            let review = json!({"revision":revision,"page_index":0,"widget_index":widget_index,
                "field_index":field_index,"hostid":host});
            let (status, result) = app
                .call(
                    "POST",
                    &format!("{root}/portable-lld-review"),
                    Some(review.clone()),
                )
                .await;
            assert_eq!(
                status,
                StatusCode::OK,
                "growth review: {} {:?}",
                result["code"],
                result["params"]
            );
            let (status, result) = app
                .call(
                    "POST",
                    &format!("{root}/portable-lld-confirm"),
                    Some(json!({
                "review":review,"itemid":item,"fingerprint":result["fingerprint"]})),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "growth binding: {}", result["code"]);
        }
    }
    revision
}

pub(super) async fn exercise(case: UpdateCase<'_>) {
    let UpdateCase {
        app,
        lab,
        observer,
        connection,
        local_id,
        revision,
        widgets,
        deployment,
        before,
    } = case;
    let before_send_count = lab.sends.load(Ordering::SeqCst);
    let options = &lab.extended.as_ref().expect("fixture")["portable_update"];
    let field_name = before.raw_api_document()["pages"][0]["widgets"]
        .as_array()
        .expect("target widgets")
        .iter()
        .find(|widget| widget["type"] == "svggraph")
        .expect("target Graph")["fields"]
        .as_array()
        .expect("target Graph fields")
        .iter()
        .find(|field| {
            field["value"] == options["old_itemid"]
                && matches!(
                    field["name"].as_str(),
                    Some("ds.0.itemids.0" | "ds.0.itemids.1")
                )
        })
        .expect("indexed external Graph row")["name"]
        .as_str()
        .expect("row field name");
    let root = format!("/api/drafts/{local_id}");
    let growth = options["growth"] == true;
    let mut input = json!({"revision":revision,"connection_id":connection,
        "intent":{"kind":"update_created","deployment_id":deployment["deployment_id"]}});
    let plan_path = format!("{root}/portable-publication/update-plan");
    let confirm_path = format!("{root}/publication/confirm");
    let (status, no_op) = app.call("POST", &plan_path, Some(input.clone())).await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "unchanged graph: {}",
        no_op["code"]
    );
    assert!(no_op["handle"].is_null());

    let changed_metric = options["distinct_metric"].is_object();
    let revision = if growth {
        let graph_id = widgets
            .iter()
            .find(|widget| widget["widget_type"] == "svggraph")
            .expect("draft Graph")["id"]
            .as_str()
            .expect("Graph ID");
        let revision = grow_draft(
            app,
            local_id,
            revision,
            graph_id,
            field_name,
            options,
            before.raw_api_document(),
            &input,
        )
        .await;
        input["revision"] = json!(revision);
        revision
    } else {
        revision
    };
    let preview = async |app: &App| {
        let (status, response) = app.call("POST", &plan_path, Some(input.clone())).await;
        assert_eq!(status, StatusCode::OK, "Update plan: {}", response["code"]);
        assert_eq!(response["plan"]["api_method"], "dashboard.update");
        assert_eq!(response["plan"]["write_requests"], 1);
        assert_eq!(
            response["plan"]["changes"].as_array().map(Vec::len),
            Some(if growth { 2 } else { 1 })
        );
        if !growth {
            assert_eq!(response["plan"]["changes"][0]["name"], field_name);
        }
        if let Some(key) = options["reference_key"].as_str() {
            let field = if growth { "ds.0.itemids.2" } else { field_name };
            let change = response["plan"]["changes"]
                .as_array()
                .expect("changes")
                .iter()
                .find(|change| change["name"] == field)
                .expect("Graph row change");
            let old = options["old_host_label"].as_str().expect("old host label");
            let new = options["host_label"].as_str().expect("new host label");
            let new_key = options["distinct_metric"]["selector"]["value"]
                .as_str()
                .unwrap_or(key);
            if !growth {
                assert_eq!(change["before"], format!("{old} / {key}"));
            }
            assert_eq!(change["after"], format!("{new} / {new_key}"));
        }
        response
    };
    let confirm = async |app: &App, plan: &Value| {
        app.call(
            "POST",
            &confirm_path,
            Some(json!({
                "confirmed":true,"handle":plan["handle"],"plan_id":plan["plan"]["plan_id"]
            })),
        )
        .await
    };

    let mut expected = before.raw_api_document().clone();
    let dashboardid = before.dashboard_id();
    assert_eq!(
        expected["name"],
        format!("{} HTTP portable fixed", lab.title)
    );
    assert_ne!(dashboardid, lab.source);
    let pageid = expected["pages"][0]["dashboard_pageid"].clone();
    let graph_index = widgets
        .iter()
        .position(|widget| widget["widget_type"] == "svggraph")
        .expect("draft Graph");
    let field_index = widgets[graph_index]["fields"]
        .as_array()
        .expect("draft fields")
        .iter()
        .position(|field| field["name"] == field_name)
        .expect("draft external row");
    let widgets = expected["pages"][0]["widgets"]
        .as_array_mut()
        .expect("target widgets");
    let graph = widgets
        .iter()
        .position(|widget| widget["type"] == "svggraph")
        .expect("target Graph");
    let mut patches = widgets
        .iter()
        .map(|widget| json!({"widgetid":widget["widgetid"]}))
        .collect::<Vec<_>>();
    let fields = widgets[graph]["fields"]
        .as_array_mut()
        .expect("target Graph fields");
    let field = fields
        .iter_mut()
        .find(|field| field["name"] == field_name)
        .expect("target external row");
    let new_item = options["itemid"].clone();
    let new_host = options["hostid"].clone();
    assert!(
        new_item
            .as_str()
            .is_some_and(zdashstitch_zabbix::is_zabbix_id)
    );
    assert!(
        new_host
            .as_str()
            .is_some_and(zdashstitch_zabbix::is_zabbix_id)
    );
    assert_eq!(field["value"], options["old_itemid"]);
    assert_ne!(field["value"], new_item);
    if changed_metric && options["reference_key"].is_null() {
        let items = observer
            .items_by_ids(&[
                options["old_itemid"].as_str().expect("old item").to_owned(),
                new_item.as_str().expect("new item").to_owned(),
            ])
            .await
            .expect("independent metric inventory");
        let prior = items
            .iter()
            .find(|item| item.itemid == options["old_itemid"])
            .expect("previous external metric");
        let added = items
            .iter()
            .find(|item| item.itemid == new_item)
            .expect("added metric");
        assert_ne!(added.key, prior.key);
        assert_ne!(added.units, prior.units);
        assert_ne!(added.value_type, prior.value_type);
        assert_eq!(added.key, options["distinct_metric"]["selector"]["value"]);
        assert_eq!(added.units, options["distinct_metric"]["units"]);
        assert_eq!(added.hostid, new_host);
    }
    if growth {
        fields.push(json!({"name":"ds.0.itemids.2","type":"4","value":new_item}));
        fields.push(json!({"name":"ds.0.color.2","type":"1","value":"00AA77"}));
    } else {
        field["value"] = new_item.clone();
    }
    patches[graph]["fields"] = json!(fields);

    if !growth {
        let review = json!({"revision":revision,"page_index":0,"widget_index":graph_index,
        "field_index":field_index,"hostid":new_host});
        let (status, result) = app
            .call(
                "POST",
                &format!("{root}/portable-lld-review"),
                Some(review.clone()),
            )
            .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "review replacement: {}",
            result["code"]
        );
        let (status, saved) = app
            .call(
                "POST",
                &format!("{root}/portable-lld-confirm"),
                Some(json!({
                    "review":review,"itemid":new_item,"fingerprint":result["fingerprint"]
                })),
            )
            .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "confirm replacement: {}",
            saved["code"]
        );
    }
    let mut payload =
        json!({"dashboardid":dashboardid,"pages":[{"dashboard_pageid":pageid,"widgets":patches}]});
    if expected["pages"]
        .as_array()
        .is_some_and(|pages| pages.len() == 2)
    {
        payload["pages"].as_array_mut().expect("pages").push(json!({
            "dashboard_pageid": expected["pages"][1]["dashboard_pageid"]
        }));
    }
    *lab.fixed_update.lock().expect("Update scope") = Some(ExpectedUpdate {
        payload,
        new_item,
        old_reference_parent: options["old_reference_parent"].clone(),
        new_reference_parent: options["new_reference_parent"].clone(),
        editable_reads: 0,
        before_send_count,
    });
    let mut faults = vec![
        MISSING_ITEM,
        CHANGED_UNITS,
        CHANGED_KEY,
        CHANGED_VALUE_TYPE,
        CHANGED_TARGET,
        CHANGED_OWNER,
        CHANGED_WIDGET_ID,
        CHANGED_VERSION,
        LOST_EDITABLE,
    ];
    if lab
        .extended
        .as_ref()
        .is_some_and(|fixture| fixture["clickhouse_reference"] == true)
    {
        faults.extend([105, 106, 107, 108, 117]);
    }
    if !options["new_reference_parent"].is_null() {
        for fault in [OLD_REFERENCE_IDENTITY, NEW_REFERENCE_IDENTITY] {
            lab.changed_evidence.store(fault, Ordering::SeqCst);
            let (status, plan) = app.call("POST", &plan_path, Some(input.clone())).await;
            lab.changed_evidence.store(0, Ordering::SeqCst);
            assert_eq!(
                status,
                StatusCode::CONFLICT,
                "identity drift accepted during planning"
            );
            assert!(plan["handle"].is_null());
            assert_eq!(lab.sends.load(Ordering::SeqCst), before_send_count);
        }
        faults.extend([OLD_REFERENCE_IDENTITY, NEW_REFERENCE_IDENTITY]);
        let lineage = &lab.extended.as_ref().expect("fixture")["reference_lineage"];
        assert_ne!(
            lineage["prior"]["master_parent"],
            lineage["next"]["master_parent"]
        );
        faults.extend([NEW_MASTER_PARENT_UUID, NEW_MASTER_PARENT_OWNER]);
    }
    for fault in faults {
        let plan = preview(app).await;
        lab.fixed_update
            .lock()
            .expect("Update scope")
            .as_mut()
            .expect("approved target")
            .editable_reads = 0;
        lab.changed_evidence.store(fault, Ordering::SeqCst);
        let (status, refused) = confirm(app, &plan).await;
        lab.changed_evidence.store(0, Ordering::SeqCst);
        assert!(
            status == StatusCode::OK || status == StatusCode::CONFLICT,
            "fault {fault}: {}",
            refused["code"]
        );
        assert_ne!(refused["state"], "verified");
        assert_eq!(
            lab.sends.load(Ordering::SeqCst),
            before_send_count,
            "fault {fault} reached transport"
        );
        if fault == LOST_EDITABLE {
            assert_eq!(
                lab.fixed_update
                    .lock()
                    .expect("Update scope")
                    .as_ref()
                    .expect("approved target")
                    .editable_reads,
                2
            );
        }
    }
    let plan = preview(app).await;
    lab.role_revoked.store(true, Ordering::SeqCst);
    let (_, refused) = confirm(app, &plan).await;
    lab.role_revoked.store(false, Ordering::SeqCst);
    assert_ne!(refused["state"], "verified");
    assert_eq!(lab.sends.load(Ordering::SeqCst), before_send_count);

    let plan = preview(app).await;
    let lost = options["lost_ack"] == true;
    lab.drop_response.store(lost, Ordering::SeqCst);
    let (status, report) = confirm(app, &plan).await;
    assert_eq!(status, StatusCode::OK, "Update: {}", report["code"]);
    assert_eq!(
        report["state"],
        if lost { "unknown_outcome" } else { "verified" }
    );
    assert_eq!(lab.sends.load(Ordering::SeqCst), before_send_count + 1);
    assert_eq!(confirm(app, &plan).await.0, StatusCode::NOT_FOUND);
    if lost {
        lab.hide_copy.store(false, Ordering::SeqCst);
        app.reopen().await;
        let (status, _) = app
            .call(
                "POST",
                &format!("/api/connections/{connection}/connect"),
                Some(json!({"secret":env("ZDS_CLONE_PASSWORD")})),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        let plan_id = plan["plan"]["plan_id"].as_str().expect("Update plan ID");
        let path = format!("/api/publication/journal/{plan_id}/reconcile");
        for _ in 0..2 {
            let (status, _) = app.call("POST", &path, Some(json!({}))).await;
            assert_eq!(status, StatusCode::OK, "read-only Update reconciliation");
        }
    }
    let (status, updated) = app.call("GET", &format!("{root}/deployments"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["deployments"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        updated["deployments"][0]["deployment_id"],
        deployment["deployment_id"]
    );
    assert_eq!(
        updated["deployments"][0]["last_operation_id"],
        plan["plan"]["plan_id"]
    );
    assert_eq!(
        updated["deployments"][0]["dashboard"]["pages"],
        deployment["dashboard"]["pages"]
    );
    assert_eq!(updated["recovery"], json!([]));
    let actual = observer
        .dashboard_snapshot(connection, dashboardid)
        .await
        .expect("read-back")
        .expect("updated target");
    assert_eq!(
        canonical_document(actual.raw_api_document()),
        canonical_document(&expected),
        "complete independent Update read-back"
    );
    assert_eq!(lab.sends.load(Ordering::SeqCst), before_send_count + 1);
}
