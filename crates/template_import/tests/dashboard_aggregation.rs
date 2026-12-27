// SPDX-License-Identifier: MIT OR Apache-2.0
use serde_json::{Value, json};
use zdashstitch_template_import::{
    ExportSyntax::{Json, Xml, Yaml},
    dashboard_file::{Aggregate, Approximation, DrawType, Grouping, edited_copy, inspect},
};

type Test = Result<(), Box<dyn std::error::Error>>;
const JSON: &[u8] = include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.json");

#[test]
fn all_aggregates_and_approximations_round_trip() -> Test {
    for (syntax, bytes) in [
        (Json, JSON),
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
        let mut current = bytes.to_vec();
        let style = &edits[0].pages[0].widgets[1].gaps[0].style;
        assert_eq!(style.aggregate_function, Aggregate::None);
        assert_eq!(style.aggregate_interval, "1h");
        assert_eq!(style.approximation, Approximation::Avg);
        assert_eq!(edited_copy(bytes, syntax, &edits)?, bytes);
        for (i, function) in [
            Aggregate::Min,
            Aggregate::Max,
            Aggregate::Avg,
            Aggregate::Count,
            Aggregate::Sum,
            Aggregate::First,
            Aggregate::Last,
            Aggregate::None,
        ]
        .into_iter()
        .enumerate()
        {
            let style = &mut edits[0].pages[0].widgets[1].gaps[0].style;
            style.aggregate_function = function;
            style.aggregate_interval = ["1", "5m", "120s", "3h", "4d", "1w", "1M", "1h"][i].into();
            style.aggregate_grouping = if i % 2 == 0 {
                Grouping::Dataset
            } else {
                Grouping::Item
            };
            style.approximation = [
                Approximation::Min,
                Approximation::Max,
                Approximation::All,
                Approximation::Avg,
            ][i % 4];
            current = edited_copy(&current, syntax, &edits)?;
            assert_eq!(inspect(&current, syntax)?, edits);
            let text = std::str::from_utf8(&current)?;
            for name in [
                "aggregate_function",
                "aggregate_grouping",
                "aggregate_interval",
                "approximation",
            ] {
                assert_eq!(text.matches(&format!("ds.0.{name}")).count(), 1);
            }
        }
    }
    Ok(())
}

#[test]
fn enforce_interval_bounds_and_incompatible_options() -> Test {
    let mut edits = inspect(JSON, Json)?;
    for (valid, values) in [
        (
            true,
            &[
                "1s",
                "788400000",
                "25y",
                "1000ms",
                "2000000us",
                "788400000000000000ns",
            ][..],
        ),
        (
            false,
            &[
                "0",
                "00s",
                "01m",
                "0h",
                "-1",
                "1.5m",
                "1h30m",
                " 1h",
                "1m ",
                "1H",
                "1µs",
                "1ns",
                "1500ms",
                "{$TIME}",
                "26y",
                "788400001",
                "18446744073709551615y",
                "",
            ][..],
        ),
    ] {
        for value in values {
            let style = &mut edits[0].pages[0].widgets[1].gaps[0].style;
            style.aggregate_function = Aggregate::Sum;
            style.aggregate_interval = (*value).to_owned();
            assert_eq!(edited_copy(JSON, Json, &edits).is_ok(), valid, "{value}");
        }
    }
    for (draw, stacked, approx) in [
        (DrawType::Line, true, Approximation::All),
        (DrawType::Staircase, false, Approximation::All),
        (DrawType::Bar, true, Approximation::Avg),
        (DrawType::Points, false, Approximation::All),
    ] {
        let ds = &mut edits[0].pages[0].widgets[1].gaps[0];
        ds.draw_type = draw;
        ds.style.stacked = stacked;
        ds.style.aggregate_interval = "1h".into();
        ds.style.aggregate_function = Aggregate::None;
        ds.style.approximation = approx;
        assert!(edited_copy(JSON, Json, &edits).is_err());
    }
    Ok(())
}

#[test]
fn isolated_sets_opaque_invalid_fields_and_unknown_future_keys() -> Test {
    let mut fields = Vec::new();
    for (i, (key, code)) in [
        ("aggregate_function", "8"),
        ("aggregate_grouping", "2"),
        ("approximation", "3"),
        ("aggregate_interval", "5m"),
        ("approximation", "4"),
        ("future", "8"),
    ]
    .into_iter()
    .enumerate()
    {
        fields.push(json!({"name":format!("ds.{i}.items.0"),"type":"STRING","value":"CPU*"}));
        let field = json!({"name":format!("ds.{i}.{key}"),"type":"INTEGER","value":code});
        fields.push(field.clone());
        if i == 4 {
            fields.push(field);
        }
    }
    let mut doc = json!({"zabbix_export":{"version":"8.0","dashboards":[{"name":"Graph","pages":[{"widgets":[{"type":"svggraph","fields":fields}]}]}]}});
    let raw = serde_json::to_vec(&doc)?;
    let mut edits = inspect(&raw, Json)?;
    let sets = &mut edits[0].pages[0].widgets[0].gaps;
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].dataset, 5);
    sets[0].style.aggregate_function = Aggregate::Last;
    let copy = edited_copy(&raw, Json, &edits)?;
    doc["zabbix_export"]["dashboards"][0]["pages"][0]["widgets"][0]["fields"]
        .as_array_mut()
        .ok_or("fields")?
        .push(json!({"name":"ds.5.aggregate_function","type":"INTEGER","value":"7"}));
    assert_eq!(serde_json::from_slice::<Value>(&copy)?, doc);
    Ok(())
}
