// SPDX-License-Identifier: MIT OR Apache-2.0

//! A scoped append to an owned private dashboard.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    AdapterRegistry, DashboardAccessState, ItemDetails, ItemFlags, MAX_PORTABLE_APPEND_WIDGETS,
    MAX_PORTABLE_GRAPH_PAGES, PortableUpdateReadback, ReadMethod, ReadWriteGateway, Result,
    VersionedDashboardSnapshot, WriteContract, is_zabbix_id,
};

use super::item_update_8_0::{graph_row, is_page, is_widget};
use super::style_8_0::color;
use super::{VerifiedDashboardUpdate, WriteRejection, WriteRejectionCode, value_as_i64};

// Independently proven on 8.0.0 for contiguous explicit datasets.
const MAX_GRAPH_DATASETS: usize = 3;
const MAX_GRAPH_ROWS: usize = 6;

/// Source selector captured when the local slot was explicitly resolved.
/// Kept local. Only `itemid` enters the dashboard update payload.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BlueprintItemBinding {
    pub itemid: String,
    pub hostid: String,
    pub key: String,
    pub value_type: u8,
    pub units: String,
    /// Local proof for an explicitly chosen discovered instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<BlueprintDiscoveryBinding>,
}

/// Identity retained locally to recheck a selected LLD instance.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BlueprintDiscoveryBinding {
    pub prototype_id: String,
    pub prototype_key: String,
    pub template_uuid: String,
    pub prototype_uuid: String,
}

/// Confirmed locally; a pattern remains dynamic in the outgoing widget.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BlueprintPatternBinding {
    pub selected_hosts: Vec<String>,
    pub fingerprint: String,
}

impl std::fmt::Debug for BlueprintPatternBinding {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BlueprintPatternBinding")
            .finish_non_exhaustive()
    }
}

#[derive(Serialize)]
pub struct BlueprintPatternReview {
    pub fingerprint: String,
    pub matches: Vec<BlueprintPatternMatch>,
}

#[derive(Serialize)]
pub struct BlueprintPatternMatch {
    pub hostid: String,
    pub host_name: String,
    pub itemid: String,
    pub item_name: String,
    pub selected: bool,
}

impl crate::ReadOnlyGateway {
    /// Complete, bounded account-visible review of one proven 8.0 pattern set.
    /// This read-only result grants no write authority.
    pub async fn review_blueprint_pattern(
        &self,
        fields: &[Value],
        selected_hosts: &[String],
    ) -> Result<Option<BlueprintPatternReview>> {
        if self.capabilities().version.to_string() != "8.0.0" {
            return Ok(None);
        }
        if !(2..=4).contains(&selected_hosts.len())
            || fields.len() != selected_hosts.len() + 3
            || selected_hosts.iter().any(|id| !is_zabbix_id(id))
            || selected_hosts.iter().collect::<BTreeSet<_>>().len() != selected_hosts.len()
        {
            return Ok(None);
        }
        for index in 0..selected_hosts.len() {
            let name = format!("ds.0.hosts.{index}");
            let mut matching = fields
                .iter()
                .filter(|field| field["name"] == name && field["type"] == "1");
            let Some(mask) = matching.next().and_then(|field| field["value"].as_str()) else {
                return Ok(None);
            };
            if matching.next().is_some() || mask.contains('*') {
                return Ok(None);
            }
        }
        let Some(spec) =
            crate::create::graph_8_0::patterns::PatternSpec::from_blueprint_fields(fields, 0)
        else {
            return Ok(None);
        };
        let Some(inputs) =
            crate::create::graph_8_0::patterns::read_clone_inputs(self, &spec).await?
        else {
            return Ok(None);
        };
        if inputs.blueprint_selected_hosts() != selected_hosts {
            return Ok(None);
        }
        let projection = inputs.blueprint_projection();
        let hosts = projection["visible_hosts"]
            .as_array()
            .ok_or_else(|| crate::ZabbixError::SnapshotShape("pattern review".to_owned()))?;
        let items = projection["visible_items"]
            .as_array()
            .ok_or_else(|| crate::ZabbixError::SnapshotShape("pattern review".to_owned()))?;
        let mut matches = Vec::with_capacity(items.len());
        for item in items {
            let Some(hostid) = item["hostid"].as_str() else {
                return Ok(None);
            };
            let Some(host) = hosts.iter().find(|host| host["hostid"] == hostid) else {
                return Ok(None);
            };
            let (Some(host_name), Some(itemid), Some(item_name), Some(selected)) = (
                host["name"].as_str(),
                item["itemid"].as_str(),
                item["name"].as_str(),
                item["selected"].as_bool(),
            ) else {
                return Ok(None);
            };
            matches.push(BlueprintPatternMatch {
                hostid: hostid.into(),
                host_name: host_name.into(),
                itemid: itemid.into(),
                item_name: item_name.into(),
                selected,
            });
        }
        Ok(Some(BlueprintPatternReview {
            fingerprint: pattern_fingerprint(
                self.identity().fingerprint(),
                &self.capabilities().version.to_string(),
                fields,
                selected_hosts,
                &projection,
            )?,
            matches,
        }))
    }
}

