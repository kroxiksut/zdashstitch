// SPDX-License-Identifier: MIT OR Apache-2.0

//! Closed 8.0.0 update codec for independently verified portable shapes.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::graph_8_0::PortableUpdateSources;
use super::{
    CreateRejection, CreateRejectionCode, VerifiedDashboardCreate, graph_8_0, shape, text,
};
use crate::dashboard_access::VerifiedAccess;
use crate::gateway::WriteMethod;
use crate::{
    DashboardAccessSelection, DashboardAccessState, DashboardPublishOutcome, ReadMethod,
    ReadWriteGateway, VersionedDashboardSnapshot, WidgetCapabilityRegistry, WidgetFieldType,
    ZabbixError, is_zabbix_id,
};
use std::sync::atomic::{AtomicBool, Ordering};

mod composition;
pub(in crate::create) mod fixed_clock_append;
mod fixed_global_view;
mod linked_period;
mod mixed_repeated_title;
mod ordinary_linked;
pub(super) mod reference_page;
mod repeated_growth;
mod shared_growth;
mod shared_mixed;

pub const MAX_PORTABLE_APPEND_WIDGETS: usize = 256;
pub(super) const REPEATED_GROWTH_CONTRACT: &str = "expand_portable_graph_and_repeated_items_8_0_0";
const APPEND_GRAPH_AND_ITEM_CONTRACT: &str = "append_portable_graph_and_item_8_0_0";
const APPEND_GRAPH_AND_ITEM_PAGE_CONTRACT: &str = "append_portable_graph_and_item_page_8_0_0";
const APPEND_PATTERN_PAIR_CONTRACT: &str = "append_portable_pattern_graph_and_item_8_0_0";
const APPEND_PATTERN_PAIR_PAGE_CONTRACT: &str = "append_portable_pattern_graph_and_item_page_8_0_0";
const APPEND_DIRECT_LLD_ITEM_CONTRACT: &str = "append_portable_direct_lld_item_8_0_0";
const APPEND_DIRECT_LLD_ITEM_PAGE_CONTRACT: &str = "append_portable_direct_lld_item_page_8_0_0";
const APPEND_PATTERN_CARDS_CONTRACT: &str = "append_portable_pattern_graph_cards_8_0_0";
const APPEND_PATTERN_CARDS_PAGE_CONTRACT: &str = "append_portable_pattern_graph_cards_page_8_0_0";
const APPEND_LINKED_MIXED_PAGE_CONTRACT: &str = "append_linked_portable_graph_and_item_page_8_0_0";
const UPDATE_GRAPH_AND_ITEM_LABELS_CONTRACT: &str = "update_portable_graph_and_item_labels_8_0_0";
const UPDATE_GRAPH_AND_ITEMS_COMPOSITION_LABELS_CONTRACT: &str =
    "update_portable_graph_and_items_composition_labels_8_0_0";
const UPDATE_GRAPH_AND_ITEMS_COMPOSITION_REFERENCES_CONTRACT: &str =
    "update_portable_graph_and_items_composition_references_8_0_0";
const UPDATE_GRAPH_AND_ITEMS_DETAIL_LABELS_CONTRACT: &str =
    "update_portable_graph_and_items_detail_labels_8_0_0";
const UPDATE_GRAPH_AND_ITEMS_DETAIL_REFERENCES_CONTRACT: &str =
    "update_portable_graph_and_items_detail_references_8_0_0";
const UPDATE_GRAPH_AND_ITEM_REFERENCES_CONTRACT: &str =
    "update_portable_graph_and_item_references_8_0_0";
const UPDATE_INDEPENDENT_ROLE_PAIR_CONTRACT: &str = "update_portable_independent_role_pair_8_0_0";
const EXPAND_INDEPENDENT_ROLE_CONTRACT: &str = "expand_portable_independent_role_8_0_0";
const UPDATE_DIRECT_LLD_ITEM_CONTRACT: &str = "update_portable_direct_lld_item_8_0_0";
const UPDATE_PATTERN_PAIR_CONTRACT: &str = "update_portable_pattern_pair_8_0_0";
const UPDATE_PATTERN_CARDS_CONTRACT: &str = "update_portable_pattern_graph_and_cards_8_0_0";
const UPDATE_PATTERN_LLD_CARD_CONTRACT: &str = "update_portable_pattern_graph_and_lld_card_8_0_0";
const PATTERN_EXPRESSION_FIELDS: &[&str] = &["ds.0.items.0"];
const PATTERN_CARD_EXPRESSION_FIELDS: &[&str] = &["ds.0.items.0", "ds.1.items.0"];

pub enum PortableGraphChange {
    AppendPage {
        after_pageid: Option<String>,
    },
    AppendWidget {
        pageid: String,
        x: u32,
        y: u32,
    },
    AppendWidgets {
        pageid: String,
        placements: Vec<(u32, u32)>,
    },
    UpdateCreated {
        pageid: String,
        widgetid: String,
    },
    UpdateGraphLabels {
        pages: Vec<LinkedGraphPage>,
    },
    UpdateGraphComposition {
        pages: Vec<LinkedGraphCompositionPage>,
    },
    ExpandMixedHosts {
        pages: Vec<LinkedGraphCompositionPage>,
    },
    AppendLinkedMixedPage {
        pages: Vec<LinkedGraphCompositionPage>,
    },
    AppendLinkedMixedItem {
        page: LinkedGraphCompositionPage,
    },
    ChangeAccess(DashboardAccessSelection),
}

pub struct LinkedGraphPage {
    pub pageid: String,
    pub widgetids: Vec<String>,
}

pub struct LinkedGraphCompositionPage {
    pub pageid: Option<String>,
    pub widgetids: Vec<Option<String>>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum LinkedWidgetChange {
    Labels,
    PairPresentation,
    PairReferences,
    CompositionReferences,
    LldItemReference,
    PatternExpression,
    PatternCardExpressions,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NewGraphIds {
    pub new_page: bool,
    pub new_widgets: usize,
}

/// Positions used to compare content while the server allocates IDs for additions.
/// Reconciliation accepts this value only for independently proven 8.0.0 records.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PortableUpdateReadback {
    Exact,
    AppendedBlueprint,
    AppendedBlueprintAt {
        page: usize,
        widget: usize,
    },
    UpdatedGraph,
    UpdatedFixedGlobalViewGraph,
    AppendedFixedGlobalViewClockPage,
    UpdatedOrdinaryLinkedGraph,
    UpdatedGraphAndItemReferences,
    UpdatedGraphAndItemGeometry,
    UpdatedLldItem,
    UpdatedPatternItemName,
    UpdatedPatternExpression,
    UpdatedGraphAndItemsCompositionReferences,
    UpdatedLinkedPeriod,
    UpdatedIndependentRolePairs {
        page: usize,
    },
    ExpandedIndependentRole {
        page: usize,
    },
    AddedPage {
        page: usize,
    },
    InsertedPage {
        page: usize,
        page_count: usize,
    },
    AddedWidget {
        page: usize,
        widget: usize,
    },
    AddedDirectItem {
        page: usize,
        widget: usize,
    },
    AddedPageWidgets {
        page: usize,
        page_count: usize,
        widgets: usize,
    },
    AddedWidgets {
        page: usize,
        first_widget: usize,
        widgets: usize,
    },
    AddedGraphAndItem {
        page: usize,
        first_widget: usize,
    },
    AddedGraphAndItemPage {
        page: usize,
        page_count: usize,
    },
    AddedReferencePage {
        page: usize,
        page_count: usize,
    },
    AddedPatternCards {
        page: usize,
        first_widget: usize,
    },
    AddedPatternCardsPage {
        page: usize,
        page_count: usize,
    },
    LinkedComposition {
        pages: Vec<NewGraphIds>,
    },
    ExpandedMixedHosts,
    ExpandedRepeatedRole,
    ExpandedSharedGraphs,
    ExpandedSharedMixed {
        additions: Vec<Vec<[u32; 4]>>,
    },
    AppendedLinkedMixedPage {
        page_count: usize,
    },
    AppendedLinkedMixedItem {
        widget_count: usize,
    },
}

impl PortableUpdateReadback {
    /// Full mixed Graph and repeated-card observation, including IDs and access.
    /// Only the proven unordered widget and field arrays are canonicalized.
    pub fn mixed_title_fingerprint(snapshot: &VersionedDashboardSnapshot) -> Option<String> {
        mixed_repeated_title::observation_fingerprint(snapshot)
    }

    pub fn repeated_growth_baseline_fingerprint(
        snapshot: &VersionedDashboardSnapshot,
    ) -> Option<String> {
        repeated_growth::baseline_fingerprint(snapshot)
    }

    pub const fn is_blueprint(&self) -> bool {
        matches!(
            self,
            Self::AppendedBlueprint | Self::AppendedBlueprintAt { .. }
        )
    }

    /// Checks a full read-back against the recorded plan fingerprint.
    ///
    /// Zabbix 8.0.0 does not order the widgets returned by `dashboard.get`.
    /// For a linked Graph and Item value pair, an exact match in either order
    /// still checks both IDs and their complete content, layout and access.
    pub fn matches_fingerprint(
        &self,
        snapshot: &VersionedDashboardSnapshot,
        expected: &str,
    ) -> bool {
        let Some(actual) = self.fingerprint(snapshot) else {
            return false;
        };
        if actual == expected {
            return true;
        }
        if *self == Self::Exact {
            return mixed_repeated_title::observation_fingerprint(snapshot).as_deref()
                == Some(expected);
        }
        if !matches!(
            self,
            Self::UpdatedGraphAndItemReferences | Self::UpdatedGraphAndItemGeometry
        ) {
            return false;
        }
        let mut reordered = snapshot.raw_api_document().clone();
        let Some(widgets) = reordered["pages"][0]["widgets"].as_array_mut() else {
            return false;
        };
        if widgets.len() != 2 {
            return false;
        }
        widgets.swap(0, 1);
        VersionedDashboardSnapshot::from_adapter_raw(
            snapshot.connection_id().to_owned(),
            snapshot.server_version().clone(),
            reordered,
        )
        .ok()
        .and_then(|reordered| self.fingerprint(&reordered))
        .as_deref()
            == Some(expected)
    }

