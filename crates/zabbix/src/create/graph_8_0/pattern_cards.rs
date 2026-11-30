// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;

use serde_json::Value;

use super::{
    GraphCreateRole, GraphSources, Inputs, ReadWriteGateway, direct_item_value_id, item_row,
    patterns::{self, PatternInputs, PatternSpec},
    uint,
};

pub(super) const CREATE_CONTRACT: &str = "create_portable_pattern_graph_and_cards_8_0_0";
pub(super) const CREATE_LLD_CONTRACT: &str = "create_portable_pattern_graph_and_lld_card_8_0_0";

#[derive(Eq, PartialEq)]
pub(super) struct PatternCards {
    patterns: [PatternSpec; 2],
    items: [String; 3],
}

#[derive(Eq, PartialEq)]
pub(super) struct PatternCardInputs {
    explicit: Inputs,
    patterns: [PatternInputs; 2],
}

impl PatternCards {
    pub(super) fn from_document(
        document: &Value,
        widgets: &[Value],
        readback: bool,
    ) -> Option<Self> {
        if document["pages"].as_array()?.len() != 1 || widgets.len() != 4 {
            return None;
        }
        let is_graph = |widget: &Value| widget["pages"][0]["widgets"][0]["type"] == "svggraph";
        let mut graphs = widgets.iter().filter(|widget| is_graph(widget));
        let graph = graphs.next()?;
        if graphs.next().is_some() {
            return None;
        }
        let GraphSources::PairedPatterns(patterns) = GraphSources::from_document(graph, readback)?
        else {
            return None;
        };
        let items: [String; 3] = widgets
            .iter()
            .filter(|widget| !is_graph(widget))
            .map(|widget| direct_item_value_id(widget, readback))
            .collect::<Option<Vec<_>>>()?
            .try_into()
            .ok()?;
        (patterns.iter().all(|pattern| pattern.has_exact_hosts(3))
            && items.iter().collect::<BTreeSet<_>>().len() == items.len())
        .then_some(Self { patterns, items })
    }

    pub(super) async fn read_inputs(
        &self,
        client: &ReadWriteGateway,
    ) -> crate::Result<Option<PatternCardInputs>> {
        let Some(explicit) = client
            .graph_create_inputs_for_hosts(&self.items, GraphCreateRole::SuperAdmin, 3..=3, None)
            .await?
        else {
            return Ok(None);
        };
        let Some(first) = patterns::read_clone_inputs(client.reader(), &self.patterns[0]).await?
        else {
            return Ok(None);
        };
        let Some(second) = patterns::read_clone_inputs(client.reader(), &self.patterns[1]).await?
        else {
            return Ok(None);
        };
        let origins_valid = match explicit.discovered_origins.as_slice() {
            [] => true,
            [_] => item_row(&explicit, &self.items[2]).is_some_and(|row| {
                uint(&row["flags"]) == Some(4)
                    && row["hostid"]
                        .as_str()
                        .is_some_and(|host| first.is_third_host(host))
            }),
            _ => false,
        };
        Ok((origins_valid
            && first.has_same_hosts(&second)
            && first.accepts_clone_companion(&second)
            && first.accepts_three_cards(&explicit)
            && second.accepts_three_cards(&explicit))
        .then_some(PatternCardInputs {
            explicit,
            patterns: [first, second],
        }))
    }
}

impl PatternCardInputs {
    pub(super) fn has_lld_card(&self) -> bool {
        !self.explicit.discovered_origins.is_empty()
    }

    pub(super) fn role_id(&self) -> &str {
        &self.explicit.roleid
    }
}

pub(super) fn permits_expression_edit(
    before: &PatternCards,
    after: &PatternCards,
    previous: &PatternCardInputs,
    next: &PatternCardInputs,
) -> bool {
    previous.explicit == next.explicit
        && (0..2).all(|index| {
            let previous_inputs = &previous.patterns[index];
            let next_inputs = &next.patterns[index];
            if before.patterns[index] == after.patterns[index] {
                previous_inputs == next_inputs
            } else {
                previous_inputs.has_same_hosts(next_inputs)
            }
        })
}
