// SPDX-License-Identifier: MIT OR Apache-2.0

use serde_json::{Value, json};
use zdashstitch_template_import::{
    ExportSyntax::{Json, Xml, Yaml},
    dashboard_file::{DrawType, GapMode, GapSetting, edited_copy, inspect},
};

#[test]
fn edit_missing_data_in_all_native_formats() -> Result<(), Box<dyn std::error::Error>> {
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
        let mut edits = inspect(bytes, syntax)?;
        assert_eq!(edited_copy(bytes, syntax, &edits)?, bytes);
        assert!(edits[0].pages[0].widgets[0].gaps.is_empty());
        assert_eq!(
            edits[0].pages[0].widgets[1].gaps,
            vec![GapSetting {
                style: Default::default(),
                dataset: 0,
                draw_type: DrawType::Line,
                mode: GapMode::None
            }]
        );
        let mut current = bytes.to_vec();
        for mode in [
            GapMode::Connected,
            GapMode::Zero,
            GapMode::LastKnown,
            GapMode::None,
        ] {
            edits[0].pages[0].widgets[1].gaps[0].mode = mode;
            current = edited_copy(&current, syntax, &edits)?;
            assert_eq!(inspect(&current, syntax)?, edits);
            assert_eq!(
                std::str::from_utf8(&current)?
                    .matches("ds.0.missingdatafunc")
                    .count(),
                1
            );
            assert_eq!(edited_copy(&current, syntax, &edits)?, current);
        }
        edits[0].pages[0].widgets[1].gaps[0].mode = GapMode::LastKnown;
        for draw_type in [
            DrawType::Points,
            DrawType::Bar,
            DrawType::Staircase,
            DrawType::Line,
        ] {
            edits[0].pages[0].widgets[1].gaps[0].draw_type = draw_type;
            current = edited_copy(&current, syntax, &edits)?;
            assert_eq!(inspect(&current, syntax)?, edits);
            let text = std::str::from_utf8(&current)?;
            assert_eq!(text.matches("ds.0.type").count(), 1);
            assert_eq!(text.matches("ds.0.missingdatafunc").count(), 1);
            assert_eq!(edited_copy(&current, syntax, &edits)?, current);
        }
    }
    Ok(())
}

#[test]
fn edits_are_scoped_to_known_data_sets() -> Result<(), Box<dyn std::error::Error>> {
    let field = |name: &str, value: &str| json!({"type":"INTEGER","name":name,"value":value});
    let source = |n| json!({"type":"STRING","name":format!("ds.{n}.items.0"),"value":"CPU*"});
    let mut doc = json!({"zabbix_export":{"version":"8.0","dashboards":[{"name":"Example","pages":[{
        "widgets":[{"type":"svggraph","fields":[
            source(1), field("ds.1.type","2"), field("ds.1.missingdatafunc","1"),
            source(0), field("ds.0.missingdatafunc","3"),
            source(2), field("ds.2.type","1"), source(3), field("ds.3.type","3"),
            source(4), field("ds.4.missingdatafunc","9"),
            source(5), field("ds.5.missingdatafunc","1"), field("ds.5.missingdatafunc","2"),
            source(6), {"type":"STRING","name":"ds.6.missingdatafunc","value":"1"},
            field("ds.7.missingdatafunc","1"),
            source(8), field("ds.8.type","4"),
            source(9), field("ds.9.type","0"), field("ds.9.type","2"),
            source(10), {"type":"STRING","name":"ds.10.type","value":"1"},
            {"type":"STRING","name":"time_period._reference","value":"ABCDE._timeperiod"}
        ]}]
    }]}]}});
    let bytes = serde_json::to_vec(&doc)?;
    let mut edits = inspect(&bytes, Json)?;
    let gaps = &mut edits[0].pages[0].widgets[0].gaps;
    assert_eq!(
        *gaps,
        vec![
            GapSetting {
                style: Default::default(),
                dataset: 0,
                draw_type: DrawType::Line,
                mode: GapMode::LastKnown
            },
            GapSetting {
                style: Default::default(),
                dataset: 1,
                draw_type: DrawType::Staircase,
                mode: GapMode::Connected
            },
            GapSetting {
                style: Default::default(),
                dataset: 2,
                draw_type: DrawType::Points,
                mode: GapMode::None
            },
            GapSetting {
                style: Default::default(),
                dataset: 3,
                draw_type: DrawType::Bar,
                mode: GapMode::None
            },
        ]
    );
    gaps[1].mode = GapMode::Zero;
    gaps[2].draw_type = DrawType::Bar;
    doc["zabbix_export"]["dashboards"][0]["pages"][0]["widgets"][0]["fields"][6]["value"] =
        json!("3");
    doc["zabbix_export"]["dashboards"][0]["pages"][0]["widgets"][0]["fields"][2]["value"] =
        json!("2");
    let result: Value = serde_json::from_slice(&edited_copy(&bytes, Json, &edits)?)?;
    assert_eq!(result, doc);
    for id in [0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 42] {
        edits[0].pages[0].widgets[0].gaps[1].dataset = id;
        assert!(edited_copy(&bytes, Json, &edits).is_err());
    }
    edits[0].pages[0].widgets[0].gaps.pop();
    assert!(edited_copy(&bytes, Json, &edits).is_err());
    Ok(())
}