    pub fn fingerprint(&self, snapshot: &VersionedDashboardSnapshot) -> Option<String> {
        if !graph_8_0::exact_version(snapshot.server_version()) {
            return None;
        }
        if *self == Self::Exact {
            return Some(snapshot.fingerprint().to_owned());
        }
        if *self == Self::UpdatedLinkedPeriod {
            return super::linked_period_observation(snapshot, None);
        }
        if *self == Self::UpdatedOrdinaryLinkedGraph {
            return ordinary_linked::fingerprint(snapshot);
        }
        if *self == Self::UpdatedFixedGlobalViewGraph {
            return fixed_global_view::fingerprint(snapshot);
        }
        if *self == Self::AppendedFixedGlobalViewClockPage {
            return fixed_clock_append::fingerprint(snapshot);
        }
        if *self == Self::ExpandedRepeatedRole {
            return repeated_growth::observation_fingerprint(snapshot);
        }
        if *self == Self::ExpandedSharedGraphs {
            return shared_growth::fingerprint(snapshot);
        }
        if let Self::ExpandedSharedMixed { additions } = self {
            return shared_mixed::fingerprint(snapshot, additions);
        }
        let raw = snapshot.raw_api_document();
        if matches!(
            self,
            Self::UpdatedLldItem | Self::UpdatedGraphAndItemGeometry
        ) {
            return (graph_8_0::graph_and_item_readback(raw) == Some(true))
                .then(|| snapshot.fingerprint().to_owned());
        }
        if *self == Self::UpdatedPatternItemName {
            return (graph_8_0::pattern_graph_and_item_readback(raw) == Some(true))
                .then(|| snapshot.fingerprint().to_owned());
        }
        if *self == Self::UpdatedPatternExpression {
            graph_8_0::pattern_graph_and_item_readback(raw)
                .or_else(|| graph_8_0::pattern_graph_and_cards_readback(raw))
                .filter(|valid| *valid)?;
            let mut projection = raw.clone();
            let graph = projection["pages"][0]["widgets"]
                .as_array_mut()?
                .iter_mut()
                .find(|widget| widget["type"] == "svggraph")?;
            graph["fields"]
                .as_array_mut()?
                .sort_by_cached_key(Value::to_string);
            return snapshot_fingerprint(snapshot, projection);
        }
        if let Self::UpdatedIndependentRolePairs { page } = *self {
            graph_8_0::independent_role_pairs_readback(raw).filter(|valid| *valid)?;
            let mut projection = raw.clone();
            projection["pages"].as_array_mut()?.get_mut(page)?["widgets"][0]["fields"]
                .as_array_mut()?
                .sort_by_cached_key(Value::to_string);
            return snapshot_fingerprint(snapshot, projection);
        }
        if let Self::ExpandedIndependentRole { page } = *self {
            graph_8_0::independent_role_expansion_readback(raw).filter(|valid| *valid)?;
            let mut projection = raw.clone();
            let widgets =
                projection["pages"].as_array_mut()?.get_mut(page)?["widgets"].as_array_mut()?;
            let graph = widgets
                .iter_mut()
                .find(|widget| widget["type"] == "svggraph")?;
            if graph["fields"].as_array()?.len() != 7 {
                return None;
            }
            graph["fields"]
                .as_array_mut()?
                .sort_by_cached_key(Value::to_string);
            return snapshot_fingerprint(snapshot, projection);
        }
        if let Self::AppendedLinkedMixedItem { widget_count } = *self {
            graph_8_0::linked_item_page_readback(raw)?;
            let mut projection = raw.clone();
            let widgets = projection["pages"][0]["widgets"].as_array_mut()?;
            if !(3..=4).contains(&widget_count) || widgets.len() != widget_count {
                return None;
            }
            let added = widgets.last_mut()?;
            if added["type"] != "item" {
                return None;
            }
            added.as_object_mut()?.remove("widgetid")?;
            return snapshot_fingerprint(snapshot, projection);
        }
        if *self == Self::ExpandedMixedHosts {
            graph_8_0::expanded_mixed_readback(raw).filter(|valid| *valid)?;
            let mut projection = raw.clone();
            projection["pages"][0]["widgets"][3]
                .as_object_mut()?
                .remove("widgetid")?;
            for page in projection["pages"].as_array_mut()? {
                for widget in page["widgets"].as_array_mut()? {
                    widget["fields"]
                        .as_array_mut()?
                        .sort_by_cached_key(Value::to_string);
                }
            }
            return snapshot_fingerprint(snapshot, projection);
        }
        let reference_shape = match self {
            Self::UpdatedGraphAndItemReferences => {
                Some(graph_8_0::graph_and_item_readback(raw) == Some(true))
            }
            Self::UpdatedGraphAndItemsCompositionReferences => {
                Some(graph_8_0::graph_and_items_composition_readback(raw) == Some(true))
            }
            _ => None,
        };
        if let Some(supported) = reference_shape {
            if !supported {
                return None;
            }
            let mut projection = raw.clone();
            for page in projection["pages"].as_array_mut()? {
                for widget in page["widgets"].as_array_mut()? {
                    widget["fields"]
                        .as_array_mut()?
                        .sort_by_cached_key(Value::to_string);
                }
            }
            return snapshot_fingerprint(snapshot, projection);
        }
        if self.is_blueprint() {
            let mut projection = raw.clone();
            let pages = projection["pages"].as_array_mut()?;
            let (page, widget) = match self {
                Self::AppendedBlueprint if pages.len() == 1 => (0, 1),
                Self::AppendedBlueprintAt { page, widget } => (*page, *widget),
                _ => return None,
            };
            let mut ids = BTreeSet::new();
            for page in &*pages {
                for widget in page["widgets"].as_array()? {
                    if !widget["widgetid"].as_str().is_some_and(|id| {
                        is_zabbix_id(id) && !id.starts_with('0') && ids.insert(id)
                    }) {
                        return None;
                    }
                }
            }
            let widgets = pages.get_mut(page)?["widgets"].as_array_mut()?;
            if widgets.len() != widget.checked_add(1)? {
                return None;
            }
            let added = widgets.get_mut(widget)?;
            added.as_object_mut()?.remove("widgetid")?;
            added["fields"]
                .as_array_mut()?
                .sort_by_cached_key(Value::to_string);
            return snapshot_fingerprint(snapshot, projection);
        }
        match *self {
            Self::AddedGraphAndItem { page, first_widget } => {
                mixed_append_readback(raw, page, first_widget, 2)?;
            }
            Self::AddedDirectItem { page, widget } => {
                mixed_append_readback(raw, page, widget, 1)?;
            }
            Self::AddedPatternCards { page, first_widget } => {
                mixed_append_readback(raw, page, first_widget, 4)?;
            }
            Self::AddedGraphAndItemPage { page, page_count } => {
                let pages = raw["pages"].as_array()?;
                if pages.len() != page_count || page == 0 {
                    return None;
                }
                if !append_pair_readback(&isolated_page(raw, pages.get(page)?)) {
                    return None;
                }
                mixed_append_target(raw, raw["userid"].as_str()?)?;
            }
            Self::AddedPatternCardsPage { page, page_count } => {
                let pages = raw["pages"].as_array()?;
                if pages.len() != page_count {
                    return None;
                }
                let candidate = pages.get(page)?;
                if graph_8_0::pattern_graph_and_cards_readback(&isolated_page(raw, candidate))
                    != Some(true)
                {
                    return None;
                }
                mixed_append_target(raw, raw["userid"].as_str()?)?;
            }
            Self::AddedReferencePage { page, page_count } => {
                let pages = raw["pages"].as_array()?;
                if pages.len() != page_count || page == 0 {
                    return None;
                }
                reference_page::pair(pages.get(page)?)?;
                reference_page::target_references(raw, raw["userid"].as_str()?)?;
            }
            Self::AppendedLinkedMixedPage { page_count } => {
                if !(2..=3).contains(&page_count) || raw["pages"].as_array()?.len() != page_count {
                    return None;
                }
                graph_8_0::linked_mixed_pages_readback(raw)?;
            }
            _ => supported_target(raw, raw["userid"].as_str()?)?,
        }
        let mut raw = raw.clone();
        let pages = raw["pages"].as_array_mut()?;
        if let Self::LinkedComposition { pages: links } = self {
            composition::normalize_ids(pages, links)?;
            return snapshot_fingerprint(snapshot, raw);
        }
        let added = *self != Self::UpdatedGraph;
        let (page, first_widget, count) = match *self {
            Self::Exact
            | Self::UpdatedFixedGlobalViewGraph
            | Self::AppendedFixedGlobalViewClockPage
            | Self::UpdatedOrdinaryLinkedGraph
            | Self::UpdatedGraphAndItemReferences
            | Self::UpdatedGraphAndItemGeometry
            | Self::UpdatedLldItem
            | Self::UpdatedPatternItemName
            | Self::UpdatedPatternExpression
            | Self::UpdatedGraphAndItemsCompositionReferences
            | Self::UpdatedIndependentRolePairs { .. }
            | Self::ExpandedIndependentRole { .. }
            | Self::ExpandedMixedHosts
            | Self::ExpandedRepeatedRole
            | Self::ExpandedSharedGraphs
            | Self::ExpandedSharedMixed { .. }
            | Self::AppendedLinkedMixedItem { .. }
            | Self::AppendedBlueprint
            | Self::AppendedBlueprintAt { .. } => {
                return None;
            }
            Self::UpdatedGraph => {
                let [page] = pages.as_mut_slice() else {
                    return None;
                };
                (page, 0, 1)
            }
            Self::AddedPage { page }
            | Self::InsertedPage { page, .. }
            | Self::AddedPageWidgets { page, .. }
            | Self::AddedGraphAndItemPage { page, .. }
            | Self::AddedReferencePage { page, .. }
            | Self::AddedPatternCardsPage { page, .. } => {
                let (page_count, widgets) = match *self {
                    Self::AddedPageWidgets {
                        page_count,
                        widgets,
                        ..
                    } => (page_count, widgets),
                    Self::AddedGraphAndItemPage { page_count, .. }
                    | Self::AddedReferencePage { page_count, .. } => (page_count, 2),
                    Self::AddedPatternCardsPage { page_count, .. } => (page_count, 4),
                    Self::InsertedPage { page_count, .. } => (page_count, 1),
                    _ => (page.checked_add(1)?, 1),
                };
                if pages.len() != page_count {
                    return None;
                }
                let page = pages.get_mut(page)?;
                page.as_object_mut()?
                    .remove("dashboard_pageid")
                    .filter(|id| id.as_str().is_some_and(is_zabbix_id))?;
                (page, 0, widgets)
            }
            Self::AddedWidget { page, widget } | Self::AddedDirectItem { page, widget } => {
                (pages.get_mut(page)?, widget, 1)
            }
            Self::AddedWidgets {
                page,
                first_widget,
                widgets,
            } => (pages.get_mut(page)?, first_widget, widgets),
            Self::AddedGraphAndItem { page, first_widget } => {
                (pages.get_mut(page)?, first_widget, 2)
            }
            Self::AddedPatternCards { page, first_widget } => {
                (pages.get_mut(page)?, first_widget, 4)
            }
            Self::AppendedLinkedMixedPage { .. } => {
                let page = pages.last_mut()?;
                page.as_object_mut()?.remove("dashboard_pageid")?;
                (page, 0, 2)
            }
            Self::LinkedComposition { .. } | Self::UpdatedLinkedPeriod => return None,
        };
        let widgets = page["widgets"].as_array_mut()?;
        if widgets.len() != first_widget.checked_add(count)? {
            return None;
        }
        for widget in &mut widgets[first_widget..] {
            if added {
                widget
                    .as_object_mut()?
                    .remove("widgetid")
                    .filter(|id| id.as_str().is_some_and(is_zabbix_id))?;
            }
            // The Graph codec independently verified this field-order normalization.
            widget["fields"]
                .as_array_mut()?
                .sort_by_cached_key(Value::to_string);
        }
        snapshot_fingerprint(snapshot, raw)
    }
}

fn snapshot_fingerprint(snapshot: &VersionedDashboardSnapshot, raw: Value) -> Option<String> {
    VersionedDashboardSnapshot::from_adapter_raw(
        snapshot.connection_id().to_owned(),
        snapshot.server_version().clone(),
        raw,
    )
    .ok()
    .map(|snapshot| snapshot.fingerprint().to_owned())
}

/// Non-deserializable, exact-version authority for one update, with one send reservation.
pub struct VerifiedPortableUpdate {
    target: VersionedDashboardSnapshot,
    graphs: Vec<VerifiedDashboardCreate>,
    params: Value,
    expected: String,
    readback: PortableUpdateReadback,
    differences: Vec<PortableUpdateDifference>,
    repeats_append: bool,
    access: Option<ScopedAccessUpdate>,
    previous_mixed_sources: Option<graph_8_0::GraphEvidence>,
    fixed_clock_append: Option<fixed_clock_append::ScopedAppend>,
}

struct ScopedAccessUpdate {
    before: DashboardAccessState,
    verified: VerifiedAccess,
    authority: String,
    attempted: AtomicBool,
}

pub enum PortableUpdateDifference {
    UnchangedWidget {
        page: String,
        name: String,
        x: u32,
        y: u32,
    },
    AddPage {
        name: String,
        number: usize,
    },
    AddWidget {
        page: String,
        name: String,
        x: u32,
        y: u32,
    },
    RemovePage {
        name: String,
        number: usize,
    },
    RemoveWidget {
        page: String,
        name: String,
        x: u32,
        y: u32,
    },
    MovePage {
        name: String,
        from: usize,
        to: usize,
    },
    Geometry {
        page: String,
        widget: String,
        before: [u32; 4],
        after: [u32; 4],
    },
    Name {
        object: &'static str,
        before: String,
        after: String,
    },
    Field {
        page: String,
        widget: String,
        name: String,
        before: Option<String>,
        after: String,
    },
}

impl VerifiedPortableUpdate {
    pub fn access_change(&self) -> Option<(&DashboardAccessState, &DashboardAccessState)> {
        self.access
            .as_ref()
            .map(|change| (&change.before, &change.verified.state))
    }

    pub fn target(&self) -> &VersionedDashboardSnapshot {
        &self.target
    }

    pub fn expected_fingerprint(&self) -> &str {
        &self.expected
    }

    pub const fn readback(&self) -> &PortableUpdateReadback {
        &self.readback
    }

    pub fn differences(&self) -> &[PortableUpdateDifference] {
        &self.differences
    }

    /// Host ID, visible host name and item key already verified for a scoped
    /// ClickHouse row. The UI can describe the change without another item read.
    pub fn fixed_clickhouse_preview_item(&self, itemid: &str) -> Option<(&str, &str, &str)> {
        self.graphs.iter().find_map(|graph| {
            graph
                .scoped_portable_fixed
                .as_ref()?
                .clickhouse_update_item(itemid)
        })
    }

