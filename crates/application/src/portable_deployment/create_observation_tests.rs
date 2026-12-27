// SPDX-License-Identifier: MIT OR Apache-2.0

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::{Json, Router, extract::State, routing::post};
use secrecy::SecretString;
use serde_json::json;
use zdashstitch_zabbix::{Authentication, ZabbixClient, ZabbixEndpoint};

use super::*;
use crate::create_dashboard::reconcile_create;
use crate::publish_journal::{
    Finish, JournalSource, JournalTarget, OperationKind, OperationRecord, PublishJournal,
};

mod fixed_clock_append;
mod mixed_title_retention;
mod mixed_title_update;

const ROOT: &str = "db-00112233445566778899aabbccddeeff";
const CONNECTION: &str = "conn-0123456789abcdef0123456789abcdef";
const OPERATION: &str = "zds-unit-mixed-create-observation";

fn request_and_mapping() -> (Value, PlannedDeployment) {
    let widgets = json!([
        {"type":"svggraph","name":"Trend","x":"0","y":"0","width":"18","height":"4","view_mode":"0","fields":[
            {"type":"0","name":"ds.0.dataset_type","value":"0"},
            {"type":"4","name":"ds.0.itemids.0","value":"100"},
            {"type":"1","name":"ds.0.color.0","value":"F44336"},
            {"type":"4","name":"ds.0.itemids.1","value":"101"},
            {"type":"1","name":"ds.0.color.1","value":"2196F3"}
        ]},
        {"type":"item","name":"Memory","x":"18","y":"0","width":"12","height":"4","view_mode":"0","fields":[
            {"type":"4","name":"itemid.0","value":"200"}
        ]},
        {"type":"item","name":"Memory","x":"30","y":"0","width":"12","height":"4","view_mode":"0","fields":[
            {"type":"4","name":"itemid.0","value":"201"}
        ]}
    ]);
    let document = json!({
        "name":"Mixed","display_period":"30","auto_start":"1",
        "pages":[{"name":"Metrics","display_period":"0","widgets":widgets}]
    });
    let mapping = PlannedDeployment {
        root_id: ROOT.into(),
        page_id: "metrics".into(),
        widget_id: "trend".into(),
        create_another: false,
        mixed_title_bundle: None,
        created_from_draft_name: None,
        pages: vec![PlannedPage {
            page_id: "metrics".into(),
            widgets: vec![
                PlannedWidget {
                    widget_id: "trend".into(),
                    slot_id: None,
                    geometry: [0, 0, 18, 4],
                },
                PlannedWidget {
                    widget_id: "memory".into(),
                    slot_id: Some("slot-z".into()),
                    geometry: [18, 0, 12, 4],
                },
                PlannedWidget {
                    widget_id: "memory".into(),
                    slot_id: Some("slot-a".into()),
                    geometry: [30, 0, 12, 4],
                },
            ],
        }],
    };
    (document, mapping)
}

fn stored(document: &Value) -> Value {
    let mut stored = document.clone();
    stored["dashboardid"] = json!("50");
    stored["userid"] = json!("5");
    stored["private"] = json!("1");
    stored["users"] = json!([]);
    stored["userGroups"] = json!([]);
    stored["pages"][0]["dashboard_pageid"] = json!("60");
    for (index, id) in ["70", "71", "72"].into_iter().enumerate() {
        stored["pages"][0]["widgets"][index]["widgetid"] = json!(id);
    }
    stored
}

struct Reads {
    first: Value,
    second: Value,
    count: AtomicUsize,
}

async fn rpc(State(reads): State<Arc<Reads>>, Json(body): Json<Value>) -> Json<Value> {
    let result = match body["method"].as_str() {
        Some("apiinfo.version") => json!("8.0.0"),
        Some("user.checkAuthentication") => {
            json!({"userid":"5","username":"writer","roleid":"2","type":"2"})
        }
        Some("role.get") => json!([{
            "roleid":"2", "type":"2", "rules":{
                "api.access":"1", "api.mode":"0", "api":[],
                "actions":[{"name":"edit_dashboards","status":"1"}],
            },
        }]),
        Some("item.get") => json!(
            [
                ("100", "20", "trend"),
                ("101", "21", "trend"),
                ("200", "20", "memory"),
                ("201", "21", "memory")
            ]
            .map(|(itemid, hostid, key)| json!({
                "itemid":itemid, "hostid":hostid, "key_":key, "value_type":"3",
                "units":"", "status":"0", "flags":"0",
            }))
        ),
        Some("host.get") => json!([{"hostid":"20","status":"0"},{"hostid":"21","status":"0"}]),
        Some("dashboard.get") => match reads.count.fetch_add(1, Ordering::SeqCst) {
            0 => {
                assert_eq!(body["params"]["filter"]["name"], json!(["Mixed"]));
                json!([reads.first])
            }
            1 => {
                assert_eq!(body["params"]["dashboardids"], json!(["50"]));
                json!([reads.second])
            }
            // The later status check sees the original order again.
            2 => json!([reads.first]),
            count => panic!("unexpected dashboard.get call {count}"),
        },
        method => panic!("unexpected API method {method:?}"),
    };
    Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result}))
}

