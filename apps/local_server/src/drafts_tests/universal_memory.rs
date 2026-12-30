// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

const SLOTS: [&str; 3] = ["first", "second", "third"];
const COLORS: [&str; 3] = ["A04050", "4080B0", "1D8A50"];
const HOSTS: [&str; 3] = ["40001", "40002", "40003"];
const ITEMS: [&str; 3] = ["30001", "30002", "30003"];
const TEMPLATE_IDS: [&str; 2] = ["61001", "62001"];
const PARENT_IDS: [&str; 2] = ["31001", "32001"];
const TEMPLATE_UUIDS: [&str; 2] = [
    "278710a5f0594c69b81b81b545b09dd7",
    "aa2764a019ab470cb304cc377a7f173e",
];
const METRIC_UUIDS: [&str; 2] = [
    "731b38cde86347acbca4d4aed86cc228",
    "5a71214fa9c640cc858d1339af93c0a3",
];
const METRIC_KEYS: [&str; 2] = ["inventory.bytes[allocated]", "counter.pool.busy"];
const METRIC_NAMES: [&str; 2] = ["Allocated bytes", "Bytes occupied in pool"];
const TEMPLATE_NAMES: [&str; 2] = ["Juniper Simulation", "Quartz Inventory"];
const GRAPH_TITLE: &str = "Memory allocation";
const PAGE_TITLE: &str = "Capacity";

fn template(index: usize) -> Value {
    json!({"zabbix_export":{"version":"8.0","templates":[{
        "uuid":TEMPLATE_UUIDS[index],"template":TEMPLATE_NAMES[index],
        "items":[{"uuid":METRIC_UUIDS[index],"key":METRIC_KEYS[index],"name":METRIC_NAMES[index],
            "type":"TRAP","value_type":"UNSIGNED","units":"B"}]
    }]}})
}

