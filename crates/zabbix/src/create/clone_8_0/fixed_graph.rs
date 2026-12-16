// SPDX-License-Identifier: MIT OR Apache-2.0

//! Fixed rows from the account-visible inventory of one Global view Graph.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    BTreeMap, BTreeSet, ReadMethod, ReadOnlyGateway, VersionedDashboardSnapshot, global_view,
};
use crate::is_zabbix_id;

pub(in crate::create) fn source_shape(
    source: &VersionedDashboardSnapshot,
) -> Option<super::CopyContent> {
    global_view::fixed_source(source.raw_api_document(), false)
}

// This scope preserves the entire visible pattern result before selection.
// The renderer clips a larger result, so it cannot supply that evidence.
pub(super) const PATTERN_RENDER_LIMIT: usize =
    crate::AdapterProfile::V8_0.graph_pattern_displayed_items_limit();

pub(super) fn copy_fingerprint(document: &Value) -> Option<String> {
    crate::create::content_fingerprint_with_domain(
        document,
        b"zdashstitch-fixed-graph-copy-8.0.0\0",
    )
}

pub(in crate::create) fn readback_fingerprint(document: &Value) -> Option<String> {
    global_view::fixed_copy(document)
        .then(|| copy_fingerprint(document))
        .flatten()
}

#[derive(Eq, PartialEq)]
pub(super) struct Mask {
    widget_id: String,
    host: String,
    item: String,
    color: String,
}

impl Mask {
    pub(super) fn new(widget_id: &str, host: &str, item: &str, color: &str) -> Option<Self> {
        let literal_or_prefix = |pattern: &str| {
            let prefix = pattern.strip_suffix('*').unwrap_or(pattern);
            !prefix.is_empty()
                && pattern.len() <= 255
                && prefix.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
                && !prefix.contains(['*', '%', '_', '{', '}', '\\'])
        };
        (is_zabbix_id(widget_id) && literal_or_prefix(host) && literal_or_prefix(item)).then(|| {
            Self {
                widget_id: widget_id.into(),
                host: host.into(),
                item: item.into(),
                color: color.into(),
            }
        })
    }