fn pattern_fingerprint(
    server: &str,
    version: &str,
    fields: &[Value],
    selected: &[String],
    projection: &Value,
) -> Result<String> {
    let encoded = serde_json::to_vec(&(
        "blueprint-pattern-v1",
        server,
        version,
        fields,
        selected,
        projection,
    ))
    .map_err(|_| crate::ZabbixError::SnapshotShape("pattern review".to_owned()))?;
    Ok(format!("{:x}", Sha256::digest(encoded)))
}

impl std::fmt::Debug for BlueprintItemBinding {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BlueprintItemBinding")
            .finish_non_exhaustive()
    }
}

pub(super) struct BlueprintAppend {
    widget: Value,
    pageid: String,
    bindings: Vec<BlueprintItemBinding>,
    pattern: Option<BlueprintPatternBinding>,
    role: String,
    pub(super) readback: PortableUpdateReadback,
    attempted: AtomicBool,
}

impl BlueprintAppend {
    pub(super) fn reserve_send(&self) -> bool {
        !self.attempted.swap(true, Ordering::AcqRel)
    }

    pub(super) fn params(&self, current: &VersionedDashboardSnapshot) -> Option<Value> {
        let target = target_shape(current, &self.pageid)?;
        let mut pages = Vec::with_capacity(target.pages.len());
        for (index, page) in target.pages.iter().enumerate() {
            let mut kept = json!({"dashboard_pageid": page["dashboard_pageid"]});
            if index == target.page {
                let mut widgets: Vec<_> = page["widgets"]
                    .as_array()?
                    .iter()
                    .map(|widget| json!({"widgetid": widget["widgetid"]}))
                    .collect();
                widgets.push(self.widget.clone());
                kept["widgets"] = json!(widgets);
            }
            pages.push(kept);
        }
        Some(json!({
            "dashboardid": current.dashboard_id(),
            "pages": pages
        }))
    }

    pub(super) async fn recheck(
        &self,
        writer: &ReadWriteGateway,
        dashboardid: &str,
    ) -> Result<bool> {
        let reader = writer.reader();
        let hosts: BTreeSet<_> = self
            .bindings
            .iter()
            .map(|binding| &binding.hostid)
            .collect();
        let host_rows = if hosts.is_empty() {
            Vec::new()
        } else {
            reader
                .read_inventory_rows(
                    ReadMethod::HostGet,
                    json!({"hostids": hosts, "output": ["hostid", "status"]}),
                )
                .await?
        };
        if host_rows.len() != hosts.len()
            || host_rows
                .iter()
                .any(|row| value_as_i64(&row["status"]) != Some(0))
            || host_rows
                .iter()
                .filter_map(|row| row["hostid"].as_str())
                .collect::<BTreeSet<_>>()
                != hosts.iter().map(|id| id.as_str()).collect()
        {
            return Ok(false);
        }
        for host in hosts {
            let result = reader.portable_host_items(host).await?;
            if result.truncated {
                return Ok(false);
            }
            for binding in self
                .bindings
                .iter()
                .filter(|binding| &binding.hostid == host)
            {
                if !matches_binding(&result.objects, binding) {
                    return Ok(false);
                }
                if let Some(discovery) = &binding.discovery {
                    let prototypes = reader
                        .item_prototypes_by_ids(std::slice::from_ref(&discovery.prototype_id))
                        .await?;
                    if !matches!(prototypes.as_slice(), [prototype]
                        if prototype.itemid == discovery.prototype_id
                        && prototype.hostid == binding.hostid
                        && prototype.key == discovery.prototype_key
                        && prototype.value_type == binding.value_type
                        && prototype.units == binding.units)
                    {
                        return Ok(false);
                    }
                    let identity = reader
                        .portable_prototype_identity(&discovery.prototype_id)
                        .await?;
                    if !identity.is_some_and(|(template, prototype)| {
                        template.eq_ignore_ascii_case(&discovery.template_uuid)
                            && prototype.eq_ignore_ascii_case(&discovery.prototype_uuid)
                    }) {
                        return Ok(false);
                    }
                }
            }
        }
        if let Some(pattern) = &self.pattern {
            let fields = self.widget["fields"]
                .as_array()
                .ok_or_else(|| crate::ZabbixError::SnapshotShape("pattern fields".to_owned()))?;
            if reader
                .review_blueprint_pattern(fields, &pattern.selected_hosts)
                .await?
                .is_none_or(|review| review.fingerprint != pattern.fingerprint)
            {
                return Ok(false);
            }
        }
        let role = if self.pattern.is_some() {
            reader.eight_zero_pattern_create_role().await?
        } else {
            reader.eight_zero_update_role().await?
        };
        Ok(writer.dashboard_is_editable(dashboardid).await? && role.as_deref() == Some(&self.role))
    }
}

fn matches_binding(items: &[ItemDetails], binding: &BlueprintItemBinding) -> bool {
    let mut candidates = items.iter().filter(|item| item.key == binding.key);
    candidates.next().is_some_and(|item| {
        item.itemid == binding.itemid
            && item.hostid == binding.hostid
            && item.value_type == binding.value_type
            && item.units == binding.units
            && match &binding.discovery {
                None => item.flags == ItemFlags::Plain,
                Some(discovery) => {
                    item.flags == ItemFlags::Discovered
                        && item.discovery.as_ref().is_some_and(|link| {
                            link.parent_itemid == discovery.prototype_id
                                && link.prototype_key == discovery.prototype_key
                                && link.currently_discovered == Some(true)
                        })
                }
            }
            && item.enabled == Some(true)
    }) && candidates.next().is_none()
}

