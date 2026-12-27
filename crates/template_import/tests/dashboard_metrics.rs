// SPDX-License-Identifier: MIT OR Apache-2.0

use zdashstitch_template_import::{
    ExportSyntax::{Json, Xml, Yaml},
    dashboard_file::{
        COLORS, FileAction, GapMode, GapSetting, GraphStyle, HostReference, ItemSource,
        MetricWidget, SeriesColor, WidgetView, apply_edits, inspect,
    },
};

fn source(host: &str) -> ItemSource {
    ItemSource {
        dataset: 0,
        host: host.into(),
        key: "example.db[active,1]".into(),
    }
}

fn add(widget: MetricWidget, sources: Vec<ItemSource>) -> FileAction {
    FileAction::AddMetric {
        dashboard: 1,
        page: 0,
        widget,
        sources,
    }
}

fn widget(graph: bool) -> WidgetView {
    let hosts = if graph {
        vec![("First", "ds.0.itemids.0"), ("Second", "ds.0.itemids.1")]
    } else {
        vec![("Second", "itemid.0")]
    };
    WidgetView {
        legend: graph.then(Default::default),
        name: "DB <&> тест".into(),
        independent: true,
        gaps: if graph {
            vec![GapSetting {
                dataset: 0,
                style: GraphStyle {
                    colors: vec![
                        SeriesColor {
                            row: Some(0),
                            value: "1A7C11".into(),
                        },
                        SeriesColor {
                            row: Some(1),
                            value: "2774A4".into(),
                        },
                    ],
                    ..Default::default()
                },
                draw_type: Default::default(),
                mode: GapMode::None,
            }]
        } else {
            vec![]
        },
        widget_type: if graph { "svggraph" } else { "item" }.into(),
        hosts: hosts
            .into_iter()
            .map(|(host, field)| HostReference {
                host: host.into(),
                field: field.into(),
                supported: true,
            })
            .collect(),
        x: if graph { 0 } else { 36 },
        y: 0,
        w: if graph { 36 } else { 12 },
        h: if graph { 6 } else { 4 },
    }
}

#[test]
fn catalog_graph_and_value_survive_reopen_and_replace_host()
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
        let mut v = inspect(bytes, syntax)?;
        v[1].pages[0].widgets = vec![widget(true), widget(false)];
        let actions = [
            add(
                MetricWidget::Svggraph,
                vec![source("First"), source("Second")],
            ),
            add(MetricWidget::Item, vec![source("Second")]),
        ];
        let copy = apply_edits(bytes, syntax, &v, &actions)?;
        assert_eq!(inspect(&copy, syntax)?, v);
        let text = std::str::from_utf8(&copy)?;
        assert_eq!(text.matches("example.db[active,1]").count(), 3);
        for field in [
            "ds.0.dataset_type",
            "ds.0.color.0",
            "ds.0.color.1",
            "ds.0.itemids.1",
            "itemid.0",
        ] {
            assert!(text.contains(field));
        }
        let widgets = &mut v[1].pages[0].widgets;
        widgets[0].hosts[1].host = "Pilot".into();
        widgets[1].hosts[0].host = "Pilot".into();
        let change = FileAction::ReplaceHost {
            dashboard: 1,
            from: "Second".into(),
            to: "Pilot".into(),
        };
        let result = apply_edits(&copy, syntax, &v, &[change])?;
        assert_eq!(inspect(&result, syntax)?, v);
        assert!(!std::str::from_utf8(&result)?.contains("Second"));
    }
    Ok(())
}