    pub const fn repeats_append(&self) -> bool {
        self.repeats_append
    }
}

fn repeats_append(
    before: &Value,
    after: &Value,
    readback: &PortableUpdateReadback,
) -> Option<bool> {
    if let PortableUpdateReadback::AddedReferencePage { page, .. } = *readback {
        let candidate = reference_page::comparable(after["pages"].as_array()?.get(page)?)?;
        return Some(
            before["pages"]
                .as_array()?
                .iter()
                .any(|previous| reference_page::comparable(previous).as_ref() == Some(&candidate)),
        );
    }
    let page = match *readback {
        PortableUpdateReadback::AddedPage { page }
        | PortableUpdateReadback::InsertedPage { page, .. }
        | PortableUpdateReadback::AddedPageWidgets { page, .. }
        | PortableUpdateReadback::AddedGraphAndItemPage { page, .. }
        | PortableUpdateReadback::AddedPatternCardsPage { page, .. } => page,
        PortableUpdateReadback::AppendedLinkedMixedPage { page_count } => {
            page_count.checked_sub(1)?
        }
        PortableUpdateReadback::AppendedLinkedMixedItem { .. } => {
            let retained = before["pages"][0]["widgets"].as_array()?;
            let added = after["pages"][0]["widgets"].as_array()?.last()?;
            return Some(retained.iter().any(|widget| {
                ["type", "name", "width", "height", "view_mode", "fields"]
                    .iter()
                    .all(|key| widget[*key] == added[*key])
            }));
        }
        _ => return Some(false),
    };
    let candidate = super::canonical_page(after["pages"].as_array()?.get(page)?)?;
    for previous in before["pages"].as_array()? {
        if previous["name"] == candidate["name"] && super::canonical_page(previous)? == candidate {
            return Some(true);
        }
    }
    Some(false)
}

fn supported_target(raw: &Value, account: &str) -> Option<()> {
    if DashboardAccessState::read(raw)?.owner != account {
        return None;
    }
    let pages = raw["pages"].as_array()?;
    if !(1..=50).contains(&pages.len()) {
        return None;
    }
    let mut pages_seen = BTreeSet::new();
    let mut widgets_seen = BTreeSet::new();
    let registry = WidgetCapabilityRegistry::v8_0();
    let graph = registry.find("svggraph")?;
    for page in pages {
        let pageid = page["dashboard_pageid"]
            .as_str()
            .filter(|id| is_zabbix_id(id))?;
        if !pages_seen.insert(pageid) {
            return None;
        }
        let widgets = page["widgets"].as_array()?;
        if widgets.len() > MAX_PORTABLE_APPEND_WIDGETS {
            return None;
        }
        for widget in widgets {
            let widgetid = widget["widgetid"].as_str().filter(|id| is_zabbix_id(id))?;
            if !widgets_seen.insert(widgetid) {
                return None;
            }
            let fields = widget["fields"].as_array()?;
            match widget["type"].as_str() {
                Some("clock") if fields.is_empty() => {}
                Some("svggraph") => {
                    let mut names = BTreeSet::new();
                    for field in fields {
                        let name = field["name"].as_str()?;
                        let kind = WidgetFieldType::try_from(
                            text(field.get("type"))?.parse::<u16>().ok()?,
                        )
                        .ok()?;
                        if !names.insert(name)
                            || name == "reference"
                            || name.ends_with("._reference")
                            || !graph.knows_field(name, kind)
                            || !field["value"].is_string()
                        {
                            return None;
                        }
                    }
                }
                _ => return None,
            }
        }
    }
    Some(())
}

fn is_private_owner(raw: &Value, account: &str) -> bool {
    DashboardAccessState::read(raw).is_some_and(|access| {
        access.owner == account
            && access.private
            && access.users.is_empty()
            && access.groups.is_empty()
    })
}

fn mixed_append_target(raw: &Value, account: &str) -> Option<()> {
    let pages = raw["pages"].as_array()?;
    if !(1..=50).contains(&pages.len())
        || !is_private_owner(raw, account)
        || graph_8_0::dashboard_rotation(raw)
            != Some(zdashstitch_core::formats::DashboardRotation::LEGACY_DEFAULT)
    {
        return None;
    }
    graph_8_0::unique_composition_ids(raw)?;
    for page in pages {
        if page["display_period"] != "0" {
            return None;
        }
        let widgets = page["widgets"].as_array()?;
        if widgets.len() <= MAX_PORTABLE_APPEND_WIDGETS
            && widgets.iter().all(|widget| {
                widget["type"] == "clock" && widget["fields"].as_array().is_some_and(Vec::is_empty)
            })
        {
            continue;
        }
        let isolated = isolated_page(raw, page);
        if !append_pair_readback(&isolated)
            && graph_8_0::pattern_graph_and_cards_readback(&isolated) != Some(true)
        {
            return None;
        }
    }
    Some(())
}

fn isolated_page(document: &Value, page: &Value) -> Value {
    let mut isolated = document.clone();
    isolated["pages"] = json!([page]);
    isolated
}

fn append_pair_readback(document: &Value) -> bool {
    graph_8_0::graph_and_item_readback(document) == Some(true)
        || graph_8_0::pattern_graph_and_item_readback(document) == Some(true)
}

fn mixed_append_readback(
    raw: &Value,
    page: usize,
    first_widget: usize,
    count: usize,
) -> Option<()> {
    let mut before = raw.clone();
    let page = before["pages"].as_array_mut()?.get_mut(page)?;
    let widgets = page["widgets"].as_array_mut()?;
    if widgets.len() != first_widget.checked_add(count)? {
        return None;
    }
    let added = widgets.split_off(first_widget);
    let mut mixed = isolated_page(raw, page);
    mixed["pages"][0]["widgets"] = json!(added);
    let supported = match count {
        1 => graph_8_0::direct_item_append_readback(&mixed).is_some(),
        2 => append_pair_readback(&mixed),
        4 => graph_8_0::pattern_graph_and_cards_readback(&mixed) == Some(true),
        _ => false,
    };
    if !supported {
        return None;
    }
    mixed_append_target(&before, raw["userid"].as_str()?)?;
    graph_8_0::unique_composition_ids(raw)
}

#[cfg(test)]
#[test]
fn append_targets_require_recognized_fields_without_widget_links() {
    let mut target = json!({
        "userid":"1", "private":"1", "users":[], "userGroups":[],
        "pages":[{"dashboard_pageid":"2","widgets":[
            {"widgetid":"3","type":"clock","fields":[]},
            {"widgetid":"4","type":"svggraph","fields":[
                {"type":"1","name":"ds.0.color.0","value":"ABCDEF"}
            ]}
        ]}]
    });
    assert_eq!(supported_target(&target, "1"), Some(()));
    for name in ["reference", "time_period._reference", "vendor.unknown"] {
        target["pages"][0]["widgets"][1]["fields"][0]["name"] = json!(name);
        assert_eq!(supported_target(&target, "1"), None);
    }
}

#[cfg(test)]
fn mixed_test_document() -> Value {
    json!({
        "dashboardid":"1","name":"Mixed","userid":"2","private":"1","users":[],"userGroups":[],
        "display_period":"30","auto_start":"1",
        "pages":[{"dashboard_pageid":"3","name":"Sources","display_period":"0","widgets":[
            {"widgetid":"4","type":"svggraph","name":"Graph","x":"0","y":"0","width":"18","height":"4",
             "view_mode":"0","fields":[
                {"type":"0","name":"ds.0.dataset_type","value":"0"},
                {"type":"4","name":"ds.0.itemids.0","value":"100"},
                {"type":"1","name":"ds.0.color.0","value":"FF0000"},
                {"type":"4","name":"ds.0.itemids.1","value":"101"},
                {"type":"1","name":"ds.0.color.1","value":"0040FF"}
             ]},
            {"widgetid":"5","type":"item","name":"Item","x":"18","y":"0","width":"12","height":"4",
             "view_mode":"0","fields":[{"type":"4","name":"itemid.0","value":"102"}]}
        ]}]
    })
}

#[cfg(test)]
fn mixed_test_snapshot(raw: Value) -> VersionedDashboardSnapshot {
    VersionedDashboardSnapshot::from_adapter_raw(
        "fixture".into(),
        "8.0.0"
            .parse()
            .unwrap_or_else(|_| panic!("fixture version")),
        raw,
    )
    .unwrap_or_else(|_| panic!("fixture snapshot"))
}

#[cfg(test)]
#[test]
fn mixed_reference_readback_normalizes_fields_and_compares_the_rest_of_the_snapshot() {
    let document = mixed_test_document();
    let snapshot = mixed_test_snapshot;
    let readback = PortableUpdateReadback::UpdatedGraphAndItemReferences;
    let expected = readback.fingerprint(&snapshot(document.clone()));
    assert!(expected.is_some());
    let mut observed = document;
    observed["pages"][0]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("Graph fields"))
        .swap(3, 4);
    assert_eq!(readback.fingerprint(&snapshot(observed.clone())), expected);
    for (pointer, replacement) in [
        ("/pages/0/widgets/0/widgetid", json!("7")),
        ("/pages/0/widgets/0/fields/4/value", json!("110")),
        ("/pages/0/widgets/1/fields/0/value", json!("111")),
        ("/pages/0/widgets/1/y", json!("4")),
        ("/pages/0/name", json!("Changed page")),
        ("/users", json!([{"userid":"8","permission":"2"}])),
    ] {
        let mut changed = observed.clone();
        *changed
            .pointer_mut(pointer)
            .unwrap_or_else(|| panic!("fixture pointer")) = replacement;
        assert_ne!(readback.fingerprint(&snapshot(changed)), expected);
    }
    observed["pages"][0]["widgets"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("widgets"))
        .swap(0, 1);
    assert_ne!(readback.fingerprint(&snapshot(observed)), expected);
}

#[cfg(test)]
#[test]
fn linked_pair_readback_checks_exact_content_in_either_widget_order() {
    let snapshot = mixed_test_snapshot;
    let document = mixed_test_document();
    let mut reordered = document.clone();
    reordered["pages"][0]["widgets"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fixture widgets"))
        .swap(0, 1);
    for readback in [
        PortableUpdateReadback::UpdatedGraphAndItemGeometry,
        PortableUpdateReadback::UpdatedGraphAndItemReferences,
    ] {
        let first = snapshot(document.clone());
        let second = snapshot(reordered.clone());
        let first_hash = readback
            .fingerprint(&first)
            .unwrap_or_else(|| panic!("fingerprint"));
        let second_hash = readback
            .fingerprint(&second)
            .unwrap_or_else(|| panic!("fingerprint"));
        assert_ne!(first_hash, second_hash);
        assert!(readback.matches_fingerprint(&first, &second_hash));
        assert!(readback.matches_fingerprint(&second, &first_hash));
        for (pointer, value) in [
            ("/pages/0/widgets/0/widgetid", json!("7")),
            ("/pages/0/widgets/0/widgetid", json!("4")),
            ("/pages/0/widgets/0/widgetid", json!("0")),
            ("/pages/0/widgets/0/y", json!("42")),
            ("/pages/0/widgets/0/fields/0/value", json!("111")),
            ("/pages/0/widgets/1/name", json!("Another graph")),
            ("/pages/0/dashboard_pageid", json!("11")),
            ("/users", json!([{"userid":"8","permission":"2"}])),
        ] {
            let mut changed = reordered.clone();
            *changed
                .pointer_mut(pointer)
                .unwrap_or_else(|| panic!("fixture pointer")) = value;
            assert!(!readback.matches_fingerprint(&snapshot(changed), &first_hash));
        }
        assert!(!PortableUpdateReadback::Exact.matches_fingerprint(&second, first.fingerprint()));
    }
}

#[cfg(test)]
#[test]
fn mixed_page_readback_requires_unique_ids_and_preserves_existing_content() {
    let mut document = mixed_test_document();
    let added = document["pages"][0].clone();
    let mut previous = added.clone();
    previous["dashboard_pageid"] = json!("8");
    previous["widgets"][0]["widgetid"] = json!("40");
    previous["widgets"][1]["widgetid"] = json!("50");
    let existing = json!({"dashboard_pageid":"6","name":"Existing","display_period":"0","widgets":[
        {"widgetid":"7","type":"clock","name":"Clock","x":"0","y":"0","width":"12","height":"4",
         "view_mode":"0","fields":[]}
    ]});
    document["pages"] = json!([existing, added, previous]);
    let readback = PortableUpdateReadback::AddedGraphAndItemPage {
        page: 1,
        page_count: 3,
    };
    let fingerprint = |raw| readback.fingerprint(&mixed_test_snapshot(raw));
    let expected = fingerprint(document.clone());
    assert!(expected.is_some());
    let mut before = document.clone();
    before["pages"] = json!([existing, previous]);
    assert_eq!(repeats_append(&before, &document, &readback), Some(true));
    assert_eq!(fingerprint(before.clone()), None);
    before["pages"] = json!([existing]);
    assert_eq!(repeats_append(&before, &document, &readback), Some(false));

    let mut observed = document;
    observed["pages"][1]["dashboard_pageid"] = json!("30");
    observed["pages"][1]["widgets"][0]["widgetid"] = json!("41");
    observed["pages"][1]["widgets"][1]["widgetid"] = json!("51");
    observed["pages"][1]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("Graph fields"))
        .reverse();
    assert_eq!(fingerprint(observed.clone()), expected);
    for (pointer, replacement) in [
        ("/pages/1/dashboard_pageid", json!("6")),
        ("/pages/1/dashboard_pageid", json!("0")),
        ("/pages/1/widgets/0/widgetid", json!("7")),
        ("/pages/1/widgets/1/widgetid", json!("41")),
        ("/pages/1/widgets/1/widgetid", Value::Null),
        ("/pages/1/widgets/1/x", json!("0")),
        ("/userGroups", json!([{"usrgrpid":"9","permission":"2"}])),
    ] {
        let mut changed = observed.clone();
        *changed
            .pointer_mut(pointer)
            .unwrap_or_else(|| panic!("fixture pointer")) = replacement;
        assert_eq!(fingerprint(changed), None);
    }
    let mut changed_source = observed.clone();
    changed_source["pages"][2]["widgets"][1]["fields"][0]["value"] = json!("110");
    assert_ne!(fingerprint(changed_source), expected);
    for (pointer, replacement) in [
        ("/userid", json!("9")),
        ("/pages/0/widgets/0/name", json!("Other Clock")),
        ("/pages/0/widgets/0/widgetid", json!("70")),
        ("/pages/2/dashboard_pageid", json!("80")),
    ] {
        let mut changed = observed.clone();
        *changed
            .pointer_mut(pointer)
            .unwrap_or_else(|| panic!("fixture pointer")) = replacement;
        assert_ne!(fingerprint(changed), expected);
    }
}

#[cfg(test)]
#[test]
fn pattern_companion_name_readback_keeps_the_graph_mask_and_access_exact() {
    let mut original = mixed_test_document();
    original["pages"][0]["widgets"][0]["fields"] = json!([
        {"type":"0","name":"ds.0.dataset_type","value":"1"},
        {"type":"1","name":"ds.0.hosts.0","value":"Host A"},
        {"type":"1","name":"ds.0.hosts.1","value":"Host B"},
        {"type":"1","name":"ds.0.items.0","value":"Metric *"},
        {"type":"1","name":"ds.0.color","value":"3366AA"},
    ]);
    let fingerprint =
        |raw| PortableUpdateReadback::UpdatedPatternItemName.fingerprint(&mixed_test_snapshot(raw));
    let expression_fingerprint = |raw| {
        PortableUpdateReadback::UpdatedPatternExpression.fingerprint(&mixed_test_snapshot(raw))
    };
    let expected = fingerprint(original.clone());
    let expected_expression = expression_fingerprint(original.clone());
    assert!(expected.is_some());
    assert!(expected_expression.is_some());
    for (path, value) in [
        ("/pages/0/widgets/0/fields/3/value", json!("Other *")),
        ("/pages/0/widgets/0/fields/1/value", json!("Host C")),
        ("/pages/0/widgets/1/fields/0/value", json!("110")),
        ("/pages/0/widgets/1/widgetid", json!("12")),
        ("/users", json!([{"userid":"8","permission":"2"}])),
    ] {
        let mut changed = original.clone();
        *changed
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("fixture path")) = value;
        assert_ne!(fingerprint(changed.clone()), expected);
        assert_ne!(expression_fingerprint(changed), expected_expression);
    }
    original["pages"][0]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("Graph fields"))
        .reverse();
    assert_eq!(expression_fingerprint(original), expected_expression);
}

