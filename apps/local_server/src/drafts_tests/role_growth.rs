// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use std::collections::BTreeMap;
use zdashstitch_application::offline_dashboards::OfflineDashboardStore;

const TEMPLATE: &str = r#"{"zabbix_export":{"version":"8.0","templates":[{"uuid":"02735609c8974bc7bc7c607d6339cb03","template":"Growth fixture","items":[{"uuid":"2fc5c02cd2d64ee4bee52cabb3f0dd75","name":"Rate","key":"synthetic.rate","value_type":"FLOAT"}]}]}}"#;

async fn draft(app: &App, template: &str, cards: bool, fixed_cards: bool) -> (Value, Vec<Value>) {
    let imported = inspect_template_file("role-growth.json", template.as_bytes())
        .unwrap_or_else(|| panic!("known format"))
        .unwrap_or_else(|_| panic!("valid template"));
    let catalog = &imported[0].catalog;
    let catalog_id = catalog.catalog_id.clone();
    let metric_id = catalog.metrics[0].id.clone();
    let saved = CatalogLibrary::new(app.storage.path().to_owned())
        .save(imported)
        .unwrap_or_else(|_| panic!("save fixture catalog"));
    let metric = json!({"catalog_id":catalog_id,"metric_id":metric_id});
    let all = json!({"role":"shared","selection":"all"});
    let mut pages = Vec::new();
    for (index, name) in ["Overview", "Details"].iter().enumerate() {
        let mut widgets = vec![json!({
            "kind":"graph","title":format!("{name} graph"),
            "layout":{"mode":"fixed","x":0,"y":0,"w":24,"h":6},
            "metrics":[{"catalog_id":catalog_id,"metric_id":metric_id,"hosts":all}]
        })];
        if index == 1 && cards {
            let layout = if fixed_cards {
                json!({"mode":"fixed","x":36,"y":0,"w":12,"h":5})
            } else {
                json!({"mode":"auto","w":12,"h":5})
            };
            widgets.push(
                json!({"kind":"item_value","title":"Cards","metric":metric,"hosts":all,
                "layout":layout,"expansion":"widget_per_host"}),
            );
            widgets.push(
                json!({"kind":"item_value","title":"Named slot","metric":metric,
                "layout":{"mode":"auto","w":12,"h":5},"expansion":"single",
                "hosts":{"role":"shared","selection":"slot","slot_id":"first"}}),
            );
        }
        pages.push(request(app, "POST", "/api/library/offline-pages", Some(json!({
            "name":name,"evaluation_profile":"8.0","catalogs":[{"catalog_id":catalog_id,"version":saved[0].version}],
            "roles":{"shared":{"cardinality":"many","slots":["first","second"]},
                     "reserved":{"cardinality":"one","slots":["node-1"]}},
            "widgets":widgets
        })), StatusCode::CREATED).await);
    }
    let page_ids = pages
        .iter()
        .map(|page| &page["local_id"])
        .collect::<Vec<_>>();
    let dashboard = request(
        app,
        "POST",
        "/api/library/offline-dashboards",
        Some(json!({
            "name":"Growth fixture","page_ids":page_ids
        })),
        StatusCode::CREATED,
    )
    .await;
    (dashboard, pages)
}

fn draft_path(dashboard: &Value) -> String {
    format!(
        "/api/library/offline-dashboards/{}",
        string(&dashboard["local_id"])
    )
}

fn page_path(dashboard: &Value) -> String {
    format!(
        "{}/pages/{}",
        draft_path(dashboard),
        string(&dashboard["bundle"]["project"]["root"]["pages"][0]["id"])
    )
}

async fn lease(app: &App, page: &str) -> Value {
    request(
        app,
        "POST",
        &format!("{page}/edit-session"),
        Some(json!({"take_over":true})),
        StatusCode::OK,
    )
    .await
}

fn growth(dashboard: &Value, separate: bool) -> Value {
    let operation = if separate {
        json!({"kind":"separate","widget_id":dashboard["bundle"]["project"]["root"]["pages"][0]["widgets"][0]["id"]})
    } else {
        json!({"kind":"shared"})
    };
    json!({"expected_revision":dashboard["revision"],"role_id":"shared","operation":operation})
}

