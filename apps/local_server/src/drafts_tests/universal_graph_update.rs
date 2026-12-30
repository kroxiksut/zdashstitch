// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use std::collections::BTreeSet;

const HOSTS: [&str; 4] = ["40001", "40002", "40003", "40004"];
const ITEMS: [&str; 8] = [
    "30001", "30002", "30003", "30004", "30005", "30006", "30007", "30008",
];
const SLOTS: [&str; 4] = ["first", "second", "third", "fourth"];
const TEMPLATE_ID: &str = "61001";
const TEMPLATE_UUID: &str = "278710a5f0594c69b81b81b545b09dd7";
const PARENT_IDS: [&str; 2] = ["31001", "31002"];
const METRIC_UUIDS: [&str; 2] = [
    "731b38cde86347acbca4d4aed86cc228",
    "5a71214fa9c640cc858d1339af93c0a3",
];
const KEYS: [&str; 2] = ["arboretum.ram.used", "orbit.bytes.resident"];
const PAGE: &str = "Capacity";
const GRAPH: &str = "Memory by host";
const CARD: &str = "Retained measurement";

#[derive(Clone, Copy)]
struct Row {
    item: usize,
    color: &'static str,
}

const A: Row = Row {
    item: 0,
    color: "A04050",
};
const B: Row = Row {
    item: 2,
    color: "4080B0",
};
const C: Row = Row {
    item: 4,
    color: "1D8A50",
};
const D: Row = Row {
    item: 7,
    color: "AA50B2",
};
const CHANGES: [(&str, &[Row]); 6] = [
    ("add third row", &[A, B, C]),
    ("add fourth row", &[A, B, C, D]),
    ("reorder rows", &[D, C, A, B]),
    ("replace metric only", &[D, C, Row { item: 1, ..A }, B]),
    ("replace host only", &[D, C, Row { item: 3, ..A }, B]),
    ("replace host and metric", &[D, C, Row { item: 6, ..A }, B]),
];

fn template() -> String {
    let items = METRIC_UUIDS
        .iter()
        .zip(KEYS)
        .enumerate()
        .map(|(index, (uuid, key))| {
            json!({"uuid":uuid,"key":key,"name":format!("Fixture memory {}", index + 1),
            "type":"TRAP","value_type":"UNSIGNED","units":"B"})
        })
        .collect::<Vec<_>>();
    json!({"zabbix_export":{"version":"8.0","templates":[
        {"uuid":TEMPLATE_UUID,"template":"Arboretum inventory","items":items}
    ]}})
    .to_string()
}

pub(in super::super) fn inventory(method: &str, params: &Value, flags: &Value) -> Value {
    let matches = |field: &str, id: &str| {
        params[field]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|entry| entry == id))
    };
    if method == "host.get" {
        return json!(HOSTS.iter().filter(|id| matches("hostids", id)).map(|id| {
            json!({"hostid":id,"host":format!("test-{id}"),"name":format!("Test {id}"),"status":"0"})
        }).collect::<Vec<_>>());
    }
    if method == "template.get" {
        if !matches("templateids", TEMPLATE_ID) {
            return json!([]);
        }
        let uuid = if flags["universal_update_template_changed"] == true {
            METRIC_UUIDS[0]
        } else {
            TEMPLATE_UUID
        };
        return json!([{"templateid":TEMPLATE_ID,"uuid":uuid}]);
    }

    let mut items = Vec::new();
    for (index, item) in ITEMS.into_iter().enumerate() {
        let host = HOSTS[index / 2];
        let metric = index % 2;
        if matches("itemids", item)
            || matches("hostids", host)
                && (params["filter"].is_null() || params["filter"]["key_"] == KEYS[metric])
        {
            items.push(
                json!({"itemid":item,"hostid":host,"templateid":PARENT_IDS[metric],
                "uuid":"","name":format!("Fixture memory {}", metric + 1),"key_":KEYS[metric],
                "units":"B","value_type":"3","status":"0","state":"0","flags":"0",
                "hosts":[{"hostid":host,"name":format!("Test {host}")}]}),
            );
        }
    }
    for (index, parent) in PARENT_IDS.into_iter().enumerate() {
        if matches("itemids", parent) {
            items.push(
                json!({"itemid":parent,"hostid":TEMPLATE_ID,"templateid":"0",
                "uuid":METRIC_UUIDS[index]}),
            );
        }
    }
    if params["countOutput"] == true {
        json!(items.len().to_string())
    } else {
        json!(items)
    }
}

