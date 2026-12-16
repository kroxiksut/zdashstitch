// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use super::{
    CreateRejection, CreateRejectionCode, CreateScope, ReadWriteGateway, VerifiedDashboardCreate,
    VersionedDashboardSnapshot, WIDGET_KEYS, graph_8_0, prepare, shape, text,
};
use crate::{
    BlueprintItemBinding, DashboardAccessSelection, ReadMethod, ReadOnlyGateway,
    dashboard_access::SharingRole, is_valid_dashboard_name, is_zabbix_id,
};
use graph_8_0::patterns::{PatternInputs, PatternSpec};

pub(super) mod fixed_graph;
mod fixed_replacement;
mod global_view;
pub(super) mod portable_fixed;
pub(super) mod top_hosts_replacement;

pub(super) const CONTRACT: &str = "clone_dashboard_8_0_0";

pub(super) struct ScopedCloneCreate {
    pub(super) source_fingerprint: String,
    pub(super) require_editable_source: bool,
    local: CheckedContent,
    source: Option<CheckedContent>,
    edited_workcopy: bool,
    replacement: Option<fixed_replacement::Checked>,
    attempted: AtomicBool,
}

struct CheckedContent {
    scope: CopyContent,
    evidence: Evidence,
}

#[derive(Default, Eq, PartialEq)]
pub(super) struct CopyContent {
    items: BTreeSet<String>,
    item_value_ids: BTreeSet<String>,
    explicit_sets: Vec<Vec<String>>,
    float_graph_items: BTreeSet<String>,
    ordered_explicit: bool,
    patterns: Vec<PatternSpec>,
    default_clock: bool,
    rotation_off_graphs: Option<RotationOffGraphs>,
    global_view: Option<global_view::Scope>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum RotationOffGraphs {
    Single,
    SharedPair,
    IndependentPairs,
}

#[derive(Eq, PartialEq)]
struct Evidence {
    role: SharingRole,
    items: Vec<Value>,
    hosts: Vec<Value>,
    discovered_origins: Vec<Vec<DiscoveredOrigin>>,
    patterns: Vec<PatternInputs>,
    global_view: Option<global_view::Evidence>,
}

#[derive(Eq, PartialEq)]
struct DiscoveredOrigin {
    row: Option<usize>,
    root: (String, String),
}

fn number(value: &Value) -> Option<u32> {
    text(Some(value))?.parse().ok()
}

fn reference(value: &str) -> bool {
    value.len() == 5 && value.bytes().all(|byte| byte.is_ascii_uppercase())
}

fn explicit_sets(fields: &[Value]) -> Option<Vec<Vec<String>>> {
    let first = graph_8_0::explicit_dataset_item_ids(fields, 0, 3)?;
    if first.len() >= 2 && fields.len() == 1 + 2 * first.len() {
        return Some(vec![first]);
    }
    let second = graph_8_0::explicit_dataset_item_ids(fields, 1, 2)?;
    (first.len() == 2 && second.len() == 2 && fields.len() == 10).then_some(vec![first, second])
}

// The 8.0.0 ReplaceHost copy probe used the default Clock on the Item value
// page and two linked Graphs on the other page. Do not allow it in other
// copy compositions solely because a default Clock is accepted on the wire.
fn default_clock_copy_shape(pages: &[Value], content: &CopyContent) -> bool {
    let [signals, graphs] = pages else {
        return false;
    };
    let signals = signals["widgets"].as_array().map_or(&[][..], Vec::as_slice);
    let graphs = graphs["widgets"].as_array().map_or(&[][..], Vec::as_slice);
    let ([item, clock], [provider, consumer], [first, second]) =
        (signals, graphs, content.explicit_sets.as_slice())
    else {
        return false;
    };
    let has_field = |widget: &Value, field: &str| {
        widget["fields"]
            .as_array()
            .is_some_and(|fields| fields.iter().any(|row| row["name"] == field))
    };
    item["type"] == "item"
        && clock["type"] == "clock"
        && provider["type"] == "svggraph"
        && consumer["type"] == "svggraph"
        && has_field(provider, "reference")
        && has_field(consumer, "time_period._reference")
        && first.len() == 2
        && first.iter().eq(second.iter().rev())
        && content.item_value_ids.iter().all(|id| first.contains(id))
}

pub(super) fn fresh_ids(
    source: &VersionedDashboardSnapshot,
    copy: &VersionedDashboardSnapshot,
) -> bool {
    matches!((object_ids(source.raw_api_document()), object_ids(copy.raw_api_document())),
        (Some((source_pages, source_widgets)), Some((copy_pages, copy_widgets)))
            if source.dashboard_id() != copy.dashboard_id()
                && source_pages.is_disjoint(&copy_pages) && source_widgets.is_disjoint(&copy_widgets))
}

fn object_ids(document: &Value) -> Option<(BTreeSet<&str>, BTreeSet<&str>)> {
    let mut pages = BTreeSet::new();
    let mut widgets = BTreeSet::new();
    for page in document["pages"].as_array()? {
        let page_id = page["dashboard_pageid"]
            .as_str()
            .filter(|id| is_zabbix_id(id))?;
        if !pages.insert(page_id) {
            return None;
        }
        for widget in page["widgets"].as_array()? {
            let widget_id = widget["widgetid"].as_str().filter(|id| is_zabbix_id(id))?;
            if !widgets.insert(widget_id) {
                return None;
            }
        }
    }
    Some((pages, widgets))
}

/// Narrow 8.0.0 wire contract. Every field is accounted for, since Zabbix
/// accepts fields even when a widget does not use or understand them.
pub(super) fn supported_content(document: &Value) -> Option<CopyContent> {
    copy_content(document, false)
}

pub(super) fn content_with_additions(document: &Value) -> Option<CopyContent> {
    global_view::content(document, true).or_else(|| copy_content(document, true))
}

pub(super) fn global_view_source(document: &Value) -> bool {
    global_view::content(document, false).is_some()
}

fn copy_content(document: &Value, with_added_graph: bool) -> Option<CopyContent> {
    if !graph_8_0::allowed_keys(
        document,
        &["name", "display_period", "auto_start", "pages"],
        &[
            "dashboardid",
            "private",
            "userid",
            "users",
            "userGroups",
            "uuid",
        ],
    ) || number(&document["display_period"]) != Some(30)
    {
        return None;
    }
    let pages = document["pages"].as_array()?;
    if !(1..=2).contains(&pages.len()) || (with_added_graph && pages.len() != 2) {
        return None;
    }
    let mut content = CopyContent::default();
    let mut all_references = BTreeSet::new();
    let mut found_added_graph = false;
    for page in pages {
        if !graph_8_0::allowed_keys(
            page,
            &["name", "display_period", "widgets"],
            &["dashboard_pageid"],
        ) || !matches!(number(&page["display_period"]), Some(0 | 60))
        {
            return None;
        }
        let widgets = page["widgets"].as_array()?;
        let item_page = with_added_graph && widgets.iter().any(|widget| widget["type"] == "item");
        if item_page {
            if found_added_graph
                || !matches!(widgets.len(), 2 | 3)
                || widgets
                    .iter()
                    .filter(|widget| widget["type"] == "svggraph")
                    .count()
                    != 1
                || !widgets
                    .iter()
                    .all(|widget| matches!(widget["type"].as_str(), Some("item" | "svggraph")))
            {
                return None;
            }
            found_added_graph = true;
        } else if !(1..=2).contains(&widgets.len()) {
            return None;
        }
        let mut providers = BTreeSet::new();
        let mut consumers = BTreeSet::new();
        let mut occupied = [0_u128; 64];
        for widget in widgets {
            if !graph_8_0::allowed_keys(widget, &WIDGET_KEYS, &["widgetid", "fields"]) {
                return None;
            }
            let (x, y, width, height) = (
                number(&widget["x"])?,
                number(&widget["y"])?,
                number(&widget["width"])?,
                number(&widget["height"])?,
            );
            if width == 0
                || height == 0
                || x.checked_add(width)? > 72
                || y.checked_add(height)? > 64
                || number(&widget["view_mode"]) != Some(0)
            {
                return None;
            }
            let mask = ((1_u128 << width) - 1) << x;
            for row in &mut occupied[y as usize..(y + height) as usize] {
                if *row & mask != 0 {
                    return None;
                }
                *row |= mask;
            }
            let fields = widget["fields"].as_array()?;
            if fields
                .iter()
                .any(|field| field.as_object().is_none_or(|object| object.len() != 3))
            {
                return None;
            }
            match widget["type"].as_str()? {
                "svggraph" if item_page => {
                    let ids = graph_8_0::ordinary_explicit_item_ids(fields)?;
                    content.items.extend(ids.iter().cloned());
                    content.float_graph_items.extend(ids);
                }
                "svggraph" => {
                    let mut dataset = Vec::new();
                    let mut links = 0;
                    for field in fields {
                        match field["name"].as_str()? {
                            "reference" if number(&field["type"]) == Some(1) => {
                                let value =
                                    field["value"].as_str().filter(|value| reference(value))?;
                                if !all_references.insert(value) || !providers.insert(value) {
                                    return None;
                                }
                                links += 1;
                            }
                            "time_period._reference" if number(&field["type"]) == Some(1) => {
                                let value =
                                    field["value"].as_str()?.strip_suffix("._timeperiod")?;
                                if !reference(value) || !consumers.insert(value) {
                                    return None;
                                }
                                links += 1;
                            }
                            name if name.starts_with("ds.0.")
                                || name.starts_with("ds.1.")
                                || matches!(
                                    name,
                                    "or.0.hosts.0"
                                        | "or.0.items.0"
                                        | "or.0.invert_values"
                                        | "show_problems"
                                        | "graph_item_problems"
                                        | "problemhosts.0"
                                ) =>
                            {
                                dataset.push(field.clone())
                            }
                            _ => return None,
                        }
                    }
                    if links > 1 {
                        return None;
                    }
                    if let Some(sets) = explicit_sets(&dataset) {
                        let count = sets.iter().map(Vec::len).sum::<usize>();
                        if sets.iter().flatten().collect::<BTreeSet<_>>().len() != count
                            || (sets.len() == 2 && content.ordered_explicit)
                        {
                            return None;
                        }
                        content.ordered_explicit |= sets.len() == 2;
                        content.items.extend(sets.iter().flatten().cloned());
                        content.explicit_sets.extend(sets);
                    } else {
                        if !content.patterns.is_empty() {
                            return None;
                        }
                        content.patterns = graph_8_0::patterns::clone_specs(&dataset)?;
                    }
                }
                "item" => {
                    let [field] = fields.as_slice() else {
                        return None;
                    };
                    if field["name"] != "itemid.0" || number(&field["type"]) != Some(4) {
                        return None;
                    }
                    let id = text(Some(&field["value"]))?;
                    if !is_zabbix_id(&id) {
                        return None;
                    }
                    content.item_value_ids.insert(id.clone());
                    content.items.insert(id);
                }
                "clock"
                    if matches!(fields.as_slice(), [field] if field["name"] == "clock_type"
                    && number(&field["type"]) == Some(0) && number(&field["value"]) == Some(1)) => {
                }
                "clock" if fields.is_empty() && !content.default_clock => {
                    content.default_clock = true;
                }
                _ => return None,
            }
        }
        if !consumers.is_subset(&providers) {
            return None;
        }
    }
    if with_added_graph {
        let links = graph_8_0::ordinary_linked::validate_links(document)?;
        if !found_added_graph
            || links.definitions != 1
            || links.edges != 1
            || !plain_linked_copy(&content, document)
        {
            return None;
        }
        for id in content
            .explicit_sets
            .iter()
            .flatten()
            .chain(&content.item_value_ids)
        {
            content.float_graph_items.remove(id);
        }
    }
    if content.ordered_explicit
        && (content.explicit_sets.len() != 2
            || content.items.len() != 4
            || !content.item_value_ids.is_empty()
            || !content.patterns.is_empty())
    {
        return None;
    }
    if content.default_clock && !default_clock_copy_shape(pages, &content) {
        return None;
    }
    match number(&document["auto_start"]) {
        Some(1) => {}
        Some(0) if content.default_clock => {}
        Some(0) => content.rotation_off_graphs = Some(rotation_off_graph_shape(pages, &content)?),
        _ => return None,
    }
    Some(content)
}

fn plain_linked_copy(content: &CopyContent, document: &Value) -> bool {
    content.explicit_sets.len() == 2
        && content.patterns.is_empty()
        && !content.ordered_explicit
        && !content.default_clock
        && number(&document["auto_start"]) == Some(1)
}

fn rotation_off_graph_shape(pages: &[Value], content: &CopyContent) -> Option<RotationOffGraphs> {
    let first_page = pages.first()?;
    if pages
        .iter()
        .any(|page| number(&page["display_period"]) != Some(0))
    {
        return None;
    }
    let graphs = first_page["widgets"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let plain_graph = |graph: &Value, rows: &[String]| {
        graph["type"] == "svggraph"
            && graph["fields"].as_array().map(Vec::len) == Some(1 + 2 * rows.len())
    };
    match (pages, graphs, content.explicit_sets.as_slice()) {
        ([_], [graph], [set]) if plain_graph(graph, set) => Some(RotationOffGraphs::Single),
        ([_, second_page], [first, second], [first_rows, second_rows]) => {
            let [item] = second_page["widgets"]
                .as_array()
                .map_or(&[][..], Vec::as_slice)
            else {
                return None;
            };
            let total = first_rows.len() + second_rows.len();
            if !plain_graph(first, first_rows)
                || !plain_graph(second, second_rows)
                || item["type"] != "item"
                || !content.item_value_ids.contains(first_rows.first()?)
            {
                return None;
            }
            if content.items.len() == total {
                Some(RotationOffGraphs::IndependentPairs)
            } else if total <= 5
                && content.items.len() == first_rows.len().max(second_rows.len())
                && first_rows
                    .iter()
                    .take(2)
                    .eq(second_rows.iter().take(2).rev())
            {
                Some(RotationOffGraphs::SharedPair)
            } else {
                None
            }
        }
        _ => None,
    }
}

// A grown Graph can gain only its third item and its matching color field.
fn rotation_off_growth(source: &Value, local: &Value, scope: &CopyContent) -> bool {
    if scope.rotation_off_graphs.is_none()
        || !supported_content(source).is_some_and(|original| {
            original.rotation_off_graphs == scope.rotation_off_graphs
                && original.explicit_sets.iter().all(|set| set.len() == 2)
        })
    {
        return false;
    }
    let grown: Vec<_> = scope
        .explicit_sets
        .iter()
        .enumerate()
        .filter_map(|(index, set)| (set.len() == 3).then_some(index))
        .collect();
    if grown.is_empty() {
        return false;
    }
    let mut original = source.clone();
    let mut retained = local.clone();
    for widget_index in grown {
        let (Some(original_fields), Some(retained_fields)) = (
            original["pages"][0]["widgets"][widget_index]["fields"].as_array_mut(),
            retained["pages"][0]["widgets"][widget_index]["fields"].as_array_mut(),
        ) else {
            return false;
        };
        retained_fields.retain(|row| {
            !matches!(
                row["name"].as_str(),
                Some("ds.0.itemids.2" | "ds.0.color.2")
            )
        });
        // Slot indexes live in field names, while the API may reorder field rows.
        for fields in [original_fields, retained_fields] {
            fields.sort_by(|left, right| left["name"].as_str().cmp(&right["name"].as_str()));
        }
    }
    retained == original
}

fn independent_graph_metrics(content: &CopyContent, items: &[Value]) -> bool {
    let mut metric_keys = BTreeSet::new();
    content.explicit_sets.iter().all(|set| {
        let mut metric = None;
        set.iter().all(|id| {
            let Some(item) = items.iter().find(|item| item["itemid"] == id.as_str()) else {
                return false;
            };
            let (Some(key), Some(units)) = (item["key_"].as_str(), item["units"].as_str()) else {
                return false;
            };
            number(&item["flags"]) == Some(0)
                && match metric {
                    Some(existing) => existing == (key, units),
                    None => {
                        metric = Some((key, units));
                        metric_keys.insert(key)
                    }
                }
        })
    })
}

async fn evidence(
    reader: &ReadOnlyGateway,
    content: &CopyContent,
    edited_workcopy: bool,
) -> crate::Result<Option<Evidence>> {
    if edited_workcopy && (!content.patterns.is_empty() || content.ordered_explicit) {
        return Ok(None);
    }
    let Some(role) = reader.eight_zero_sharing_role().await? else {
        return Ok(None);
    };
    if content.default_clock && (!edited_workcopy || role.super_admin) {
        return Ok(None);
    }
    let ids = &content.items;
    let mut items = if ids.is_empty() {
        Vec::new()
    } else {
        reader.read_inventory_rows(ReadMethod::ItemGet, json!({
            "itemids":ids,"output":["itemid","hostid","key_","value_type","units","status","flags"],
            "selectDiscoveryData":["parent_itemid","key_","status"],
        })).await?
    };
    items.sort_by(|left, right| left["itemid"].as_str().cmp(&right["itemid"].as_str()));
    if items.len() != ids.len()
        || items.iter().zip(ids).any(|(item, id)| {
            item["itemid"] != id.as_str()
                || item["key_"].as_str().is_none_or(str::is_empty)
                || (edited_workcopy && !item["units"].is_string())
                || !(number(&item["value_type"]) == Some(3)
                    || number(&item["value_type"]) == Some(0)
                        && (content.float_graph_items.contains(id)
                            || content
                                .global_view
                                .as_ref()
                                .is_some_and(|scope| scope.permits_float(id))))
                || number(&item["status"]) != Some(0)
                || !matches!(number(&item["flags"]), Some(0 | 4))
        })
    {
        return Ok(None);
    }
    let Some(hostids) = items
        .iter()
        .map(|item| item["hostid"].as_str().filter(|id| is_zabbix_id(id)))
        .collect::<Option<BTreeSet<_>>>()
    else {
        return Ok(None);
    };
    if !edited_workcopy && hostids.len() != items.len() {
        return Ok(None);
    }
    let independent = content.rotation_off_graphs == Some(RotationOffGraphs::IndependentPairs);
    let graph_metrics_match = match content.rotation_off_graphs {
        Some(RotationOffGraphs::IndependentPairs) => independent_graph_metrics(content, &items),
        Some(RotationOffGraphs::Single | RotationOffGraphs::SharedPair) => {
            items.first().is_some_and(|first| {
                first["units"].is_string()
                    && items.iter().all(|item| {
                        number(&item["flags"]) == Some(0) && first["units"] == item["units"]
                    })
            })
        }
        None => true,
    };
    if !graph_metrics_match {
        return Ok(None);
    }
    let mut ordinary_key = None;
    let mut origins_by_id = BTreeMap::new();
    for item in &items {
        if number(&item["flags"]) == Some(4) {
            let Some(id) = item["itemid"].as_str() else {
                return Ok(None);
            };
            if edited_workcopy || origins_by_id.len() == 3 || content.item_value_ids.contains(id) {
                return Ok(None);
            }
            let Some(origin) = graph_8_0::current_lld_origin(reader, item).await? else {
                return Ok(None);
            };
            origins_by_id.insert(id, origin);
        } else if !edited_workcopy
            && !independent
            && ordinary_key
                .replace(&item["key_"])
                .is_some_and(|key| key != &item["key_"])
        {
            return Ok(None);
        }
    }
    let hosts = if hostids.is_empty() {
        Vec::new()
    } else {
        let Some(hosts) = graph_8_0::monitored_hosts(reader, hostids.into_iter().collect()).await?
        else {
            return Ok(None);
        };
        hosts
    };
    let discovered_origins: Vec<Vec<_>> = content
        .explicit_sets
        .iter()
        .map(|items| {
            items
                .iter()
                .enumerate()
                .filter_map(|(row, id)| {
                    origins_by_id
                        .get(id.as_str())
                        .cloned()
                        .map(|root| DiscoveredOrigin {
                            row: content.ordered_explicit.then_some(row),
                            root,
                        })
                })
                .collect()
        })
        .collect();
    let origin_count = origins_by_id.len();
    let distinct_count = origins_by_id.values().collect::<BTreeSet<_>>().len();
    let proven_origins = match (origin_count, content.ordered_explicit) {
        (0 | 1, false) => true,
        (2, false) => {
            distinct_count == 2
                && content.explicit_sets.iter().any(|set| {
                    set.len() == 2 && set.iter().all(|id| origins_by_id.contains_key(id.as_str()))
                })
        }
        (3, false) => {
            distinct_count == 3
                && content.patterns.is_empty()
                && content.item_value_ids.is_empty()
                && matches!(content.explicit_sets.as_slice(), [set] if set.len() == 3)
        }
        (3, true) => {
            distinct_count == 3
                && matches!(discovered_origins.as_slice(),
            [first, second] if matches!((first.len(), second.len()), (2, 1) | (1, 2)))
        }
        _ => false,
    };
    if !proven_origins {
        return Ok(None);
    }
    let mut patterns = Vec::new();
    for spec in &content.patterns {
        let Some(proof) = graph_8_0::patterns::read_clone_inputs(reader, spec).await? else {
            return Ok(None);
        };
        patterns.push(proof);
    }
    if let [first, second] = patterns.as_slice()
        && !first.accepts_clone_companion(second)
    {
        return Ok(None);
    }
    let global_view = if let Some(scope) = &content.global_view {
        let Some(proof) = scope.evidence(reader, &items).await? else {
            return Ok(None);
        };
        Some(proof)
    } else {
        None
    };
    if reader.eight_zero_sharing_role().await?.as_ref() != Some(&role) {
        return Ok(None);
    }
    Ok(Some(Evidence {
        role,
        items,
        hosts,
        discovered_origins,
        patterns,
        global_view,
    }))
}

impl ScopedCloneCreate {
    pub(super) async fn recheck(&self, reader: &ReadOnlyGateway) -> bool {
        for checked in std::iter::once(&self.local).chain(self.source.as_ref()) {
            if !matches!(evidence(reader, &checked.scope, self.edited_workcopy).await, Ok(Some(current)) if current == checked.evidence)
            {
                return false;
            }
        }
        if let Some(replacement) = &self.replacement
            && !replacement
                .recheck(reader, &self.local.evidence.items)
                .await
        {
            return false;
        }
        true
    }

    pub(super) fn reserve_send(&self) -> bool {
        !self.attempted.swap(true, Ordering::AcqRel)
    }

    pub(super) fn visible_only(&self) -> bool {
        !self.local.evidence.role.super_admin
    }
}

impl ReadOnlyGateway {
    /// Permission for the separately scoped Clone path, with exact patch,
    /// account identity and effective current dashboard rules checked live.
    pub async fn eight_zero_clone_permission(&self) -> crate::Result<bool> {
        Ok(self.eight_zero_sharing_role().await?.is_some())
    }
}

impl ReadWriteGateway {
    pub async fn verify_eight_zero_clone_create(
        &self,
        source: &VersionedDashboardSnapshot,
        local: &VersionedDashboardSnapshot,
        name: &str,
        copy_access: bool,
    ) -> Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_snapshot_copy(
            source,
            local,
            name,
            if copy_access {
                CopyAccess::Recipients
            } else {
                CopyAccess::Private
            },
            CopyEdits::Clone,
        )
        .await
    }

    /// Save a verified whole snapshot. The restore choice derives access
    /// exclusively from the source snapshot, with owner writes restricted to
    /// Super Admin and retaining effective editing permission.
    pub async fn verify_eight_zero_save_as_copy(
        &self,
        source: &VersionedDashboardSnapshot,
        local: &VersionedDashboardSnapshot,
        name: &str,
        restore_access: bool,
    ) -> Result<VerifiedDashboardCreate, CreateRejection> {
        let replacements =
            workcopy_replacements(source.raw_api_document(), local.raw_api_document())
                .ok_or_else(|| shape("widget"))?;
        self.verify_eight_zero_snapshot_copy(
            source,
            local,
            name,
            if restore_access {
                CopyAccess::Restore
            } else {
                CopyAccess::Private
            },
            CopyEdits::Workcopy(&replacements),
        )
        .await
    }

    /// Create a private copy using only the explicitly selected Graph rows.
    pub async fn verify_eight_zero_save_as_fixed_graph_copy(
        &self,
        source: &VersionedDashboardSnapshot,
        selection: &fixed_graph::FixedGraphSelection,
        name: &str,
    ) -> Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_snapshot_copy(
            source,
            source,
            name,
            CopyAccess::Private,
            CopyEdits::FixedGraph {
                selection,
                bindings: &[],
                replacement: None,
            },
        )
        .await
    }

