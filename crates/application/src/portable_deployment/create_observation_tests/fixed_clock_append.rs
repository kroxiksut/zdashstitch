// SPDX-License-Identifier: MIT OR Apache-2.0

use std::sync::Mutex;

use super::*;
use crate::{
    portable_update::PortableUpdateRecord,
    publish_journal::{FailKind, TargetKey, fail, reconcile_update},
};

const APPEND: &str = "zds-portable-update-fixed-clock-observation";

async fn rpc(State(raw): State<Arc<Mutex<Value>>>, Json(body): Json<Value>) -> Json<Value> {
    let result = match body["method"].as_str() {
        Some("apiinfo.version") => json!("8.0.0"),
        Some("user.checkAuthentication") => {
            json!({"userid":"5","username":"writer","roleid":"2","type":"2"})
        }
        Some("dashboard.get") => {
            assert_eq!(body["params"]["dashboardids"], json!(["30"]));
            json!([*raw
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)])
        }
        method => panic!("unexpected API method {method:?}"),
    };
    Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result}))
}

#[tokio::test]
async fn fixed_clock_append_projection_marker_is_durable_and_independent_of_source()
-> Result<(), Box<dyn std::error::Error>> {
    let mut before: Value = serde_json::from_str(include_str!(
        "../../../../zabbix/tests/fixtures/fixed_global_view_raw.json"
    ))?;
    before["userid"] = json!("5");
    before["private"] = json!("1");
    before["users"] = json!([]);
    before["userGroups"] = json!([]);
    let mut after = before.clone();
    after["pages"]
        .as_array_mut()
        .ok_or_else(unverified)?
        .push(json!({
            "dashboard_pageid":"41","name":"Clock page","display_period":"0","widgets":[{
                "widgetid":"112","type":"clock","name":"Clock","x":"0","y":"0","width":"18",
                "height":"4","view_mode":"0","fields":[]
            }]
        }));
    let snapshot = |raw| {
        VersionedDashboardSnapshot::from_adapter_raw(
            CONNECTION.to_owned(),
            "8.0.0".parse().unwrap_or_else(|_| panic!("version")),
            raw,
        )
    };
    let prior = snapshot(before.clone())?;
    let updated = snapshot(after.clone())?;
    let readback = PortableUpdateReadback::AppendedFixedGlobalViewClockPage;
    let expected = readback.fingerprint(&updated).ok_or_else(unverified)?;
    let raw = Arc::new(Mutex::new(after.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = ZabbixEndpoint::parse(&format!(
        "http://{}/api_jsonrpc.php",
        listener.local_addr()?
    ))?;
    let mock = Router::new()
        .route("/api_jsonrpc.php", post(rpc))
        .with_state(Arc::clone(&raw));
    let server = tokio::spawn(async move { axum::serve(listener, mock).await });
    let reader = ZabbixClient::new(endpoint)?
        .authenticate(Authentication::ApiToken(SecretString::from(
            "fixture-token".to_owned(),
        )))
        .await?;
    let directory = tempfile::tempdir()?;
    let service = WorkcopyService::new(directory.path().to_owned());
    let journal = PublishJournal::new(directory.path().to_owned());
    let identity = reader.identity();
    let original = DeploymentStateV2 {
        format: DeploymentFormatV2::V2,
        storage_scope: DeploymentStorageScope::LocalOnly,
        project_id: ROOT.into(),
        root_id: "dashboard".into(),
        source_revision: 4,
        connection_id: CONNECTION.into(),
        deployment_id: OPERATION.into(),
        adapter_id: prior.adapter_id().to_owned(),
        target_server_version: "8.0.0".into(),
        server_identity_fingerprint: identity.fingerprint().to_owned(),
        status: DeploymentStatus::Verified,
        last_verified_at: "2026-01-01T00:00:00Z".into(),
        last_operation_id: OPERATION.into(),
        dashboard_name: "Fixture Dashboard".into(),
        dashboard: DeployedDashboard {
            logical_id: "dashboard".into(),
            dashboardid: "30".into(),
            fingerprint: prior.fingerprint().to_owned(),
            pages: vec![DeployedPage {
                logical_id: "overview".into(),
                dashboard_pageid: "40".into(),
                widgets: (0..8)
                    .map(|i| DeployedWidget {
                        logical_id: format!("widget-{i}"),
                        slot_id: None,
                        widgetid: (100 + i).to_string(),
                        reference: None,
                    })
                    .collect(),
            }],
        },
    };
    let seed = || StoredDeployment {
        state: original.clone(),
        endpoint_fingerprint: identity.endpoint_fingerprint().to_owned(),
        raw_snapshot: before.clone(),
        mixed_title_baseline: None,
        created_from_draft_name: None,
    };
    persist(&service.store, seed())?;
    let record = OperationRecord {
        kind: OperationKind::Update,
        intent: "append_page",
        connection_id: CONNECTION.into(),
        server_version: "8.0.0".into(),
        endpoint_fingerprint: identity.endpoint_fingerprint().to_owned(),
        server_identity: identity.fingerprint().to_owned(),
        target: JournalTarget::ExistingDashboard {
            dashboardid: "30".into(),
            name: None,
        },
        source: Some(JournalSource {
            local_id: "pg-00112233445566778899aabbccddeeff".into(),
            revision: 99,
        }),
        planned_deployment: None,
        portable_update: Some(PortableUpdateRecord {
            readback: readback.clone(),
            deployment_id: Some(OPERATION.into()),
            mapping: None,
            mixed_title: None,
        }),
        source_fingerprint: prior.fingerprint().to_owned(),
        expected_fingerprint: expected.clone(),
        owner_userid: None,
        plan_created_at_ms: 10,
        confirmed_at_ms: 11,
    };
    let key = TargetKey::dashboard(
        CONNECTION,
        Some(identity.endpoint_fingerprint().to_owned()),
        "30",
    );
    let mut handle = journal.begin(APPEND, &record)?;
    assert!(handle.admit_send());
    handle.finish_with(Finish {
        observed_fingerprint: Some(expected),
        ..Finish::state(JournalState::Verified)
    })?;
    let pending = journal.entry(APPEND)?;
    let expires =
        pending.transitions.last().ok_or_else(unverified)?.at_ms + 91 * 24 * 60 * 60 * 1000;
    assert!(journal.check_target(&key).is_err());
    assert!(
        !journal
            .prune_expired_at(expires)?
            .removed
            .contains(&APPEND.to_owned())
    );

    // Missing/stale links and a manually edited dashboard remain blocked and
    // keep the verified record even when the unrelated source has disappeared.
    persist_entries(&service.store, &[])?;
    assert!(
        service
            .project_portable_update(&reader, &pending)
            .await
            .is_err()
    );
    assert!(journal.check_target(&key).is_err());
    assert!(
        !journal
            .prune_expired_at(expires)?
            .removed
            .contains(&APPEND.to_owned())
    );
    let mut stale = seed();
    stale.state.server_identity_fingerprint = "b".repeat(64);
    persist_entries(&service.store, &[stale])?;
    assert!(
        service
            .project_portable_update(&reader, &pending)
            .await
            .is_err()
    );
    assert!(journal.check_target(&key).is_err());
    persist_entries(&service.store, &[seed()])?;
    raw.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)["pages"][1]["name"] = json!("Changed");
    assert!(
        service
            .project_portable_update(&reader, &pending)
            .await
            .is_err()
    );
    assert_eq!(load(&service.store)?[0].state, original);
    *raw.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = after.clone();

    use crate::workcopy::store::{CrashPoint, fail as storage_fail};
    storage_fail::AT.set(Some(CrashPoint::FileRename));
    let result = service.project_portable_update(&reader, &pending).await;
    storage_fail::AT.set(None);
    assert!(result.is_err());
    assert_eq!(load(&service.store)?[0].state, original);
    assert!(journal.check_target(&key).is_err());
    fail::AT.with(|at| at.set(Some((JournalState::Verified, FailKind::Torn))));
    let result = service.project_portable_update(&reader, &pending).await;
    fail::AT.with(|at| at.set(None));
    assert!(result.is_err());
    let projected = load(&service.store)?.pop().ok_or_else(unverified)?;
    assert_eq!(projected.state.last_operation_id, APPEND);
    assert_eq!(projected.state.source_revision, original.source_revision);
    assert_eq!(projected.state.dashboard.pages, original.dashboard.pages);
    assert_eq!(projected.state.project_id, original.project_id);
    assert_eq!(projected.state.root_id, original.root_id);
    assert_eq!(projected.raw_snapshot, after);
    assert!(journal.entry(APPEND)?.needs_portable_update_projection());
    assert!(journal.check_target(&key).is_err());
    fail::AT.with(|at| at.set(Some((JournalState::Verified, FailKind::Sync))));
    let result = service
        .project_portable_update(&reader, &journal.entry(APPEND)?)
        .await;
    fail::AT.with(|at| at.set(None));
    assert!(result.is_err());
    assert!(journal.entry(APPEND)?.needs_portable_update_projection());
    assert!(journal.check_target(&key).is_err());
    assert!(
        !journal
            .prune_expired_at(expires)?
            .removed
            .contains(&APPEND.to_owned())
    );

    let journal = PublishJournal::new(directory.path().to_owned());
    let service = WorkcopyService::new(directory.path().to_owned());
    for _ in 0..2 {
        let recovered = reconcile_update(&journal, &reader, APPEND).await?;
        service.project_portable_update(&reader, &recovered).await?;
        assert_eq!(journal.entry(APPEND)?.sends, 1);
        assert_eq!(load(&service.store)?[0].state, projected.state);
    }
    assert!(journal.entry(APPEND)?.fixed_clock_projection_committed);
    assert!(journal.check_target(&key).is_ok());
    assert!(
        journal
            .prune_expired_at(expires)?
            .removed
            .contains(&APPEND.to_owned())
    );
    server.abort();
    Ok(())
}
