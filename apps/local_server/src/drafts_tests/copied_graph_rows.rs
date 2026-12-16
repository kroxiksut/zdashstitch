// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

#[path = "copied_graph_pair.rs"]
mod copied_graph_pair;
pub(super) use copied_graph_pair::compare_pair_pages;

const SYNTHETIC_TEMPLATE: &str = r#"
zabbix_export:
  version: '8.0'
  templates:
    - uuid: 02735609c8974bc7bc7c607d6339cb03
      template: Copied graph test
      items:
        - uuid: 2fc5c02cd2d64ee4bee52cabb3f0dd75
          name: Test memory used
          key: zdashstitch.gui.memory.used
          units: B
        - uuid: 8fae893574e04888aa7b0910c6a73869
          name: Test memory free
          key: zdashstitch.gui.memory.free
          units: B
        - uuid: 0d7929bdec5b4b198fe24320e4600cab
          name: Test CPU load
          key: zdashstitch.e2e.cpu.load
          value_type: FLOAT
          units: '%'
"#;

const SLOTS: [&str; 3] = ["first", "second", "third"];
const COLORS: [&str; 3] = ["A04050", "4080B0", "1D8A50"];
const EDITED_COLORS: [&str; 3] = ["1D8A50", "4080B0", "A05172"];
const CPU_COLORS: [&str; 3] = ["EAB839", "A86DDB", "9AC447"];
const EDITED_CPU_COLORS: [&str; 3] = ["9AC447", "A86DDB", "B671CE"];

fn synthetic_source(extra: Option<Value>, two_datasets: bool) -> Value {
    let mut fields = Vec::new();
    let datasets = [
        (["30001", "30002", "30003"], COLORS),
        (["30101", "30102", "30103"], CPU_COLORS),
    ];
    for (dataset, (items, colors)) in datasets
        .into_iter()
        .take(if two_datasets { 2 } else { 1 })
        .enumerate()
    {
        fields.push(json!({"type":"0","name":format!("ds.{dataset}.dataset_type"),"value":"0"}));
        for (index, (item, color)) in items.into_iter().zip(colors).enumerate() {
            fields.push(
                json!({"type":"4","name":format!("ds.{dataset}.itemids.{index}"),"value":item}),
            );
            fields.push(
                json!({"type":"1","name":format!("ds.{dataset}.color.{index}"),"value":color}),
            );
        }
    }
    if let Some(extra) = extra {
        match extra {
            Value::Array(values) => fields.extend(values),
            value => fields.push(value),
        }
    }
    json!({"dashboardid":"90110","name":"Copied rows fixture","userid":"3","private":"1",
        "display_period":"30","auto_start":"1","users":[],"userGroups":[],
        "pages":[{"dashboard_pageid":"90331","name":"Source page","display_period":"0",
            "widgets":[{"widgetid":"90332","type":"svggraph","name":"Source graph",
                "x":"3","y":"1","width":"18","height":"4","view_mode":"0","fields":fields}]}]})
}

async fn mock(extra: Option<Value>, short_version: bool) -> (App, String) {
    mock_shape(extra, short_version, false).await
}

async fn mock_shape(
    extra: Option<Value>,
    short_version: bool,
    two_datasets: bool,
) -> (App, String) {
    let app = App::start(Script {
        snapshots: VecDeque::from([json!([synthetic_source(extra, two_datasets)])]),
        list: json!({"copied_graph_fixture":true,"memory_fixture":true,"memory_two_metrics":true,
            "copied_graph_cpu":two_datasets,"exact_8_0":true,"short_8_0":short_version,"verified_create":true}),
        methods: Vec::new(),
    })
    .await;
    let connection = app.connect().await;
    (app, connection)
}

struct Converted {
    id: String,
    page_id: String,
    catalog: String,
    replacement: String,
}

impl Converted {
    fn editor_path(&self) -> String {
        format!(
            "/api/library/offline-dashboards/{}/pages/{}",
            self.id, self.page_id
        )
    }

    fn draft_path(&self) -> String {
        format!("/api/drafts/{}", self.id)
    }
}

async fn prepare_conversion(
    app: &App,
    connection: &str,
    dashboard: &str,
    original_items: &[&str],
    template: &str,
) -> (String, String, Value) {
    let items = original_items
        .iter()
        .copied()
        .zip(SLOTS.into_iter().cycle())
        .collect::<Vec<_>>();
    prepare_conversion_slots(app, connection, dashboard, &items, template).await
}

async fn prepare_conversion_slots(
    app: &App,
    connection: &str,
    dashboard: &str,
    items: &[(&str, &str)],
    template: &str,
) -> (String, String, Value) {
    let catalog = inspect_template_file("copied-graph.yaml", template.as_bytes())
        .unwrap_or_else(|| panic!("template file"))
        .unwrap_or_else(|_| panic!("template catalog"));
    let stored = CatalogLibrary::new(app.storage.path().to_path_buf())
        .save(catalog)
        .unwrap_or_else(|_| panic!("save catalog"));
    let catalog_id = stored
        .first()
        .unwrap_or_else(|| panic!("catalog summary"))
        .catalog_id
        .clone();
    let imported = request(
        app,
        "POST",
        &format!("/api/server/{connection}/dashboards/{dashboard}/import"),
        Some(json!({"scope":"dashboard"})),
        StatusCode::CREATED,
    )
    .await;
    let path = format!(
        "/api/drafts/{}/portable-bindings",
        string(&imported["local_id"])
    );
    let setup = request(app, "GET", &path, None, StatusCode::OK).await;
    let candidates = setup["items"].as_array().unwrap_or_else(|| panic!("items"));
    let choices: Vec<_> = items.iter().map(|(item, slot)| {
        let row = candidates.iter().find(|row| row["itemid"] == *item)
            .unwrap_or_else(|| panic!("source item"));
        let candidate = &row["candidates"][0];
        assert_eq!(candidate["catalog"], catalog_id);
        json!({"itemid":item,"catalog":catalog_id,"metric":candidate["metric"],"role":"hosts","slot":slot})
    }).collect();
    let input =
        json!({"revision":setup["revision"],"catalogs":setup["catalogs"],"choices":choices});
    (catalog_id, path, input)
}

