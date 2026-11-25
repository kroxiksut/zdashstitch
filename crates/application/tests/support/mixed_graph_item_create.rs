// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use std::collections::BTreeSet;

use serde::Deserialize;
use zdashstitch_core::formats::{build_typed_package_bytes, read_typed_package_bytes};
use zdashstitch_zabbix::{DashboardAccessSelection, is_zabbix_id};

use super::*;

#[derive(Deserialize)]
struct Fixture {
    username: String,
    owner_user_id: String,
    host_ids: [String; 2],
    graph_item_ids: [String; 2],
    value_item_id: String,
    float_value_item_id: String,
    target_names: [String; 2],
    float_target_name: String,
}

struct MixedObserver {
    upstream: Url,
    client: Client,
    fixture: Fixture,
    fault: AtomicU8,
    sent_names: Mutex<BTreeSet<String>>,
}

const DROP_SECOND_HOST: u8 = 12;
const STALE_VALUE_ITEM: u8 = 13;
const STALE_GRAPH_ITEM: u8 = 14;

impl MixedObserver {
    fn sends(&self) -> usize {
        self.sent_names.lock().expect("send counter").len()
    }

    fn expected(&self, index: usize) -> Value {
        let fixture = &self.fixture;
        let (name, item) = match index {
            0 | 1 => (&fixture.target_names[index], &fixture.value_item_id),
            _ => (&fixture.float_target_name, &fixture.float_value_item_id),
        };
        json!({
            "name": name, "private": "1", "display_period": "30", "auto_start": "1",
            "pages":[{"name":"Graph","display_period":"0","widgets":[
                {"type":"svggraph","name":"Monitored hosts","x":"0","y":"0","width":"18","height":"4",
                    "view_mode":"0","fields":[
                        {"type":"0","name":"ds.0.dataset_type","value":"0"},
                        {"type":"4","name":"ds.0.itemids.0","value":fixture.graph_item_ids[0]},
                        {"type":"1","name":"ds.0.color.0","value":"FF0000"},
                        {"type":"4","name":"ds.0.itemids.1","value":fixture.graph_item_ids[1]},
                        {"type":"1","name":"ds.0.color.1","value":"0040FF"}
                    ]},
                {"type":"item","name":"Single reading","x":"18","y":"0","width":"12","height":"4",
                    "view_mode":"0","fields":[{"type":"4","name":"itemid.0","value":item}]}
            ]}]
        })
    }
}

