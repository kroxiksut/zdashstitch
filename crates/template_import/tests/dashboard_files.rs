// SPDX-License-Identifier: MIT OR Apache-2.0

use zdashstitch_template_import::{
    ExportSyntax::{Json, Xml, Yaml},
    dashboard_file::{edited_copy, inspect},
};

const YAML: &str = r#"zabbix_export:
  version: '8.0'
  dashboards:
    - name: 'DB'
      pages:
        - widgets:
            - type: svggraph
              width: '12'
              fields:
                - type: ITEM
                  name: ds.0.itemids.0
                  value:
                    host: synthetic
                    key: 'example.count[1]'
            - type: future_widget
              x: '30'
              future_setting: '0042'
    - name: 'Other'
      pages:
        - name: 'Unchanged'
"#;

const JSON: &str = r#"{"zabbix_export":{"version":"8.0","dashboards":[{"name":"DB","pages":[{"widgets":[{"type":"svggraph","width":"12","fields":[{"type":"ITEM","name":"ds.0.itemids.0","value":{"host":"synthetic","key":"example.count[1]"}}]},{"type":"future_widget","x":"30","future_setting":"0042"}]}]},{"name":"Other","pages":[{"name":"Unchanged"}]}]}}"#;

const XML: &str = r#"<zabbix_export><version>8.0</version><dashboards>
<dashboard><name>DB</name><pages><page><widgets>
<widget><type>svggraph</type><width>12</width><fields><field><type>ITEM</type><name>ds.0.itemids.0</name><value><host>synthetic</host><key>example.count[1]</key></value></field></fields></widget>
<widget><type>future_widget</type><x>30</x><future_setting>0042</future_setting></widget>
</widgets></page></pages></dashboard>
<dashboard><name>Other</name><pages><page><name>Unchanged</name></page></pages></dashboard>
</dashboards></zabbix_export>"#;

// Synthetic input serialized by the stock 8.0.0 PHP export writers.
#[test]
fn native_8_0_0_writer_files_reopen_after_editing() -> Result<(), Box<dyn std::error::Error>> {
    let mut baseline = None;
    for (syntax, source) in [
        (
            Yaml,
            include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.yaml")
                .as_slice(),
        ),
        (
            Json,
            include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.json")
                .as_slice(),
        ),
        (
            Xml,
            include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.xml")
                .as_slice(),
        ),
    ] {
        let mut edits = inspect(source, syntax)?;
        assert_eq!(baseline.get_or_insert_with(|| edits.clone()), &edits);
        edits[0].name = "Pilot & DB".to_owned();
        edits[0].auto_start = true;
        edits[0].pages[0].display_period = 60;
        edits[0].pages[0].name = "2026-01-02".to_owned();
        edits[0].pages[0].widgets[0].name = "001".to_owned();
        edits[0].pages[0].widgets[1].x = 20;
        let copy = edited_copy(source, syntax, &edits)?;
        assert_eq!(inspect(&copy, syntax)?, edits);
    }
    Ok(())
}

#[test]
fn edits_keep_other_dashboards_references_defaults_and_unknown_widgets()
-> Result<(), Box<dyn std::error::Error>> {
    let mut views = inspect(JSON.as_bytes(), Json)?;
    assert_eq!(views[0].display_period, 30);
    assert!(!views[0].auto_start);
    assert_eq!(views[0].pages[0].display_period, 0);
    let original = views.clone();
    views[0].auto_start = true;
    views[0].name = "DB <&> Пилот".into();
    views[0].display_period = 120;
    views[0].pages[0].name = "001".into();
    views[0].pages[0].display_period = 60;
    views[0].pages[0].widgets[0].name = "График".into();
    views[0].pages[0].widgets[0].x = 5;
    views[0].pages[0].widgets[0].w = 24;
    for (syntax, source) in [(Json, JSON), (Yaml, YAML), (Xml, XML)] {
        assert_eq!(inspect(source.as_bytes(), syntax)?, original);
        assert_eq!(
            edited_copy(source.as_bytes(), syntax, &original)?,
            source.as_bytes()
        );
        let copy = edited_copy(source.as_bytes(), syntax, &views)?;
        assert_eq!(inspect(&copy, syntax)?, views);
        let text = std::str::from_utf8(&copy)?;
        for value in [
            "example.count[1]",
            "synthetic",
            "0042",
            "ds.0.itemids.0",
            "Unchanged",
        ] {
            assert!(text.contains(value), "{syntax:?}: {value}");
        }
        if syntax == Json {
            let old: serde_json::Value = serde_json::from_str(JSON)?;
            let new: serde_json::Value = serde_json::from_slice(&copy)?;
            for path in [
                "/zabbix_export/dashboards/1",
                "/zabbix_export/dashboards/0/pages/0/widgets/1",
                "/zabbix_export/dashboards/0/pages/0/widgets/0/fields",
            ] {
                assert_eq!(new.pointer(path), old.pointer(path));
            }
        }
    }
    Ok(())
}