    /// Create a private copy with fixed Graph rows and supported explicit additions.
    pub async fn verify_eight_zero_save_as_fixed_graph_copy_with_widgets(
        &self,
        source: &VersionedDashboardSnapshot,
        selection: &fixed_graph::FixedGraphSelection,
        pageid: &str,
        additions: Vec<(Value, Vec<BlueprintItemBinding>)>,
        name: &str,
    ) -> Result<VerifiedDashboardCreate, CreateRejection> {
        let (raw, bindings, _) = append_to_copy(source.raw_api_document(), pageid, additions, true)
            .ok_or_else(|| shape("widget"))?;
        let local = VersionedDashboardSnapshot::from_adapter_raw(
            source.connection_id().to_owned(),
            source.server_version().clone(),
            raw,
        )
        .map_err(|_| shape("dashboard"))?;
        self.verify_eight_zero_snapshot_copy(
            source,
            &local,
            name,
            CopyAccess::Private,
            CopyEdits::FixedGraph {
                selection,
                bindings: &bindings,
                replacement: None,
            },
        )
        .await
    }

    /// Create a private Global view copy with both ordinary insertions and a
    /// verified replacement of the direct item references of one host.
    pub async fn verify_eight_zero_fixed_graph_replacement_copy(
        &self,
        source: &VersionedDashboardSnapshot,
        edited_source: &VersionedDashboardSnapshot,
        selection: &fixed_graph::FixedGraphSelection,
        additions: (&str, Vec<(Value, Vec<BlueprintItemBinding>)>),
        name: &str,
        top_hosts_evidence: Option<&str>,
    ) -> Result<VerifiedDashboardCreate, CreateRejection> {
        let refuse = || shape("widget");
        let (pageid, additions) = additions;
        if additions.len() != 2
            || source.connection_id() != edited_source.connection_id()
            || source.server_version() != edited_source.server_version()
        {
            return Err(refuse());
        }
        let preview = selection
            .replacement_input(source, additions.clone())
            .ok_or_else(refuse)?;
        let replacements = fixed_replacement::changes(&preview, edited_source, top_hosts_evidence)
            .ok_or_else(refuse)?;
        let (raw, bindings, _) = append_to_copy(source.raw_api_document(), pageid, additions, true)
            .ok_or_else(refuse)?;
        let local = VersionedDashboardSnapshot::from_adapter_raw(
            source.connection_id().to_owned(),
            source.server_version().clone(),
            raw,
        )
        .map_err(|_| shape("dashboard"))?;
        self.verify_eight_zero_snapshot_copy(
            source,
            &local,
            name,
            CopyAccess::Private,
            CopyEdits::FixedGraph {
                selection,
                bindings: &bindings,
                replacement: Some(&replacements),
            },
        )
        .await
    }

