// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use crate::{Authentication, LinkedGraphPage, ZabbixClient, ZabbixEndpoint};
use axum::{Json, Router, extract::State, routing::post};
use secrecy::SecretString;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, atomic::AtomicU8};

#[allow(dead_code)]
#[path = "../../../../../../tests/universal_graph_audit_support.rs"]
mod matrix;

const MISSING_ITEM: u8 = 1;
const DENY_ROLE: u8 = 2;
const WRONG_UUID: u8 = 3;
const DRIFT_TARGET: u8 = 4;
const DRIFT_CLASS: u8 = 5;
const DRIFT_MASTER: u8 = 6;
const DISABLED_MASTER: u8 = 7;
const AGENT_UUID: &str = "11111111111111111111111111111111";
const DEPENDENT_UUID: &str = "22222222222222222222222222222222";
const AGENT_TEMPLATE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const DEPENDENT_TEMPLATE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

struct Rpc {
    target: Value,
    prefix: &'static str,
    inherited: bool,
    same_host: bool,
    fault: AtomicU8,
    calls: Mutex<Vec<Value>>,
}

impl Rpc {
    fn calls(&self) -> MutexGuard<'_, Vec<Value>> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn no_writes(&self) {
        assert!(self.calls().iter().all(|call| !matches!(
            call["method"].as_str(),
            Some("dashboard.create" | "dashboard.update")
        )));
    }

    fn binding(&self, id: u64) -> FixedGlobalViewItem {
        let host = match id {
            91..=95 | 201 => 80,
            202 | 208 if self.same_host => 80,
            _ => id - 120,
        };
        let metric = match id {
            201 => "memory.agent",
            202 | 208 if self.same_host => "memory.other",
            202 | 208 | 212 => "memory.used",
            203 => "memory.next",
            _ => "card",
        };
        let template_identity = if self.inherited {
            match id {
                201 => Some((AGENT_TEMPLATE.to_owned(), AGENT_UUID.to_owned())),
                202 => Some((DEPENDENT_TEMPLATE.to_owned(), DEPENDENT_UUID.to_owned())),
                _ => None,
            }
        } else {
            None
        };
        FixedGlobalViewItem {
            hostid: host.to_string(),
            key: format!(
                "{}.{metric}",
                if id == 201 { "fixture" } else { self.prefix }
            ),
            units: "B".to_owned(),
            value_type: ValueType::NumericUnsigned,
            template_identity,
        }
    }

    fn item(&self, id: u64) -> Value {
        let parent = matches!(id, 211 | 212 | 220);
        let master = matches!(id, 219 | 220);
        let binding = self.binding(if master {
            202
        } else if parent {
            id - 10
        } else {
            id
        });
        let inherited = self.inherited && matches!(id, 201 | 202 | 211 | 212);
        let fault = self.fault.load(Ordering::SeqCst);
        let kind = if master || (id == 202 && fault == DRIFT_CLASS) {
            19
        } else if inherited {
            if id % 2 == 1 { 0 } else { 18 }
        } else {
            2
        };
        let uuid = if !parent {
            ""
        } else if (id == 212 && fault == WRONG_UUID) || (id == 220 && fault == DRIFT_MASTER) {
            "33333333333333333333333333333333"
        } else if id == 211 {
            AGENT_UUID
        } else {
            DEPENDENT_UUID
        };
        let name = format!("Metric {}", id.saturating_sub(90));
        let owner = if id == 211 { "181" } else { "182" };
        let templateid = match id {
            219 => "220".into(),
            201 | 202 if inherited => (id + 10).to_string(),
            _ => "0".into(),
        };
        let steps = if matches!(kind, 18 | 19) {
            json!([{"type":"12","params":"$.value","error_handler":"0","error_handler_params":""}])
        } else {
            json!([])
        };
        json!({"itemid":id.to_string(),"hostid":if parent {owner.to_owned()} else {binding.hostid},
            "name":name,"name_resolved":name,"key_":if master {"fixture.http".to_owned()} else {binding.key},
            "units":if master {""} else {"B"},"value_type":if master {"4"} else {"3"},
            "status":if master && fault == DISABLED_MASTER {"1"} else {"0"},
            "state":"0","flags":"0","type":kind.to_string(),"templateid":templateid,
            "delay":if matches!(kind, 0 | 19) {"30s"} else {"0"},"valuemapid":"0",
            "interfaceid":if inherited && id == 201 {"180"} else {"0"},"preprocessing":steps,
            "uuid":uuid,"master_itemid":match (kind, parent) {(18,false) => "219", (18,true) => "220", _ => "0"},
            "history":"7d","trends":"365d","timeout":"3s",
            "url":"http://collector.example.invalid/metrics","query_fields":[],"headers":[],"http_proxy":"",
            "request_method":"0","retrieve_mode":"0","output_format":"0","follow_redirects":"0","allow_traps":"0",
            "authtype":"0","verify_peer":"1","verify_host":"1","status_codes":"200","post_type":"0","posts":"",
            "ssl_cert_file":"","ssl_key_file":""})
    }

    fn items(&self, params: &Value) -> Value {
        let named = params["filter"]["name_resolved"]
            .as_str()
            .and_then(|name| name.strip_prefix("Metric "))
            .and_then(|index| index.parse::<u64>().ok());
        let ids = if let Some(index) = named {
            vec![90 + index]
        } else {
            values(&params["itemids"])
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .and_then(|id| id.parse().ok())
                        .unwrap_or_else(|| panic!("item ID"))
                })
                .collect()
        };
        let rows: Vec<_> = ids
            .into_iter()
            .filter(|id| *id != 202 || self.fault.load(Ordering::SeqCst) != MISSING_ITEM)
            .map(|id| {
                let row = self.item(id);
                let selected: serde_json::Map<String, Value> = values(&params["output"])
                    .iter()
                    .filter_map(|field| {
                        let field = field.as_str()?;
                        row.get(field)
                            .map(|value| (field.to_owned(), value.clone()))
                    })
                    .collect();
                let mut selected = Value::Object(selected);
                if let Some(fields) = params.get("selectPreprocessing") {
                    selected["preprocessing"] = json!(
                        values(&row["preprocessing"])
                            .iter()
                            .map(|step| {
                                values(fields)
                                    .iter()
                                    .filter_map(|field| {
                                        let field = field.as_str()?;
                                        step.get(field)
                                            .map(|value| (field.to_owned(), value.clone()))
                                    })
                                    .collect::<serde_json::Map<String, Value>>()
                            })
                            .collect::<Vec<_>>()
                    );
                }
                selected
            })
            .collect();
        if params["countOutput"] == true {
            json!(rows.len().to_string())
        } else {
            json!(rows)
        }
    }
}