#[tokio::test]
async fn offline_linked_period_growth_preserves_both_graphs_and_requires_exact_name()
-> Result<(), Box<dyn std::error::Error>> {
    let app = App::start(default_script()).await;
    let (dashboard, _) = draft(&app, TEMPLATE, false, false).await;
    let mut bundle = dashboard["bundle"].clone();
    let catalog = bundle["project"]["catalogs"][0]["id"]
        .as_str()
        .ok_or("catalog")?
        .to_owned();
    let entries = bundle["catalogs"][&catalog]["metrics"]
        .as_array_mut()
        .ok_or("catalog metrics")?;
    let ordinary = entries[0]["id"].clone();
    let mut discovered = entries[0].clone();
    discovered["id"] = json!("discovered");
    discovered["uuid"] = json!("a8519fbe00374b14a56e2a2a3e791ebc");
    discovered["origin"] = json!("lld_prototype");
    discovered["selector"]["value"] = json!("synthetic.rate[{#INSTANCE}]");
    entries.push(discovered);
    bundle["project"]["format"] = json!("zdashstitch.project/v4");
    bundle["project"]["roles"]["patterns"] = json!({"cardinality":"many"});
    let field = |name, kind, value| json!({"name":name,"field_type":kind,"registry_state":"known","value":value});
    let integer = |name, value| field(name, 0, json!({"kind":"integer","value":value}));
    let string = |name, value| field(name, 1, json!({"kind":"string","value":value}));
    let mask = |name, value| {
        field(
            name,
            1,
            json!({"kind":"dynamic_pattern","value":value,"role":"patterns"}),
        )
    };
    let widget = |id, name, kind, x, fields| {
        json!({"id":id,"name":name,"type":"zabbix",
        "widget_type":kind,"registry_state":"known","layout":{"mode":"fixed","x":x,"y":0,"w":24,"h":6},"fields":fields})
    };
    let pages = &mut bundle["project"]["root"]["pages"];
    pages[0]["widgets"] = json!([
        widget(
            "provider",
            "Period provider",
            "svggraph",
            0,
            vec![
                string("reference", "PERIO"),
                integer("ds.0.dataset_type", 0),
                field(
                    "ds.0.itemids.0",
                    4,
                    json!({"kind":"lld_instance","catalog":catalog,"metric":"discovered",
                "source_key":"synthetic.rate[a]","hosts":{"role":"shared","selection":"slot","slot_id":"first"}})
                ),
                string("ds.0.color.0", "2196F3"),
                field(
                    "ds.0.itemids.1",
                    4,
                    json!({"kind":"metric","catalog":catalog,"metric":ordinary,
                "hosts":{"role":"shared","selection":"slot","slot_id":"second"}})
                ),
                string("ds.0.color.1", "8BC34A")
            ]
        ),
        widget(
            "consumer",
            "Period consumer",
            "svggraph",
            24,
            vec![
                string("time_period._reference", "PERIO._timeperiod"),
                integer("ds.0.dataset_type", 1),
                mask("ds.0.hosts.0", "App One"),
                mask("ds.0.hosts.1", "App Two"),
                mask("ds.0.items.0", "Rate *"),
                string("ds.0.color", "FF465C"),
                mask("or.0.hosts.0", "*"),
                mask("or.0.items.0", "Rate *"),
                integer("or.0.invert_values", 1),
                integer("graph_item_problems", 1),
                mask("problemhosts.0", "App One"),
                integer("show_problems", 1)
            ]
        )
    ]);
    pages[1]["display_period"] = json!(60);
    pages[1]["widgets"] = json!([widget(
        "clock",
        "Clock",
        "clock",
        0,
        vec![integer("clock_type", 1)]
    )]);
    let store = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    let draft = store.save_imported(serde_json::from_value(bundle)?)?;
    let before = serde_json::to_value(&draft)?;
    let page = page_path(&before);
    let path = format!("{page}/role-growth");
    let lease = lease(&app, &page).await;
    let token = lease["token"].as_str().ok_or("edit lease")?;
    let mut input = json!({"expected_revision":draft.revision,"role_id":"shared",
        "operation":{"kind":"linked_period","consumer_host":"APP ONE"}});
    assert_eq!(
        app.editor_call(&path, token, input.clone()).await.0,
        StatusCode::CONFLICT
    );
    input["operation"]["consumer_host"] = json!("App Three");
    let (status, review) = app.editor_call(&path, token, input.clone()).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    let affected = &review["preview"]["pages"][0]["widgets"];
    assert_eq!(affected[0]["id"], "provider");
    assert_eq!(affected[0]["added_rows"], 1);
    assert_eq!(affected[1]["id"], "consumer");
    assert_eq!(affected[1]["added_host_pattern"], "App Three");
    input["confirmation"] = review["preview"]["fingerprint"].clone();
    input["operation"]["consumer_host"] = json!("App Four");
    assert_eq!(
        app.editor_call(&path, token, input.clone()).await.0,
        StatusCode::CONFLICT
    );
    input["operation"]["consumer_host"] = json!("App Three");
    let (status, written) = app.editor_call(&path, token, input.clone()).await;
    assert_eq!(status, StatusCode::OK, "{written}");
    assert_eq!(
        app.editor_call(&path, token, input).await.0,
        StatusCode::CONFLICT
    );
    let saved = store.get(&draft.local_id)?.ok_or("saved dashboard")?;
    let after = serde_json::to_value(&saved)?;
    let before_pages = &before["bundle"]["project"]["root"]["pages"];
    let after_pages = &after["bundle"]["project"]["root"]["pages"];
    assert_eq!(before_pages[1], after_pages[1]);
    for (index, added_count) in [2, 1].into_iter().enumerate() {
        let prior = &before_pages[0]["widgets"][index];
        let mut current = after_pages[0]["widgets"][index].clone();
        let fields = current["fields"].as_array_mut().ok_or("saved fields")?;
        let old_count = prior["fields"].as_array().ok_or("prior fields")?.len();
        assert_eq!(fields.len(), old_count + added_count);
        fields.truncate(old_count);
        assert_eq!(&current, prior);
    }
    assert_eq!(
        after_pages[0]["widgets"][1]["fields"][12],
        mask("ds.0.hosts.2", "App Three")
    );
    Ok(())
}