    /// Copy a verified composition with an ordinary Graph, a direct Item
    /// value, or a separately verified combination of the two.
    pub async fn verify_eight_zero_save_as_copy_with_widgets(
        &self,
        source: &VersionedDashboardSnapshot,
        pageid: &str,
        additions: Vec<(Value, Vec<BlueprintItemBinding>)>,
        name: &str,
        restore_access: bool,
    ) -> Result<VerifiedDashboardCreate, CreateRejection> {
        let (raw, bindings, scoped_additions) =
            append_to_copy(source.raw_api_document(), pageid, additions, false)
                .ok_or_else(|| shape("widget"))?;
        let local = VersionedDashboardSnapshot::from_adapter_raw(
            source.connection_id().to_owned(),
            source.server_version().clone(),
            raw,
        )
        .map_err(|_| shape("dashboard"))?;
        self.verify_eight_zero_snapshot_copy(
            source,
            &local,
            name,
            if restore_access {
                CopyAccess::Restore
            } else {
                CopyAccess::Private
            },
            CopyEdits::Append {
                bindings: &bindings,
                scoped_additions,
            },
        )
        .await
    }

    async fn verify_eight_zero_snapshot_copy(
        &self,
        source: &VersionedDashboardSnapshot,
        local: &VersionedDashboardSnapshot,
        name: &str,
        access: CopyAccess,
        edits: CopyEdits<'_>,
    ) -> Result<VerifiedDashboardCreate, CreateRejection> {
        let unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified).with("contract", CONTRACT)
        };
        let context = self.publication_context();
        let version = &context.capabilities().version;
        if !graph_8_0::exact_version(version)
            || version != local.server_version()
            || version != source.server_version()
            || !context.is_live_authenticated()
            || source.dashboard_id() != local.dashboard_id()
            || source.connection_id() != local.connection_id()
        {
            return Err(unverified());
        }
        let scope = if let CopyEdits::FixedGraph {
            selection,
            bindings,
            replacement,
        } = &edits
        {
            let mut scope =
                global_view::fixed_source(local.raw_api_document(), !bindings.is_empty())
                    .ok_or_else(unverified)?;
            scope
                .global_view
                .as_mut()
                .and_then(|view| {
                    view.bind_fixed(source.fingerprint().to_owned(), (*selection).clone())
                })
                .ok_or_else(unverified)?;
            if replacement.is_some() {
                for id in &selection.item_ids {
                    scope.items.insert(id.clone());
                    scope.float_graph_items.insert(id.clone());
                }
            }
            Some(scope)
        } else if matches!(
            edits,
            CopyEdits::Append {
                scoped_additions: true,
                ..
            }
        ) {
            content_with_additions(local.raw_api_document())
        } else {
            supported_content(local.raw_api_document())
        }
        .ok_or_else(|| shape("widget"))?;
        let raw = source.raw_api_document();
        let rotation_off_source = number(&raw["auto_start"]) == Some(0)
            && supported_content(raw).is_some_and(|scope| scope.rotation_off_graphs.is_some());
        let access = if scope.rotation_off_graphs.is_some() || rotation_off_source {
            let own_private_source = raw["userid"].as_str()
                == Some(self.reader().identity().account_userid())
                && number(&raw["private"]) == Some(1)
                && raw["users"].as_array().is_some_and(Vec::is_empty)
                && raw["userGroups"].as_array().is_some_and(Vec::is_empty);
            if !matches!(edits, CopyEdits::Clone)
                || !own_private_source
                || !rotation_off_growth(raw, local.raw_api_document(), &scope)
            {
                return Err(unverified());
            }
            // Copying the empty ACL of a private source owned by this account
            // has the same access result as creating a private copy.
            CopyAccess::Private
        } else {
            access
        };
        let (replacements, appended_bindings) = match edits {
            CopyEdits::Clone => (&[][..], &[][..]),
            CopyEdits::Workcopy(replacements) => (replacements, &[][..]),
            CopyEdits::Append { bindings, .. } => (&[][..], bindings),
            CopyEdits::FixedGraph { bindings, .. } => (&[][..], bindings),
        };
        if scope.default_clock {
            let [first, second, third] = replacements else {
                return Err(unverified());
            };
            if access != CopyAccess::Private
                || raw["userid"].as_str() != Some(self.reader().identity().account_userid())
                || number(&raw["private"]) != Some(1)
                || !raw["users"].as_array().is_some_and(Vec::is_empty)
                || !raw["userGroups"].as_array().is_some_and(Vec::is_empty)
                || [second, third]
                    .into_iter()
                    .any(|change| change.old != first.old || change.new != first.new)
            {
                return Err(unverified());
            }
        }
        let fixed_graph = matches!(edits, CopyEdits::FixedGraph { .. });
        let edited_workcopy =
            !replacements.is_empty() || !appended_bindings.is_empty() || fixed_graph;
        let proof = evidence(self.reader(), &scope, edited_workcopy)
            .await
            .ok()
            .flatten();
        let Some(proof) = proof else {
            let rejection = unverified();
            if fixed_graph {
                return Err(rejection.with("reason", "fixed_graph_selection_changed"));
            }
            if scope.global_view.is_some()
                && matches!(
                    self.reader().eight_zero_sharing_role().await,
                    Ok(Some(role)) if !role.super_admin
                )
            {
                return Err(rejection.with("reason", "global_view_graph_inventory"));
            }
            return Err(rejection);
        };
        let items_by_id: BTreeMap<_, _> = proof
            .items
            .iter()
            .filter_map(|item| Some((item["itemid"].as_str()?, item)))
            .collect();
        if !appended_bindings.iter().all(|binding| {
            items_by_id
                .get(binding.itemid.as_str())
                .is_some_and(|item| {
                    item["hostid"] == binding.hostid
                        && item["key_"] == binding.key
                        && item["units"] == binding.units
                        && number(&item["value_type"]) == Some(u32::from(binding.value_type))
                        && number(&item["flags"]) == Some(0)
                })
        }) {
            return Err(unverified());
        }
        let original = if !replacements.is_empty()
            || proof.discovered_origins.iter().any(|set| !set.is_empty())
            || !proof.patterns.is_empty()
        {
            let source_scope =
                supported_content(source.raw_api_document()).ok_or_else(unverified)?;
            if !edited_workcopy && source_scope == scope {
                None
            } else {
                let source_proof = evidence(self.reader(), &source_scope, edited_workcopy)
                    .await
                    .ok()
                    .flatten()
                    .ok_or_else(unverified)?;
                if source_proof.role != proof.role
                    || source_scope.ordered_explicit != scope.ordered_explicit
                    || source_scope.default_clock != scope.default_clock
                    || source_proof.discovered_origins != proof.discovered_origins
                    || source_proof.patterns.len() != proof.patterns.len()
                    || (edited_workcopy
                        && !matching_replacements(&source_proof, &proof, replacements))
                {
                    return Err(unverified());
                }
                Some(CheckedContent {
                    scope: source_scope,
                    evidence: source_proof,
                })
            }
        } else {
            None
        };
        let mut replacement_proof = None;
        let fixed;
        let local = if let CopyEdits::FixedGraph { selection, .. } = edits {
            let review = proof
                .global_view
                .as_ref()
                .and_then(global_view::Scope::fixed_review)
                .ok_or_else(unverified)?;
            let mut projected = review
                .materialize(local, selection)
                .ok_or_else(unverified)?;
            if let CopyEdits::FixedGraph {
                replacement: Some(mapping),
                ..
            } = edits
            {
                let refuse = || unverified().with("reason", "fixed_graph_replacement_scope");
                if proof.role.super_admin {
                    return Err(refuse());
                }
                replacement_proof = Some(
                    fixed_replacement::Checked::new(
                        self.reader(),
                        &proof.items,
                        mapping,
                        &projected,
                    )
                    .await
                    .ok()
                    .flatten()
                    .ok_or_else(refuse)?,
                );
                projected =
                    fixed_replacement::materialize(&projected, mapping).ok_or_else(refuse)?;
                if !global_view::fixed_copy(projected.raw_api_document()) {
                    return Err(refuse());
                }
            }
            fixed = projected;
            if !matches!(
                self.reader().dashboard_snapshot(source.connection_id(), source.dashboard_id()).await,
                Ok(Some(snapshot)) if snapshot.fingerprint() == source.fingerprint()
            ) {
                return Err(unverified());
            }
            &fixed
        } else {
            local
        };
        let prepared = prepare(local, CreateScope::Dashboard, name)?;
        let content_fingerprint = if fixed_graph {
            fixed_graph::copy_fingerprint(&prepared.params).ok_or_else(unverified)?
        } else {
            prepared.content_fingerprint
        };
        let require_editable_source =
            scope.global_view.is_some() || access == CopyAccess::Restore && proof.role.super_admin;
        if require_editable_source
            && !matches!(
                self.reader()
                    .dashboard_is_editable(source.dashboard_id())
                    .await,
                Ok(true)
            )
        {
            return Err(unverified());
        }
        let mut create = VerifiedDashboardCreate {
            scoped_portable_fixed: None,
            portable: false,
            scoped_graph: None,
            scoped_clone: Some(ScopedCloneCreate {
                source_fingerprint: source.fingerprint().to_owned(),
                require_editable_source,
                local: CheckedContent {
                    scope,
                    evidence: proof,
                },
                source: original,
                edited_workcopy,
                replacement: replacement_proof,
                attempted: AtomicBool::new(false),
            }),
            access: None,
            connection_id: local.connection_id().to_owned(),
            source_dashboardid: local.dashboard_id().to_owned(),
            server_version: version.clone(),
            authority_fingerprint: context.binding_fingerprint().to_owned(),
            local_fingerprint: local.fingerprint().to_owned(),
            name: name.to_owned(),
            create_params: prepared.params,
            content_fingerprint,
            requirements: prepared.requirements,
        };
        create.requirements.contracts.clear();
        create.requirements.unknown_widgets.clear();
        if access != CopyAccess::Private {
            let original = source.dashboard_access_state().ok_or_else(unverified)?;
            let selection = DashboardAccessSelection {
                private: Some(original.private),
                owner: require_editable_source.then_some(original.owner),
                users: Some(original.users),
                groups: Some(original.groups),
            };
            create = self
                .bind_eight_zero_create_access(create, &selection)
                .await?;
        }
        Ok(create)
    }
}