struct Target<'a> {
    pages: &'a [Value],
    page: usize,
    widgets: &'a [Value],
    widget_ids: BTreeSet<&'a str>,
}

fn target_shape<'a>(source: &'a VersionedDashboardSnapshot, pageid: &str) -> Option<Target<'a>> {
    let raw = source.raw_api_document();
    let access = DashboardAccessState::read(raw)?;
    let pages = raw["pages"].as_array()?;
    if !crate::capabilities::is_eight_zero_item_update_version(source.server_version())
        || !access.private
        || !access.users.is_empty()
        || !access.groups.is_empty()
        || !(1..=MAX_PORTABLE_GRAPH_PAGES).contains(&pages.len())
    {
        return None;
    }
    let mut page_ids = BTreeSet::new();
    let mut widget_ids = BTreeSet::new();
    let mut target = None;
    for (index, page) in pages.iter().enumerate() {
        let id = page["dashboard_pageid"].as_str()?;
        let widgets = page["widgets"].as_array()?;
        if !is_page(page) || !page_ids.insert(id) || widgets.len() > MAX_PORTABLE_APPEND_WIDGETS {
            return None;
        }
        if id == pageid && widgets.len() < MAX_PORTABLE_APPEND_WIDGETS {
            target = Some((index, widgets.as_slice()));
        }
        for widget in widgets {
            let id = widget["widgetid"].as_str()?;
            if id.starts_with('0')
                || !widget_ids.insert(id)
                || !existing_widget(widget)
                || rectangle(widget).is_none()
            {
                return None;
            }
        }
    }
    let (page, widgets) = target?;
    Some(Target {
        pages,
        page,
        widgets,
        widget_ids,
    })
}

fn existing_widget(widget: &Value) -> bool {
    let Some(kind) = widget["type"].as_str() else {
        return false;
    };
    if !is_widget(widget, kind) || value_as_i64(&widget["view_mode"]) != Some(0) {
        return false;
    }
    let Some(fields) = widget["fields"].as_array() else {
        return false;
    };
    match kind {
        "clock" => {
            fields.is_empty()
                || (fields.len() == 1 && graph_row(widget, "clock_type", 0) == Some("1"))
        }
        "item" | "svggraph" => widget_items(widget).is_some(),
        _ => false,
    }
}

fn rectangle(widget: &Value) -> Option<[i64; 4]> {
    let [x, y, w, h] = ["x", "y", "width", "height"].map(|key| value_as_i64(&widget[key]));
    let (x, y, w, h) = (x?, y?, w?, h?);
    let (right, bottom) = (x.checked_add(w)?, y.checked_add(h)?);
    (x >= 0 && y >= 0 && w > 0 && h > 0 && right <= 72 && bottom <= 64)
        .then_some([x, y, right, bottom])
}

fn shape(
    widget: &Value,
    existing: &[Value],
    bindings: &[BlueprintItemBinding],
) -> Option<WriteContract> {
    let object = widget.as_object()?;
    if object.len() != 8
        || !crate::is_valid_dashboard_name(widget["name"].as_str()?)
        || widget["view_mode"] != "0"
        || ["x", "y", "width", "height"].iter().any(|key| {
            widget[key].as_str().is_none_or(|text| {
                value_as_i64(&widget[key]).is_none_or(|number| text != number.to_string())
            })
        })
        || widget["fields"]
            .as_array()?
            .iter()
            .any(|field| !matches!(field["type"].as_str(), Some("0" | "1" | "4")))
    {
        return None;
    }
    let [x, y, r, b] = rectangle(widget)?;
    for neighbor in existing {
        let [left, top, right, bottom] = rectangle(neighbor)?;
        if r > left && right > x && b > top && bottom > y {
            return None;
        }
    }
    let Some(items) = widget_items(widget) else {
        let fields = widget["fields"].as_array()?;
        return (widget["type"] == "svggraph"
            && bindings.is_empty()
            && graph_row(widget, "ds.0.dataset_type", 0) == Some("1")
            && crate::create::graph_8_0::patterns::PatternSpec::from_blueprint_fields(fields, 0)
                .is_some())
        .then_some(WriteContract::AppendBlueprintPattern);
    };
    if bindings.len() != items.len()
        || !bindings.iter().zip(items).all(|(binding, item)| {
            item == binding.itemid
                && is_zabbix_id(&binding.hostid)
                && !binding.key.is_empty()
                && matches!(binding.value_type, 0 | 3)
        })
    {
        return None;
    }
    if bindings.iter().any(|binding| binding.discovery.is_some()) {
        let (first, rest) = bindings.split_first()?;
        let a = first.discovery.as_ref()?;
        if widget["type"] != "svggraph"
            || !(2..=3).contains(&bindings.len())
            || widget["fields"].as_array()?.len() != 1 + 2 * bindings.len()
            || (rest.iter().any(|binding| {
                binding.hostid != first.hostid
                    || binding.discovery.as_ref().is_none_or(|b| {
                        a.prototype_id != b.prototype_id
                            || a.prototype_key != b.prototype_key
                            || a.template_uuid != b.template_uuid
                            || a.prototype_uuid != b.prototype_uuid
                    })
            }) && !mixed_lld_three_rows(bindings))
        {
            return None;
        }
        return Some(WriteContract::AppendBlueprintLld);
    }
    match widget["type"].as_str()? {
        "item" => Some(WriteContract::AppendBlueprintItem),
        "svggraph" => Some(WriteContract::AppendBlueprintGraph),
        _ => None,
    }
}

