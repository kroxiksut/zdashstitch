// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{Result, gaps::integer, invalid};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Legend {
    pub visible: bool,
    pub statistics: bool,
    pub aggregation: bool,
    pub variable: bool,
    pub rows: u8,
    pub columns: u8,
}

impl Default for Legend {
    fn default() -> Self {
        Self {
            visible: true,
            statistics: false,
            aggregation: false,
            variable: false,
            rows: 1,
            columns: 4,
        }
    }
}

pub(super) fn inspect(widget: &Value, fields: &[Value]) -> Option<Legend> {
    if widget["type"] != "svggraph" {
        return None;
    }
    let mut legend = Legend::default();
    let mut seen = BTreeSet::new();
    for field in fields {
        let key = field["name"].as_str()?;
        let flag = || integer(field).filter(|v| *v <= 1).map(|v| v == 1);
        match key {
            "legend" => legend.visible = flag()?,
            "legend_statistic" => legend.statistics = flag()?,
            "legend_aggregation" => legend.aggregation = flag()?,
            "legend_lines_mode" => legend.variable = flag()?,
            "legend_lines" => legend.rows = integer(field).filter(|v| (1..=10).contains(v))? as u8,
            "legend_columns" => {
                legend.columns = integer(field).filter(|v| (1..=4).contains(v))? as u8
            }
            _ => continue,
        }
        if !seen.insert(key) {
            return None;
        }
    }
    Some(legend)
}

pub(super) fn patch(
    widget: &mut Value,
    before: &Option<Legend>,
    after: &Option<Legend>,
) -> Result<()> {
    if before == after {
        return Ok(());
    }
    let (Some(a), Some(b)) = (before, after) else {
        return Err(invalid());
    };
    if !(1..=10).contains(&b.rows) || !(1..=4).contains(&b.columns) {
        return Err(invalid());
    }
    if widget.get("fields").is_none() || widget["fields"].as_object().is_some_and(|v| v.is_empty())
    {
        widget["fields"] = json!([]);
    }
    let fields = widget["fields"].as_array_mut().ok_or_else(invalid)?;
    for (name, old, new) in [
        ("legend", u8::from(a.visible), u8::from(b.visible)),
        (
            "legend_statistic",
            u8::from(a.statistics),
            u8::from(b.statistics),
        ),
        (
            "legend_aggregation",
            u8::from(a.aggregation),
            u8::from(b.aggregation),
        ),
        (
            "legend_lines_mode",
            u8::from(a.variable),
            u8::from(b.variable),
        ),
        ("legend_lines", a.rows, b.rows),
        ("legend_columns", a.columns, b.columns),
    ] {
        if old == new {
            continue;
        }
        if let Some(field) = fields.iter_mut().find(|f| f["name"] == name) {
            field["value"] = Value::String(new.to_string());
        } else {
            fields.push(json!({"type":"INTEGER","name":name,"value":new.to_string()}));
        }
    }
    Ok(())
}