struct ItemReplacement<'a> {
    old: &'a str,
    new: &'a str,
}

enum CopyEdits<'a> {
    Clone,
    FixedGraph {
        selection: &'a fixed_graph::FixedGraphSelection,
        bindings: &'a [BlueprintItemBinding],
        replacement: Option<&'a fixed_replacement::Changes>,
    },
    Workcopy(&'a [ItemReplacement<'a>]),
    Append {
        bindings: &'a [BlueprintItemBinding],
        scoped_additions: bool,
    },
}

fn append_to_copy(
    source: &Value,
    pageid: &str,
    additions: Vec<(Value, Vec<BlueprintItemBinding>)>,
    fixed_graph: bool,
) -> Option<(Value, Vec<BlueprintItemBinding>, bool)> {
    object_ids(source)?;
    if !matches!(additions.len(), 1 | 2) {
        return None;
    }
    let global_view = if fixed_graph {
        global_view::fixed_source(source, false)?;
        true
    } else {
        global_view_source(source)
    };
    if !global_view {
        let scope = supported_content(source)?;
        let links = graph_8_0::ordinary_linked::validate_links(source)?;
        if source["pages"].as_array()?.len() != 2
            || links.definitions != 1
            || links.edges != 1
            || scope.item_value_ids.len() != 1
            || !plain_linked_copy(&scope, source)
        {
            return None;
        }
    }
    let mut raw = source.clone();
    let page = raw["pages"]
        .as_array_mut()?
        .iter_mut()
        .find(|page| page["dashboard_pageid"] == pageid)?;
    let widgets = page["widgets"].as_array_mut()?;
    if !global_view && !matches!(widgets.as_slice(), [item] if item["type"] == "item") {
        return None;
    }
    let mut bindings = Vec::new();
    let mut added_types = BTreeSet::new();
    for (widget, selected) in additions {
        let kind = widget["type"].as_str()?;
        if !added_types.insert(kind.to_owned())
            || !graph_8_0::allowed_keys(&widget, &WIDGET_KEYS, &["fields"])
            || !is_valid_dashboard_name(widget["name"].as_str()?)
        {
            return None;
        }
        let fields = widget["fields"].as_array()?;
        let ids = match (kind, fields.as_slice()) {
            ("item", [field])
                if field["name"] == "itemid.0" && number(&field["type"]) == Some(4) =>
            {
                vec![field["value"].as_str()?.to_owned()]
            }
            ("svggraph", fields) => graph_8_0::ordinary_explicit_item_ids(fields)?,
            _ => return None,
        };
        let selected_ids: BTreeSet<_> = selected.iter().map(|binding| &binding.itemid).collect();
        if ids.len() != selected.len()
            || ids.len() != selected_ids.len()
            || ids.iter().any(|id| !selected_ids.contains(id))
            || selected.iter().any(|binding| {
                !(binding.value_type == 3 || kind == "svggraph" && binding.value_type == 0)
                    || binding.discovery.is_some()
                    || !is_zabbix_id(&binding.itemid)
                    || !is_zabbix_id(&binding.hostid)
                    || binding.key.is_empty()
            })
        {
            return None;
        }
        bindings.extend(selected);
        widgets.push(widget);
    }
    if global_view {
        // The source is already in grid order, so its relative order is kept.
        widgets.sort_by_key(global_view::grid_position);
    }
    // Validate the combined placement and prove the existing links still close.
    let scoped_additions = global_view || added_types.contains("svggraph");
    if fixed_graph {
        global_view::fixed_source(&raw, true)?;
    } else if scoped_additions {
        content_with_additions(&raw)?;
    } else {
        supported_content(&raw)?;
    }
    Some((raw, bindings, scoped_additions))
}

