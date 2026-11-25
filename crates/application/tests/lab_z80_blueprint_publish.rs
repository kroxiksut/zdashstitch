// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use std::{env, fs};

use secrecy::SecretString;
use serde_json::{Value, json};
use zdashstitch_application::{
    JournalState, LocalSession, PublishJournal, ReplaceHostPlanRequest,
    catalog_library::{CatalogLibrary, inspect_template_file},
    plan_workcopy_blueprint, publish_replace_host_plan, reconcile_update,
    reusable_library::{ReusableDocument, ReusableLibrary},
    workcopy::{
        CopyBlueprintRequest, ImportRequest, ImportScope, PublishedUpdate, WorkcopyService,
    },
};
use zdashstitch_zabbix::{
    Authentication, ReadOnlyGateway, ZabbixClient, ZabbixEndpoint, is_zabbix_id,
};

const CONNECTION: &str = "conn-0123456789abcdef0123456789abcdef";
const BLUEPRINT_ID: &str = "91c0d2e4-6a1b-4f3c-8e5d-7b9a0c1d2e3f";

fn required(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("missing {name}"))
}

#[tokio::test]
async fn lost_append_response_never_resends_and_binding_changes_never_write() {
    use axum::{
        Json, Router, extract::State, http::StatusCode, response::IntoResponse, routing::post,
    };
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Fault {
        None,
        Units,
        DisabledHost,
        IncompleteInventory,
        Role,
        EditPermission,
        Source,
        Version,
    }

    struct Server {
        raw: Value,
        items: Vec<Value>,
        fault: Fault,
        sends: u8,
        lose_reads: bool,
    }

    async fn rpc(
        State(server): State<Arc<Mutex<Server>>>,
        Json(body): Json<Value>,
    ) -> axum::response::Response {
        let mut server = server.lock().expect("synthetic state");
        let params = &body["params"];
        let result = match body["method"].as_str().unwrap_or_default() {
            "apiinfo.version" if server.fault == Fault::Version => json!("8.0.1"),
            "apiinfo.version" => json!("8.0.0"),
            "user.checkAuthentication" => {
                json!({"userid":"3","roleid":"9","type":2,"username":"synthetic"})
            }
            "role.get" => {
                let status = u8::from(server.fault != Fault::Role).to_string();
                json!([{"roleid":"9","type":"2","rules":{"api.access":"1","api.mode":"0","api":[],"actions":[{"name":"edit_dashboards","status":status}]}}])
            }
            "host.get" => {
                let hosts: Vec<_> = ["101", "102"]
                    .into_iter()
                    .map(|id| {
                        let disabled = id == "102" && server.fault == Fault::DisabledHost;
                        json!({"hostid":id,"host":format!("h{id}"),"name":format!("Host {id}"),
                            "status":if disabled {"1"} else {"0"}})
                    })
                    .collect();
                json!(hosts)
            }
            "item.get" if params["itemids"].is_array() => {
                let ids = params["itemids"].as_array().expect("item IDs");
                let rows: Vec<_> = server
                    .items
                    .iter()
                    .filter(|row| ids.contains(&row["itemid"]))
                    .collect();
                json!(rows)
            }
            "item.get" => {
                let host = &params["hostids"][0];
                let mut rows: Vec<_> = server
                    .items
                    .iter()
                    .filter(|row| row["hostid"] == *host)
                    .cloned()
                    .collect();
                assert_eq!(rows.len(), 3);
                if params["countOutput"] == true {
                    let mismatch = *host == "102" && server.fault == Fault::IncompleteInventory;
                    json!((rows.len() + usize::from(mismatch)).to_string())
                } else {
                    if *host == "102" && server.fault == Fault::Units {
                        rows[2]["units"] = json!("s");
                    }
                    json!(rows)
                }
            }
            "dashboard.get" if params["editable"] == true => {
                if server.fault == Fault::EditPermission {
                    json!([])
                } else {
                    json!([{"dashboardid":"4"}])
                }
            }
            "dashboard.get" if server.lose_reads => return StatusCode::BAD_GATEWAY.into_response(),
            "dashboard.get" => {
                let mut raw = server.raw.clone();
                if server.fault == Fault::Source {
                    raw["pages"][0]["name"] = json!("Concurrent edit");
                }
                json!([raw])
            }
            "dashboard.update" => {
                assert_eq!(server.fault, Fault::None);
                server.sends += 1;
                assert_eq!(params["pages"][0], json!({"dashboard_pageid":"5"}));
                assert_eq!(params["pages"][1]["dashboard_pageid"], "6");
                assert_eq!(params["pages"][1]["widgets"][0], json!({"widgetid":"20"}));
                let mut inserted = params["pages"][1]["widgets"][1].clone();
                assert!(inserted.get("widgetid").is_none());
                assert_eq!(inserted["type"], "svggraph");
                assert_widget_fields(
                    &inserted,
                    &BlueprintFixture {
                        items: &server.items,
                        dataset_sizes: &[2, 1, 3],
                        background: None,
                    },
                );
                assert!(!params.to_string().contains("example.counter"));
                inserted["widgetid"] = json!("21");
                inserted["fields"].as_array_mut().expect("fields").reverse();
                server.raw["pages"][1]["widgets"]
                    .as_array_mut()
                    .expect("widgets")
                    .push(inserted);
                server.lose_reads = true;
                return StatusCode::BAD_GATEWAY.into_response();
            }
            method => panic!("unexpected synthetic method {method}"),
        };
        Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result})).into_response()
    }

    let items: Vec<_> = (0..6)
        .map(|index| {
            json!({
                "itemid":(201 + index).to_string(),"hostid":(101 + index % 2).to_string(),
                "key_":format!("example.counter{index}"),"name":format!("Item {index}"),
                "value_type":if index % 2 == 0 {"3"} else {"0"},"units":"B",
                "templateid":"0","status":"0","flags":"0","discoveryData":[]
            })
        })
        .collect();
    let server = Arc::new(Mutex::new(Server {
        raw: json!({"dashboardid":"4","name":"Synthetic target","private":"1","userid":"3","display_period":"30",
            "auto_start":"1","users":[],"userGroups":[],"pages":[
              {"dashboard_pageid":"5","name":"Untouched","display_period":"0","widgets":[]},
              {"dashboard_pageid":"6","name":"Page",
                "display_period":"0","widgets":[{"widgetid":"20","name":"Clock","type":"clock",
                    "x":"0","y":"0","width":"12","height":"3","view_mode":"0","fields":[]}]}]}),
        items: items.clone(),
        fault: Fault::None,
        sends: 0,
        lose_reads: false,
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listener");
    let address = listener.local_addr().expect("address");
    let task = tokio::spawn(
        axum::serve(
            listener,
            Router::new()
                .route("/api_jsonrpc.php", post(rpc))
                .with_state(server.clone()),
        )
        .into_future(),
    );
    let endpoint =
        ZabbixEndpoint::parse(&format!("http://{address}/api_jsonrpc.php")).expect("endpoint");
    let gateway = ZabbixClient::new(endpoint)
        .expect("client")
        .authenticate(Authentication::ApiToken(SecretString::from("synthetic")))
        .await
        .expect("synthetic login")
        .enable_writes();
    let root = tempfile::tempdir().expect("isolated storage");
    let service = WorkcopyService::new(root.path().to_path_buf());
    let journal = PublishJournal::new(root.path().to_path_buf());
    let draft = service
        .import(
            gateway.reader(),
            CONNECTION,
            &ImportRequest {
                dashboardid: "4".to_owned(),
                scope: ImportScope::Dashboard,
                name: None,
            },
        )
        .await
        .expect("import dashboard");
    insert_fixture_blueprint(
        root.path(),
        &service,
        gateway.reader(),
        &draft.local_id,
        &json!("6"),
        3,
        &BlueprintFixture {
            items: &items,
            dataset_sizes: &[2, 1, 3],
            background: None,
        },
    )
    .await;
    let session = LocalSession::new();
    let request = plan_request(&service, &draft.local_id, &session);
    let candidate = || async {
        let plan = plan_workcopy_blueprint(&service, &journal, &session, &gateway, &request)
            .await
            .expect("verified append");
        let id = plan.preview().plan_id;
        plan.confirm(&id).expect("confirm plan")
    };
    let publish = async |plan: zdashstitch_application::ConfirmedPlan| {
        let stage = session.begin_write(plan.session()).expect("write stage");
        publish_replace_host_plan(&service, &gateway, &journal, plan, &stage).await
    };
    for (fault, outcome) in [
        (Fault::Units, JournalState::FailedBeforeSend),
        (Fault::DisabledHost, JournalState::FailedBeforeSend),
        (Fault::IncompleteInventory, JournalState::FailedBeforeSend),
        (Fault::Role, JournalState::FailedBeforeSend),
        (Fault::EditPermission, JournalState::FailedBeforeSend),
        (Fault::Version, JournalState::FailedBeforeSend),
        (Fault::Source, JournalState::Conflict),
    ] {
        let plan = candidate().await;
        server.lock().expect("state").fault = fault;
        let report = publish(plan).await;
        assert_eq!(report.states.last(), Some(&outcome), "{fault:?}");
        assert!(!report.deployment_state_may_advance);
        assert_eq!(server.lock().expect("state").sends, 0);
        if fault != Fault::EditPermission {
            let entry = journal
                .entry(&report.plan_id)
                .expect("pre-send failure entry");
            assert_eq!(entry.state, outcome);
            assert_eq!(entry.sends, 0);
        }
        server.lock().expect("state").fault = Fault::None;
    }
    let second_plan = candidate().await;
    let report = publish(candidate().await).await;
    assert_eq!(report.states.last(), Some(&JournalState::UnknownOutcome));
    assert!(!report.deployment_state_may_advance);
    assert_eq!(server.lock().expect("state").sends, 1);

    let reopened = PublishJournal::new(root.path().to_path_buf());
    let pending = reopened.entry(&report.plan_id).expect("persisted result");
    assert_eq!(pending.state, JournalState::UnknownOutcome);
    assert_eq!(pending.sends, 1);
    let blocked = publish(second_plan).await;
    assert!(blocked.journal_error.is_some());
    assert_eq!(server.lock().expect("state").sends, 1);
    assert!(matches!(
        plan_workcopy_blueprint(&service, &reopened, &session, &gateway, &request).await,
        Err(zdashstitch_application::PlanError::Journal(_))
    ));
    assert!(
        reconcile_update(&reopened, gateway.reader(), &report.plan_id)
            .await
            .is_err()
    );
    assert_eq!(
        reopened
            .entry(&report.plan_id)
            .expect("still pending")
            .state,
        JournalState::UnknownOutcome
    );
    server.lock().expect("state").lose_reads = false;
    let recovered = reconcile_update(&reopened, gateway.reader(), &report.plan_id)
        .await
        .expect("read-only reconcile");
    assert_eq!(recovered.state, JournalState::ReconciledVerified);
    assert_eq!(recovered.sends, 1);
    let advanced = service
        .advance_blueprint_base(
            gateway.reader(),
            &PublishedUpdate {
                local_id: draft.local_id.clone(),
                connection_id: CONNECTION.to_owned(),
                revision: request.revision,
                source_fingerprint: recovered.source_fingerprint.clone(),
                expected_fingerprint: recovered.expected_fingerprint.clone(),
            },
            recovered
                .blueprint_readback()
                .expect("persisted Graph projection"),
        )
        .await
        .expect("advance to verified read-back");
    let after = gateway
        .reader()
        .dashboard_snapshot(CONNECTION, "4")
        .await
        .expect("snapshot read")
        .expect("target dashboard");
    assert_eq!(advanced.base_fingerprint, after.fingerprint());
    assert_eq!(
        after.raw_api_document()["pages"][1]["widgets"][1]["widgetid"],
        "21"
    );
    assert_eq!(server.lock().expect("state").sends, 1);
    task.abort();
}

#[tokio::test]
#[ignore = "requires the authorized private 8.0.0 blueprint fixtures via a loopback tunnel"]
async fn lab_z80_item_blueprint() {
    check("item", &[], false).await;
}

#[tokio::test]
#[ignore = "requires the authorized private 8.0.0 blueprint fixtures via a loopback tunnel"]
async fn lab_z80_svggraph_blueprint() {
    check("svggraph", &[2], false).await;
}

#[tokio::test]
#[ignore = "requires a private multi-page fixture on 8.0.0 via a loopback tunnel"]
async fn lab_z80_expanded_styled_item() {
    check("styled_item", &[], true).await;
}

#[tokio::test]
#[ignore = "requires a private multi-page fixture on 8.0.0 via a loopback tunnel"]
async fn lab_z80_expanded_graph_one() {
    check("graph_one", &[1], true).await;
}

#[tokio::test]
#[ignore = "requires a private multi-page fixture on 8.0.0 via a loopback tunnel"]
async fn lab_z80_expanded_graph_three() {
    check("graph_three", &[3], true).await;
}

#[tokio::test]
#[ignore = "requires a private multi-page fixture on 8.0.0 via a loopback tunnel"]
async fn lab_z80_expanded_graph_four() {
    check("graph_four", &[4], true).await;
}

#[tokio::test]
#[ignore = "requires a private multi-page fixture on 8.0.0 via a loopback tunnel"]
async fn lab_z80_expanded_reset_item() {
    check("reset_item", &[], true).await;
}

#[tokio::test]
#[ignore = "requires a private multi-page fixture on 8.0.0 via a loopback tunnel"]
async fn lab_z80_expanded_graph_sets_five_rows() {
    check("graph_five", &[5], true).await;
}

#[tokio::test]
#[ignore = "requires a private multi-page fixture on 8.0.0 via a loopback tunnel"]
async fn lab_z80_expanded_graph_sets_six_rows() {
    check("graph_six", &[6], true).await;
}

#[tokio::test]
#[ignore = "requires a private multi-page fixture on 8.0.0 via a loopback tunnel"]
async fn lab_z80_expanded_graph_sets_two_datasets() {
    check("graph_two_sets", &[5, 1], true).await;
}

#[tokio::test]
#[ignore = "requires a private multi-page fixture on 8.0.0 via a loopback tunnel"]
async fn lab_z80_expanded_graph_sets_three_datasets() {
    check("graph_three_sets", &[2, 1, 3], true).await;
}

fn float_item(item: &Value) -> bool {
    item["value_type"] == "0" || item["value_type"] == 0
}

struct BlueprintFixture<'a> {
    items: &'a [Value],
    dataset_sizes: &'a [usize],
    background: Option<&'a str>,
}

impl BlueprintFixture<'_> {
    fn widget_type(&self) -> &'static str {
        if self.dataset_sizes.is_empty() {
            "item"
        } else {
            "svggraph"
        }
    }

    fn rows(&self) -> Vec<(String, Option<String>)> {
        if self.dataset_sizes.is_empty() {
            return vec![("itemid.0".to_owned(), None)];
        }
        self.dataset_sizes
            .iter()
            .enumerate()
            .flat_map(|(dataset, size)| {
                (0..*size).map(move |row| {
                    (
                        format!("ds.{dataset}.itemids.{row}"),
                        Some(format!("ds.{dataset}.color.{row}")),
                    )
                })
            })
            .collect()
    }
}

