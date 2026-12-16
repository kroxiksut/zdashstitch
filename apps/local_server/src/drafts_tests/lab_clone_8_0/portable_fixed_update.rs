// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use zdashstitch_zabbix::{ReadOnlyGateway, VersionedDashboardSnapshot, canonical_document};

const MISSING_ITEM: usize = 110;
const CHANGED_UNITS: usize = 111;
const CHANGED_TARGET: usize = 112;
const CHANGED_VERSION: usize = 113;
const LOST_EDITABLE: usize = 114;

pub(super) struct ExpectedUpdate {
    payload: Value,
    new_item: Value,
    editable_reads: usize,
}

pub(super) fn check_write(lab: &Lab, payload: &Value) -> bool {
    let active = lab.fixed_update.lock().expect("Update scope");
    let Some(active) = active.as_ref() else {
        return false;
    };
    assert_eq!(
        lab.sends.load(Ordering::SeqCst),
        1,
        "one Update after the isolated Create"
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
        if fault == MISSING_ITEM {
            items.retain(|item| item["itemid"] != active.new_item);
        } else if fault == CHANGED_UNITS
            && let Some(item) = items
                .iter_mut()
                .find(|item| item["itemid"] == active.new_item)
        {
            item["units"] = json!("synthetic-drift");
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
        if fault == CHANGED_TARGET {
            dashboard["name"] = json!("Externally edited synthetic title");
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
    let input = json!({"revision":revision,"connection_id":connection,
        "intent":{"kind":"update_created","deployment_id":deployment["deployment_id"]}});
    let plan_path = format!("{root}/portable-publication/update-plan");
    let confirm_path = format!("{root}/publication/confirm");
    let preview = async |app: &App| {
        let (status, response) = app.call("POST", &plan_path, Some(input.clone())).await;
        assert_eq!(status, StatusCode::OK, "Update plan: {}", response["code"]);
        assert_eq!(response["plan"]["api_method"], "dashboard.update");
        assert_eq!(response["plan"]["write_requests"], 1);
        assert_eq!(
            response["plan"]["changes"].as_array().map(Vec::len),
            Some(1)
        );
        assert_eq!(response["plan"]["changes"][0]["name"], field_name);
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

    let (status, no_op) = app.call("POST", &plan_path, Some(input.clone())).await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "unchanged graph: {}",
        no_op["code"]
    );
    assert!(no_op["handle"].is_null());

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
    field["value"] = new_item.clone();
    patches[graph]["fields"] = json!(fields);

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
    *lab.fixed_update.lock().expect("Update scope") = Some(ExpectedUpdate {
        payload: json!({"dashboardid":dashboardid,"pages":[{"dashboard_pageid":pageid,"widgets":patches}]}),
        new_item,
        editable_reads: 0,
    });
    for fault in [
        MISSING_ITEM,
        CHANGED_UNITS,
        CHANGED_TARGET,
        CHANGED_VERSION,
        LOST_EDITABLE,
    ] {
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
            1,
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
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);

    let plan = preview(app).await;
    let lost = options["lost_ack"] == true;
    lab.drop_response.store(lost, Ordering::SeqCst);
    let (status, report) = confirm(app, &plan).await;
    assert_eq!(status, StatusCode::OK, "Update: {}", report["code"]);
    assert_eq!(
        report["state"],
        if lost { "unknown_outcome" } else { "verified" }
    );
    assert_eq!(lab.sends.load(Ordering::SeqCst), 2);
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
    assert_eq!(lab.sends.load(Ordering::SeqCst), 2);
}