// Reconstruct the whole document with only the proven field changes.
fn workcopy_replacements<'a>(
    base: &'a Value,
    local: &'a Value,
) -> Option<Vec<ItemReplacement<'a>>> {
    if base == local {
        return Some(Vec::new());
    }
    let mut expected = base.clone();
    let mut replacements = Vec::new();
    for (page_index, page) in base["pages"].as_array()?.iter().enumerate() {
        for (widget_index, widget) in page["widgets"].as_array()?.iter().enumerate() {
            let mut edited = false;
            for (field_index, field) in widget["fields"].as_array()?.iter().enumerate() {
                let editable = matches!(
                    (widget["type"].as_str(), field["name"].as_str()),
                    (Some("item"), Some("itemid.0"))
                        | (Some("svggraph"), Some("ds.0.itemids.0" | "ds.0.itemids.1"))
                );
                if !editable || number(&field["type"]) != Some(4) {
                    continue;
                }
                let value = &local["pages"][page_index]["widgets"][widget_index]["fields"]
                    [field_index]["value"];
                if value == &field["value"] {
                    continue;
                }
                if edited || replacements.len() == 4 {
                    return None;
                }
                let id =
                    |value: &'a Value| value.as_str().filter(|id| *id != "0" && is_zabbix_id(id));
                replacements.push(ItemReplacement {
                    old: id(&field["value"])?,
                    new: id(value)?,
                });
                expected["pages"][page_index]["widgets"][widget_index]["fields"][field_index]["value"] =
                    value.clone();
                edited = true;
            }
        }
    }
    (!replacements.is_empty() && expected == *local).then_some(replacements)
}

