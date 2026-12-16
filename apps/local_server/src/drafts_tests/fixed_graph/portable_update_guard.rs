// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use std::fs;
use zdashstitch_application::offline_dashboards::{OfflineDashboard, OfflineDashboardStore};
use zdashstitch_zabbix::{
    CreateRejectionCode, DashboardAccessSelection, PortableGraphChange, VersionedDashboardSnapshot,
};

const DEPLOYMENT: &str = "zds-test-fixed-scope";
const CONTRACT: &str = "update_portable_fixed_global_view_8_0_0";

fn linked_draft(store: &OfflineDashboardStore) -> OfflineDashboard {
    let page = |id, widget| {
        json!({"id":id,"name":"Clock page","widgets":[{
            "id":widget,"type":"zabbix","widget_type":"clock","name":"Clock",
            "layout":{"mode":"fixed","x":0,"y":0,"w":18,"h":4},"registry_state":"known","fields":[]
        }]})
    };
    let draft = serde_json::from_value(json!({"project":{
        "format":"zdashstitch.project/v5","project_id":"synthetic-draft","kind":"dashboard",
        "provenance":{"kind":"local"},"declared_compatibility":{"minimum":"8.0.0"},
        "catalogs":[],"roles":{},"root":{"id":"synthetic-draft","kind":"global","name":"Synthetic draft",
        "pages":[page("first","clock-a"),page("second","clock-b")]}
    },"catalogs":{}}))
    .unwrap_or_else(|error| panic!("draft fixture: {error}"));
    store
        .save_imported(draft)
        .unwrap_or_else(|error| panic!("save fixture: {error}"))
}

fn target_dashboards() -> (Value, Value) {
    let mut protected = source_dashboard();
    let fields = protected["pages"][0]["widgets"][4]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("Graph fields"));
    fields.splice(
        0..3,
        [
            json!({"name":"ds.0.dataset_type","type":0,"value":"0"}),
            json!({"name":"ds.0.itemids.0","type":4,"value":"201"}),
            json!({"name":"ds.0.itemids.1","type":4,"value":"202"}),
            json!({"name":"ds.0.color.0","type":1,"value":"ABCDEF"}),
            json!({"name":"ds.0.color.1","type":1,"value":"414243"}),
        ],
    );
    let clock = |page, widget| {
        json!({"dashboard_pageid":page,"name":"Clock page","display_period":"0","widgets":[{
            "widgetid":widget,"type":"clock","name":"Clock","x":"0","y":"0","width":"18","height":"4","view_mode":"0","fields":[]
        }]})
    };
    let mut ordinary = protected.clone();
    ordinary["pages"] = json!([clock("41", "111"), clock("42", "112")]);
    protected["pages"] = json!([ordinary["pages"][0], protected["pages"][0]]);
    (ordinary, protected)
}