pub(in super::super) fn apply_update(dashboard: &mut Value, params: &Value) -> Value {
    assert_eq!(params["dashboardid"], dashboard["dashboardid"]);
    let fields = &params["pages"][0]["widgets"][0]["fields"];
    comparable(
        params,
        &json!({"dashboardid":dashboard["dashboardid"],
        "pages":expected_update_pages(dashboard, fields)}),
    );
    dashboard["pages"][0]["widgets"][0]["fields"] = fields.clone();
    json!({"dashboardids":[dashboard["dashboardid"]]})
}

fn graph_fields(items: [&str; 8], rows: &[Row]) -> Value {
    let mut fields = vec![json!({"type":"0","name":"ds.0.dataset_type","value":"0"})];
    for (index, row) in rows.iter().enumerate() {
        fields.push(
            json!({"type":"4","name":format!("ds.0.itemids.{index}"),"value":items[row.item]}),
        );
        fields.push(json!({"type":"1","name":format!("ds.0.color.{index}"),"value":row.color}));
    }
    json!(fields)
}

fn initial_pages(items: [&str; 8]) -> Value {
    json!([{"name":PAGE,"display_period":"0","widgets":[
        {"type":"svggraph","name":GRAPH,"x":"3","y":"2","width":"24","height":"7","view_mode":"0",
            "fields":graph_fields(items, &[A, B])},
        {"type":"item","name":CARD,"x":"30","y":"2","width":"12","height":"4","view_mode":"0",
            "fields":[{"type":"4","name":"itemid.0","value":items[1]}]}
    ]}])
}

fn expected_update_pages(dashboard: &Value, fields: &Value) -> Value {
    let page = &dashboard["pages"][0];
    json!([{"dashboard_pageid":page["dashboard_pageid"],"widgets":[
        {"widgetid":page["widgets"][0]["widgetid"],"fields":fields},
        {"widgetid":page["widgets"][1]["widgetid"]}
    ]}])
}

struct Draft {
    profile: String,
    id: String,
    revision: u64,
    page: String,
    graph_id: String,
    card: Value,
    catalog_version: Value,
    metrics: [Value; 2],
}

impl Draft {
    fn root(&self) -> String {
        format!("/api/drafts/{}", self.id)
    }

    fn page_path(&self) -> String {
        format!(
            "/api/library/offline-dashboards/{}/pages/{}",
            self.id, self.page
        )
    }

    fn choice(metrics: &[Value; 2], item: usize) -> Value {
        let mut choice = metrics[item % 2].clone();
        choice["hosts"] = json!({"role":"nodes","selection":"slot","slot_id":SLOTS[item / 2]});
        choice
    }

    fn graph(metrics: &[Value; 2], rows: &[Row]) -> Value {
        let choices = rows
            .iter()
            .map(|row| {
                let mut choice = Self::choice(metrics, row.item);
                choice["color"] = json!(format!("#{}", row.color));
                choice
            })
            .collect::<Vec<_>>();
        json!({"kind":"graph","title":GRAPH,"metrics":choices,
            "layout":{"mode":"fixed","x":3,"y":2,"w":24,"h":7}})
    }

