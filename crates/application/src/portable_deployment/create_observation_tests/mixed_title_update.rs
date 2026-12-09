// SPDX-License-Identifier: MIT OR Apache-2.0

use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};
use zdashstitch_zabbix::{DashboardPublishOutcome, LinkedGraphPage, ReadWriteGateway};

use super::*;
use crate::{portable_update::PortableUpdateRecord, publish_journal::reconcile_update};

const CREATE: &str = "zds-unit-mixed-title-original-create";
const UPDATE: &str = "zds-unit-mixed-title-recovery";
const TITLE: &str = "Updated trend";

struct Mock {
    dashboard: Mutex<Value>,
    hide_readback: AtomicBool,
    updates: AtomicUsize,
}

fn update_wire() -> Value {
    json!({
        "dashboardid":"50",
        "pages":[{"dashboard_pageid":"60","widgets":[
            {"widgetid":"70","name":TITLE},
            {"widgetid":"71"},
            {"widgetid":"72"},
        ]}],
    })
}

async fn rpc(State(mock): State<Arc<Mock>>, Json(body): Json<Value>) -> Response {
    let params = &body["params"];
    let result = match body["method"].as_str() {
        Some("apiinfo.version") => json!("8.0.0"),
        Some("user.checkAuthentication") => {
            json!({"userid":"5","username":"writer","roleid":"2","type":"2"})
        }
        Some("role.get") => json!([{
            "roleid":"2","type":"2","rules":{
                "api.access":"1","api.mode":"0","api":[],
                "actions":[{"name":"edit_dashboards","status":"1"}],
            },
        }]),
        Some("item.get") => {
            assert_eq!(params["itemids"], json!(["200", "201"]));
            json!([
                {"itemid":"200","hostid":"20","key_":"memory","value_type":"3","units":"B","status":"0","flags":"0"},
                {"itemid":"201","hostid":"21","key_":"memory","value_type":"3","units":"B","status":"0","flags":"0"},
            ])
        }
        Some("host.get") => {
            assert_eq!(params["hostids"], json!(["20", "21"]));
            json!([{"hostid":"20","status":"0"},{"hostid":"21","status":"0"}])
        }
        Some("dashboard.get") => {
            assert_eq!(params["dashboardids"], json!(["50"]));
            if params["editable"] == true {
                json!([{"dashboardid":"50"}])
            } else if mock.hide_readback.load(Ordering::SeqCst) {
                json!([])
            } else {
                json!([*mock
                    .dashboard
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)])
            }
        }
        Some("dashboard.update") => {
            mock.updates.fetch_add(1, Ordering::SeqCst);
            assert_eq!(params, &update_wire());
            let mut raw = mock
                .dashboard
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let widgets = raw["pages"][0]["widgets"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("fixture widgets"));
            widgets[0]["name"] = json!(TITLE);
            widgets[0]["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("fixture fields"))
                .reverse();
            widgets.reverse();
            mock.hide_readback.store(true, Ordering::SeqCst);
            return StatusCode::BAD_GATEWAY.into_response();
        }
        method => panic!("unexpected API method {method:?}"),
    };
    Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result})).into_response()
}

async fn authenticate(endpoint: &ZabbixEndpoint) -> zdashstitch_zabbix::Result<ReadOnlyGateway> {
    ZabbixClient::new(endpoint.clone())?
        .authenticate(Authentication::ApiToken(SecretString::from(
            "test-token".to_owned(),
        )))
        .await
}

async fn seed_verified_create(
    gateway: &ReadWriteGateway,
    journal: &PublishJournal,
    service: &WorkcopyService,
    document: &Value,
    mut mapping: PlannedDeployment,
    target: &VersionedDashboardSnapshot,
) -> Result<(), Box<dyn std::error::Error>> {
    let create = gateway
        .verify_eight_zero_portable_graph_and_repeated_items_create(
            document,
            CONNECTION,
            &"c".repeat(64),
            "Mixed",
        )
        .await?;
    let identity = gateway.reader().identity();
    mapping.mixed_title_bundle = Some(MixedTitleBundleFingerprint::V1("e".repeat(64)));
    let mut handle = journal.begin(
        CREATE,
        &OperationRecord {
            kind: OperationKind::Create,
            intent: "create_dashboard",
            connection_id: CONNECTION.into(),
            server_version: "8.0.0".into(),
            endpoint_fingerprint: identity.endpoint_fingerprint().to_owned(),
            server_identity: identity.fingerprint().to_owned(),
            target: JournalTarget::NewDashboard {
                name: "Mixed".into(),
            },
            source: Some(JournalSource {
                local_id: ROOT.into(),
                revision: 1,
            }),
            planned_deployment: Some(mapping),
            portable_update: None,
            source_fingerprint: "c".repeat(64),
            expected_fingerprint: create.content_fingerprint().to_owned(),
            owner_userid: Some("5".into()),
            plan_created_at_ms: 10,
            confirmed_at_ms: 11,
        },
    )?;
    assert!(handle.admit_send());
    handle.finish_with(Finish {
        observed_fingerprint: Some(target.fingerprint().to_owned()),
        created_dashboardid: Some("50".into()),
        ..Finish::state(JournalState::Verified)
    })?;
    service
        .project_portable_create(gateway.reader(), &journal.entry(CREATE)?)
        .await?;
    Ok(())
}

