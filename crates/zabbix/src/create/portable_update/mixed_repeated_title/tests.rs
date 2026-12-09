// SPDX-License-Identifier: MIT OR Apache-2.0

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use secrecy::SecretString;

use super::*;
use crate::{Authentication, DashboardPublishOutcome, ZabbixClient, ZabbixEndpoint};

const TITLE: &str = "Memory trend";
const RENAMED: &str = "Renamed trend";
const DENY_TARGET: u8 = 1;
const DENY_ROLE: u8 = 2;
const STALE_SOURCE: u8 = 3;
const DRIFT_VERSION: u8 = 4;
const DRIFT_TARGET: u8 = 5;
const REORDER_TARGET: u8 = 6;
const LOST_ACK: u8 = 7;

fn document(count: u32, title: &str) -> Value {
    let mut widgets = vec![json!({
        "type":"svggraph","name":title,"x":"0","y":"0","width":"18","height":"4","view_mode":"0",
        "fields":[
            {"type":"0","name":"ds.0.dataset_type","value":"0"},
            {"type":"4","name":"ds.0.itemids.0","value":"200"},
            {"type":"1","name":"ds.0.color.0","value":"F44336"},
            {"type":"4","name":"ds.0.itemids.1","value":"201"},
            {"type":"1","name":"ds.0.color.1","value":"2196F3"}
        ],
    })];
    widgets.extend((0..count).map(|i| {
        let (x, y) = if i < 4 {
            (18 + i * 12, 0)
        } else {
            (12 * ((i - 4) % 6), 4 * (1 + (i - 4) / 6))
        };
        json!({
            "type":"item","name":"Memory","x":x.to_string(),"y":y.to_string(),"width":"12","height":"4","view_mode":"0",
            "fields":[{"type":"4","name":"itemid.0","value":(200+i).to_string()}],
        })
    }));
    json!({
        "name":"Metrics","display_period":"30","auto_start":"1",
        "pages":[{"name":"Main","display_period":"0","widgets":widgets}],
    })
}

fn stored(count: u32, title: &str) -> Value {
    let mut raw = document(count, title);
    raw["dashboardid"] = json!("2");
    raw["private"] = json!("1");
    raw["userid"] = json!("5");
    raw["users"] = json!([]);
    raw["userGroups"] = json!([]);
    raw["pages"][0]["dashboard_pageid"] = json!("9");
    let widgets = raw["pages"][0]["widgets"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fixture widgets"));
    for (number, widget) in (10u32..).zip(widgets) {
        widget["widgetid"] = json!(number.to_string());
    }
    raw
}

fn snapshot(raw: Value) -> VersionedDashboardSnapshot {
    VersionedDashboardSnapshot::from_adapter_raw(
        "connection".into(),
        "8.0.0"
            .parse()
            .unwrap_or_else(|error| panic!("version: {error}")),
        raw,
    )
    .unwrap_or_else(|error| panic!("snapshot: {error}"))
}

fn links(count: u32) -> LinkedGraphPage {
    LinkedGraphPage {
        pageid: "9".into(),
        widgetids: (10..11 + count).map(|i| i.to_string()).collect(),
    }
}

#[test]
fn growth_readback_normalizes_only_the_new_card_id_and_unordered_arrays() {
    let mut desired = document(3, TITLE);
    desired["pages"][0]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fixture fields"))
        .extend([
            json!({"name":"ds.0.itemids.2","type":"4","value":"202"}),
            json!({"name":"ds.0.color.2","type":"1","value":"00B85C"}),
        ]);
    let original = snapshot(stored(2, TITLE));
    let (_, candidate, differences) =
        super::super::repeated_growth::growth_change(&original, &desired, &links(2))
            .unwrap_or_else(|| panic!("verified growth candidate"));
    assert_eq!(differences.len(), 3);
    let readback = PortableUpdateReadback::ExpandedRepeatedRole;
    let fingerprint = readback
        .fingerprint(&candidate)
        .unwrap_or_else(|| panic!("expected fingerprint"));
    let mut observed = candidate.raw_api_document().clone();
    observed["pages"][0]["widgets"][3]["widgetid"] = json!("99");
    reorder(&mut observed);
    assert!(readback.matches_fingerprint(&snapshot(observed), &fingerprint));
    for (path, changed) in [
        ("/userid", json!("6")),
        ("/private", json!("0")),
        ("/users", json!([{"userid":"6","permission":"2"}])),
        ("/pages/0/dashboard_pageid", json!("23")),
        ("/pages/0/widgets/0/widgetid", json!("20")),
        ("/pages/0/widgets/2/widgetid", json!("20")),
        ("/pages/0/widgets/3/widgetid", json!("12")),
        ("/pages/0/widgets/1/x", json!("19")),
        ("/pages/0/widgets/0/fields/2/value", json!("ABC123")),
        ("/pages/0/widgets/0/fields/5/value", json!("203")),
    ] {
        let mut observed = candidate.raw_api_document().clone();
        *observed
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("mutation path")) = changed;
        assert!(
            !readback.matches_fingerprint(&snapshot(observed), &fingerprint),
            "{path}"
        );
    }

    desired["pages"][0]["widgets"][1]["name"] = json!("Renamed old card");
    assert!(super::super::repeated_growth::growth_change(&original, &desired, &links(2)).is_none());
}

