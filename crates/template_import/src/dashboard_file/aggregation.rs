// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{DrawType, GraphStyle};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Aggregate {
    #[default]
    None = 0,
    Min = 1,
    Max = 2,
    Avg = 3,
    Count = 4,
    Sum = 5,
    First = 6,
    Last = 7,
}

impl Aggregate {
    pub(super) fn read(code: u64) -> Option<Self> {
        use Aggregate::*;
        [None, Min, Max, Avg, Count, Sum, First, Last]
            .get(usize::try_from(code).ok()?)
            .copied()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Grouping {
    #[default]
    Item = 0,
    Dataset = 1,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Approximation {
    Min = 1,
    #[default]
    Avg = 2,
    Max = 4,
    All = 7,
}

pub(super) fn default_interval() -> String {
    "1h".to_owned()
}

// Zabbix 8.0 CSimpleIntervalParser with years enabled. Enforce an exact
// whole-second interval, including equivalent sub-second unit spellings.
pub(super) fn valid_interval(value: &str) -> bool {
    if value.len() > 20 || !matches!(value.as_bytes().first(), Some(b'1'..=b'9')) {
        return false;
    }
    let split = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    let Ok(n) = value[..split].parse::<u64>() else {
        return false;
    };
    let (factor, divisor) = match &value[split..] {
        "ns" => (1, 1_000_000_000),
        "us" => (1, 1_000_000),
        "ms" => (1, 1_000),
        "" | "s" => (1, 1),
        "m" => (60, 1),
        "h" => (3600, 1),
        "d" => (86400, 1),
        "w" => (604800, 1),
        "M" => (2592000, 1),
        "y" => (31536000, 1),
        _ => return false,
    };
    n.is_multiple_of(divisor) && n / divisor <= 788_400_000 / factor
}

impl GraphStyle {
    pub(super) fn compatible(&self, draw: DrawType) -> bool {
        !(self.stacked && draw == DrawType::Points
            || self.stacked && draw == DrawType::Bar && self.aggregate_function == Aggregate::None
            || self.approximation == Approximation::All && (self.stacked || draw != DrawType::Line)
            || self.aggregate_function == Aggregate::None && self.aggregate_interval != "1h")
    }
}
