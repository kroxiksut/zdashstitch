// SPDX-License-Identifier: MIT OR Apache-2.0

use serde_json::{Value, json};

use super::{
    LinkedGraphPage, PortableUpdateDifference, PortableUpdateReadback, VerifiedPortableUpdate,
    graph_8_0, is_private_owner, rect,
};
use crate::create::{
    CreateRejection, CreateRejectionCode, VerifiedDashboardCreate, is_valid_dashboard_name, shape,
};
use crate::{DashboardAccessState, ReadWriteGateway, VersionedDashboardSnapshot};

const CONTRACT: &str = "update_portable_mixed_repeated_graph_title_8_0_0";
const OBSERVATION_DOMAIN: &[u8] = b"zdashstitch-mixed-repeated-graph-title-update-v1\0";

/// Keep every server ID and property while permitting the proven array
/// reorder in a mixed-title update read-back. The old Exact digest stays valid.
pub(super) fn observation_fingerprint(snapshot: &VersionedDashboardSnapshot) -> Option<String> {
    if !graph_8_0::exact_version(snapshot.server_version()) {
        return None;
    }
    let raw = snapshot.raw_api_document();
    let access = DashboardAccessState::read(raw)?;
    if !access.private || !access.users.is_empty() || !access.groups.is_empty() {
        return None;
    }
    graph_8_0::graph_and_repeated_items_full_sharing_fingerprint(raw)?;
    snapshot
        .fingerprint_with_canonical_order(OBSERVATION_DOMAIN)
        .ok()
}

impl ReadWriteGateway {
    /// Verify a label-only update of a linked private mixed dashboard on
    /// Zabbix 8.0.0. The links list the Graph first, then its page's cards in
    /// the order of the durable slot mapping.
    pub async fn verify_eight_zero_portable_mixed_repeated_graph_title_update(
        &self,
        target: VersionedDashboardSnapshot,
        proposal: VerifiedDashboardCreate,
        links: &LinkedGraphPage,
    ) -> std::result::Result<VerifiedPortableUpdate, CreateRejection> {
        target.check_portable_update_scope()?;
        let unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified).with("contract", CONTRACT)
        };
        let context = self.publication_context();
        if !context.is_live_authenticated()
            || !graph_8_0::exact_version(target.server_version())
            || self.capabilities().version != *target.server_version()
            || proposal.server_version() != target.server_version()
            || proposal.connection_id() != target.connection_id()
            || proposal.authority_fingerprint() != context.binding_fingerprint()
            || proposal.access().is_some()
            || !proposal
                .scoped_graph
                .as_ref()
                .is_some_and(graph_8_0::ScopedGraphCreate::is_graph_and_repeated_items)
            || !is_private_owner(
                target.raw_api_document(),
                self.reader().identity().account_userid(),
            )
            || !matches!(self.reader().matches_live_version().await, Ok(true))
            || !self
                .portable_target_is_editable(target.dashboard_id())
                .await
        {
            return Err(unverified());
        }
        let new_name = proposal.create_params["pages"][0]["widgets"][0]["name"]
            .as_str()
            .ok_or_else(unverified)?;
        let (params, candidate, difference) =
            title_change(&target, links, new_name, proposal.content_fingerprint())
                .ok_or_else(unverified)?;
        let expected = observation_fingerprint(&candidate).ok_or_else(|| shape("target"))?;
        Ok(VerifiedPortableUpdate {
            target,
            graphs: vec![proposal],
            params,
            expected,
            readback: PortableUpdateReadback::Exact,
            differences: vec![difference],
            repeats_append: false,
            access: None,
            previous_mixed_sources: None,
            fixed_clock_append: None,
        })
    }
}

fn title_change(
    target: &VersionedDashboardSnapshot,
    links: &LinkedGraphPage,
    new_name: &str,
    desired_content: &str,
) -> Option<(Value, VersionedDashboardSnapshot, PortableUpdateDifference)> {
    let raw = target.raw_api_document();
    graph_8_0::graph_and_repeated_items_full_sharing_fingerprint(raw)?;
    let [page] = raw["pages"].as_array()?.as_slice() else {
        return None;
    };
    if page["dashboard_pageid"] != links.pageid {
        return None;
    }
    let (graph_index, widgetids) = ordered_widget_ids(page)?;
    if !widgetids
        .iter()
        .copied()
        .eq(links.widgetids.iter().map(String::as_str))
    {
        return None;
    }
    let previous_name = page["widgets"][graph_index]["name"].as_str()?;
    if previous_name == new_name || !is_valid_dashboard_name(new_name) {
        return None;
    }
    let mut renamed = raw.clone();
    renamed["pages"][0]["widgets"][graph_index]["name"] = json!(new_name);
    if graph_8_0::graph_and_repeated_items_full_sharing_fingerprint(&renamed).as_deref()
        != Some(desired_content)
    {
        return None;
    }
    let mut widgets = widgetids
        .into_iter()
        .map(|id| json!({"widgetid":id}))
        .collect::<Vec<_>>();
    widgets[0]["name"] = json!(new_name);
    let params = json!({
        "dashboardid":target.dashboard_id(),
        "pages":[{"dashboard_pageid":links.pageid,"widgets":widgets}],
    });
    let candidate = VersionedDashboardSnapshot::from_adapter_raw(
        target.connection_id().to_owned(),
        target.server_version().clone(),
        renamed,
    )
    .ok()?;
    Some((
        params,
        candidate,
        PortableUpdateDifference::Name {
            object: "widget",
            before: previous_name.to_owned(),
            after: new_name.to_owned(),
        },
    ))
}

pub(super) fn ordered_widget_ids(page: &Value) -> Option<(usize, Vec<&str>)> {
    let widgets = page["widgets"].as_array()?;
    let graph_index = widgets
        .iter()
        .position(|widget| widget["type"] == "svggraph")?;
    let graph = widgets[graph_index]["widgetid"].as_str()?;
    let mut cards = widgets
        .iter()
        .enumerate()
        .filter_map(|(index, widget)| (index != graph_index).then_some(widget))
        .map(|card| {
            let [x, y, _, _] = rect(card)?;
            Some((y, x, card["widgetid"].as_str()?))
        })
        .collect::<Option<Vec<_>>>()?;
    cards.sort_unstable_by_key(|&(y, x, _)| (y, x));
    Some((
        graph_index,
        std::iter::once(graph)
            .chain(cards.into_iter().map(|(_, _, id)| id))
            .collect(),
    ))
}

#[cfg(test)]
mod tests;