#[tokio::test]
async fn mixed_recovery_projects_across_readback_permutations_only()
-> Result<(), Box<dyn std::error::Error>> {
    let (document, mapping) = request_and_mapping();
    let first = stored(&document);
    let mut permutation = first.clone();
    let widgets = permutation["pages"][0]["widgets"]
        .as_array_mut()
        .ok_or_else(unverified)?;
    widgets[0]["fields"]
        .as_array_mut()
        .ok_or_else(unverified)?
        .reverse();
    widgets.reverse();

    for (change, path, value) in [
        ("order", "", Value::Null),
        ("numeric geometry", "", Value::Null),
        ("widget ID", "/pages/0/widgets/0/widgetid", json!("73")),
        ("page ID", "/pages/0/dashboard_pageid", json!("61")),
        ("ACL", "/users", json!([{"userid":"9","permission":"2"}])),
        ("geometry", "/pages/0/widgets/0/x", json!("31")),
    ] {
        let mut first = first.clone();
        let mut second = permutation.clone();
        if change == "numeric geometry" {
            for dashboard in [&mut first, &mut second] {
                let widgets = dashboard["pages"][0]["widgets"]
                    .as_array_mut()
                    .ok_or_else(unverified)?;
                for widget in widgets {
                    for key in ["x", "y", "width", "height"] {
                        let number = widget[key]
                            .as_str()
                            .and_then(|value| value.parse::<u16>().ok())
                            .ok_or_else(unverified)?;
                        widget[key] = json!(number);
                    }
                }
            }
        }
        if !path.is_empty() {
            *second.pointer_mut(path).ok_or_else(unverified)? = value;
        }
        let reads = Arc::new(Reads {
            first,
            second,
            count: AtomicUsize::new(0),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let app = Router::new()
            .route("/api_jsonrpc.php", post(rpc))
            .with_state(Arc::clone(&reads));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let endpoint = ZabbixEndpoint::parse(&format!("http://{address}/api_jsonrpc.php"))?;
        let writer = ZabbixClient::new(endpoint)?
            .authenticate(Authentication::ApiToken(SecretString::from(
                "test-token".to_owned(),
            )))
            .await?
            .enable_writes();
        let content = writer
            .verify_eight_zero_portable_graph_and_repeated_items_create(
                &document,
                CONNECTION,
                &"c".repeat(64),
                "Mixed",
            )
            .await?;
        let reader = writer.into_read_only();
        let directory = tempfile::tempdir()?;
        let journal = PublishJournal::new(directory.path().to_owned());
        let mut handle = journal.begin(
            OPERATION,
            &OperationRecord {
                kind: OperationKind::Create,
                intent: "create_dashboard",
                connection_id: CONNECTION.into(),
                server_version: "8.0.0".into(),
                endpoint_fingerprint: reader.identity().endpoint_fingerprint().to_owned(),
                server_identity: reader.identity().fingerprint().to_owned(),
                target: JournalTarget::NewDashboard {
                    name: "Mixed".into(),
                },
                source: Some(JournalSource {
                    local_id: ROOT.into(),
                    revision: 1,
                }),
                planned_deployment: Some(mapping.clone()),
                portable_update: None,
                source_fingerprint: "c".repeat(64),
                expected_fingerprint: content.content_fingerprint().to_owned(),
                owner_userid: Some("5".into()),
                plan_created_at_ms: 10,
                confirmed_at_ms: 11,
            },
        )?;
        assert!(handle.admit_send());
        handle.finish_with(Finish::state(JournalState::UnknownOutcome))?;
        let service = WorkcopyService::new(directory.path().to_owned());
        let restarted = PublishJournal::new(directory.path().to_owned());
        let recovered = reconcile_create(&restarted, &service, &reader, OPERATION).await?;
        assert_eq!(recovered.entry.state, JournalState::ReconciledVerified);
        assert_eq!(recovered.entry.sends, 1);
        assert_eq!(reads.count.load(Ordering::SeqCst), 2);
        let deployments = load(&service.store)?;
        if path.is_empty() {
            assert!(
                recovered.record_error.is_none(),
                "{change}: {:?}",
                recovered.record_error
            );
            assert_eq!(deployments.len(), 1);
            let actual: Vec<_> = deployments[0].state.dashboard.pages[0]
                .widgets
                .iter()
                .map(|widget| (widget.slot_id.as_deref(), widget.widgetid.as_str()))
                .collect();
            assert_eq!(
                actual,
                [(None, "70"), (Some("slot-z"), "71"), (Some("slot-a"), "72")]
            );
            let (status, _) = service
                .portable_deployment_status(&reader, CONNECTION, ROOT, OPERATION)
                .await?;
            assert_eq!(
                status, "current",
                "known mixed shape ignores only array order"
            );
            assert_eq!(reads.count.load(Ordering::SeqCst), 3);
        } else {
            assert!(recovered.record_error.is_some(), "{change}");
            assert!(deployments.is_empty(), "{change}");
        }
        server.abort();
    }
    Ok(())
}