fn values(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

async fn rpc(State(mock): State<Arc<Rpc>>, Json(body): Json<Value>) -> Json<Value> {
    mock.calls().push(body.clone());
    let params = &body["params"];
    let result = match body["method"].as_str() {
        Some("apiinfo.version") => json!("8.0.0"),
        Some("user.checkAuthentication") => {
            json!({"userid":"5","username":"audit","roleid":"2","type":"2"})
        }
        Some("role.get") => json!([{"roleid":"2","type":"2","rules":{
            "api.access":"1","api.mode":"0","api":[],"actions":[{"name":"edit_dashboards",
                "status":if mock.fault.load(Ordering::SeqCst) == DENY_ROLE {"0"} else {"1"}}]
        }}]),
        Some("item.get") => mock.items(params),
        Some("template.get") => {
            let templates = values(&params["templateids"]);
            if params["countOutput"] == true {
                json!(templates.len().to_string())
            } else {
                json!(
                    templates
                        .iter()
                        .map(|id| json!({"templateid":id,
                "uuid":if id == "181" {AGENT_TEMPLATE} else {DEPENDENT_TEMPLATE}}))
                        .collect::<Vec<_>>()
                )
            }
        }
        Some("host.get") => {
            let hosts = values(&params["hostids"]);
            if params["countOutput"] == true {
                json!(hosts.len().to_string())
            } else {
                json!(hosts.iter().map(|id| {
                let mut host = json!({"hostid":id,"host":"fixture","name":"Fixture","status":"0","maintenance_status":"0"});
                if params.get("selectParentTemplates").is_some() {
                    host["parentTemplates"] = json!([{"templateid":if id == "80" {"181"} else {"182"}}]);
                    host["monitored_by"] = json!("0");
                    host["proxyid"] = json!("0");
                    host["proxy_groupid"] = json!("0");
                    host["assigned_proxyid"] = json!("0");
                    host["tls_connect"] = json!("1");
                }
                if params.get("selectInterfaces").is_some() {
                    host["interfaces"] = json!([{"interfaceid":"180","type":"1","useip":"0",
                        "dns":"agent.example.invalid","ip":"","port":"10050"}]);
                }
                host
            }).collect::<Vec<_>>())
            }
        }
        Some("dashboard.get") if params["editable"] == true => {
            json!([{"dashboardid":mock.target["dashboardid"]}])
        }
        Some("dashboard.get") if params.get("filter").is_some() => json!([]),
        Some("dashboard.get") => {
            let mut raw = mock.target.clone();
            if mock.fault.load(Ordering::SeqCst) == DRIFT_TARGET {
                raw["name"] = json!("Concurrent rename");
            }
            json!([raw])
        }
        method => panic!("unexpected audit RPC method {method:?}"),
    };
    Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result}))
}

