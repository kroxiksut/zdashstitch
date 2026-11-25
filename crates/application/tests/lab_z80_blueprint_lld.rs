// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use secrecy::SecretString;
use serde_json::{Value, json};
use std::{env, fs};
use zdashstitch_application::{
    JournalState, LocalSession, PublishJournal, ReplaceHostPlanRequest,
    catalog_library::{CatalogLibrary, inspect_template_file},
    plan_workcopy_blueprint, publish_replace_host_plan,
    reusable_library::{ReusableDocument, ReusableLibrary},
    workcopy::{
        BlueprintLldRequest, CopyBlueprintRequest, ImportRequest, ImportScope, WorkcopyService,
    },
};
use zdashstitch_core::formats::{MetricOrigin, MetricSelector};
use zdashstitch_zabbix::{Authentication, ZabbixClient, ZabbixEndpoint};

const CONNECTION: &str = "conn-0123456789abcdef0123456789abcdef";

fn required(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("missing {name}"))
}

#[tokio::test]
#[ignore = "requires an authorized isolated 8.0.0 LLD fixture via a loopback tunnel"]
async fn lab_z80_blueprint_two_lld_instances() {
    lld_lab(2).await;
}

#[tokio::test]
#[ignore = "requires an authorized isolated 8.0.0 three-instance LLD fixture"]
async fn lab_z80_blueprint_three_lld_instances() {
    lld_lab(3).await;
}

