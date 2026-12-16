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
    canonical_page_with_widget_order, clone_8_0::portable_fixed,
};
use crate::{FixedGlobalViewItem, ReadOnlyGateway, ReadWriteGateway, VersionedDashboardSnapshot};

// Set only after the independent 8.0.0 dashboard.update contract is verified.
const FIXED_GRAPH_UPDATE_VERIFIED: bool = true;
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
    portable_fixed::readback_fingerprint(raw)?;
    graph_8_0::exact_version(snapshot.server_version()).then_some(())?;
    snapshot
        .fingerprint_with_canonical_order(b"zdashstitch-fixed-global-view-graph-update-8.0.0\0")
        .ok()
}

pub(super) async fn recheck_sources(
    proposal: &VerifiedDashboardCreate,
    reader: &ReadOnlyGateway,
) -> bool {
    match &proposal.scoped_portable_fixed {
        Some(proof) if proof.contract() == TRAPPER_CREATE_CONTRACT => proof.recheck(reader).await,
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

fn mutation(target: &Value, desired: &Value, link: &LinkedGraphPage) -> Option<Mutation> {
    let [page] = target["pages"].as_array()?.as_slice() else {
        return None;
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
    let rows = ROWS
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
    let mut differences = Vec::new();
    field_differences(
        &mut differences,
        prior_graph,
        expected_graph,
        page["name"].as_str()?,
    )?;
    if differences.len() != 1 {
        return None;
    }
    let mut patches = widgets
        .iter()
        .map(|widget| json!({"widgetid":widget["widgetid"]}))
        .collect::<Vec<_>>();
    patches[target_index]["fields"] = expected_graph["fields"].clone();
    let params = json!({"dashboardid":target["dashboardid"],"pages":[{
        "dashboard_pageid":page["dashboard_pageid"],"widgets":patches
    }]});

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
            || !context.is_live_authenticated()
            || self.capabilities().version != *target.server_version()
            || !is_private_owner(raw, reader.identity().account_userid())
            || bindings.len() != 3
            || bindings
                .values()
                .any(|binding| binding.template_identity.is_some())
        {
            return Err(unverified());
        }
        let before_target = fingerprint(&target).ok_or_else(unverified)?;
        let mutation = mutation(raw, desired, link).ok_or_else(unverified)?;
        if !self
            .portable_target_is_editable(target.dashboard_id())
            .await
        {
            return Err(unverified());
        }
        let candidate = VersionedDashboardSnapshot::from_adapter_raw(
            target.connection_id().to_owned(),
            target.server_version().clone(),
            mutation.expected,
        )
        .map_err(|_| unverified())?;
        let readback = PortableUpdateReadback::UpdatedFixedGlobalViewGraph;
        let expected = readback.fingerprint(&candidate).ok_or_else(unverified)?;
        let before = self
            .previous_fixed_graph_bindings(&mutation.rows, &bindings)
            .await
            .ok_or_else(unverified)?;
        let top_host = desired["pages"][0]["widgets"]
            .as_array()
            .and_then(|widgets| widgets.iter().find(|widget| widget["type"] == "tophosts"))
            .and_then(|widget| widget["fields"].as_array())
            .and_then(|fields| fields.iter().find(|field| field["name"] == "hostids.0"))
            .and_then(|field| field["value"].as_str())
            .ok_or_else(unverified)?;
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
        let name = raw["name"].as_str().ok_or_else(unverified)?;
        let mut graphs = Vec::new();
        for (document, sources) in [(&mutation.before, before), (desired, bindings)] {
            let proposal = self
                .verify_eight_zero_portable_fixed_global_view(
                    document,
                    sources,
                    target.connection_id(),
                    draft_fingerprint,
                    name,
                )
                .await
                .map_err(|_| unverified())?;
            if proposal.scoped_contract() != Some(TRAPPER_CREATE_CONTRACT) {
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
        })
    }

    async fn previous_fixed_graph_bindings(
        &self,
        rows: &[(String, String); 2],
        desired: &BTreeMap<String, FixedGlobalViewItem>,
    ) -> Option<BTreeMap<String, FixedGlobalViewItem>> {
        let [first, second] = rows;
        let card = desired
            .keys()
            .find(|id| **id != first.1 && **id != second.1)?;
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
}