fn reorder(raw: &mut Value) {
    let widgets = raw["pages"][0]["widgets"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fixture widgets"));
    for widget in widgets.iter_mut() {
        widget["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture fields"))
            .reverse();
    }
    widgets.reverse();
}

#[test]
fn title_change_only_accepts_the_deployed_graph_and_exact_repeated_cards() {
    for count in [2, 3] {
        let target = snapshot(stored(count, TITLE));
        let desired = stored(count, RENAMED);
        let fingerprint = |raw| {
            graph_8_0::graph_and_repeated_items_readback_fingerprint(raw)
                .unwrap_or_else(|| panic!("fixture fingerprint"))
        };
        let mut links = links(count);
        let (params, candidate, difference) =
            title_change(&target, &links, RENAMED, &fingerprint(&desired))
                .unwrap_or_else(|| panic!("verified title change"));
        assert_eq!(candidate.raw_api_document(), &desired);
        let expected_widgets = links
            .widgetids
            .iter()
            .enumerate()
            .map(|(index, id)| {
                if index == 0 {
                    json!({"widgetid":id,"name":RENAMED})
                } else {
                    json!({"widgetid":id})
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(
            params,
            json!({"dashboardid":"2","pages":[{"dashboard_pageid":"9","widgets":expected_widgets}]})
        );
        assert!(
            matches!(difference, PortableUpdateDifference::Name { object: "widget", before, after }
            if before == TITLE && after == RENAMED)
        );
        assert!(
            title_change(
                &target,
                &links,
                TITLE,
                &fingerprint(target.raw_api_document())
            )
            .is_none()
        );
        for (path, changed) in [
            ("/name", json!("Other dashboard")),
            ("/pages/0/name", json!("Other page")),
            ("/pages/0/widgets/0/fields/2/value", json!("ABCDEF")),
            ("/pages/0/widgets/0/fields/1/value", json!("100")),
            ("/pages/0/widgets/1/name", json!("Other card")),
        ] {
            let mut raw = desired.clone();
            *raw.pointer_mut(path)
                .unwrap_or_else(|| panic!("fixture path {path}")) = changed;
            let other =
                graph_8_0::graph_and_repeated_items_readback_fingerprint(&raw).unwrap_or_default();
            assert!(
                title_change(&target, &links, RENAMED, &other).is_none(),
                "{path}"
            );
        }
        links.widgetids.swap(1, 2);
        assert!(title_change(&target, &links, RENAMED, &fingerprint(&desired)).is_none());
        links.widgetids.swap(1, 2);
        links.pageid = "99".into();
        assert!(title_change(&target, &links, RENAMED, &fingerprint(&desired)).is_none());
        let mut disjoint = stored(count, TITLE);
        disjoint["pages"][0]["widgets"][0]["fields"][1]["value"] = json!("100");
        disjoint["pages"][0]["widgets"][0]["fields"][3]["value"] = json!("101");
        assert!(observation_fingerprint(&snapshot(disjoint)).is_none());
    }
}

#[test]
fn title_readback_normalizes_only_proven_order_and_keeps_raw_exact_records() {
    let raw = stored(3, RENAMED);
    let original = snapshot(raw.clone());
    let expected =
        observation_fingerprint(&original).unwrap_or_else(|| panic!("complete fingerprint"));
    let mut permuted = raw;
    reorder(&mut permuted);
    let after = snapshot(permuted.clone());
    assert!(PortableUpdateReadback::Exact.matches_fingerprint(&after, &expected));
    assert!(PortableUpdateReadback::Exact.matches_fingerprint(&original, original.fingerprint()));
    assert!(!PortableUpdateReadback::Exact.matches_fingerprint(&after, original.fingerprint()));
    for (path, replacement) in [
        ("/dashboardid", json!("3")),
        ("/userid", json!("6")),
        ("/private", json!("0")),
        ("/userGroups", json!([{"usrgrpid":"4","permission":"2"}])),
        ("/display_period", json!("60")),
        ("/pages/0/dashboard_pageid", json!("8")),
        ("/pages/0/widgets/0/widgetid", json!("24")),
        ("/pages/0/widgets/1/name", json!("Other card")),
        ("/pages/0/widgets/0/y", json!("1")),
        ("/pages/0/widgets/3/name", json!(TITLE)),
        ("/pages/0/widgets/3/fields/0/value", json!("ABCDEF")),
    ] {
        let mut changed = permuted.clone();
        *changed
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("fixture path {path}")) = replacement;
        assert!(
            !PortableUpdateReadback::Exact.matches_fingerprint(&snapshot(changed), &expected),
            "{path}"
        );
    }
    let mut unknown = permuted;
    unknown["pages"][0]["widgets"][0]["unknown"] = json!("extra");
    assert!(!PortableUpdateReadback::Exact.matches_fingerprint(&snapshot(unknown), &expected));
}

struct Mock {
    fault: AtomicU8,
    dashboard: Mutex<Value>,
    updates: Mutex<Vec<Value>>,
}

async fn rpc(State(mock): State<Arc<Mock>>, Json(body): Json<Value>) -> Response {
    let fault = mock.fault.load(Ordering::SeqCst);
    let params = &body["params"];
    let result = match body["method"].as_str() {
        Some("apiinfo.version") => json!(if fault == DRIFT_VERSION { "8.0.1" } else { "8.0.0" }),
        Some("user.checkAuthentication") => json!({"userid":"5","username":"writer","roleid":"2","type":"2"}),
        Some("role.get") => json!([{"roleid":"2","type":"2","rules":{
            "api.access":"1","api.mode":"0","api":[],
            "actions":[{"name":"edit_dashboards","status":if fault == DENY_ROLE { "0" } else { "1" }}],
        }}]),
        Some("item.get") => Value::Array(params["itemids"].as_array().into_iter().flatten().map(|id| {
            let numeric_id = id.as_str().and_then(|id| id.parse::<u32>().ok())
                .filter(|id| (200..=215).contains(id)).unwrap_or_else(|| panic!("mock item ID"));
            json!({"itemid":id,"hostid":(numeric_id-180).to_string(),"key_":if fault == STALE_SOURCE {"renamed.key"} else {"memory.key"},
                "value_type":"3","units":"B","status":"0","flags":"0"})
        }).collect()),
        Some("host.get") => Value::Array(params["hostids"].as_array().into_iter().flatten().map(|hostid| {
            json!({"hostid":hostid,"status":"0"})
        }).collect()),
        Some("dashboard.get") if params["editable"] == true => {
            if fault == DENY_TARGET { json!([]) } else { json!([{"dashboardid":"2"}]) }
        }
        Some("dashboard.get") => {
            let mut raw = mock.dashboard.lock().unwrap_or_else(PoisonError::into_inner).clone();
            if fault == DRIFT_TARGET {
                raw["pages"][0]["name"] = json!("Concurrent edit");
            }
            if fault == REORDER_TARGET {
                reorder(&mut raw);
            }
            json!([raw])
        }
        Some("dashboard.update") => {
            mock.updates.lock().unwrap_or_else(PoisonError::into_inner).push(params.clone());
            let mut raw = mock.dashboard.lock().unwrap_or_else(PoisonError::into_inner);
            raw["pages"][0]["widgets"][0]["name"] = params["pages"][0]["widgets"][0]["name"].clone();
            reorder(&mut raw);
            if fault == LOST_ACK {
                return StatusCode::BAD_GATEWAY.into_response();
            }
            json!({"dashboardids":["2"]})
        }
        method => panic!("unexpected API method {method:?}"),
    };
    Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result})).into_response()
}

