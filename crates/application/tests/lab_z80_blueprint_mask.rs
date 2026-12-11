// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use secrecy::SecretString;
use serde_json::{Value, json};
use std::{env, fs};
use zdashstitch_application::{
    JournalState, LocalSession, PublishJournal, ReplaceHostPlanRequest, plan_workcopy_blueprint,
    publish_replace_host_plan,
    reusable_library::{ReusableDocument, ReusableLibrary},
    workcopy::{CopyBlueprintRequest, ImportRequest, ImportScope, WorkcopyService},
};
use zdashstitch_zabbix::{Authentication, ZabbixClient, ZabbixEndpoint};

const CONNECTION: &str = "conn-0123456789abcdef0123456789abcdef";
fn required(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("missing {name}"))
}

#[tokio::test]
async fn changed_external_match_or_incomplete_inventory_blocks_pattern_write() {
    pattern_drift_blocks_write(2, 3).await;
}

#[tokio::test]
async fn four_host_pattern_drift_blocks_write() {
    pattern_drift_blocks_write(4, 5).await;
}

#[tokio::test]
async fn complete_pattern_inventory_at_five_thousand_hosts() {
    pattern_drift_blocks_write(2, 5_000).await;
}

#[tokio::test]
async fn complete_pattern_inventory_beyond_five_thousand_hosts() {
    pattern_drift_blocks_write(2, 5_001).await;
}

#[tokio::test]
async fn complete_pattern_inventory_beyond_five_hundred_items() {
    pattern_drift_blocks_write(2, 501).await;
}