async fn gateway(
    target: Value,
    prefix: &'static str,
    inherited: bool,
    same_host: bool,
) -> (ReadWriteGateway, Arc<Rpc>, tokio::task::JoinHandle<()>) {
    let mock = Arc::new(Rpc {
        target,
        prefix,
        inherited,
        same_host,
        fault: AtomicU8::new(0),
        calls: Mutex::new(Vec::new()),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("mock bind: {error}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("mock address: {error}"));
    let app = Router::new()
        .route("/api_jsonrpc.php", post(rpc))
        .with_state(Arc::clone(&mock));
    let task = tokio::spawn(async move {
        axum::serve(listener, app)
            .await
            .unwrap_or_else(|error| panic!("mock server: {error}"));
    });
    let endpoint = ZabbixEndpoint::parse(&format!("http://{address}/api_jsonrpc.php"))
        .unwrap_or_else(|error| panic!("mock endpoint: {error}"));
    let writer = ZabbixClient::new(endpoint)
        .unwrap_or_else(|error| panic!("mock client: {error}"))
        .authenticate(Authentication::ApiToken(SecretString::from(
            "fixture-token".to_owned(),
        )))
        .await
        .unwrap_or_else(|error| panic!("mock authentication: {error}"))
        .enable_writes();
    (writer, mock, task)
}

fn snapshot(raw: Value) -> VersionedDashboardSnapshot {
    VersionedDashboardSnapshot::from_adapter_raw(
        "audit".into(),
        "8.0.0"
            .parse()
            .unwrap_or_else(|error| panic!("version: {error}")),
        raw,
    )
    .unwrap_or_else(|error| panic!("fixture snapshot: {error}"))
}

fn bindings(
    mock: &Rpc,
    ids: impl IntoIterator<Item = u64>,
) -> BTreeMap<String, FixedGlobalViewItem> {
    std::iter::once(91)
        .chain(ids)
        .map(|id| (id.to_string(), mock.binding(id)))
        .collect()
}

fn link(raw: &Value) -> LinkedGraphPage {
    LinkedGraphPage {
        pageid: "40".into(),
        widgetids: values(&raw["pages"][0]["widgets"])
            .iter()
            .filter_map(|widget| widget["widgetid"].as_str().map(str::to_owned))
            .collect(),
    }
}

fn replace_external_row(desired: &mut Value) {
    let graph = desired["pages"][0]["widgets"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|widget| widget["type"] == "svggraph")
        .unwrap_or_else(|| panic!("desired Graph"));
    let field = graph["fields"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|field| field["name"] == "ds.0.itemids.1")
        .unwrap_or_else(|| panic!("external row"));
    field["value"] = json!("208");
}

#[tokio::test]
async fn universal_graph_audit_create_append_update_decisions() {
    let cases = matrix::cases();
    let baseline = matrix::target(&cases[0]);
    for case in &cases {
        let target = matrix::target(case);
        let mut desired = matrix::portable(target.clone());
        let (writer, mock, task) =
            gateway(target.clone(), "synthetic", false, case.id == "same-host").await;
        let count = case.datasets.iter().sum::<usize>() as u64;
        assert_eq!(
            global_view::portable_fixed_sources(&desired, 2).is_some(),
            case.create_shape,
            "Create shape {}",
            case.id
        );
        let create = writer
            .verify_eight_zero_portable_fixed_global_view(
                &desired,
                bindings(&mock, 201..201 + count),
                "audit",
                "fixture",
                "Audit",
            )
            .await;
        assert_eq!(
            create.is_ok(),
            case.create_shape && case.id != "same-host",
            "Create {}: {:?}",
            case.id,
            create.err()
        );

        let mut clock = matrix::clock_page();
        clock
            .as_object_mut()
            .unwrap_or_else(|| panic!("Clock page"))
            .remove("dashboard_pageid");
        clock["widgets"][0]
            .as_object_mut()
            .unwrap_or_else(|| panic!("Clock widget"))
            .remove("widgetid");
        let append = writer
            .verify_eight_zero_portable_fixed_clock_append(snapshot(target.clone()), &clock, "40")
            .await;
        assert_eq!(
            append.is_ok(),
            case.append_clock_shape,
            "Append Clock {}: {:?}",
            case.id,
            append.err()
        );
        mock.no_writes();
        task.abort();

        // The linked source stays the original two-row publication. Use a single
        // external-host replacement for two rows and leave the old rows in growth.
        let (writer, mock, task) =
            gateway(baseline.clone(), "synthetic", false, case.id == "same-host").await;
        let mut graph_ids = (201..201 + count).collect::<Vec<_>>();
        if count == 2 {
            replace_external_row(&mut desired);
            graph_ids[1] = 208;
        }
        let update = writer
            .verify_eight_zero_portable_fixed_graph_update(
                snapshot(baseline.clone()),
                &desired,
                bindings(&mock, graph_ids),
                &link(&target),
                "fixture",
            )
            .await;
        assert_eq!(
            update.is_ok(),
            case.update_shape && case.id != "same-host",
            "Update {}: {:?}",
            case.id,
            update.err()
        );
        mock.no_writes();
        task.abort();
    }
}

#[tokio::test]
async fn universal_graph_audit_update_retains_clock_and_refuses_target_drift() {
    let cases = matrix::cases();
    let mut desired = matrix::portable(matrix::target(&cases[0]));
    replace_external_row(&mut desired);
    let with_clock = cases
        .iter()
        .find(|case| case.id == "clock-page")
        .unwrap_or_else(|| panic!("Clock page case"));
    let raw = matrix::target(with_clock);
    let (writer, mock, task) = gateway(raw.clone(), "synthetic", false, false).await;
    let plan = writer
        .verify_eight_zero_portable_fixed_graph_update(
            snapshot(raw.clone()),
            &desired,
            bindings(&mock, [201, 208]),
            &link(&raw),
            "fixture",
        )
        .await
        .unwrap_or_else(|error| panic!("Update with retained page: {error:?}"));
    mock.fault.store(DRIFT_TARGET, Ordering::SeqCst);
    let outcome = writer
        .publish_verified_portable_update(&plan, || {
            panic!("target drift reached journal admission")
        })
        .await;
    assert!(matches!(outcome, crate::DashboardPublishOutcome::Conflict));
    mock.no_writes();
    task.abort();
}

#[tokio::test]
async fn universal_graph_audit_metadata_and_pre_send_refusals() {
    let raw = matrix::target(&matrix::cases()[0]);
    let desired = matrix::portable(raw.clone());
    for (prefix, contract) in [
        ("synthetic", TEMPLATE_METRICS_CONTRACT),
        ("clickhouse", CLICKHOUSE_REFERENCE_CONTRACT),
    ] {
        let (writer, mock, task) = gateway(raw.clone(), prefix, true, false).await;
        let plan = writer
            .verify_eight_zero_portable_fixed_global_view(
                &desired,
                bindings(&mock, [201, 202]),
                "audit",
                "fixture",
                "Audit",
            )
            .await
            .unwrap_or_else(|error| panic!("{prefix} plan: {error:?}; calls: {:?}", *mock.calls()));
        assert_eq!(plan.scoped_contract(), Some(contract));
        {
            let calls = mock.calls();
            let reads: Vec<_> = calls
                .iter()
                .filter(|call| call["method"] == "item.get" && !call["params"]["output"].is_null())
                .map(|call| &call["params"])
                .collect();
            let dependent = reads
                .iter()
                .copied()
                .find(|params| values(&params["itemids"]).iter().any(|id| id == "202"))
                .unwrap_or_else(|| panic!("no dependent metadata read"));
            assert_eq!(dependent["itemids"], json!(["201", "202", "91"]));
            assert_eq!(dependent["output"], json!(DIRECT_ITEM_FIELDS));
            assert!(dependent.get("selectPreprocessing").is_none());
            assert_eq!(
                reads
                    .iter()
                    .any(|params| values(&params["output"]).contains(&json!("url"))),
                contract == TEMPLATE_METRICS_CONTRACT
            );
            assert!(reads.iter().any(|params| {
                params["itemids"] == json!(["201"])
                    && values(&params["output"]).contains(&json!("interfaceid"))
            }));
        }
        for fault in [
            WRONG_UUID,
            MISSING_ITEM,
            DENY_ROLE,
            DRIFT_CLASS,
            DRIFT_MASTER,
        ] {
            mock.calls().clear();
            mock.fault.store(fault, Ordering::SeqCst);
            let outcome = writer
                .create_verified_portable_dashboard(
                    &plan,
                    async || true,
                    || panic!("invalid evidence reached journal admission"),
                )
                .await;
            assert!(
                matches!(
                    outcome,
                    crate::DashboardCreateOutcome::FailedBeforeSend(
                        crate::CreateSendRefusal::BindingsChanged
                    )
                ),
                "{prefix} fault {fault}: {outcome:?}"
            );
            mock.no_writes();
            let calls = mock.calls();
            assert!(
                calls
                    .iter()
                    .all(|call| !values(&call["params"]["output"]).contains(&json!("url")))
            );
            if fault == DRIFT_CLASS {
                assert!(
                    calls
                        .iter()
                        .all(|call| call["params"].get("selectPreprocessing").is_none())
                );
            }
        }
        mock.fault.store(0, Ordering::SeqCst);
        let stale_revision = writer
            .create_verified_portable_dashboard(
                &plan,
                async || false,
                || panic!("stale revision reached journal admission"),
            )
            .await;
        assert!(matches!(
            stale_revision,
            crate::DashboardCreateOutcome::FailedBeforeSend(
                crate::CreateSendRefusal::BindingsChanged
            )
        ));
        mock.no_writes();
        mock.fault.store(DISABLED_MASTER, Ordering::SeqCst);
        let reviewed = writer
            .verify_eight_zero_portable_fixed_global_view(
                &desired,
                bindings(&mock, [201, 202]),
                "audit",
                "fixture",
                "Audit",
            )
            .await;
        assert_eq!(reviewed.is_ok(), contract == CLICKHOUSE_REFERENCE_CONTRACT);
        mock.no_writes();
        task.abort();
    }
}
