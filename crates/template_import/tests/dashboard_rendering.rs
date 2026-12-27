// SPDX-License-Identifier: MIT OR Apache-2.0
use serde_json::{Value, json};
use zdashstitch_template_import::{
    ExportSyntax::{Json, Xml, Yaml},
    dashboard_file::{Aggregate, Approximation, DrawType, Legend, edited_copy, inspect},
};

#[test]
fn graph_and_dataset_options_round_trip() -> Result<(), Box<dyn std::error::Error>> {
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
        let widgets = &mut edits[0].pages[0].widgets;
        assert!(widgets[0].legend.is_none());
        assert_eq!(widgets[1].legend, Some(Legend::default()));
        let mut current = bytes.to_vec();
        for (draw, stacked, fill, size) in [
            (DrawType::Line, true, 10, 3),
            (DrawType::Points, false, 10, 1),
            (DrawType::Staircase, true, 0, 10),
            (DrawType::Bar, true, 0, 10),
        ] {
            let w = &mut edits[0].pages[0].widgets[1];
            w.legend = Some(Legend {
                visible: draw != DrawType::Points,
                statistics: stacked,
                aggregation: true,
                variable: true,
                rows: 10,
                columns: 1,
            });
            let ds = &mut w.gaps[0];
            ds.draw_type = draw;
            ds.style.stacked = stacked;
            if stacked && draw == DrawType::Bar {
                ds.style.aggregate_function = Aggregate::Avg;
            }
            ds.style.fill = fill;
            ds.style.point_size = size;
            current = edited_copy(&current, syntax, &edits)?;
            assert_eq!(inspect(&current, syntax)?, edits);
            assert_eq!(edited_copy(&current, syntax, &edits)?, current);
        }
        let text = std::str::from_utf8(&current)?;
        for name in [
            "ds.0.fill",
            "ds.0.pointsize",
            "ds.0.stacked",
            "ds.0.aggregate_function",
            "legend_lines_mode",
            "legend_columns",
        ] {
            assert_eq!(text.matches(name).count(), 1);
        }
    }
    Ok(())
}

#[test]
fn invalid_options_cannot_be_injected() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.json");
    let clean = inspect(bytes, Json)?;
    for (fill, size, stacked) in [(11, 1, false), (0, 0, false), (10, 11, false), (3, 3, true)] {
        let mut edits = clean.clone();
        let ds = &mut edits[0].pages[0].widgets[1].gaps[0];
        ds.draw_type = DrawType::Points;
        ds.style.fill = fill;
        ds.style.point_size = size;
        ds.style.stacked = stacked;
        assert!(edited_copy(bytes, Json, &edits).is_err());
    }
    for (widget, rows, columns) in [(0, 1, 1), (1, 0, 4), (1, 11, 4), (1, 1, 0), (1, 1, 5)] {
        let mut edits = clean.clone();
        edits[0].pages[0].widgets[widget].legend = Some(Legend {
            rows,
            columns,
            ..Default::default()
        });
        assert!(edited_copy(bytes, Json, &edits).is_err());
    }
    Ok(())
}

#[test]
fn stacked_bars_keep_custom_aggregation_and_opaque_fields() -> Result<(), Box<dyn std::error::Error>>
{
    for (aggregation, expected) in [("0", "3"), ("4", "4")] {
        let doc = json!({"zabbix_export":{"version":"8.0","dashboards":[{"name":"Chart","pages":[{"widgets":[{"type":"svggraph","fields":[
          {"type":"STRING","name":"ds.0.items.0","value":"CPU*"},
          {"type":"INTEGER","name":"ds.0.aggregate_function","value":aggregation},
          {"type":"INTEGER","name":"ds.0.approximation","value":"7"},
          {"type":"STRING","name":"ds.0.aggregate_interval","value":"30s"},
          {"type":"INTEGER","name":"legend_lines","value":"2"},
          {"type":"INTEGER","name":"legend_lines","value":"3"},
          {"type":"STRING","name":"ds.1.items.0","value":"RAM*"},
          {"type":"INTEGER","name":"ds.1.pointsize","value":"11"}
        ]}]}]}]}});
        let bytes = serde_json::to_vec(&doc)?;
        let mut edits = inspect(&bytes, Json)?;
        let w = &mut edits[0].pages[0].widgets[0];
        assert!(w.legend.is_none());
        assert_eq!(w.gaps.len(), 1);
        w.gaps[0].draw_type = DrawType::Bar;
        w.gaps[0].style.stacked = true;
        // The editor must send the resolved selections. Never silently
        // accept a forged incompatible approximation or absent function.
        assert!(edited_copy(&bytes, Json, &edits).is_err());
        let style = &mut edits[0].pages[0].widgets[0].gaps[0].style;
        style.approximation = Approximation::Avg;
        if style.aggregate_function == Aggregate::None {
            style.aggregate_function = Aggregate::Avg;
        }
        let copy: Value = serde_json::from_slice(&edited_copy(&bytes, Json, &edits)?)?;
        let path = "/zabbix_export/dashboards/0/pages/0/widgets/0/fields";
        let fields = copy.pointer(path).ok_or("missing fields")?;
        assert_eq!(fields[1]["value"], expected);
        assert_eq!(fields[2]["value"], "2");
        for index in 3..8 {
            assert_eq!(
                fields[index],
                doc.pointer(path).ok_or("missing source")?[index]
            );
        }
        edits[0].pages[0].widgets[0].legend = Some(Legend::default());
        assert!(edited_copy(&bytes, Json, &edits).is_err());
    }
    Ok(())
}