async fn mock_gateway(mock: Arc<Mock>) -> (ReadWriteGateway, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("mock bind: {error}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("mock address: {error}"));
    let app = Router::new()
        .route("/api_jsonrpc.php", post(rpc))
        .with_state(mock);
    let task = tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, app).await {
            panic!("mock API failed: {error}");
        }
    });
    let endpoint = ZabbixEndpoint::parse(&format!("http://{address}/api_jsonrpc.php"))
        .unwrap_or_else(|error| panic!("mock endpoint: {error}"));
    let gateway = ZabbixClient::new(endpoint)
        .unwrap_or_else(|error| panic!("mock client: {error}"))
        .authenticate(Authentication::ApiToken(SecretString::from(
            "test-token".to_owned(),
        )))
        .await
        .unwrap_or_else(|error| panic!("mock authentication: {error}"))
        .enable_writes();
    (gateway, task)
}

async fn verified_plan(gateway: &ReadWriteGateway, count: u32) -> VerifiedPortableUpdate {
    let target = gateway
        .reader()
        .dashboard_snapshot("connection", "2")
        .await
        .unwrap_or_else(|error| panic!("read: {error}"))
        .unwrap_or_else(|| panic!("fixture target"));
    let proposal = gateway
        .verify_eight_zero_portable_graph_and_repeated_items_create(
            &document(count, RENAMED),
            "connection",
            "draft",
            "Metrics",
        )
        .await
        .unwrap_or_else(|error| panic!("proposal: {error}"));
    gateway
        .verify_eight_zero_portable_mixed_repeated_graph_title_update(
            target,
            proposal,
            &links(count),
        )
        .await
        .unwrap_or_else(|error| panic!("verified title update: {error}"))
}