async fn observe_mixed(
    State(state): State<Arc<MixedObserver>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let method = body["method"].as_str().expect("method");
    let params = &body["params"];
    let mode = state.fault.load(Ordering::Relaxed);
    let is_create = method == "dashboard.create";
    if is_create {
        assert!(matches!(mode, CLEAN | LOST_RESPONSE));
        let expected = state.expected(state.sends());
        assert_eq!(*params, expected);
        assert!(
            state
                .sent_names
                .lock()
                .expect("send counter")
                .insert(params["name"].as_str().expect("target name").to_owned())
        );
    } else {
        assert!(read_only_allowlist().contains(&method));
    }
    if method == "dashboard.get" && mode == LOST_RESPONSE && state.sends() == 2 {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let mut request = state.client.post(state.upstream.clone()).json(&body);
    if let Some(auth) = headers.get(header::AUTHORIZATION) {
        request = request.header(header::AUTHORIZATION, auth);
    }
    let Ok(response) = request.send().await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let Ok(mut envelope) = response.json::<Value>().await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    if is_create && mode == LOST_RESPONSE {
        let ids = envelope["result"]["dashboardids"]
            .as_array()
            .expect("created IDs");
        assert!(matches!(ids.as_slice(), [id] if id.as_str().is_some_and(is_zabbix_id)));
        return StatusCode::BAD_GATEWAY.into_response();
    }
    match (method, mode) {
        ("apiinfo.version", VERSION_CHANGED) => envelope["result"] = json!("8.0.1"),
        ("role.get", NARROW_ROLE) => {
            envelope["result"][0]["rules"]["actions"] =
                json!([{"name":"edit_dashboards","status":"0"}]);
        }
        ("host.get", DROP_SECOND_HOST) if params["output"] == json!(["hostid", "status"]) => {
            envelope["result"]
                .as_array_mut()
                .expect("host inventory")
                .retain(|row| row["hostid"] != state.fixture.host_ids[1]);
        }
        ("item.get", STALE_GRAPH_ITEM) if params["hostids"].is_array() => {
            for row in envelope["result"].as_array_mut().into_iter().flatten() {
                if row["itemid"] == state.fixture.graph_item_ids[1] {
                    row["key_"] = json!("probe.changed");
                }
            }
        }
        ("item.get", STALE_VALUE_ITEM)
            if params["itemids"]
                .as_array()
                .is_some_and(|ids| ids.len() == 3) =>
        {
            for row in envelope["result"]
                .as_array_mut()
                .expect("explicit item inventory")
            {
                if row["itemid"] == state.fixture.value_item_id {
                    row["units"] = json!("changed");
                }
            }
        }
        _ => {}
    }
    Json(envelope).into_response()
}

async fn import_and_bind(
    reader: &ReadOnlyGateway,
    service: &WorkcopyService,
    store: &OfflineDashboardStore,
    observer: &MixedObserver,
    floating: bool,
) -> OfflineDashboard {
    let fixture_ids = &observer.fixture;
    let value_id = if floating {
        &fixture_ids.float_value_item_id
    } else {
        &fixture_ids.value_item_id
    };
    let ids = [
        fixture_ids.graph_item_ids[0].clone(),
        fixture_ids.graph_item_ids[1].clone(),
        value_id.clone(),
    ];
    let inputs = read_fixtures(reader, &ids).await;
    assert!(
        inputs
            .iter()
            .all(|item| item.item.flags == ItemFlags::Plain)
    );
    assert_eq!(inputs[0].item.hostid, fixture_ids.host_ids[0]);
    assert_eq!(inputs[1].item.hostid, fixture_ids.host_ids[1]);
    assert_eq!(inputs[2].item.value_type, if floating { 0 } else { 3 });
    assert_eq!(inputs[2].identity.is_none(), floating);
    let mut bundle = serde_json::to_value(fixture(&inputs[..2])).expect("portable Graph bundle");
    let hosts = json!({"role":"targets","selection":"slot","slot_id":
        if inputs[2].item.hostid == inputs[0].item.hostid {"slot-1"} else {"slot-2"}});
    let layout = json!({"mode":"fixed","x":18,"y":0,"w":12,"h":4});
    let item = if floating {
        json!({"id":"reading","type":"item_value","title":"Single reading","expansion":"single",
            "metric":{"catalog":"reading","metric":"item"},"hosts":hosts,"layout":layout})
    } else {
        json!({"id":"reading","type":"zabbix","widget_type":"item","name":"Single reading",
            "registry_state":"known","layout":layout,"fields":[{"name":"itemid.0","field_type":4,
                "registry_state":"known","value":{"kind":"metric","catalog":"reading","metric":"item","hosts":hosts}}]})
    };
    bundle["project"]["root"]["pages"][0]["widgets"]
        .as_array_mut()
        .expect("draft widgets")
        .push(item);
    bundle["project"]["catalogs"]
        .as_array_mut()
        .expect("catalog references")
        .push(json!({"id":"reading","file":"metrics/reading.yaml"}));
    bundle["catalogs"]["reading"] = metric_catalog(&inputs[2], "reading");
    let bundle =
        serde_json::from_value::<TypedPortableBundle>(bundle).expect("mixed portable shape");
    let package = build_typed_package_bytes(&bundle).expect("DATA-ONLY package");
    let draft = store
        .save_imported(read_typed_package_bytes(&package).expect("portable import"))
        .expect("save new local source");
    for (source, address) in inputs.iter().zip([(0, 0), (0, 1), (1, 0)]) {
        bind_item(reader, service, &draft, address, source).await;
    }
    draft
}

async fn assert_full_readback(
    reader: &ReadOnlyGateway,
    service: &WorkcopyService,
    draft: &OfflineDashboard,
    observer: &MixedObserver,
    index: usize,
) -> String {
    let mut expected = observer.expected(index);
    let name = expected["name"].as_str().expect("target name");
    let deployment = service
        .portable_deployments(&draft.local_id)
        .expect("deployment list")
        .into_iter()
        .find(|link| link.dashboard_name == name)
        .expect("verified link");
    let dashboardid = deployment.dashboard.dashboardid;
    let snapshot = reader
        .dashboard_snapshot(CONNECTION, &dashboardid)
        .await
        .expect("independent read-back")
        .expect("created dashboard");
    assert_eq!(snapshot.fingerprint(), deployment.dashboard.fingerprint);
    let mut actual = snapshot.raw_api_document().clone();
    let root = actual.as_object_mut().expect("dashboard rows");
    assert_eq!(root.remove("dashboardid"), Some(json!(dashboardid)));
    assert_eq!(
        root.remove("userid"),
        Some(json!(observer.fixture.owner_user_id))
    );
    assert_eq!(root.remove("users"), Some(json!([])));
    assert_eq!(root.remove("userGroups"), Some(json!([])));
    assert!(root.remove("uuid").is_none_or(|uuid| uuid == ""));
    let page = actual["pages"][0].as_object_mut().expect("page struct");
    let [mapped_page] = deployment.dashboard.pages.as_slice() else {
        panic!("one mapped page")
    };
    assert_eq!(
        page.remove("dashboard_pageid"),
        Some(json!(mapped_page.dashboard_pageid))
    );
    assert!(is_zabbix_id(&mapped_page.dashboard_pageid));
    let widgets = page["widgets"].as_array_mut().expect("returned widgets");
    let mut assigned = BTreeSet::new();
    for widget in widgets {
        let logical_id = if widget["type"] == "svggraph" {
            "graph"
        } else {
            "reading"
        };
        let id = widget
            .as_object_mut()
            .expect("widget fields")
            .remove("widgetid")
            .expect("assigned ID");
        assert!(
            id.as_str()
                .is_some_and(|id| is_zabbix_id(id) && assigned.insert(id.to_owned()))
        );
        assert!(
            mapped_page
                .widgets
                .iter()
                .any(|mapped| mapped.logical_id == logical_id && id == mapped.widgetid)
        );
    }
    for doc in [&mut actual, &mut expected] {
        let widgets = doc["pages"][0]["widgets"]
            .as_array_mut()
            .expect("widget rows");
        for widget in widgets.iter_mut() {
            widget["fields"]
                .as_array_mut()
                .expect("widget fields")
                .sort_by_cached_key(Value::to_string);
        }
        widgets.sort_by_cached_key(Value::to_string);
    }
    assert_eq!(actual, expected);
    dashboardid
}

#[tokio::test]
#[ignore = "requires a provisioned synthetic fixture and authorized credential on Zabbix 8.0.0"]
async fn product_creates_private_graph_and_item() {
    let setting = |name| std::env::var(name).expect("laboratory setting missing");
    let upstream = Url::parse(&setting("ZDASH_Z80_MIXED_CREATE_ENDPOINT")).expect("upstream");
    assert_eq!(upstream.host_str(), Some("127.0.0.1"));
    let observer = Arc::new(MixedObserver {
        upstream,
        client: Client::builder()
            .redirect(Policy::none())
            .build()
            .expect("observer transport"),
        fixture: serde_json::from_slice(
            &std::fs::read(setting("ZDASH_Z80_MIXED_CREATE_FIXTURE")).expect("fixture file"),
        )
        .expect("fixture metadata"),
        fault: AtomicU8::new(CLEAN),
        sent_names: Mutex::new(BTreeSet::new()),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("observer listener");
    let address = listener.local_addr().expect("observer address");
    let endpoint = ZabbixEndpoint::parse(&format!("http://{address}/api_jsonrpc.php"))
        .expect("observer endpoint");
    tokio::spawn(
        axum::serve(
            listener,
            Router::new()
                .route("/api_jsonrpc.php", post(observe_mixed))
                .with_state(observer.clone()),
        )
        .into_future(),
    );
    let gateway = ZabbixClient::new(endpoint)
        .expect("client")
        .authenticate(Authentication::UsernamePassword {
            username: observer.fixture.username.clone(),
            password: SecretString::from(setting("ZDASH_Z80_MIXED_CREATE_PASSWORD")),
        })
        .await
        .expect("lab owner authentication")
        .enable_writes();
    let reader = gateway.reader();
    assert_eq!(reader.capabilities().version.to_string(), "8.0.0");
    assert_eq!(
        reader.identity().account_userid(),
        observer.fixture.owner_user_id
    );
    let temp = tempfile::tempdir().expect("local storage");
    let store = OfflineDashboardStore::new(temp.path().into());
    let service = WorkcopyService::new(temp.path().into());
    let journal = PublishJournal::new(temp.path().into());
    let session = LocalSession::new();
    let unsigned = import_and_bind(reader, &service, &store, &observer, false).await;
    let floating = import_and_bind(reader, &service, &store, &observer, true).await;
    let request = |draft: &OfflineDashboard, target_name, create_another| PortableCreateRequest {
        local_id: draft.local_id.clone(),
        connection_id: CONNECTION.to_owned(),
        revision: draft.revision,
        target_name,
        create_another,
        session: session.current(),
    };
    let access = DashboardAccessSelection {
        private: Some(false),
        ..Default::default()
    };
    let mut candidate = observer.expected(0);
    candidate
        .as_object_mut()
        .expect("private create payload")
        .remove("private");
    let verified = gateway
        .verify_eight_zero_portable_graph_create(
            &candidate,
            CONNECTION,
            "laboratory-private-access-check",
            &observer.fixture.target_names[0],
        )
        .await
        .expect("private mixed shape");
    assert!(
        gateway
            .verify_eight_zero_create_access(verified, &access)
            .await
            .is_err()
    );
    assert_eq!(observer.sends(), 0);
    let cases = [
        (
            &unsigned,
            STALE_GRAPH_ITEM,
            0,
            JournalState::FailedBeforeSend,
            0,
        ),
        (
            &unsigned,
            STALE_VALUE_ITEM,
            0,
            JournalState::FailedBeforeSend,
            0,
        ),
        (
            &unsigned,
            DROP_SECOND_HOST,
            0,
            JournalState::FailedBeforeSend,
            0,
        ),
        (&unsigned, NARROW_ROLE, 0, JournalState::FailedBeforeSend, 0),
        (&unsigned, CLEAN, 0, JournalState::Verified, 1),
        (&unsigned, LOST_RESPONSE, 1, JournalState::UnknownOutcome, 2),
        (&floating, CLEAN, 2, JournalState::Verified, 3),
    ];
    let mut dashboard_ids = BTreeSet::new();
    for (draft, fault, index, expected_state, sends) in cases {
        let name = observer.expected(index)["name"]
            .as_str()
            .expect("target name")
            .to_owned();
        let request = request(draft, name, index == 1);
        observer.fault.store(CLEAN, Ordering::Relaxed);
        let plan =
            plan_portable_dashboard_with_gateway(&service, &journal, &session, &gateway, &request)
                .await
                .expect("mixed create plan");
        let preview = plan.preview();
        assert_eq!(preview.contracts, ["create_portable_graph_and_item_8_0_0"]);
        assert_eq!(preview.write_requests, 1);
        let plan = plan.confirm(&preview.plan_id).expect("confirmation");
        observer.fault.store(fault, Ordering::Relaxed);
        let stage = session.begin_write(plan.session()).expect("write stage");
        let report =
            publish_portable_dashboard_plan(&service, &gateway, &journal, plan, &stage).await;
        drop(stage);
        assert!(report.journal_error.is_none());
        assert_eq!(
            report.journal_state,
            Some(expected_state),
            "observer mode {fault}"
        );
        assert_eq!(observer.sends(), sends);
        let record = journal.entry(&preview.plan_id).expect("journal outcome");
        assert_eq!(
            record.sends,
            u8::from(expected_state != JournalState::FailedBeforeSend)
        );
        if expected_state == JournalState::FailedBeforeSend {
            assert!(record.created_dashboardid.is_none());
            assert!(
                service
                    .portable_deployments(&draft.local_id)
                    .expect("deployment list")
                    .is_empty()
            );
            continue;
        }
        if fault == LOST_RESPONSE {
            let restarted = PublishJournal::new(temp.path().into());
            observer.fault.store(CLEAN, Ordering::Relaxed);
            assert!(matches!(
                plan_portable_dashboard_with_gateway(&service, &restarted, &session, &gateway, &request).await,
                Err(CreatePlanError::Journal(error)) if error.code() == "target_blocked"
            ));
            observer.fault.store(VERSION_CHANGED, Ordering::Relaxed);
            assert!(
                reconcile_create(&restarted, &service, reader, &preview.plan_id)
                    .await
                    .is_err()
            );
            observer.fault.store(CLEAN, Ordering::Relaxed);
            let reconciled = reconcile_create(&restarted, &service, reader, &preview.plan_id)
                .await
                .expect("read-only reconciliation");
            assert_eq!(reconciled.entry.state, JournalState::ReconciledVerified);
            assert_eq!(reconciled.entry.sends, 1);
            assert_eq!(observer.sends(), 2);
        }
        assert!(
            dashboard_ids
                .insert(assert_full_readback(reader, &service, draft, &observer, index).await)
        );
        let saved = store
            .get(&draft.local_id)
            .expect("source read")
            .expect("source unchanged");
        assert_eq!(saved.revision, draft.revision);
        assert_eq!(saved.bundle, draft.bundle);
    }
    gateway.logout().await.expect("close laboratory session");
}