pub(in super::super) fn inventory(method: &str, params: &Value, flags: &Value) -> Value {
    let matches = |field: &str, value: &str| {
        params[field]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|id| id == value))
    };
    if method == "template.get" {
        return json!(
            TEMPLATE_IDS
                .iter()
                .enumerate()
                .filter(|(_, id)| matches("templateids", id))
                .map(|(index, id)| {
                    let uuid = if index == 1 && flags["universal_template_changed"] == true {
                        TEMPLATE_UUIDS[0]
                    } else {
                        TEMPLATE_UUIDS[index]
                    };
                    json!({"templateid":id,"uuid":uuid})
                })
                .collect::<Vec<_>>()
        );
    }
    let mut items = Vec::new();
    for (index, (host, item)) in HOSTS.into_iter().zip(ITEMS).enumerate() {
        let catalog = usize::from(index == 2);
        let filter = &params["filter"];
        if matches("itemids", item)
            || matches("hostids", host)
                && (filter.is_null() || filter["key_"] == METRIC_KEYS[catalog])
        {
            items.push(
                json!({"itemid":item,"hostid":host,"templateid":PARENT_IDS[catalog],
                "uuid":"","name":METRIC_NAMES[catalog],"key_":METRIC_KEYS[catalog],"units":"B",
                "value_type":"3","status":"0","state":"0","flags":"0"}),
            );
        }
    }
    for (index, parent) in PARENT_IDS.into_iter().enumerate() {
        if matches("itemids", parent) {
            items.push(
                json!({"itemid":parent,"hostid":TEMPLATE_IDS[index],"templateid":"0",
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

async fn make_draft(app: &App, source: [&str; 2]) -> Value {
    let catalogs = import_catalogs(app, &[("a.json", source[0]), ("b.json", source[1])]).await;
    let exported: Vec<Value> = source
        .iter()
        .map(|payload| serde_json::from_str(payload).unwrap_or_else(|_| panic!("template JSON")))
        .collect();
    let mut choices = Vec::new();
    for summary in &catalogs {
        let catalog = string(&summary["catalog_id"]);
        let version = &summary["version"];
        let details = request(
            app,
            "GET",
            &format!("/api/library/catalogs/{catalog}/{version}"),
            None,
            StatusCode::OK,
        )
        .await;
        let metric = &details["metrics"][0];
        assert_eq!(details["metrics"].as_array().map(Vec::len), Some(1));
        let index = exported
            .iter()
            .position(|export| {
                export["zabbix_export"]["templates"][0]["items"][0]["uuid"] == metric["uuid"]
            })
            .unwrap_or_else(|| panic!("catalog metric identity"));
        assert_eq!(metric["units"], "B");
        choices.push((index, catalog, version, metric["id"].clone()));
    }
    choices.sort_by_key(|(index, ..)| *index);
    assert_eq!(
        choices.iter().map(|(index, ..)| *index).collect::<Vec<_>>(),
        [0, 1]
    );
    let metrics: Vec<_> = SLOTS
        .iter()
        .zip(COLORS)
        .enumerate()
        .map(|(index, (slot, color))| {
            let (_, catalog, _, metric) = &choices[usize::from(index == 2)];
            json!({"catalog_id":catalog,"metric_id":metric,"color":format!("#{color}"),
            "hosts":{"role":"nodes","selection":"slot","slot_id":slot}})
        })
        .collect();
    let selected: Vec<_> = choices
        .iter()
        .map(|(_, catalog, version, _)| json!({"catalog_id":catalog,"version":version}))
        .collect();
    let page = request(app, "POST", "/api/library/offline-pages", Some(json!({
        "name":PAGE_TITLE,"evaluation_profile":"8.0","catalogs":selected,
        "roles":{"nodes":{"cardinality":"many","slots":SLOTS}},
        "widgets":[{"kind":"graph","title":GRAPH_TITLE,"layout":{"mode":"fixed","x":3,"y":2,"w":24,"h":7},
            "metrics":metrics}]
    })), StatusCode::CREATED).await;
    let resolved = &page["composition"]["instances"][0]["sources"];
    assert_eq!(resolved.as_array().map(Vec::len), Some(3));
    for (index, expected) in metrics.iter().enumerate() {
        assert_eq!(resolved[index]["catalog_id"], expected["catalog_id"]);
        assert_eq!(resolved[index]["metric_id"], expected["metric_id"]);
        assert_eq!(resolved[index]["slot_id"], SLOTS[index]);
    }
    request(
        app,
        "POST",
        "/api/library/offline-dashboards",
        Some(json!({
            "name":"Independent catalog draft","page_ids":[page["local_id"]]
        })),
        StatusCode::CREATED,
    )
    .await
}

fn expected_pages(items: [&str; 3]) -> Value {
    let mut fields = vec![json!({"type":"0","name":"ds.0.dataset_type","value":"0"})];
    for (index, (item, color)) in items.into_iter().zip(COLORS).enumerate() {
        fields.push(json!({"type":"4","name":format!("ds.0.itemids.{index}"),"value":item}));
        fields.push(json!({"type":"1","name":format!("ds.0.color.{index}"),"value":color}));
    }
    json!([{"name":PAGE_TITLE,"display_period":"0","widgets":[{"type":"svggraph","name":GRAPH_TITLE,
        "x":"3","y":"2","width":"24","height":"7","view_mode":"0","fields":fields}]}])
}

struct Scenario<'a> {
    app: &'a App,
    draft: Value,
    connection: String,
    title: String,
}

impl Scenario<'_> {
    fn root(&self) -> String {
        format!("/api/drafts/{}", string(&self.draft["local_id"]))
    }

    fn plan_input(&self) -> Value {
        json!({"connection_id":self.connection,"revision":self.draft["revision"],
            "name":self.title,"create_another":false})
    }

    async fn review(&self, index: usize, host: &str) -> (Value, Value) {
        let query = json!({"revision":self.draft["revision"],"page_index":0,
            "widget_index":0,"field_index":index,"hostid":host});
        let review = request(
            self.app,
            "POST",
            &format!("{}/portable-lld-review", self.root()),
            Some(query.clone()),
            StatusCode::OK,
        )
        .await;
        (query, review)
    }

    async fn confirm_row(&self, index: usize, host: &str, item: &str) {
        let (query, review) = self.review(index, host).await;
        assert_eq!(review["candidates"].as_array().map(Vec::len), Some(1));
        assert_eq!(review["candidates"][0]["itemid"], item);
        request(
            self.app,
            "POST",
            &format!("{}/portable-lld-confirm", self.root()),
            Some(json!({"review":query,"itemid":item,"fingerprint":review["fingerprint"]})),
            StatusCode::OK,
        )
        .await;
    }

    async fn enable_writes(&self) {
        request(
            self.app,
            "POST",
            &format!("/api/connections/{}/enable-writes", self.connection),
            Some(json!({"confirmed":true})),
            StatusCode::OK,
        )
        .await;
    }

    async fn plan(&self) -> Value {
        let plan = request(
            self.app,
            "POST",
            &format!("{}/portable-publication/plan", self.root()),
            Some(self.plan_input()),
            StatusCode::OK,
        )
        .await;
        assert_eq!(plan["plan"]["api_method"], "dashboard.create");
        assert_eq!(plan["plan"]["write_requests"], 1);
        assert_eq!(plan["plan"]["private"], true);
        assert_eq!(plan["plan"]["page_count"], 1);
        assert_eq!(plan["plan"]["widget_count"], 1);
        assert_eq!(
            plan["plan"]["contracts"],
            json!(["create_portable_graph_8_0_0"])
        );
        plan
    }

    async fn publish(&self, plan: &Value) -> Value {
        let mut confirmation = confirm(plan);
        confirmation["name"] = json!(self.title);
        request(
            self.app,
            "POST",
            &format!("{}/publication/confirm", self.root()),
            Some(confirmation),
            StatusCode::OK,
        )
        .await
    }
}

async fn recover(app: &App, result: &Value) {
    let tracked = format!(
        "/api/publication/journal/{}",
        string(&result["operation_id"])
    );
    let before = request(app, "GET", &tracked, None, StatusCode::OK).await;
    assert_eq!(before["sends"], 1);
    assert_eq!(before["state"], "unknown_outcome");
    let recovered = request(
        app,
        "POST",
        &format!("{tracked}/reconcile"),
        Some(json!({})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(recovered["state"], "reconciled_verified", "{recovered}");
    assert_eq!(recovered["entry"]["sends"], 1);
    assert!(recovered["record_error"].is_null());
}

async fn assert_link(app: &App, root: &str, draft: &Value, dashboard: &Value) {
    let links = request(
        app,
        "GET",
        &format!("{root}/deployments"),
        None,
        StatusCode::OK,
    )
    .await;
    let link = &links["deployments"][0];
    assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
    assert_eq!(link["source_revision"], draft["revision"]);
    let deployed = &link["dashboard"];
    assert_eq!(deployed["dashboardid"], dashboard["dashboardid"]);
    assert_eq!(
        deployed["pages"][0]["dashboard_pageid"],
        dashboard["pages"][0]["dashboard_pageid"]
    );
    assert_eq!(
        deployed["pages"][0]["widgets"][0]["widgetid"],
        dashboard["pages"][0]["widgets"][0]["widgetid"]
    );
}

async fn assert_duplicate_blocked(scenario: &Scenario<'_>) {
    let (status, blocked) = scenario
        .app
        .call(
            "POST",
            &format!("{}/portable-publication/plan", scenario.root()),
            Some(scenario.plan_input()),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
    assert_eq!(blocked["code"], "portable_already_deployed");
}

fn assert_dashboard(dashboard: &Value, title: &str, owner: &str, items: [&str; 3]) {
    assert_eq!(dashboard["name"], title);
    assert_eq!(dashboard["userid"], owner);
    assert_eq!(dashboard["private"], "1");
    assert_eq!(dashboard["users"], json!([]));
    assert_eq!(dashboard["userGroups"], json!([]));
    assert_eq!(dashboard["display_period"], "30");
    assert_eq!(dashboard["auto_start"], "1");
    copied_graph_rows::compare_pair_pages(&dashboard["pages"], &expected_pages(items));
    for id in [
        &dashboard["dashboardid"],
        &dashboard["pages"][0]["dashboard_pageid"],
        &dashboard["pages"][0]["widgets"][0]["widgetid"],
    ] {
        assert!(zdashstitch_zabbix::is_zabbix_id(string(id)));
    }
}

#[tokio::test]
async fn z80_universal_memory_create_http() {
    for lost_response in [false, true] {
        let mut app = App::start(Script {
            list: json!({"exact_8_0":true,"memory_fixture":true,
            "universal_memory":true,"verified_create":true}),
            ..default_script()
        })
        .await;
        let draft = make_draft(&app, [&template(0).to_string(), &template(1).to_string()]).await;
        assert!(app.methods().is_empty());
        let connection = app.connect().await;
        let scenario = Scenario {
            app: &app,
            draft,
            connection,
            title: "Memory for independent hosts".into(),
        };
        scenario.enable_writes().await;
        // A catalog can only bind to the matching item, even if the other catalog
        // also provides an active unsigned item of the same units on its node.
        let (_, wrong) = scenario.review(2, HOSTS[0]).await;
        assert_eq!(wrong["candidates"], json!([]));
        for (index, (host, item)) in HOSTS.into_iter().zip(ITEMS).enumerate() {
            scenario.confirm_row(index, host, item).await;
        }
        let plan = scenario.plan().await;
        let switch = |field: &str, state| {
            app.script
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .list[field] = json!(state);
        };
        switch("universal_template_changed", true);
        assert_eq!(scenario.publish(&plan).await["state"], "failed_before_send");
        switch("universal_template_changed", false);
        assert_reads_only(&app.methods());
        let plan = scenario.plan().await;
        switch("memory_drop_create_response", lost_response);
        switch("memory_hide_readback", lost_response);
        let result = scenario.publish(&plan).await;
        assert_eq!(
            result["state"],
            if lost_response {
                "unknown_outcome"
            } else {
                "verified"
            },
            "{result}"
        );
        assert!(result["record_error"].is_null());
        let dashboard = app
            .script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list["created"]
            .clone();
        assert_dashboard(&dashboard, &scenario.title, "3", ITEMS);
        let Scenario {
            draft,
            connection,
            title,
            ..
        } = scenario;
        if lost_response {
            app.reopen().await;
            {
                let mut script = app
                    .script
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                script.list["memory_hide_readback"] = json!(false);
                script.list["memory_show_created"] = json!(true);
            }
            request(
                &app,
                "POST",
                &format!("/api/connections/{connection}/connect"),
                Some(json!({"secret": TOKEN})),
                StatusCode::OK,
            )
            .await;
            recover(&app, &result).await;
        }
        let scenario = Scenario {
            app: &app,
            draft,
            connection,
            title,
        };
        scenario.enable_writes().await;
        assert_link(&app, &scenario.root(), &scenario.draft, &dashboard).await;
        assert_duplicate_blocked(&scenario).await;
        assert_eq!(
            app.methods()
                .iter()
                .filter(|method| *method == "dashboard.create")
                .count(),
            1
        );
        assert!(
            !app.methods()
                .iter()
                .any(|method| method == "dashboard.update")
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires dedicated 8.0.0 Admin, two template exports and three synthetic hosts"]
async fn lab_z80_universal_memory_create_http() {
    assert_eq!(env("ZDS_E2E_ACK"), "private-create-universal-memory");
    let upstream = reqwest::Url::parse(&env("ZDS_E2E_URL")).unwrap_or_else(|_| panic!("lab URL"));
    assert_eq!(upstream.host_str(), Some("127.0.0.1"));
    assert_eq!(upstream.path(), "/zabbix/api_jsonrpc.php");
    assert_eq!(upstream.scheme(), "http");
    assert!(upstream.username().is_empty() && upstream.password().is_none());
    assert!(upstream.query().is_none() && upstream.fragment().is_none());
    let title = env("ZDS_E2E_TITLE");
    assert!(title.starts_with("ZDashstitch Z80-E2E "));
    let (host_list, item_list) = (env("ZDS_E2E_HOSTS"), env("ZDS_E2E_ITEMS"));
    let ids = |list: &str| {
        assert_eq!(
            list.split(',')
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            3
        );
        assert!(list.split(',').all(zdashstitch_zabbix::is_zabbix_id));
    };
    ids(&host_list);
    ids(&item_list);
    let [ha, hb, hc] = host_list
        .split(',')
        .collect::<Vec<_>>()
        .try_into()
        .unwrap_or_else(|_| panic!("three hosts"));
    let [ia, ib, ic] = item_list
        .split(',')
        .collect::<Vec<_>>()
        .try_into()
        .unwrap_or_else(|_| panic!("three items"));
    let (hosts, items) = ([ha, hb, hc], [ia, ib, ic]);
    for (suffix, lost_response) in [("verified", false), ("recovered", true)] {
        let title = format!("{title} {suffix}");
        let wire = Arc::new(Wire {
            upstream: upstream.clone(),
            title: title.clone(),
            datasets: Vec::new(),
            appearance: None,
            copied_pair_pages: Some(expected_pages(items)),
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
            lost: AtomicBool::new(lost_response),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|_| panic!("observer bind"));
        let address = format!(
            "http://{}/zabbix",
            listener
                .local_addr()
                .unwrap_or_else(|_| panic!("observer port"))
        );
        let proxy = Router::new()
            .route("/zabbix/api_jsonrpc.php", post(forward))
            .with_state(wire.clone());
        let proxy_task = tokio::spawn(async move { axum::serve(listener, proxy).await });
        let mut app = App::start(default_script()).await;
        let draft = make_draft(
            &app,
            [&env("ZDS_E2E_TEMPLATE_A"), &env("ZDS_E2E_TEMPLATE_B")],
        )
        .await;
        let profile = request(&app, "POST", "/api/connections", Some(json!({"name":"Universal memory lab",
            "address":address,"auth":{"method":"password","username":env("ZDS_E2E_USER")},"trust":{"kind":"system"}})),
            StatusCode::CREATED).await;
        let connection = string(&profile["local_id"]).to_owned();
        connect(&app, &connection).await;
        let scenario = Scenario {
            app: &app,
            draft,
            connection,
            title: title.clone(),
        };
        for (index, (host, item)) in hosts.into_iter().zip(items).enumerate() {
            scenario.confirm_row(index, host, item).await;
        }
        assert_eq!(wire.creates.load(SeqCst), 0);
        scenario.enable_writes().await;
        let plan = scenario.plan().await;
        assert_eq!(wire.creates.load(SeqCst), 0);
        let result = scenario.publish(&plan).await;
        assert_eq!(
            result["state"],
            if lost_response {
                "unknown_outcome"
            } else {
                "verified"
            },
            "{}",
            result["code"]
        );
        assert!(result["record_error"].is_null());
        assert_eq!(wire.creates.load(SeqCst), 1);
        let Scenario {
            draft, connection, ..
        } = scenario;
        if lost_response {
            app.reopen().await;
            wire.lost.store(false, SeqCst);
            connect(&app, &connection).await;
            recover(&app, &result).await;
        }
        let dashboard_id = wire
            .source
            .lock()
            .unwrap_or_else(|_| panic!("source lock"))
            .clone()
            .unwrap_or_else(|| panic!("created dashboard ID"));
        let dashboard = wire.audit(&dashboard_id).await;
        assert_dashboard(&dashboard, &title, &env("ZDS_E2E_OWNER"), items);
        let scenario = Scenario {
            app: &app,
            draft,
            connection,
            title,
        };
        scenario.enable_writes().await;
        assert_link(&app, &scenario.root(), &scenario.draft, &dashboard).await;
        assert_duplicate_blocked(&scenario).await;
        assert_eq!(wire.creates.load(SeqCst), 1);
        assert_eq!(wire.updates.load(SeqCst), 0);
        println!(
            "U-04 {suffix}: one private create, three rows from two templates, full independent read-back"
        );
        proxy_task.abort();
    }
}