#[tokio::test]
async fn mixed_title_update_replays_exact_journal_and_preserves_or_rejects_slot_projection()
-> Result<(), Box<dyn std::error::Error>> {
    for (changed, value) in [
        ("", Value::Null),
        ("/pages/0/widgets/0/widgetid", json!("73")),
        ("/users", json!([{"userid":"9","permission":"2"}])),
    ] {
        let (mut document, mapping) = request_and_mapping();
        document["pages"][0]["widgets"][0]["fields"][1]["value"] = json!("200");
        document["pages"][0]["widgets"][0]["fields"][3]["value"] = json!("201");
        let mock = Arc::new(Mock {
            dashboard: Mutex::new(stored(&document)),
            hide_readback: AtomicBool::new(false),
            updates: AtomicUsize::new(0),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = ZabbixEndpoint::parse(&format!(
            "http://{}/api_jsonrpc.php",
            listener.local_addr()?
        ))?;
        let app = Router::new()
            .route("/api_jsonrpc.php", post(rpc))
            .with_state(Arc::clone(&mock));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let writer = authenticate(&endpoint).await?.enable_writes();
        let before = writer
            .reader()
            .dashboard_snapshot(CONNECTION, "50")
            .await?
            .ok_or_else(unverified)?;
        let directory = tempfile::tempdir()?;
        let journal = PublishJournal::new(directory.path().to_owned());
        let service = WorkcopyService::new(directory.path().to_owned());
        seed_verified_create(&writer, &journal, &service, &document, mapping, &before).await?;
        let mut deployed = load(&service.store)?;
        assert_eq!(deployed.len(), 1);
        let original = deployed.remove(0);
        let proof = original
            .mixed_title_baseline
            .as_ref()
            .ok_or_else(unverified)?;
        let original = original.state;
        let page = &original.dashboard.pages[0];
        assert_eq!(page.dashboard_pageid, "60");
        assert_eq!(
            page.widgets
                .iter()
                .map(|widget| (widget.slot_id.as_deref(), widget.widgetid.as_str()))
                .collect::<Vec<_>>(),
            [(None, "70"), (Some("slot-z"), "71"), (Some("slot-a"), "72")],
        );
        document["pages"][0]["widgets"][0]["name"] = json!(TITLE);
        let proposal = writer
            .verify_eight_zero_portable_graph_and_repeated_items_create(
                &document,
                CONNECTION,
                &"d".repeat(64),
                "Mixed",
            )
            .await?;
        let update = writer
            .verify_eight_zero_portable_mixed_repeated_graph_title_update(
                before,
                proposal,
                &LinkedGraphPage {
                    pageid: page.dashboard_pageid.clone(),
                    widgetids: page
                        .widgets
                        .iter()
                        .map(|widget| widget.widgetid.clone())
                        .collect(),
                },
            )
            .await?;
        let identity = writer.reader().identity();
        let mut handle = journal.begin(
            UPDATE,
            &OperationRecord {
                kind: OperationKind::Update,
                intent: "update_created",
                connection_id: CONNECTION.into(),
                server_version: "8.0.0".into(),
                endpoint_fingerprint: identity.endpoint_fingerprint().into(),
                server_identity: identity.fingerprint().into(),
                target: JournalTarget::ExistingDashboard {
                    dashboardid: "50".into(),
                    name: None,
                },
                source: Some(JournalSource {
                    local_id: ROOT.into(),
                    revision: 2,
                }),
                planned_deployment: None,
                portable_update: Some(PortableUpdateRecord {
                    readback: update.readback().clone(),
                    deployment_id: Some(CREATE.into()),
                    mapping: None,
                    mixed_title: Some(proof.clone()),
                }),
                source_fingerprint: update.target().fingerprint().into(),
                expected_fingerprint: update.expected_fingerprint().into(),
                owner_userid: None,
                plan_created_at_ms: 12,
                confirmed_at_ms: 13,
            },
        )?;
        let outcome = writer
            .publish_verified_portable_update(&update, || handle.admit_send())
            .await;
        assert_eq!(outcome, DashboardPublishOutcome::UnknownOutcome);
        handle.finish_with(Finish::state(JournalState::UnknownOutcome))?;
        assert_eq!(mock.updates.load(Ordering::SeqCst), 1);
        assert_eq!(load(&service.store)?[0].state, original);
        drop(writer);
        drop(journal);
        drop(service);

        if !changed.is_empty() {
            let mut raw = mock
                .dashboard
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *raw.pointer_mut(changed).ok_or_else(unverified)? = value;
        }
        mock.hide_readback.store(false, Ordering::SeqCst);
        let journal = PublishJournal::new(directory.path().to_owned());
        let service = WorkcopyService::new(directory.path().to_owned());
        let reader = authenticate(&endpoint).await?;
        let pending = journal.entry(UPDATE)?;
        assert_eq!(pending.state, JournalState::UnknownOutcome);
        assert_eq!(pending.sends, 1);
        assert_eq!(pending.source_fingerprint, original.dashboard.fingerprint);
        assert_eq!(pending.expected_fingerprint, update.expected_fingerprint());
        assert_eq!(
            serde_json::to_value(&pending.portable_update)?,
            json!({"readback":{"kind":"exact"},"deployment_id":CREATE,"mixed_title":proof}),
        );
        let recovered = reconcile_update(&journal, &reader, UPDATE).await?;
        assert_eq!(recovered.sends, 1);
        if changed.is_empty() {
            assert_eq!(recovered.state, JournalState::ReconciledVerified);
            assert_eq!(
                recovered.observed_fingerprint.as_deref(),
                Some(update.expected_fingerprint())
            );
            assert!(recovered.needs_portable_update_projection());
            assert!(recovered.portable_update_projection_pending(std::slice::from_ref(&original)));
            let expires = recovered.transitions.last().ok_or_else(unverified)?.at_ms
                + 90 * 24 * 60 * 60 * 1_000
                + 1;
            assert!(
                !journal
                    .prune_expired_at(expires)?
                    .removed
                    .contains(&UPDATE.to_owned())
            );

            for replacement in [
                None,
                Some(
                    MixedTitleBundleFingerprint::V1("f".repeat(64))
                        .bind(&original, &recovered.endpoint_fingerprint)?,
                ),
            ] {
                let mut damaged = recovered.clone();
                damaged
                    .portable_update
                    .as_mut()
                    .ok_or_else(unverified)?
                    .mixed_title = replacement;
                assert!(
                    service
                        .project_portable_update(&reader, &damaged)
                        .await
                        .is_err()
                );
                assert_eq!(load(&service.store)?[0].state, original);
            }

            use crate::workcopy::store::{CrashPoint, fail};
            fail::AT.set(Some(CrashPoint::FileRename));
            let failed = service.project_portable_update(&reader, &recovered).await;
            fail::AT.set(None);
            assert!(matches!(failed, Err(ref error) if error.code() == "storage_write_failed"));
            let unprojected = load(&service.store)?.pop().ok_or_else(unverified)?;
            assert_eq!(unprojected.state, original);
            assert_eq!(unprojected.mixed_title_baseline.as_ref(), Some(proof));
            assert!(journal.entry(UPDATE)?.needs_portable_update_projection());

            let service = WorkcopyService::new(directory.path().to_owned());
            service
                .project_portable_update(&reader, &journal.entry(UPDATE)?)
                .await?;
            let entries = load(&service.store)?;
            let latest = &entries[0];
            let latest_proof = latest
                .mixed_title_baseline
                .as_ref()
                .ok_or_else(unverified)?;
            assert_eq!(latest_proof.bundle, proof.bundle);
            assert_ne!(latest_proof, proof);
            assert_eq!(latest.state.last_operation_id, UPDATE);
            assert_eq!(latest.state.source_revision, 2);
            assert_eq!(
                latest.state.dashboard.dashboardid,
                original.dashboard.dashboardid
            );
            assert_eq!(latest.state.dashboard.pages, original.dashboard.pages);
            assert_ne!(
                latest.state.dashboard.fingerprint,
                pending.expected_fingerprint
            );
            assert_eq!(
                latest.raw_snapshot,
                *mock
                    .dashboard
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
            );
            assert!(
                journal
                    .prune_expired_at(expires)?
                    .removed
                    .contains(&UPDATE.to_owned())
            );
        } else {
            assert_eq!(
                recovered.state,
                JournalState::ManualCheckRequired,
                "{changed}"
            );
            assert!(!recovered.needs_portable_update_projection(), "{changed}");
            assert!(
                service
                    .project_portable_update(&reader, &recovered)
                    .await
                    .is_err(),
                "{changed}"
            );
            assert_eq!(load(&service.store)?[0].state, original, "{changed}");
        }
        assert_eq!(mock.updates.load(Ordering::SeqCst), 1);
        server.abort();
    }
    Ok(())
}