    async fn create(app: &App, profile: String, export: &str) -> Self {
        let catalogs = import_catalogs(app, &[("graph.json", export)]).await;
        let catalog = &catalogs[0];
        let detail = request(
            app,
            "GET",
            &format!(
                "/api/library/catalogs/{}/{}",
                string(&catalog["catalog_id"]),
                catalog["version"]
            ),
            None,
            StatusCode::OK,
        )
        .await;
        assert_eq!(detail["metrics"].as_array().map(Vec::len), Some(2));
        let exported: Value =
            serde_json::from_str(export).unwrap_or_else(|_| panic!("template export"));
        let metrics = std::array::from_fn(|index| {
            let uuid = &exported["zabbix_export"]["templates"][0]["items"][index]["uuid"];
            let metric = detail["metrics"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|metric| &metric["uuid"] == uuid)
                .unwrap_or_else(|| panic!("imported metric"));
            assert_eq!(metric["units"], "B");
            json!({"catalog_id":catalog["catalog_id"],"metric_id":metric["id"]})
        });
        let catalog_version =
            json!({"catalog_id":catalog["catalog_id"],"version":catalog["version"]});
        let [graph, mut card] = [
            Self::graph(&metrics, &[A, B]),
            json!({
                "kind":"item_value","title":CARD,"expansion":"single",
                "layout":{"mode":"fixed","x":30,"y":2,"w":12,"h":4},
                "metric":metrics[1],"hosts":Self::choice(&metrics, 1)["hosts"]
            }),
        ];
        let page = request(
            app,
            "POST",
            "/api/library/offline-pages",
            Some(json!({
                "name":PAGE,"evaluation_profile":"8.0","catalogs":[catalog_version],
                "roles":{"nodes":{"cardinality":"many","slots":SLOTS}},"widgets":[graph,card]
            })),
            StatusCode::CREATED,
        )
        .await;
        let dashboard = request(
            app,
            "POST",
            "/api/library/offline-dashboards",
            Some(json!({
                "name":"Host and metric changes","page_ids":[page["local_id"]]
            })),
            StatusCode::CREATED,
        )
        .await;
        let page = &dashboard["bundle"]["project"]["root"]["pages"][0];
        card["widget_id"] = page["widgets"][1]["id"].clone();
        Self {
            profile,
            id: string(&dashboard["local_id"]).to_owned(),
            revision: dashboard["revision"]
                .as_u64()
                .unwrap_or_else(|| panic!("draft revision")),
            page: string(&page["id"]).to_owned(),
            graph_id: string(&page["widgets"][0]["id"]).to_owned(),
            card,
            catalog_version,
            metrics,
        }
    }

    async fn enable_writes(&self, app: &App) {
        request(
            app,
            "POST",
            &format!("/api/connections/{}/enable-writes", self.profile),
            Some(json!({"confirmed":true})),
            StatusCode::OK,
        )
        .await;
    }