#[cfg(test)]
#[test]
fn direct_lld_item_readback_keeps_the_complete_graph_and_access() {
    let original = mixed_test_document();
    let fingerprint =
        |raw| PortableUpdateReadback::UpdatedLldItem.fingerprint(&mixed_test_snapshot(raw));
    let expected = fingerprint(original.clone());
    assert!(expected.is_some());
    for (path, value) in [
        ("/pages/0/widgets/1/fields/0/value", json!("110")),
        ("/pages/0/widgets/1/widgetid", json!("12")),
        ("/pages/0/widgets/0/fields/1/value", json!("111")),
        ("/pages/0/dashboard_pageid", json!("14")),
        ("/userGroups", json!([{"usrgrpid":"9","permission":"2"}])),
    ] {
        let mut changed = original.clone();
        *changed
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("fixture path")) = value;
        assert_ne!(fingerprint(changed), expected);
    }
    let mut reordered = original;
    reordered["pages"][0]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("Graph fields"))
        .reverse();
    assert_ne!(fingerprint(reordered), expected);
}

#[cfg(test)]
#[test]
fn independent_role_readback_normalizes_only_the_changed_graph_fields() {
    let mut previous = mixed_test_document();
    previous["pages"][0]["widgets"][1]["fields"][0]["value"] = json!("100");
    let mut second = previous["pages"][0].clone();
    second["dashboard_pageid"] = json!("6");
    second["name"] = json!("Other role");
    second["widgets"][0]["widgetid"] = json!("7");
    second["widgets"][0]["fields"][1]["value"] = json!("110");
    second["widgets"][0]["fields"][3]["value"] = json!("111");
    second["widgets"][1]["widgetid"] = json!("8");
    second["widgets"][1]["fields"][0]["value"] = json!("110");
    previous["pages"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("pages"))
        .push(second);
    let readback = PortableUpdateReadback::UpdatedIndependentRolePairs { page: 0 };
    let fingerprint = |raw| readback.fingerprint(&mixed_test_snapshot(raw));
    let expected = fingerprint(previous.clone());
    assert!(expected.is_some());
    let change_field_order = |page: &mut Value| {
        page["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .reverse();
    };
    change_field_order(&mut previous["pages"][0]);
    assert_eq!(fingerprint(previous.clone()), expected);
    for (path, value) in [
        ("/pages/1/name", json!("Changed neighbor")),
        ("/pages/1/dashboard_pageid", json!("16")),
        ("/pages/1/widgets/0/widgetid", json!("17")),
        ("/pages/0/widgets/1/fields/0/value", json!("110")),
        ("/users", json!([{"userid":"8","permission":"2"}])),
        ("/userGroups", json!([{"usrgrpid":"9","permission":"3"}])),
        ("/private", json!("0")),
    ] {
        let mut changed = previous.clone();
        *changed
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("fixture path")) = value;
        assert_ne!(fingerprint(changed), expected);
    }
    let mut changed = previous.clone();
    changed["pages"][0]["widgets"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("widgets"))
        .reverse();
    assert_eq!(fingerprint(changed), None);
    let mut changed = previous.clone();
    changed["pages"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("pages"))
        .reverse();
    assert_ne!(fingerprint(changed), expected);
    change_field_order(&mut previous["pages"][1]);
    assert_ne!(fingerprint(previous), expected);
}

#[cfg(test)]
#[test]
fn independent_expansion_readback_keeps_other_page_access_and_ids_exact() {
    let mut document = mixed_test_document();
    document["pages"][0]["widgets"][1]["fields"][0]["value"] = json!("100");
    let mut second = document["pages"][0].clone();
    second["dashboard_pageid"] = json!("6");
    second["widgets"][0]["widgetid"] = json!("7");
    second["widgets"][0]["fields"][1]["value"] = json!("110");
    second["widgets"][0]["fields"][3]["value"] = json!("111");
    second["widgets"][1]["widgetid"] = json!("8");
    second["widgets"][1]["fields"][0]["value"] = json!("110");
    document["pages"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("pages"))
        .push(second);
    document["pages"][0]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fields"))
        .extend([
            json!({"type":"4","name":"ds.0.itemids.2","value":"120"}),
            json!({"type":"1","name":"ds.0.color.2","value":"00B85C"}),
        ]);
    let readback = PortableUpdateReadback::ExpandedIndependentRole { page: 0 };
    let fingerprint = |raw| readback.fingerprint(&mixed_test_snapshot(raw));
    let expected = fingerprint(document.clone());
    assert!(expected.is_some());
    document["pages"][0]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fields"))
        .reverse();
    assert_eq!(fingerprint(document.clone()), expected);
    for (pointer, value) in [
        ("/pages/1/name", json!("changed")),
        ("/pages/1/widgets/0/widgetid", json!("17")),
        ("/pages/0/widgets/1/widgetid", json!("18")),
        ("/users", json!([{"userid":"8","permission":"2"}])),
        ("/pages/1/widgets/0/fields/1/value", json!("120")),
    ] {
        let mut changed = document.clone();
        *changed
            .pointer_mut(pointer)
            .unwrap_or_else(|| panic!("path")) = value;
        assert_ne!(fingerprint(changed), expected);
    }
    let mut duplicate_source = document.clone();
    duplicate_source["pages"][0]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fields"))
        .iter_mut()
        .find(|field| field["name"] == "ds.0.itemids.2")
        .unwrap_or_else(|| panic!("third source"))["value"] = json!("110");
    assert_eq!(fingerprint(duplicate_source), None);
    let mut both_expanded = document.clone();
    both_expanded["pages"][1]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fields"))
        .extend([
            json!({"type":"4","name":"ds.0.itemids.2","value":"121"}),
            json!({"type":"1","name":"ds.0.color.2","value":"00B85C"}),
        ]);
    let sequential = fingerprint(both_expanded.clone());
    assert!(sequential.is_some());
    assert_ne!(sequential, expected);
    both_expanded["pages"][1]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fields"))
        .reverse();
    assert_ne!(fingerprint(both_expanded), sequential);
    assert_eq!(
        PortableUpdateReadback::ExpandedIndependentRole { page: 1 }
            .fingerprint(&mixed_test_snapshot(document)),
        None
    );
}

#[cfg(test)]
#[test]
fn linked_mixed_item_append_compares_old_ids_and_detects_repeated_cards() {
    let before = mixed_test_document();
    let mut card = before["pages"][0]["widgets"][1].clone();
    card["widgetid"] = json!("6");
    card["name"] = json!("Other Item");
    card["x"] = json!("30");
    card["fields"][0]["value"] = json!("103");
    let mut first = before.clone();
    first["pages"][0]["widgets"] = json!([
        before["pages"][0]["widgets"][0],
        before["pages"][0]["widgets"][1],
        card
    ]);
    assert_eq!(
        repeats_append(
            &before,
            &first,
            &PortableUpdateReadback::AppendedLinkedMixedItem { widget_count: 3 }
        ),
        Some(false)
    );
    card["widgetid"] = json!("7");
    card["x"] = json!("42");
    let mut repeated = first.clone();
    repeated["pages"][0]["widgets"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fixture widgets"))
        .push(card);
    let readback = PortableUpdateReadback::AppendedLinkedMixedItem { widget_count: 4 };
    let fingerprint = |raw| readback.fingerprint(&mixed_test_snapshot(raw));
    assert_eq!(repeats_append(&first, &repeated, &readback), Some(true));
    let canonical = fingerprint(repeated.clone());
    assert!(canonical.is_some());
    repeated["pages"][0]["widgets"][3]["widgetid"] = json!("700");
    assert_eq!(fingerprint(repeated.clone()), canonical);
    for (path, value) in [
        ("/pages/0/widgets/3/widgetid", json!("6")),
        ("/pages/0/widgets/3/widgetid", json!("0")),
        ("/pages/0/widgets/3/x", json!("41")),
    ] {
        let mut invalid = repeated.clone();
        *invalid
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("fixture path")) = value;
        assert_eq!(fingerprint(invalid), None);
    }
    for (path, value) in [
        ("/pages/0/widgets/1/widgetid", json!("80")),
        ("/pages/0/widgets/2/name", json!("Changed")),
        ("/pages/0/dashboard_pageid", json!("20")),
        ("/users", json!([{"userid":"8","permission":"2"}])),
    ] {
        let mut changed = repeated.clone();
        *changed
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("fixture path")) = value;
        assert_ne!(fingerprint(changed), canonical);
    }
}

#[cfg(test)]
#[test]
fn linked_mixed_append_normalizes_only_the_new_page_and_widget_ids() {
    let before = mixed_test_document();
    let mut appended = before["pages"][0].clone();
    appended["dashboard_pageid"] = json!("6");
    appended["widgets"][0]["widgetid"] = json!("7");
    appended["widgets"][1]["widgetid"] = json!("8");
    let mut expected = before.clone();
    expected["pages"] = json!([before["pages"][0], appended]);
    let readback = PortableUpdateReadback::AppendedLinkedMixedPage { page_count: 2 };
    let fingerprint = |raw| readback.fingerprint(&mixed_test_snapshot(raw));
    assert_eq!(repeats_append(&before, &expected, &readback), Some(true));
    expected["pages"][1]["name"] = json!("Companion");
    assert_eq!(repeats_append(&before, &expected, &readback), Some(false));
    let canonical = fingerprint(expected.clone());
    assert!(canonical.is_some());

    expected["pages"][1]["dashboard_pageid"] = json!("60");
    expected["pages"][1]["widgets"][0]["widgetid"] = json!("70");
    expected["pages"][1]["widgets"][1]["widgetid"] = json!("80");
    let reverse_fields = |page: &mut Value| {
        page["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("Graph fields"))
            .reverse();
    };
    reverse_fields(&mut expected["pages"][1]);
    assert_eq!(fingerprint(expected.clone()), canonical);
    for (path, replacement) in [
        ("/pages/1/dashboard_pageid", json!("3")),
        ("/pages/1/widgets/1/widgetid", json!("4")),
        ("/pages/1/widgets/0/widgetid", json!("0")),
    ] {
        let mut invalid = expected.clone();
        *invalid
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("fixture path")) = replacement;
        assert_eq!(fingerprint(invalid), None);
    }
    for (path, replacement) in [
        ("/pages/0/dashboard_pageid", json!("30")),
        ("/pages/0/widgets/1/widgetid", json!("50")),
        ("/pages/0/widgets/1/fields/0/value", json!("103")),
        ("/users", json!([{"userid":"8","permission":"2"}])),
    ] {
        let mut changed = expected.clone();
        *changed
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("fixture path")) = replacement;
        assert_ne!(fingerprint(changed), canonical);
    }
    reverse_fields(&mut expected["pages"][0]);
    assert_ne!(fingerprint(expected), canonical);
}

#[cfg(test)]
#[test]
fn expanded_mixed_hosts_normalizes_only_the_new_widget_id_and_field_order() {
    let mut expected = mixed_test_document();
    let overview = &mut expected["pages"][0]["widgets"];
    overview[0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fields"))
        .extend([
            json!({"type":"4","name":"ds.0.itemids.2","value":"106"}),
            json!({"type":"1","name":"ds.0.color.2","value":"00B85C"}),
        ]);
    let mut second = overview[1].clone();
    second["widgetid"] = json!("6");
    second["x"] = json!("30");
    second["fields"][0]["value"] = json!("103");
    let mut third = second.clone();
    third["widgetid"] = json!("7");
    third["x"] = json!("42");
    third["fields"][0]["value"] = json!("104");
    let mut details = overview[0].clone();
    details["widgetid"] = json!("8");
    details["fields"][1]["value"] = json!("107");
    details["fields"][3]["value"] = json!("108");
    details["fields"][5]["value"] = json!("109");
    overview
        .as_array_mut()
        .unwrap_or_else(|| panic!("overview"))
        .extend([second, third]);
    expected["pages"].as_array_mut().unwrap_or_else(|| panic!("pages")).push(
        json!({"dashboard_pageid":"9","name":"Details","display_period":"0","widgets":[details]}),
    );
    let projection =
        |raw| PortableUpdateReadback::ExpandedMixedHosts.fingerprint(&mixed_test_snapshot(raw));
    let fingerprint = projection(expected.clone());
    assert!(fingerprint.is_some());
    expected["pages"][0]["widgets"][3]["widgetid"] = json!("71");
    expected["pages"][1]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fields"))
        .reverse();
    assert_eq!(projection(expected.clone()), fingerprint);
    for (path, value) in [
        ("/pages/0/widgets/3/widgetid", json!("4")),
        ("/pages/0/widgets/3/widgetid", json!("0")),
        ("/pages/0/widgets/0/widgetid", json!("41")),
        ("/pages/0/widgets/1/fields/0/value", json!("105")),
        ("/pages/0/widgets/3/x", json!("41")),
        ("/pages/1/dashboard_pageid", json!("10")),
        ("/private", json!("0")),
    ] {
        let mut changed = expected.clone();
        *changed
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("test path")) = value;
        assert_ne!(projection(changed), fingerprint);
    }
}

pub(super) const GRID_WIDTH: u32 = 72;
pub(super) const GRID_HEIGHT: u32 = 64;

pub(super) fn rect(widget: &Value) -> Option<[u32; 4]> {
    let unsigned = |key| text(widget.get(key))?.parse::<u32>().ok();
    let (x, y, width, height) = (
        unsigned("x")?,
        unsigned("y")?,
        unsigned("width")?,
        unsigned("height")?,
    );
    let (right, bottom) = (x.checked_add(width)?, y.checked_add(height)?);
    (width > 0 && height > 0 && right <= GRID_WIDTH && bottom <= GRID_HEIGHT)
        .then_some([x, y, right, bottom])
}

