// SPDX-License-Identifier: MIT OR Apache-2.0

use axum::{Json, Router, extract::State, routing::post};
use secrecy::SecretString;
use serde_json::{Value, json};
use zdashstitch_core::formats::{ProjectRoot, TypedPortableBundle};
use zdashstitch_zabbix::{Authentication, ZabbixClient, ZabbixEndpoint};

use crate::copied_graph_rows::{CopiedGraphRows, graph_fields, inspect};
use crate::offline_dashboards::OfflineDashboardStore;
use crate::portable_lld_review::{PortableLldReviewRequest, has_fixed_global_view_graph};
use crate::workcopy::WorkcopyService;

#[allow(dead_code)]
#[path = "../../../tests/universal_graph_audit_support.rs"]
mod matrix;

const TEMPLATE_UUID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn rows(value: &Value) -> &[Value] {
    value.as_array().unwrap_or_else(|| panic!("fixture rows"))
}

fn number(value: &Value) -> u64 {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .unwrap_or_else(|| panic!("fixture number: {value}"))
}

fn bundle(case: &matrix::Case, prefix: &str) -> TypedPortableBundle {
    let raw = matrix::portable(matrix::target(case));
    let slot = |id| format!("source-{id}");
    let mut slots: Vec<_> = (0..7).map(slot).collect();
    let mut metrics = Vec::new();
    let pages: Vec<_> = rows(&raw["pages"]).iter().enumerate().map(|(page, raw_page)| {
        let widgets: Vec<_> = rows(&raw_page["widgets"]).iter().enumerate().map(|(index, widget)| {
            let mut fields = Vec::new();
            for raw_field in rows(&widget["fields"]) {
                let kind = number(&raw_field["type"]);
                let value = &raw_field["value"];
                let value = match kind {
                    0 => json!({"kind":"integer","value":number(value)}),
                    1 => json!({"kind":"string","value":value}),
                    3 => json!({"kind":"host","role":"servers","selection":"slot","slot_id":slot(0)}),
                    4 => {
                        let id = number(value);
                        let metric = format!("metric-{id}");
                        let host_slot = if id < 201 || case.id == "same-host" { 0 } else { id - 201 };
                        let key = format!("{prefix}.memory.{id}");
                        metrics.push(json!({"id":metric,"name":metric,"selector":{"kind":"key","value":key},
                            "origin":"template_item","value_type":"numeric_unsigned","units":"B","uuid":format!("{id:032x}")}));
                        json!({"kind":"metric","catalog":"memory","metric":metric,
                            "hosts":{"role":"servers","selection":"slot","slot_id":slot(host_slot)}})
                    }
                    _ => continue,
                };
                fields.push(json!({"name":raw_field["name"],"field_type":kind,"registry_state":"known","value":value}));
            }
            let mut typed = json!({"id":format!("widget-{page}-{index}"),"type":"zabbix","widget_type":widget["type"],
                "name":widget["name"],"registry_state":if widget["type"] == "unknown-widget" {"unknown"} else {"known"},
                "layout":{"mode":"fixed","x":number(&widget["x"]),"y":number(&widget["y"]),
                    "w":number(&widget["width"]),"h":number(&widget["height"])},"fields":fields});
            if number(&widget["view_mode"]) == 1 {
                typed["header"] = json!("hidden");
            }
            typed
        }).collect();
        json!({"id":format!("page-{page}"),"name":raw_page["name"],"display_period":number(&raw_page["display_period"]),"widgets":widgets})
    }).collect();
    slots.truncate(case.datasets.iter().sum::<usize>());
    serde_json::from_value(json!({"project":{
        "format":"zdashstitch.project/v5","project_id":"audit","kind":"dashboard",
        "provenance":{"kind":"local"},"declared_compatibility":{"minimum":"8.0.0"},
        "catalogs":[{"id":"memory","file":"metrics/memory.yaml"}],
        "roles":{"servers":{"cardinality":"many","slots":slots}},
        "root":{"id":"audit","kind":"global","name":raw["name"],"pages":pages}
    },"catalogs":{"memory":{"format":"zdashstitch.metrics/v2","catalog_id":"memory","export_profile":"portable_with_public_keys",
        "source":{"kind":"template_export","template_name":format!("{prefix} memory"),"export_format_version":"8.0","template_uuid":TEMPLATE_UUID},
        "diagnostics":[],"metrics":metrics}}}))
    .unwrap_or_else(|error| panic!("{} typed fixture: {error}", case.id))
}