#[tokio::test]
#[ignore = "requires isolated 8.0.0 two-host two-prototype LLD fixture"]
async fn lab_z80_blueprint_mixed_lld_hosts_and_prototypes() {
    use axum::{
        Json, Router,
        extract::State,
        http::{HeaderMap, StatusCode, header},
        response::IntoResponse,
        routing::post,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicU8, AtomicUsize, Ordering},
    };
    #[derive(Clone)]
    struct Observer {
        endpoint: reqwest::Url,
        client: reqwest::Client,
        dashboard: String,
        item: String,
        prototype: String,
        fault: Arc<AtomicU8>,
        changed: Arc<AtomicUsize>,
        sends: Arc<AtomicUsize>,
    }
    async fn proxy(
        State(observer): State<Observer>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> axum::response::Response {
        let method = body["method"].as_str().unwrap_or_default();
        if method == "dashboard.update" {
            if body["params"]["dashboardid"] != observer.dashboard {
                return StatusCode::FORBIDDEN.into_response();
            }
            observer.sends.fetch_add(1, Ordering::SeqCst);
        } else if !zdashstitch_zabbix::read_only_allowlist().contains(&method) {
            return StatusCode::FORBIDDEN.into_response();
        }
        let mut request = observer.client.post(observer.endpoint.clone()).json(&body);
        if let Some(auth) = headers.get(header::AUTHORIZATION) {
            request = request.header(header::AUTHORIZATION, auth);
        }
        let Ok(response) = request.send().await else {
            return StatusCode::BAD_GATEWAY.into_response();
        };
        let Ok(mut result) = response.json::<Value>().await else {
            return StatusCode::BAD_GATEWAY.into_response();
        };
        let fault = observer.fault.load(Ordering::SeqCst);
        if let Some(rows) = result["result"].as_array_mut() {
            for row in rows {
                if method == "item.get"
                    && row["itemid"] == observer.item
                    && fault == 1
                    && row["discoveryData"].is_object()
                {
                    row["discoveryData"]["status"] = json!("1");
                    observer.changed.fetch_add(1, Ordering::SeqCst);
                }
                if method == "item.get"
                    && row["itemid"] == observer.item
                    && fault == 2
                    && row["discoveryData"].is_object()
                {
                    row["discoveryData"]["parent_itemid"] = json!("999999999");
                    observer.changed.fetch_add(1, Ordering::SeqCst);
                }
                if method == "itemprototype.get"
                    && row["itemid"] == observer.prototype
                    && fault == 3
                    && row["key_"].is_string()
                {
                    row["key_"] = json!("changed.prototype[{#NAME}]");
                    observer.changed.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
        Json(result).into_response()
    }
    let fixture: Value = serde_json::from_slice(
        &fs::read(required("ZDASHSTITCH_LAB_LLD_FIXTURE")).expect("fixture"),
    )
    .expect("JSON");
    let rows = fixture["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 3);
    let url = reqwest::Url::parse(&required("ZDASHSTITCH_LAB_API_URL")).expect("URL");
    assert!(url.host_str().is_some_and(|host| {
        host.parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
    }));
    let observer = Observer {
        endpoint: url,
        client: reqwest::Client::new(),
        dashboard: fixture["dashboardid"].as_str().expect("id").into(),
        item: rows[2]["item"]["itemid"].as_str().expect("item").into(),
        prototype: rows[2]["prototype"]["itemid"]
            .as_str()
            .expect("prototype")
            .into(),
        fault: Arc::new(AtomicU8::new(0)),
        changed: Arc::new(AtomicUsize::new(0)),
        sends: Arc::new(AtomicUsize::new(0)),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listener");
    let address = listener.local_addr().expect("address");
    let server = tokio::spawn(
        axum::serve(
            listener,
            Router::new()
                .route("/api_jsonrpc.php", post(proxy))
                .with_state(observer.clone()),
        )
        .into_future(),
    );
    let gateway = ZabbixClient::new(
        ZabbixEndpoint::parse(&format!("http://{address}/api_jsonrpc.php")).expect("endpoint"),
    )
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
    let mut export: Value = serde_json::from_str(include_str!(
        "../../../fixtures/zabbix/8.0/template-export-synthetic.json"
    ))
    .expect("template");
    let template = &mut export["zabbix_export"]["templates"][0];
    template
        .as_object_mut()
        .expect("template")
        .remove("templates");
    template
        .as_object_mut()
        .expect("template")
        .remove("discovery_rules");
    template["items"] = json!([
        {"name":"Synthetic prototype A","key":rows[0]["prototype"]["key_"],"value_type":"UNSIGNED"},
        {"name":"Synthetic prototype B","key":rows[2]["prototype"]["key_"],"value_type":"UNSIGNED"}
    ]);
    let mut templates = inspect_template_file(
        "fixture.json",
        &serde_json::to_vec(&export).expect("export"),
    )
    .expect("format")
    .expect("import");
    let catalog = &mut templates[0].catalog;
    catalog.source.template_uuid = rows[0]["template_uuid"].as_str().map(str::to_owned);
    for (metric, source) in catalog.metrics.iter_mut().map(|metric| {
        let source = [0,2].into_iter().map(|i| &rows[i]).find(|row| matches!(&metric.selector, MetricSelector::Key(key) if row["prototype"]["key_"] == key.as_str())).expect("prototype catalog key");
        (metric,source)
    }) {
        metric.origin=MetricOrigin::LldPrototype;
        metric.uuid=source["prototype_uuid"].as_str().map(str::to_owned);
        metric.units=source["item"]["units"].as_str().expect("units").into();
    }
    let catalog_id = catalog.catalog_id.clone();
    let metric_ids: Vec<_> = rows.iter().map(|row| catalog.metrics.iter().find(|metric| matches!(&metric.selector, MetricSelector::Key(key) if row["prototype"]["key_"] == key.as_str())).expect("metric").id.clone()).collect();
    CatalogLibrary::new(root.path().to_path_buf())
        .save(templates)
        .expect("catalog");
    let mut fields = vec![
        json!({"name":"ds.0.dataset_type","field_type":0,"value":{"kind":"integer","value":0}}),
    ];
    let mut roles = serde_json::Map::new();
    let mut choices = serde_json::Map::new();
    let mut role_specs = Vec::new();
    let mut metric_specs = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let role = format!("host_{index}");
        let metric = format!("metric_{index}");
        roles.insert(role.clone(), json!({"host":row["hostid"],"slots":{}}));
        choices.insert(metric.clone(),json!({"catalog_id":catalog_id,"version":1,"metric_id":metric_ids[index],"itemid":row["item"]["itemid"]}));
        role_specs.push(json!({"param":role,"cardinality":"one"}));
        metric_specs.push(
            json!({"param":metric,"value_type":"numeric_unsigned","units":row["item"]["units"]}),
        );
        fields.push(json!({"name":format!("ds.0.itemids.{index}"),"field_type":4,"value":{"kind":"metric","metric":format!("${metric}"),"role":format!("${role}"),"selection":"one"}}));
        fields.push(json!({"name":format!("ds.0.color.{index}"),"field_type":1,"value":{"kind":"string","value":"A1B2C3"}}));
    }
    let blueprint=ReusableDocument::parse_yaml(&serde_json::to_vec(&json!({"format":"zdashstitch.widget-blueprint/v1","blueprint_id":"91c0d2e4-6a1b-4f3c-8e5d-7b9a0c1d2e3f","name":"Mixed LLD","version":1,"adapter":"8.0","widget_type":"svggraph","default_size":{"width":24,"height":6},"parameters":{"roles":role_specs,"metrics":metric_specs},"fields":fields})).expect("bytes")).expect("blueprint");
    let asset = ReusableLibrary::new(root.path().to_path_buf())
        .create(blueprint)
        .expect("save");
    let revision = service
        .workcopy_blueprint_state(&draft.local_id)
        .expect("state")
        .revision;
    for (index, row) in rows.iter().enumerate() {
        let request: BlueprintLldRequest=serde_json::from_value(json!({"revision":revision,"hostid":row["hostid"],"catalog_id":catalog_id,"version":1,"metric_id":metric_ids[index]})).expect("review");
        let candidates = serde_json::to_value(
            service
                .review_blueprint_lld(&draft.local_id, reader, &request)
                .await
                .expect("candidates"),
        )
        .expect("JSON");
        assert!(
            candidates
                .as_array()
                .expect("candidates")
                .iter()
                .any(|candidate| candidate["itemid"] == row["item"]["itemid"])
        );
    }
    let request: CopyBlueprintRequest=serde_json::from_value(json!({"expected_revision":revision,"blueprint_id":asset.asset.id(),"blueprint_revision":asset.revision,"page_id":fixture["pageid"],"roles":roles,"metrics":choices,"x":0,"y":4})).expect("request");
    let preview = service
        .insert_workcopy_blueprint(&draft.local_id, &request, Some(reader), None, false)
        .await
        .expect("preview");
    assert!(preview.unresolved.is_empty());
    service
        .insert_workcopy_blueprint(
            &draft.local_id,
            &request,
            Some(reader),
            Some(&preview.fingerprint),
            false,
        )
        .await
        .expect("insert");
    let state = service
        .workcopy_blueprint_state(&draft.local_id)
        .expect("state");
    let publication = state.publication.expect("supported");
    let session = LocalSession::new();
    for fault in 1..=3 {
        observer.fault.store(0, Ordering::SeqCst);
        let state = service
            .workcopy_blueprint_state(&draft.local_id)
            .expect("state");
        let publication = state.publication.expect("supported");
        let plan = plan_workcopy_blueprint(
            &service,
            &journal,
            &session,
            &gateway,
            &ReplaceHostPlanRequest {
                local_id: draft.local_id.clone(),
                connection_id: CONNECTION.into(),
                revision: state.revision,
                base_fingerprint: publication.base_fingerprint,
                local_fingerprint: publication.local_fingerprint,
                kept_digest: None,
                session: session.current(),
            },
        )
        .await
        .expect("plan");
        let plan_id = plan.preview().plan_id;
        let confirmed = plan.confirm(&plan_id).expect("confirm");
        observer.changed.store(0, Ordering::SeqCst);
        observer.fault.store(fault, Ordering::SeqCst);
        let stage = session.begin_write(confirmed.session()).expect("stage");
        let report =
            publish_replace_host_plan(&service, &gateway, &journal, confirmed, &stage).await;
        drop(stage);
        assert_eq!(
            report.states.last(),
            Some(&JournalState::FailedBeforeSend),
            "fault {fault}"
        );
        assert!(
            observer.changed.load(Ordering::SeqCst) > 0,
            "fault {fault} must reach the selected instance"
        );
        assert_eq!(observer.sends.load(Ordering::SeqCst), 0);
        assert_eq!(journal.entry(&plan_id).expect("journal").sends, 0);
    }
    observer.fault.store(0, Ordering::SeqCst);
    let plan = plan_workcopy_blueprint(
        &service,
        &journal,
        &session,
        &gateway,
        &ReplaceHostPlanRequest {
            local_id: draft.local_id.clone(),
            connection_id: CONNECTION.into(),
            revision: state.revision,
            base_fingerprint: publication.base_fingerprint,
            local_fingerprint: publication.local_fingerprint,
            kept_digest: None,
            session: session.current(),
        },
    )
    .await
    .expect("plan");
    let plan_id = plan.preview().plan_id;
    let confirmed = plan.confirm(&plan_id).expect("confirm");
    let stage = session.begin_write(confirmed.session()).expect("stage");
    let report = publish_replace_host_plan(&service, &gateway, &journal, confirmed, &stage).await;
    assert_eq!(
        report.states.last(),
        Some(&JournalState::Verified),
        "{:?}",
        report.invalidated
    );
    assert_eq!(journal.entry(&plan_id).expect("journal").sends, 1);
    assert_eq!(observer.sends.load(Ordering::SeqCst), 1);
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
        .find(|p| p["dashboard_pageid"] == fixture["pageid"])
        .expect("page");
    let widgets = page["widgets"].as_array_mut().expect("widgets");
    let index = widgets
        .iter()
        .position(|w| w["name"] == "Mixed LLD")
        .expect("new widget");
    let added = widgets.remove(index);
    let new_id = added["widgetid"].as_str().expect("new ID");
    assert!(zdashstitch_zabbix::is_zabbix_id(new_id));
    assert!(
        !before.raw_api_document()["pages"]
            .as_array()
            .expect("pages")
            .iter()
            .flat_map(|p| p["widgets"].as_array().expect("widgets"))
            .any(|w| w["widgetid"] == new_id)
    );
    for (index, row) in rows.iter().enumerate() {
        let key = format!("ds.0.itemids.{index}");
        assert_eq!(
            added["fields"]
                .as_array()
                .expect("fields")
                .iter()
                .find(|f| f["name"] == key)
                .expect("item")["value"],
            row["item"]["itemid"]
        );
    }
    assert_eq!(
        &raw,
        before.raw_api_document(),
        "original panel and permissions must remain unchanged"
    );
    server.abort();
}

async fn lld_lab(rows: usize) {
    let fixture: Value = serde_json::from_slice(
        &fs::read(required("ZDASHSTITCH_LAB_LLD_FIXTURE")).expect("fixture"),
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
    let mut export: Value = serde_json::from_str(include_str!(
        "../../../fixtures/zabbix/8.0/template-export-synthetic.json"
    ))
    .expect("template");
    let template = &mut export["zabbix_export"]["templates"][0];
    template
        .as_object_mut()
        .expect("template")
        .remove("templates");
    template
        .as_object_mut()
        .expect("template")
        .remove("discovery_rules");
    template["items"] =
        json!([{"name":"Synthetic prototype","key":"synthetic.key","value_type":"UNSIGNED"}]);
    let mut templates = inspect_template_file(
        "fixture.json",
        &serde_json::to_vec(&export).expect("export"),
    )
    .expect("format")
    .expect("import");
    let catalog = &mut templates[0].catalog;
    catalog.source.template_uuid = fixture["template_uuid"].as_str().map(str::to_owned);
    catalog.metrics[0].origin = MetricOrigin::LldPrototype;
    catalog.metrics[0].selector =
        MetricSelector::Key(fixture["prototype"]["key_"].as_str().expect("key").into());
    catalog.metrics[0].uuid = fixture["prototype_uuid"].as_str().map(str::to_owned);
    catalog.metrics[0].units = fixture["items"][0]["units"].as_str().expect("units").into();
    let catalog_id = catalog.catalog_id.clone();
    let metric_id = catalog.metrics[0].id.clone();
    CatalogLibrary::new(root.path().to_path_buf())
        .save(templates)
        .expect("catalog");
    let mut fields = vec![
        json!({"name":"ds.0.dataset_type","field_type":0,"value":{"kind":"integer","value":0}}),
    ];
    let mut metrics = serde_json::Map::new();
    let mut parameters = Vec::new();
    for row in 0..rows {
        let param = format!("metric_{row}");
        parameters.push(json!({"param":param,"value_type":"numeric_unsigned","units":fixture["items"][row]["units"]}));
        fields.push(json!({"name":format!("ds.0.itemids.{row}"),"field_type":4,"value":{"kind":"metric","metric":format!("${param}"),"role":"$host","selection":"one"}}));
        fields.push(json!({"name":format!("ds.0.color.{row}"),"field_type":1,"value":{"kind":"string","value":if row == 0 {"A1B2C3"} else {"C3B2A1"}}}));
        metrics.insert(param, json!({"catalog_id":catalog_id,"version":1,"metric_id":metric_id,"itemid":fixture["items"][row]["itemid"]}));
    }
    let blueprint = ReusableDocument::parse_yaml(&serde_json::to_vec(&json!({
        "format":"zdashstitch.widget-blueprint/v1", "blueprint_id":"91c0d2e4-6a1b-4f3c-8e5d-7b9a0c1d2e3f", "name":"LLD graph", "version":1,
        "adapter":"8.0", "widget_type":"svggraph", "default_size":{"width":24,"height":6},
        "parameters":{"roles":[{"param":"host","cardinality":"one"}],"metrics":parameters},"fields":fields
    })).expect("blueprint bytes")).expect("blueprint");
    let asset = ReusableLibrary::new(root.path().to_path_buf())
        .create(blueprint)
        .expect("save");
    let revision = service
        .workcopy_blueprint_state(&draft.local_id)
        .expect("state")
        .revision;
    let review: BlueprintLldRequest = serde_json::from_value(json!({"revision":revision,"hostid":fixture["hostid"],"catalog_id":catalog_id,"version":1,"metric_id":metric_id})).expect("review");
    let candidates = serde_json::to_value(
        service
            .review_blueprint_lld(&draft.local_id, reader, &review)
            .await
            .expect("candidates"),
    )
    .expect("candidates JSON");
    assert_eq!(candidates.as_array().expect("candidates").len(), rows);
    let request: CopyBlueprintRequest = serde_json::from_value(json!({"expected_revision":revision,"blueprint_id":asset.asset.id(),"blueprint_revision":asset.revision,"page_id":fixture["pageid"],
        "roles":{"host":{"host":fixture["hostid"],"slots":{}}},"metrics":metrics,"x":0,"y":4})).expect("request");
    let preview = service
        .insert_workcopy_blueprint(&draft.local_id, &request, Some(reader), None, false)
        .await
        .expect("preview");
    assert!(preview.unresolved.is_empty());
    service
        .insert_workcopy_blueprint(
            &draft.local_id,
            &request,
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
    let plan_id = plan.preview().plan_id;
    let confirmed = plan.confirm(&plan_id).expect("confirm");
    let stage = session.begin_write(confirmed.session()).expect("stage");
    let report = publish_replace_host_plan(&service, &gateway, &journal, confirmed, &stage).await;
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
        .position(|widget| widget["name"] == "LLD graph")
        .expect("new widget");
    let added = widgets.remove(position);
    let new_id = added["widgetid"].as_str().expect("new widget ID");
    assert!(zdashstitch_zabbix::is_zabbix_id(new_id));
    assert!(
        !before.raw_api_document()["pages"]
            .as_array()
            .expect("original pages")
            .iter()
            .flat_map(|page| page["widgets"].as_array().expect("original widgets"))
            .any(|widget| widget["widgetid"] == new_id)
    );
    for row in 0..rows {
        let name = format!("ds.0.itemids.{row}");
        let fields = added["fields"].as_array().expect("new fields");
        let field = fields
            .iter()
            .find(|field| field["name"] == name)
            .expect("item field");
        assert_eq!(field["value"], fixture["items"][row]["itemid"]);
    }
    assert_eq!(
        &raw,
        before.raw_api_document(),
        "complete original content and sharing must remain unchanged"
    );
}