const COLORS: [&str; 6] = ["A1B2C3", "C3B2A1", "FF9900", "1200CC", "CC0020", "0CC020"];

async fn check(key: &str, dataset_sizes: &[usize], expanded: bool) {
    let background = match key {
        "styled_item" => Some("A1B2C3"),
        "reset_item" => Some(""),
        _ => None,
    };
    let config: Value = serde_json::from_slice(
        &fs::read(required("ZDASHSTITCH_LAB_BLUEPRINT_FIXTURE")).expect("local fixture file"),
    )
    .expect("local fixture data");
    let url = reqwest::Url::parse(&required("ZDASHSTITCH_LAB_API_URL")).expect("lab URL");
    assert!(url.host_str().is_some_and(|host| {
        host.parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
    }));
    assert!(url.username().is_empty() && url.password().is_none());
    let id = config[key]["dashboardid"]
        .as_str()
        .expect("dashboard fixture id");
    let name = config[key]["name"]
        .as_str()
        .expect("dashboard fixture name");
    assert!(name.starts_with("ZDashstitch"));
    let fixture_data = config["items"].as_array().expect("item fixtures");
    let fixture = BlueprintFixture {
        items: &fixture_data[..dataset_sizes.iter().sum::<usize>().max(1)],
        dataset_sizes,
        background,
    };
    let writer = ZabbixClient::new(ZabbixEndpoint::parse(url.as_str()).expect("endpoint"))
        .expect("client")
        .authenticate(Authentication::UsernamePassword {
            username: required("ZDASHSTITCH_LAB_USERNAME"),
            password: SecretString::from(required("ZDASHSTITCH_LAB_PASSWORD")),
        })
        .await
        .expect("lab authentication")
        .enable_writes();
    assert_eq!(writer.capabilities().version.to_string(), "8.0.0");
    let reader = writer.reader();
    let read = || async {
        reader
            .dashboard_snapshot(CONNECTION, id)
            .await
            .expect("read")
            .expect("visible fixture")
    };
    let base = read().await;
    let initial = base.raw_api_document();
    assert!(initial["name"] == name);
    assert!(initial["private"] == "1" || initial["private"] == 1);
    let pages = initial["pages"].as_array().expect("fixture pages");
    let page_index = if expanded {
        assert!(pages.len() > 1);
        let pageid = config[key]["pageid"].as_str().expect("target page");
        let index = pages
            .iter()
            .position(|page| page["dashboard_pageid"] == pageid)
            .expect("fixture includes target page");
        if key == "graph_four" {
            assert_eq!(index, 0);
            assert!(
                pages
                    .iter()
                    .skip(1)
                    .any(|page| page["widgets"].as_array().is_some_and(Vec::is_empty))
            );
        } else {
            assert!(index > 0);
        }
        index
    } else {
        assert_eq!(pages.len(), 1);
        0
    };
    let page = &pages[page_index];
    let widgets = page["widgets"].as_array().expect("fixture widgets");
    let y = if expanded {
        if key == "styled_item" {
            assert!(widgets.is_empty());
        } else {
            assert!(widgets.len() >= 2);
        }
        24
    } else {
        assert_eq!(widgets.len(), 1);
        assert!(widgets[0]["type"] == "clock");
        page["widgets"][0]["y"]
            .as_str()
            .expect("clock y")
            .parse::<u32>()
            .expect("y")
            + page["widgets"][0]["height"]
                .as_str()
                .expect("clock height")
                .parse::<u32>()
                .expect("height")
    };

    let root = tempfile::tempdir().expect("isolated local storage");
    let service = WorkcopyService::new(root.path().to_path_buf());
    let journal = PublishJournal::new(root.path().to_path_buf());
    let draft = service
        .import(
            reader,
            CONNECTION,
            &ImportRequest {
                dashboardid: id.to_owned(),
                scope: ImportScope::Dashboard,
                name: None,
            },
        )
        .await
        .expect("import dashboard");
    insert_fixture_blueprint(
        root.path(),
        &service,
        reader,
        &draft.local_id,
        &page["dashboard_pageid"],
        y,
        &fixture,
    )
    .await;
    drop(service);
    let service = WorkcopyService::new(root.path().to_path_buf());
    let session = LocalSession::new();
    let request = plan_request(&service, &draft.local_id, &session);
    let mut stale = request.clone();
    stale.local_fingerprint = "0".repeat(64);
    assert!(matches!(
        plan_workcopy_blueprint(&service, &journal, &session, &writer, &stale).await,
        Err(zdashstitch_application::PlanError::Invalidated(
            zdashstitch_application::PlanInvalidReason::DraftChanged
        ))
    ));
    let plan = plan_workcopy_blueprint(&service, &journal, &session, &writer, &request)
        .await
        .unwrap_or_else(|error| match error {
            zdashstitch_application::PlanError::Adapter(ref rejection) => {
                panic!("plan refused: {error}; {:?}", rejection.params());
            }
            _ => panic!("plan refused: {error}"),
        });
    let id = plan.preview().plan_id;
    assert_eq!(plan.preview().changed_pages, [page_index]);
    let confirmed = plan.confirm(&id).expect("confirm exact plan");
    let stage = session
        .begin_write(confirmed.session())
        .expect("write stage");
    let report = publish_replace_host_plan(&service, &writer, &journal, confirmed, &stage).await;
    drop(stage);
    assert_eq!(report.states.last(), Some(&JournalState::Verified));
    drop(journal);
    let journal = PublishJournal::new(root.path().to_path_buf());
    let entry = journal.entry(&id).expect("reopen journal");
    assert_eq!(entry.sends, 1);
    let after = read().await;
    let content = after.raw_api_document();
    let mut unchanged = content.clone();
    let added = unchanged["pages"][page_index]["widgets"]
        .as_array_mut()
        .expect("read page")
        .pop()
        .expect("added widget");
    assert!(added["widgetid"].as_str().is_some_and(is_zabbix_id));
    assert!(
        !pages
            .iter()
            .flat_map(|page| page["widgets"].as_array().into_iter().flatten())
            .any(|widget| widget["widgetid"] == added["widgetid"])
    );
    assert!(added["type"] == fixture.widget_type());
    assert_widget_fields(&added, &fixture);
    assert!(unchanged == *initial, "original content differed");
    assert!(matches!(
        plan_workcopy_blueprint(&service, &journal, &session, &writer, &request).await,
        Err(zdashstitch_application::PlanError::Invalidated(
            zdashstitch_application::PlanInvalidReason::SourceChanged
        ))
    ));
    assert!(
        entry
            .blueprint_readback()
            .expect("read-back")
            .fingerprint(&after)
            .is_some_and(|fingerprint| fingerprint == entry.expected_fingerprint)
    );
    let advanced = service
        .advance_blueprint_base(
            reader,
            &PublishedUpdate {
                local_id: draft.local_id.clone(),
                connection_id: CONNECTION.to_owned(),
                revision: request.revision,
                source_fingerprint: entry.source_fingerprint.clone(),
                expected_fingerprint: entry.expected_fingerprint.clone(),
            },
            entry.blueprint_readback().expect("retained projection"),
        )
        .await
        .expect("save assigned widget id in the new immutable base");
    assert!(advanced.base_fingerprint == after.fingerprint());
    assert!(
        !service
            .workcopy_blueprint_state(&draft.local_id)
            .expect("advanced workcopy")
            .has_blueprint
    );
}

