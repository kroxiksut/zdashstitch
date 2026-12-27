// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{
    Aggregate, Approximation, Grouping, Result,
    aggregation::{default_interval, valid_interval},
    gaps::{index, integer},
    invalid,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    #[default]
    Left,
    Right,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SeriesColor {
    // Pattern sets use a single base color. Direct sets have one per item.
    pub row: Option<u16>,
    pub value: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GraphStyle {
    #[serde(default)]
    pub aggregate_function: Aggregate,
    #[serde(default = "default_interval")]
    pub aggregate_interval: String,
    #[serde(default)]
    pub aggregate_grouping: Grouping,
    #[serde(default)]
    pub approximation: Approximation,
    #[serde(default = "default_level")]
    pub fill: u8,
    #[serde(default = "default_level")]
    pub point_size: u8,
    #[serde(default)]
    pub stacked: bool,
    pub width: u8,
    pub transparency: u8,
    pub axis: Axis,
    pub colors: Vec<SeriesColor>,
}

fn default_level() -> u8 {
    3
}

impl Default for GraphStyle {
    fn default() -> Self {
        Self {
            aggregate_function: Aggregate::None,
            aggregate_interval: default_interval(),
            aggregate_grouping: Grouping::Item,
            approximation: Approximation::Avg,
            width: 1,
            fill: default_level(),
            point_size: default_level(),
            stacked: false,
            transparency: 5,
            axis: Axis::Left,
            colors: vec![],
        }
    }
}

fn valid_color(s: &str) -> bool {
    s.len() == 6 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

#[derive(Default)]
pub(super) struct StyleReader {
    style: GraphStyle,
    seen: BTreeSet<String>,
    colors: BTreeMap<Option<u16>, String>,
    targets: BTreeSet<Option<u16>>,
}

impl StyleReader {
    pub(super) fn source(&mut self, row: Option<u16>) {
        self.targets.insert(row);
    }

    pub(super) fn read(&mut self, key: &str, field: &Value) -> Option<()> {
        match key {
            "aggregate_function" => {
                self.style.aggregate_function = Aggregate::read(integer(field)?)?
            }
            "aggregate_interval" => {
                let interval = field["value"].as_str()?;
                if field["type"] != "STRING" || !valid_interval(interval) {
                    return None;
                }
                self.style.aggregate_interval = interval.to_owned();
            }
            "aggregate_grouping" => {
                self.style.aggregate_grouping = match integer(field)? {
                    0 => Grouping::Item,
                    1 => Grouping::Dataset,
                    _ => return None,
                }
            }
            "approximation" => {
                self.style.approximation = match integer(field)? {
                    1 => Approximation::Min,
                    2 => Approximation::Avg,
                    4 => Approximation::Max,
                    7 => Approximation::All,
                    _ => return None,
                }
            }
            "fill" => self.style.fill = integer(field).filter(|v| *v <= 10)? as u8,
            "pointsize" => {
                self.style.point_size = integer(field).filter(|v| (1..=10).contains(v))? as u8
            }
            "stacked" => self.style.stacked = integer(field).filter(|v| *v <= 1)? == 1,
            "width" | "transparency" => {
                let v = integer(field).filter(|v| *v <= 10)? as u8;
                if key == "width" {
                    self.style.width = v;
                } else {
                    self.style.transparency = v;
                }
            }
            "axisy" => {
                self.style.axis = match integer(field)? {
                    0 => Axis::Left,
                    1 => Axis::Right,
                    _ => return None,
                };
            }
            _ if key == "color" || key.starts_with("color.") => {
                let row = if key == "color" {
                    None
                } else {
                    Some(index(key.strip_prefix("color.")?)?)
                };
                let color = field["value"].as_str()?;
                if field["type"] != "STRING" || !valid_color(color) {
                    return None;
                }
                self.colors.insert(row, color.to_owned());
            }
            _ => return Some(()),
        }
        self.seen.insert(key.to_owned()).then_some(())
    }

    pub(super) fn finish(mut self) -> GraphStyle {
        for (row, value) in self.colors {
            if self.targets.contains(&row) {
                self.style.colors.push(SeriesColor { row, value });
            }
        }
        self.style
    }
}

pub(super) type Changes = BTreeMap<String, (&'static str, String)>;

impl GraphStyle {
    pub(super) fn changes(&self, next: &Self, ds: u16, changes: &mut Changes) -> Result<()> {
        if next.width > 10
            || !valid_interval(&next.aggregate_interval)
            || next.transparency > 10
            || next.colors.len() != self.colors.len()
            || next.fill > 10
            || !(1..=10).contains(&next.point_size)
        {
            return Err(invalid());
        }
        if self.aggregate_interval != next.aggregate_interval {
            changes.insert(
                format!("ds.{ds}.aggregate_interval"),
                ("STRING", next.aggregate_interval.clone()),
            );
        }
        for (key, a, b) in [
            (
                "aggregate_function",
                self.aggregate_function as u8,
                next.aggregate_function as u8,
            ),
            (
                "aggregate_grouping",
                self.aggregate_grouping as u8,
                next.aggregate_grouping as u8,
            ),
            (
                "approximation",
                self.approximation as u8,
                next.approximation as u8,
            ),
            ("width", self.width, next.width),
            ("fill", self.fill, next.fill),
            ("pointsize", self.point_size, next.point_size),
            ("stacked", u8::from(self.stacked), u8::from(next.stacked)),
            ("transparency", self.transparency, next.transparency),
            (
                "axisy",
                u8::from(self.axis == Axis::Right),
                u8::from(next.axis == Axis::Right),
            ),
        ] {
            if a != b {
                changes.insert(format!("ds.{ds}.{key}"), ("INTEGER", b.to_string()));
            }
        }
        for (a, b) in self.colors.iter().zip(&next.colors) {
            if a.row != b.row || !valid_color(&b.value) {
                return Err(invalid());
            }
            if a.value != b.value {
                let key = match a.row {
                    Some(i) => format!("ds.{ds}.color.{i}"),
                    None => format!("ds.{ds}.color"),
                };
                changes.insert(key, ("STRING", b.value.clone()));
            }
        }
        Ok(())
    }
}