async fn convert(
    app: &App,
    connection: &str,
    dashboard: &str,
    original_items: &[&str],
    template: &str,
) -> Converted {
    let (catalog_id, path, input) =
        prepare_conversion(app, connection, dashboard, original_items, template).await;
    save_conversion(app, catalog_id, &path, input, 0).await
}

async fn save_conversion(
    app: &App,
    catalog_id: String,
    path: &str,
    input: Value,
    main_page: usize,
) -> Converted {
    let saved = request(app, "POST", path, Some(input), StatusCode::OK).await;
    let id = string(&saved["local_id"]).to_owned();
    let dashboard = request(
        app,
        "GET",
        &format!("/api/library/offline-dashboards/{id}"),
        None,
        StatusCode::OK,
    )
    .await;
    let page_id =
        string(&dashboard["bundle"]["project"]["root"]["pages"][main_page]["id"]).to_owned();
    let replacement = dashboard["bundle"]["catalogs"][&catalog_id]["metrics"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|metric| metric["name"] == "Test memory free")
        .map(|metric| string(&metric["id"]).to_owned())
        .unwrap_or_else(|| panic!("replacement catalog item"));
    Converted {
        id,
        page_id,
        catalog: catalog_id,
        replacement,
    }
}

fn graph(page: &Value) -> &Value {
    page["bundle"]["project"]["root"]["widgets"]
        .as_array()
        .and_then(|widgets| {
            widgets
                .iter()
                .find(|widget| widget["widget_type"] == "svggraph")
        })
        .unwrap_or_else(|| panic!("copied graph"))
}