fn matching_replacements(
    base: &Evidence,
    local: &Evidence,
    replacements: &[ItemReplacement<'_>],
) -> bool {
    let mut host_pair = None;
    replacements.iter().all(|replacement| {
        let old = base
            .items
            .iter()
            .find(|item| item["itemid"] == replacement.old);
        let new = local
            .items
            .iter()
            .find(|item| item["itemid"] == replacement.new);
        let (Some(old), Some(new)) = (old, new) else {
            return false;
        };
        let pair = (&old["hostid"], &new["hostid"]);
        pair.0 != pair.1
            && host_pair.get_or_insert(pair) == &pair
            && old["key_"] == new["key_"]
            && old["units"] == new["units"]
    })
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum CopyAccess {
    Private,
    Recipients,
    Restore,
}

#[cfg(test)]
mod tests {
    use super::{
        BlueprintItemBinding, CopyContent, append_to_copy, content_with_additions,
        independent_graph_metrics, rotation_off_growth, supported_content, workcopy_replacements,
    };

    #[test]
    fn copying_with_additions_keeps_both_pages_and_rejects_unproven_insertions() {
        let graph = |id: &str, items: [&str; 2], x: &str, reference: serde_json::Value| {
            json!({"widgetid":id,"type":"svggraph","name":"Graph","x":x,"y":"0","width":"24",
            "height":"6","view_mode":"0","fields":[
                {"type":"0","name":"ds.0.dataset_type","value":"0"},
                    {"type":"4","name":"ds.0.itemids.0","value":items[0]},
                {"type":"1","name":"ds.0.color.0","value":"00CC11"},
                    {"type":"4","name":"ds.0.itemids.1","value":items[1]},
                    {"type":"1","name":"ds.0.color.1","value":"0033FF"},
                reference
            ]})
        };
        let card = |item: &str, x: &str| {
            json!({"type":"item","name":"Item value","x":x,"y":"0","width":"24","height":"6",
                "view_mode":"0","fields":[{"type":"4","name":"itemid.0","value":item}]})
        };
        let mut existing = card("203", "0");
        existing["widgetid"] = json!("13");
        let source = json!({"dashboardid":"2","userid":"3","private":"1","users":[],
        "userGroups":[],"name":"Original","display_period":"30","auto_start":"1","pages":[
            {"dashboard_pageid":"4","name":"Graphs","display_period":"0","widgets":[
                    graph("11",["201","202"],"0",json!({"type":"1","name":"reference","value":"ABCDE"})),
                    graph("12",["202","201"],"24",json!({"type":"1","name":"time_period._reference","value":"ABCDE._timeperiod"}))
            ]},
            {"dashboard_pageid":"5","name":"Items","display_period":"60","widgets":[existing]}
        ]});
        let binding = BlueprintItemBinding {
            itemid: "204".to_owned(),
            hostid: "104".to_owned(),
            key: "fixture.memory".to_owned(),
            value_type: 3,
            units: "B".to_owned(),
            discovery: None,
        };
        let added = card("204", "24");
        let append_card = |document: &Value, page: &str, widget: Value| {
            append_to_copy(document, page, vec![(widget, vec![binding.clone()])], false)
                .map(|(document, _, _)| document)
        };
        let result = append_card(&source, "5", added.clone());
        let mut expected = source.clone();
        expected["pages"][1]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("target widgets"))
            .push(added.clone());
        assert_eq!(result, Some(expected));
        assert!(append_card(&source, "4", added.clone()).is_none());
        assert!(append_card(&source, "5", card("204", "23")).is_none());
        assert!(append_card(&source, "5", card("204", "49")).is_none());
        assert!(append_card(&source, "5", card("205", "24")).is_none());
        let mut drift = source.clone();
        drift["pages"][0]["widgets"][1]["fields"][5]["value"] = json!("FGHIJ._timeperiod");
        assert!(append_card(&drift, "5", added.clone()).is_none());

        let float = BlueprintItemBinding {
            itemid: "205".to_owned(),
            hostid: "105".to_owned(),
            key: "fixture.cpu".to_owned(),
            value_type: 0,
            units: "%".to_owned(),
            discovery: None,
        };
        let mut added_graph = graph("14", ["204", "205"], "48", Value::Null);
        added_graph
            .as_object_mut()
            .unwrap_or_else(|| panic!("graph widget"))
            .remove("widgetid");
        added_graph["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("graph fields"))
            .pop();
        let graph_entry = (added_graph.clone(), vec![binding.clone(), float]);
        let (graph_only, _, has_graph) =
            append_to_copy(&source, "5", vec![graph_entry.clone()], false)
                .unwrap_or_else(|| panic!("Graph addition"));
        assert!(has_graph);
        assert_eq!(graph_only["pages"][1]["widgets"][1], added_graph);
        let (combined, _, has_graph) = append_to_copy(
            &source,
            "5",
            vec![graph_entry.clone(), (added.clone(), vec![binding.clone()])],
            false,
        )
        .unwrap_or_else(|| panic!("Graph and Item value additions"));
        assert!(has_graph);
        assert_eq!(combined["pages"][0], source["pages"][0]);
        assert_eq!(
            combined["pages"][1]["widgets"],
            json!([source["pages"][1]["widgets"][0], added_graph, added])
        );
        assert!(
            content_with_additions(&combined)
                .unwrap_or_else(|| panic!("combined read-back shape"))
                .float_graph_items
                .contains("205")
        );
        assert!(supported_content(&combined).is_none());
        assert!(
            append_to_copy(
                &source,
                "5",
                vec![(added_graph.clone(), vec![binding.clone()])],
                false,
            )
            .is_none()
        );
        assert!(
            append_to_copy(
                &source,
                "5",
                vec![
                    graph_entry.clone(),
                    (card("204", "47"), vec![binding.clone()])
                ],
                false,
            )
            .is_none()
        );
        assert!(append_to_copy(&drift, "5", vec![graph_entry], false).is_none());
    }
    use serde_json::{Value, json};

    #[test]
    fn disabled_rotation_is_scoped_to_one_explicit_graph_with_unchanged_first_two_rows() {
        let source = json!({"name":"Memory","display_period":"30","auto_start":"0",
        "pages":[{"name":"Main","display_period":"0","widgets":[{
            "type":"svggraph","name":"Used memory","x":"0","y":"0","width":"12",
            "height":"4","view_mode":"0","fields":[
                {"type":"0","name":"ds.0.dataset_type","value":"0"},
                {"type":"4","name":"ds.0.itemids.0","value":"100"},
                {"type":"1","name":"ds.0.color.0","value":"AABBCC"},
                {"type":"4","name":"ds.0.itemids.1","value":"200"},
                {"type":"1","name":"ds.0.color.1","value":"FFCCCC"}
            ]
        }]}]});
        let mut grown = source.clone();
        grown["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .extend([
                json!({"type":"4","name":"ds.0.itemids.2","value":"300"}),
                json!({"type":"1","name":"ds.0.color.2","value":"001122"}),
            ]);
        let accepts = |base: &Value, local: &Value| {
            supported_content(local).is_some_and(|scope| rotation_off_growth(base, local, &scope))
        };
        assert!(accepts(&source, &grown));
        let mut reordered = source.clone();
        reordered["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .reverse();
        assert!(accepts(&reordered, &grown));
        assert!(!accepts(&source, &source));
        for (field, replacement) in [(1, "400"), (2, "112233"), (5, "100")] {
            let mut invalid = grown.clone();
            invalid["pages"][0]["widgets"][0]["fields"][field]["value"] = json!(replacement);
            assert!(!accepts(&source, &invalid));
        }
        let mut invalid = grown.clone();
        invalid["auto_start"] = json!("1");
        assert!(!accepts(&source, &invalid));
        assert!(!accepts(&invalid, &grown));
        invalid["auto_start"] = json!("2");
        assert!(supported_content(&invalid).is_none());
        let mut invalid = grown.clone();
        invalid["pages"][0]["display_period"] = json!("60");
        assert!(supported_content(&invalid).is_none());
        let mut invalid = grown.clone();
        invalid["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .push(json!({"type":"1","name":"reference","value":"ABCDE"}));
        assert!(supported_content(&invalid).is_none());
    }

    #[test]
    fn disabled_rotation_keeps_the_other_graph_and_second_page_unchanged() {
        let graph = |name: &str, y: &str, items: [&str; 2], colors: [&str; 2]| {
            json!({"type":"svggraph","name":name,"x":"0","y":y,"width":"12",
            "height":"4","view_mode":"0","fields":[
                {"type":"0","name":"ds.0.dataset_type","value":"0"},
                {"type":"4","name":"ds.0.itemids.0","value":items[0]},
                {"type":"1","name":"ds.0.color.0","value":colors[0]},
                {"type":"4","name":"ds.0.itemids.1","value":items[1]},
                {"type":"1","name":"ds.0.color.1","value":colors[1]}
            ]})
        };
        let source = |neighbor| {
            json!({"name":"Metrics","display_period":"30","auto_start":"0","pages":[
                {"name":"Graphs","display_period":"0","widgets":[
                    graph("Primary", "0", ["100", "200"], ["AABBCC", "FFCCCC"]),
                    graph("Comparison", "4", neighbor, ["5599CC", "CCCC55"])
                ]},
                {"name":"Signals","display_period":"0","widgets":[{
                    "type":"item","name":"Current memory","x":"0","y":"0","width":"12",
                    "height":"4","view_mode":"0","fields":[{"type":"4","name":"itemid.0","value":"100"}]
                }]}
            ]})
        };
        let grow = |dashboard: &mut Value, index: usize| {
            dashboard["pages"][0]["widgets"][index]["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("fields"))
                .extend([
                    json!({"type":"4","name":"ds.0.itemids.2","value":if index == 0 { "500" } else { "600" }}),
                    json!({"type":"1","name":"ds.0.color.2","value":"112233"}),
                ]);
        };
        for neighbor in [["200", "100"], ["300", "400"]] {
            let source = source(neighbor);
            let accepts = |local: &Value| {
                supported_content(local)
                    .is_some_and(|scope| rotation_off_growth(&source, local, &scope))
            };
            assert!(!accepts(&source));
            for index in [0, 1] {
                let other = 1 - index;
                let mut grown = source.clone();
                grow(&mut grown, index);
                assert!(accepts(&grown));

                let mut neighbor_changed = grown.clone();
                neighbor_changed["pages"][0]["widgets"][other]["fields"][2]["value"] =
                    json!("778899");
                assert!(supported_content(&neighbor_changed).is_some());
                assert!(!accepts(&neighbor_changed));

                let mut page_changed = grown.clone();
                page_changed["pages"][1]["name"] = json!("Other page");
                assert!(supported_content(&page_changed).is_some());
                assert!(!accepts(&page_changed));

                let mut unknown = grown.clone();
                unknown["pages"][1]["widgets"][0]["type"] = json!("synthetic_unknown");
                assert!(supported_content(&unknown).is_none());

                grow(&mut grown, other);
                if neighbor == ["200", "100"] {
                    assert!(supported_content(&grown).is_none());
                } else {
                    assert!(accepts(&grown));
                    let mut duplicate_item = grown.clone();
                    duplicate_item["pages"][0]["widgets"][1]["fields"][5]["value"] = json!("500");
                    assert!(!accepts(&duplicate_item));
                    let mut moved = grown.clone();
                    moved["pages"][0]["widgets"][1]["y"] = json!("5");
                    assert!(!accepts(&moved));
                }
            }
        }
        assert!(supported_content(&source(["200", "300"])).is_none());
    }

    #[test]
    fn independent_graph_metrics_match_their_own_set_and_distinct_keys() {
        let content = CopyContent {
            explicit_sets: vec![
                vec!["10".into(), "20".into(), "50".into()],
                vec!["30".into(), "40".into()],
            ],
            ..CopyContent::default()
        };
        let item = |id, key, units| json!({"itemid":id,"key_":key,"units":units,"flags":"0"});
        let items = vec![
            item("10", "memory", "B"),
            item("20", "memory", "B"),
            item("30", "cpu", "%"),
            item("40", "cpu", "%"),
            item("50", "memory", "B"),
        ];
        assert!(independent_graph_metrics(&content, &items));
        assert!(!independent_graph_metrics(&content, &items[..4]));
        for (index, field, drift) in [(4, "key_", "cpu"), (3, "units", "B"), (3, "flags", "4")] {
            let mut incompatible = items.clone();
            incompatible[index][field] = json!(drift);
            assert!(!independent_graph_metrics(&content, &incompatible));
        }
        let mut alias = items;
        for item in &mut alias[2..4] {
            item["key_"] = json!("memory");
        }
        assert!(!independent_graph_metrics(&content, &alias));
    }

    #[test]
    fn a_workcopy_edit_must_preserve_access_and_the_rest_of_the_document() {
        let base = json!({"private":"1","pages":[
            {"widgets":[{"type":"item","fields":[{"name":"itemid.0","type":"4","value":"30"}]}]},
            {"widgets":[{"type":"item","fields":[{"name":"itemid.0","type":"4","value":"40"}]}]},
        ]});
        let mut local = base.clone();
        assert_eq!(
            workcopy_replacements(&base, &local).map(|changes| changes.len()),
            Some(0)
        );
        local["pages"][0]["widgets"][0]["fields"][0]["value"] = json!("31");
        assert_eq!(
            workcopy_replacements(&base, &local).map(|changes| changes.len()),
            Some(1)
        );

        let mut extra_edit = local.clone();
        extra_edit["pages"][1]["widgets"][0]["fields"][0]["value"] = json!("41");
        assert_eq!(
            workcopy_replacements(&base, &extra_edit).map(|changes| changes.len()),
            Some(2)
        );
        let mut missing_page = local.clone();
        missing_page["pages"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("pages"))
            .pop();
        assert!(workcopy_replacements(&base, &missing_page).is_none());
        local["private"] = json!("0");
        assert!(workcopy_replacements(&base, &local).is_none());
    }

    #[test]
    fn graph_replacements_must_keep_the_link_and_change_at_most_one_row_per_widget() {
        let base = json!({"pages":[{"widgets":[{"type":"svggraph","fields":[
            {"name":"ds.0.itemids.0","type":"4","value":"30"},
            {"name":"ds.0.itemids.1","type":"4","value":"40"},
            {"name":"time_period._reference","type":"1","value":"ABCDE._timeperiod"},
        ]}]}]});
        let mut local = base.clone();
        let fields = &mut local["pages"][0]["widgets"][0]["fields"];
        fields[1]["value"] = json!("41");
        assert!(matches!(workcopy_replacements(&base, &local).as_deref(),
            Some([change]) if change.old == "40" && change.new == "41"));
        let mut broken = local.clone();
        broken["pages"][0]["widgets"][0]["fields"][2]["value"] = json!("VWXYZ._timeperiod");
        assert!(workcopy_replacements(&base, &broken).is_none());
        local["pages"][0]["widgets"][0]["fields"][0]["value"] = json!("31");
        assert!(workcopy_replacements(&base, &local).is_none());
    }
}
