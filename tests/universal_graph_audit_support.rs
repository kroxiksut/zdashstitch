// SPDX-License-Identifier: MIT OR Apache-2.0

use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Case {
    pub id: String,
    pub datasets: Vec<usize>,
    pub application_fixed: bool,
    pub local: String,
    #[serde(default)]
    pub basic_publish_shape: bool,
    pub create_shape: bool,
    pub append_clock_shape: bool,
    pub update_shape: bool,
}

pub fn cases() -> Vec<Case> {
    serde_json::from_str(include_str!("universal_graph_audit_cases.json"))
        .unwrap_or_else(|error| panic!("case matrix: {error}"))
}

pub fn clock_page() -> Value {
    json!({"dashboard_pageid":"42","name":"Clock page","display_period":"0","widgets":[{
        "widgetid":"112","type":"clock","name":"Clock","x":"0","y":"0",
        "width":"18","height":"4","view_mode":"0","fields":[]
    }]})
}

pub fn target(case: &Case) -> Value {
    let mut raw = serde_json::from_str::<Value>(include_str!(
        "../crates/zabbix/tests/fixtures/fixed_global_view_raw.json"
    ))
    .unwrap_or_else(|error| panic!("wire fixture: {error}"));
    let widgets = array(&mut raw["pages"][0]["widgets"]);
    let graph = &mut widgets[4];
    let fields = array(&mut graph["fields"]);
    fields.retain(|field| {
        field["name"].as_str().is_some_and(|name| {
            !name.starts_with("ds.")
                && (case.id != "ordinary-uneven-datasets"
                    || matches!(name, "legend" | "show_hostnames"))
        })
    });
    let mut row = 0;
    for (dataset, rows) in case.datasets.iter().enumerate() {
        fields.push(json!({"name":format!("ds.{dataset}.dataset_type"),"type":0,"value":"0"}));
        for index in 0..*rows {
            let id = (201 + row).to_string();
            let color = ["ABCDEF", "414243", "00AA77"][row % 3];
            fields.extend([
                json!({"name":format!("ds.{dataset}.itemids.{index}"),"type":4,"value":id}),
                json!({"name":format!("ds.{dataset}.color.{index}"),"type":1,"value":color}),
            ]);
            row += 1;
        }
    }
    match case.id.as_str() {
        "graph-title" => graph["name"] = json!("Renamed graph"),
        "show-header" => graph["view_mode"] = json!(0),
        "array-order" => widgets.reverse(),
        "grid-order" => {
            let y = widgets[2]["y"].clone();
            widgets[2]["y"] = widgets[3]["y"].clone();
            widgets[3]["y"] = y;
        }
        "extra-clock" => {
            let mut clock = clock_page()["widgets"][0].clone();
            clock["x"] = json!(24);
            widgets.push(clock);
        }
        "clock-page" => array(&mut raw["pages"]).push(clock_page()),
        "unknown-widget" => widgets[2]["type"] = json!("unknown-widget"),
        _ => {}
    }
    raw["private"] = json!("1");
    raw["userid"] = json!("5");
    raw["users"] = json!([]);
    raw["userGroups"] = json!([]);
    raw
}

pub fn portable(mut raw: Value) -> Value {
    for key in ["dashboardid", "private", "userid", "users", "userGroups"] {
        object(&mut raw).remove(key);
    }
    for page in array(&mut raw["pages"]) {
        object(page).remove("dashboard_pageid");
        for widget in array(&mut page["widgets"]) {
            object(widget).remove("widgetid");
        }
    }
    raw
}

fn array(value: &mut Value) -> &mut Vec<Value> {
    value
        .as_array_mut()
        .unwrap_or_else(|| panic!("fixture array"))
}

fn object(value: &mut Value) -> &mut serde_json::Map<String, Value> {
    value
        .as_object_mut()
        .unwrap_or_else(|| panic!("fixture object"))
}
