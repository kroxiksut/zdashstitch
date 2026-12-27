// SPDX-License-Identifier: MIT OR Apache-2.0

use serde_json::{Value, json};

use super::{
    LinkedGraphPage, PortableUpdateDifference, PortableUpdateReadback, REPEATED_GROWTH_CONTRACT,
    VerifiedPortableUpdate, graph_8_0, is_private_owner, mixed_repeated_title::ordered_widget_ids,
    placeholder_ids, rect,
};
use crate::create::{CreateRejection, CreateRejectionCode, content_fingerprint};
use crate::{DashboardAccessState, ReadWriteGateway, VersionedDashboardSnapshot};

const OBSERVATION_DOMAIN: &[u8] = b"zdashstitch-mixed-repeated-role-expansion-v1\0";

pub(super) fn observation_fingerprint(snapshot: &VersionedDashboardSnapshot) -> Option<String> {
    let raw = snapshot.raw_api_document();
    let access = DashboardAccessState::read(raw)?;
    if !access.private || !access.users.is_empty() || !access.groups.is_empty() {
        return None;
    }
    graph_8_0::repeated_growth_readback(raw)?;
    let (_, ids) = ordered_widget_ids(&raw["pages"][0])?;
    let added = ids.last()?;
    let mut projected = raw.clone();
    projected["pages"][0]["widgets"]
        .as_array_mut()?
        .iter_mut()
        .find(|widget| widget["widgetid"] == *added)?
        .as_object_mut()?
        .remove("widgetid")?;
    VersionedDashboardSnapshot::from_adapter_raw(
        snapshot.connection_id().to_owned(),
        snapshot.server_version().clone(),
        projected,
    )
    .ok()?
    .fingerprint_with_canonical_order(OBSERVATION_DOMAIN)
    .ok()
}

pub(super) fn baseline_fingerprint(snapshot: &VersionedDashboardSnapshot) -> Option<String> {
    let raw = snapshot.raw_api_document();
    let access = DashboardAccessState::read(raw)?;
    if !graph_8_0::exact_version(snapshot.server_version())
        || !access.private
        || !access.users.is_empty()
        || !access.groups.is_empty()
    {
        return None;
    }
    if graph_8_0::repeated_growth_readback(raw).is_none() {
        graph_8_0::graph_and_repeated_items_full_sharing_fingerprint(raw)?;
    }
    snapshot
        .fingerprint_with_canonical_order(OBSERVATION_DOMAIN)
        .ok()
}

pub(super) fn appended_graph_item(before: &Value, after: &Value) -> Option<(String, String)> {
    let before = before.as_array()?;
    let after = after.as_array()?;
    if !matches!(before.len(), 5 | 7) || after.len() != before.len() + 2 {
        return None;
    }
    let row = (before.len() - 1) / 2;
    let name = format!("ds.0.itemids.{row}");
    let color = format!("ds.0.color.{row}");
    let mut previous: Vec<_> = before.iter().collect();
    let mut retained: Vec<_> = after
        .iter()
        .filter(|field| field["name"] != name && field["name"] != color)
        .collect();
    previous.sort_unstable_by_key(|field| field["name"].as_str());
    retained.sort_unstable_by_key(|field| field["name"].as_str());
    if previous != retained {
        return None;
    }
    let value = after.iter().find(|field| field["name"] == name)?["value"]
        .as_str()?
        .to_owned();
    Some((name, value))
}