const GEOMETRY: [&str; 4] = ["x", "y", "width", "height"];

fn geometry(widget: &Value) -> Option<[u32; 4]> {
    let [x, y, right, bottom] = rect(widget)?;
    Some([x, y, right - x, bottom - y])
}

fn patch_geometry(current: &mut Value, desired: &Value, patch: &mut Value) {
    for key in GEOMETRY {
        if current[key] != desired[key] {
            patch[key] = desired[key].clone();
            current[key] = desired[key].clone();
        }
    }
}

fn geometry_difference(
    differences: &mut Vec<PortableUpdateDifference>,
    old: &Value,
    new: &Value,
    page: &str,
) -> Option<()> {
    let before = geometry(old)?;
    let after = geometry(new)?;
    if before != after {
        differences.push(PortableUpdateDifference::Geometry {
            page: page.to_owned(),
            widget: new["name"].as_str()?.to_owned(),
            before,
            after,
        });
    }
    Some(())
}

fn field_differences(
    differences: &mut Vec<PortableUpdateDifference>,
    old: &Value,
    new: &Value,
    page: &str,
) -> Option<()> {
    let before = old["fields"].as_array()?;
    let after = new["fields"].as_array()?;
    for field in after {
        let name = field["name"].as_str()?;
        let old = before.iter().find(|row| row["name"] == name);
        if old.is_none_or(|old| old["value"] != field["value"]) {
            differences.push(PortableUpdateDifference::Field {
                page: page.to_owned(),
                widget: new["name"].as_str()?.to_owned(),
                name: name.to_owned(),
                before: old.and_then(|old| text(old.get("value"))),
                after: text(field.get("value"))?,
            });
        }
    }
    for field in before {
        let name = field["name"].as_str()?;
        if after.iter().all(|row| row["name"] != name) {
            differences.push(PortableUpdateDifference::Field {
                page: page.to_owned(),
                widget: new["name"].as_str()?.to_owned(),
                name: name.to_owned(),
                before: Some(text(field.get("value"))?),
                after: String::new(),
            });
        }
    }
    Some(())
}

pub(super) fn has_room(widgets: &[Value], added: &Value) -> Option<bool> {
    let added = rect(added)?;
    for widget in widgets {
        if rectangles_overlap(added, rect(widget)?) {
            return Some(false);
        }
    }
    Some(true)
}

pub(super) fn rectangles_overlap(
    [left, top, right, bottom]: [u32; 4],
    [other_left, other_top, other_right, other_bottom]: [u32; 4],
) -> bool {
    left < other_right && other_left < right && top < other_bottom && other_top < bottom
}

fn page_position(pages: &[Value], pageid: &str) -> Option<usize> {
    pages
        .iter()
        .position(|page| page["dashboard_pageid"] == pageid)
}

fn placeholder_ids<'a>(rows: impl Iterator<Item = &'a str>, count: usize) -> Option<Vec<String>> {
    let present: BTreeSet<_> = rows.collect();
    Some(
        (1..=present.len().checked_add(count)?)
            .map(|number| number.to_string())
            .filter(|id| !present.contains(id.as_str()))
            .take(count)
            .collect(),
    )
}

fn make_change(
    target: &VersionedDashboardSnapshot,
    graphs: &[VerifiedDashboardCreate],
    change: PortableGraphChange,
    sources: Option<PortableUpdateSources>,
    linked_change: LinkedWidgetChange,
) -> Option<(Value, Value, PortableUpdateReadback)> {
    if let PortableGraphChange::UpdateGraphComposition { pages } = change {
        let [graph] = graphs else {
            return None;
        };
        return composition::make_change(target, graph, pages);
    }
    if let PortableGraphChange::ExpandMixedHosts { pages } = change {
        let [graph] = graphs else {
            return None;
        };
        return composition::expand_mixed_hosts(target, graph, pages);
    }
    if let PortableGraphChange::AppendLinkedMixedPage { pages } = change {
        return composition::append_linked_mixed_page(target, graphs, pages);
    }
    if let PortableGraphChange::AppendLinkedMixedItem { page } = change {
        let [graph] = graphs else {
            return None;
        };
        return composition::append_linked_mixed_item(target, graph, page);
    }
    if let PortableGraphChange::UpdateGraphLabels { pages } = change {
        let [graph] = graphs else {
            return None;
        };
        return make_linked_widget_change(target, graph, &pages, linked_change);
    }
    let mut expected = target.raw_api_document().clone();
    let pages = expected["pages"].as_array_mut()?;
    let mut payload_pages: Vec<_> = pages
        .iter()
        .map(|page| json!({"dashboard_pageid":page["dashboard_pageid"]}))
        .collect();
    let graph = graphs.first()?;
    let proof = graph.scoped_graph.as_ref();
    let direct_item = proof.is_some_and(graph_8_0::ScopedGraphCreate::is_direct_item_append);
    let pattern_cards = proof.is_some_and(graph_8_0::ScopedGraphCreate::is_pattern_graph_and_cards);
    let with_references = proof.is_some_and(graph_8_0::ScopedGraphCreate::is_reference_append);
    let graph_and_item = proof.is_some_and(|proof| {
        proof.is_graph_and_item()
            || proof.is_pattern_graph_and_item()
            || proof.is_graph_and_lld_item()
    });
    let mut new_page = graph.create_params["pages"][0].clone();
    let mut new_widget = new_page["widgets"][0].clone();
    let mut additions = Vec::new();
    for graph in graphs {
        let [page] = graph.create_params["pages"].as_array()?.as_slice() else {
            return None;
        };
        additions.extend(page["widgets"].as_array()?.iter().cloned());
    }
    let widget_ids = placeholder_ids(
        pages
            .iter()
            .flat_map(|page| page["widgets"].as_array().into_iter().flatten())
            .filter_map(|widget| widget["widgetid"].as_str()),
        additions.len(),
    )?;
    let change = match change {
        PortableGraphChange::AppendWidget { pageid, x, y } => PortableGraphChange::AppendWidgets {
            pageid,
            placements: vec![(x, y)],
        },
        change => change,
    };
    let readback = match change {
        PortableGraphChange::AppendPage { after_pageid } if pages.len() < 50 => {
            let index = if let Some(after_pageid) = after_pageid {
                page_position(pages, &after_pageid)? + 1
            } else {
                pages.len()
            };
            let count = additions.len();
            if !(1..=MAX_PORTABLE_APPEND_WIDGETS).contains(&count) {
                return None;
            }
            for (widget_index, widget) in additions.iter().enumerate() {
                if !has_room(&additions[..widget_index], widget)? {
                    return None;
                }
            }
            new_page["widgets"] = json!(additions);
            if with_references {
                let raw = target.raw_api_document();
                let used = reference_page::target_references(raw, raw["userid"].as_str()?)?;
                reference_page::resolve_collision(&mut new_page, &used)?;
            }
            payload_pages.insert(index, new_page.clone());
            new_page["dashboard_pageid"] = json!(
                placeholder_ids(
                    pages
                        .iter()
                        .filter_map(|page| page["dashboard_pageid"].as_str()),
                    1
                )?
                .pop()?
            );
            for (widget, id) in new_page["widgets"]
                .as_array_mut()?
                .iter_mut()
                .zip(widget_ids)
            {
                widget["widgetid"] = json!(id);
            }
            pages.insert(index, new_page);
            if with_references {
                PortableUpdateReadback::AddedReferencePage {
                    page: index,
                    page_count: pages.len(),
                }
            } else if pattern_cards {
                PortableUpdateReadback::AddedPatternCardsPage {
                    page: index,
                    page_count: pages.len(),
                }
            } else if graph_and_item {
                PortableUpdateReadback::AddedGraphAndItemPage {
                    page: index,
                    page_count: pages.len(),
                }
            } else if count > 1 {
                PortableUpdateReadback::AddedPageWidgets {
                    page: index,
                    page_count: pages.len(),
                    widgets: count,
                }
            } else if index + 1 == pages.len() {
                PortableUpdateReadback::AddedPage { page: index }
            } else {
                PortableUpdateReadback::InsertedPage {
                    page: index,
                    page_count: pages.len(),
                }
            }
        }
        PortableGraphChange::AppendWidgets { pageid, placements } => {
            if placements.len() != additions.len() {
                return None;
            }
            let index = page_position(pages, &pageid)?;
            let widgets = pages[index]["widgets"].as_array_mut()?;
            let widget = widgets.len();
            if widget.checked_add(additions.len())? > MAX_PORTABLE_APPEND_WIDGETS {
                return None;
            }
            let mut wire: Vec<_> = widgets
                .iter()
                .map(|widget| json!({"widgetid":widget["widgetid"]}))
                .collect();
            let count = additions.len();
            for ((mut addition, (x, y)), server_id) in
                additions.drain(..).zip(placements).zip(widget_ids)
            {
                addition["x"] = json!(x.to_string());
                addition["y"] = json!(y.to_string());
                if !has_room(widgets, &addition)? {
                    return None;
                }
                wire.push(addition.clone());
                addition["widgetid"] = json!(server_id);
                widgets.push(addition);
            }
            payload_pages[index]["widgets"] = json!(wire);
            if pattern_cards {
                PortableUpdateReadback::AddedPatternCards {
                    page: index,
                    first_widget: widget,
                }
            } else if graph_and_item {
                PortableUpdateReadback::AddedGraphAndItem {
                    page: index,
                    first_widget: widget,
                }
            } else if direct_item {
                PortableUpdateReadback::AddedDirectItem {
                    page: index,
                    widget,
                }
            } else if count == 1 {
                PortableUpdateReadback::AddedWidget {
                    page: index,
                    widget,
                }
            } else {
                PortableUpdateReadback::AddedWidgets {
                    page: index,
                    first_widget: widget,
                    widgets: count,
                }
            }
        }
        PortableGraphChange::UpdateCreated { pageid, widgetid } => {
            if graphs.len() != 1 || additions.len() != 1 {
                return None;
            }
            let [page] = pages.as_mut_slice() else {
                return None;
            };
            if page["dashboard_pageid"] != pageid
                || page["display_period"] != new_page["display_period"]
            {
                return None;
            }
            let [widget] = page["widgets"].as_array_mut()?.as_mut_slice() else {
                return None;
            };
            if widget["widgetid"] != widgetid {
                return None;
            }
            let mut existing = widget.clone();
            existing.as_object_mut()?.remove("widgetid");
            existing["name"] = new_widget["name"].clone();
            let before = existing.as_object_mut()?.remove("fields")?;
            let mut attributes = new_widget.clone();
            let after = attributes.as_object_mut()?.remove("fields")?;
            let sources = sources?;
            let geometry_changed = geometry(&existing)? != geometry(&attributes)?;
            if geometry_changed {
                if !matches!(sources, PortableUpdateSources::Ordinary) {
                    return None;
                }
                for key in GEOMETRY {
                    existing[key] = attributes[key].clone();
                    widget[key] = attributes[key].clone();
                }
            }
            if existing != attributes {
                return None;
            }
            let fields_changed = allowed_graph_fields(&before, &after, sources)?;
            widget["name"] = new_widget["name"].clone();
            if fields_changed {
                widget["fields"] = after;
            }
            new_widget["widgetid"] = json!(widgetid);
            payload_pages[0]["name"] = new_page["name"].clone();
            payload_pages[0]["widgets"] = json!([new_widget]);
            page["name"] = new_page["name"].clone();
            expected["name"] = json!(graph.name);
            PortableUpdateReadback::UpdatedGraph
        }
        PortableGraphChange::AppendPage { .. }
        | PortableGraphChange::AppendWidget { .. }
        | PortableGraphChange::UpdateGraphComposition { .. }
        | PortableGraphChange::ExpandMixedHosts { .. }
        | PortableGraphChange::AppendLinkedMixedItem { .. }
        | PortableGraphChange::AppendLinkedMixedPage { .. }
        | PortableGraphChange::UpdateGraphLabels { .. }
        | PortableGraphChange::ChangeAccess(_) => {
            return None;
        }
    };
    let mut payload = json!({"dashboardid":target.dashboard_id(), "pages":payload_pages});
    if readback == PortableUpdateReadback::UpdatedGraph {
        payload["name"] = expected["name"].clone();
    }
    Some((payload, expected, readback))
}

fn make_linked_widget_change(
    target: &VersionedDashboardSnapshot,
    graph: &VerifiedDashboardCreate,
    links: &[LinkedGraphPage],
    change: LinkedWidgetChange,
) -> Option<(Value, Value, PortableUpdateReadback)> {
    let updates_labels = matches!(
        change,
        LinkedWidgetChange::Labels
            | LinkedWidgetChange::PairPresentation
            | LinkedWidgetChange::PairReferences
    );
    let mut expected = target.raw_api_document().clone();
    let pages = expected["pages"].as_array_mut()?;
    let intended = graph.create_params["pages"].as_array()?;
    if links.len() != pages.len()
        || intended.len() != pages.len()
        || (!updates_labels && target.raw_api_document()["name"] != graph.name)
    {
        return None;
    }
    let mut payload_pages = Vec::with_capacity(pages.len());
    for ((page, intent), link) in pages.iter_mut().zip(intended).zip(links) {
        if page["dashboard_pageid"] != link.pageid
            || page["display_period"] != intent["display_period"]
            || (!updates_labels && page["name"] != intent["name"])
        {
            return None;
        }
        let widgets = page["widgets"].as_array_mut()?;
        let desired = intent["widgets"].as_array()?;
        if widgets.len() != desired.len() || desired.len() != link.widgetids.len() {
            return None;
        }
        let mut wire = Vec::with_capacity(widgets.len());
        for widget in widgets {
            let id = widget["widgetid"].as_str()?.to_owned();
            let position = link.widgetids.iter().position(|expected| *expected == id)?;
            wire.push(patch_linked_widget(
                widget,
                desired.get(position)?,
                &id,
                change,
            )?);
        }
        let mut payload_page = json!({"dashboard_pageid":link.pageid, "widgets":wire});
        if page["name"] != intent["name"] {
            page["name"] = intent["name"].clone();
            payload_page["name"] = page["name"].clone();
        }
        payload_pages.push(payload_page);
    }
    expected["name"] = json!(graph.name);
    let mut payload = json!({"dashboardid":target.dashboard_id(), "pages":payload_pages});
    let readback = match change {
        LinkedWidgetChange::PairPresentation => {
            if expected["name"] != target.raw_api_document()["name"] {
                payload["name"] = expected["name"].clone();
            }
            PortableUpdateReadback::UpdatedGraphAndItemGeometry
        }
        LinkedWidgetChange::PairReferences => {
            if expected["name"] != target.raw_api_document()["name"] {
                payload["name"] = expected["name"].clone();
            }
            PortableUpdateReadback::UpdatedGraphAndItemReferences
        }
        LinkedWidgetChange::CompositionReferences => {
            PortableUpdateReadback::UpdatedGraphAndItemsCompositionReferences
        }
        LinkedWidgetChange::LldItemReference => PortableUpdateReadback::UpdatedLldItem,
        LinkedWidgetChange::PatternExpression | LinkedWidgetChange::PatternCardExpressions => {
            PortableUpdateReadback::UpdatedPatternExpression
        }
        LinkedWidgetChange::Labels => {
            payload["name"] = expected["name"].clone();
            PortableUpdateReadback::Exact
        }
    };
    Some((payload, expected, readback))
}