fn plan_request(
    service: &WorkcopyService,
    local_id: &str,
    session: &LocalSession,
) -> ReplaceHostPlanRequest {
    let state = service
        .workcopy_blueprint_state(local_id)
        .expect("reopen workcopy");
    let publication = state.publication.expect("publication draft");
    ReplaceHostPlanRequest {
        local_id: local_id.to_owned(),
        connection_id: CONNECTION.to_owned(),
        revision: state.revision,
        base_fingerprint: publication.base_fingerprint,
        local_fingerprint: publication.local_fingerprint,
        kept_digest: None,
        session: session.current(),
    }
}

async fn insert_fixture_blueprint(
    root: &std::path::Path,
    service: &WorkcopyService,
    reader: &ReadOnlyGateway,
    local_id: &str,
    page_id: &Value,
    y: u32,
    fixture: &BlueprintFixture<'_>,
) {
    let mut export: Value = serde_json::from_str(include_str!(
        "../../../fixtures/zabbix/8.0/template-export-synthetic.json"
    ))
    .expect("export fixture");
    let template = &mut export["zabbix_export"]["templates"][0];
    template
        .as_object_mut()
        .expect("template")
        .remove("templates");
    template
        .as_object_mut()
        .expect("template")
        .remove("discovery_rules");
    template["items"] = json!(
        fixture
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| json!({
                "name": format!("Blueprint metric {}", index + 1),
                "key": item["key_"], "units": item["units"],
                "value_type":if float_item(item) {"FLOAT"} else {"UNSIGNED"},
            }))
            .collect::<Vec<_>>()
    );
    let templates = inspect_template_file(
        "blueprint.json",
        &serde_json::to_vec(&export).expect("serialize export"),
    )
    .expect("known export")
    .expect("template import");
    let catalog = &templates[0].catalog;
    assert_eq!(catalog.metrics.len(), fixture.items.len());
    let mut roles = serde_json::Map::new();
    let mut choices = serde_json::Map::new();
    let mut role_specs = Vec::new();
    let mut metric_specs = Vec::new();
    let mut fields = Vec::new();
    for dataset in 0..fixture.dataset_sizes.len() {
        fields.push(
            json!({"name":format!("ds.{dataset}.dataset_type"),"field_type":0,
            "value":{"kind":"integer","value":0}}),
        );
    }
    if let Some(background) = fixture.background {
        fields.extend([
            json!({"name":"show.0","field_type":0,"value":{"kind":"integer","value":2}}),
            json!({"name":"bg_color","field_type":1,"value":{"kind":"string","value":background}}),
        ]);
    }
    for (index, ((field_name, color_name), item)) in
        fixture.rows().into_iter().zip(fixture.items).enumerate()
    {
        let position = index + 1;
        let role = format!("host_{position}");
        let metric = format!("metric_{position}");
        let selected = catalog.metrics.iter().find(|metric| {
            matches!(&metric.selector, zdashstitch_core::formats::MetricSelector::Key(key) if item["key_"] == key.as_str())
        }).expect("catalog key");
        roles.insert(role.clone(), json!({"host":item["hostid"],"slots":{}}));
        choices.insert(
            metric.clone(),
            json!({"catalog_id":catalog.catalog_id,"version":1,"metric_id":selected.id}),
        );
        role_specs.push(json!({"param":role,"cardinality":"one"}));
        metric_specs.push(json!({
            "param":metric,
            "value_type":if float_item(item) {"numeric_float"} else {"numeric_unsigned"},
            "units":item["units"]
        }));
        fields.push(json!({"name":field_name,"field_type":4,"value":{
            "kind":"metric","metric":format!("${metric}"),"role":format!("${role}"),"selection":"one"
        }}));
        if let Some(color_name) = color_name {
            fields.push(json!({"name":color_name,"field_type":1,
                "value":{"kind":"string","value":COLORS[index]}}));
        }
    }
    CatalogLibrary::new(root.to_path_buf())
        .save(templates)
        .expect("save catalog");
    let blueprint = ReusableDocument::parse_yaml(
        &serde_json::to_vec(&json!({
            "format":"zdashstitch.widget-blueprint/v1", "blueprint_id":BLUEPRINT_ID,
            "name":"Blueprint lab widget", "version":1,"adapter":"8.0", "widget_type":fixture.widget_type(),
            "default_size":{"width":24,"height":6},
            "parameters":{"roles":role_specs,"metrics":metric_specs},"fields":fields
        }))
        .expect("encode blueprint"),
    )
    .expect("validate blueprint");
    let asset = ReusableLibrary::new(root.to_path_buf())
        .create(blueprint)
        .expect("save blueprint");
    let request: CopyBlueprintRequest = serde_json::from_value(json!({
        "expected_revision":service.workcopy_blueprint_state(local_id).expect("draft").revision,
        "blueprint_id":asset.asset.id(),"blueprint_revision":asset.revision,
        "page_id":page_id,"roles":roles,"metrics":choices,"x":0,"y":y
    }))
    .expect("insert request");
    let preview = service
        .insert_workcopy_blueprint(local_id, &request, Some(reader), None, false)
        .await
        .expect("preview exact assignments");
    assert!(preview.unresolved.is_empty());
    service
        .insert_workcopy_blueprint(
            local_id,
            &request,
            Some(reader),
            Some(&preview.fingerprint),
            false,
        )
        .await
        .expect("insert into workcopy");
}

fn assert_widget_fields(widget: &Value, fixture: &BlueprintFixture<'_>) {
    let fields = widget["fields"].as_array().expect("published fields");
    let has_field = |name: &str, kind: &str, value: &Value| {
        assert!(
            fields.iter().any(|field| {
                field["name"] == name && field["type"] == kind && field["value"] == *value
            }),
            "missing field {name}"
        );
    };
    for dataset in 0..fixture.dataset_sizes.len() {
        has_field(&format!("ds.{dataset}.dataset_type"), "0", &json!("0"));
    }
    for (index, ((name, color), item)) in fixture.rows().into_iter().zip(fixture.items).enumerate()
    {
        has_field(&name, "4", &item["itemid"]);
        if let Some(color) = color {
            has_field(&color, "1", &json!(COLORS[index]));
        }
    }
    if let Some(background) = fixture.background {
        has_field("show.0", "0", &json!("2"));
        has_field("bg_color", "1", &json!(background));
    }
    let count = if fixture.dataset_sizes.is_empty() {
        if fixture.background.is_some() { 3 } else { 1 }
    } else {
        fixture.dataset_sizes.len() + 2 * fixture.items.len()
    };
    assert_eq!(fields.len(), count);
}