// A separately tested shape: three selected discovered items, two hosts and
// two prototypes from the same template, with one prototype present on both
// hosts. No plain item may be mixed in; all proof is re-read before sending.
fn mixed_lld_three_rows(bindings: &[BlueprintItemBinding]) -> bool {
    if bindings.len() != 3 {
        return false;
    }
    let mut hosts = BTreeSet::new();
    let mut identities = BTreeSet::new();
    let mut pairs = BTreeSet::new();
    let mut template = None;
    for binding in bindings {
        let Some(discovery) = &binding.discovery else {
            return false;
        };
        let current_template = discovery.template_uuid.to_ascii_lowercase();
        if template
            .as_ref()
            .is_some_and(|value| value != &current_template)
        {
            return false;
        }
        template = Some(current_template);
        let identity = (
            discovery.prototype_uuid.to_ascii_lowercase(),
            discovery.prototype_key.as_str(),
        );
        hosts.insert(binding.hostid.as_str());
        identities.insert(identity.clone());
        if !pairs.insert((binding.hostid.as_str(), identity)) {
            return false;
        }
    }
    hosts.len() == 2 && identities.len() == 2
}

fn widget_items(widget: &Value) -> Option<Vec<&str>> {
    let count = widget["fields"].as_array()?.len();
    let item_id = |name: &str| {
        graph_row(widget, name, 4).filter(|id| is_zabbix_id(id) && !id.starts_with('0'))
    };
    match widget["type"].as_str()? {
        "item"
            if count == 1
                || (count == 3
                    && graph_row(widget, "show.0", 0) == Some("2")
                    && graph_row(widget, "bg_color", 1)
                        .is_some_and(|value| value.is_empty() || color(value))) =>
        {
            Some(vec![item_id("itemid.0")?])
        }
        "svggraph" => explicit_graph_items(widget),
        _ => None,
    }
}

fn explicit_graph_items(widget: &Value) -> Option<Vec<&str>> {
    let fields = widget["fields"].as_array()?;
    if !(3..=MAX_GRAPH_DATASETS + 2 * MAX_GRAPH_ROWS).contains(&fields.len()) {
        return None;
    }
    let mut items = Vec::new();
    let mut matched_fields = 0;
    for dataset in 0..MAX_GRAPH_DATASETS {
        let prefix = format!("ds.{dataset}.");
        let count = fields
            .iter()
            .filter_map(|field| field["name"].as_str())
            .filter(|name| name.starts_with(&prefix))
            .count();
        if count == 0 {
            break;
        }
        let rows = count / 2;
        if count < 3
            || count % 2 == 0
            || items.len() + rows > MAX_GRAPH_ROWS
            || graph_row(widget, &format!("{prefix}dataset_type"), 0) != Some("0")
        {
            return None;
        }
        for row in 0..rows {
            let id = graph_row(widget, &format!("{prefix}itemids.{row}"), 4)?;
            if !is_zabbix_id(id)
                || id.starts_with('0')
                || items.contains(&id)
                || !graph_row(widget, &format!("{prefix}color.{row}"), 1).is_some_and(color)
            {
                return None;
            }
            items.push(id);
        }
        matched_fields += count;
    }
    // Every field must be a required row or the dataset discriminator.
    (matched_fields == fields.len()).then_some(items)
}

/// Local precheck for offering a publication preview. Live authority and
/// binding checks are still required before planning and before sending.
pub fn can_preview_blueprint_append(
    source: &VersionedDashboardSnapshot,
    pageid: &str,
    widget: &Value,
    bindings: &[BlueprintItemBinding],
    pattern: Option<&BlueprintPatternBinding>,
) -> bool {
    let Some(target) = target_shape(source, pageid) else {
        return false;
    };
    shape(widget, target.widgets, bindings).is_some_and(|contract| {
        if (contract == WriteContract::AppendBlueprintPattern) != pattern.is_some() {
            return false;
        }
        AdapterRegistry::resolve_server(source.server_version().clone())
            .is_ok_and(|profile| profile.dashboard_write_contracts.is_verified(contract))
    })
}