async fn edit(app: &App, converted: &Converted, negative: bool) -> Value {
    let path = converted.editor_path();
    let current = request(app, "GET", &path, None, StatusCode::OK).await;
    let widget = graph(&current);
    assert_eq!(widget["type"], "zabbix");
    assert_eq!(widget["widget_type"], "svggraph");
    let original = &current["copied_graph_rows"][string(&widget["id"])];
    assert_eq!(original["state"], "editable", "{original}");
    let original_rows = original["datasets"][0]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("rows"));
    for (row, (slot, color)) in original_rows.iter().zip(SLOTS.into_iter().zip(COLORS)) {
        assert_eq!(row["hosts"]["slot_id"], slot);
        assert_eq!(row["color"], color);
    }
    let lease = request(
        app,
        "POST",
        &format!("{path}/edit-session"),
        Some(json!({"take_over":false})),
        StatusCode::OK,
    )
    .await;
    let token = string(&lease["token"]);
    let mut rows = vec![
        original_rows[2].clone(),
        original_rows[1].clone(),
        original_rows[0].clone(),
    ];
    rows.pop();
    rows[1]["metric_id"] = json!(converted.replacement);
    rows.push(
        json!({"catalog_id":converted.catalog,"metric_id":original_rows[0]["metric_id"],
        "hosts":original_rows[0]["hosts"],"color":EDITED_COLORS[2]}),
    );
    let input = rows_edit(&current, &json!([{"dataset":0,"rows":rows}]));
    if negative {
        let (status, no_lease) = app.call("POST", &path, Some(input.clone())).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(no_lease["code"], "offline_page_edit_lost");
        let mut duplicate = input.clone();
        duplicate["page"]["widgets"][0]["graph_rows"][0]["rows"][1] = rows[0].clone();
        let (status, rejected) = app.editor_call(&path, token, duplicate).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{rejected}");
        assert_eq!(rejected["code"], "offline_copied_graph_rows_blocked");
        assert_eq!(rejected["params"]["reason"], "ambiguous");
        assert_eq!(
            request(app, "GET", &path, None, StatusCode::OK).await,
            current
        );
    }
    let (status, updated) = app.editor_call(&path, token, input.clone()).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(
        updated["revision"].as_u64(),
        current["revision"].as_u64().map(|old| old + 1)
    );
    let after = graph(&updated);
    for key in [
        "id",
        "type",
        "name",
        "widget_type",
        "registry_state",
        "layout",
    ] {
        assert_eq!(after[key], widget[key], "{key}");
    }
    let settings = |widget: &Value| {
        widget["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|field| {
                let name = string(&field["name"]);
                !name.starts_with("ds.0.itemids.") && !name.starts_with("ds.0.color.")
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(settings(after), settings(widget));
    assert_eq!(
        updated["copied_graph_rows"][string(&widget["id"])]["datasets"][0]["rows"],
        json!(rows)
    );
    if negative {
        let (status, stale) = app.editor_call(&path, token, input).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(stale["code"], "offline_page_conflict");
    }
    updated
}

fn datasets(page: &Value) -> &Value {
    &page["copied_graph_rows"][string(&graph(page)["id"])]["datasets"]
}

fn rows_edit(page: &Value, datasets: &Value) -> Value {
    let widgets: Vec<_> = page["bundle"]["project"]["root"]["widgets"]
        .as_array()
        .unwrap_or_else(|| panic!("page widgets"))
        .iter()
        .map(|widget| {
            let mut retained =
                json!({"kind":"preserved","widget_id":widget["id"],"layout":widget["layout"]});
            if widget["id"] == graph(page)["id"] {
                retained["graph_rows"] = datasets.clone();
            }
            retained
        })
        .collect();
    json!({"expected_revision":page["revision"],"page":{
        "name":page["bundle"]["project"]["root"]["name"],"catalogs":page["catalog_versions"],
        "roles":page["bundle"]["project"]["roles"],"widgets":widgets}})
}

async fn save_dataset(
    app: &App,
    path: &str,
    token: &str,
    before: &Value,
    changed: usize,
    rows: &Value,
) -> Value {
    let mut desired = datasets(before).clone();
    desired[changed]["rows"] = rows.clone();
    let input = rows_edit(before, &desired);
    let (status, page) = app.editor_call(path, token, input.clone()).await;
    assert_eq!(status, StatusCode::OK, "{}", page["code"]);
    assert_eq!(datasets(&page), &desired);
    assert_eq!(
        page["revision"].as_u64(),
        before["revision"].as_u64().map(|n| n + 1)
    );
    let unaffected = |page: &Value| {
        let mut widget = graph(page).clone();
        let items = format!("ds.{changed}.itemids.");
        let colors = format!("ds.{changed}.color.");
        widget["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("graph fields"))
            .retain(|field| {
                let name = string(&field["name"]);
                !(name.starts_with(&items) || name.starts_with(&colors))
            });
        widget
    };
    assert_eq!(unaffected(&page), unaffected(before));
    let (status, stale) = app.editor_call(path, token, input).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(stale["code"], "offline_page_conflict");
    assert_eq!(request(app, "GET", path, None, StatusCode::OK).await, page);
    page
}

async fn edit_two_datasets(app: &App, converted: &Converted) -> Value {
    let path = converted.editor_path();
    let mut page = request(app, "GET", &path, None, StatusCode::OK).await;
    let graph_rows = &page["copied_graph_rows"][string(&graph(&page)["id"])];
    assert_eq!(graph_rows["state"], "editable", "{}", graph_rows["reason"]);
    let originals = datasets(&page).clone();
    assert_eq!(originals.as_array().map(Vec::len), Some(2));
    let lease = request(
        app,
        "POST",
        &format!("{path}/edit-session"),
        Some(json!({"take_over":false})),
        StatusCode::OK,
    )
    .await;
    let token = string(&lease["token"]);
    let (status, refused) = app
        .call("POST", &path, Some(rows_edit(&page, &originals)))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refused["code"], "offline_page_edit_lost");
    let mut invalid = originals.clone();
    invalid[1]["rows"][0] = originals[0]["rows"][0].clone();
    let (status, duplicate) = app
        .editor_call(&path, token, rows_edit(&page, &invalid))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(duplicate["params"]["reason"], "ambiguous");
    invalid = originals.clone();
    invalid[1]["rows"][0]["hosts"]["slot_id"] = json!("unconfirmed");
    let (status, unconfirmed) = app
        .editor_call(&path, token, rows_edit(&page, &invalid))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(unconfirmed["params"]["reason"], "source");
    assert_eq!(request(app, "GET", &path, None, StatusCode::OK).await, page);

    let replacements = [
        json!(converted.replacement),
        originals[0]["rows"][1]["metric_id"].clone(),
    ];
    for (index, ((colors, edited), replacement)) in [COLORS, CPU_COLORS]
        .into_iter()
        .zip([EDITED_COLORS, EDITED_CPU_COLORS])
        .zip(replacements)
        .enumerate()
    {
        let original = &originals[index]["rows"];
        assert_eq!(original.as_array().map(Vec::len), Some(3));
        for (row, (slot, color)) in original
            .as_array()
            .unwrap_or_else(|| panic!("rows"))
            .iter()
            .zip(SLOTS.into_iter().zip(colors))
        {
            assert_eq!(row["hosts"]["slot_id"], slot);
            assert_eq!(row["color"], color);
        }
        let mut replaced = original[1].clone();
        replaced["metric_id"] = replacement;
        let mut rows = vec![original[2].clone(), replaced];
        page = save_dataset(app, &path, token, &page, index, &json!(rows)).await;
        let mut added = original[0].clone();
        added["color"] = json!(edited[2]);
        rows.push(added);
        page = save_dataset(app, &path, token, &page, index, &json!(rows)).await;
    }
    page
}

async fn prepare_publication(
    app: &App,
    connection: &str,
    converted: &Converted,
    page: &Value,
    hosts: &[&str],
    items: &[&str],
) {
    prepare_publication_except(app, connection, converted, page, hosts, items, None).await;
}

async fn prepare_publication_except(
    app: &App,
    connection: &str,
    converted: &Converted,
    page: &Value,
    hosts: &[&str],
    items: &[&str],
    omitted: Option<usize>,
) {
    let root = converted.draft_path();
    let sources = request(
        app,
        "GET",
        &format!("{root}/portable-sources?revision={}", page["revision"]),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(hosts.len(), items.len());
    let sources = sources
        .as_array()
        .unwrap_or_else(|| panic!("publication sources"));
    assert_eq!(sources.len(), items.len());
    request(
        app,
        "POST",
        &format!("/api/connections/{connection}/enable-writes"),
        Some(json!({"confirmed":true})),
        StatusCode::OK,
    )
    .await;
    for (index, (entry, (hostid, itemid))) in
        sources.iter().zip(hosts.iter().zip(items)).enumerate()
    {
        if omitted == Some(index) {
            continue;
        }
        let review = json!({"revision":page["revision"],"page_index":entry["page_index"],"widget_index":entry["widget_index"],
            "field_index":entry["field_index"],"hostid":hostid});
        let evidence = request(
            app,
            "POST",
            &format!("{root}/portable-lld-review"),
            Some(review.clone()),
            StatusCode::OK,
        )
        .await;
        assert_eq!(evidence["candidates"][0]["itemid"], *itemid);
        if items.len() == 6 && index + 1 == sources.len() {
            let missing = request(
                app,
                "POST",
                &format!("{root}/portable-publication/plan"),
                Some(
                    json!({"connection_id":connection,"revision":page["revision"],
                    "name":"Copied graph missing binding probe","create_another":false}),
                ),
                StatusCode::CONFLICT,
            )
            .await;
            assert_eq!(missing["code"], "portable_lld_binding_missing");
            assert!(missing.get("handle").is_none());
        }
        request(
            app,
            "POST",
            &format!("{root}/portable-lld-confirm"),
            Some(json!({
            "review":review,"itemid":itemid,"fingerprint":evidence["fingerprint"]})),
            StatusCode::OK,
        )
        .await;
    }
}

async fn plan(
    app: &App,
    connection: &str,
    converted: &Converted,
    page: &Value,
    title: &str,
) -> Value {
    let plan = request(app, "POST", &format!("{}/portable-publication/plan", converted.draft_path()),
        Some(json!({"connection_id":connection,"revision":page["revision"],"name":title,"create_another":false})),
        StatusCode::OK).await;
    assert_eq!(plan["plan"]["api_method"], "dashboard.create");
    assert_eq!(plan["plan"]["write_requests"], 1);
    plan
}

async fn send(app: &App, converted: &Converted, plan: &Value, title: &str) -> Value {
    let mut input = confirm(plan);
    input["name"] = json!(title);
    request(
        app,
        "POST",
        &format!("{}/publication/confirm", converted.draft_path()),
        Some(input),
        StatusCode::OK,
    )
    .await
}

fn verify_dataset_readback(
    document: &Value,
    datasets: &[&[&str]],
    title: &str,
    appearance: Option<(&str, &str)>,
) {
    assert_eq!(document["name"], title);
    assert_eq!(document["private"].as_str(), Some("1"));
    assert_eq!(document["users"], json!([]));
    assert_eq!(document["userGroups"], json!([]));
    assert_eq!(document["display_period"].as_str(), Some("30"));
    assert_eq!(document["auto_start"].as_str(), Some("1"));
    assert_eq!(document["pages"][0]["name"], "Source page");
    assert_eq!(document["pages"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        document["pages"][0]["widgets"].as_array().map(Vec::len),
        Some(1)
    );
    let widget = &document["pages"][0]["widgets"][0];
    for (key, value) in [
        ("type", "svggraph"),
        ("name", "Source graph"),
        ("x", "3"),
        ("y", "1"),
        ("width", "18"),
        ("height", "4"),
        ("view_mode", "0"),
    ] {
        let actual = &widget[key];
        assert!(
            actual.as_str() == Some(value)
                || actual.as_u64().is_some_and(|n| n.to_string() == value),
            "{key}: {actual}"
        );
    }
    let fields = widget["fields"]
        .as_array()
        .unwrap_or_else(|| panic!("fields"));
    assert_eq!(
        fields.len(),
        datasets
            .iter()
            .map(|items| 1 + 2 * items.len())
            .sum::<usize>()
            + appearance.map_or(0, |(name, _)| if name == "combo" { 2 } else { 1 })
    );
    let field = |name: &str| {
        fields
            .iter()
            .find(|field| field["name"] == name)
            .unwrap_or_else(|| panic!("field {name}"))
    };
    if let Some((name, value)) = appearance {
        let setting = field(if name == "combo" {
            "show_hostnames"
        } else {
            name
        });
        assert!(setting["type"] == "0" || setting["type"] == 0);
        assert_eq!(setting["value"], value);
        if name == "combo" {
            let legend = field("legend");
            assert!(legend["type"] == "0" || legend["type"] == 0);
            assert_eq!(legend["value"], "0");
        }
    }
    for (dataset, (items, colors)) in datasets
        .iter()
        .zip([EDITED_COLORS, EDITED_CPU_COLORS])
        .enumerate()
    {
        let prefix = format!("ds.{dataset}");
        assert_eq!(
            field(&format!("{prefix}.dataset_type"))["value"].as_str(),
            Some("0")
        );
        for (index, (item, color)) in items.iter().zip(colors).enumerate() {
            assert_eq!(field(&format!("{prefix}.itemids.{index}"))["value"], *item);
            assert_eq!(field(&format!("{prefix}.color.{index}"))["value"], color);
        }
    }
}

#[tokio::test]
async fn copied_graph_can_save_seven_rows_without_claiming_publication_support() {
    let (mut app, connection) = mock(None, false).await;
    let converted = convert(
        &app,
        &connection,
        "90110",
        &["30001", "30002", "30003"],
        SYNTHETIC_TEMPLATE,
    )
    .await;
    let path = converted.editor_path();
    let before = request(&app, "GET", &path, None, StatusCode::OK).await;
    let lease = request(
        &app,
        "POST",
        &format!("{path}/edit-session"),
        Some(json!({"take_over":false})),
        StatusCode::OK,
    )
    .await;
    let token = string(&lease["token"]);
    let mut desired = datasets(&before).clone();
    let metric_ids: Vec<_> = before["bundle"]["catalogs"][&converted.catalog]["metrics"]
        .as_array()
        .unwrap_or_else(|| panic!("catalog metrics"))
        .iter()
        .filter(|metric| metric["name"] == "Test memory free" || metric["name"] == "Test CPU load")
        .map(|metric| string(&metric["id"]).to_owned())
        .collect();
    assert_eq!(metric_ids.len(), 2);
    let rows = desired[0]["rows"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("rows"));
    let sample = rows[0].clone();
    for metric_id in &metric_ids {
        for slot in ["first", "second"] {
            let mut row = sample.clone();
            row["metric_id"] = json!(metric_id);
            row["hosts"]["slot_id"] = json!(slot);
            rows.push(row);
        }
    }
    let input = rows_edit(&before, &desired);
    let (status, updated) = app.editor_call(&path, token, input).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(datasets(&updated), &desired);
    assert_eq!(
        updated["copied_graph_rows"]["widget-1"]["basic_publish_shape"],
        false
    );
    app.reopen().await;
    let reopened = request(&app, "GET", &path, None, StatusCode::OK).await;
    assert_eq!(datasets(&reopened), &desired);
    assert_eq!(
        reopened["copied_graph_rows"]["widget-1"]["basic_publish_shape"],
        false
    );
}

#[tokio::test]
async fn copied_graph_rows_http_saves_and_reopens_under_lease_and_revision() {
    let (mut app, connection) = mock(
        Some(json!({"type":"0","name":"show_hostnames","value":"1"})),
        false,
    )
    .await;
    let converted = convert(
        &app,
        &connection,
        "90110",
        &["30001", "30002", "30003"],
        SYNTHETIC_TEMPLATE,
    )
    .await;
    let before = app.methods();
    let updated = edit(&app, &converted, true).await;
    assert_eq!(
        updated["copied_graph_rows"]["widget-1"]["basic_publish_shape"],
        true
    );
    let source_hosts = updated["copied_graph_rows"]["widget-1"]["source_hosts"]
        .as_array()
        .unwrap_or_else(|| panic!("local copied source names"));
    assert_eq!(source_hosts.len(), 3);
    assert_eq!(
        source_hosts[0],
        json!({"role":"hosts","slot":"first","name":"Test 40001"})
    );
    app.reopen().await;
    let reopened = request(&app, "GET", &converted.editor_path(), None, StatusCode::OK).await;
    assert_eq!(reopened, updated);
    assert_eq!(app.methods(), before);
}

#[tokio::test]
async fn copied_graph_rows_preserve_reference_provider_locally() {
    let field = json!({"type":"1","name":"reference","value":"ABCDE"});
    let (app, connection) = mock(Some(field), false).await;
    let converted = convert(
        &app,
        &connection,
        "90110",
        &["30001", "30002", "30003"],
        SYNTHETIC_TEMPLATE,
    )
    .await;
    let updated = edit(&app, &converted, false).await;
    assert!(graph(&updated)["fields"].as_array().is_some_and(|fields| {
        fields.iter().any(|field| {
            field["name"] == "reference"
                && field["value"] == json!({"kind":"string","value":"ABCDE"})
        })
    }));
    assert_reads_only(&app.methods());
}

#[tokio::test]
async fn explicit_graph_rows_round_trip_through_data_only_zip_without_source_ids() {
    use zdashstitch_application::offline_dashboards::OfflineDashboardStore;

    let (mut app, connection) = mock_shape(
        Some(json!([
            {"type":"0","name":"show_hostnames","value":"1"},
            {"type":"0","name":"legend","value":"0"}
        ])),
        false,
        true,
    )
    .await;
    let source_items = ["30001", "30002", "30003", "30101", "30102", "30103"];
    let converted = convert(
        &app,
        &connection,
        "90110",
        &source_items,
        SYNTHETIC_TEMPLATE,
    )
    .await;
    let methods_before_export = app.methods();
    let path = format!("/api/library/offline-dashboards/{}", converted.id);
    let draft = request(&app, "GET", &path, None, StatusCode::OK).await;
    let export = request(
        &app,
        "POST",
        &format!("{path}/export"),
        None,
        StatusCode::CREATED,
    )
    .await;
    let download = format!("/api/downloads/{}", string(&export["id"]));
    let response = app
        .router
        .clone()
        .oneshot(app.request("GET", &download, None))
        .await
        .unwrap_or_else(|error| panic!("download request: {error}"));
    assert_eq!(response.status(), StatusCode::OK);
    let raw = response
        .into_body()
        .collect()
        .await
        .unwrap_or_else(|error| panic!("download body: {error}"))
        .to_bytes();
    let package = read_typed_package_bytes(&raw)
        .unwrap_or_else(|error| panic!("read exported package: {error}"));
    let wire =
        serde_json::to_value(&package).unwrap_or_else(|error| panic!("package JSON: {error}"));
    assert_eq!(wire, draft["bundle"]);
    let serialized = wire.to_string();
    for id in source_items
        .into_iter()
        .chain(["40001", "40002", "40003", "90110", "90331", "90332"])
    {
        assert!(
            !serialized
                .split(|ch: char| !ch.is_ascii_alphanumeric())
                .any(|word| word == id),
            "source ID {id} appeared in the package"
        );
    }

    let metric_id = |name| {
        wire["catalogs"][&converted.catalog]["metrics"]
            .as_array()
            .and_then(|metrics| metrics.iter().find(|metric| metric["name"] == name))
            .map(|metric| string(&metric["id"]))
            .unwrap_or_else(|| panic!("missing catalog metric: {name}"))
    };
    let widget = &wire["project"]["root"]["pages"][0]["widgets"][0];
    let fields = widget["fields"]
        .as_array()
        .unwrap_or_else(|| panic!("fields"));
    let rows = fields
        .iter()
        .filter(|field| field["field_type"] == 4 || string(&field["name"]).contains(".color."))
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 12);
    for (dataset, (colors, metric)) in [
        (COLORS, metric_id("Test memory used")),
        (CPU_COLORS, metric_id("Test CPU load")),
    ]
    .into_iter()
    .enumerate()
    {
        for (index, (slot, color)) in SLOTS.into_iter().zip(colors).enumerate() {
            let pair = dataset * 6 + index * 2;
            assert_eq!(rows[pair]["name"], format!("ds.{dataset}.itemids.{index}"));
            assert_eq!(
                rows[pair]["value"],
                json!({
                    "kind":"metric","catalog":converted.catalog,"metric":metric,
                    "hosts":{"role":"hosts","selection":"slot","slot_id":slot}
                })
            );
            assert_eq!(
                rows[pair + 1]["name"],
                format!("ds.{dataset}.color.{index}")
            );
            assert_eq!(
                rows[pair + 1]["value"],
                json!({"kind":"string","value":color})
            );
        }
    }
    for (name, value) in [
        ("show_hostnames", json!({"kind":"integer","value":1})),
        ("legend", json!({"kind":"integer","value":0})),
    ] {
        assert!(
            fields
                .iter()
                .any(|field| field["name"] == name && field["value"] == value)
        );
    }

    let mut invalid = wire.clone();
    invalid["project"]["root"]["pages"][0]["widgets"][0]["view_mode"] = json!(1);
    assert!(serde_json::from_value::<TypedPortableBundle>(invalid).is_err());
    let mut invalid = wire.clone();
    invalid["project"]["root"]["pages"][0]["widgets"][0]["fields"][1]["value"] =
        json!({"kind":"integer","value":30001});
    let invalid = serde_json::from_value::<TypedPortableBundle>(invalid)
        .unwrap_or_else(|error| panic!("malformed bundle structure: {error}"));
    assert!(invalid.validate().is_err());

    let imported = OfflineDashboardStore::new(app.storage.path().to_path_buf())
        .save_imported(package)
        .unwrap_or_else(|error| panic!("import exported package: {error}"));
    assert_ne!(imported.local_id, converted.id);
    app.reopen().await;
    let reopened = request(
        &app,
        "GET",
        &format!("/api/library/offline-dashboards/{}", imported.local_id),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        reopened["bundle"]["project"]["root"]["pages"][0]["widgets"][0],
        *widget
    );
    assert_eq!(
        reopened["bundle"]["project"]["roles"],
        wire["project"]["roles"]
    );
    assert_eq!(reopened["bundle"]["catalogs"], wire["catalogs"]);
    assert_eq!(app.methods(), methods_before_export);
}

#[tokio::test]
async fn copied_graph_rows_http_blocks_an_unproven_version_or_empty_period_link() {
    for (extra, short_version, reason) in [
        (None, true, "version"),
        (
            Some(json!({"type":"1","name":"time_period._reference","value":""})),
            false,
            "links",
        ),
    ] {
        let (app, connection) = mock(extra, short_version).await;
        let converted = convert(
            &app,
            &connection,
            "90110",
            &["30001", "30002", "30003"],
            SYNTHETIC_TEMPLATE,
        )
        .await;
        let page = request(&app, "GET", &converted.editor_path(), None, StatusCode::OK).await;
        assert_eq!(
            page["copied_graph_rows"]["widget-1"],
            json!({"state":"blocked","reason":reason})
        );
        let path = converted.editor_path();
        let lease = request(
            &app,
            "POST",
            &format!("{path}/edit-session"),
            Some(json!({"take_over":false})),
            StatusCode::OK,
        )
        .await;
        let (status, blocked) = app.editor_call(&path, string(&lease["token"]), json!({
            "expected_revision":page["revision"],"page":{
                "name":page["bundle"]["project"]["root"]["name"],"catalogs":page["catalog_versions"],
                "roles":page["bundle"]["project"]["roles"],"widgets":[{"kind":"preserved","widget_id":"widget-1",
                "graph_rows":[{"dataset":0,"rows":[{"catalog_id":converted.catalog,"metric_id":converted.replacement,
                    "hosts":{"role":"hosts","selection":"slot","slot_id":"first"},"color":"123456"}]}]}]}})).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(blocked["params"]["reason"], reason);
        assert_eq!(
            request(&app, "GET", &path, None, StatusCode::OK).await,
            page
        );
        assert_reads_only(&app.methods());
    }
}

#[tokio::test]
async fn copied_graph_two_datasets_require_explicit_binding_for_mask() {
    let (app, connection) = mock_shape(
        Some(json!({"type":"1","name":"ds.1.hosts.0","value":"lab-*"})),
        false,
        true,
    )
    .await;
    let (_, path, input) = prepare_conversion(
        &app,
        &connection,
        "90110",
        &["30001", "30002", "30003", "30101", "30102", "30103"],
        SYNTHETIC_TEMPLATE,
    )
    .await;
    let refused = request(&app, "POST", &path, Some(input), StatusCode::CONFLICT).await;
    assert_eq!(refused["code"], "portable_conversion_binding_required");
    assert_reads_only(&app.methods());
}

#[tokio::test]
async fn copied_graph_rows_http_uses_verified_publication_and_rechecks_selected_sources() {
    let (app, connection) = mock(
        Some(json!({"type":"0","name":"show_hostnames","value":"0"})),
        false,
    )
    .await;
    let converted = convert(
        &app,
        &connection,
        "90110",
        &["30001", "30002", "30003"],
        SYNTHETIC_TEMPLATE,
    )
    .await;
    let updated = edit(&app, &converted, false).await;
    let items = ["30003", "30012", "30001"];
    prepare_publication(
        &app,
        &connection,
        &converted,
        &updated,
        &["40003", "40002", "40001"],
        &items,
    )
    .await;
    let title = "Verified copied rows";
    let stale = plan(&app, &connection, &converted, &updated, title).await;
    let fault = |value: Value| {
        app.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list["memory_missing_item"] = value;
    };
    fault(json!("30012"));
    let refused = send(&app, &converted, &stale, title).await;
    assert_eq!(refused["state"], "failed_before_send");
    assert_reads_only(&app.methods());
    fault(Value::Null);
    let verified = plan(&app, &connection, &converted, &updated, title).await;
    let published = send(&app, &converted, &verified, title).await;
    assert_eq!(published["state"], "verified", "{published}");
    let created = app
        .script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["created"]
        .clone();
    verify_dataset_readback(&created, &[&items], title, Some(("show_hostnames", "0")));
    assert_eq!(
        app.methods()
            .iter()
            .filter(|method| *method == "dashboard.create")
            .count(),
        1
    );
}

#[tokio::test]
async fn copied_graph_rows_http_refuses_to_verify_changed_readback_color() {
    let (app, connection) = mock_shape(None, false, true).await;
    let converted = convert(
        &app,
        &connection,
        "90110",
        &["30001", "30002", "30003", "30101", "30102", "30103"],
        SYNTHETIC_TEMPLATE,
    )
    .await;
    let updated = edit_two_datasets(&app, &converted).await;
    prepare_publication(
        &app,
        &connection,
        &converted,
        &updated,
        &["40003", "40002", "40001", "40003", "40002", "40001"],
        &["30003", "30012", "30001", "30103", "30002", "30101"],
    )
    .await;
    let title = "Copied rows changed in readback";
    let verified = plan(&app, &connection, &converted, &updated, title).await;
    app.script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["copied_graph_readback_changed"] = json!("ds.1.color.0");
    let result = send(&app, &converted, &verified, title).await;
    assert_eq!(result["state"], "failed_after_response", "{result}");
    assert_eq!(result["evidence"], "read_back_mismatch");
    assert_eq!(
        app.methods()
            .iter()
            .filter(|method| *method == "dashboard.create")
            .count(),
        1
    );
}

#[tokio::test]
async fn copied_graph_rows_http_refuses_to_verify_changed_appearance() {
    for (name, original, changed) in [("show_hostnames", "1", "2"), ("legend", "0", "1")] {
        let (app, connection) = mock(
            Some(json!({"type":"0","name":name,"value":original})),
            false,
        )
        .await;
        let converted = convert(
            &app,
            &connection,
            "90110",
            &["30001", "30002", "30003"],
            SYNTHETIC_TEMPLATE,
        )
        .await;
        let page = edit(&app, &converted, false).await;
        prepare_publication(
            &app,
            &connection,
            &converted,
            &page,
            &["40003", "40002", "40001"],
            &["30003", "30012", "30001"],
        )
        .await;
        let title = "Copied rows with changed appearance";
        let verified = plan(&app, &connection, &converted, &page, title).await;
        {
            let mut script = app
                .script
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            script.list["copied_graph_readback_changed"] = json!(name);
            script.list["copied_graph_readback_value"] = json!(changed);
        }
        let result = send(&app, &converted, &verified, title).await;
        assert_eq!(result["state"], "failed_after_response", "{result}");
        assert_eq!(result["evidence"], "read_back_mismatch");
        assert_eq!(
            app.methods()
                .iter()
                .filter(|method| *method == "dashboard.create")
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn copied_graph_rows_http_refuses_changed_combined_appearance() {
    for (name, changed) in [("show_hostnames", "2"), ("legend", "1")] {
        let (app, connection) = mock(
            Some(json!([
                {"type":"0","name":"show_hostnames","value":"1"},
                {"type":"0","name":"legend","value":"0"}
            ])),
            false,
        )
        .await;
        let converted = convert(
            &app,
            &connection,
            "90110",
            &["30001", "30002", "30003"],
            SYNTHETIC_TEMPLATE,
        )
        .await;
        let page = edit(&app, &converted, false).await;
        prepare_publication(
            &app,
            &connection,
            &converted,
            &page,
            &["40003", "40002", "40001"],
            &["30003", "30012", "30001"],
        )
        .await;
        let title = "Copied rows with combined appearance";
        let verified = plan(&app, &connection, &converted, &page, title).await;
        {
            let mut script = app
                .script
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            script.list["copied_graph_readback_changed"] = json!(name);
            script.list["copied_graph_readback_value"] = json!(changed);
        }
        let result = send(&app, &converted, &verified, title).await;
        assert_eq!(result["state"], "failed_after_response", "{result}");
        assert_eq!(result["evidence"], "read_back_mismatch");
        assert_eq!(
            app.methods()
                .iter()
                .filter(|method| *method == "dashboard.create")
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn copied_graph_rows_http_blocks_unverified_appearance_before_send() {
    for (name, value) in [("show_hostnames", "3"), ("legend", "1")] {
        let (app, connection) =
            mock(Some(json!({"type":"0","name":name,"value":value})), false).await;
        let converted = convert(
            &app,
            &connection,
            "90110",
            &["30001", "30002", "30003"],
            SYNTHETIC_TEMPLATE,
        )
        .await;
        let page = edit(&app, &converted, false).await;
        assert_eq!(
            page["copied_graph_rows"]["widget-1"]["basic_publish_shape"],
            false
        );
        prepare_publication(
            &app,
            &connection,
            &converted,
            &page,
            &["40003", "40002", "40001"],
            &["30003", "30012", "30001"],
        )
        .await;
        let failure = request(&app, "POST", &format!("{}/portable-publication/plan", converted.draft_path()),
            Some(json!({"connection_id":connection,"revision":page["revision"],"name":"Unproven copied graph appearance","create_another":false})),
            StatusCode::CONFLICT).await;
        assert_eq!(failure["code"], "snapshot_shape_invalid");
        assert!(failure.get("handle").is_none());
        assert_reads_only(&app.methods());
    }
    let (app, connection) = mock(
        Some(json!({"type":"0","name":"legend_lines","value":"2"})),
        false,
    )
    .await;
    let (_, path, input) = prepare_conversion(
        &app,
        &connection,
        "90110",
        &["30001", "30002", "30003"],
        SYNTHETIC_TEMPLATE,
    )
    .await;
    let failure = request(&app, "POST", &path, Some(input), StatusCode::CONFLICT).await;
    assert_eq!(failure["code"], "portable_conversion_field_unsupported");
    assert_reads_only(&app.methods());
}

#[tokio::test]
async fn copied_graph_two_datasets_keep_unrelated_appearance_and_reopen_offline() {
    let (mut app, connection) = mock_shape(
        Some(json!({"type":"0","name":"show_hostnames","value":"2"})),
        false,
        true,
    )
    .await;
    let source = ["30001", "30002", "30003", "30101", "30102", "30103"];
    let converted = convert(&app, &connection, "90110", &source, SYNTHETIC_TEMPLATE).await;
    let before = app.methods();
    let updated = edit_two_datasets(&app, &converted).await;
    assert_eq!(
        updated["copied_graph_rows"]["widget-1"]["basic_publish_shape"],
        true
    );
    app.reopen().await;
    assert_eq!(
        request(&app, "GET", &converted.editor_path(), None, StatusCode::OK).await,
        updated
    );
    assert_eq!(app.methods(), before);
}

#[tokio::test]
async fn copied_graph_two_datasets_publish_only_after_pre_send_checks() {
    let (app, connection) = mock_shape(
        Some(json!({"type":"0","name":"show_hostnames","value":"2"})),
        false,
        true,
    )
    .await;
    let source = ["30001", "30002", "30003", "30101", "30102", "30103"];
    let converted = convert(&app, &connection, "90110", &source, SYNTHETIC_TEMPLATE).await;
    let page = edit_two_datasets(&app, &converted).await;
    let items = [["30003", "30012", "30001"], ["30103", "30002", "30101"]];
    let hosts = ["40003", "40002", "40001", "40003", "40002", "40001"];
    prepare_publication(
        &app,
        &connection,
        &converted,
        &page,
        &hosts,
        &items.concat(),
    )
    .await;
    let title = "Copied graph with two datasets";
    let shared = request(&app, "POST", &format!("{}/portable-publication/plan", converted.draft_path()),
        Some(json!({"connection_id":connection,"revision":page["revision"],"name":title,"create_another":false,
            "access":{"private":false}})),
        StatusCode::CONFLICT).await;
    assert_eq!(shared["code"], "write_contract_unverified");
    assert_reads_only(&app.methods());
    let verified = plan(&app, &connection, &converted, &page, title).await;
    reject_unconfirmed(&app, &converted, &verified, title).await;
    for (field, value) in [
        ("memory_missing_item", json!("30103")),
        ("copied_graph_item_read_failed", json!(true)),
        ("deny_create", json!(true)),
        ("short_8_0", json!(true)),
    ] {
        let verified = plan(&app, &connection, &converted, &page, title).await;
        app.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list[field] = value;
        let refused = send(&app, &converted, &verified, title).await;
        assert_eq!(refused["state"], "failed_before_send");
        assert_reads_only(&app.methods());
        app.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list[field] = Value::Null;
    }
    let verified = plan(&app, &connection, &converted, &page, title).await;
    let published = send(&app, &converted, &verified, title).await;
    assert_eq!(published["state"], "verified", "{}", published["code"]);
    let created = app
        .script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .list["created"]
        .clone();
    verify_dataset_readback(
        &created,
        &[&items[0], &items[1]],
        title,
        Some(("show_hostnames", "2")),
    );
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

async fn reject_unconfirmed(app: &App, converted: &Converted, plan: &Value, title: &str) {
    let mut unconfirmed = confirm(plan);
    unconfirmed["name"] = json!(title);
    unconfirmed["confirmed"] = json!(false);
    let refused = request(
        app,
        "POST",
        &format!("{}/publication/confirm", converted.draft_path()),
        Some(unconfirmed),
        StatusCode::BAD_REQUEST,
    )
    .await;
    assert_eq!(refused["code"], "confirmation_required");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated Zabbix 8.0.0 copied graph fixture and dedicated Admin token"]
async fn lab_copied_graph_rows_http_verified_create() {
    assert_eq!(env("ZDS_COPY_GRAPH_ACK"), "private-copied-graph-create");
    let upstream =
        reqwest::Url::parse(&env("ZDS_COPY_GRAPH_URL")).unwrap_or_else(|_| panic!("lab URL"));
    assert_eq!(upstream.host_str(), Some("127.0.0.1"));
    assert_eq!(upstream.path(), "/zabbix/api_jsonrpc.php");
    assert!(upstream.username().is_empty() && upstream.password().is_none());
    let title = env("ZDS_COPY_GRAPH_TITLE");
    assert!(title.starts_with("ZDashstitch Z80 copied rows "));
    let hosts = env("ZDS_COPY_GRAPH_HOSTS");
    let hosts: Vec<_> = hosts.split(',').collect();
    let original_items = env("ZDS_COPY_GRAPH_SOURCE_ITEMS");
    let original_items: Vec<_> = original_items.split(',').collect();
    let replacement = env("ZDS_COPY_GRAPH_REPLACEMENT");
    let source = env("ZDS_COPY_GRAPH_SOURCE");
    let appearance = match std::env::var("ZDS_COPY_GRAPH_APPEARANCE") {
        Ok(value) if matches!(value.as_str(), "0" | "1" | "2") => Some(("show_hostnames", value)),
        Ok(value) if value == "legend" => Some(("legend", "0".to_owned())),
        Ok(value) if matches!(value.as_str(), "combo0" | "combo1" | "combo2") => {
            Some(("combo", value[5..].to_owned()))
        }
        Ok(_) => panic!("unsupported lab graph appearance"),
        Err(_) => None,
    };
    assert_eq!(hosts.len(), 3);
    assert!(matches!(original_items.len(), 3 | 6));
    assert!(
        hosts
            .iter()
            .chain(&original_items)
            .chain([&replacement.as_str(), &source.as_str()])
            .all(|id| zdashstitch_zabbix::is_zabbix_id(id))
    );
    let first = [original_items[2], replacement.as_str(), original_items[0]];
    let second = (original_items.len() == 6)
        .then(|| [original_items[5], original_items[1], original_items[3]]);
    let expected: Vec<&[&str]> = std::iter::once(first.as_slice())
        .chain(second.as_ref().map(<[_; 3]>::as_slice))
        .collect();
    let wire = Arc::new(Wire {
        upstream,
        title: title.clone(),
        datasets: expected
            .iter()
            .map(|items| items.iter().map(|id| (*id).to_owned()).collect())
            .collect(),
        appearance: appearance.clone(),
        copied_pair_pages: None,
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
        .unwrap_or_else(|_| panic!("lab proxy"));
    let address = format!(
        "http://{}/zabbix",
        listener
            .local_addr()
            .unwrap_or_else(|_| panic!("proxy address"))
    );
    let proxy = Router::new()
        .route("/zabbix/api_jsonrpc.php", post(forward))
        .with_state(wire.clone());
    let task = tokio::spawn(async move { axum::serve(listener, proxy).await });
    let mut app = App::start(default_script()).await;
    let profile = request(&app, "POST", "/api/connections", Some(json!({
        "name":"Copied graph lab","address":address,"auth":{"method":"api_token","store_token":false},
        "trust":{"kind":"system"},"confirm_plain_http_token_storage":true
    })), StatusCode::CREATED).await;
    let connection = string(&profile["local_id"]);
    let connect_lab = async |app: &App| {
        let path = format!("/api/connections/{connection}/connect");
        request(
            app,
            "POST",
            &path,
            Some(json!({"secret":env("ZDS_COPY_GRAPH_TOKEN")})),
            StatusCode::OK,
        )
        .await
    };
    assert_eq!(connect_lab(&app).await["profile"]["mode"], "read_only");
    let original = wire.audit(&source).await;
    let converted = convert(
        &app,
        connection,
        &source,
        &original_items,
        &env("ZDS_COPY_GRAPH_TEMPLATE"),
    )
    .await;
    let page = if second.is_some() {
        edit_two_datasets(&app, &converted).await
    } else {
        edit(&app, &converted, true).await
    };
    assert_eq!(wire.creates.load(SeqCst), 0);
    app.reopen().await;
    assert_eq!(
        request(&app, "GET", &converted.editor_path(), None, StatusCode::OK).await,
        page
    );
    assert_eq!(connect_lab(&app).await["profile"]["mode"], "read_only");
    prepare_publication(
        &app,
        connection,
        &converted,
        &page,
        &[hosts[2], hosts[1], hosts[0]].repeat(expected.len()),
        &expected.concat(),
    )
    .await;
    let verified = plan(&app, connection, &converted, &page, &title).await;
    reject_unconfirmed(&app, &converted, &verified, &title).await;
    assert_eq!(wire.creates.load(SeqCst), 0);
    let before_confirm = wire
        .calls
        .lock()
        .unwrap_or_else(|_| panic!("lab call history"))
        .len();
    let result = send(&app, &converted, &verified, &title).await;
    assert_eq!(result["state"], "verified", "{result}");
    {
        let calls = wire
            .calls
            .lock()
            .unwrap_or_else(|_| panic!("lab call history"));
        let before_create = &calls[before_confirm
            ..calls
                .iter()
                .position(|method| method == "dashboard.create")
                .unwrap_or_else(|| panic!("create call"))];
        for required in ["apiinfo.version", "role.get", "item.get", "host.get"] {
            assert!(
                before_create.iter().any(|method| method == required),
                "missing pre-send {required}"
            );
        }
    }
    assert_eq!(wire.creates.load(SeqCst), 1);
    assert_eq!(wire.updates.load(SeqCst), 0);
    let created = wire
        .source
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| panic!("created dashboard"));
    assert_ne!(source, created);
    let observed = wire.audit(&created).await;
    verify_dataset_readback(
        &observed,
        &expected,
        &title,
        appearance
            .as_ref()
            .map(|(name, value)| (*name, value.as_str())),
    );
    assert_eq!(observed["userid"], original["userid"]);
    assert_eq!(wire.audit(&source).await, original);
    task.abort();
}
