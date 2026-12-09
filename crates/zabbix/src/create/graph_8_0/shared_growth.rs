// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;

use serde_json::Value;
use zdashstitch_core::formats::DashboardRotation;

use super::{
    Inputs, allowed_readback_dashboard_keys, dashboard_rotation, graph_fields, graph_item_ids,
    in_dataset, item_host, item_row, repeated_item, same_item_definition, split_graph_documents,
    unique_composition_ids,
};
use crate::create::portable_update::{rect, rectangles_overlap};

pub(in crate::create) const CONTRACT: &str = "expand_portable_shared_graph_role_8_0_0";

pub(in crate::create) fn rows(document: &Value, readback: bool) -> Option<Vec<Vec<String>>> {
    let pages = document["pages"].as_array()?;
    if !(1..=4).contains(&pages.len())
        || dashboard_rotation(document)? != DashboardRotation::LEGACY_DEFAULT
        || (readback
            && (!allowed_readback_dashboard_keys(document)
                || unique_composition_ids(document).is_none()))
    {
        return None;
    }
    for page in pages {
        let widgets = page["widgets"].as_array()?;
        if widgets.is_empty() || widgets.len() > 4 {
            return None;
        }
        let mut occupied = Vec::new();
        for widget in widgets {
            let bounds = rect(widget)?;
            if occupied
                .iter()
                .any(|other| rectangles_overlap(bounds, *other))
            {
                return None;
            }
            occupied.push(bounds);
        }
    }
    let graphs = split_graph_documents(document)?;
    if !(2..=5).contains(&graphs.len()) {
        return None;
    }
    graphs
        .iter()
        .map(|graph| {
            let fields = graph_fields(graph, readback)?;
            if fields.iter().any(|field| !in_dataset(field, "ds.0.")) {
                return None;
            }
            let ids = graph_item_ids(fields)?;
            ((2..=4).contains(&ids.len()) && ids.iter().all(|id| repeated_item::valid_id(id)))
                .then_some(ids)
        })
        .collect()
}

#[derive(Eq, PartialEq)]
pub(super) struct Sources {
    groups: Vec<Vec<String>>,
    changed: Vec<usize>,
}

impl Sources {
    pub(super) fn from_document(document: &Value, changed: &[usize]) -> Option<Self> {
        let groups = rows(document, false)?;
        if !(2..=4).contains(&changed.len())
            || !(changed.len()..=changed.len() + 1).contains(&groups.len())
            || !changed.windows(2).all(|pair| pair[0] < pair[1])
        {
            return None;
        }
        let count = groups.get(*changed.first()?)?.len();
        if !(3..=4).contains(&count)
            || !changed
                .iter()
                .all(|index| groups.get(*index).is_some_and(|group| group.len() == count))
        {
            return None;
        }
        Some(Self {
            groups,
            changed: changed.to_owned(),
        })
    }

    pub(super) fn ids(&self) -> Vec<String> {
        self.groups
            .iter()
            .flatten()
            .cloned()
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
        for (index, group) in self.groups.iter().enumerate() {
            let hosts = group
                .iter()
                .map(|id| item_host(inputs, id))
                .collect::<Option<Vec<_>>>()?;
            if hosts.iter().collect::<BTreeSet<_>>().len() != hosts.len() {
                return None;
            }
            if self.changed.contains(&index) {
                let first = item_row(inputs, group.first()?)?;
                for id in &group[1..] {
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
