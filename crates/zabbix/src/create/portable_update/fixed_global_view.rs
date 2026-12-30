// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeMap;

use serde_json::{Value, json};
use zdashstitch_core::formats::ValueType;

use super::{
    LinkedGraphPage, PortableUpdateDifference, PortableUpdateReadback, VerifiedPortableUpdate,
    field_differences, graph_8_0, is_private_owner,
};
use crate::create::{
    CreateRejection, CreateRejectionCode, VerifiedDashboardCreate, WIDGET_KEYS,
    canonical_page_with_widget_order,
    clone_8_0::portable_fixed::{self, ClickHouseChange, ClickHouseUpdate, FixedRows},
};
use crate::{FixedGlobalViewItem, ReadOnlyGateway, ReadWriteGateway, VersionedDashboardSnapshot};

// Set only after the independent 8.0.0 dashboard.update contract is verified.
const FIXED_GRAPH_UPDATE_VERIFIED: bool = true;
// Independent 2-to-3 Graph growth contracts, with and without Clock.
const FIXED_GRAPH_GROWTH_VERIFIED: bool = true;
const FIXED_GRAPH_GROWTH_CLOCK_VERIFIED: bool = true;
const FIXED_GRAPH_DISTINCT_METRIC_GROWTH_VERIFIED: bool = true;
const FIXED_GRAPH_DISTINCT_METRIC_GROWTH_CLOCK_VERIFIED: bool = true;
const UPDATE_CONTRACT: &str = "update_portable_fixed_global_view_8_0_0";
const TRAPPER_CREATE_CONTRACT: &str = "create_portable_fixed_global_view_8_0_0";
const ROWS: [&str; 2] = ["ds.0.itemids.0", "ds.0.itemids.1"];

fn unverified() -> CreateRejection {
    CreateRejection::new(CreateRejectionCode::ContractUnverified).with("contract", UPDATE_CONTRACT)
}

pub(super) fn fingerprint(snapshot: &VersionedDashboardSnapshot) -> Option<String> {
    let raw = snapshot.raw_api_document();
    let access = crate::DashboardAccessState::read(raw)?;
    is_private_owner(raw, &access.owner).then_some(())?;
    graph_8_0::unique_composition_ids(raw)?;
    let fixed = match raw["pages"].as_array()?.len() {
        1 => raw.clone(),
        2 => super::fixed_clock_append::retained_page_with_clock(raw)?,
        _ => return None,
    };
    if portable_fixed::readback_fingerprint(&fixed).is_none()
        && !portable_fixed::growth_readback_shape(&fixed)
    {
        return None;
    }
    graph_8_0::exact_version(snapshot.server_version()).then_some(())?;
    snapshot
        .fingerprint_with_canonical_order(b"zdashstitch-fixed-global-view-graph-update-8.0.0\0")
        .ok()
}

pub(super) async fn recheck_sources(
    proposal: &VerifiedDashboardCreate,
    reader: &ReadOnlyGateway,
    with_clock: bool,
) -> bool {
    match &proposal.scoped_portable_fixed {
        Some(proof)
            if proof.contract() == TRAPPER_CREATE_CONTRACT
                || proof.matches_clickhouse_update_scope(with_clock) =>
        {
            proof.recheck(reader).await
        }
        _ => false,
    }
}

pub(super) fn reserve_send(proposal: &VerifiedDashboardCreate) -> bool {
    proposal
        .scoped_portable_fixed
        .as_ref()
        .is_some_and(portable_fixed::ScopedCreate::reserve_send)
}

struct Mutation {
    before: Value,
    expected: Value,
    params: Value,
    rows: [(String, String); 2],
    added_item: Option<String>,
    differences: Vec<PortableUpdateDifference>,
}

fn field_index(widget: &Value, name: &str) -> Option<usize> {
    let fields = widget["fields"].as_array()?;
    let mut matches = fields
        .iter()
        .enumerate()
        .filter(|(_, field)| field["name"] == name);
    let (index, field) = matches.next()?;
    (matches.next().is_none() && super::text(field.get("type")).as_deref() == Some("4"))
        .then_some(index)
}

fn item_id(field: &Value) -> Option<&str> {
    field["value"]
        .as_str()
        .filter(|id| crate::is_zabbix_id(id) && !id.starts_with('0'))
}

fn external_host_rebinding(old: &str, new: &str, top: &str) -> bool {
    old != new && old != top && new != top
}

fn growth_source_verified(
    external: &FixedGlobalViewItem,
    added: &FixedGlobalViewItem,
    top_host: &str,
    distinct_metric_verified: bool,
) -> bool {
    external_host_rebinding(&external.hostid, &added.hostid, top_host)
        && (if external.key == added.key {
            external.units == added.units && external.value_type == added.value_type
        } else {
            distinct_metric_verified
        })
}