fn patch_linked_widget(
    widget: &mut Value,
    desired: &Value,
    id: &str,
    change: LinkedWidgetChange,
) -> Option<Value> {
    let mut old = widget.clone();
    old.as_object_mut()?.remove("widgetid")?;
    let mut intended = desired.clone();
    let mut patch = json!({"widgetid":id});
    let updates_geometry = matches!(
        change,
        LinkedWidgetChange::PairPresentation | LinkedWidgetChange::PairReferences
    );
    let updates_labels = updates_geometry || change == LinkedWidgetChange::Labels;
    if updates_geometry {
        patch_geometry(&mut old, desired, &mut patch);
    }
    if !updates_labels || change == LinkedWidgetChange::PairReferences {
        let kind = old["type"].as_str()?;
        let references = match (change, kind) {
            (LinkedWidgetChange::CompositionReferences, _) => {
                graph_8_0::composition_reference_fields(kind)?
            }
            (LinkedWidgetChange::LldItemReference, "svggraph") => &[],
            (LinkedWidgetChange::PatternExpression, "svggraph") => PATTERN_EXPRESSION_FIELDS,
            (LinkedWidgetChange::PatternCardExpressions, "svggraph") => {
                PATTERN_CARD_EXPRESSION_FIELDS
            }
            (
                LinkedWidgetChange::PatternExpression | LinkedWidgetChange::PatternCardExpressions,
                "item",
            ) => &[],
            _ => &[graph_8_0::linked_reference_field(kind)?],
        };
        let desired_fields = desired["fields"].as_array()?;
        let old_fields = old["fields"].as_array_mut()?;
        let mut changed = false;
        for &reference in references {
            let desired_field = desired_fields
                .iter()
                .find(|field| field["name"] == reference)?;
            let field = old_fields
                .iter_mut()
                .find(|field| field["name"] == reference)?;
            if field["type"] != desired_field["type"] {
                return None;
            }
            if field["value"] != desired_field["value"] {
                field["value"] = desired_field["value"].clone();
                changed = true;
            }
        }
        if !changed && change == LinkedWidgetChange::PairReferences {
            return None;
        }
        if changed {
            patch["fields"] = if matches!(
                change,
                LinkedWidgetChange::PatternExpression | LinkedWidgetChange::PatternCardExpressions
            ) {
                old["fields"].clone()
            } else {
                desired["fields"].clone()
            };
        }
    }
    if updates_labels {
        old["name"] = desired["name"].clone();
        if widget["name"] != desired["name"] {
            patch["name"] = desired["name"].clone();
        }
    }
    old["fields"]
        .as_array_mut()?
        .sort_by_cached_key(Value::to_string);
    intended["fields"]
        .as_array_mut()?
        .sort_by_cached_key(Value::to_string);
    if old != intended {
        return None;
    }
    if updates_geometry {
        for key in GEOMETRY {
            widget[key] = old[key].clone();
        }
    }
    if let Some(fields) = patch.get("fields") {
        widget["fields"] = fields.clone();
    }
    if updates_labels {
        widget["name"] = desired["name"].clone();
    }
    Some(patch)
}

fn allowed_graph_fields(
    before: &Value,
    after: &Value,
    sources: PortableUpdateSources,
) -> Option<bool> {
    let before = before.as_array()?;
    let after = after.as_array()?;
    if matches!(sources, PortableUpdateSources::Ordinary) {
        graph_8_0::ordinary_explicit_item_ids(before)?;
        graph_8_0::ordinary_explicit_item_ids(after)?;
    }
    let mut before: Vec<_> = before.iter().collect();
    let mut after: Vec<_> = after.iter().collect();
    before.sort_by_key(|field| field["name"].as_str());
    after.sort_by_key(|field| field["name"].as_str());
    if matches!(sources, PortableUpdateSources::Ordinary) {
        return Some(before != after);
    }
    if matches!(sources, PortableUpdateSources::ThreeOrdinary)
        && before.len() == 5
        && after.len() == 7
    {
        after.retain(|field| {
            !matches!(
                field["name"].as_str(),
                Some("ds.0.color.2" | "ds.0.itemids.2")
            )
        });
        return (before == after).then_some(true);
    }
    if before.len() != after.len() {
        return None;
    }
    let mut changed = Vec::new();
    for (old, new) in before.into_iter().zip(after) {
        let name = new["name"].as_str()?;
        if old["name"] != name || old["type"] != new["type"] {
            return None;
        }
        if old["value"] != new["value"] {
            changed.push(name);
        }
    }
    if changed.is_empty() {
        return Some(false);
    }
    let verified = match sources {
        PortableUpdateSources::Ordinary | PortableUpdateSources::ThreeOrdinary => false,
        PortableUpdateSources::Discovered => changed == ["ds.0.itemids.0", "ds.0.itemids.1"],
        PortableUpdateSources::PatternColor(field) => changed == [field],
    };
    verified.then_some(true)
}

