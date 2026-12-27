// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{
    GraphStyle, Result,
    appearance::{Changes, StyleReader},
    invalid,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GapMode {
    None,
    Connected,
    Zero,
    LastKnown,
}

impl GapMode {
    fn code(self) -> &'static str {
        match self {
            Self::None => "0",
            Self::Connected => "1",
            Self::Zero => "2",
            Self::LastKnown => "3",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DrawType {
    #[default]
    Line,
    Points,
    Staircase,
    Bar,
}

impl DrawType {
    fn code(self) -> &'static str {
        match self {
            Self::Line => "0",
            Self::Points => "1",
            Self::Staircase => "2",
            Self::Bar => "3",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GapSetting {
    pub dataset: u16,
    #[serde(default)]
    pub style: GraphStyle,
    #[serde(default)]
    pub draw_type: DrawType,
    pub mode: GapMode,
}

#[derive(Default)]
struct Dataset {
    style: StyleReader,
    source: bool,
    draw_type: Option<DrawType>,
    mode: Option<GapMode>,
    blocked: bool,
}

pub(super) fn index(s: &str) -> Option<u16> {
    s.parse::<u16>().ok().filter(|n| n.to_string() == s)
}

pub(super) fn integer(field: &Value) -> Option<u64> {
    if field["type"] != "INTEGER" {
        return None;
    }
    let v = &field["value"];
    v.as_u64().or_else(|| index(v.as_str()?).map(u64::from))
}

// Unknown data sets remain opaque. A type or mode alone is not a source.
pub(super) fn inspect(widget: &Value, fields: &[Value]) -> Vec<GapSetting> {
    if widget["type"] != "svggraph" {
        return vec![];
    }
    let mut datasets = BTreeMap::<u16, Dataset>::new();
    for field in fields {
        let Some((id, key)) = field["name"]
            .as_str()
            .and_then(|s| s.strip_prefix("ds."))
            .and_then(|s| s.split_once('.'))
        else {
            continue;
        };
        let Some(id) = index(id) else { continue };
        let ds = datasets.entry(id).or_default();
        match key {
            "missingdatafunc" => {
                let mode = match integer(field) {
                    Some(0) => Some(GapMode::None),
                    Some(1) => Some(GapMode::Connected),
                    Some(2) => Some(GapMode::Zero),
                    Some(3) => Some(GapMode::LastKnown),
                    _ => None,
                };
                ds.blocked |= ds.mode.is_some() || mode.is_none();
                ds.mode = mode;
            }
            "type" => {
                let kind = match integer(field) {
                    Some(0) => Some(DrawType::Line),
                    Some(1) => Some(DrawType::Points),
                    Some(2) => Some(DrawType::Staircase),
                    Some(3) => Some(DrawType::Bar),
                    _ => None,
                };
                ds.blocked |= ds.draw_type.is_some() || kind.is_none();
                ds.draw_type = kind;
            }
            _ => {
                let value = &field["value"];
                match (key.split_once('.'), field["type"].as_str()) {
                    (Some(("itemids", n)), Some("ITEM"))
                        if index(n).is_some()
                            && value["host"].is_string()
                            && value["key"].is_string() =>
                    {
                        ds.source = true;
                        ds.style.source(index(n));
                    }
                    (Some(("items", n)), Some("STRING"))
                        if index(n).is_some() && value.is_string() =>
                    {
                        ds.source = true;
                        ds.style.source(None);
                    }
                    _ => ds.blocked |= ds.style.read(key, field).is_none(),
                }
            }
        }
    }
    datasets
        .into_iter()
        .filter_map(|(dataset, ds)| {
            (ds.source && !ds.blocked).then_some(GapSetting {
                dataset,
                style: ds.style.finish(),
                draw_type: ds.draw_type.unwrap_or_default(),
                mode: ds.mode.unwrap_or(GapMode::None),
            })
        })
        .collect()
}

// The trusted projection is derived again after structural actions. Match
// targets exactly and never accept raw native field names from the client.
pub(super) fn patch(widget: &mut Value, before: &[GapSetting], after: &[GapSetting]) -> Result<()> {
    if before == after {
        return Ok(());
    }
    if before.len() != after.len() {
        return Err(invalid());
    }
    let mut changes = Changes::new();
    for (a, b) in before.iter().zip(after) {
        if a.dataset != b.dataset {
            return Err(invalid());
        }
        if a != b && !b.style.compatible(b.draw_type) {
            return Err(invalid());
        }
        a.style.changes(&b.style, a.dataset, &mut changes)?;
        if a.draw_type != b.draw_type {
            changes.insert(
                format!("ds.{}.type", a.dataset),
                ("INTEGER", b.draw_type.code().to_owned()),
            );
        }
        // A dormant gap setting survives a switch to points or bars.
        if a.mode != b.mode {
            changes.insert(
                format!("ds.{}.missingdatafunc", a.dataset),
                ("INTEGER", b.mode.code().to_owned()),
            );
        }
    }
    let fields = widget["fields"].as_array_mut().ok_or_else(invalid)?;
    for f in fields.iter_mut() {
        if let Some((_, code)) = changes.remove(f["name"].as_str().ok_or_else(invalid)?) {
            f["value"] = Value::from(code);
        }
    }
    for (name, (kind, value)) in changes {
        fields.push(json!({"type":kind,"name":name,"value":value}));
    }
    Ok(())
}
