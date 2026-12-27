// SPDX-License-Identifier: MIT OR Apache-2.0

use serde_json::{Value, json};
use zdashstitch_template_import::{
    ExportSyntax::{Json, Xml, Yaml},
    dashboard_file::{FileAction, apply_edits, inspect},
};

fn replace(target: &str) -> FileAction {
    FileAction::ReplaceHost {
        dashboard: 0,
        from: "synthetic".into(),
        to: target.into(),
    }
}

#[test]
fn host_and_graph_keep_their_shape_and_do_not_rewrite_a_graph_name()
-> Result<(), Box<dyn std::error::Error>> {
    let mut doc = json!({"zabbix_export":{"version":"8.0","dashboards":[{"name":"A","pages":[
        {"widgets":[
            {"type":"hostcard","fields":[{"type":"HOST","name":"hostid.0","value":{"host":"synthetic"}}]},
            {"type":"graph","x":"1","fields":[{"type":"GRAPH","name":"graphid.0","value":{"host":"synthetic","name":"synthetic"}}]},
            {"type":"problems","x":"2","fields":[{"type":"HOST","name":"hostids.0","value":{"host":"Synthetic"}}]}
        ]}
    ]}]}});
    let input = serde_json::to_vec(&doc)?;
    let mut view = inspect(&input, Json)?;
    let widgets = &mut doc["zabbix_export"]["dashboards"][0]["pages"][0]["widgets"];
    for (i, w) in view[0].pages[0].widgets.iter_mut().take(2).enumerate() {
        assert!(w.hosts[0].supported);
        w.hosts[0].host = "Pilot".into();
        widgets[i]["fields"][0]["value"]["host"] = json!("Pilot");
    }
    let output = apply_edits(&input, Json, &view, &[replace("Pilot")])?;
    assert_eq!(serde_json::from_slice::<Value>(&output)?, doc);
    Ok(())
}

#[test]
fn replace_in_stock_formats_retains_key_and_untouched_page()
-> Result<(), Box<dyn std::error::Error>> {
    for (syntax, bytes) in [
        (
            Json,
            include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.json")
                .as_slice(),
        ),
        (
            Yaml,
            include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.yaml")
                .as_slice(),
        ),
        (
            Xml,
            include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.xml")
                .as_slice(),
        ),
    ] {
        let mut view = inspect(bytes, syntax)?;
        let host = &mut view[0].pages[0].widgets[1].hosts[0];
        assert_eq!(host.host, "synthetic");
        assert!(host.supported);
        host.host = "Pilot-2".into();
        assert!(apply_edits(bytes, syntax, &view, &[]).is_err());
        let target = apply_edits(bytes, syntax, &view, &[replace("Pilot-2")])?;
        assert_eq!(inspect(&target, syntax)?, view);
        assert!(std::str::from_utf8(&target)?.contains("example.count[1]"));
        for bad in [
            "",
            "synthetic",
            " pilot",
            "pilot*",
            "{HOST.NAME}",
            "a/b",
            "a\nb",
            &"x".repeat(129),
        ] {
            assert!(apply_edits(bytes, syntax, &view, &[replace(bad)]).is_err());
        }
    }
    Ok(())
}

#[test]
fn exact_replacement_covers_every_page_but_never_strings_or_other_dashboards()
-> Result<(), Box<dyn std::error::Error>> {
    let page = json!({"name":"synthetic","widgets":[{"type":"item","name":"synthetic","fields":[
        {"type":"STRING","name":"description","value":"synthetic"},
        {"type":"ITEM","name":"itemid.0","value":{"host":"synthetic","key":"example[synthetic]"}}
    ]},{"type":"svggraph","x":"1","fields":[{"type":"STRING","name":"ds.0.hosts.0","value":"synthetic*"}]}]});
    let mut doc = json!({"zabbix_export":{"version":"8.0","dashboards":[{"name":"A","pages":[page,page]},{"name":"B","pages":[page]}]}});
    let input = serde_json::to_vec(&doc)?;
    let mut view = inspect(&input, Json)?;
    for (i, p) in view[0].pages.iter_mut().enumerate() {
        p.widgets[0].hosts[0].host = "Pilot".into();
        doc["zabbix_export"]["dashboards"][0]["pages"][i]["widgets"][0]["fields"][1]["value"]["host"] =
            json!("Pilot");
    }
    let output = apply_edits(&input, Json, &view, &[replace("Pilot")])?;
    assert_eq!(serde_json::from_slice::<Value>(&output)?, doc);
    for kind in ["future", "tophosts", "clock"] {
        let mut raw: Value = serde_json::from_slice(&input)?;
        let widget = &mut raw["zabbix_export"]["dashboards"][0]["pages"][1]["widgets"][0];
        widget["type"] = json!(kind);
        if kind == "clock" {
            widget["fields"][1]["name"] = json!("unknown");
        }
        let input = serde_json::to_vec(&raw)?;
        let mut v = inspect(&input, Json)?;
        assert!(!v[0].pages[1].widgets[0].hosts[0].supported);
        for p in &mut v[0].pages {
            p.widgets[0].hosts[0].host = "Pilot".into();
        }
        assert!(apply_edits(&input, Json, &v, &[replace("Pilot")]).is_err());
    }
    Ok(())
}
