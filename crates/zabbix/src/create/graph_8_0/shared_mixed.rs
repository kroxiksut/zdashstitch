// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;

use serde_json::Value;
use zdashstitch_core::formats::DashboardRotation;

use super::{
    Inputs, allowed_readback_dashboard_keys, dashboard_rotation, direct_item_value_id,
    graph_fields, graph_item_ids, in_dataset, item_host, item_row, repeated_item,
    same_item_definition, split_graph_documents, unique_composition_ids,
};
use crate::create::content_fingerprint_with_domain;

pub(in crate::create) const CONTRACT: &str = "portable_shared_graphs_and_cards_8_0_0";

fn widgets(document: &Value, readback: bool) -> Option<Vec<(bool, Vec<String>)>> {
    let pages = document["pages"].as_array()?;
    if !(2..=4).contains(&pages.len())
        || dashboard_rotation(document)? != DashboardRotation::LEGACY_DEFAULT
        || (readback
            && (!allowed_readback_dashboard_keys(document)
                || unique_composition_ids(document).is_none()))
    {
        return None;
    }
    let widgets = split_graph_documents(document)?;
    if widgets.len() > 16 {
        return None;
    }
    widgets
        .iter()
        .map(|single| {
            if let Some(id) =
                direct_item_value_id(single, readback).filter(|id| repeated_item::valid_id(id))
            {
                return Some((true, vec![id]));
            }
            let fields = graph_fields(single, readback)?;
            let ids = graph_item_ids(fields)?;
            ((2..=4).contains(&ids.len())
                && fields.iter().all(|field| in_dataset(field, "ds.0."))
                && ids.iter().all(|id| repeated_item::valid_id(id)))
            .then_some((false, ids))
        })
        .collect()
}

pub(in crate::create) fn readback_fingerprint(document: &Value) -> Option<String> {
    let widgets = widgets(document, true)?;
    let cards = widgets.iter().filter(|(card, _)| *card).count();
    ((4..=12).contains(&cards) && (2..=5).contains(&(widgets.len() - cards)))
        .then(|| create_fingerprint(document))?
}

pub(super) fn create_fingerprint(document: &Value) -> Option<String> {
    content_fingerprint_with_domain(document, b"zdashstitch-shared-mixed-create-8-0-0\0")
}

/// Each group consumes one graph or all of one repeating card's consecutive
/// instances. The boolean identifies graphs that use the same expanding role.
#[derive(Eq, PartialEq)]
pub(super) struct Sources {
    groups: Vec<(bool, Vec<String>)>,
}

impl Sources {
    pub(super) fn from_document(
        document: &Value,
        groups: &[(usize, bool)],
        role_len: usize,
    ) -> Option<Self> {
        if !(2..=4).contains(&role_len) {
            return None;
        }
        let widgets = widgets(document, false)?;
        let mut rest = widgets.as_slice();
        let mut sources = Vec::new();
        let (mut graphs, mut cards, mut unchanged) = (0, 0, 0);
        for &(width, shared) in groups {
            let (members, remaining) = rest.split_at_checked(width)?;
            rest = remaining;
            let ids = match members {
                [(false, ids)] if ids.len() == if shared { role_len } else { 2 } => {
                    if shared {
                        graphs += 1;
                    } else {
                        unchanged += 1;
                    }
                    ids.clone()
                }
                cards_group
                    if shared && width == role_len && cards_group.iter().all(|(card, _)| *card) =>
                {
                    cards += 1;
                    cards_group
                        .iter()
                        .flat_map(|(_, ids)| ids.iter().cloned())
                        .collect()
                }
                _ => return None,
            };
            sources.push((shared, ids));
        }
        (rest.is_empty() && (2..=4).contains(&graphs) && (2..=3).contains(&cards) && unchanged <= 1)
            .then_some(Self { groups: sources })
    }

    pub(super) fn ids(&self) -> Vec<String> {
        self.groups
            .iter()
            .flat_map(|(_, ids)| ids.iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub(super) fn accepts_inputs(&self, inputs: &Inputs) -> Option<()> {
        if !inputs.discovered_origins.is_empty()
            || !inputs.items.iter().all(repeated_item::ordinary_source)
        {
            return None;
        }
        let mut shared_hosts = None;
        for (shared, ids) in &self.groups {
            let hosts = ids
                .iter()
                .map(|id| item_host(inputs, id))
                .collect::<Option<Vec<_>>>()?;
            if hosts.iter().collect::<BTreeSet<_>>().len() != ids.len() {
                return None;
            }
            if *shared {
                let first = item_row(inputs, ids.first()?)?;
                for id in &ids[1..] {
                    if same_item_definition(first, item_row(inputs, id)?) != Some(true) {
                        return None;
                    }
                }
                if shared_hosts
                    .as_ref()
                    .is_some_and(|previous| previous != &hosts)
                {
                    return None;
                }
                shared_hosts = Some(hosts);
            }
        }
        Some(())
    }
}