    async fn edit(&mut self, app: &App, rows: &[Row], stale_revision: bool) {
        let path = self.page_path();
        let prior = request(app, "GET", &path, None, StatusCode::OK).await;
        let lease = request(
            app,
            "POST",
            &format!("{path}/edit-session"),
            Some(json!({"take_over":false})),
            StatusCode::OK,
        )
        .await;
        let token = string(&lease["token"]);
        let mut graph = Self::graph(&self.metrics, rows);
        graph["widget_id"] = json!(self.graph_id);
        let input = json!({"expected_revision":self.revision,"page":{
            "name":PAGE,"catalogs":[self.catalog_version],"roles":prior["bundle"]["project"]["roles"],
            "widgets":[graph,self.card]
        }});
        if stale_revision {
            let mut stale = input.clone();
            stale["expected_revision"] = json!(self.revision - 1);
            let (status, error) = app.editor_call(&path, token, stale).await;
            assert_eq!(status, StatusCode::CONFLICT, "{}", error["code"]);
        }
        let (status, saved) = app.editor_call(&path, token, input).await;
        assert_eq!(status, StatusCode::OK, "{}", saved["code"]);
        let (status, _) = app
            .editor_call(&format!("{path}/edit-session/release"), token, json!({}))
            .await;
        assert_eq!(status, StatusCode::OK);
        let reopened = request(app, "GET", &path, None, StatusCode::OK).await;
        assert_eq!(reopened["bundle"], saved["bundle"]);
        assert_eq!(
            reopened["bundle"]["project"]["root"]["widgets"][1],
            prior["bundle"]["project"]["root"]["widgets"][1]
        );
        let sources = &reopened["composition"]["instances"][0]["sources"];
        assert_eq!(sources.as_array().map(Vec::len), Some(rows.len()));
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(
                sources[index]["metric_id"],
                self.metrics[row.item % 2]["metric_id"]
            );
            assert_eq!(sources[index]["slot_id"], SLOTS[row.item / 2]);
        }
        self.revision += 1;
        assert_eq!(reopened["revision"], self.revision);
    }

    async fn bind(&self, app: &App, hosts: [&str; 4], items: [&str; 8], rows: &[Row]) {
        for (widget, field, item) in rows
            .iter()
            .enumerate()
            .map(|(field, row)| (0, field, row.item))
            .chain([(1, 0, 1)])
        {
            let query = json!({"revision":self.revision,"page_index":0,"widget_index":widget,
                "field_index":field,"hostid":hosts[item / 2]});
            let review = request(
                app,
                "POST",
                &format!("{}/portable-lld-review", self.root()),
                Some(query.clone()),
                StatusCode::OK,
            )
            .await;
            assert_eq!(review["candidates"].as_array().map(Vec::len), Some(1));
            assert_eq!(review["candidates"][0]["itemid"], items[item]);
            request(
                app,
                "POST",
                &format!("{}/portable-lld-confirm", self.root()),
                Some(json!({
                    "review":query,"itemid":items[item],"fingerprint":review["fingerprint"]
                })),
                StatusCode::OK,
            )
            .await;
        }
    }

    async fn plan_update(&self, app: &App, deployment: &Value) -> Value {
        let plan = request(
            app,
            "POST",
            &format!("{}/portable-publication/update-plan", self.root()),
            Some(
                json!({"connection_id":self.profile,"revision":self.revision,
            "intent":{"kind":"update_created","deployment_id":deployment["deployment_id"]}}),
            ),
            StatusCode::OK,
        )
        .await;
        assert_eq!(plan["plan"]["action"], "update_created");
        assert_eq!(
            plan["plan"]["dashboardid"],
            deployment["dashboard"]["dashboardid"]
        );
        assert_eq!(plan["plan"]["write_requests"], 1);
        assert_eq!(plan["plan"]["removes_content"], false);
        assert_eq!(plan["plan"]["repeats_append"], false);
        assert!(
            plan["plan"]["changes"]
                .as_array()
                .is_some_and(|changes| !changes.is_empty()
                    && changes.iter().all(|change| change["kind"] == "field"
                        && change["page"] == PAGE
                        && change["widget"] == GRAPH))
        );
        plan
    }

    async fn deployment(&self, app: &App) -> Value {
        let links = request(
            app,
            "GET",
            &format!("{}/deployments", self.root()),
            None,
            StatusCode::OK,
        )
        .await;
        assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
        assert_eq!(links["deployments"][0]["source_revision"], self.revision);
        links["deployments"][0].clone()
    }
}

async fn publish(
    app: &App,
    draft: &Draft,
    plan: &Value,
    name: Option<&str>,
) -> (StatusCode, Value) {
    let mut input = confirm(plan);
    if let Some(name) = name {
        input["name"] = json!(name);
    }
    app.call(
        "POST",
        &format!("{}/publication/confirm", draft.root()),
        Some(input),
    )
    .await
}

async fn observe(app: &App, wire: Option<&Wire>, id: &str) -> Value {
    if let Some(wire) = wire {
        wire.audit(id).await
    } else {
        app.script
            .lock()
            .unwrap_or_else(|_| panic!("fixture lock"))
            .list["created"]
            .clone()
    }
}

fn write_count(app: &App, wire: Option<&Wire>, name: &str) -> usize {
    let calls = wire.map_or_else(
        || app.methods(),
        |wire| {
            wire.calls
                .lock()
                .unwrap_or_else(|_| panic!("call history"))
                .clone()
        },
    );
    calls.iter().filter(|method| *method == name).count()
}

fn fixture_flag(app: &App, name: &str, value: Value) {
    app.script
        .lock()
        .unwrap_or_else(|_| panic!("fixture lock"))
        .list[name] = value;
}