// Compare independently pinned identities. A matching key and UUID must describe
// the same numeric type and units, while a different metric must differ in both.
fn clickhouse_metric_relation(
    old: &FixedGlobalViewItem,
    new: &FixedGlobalViewItem,
) -> Option<bool> {
    if !portable_fixed::in_clickhouse_write_scope(old)
        || !portable_fixed::in_clickhouse_write_scope(new)
    {
        return None;
    }
    let (old_template, old_uuid) = old.template_identity.as_ref()?;
    let (new_template, new_uuid) = new.template_identity.as_ref()?;
    if !old_template.eq_ignore_ascii_case(new_template) {
        return None;
    }
    match (old.key == new.key, old_uuid.eq_ignore_ascii_case(new_uuid)) {
        (true, true) if old.units == new.units && old.value_type == new.value_type => Some(true),
        (false, false) => Some(false),
        _ => None,
    }
}

fn clickhouse_growth_bindings(
    rows: &[(String, String); 2],
    desired: &BTreeMap<String, FixedGlobalViewItem>,
    added_id: &str,
    top_host: &str,
) -> Option<BTreeMap<String, FixedGlobalViewItem>> {
    if rows.iter().any(|(old, new)| old != new || old == added_id) {
        return None;
    }
    let [first, second] = rows;
    let mut retained = [desired.get(&first.0)?, desired.get(&second.0)?]
        .into_iter()
        .filter(|binding| portable_fixed::in_clickhouse_write_scope(binding));
    let old = retained.next()?;
    if retained.next().is_some() {
        return None;
    }
    let mut previous = desired.clone();
    let added = previous.remove(added_id)?;
    if !external_host_rebinding(&old.hostid, &added.hostid, top_host) {
        return None;
    }
    clickhouse_metric_relation(old, &added)?;
    Some(previous)
}