#[test]
fn nested_series_keep_local_indices_and_global_color_order()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes = include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.json");
    let mut v = inspect(bytes, Json)?;
    let mut w = widget(true);
    let mut gap = w.gaps[0].clone();
    gap.dataset = 1;
    gap.style.colors = vec![SeriesColor {
        row: Some(0),
        value: "F63100".into(),
    }];
    gap.mode = GapMode::Zero;
    w.gaps.push(gap);
    w.hosts.push(HostReference {
        host: "Third".into(),
        field: "ds.1.itemids.0".into(),
        supported: true,
    });
    v[1].pages[0].widgets = vec![w];
    let save = |indices: [u16; 3]| {
        let sources = indices
            .into_iter()
            .zip(["First", "Second", "Third"])
            .map(|(dataset, host)| ItemSource {
                dataset,
                ..source(host)
            })
            .collect();
        apply_edits(bytes, Json, &v, &[add(MetricWidget::Svggraph, sources)])
    };
    let copy = save([0, 0, 1])?;
    assert_eq!(inspect(&copy, Json)?, v);
    let raw: serde_json::Value = serde_json::from_slice(&copy)?;
    let fields = &raw["zabbix_export"]["dashboards"][1]["pages"][0]["widgets"][0]["fields"];
    assert_eq!(fields[5]["name"], "ds.1.dataset_type");
    assert_eq!(fields[6]["value"]["host"], "Third");
    assert_eq!(fields[7]["name"], "ds.1.color.0");
    assert_eq!(fields[7]["value"], "F63100");
    for bad in [[1, 1, 1], [0, 0, 2], [0, 1, 0], [0, 0, u16::MAX]] {
        assert!(save(bad).is_err());
    }
    Ok(())
}

#[test]
fn graph_roundtrip_keeps_rows_beyond_palette_and_display_budget()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes = include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.json");
    for (count, split) in [(16, 16), (17, 16), (50, 25), (51, 51), (51, 25)] {
        let mut v = inspect(bytes, Json)?;
        let mut w = widget(true);
        w.hosts.clear();
        w.gaps.clear();
        let mut sources = Vec::new();
        for (dataset, range) in [(0, 0..split), (1, split..count)] {
            if range.is_empty() {
                continue;
            }
            let mut gap = GapSetting {
                dataset,
                style: GraphStyle::default(),
                draw_type: Default::default(),
                mode: GapMode::None,
            };
            for (row, index) in range.enumerate() {
                let host = format!("Host{index}");
                w.hosts.push(HostReference {
                    field: format!("ds.{dataset}.itemids.{row}"),
                    host: host.clone(),
                    supported: true,
                });
                gap.style.colors.push(SeriesColor {
                    row: Some(u16::try_from(row)?),
                    value: COLORS[index % COLORS.len()].to_owned(),
                });
                sources.push(ItemSource {
                    dataset,
                    ..source(&host)
                });
            }
            w.gaps.push(gap);
        }
        v[1].pages[0].widgets = vec![w];
        let copy = apply_edits(bytes, Json, &v, &[add(MetricWidget::Svggraph, sources)])?;
        assert_eq!(inspect(&copy, Json)?, v);
    }
    Ok(())
}

#[test]
fn bad_sources_and_raw_action_injection_fail() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.json");
    for (kind, sources) in [
        (MetricWidget::Svggraph, vec![]),
        (MetricWidget::Svggraph, vec![source("Same"), source("Same")]),
        (MetricWidget::Item, vec![source("First"), source("Second")]),
        (MetricWidget::Item, vec![source("wild*")]),
        (
            MetricWidget::Item,
            vec![ItemSource {
                dataset: 0,
                host: "First".into(),
                key: "test[{#ID}]".into(),
            }],
        ),
    ] {
        let mut v = inspect(bytes, Json)?;
        let mut w = widget(kind == MetricWidget::Svggraph);
        w.hosts = sources
            .iter()
            .enumerate()
            .map(|(i, s)| HostReference {
                host: s.host.clone(),
                field: if kind == MetricWidget::Svggraph {
                    format!("ds.0.itemids.{i}")
                } else {
                    "itemid.0".into()
                },
                supported: true,
            })
            .collect();
        v[1].pages[0].widgets.push(w);
        assert!(apply_edits(bytes, Json, &v, &[add(kind, sources)]).is_err());
    }
    let raw = r#"{"kind":"add_metric","dashboard":1,"page":0,"widget":"item","sources":[{"host":"First","key":"demo"}]}"#;
    assert!(serde_json::from_str::<FileAction>(raw).is_err());
    Ok(())
}