async fn run(
    app: &mut App,
    draft: &mut Draft,
    wire: Option<&Wire>,
    title: &str,
    owner: &str,
    hosts: [&str; 4],
    items: [&str; 8],
) {
    draft.bind(app, hosts, items, &[A, B]).await;
    draft.enable_writes(app).await;
    let plan = request(app, "POST", &format!("{}/portable-publication/plan", draft.root()),
        Some(json!({"connection_id":draft.profile,"revision":draft.revision,"name":title,"create_another":false})),
        StatusCode::OK).await;
    assert_eq!(write_count(app, wire, "dashboard.create"), 0);
    let (status, created) = publish(app, draft, &plan, Some(title)).await;
    assert_eq!(status, StatusCode::OK, "{}", created["code"]);
    assert_eq!(created["state"], "verified", "{}", created["code"]);
    let mut deployment = draft.deployment(app).await;
    let dashboard_id = string(&deployment["dashboard"]["dashboardid"]).to_owned();
    let initial = observe(app, wire, &dashboard_id).await;
    assert_eq!(initial["name"], title);
    assert_eq!(initial["userid"], owner);
    assert_eq!(initial["private"], "1");
    assert_eq!(initial["users"], json!([]));
    assert_eq!(initial["userGroups"], json!([]));
    copied_graph_rows::compare_pair_pages(&initial["pages"], &initial_pages(items));

    for (step, (operation, rows)) in CHANGES.into_iter().enumerate() {
        draft.edit(app, rows, step == 0).await;
        draft.bind(app, hosts, items, rows).await;
        if step == 0 {
            let plan = draft.plan_update(app, &deployment).await;
            if let Some(wire) = wire {
                wire.stale.store(true, SeqCst);
            } else {
                fixture_flag(
                    app,
                    "copied_pair_readback_patch",
                    json!(["/pages/0/widgets/1/name", "Concurrent sibling rename"]),
                );
            }
            let (status, blocked) = publish(app, draft, &plan, None).await;
            assert_eq!(status, StatusCode::OK, "{}", blocked["code"]);
            assert_eq!(blocked["state"], "conflict");
            assert_eq!(blocked["sent"], false);
            assert_eq!(write_count(app, wire, "dashboard.update"), 0);
            if let Some(wire) = wire {
                wire.stale.store(false, SeqCst);
            } else {
                fixture_flag(app, "copied_pair_readback_patch", Value::Null);
                let plan = draft.plan_update(app, &deployment).await;
                fixture_flag(app, "universal_update_template_changed", json!(true));
                let (status, blocked) = publish(app, draft, &plan, None).await;
                assert_eq!(status, StatusCode::CONFLICT, "{}", blocked["code"]);
                assert_eq!(blocked["code"], "portable_lld_review_changed");
                assert_eq!(write_count(app, wire, "dashboard.update"), 0);
                fixture_flag(app, "universal_update_template_changed", Value::Null);
            }
        }
        let fields = graph_fields(items, rows);
        if let Some(wire) = wire {
            *wire
                .update_pages
                .lock()
                .unwrap_or_else(|_| panic!("expected update lock")) =
                Some(expected_update_pages(&initial, &fields));
        }
        let plan = draft.plan_update(app, &deployment).await;
        assert_eq!(write_count(app, wire, "dashboard.update"), step);
        let (status, result) = publish(app, draft, &plan, None).await;
        assert_eq!(status, StatusCode::OK, "{operation}: {}", result["code"]);
        assert_eq!(
            result["state"], "verified",
            "{operation}: {}",
            result["code"]
        );
        assert!(result["record_error"].is_null());
        assert_eq!(write_count(app, wire, "dashboard.update"), step + 1);
        if let Some(wire) = wire {
            assert_eq!(wire.updates.swap(0, SeqCst), 1);
        }
        let mut expected = initial.clone();
        expected["pages"][0]["widgets"][0]["fields"] = fields;
        let observed = observe(app, wire, &dashboard_id).await;
        assert_eq!(
            zdashstitch_zabbix::canonical_document(&observed),
            zdashstitch_zabbix::canonical_document(&expected),
            "{operation}"
        );
        let next = draft.deployment(app).await;
        assert_eq!(next["deployment_id"], deployment["deployment_id"]);
        assert_eq!(next["dashboard"]["dashboardid"], dashboard_id);
        assert_eq!(next["dashboard"]["pages"], deployment["dashboard"]["pages"]);
        deployment = next;
        if step == 2
            && let Some(wire) = wire
        {
            app.reopen().await;
            connect(app, &draft.profile).await;
            draft.enable_writes(app).await;
            assert_eq!(draft.deployment(app).await, deployment);
            assert_eq!(wire.creates.load(SeqCst), 1);
        }
    }
    assert_eq!(write_count(app, wire, "dashboard.create"), 1);
}