fn mutation(target: &Value, desired: &Value, link: &LinkedGraphPage) -> Option<Mutation> {
    let pages = target["pages"].as_array()?;
    let page = match pages.as_slice() {
        [page] => page,
        [page, _] => {
            super::fixed_clock_append::retained_fixed_page(target)?;
            page
        }
        _ => return None,
    };
    let [desired_page] = desired["pages"].as_array()?.as_slice() else {
        return None;
    };
    if page["dashboard_pageid"] != link.pageid
        || target["name"] != desired["name"]
        || graph_8_0::dashboard_rotation(target) != graph_8_0::dashboard_rotation(desired)
        || !graph_8_0::allowed_keys(
            desired,
            &["name", "auto_start", "display_period", "pages"],
            &[],
        )
        || !graph_8_0::allowed_keys(desired_page, &["name", "display_period", "widgets"], &[])
    {
        return None;
    }
    let widgets = page["widgets"].as_array()?;
    let desired_widgets = desired_page["widgets"].as_array()?;
    if widgets.len() != link.widgetids.len() || widgets.len() != desired_widgets.len() {
        return None;
    }
    let mut linked: BTreeMap<_, _> = widgets
        .iter()
        .enumerate()
        .map(|(index, widget)| Some((widget["widgetid"].as_str()?, index)))
        .collect::<Option<_>>()?;
    let order = link
        .widgetids
        .iter()
        .map(|id| linked.remove(id.as_str()))
        .collect::<Option<Vec<_>>>()?;
    if !linked.is_empty()
        || desired_widgets.iter().any(|widget| {
            !graph_8_0::allowed_keys(widget, &WIDGET_KEYS, &["fields"])
                || widget["fields"].as_array().is_none_or(|fields| {
                    fields.iter().any(|field| {
                        !graph_8_0::allowed_keys(field, &["name", "type", "value"], &[])
                    })
                })
        })
    {
        return None;
    }
    let graph_index = desired_widgets
        .iter()
        .position(|widget| widget["type"] == "svggraph")?;
    let target_index = order[graph_index];
    let next_graph = &desired_widgets[graph_index];
    let prior_graph = &widgets[target_index];
    if prior_graph["type"] != "svggraph" {
        return None;
    }
    let mut before = desired.clone();
    let mut expected = target.clone();
    let expected_graph = &mut expected["pages"][0]["widgets"][target_index];
    let rows: [(String, String); 2] = ROWS
        .into_iter()
        .map(|name| {
            let prior = field_index(prior_graph, name)?;
            let next = field_index(next_graph, name)?;
            let old_id = item_id(&prior_graph["fields"][prior])?;
            let new_id = item_id(&next_graph["fields"][next])?;
            expected_graph["fields"][prior]["value"] = json!(new_id);
            before["pages"][0]["widgets"][graph_index]["fields"][next]["value"] = json!(old_id);
            Some((old_id.to_owned(), new_id.to_owned()))
        })
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()?;
    let added_item = match field_index(next_graph, "ds.0.itemids.2") {
        Some(index) => {
            if rows.iter().any(|(old, new)| old != new)
                || field_index(prior_graph, "ds.0.itemids.2").is_some()
            {
                return None;
            }
            let item = &next_graph["fields"][index];
            let id = item_id(item)?.to_owned();
            if rows.iter().any(|(old, _)| old == &id) {
                return None;
            }
            let color = next_graph["fields"].as_array()?.iter().find(|field| {
                field["name"] == "ds.0.color.2"
                    && super::text(field.get("type")).as_deref() == Some("1")
                    && field["value"].as_str().is_some_and(|value| {
                        value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
            })?;
            let fields = expected_graph["fields"].as_array_mut()?;
            fields.push(item.clone());
            fields.push(color.clone());
            before["pages"][0]["widgets"][graph_index]["fields"]
                .as_array_mut()?
                .retain(|field| {
                    field["name"] != "ds.0.itemids.2" && field["name"] != "ds.0.color.2"
                });
            Some(id)
        }
        None => None,
    };
    let mut differences = Vec::new();
    field_differences(
        &mut differences,
        prior_graph,
        expected_graph,
        page["name"].as_str()?,
    )?;
    if differences.len() != if added_item.is_some() { 2 } else { 1 } {
        return None;
    }
    let mut patches = widgets
        .iter()
        .map(|widget| json!({"widgetid":widget["widgetid"]}))
        .collect::<Vec<_>>();
    patches[target_index]["fields"] = expected_graph["fields"].clone();
    let mut params = json!({"dashboardid":target["dashboardid"],"pages":[{
        "dashboard_pageid":page["dashboard_pageid"],"widgets":patches
    }]});
    if let [_, clock] = pages.as_slice() {
        params["pages"].as_array_mut()?.push(json!({
            "dashboard_pageid": clock["dashboard_pageid"]
        }));
    }

    // Compare the entire page in deployment-link order, treating equivalent
    // authoring and API scalar encodings as equal. Expected keeps all wire values.
    let mut linked_page = expected["pages"][0].clone();
    let candidates = linked_page["widgets"].as_array()?.clone();
    linked_page["widgets"] = Value::Array(
        order
            .into_iter()
            .map(|index| candidates[index].clone())
            .collect(),
    );
    if canonical_page_with_widget_order(&linked_page, true)?
        != canonical_page_with_widget_order(desired_page, true)?
    {
        return None;
    }
    Some(Mutation {
        before,
        expected,
        params,
        rows,
        added_item,
        differences,
    })
}

impl ReadWriteGateway {
    /// Whether the separate fixed Global view Graph update contract is proven.
    pub fn portable_fixed_update_contract_ready(&self) -> bool {
        FIXED_GRAPH_UPDATE_VERIFIED && graph_8_0::exact_version(&self.capabilities().version)
    }

    /// Verify a graph-only update against a linked private fixed Global view.
    pub async fn verify_eight_zero_portable_fixed_graph_update(
        &self,
        target: VersionedDashboardSnapshot,
        desired: &Value,
        bindings: BTreeMap<String, FixedGlobalViewItem>,
        link: &LinkedGraphPage,
        draft_fingerprint: &str,
    ) -> Result<VerifiedPortableUpdate, CreateRejection> {
        let reader = self.reader();
        let context = self.publication_context();
        let raw = target.raw_api_document();
        if !self.portable_fixed_update_contract_ready()
            || (raw["pages"]
                .as_array()
                .is_some_and(|pages| pages.len() == 2)
                && !self.portable_fixed_clock_append_contract_ready())
            || !context.is_live_authenticated()
            || self.capabilities().version != *target.server_version()
            || !is_private_owner(raw, reader.identity().account_userid())
            || !matches!(bindings.len(), 3 | 4)
        {
            return Err(unverified());
        }
        let before_target = fingerprint(&target).ok_or_else(unverified)?;
        let mutation = mutation(raw, desired, link).ok_or_else(unverified)?;
        let growth = mutation.added_item.is_some();
        let with_clock = raw["pages"]
            .as_array()
            .is_some_and(|pages| pages.len() == 2);
        let inherited = bindings
            .values()
            .any(|binding| binding.template_identity.is_some());
        let growth_verified = if with_clock {
            FIXED_GRAPH_GROWTH_CLOCK_VERIFIED
        } else {
            FIXED_GRAPH_GROWTH_VERIFIED
        };
        if (growth && !inherited && !growth_verified)
            || bindings.len() != if growth { 4 } else { 3 }
        {
            return Err(unverified());
        }
        if !self
            .portable_target_is_editable(target.dashboard_id())
            .await
        {
            return Err(unverified());
        }
        let top_host = desired["pages"][0]["widgets"]
            .as_array()
            .and_then(|widgets| widgets.iter().find(|widget| widget["type"] == "tophosts"))
            .and_then(|widget| widget["fields"].as_array())
            .and_then(|fields| fields.iter().find(|field| field["name"] == "hostids.0"))
            .and_then(|field| field["value"].as_str())
            .ok_or_else(unverified)?;
        let (before, clickhouse_update) = if inherited {
            let (before, change) = self
                .previous_clickhouse_reference_bindings(&mutation, &bindings, top_host)
                .await
                .ok_or_else(unverified)?;
            let update = ClickHouseUpdate { change, with_clock };
            if !update.ready() {
                return Err(
                    CreateRejection::new(CreateRejectionCode::ContractUnverified)
                        .with("contract", update.contract()),
                );
            }
            (before, Some(update))
        } else {
            let before = self
                .previous_fixed_graph_bindings(
                    &mutation.rows,
                    &bindings,
                    mutation.added_item.as_deref(),
                )
                .await
                .ok_or_else(unverified)?;
            (before, None)
        };
        if !inherited {
            if let Some(added) = &mutation.added_item {
                let new_source = bindings.get(added).ok_or_else(unverified)?;
                let previous_external = mutation
                    .rows
                    .iter()
                    .filter_map(|(old, _)| before.get(old))
                    .find(|binding| binding.hostid != top_host)
                    .ok_or_else(unverified)?;
                let distinct_metric_verified = if with_clock {
                    FIXED_GRAPH_DISTINCT_METRIC_GROWTH_CLOCK_VERIFIED
                } else {
                    FIXED_GRAPH_DISTINCT_METRIC_GROWTH_VERIFIED
                };
                if !growth_source_verified(
                    previous_external,
                    new_source,
                    top_host,
                    distinct_metric_verified,
                ) {
                    return Err(unverified());
                }
            } else {
                let (old_id, new_id) = mutation
                    .rows
                    .iter()
                    .find(|(old, new)| old != new)
                    .ok_or_else(unverified)?;
                let old_source = before.get(old_id).ok_or_else(unverified)?;
                let new_source = bindings.get(new_id).ok_or_else(unverified)?;
                if !external_host_rebinding(&old_source.hostid, &new_source.hostid, top_host) {
                    return Err(unverified());
                }
            }
        }
        let candidate = VersionedDashboardSnapshot::from_adapter_raw(
            target.connection_id().to_owned(),
            target.server_version().clone(),
            mutation.expected,
        )
        .map_err(|_| unverified())?;
        let readback = PortableUpdateReadback::UpdatedFixedGlobalViewGraph;
        let expected = readback.fingerprint(&candidate).ok_or_else(unverified)?;
        let name = raw["name"].as_str().ok_or_else(unverified)?;
        let expected_contract =
            clickhouse_update.map_or(TRAPPER_CREATE_CONTRACT, ClickHouseUpdate::contract);
        let mut graphs = Vec::new();
        for (document, sources, row_count) in [
            (&mutation.before, before, 2),
            (desired, bindings, if growth { 3 } else { 2 }),
        ] {
            let proposal = self
                .verify_eight_zero_portable_fixed_global_view_rows(
                    document,
                    sources,
                    target.connection_id(),
                    draft_fingerprint,
                    name,
                    clickhouse_update.map_or(FixedRows::Update(row_count), |update| {
                        FixedRows::ClickHouseUpdate(update, row_count)
                    }),
                )
                .await
                .map_err(|_| unverified())?;
            if proposal.scoped_contract() != Some(expected_contract) {
                return Err(unverified());
            }
            graphs.push(proposal);
        }
        if !matches!(
            reader.dashboard_snapshot(target.connection_id(), target.dashboard_id()).await,
            Ok(Some(current)) if fingerprint(&current).as_deref() == Some(&before_target),
        ) {
            return Err(unverified());
        }
        Ok(VerifiedPortableUpdate {
            target,
            graphs,
            params: mutation.params,
            expected,
            readback,
            differences: mutation.differences,
            repeats_append: false,
            access: None,
            previous_mixed_sources: None,
            fixed_clock_append: None,
        })
    }

    async fn previous_clickhouse_reference_bindings(
        &self,
        mutation: &Mutation,
        desired: &BTreeMap<String, FixedGlobalViewItem>,
        top_host: &str,
    ) -> Option<(BTreeMap<String, FixedGlobalViewItem>, ClickHouseChange)> {
        if let Some(added_id) = &mutation.added_item {
            let previous = clickhouse_growth_bindings(&mutation.rows, desired, added_id, top_host)?;
            return Some((previous, ClickHouseChange::Grow));
        }
        let mut previous = desired.clone();
        let (old_id, new_id) = mutation.rows.iter().find(|(old, new)| old != new)?;
        let new = previous.remove(new_id)?;
        if !portable_fixed::in_clickhouse_write_scope(&new) {
            return None;
        }
        let old = portable_fixed::historical_clickhouse_binding(self.reader(), old_id, &new)
            .await
            .ok()??;
        if !external_host_rebinding(&old.hostid, &new.hostid, top_host) {
            return None;
        }
        if previous.insert(old_id.clone(), old).is_some() {
            return None;
        }
        Some((previous, ClickHouseChange::RebindHost))
    }

    async fn previous_fixed_graph_bindings(
        &self,
        rows: &[(String, String); 2],
        desired: &BTreeMap<String, FixedGlobalViewItem>,
        added_item: Option<&str>,
    ) -> Option<BTreeMap<String, FixedGlobalViewItem>> {
        let [first, second] = rows;
        let card = desired
            .keys()
            .find(|id| **id != first.1 && **id != second.1 && Some(id.as_str()) != added_item)?;
        let before = self
            .reader()
            .items_by_ids(&[first.0.clone(), second.0.clone(), card.clone()])
            .await
            .ok()?;
        if before.len() != 3 {
            return None;
        }
        [
            (first.0.as_str(), first.1.as_str()),
            (second.0.as_str(), second.1.as_str()),
            (card.as_str(), card.as_str()),
        ]
        .into_iter()
        .map(|(old, new)| {
            let old_item = before.iter().find(|item| item.itemid == old)?;
            let next_binding = desired.get(new)?;
            let value_type = match old_item.value_type {
                0 => ValueType::NumericFloat,
                3 => ValueType::NumericUnsigned,
                _ => return None,
            };
            if old_item.key != next_binding.key
                || old_item.units != next_binding.units
                || value_type != next_binding.value_type
            {
                return None;
            }
            Some((
                old.to_owned(),
                FixedGlobalViewItem {
                    hostid: old_item.hostid.clone(),
                    key: old_item.key.clone(),
                    units: old_item.units.clone(),
                    value_type,
                    template_identity: None,
                },
            ))
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_requires_two_distinct_hosts_outside_the_top_hosts_slot() {
        assert!(external_host_rebinding("21", "22", "20"));
        assert!(!external_host_rebinding("21", "21", "20"));
        assert!(!external_host_rebinding("20", "22", "20"));
        assert!(!external_host_rebinding("21", "20", "20"));
    }

    #[test]
    fn growth_requires_a_third_host_and_separate_proof_for_a_distinct_metric() {
        let binding = |host: &str, key: &str, units: &str, value_type| FixedGlobalViewItem {
            hostid: host.to_owned(),
            key: key.to_owned(),
            units: units.to_owned(),
            value_type,
            template_identity: None,
        };
        let prior = binding("21", "fixture.cpu", "%", ValueType::NumericFloat);
        let same_metric = binding("22", "fixture.cpu", "%", ValueType::NumericFloat);
        let distinct_metric = binding("22", "fixture.memory", "B", ValueType::NumericUnsigned);
        for verified in [false, true] {
            assert!(growth_source_verified(&prior, &same_metric, "20", verified));
            assert_eq!(
                growth_source_verified(&prior, &distinct_metric, "20", verified),
                verified
            );
            for changed in [
                binding("21", "fixture.memory", "B", ValueType::NumericUnsigned),
                binding("20", "fixture.memory", "B", ValueType::NumericUnsigned),
                binding("22", "fixture.cpu", "ms", ValueType::NumericFloat),
                binding("22", "fixture.cpu", "%", ValueType::NumericUnsigned),
            ] {
                assert!(!growth_source_verified(&prior, &changed, "20", verified));
            }
        }
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn clickhouse_growth_preserves_both_prior_bindings_and_requires_the_same_template() {
        let binding = |host: &str, key: &str, value_type, uuid: Option<&str>| FixedGlobalViewItem {
            hostid: host.to_owned(),
            key: key.to_owned(),
            value_type,
            units: String::new(),
            template_identity: uuid.map(|id| ("template".into(), id.into())),
        };
        let rows = [("101".into(), "101".into()), ("102".into(), "102".into())];
        let mut desired = BTreeMap::from([
            (
                "100".into(),
                binding("21", "fixture.value", ValueType::NumericUnsigned, None),
            ),
            (
                "101".into(),
                binding(
                    "21",
                    "system.uptime",
                    ValueType::NumericUnsigned,
                    Some("agent"),
                ),
            ),
            (
                "102".into(),
                binding(
                    "22",
                    "clickhouse.queries",
                    ValueType::NumericUnsigned,
                    Some("old"),
                ),
            ),
            (
                "103".into(),
                binding(
                    "23",
                    "clickhouse.latency",
                    ValueType::NumericFloat,
                    Some("new"),
                ),
            ),
        ]);
        let previous = clickhouse_growth_bindings(&rows, &desired, "103", "21")
            .expect("independent retained and added reference bindings");
        assert!(
            previous
                == desired
                    .iter()
                    .filter(|(id, _)| *id != "103")
                    .map(|(id, item)| (id.clone(), item.clone()))
                    .collect()
        );
        assert!(clickhouse_growth_bindings(&rows, &desired, "102", "21").is_none());
        let mut replacement = rows.clone();
        replacement[1].1 = "103".into();
        assert!(clickhouse_growth_bindings(&replacement, &desired, "103", "21").is_none());

        let original = desired.get("103").expect("added reference").clone();
        for invalid in [
            FixedGlobalViewItem {
                hostid: "22".into(),
                ..original.clone()
            },
            FixedGlobalViewItem {
                hostid: "21".into(),
                ..original.clone()
            },
            FixedGlobalViewItem {
                template_identity: Some(("other".into(), "new".into())),
                ..original.clone()
            },
            FixedGlobalViewItem {
                template_identity: Some(("template".into(), "old".into())),
                ..original.clone()
            },
            FixedGlobalViewItem {
                key: "clickhouse.queries".into(),
                ..original.clone()
            },
        ] {
            desired.insert("103".into(), invalid);
            assert!(clickhouse_growth_bindings(&rows, &desired, "103", "21").is_none());
        }
    }

    #[test]
    fn clickhouse_growth_uses_a_separate_contract_for_each_composition() {
        let without_clock = ClickHouseUpdate {
            change: ClickHouseChange::Grow,
            with_clock: false,
        };
        let with_clock = ClickHouseUpdate {
            change: ClickHouseChange::Grow,
            with_clock: true,
        };
        assert_ne!(without_clock.contract(), with_clock.contract());
        for update in [without_clock, with_clock] {
            let rebind = ClickHouseUpdate {
                change: ClickHouseChange::RebindHost,
                ..update
            };
            assert_ne!(update.contract(), rebind.contract());
        }
    }

    fn fixture() -> (Value, Value, LinkedGraphPage) {
        let target = json!({
            "dashboardid":"30","name":"Synthetic","display_period":"30","auto_start":"1",
            "private":"1","userid":"3","users":[],"userGroups":[],"pages":[{
                "dashboard_pageid":"40","name":"","display_period":"0","widgets":[
                    {"widgetid":"42","type":"clock","name":"Clock","x":"18","y":"0",
                        "width":"18","height":"4","view_mode":"1","fields":[
                            {"name":"clock_type","type":"0","value":"1"}
                        ]},
                    {"widgetid":"41","type":"svggraph","name":"Graph","x":"0","y":"0",
                        "width":"18","height":"4","view_mode":"1","fields":[
                            {"name":"ds.0.itemids.1","type":"4","value":"102"},
                            {"name":"ds.0.itemids.0","type":"4","value":"101"},
                            {"name":"ds.0.color.0","type":"1","value":"CC2200"}
                        ]}
                ]
            }]
        });
        let desired = json!({
            "name":"Synthetic","display_period":30,"auto_start":1,"pages":[{
                "name":"","display_period":0,"widgets":[
                    {"type":"svggraph","name":"Graph","x":0,"y":0,"width":18,"height":4,
                        "view_mode":1,"fields":[
                            {"name":"ds.0.color.0","type":"1","value":"CC2200"},
                            {"name":"ds.0.itemids.0","type":"4","value":"103"},
                            {"name":"ds.0.itemids.1","type":"4","value":"102"}
                        ]},
                    {"type":"clock","name":"Clock","x":18,"y":0,"width":18,"height":4,
                        "view_mode":1,"fields":[{"name":"clock_type","type":"0","value":"1"}]}
                ]
            }]
        });
        let link = LinkedGraphPage {
            pageid: "40".into(),
            widgetids: vec!["41".into(), "42".into()],
        };
        (target, desired, link)
    }

    #[test]
    fn changes_only_one_indexed_item_value_and_retains_all_ids_and_access() {
        let (target, desired, link) = fixture();
        let change = mutation(&target, &desired, &link).unwrap_or_else(|| panic!("one row change"));
        let mut expected = target;
        let graph = &mut expected["pages"][0]["widgets"][1];
        graph["fields"][1]["value"] = json!("103");
        assert_eq!(
            change.params,
            json!({"dashboardid":"30","pages":[{
                "dashboard_pageid":"40","widgets":[{"widgetid":"42"},{"widgetid":"41","fields":graph["fields"]}]
            }]})
        );
        assert_eq!(change.expected, expected);
        assert_eq!(
            change.before["pages"][0]["widgets"][0]["fields"][1]["value"],
            "101"
        );
        assert_eq!(
            change.before["pages"][0]["widgets"][0]["fields"][2]["value"],
            "102"
        );
        assert_eq!(change.differences.len(), 1);
        assert!(mutation(&change.expected, &desired, &link).is_none());
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn growth_retains_two_rows_and_rejects_mixed_changes() {
        let (target, mut desired, link) = fixture();
        desired["pages"][0]["widgets"][0]["fields"][1]["value"] = json!("101");
        desired["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .expect("fields")
            .extend([
                json!({"name":"ds.0.itemids.2","type":"4","value":"103"}),
                json!({"name":"ds.0.color.2","type":"1","value":"123456"}),
            ]);
        let change = mutation(&target, &desired, &link).expect("third row");
        assert_eq!(change.added_item.as_deref(), Some("103"));
        assert_eq!(change.differences.len(), 2);
        let old_fields = target["pages"][0]["widgets"][1]["fields"]
            .as_array()
            .expect("fields");
        let fields = change.expected["pages"][0]["widgets"][1]["fields"]
            .as_array()
            .expect("fields");
        assert_eq!(&fields[..old_fields.len()], old_fields.as_slice());
        assert_eq!(change.expected["private"], target["private"]);
        assert_eq!(
            change.expected["pages"][0]["widgets"][0],
            target["pages"][0]["widgets"][0]
        );
        for (path, value) in [
            ("/pages/0/widgets/0/fields/1/value", json!("104")),
            ("/pages/0/widgets/0/fields/3/value", json!("102")),
            ("/pages/0/widgets/0/fields/4/value", json!("wrong")),
            ("/pages/0/widgets/0/fields/0/value", json!("ABCDEF")),
            ("/pages/0/widgets/1/x", json!(20)),
        ] {
            let mut changed = desired.clone();
            *changed.pointer_mut(path).expect("fixture path") = value;
            assert!(mutation(&target, &changed, &link).is_none(), "{path}");
        }
    }

    #[test]
    fn rejects_other_page_widget_access_and_field_changes() {
        let (target, desired, mut link) = fixture();
        for (path, value) in [
            ("/name", json!("Other dashboard name")),
            ("/auto_start", json!(0)),
            ("/pages/0/name", json!("Other page name")),
            ("/pages/0/display_period", json!(60)),
            ("/pages/0/widgets/0/view_mode", json!(0)),
            ("/pages/0/widgets/0/fields/0/value", json!("123456")),
            ("/pages/0/widgets/0/fields/1/type", json!("1")),
            ("/pages/0/widgets/0/fields/1/value", json!("0")),
            ("/pages/0/widgets/0/fields/2/value", json!("104")),
            ("/pages/0/widgets/1/x", json!(20)),
            ("/pages/0/widgets/1/fields/0/value", json!("0")),
        ] {
            let mut changed = desired.clone();
            *changed
                .pointer_mut(path)
                .unwrap_or_else(|| panic!("fixture path {path}")) = value;
            assert!(mutation(&target, &changed, &link).is_none(), "{path}");
        }
        let mut shared = desired.clone();
        shared["users"] = json!([]);
        assert!(mutation(&target, &shared, &link).is_none());
        link.widgetids.swap(0, 1);
        assert!(mutation(&target, &desired, &link).is_none());
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn graph_update_retains_appended_clock_page_and_all_allocated_ids() {
        let mut target: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/fixed_global_view_raw.json"
        ))
        .unwrap_or_else(|error| panic!("fixed dashboard fixture: {error}"));
        target["private"] = json!("1");
        target["userid"] = json!("3");
        target["users"] = json!([]);
        target["userGroups"] = json!([]);
        let added = json!({
            "dashboard_pageid":"42","name":"Clock page","display_period":"0","widgets":[{
                "widgetid":"112","name":"Clock","type":"clock","x":"0","y":"0",
                "width":"18","height":"4","view_mode":"0","fields":[]
            }]
        });
        target["pages"]
            .as_array_mut()
            .expect("pages")
            .push(added.clone());
        let link = LinkedGraphPage {
            pageid: "40".into(),
            widgetids: (100..108).map(|id| id.to_string()).collect(),
        };
        let mut desired = json!({
            "name":target["name"],"auto_start":target["auto_start"],
            "display_period":target["display_period"],"pages":[target["pages"][0]]
        });
        desired["pages"][0]
            .as_object_mut()
            .expect("page")
            .remove("dashboard_pageid");
        let widgets = desired["pages"][0]["widgets"]
            .as_array_mut()
            .expect("widgets");
        for widget in widgets.iter_mut() {
            widget.as_object_mut().expect("widget").remove("widgetid");
        }
        let graph = widgets
            .iter_mut()
            .find(|widget| widget["type"] == "svggraph")
            .expect("Graph");
        let row = field_index(graph, ROWS[0]).expect("row");
        graph["fields"][row]["value"] = json!("203");
        let change = mutation(&target, &desired, &link).expect("one managed row change");
        assert_eq!(change.params["pages"][1], json!({"dashboard_pageid":"42"}));
        assert_eq!(change.expected["pages"][1], added);
        assert_eq!(change.expected["users"], target["users"]);
        assert_eq!(change.expected["userid"], target["userid"]);
        let expected = VersionedDashboardSnapshot::from_adapter_raw(
            "conn".into(),
            "8.0.0".parse().expect("version"),
            change.expected.clone(),
        )
        .expect("expected snapshot");
        let readback = PortableUpdateReadback::UpdatedFixedGlobalViewGraph;
        let fingerprint = readback.fingerprint(&expected).expect("full read-back");
        for (path, value) in [
            ("/pages/1/dashboard_pageid", json!("43")),
            ("/pages/1/widgets/0/widgetid", json!("113")),
            ("/pages/1/widgets/0/name", json!("Changed Clock")),
            ("/pages/1/widgets/0/x", json!("1")),
            ("/pages/1/name", json!("Changed page")),
            ("/private", json!("0")),
        ] {
            let mut raw = change.expected.clone();
            *raw.pointer_mut(path).expect("fixture path") = value;
            let snapshot = VersionedDashboardSnapshot::from_adapter_raw(
                "conn".into(),
                "8.0.0".parse().expect("version"),
                raw,
            )
            .expect("changed snapshot");
            assert!(
                !readback.matches_fingerprint(&snapshot, &fingerprint),
                "{path}"
            );
        }
        let graph = desired["pages"][0]["widgets"]
            .as_array_mut()
            .expect("widgets")
            .iter_mut()
            .find(|widget| widget["type"] == "svggraph")
            .expect("Graph");
        let row = field_index(graph, ROWS[0]).expect("first row");
        graph["fields"][row]["value"] = target["pages"][0]["widgets"]
            .as_array()
            .expect("widgets")
            .iter()
            .find(|widget| widget["type"] == "svggraph")
            .expect("target Graph")["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .find(|field| field["name"] == ROWS[0])
            .expect("target first row")["value"]
            .clone();
        graph["fields"].as_array_mut().expect("fields").extend([
            json!({"name":"ds.0.itemids.2","type":"4","value":"203"}),
            json!({"name":"ds.0.color.2","type":"1","value":"00AA77"}),
        ]);
        for with_clock in [true, false] {
            let mut original = target.clone();
            if !with_clock {
                original["pages"].as_array_mut().expect("pages").pop();
            }
            let growth = mutation(&original, &desired, &link).expect("third row");
            assert_eq!(growth.differences.len(), 2);
            assert_eq!(growth.added_item.as_deref(), Some("203"));
            let snapshot = VersionedDashboardSnapshot::from_adapter_raw(
                "conn".into(),
                "8.0.0".parse().expect("version"),
                growth.expected.clone(),
            )
            .expect("grown snapshot");
            let hash = readback
                .fingerprint(&snapshot)
                .expect("full three-row readback");
            assert!(readback.matches_fingerprint(&snapshot, &hash));
            assert_ne!(original, growth.expected);
            assert_eq!(growth.expected["private"], original["private"]);
            assert_eq!(growth.expected["userid"], original["userid"]);
            assert_eq!(growth.expected["users"], original["users"]);
            assert_eq!(growth.expected["userGroups"], original["userGroups"]);
            if with_clock {
                assert_eq!(growth.expected["pages"][1], added);
                assert_eq!(growth.params["pages"][1], json!({"dashboard_pageid":"42"}));
            }
            assert!(portable_fixed::readback_fingerprint(&growth.expected).is_none());
            let mut drift = growth.expected.clone();
            drift["pages"][0]["dashboard_pageid"] = json!("99");
            let changed = VersionedDashboardSnapshot::from_adapter_raw(
                "conn".into(),
                "8.0.0".parse().expect("version"),
                drift,
            )
            .expect("drift snapshot");
            assert!(!readback.matches_fingerprint(&changed, &hash));
        }
        target["pages"].as_array_mut().expect("pages").swap(0, 1);
        assert!(mutation(&target, &desired, &link).is_none());
    }
}