impl ReadWriteGateway {
    /// Proof for appending one row and its corresponding repeated card.
    pub async fn verify_eight_zero_portable_repeated_growth(
        &self,
        target: VersionedDashboardSnapshot,
        document: &Value,
        links: &LinkedGraphPage,
        draft_fingerprint: &str,
    ) -> std::result::Result<VerifiedPortableUpdate, CreateRejection> {
        target.check_portable_update_scope()?;
        let unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified)
                .with("contract", REPEATED_GROWTH_CONTRACT)
        };
        let name = document["name"].as_str().ok_or_else(unverified)?;
        if !graph_8_0::exact_version(target.server_version())
            || self.capabilities().version != *target.server_version()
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
        let proof = self
            .verify_repeated_growth_sources(
                document,
                target.connection_id(),
                draft_fingerprint,
                name,
            )
            .await?;
        let (params, candidate, differences) =
            growth_change(&target, document, links).ok_or_else(unverified)?;
        let readback = PortableUpdateReadback::ExpandedRepeatedRole;
        let expected = readback.fingerprint(&candidate).ok_or_else(unverified)?;
        Ok(VerifiedPortableUpdate {
            target,
            graphs: vec![proof],
            params,
            expected,
            readback,
            differences,
            repeats_append: false,
            access: None,
            previous_mixed_sources: None,
            fixed_clock_append: None,
        })
    }
}

pub(super) fn growth_change(
    target: &VersionedDashboardSnapshot,
    document: &Value,
    links: &LinkedGraphPage,
) -> Option<(
    Value,
    VersionedDashboardSnapshot,
    Vec<PortableUpdateDifference>,
)> {
    use PortableUpdateDifference::{AddWidget, Field};

    let raw = target.raw_api_document();
    baseline_fingerprint(target)?;
    let page = &raw["pages"][0];
    let (graph_index, ids) = ordered_widget_ids(page)?;
    let (graphid, cards) = ids.split_first()?;
    let next_row = cards.len();
    if !matches!(next_row, 2 | 3) {
        return None;
    }
    if page["dashboard_pageid"] != links.pageid
        || !ids
            .iter()
            .copied()
            .eq(links.widgetids.iter().map(String::as_str))
    {
        return None;
    }
    let previous_graph = &page["widgets"][graph_index];
    let desired = document["pages"][0]["widgets"].as_array()?;
    if desired.len() != ids.len() + 1 {
        return None;
    }
    let desired_graph = desired.first()?;
    let desired_card = desired.last()?;
    let fields = &desired_graph["fields"];
    let (item_field, added_item) = appended_graph_item(&previous_graph["fields"], fields)?;

    let mut candidate = raw.clone();
    candidate["pages"][0]["widgets"][graph_index]["fields"] = fields.clone();
    let [placeholder] = placeholder_ids(ids.iter().copied(), 1)?.try_into().ok()?;
    let mut new_card = desired_card.clone();
    new_card["widgetid"] = json!(placeholder);
    candidate["pages"][0]["widgets"]
        .as_array_mut()?
        .push(new_card);
    if content_fingerprint(&candidate)? != content_fingerprint(document)? {
        return None;
    }
    let candidate = VersionedDashboardSnapshot::from_adapter_raw(
        target.connection_id().to_owned(),
        target.server_version().clone(),
        candidate,
    )
    .ok()?;
    let widgets: Vec<_> = std::iter::once(json!({"widgetid":graphid,"fields":fields}))
        .chain(cards.iter().map(|id| json!({"widgetid":id})))
        .chain(std::iter::once(desired_card.clone()))
        .collect();
    let patch = json!({
        "dashboardid":target.dashboard_id(),
        "pages":[{"dashboard_pageid":links.pageid,"widgets":widgets}],
    });
    let name = page["name"].as_str()?;
    let card_name = desired_card["name"].as_str()?;
    let [x, y, _, _] = rect(desired_card)?;
    let differences = vec![
        Field {
            page: name.to_owned(),
            widget: previous_graph["name"].as_str()?.to_owned(),
            name: item_field,
            before: None,
            after: added_item,
        },
        AddWidget {
            page: name.to_owned(),
            name: card_name.to_owned(),
            x,
            y,
        },
        Field {
            page: name.to_owned(),
            widget: card_name.to_owned(),
            name: "itemid.0".into(),
            before: None,
            after: desired_card["fields"][0]["value"].as_str()?.to_owned(),
        },
    ];
    Some((patch, candidate, differences))
}
