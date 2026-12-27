// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

async fn upload(app: &App, raw: &str) -> String {
    upload_named(app, "panels.json", raw).await
}

async fn upload_named(app: &App, name: &str, raw: &str) -> String {
    let (status, set) = app.call("POST", "/api/upload-sets", Some(json!({}))).await;
    assert_eq!(status, StatusCode::CREATED);
    let id = set["id"].as_str().unwrap_or_else(|| panic!("upload ID"));
    let path = format!("/api/uploads/{id}/files/{name}");
    let mut request = app.request("POST", &path, None);
    request.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    *request.body_mut() = Body::from(raw.to_owned());
    assert_eq!(app.send(request).await.0, StatusCode::CREATED);
    format!("/api/library/dashboard-files/{id}")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(clippy::expect_used)]
async fn dashboard_file_replace_host_preserves_unresolved_keys_and_links_in_every_syntax() {
    use zdashstitch_core::formats::strict::{yaml_to_string, yaml_value_from_str};

    // The mock inventory for db-two contains only cpu. Saving a native copy
    // must keep io.pending as well and must never consult that inventory.
    let mut script = default_script();
    script.list = json!({"pattern_global":true});
    let app = App::start(script).await;
    let source = json!({"zabbix_export":{"version":"8.0","dashboards":[
        {"name":"db-one","pages":[{"widgets":[
            {"type":"svggraph","fields":[
                {"name":"ds.0.itemids.0","type":"ITEM","value":{"host":"db-one","key":"cpu"}},
                {"name":"ds.0.itemids.1","type":"ITEM","value":{"host":"db-one","key":"io.pending"}},
                {"name":"reference","type":"STRING","value":"ABCDE"}
            ]},
            {"type":"svggraph","x":"1","fields":[
                {"name":"ds.0.hosts.0","type":"STRING","value":"db-one*"},
                {"name":"time_period._reference","type":"STRING","value":"ABCDE._timeperiod"}
            ]},
            {"type":"item","x":"2","fields":[
                {"name":"itemid.0","type":"ITEM","value":{"host":"db-other","key":"cpu"}}
            ]}
        ]}]},
        {"name":"Other dashboard","pages":[{"widgets":[
            {"type":"item","fields":[
                {"name":"itemid.0","type":"ITEM","value":{"host":"db-one","key":"cpu"}}
            ]}
        ]}]}
    ]}});
    let first_graph = "/zabbix_export/dashboards/0/pages/0/widgets/0";
    let mut expected = source.clone();
    for row in 0..2 {
        *expected
            .pointer_mut(&format!("{first_graph}/fields/{row}/value/host"))
            .expect("selected fixture host") = json!("db-two");
    }

    // Compact XML in native canonical element order permits a full byte
    // comparison of the downloaded document, including unprojected values.
    let xml = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<zabbix_export><dashboards><dashboard><name>db-one</name><pages><page><widgets>",
        "<widget><fields>",
        "<field><name>ds.0.itemids.0</name><type>ITEM</type><value><host>db-one</host><key>cpu</key></value></field>",
        "<field><name>ds.0.itemids.1</name><type>ITEM</type><value><host>db-one</host><key>io.pending</key></value></field>",
        "<field><name>reference</name><type>STRING</type><value>ABCDE</value></field>",
        "</fields><type>svggraph</type></widget>",
        "<widget><fields>",
        "<field><name>ds.0.hosts.0</name><type>STRING</type><value>db-one*</value></field>",
        "<field><name>time_period._reference</name><type>STRING</type><value>ABCDE._timeperiod</value></field>",
        "</fields><type>svggraph</type><x>1</x></widget>",
        "<widget><fields>",
        "<field><name>itemid.0</name><type>ITEM</type><value><host>db-other</host><key>cpu</key></value></field>",
        "</fields><type>item</type><x>2</x></widget>",
        "</widgets></page></pages></dashboard>",
        "<dashboard><name>Other dashboard</name><pages><page><widgets><widget><fields>",
        "<field><name>itemid.0</name><type>ITEM</type><value><host>db-one</host><key>cpu</key></value></field>",
        "</fields><type>item</type></widget></widgets></page></pages></dashboard>",
        "</dashboards><version>8.0</version></zabbix_export>",
    );
    let expected_xml = xml.replacen("<host>db-one</host>", "<host>db-two</host>", 2);

    for (extension, raw) in [
        ("json", source.to_string()),
        (
            "yaml",
            yaml_to_string(&source).expect("native YAML fixture"),
        ),
        ("xml", xml.to_owned()),
    ] {
        let filename = format!("panels.{extension}");
        let path = upload_named(&app, &filename, &raw).await;
        let (status, mut edit) = app
            .call("POST", &format!("{path}/inspect"), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::OK, "{extension}: {edit}");
        let widgets = &mut edit["dashboards"][0]["pages"][0]["widgets"];
        assert_eq!(widgets[0]["independent"], false);
        assert_eq!(widgets[1]["independent"], false);
        assert_eq!(widgets[2]["independent"], true);
        assert_eq!(
            widgets[0]["hosts"],
            json!([
                {"host":"db-one","field":"ds.0.itemids.0","supported":true},
                {"host":"db-one","field":"ds.0.itemids.1","supported":true},
            ])
        );
        for host in widgets[0]["hosts"].as_array_mut().expect("direct rows") {
            host["host"] = json!("db-two");
        }
        edit["actions"] =
            json!([{"kind":"replace_host","dashboard":0,"from":"db-one","to":"db-two"}]);

        let path = upload_named(&app, &filename, &raw).await;
        let (status, download) = app.call("POST", &format!("{path}/copy"), Some(edit)).await;
        assert_eq!(status, StatusCode::CREATED, "{extension}: {download}");
        assert_eq!(
            download["display_name"],
            format!("zbx_export_dashboards_edited.{extension}")
        );
        let path = format!(
            "/api/downloads/{}",
            download["id"].as_str().expect("download ID")
        );
        let (status, text) = app.send(app.request("GET", &path, None)).await;
        assert_eq!(status, StatusCode::OK, "{extension}");
        match extension {
            "json" => assert_eq!(
                serde_json::from_str::<Value>(&text).expect("output JSON"),
                expected
            ),
            "yaml" => assert_eq!(yaml_value_from_str(&text).expect("output YAML"), expected),
            "xml" => assert_eq!(text, expected_xml),
            _ => unreachable!("fixture extension"),
        }
    }
    assert!(app.methods().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dashboard_file_roundtrip_resolves_exact_pins_before_writing_fields() {
    let app = App::start(default_script()).await;
    let library = CatalogLibrary::new(app.storage.path().to_owned());
    let template = |key: &str| {
        let export = json!({"zabbix_export":{"version":"8.0","templates":[{"template":"Synthetic",
            "items":[{"name":"Rate","key":key,"value_type":"FLOAT"},{"name":"Status","key":"demo.status","value_type":"TEXT"}],
            "discovery_rules":[{"name":"Discovery","key":"demo.discovery","item_prototypes":[
                {"name":"Prototype","key":"demo.count[{#ID}]"}]}]}]}});
        inspect_template_file("synthetic.json", export.to_string().as_bytes())
            .unwrap_or_else(|| panic!("extension"))
            .unwrap_or_else(|e| panic!("{e}"))
    };
    let v1 = template("demo.rate");
    let pick = |name: &str, key: &str| {
        let m = v1[0]
            .catalog
            .metrics
            .iter()
            .find(|m| m.name == name)
            .unwrap_or_else(|| panic!("missing metric"));
        json!({"catalog_id":v1[0].catalog.catalog_id,"version":1,"metric_id":m.id,"key":key,"host":"Example"})
    };
    let rate = pick("Rate", "demo.rate");
    let status = pick("Status", "demo.status");
    let prototype = pick("Prototype", "demo.count[{#ID}]");
    assert!(library.save(v1).is_ok());
    assert!(library.save(template("demo.other")).is_ok());
    let raw = r#"{"zabbix_export":{"version":"8.0","dashboards":[{"name":"D","pages":[[]]}]}}"#;
    let path = upload(&app, raw).await;
    let (code, mut edit) = app
        .call("POST", &format!("{path}/inspect"), Some(json!({})))
        .await;
    assert_eq!(code, StatusCode::OK);
    edit["actions"] = json!([
        {"kind":"add_metric","dashboard":0,"page":0,"widget":"svggraph","sources":[rate]},
        {"kind":"add_metric","dashboard":0,"page":0,"widget":"item","sources":[status]}
    ]);
    edit["dashboards"][0]["pages"][0]["widgets"] = json!([
        {"name":"Graph","widget_type":"svggraph","x":0,"y":0,"w":36,"h":6,"independent":true,
         "legend":{"visible":true,"statistics":true,"aggregation":false,"variable":true,"rows":4,"columns":2},
         "gaps":[{"dataset":0,"mode":"last_known","draw_type":"staircase",
            "style":{"width":1,"transparency":5,"fill":8,"stacked":true,"axis":"left","colors":[{"row":0,"value":"CD701F"}],
                     "aggregate_function":"sum","aggregate_interval":"5m","aggregate_grouping":"dataset","approximation":"max"}}],
         "hosts":[{"host":"Example","field":"ds.0.itemids.0","supported":true}]},
        {"name":"State","widget_type":"item","x":36,"y":0,"w":12,"h":4,"independent":true,
         "hosts":[{"host":"Example","field":"itemid.0","supported":true}]}
    ]);
    for (widget, setting, status) in [
        (
            0,
            json!({"dataset":0,"mode":"none","style":{"width":1,"transparency":5,"axis":"both","colors":[]}}),
            StatusCode::BAD_REQUEST,
        ),
        (
            0,
            json!({"dataset":0,"mode":"none","style":{"width":11,"transparency":5,"axis":"left","colors":[{"row":0,"value":"123456"}]}}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            0,
            json!({"dataset":0,"mode":"none","draw_type":"invalid"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            1,
            json!({"dataset":0,"mode":"none","draw_type":"bar"}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            0,
            json!({"dataset":1,"mode":"zero"}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            1,
            json!({"dataset":0,"mode":"zero"}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            0,
            json!({"dataset":0,"mode":"future"}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let mut wrong = edit.clone();
        wrong["dashboards"][0]["pages"][0]["widgets"][widget]["gaps"] = json!([setting]);
        let path = upload(&app, raw).await;
        assert_eq!(
            app.call("POST", &format!("{path}/copy"), Some(wrong))
                .await
                .0,
            status
        );
    }
    for (field, value) in [
        ("aggregate_interval", "0s"),
        ("aggregate_interval", "26y"),
        ("approximation", "all"),
        ("aggregate_function", "none"),
    ] {
        let mut wrong = edit.clone();
        wrong["dashboards"][0]["pages"][0]["widgets"][0]["gaps"][0]["style"][field] = json!(value);
        let path = upload(&app, raw).await;
        assert_eq!(
            app.call("POST", &format!("{path}/copy"), Some(wrong))
                .await
                .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    for (field, value) in [("rows", 0), ("columns", 5)] {
        let mut wrong = edit.clone();
        wrong["dashboards"][0]["pages"][0]["widgets"][0]["legend"][field] = json!(value);
        let path = upload(&app, raw).await;
        assert_eq!(
            app.call("POST", &format!("{path}/copy"), Some(wrong))
                .await
                .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let mut stale = rate.clone();
    stale["version"] = json!(2);
    let mut forged = rate.clone();
    forged["key"] = json!("demo.other");
    for (bad, expected) in [
        (stale, StatusCode::UNPROCESSABLE_ENTITY),
        (forged, StatusCode::UNPROCESSABLE_ENTITY),
        (prototype, StatusCode::UNPROCESSABLE_ENTITY),
        (status, StatusCode::UNPROCESSABLE_ENTITY),
        (
            json!({"host":"Example","key":"demo.rate"}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let mut wrong = edit.clone();
        wrong["actions"][0]["sources"][0] = bad;
        let path = upload(&app, raw).await;
        assert_eq!(
            app.call("POST", &format!("{path}/copy"), Some(wrong))
                .await
                .0,
            expected
        );
    }
    let mut sources = vec![rate.clone()];
    let mut hosts = vec![edit["dashboards"][0]["pages"][0]["widgets"][0]["hosts"][0].clone()];
    let palette = edit["series_palette"]
        .as_array()
        .unwrap_or_else(|| panic!("series palette"));
    let mut colors = vec![];
    for row in 0..50 {
        let host = format!("Example{row}");
        let mut source = rate.clone();
        source["host"] = json!(host);
        source["dataset"] = json!(1);
        sources.push(source);
        hosts.push(json!({"host":host,"field":format!("ds.1.itemids.{row}"),"supported":true}));
        colors.push(json!({"row":row,"value":palette[(row + 1) % palette.len()]}));
    }
    edit["actions"][0]["sources"] = json!(sources);
    let graph = &mut edit["dashboards"][0]["pages"][0]["widgets"][0];
    graph["hosts"] = json!(hosts);
    graph["gaps"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("graph data sets"))
        .push(json!({
            "dataset":1,"mode":"none",
            "style":{"width":1,"transparency":5,"axis":"left","colors":colors}
        }));
    let path = upload(&app, raw).await;
    let (code, download) = app.call("POST", &format!("{path}/copy"), Some(edit)).await;
    assert_eq!(code, StatusCode::CREATED);
    let path = format!(
        "/api/downloads/{}",
        download["id"].as_str().unwrap_or_default()
    );
    let (code, text) = app.send(app.request("GET", &path, None)).await;
    assert_eq!(code, StatusCode::OK);
    let result: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}"));
    let widgets = &result["zabbix_export"]["dashboards"][0]["pages"][0]["widgets"];
    assert_eq!(widgets[0]["fields"][2]["value"], "CD701F");
    assert_eq!(
        widgets[0]["fields"][1]["value"],
        json!({"host":"Example","key":"demo.rate"})
    );
    let graph_fields = widgets[0]["fields"]
        .as_array()
        .unwrap_or_else(|| panic!("graph fields"));
    assert!(graph_fields.contains(&json!({"type":"INTEGER","name":"ds.0.type","value":"2"})));
    assert!(
        graph_fields
            .contains(&json!({"type":"STRING","name":"ds.0.aggregate_interval","value":"5m"}))
    );
    for (name, value) in [
        ("ds.0.aggregate_function", "5"),
        ("ds.0.aggregate_grouping", "1"),
        ("ds.0.approximation", "4"),
        ("ds.0.fill", "8"),
        ("ds.0.stacked", "1"),
        ("legend_lines", "4"),
        ("legend_columns", "2"),
        ("legend_statistic", "1"),
        ("legend_lines_mode", "1"),
    ] {
        assert!(graph_fields.contains(&json!({"type":"INTEGER","name":name,"value":value})));
    }
    assert!(graph_fields.contains(&json!({
        "type":"INTEGER","name":"ds.0.missingdatafunc","value":"3"
    })));
    assert_eq!(
        graph_fields.iter().filter(|f| f["type"] == "ITEM").count(),
        51
    );
    assert!(graph_fields.contains(&json!({
        "type":"ITEM","name":"ds.1.itemids.49","value":{"host":"Example49","key":"demo.rate"}
    })));
    assert_eq!(
        widgets[1]["fields"][0]["value"],
        json!({"host":"Example","key":"demo.status"})
    );
    assert!(!text.contains("catalog_id") && !text.contains("metric_id"));
    assert!(app.methods().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dashboard_file_roundtrip_is_local_bound_and_lossless() {
    let app = App::start(default_script()).await;
    let original = json!({"zabbix_export":{"version":"8.0","dashboards":[
        {"name":"DB","pages":[{"widgets":[{"type":"future","fields":[{"type":"STRING","name":"example","value":RAW_MARKER}]}]}]},
        {"name":"Other","pages":[{"name":"Keep"}]}
    ]}});
    let raw = original.to_string();
    let path = format!("{}/inspect", upload(&app, &raw).await);
    let mut forged = app.request("POST", &path, Some("{}"));
    forged.headers_mut().remove(CSRF_HEADER);
    assert_eq!(app.send(forged).await.0, StatusCode::FORBIDDEN);
    let (status, mut edit) = app.call("POST", &path, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{edit}");
    assert!(!edit.to_string().contains(RAW_MARKER));
    assert_ne!(
        app.call("POST", &path, Some(json!({}))).await.0,
        StatusCode::OK
    );
    edit["dashboards"][0]["name"] = json!("Pilot");
    edit["dashboards"][0]["pages"][0]["widgets"][0]["x"] = json!(11);

    let wrong = upload(&app, &raw.replace(RAW_MARKER, "changed")).await;
    assert_eq!(
        app.call("POST", &format!("{wrong}/copy"), Some(edit.clone()))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let path = upload(&app, &raw).await;
    let (status, download) = app.call("POST", &format!("{path}/copy"), Some(edit)).await;
    assert_eq!(status, StatusCode::CREATED, "{download}");
    assert_eq!(
        download["display_name"],
        "zbx_export_dashboards_edited.json"
    );
    let path = format!(
        "/api/downloads/{}",
        download["id"]
            .as_str()
            .unwrap_or_else(|| panic!("download ID"))
    );
    let (status, text) = app.send(app.request("GET", &path, None)).await;
    assert_eq!(status, StatusCode::OK);
    let mut expected = original;
    expected["zabbix_export"]["dashboards"][0]["name"] = json!("Pilot");
    expected["zabbix_export"]["dashboards"][0]["pages"][0]["widgets"][0]["x"] = json!("11");
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap_or_else(|e| panic!("native JSON: {e}")),
        expected
    );
    assert_ne!(
        app.send(app.request("GET", &path, None)).await.0,
        StatusCode::OK
    );
    assert!(app.methods().is_empty());
}