#[tokio::test]
async fn title_update_sends_once_and_verifies_ids_even_after_lost_ack_and_permutation() {
    use DashboardPublishOutcome::{ReconciledVerified, Verified};
    for (count, fault, verdict) in [(2, 0, Verified), (3, LOST_ACK, ReconciledVerified)] {
        let mock = Arc::new(Mock {
            fault: AtomicU8::new(0),
            dashboard: Mutex::new(stored(count, TITLE)),
            updates: Mutex::new(Vec::new()),
        });
        let (gateway, task) = mock_gateway(Arc::clone(&mock)).await;
        let plan = verified_plan(&gateway, count).await;
        mock.fault.store(fault, Ordering::SeqCst);
        assert_eq!(
            gateway
                .publish_verified_portable_update(&plan, || true)
                .await,
            verdict
        );
        assert_eq!(
            *mock.updates.lock().unwrap_or_else(PoisonError::into_inner),
            [plan.params]
        );
        task.abort();
    }
}

#[tokio::test]
async fn title_update_refuses_target_role_sources_and_version_drift_before_admission() {
    use DashboardPublishOutcome::{Conflict, FailedBeforeSend};
    for (fault, verdict) in [
        (DENY_TARGET, FailedBeforeSend),
        (DENY_ROLE, FailedBeforeSend),
        (STALE_SOURCE, FailedBeforeSend),
        (DRIFT_VERSION, FailedBeforeSend),
        (DRIFT_TARGET, Conflict),
        (REORDER_TARGET, Conflict),
    ] {
        let mock = Arc::new(Mock {
            fault: AtomicU8::new(0),
            dashboard: Mutex::new(stored(3, TITLE)),
            updates: Mutex::new(Vec::new()),
        });
        let (gateway, task) = mock_gateway(Arc::clone(&mock)).await;
        let plan = verified_plan(&gateway, 3).await;
        mock.fault.store(fault, Ordering::SeqCst);
        let result = gateway
            .publish_verified_portable_update(&plan, || panic!("drift reached admission"))
            .await;
        assert_eq!(result, verdict, "fault {fault}");
        assert!(
            mock.updates
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
        );
        task.abort();
    }
}

#[tokio::test]
async fn mixed_repeated_create_proof_stays_closed_to_generic_update() {
    let mock = Arc::new(Mock {
        fault: AtomicU8::new(0),
        dashboard: Mutex::new(stored(3, TITLE)),
        updates: Mutex::new(Vec::new()),
    });
    let (gateway, task) = mock_gateway(Arc::clone(&mock)).await;
    let target = gateway
        .reader()
        .dashboard_snapshot("connection", "2")
        .await
        .unwrap_or_else(|error| panic!("read: {error}"))
        .unwrap_or_else(|| panic!("fixture target"));
    let proposal = gateway
        .verify_eight_zero_portable_graph_and_repeated_items_create(
            &document(3, RENAMED),
            "connection",
            "draft",
            "Metrics",
        )
        .await
        .unwrap_or_else(|error| panic!("proposal: {error}"));
    let change = crate::PortableGraphChange::UpdateGraphLabels {
        pages: vec![links(3)],
    };
    assert!(
        gateway
            .verify_eight_zero_portable_update(vec![proposal], target, change)
            .await
            .is_err()
    );
    assert!(
        mock.updates
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    );
    task.abort();
}

#[tokio::test]
async fn larger_mixed_create_proof_does_not_authorize_title_update() {
    for count in 4..=16 {
        let target = snapshot(stored(count, TITLE));
        assert!(super::observation_fingerprint(&target).is_none());
        let mock = Arc::new(Mock {
            fault: AtomicU8::new(0),
            dashboard: Mutex::new(target.raw_api_document().clone()),
            updates: Mutex::new(Vec::new()),
        });
        let (gateway, task) = mock_gateway(Arc::clone(&mock)).await;
        let proposal = gateway
            .verify_eight_zero_portable_graph_and_repeated_items_create(
                &document(count, RENAMED),
                "connection",
                "draft",
                "Metrics",
            )
            .await
            .unwrap_or_else(|error| panic!("verified Create proposal: {error}"));
        assert!(
            gateway
                .verify_eight_zero_portable_mixed_repeated_graph_title_update(
                    target,
                    proposal,
                    &links(count),
                )
                .await
                .is_err()
        );
        assert!(
            mock.updates
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
        );
        task.abort();
    }
}