#[test]
fn native_empty_pages_can_be_named_without_materializing_their_neighbours()
-> Result<(), Box<dyn std::error::Error>> {
    for (syntax, source) in [
        (
            Json,
            r#"{"zabbix_export":{"version":"8.0","dashboards":[{"name":"Blank","pages":[[],[]]}]}}"#,
        ),
        (
            Yaml,
            "zabbix_export:\n  version: '8.0'\n  dashboards:\n    - name: Blank\n      pages: [{}, {}]\n",
        ),
        (
            Xml,
            "<zabbix_export><version>8.0</version><dashboards><dashboard><name>Blank</name><pages><page/><page/></pages></dashboard></dashboards></zabbix_export>",
        ),
    ] {
        let mut view = inspect(source.as_bytes(), syntax)?;
        view[0].pages[0].name = "Edited".into();
        let copy = edited_copy(source.as_bytes(), syntax, &view)?;
        assert_eq!(inspect(&copy, syntax)?, view);
        if syntax == Json {
            let result: serde_json::Value = serde_json::from_slice(&copy)?;
            assert_eq!(
                result["zabbix_export"]["dashboards"][0]["pages"][1],
                serde_json::json!([])
            );
        }
    }
    Ok(())
}

#[test]
fn rejects_mixed_files_malformed_inputs_and_unsupported_versions() {
    for s in [
        JSON.replace("8.0", "7.4"),
        JSON.replace("\"dashboards\":", "\"templates\":[],\"dashboards\":"),
        JSON.replace("\"DB\"", "\"Other\""),
        JSON.replace("\"DB\"", "\"DB\",\"name\":\"X\""),
        JSON.replace("\"12\"", "\"99999999999\""),
    ] {
        assert!(inspect(s.as_bytes(), Json).is_err());
    }
    for s in [
        format!("<!DOCTYPE zabbix_export>{XML}"),
        XML.replace("<name>DB</name>", "<name>X</name><name>Y</name>"),
        XML.replace("<page>", "<page bogus='true'>"),
    ] {
        assert!(inspect(s.as_bytes(), Xml).is_err());
    }
    for s in [
        YAML.replace("'DB'", "&alias 'DB'"),
        format!("{YAML}---\n{YAML}"),
        YAML.replace("name: 'DB'", "name: 'DB'\n      name: 'Other'"),
    ] {
        assert!(inspect(s.as_bytes(), Yaml).is_err());
    }
}

#[test]
fn rejects_changes_to_cardinality_type_invalid_periods_and_geometry()
-> Result<(), Box<dyn std::error::Error>> {
    let original = inspect(JSON.as_bytes(), Json)?;
    let fails = |v: &[_]| assert!(edited_copy(JSON.as_bytes(), Json, v).is_err());
    fails(&original[..1]);
    let mut v = original.clone();
    v[0].pages[0].widgets.pop();
    fails(&v);
    let mut v = original.clone();
    v[0].pages[0].widgets[0].widget_type = "clock".into();
    fails(&v);
    let mut v = original.clone();
    v[0].display_period = 0;
    fails(&v);
    for x in [19, 30, 61, u32::MAX] {
        let mut v = original.clone();
        v[0].pages[0].widgets[0].x = x;
        fails(&v);
    }
    Ok(())
}