async fn pattern_drift_blocks_write(host_count: usize, visible_count: usize) {
    use axum::{Json, Router, extract::State, routing::post};
    use std::sync::{Arc, Mutex};

    struct StateData {
        fault: u8,
        sends: usize,
        host_count: usize,
        visible_count: usize,
        read_outside_batch: bool,
    }
    async fn rpc(
        State(state): State<Arc<Mutex<StateData>>>,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        let mut state = state.lock().expect("state");
        let params = &body["params"];
        let method = body["method"].as_str().expect("method");
        let result = match method {
            "apiinfo.version" => json!("8.0.0"),
            "user.checkAuthentication" => {
                let role_type = if state.fault == 3 { 2 } else { 3 };
                json!({"userid":"3","roleid":"9","type":role_type,"username":"synthetic"})
            }
            "role.get" => {
                json!([{"roleid":"9","type":"3","rules":{"api.access":"1","api.mode":"0","api":[],"actions":[{"name":"edit_dashboards","status":"1"}]}}])
            }
            "dashboard.get" if params["editable"] == true => json!([{"dashboardid":"4"}]),
            "dashboard.get" => {
                json!([{"dashboardid":"4","name":"Synthetic target","private":"1","userid":"3","display_period":"30","auto_start":"1","users":[],"userGroups":[],"pages":[{"dashboard_pageid":"5","name":"Page","display_period":"0","widgets":[{"widgetid":"20","type":"clock","name":"Clock","view_mode":"0","x":"0","y":"0","width":"12","height":"3","fields":[]}]}]}])
            }
            "host.get" => {
                let size = state.visible_count + usize::from(state.fault == 5);
                let limit = params["limit"]
                    .as_u64()
                    .map_or(size, |value| value as usize);
                let scope = params["hostids"].as_array();
                let names = params["search"]["name"].as_array();
                let all_hosts = scope.is_none() && names.is_none();
                let mut rows: Vec<_> = (0..size)
                    .map(|index| {
                        let replaced = (state.fault == 4
                            || (state.fault == 8 && state.read_outside_batch))
                            && index == state.visible_count - 2;
                        json!({
                            "hostid":(101 + if replaced { size } else { index }).to_string(),
                            "host": match index {
                                0 => "first".to_owned(),
                                1 => "second".to_owned(),
                                _ => format!("host-{index}"),
                            },
                            "name": if index <= state.host_count {
                                format!("Synthetic {}", char::from(b'A' + index as u8))
                            } else if replaced {
                                "Replacement non-matching host".to_owned()
                            } else {
                                format!("Background {index}")
                            },
                            "status":"0"
                        })
                    })
                    .filter(|host| {
                        scope.is_none_or(|ids| ids.contains(&host["hostid"]))
                            && names.is_none_or(|names| names.contains(&host["name"]))
                    })
                    .take(limit)
                    .collect();
                if params["countOutput"] == true {
                    json!(rows.len().to_string())
                } else {
                    if all_hosts && params.get("limit").is_none() && state.fault == 6 {
                        rows.pop();
                    }
                    json!(rows)
                }
            }
            "item.get" => {
                let outside = state.visible_count - 1;
                if params["hostids"]
                    .as_array()
                    .is_some_and(|ids| ids.contains(&json!((101 + outside).to_string())))
                {
                    state.read_outside_batch = true;
                }
                let mut rows: Vec<_> = (0..state.host_count).chain([outside]).map(|index| json!({
                    "itemid":if index == outside && state.fault == 7 { "201".into() } else { (201+index).to_string() },
                    "hostid":(101+index).to_string(),
                    "name_resolved":if index == outside && state.fault == 1 { "Synthetic changed" } else { "Synthetic metric" },
                    "value_type":"3","status":"0","flags":"0"
                })).filter(|item| {
                    params["hostids"].as_array().is_none_or(|ids| ids.contains(&item["hostid"]))
                        && params["itemids"].as_array().is_none_or(|ids| ids.contains(&item["itemid"]))
                }).collect();
                if state.visible_count == 501
                    && params["hostids"]
                        .as_array()
                        .is_some_and(|ids| ids.contains(&json!((101 + outside).to_string())))
                    && params["itemids"].is_null()
                {
                    rows.extend((0..500).map(|index| json!({
                        "itemid": (100_000 + index).to_string(),
                        "hostid": (101 + outside).to_string(),
                        "name_resolved": if state.fault == 9 && index == 499 { "Synthetic changed" } else { "Synthetic metric" },
                        "value_type": "3", "status": "0", "flags": "0"
                    })));
                }
                if params["countOutput"] == true {
                    json!((rows.len() + usize::from(state.fault == 2)).to_string())
                } else {
                    json!(rows)
                }
            }
            "dashboard.update" => {
                state.sends += 1;
                json!({"dashboardids":["4"]})
            }
            _ => panic!("unexpected synthetic method {method}"),
        };
        Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result}))
    }
    let state = Arc::new(Mutex::new(StateData {
        fault: 0,
        sends: 0,
        host_count,
        visible_count,
        read_outside_batch: false,
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listener");
    let address = listener.local_addr().expect("address");
    let server = tokio::spawn(
        axum::serve(
            listener,
            Router::new()
                .route("/api_jsonrpc.php", post(rpc))
                .with_state(state.clone()),
        )
        .into_future(),
    );
    let gateway = ZabbixClient::new(
        ZabbixEndpoint::parse(&format!("http://{address}/api_jsonrpc.php")).expect("endpoint"),
    )
    .expect("client")
    .authenticate(Authentication::ApiToken(SecretString::from("synthetic")))
    .await
    .expect("auth")
    .enable_writes();
    let root = tempfile::tempdir().expect("storage");
    let service = WorkcopyService::new(root.path().to_path_buf());
    let journal = PublishJournal::new(root.path().to_path_buf());
    let draft = service
        .import(
            gateway.reader(),
            CONNECTION,
            &ImportRequest {
                dashboardid: "4".into(),
                scope: ImportScope::Dashboard,
                name: None,
            },
        )
        .await
        .expect("import");
    let mut blueprint_json = json!({
        "format":"zdashstitch.widget-blueprint/v1","blueprint_id":"91c0d2e4-6a1b-4f3c-8e5d-7b9a0c1d2e3f","name":"Dynamic graph","version":1,"adapter":"8.0","widget_type":"svggraph","default_size":{"width":24,"height":6},
        "parameters":{"roles":[{"param":"first","cardinality":"one"},{"param":"second","cardinality":"one"}],"metrics":[{"param":"metric"}]},"fields":[
          {"name":"ds.0.dataset_type","field_type":0,"value":{"kind":"integer","value":1}},
          {"name":"ds.0.hosts.0","field_type":1,"value":{"kind":"host","role":"$first","selection":"one"}},
          {"name":"ds.0.hosts.1","field_type":1,"value":{"kind":"host","role":"$second","selection":"one"}},
          {"name":"ds.0.items.0","field_type":1,"value":{"kind":"metric","metric":"$metric","role":"$first","selection":"one"}},
          {"name":"ds.0.color","field_type":1,"value":{"kind":"string","value":"A1B2C3"}}]
    });
    for index in 2..host_count {
        let role = format!("extra_{index}");
        blueprint_json["parameters"]["roles"]
            .as_array_mut()
            .expect("roles")
            .push(json!({"param":role,"cardinality":"one"}));
        blueprint_json["fields"].as_array_mut().expect("fields")
            .push(json!({"name":format!("ds.0.hosts.{index}"),"field_type":1,"value":{"kind":"host","role":format!("${role}"),"selection":"one"}}));
    }
    let blueprint = ReusableDocument::parse_yaml(
        &serde_json::to_vec(&blueprint_json).expect("blueprint bytes"),
    )
    .expect("blueprint");
    let asset = ReusableLibrary::new(root.path().to_path_buf())
        .create(blueprint)
        .expect("save");
    let revision = service
        .workcopy_blueprint_state(&draft.local_id)
        .expect("state")
        .revision;
    let mut request_json = json!({"expected_revision":revision,"blueprint_id":asset.asset.id(),"blueprint_revision":asset.revision,"page_id":"5",
        "roles":{"first":{"host":"101","slots":{}},"second":{"host":"102","slots":{}}},"metrics":{"metric":null},
        "patterns":{"ds.0.hosts.0":"Synthetic A","ds.0.hosts.1":"Synthetic B","ds.0.items.0":"Synthetic *"},"acknowledge_outside":true,"x":0,"y":4});
    for index in 2..host_count {
        request_json["roles"][format!("extra_{index}")] =
            json!({"host":(101+index).to_string(),"slots":{}});
        request_json["patterns"][format!("ds.0.hosts.{index}")] =
            json!(format!("Synthetic {}", char::from(b'A' + index as u8)));
    }
    let request: CopyBlueprintRequest = serde_json::from_value(request_json).expect("request");
    let preview = service
        .insert_workcopy_blueprint(
            &draft.local_id,
            &request,
            Some(gateway.reader()),
            None,
            false,
        )
        .await
        .expect("preview");
    service
        .insert_workcopy_blueprint(
            &draft.local_id,
            &request,
            Some(gateway.reader()),
            Some(&preview.fingerprint),
            false,
        )
        .await
        .expect("insert");
    if host_count == 2 {
        // Conversion must not turn a dynamic mask into a literal field or carry
        // server-bound evidence across to another portable draft.
        let converted = service
            .convert_dependency_free_dashboard(&draft.local_id)
            .expect("convert dynamic mask");
        let portable = serde_json::to_value(&converted).expect("portable JSON");
        let roles = portable["project"]["roles"].as_object().expect("roles");
        let role = roles
            .keys()
            .find(|role| role.starts_with("blueprint_pattern_"))
            .expect("fresh target role");
        let fields = portable["project"]["root"]["pages"][0]["widgets"][1]["fields"]
            .as_array()
            .expect("portable graph fields");
        for (name, value) in [
            ("ds.0.hosts.0", "Synthetic A"),
            ("ds.0.hosts.1", "Synthetic B"),
            ("ds.0.items.0", "Synthetic *"),
        ] {
            let field = fields
                .iter()
                .find(|field| field["name"] == name)
                .expect("mask field");
            assert_eq!(field["value"]["kind"], "dynamic_pattern");
            assert_eq!(field["value"]["value"], value);
            assert_eq!(field["value"]["role"], *role);
        }
        let raw = serde_json::to_string(&portable).expect("portable serialized");
        assert!(!raw.contains("selected_hosts"));
        assert!(!raw.contains("fingerprint"));
        assert!(!raw.contains(&preview.fingerprint));
        let storage = zdashstitch_application::offline_dashboards::OfflineDashboardStore::new(
            root.path().to_path_buf(),
        );
        let saved = storage
            .save_imported(converted)
            .expect("save portable dashboard");
        let reopened = zdashstitch_application::offline_dashboards::OfflineDashboardStore::new(
            root.path().to_path_buf(),
        )
        .get(&saved.local_id)
        .expect("reopen storage")
        .expect("saved dashboard");
        assert_eq!(saved.bundle, reopened.bundle);
        let package = storage
            .export_package(&saved.local_id)
            .expect("export")
            .expect("package");
        let unpacked =
            zdashstitch_core::formats::read_typed_package_bytes(&package).expect("reopen package");
        assert_eq!(saved.bundle, unpacked);
        assert!(
            service
                .verify_portable_lld_for_plan(gateway.reader(), &saved.local_id, saved.revision)
                .await
                .is_err()
        );
        let target_review: zdashstitch_application::portable_pattern_review::PortablePatternReviewRequest = serde_json::from_value(json!({
        "revision": saved.revision, "page_index":0, "widget_index":1, "field_index":3,
        "targets":[{"slot_id":"first", "host":{"hostid":"101","host":"first","name":"Synthetic A"}}, {"slot_id":"second", "host":{"hostid":"102","host":"second","name":"Synthetic B"}}]
    })).expect("new target choices");
        let fresh = service
            .preview_saved_portable_pattern(gateway.reader(), &saved.local_id, &target_review)
            .await
            .expect("fresh target preview");
        assert!(fresh.visible_matches.iter().any(|item| !item.selected));
        // Merely viewing matches does not carry the source Workcopy confirmation
        // or authorize a plan for this new portable draft.
        assert!(
            service
                .verify_portable_lld_for_plan(gateway.reader(), &saved.local_id, saved.revision)
                .await
                .is_err()
        );
        let create_session = LocalSession::new();
        let request = zdashstitch_application::PortableCreateRequest {
            local_id: saved.local_id.clone(),
            connection_id: CONNECTION.into(),
            revision: saved.revision,
            target_name: "Synthetic portable target".into(),
            create_another: false,
            session: create_session.current(),
        };
        let result = zdashstitch_application::plan_portable_dashboard_with_gateway(
            &service,
            &journal,
            &create_session,
            &gateway,
            &request,
        )
        .await;
        assert!(
            matches!(result, Err(zdashstitch_application::CreatePlanError::Workcopy(error))
        if error.code() == "portable_pattern_review_invalid")
        );
        assert_eq!(state.lock().expect("state").sends, 0);
    }
    let session = LocalSession::new();
    let faults: &[u8] = if visible_count >= 5_000 {
        &[1, 2, 3, 4, 5, 6, 7, 8]
    } else if visible_count == 501 {
        &[1, 2, 9]
    } else {
        &[1, 2]
    };
    for &fault in faults {
        state.lock().expect("state").fault = 0;
        let local = service
            .workcopy_blueprint_state(&draft.local_id)
            .expect("state");
        let publication = local.publication.expect("publication");
        let plan = plan_workcopy_blueprint(
            &service,
            &journal,
            &session,
            &gateway,
            &ReplaceHostPlanRequest {
                local_id: draft.local_id.clone(),
                connection_id: CONNECTION.into(),
                revision: local.revision,
                base_fingerprint: publication.base_fingerprint,
                local_fingerprint: publication.local_fingerprint,
                kept_digest: None,
                session: session.current(),
            },
        )
        .await
        .expect("verified plan");
        let plan_id = plan.preview().plan_id;
        let confirmed = plan.confirm(&plan_id).expect("confirm");
        {
            let mut state = state.lock().expect("state");
            state.fault = fault;
            state.read_outside_batch = false;
        }
        let stage = session.begin_write(confirmed.session()).expect("stage");
        let report =
            publish_replace_host_plan(&service, &gateway, &journal, confirmed, &stage).await;
        drop(stage);
        assert_eq!(report.states.last(), Some(&JournalState::FailedBeforeSend));
        assert_eq!(state.lock().expect("state").sends, 0);
        assert_eq!(journal.entry(&plan_id).expect("journal").sends, 0);
    }
    server.abort();
}

#[tokio::test]
#[ignore = "requires an authorized private 8.0.0 dynamic pattern fixture via a loopback tunnel"]
async fn lab_z80_blueprint_dynamic_pattern() {
    dynamic_pattern_lab(2, None).await;
}

#[tokio::test]
#[ignore = "requires an authorized private 8.0.0 three-host dynamic pattern fixture"]
async fn lab_z80_blueprint_dynamic_pattern_three_hosts() {
    dynamic_pattern_lab(3, None).await;
}

#[tokio::test]
#[ignore = "requires an authorized private 8.0.0 four-host dynamic pattern fixture"]
async fn lab_z80_blueprint_dynamic_pattern_four_hosts() {
    dynamic_pattern_lab(4, None).await;
}

#[tokio::test]
#[ignore = "requires the authorized private 8.0.0 laboratory with exactly 5,000 visible hosts"]
async fn lab_z80_blueprint_dynamic_pattern_at_exact_inventory_limit() {
    assert_eq!(
        required("ZDASHSTITCH_LAB_MASK_5000_ACK"),
        "isolated-5000-host-fixture-8.0.0"
    );
    dynamic_pattern_lab(2, Some(5_000)).await;
}

async fn dynamic_pattern_lab(host_count: usize, exact_visible_hosts: Option<usize>) {
    use std::time::Instant;

    let fixture: Value = serde_json::from_slice(
        &fs::read(required("ZDASHSTITCH_LAB_MASK_FIXTURE")).expect("fixture"),
    )
    .expect("JSON");
    let url = reqwest::Url::parse(&required("ZDASHSTITCH_LAB_API_URL")).expect("URL");
    assert!(url.host_str().is_some_and(|host| {
        host.parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
    }));
    let gateway = ZabbixClient::new(ZabbixEndpoint::parse(url.as_str()).expect("endpoint"))
        .expect("client")
        .authenticate(Authentication::UsernamePassword {
            username: required("ZDASHSTITCH_LAB_USERNAME"),
            password: SecretString::from(required("ZDASHSTITCH_LAB_PASSWORD")),
        })
        .await
        .expect("auth")
        .enable_writes();
    assert_eq!(gateway.capabilities().version.to_string(), "8.0.0");
    let reader = gateway.reader();
    let inventory_count = async || {
        let inventory = reader
            .clone_svggraph_host_matches("*")
            .await
            .expect("complete inventory");
        assert!(!inventory.truncated);
        inventory.objects.len()
    };
    if let Some(exact) = exact_visible_hosts {
        assert_eq!(inventory_count().await, exact);
    } else if let Some(minimum) = fixture["min_visible_hosts"].as_u64() {
        assert!(inventory_count().await as u64 >= minimum);
    }
    let item_pattern = fixture["item_pattern"].as_str().unwrap_or("ZDS pattern *");
    let id = fixture["dashboardid"].as_str().expect("dashboard");
    assert!(
        fixture["name"]
            .as_str()
            .expect("name")
            .starts_with("ZDashstitch")
    );
    let before = reader
        .dashboard_snapshot(CONNECTION, id)
        .await
        .expect("read")
        .expect("dashboard");
    assert_eq!(before.raw_api_document()["name"], fixture["name"]);
    let root = tempfile::tempdir().expect("storage");
    let service = WorkcopyService::new(root.path().to_path_buf());
    let journal = PublishJournal::new(root.path().to_path_buf());
    let draft = service
        .import(
            reader,
            CONNECTION,
            &ImportRequest {
                dashboardid: id.into(),
                scope: ImportScope::Dashboard,
                name: None,
            },
        )
        .await
        .expect("import");
    let mut blueprint_json = json!({
        "format":"zdashstitch.widget-blueprint/v1", "blueprint_id":"91c0d2e4-6a1b-4f3c-8e5d-7b9a0c1d2e3f", "name":"Dynamic graph", "version":1,
        "adapter":"8.0", "widget_type":"svggraph", "default_size":{"width":24,"height":6},
        "parameters":{"roles":[{"param":"first","cardinality":"one"},{"param":"second","cardinality":"one"}],"metrics":[{"param":"metric"}]},
        "fields":[
            {"name":"ds.0.dataset_type","field_type":0,"value":{"kind":"integer","value":1}},
            {"name":"ds.0.hosts.0","field_type":1,"value":{"kind":"host","role":"$first","selection":"one"}},
            {"name":"ds.0.hosts.1","field_type":1,"value":{"kind":"host","role":"$second","selection":"one"}},
            {"name":"ds.0.items.0","field_type":1,"value":{"kind":"metric","metric":"$metric","role":"$first","selection":"one"}},
            {"name":"ds.0.color","field_type":1,"value":{"kind":"string","value":"A1B2C3"}}
        ]
    });
    if host_count >= 3 {
        blueprint_json["parameters"]["roles"]
            .as_array_mut()
            .expect("roles")
            .push(json!({"param":"third","cardinality":"one"}));
        blueprint_json["fields"].as_array_mut().expect("fields").push(json!({"name":"ds.0.hosts.2","field_type":1,"value":{"kind":"host","role":"$third","selection":"one"}}));
    }
    if host_count == 4 {
        blueprint_json["parameters"]["roles"]
            .as_array_mut()
            .expect("roles")
            .push(json!({"param":"fourth","cardinality":"one"}));
        blueprint_json["fields"].as_array_mut().expect("fields").push(json!({"name":"ds.0.hosts.3","field_type":1,"value":{"kind":"host","role":"$fourth","selection":"one"}}));
    }
    let blueprint = ReusableDocument::parse_yaml(
        &serde_json::to_vec(&blueprint_json).expect("blueprint bytes"),
    )
    .expect("blueprint");
    let asset = ReusableLibrary::new(root.path().to_path_buf())
        .create(blueprint)
        .expect("save");
    let revision = service
        .workcopy_blueprint_state(&draft.local_id)
        .expect("state")
        .revision;
    let mut request_json = json!({"expected_revision":revision,"blueprint_id":asset.asset.id(),"blueprint_revision":asset.revision,"page_id":fixture["pageid"],
        "roles":{"first":{"host":fixture["hosts"][0]["hostid"],"slots":{}},"second":{"host":fixture["hosts"][1]["hostid"],"slots":{}}},
        "metrics":{"metric":null},"patterns":{"ds.0.hosts.0":fixture["hosts"][0]["name"],"ds.0.hosts.1":fixture["hosts"][1]["name"],"ds.0.items.0":item_pattern},"x":0,"y":4});
    if host_count >= 3 {
        request_json["roles"]["third"] = json!({"host":fixture["hosts"][2]["hostid"],"slots":{}});
        request_json["patterns"]["ds.0.hosts.2"] = fixture["hosts"][2]["name"].clone();
    }
    if host_count == 4 {
        request_json["roles"]["fourth"] = json!({"host":fixture["hosts"][3]["hostid"],"slots":{}});
        request_json["patterns"]["ds.0.hosts.3"] = fixture["hosts"][3]["name"].clone();
    }
    let request: CopyBlueprintRequest =
        serde_json::from_value(request_json.clone()).expect("request");
    let start = Instant::now();
    let preview = service
        .insert_workcopy_blueprint(&draft.local_id, &request, Some(reader), None, false)
        .await
        .expect("preview");
    let preview_elapsed = start.elapsed();
    let matches = serde_json::to_value(&preview.pattern_matches).expect("matches");
    let matches = matches.as_array().expect("matches array");
    assert!(matches.iter().any(
        |item| item["itemid"] == fixture["items"][host_count]["itemid"]
            && item["selected"] == false
    ));
    assert!(
        service
            .insert_workcopy_blueprint(
                &draft.local_id,
                &request,
                Some(reader),
                Some(&preview.fingerprint),
                false
            )
            .await
            .is_err()
    );
    request_json["acknowledge_outside"] = json!(true);
    let acknowledged: CopyBlueprintRequest =
        serde_json::from_value(request_json).expect("acknowledgement");
    service
        .insert_workcopy_blueprint(
            &draft.local_id,
            &acknowledged,
            Some(reader),
            Some(&preview.fingerprint),
            false,
        )
        .await
        .expect("insert");
    let state = service
        .workcopy_blueprint_state(&draft.local_id)
        .expect("state");
    let publish = state.publication.expect("supported");
    let session = LocalSession::new();
    let start = Instant::now();
    let plan = plan_workcopy_blueprint(
        &service,
        &journal,
        &session,
        &gateway,
        &ReplaceHostPlanRequest {
            local_id: draft.local_id.clone(),
            connection_id: CONNECTION.into(),
            revision: state.revision,
            base_fingerprint: publish.base_fingerprint,
            local_fingerprint: publish.local_fingerprint,
            kept_digest: None,
            session: session.current(),
        },
    )
    .await
    .expect("verified plan");
    let plan_elapsed = start.elapsed();
    let plan_id = plan.preview().plan_id;
    let confirmed = plan.confirm(&plan_id).expect("confirm");
    let stage = session.begin_write(confirmed.session()).expect("stage");
    let start = Instant::now();
    let report = publish_replace_host_plan(&service, &gateway, &journal, confirmed, &stage).await;
    let publish_elapsed = start.elapsed();
    assert_eq!(
        report.states.last(),
        Some(&JournalState::Verified),
        "publish failed: {:?}",
        report.invalidated
    );
    assert_eq!(journal.entry(&plan_id).expect("journal").sends, 1);
    let after = reader
        .dashboard_snapshot(CONNECTION, id)
        .await
        .expect("read")
        .expect("dashboard");
    let mut raw = after.raw_api_document().clone();
    let page = raw["pages"]
        .as_array_mut()
        .expect("pages")
        .iter_mut()
        .find(|page| page["dashboard_pageid"] == fixture["pageid"])
        .expect("target page");
    let widgets = page["widgets"].as_array_mut().expect("widgets");
    let position = widgets
        .iter()
        .position(|widget| widget["name"] == "Dynamic graph")
        .expect("new widget");
    let added = widgets.remove(position);
    assert!(zdashstitch_zabbix::is_zabbix_id(
        added["widgetid"].as_str().expect("new ID")
    ));
    let fields = added["fields"].as_array().expect("new fields");
    assert_eq!(
        fields
            .iter()
            .find(|field| field["name"] == "ds.0.items.0")
            .expect("item mask")["value"],
        item_pattern
    );
    for index in 0..host_count {
        let name = format!("ds.0.hosts.{index}");
        assert_eq!(
            fields
                .iter()
                .find(|field| field["name"] == name)
                .expect("host mask")["value"],
            fixture["hosts"][index]["name"]
        );
    }
    assert!(fields.iter().all(|field| {
        !field["name"]
            .as_str()
            .unwrap_or_default()
            .contains("itemids")
    }));
    assert_eq!(
        &raw,
        before.raw_api_document(),
        "original pages and access unchanged"
    );
    if let Some(exact) = exact_visible_hosts {
        assert_eq!(inventory_count().await, exact);
        println!(
            "Visible hosts: {exact}; preview: {preview_elapsed:?}; verified plan: {plan_elapsed:?}; publish and read-back: {publish_elapsed:?}; journal sends: 1"
        );
    }
    gateway.logout().await.expect("lab logout");
}