#[test]
fn universal_graph_audit_current_application_decisions() {
    for case in matrix::cases() {
        for prefix in ["clickhouse", "synthetic"] {
            let bundle = bundle(&case, prefix);
            bundle
                .validate()
                .unwrap_or_else(|error| panic!("{} fixture: {error}", case.id));
            assert_eq!(
                has_fixed_global_view_graph(&bundle),
                case.application_fixed,
                "{}",
                case.id
            );
            let ProjectRoot::Dashboard(dashboard) = &bundle.project.root else {
                panic!("dashboard fixture");
            };
            let graph = dashboard.pages[0]
                .widgets
                .iter()
                .find(|widget| graph_fields(widget).is_some())
                .unwrap_or_else(|| panic!("Graph fixture"));
            match inspect(graph, &bundle.project.roles, &bundle.catalogs, true, &[]) {
                Some(CopiedGraphRows::Editable {
                    datasets,
                    basic_publish_shape,
                    ..
                }) => {
                    assert_eq!(case.local, "editable", "{}", case.id);
                    assert_eq!(
                        datasets
                            .iter()
                            .map(|dataset| dataset.rows.len())
                            .collect::<Vec<_>>(),
                        case.datasets
                    );
                    assert_eq!(basic_publish_shape, case.basic_publish_shape, "{}", case.id);
                }
                Some(CopiedGraphRows::Blocked { reason }) => {
                    assert_eq!(reason, case.local, "{}", case.id)
                }
                Some(CopiedGraphRows::LinkedItem { .. }) => {
                    panic!("{}: unexpected linked item", case.id)
                }
                None => panic!("{}: missing Graph inspection", case.id),
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    Normal,
    SharedKey,
    Missing,
    Duplicate,
    Partial,
    WrongUnits,
    WrongType,
    WrongUuid,
    Disabled,
    Unsupported,
}

#[derive(Clone)]
struct Inventory {
    prefix: &'static str,
    count: u64,
    same_host: bool,
    scenario: Scenario,
}

impl Inventory {
    fn host_for_row(&self, id: u64) -> String {
        (if self.same_host { 80 } else { id - 121 }).to_string()
    }

    fn item(&self, id: u64) -> Value {
        let metric = if matches!(self.scenario, Scenario::SharedKey | Scenario::Duplicate) {
            201
        } else {
            id
        };
        let mut item = json!({"itemid":id.to_string(),"hostid":self.host_for_row(id),"templateid":(metric + 300).to_string(),
            "key_":format!("{}.memory.{metric}",self.prefix),"name":format!("Memory {metric}"),
            "value_type":"3","units":"B","flags":"0","status":"0","state":"0","uuid":""});
        match self.scenario {
            Scenario::WrongUnits => item["units"] = json!("s"),
            Scenario::WrongType => item["value_type"] = json!("0"),
            Scenario::Disabled => item["status"] = json!("1"),
            Scenario::Unsupported => item["state"] = json!("1"),
            _ => {}
        }
        item
    }
}

async fn review_rpc(State(inventory): State<Inventory>, Json(call): Json<Value>) -> Json<Value> {
    let params = &call["params"];
    let result = match call["method"].as_str() {
        Some("apiinfo.version") => json!("8.0.0"),
        Some("user.checkAuthentication") => {
            json!({"userid":"5","username":"fixture","roleid":"2","type":"2"})
        }
        Some("host.get") => {
            json!([{"hostid":params["hostids"][0],"host":"fixture","name":"Fixture"}])
        }
        Some("template.get") => json!([{"templateid":"300","uuid":TEMPLATE_UUID}]),
        Some("item.get") if params.get("hostids").is_some() => {
            let host = &params["hostids"][0];
            assert_eq!(rows(&params["hostids"]).len(), 1);
            assert_eq!(params["webitems"], true);
            let filter = params["filter"]
                .as_object()
                .unwrap_or_else(|| panic!("expected exact filter"));
            assert_eq!(filter.len(), 1);
            let key = &params["filter"]["key_"];
            let key = key.as_str().unwrap_or_else(|| panic!("expected item key"));
            assert!(
                !params
                    .as_object()
                    .is_some_and(|p| p.keys().any(|k| k.starts_with("select")))
            );
            let found: Vec<_> = (201..201 + inventory.count)
                .filter(|id| inventory.host_for_row(*id) == host.as_str().unwrap_or_default())
                .map(|id| inventory.item(id))
                .filter(|item| item["key_"] == key && inventory.scenario != Scenario::Missing)
                .collect();
            if params["countOutput"] == true {
                assert!(params.get("output").is_none() && params.get("limit").is_none());
                json!(
                    (found.len() + usize::from(inventory.scenario == Scenario::Partial))
                        .to_string()
                )
            } else {
                assert_eq!(params["limit"], 3);
                let mut fields = rows(&params["output"])
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>();
                fields.sort_unstable();
                assert_eq!(
                    fields,
                    [
                        "flags",
                        "hostid",
                        "itemid",
                        "key_",
                        "name",
                        "state",
                        "status",
                        "templateid",
                        "units",
                        "value_type"
                    ]
                );
                json!(found)
            }
        }
        Some("item.get") => {
            let id = number(&params["itemids"][0]);
            if id < 500 {
                json!([inventory.item(id)])
            } else {
                let identity = if inventory.scenario == Scenario::WrongUuid {
                    999
                } else {
                    id - 300
                };
                json!([{"itemid":id.to_string(),"hostid":"300","templateid":"0","uuid":format!("{identity:032x}")}])
            }
        }
        method => panic!("read-only inventory received {method:?}"),
    };
    Json(json!({"jsonrpc":"2.0","id":call["id"],"result":result}))
}

async fn mock_reader(
    inventory: Inventory,
) -> (
    zdashstitch_zabbix::ReadOnlyGateway,
    tokio::task::JoinHandle<()>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("read-only mock bind: {error}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("read-only mock address: {error}"));
    let app = Router::new()
        .route("/api_jsonrpc.php", post(review_rpc))
        .with_state(inventory);
    let task = tokio::spawn(async move {
        axum::serve(listener, app)
            .await
            .unwrap_or_else(|error| panic!("read-only mock: {error}"));
    });
    let endpoint = ZabbixEndpoint::parse(&format!("http://{address}/api_jsonrpc.php"))
        .unwrap_or_else(|error| panic!("read-only mock endpoint: {error}"));
    let reader = ZabbixClient::new(endpoint)
        .unwrap_or_else(|error| panic!("read-only mock client: {error}"))
        .authenticate(Authentication::ApiToken(SecretString::from(
            "fixture-token".to_owned(),
        )))
        .await
        .unwrap_or_else(|error| panic!("read-only mock authentication: {error}"));
    (reader, task)
}

#[tokio::test]
async fn universal_graph_audit_row_review_is_independent_of_publication_shape() {
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("fixture storage: {error}"));
    let store = OfflineDashboardStore::new(temp.path().to_path_buf());
    let workcopies = WorkcopyService::new(temp.path().to_path_buf());
    for case in matrix::cases() {
        for prefix in ["clickhouse", "synthetic"] {
            let bundle = bundle(&case, prefix);
            let ProjectRoot::Dashboard(dashboard) = &bundle.project.root else {
                panic!("dashboard fixture");
            };
            let (widget_index, fields) = dashboard.pages[0]
                .widgets
                .iter()
                .enumerate()
                .find_map(|(index, widget)| graph_fields(widget).map(|fields| (index, fields)))
                .unwrap_or_else(|| panic!("Graph fixture"));
            let fields = fields
                .iter()
                .enumerate()
                .filter(|(_, field)| field.field_type == 4)
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            let draft = store
                .save_imported(bundle)
                .unwrap_or_else(|error| panic!("{} stored fixture: {error:?}", case.id));
            let inventory = Inventory {
                prefix,
                count: fields.len() as u64,
                same_host: case.id == "same-host",
                scenario: Scenario::Normal,
            };
            let (reader, task) = mock_reader(inventory.clone()).await;
            for (row, field_index) in (201u64..).zip(fields) {
                let request = PortableLldReviewRequest {
                    revision: draft.revision,
                    page_index: 0,
                    widget_index,
                    field_index,
                    hostid: inventory.host_for_row(row),
                };
                let result = workcopies
                    .review_portable_lld(&reader, &draft.local_id, &request)
                    .await
                    .unwrap_or_else(|error| panic!("{} row {row}: {error:?}", case.id));
                assert_eq!(result.candidates.len(), 1, "{} row {row}", case.id);
                assert_eq!(result.candidates[0].itemid, row.to_string(), "{}", case.id);
                let stale = PortableLldReviewRequest {
                    revision: draft.revision + 1,
                    ..request
                };
                let stale_result = workcopies
                    .review_portable_lld(&reader, &draft.local_id, &stale)
                    .await;
                let Err(error) = stale_result else {
                    panic!("{}: stale draft accepted", case.id);
                };
                assert_eq!(error.code(), "workcopy_revision_conflict");
            }
            task.abort();
        }
    }
}

#[tokio::test]
async fn universal_graph_audit_exact_lookup_distinguishes_host_visibility_and_incompatibility() {
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("fixture storage: {error}"));
    let store = OfflineDashboardStore::new(temp.path().to_path_buf());
    let workcopies = WorkcopyService::new(temp.path().to_path_buf());
    let case = matrix::cases()
        .into_iter()
        .find(|case| case.id == "two")
        .unwrap_or_else(|| panic!("missing baseline"));
    for prefix in ["clickhouse", "synthetic"] {
        let bundle = bundle(&case, prefix);
        let ProjectRoot::Dashboard(dashboard) = &bundle.project.root else {
            panic!("dashboard fixture")
        };
        let (widget_index, field_index) = dashboard.pages[0]
            .widgets
            .iter()
            .enumerate()
            .find_map(|(index, widget)| {
                graph_fields(widget)?
                    .iter()
                    .position(|f| f.field_type == 4)
                    .map(|field| (index, field))
            })
            .unwrap_or_else(|| panic!("missing first row"));
        let draft = store
            .save_imported(bundle)
            .unwrap_or_else(|error| panic!("fixture: {error:?}"));
        for scenario in [
            Scenario::SharedKey,
            Scenario::Missing,
            Scenario::Duplicate,
            Scenario::Partial,
            Scenario::WrongUnits,
            Scenario::WrongType,
            Scenario::WrongUuid,
            Scenario::Disabled,
            Scenario::Unsupported,
        ] {
            let (reader, task) = mock_reader(Inventory {
                prefix,
                count: 2,
                same_host: scenario == Scenario::Duplicate,
                scenario,
            })
            .await;
            let request = PortableLldReviewRequest {
                revision: draft.revision,
                page_index: 0,
                widget_index,
                field_index,
                hostid: if scenario == Scenario::SharedKey {
                    "81"
                } else {
                    "80"
                }
                .to_owned(),
            };
            let review = workcopies
                .review_portable_lld(&reader, &draft.local_id, &request)
                .await;
            task.abort();
            if matches!(scenario, Scenario::SharedKey | Scenario::Missing) {
                let result =
                    review.unwrap_or_else(|error| panic!("{prefix} {scenario:?}: {error:?}"));
                if scenario == Scenario::Missing {
                    assert!(result.candidates.is_empty());
                } else {
                    assert_eq!(result.candidates.len(), 1);
                    assert_eq!(result.candidates[0].itemid, "202");
                }
                continue;
            }
            let Err(error) = review else {
                panic!("accepted {prefix} {scenario:?}")
            };
            let expected = match scenario {
                Scenario::Duplicate => "portable_lld_review_ambiguous",
                Scenario::Partial => "portable_lld_inventory_truncated",
                _ => "portable_lld_review_incompatible",
            };
            assert_eq!(error.code(), expected, "{prefix} {scenario:?}");
        }
    }
}