fn differences(
    before: &Value,
    after: &Value,
    readback: &PortableUpdateReadback,
) -> Option<Vec<PortableUpdateDifference>> {
    use PortableUpdateDifference::*;
    match *readback {
        PortableUpdateReadback::AppendedBlueprint
        | PortableUpdateReadback::AppendedBlueprintAt { .. }
        | PortableUpdateReadback::UpdatedFixedGlobalViewGraph
        | PortableUpdateReadback::AppendedFixedGlobalViewClockPage
        | PortableUpdateReadback::UpdatedOrdinaryLinkedGraph
        | PortableUpdateReadback::UpdatedLinkedPeriod => None,
        PortableUpdateReadback::LinkedComposition { .. }
        | PortableUpdateReadback::ExpandedMixedHosts
        | PortableUpdateReadback::ExpandedRepeatedRole
        | PortableUpdateReadback::ExpandedSharedGraphs
        | PortableUpdateReadback::ExpandedSharedMixed { .. }
        | PortableUpdateReadback::UpdatedIndependentRolePairs { .. }
        | PortableUpdateReadback::ExpandedIndependentRole { .. }
        | PortableUpdateReadback::UpdatedLldItem
        | PortableUpdateReadback::UpdatedPatternItemName
        | PortableUpdateReadback::UpdatedPatternExpression
        | PortableUpdateReadback::UpdatedGraphAndItemGeometry
        | PortableUpdateReadback::UpdatedGraphAndItemReferences
        | PortableUpdateReadback::AppendedLinkedMixedItem { .. }
        | PortableUpdateReadback::AppendedLinkedMixedPage { .. } => {
            composition::differences(before, after)
        }
        PortableUpdateReadback::AddedPage { page }
        | PortableUpdateReadback::InsertedPage { page, .. } => Some(vec![AddPage {
            name: after["pages"][page]["name"].as_str()?.to_owned(),
            number: page + 1,
        }]),
        PortableUpdateReadback::AddedPageWidgets { page, .. }
        | PortableUpdateReadback::AddedPatternCardsPage { page, .. }
        | PortableUpdateReadback::AddedReferencePage { page, .. }
        | PortableUpdateReadback::AddedGraphAndItemPage { page, .. } => {
            let page_value = &after["pages"][page];
            let name = page_value["name"].as_str()?.to_owned();
            let mut changes = vec![AddPage {
                name: name.clone(),
                number: page + 1,
            }];
            changes.extend(
                page_value["widgets"]
                    .as_array()?
                    .iter()
                    .map(|graph| {
                        Some(AddWidget {
                            page: name.clone(),
                            name: graph["name"].as_str()?.to_owned(),
                            x: text(graph.get("x"))?.parse().ok()?,
                            y: text(graph.get("y"))?.parse().ok()?,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?,
            );
            Some(changes)
        }
        PortableUpdateReadback::AddedWidget { page, widget }
        | PortableUpdateReadback::AddedDirectItem { page, widget }
        | PortableUpdateReadback::AddedGraphAndItem {
            page,
            first_widget: widget,
        }
        | PortableUpdateReadback::AddedPatternCards {
            page,
            first_widget: widget,
        }
        | PortableUpdateReadback::AddedWidgets {
            page,
            first_widget: widget,
            ..
        } => {
            let page = &after["pages"][page];
            page["widgets"]
                .as_array()?
                .get(widget..)?
                .iter()
                .map(|graph| {
                    Some(AddWidget {
                        page: page["name"].as_str()?.to_owned(),
                        name: graph["name"].as_str()?.to_owned(),
                        x: text(graph.get("x"))?.parse().ok()?,
                        y: text(graph.get("y"))?.parse().ok()?,
                    })
                })
                .collect()
        }
        PortableUpdateReadback::Exact => {
            let mut rows = Vec::new();
            let mut name = |object, old: &Value, new: &Value| -> Option<()> {
                let before = old["name"].as_str()?;
                let after = new["name"].as_str()?;
                if before != after {
                    rows.push(Name {
                        object,
                        before: before.into(),
                        after: after.into(),
                    });
                }
                Some(())
            };
            name("dashboard", before, after)?;
            for (old_page, new_page) in before["pages"]
                .as_array()?
                .iter()
                .zip(after["pages"].as_array()?)
            {
                name("page", old_page, new_page)?;
                for (old, new) in old_page["widgets"]
                    .as_array()?
                    .iter()
                    .zip(new_page["widgets"].as_array()?)
                {
                    name("widget", old, new)?;
                }
            }
            Some(rows)
        }
        PortableUpdateReadback::UpdatedGraph => {
            let mut rows = Vec::new();
            let old_page = &before["pages"][0];
            let new_page = &after["pages"][0];
            let old_widget = &old_page["widgets"][0];
            let new_widget = &new_page["widgets"][0];
            for (object, old, new) in [
                ("dashboard", before, after),
                ("page", old_page, new_page),
                ("widget", old_widget, new_widget),
            ] {
                let before = old["name"].as_str()?;
                let after = new["name"].as_str()?;
                if before != after {
                    rows.push(Name {
                        object,
                        before: before.to_owned(),
                        after: after.to_owned(),
                    });
                }
            }
            geometry_difference(
                &mut rows,
                old_widget,
                new_widget,
                new_page["name"].as_str()?,
            )?;
            field_differences(
                &mut rows,
                old_widget,
                new_widget,
                new_page["name"].as_str()?,
            )?;
            Some(rows)
        }
        PortableUpdateReadback::UpdatedGraphAndItemsCompositionReferences => {
            let mut rows = Vec::new();
            for (old_page, new_page) in before["pages"]
                .as_array()?
                .iter()
                .zip(after["pages"].as_array()?)
            {
                for (old, new) in old_page["widgets"]
                    .as_array()?
                    .iter()
                    .zip(new_page["widgets"].as_array()?)
                {
                    field_differences(&mut rows, old, new, new_page["name"].as_str()?)?;
                }
            }
            Some(rows)
        }
    }
}

impl ReadWriteGateway {
    async fn verify_eight_zero_access_update(
        &self,
        target: VersionedDashboardSnapshot,
        selection: DashboardAccessSelection,
    ) -> std::result::Result<VerifiedPortableUpdate, CreateRejection> {
        let unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified)
                .with("contract", crate::dashboard_access::CONTRACT)
        };
        let reader = self.reader();
        let context = self.publication_context();
        let raw = target.raw_api_document();
        let graph_and_item = graph_8_0::graph_and_item_readback(raw);
        let pattern_cards = graph_8_0::pattern_graph_and_cards_readback(raw);
        // The linked page and linked item shapes also recognize a single pair.
        let unsupported_mixed = match graph_and_item {
            Some(valid) => !valid,
            None => {
                graph_8_0::pattern_graph_and_item_readback(raw).is_some()
                    || pattern_cards == Some(false)
                    || graph_8_0::independent_role_pairs_readback(raw).is_some()
                    || graph_8_0::graph_and_items_composition_readback(raw).is_some()
                    || graph_8_0::expanded_mixed_readback(raw).is_some()
                    || graph_8_0::linked_mixed_pages_readback(raw).is_some()
                    || graph_8_0::linked_item_page_readback(raw).is_some()
            }
        };
        if !crate::dashboard_access::exact_version(target.server_version())
            || unsupported_mixed
            || !context.is_live_authenticated()
            || !self
                .portable_target_is_editable(target.dashboard_id())
                .await
            || !matches!(reader.dashboard_snapshot(target.connection_id(), target.dashboard_id()).await,
                Ok(Some(current)) if current.fingerprint() == target.fingerprint())
        {
            return Err(unverified());
        }
        let mut expected = raw.clone();
        let before = DashboardAccessState::read(&expected).ok_or_else(unverified)?;
        if pattern_cards == Some(true) && (!before.private || selection.private == Some(false)) {
            return Err(unverified());
        }
        let previous_mixed_sources = if graph_and_item == Some(true) {
            if before.owner != reader.identity().account_userid()
                || selection.private.is_none()
                || selection.owner.is_some()
                || selection.users.is_some()
                || selection.groups.is_some()
            {
                return Err(unverified());
            }
            Some(
                graph_8_0::ordinary_mixed_evidence(self, raw)
                    .await
                    .ok_or_else(unverified)?,
            )
        } else {
            None
        };
        let verified = reader
            .verify_dashboard_access(&selection, Some(&before))
            .await
            .ok()
            .flatten()
            .filter(|access| pattern_cards.is_none() || access.is_super_admin())
            .ok_or_else(unverified)?;
        let mut params = json!({"dashboardid": target.dashboard_id()});
        verified.apply(&mut params);
        for (key, value) in params.as_object().ok_or_else(unverified)? {
            expected[key] = value.clone();
        }
        let expected = snapshot_fingerprint(&target, expected).ok_or_else(unverified)?;
        Ok(VerifiedPortableUpdate {
            target,
            graphs: Vec::new(),
            params,
            expected,
            readback: PortableUpdateReadback::Exact,
            differences: Vec::new(),
            repeats_append: false,
            access: Some(ScopedAccessUpdate {
                before,
                verified,
                authority: context.binding_fingerprint().to_owned(),
                attempted: AtomicBool::new(false),
            }),
            previous_mixed_sources,
            fixed_clock_append: None,
        })
    }

    async fn portable_target_is_editable(&self, dashboardid: &str) -> bool {
        if !is_zabbix_id(dashboardid) || !graph_8_0::exact_version(&self.capabilities().version) {
            return false;
        }
        self.reader()
            .read_inventory_rows(
                ReadMethod::DashboardGet,
                json!({"output":["dashboardid"],"dashboardids":[dashboardid],"editable":true}),
            )
            .await
            .is_ok_and(|rows| matches!(rows.as_slice(), [row] if row["dashboardid"] == dashboardid))
    }

    pub async fn verify_eight_zero_portable_update(
        &self,
        graphs: Vec<VerifiedDashboardCreate>,
        target: VersionedDashboardSnapshot,
        change: PortableGraphChange,
    ) -> std::result::Result<VerifiedPortableUpdate, CreateRejection> {
        target.check_portable_update_scope()?;
        let mixed_proof = graphs.iter().find_map(|graph| {
            graph.scoped_graph.as_ref().filter(|proof| {
                proof.is_graph_and_item()
                    || proof.is_graph_and_lld_item()
                    || proof.is_pattern_graph_and_item()
                    || proof.is_pattern_graph_and_cards()
                    || proof.is_graph_and_items_composition()
                    || proof.is_independent_role_pairs()
                    || proof.is_update_only()
            })
        });
        let mixed = mixed_proof.is_some();
        let mixed_contract = mixed_proof.and_then(|proof| {
            if proof.is_reference_append() {
                return matches!(&change, PortableGraphChange::AppendPage { .. })
                    .then_some(reference_page::CONTRACT);
            }
            if proof.is_independent_role_expansion() {
                return matches!(&change, PortableGraphChange::UpdateGraphLabels { pages }
                    if matches!(pages.as_slice(), [first, second]
                        if first.widgetids.len() == 2 && second.widgetids.len() == 2))
                    .then_some(EXPAND_INDEPENDENT_ROLE_CONTRACT);
            }
            if proof.is_host_expansion() {
                return matches!(&change, PortableGraphChange::ExpandMixedHosts { .. })
                    .then_some(graph_8_0::HOST_EXPANSION_CONTRACT);
            }
            if proof.is_linked_item_append() {
                return matches!(&change, PortableGraphChange::AppendLinkedMixedItem { .. })
                    .then_some(graph_8_0::LINKED_ITEM_APPEND_CONTRACT);
            }
            if proof.is_direct_item_append() {
                return matches!(&change, PortableGraphChange::AppendWidgets { placements, .. }
                    if placements.len() == 1)
                    .then_some(graph_8_0::DIRECT_ITEM_APPEND_CONTRACT);
            }
            if proof.is_independent_role_pairs() {
                return matches!(&change, PortableGraphChange::UpdateGraphLabels { pages }
                    if matches!(pages.as_slice(), [first, second]
                        if first.widgetids.len() == 2 && second.widgetids.len() == 2))
                    .then_some(UPDATE_INDEPENDENT_ROLE_PAIR_CONTRACT);
            }
            let specialized_pair = if proof.is_graph_and_lld_item() {
                Some((APPEND_DIRECT_LLD_ITEM_PAGE_CONTRACT, APPEND_DIRECT_LLD_ITEM_CONTRACT,
                    UPDATE_DIRECT_LLD_ITEM_CONTRACT))
            } else if proof.is_pattern_graph_and_item() {
                Some((APPEND_PATTERN_PAIR_PAGE_CONTRACT, APPEND_PATTERN_PAIR_CONTRACT,
                    UPDATE_PATTERN_PAIR_CONTRACT))
            } else {
                None
            };
            if let Some((append_page, append_widgets, update)) = specialized_pair {
                return match &change {
                    PortableGraphChange::AppendPage { .. } => Some(append_page),
                    PortableGraphChange::AppendWidgets { placements, .. }
                        if placements.len() == 2 =>
                    {
                        Some(append_widgets)
                    }
                    PortableGraphChange::UpdateGraphLabels { pages }
                        if matches!(pages.as_slice(), [page] if page.widgetids.len() == 2) =>
                    {
                        Some(update)
                    }
                    _ => None,
                };
            }
            if proof.is_pattern_graph_and_cards() {
                return match &change {
                    PortableGraphChange::AppendPage { .. } => {
                        Some(APPEND_PATTERN_CARDS_PAGE_CONTRACT)
                    }
                    PortableGraphChange::AppendWidgets { placements, .. }
                        if placements.len() == 4 =>
                    {
                        Some(APPEND_PATTERN_CARDS_CONTRACT)
                    }
                    PortableGraphChange::UpdateGraphLabels { pages }
                        if matches!(pages.as_slice(), [page] if page.widgetids.len() == 4) =>
                    Some(if proof.pattern_cards_have_lld_item() {
                        UPDATE_PATTERN_LLD_CARD_CONTRACT
                    } else {
                        UPDATE_PATTERN_CARDS_CONTRACT
                    }),
                    _ => None,
                };
            }
            if let Some(has_details_item) = proof.composition_has_details_item() {
                return matches!(&change, PortableGraphChange::UpdateGraphLabels { pages }
                    if matches!(pages.as_slice(), [overview, details]
                        if overview.widgetids.len() == 3
                            && details.widgetids.len() == 1 + usize::from(has_details_item)))
                    .then(|| match (
                        has_details_item,
                        proof.same_mixed_composition_sources(target.raw_api_document()),
                    ) {
                        (false, true) => UPDATE_GRAPH_AND_ITEMS_COMPOSITION_LABELS_CONTRACT,
                        (false, false) => UPDATE_GRAPH_AND_ITEMS_COMPOSITION_REFERENCES_CONTRACT,
                        (true, true) => UPDATE_GRAPH_AND_ITEMS_DETAIL_LABELS_CONTRACT,
                        (true, false) => UPDATE_GRAPH_AND_ITEMS_DETAIL_REFERENCES_CONTRACT,
                    });
            }
            match &change {
                PortableGraphChange::AppendPage { .. } => Some(APPEND_GRAPH_AND_ITEM_PAGE_CONTRACT),
                PortableGraphChange::AppendLinkedMixedPage { .. } if (2..=3).contains(&graphs.len()) => {
                    Some(APPEND_LINKED_MIXED_PAGE_CONTRACT)
                }
                PortableGraphChange::AppendWidgets { placements, .. } if placements.len() == 2 => {
                    Some(APPEND_GRAPH_AND_ITEM_CONTRACT)
                }
                PortableGraphChange::UpdateGraphLabels { pages }
                    if matches!(pages.as_slice(), [page] if page.widgetids.len() == 2) =>
                {
                    Some(if proof.same_mixed_sources(target.raw_api_document()) {
                        UPDATE_GRAPH_AND_ITEM_LABELS_CONTRACT
                    } else {
                        UPDATE_GRAPH_AND_ITEM_REFERENCES_CONTRACT
                    })
                }
                _ => None,
            }
        });
        let unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified).with(
                "contract",
                mixed_contract.unwrap_or("update_portable_graph_8_0_0"),
            )
        };
        if let PortableGraphChange::ChangeAccess(selection) = change {
            if !graphs.is_empty() {
                return Err(unverified());
            }
            return self
                .verify_eight_zero_access_update(target, selection)
                .await;
        }
        if !matches!(&change, PortableGraphChange::AppendPage { .. })
            && graphs
                .iter()
                .any(|graph| graph_8_0::has_nondefault_page_period(&graph.create_params))
        {
            return Err(
                CreateRejection::new(CreateRejectionCode::ContractUnverified)
                    .with("contract", graph_8_0::PAGE_PERIOD_CONTRACT),
            );
        }
        if !graph_8_0::exact_version(target.server_version())
            || !(1..=MAX_PORTABLE_APPEND_WIDGETS).contains(&graphs.len())
            || !self
                .portable_target_is_editable(target.dashboard_id())
                .await
        {
            return Err(unverified());
        }
        let context = self.publication_context();
        let graph_count = if mixed_contract == Some(APPEND_LINKED_MIXED_PAGE_CONTRACT) {
            (2..=3).contains(&graphs.len())
        } else {
            graphs.len() == 1
        };
        if mixed && (mixed_contract.is_none() || !graph_count || !context.is_live_authenticated()) {
            return Err(unverified());
        }
        let multi_widget = matches!(
            &change,
            PortableGraphChange::UpdateGraphLabels { .. }
                | PortableGraphChange::UpdateGraphComposition { .. }
                | PortableGraphChange::ExpandMixedHosts { .. }
                | PortableGraphChange::AppendLinkedMixedPage { .. }
                | PortableGraphChange::AppendLinkedMixedItem { .. }
        );
        let linked_update =
            multi_widget || matches!(&change, PortableGraphChange::UpdateCreated { .. });
        if !linked_update {
            let access = target.dashboard_access_state().ok_or_else(unverified)?;
            if !access.private || !access.users.is_empty() || !access.groups.is_empty() {
                return Err(unverified());
            }
        }
        let mut scope = None;
        let mut role = None;
        for graph in &graphs {
            if graph.server_version() != target.server_version()
                || graph.connection_id() != target.connection_id()
                || graph.authority_fingerprint() != context.binding_fingerprint()
            {
                return Err(unverified());
            }
            let field_count = graph.create_params["pages"][0]["widgets"][0]["fields"]
                .as_array()
                .ok_or_else(unverified)?
                .len();
            let proof = graph.scoped_graph.as_ref().ok_or_else(unverified)?;
            if proof.nondefault_rotation
                || proof.is_repeated_item_create()
                || proof.is_reference_append() != (mixed_contract == Some(reference_page::CONTRACT))
            {
                return Err(unverified());
            }
            if !mixed
                && !multi_widget
                && matches!(&change, PortableGraphChange::AppendPage { .. })
                && let Some(widgets) = graph.create_params["pages"][0]["widgets"]
                    .as_array()
                    .filter(|widgets| widgets.len() > 1)
            {
                if graphs.len() != 1
                    || !widgets.iter().all(|widget| {
                        widget["fields"]
                            .as_array()
                            .is_some_and(|fields| proof.proves_two_ordinary_rows(fields))
                    })
                {
                    return Err(unverified());
                }
            } else if !mixed && !multi_widget {
                scope = Some(
                    proof
                        .portable_update_sources(field_count)
                        .ok_or_else(unverified)?,
                );
            }
            if role
                .replace(proof.role_id())
                .is_some_and(|previous| previous != proof.role_id())
            {
                return Err(unverified());
            }
        }
        let raw = target.raw_api_document();
        let account = self.reader().identity().account_userid();
        match mixed_contract {
            Some(reference_page::CONTRACT) => {
                reference_page::target_references(raw, account).ok_or_else(unverified)?;
            }
            Some(APPEND_LINKED_MIXED_PAGE_CONTRACT)
                if is_private_owner(raw, account)
                    && graph_8_0::linked_mixed_pages_readback(raw).is_some() => {}
            Some(graph_8_0::LINKED_ITEM_APPEND_CONTRACT)
                if is_private_owner(raw, account)
                    && graph_8_0::linked_item_page_readback(raw).is_some() => {}
            Some(UPDATE_INDEPENDENT_ROLE_PAIR_CONTRACT)
                if is_private_owner(raw, account)
                    && graph_8_0::independent_role_pairs_readback(raw) == Some(true) => {}
            Some(EXPAND_INDEPENDENT_ROLE_CONTRACT)
                if is_private_owner(raw, account)
                    && (graph_8_0::independent_role_pairs_readback(raw) == Some(true)
                        || graph_8_0::independent_role_expansion_readback(raw) == Some(true)) => {}
            Some(UPDATE_PATTERN_PAIR_CONTRACT)
                if is_private_owner(raw, account)
                    && graph_8_0::pattern_graph_and_item_readback(raw) == Some(true) => {}
            Some(UPDATE_PATTERN_CARDS_CONTRACT | UPDATE_PATTERN_LLD_CARD_CONTRACT)
                if is_private_owner(raw, account)
                    && graph_8_0::pattern_graph_and_cards_readback(raw) == Some(true) => {}
            Some(graph_8_0::HOST_EXPANSION_CONTRACT)
                if is_private_owner(raw, account)
                    && graph_8_0::graph_and_items_composition_readback(raw) == Some(true) => {}
            Some(
                APPEND_GRAPH_AND_ITEM_PAGE_CONTRACT
                | APPEND_GRAPH_AND_ITEM_CONTRACT
                | APPEND_PATTERN_PAIR_PAGE_CONTRACT
                | APPEND_PATTERN_PAIR_CONTRACT
                | APPEND_DIRECT_LLD_ITEM_PAGE_CONTRACT
                | APPEND_DIRECT_LLD_ITEM_CONTRACT
                | graph_8_0::DIRECT_ITEM_APPEND_CONTRACT
                | APPEND_PATTERN_CARDS_PAGE_CONTRACT
                | APPEND_PATTERN_CARDS_CONTRACT,
            ) => mixed_append_target(raw, account).ok_or_else(unverified)?,
            Some(
                UPDATE_GRAPH_AND_ITEM_LABELS_CONTRACT
                | UPDATE_GRAPH_AND_ITEM_REFERENCES_CONTRACT
                | UPDATE_DIRECT_LLD_ITEM_CONTRACT,
            ) if is_private_owner(raw, account)
                && graph_8_0::graph_and_item_readback(raw) == Some(true) => {}
            Some(
                UPDATE_GRAPH_AND_ITEMS_COMPOSITION_LABELS_CONTRACT
                | UPDATE_GRAPH_AND_ITEMS_COMPOSITION_REFERENCES_CONTRACT
                | UPDATE_GRAPH_AND_ITEMS_DETAIL_LABELS_CONTRACT
                | UPDATE_GRAPH_AND_ITEMS_DETAIL_REFERENCES_CONTRACT,
            ) if is_private_owner(raw, account)
                && graph_8_0::graph_and_items_composition_readback(raw) == Some(true) => {}
            Some(_) => return Err(unverified()),
            None => supported_target(raw, account).ok_or_else(unverified)?,
        }
        let linked_change = match mixed_contract {
            Some(UPDATE_GRAPH_AND_ITEM_REFERENCES_CONTRACT) => LinkedWidgetChange::PairReferences,
            Some(UPDATE_DIRECT_LLD_ITEM_CONTRACT) => LinkedWidgetChange::LldItemReference,
            Some(
                UPDATE_GRAPH_AND_ITEMS_COMPOSITION_REFERENCES_CONTRACT
                | UPDATE_GRAPH_AND_ITEMS_DETAIL_REFERENCES_CONTRACT,
            ) => LinkedWidgetChange::CompositionReferences,
            _ => LinkedWidgetChange::Labels,
        };
        let mutation = match mixed_contract {
            Some(UPDATE_GRAPH_AND_ITEM_LABELS_CONTRACT) => {
                let (PortableGraphChange::UpdateGraphLabels { pages }, [graph]) =
                    (change, graphs.as_slice())
                else {
                    return Err(unverified());
                };
                make_linked_widget_change(&target, graph, &pages, LinkedWidgetChange::Labels)
                    .or_else(|| {
                        make_linked_widget_change(
                            &target,
                            graph,
                            &pages,
                            LinkedWidgetChange::PairPresentation,
                        )
                    })
            }
            Some(
                UPDATE_INDEPENDENT_ROLE_PAIR_CONTRACT
                | EXPAND_INDEPENDENT_ROLE_CONTRACT
                | UPDATE_PATTERN_PAIR_CONTRACT
                | UPDATE_PATTERN_CARDS_CONTRACT
                | UPDATE_PATTERN_LLD_CARD_CONTRACT,
            ) => {
                let (PortableGraphChange::UpdateGraphLabels { pages }, [graph]) =
                    (change, graphs.as_slice())
                else {
                    return Err(unverified());
                };
                if mixed_contract == Some(UPDATE_PATTERN_PAIR_CONTRACT) {
                    composition::rename_pattern_companion(&target, graph, &pages).or_else(|| {
                        make_linked_widget_change(
                            &target,
                            graph,
                            &pages,
                            LinkedWidgetChange::PatternExpression,
                        )
                    })
                } else if matches!(
                    mixed_contract,
                    Some(UPDATE_PATTERN_CARDS_CONTRACT | UPDATE_PATTERN_LLD_CARD_CONTRACT)
                ) {
                    make_linked_widget_change(
                        &target,
                        graph,
                        &pages,
                        LinkedWidgetChange::PatternCardExpressions,
                    )
                } else if mixed_contract == Some(EXPAND_INDEPENDENT_ROLE_CONTRACT) {
                    composition::expand_independent_role(&target, graph, pages)
                } else {
                    composition::replace_independent_role_host(&target, graph, pages)
                }
            }
            _ => make_change(&target, &graphs, change, scope, linked_change),
        };
        let (params, raw, readback) = mutation.ok_or_else(|| shape("target"))?;
        let previous_mixed_sources = match linked_change {
            LinkedWidgetChange::LldItemReference => Some(
                mixed_proof
                    .ok_or_else(unverified)?
                    .verify_lld_item_replacement(self, target.raw_api_document())
                    .await
                    .ok_or_else(unverified)?,
            ),
            LinkedWidgetChange::PairReferences => Some(
                mixed_proof
                    .ok_or_else(unverified)?
                    .verify_mixed_replacement(self, target.raw_api_document())
                    .await
                    .ok_or_else(unverified)?,
            ),
            LinkedWidgetChange::CompositionReferences => Some(
                mixed_proof
                    .ok_or_else(unverified)?
                    .verify_mixed_composition_replacement(self, target.raw_api_document(), &raw)
                    .await
                    .ok_or_else(unverified)?,
            ),
            LinkedWidgetChange::Labels
                if readback == PortableUpdateReadback::UpdatedPatternExpression =>
            {
                Some(
                    mixed_proof
                        .ok_or_else(unverified)?
                        .verify_pattern_expression_base(self, target.raw_api_document())
                        .await
                        .ok_or_else(unverified)?,
                )
            }
            LinkedWidgetChange::Labels
                if mixed_contract == Some(graph_8_0::HOST_EXPANSION_CONTRACT) =>
            {
                Some(
                    mixed_proof
                        .ok_or_else(unverified)?
                        .verify_expansion_base(self, target.raw_api_document())
                        .await
                        .ok_or_else(unverified)?,
                )
            }
            LinkedWidgetChange::Labels
                if mixed_contract == Some(EXPAND_INDEPENDENT_ROLE_CONTRACT) =>
            {
                Some(
                    mixed_proof
                        .ok_or_else(unverified)?
                        .verify_independent_expansion_base(self, target.raw_api_document())
                        .await
                        .ok_or_else(unverified)?,
                )
            }
            LinkedWidgetChange::Labels
                if mixed_contract == Some(UPDATE_INDEPENDENT_ROLE_PAIR_CONTRACT) =>
            {
                Some(
                    mixed_proof
                        .ok_or_else(unverified)?
                        .verify_independent_role_replacement(self, target.raw_api_document())
                        .await
                        .ok_or_else(unverified)?,
                )
            }
            LinkedWidgetChange::Labels
                if readback == PortableUpdateReadback::UpdatedGraph
                    && matches!(scope, Some(PortableUpdateSources::Ordinary)) =>
            {
                Some(
                    graph_8_0::GraphEvidence::ordinary_update_base(self, target.raw_api_document())
                        .await
                        .ok_or_else(unverified)?,
                )
            }
            LinkedWidgetChange::Labels => None,
            LinkedWidgetChange::PatternExpression
            | LinkedWidgetChange::PatternCardExpressions
            | LinkedWidgetChange::PairPresentation => {
                return Err(unverified());
            }
        };
        let mut differences = differences(target.raw_api_document(), &raw, &readback)
            .ok_or_else(|| shape("target"))?;
        if let PortableUpdateReadback::AddedReferencePage { page, .. } = readback {
            let before = &graphs[0].create_params["pages"][0];
            let after = &raw["pages"][page];
            reference_page::add_rewrite_differences(before, after, &mut differences)
                .ok_or_else(|| shape("target"))?;
        }
        let repeats_append = repeats_append(target.raw_api_document(), &raw, &readback)
            .ok_or_else(|| shape("target"))?;
        let candidate = VersionedDashboardSnapshot::from_adapter_raw(
            target.connection_id().to_owned(),
            target.server_version().clone(),
            raw,
        )
        .map_err(|_| shape("target"))?;
        let expected = readback
            .fingerprint(&candidate)
            .ok_or_else(|| shape("target"))?;
        if readback.fingerprint(&target).as_deref() == Some(&expected) {
            return Err(shape("target"));
        }
        Ok(VerifiedPortableUpdate {
            target,
            graphs,
            params,
            expected,
            readback,
            differences,
            repeats_append,
            access: None,
            previous_mixed_sources,
            fixed_clock_append: None,
        })
    }

    pub async fn publish_verified_portable_update(
        &self,
        update: &VerifiedPortableUpdate,
        before_send: impl FnOnce() -> bool + Send,
    ) -> DashboardPublishOutcome {
        use DashboardPublishOutcome::*;
        let target = &update.target;
        let fixed = update.readback == PortableUpdateReadback::UpdatedFixedGlobalViewGraph;
        let fixed_with_clock = fixed
            && target.raw_api_document()["pages"]
                .as_array()
                .is_some_and(|pages| pages.len() == 2);
        let append = update.readback == PortableUpdateReadback::AppendedFixedGlobalViewClockPage;
        if (fixed && (!self.portable_fixed_update_contract_ready() || update.graphs.len() != 2))
            || (append
                && (!self.portable_fixed_clock_append_contract_ready()
                    || update.fixed_clock_append.is_none()
                    || !update.graphs.is_empty()))
            || (!fixed && !append && target.check_portable_update_scope().is_err())
            || !self
                .portable_target_is_editable(target.dashboard_id())
                .await
        {
            return FailedBeforeSend;
        }
        let context = self.publication_context();
        if let Some(proof) = &update.fixed_clock_append
            && !proof.recheck(self).await
        {
            return FailedBeforeSend;
        }
        if let Some(access) = &update.access
            && (access.authority != context.binding_fingerprint()
                || !context.is_live_authenticated()
                || !access.verified.recheck(self.reader()).await)
        {
            return FailedBeforeSend;
        }
        for graph in &update.graphs {
            if fixed {
                if graph.authority_fingerprint() != context.binding_fingerprint()
                    || !fixed_global_view::recheck_sources(graph, self.reader(), fixed_with_clock)
                        .await
                {
                    return FailedBeforeSend;
                }
                continue;
            }
            let Some(proof) = &graph.scoped_graph else {
                return FailedBeforeSend;
            };
            if graph.authority_fingerprint() != context.binding_fingerprint()
                || !proof.recheck(self).await
            {
                return FailedBeforeSend;
            }
        }
        if let Some(previous) = &update.previous_mixed_sources
            && !previous.recheck(self).await
        {
            return FailedBeforeSend;
        }
        if matches!(
            update.readback,
            PortableUpdateReadback::UpdatedLinkedPeriod
                | PortableUpdateReadback::UpdatedFixedGlobalViewGraph
                | PortableUpdateReadback::AppendedFixedGlobalViewClockPage
                | PortableUpdateReadback::UpdatedGraph
                | PortableUpdateReadback::UpdatedOrdinaryLinkedGraph
        ) && !self
            .portable_target_is_editable(target.dashboard_id())
            .await
        {
            return FailedBeforeSend;
        }
        let read = async || {
            self.reader()
                .dashboard_snapshot(target.connection_id(), target.dashboard_id())
                .await
        };
        let matches_target = |current: &VersionedDashboardSnapshot| {
            if append {
                return fixed_global_view::fingerprint(target).is_some_and(|expected| {
                    fixed_global_view::fingerprint(current).as_deref() == Some(&expected)
                });
            }
            if fixed || update.readback == PortableUpdateReadback::UpdatedOrdinaryLinkedGraph {
                return update.readback.fingerprint(target).is_some_and(|expected| {
                    update.readback.matches_fingerprint(current, &expected)
                });
            }
            current.fingerprint() == target.fingerprint()
        };
        match read().await {
            Ok(Some(current))
                if (fixed || append || current.check_portable_update_scope().is_ok())
                    && matches_target(&current) => {}
            Ok(_) => return Conflict,
            Err(_) => return FailedBeforeSend,
        }
        if update
            .access
            .as_ref()
            .is_some_and(|access| access.attempted.swap(true, Ordering::AcqRel))
            || update
                .fixed_clock_append
                .as_ref()
                .is_some_and(|proof| !proof.reserve_send())
            || !update.graphs.iter().all(|graph| {
                if fixed {
                    return fixed_global_view::reserve_send(graph);
                }
                graph
                    .scoped_graph
                    .as_ref()
                    .is_some_and(graph_8_0::ScopedGraphCreate::reserve_send)
            })
            || !before_send()
        {
            return FailedBeforeSend;
        }
        let session = self.session();
        let response = session
            .transport
            .write::<Value>(
                WriteMethod::DashboardUpdate,
                update.params.clone(),
                &session.token,
                &self.grant,
            )
            .await;
        let acknowledged = match response {
            Ok(body) => body["dashboardids"]
                .as_array()
                .is_some_and(|ids| ids == &[json!(target.dashboard_id())]),
            Err(ZabbixError::Api { .. }) => return FailedAfterResponse,
            Err(_) => false,
        };
        if matches!(self.reader().matches_live_version().await, Ok(true))
            && let Ok(Some(after)) = read().await
            && update
                .readback
                .matches_fingerprint(&after, update.expected_fingerprint())
        {
            if acknowledged {
                Verified
            } else {
                ReconciledVerified
            }
        } else if acknowledged {
            FailedAfterResponse
        } else {
            UnknownOutcome
        }
    }
}