#[tokio::test]
async fn offline_shared_role_growth_has_revision_bound_preview_and_preserves_sources() {
    for separate in [false, true] {
        let mut app = App::start(default_script()).await;
        let (dashboard, sources) = draft(&app, TEMPLATE, true, false).await;
        let page_path = page_path(&dashboard);
        let path = format!("{page_path}/role-growth");
        let token = lease(&app, &page_path).await;
        let mut body = growth(&dashboard, separate);
        let (status, error) = app.call("POST", &path, Some(body.clone())).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(error["code"], "offline_page_edit_lost");
        let (status, checked) = app
            .editor_call(&path, string(&token["token"]), body.clone())
            .await;
        assert_eq!(status, StatusCode::OK, "{}", checked["code"]);
        assert!(checked.get("page").is_none());
        let preview = &checked["preview"];
        assert_eq!(preview["pages"][0]["name"], "Overview");
        assert_eq!(preview["pages"][0]["widgets"][0]["added_rows"], 1);
        if separate {
            assert_ne!(preview["role_id"], "shared");
            assert_eq!(
                preview["pages"]
                    .as_array()
                    .unwrap_or_else(|| panic!("pages"))
                    .len(),
                1
            );
            assert_eq!(preview["copied_slots"][0]["from"], "first");
            assert_eq!(preview["copied_slots"][1]["from"], "second");
        } else {
            assert_eq!(preview["role_id"], "shared");
            assert_eq!(preview["added_slot"], "node-2");
            assert_eq!(preview["copied_slots"], json!([]));
            assert_eq!(preview["pages"][1]["name"], "Details");
            let affected = preview["pages"][1]["widgets"]
                .as_array()
                .unwrap_or_else(|| panic!("widgets"));
            assert_eq!(affected.len(), 3);
            assert_eq!(affected[0]["added_rows"], 1);
            assert_eq!(affected[1]["added_cards"], 1);
            assert_eq!(affected[2]["name"], "Named slot");
            assert_eq!(affected[2]["placement_changes"], true);
        }
        assert_eq!(
            request(&app, "GET", &draft_path(&dashboard), None, StatusCode::OK).await,
            dashboard
        );
        body["confirmation"] = json!("unchecked");
        let (status, error) = app
            .editor_call(&path, string(&token["token"]), body.clone())
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(error["code"], "offline_dashboard_sources_conflict");
        body["confirmation"] = preview["fingerprint"].clone();
        let replaced = lease(&app, &page_path).await;
        let (status, error) = app
            .editor_call(&path, string(&token["token"]), body.clone())
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(error["code"], "offline_page_edit_lost");
        let (status, committed) = app
            .editor_call(&path, string(&replaced["token"]), body.clone())
            .await;
        assert_eq!(status, StatusCode::OK, "{}", committed["code"]);
        let (status, error) = app
            .editor_call(&path, string(&replaced["token"]), body)
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(error["code"], "offline_page_conflict");
        assert_eq!(committed["page"]["composition"]["source_count"], 3);
        assert_eq!(committed["preview"], *preview);
        let result = request(&app, "GET", &draft_path(&dashboard), None, StatusCode::OK).await;
        let project = &result["bundle"]["project"];
        let previous = &dashboard["bundle"]["project"];
        assert_eq!(project["root"]["pages"][1], previous["root"]["pages"][1]);
        let active_role = string(&preview["role_id"]);
        assert_eq!(
            project["roles"][active_role]["slots"][2],
            preview["added_slot"]
        );
        assert_eq!(project["roles"]["reserved"], previous["roles"]["reserved"]);
        if separate {
            assert_eq!(project["roles"]["shared"], previous["roles"]["shared"]);
            assert_eq!(
                project["roles"][active_role]["slots"][0],
                preview["copied_slots"][0]["to"]
            );
            assert_eq!(
                project["roles"][active_role]["slots"][1],
                preview["copied_slots"][1]["to"]
            );
            let mut selected = previous["root"]["pages"][0].clone();
            selected["widgets"][0]["series"][0]["hosts"]["role"] = json!(active_role);
            assert_eq!(project["root"]["pages"][0], selected);
        } else {
            assert_eq!(project["root"], previous["root"]);
            assert_eq!(
                project["roles"]["shared"]["slots"],
                json!(["first", "second", "node-2"])
            );
        }
        app.reopen().await;
        assert_eq!(
            request(&app, "GET", &draft_path(&dashboard), None, StatusCode::OK).await,
            result
        );
        for page in &sources {
            let uri = format!("/api/library/offline-pages/{}", string(&page["local_id"]));
            let unchanged = request(&app, "GET", &uri, None, StatusCode::OK).await;
            assert_eq!(unchanged["bundle"], page["bundle"]);
        }
        let store = OfflineDashboardStore::new(app.storage.path().to_path_buf());
        let package = store
            .export_package(string(&dashboard["local_id"]))
            .unwrap_or_else(|_| panic!("export"))
            .unwrap_or_else(|| panic!("draft package"));
        let reopened = read_typed_package_bytes(&package).unwrap_or_else(|_| panic!("round trip"));
        assert_eq!(
            serde_json::to_value(reopened).unwrap_or_else(|_| panic!("serialize bundle")),
            result["bundle"]
        );
        assert!(app.methods().is_empty());
    }
}