impl ReadWriteGateway {
    /// Independently verifies the append shape, live bindings and dashboard
    /// permissions. The result still requires the application's confirmation.
    pub async fn verify_blueprint_append(
        &self,
        source: &VersionedDashboardSnapshot,
        pageid: &str,
        widget: Value,
        bindings: Vec<BlueprintItemBinding>,
        pattern: Option<BlueprintPatternBinding>,
        local_fingerprint: String,
    ) -> Result<std::result::Result<VerifiedDashboardUpdate, WriteRejection>> {
        let refusal = |code, step| Err(WriteRejection::new(code).with("step", step));
        let invalid = |step| refusal(WriteRejectionCode::SnapshotShapeInvalid, step);
        let context = self.publication_context();
        let Some(target) = target_shape(source, pageid) else {
            return Ok(invalid("blueprint_target"));
        };
        let Some(contract) = shape(&widget, target.widgets, &bindings) else {
            return Ok(invalid("blueprint_widget"));
        };
        if (contract == WriteContract::AppendBlueprintPattern) != pattern.is_some() {
            return Ok(invalid("blueprint_pattern_evidence"));
        }
        let reader = self.reader();
        if !context
            .capabilities
            .dashboard_write_contracts
            .is_verified(contract)
        {
            return Ok(Err(WriteRejection::new(
                WriteRejectionCode::ContractUnverified,
            )
            .with("contract", contract.as_str())));
        }
        if source.raw_api_document()["userid"].as_str() != Some(reader.identity().account_userid())
        {
            return Ok(refusal(
                WriteRejectionCode::AuthorityOffline,
                "blueprint_owner",
            ));
        }
        let role = if contract == WriteContract::AppendBlueprintPattern {
            reader.eight_zero_pattern_create_role().await?
        } else {
            reader.eight_zero_update_role().await?
        };
        let Some(role) = role else {
            return Ok(refusal(
                WriteRejectionCode::AuthorityOffline,
                "blueprint_role",
            ));
        };
        let readback = PortableUpdateReadback::AppendedBlueprintAt {
            page: target.page,
            widget: target.widgets.len(),
        };
        let append = BlueprintAppend {
            widget,
            pageid: pageid.to_owned(),
            bindings,
            pattern,
            role,
            readback: readback.clone(),
            attempted: AtomicBool::new(false),
        };
        if !append.recheck(self, source.dashboard_id()).await? {
            return Ok(refusal(
                WriteRejectionCode::SourceValueStale,
                "blueprint_binding_or_permission",
            ));
        }
        let mut raw = source.raw_api_document().clone();
        let mut added = append.widget.clone();
        let Some(id) = (1..=target.widget_ids.len() + 1)
            .map(|id| id.to_string())
            .find(|id| !target.widget_ids.contains(id.as_str()))
        else {
            return Ok(invalid("blueprint_readback"));
        };
        added["widgetid"] = json!(id);
        let Some(widgets) = raw["pages"][target.page]["widgets"].as_array_mut() else {
            return Ok(invalid("blueprint_readback"));
        };
        widgets.push(added);
        let expected = VersionedDashboardSnapshot::from_adapter_raw(
            source.connection_id().to_owned(),
            source.server_version().clone(),
            raw,
        )?;
        let Some(expected_fingerprint) = readback.fingerprint(&expected) else {
            return Ok(invalid("blueprint_readback"));
        };
        Ok(Ok(VerifiedDashboardUpdate {
            connection_id: source.connection_id().to_owned(),
            server_version: source.server_version().clone(),
            dashboard_id: source.dashboard_id().to_owned(),
            source_fingerprint: source.fingerprint().to_owned(),
            expected_fingerprint,
            local_fingerprint,
            authority_fingerprint: context.binding_fingerprint,
            item_update_evidence: None,
            blueprint_append: Some(append),
            replacements: Vec::new(),
            replacement_count: 1,
            required_contracts: BTreeSet::from([contract]),
            changed_pages: vec![target.page],
            kinds: BTreeMap::from([(contract, 1)]),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding() -> BlueprintItemBinding {
        BlueprintItemBinding {
            itemid: "7".to_owned(),
            hostid: "6".to_owned(),
            key: "example.blueprint".to_owned(),
            value_type: 3,
            units: "B".to_owned(),
            discovery: None,
        }
    }

    #[test]
    fn append_refuses_changes_to_the_stored_binding_and_duplicate_keys() {
        let binding = binding();
        let item = ItemDetails {
            itemid: binding.itemid.clone(),
            hostid: binding.hostid.clone(),
            key: binding.key.clone(),
            name: "Synthetic item".to_owned(),
            value_type: binding.value_type,
            units: binding.units.clone(),
            flags: ItemFlags::Plain,
            enabled: Some(true),
            templateid: None,
            discovery: None,
            owner_name: None,
        };
        assert!(matches_binding(std::slice::from_ref(&item), &binding));
        for stale in [
            ItemDetails {
                itemid: "8".into(),
                ..item.clone()
            },
            ItemDetails {
                hostid: "8".into(),
                ..item.clone()
            },
            ItemDetails {
                key: "example.other".into(),
                ..item.clone()
            },
            ItemDetails {
                value_type: 0,
                ..item.clone()
            },
            ItemDetails {
                units: "%".into(),
                ..item.clone()
            },
            ItemDetails {
                flags: ItemFlags::Discovered,
                ..item.clone()
            },
            ItemDetails {
                enabled: None,
                ..item.clone()
            },
            ItemDetails {
                enabled: Some(false),
                ..item.clone()
            },
        ] {
            assert!(!matches_binding(&[stale], &binding));
        }
        assert!(!matches_binding(
            &[
                item.clone(),
                ItemDetails {
                    itemid: "8".into(),
                    ..item
                }
            ],
            &binding
        ));
    }

    #[test]
    fn discovered_binding_requires_the_same_current_prototype() {
        let mut binding = binding();
        binding.discovery = Some(BlueprintDiscoveryBinding {
            prototype_id: "9".into(),
            prototype_key: "disk[{#NAME}]".into(),
            template_uuid: "11111111111111111111111111111111".into(),
            prototype_uuid: "22222222222222222222222222222222".into(),
        });
        let item = ItemDetails {
            itemid: binding.itemid.clone(),
            hostid: binding.hostid.clone(),
            key: binding.key.clone(),
            name: "Discovered synthetic item".into(),
            value_type: binding.value_type,
            units: binding.units.clone(),
            flags: ItemFlags::Discovered,
            enabled: Some(true),
            templateid: None,
            owner_name: None,
            discovery: Some(crate::ItemDiscoveryLink {
                parent_itemid: "9".into(),
                prototype_key: "disk[{#NAME}]".into(),
                currently_discovered: Some(true),
            }),
        };
        assert!(matches_binding(std::slice::from_ref(&item), &binding));
        for link in [
            None,
            Some(crate::ItemDiscoveryLink {
                parent_itemid: "10".into(),
                ..item
                    .discovery
                    .clone()
                    .unwrap_or_else(|| panic!("discovery"))
            }),
            Some(crate::ItemDiscoveryLink {
                prototype_key: "other[{#NAME}]".into(),
                ..item
                    .discovery
                    .clone()
                    .unwrap_or_else(|| panic!("discovery"))
            }),
            Some(crate::ItemDiscoveryLink {
                currently_discovered: None,
                ..item
                    .discovery
                    .clone()
                    .unwrap_or_else(|| panic!("discovery"))
            }),
            Some(crate::ItemDiscoveryLink {
                currently_discovered: Some(false),
                ..item
                    .discovery
                    .clone()
                    .unwrap_or_else(|| panic!("discovery"))
            }),
        ] {
            assert!(!matches_binding(
                &[ItemDetails {
                    discovery: link,
                    ..item.clone()
                }],
                &binding
            ));
        }
        assert!(!matches_binding(
            &[ItemDetails {
                flags: ItemFlags::Plain,
                ..item
            }],
            &binding
        ));
    }

    #[test]
    fn lld_append_is_limited_to_two_or_three_instances_of_one_prototype_on_one_host() {
        let mut first = binding();
        first.discovery = Some(BlueprintDiscoveryBinding {
            prototype_id: "9".into(),
            prototype_key: "disk[{#NAME}]".into(),
            template_uuid: "11111111111111111111111111111111".into(),
            prototype_uuid: "22222222222222222222222222222222".into(),
        });
        let mut second = first.clone();
        second.itemid = "8".into();
        let widget = json!({"type":"svggraph","name":"LLD","view_mode":"0","x":"0","y":"3","width":"21","height":"3",
            "fields":[{"name":"ds.0.dataset_type","type":"0","value":"0"},
                {"name":"ds.0.itemids.0","type":"4","value":"7"},{"name":"ds.0.color.0","type":"1","value":"A1B2C3"},
                {"name":"ds.0.itemids.1","type":"4","value":"8"},{"name":"ds.0.color.1","type":"1","value":"C3B2A1"}]});
        assert_eq!(
            shape(&widget, &[], &[first.clone(), second.clone()]),
            Some(WriteContract::AppendBlueprintLld)
        );
        let mut other_host = second.clone();
        other_host.hostid = "10".into();
        assert_eq!(shape(&widget, &[], &[first.clone(), other_host]), None);
        let mut other_prototype = second.clone();
        other_prototype
            .discovery
            .as_mut()
            .unwrap_or_else(|| panic!("discovery"))
            .prototype_id = "10".into();
        assert_eq!(shape(&widget, &[], &[first.clone(), other_prototype]), None);
        let mut third = second.clone();
        third.itemid = "11".into();
        let mut three = widget.clone();
        three["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .extend([
                json!({"name":"ds.0.itemids.2","type":"4","value":"11"}),
                json!({"name":"ds.0.color.2","type":"1","value":"C3B2A1"}),
            ]);
        assert_eq!(
            shape(&three, &[], &[first.clone(), second.clone(), third.clone()]),
            Some(WriteContract::AppendBlueprintLld)
        );
        let mut other = third.clone();
        other
            .discovery
            .as_mut()
            .unwrap_or_else(|| panic!("discovery"))
            .prototype_uuid = "33333333333333333333333333333333".into();
        assert_eq!(
            shape(&three, &[], &[first.clone(), second.clone(), other]),
            None
        );
        let mut other_host_same_prototype = second.clone();
        other_host_same_prototype.hostid = "10".into();
        other_host_same_prototype
            .discovery
            .as_mut()
            .unwrap_or_else(|| panic!("discovery"))
            .prototype_id = "19".into();
        let mut other_prototype_on_second_host = third.clone();
        other_prototype_on_second_host.hostid = "10".into();
        let discovery = other_prototype_on_second_host
            .discovery
            .as_mut()
            .unwrap_or_else(|| panic!("discovery"));
        discovery.prototype_id = "20".into();
        discovery.prototype_key = "network[{#NAME}]".into();
        discovery.prototype_uuid = "33333333333333333333333333333333".into();
        let mixed = [
            first.clone(),
            other_host_same_prototype,
            other_prototype_on_second_host,
        ];
        assert_eq!(
            shape(&three, &[], &mixed),
            Some(WriteContract::AppendBlueprintLld)
        );
        let mut mixed_plain = mixed.clone();
        mixed_plain[2].discovery = None;
        assert_eq!(shape(&three, &[], &mixed_plain), None);
        let mut foreign_template = mixed;
        foreign_template[2]
            .discovery
            .as_mut()
            .unwrap_or_else(|| panic!("discovery"))
            .template_uuid = "44444444444444444444444444444444".into();
        assert_eq!(shape(&three, &[], &foreign_template), None);
        let mut four = three.clone();
        four["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .extend([
                json!({"name":"ds.0.itemids.3","type":"4","value":"12"}),
                json!({"name":"ds.0.color.3","type":"1","value":"C3B2A1"}),
            ]);
        let mut fourth = third.clone();
        fourth.itemid = "12".into();
        assert_eq!(
            shape(&four, &[], &[first.clone(), second.clone(), third, fourth]),
            None
        );
        let mut plain = second;
        plain.discovery = None;
        assert_eq!(shape(&widget, &[], &[first, plain]), None);
    }

    #[test]
    fn append_rejects_unknown_fields_source_shapes_and_overlaps() {
        let clock = json!({"x":"0","y":"0","width":"20","height":"3"});
        let widget = json!({
            "type":"item","name":"Metric","view_mode":"0","x":"0","y":"3","width":"21","height":"3",
            "fields":[{"name":"itemid.0","type":"4","value":"7"}],
        });
        let source = [binding()];
        assert_eq!(
            shape(&widget, std::slice::from_ref(&clock), &source),
            Some(WriteContract::AppendBlueprintItem)
        );
        for (pointer, replacement) in [
            ("/x", json!("71")),
            ("/y", json!("2")),
            ("/fields/0/name", json!("itemid._reference")),
            ("/fields/0/type", json!("3")),
            ("/fields/0/value", json!("8")),
            ("/view_mode", json!("1")),
        ] {
            let mut changed = widget.clone();
            *changed
                .pointer_mut(pointer)
                .unwrap_or_else(|| panic!("field")) = replacement;
            assert_eq!(shape(&changed, std::slice::from_ref(&clock), &source), None);
        }
        assert_eq!(shape(&widget, &[clock], &[]), None);
    }

    #[test]
    fn pattern_append_requires_exact_proven_shape_and_no_explicit_bindings() {
        let clock = json!({"x":"0","y":"0","width":"20","height":"3"});
        let widget = json!({"type":"svggraph","name":"Dynamic","view_mode":"0","x":"0","y":"3","width":"21","height":"3",
        "fields":[
            {"name":"ds.0.dataset_type","type":"0","value":"1"},
            {"name":"ds.0.hosts.0","type":"1","value":"Example A"},
            {"name":"ds.0.hosts.1","type":"1","value":"Example B"},
            {"name":"ds.0.items.0","type":"1","value":"Synthetic *"},
            {"name":"ds.0.color","type":"1","value":"A1B2C3"}
        ]});
        assert_eq!(
            shape(&widget, std::slice::from_ref(&clock), &[]),
            Some(WriteContract::AppendBlueprintPattern)
        );
        assert_eq!(
            shape(&widget, std::slice::from_ref(&clock), &[binding()]),
            None
        );
        let mut three = widget.clone();
        three["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .push(json!({"name":"ds.0.hosts.2","type":"1","value":"Example C"}));
        assert_eq!(
            shape(&three, std::slice::from_ref(&clock), &[]),
            Some(WriteContract::AppendBlueprintPattern)
        );
        let mut four = three;
        four["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .push(json!({"name":"ds.0.hosts.3","type":"1","value":"Example D"}));
        assert_eq!(
            shape(&four, std::slice::from_ref(&clock), &[]),
            Some(WriteContract::AppendBlueprintPattern)
        );
        let mut five = four.clone();
        five["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .push(json!({"name":"ds.0.hosts.4","type":"1","value":"Example E"}));
        assert_eq!(shape(&five, std::slice::from_ref(&clock), &[]), None);
        for (pointer, replacement) in [
            ("/fields/1/value", json!("")),
            ("/fields/2/value", json!("Example A")),
            ("/fields/3/value", json!("")),
            ("/fields/4/value", json!("not-a-color")),
            ("/fields/0/value", json!("0")),
        ] {
            let mut changed = widget.clone();
            *changed
                .pointer_mut(pointer)
                .unwrap_or_else(|| panic!("field")) = replacement;
            assert_eq!(shape(&changed, std::slice::from_ref(&clock), &[]), None);
        }
        let mut changed = widget.clone();
        changed["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .push(json!({"name":"reference","type":"1","value":"ABCDE"}));
        assert_eq!(shape(&changed, &[clock], &[]), None);
    }

    #[test]
    fn pattern_evidence_changes_for_server_version_fields_hosts_and_external_matches() {
        let fields = vec![json!({"name":"ds.0.items.0","value":"Synthetic *"})];
        let hosts = vec!["1".to_owned(), "2".to_owned()];
        let projection = json!({"role":"3","visible_items":[{"hostid":"3","itemid":"4","name":"Synthetic X","selected":false}]});
        let fingerprint =
            |server, version, fields: &[Value], hosts: &[String], projection: &Value| {
                pattern_fingerprint(server, version, fields, hosts, projection)
                    .unwrap_or_else(|error| panic!("{error}"))
            };
        let original = fingerprint("server", "8.0.0", &fields, &hosts, &projection);
        assert_ne!(
            original,
            fingerprint("other", "8.0.0", &fields, &hosts, &projection)
        );
        assert_ne!(
            original,
            fingerprint("server", "8.0.1", &fields, &hosts, &projection)
        );
        assert_ne!(
            original,
            fingerprint(
                "server",
                "8.0.0",
                &[json!({"name":"ds.0.items.0","value":"changed"})],
                &hosts,
                &projection
            )
        );
        assert_ne!(
            original,
            fingerprint(
                "server",
                "8.0.0",
                &fields,
                &["2".into(), "1".into()],
                &projection
            )
        );
        let mut changed = projection.clone();
        changed["visible_items"][0]["name"] = json!("Synthetic changed");
        assert_ne!(
            original,
            fingerprint("server", "8.0.0", &fields, &hosts, &changed)
        );
    }

    #[test]
    fn append_refuses_unknown_untouched_widgets_and_shared_dashboards() {
        let base = json!({
            "dashboardid":"10","name":"Synthetic target","private":"1","userid":"11",
            "display_period":"30","auto_start":"1","users":[],"userGroups":[],
            "pages":[
                {"dashboard_pageid":"1","name":"Keep","display_period":"0","widgets":[{
                   "widgetid":"2","type":"clock","name":"Clock","view_mode":"0",
                   "x":"0","y":"0","width":"12","height":"3","fields":[]
                }]},
                {"dashboard_pageid":"2","name":"Target","display_period":"0","widgets":[]}
            ]
        });
        let eligible = |raw| {
            let snapshot = VersionedDashboardSnapshot::from_adapter_raw(
                "synthetic".into(),
                "8.0.0".parse().unwrap_or_else(|_| panic!("version")),
                raw,
            )
            .unwrap_or_else(|_| panic!("snapshot"));
            target_shape(&snapshot, "2").is_some()
        };
        assert!(eligible(base.clone()));
        for (pointer, value) in [
            ("/pages/0/widgets/0/type", json!("unknown")),
            (
                "/pages/0/widgets/0/fields",
                json!([{"name":"other","type":"1","value":"example"}]),
            ),
            ("/pages/0/dashboard_pageid", json!("2")),
            ("/private", json!("0")),
            ("/users", json!([{"userid":"3","permission":"2"}])),
        ] {
            let mut changed = base.clone();
            *changed
                .pointer_mut(pointer)
                .unwrap_or_else(|| panic!("field")) = value;
            assert!(!eligible(changed));
        }
    }

    #[test]
    fn explicit_graph_requires_distinct_contiguous_rows_and_colors() {
        let graph = |sizes: &[usize]| {
            let mut fields = Vec::new();
            let mut id = 1;
            for (dataset, size) in sizes.iter().enumerate() {
                fields.push(
                    json!({"name":format!("ds.{dataset}.dataset_type"),"type":"0","value":"0"}),
                );
                for row in 0..*size {
                    fields.extend([
                        json!({"name":format!("ds.{dataset}.itemids.{row}"),"type":"4","value":id.to_string()}),
                        json!({"name":format!("ds.{dataset}.color.{row}"),"type":"1","value":"A1B2C3"}),
                    ]);
                    id += 1;
                }
            }
            json!({"type":"svggraph","fields":fields})
        };
        for sizes in [&[6][..], &[5, 1], &[2, 1, 3]] {
            let mut widget = graph(sizes);
            widget["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("fields"))
                .reverse();
            assert_eq!(
                widget_items(&widget),
                Some(vec!["1", "2", "3", "4", "5", "6"])
            );
        }
        for sizes in [&[7][..], &[4, 3], &[1, 1, 1, 1], &[0, 1], &[1, 0, 1]] {
            assert!(widget_items(&graph(sizes)).is_none());
        }
        for (pointer, value) in [
            ("/fields/0/value", "1"),
            ("/fields/3/name", "ds.1.reference"),
            ("/fields/3/value", "1"),
            ("/fields/4/value", "1"),
            ("/fields/4/value", "02"),
            ("/fields/4/type", "1"),
            ("/fields/4/name", "ds.1.itemids.1"),
            ("/fields/5/name", "ds.2.color.0"),
            ("/fields/5/value", ""),
            ("/fields/5/value", "a1b2c3"),
        ] {
            let mut changed = graph(&[1, 1]);
            *changed
                .pointer_mut(pointer)
                .unwrap_or_else(|| panic!("field")) = json!(value);
            assert!(widget_items(&changed).is_none());
        }
        let mut changed = graph(&[1, 1]);
        changed["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .push(json!({"name":"time_period._reference","type":"1","value":"abcde._timeperiod"}));
        assert!(widget_items(&changed).is_none());
    }

    #[test]
    fn item_background_reset_requires_the_verified_show_mode() {
        let mut item = json!({"type":"item","fields":[
            {"name":"itemid.0","type":"4","value":"7"},
            {"name":"show.0","type":"0","value":"2"},
            {"name":"bg_color","type":"1","value":""}
        ]});
        assert_eq!(widget_items(&item), Some(vec!["7"]));
        item["fields"][1]["value"] = json!("1");
        assert!(widget_items(&item).is_none());
    }
}