#[tokio::test]
async fn universal_graph_linked_update_http() {
    let mut script = default_script();
    script.list = json!({"exact_8_0":true,"memory_fixture":true,"verified_create":true,
        "copied_graph_pair":true,"universal_graph_update":true});
    let mut app = App::start(script).await;
    let profile = app.connect().await;
    let mut draft = Draft::create(&app, profile, &template()).await;
    run(
        &mut app,
        &mut draft,
        None,
        "Independent linked graph",
        "3",
        HOSTS,
        ITEMS,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires dedicated 8.0.0 Admin, a two-metric template export and four synthetic hosts"]
async fn lab_z80_universal_graph_linked_update_http() {
    assert_eq!(env("ZDS_E2E_ACK"), "private-update-universal-graph");
    let upstream = reqwest::Url::parse(&env("ZDS_E2E_URL")).unwrap_or_else(|_| panic!("lab URL"));
    assert_eq!(upstream.host_str(), Some("127.0.0.1"));
    assert_eq!(upstream.path(), "/zabbix/api_jsonrpc.php");
    assert_eq!(upstream.scheme(), "http");
    assert!(upstream.username().is_empty() && upstream.password().is_none());
    assert!(upstream.query().is_none() && upstream.fragment().is_none());
    let title = env("ZDS_E2E_TITLE");
    assert!(title.starts_with("ZDashstitch Z80-E2E "));
    let host_list = env("ZDS_E2E_HOSTS");
    let item_list = env("ZDS_E2E_ITEMS");
    let hosts = parse_ids::<4>(&host_list);
    let items = parse_ids::<8>(&item_list);
    let wire = Arc::new(Wire {
        upstream,
        title: title.clone(),
        datasets: Vec::new(),
        appearance: None,
        copied_pair_pages: Some(initial_pages(items)),
        calls: StdMutex::new(Vec::new()),
        client: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(12))
            .build()
            .unwrap_or_else(|_| panic!("lab client")),
        source: StdMutex::new(None),
        update_pages: StdMutex::new(None),
        creates: AtomicUsize::new(0),
        updates: AtomicUsize::new(0),
        stale: AtomicBool::new(false),
        lost: AtomicBool::new(false),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|_| panic!("proxy listener"));
    let address = format!(
        "http://{}/zabbix",
        listener
            .local_addr()
            .unwrap_or_else(|_| panic!("proxy port"))
    );
    let proxy = Router::new()
        .route("/zabbix/api_jsonrpc.php", post(forward))
        .with_state(wire.clone());
    let task = tokio::spawn(async move { axum::serve(listener, proxy).await });
    let mut app = App::start(default_script()).await;
    let profile = request(
        &app,
        "POST",
        "/api/connections",
        Some(json!({"name":"Universal graph lab",
        "address":address,"auth":{"method":"password","username":env("ZDS_E2E_USER")},
        "trust":{"kind":"system"}})),
        StatusCode::CREATED,
    )
    .await;
    let profile = string(&profile["local_id"]).to_owned();
    connect(&app, &profile).await;
    let mut draft = Draft::create(&app, profile, &env("ZDS_E2E_TEMPLATE_A")).await;
    run(
        &mut app,
        &mut draft,
        Some(&wire),
        &title,
        &env("ZDS_E2E_OWNER"),
        hosts,
        items,
    )
    .await;
    println!(
        "U-05: one private Create, six verified Updates, full independent read-back and zero writes for conflict"
    );
    task.abort();
}

fn parse_ids<const N: usize>(list: &str) -> [&str; N] {
    let ids: [_; N] = list
        .split(',')
        .collect::<Vec<_>>()
        .try_into()
        .unwrap_or_else(|_| panic!("lab ID count"));
    assert!(ids.iter().all(|id| zdashstitch_zabbix::is_zabbix_id(id)));
    assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), N);
    ids
}
