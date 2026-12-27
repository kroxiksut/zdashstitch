// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{Result, actions::valid_host, invalid};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MetricWidget {
    Svggraph,
    Item,
}

pub struct ItemSource {
    pub dataset: u16,
    pub host: String,
    pub key: String,
}

// The palette cycles over the global selection order, item indices are local.
pub const COLORS: [&str; 16] = [
    "1A7C11", "2774A4", "F63100", "A54F8F", "E99002", "0EC9AC", "6C59DC", "5E6879", "D64D4D",
    "2F8CBA", "A0A602", "F3601B", "6BA36A", "B44A69", "486CB2", "896743",
];

impl MetricWidget {
    pub(super) fn encode(self, sources: &[ItemSource]) -> Result<Value> {
        let graph = self == Self::Svggraph;
        if sources.is_empty() || (!graph && sources.len() != 1) {
            return Err(invalid());
        }
        let mut fields = Vec::new();
        let mut next_set = 0;
        let mut start = 0;
        let mut seen = BTreeSet::new();
        for (i, source) in sources.iter().enumerate() {
            if !valid_host(&source.host)
                || source.key.trim().is_empty()
                || source.key.contains("{#")
                || source.key.chars().any(char::is_control)
                || !seen.insert((&source.host, &source.key))
            {
                return Err(invalid());
            }
            let ds = usize::from(source.dataset);
            if graph && ds == next_set {
                fields.push(
                    json!({"type":"INTEGER","name":format!("ds.{ds}.dataset_type"),"value":"0"}),
                );
                next_set += 1;
                start = i;
            } else if (graph && ds + 1 != next_set) || (!graph && ds != 0) {
                return Err(invalid());
            }
            let row = i - start;
            let name = if graph {
                format!("ds.{ds}.itemids.{row}")
            } else {
                "itemid.0".to_owned()
            };
            fields.push(json!({"type":"ITEM","name":name,
                "value":{"host":source.host,"key":source.key}}));
            if graph {
                fields.push(
                    json!({"type":"STRING","name":format!("ds.{ds}.color.{row}"),"value":COLORS[i % COLORS.len()]}),
                );
            }
        }
        let (width, height) = if graph { ("36", "6") } else { ("12", "4") };
        Ok(json!({"type":self, "width":width, "height":height, "fields":fields}))
    }
}