#[tokio::test]
async fn offline_shared_role_growth_refuses_ambiguous_fixed_repeat() {
    let app = App::start(default_script()).await;
    let (dashboard, _) = draft(&app, TEMPLATE, true, true).await;
    let path = page_path(&dashboard);
    let token = lease(&app, &path).await;
    let growth_path = format!("{path}/role-growth");
    let (status, refused) = app
        .editor_call(
            &growth_path,
            string(&token["token"]),
            growth(&dashboard, false),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refused["code"], "offline_dashboard_sources_conflict");
    let (status, checked) = app
        .editor_call(
            &growth_path,
            string(&token["token"]),
            growth(&dashboard, true),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", checked["code"]);
    assert_eq!(
        checked["preview"]["pages"]
            .as_array()
            .unwrap_or_else(|| panic!("affected pages"))
            .len(),
        1
    );
    assert_eq!(
        request(&app, "GET", &draft_path(&dashboard), None, StatusCode::OK).await,
        dashboard
    );
    assert!(app.methods().is_empty());
}

struct GrowthLab {
    upstream: reqwest::Url,
    client: reqwest::Client,
    title_prefix: String,
    items: Vec<String>,
    writes: StdMutex<BTreeMap<String, Value>>,
    readbacks: StdMutex<BTreeMap<String, Value>>,
}

fn graph_ids(widget: &Value, count: usize) -> Vec<&str> {
    assert_eq!(widget["type"], "svggraph");
    let fields = widget["fields"]
        .as_array()
        .unwrap_or_else(|| panic!("graph fields"));
    assert_eq!(fields.len(), 1 + count * 2);
    (0..count)
        .map(|index| {
            let name = format!("ds.0.itemids.{index}");
            let field = fields
                .iter()
                .find(|field| field["name"] == name)
                .unwrap_or_else(|| panic!("planned item field"));
            string(&field["value"])
        })
        .collect()
}

impl GrowthLab {
    fn check(&self, document: &Value, counts: [usize; 2]) {
        assert_eq!(document["private"], "1");
        assert_eq!(document["pages"].as_array().map(Vec::len), Some(2));
        for (page_index, count) in counts.into_iter().enumerate() {
            let page = &document["pages"][page_index];
            assert_eq!(page["name"], ["Overview", "Details"][page_index]);
            assert_eq!(page["widgets"].as_array().map(Vec::len), Some(1));
            let widget = &page["widgets"][0];
            assert_eq!(
                widget["name"],
                format!("{} graph", ["Overview", "Details"][page_index])
            );
            for (field, expected) in [("x", "0"), ("y", "0"), ("width", "24"), ("height", "6")] {
                assert_eq!(widget[field], expected);
            }
            assert_eq!(graph_ids(widget, count), self.items[..count]);
        }
    }
}

async fn observe_growth_publish(
    State(lab): State<Arc<GrowthLab>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let method = string(&body["method"]);
    let params = &body["params"];
    if method == "dashboard.create" {
        let title = string(&params["name"]);
        let mode = title
            .strip_prefix(&lab.title_prefix)
            .unwrap_or_else(|| panic!("own scoped dashboard"));
        let counts = match mode {
            " shared" => [3, 3],
            " separate" => [3, 2],
            _ => panic!("unexpected create mode"),
        };
        assert!(params.get("userid").is_none());
        lab.check(params, counts);
        assert!(
            lab.writes
                .lock()
                .unwrap_or_else(|_| panic!("write observer"))
                .insert(mode.to_owned(), params.clone())
                .is_none()
        );
    } else {
        assert!(zdashstitch_zabbix::read_only_allowlist().contains(&method));
    }
    let mut request = lab.client.post(lab.upstream.clone()).json(&body);
    if let Some(auth) = headers.get(header::AUTHORIZATION) {
        request = request.header(header::AUTHORIZATION, auth);
    }
    let reply: Value = request
        .send()
        .await
        .unwrap_or_else(|_| panic!("lab transport"))
        .json()
        .await
        .unwrap_or_else(|_| panic!("lab JSON"));
    if method == "dashboard.get"
        && let Some(rows) = reply["result"].as_array()
    {
        let mut readbacks = lab
            .readbacks
            .lock()
            .unwrap_or_else(|_| panic!("readback observer"));
        for row in rows.iter().filter(|row| row["pages"].is_array()) {
            if let Some(title) = row["name"]
                .as_str()
                .and_then(|name| name.strip_prefix(&lab.title_prefix))
            {
                readbacks.insert(title.to_owned(), row.clone());
            }
        }
    }
    Json(reply).into_response()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized exact 8.0.0 lab, isolated publisher, and three ordinary metric hosts"]
async fn lab_z80_shared_role_growth_http() {
    assert_eq!(
        env("ZDS_GROWTH_ACK"),
        "private-create-after-offline-role-growth"
    );
    let upstream =
        reqwest::Url::parse(&env("ZDS_GROWTH_URL")).unwrap_or_else(|_| panic!("lab URL"));
    assert_eq!(upstream.scheme(), "http");
    assert_eq!(upstream.host_str(), Some("127.0.0.1"));
    assert_eq!(upstream.path(), "/zabbix/api_jsonrpc.php");
    assert!(upstream.username().is_empty() && upstream.password().is_none());
    assert!(upstream.query().is_none() && upstream.fragment().is_none());
    let title_prefix = env("ZDS_GROWTH_TITLE");
    assert!(title_prefix.starts_with("ZDashstitch Z80 role growth "));
    let hosts = env("ZDS_GROWTH_HOSTS")
        .split(',')
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let items = env("ZDS_GROWTH_ITEMS")
        .split(',')
        .map(str::to_owned)
        .collect::<Vec<_>>();
    for ids in [&hosts, &items] {
        assert_eq!(ids.len(), 3);
        assert_eq!(
            ids.iter().collect::<std::collections::BTreeSet<_>>().len(),
            3
        );
        assert!(ids.iter().all(|id| zdashstitch_zabbix::is_zabbix_id(id)));
    }
    let lab = Arc::new(GrowthLab {
        upstream,
        client: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(12))
            .build()
            .unwrap_or_else(|_| panic!("lab client")),
        title_prefix,
        items,
        writes: StdMutex::new(BTreeMap::new()),
        readbacks: StdMutex::new(BTreeMap::new()),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|_| panic!("observer bind"));
    let address = format!(
        "http://{}/zabbix",
        listener
            .local_addr()
            .unwrap_or_else(|_| panic!("observer address"))
    );
    let proxy = Router::new()
        .route("/zabbix/api_jsonrpc.php", post(observe_growth_publish))
        .with_state(lab.clone());
    let proxy_task = tokio::spawn(async move { axum::serve(listener, proxy).await });
    let template = env("ZDS_GROWTH_TEMPLATE");
    let username = env("ZDS_GROWTH_USER");
    let password = env("ZDS_GROWTH_PASSWORD");
    let owner = env("ZDS_GROWTH_OWNER");

    for separate in [false, true] {
        let mut app = App::start(default_script()).await;
        let (dashboard, _) = draft(&app, &template, false, false).await;
        let path = page_path(&dashboard);
        let token = lease(&app, &path).await;
        let growth_path = format!("{path}/role-growth");
        let mut body = growth(&dashboard, separate);
        let (status, checked) = app
            .editor_call(&growth_path, string(&token["token"]), body.clone())
            .await;
        assert_eq!(status, StatusCode::OK, "{}", checked["code"]);
        let counts = if separate { [3, 2] } else { [3, 3] };
        assert_eq!(
            checked["preview"]["pages"].as_array().map(Vec::len),
            Some(if separate { 1 } else { 2 })
        );
        body["confirmation"] = checked["preview"]["fingerprint"].clone();
        let (status, committed) = app
            .editor_call(&growth_path, string(&token["token"]), body)
            .await;
        assert_eq!(status, StatusCode::OK, "{}", committed["code"]);
        let revision = &committed["page"]["revision"];
        app.reopen().await;
        let reopened = request(&app, "GET", &draft_path(&dashboard), None, StatusCode::OK).await;
        assert_eq!(&reopened["revision"], revision);
        assert_eq!(app.methods(), Vec::<String>::new());

        let profile = request(
            &app,
            "POST",
            "/api/connections",
            Some(json!({
                "name":"Role growth lab","address":address,
                "auth":{"method":"password","username":username},"trust":{"kind":"system"}
            })),
            StatusCode::CREATED,
        )
        .await;
        let connection = string(&profile["local_id"]);
        request(
            &app,
            "POST",
            &format!("/api/connections/{connection}/connect"),
            Some(json!({"secret":password})),
            StatusCode::OK,
        )
        .await;
        request(
            &app,
            "POST",
            &format!("/api/connections/{connection}/enable-writes"),
            Some(json!({"confirmed":true})),
            StatusCode::OK,
        )
        .await;
        let root = format!("/api/drafts/{}", string(&dashboard["local_id"]));
        let plan_url = format!("{root}/portable-publication/plan");
        let mode = if separate { " separate" } else { " shared" };
        let title = format!("{}{mode}", lab.title_prefix);
        let plan_body = json!({"revision":revision,"name":title,"connection_id":connection});
        for (page, count) in counts.into_iter().enumerate() {
            for (row, host) in hosts.iter().enumerate().take(count) {
                if page == 1 && row == count - 1 {
                    let (status, _) = app.call("POST", &plan_url, Some(plan_body.clone())).await;
                    assert!(!status.is_success());
                    assert!(
                        !lab.writes
                            .lock()
                            .unwrap_or_else(|_| panic!("write observer"))
                            .contains_key(mode)
                    );
                }
                let review = json!({"revision":revision,"page_index":page,"widget_index":0,"field_index":row,"hostid":host});
                let checked = request(
                    &app,
                    "POST",
                    &format!("{root}/portable-lld-review"),
                    Some(review.clone()),
                    StatusCode::OK,
                )
                .await;
                let item = &lab.items[row];
                assert!(
                    checked["candidates"]
                        .as_array()
                        .unwrap_or_else(|| panic!("candidates"))
                        .iter()
                        .any(|candidate| candidate["itemid"] == *item)
                );
                request(
                    &app,
                    "POST",
                    &format!("{root}/portable-lld-confirm"),
                    Some(json!({
                        "review":review,"itemid":item,"fingerprint":checked["fingerprint"]
                    })),
                    StatusCode::OK,
                )
                .await;
            }
        }
        let plan = request(&app, "POST", &plan_url, Some(plan_body), StatusCode::OK).await;
        assert_eq!(plan["plan"]["page_count"], 2);
        assert_eq!(plan["plan"]["widget_count"], 2);
        assert_eq!(plan["plan"]["write_requests"], 1);
        let mut confirm = confirm(&plan);
        confirm["name"] = json!(title);
        let verified = request(
            &app,
            "POST",
            &format!("{root}/publication/confirm"),
            Some(confirm),
            StatusCode::OK,
        )
        .await;
        assert_eq!(verified["state"], "verified", "{}", verified["code"]);
        let links = request(
            &app,
            "GET",
            &format!("{root}/deployments"),
            None,
            StatusCode::OK,
        )
        .await;
        let link = &links["deployments"][0];
        assert_eq!(&link["source_revision"], revision);
        let readbacks = lab
            .readbacks
            .lock()
            .unwrap_or_else(|_| panic!("readback observer"));
        let remote = &readbacks[mode];
        lab.check(remote, counts);
        assert_eq!(remote["userid"], owner);
        assert_eq!(remote["users"], json!([]));
        assert_eq!(remote["userGroups"], json!([]));
        assert_eq!(remote["dashboardid"], link["dashboard"]["dashboardid"]);
        for index in 0..2 {
            let ids = &link["dashboard"]["pages"][index];
            assert_eq!(
                ids["dashboard_pageid"],
                remote["pages"][index]["dashboard_pageid"]
            );
            assert_eq!(
                ids["widgets"][0]["widgetid"],
                remote["pages"][index]["widgets"][0]["widgetid"]
            );
        }
    }
    assert_eq!(
        lab.writes
            .lock()
            .unwrap_or_else(|_| panic!("write observer"))
            .len(),
        2
    );
    proxy_task.abort();
}