#[tokio::test]
async fn portable_update_rejects_fixed_global_view_on_a_later_target_page() {
    let (ordinary, protected) = target_dashboards();
    let app = App::start(Script {
        snapshots: VecDeque::from([json!([ordinary])]),
        list: json!({"memory_fixture":true,"exact_8_0":true}),
        methods: Vec::new(),
    })
    .await;
    let connection = app.connect().await;
    request(
        &app,
        "POST",
        &format!("/api/connections/{connection}/enable-writes"),
        Some(json!({"confirmed":true})),
        StatusCode::OK,
    )
    .await;

    let store = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    let draft = linked_draft(&store);
    let other = linked_draft(&store);
    let service = app
        .connections
        .service()
        .unwrap_or_else(|| panic!("connection service"));
    {
        let service = service.lock().await;
        let writer = service
            .portable_writer()
            .unwrap_or_else(|| panic!("portable writer"));
        let reader = writer.reader();
        let snapshot = reader
            .dashboard_snapshot(&connection, "501")
            .await
            .unwrap_or_else(|error| panic!("ordinary snapshot: {error}"))
            .unwrap_or_else(|| panic!("ordinary target"));
        let entry = json!([{"endpoint_fingerprint":reader.identity().endpoint_fingerprint(),
            "state":{"format":"zdashstitch.deployment-state/v2","storage_scope":"local_only",
            "project_id":draft.local_id,"root_id":draft.local_id,"source_revision":draft.revision,
            "connection_id":connection,"deployment_id":DEPLOYMENT,"adapter_id":snapshot.adapter_id(),
            "target_server_version":"8.0.0","server_identity_fingerprint":reader.identity().fingerprint(),
            "status":"verified","last_verified_at":"2026-01-01T00:00:00Z","last_operation_id":DEPLOYMENT,
            "dashboard_name":ordinary["name"],"dashboard":{"logical_id":draft.local_id,
            "dashboardid":"501","fingerprint":snapshot.fingerprint(),"pages":[
                {"logical_id":"first","dashboard_pageid":"41","widgets":[{"logical_id":"clock-a","widgetid":"111"}]},
                {"logical_id":"second","dashboard_pageid":"42","widgets":[{"logical_id":"clock-b","widgetid":"112"}]}
            ]}},"raw_snapshot":ordinary}]);
        let directory = app.storage.path().join("deployments");
        fs::create_dir(&directory).unwrap_or_else(|error| panic!("deployment directory: {error}"));
        fs::write(directory.join("typed-v2.json"), entry.to_string())
            .unwrap_or_else(|error| panic!("deployment fixture: {error}"));
    }

    let access =
        json!({"kind":"change_access","deployment_id":DEPLOYMENT,"access":{"private":false}});
    let plan = async |draft: &OfflineDashboard, intent, status| {
        request(
            &app,
            "POST",
            &format!(
                "/api/drafts/{}/portable-publication/update-plan",
                draft.local_id
            ),
            Some(json!({"connection_id":connection,"revision":draft.revision,"intent":intent})),
            status,
        )
        .await
    };
    let allowed = plan(&draft, access.clone(), StatusCode::OK).await;
    assert!(allowed["handle"].is_string(), "ordinary target: {allowed}");
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .snapshots = VecDeque::from([json!([protected.clone()])]);

    for (source, intent) in [
        (&draft, access),
        (
            &draft,
            json!({"kind":"update_created","deployment_id":DEPLOYMENT}),
        ),
        (
            &other,
            json!({"kind":"append_page","dashboardid":"501","after_pageid":"41","source_page_id":"first"}),
        ),
    ] {
        let refused = plan(source, intent, StatusCode::CONFLICT).await;
        assert_eq!(refused["code"], "write_contract_unverified");
        assert_eq!(refused["params"]["contract"], CONTRACT);
        assert!(refused["handle"].is_null());
    }

    let mut renamed = protected;
    renamed["name"] = json!("Renamed target");
    renamed["auto_start"] = json!("0");
    renamed["display_period"] = json!("120");
    renamed["pages"][1]["name"] = json!("Renamed page");
    renamed["pages"][1]["display_period"] = json!("60");
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .snapshots = VecDeque::from([json!([renamed])]);
    let refused = plan(
        &draft,
        json!({"kind":"change_access","deployment_id":DEPLOYMENT,"access":{"private":false}}),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(refused["params"]["contract"], CONTRACT);
    assert!(refused["handle"].is_null());

    let conflict = request(
        &app,
        "POST",
        &format!("/api/drafts/{}/publication/confirm", draft.local_id),
        Some(json!({
            "handle": allowed["handle"], "plan_id": allowed["plan"]["plan_id"],
            "confirmed": true, "acknowledge_public_access": true
        })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(conflict["state"], "conflict");

    let service = service.lock().await;
    let writer = service
        .portable_writer()
        .unwrap_or_else(|| panic!("portable writer"));
    let target = writer
        .reader()
        .dashboard_snapshot(&connection, "501")
        .await
        .unwrap_or_else(|error| panic!("protected snapshot: {error}"))
        .unwrap_or_else(|| panic!("protected target"));
    for change in [
        PortableGraphChange::ChangeAccess(DashboardAccessSelection {
            private: Some(false),
            owner: None,
            users: None,
            groups: None,
        }),
        PortableGraphChange::UpdateCreated {
            pageid: "41".into(),
            widgetid: "111".into(),
        },
        PortableGraphChange::AppendPage {
            after_pageid: Some("41".into()),
        },
    ] {
        let rejection = writer
            .verify_eight_zero_portable_update(Vec::new(), target.clone(), change)
            .await
            .err()
            .unwrap_or_else(|| panic!("expected direct adapter refusal"));
        assert_eq!(rejection.code(), CreateRejectionCode::ContractUnverified);
        assert_eq!(rejection.param("contract"), Some(CONTRACT));
    }
    let special = writer
        .verify_eight_zero_ordinary_linked_graph_update(&target, &Value::Null, &[], "draft")
        .await
        .err()
        .unwrap_or_else(|| panic!("expected specialized adapter refusal"));
    assert_eq!(special.param("contract"), Some(CONTRACT));
    let mut single_row = target.raw_api_document().clone();
    single_row["pages"][1]["widgets"][4]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("Graph fields"))
        .retain(|field| {
            !matches!(
                field["name"].as_str(),
                Some("ds.0.itemids.1" | "ds.0.color.1")
            )
        });
    let single_row = VersionedDashboardSnapshot::from_adapter_raw(
        connection,
        target.server_version().clone(),
        single_row,
    )
    .unwrap_or_else(|error| panic!("single-row snapshot: {error}"));
    assert!(single_row.check_portable_update_scope().is_ok());
    assert!(
        app.methods()
            .iter()
            .all(|method| method != "dashboard.update" && method != "dashboard.create")
    );
}