    pub(super) async fn read(
        &self,
        reader: &ReadOnlyGateway,
        fingerprint: &str,
    ) -> crate::Result<Option<FixedGraphReview>> {
        let Some(role) = reader.eight_zero_sharing_role().await? else {
            return Ok(None);
        };
        let hosts = reader.fixed_svggraph_visible_hosts(&self.host).await?;
        if hosts.truncated || hosts.objects.is_empty() {
            return Ok(None);
        }
        let host_ids: Vec<_> = hosts.objects.iter().map(|host| &host.hostid).collect();
        let params = json!({
            "output":["itemid","hostid","name","name_resolved","key_","units","value_type","status","flags"],
            "hostids":host_ids,
            "search":{"name_resolved":[self.item]},
            "searchWildcardsEnabled":true,
            "searchByAny":true,
            "filter":{"value_type":[0,3]},
            "webitems":true,
            "inheritedTags":true,
            "sortfield":"name",
            "sortorder":"ASC",
            "limit": PATTERN_RENDER_LIMIT + 1,
        });
        let matches = reader
            .bounded_inventory_rows(ReadMethod::ItemGet, params, PATTERN_RENDER_LIMIT, true)
            .await?;
        if !(1..=PATTERN_RENDER_LIMIT).contains(&matches.len()) {
            return Ok(None);
        }
        let host_by_id: BTreeMap<_, _> = hosts
            .objects
            .iter()
            .map(|host| (host.hostid.as_str(), host))
            .collect();
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        let rows = matches
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let item_id = item["itemid"].as_str().filter(|id| is_zabbix_id(id))?;
                let host = host_by_id.get(item["hostid"].as_str()?)?;
                let name = item["name_resolved"]
                    .as_str()
                    .filter(|name| !name.is_empty())?;
                item["key_"].as_str().filter(|key| !key.is_empty())?;
                let units = item["units"].as_str()?;
                if item["name"] != name
                    || !name.is_ascii()
                    || name.chars().any(char::is_control)
                    || !ids.insert(item_id)
                    || !names.insert(name.to_ascii_lowercase())
                    || !matches!(super::number(&item["value_type"]), Some(0 | 3))
                    || super::number(&item["status"]) != Some(0)
                    || super::number(&item["flags"]) != Some(0)
                {
                    return None;
                }
                Some(FixedGraphRow {
                    item_id: item_id.into(),
                    host_id: host.hostid.clone(),
                    host_name: host.name.clone(),
                    name: name.into(),
                    units: units.into(),
                    color: color_at(&self.color, matches.len(), index)?,
                })
            })
            .collect::<Option<Vec<_>>>();
        let Some(rows) = rows else {
            return Ok(None);
        };
        let selected_hosts = rows
            .iter()
            .map(|row| row.host_id.as_str())
            .collect::<BTreeSet<_>>();
        let Some(monitored) =
            super::graph_8_0::monitored_hosts(reader, selected_hosts.into_iter().collect()).await?
        else {
            return Ok(None);
        };
        if reader.eight_zero_sharing_role().await?.as_ref() != Some(&role) {
            return Ok(None);
        }
        let evidence = json!([
            fingerprint,
            self.widget_id,
            reader.identity().fingerprint(),
            role.roleid,
            role.super_admin,
            hosts.objects,
            monitored,
            matches,
            rows,
        ]);
        Ok(Some(FixedGraphReview {
            widget_id: self.widget_id.clone(),
            fingerprint: format!("{:x}", Sha256::digest(evidence.to_string().as_bytes())),
            host_pattern: self.host.clone(),
            item_pattern: self.item.clone(),
            rows,
        }))
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FixedGraphRow {
    pub item_id: String,
    pub host_id: String,
    pub host_name: String,
    pub name: String,
    pub units: String,
    pub color: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FixedGraphReview {
    pub widget_id: String,
    pub fingerprint: String,
    pub host_pattern: String,
    pub item_pattern: String,
    pub rows: Vec<FixedGraphRow>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FixedGraphSelection {
    pub fingerprint: String,
    pub item_ids: Vec<String>,
}

impl FixedGraphSelection {
    /// Deterministic reference positions for the replacement preview. This
    /// projection supplies item IDs only; the copy planner must separately
    /// prove the selection and materialize the renderer's order and colors.
    #[doc(hidden)]
    pub fn replacement_input(
        &self,
        source: &VersionedDashboardSnapshot,
        additions: Vec<(Value, Vec<crate::BlueprintItemBinding>)>,
    ) -> Option<VersionedDashboardSnapshot> {
        let scope = source_shape(source)?.global_view?;
        let mask = scope.fixed_mask()?;
        if !self.well_formed() {
            return None;
        }
        let mut document = if additions.is_empty() {
            source.raw_api_document().clone()
        } else {
            let page = source.raw_api_document()["pages"][0]["dashboard_pageid"].as_str()?;
            super::append_to_copy(source.raw_api_document(), page, additions, true)?.0
        };
        let fields = fixed_dataset(&mut document, &mask.widget_id)?;
        for (index, id) in self.item_ids.iter().enumerate() {
            fields.push(json!({"name":format!("ds.0.itemids.{index}"),"type":4,"value":id}));
            fields.push(json!({"name":format!("ds.0.color.{index}"),"type":1,"value":mask.color}));
        }
        VersionedDashboardSnapshot::from_adapter_raw(
            source.connection_id().to_owned(),
            source.server_version().clone(),
            document,
        )
        .ok()
    }

    #[must_use]
    pub fn well_formed(&self) -> bool {
        self.fingerprint.len() == 64
            && self.fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
            && (1..=PATTERN_RENDER_LIMIT).contains(&self.item_ids.len())
            && self.item_ids.iter().all(|id| is_zabbix_id(id))
            && self.item_ids.iter().collect::<BTreeSet<_>>().len() == self.item_ids.len()
    }
}

impl FixedGraphReview {
    /// Materialize only the selected rows, preserving their renderer order.
    pub(super) fn selected_rows(
        &self,
        selection: &FixedGraphSelection,
    ) -> Option<Vec<&FixedGraphRow>> {
        if self.fingerprint != selection.fingerprint || !selection.well_formed() {
            return None;
        }
        let rows: Vec<_> = self
            .rows
            .iter()
            .filter(|row| selection.item_ids.contains(&row.item_id))
            .collect();
        (rows.len() == selection.item_ids.len()).then_some(rows)
    }

    #[must_use]
    pub fn contains_selection(&self, selection: &FixedGraphSelection) -> bool {
        self.selected_rows(selection).is_some()
    }

    pub(super) fn materialize(
        &self,
        source: &VersionedDashboardSnapshot,
        selection: &FixedGraphSelection,
    ) -> Option<VersionedDashboardSnapshot> {
        let rows = self.selected_rows(selection)?;
        let mut document = source.raw_api_document().clone();
        let fields = fixed_dataset(&mut document, &self.widget_id)?;
        for (index, row) in rows.iter().enumerate() {
            fields
                .push(json!({"name":format!("ds.0.itemids.{index}"),"type":4,"value":row.item_id}));
            fields.push(json!({"name":format!("ds.0.color.{index}"),"type":1,"value":row.color}));
        }
        VersionedDashboardSnapshot::from_adapter_raw(
            source.connection_id().to_owned(),
            source.server_version().clone(),
            document,
        )
        .ok()
    }
}

fn fixed_dataset<'a>(document: &'a mut Value, widget_id: &str) -> Option<&'a mut Vec<Value>> {
    let graph = document["pages"][0]["widgets"]
        .as_array_mut()?
        .iter_mut()
        .find(|widget| widget["widgetid"] == widget_id)?;
    let fields = graph["fields"].as_array_mut()?;
    fields.retain(|field| {
        !field["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("ds.0."))
    });
    fields.push(json!({"name":"ds.0.dataset_type","type":0,"value":"0"}));
    Some(fields)
}

/// 8.0.0 CColorPicker shades. The PHP range can omit its right endpoint
/// when floating-point multiplication lands above 50.
fn color_at(base: &str, count: usize, index: usize) -> Option<String> {
    if base.len() != 6
        || !base.bytes().all(|ch| ch.is_ascii_hexdigit())
        || index >= count
        || count > PATTERN_RENDER_LIMIT
    {
        return None;
    }
    let percent = if count == 1 {
        0.0
    } else {
        let step = 100.0 / count as f64;
        let includes_endpoint = -50.0 + count as f64 * step <= 50.0;
        // Zabbix removes the first member only for an odd-length range
        // with a redundant endpoint. Otherwise any redundant member is last.
        let start = usize::from(count.is_multiple_of(2) && includes_endpoint);
        -50.0 + (index + start) as f64 * step
    };
    let mut result = String::new();
    use std::fmt::Write as _;
    for pair in [0, 2, 4] {
        let channel = f64::from(u8::from_str_radix(&base[pair..pair + 2], 16).ok()?);
        write!(
            &mut result,
            "{:02X}",
            (channel + 2.55 * percent).clamp(0.0, 255.0) as u8
        )
        .ok()?;
    }
    Some(result)
}

impl ReadOnlyGateway {
    /// Projects a saved fixed selection using this account's current complete
    /// inventory, with the original widget geometry and display settings.
    /// This read grants no write authority.
    #[doc(hidden)]
    pub async fn fixed_graph_conversion_snapshot(
        &self,
        source: &VersionedDashboardSnapshot,
        selection: &FixedGraphSelection,
    ) -> crate::Result<Option<VersionedDashboardSnapshot>> {
        Ok(self
            .fixed_graph_review(source)
            .await?
            .and_then(|review| review.materialize(source, selection)))
    }

    /// Fresh matches visible to this account for the narrow fixed Graph shape.
    pub async fn fixed_graph_review(
        &self,
        source: &VersionedDashboardSnapshot,
    ) -> crate::Result<Option<FixedGraphReview>> {
        if source.server_version() != &self.capabilities().version {
            return Ok(None);
        }
        let Some(scope) = source_shape(source).and_then(|content| content.global_view) else {
            return Ok(None);
        };
        let Some(mask) = scope.fixed_mask() else {
            return Ok(None);
        };
        mask.read(self, source.fingerprint()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shades_are_indexed_by_visible_rows_before_selection() {
        for (count, colors) in [
            (1, vec!["8FD7F9"]),
            (2, vec!["8FD7F9", "FFFFFF"]),
            (3, vec!["0F5779", "64ACCE", "B9FFFF"]),
        ] {
            let actual: Vec<_> = (0..count)
                .map(|index| {
                    color_at("8FD7F9", count, index).unwrap_or_else(|| panic!("fixture shade"))
                })
                .collect();
            assert_eq!(actual, colors);
        }
        assert_eq!(color_at("8FD7F9", 4, 0).as_deref(), Some("4F97B9"));
        // The range has 22 members here and starts at -50, instead of
        // dropping the first shade as it does for other even row counts.
        assert_eq!(color_at("8FD7F9", 22, 0).as_deref(), Some("0F5779"));
        assert_eq!(color_at("8FD7F9", 50, 49).as_deref(), Some("FFFFFF"));
        assert!(color_at("8FD7F9", PATTERN_RENDER_LIMIT + 1, 0).is_none());
    }
}
