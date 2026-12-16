// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use zdashstitch_core::formats::DashboardRotation;

use super::{
    CreateRejection, CreateRejectionCode, CreateRequirements, ReadWriteGateway,
    VerifiedDashboardCreate, WIDGET_KEYS, ZabbixVersion, content_fingerprint,
    content_fingerprint_with_domain, is_valid_dashboard_name, shape, text,
};
use crate::{LOOKUP_BATCH, ReadMethod, ReadOnlyGateway, is_zabbix_id};

mod copied_pair;
pub(super) mod dynamic_group;
pub use dynamic_group::{ConfirmedGraphOverlays, ConfirmedPatternDataset};
mod graph_and_repeated_items;
pub(super) mod linked_period;
pub use linked_period::ConfirmedGraphLldRow;
pub(super) mod ordinary_linked;
mod pattern_cards;
pub(crate) mod patterns;
mod repeated_item;
pub(super) mod shared_growth;
pub(super) mod shared_mixed;

pub(super) use graph_and_repeated_items::full_sharing_readback_fingerprint as graph_and_repeated_items_full_sharing_fingerprint;
pub(super) fn repeated_growth_readback(document: &Value) -> Option<()> {
    graph_and_repeated_items::Sources::growth(document, true).map(|_| ())
}
pub(super) use graph_and_repeated_items::readback_fingerprint as graph_and_repeated_items_readback_fingerprint;
pub(super) use repeated_item::readback_fingerprint as repeated_item_readback_fingerprint;

pub(super) fn copied_graphs_readback_fingerprint(document: &Value) -> Option<String> {
    let widgets = split_graph_documents(document)?;
    let composition = match document["pages"].as_array()?.len() {
        1 => copied_pair::Composition::for_widget_count(widgets.len())?,
        2 => {
            let clock = copied_pair::Composition::GraphItemAndClocks;
            if clock.sources(document, &widgets, true).is_some() {
                return clock.fingerprint(document);
            }
            copied_pair::Composition::PairAndItemsTwoPages
        }
        3 => copied_pair::Composition::PairAndItemsThreePages,
        _ => return None,
    };
    composition.sources(document, &widgets, true)?;
    composition.fingerprint(document)
}

pub(super) fn copied_clock_readback_fingerprint(document: &Value) -> Option<String> {
    let composition = copied_pair::Composition::GraphItemAndClocks;
    composition.sources(document, &split_graph_documents(document)?, true)?;
    composition.fingerprint(document)
}

pub(super) const CONTRACT: &str = "create_portable_graph_8_0_0";
const GRAPH_AND_ITEM_CONTRACT: &str = "create_portable_graph_and_item_8_0_0";
const PATTERN_GRAPH_AND_ITEM_CONTRACT: &str = "create_portable_pattern_graph_and_item_8_0_0";
const GRAPH_AND_LLD_ITEM_CONTRACT: &str = "create_portable_graph_and_lld_item_8_0_0";
const INDEPENDENT_ROLE_PAIRS_CONTRACT: &str = "create_portable_independent_role_pairs_8_0_0";
const GRAPH_AND_ITEMS_COMPOSITION_CONTRACT: &str =
    "create_portable_graph_and_items_composition_8_0_0";
const GRAPH_AND_ITEMS_DETAIL_CONTRACT: &str = "create_portable_graph_and_items_detail_8_0_0";
pub(super) const HOST_EXPANSION_CONTRACT: &str = "expand_portable_graph_and_items_hosts_8_0_0";
pub(super) const DIRECT_ITEM_APPEND_CONTRACT: &str = "append_portable_direct_item_8_0_0";
pub(super) const LINKED_ITEM_APPEND_CONTRACT: &str = "append_item_to_linked_mixed_page_8_0_0";
const ROTATION_CONTRACT: &str = "create_portable_graph_dashboard_rotation_8_0_0";
pub(super) const PAGE_PERIOD_CONTRACT: &str = "create_or_append_portable_graph_page_period_8_0_0";
pub const MAX_PORTABLE_GRAPH_PAGES: usize = 50;

pub(super) const fn exact_version(version: &ZabbixVersion) -> bool {
    version.major == 8 && version.minor == 0 && version.patch == 0
}

#[derive(Eq, PartialEq)]
struct Inputs {
    roleid: String,
    items: Vec<Value>,
    hosts: Vec<Value>,
    discovered_origins: Vec<(String, String)>,
}

#[derive(Clone, Copy)]
enum GraphCreateRole {
    Admin,
    SuperAdmin,
}

impl GraphCreateRole {
    async fn read(self, reader: &ReadOnlyGateway) -> crate::Result<Option<String>> {
        match self {
            Self::Admin => reader.eight_zero_update_role().await,
            Self::SuperAdmin => reader.eight_zero_pattern_create_role().await,
        }
    }
}

pub(super) struct ScopedGraphCreate {
    evidence: Vec<GraphEvidence>,
    widget_count: usize,
    pub(super) nondefault_rotation: bool,
    reference_append: bool,
    attempted: AtomicBool,
}

pub(super) struct GraphEvidence {
    sources: GraphSources,
    inputs: GraphInputs,
}

#[derive(Clone, Copy)]
pub(super) enum PortableUpdateSources {
    Ordinary,
    ThreeOrdinary,
    Discovered,
    PatternColor(&'static str),
}

impl ScopedGraphCreate {
    pub(super) fn role_id(&self) -> &str {
        self.evidence[0].inputs.role_id()
    }

    pub(super) fn proves_two_ordinary_rows(&self, fields: &[Value]) -> bool {
        fields.len() == 5
            && graph_item_ids(fields).is_some_and(|ids| {
                ids.len() == 2
                    && self.evidence.iter().any(|evidence| {
                        matches!((&evidence.sources, &evidence.inputs),
                        (GraphSources::Explicit(expected), GraphInputs::Explicit(inputs))
                        if expected == &ids && inputs.discovered_origins.is_empty())
                    })
            })
    }

    pub(super) fn portable_update_sources(
        &self,
        field_count: usize,
    ) -> Option<PortableUpdateSources> {
        if self.widget_count != 1 {
            return None;
        }
        let evidence = self.evidence.first()?;
        match (&evidence.sources, &evidence.inputs) {
            (
                GraphSources::Explicit(_) | GraphSources::OrdinaryExplicit(_),
                GraphInputs::Explicit(inputs),
            ) if inputs.discovered_origins.is_empty() => Some(PortableUpdateSources::Ordinary),
            (GraphSources::Explicit(items), GraphInputs::Explicit(inputs))
                if field_count == 5 && items.len() == 2 =>
            {
                match inputs.discovered_origins.len() {
                    2 => Some(PortableUpdateSources::Discovered),
                    _ => None,
                }
            }
            (GraphSources::Patterns(_), GraphInputs::Patterns(_))
                if matches!(field_count, 5 | 6 | 10 | 12) =>
            {
                Some(PortableUpdateSources::PatternColor("ds.0.color"))
            }
            (GraphSources::PairedPatterns(_), GraphInputs::PairedPatterns(_))
                if field_count == 12 =>
            {
                Some(PortableUpdateSources::PatternColor("ds.1.color"))
            }
            (
                GraphSources::Mixed {
                    pattern_dataset, ..
                },
                GraphInputs::Mixed(..),
            ) if field_count == 11 => Some(PortableUpdateSources::PatternColor(
                if *pattern_dataset == 0 {
                    "ds.0.color"
                } else {
                    "ds.1.color"
                },
            )),
            _ => None,
        }
    }

    pub(super) async fn recheck(&self, client: &ReadWriteGateway) -> bool {
        for evidence in &self.evidence {
            if !evidence.recheck(client).await {
                return false;
            }
        }
        true
    }

    pub(super) fn contract(&self) -> &'static str {
        if self.nondefault_rotation {
            ROTATION_CONTRACT
        } else if self.is_graph_and_lld_item() {
            GRAPH_AND_LLD_ITEM_CONTRACT
        } else if self.pattern_cards_have_lld_item() {
            pattern_cards::CREATE_LLD_CONTRACT
        } else if self.widget_count == 1
            || self.is_ordinary_linked_create()
            || self.is_copied_graph_create()
            || self.is_graph_and_item()
            || self.is_pattern_graph_and_item()
            || self.is_pattern_graph_and_cards()
            || self.is_graph_and_items_composition()
            || self.is_host_expansion()
            || self.is_linked_item_append()
            || self.is_independent_role_pairs()
            || self.is_independent_role_expansion()
            || self.is_repeated_item_create()
        {
            self.evidence[0].sources.contract()
        } else {
            "create_portable_graph_composition_8_0_0"
        }
    }

    pub(super) fn is_graph_and_item(&self) -> bool {
        matches!(self.evidence.as_slice(), [evidence]
            if matches!((&evidence.sources, &evidence.inputs),
                (GraphSources::GraphAndItem { .. }, GraphInputs::Explicit(inputs))
                    if inputs.discovered_origins.is_empty()))
    }

    pub(super) fn is_appearance_create(&self) -> bool {
        matches!(self.evidence.as_slice(), [proof] if matches!(proof.sources, GraphSources::ExplicitAppearance(..)))
    }

    pub(super) fn is_copied_graph_create(&self) -> bool {
        matches!(self.evidence.as_slice(), [proof] if matches!(
            proof.sources, GraphSources::CopiedGraphs(_) | GraphSources::LinkedPeriod(_)))
    }

    pub(super) fn is_ordinary_linked_create(&self) -> bool {
        matches!(self.evidence.as_slice(), [proof]
            if matches!(proof.sources, GraphSources::OrdinaryLinked(_)))
    }

    pub(super) fn is_dynamic_group_create(&self) -> bool {
        matches!(self.evidence.as_slice(), [proof] if matches!(proof.sources, GraphSources::DynamicGroup(_)))
    }

    pub(super) fn is_repeated_item_create(&self) -> bool {
        matches!(self.evidence.as_slice(), [proof]
            if matches!(proof.sources,
                GraphSources::RepeatedItems(_) | GraphSources::GraphAndRepeatedItems(_) | GraphSources::SharedMixed(_)))
    }

    pub(super) fn is_graph_and_repeated_items(&self) -> bool {
        matches!(self.evidence.as_slice(), [proof]
            if matches!(proof.sources, GraphSources::GraphAndRepeatedItems(_)))
    }

    pub(super) fn is_pattern_graph_and_item(&self) -> bool {
        matches!(self.evidence.as_slice(), [evidence]
            if matches!(evidence.sources, GraphSources::PatternGraphAndItem { .. }))
    }

    pub(super) fn is_pattern_graph_and_cards(&self) -> bool {
        matches!(self.evidence.as_slice(), [evidence]
            if matches!(evidence.sources, GraphSources::PatternGraphAndCards(_)))
    }

    pub(super) fn pattern_cards_have_lld_item(&self) -> bool {
        matches!(self.evidence.as_slice(), [evidence]
            if matches!(&evidence.inputs, GraphInputs::PatternCards(inputs) if inputs.has_lld_card()))
    }

    pub(super) async fn verify_pattern_expression_base(
        &self,
        client: &ReadWriteGateway,
        before: &Value,
    ) -> Option<GraphEvidence> {
        let [evidence] = self.evidence.as_slice() else {
            return None;
        };
        let widgets = split_graph_documents(before)?;
        let sources = if self.is_pattern_graph_and_cards() {
            pattern_cards::PatternCards::from_document(before, &widgets, true)
                .map(GraphSources::PatternGraphAndCards)?
        } else {
            pattern_graph_and_item_sources(before, &widgets, true)?
        };
        let inputs = sources.read_inputs(client).await.ok()??;
        let proven = match (&sources, &evidence.sources, &inputs, &evidence.inputs) {
            (
                GraphSources::PatternGraphAndItem { .. },
                GraphSources::PatternGraphAndItem { .. },
                GraphInputs::Mixed(previous_item, previous_pattern),
                GraphInputs::Mixed(next_item, next_pattern),
            ) => previous_item == next_item && previous_pattern.has_same_hosts(next_pattern),
            (
                GraphSources::PatternGraphAndCards(before),
                GraphSources::PatternGraphAndCards(after),
                GraphInputs::PatternCards(previous),
                GraphInputs::PatternCards(next),
            ) => pattern_cards::permits_expression_edit(before, after, previous, next),
            _ => false,
        };
        proven.then_some(GraphEvidence { sources, inputs })
    }

    pub(super) fn is_graph_and_lld_item(&self) -> bool {
        matches!(self.evidence.as_slice(), [evidence]
            if matches!((&evidence.sources, &evidence.inputs),
                (GraphSources::GraphAndItem { .. }, GraphInputs::Explicit(inputs))
                    if inputs.discovered_origins.len() == 1))
    }

    pub(super) fn is_special_mixed_pair(&self) -> bool {
        self.is_pattern_graph_and_item()
            || self.is_pattern_graph_and_cards()
            || self.is_graph_and_lld_item()
    }

    pub(super) fn is_graph_and_items_composition(&self) -> bool {
        self.composition_has_details_item().is_some()
    }

    pub(super) fn is_host_expansion(&self) -> bool {
        matches!(self.evidence.as_slice(), [evidence]
            if matches!(evidence.sources, GraphSources::ExpandedGraphAndItems { .. }))
    }

    pub(super) fn is_linked_item_append(&self) -> bool {
        matches!(self.evidence.as_slice(), [evidence]
            if matches!(evidence.sources, GraphSources::LinkedItemAppend { .. }))
    }

    pub(super) fn is_direct_item_append(&self) -> bool {
        matches!(self.evidence.as_slice(), [evidence]
            if matches!(evidence.sources, GraphSources::DirectItemAppend(_)))
    }

    pub(super) fn is_update_only(&self) -> bool {
        self.is_host_expansion()
            || self.is_independent_role_expansion()
            || self.is_linked_item_append()
            || self.is_direct_item_append()
            || self.is_reference_append()
            || matches!(self.evidence.as_slice(), [proof]
                if matches!(&proof.sources, GraphSources::LinkedPeriod(sources) if sources.is_growth_proposal()))
    }

    pub(super) fn is_reference_append(&self) -> bool {
        self.reference_append
    }

    pub(super) fn is_independent_role_expansion(&self) -> bool {
        matches!(self.evidence.as_slice(), [evidence]
            if matches!(evidence.sources, GraphSources::IndependentRoleExpansion(_)))
    }

    pub(super) async fn verify_independent_expansion_base(
        &self,
        client: &ReadWriteGateway,
        before: &Value,
    ) -> Option<GraphEvidence> {
        let [evidence] = self.evidence.as_slice() else {
            return None;
        };
        let (
            GraphSources::IndependentRoleExpansion(wanted),
            GraphInputs::IndependentRoleExpansion(new, expected_roots),
        ) = (&evidence.sources, &evidence.inputs)
        else {
            return None;
        };
        let documents = split_graph_documents(before)?;
        let (sources, old) = if let Some(GraphSources::IndependentRolePairs(old)) =
            independent_role_sources(before, &documents, true)
        {
            (
                GraphSources::IndependentRolePairs(old.clone()),
                old.map(Vec::from),
            )
        } else if let Some(GraphSources::IndependentRoleExpansion(old)) =
            independent_role_expansion_sources(before, &documents, true)
        {
            (GraphSources::IndependentRoleExpansion(old.clone()), old)
        } else {
            return None;
        };
        let changed = (0..2)
            .filter(|&i| wanted[i].len() != old[i].len())
            .collect::<Vec<_>>();
        let [page] = changed.as_slice() else {
            return None;
        };
        if old[*page].len() != 2
            || wanted[*page].len() != 3
            || !(0..2).all(|i| wanted[i].starts_with(&old[i]))
        {
            return None;
        }
        let inputs = sources.read_inputs(client).await.ok()??;
        let (previous, roots) = match &inputs {
            GraphInputs::IndependentRolePairs(previous, roots) => (previous, roots),
            GraphInputs::IndependentRoleExpansion(previous, roots)
                if roots.third[1 - *page] == expected_roots.third[1 - *page] =>
            {
                (previous, &roots.base)
            }
            _ => return None,
        };
        (roots == &expected_roots.base
            && previous.roleid == new.roleid
            && previous.items.iter().all(|item| new.items.contains(item))
            && previous.hosts.iter().all(|host| new.hosts.contains(host)))
        .then_some(GraphEvidence { sources, inputs })
    }

    pub(super) fn is_independent_role_pairs(&self) -> bool {
        matches!(self.evidence.as_slice(), [evidence]
            if matches!(evidence.sources, GraphSources::IndependentRolePairs(_)))
    }

    pub(super) async fn verify_independent_role_replacement(
        &self,
        client: &ReadWriteGateway,
        before: &Value,
    ) -> Option<GraphEvidence> {
        let [evidence] = self.evidence.as_slice() else {
            return None;
        };
        let (
            GraphSources::IndependentRolePairs(wanted),
            GraphInputs::IndependentRolePairs(new, expected_roots),
        ) = (&evidence.sources, &evidence.inputs)
        else {
            return None;
        };
        let GraphSources::IndependentRolePairs(old) =
            independent_role_sources(before, &split_graph_documents(before)?, true)?
        else {
            return None;
        };
        let page = replaced_independent_role(&old, wanted)?;
        let replaced_item = old[page][0].clone();
        let sources = GraphSources::IndependentRolePairPredecessor {
            pages: old,
            replaced_item: replaced_item.clone(),
        };
        let inputs = sources.read_inputs(client).await.ok().flatten()?;
        let GraphInputs::IndependentRolePairs(old_inputs, roots) = &inputs else {
            return None;
        };
        let source = item_row(old_inputs, &replaced_item)?;
        let target = item_row(new, &wanted[page][0])?;
        (roots == expected_roots
            && old_inputs.roleid == new.roleid
            && source["hostid"] != target["hostid"]
            && same_item_definition(source, target)?)
        .then_some(GraphEvidence { sources, inputs })
    }

    pub(super) async fn verify_expansion_base(
        &self,
        client: &ReadWriteGateway,
        before: &Value,
    ) -> Option<GraphEvidence> {
        let [evidence] = self.evidence.as_slice() else {
            return None;
        };
        let sources = mixed_composition_readback_sources(before)?;
        let GraphSources::GraphAndItemsComposition {
            graphs: old_graphs,
            items: old_items,
            details_item: None,
        } = &sources
        else {
            return None;
        };
        let GraphSources::ExpandedGraphAndItems { graphs, items } = &evidence.sources else {
            return None;
        };
        if !old_graphs
            .iter()
            .zip(graphs)
            .all(|(old, new)| old[..] == new[..2])
            || !old_items.iter().all(|item| items[..2].contains(item))
        {
            return None;
        }
        let inputs = sources.read_inputs(client).await.ok()??;
        let (GraphInputs::Explicit(old), GraphInputs::Explicit(new)) = (&inputs, &evidence.inputs)
        else {
            return None;
        };
        (old.roleid == new.roleid
            && old.hosts.iter().all(|host| new.hosts.contains(host))
            && old.items.iter().all(|item| new.items.contains(item)))
        .then_some(GraphEvidence { sources, inputs })
    }

    pub(super) fn composition_has_details_item(&self) -> Option<bool> {
        let [evidence] = self.evidence.as_slice() else {
            return None;
        };
        let GraphSources::GraphAndItemsComposition { details_item, .. } = &evidence.sources else {
            return None;
        };
        Some(details_item.is_some())
    }

    pub(super) fn same_mixed_sources(&self, raw: &Value) -> bool {
        matches!(self.evidence.as_slice(), [evidence]
            if mixed_readback_sources(raw).as_ref() == Some(&evidence.sources))
    }

    pub(super) fn same_mixed_pair_evidence(&self, other: &Self) -> bool {
        matches!((self.evidence.as_slice(), other.evidence.as_slice()), ([left], [right])
            if matches!(left.sources, GraphSources::GraphAndItem { .. })
                && left.sources == right.sources && left.inputs == right.inputs)
    }

    pub(super) fn same_mixed_composition_sources(&self, raw: &Value) -> bool {
        let [evidence] = self.evidence.as_slice() else {
            return false;
        };
        let GraphSources::GraphAndItemsComposition {
            graphs: after,
            items: new_items,
            details_item: new_details_item,
        } = &evidence.sources
        else {
            return false;
        };
        matches!(mixed_composition_readback_sources(raw),
            Some(GraphSources::GraphAndItemsComposition { graphs, items, details_item })
                if graphs == *after && details_item == *new_details_item
                    && items.iter().all(|item| new_items.contains(item)))
    }

    pub(super) async fn verify_mixed_replacement(
        &self,
        client: &ReadWriteGateway,
        raw: &Value,
    ) -> Option<GraphEvidence> {
        let [evidence] = self.evidence.as_slice() else {
            return None;
        };
        let sources = mixed_readback_sources(raw)?;
        let GraphSources::GraphAndItem {
            graph: before,
            item: old_item,
        } = &sources
        else {
            return None;
        };
        let GraphSources::GraphAndItem {
            graph: after,
            item: new_item,
        } = &evidence.sources
        else {
            return None;
        };
        if before[0] != after[0] || before[1] == after[1] || old_item == new_item {
            return None;
        }
        let inputs = sources.read_inputs(client).await.ok()??;
        let (GraphInputs::Explicit(old_inputs), GraphInputs::Explicit(new_inputs)) =
            (&inputs, &evidence.inputs)
        else {
            return None;
        };
        (inputs.role_id() == evidence.inputs.role_id()
            && old_inputs.discovered_origins.is_empty()
            && item_host(old_inputs, &before[1])? == item_host(new_inputs, &after[1])?
            && item_host(old_inputs, old_item)? == item_host(new_inputs, new_item)?)
        .then_some(GraphEvidence { sources, inputs })
    }

    pub(super) async fn verify_lld_item_replacement(
        &self,
        client: &ReadWriteGateway,
        raw: &Value,
    ) -> Option<GraphEvidence> {
        let [evidence] = self.evidence.as_slice() else {
            return None;
        };
        let sources = mixed_readback_sources(raw)?;
        let GraphSources::GraphAndItem {
            graph: before,
            item: old_id,
        } = &sources
        else {
            return None;
        };
        let (
            GraphSources::GraphAndItem {
                graph: after,
                item: new_id,
            },
            GraphInputs::Explicit(new),
        ) = (&evidence.sources, &evidence.inputs)
        else {
            return None;
        };
        if before != after || old_id == new_id {
            return None;
        }
        let inputs = sources.read_inputs(client).await.ok()??;
        let GraphInputs::Explicit(old) = &inputs else {
            return None;
        };
        let old_item = item_row(old, old_id)?;
        let new_item = item_row(new, new_id)?;
        (old.roleid == new.roleid
            && old.discovered_origins.len() == 1
            && old.discovered_origins == new.discovered_origins
            && old_item["hostid"] == new_item["hostid"]
            && ["parent_itemid", "key_", "status"].iter().all(|field| {
                old_item["discoveryData"][*field] == new_item["discoveryData"][*field]
            })
            && old_item["value_type"] == new_item["value_type"]
            && old_item["units"] == new_item["units"])
            .then_some(GraphEvidence { sources, inputs })
    }

    pub(super) async fn verify_mixed_composition_replacement(
        &self,
        client: &ReadWriteGateway,
        before: &Value,
        after: &Value,
    ) -> Option<GraphEvidence> {
        let [evidence] = self.evidence.as_slice() else {
            return None;
        };
        let sources = mixed_composition_readback_sources(before)?;
        let GraphSources::GraphAndItemsComposition { details_item, .. } = &sources else {
            return None;
        };
        if self.composition_has_details_item() != Some(details_item.is_some()) {
            return None;
        }
        let inputs = sources.read_inputs(client).await.ok()??;
        let (GraphInputs::Explicit(old_inputs), GraphInputs::Explicit(new_inputs)) =
            (&inputs, &evidence.inputs)
        else {
            return None;
        };
        if inputs.role_id() != evidence.inputs.role_id() {
            return None;
        }
        let mut changes = Vec::new();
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
                if old["widgetid"] != new["widgetid"] {
                    return None;
                }
                for &field in composition_reference_fields(old["type"].as_str()?)? {
                    let old_id = field_value(old["fields"].as_array()?, field, 4)?.as_str()?;
                    let new_id = field_value(new["fields"].as_array()?, field, 4)?.as_str()?;
                    let old_item = item_row(old_inputs, old_id)?;
                    let new_item = item_row(new_inputs, new_id)?;
                    let from_host = old_item["hostid"].as_str()?;
                    let to_host = new_item["hostid"].as_str()?;
                    if from_host != to_host
                        && (old_id == new_id || !same_item_definition(old_item, new_item)?)
                    {
                        return None;
                    }
                    if old_id != new_id {
                        changes.push(CompositionReferenceChange {
                            field,
                            from_host,
                            to_host,
                        });
                    }
                }
            }
        }
        composition_reference_changes_allowed(
            &changes,
            &old_inputs.items,
            &old_inputs.hosts,
            &new_inputs.hosts,
        )
        .then_some(GraphEvidence { sources, inputs })
    }

    pub(super) fn reserve_send(&self) -> bool {
        self.attempted
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

impl GraphEvidence {
    pub(super) async fn ordinary_update_base(
        client: &ReadWriteGateway,
        document: &Value,
    ) -> Option<Self> {
        let fields = widget_fields(document, true, "svggraph")?;
        Self::ordinary_update_fields(client, fields).await
    }

    pub(super) async fn ordinary_update_fields(
        client: &ReadWriteGateway,
        fields: &[Value],
    ) -> Option<Self> {
        Self::ordinary_update_items(client, ordinary_explicit_item_ids(fields)?).await
    }

    pub(super) async fn ordinary_update_items(
        client: &ReadWriteGateway,
        ids: Vec<String>,
    ) -> Option<Self> {
        let sources = GraphSources::OrdinaryExplicit(ids);
        let inputs = sources.read_inputs(client).await.ok()??;
        Some(Self { sources, inputs })
    }

    pub(super) async fn recheck(&self, client: &ReadWriteGateway) -> bool {
        matches!(self.sources.read_inputs(client).await, Ok(Some(inputs)) if inputs == self.inputs)
    }
}

fn item_host<'a>(inputs: &'a Inputs, id: &str) -> Option<&'a str> {
    item_row(inputs, id)?["hostid"].as_str()
}

fn item_row<'a>(inputs: &'a Inputs, id: &str) -> Option<&'a Value> {
    inputs.items.iter().find(|row| row["itemid"] == id)
}

fn same_item_definition(old: &Value, new: &Value) -> Option<bool> {
    Some(
        old["key_"].as_str()? == new["key_"].as_str()?
            && uint(&old["value_type"])? == uint(&new["value_type"])?
            && old["units"].as_str()? == new["units"].as_str()?,
    )
}

struct CompositionReferenceChange<'a> {
    field: &'static str,
    from_host: &'a str,
    to_host: &'a str,
}

fn composition_reference_changes_allowed(
    changes: &[CompositionReferenceChange<'_>],
    old_items: &[Value],
    old_hosts: &[Value],
    new_hosts: &[Value],
) -> bool {
    let transition = changes
        .iter()
        .find(|change| change.from_host != change.to_host);
    let Some(transition) = transition else {
        return !changes.is_empty()
            && changes
                .iter()
                .all(|change| matches!(change.field, "ds.0.itemids.1" | "itemid.0"));
    };
    let affected = old_items
        .iter()
        .filter(|row| row["hostid"] == transition.from_host)
        .count();
    matches!(affected, 3 | 4)
        && changes.len() == affected
        && changes
            .iter()
            .filter(|change| change.field == "itemid.0")
            .count()
            == affected - 2
        && changes
            .iter()
            .filter(|change| matches!(change.field, "ds.0.itemids.0" | "ds.0.itemids.1"))
            .count()
            == 2
        && changes.iter().all(|change| {
            change.from_host == transition.from_host && change.to_host == transition.to_host
        })
        && !old_hosts
            .iter()
            .any(|host| host["hostid"] == transition.to_host)
        && !new_hosts
            .iter()
            .any(|host| host["hostid"] == transition.from_host)
}

#[derive(Eq, PartialEq)]
enum GraphSources {
    DynamicGroup(dynamic_group::Sources),
    LinkedPeriod(linked_period::Sources),
    Explicit(Vec<String>),
    OrdinaryExplicit(Vec<String>),
    OrdinaryLinked(Vec<String>),
    ExplicitAppearance(Vec<String>, GraphAppearance),
    CopiedGraphs(copied_pair::Sources),
    DirectItemAppend(String),
    RepeatedItems(Vec<String>),
    GraphAndRepeatedItems(graph_and_repeated_items::Sources),
    SharedGrowth(shared_growth::Sources),
    SharedMixed(shared_mixed::Sources),
    IndependentRolePairs([[String; 2]; 2]),
    IndependentRoleExpansion([Vec<String>; 2]),
    IndependentRolePairPredecessor {
        pages: [[String; 2]; 2],
        replaced_item: String,
    },
    GraphAndItem {
        graph: [String; 2],
        item: String,
    },
    LinkedItemAppend {
        graph: [String; 2],
        items: Vec<String>,
    },
    PatternGraphAndItem {
        pattern: patterns::PatternSpec,
        item: String,
    },
    PatternGraphAndCards(pattern_cards::PatternCards),
    GraphAndItemsComposition {
        graphs: [[String; 2]; 2],
        items: [String; 2],
        details_item: Option<String>,
    },
    ExpandedGraphAndItems {
        graphs: [[String; 3]; 2],
        items: [String; 3],
    },
    Patterns(patterns::PatternSpec),
    PairedPatterns([patterns::PatternSpec; 2]),
    Mixed {
        explicit: [String; 2],
        patterns: patterns::PatternSpec,
        pattern_dataset: u32,
    },
}

#[derive(Eq, PartialEq)]
enum GraphInputs {
    DynamicGroup(Vec<patterns::PatternInputs>),
    LinkedPeriod(Inputs, Vec<patterns::PatternInputs>),
    Explicit(Inputs),
    CopiedGraphs(Inputs, Vec<Inputs>),
    IndependentRolePairs(Inputs, [(String, String); 2]),
    IndependentRoleExpansion(Inputs, IndependentExpansionRoots),
    Patterns(patterns::PatternInputs),
    PairedPatterns([patterns::PatternInputs; 2]),
    PatternCards(pattern_cards::PatternCardInputs),
    Mixed(Inputs, patterns::PatternInputs),
}

#[derive(Eq, PartialEq)]
struct IndependentExpansionRoots {
    base: [(String, String); 2],
    third: [Option<(String, String)>; 2],
}

impl GraphInputs {
    fn role_id(&self) -> &str {
        match self {
            Self::Explicit(inputs)
            | Self::LinkedPeriod(inputs, _)
            | Self::CopiedGraphs(inputs, _)
            | Self::Mixed(inputs, _)
            | Self::IndependentRolePairs(inputs, _)
            | Self::IndependentRoleExpansion(inputs, _) => &inputs.roleid,
            Self::Patterns(inputs) | Self::PairedPatterns([inputs, _]) => inputs.role_id(),
            Self::DynamicGroup(inputs) => inputs[0].role_id(),
            Self::PatternCards(inputs) => inputs.role_id(),
        }
    }
}

impl GraphSources {
    fn from_document(document: &Value, readback: bool) -> Option<Self> {
        let period = page_display_period(&document["pages"][0])?;
        if period != 0 {
            let fields = widget_fields_with_period(document, readback, "svggraph", period)?;
            let ids = graph_item_ids(fields)?;
            return (fields.len() == 5 && ids.len() == 2).then_some(Self::Explicit(ids));
        }
        let fields = widget_fields(document, readback, "svggraph")?;
        let first = uint(field_value(fields, "ds.0.dataset_type", 0)?)?;
        let second = field_value(fields, "ds.1.dataset_type", 0).and_then(uint);
        match (first, second) {
            (0, Some(1)) => Self::mixed(fields, 1, 0),
            (1, Some(0)) => Self::mixed(fields, 0, 1),
            (1, Some(1)) => Self::paired_patterns(fields),
            (0, _) => graph_item_ids(fields)
                .map(Self::Explicit)
                .or_else(|| ordinary_explicit_item_ids(fields).map(Self::OrdinaryExplicit)),
            (1, None) => patterns::PatternSpec::from_fields(fields, 0).map(Self::Patterns),
            _ => None,
        }
    }

    fn mixed(fields: &[Value], pattern_dataset: u32, explicit_dataset: usize) -> Option<Self> {
        // One plain three-mask data set and one data set of two explicit rows.
        if fields.len() != 11 {
            return None;
        }
        let patterns = plain_three_host_pattern(fields, pattern_dataset)?;
        let explicit: [String; 2] = explicit_dataset_item_ids(fields, explicit_dataset, 2)?
            .try_into()
            .ok()?;
        (explicit[0] != explicit[1]).then_some(Self::Mixed {
            explicit,
            patterns,
            pattern_dataset,
        })
    }

    fn paired_patterns(fields: &[Value]) -> Option<Self> {
        if fields.len() != 12 {
            return None;
        }
        Some(Self::PairedPatterns([
            plain_three_host_pattern(fields, 0)?,
            plain_three_host_pattern(fields, 1)?,
        ]))
    }

    fn contract(&self) -> &'static str {
        match self {
            Self::DynamicGroup(_) => dynamic_group::CONTRACT,
            Self::LinkedPeriod(_) => linked_period::CONTRACT,
            Self::Explicit(_) | Self::OrdinaryExplicit(_) => CONTRACT,
            Self::OrdinaryLinked(_) => ordinary_linked::CONTRACT,
            Self::ExplicitAppearance(_, appearance) => appearance.contract(),
            Self::CopiedGraphs(sources) => sources.composition.contract(),
            Self::DirectItemAppend(_) => DIRECT_ITEM_APPEND_CONTRACT,
            Self::RepeatedItems(_) => repeated_item::CONTRACT,
            Self::GraphAndRepeatedItems(_) => graph_and_repeated_items::CONTRACT,
            Self::SharedGrowth(_) => shared_growth::CONTRACT,
            Self::SharedMixed(_) => shared_mixed::CONTRACT,
            Self::IndependentRolePairs(_) | Self::IndependentRolePairPredecessor { .. } => {
                INDEPENDENT_ROLE_PAIRS_CONTRACT
            }
            Self::IndependentRoleExpansion(_) => HOST_EXPANSION_CONTRACT,
            Self::GraphAndItem { .. } => GRAPH_AND_ITEM_CONTRACT,
            Self::LinkedItemAppend { .. } => LINKED_ITEM_APPEND_CONTRACT,
            Self::PatternGraphAndItem { .. } => PATTERN_GRAPH_AND_ITEM_CONTRACT,
            Self::PatternGraphAndCards(_) => pattern_cards::CREATE_CONTRACT,
            Self::GraphAndItemsComposition {
                details_item: Some(_),
                ..
            } => GRAPH_AND_ITEMS_DETAIL_CONTRACT,
            Self::GraphAndItemsComposition {
                details_item: None, ..
            } => GRAPH_AND_ITEMS_COMPOSITION_CONTRACT,
            Self::ExpandedGraphAndItems { .. } => HOST_EXPANSION_CONTRACT,
            Self::Patterns(_) => "create_portable_graph_patterns_8_0_0",
            Self::PairedPatterns(_) => "create_portable_graph_paired_patterns_8_0_0",
            Self::Mixed { .. } => "create_portable_graph_mixed_8_0_0",
        }
    }

    async fn read_inputs(&self, client: &ReadWriteGateway) -> crate::Result<Option<GraphInputs>> {
        Ok(match self {
            Self::DynamicGroup(sources) => sources
                .read_inputs(client.reader())
                .await?
                .map(GraphInputs::DynamicGroup),
            Self::LinkedPeriod(sources) => sources
                .read_inputs(client)
                .await?
                .map(|(items, masks)| GraphInputs::LinkedPeriod(items, masks)),
            Self::Explicit(ids) => client
                .graph_create_inputs_for_hosts(ids, GraphCreateRole::Admin, 1..=ids.len(), None)
                .await?
                .filter(|inputs| {
                    inputs.discovered_origins.is_empty() || (2..=3).contains(&inputs.hosts.len())
                })
                .map(GraphInputs::Explicit),
            Self::OrdinaryExplicit(ids) | Self::OrdinaryLinked(ids) => client
                .graph_create_inputs_with_discovery_limit(
                    ids,
                    GraphCreateRole::Admin,
                    1..=ids.len(),
                    None,
                    0,
                )
                .await?
                .map(GraphInputs::Explicit),
            Self::ExplicitAppearance(ids, _) => client
                .graph_create_inputs_with_discovery_limit(
                    ids,
                    GraphCreateRole::Admin,
                    2..=3,
                    None,
                    0,
                )
                .await?
                .map(GraphInputs::Explicit),
            Self::CopiedGraphs(copied_pair::Sources { graphs, items, .. }) => {
                let Some((first, remaining_graphs)) = graphs.split_first() else {
                    return Ok(None);
                };
                let Some(first) = client
                    .graph_create_inputs_with_discovery_limit(
                        first,
                        GraphCreateRole::Admin,
                        2..=3,
                        None,
                        0,
                    )
                    .await?
                else {
                    return Ok(None);
                };
                let mut remaining = Vec::with_capacity(remaining_graphs.len() + items.len());
                let sources = remaining_graphs
                    .iter()
                    .map(|ids| (ids.as_slice(), 2..=3))
                    .chain(items.iter().map(|id| (std::slice::from_ref(id), 1..=1)));
                for (ids, host_count) in sources {
                    let Some(inputs) = client
                        .graph_create_inputs_with_discovery_limit(
                            ids,
                            GraphCreateRole::Admin,
                            host_count,
                            None,
                            0,
                        )
                        .await?
                        .filter(|inputs| inputs.roleid == first.roleid)
                    else {
                        return Ok(None);
                    };
                    remaining.push(inputs);
                }
                Some(GraphInputs::CopiedGraphs(first, remaining))
            }
            Self::DirectItemAppend(id) => client
                .graph_create_inputs(std::slice::from_ref(id), GraphCreateRole::Admin)
                .await?
                .map(GraphInputs::Explicit),
            Self::RepeatedItems(ids) => client
                .graph_create_inputs_for_hosts(
                    ids,
                    GraphCreateRole::Admin,
                    ids.len()..=ids.len(),
                    None,
                )
                .await?
                .filter(repeated_item::ordinary_same_metric)
                .map(GraphInputs::Explicit),
            Self::GraphAndRepeatedItems(sources) => client
                .graph_create_inputs_with_discovery_limit(
                    &sources.inventory_itemids(),
                    GraphCreateRole::Admin,
                    sources.host_count()..=sources.host_count(),
                    None,
                    sources.discovery_limit(),
                )
                .await?
                .filter(|inputs| sources.accepts_inputs(inputs))
                .map(GraphInputs::Explicit),
            Self::SharedGrowth(sources) => client
                .graph_create_inputs_for_hosts(&sources.ids(), GraphCreateRole::Admin, 3..=16, None)
                .await?
                .filter(|inputs| sources.accepts_inputs(inputs).is_some())
                .map(GraphInputs::Explicit),
            Self::SharedMixed(sources) => client
                .graph_create_inputs_for_hosts(&sources.ids(), GraphCreateRole::Admin, 2..=6, None)
                .await?
                .filter(|inputs| sources.accepts_inputs(inputs).is_some())
                .map(GraphInputs::Explicit),
            Self::IndependentRolePairs(pages) => {
                client.independent_role_inputs(pages, None).await?
            }
            Self::IndependentRoleExpansion(pages) => {
                client.independent_role_expansion_inputs(pages).await?
            }
            Self::IndependentRolePairPredecessor {
                pages,
                replaced_item,
            } => {
                client
                    .independent_role_inputs(pages, Some(replaced_item))
                    .await?
            }
            Self::GraphAndItem { graph, item } => {
                let ids = [graph[0].clone(), graph[1].clone(), item.clone()];
                client
                    .graph_create_inputs(&ids, GraphCreateRole::Admin)
                    .await?
                    .filter(|inputs| {
                        mixed_pair_item_origin(inputs, item)
                            && inputs.hosts.len() == 2
                            && inputs
                                .items
                                .iter()
                                .filter(|row| graph.iter().any(|id| row["itemid"] == id.as_str()))
                                .map(|row| row["hostid"].as_str())
                                .collect::<BTreeSet<_>>()
                                .len()
                                == 2
                    })
                    .map(GraphInputs::Explicit)
            }
            Self::LinkedItemAppend { graph, items } => {
                let ids = graph.iter().chain(items).cloned().collect::<BTreeSet<_>>();
                client
                    .graph_create_inputs(
                        &ids.into_iter().collect::<Vec<_>>(),
                        GraphCreateRole::Admin,
                    )
                    .await?
                    .filter(|inputs| {
                        inputs.discovered_origins.is_empty()
                            && inputs.hosts.len() == 2
                            && item_host(inputs, &graph[0]) != item_host(inputs, &graph[1])
                    })
                    .map(GraphInputs::Explicit)
            }
            Self::PatternGraphAndItem { pattern, item } => {
                let Some(explicit) = client
                    .graph_create_inputs(std::slice::from_ref(item), GraphCreateRole::SuperAdmin)
                    .await?
                else {
                    return Ok(None);
                };
                let Some(pattern) = patterns::read_inputs(client.reader(), pattern).await? else {
                    return Ok(None);
                };
                pattern
                    .accepts_direct_item(&explicit)
                    .then_some(GraphInputs::Mixed(explicit, pattern))
            }
            Self::PatternGraphAndCards(sources) => sources
                .read_inputs(client)
                .await?
                .map(GraphInputs::PatternCards),
            Self::GraphAndItemsComposition {
                graphs,
                items,
                details_item,
            } => {
                let ids: Vec<_> = graphs
                    .iter()
                    .flatten()
                    .chain(items)
                    .chain(details_item)
                    .cloned()
                    .collect();
                client
                    .graph_create_inputs(&ids, GraphCreateRole::Admin)
                    .await?
                    .filter(|inputs| {
                        inputs.discovered_origins.is_empty()
                            && inputs.hosts.len() == 2
                            && graphs
                                .iter()
                                .chain(std::iter::once(items))
                                .all(|[first, second]| {
                                    matches!((item_host(inputs, first), item_host(inputs, second)),
                                    (Some(a), Some(b)) if a != b)
                                })
                    })
                    .map(GraphInputs::Explicit)
            }
            Self::ExpandedGraphAndItems { graphs, items } => {
                let ids: Vec<_> = graphs.iter().flatten().chain(items).cloned().collect();
                client
                    .graph_create_inputs(&ids, GraphCreateRole::Admin)
                    .await?
                    .filter(|inputs| {
                        let third = item_host(inputs, &items[2]);
                        inputs.discovered_origins.is_empty()
                            && inputs.hosts.len() == 3
                            && third.is_some()
                            && graphs.iter().all(|ids| item_host(inputs, &ids[2]) == third)
                            && graphs.iter().chain(std::iter::once(items)).all(|ids| {
                                ids.iter()
                                    .filter_map(|id| item_host(inputs, id))
                                    .collect::<BTreeSet<_>>()
                                    .len()
                                    == 3
                            })
                    })
                    .map(GraphInputs::Explicit)
            }
            Self::Patterns(spec) => patterns::read_inputs(client.reader(), spec)
                .await?
                .map(GraphInputs::Patterns),
            Self::PairedPatterns([first, second]) => {
                let Some(first) = patterns::read_inputs(client.reader(), first).await? else {
                    return Ok(None);
                };
                let Some(second) = patterns::read_inputs(client.reader(), second).await? else {
                    return Ok(None);
                };
                first
                    .accepts_companion(&second)
                    .then_some(GraphInputs::PairedPatterns([first, second]))
            }
            Self::Mixed {
                explicit, patterns, ..
            } => {
                let Some(explicit) = client
                    .graph_create_inputs(explicit, GraphCreateRole::SuperAdmin)
                    .await?
                else {
                    return Ok(None);
                };
                let Some(patterns) = patterns::read_inputs(client.reader(), patterns).await? else {
                    return Ok(None);
                };
                patterns
                    .accepts_explicit(&explicit)
                    .then_some(GraphInputs::Mixed(explicit, patterns))
            }
        })
    }
}

fn graph_and_item_sources(
    document: &Value,
    widgets: &[Value],
    readback: bool,
) -> Option<GraphSources> {
    let (graph, item) = graph_and_item_widgets(document, widgets)?;
    let graph = two_row_graph_ids(graph, readback)?;
    let item = direct_item_value_id(item, readback)?;
    (!graph.contains(&item)).then_some(GraphSources::GraphAndItem { graph, item })
}

fn mixed_pair_item_origin(inputs: &Inputs, item: &str) -> bool {
    inputs.discovered_origins.is_empty()
        || (inputs.discovered_origins.len() == 1
            && item_row(inputs, item).is_some_and(|row| uint(&row["flags"]) == Some(4)))
}

fn graph_and_item_widgets<'a>(
    document: &Value,
    widgets: &'a [Value],
) -> Option<(&'a Value, &'a Value)> {
    let [_] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    let [first, second] = widgets else {
        return None;
    };
    Some(if first["pages"][0]["widgets"][0]["type"] == "svggraph" {
        (first, second)
    } else {
        (second, first)
    })
}

fn pattern_graph_and_item_sources(
    document: &Value,
    widgets: &[Value],
    readback: bool,
) -> Option<GraphSources> {
    let (graph, item) = graph_and_item_widgets(document, widgets)?;
    let pattern = patterns::PatternSpec::plain_two_hosts(graph_fields(graph, readback)?)?;
    let item = direct_item_value_id(item, readback)?;
    Some(GraphSources::PatternGraphAndItem { pattern, item })
}

fn two_row_graph_ids(graph: &Value, readback: bool) -> Option<[String; 2]> {
    let fields = graph_fields(graph, readback)?;
    if fields.len() != 5 {
        return None;
    }
    graph_item_ids(fields)?.try_into().ok()
}

fn direct_item_value_id(item: &Value, readback: bool) -> Option<String> {
    let fields = widget_fields(item, readback, "item")?;
    let [_] = fields else {
        return None;
    };
    let item = text(Some(field_value(fields, "itemid.0", 4)?))?;
    is_zabbix_id(&item).then_some(item)
}

fn independent_role_sources(
    document: &Value,
    widgets: &[Value],
    readback: bool,
) -> Option<GraphSources> {
    let [first, second] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    if first["widgets"].as_array()?.len() != 2 || second["widgets"].as_array()?.len() != 2 {
        return None;
    }
    let [graph_a, item_a, graph_b, item_b] = widgets else {
        return None;
    };
    let graphs = [
        two_row_graph_ids(graph_a, readback)?,
        two_row_graph_ids(graph_b, readback)?,
    ];
    (direct_item_value_id(item_a, readback)? == graphs[0][0]
        && direct_item_value_id(item_b, readback)? == graphs[1][0]
        && graphs.iter().flatten().collect::<BTreeSet<_>>().len() == 4)
        .then_some(GraphSources::IndependentRolePairs(graphs))
}

fn independent_role_expansion_sources(
    document: &Value,
    widgets: &[Value],
    readback: bool,
) -> Option<GraphSources> {
    let [first, second] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    if first["widgets"].as_array()?.len() != 2 || second["widgets"].as_array()?.len() != 2 {
        return None;
    }
    let [graph_a, item_a, graph_b, item_b] = widgets else {
        return None;
    };
    let parse = |graph: &Value, item: &Value| {
        let fields = graph_fields(graph, readback)?;
        let ids = graph_item_ids(fields)?;
        ((ids.len() == 2 || ids.len() == 3)
            && fields.len() == 1 + 2 * ids.len()
            && direct_item_value_id(item, readback)? == ids[0])
            .then_some(ids)
    };
    let pages = [parse(graph_a, item_a)?, parse(graph_b, item_b)?];
    let count = pages.iter().map(Vec::len).sum::<usize>();
    (count >= 5 && pages.iter().flatten().collect::<BTreeSet<_>>().len() == count)
        .then_some(GraphSources::IndependentRoleExpansion(pages))
}

fn replaced_independent_role(before: &[[String; 2]; 2], after: &[[String; 2]; 2]) -> Option<usize> {
    let mut changed = (0..2).filter(|&page| before[page] != after[page]);
    let page = changed.next()?;
    (changed.next().is_none() && before[page][1] == after[page][1]).then_some(page)
}

fn linked_item_append_sources(
    document: &Value,
    widgets: &[Value],
    readback: bool,
) -> Option<GraphSources> {
    let [_] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    if !(2..=4).contains(&widgets.len()) {
        return None;
    }
    let is_graph = |row: &Value| row["pages"][0]["widgets"][0]["type"] == "svggraph";
    let mut graphs = widgets.iter().filter(|row| is_graph(row));
    let graph = two_row_graph_ids(graphs.next()?, readback)?;
    if graphs.next().is_some() {
        return None;
    }
    let items = widgets
        .iter()
        .filter(|row| !is_graph(row))
        .map(|row| direct_item_value_id(row, readback).filter(|item| !graph.contains(item)))
        .collect::<Option<Vec<_>>>()?;
    Some(GraphSources::LinkedItemAppend { graph, items })
}

fn graph_and_items_composition_shape(document: &Value) -> Option<bool> {
    let [overview, details] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    let overview = overview["widgets"].as_array()?;
    if overview.len() != 3
        || overview
            .iter()
            .filter(|widget| widget["type"] == "svggraph")
            .count()
            != 1
        || overview
            .iter()
            .filter(|widget| widget["type"] == "item")
            .count()
            != 2
    {
        return None;
    }
    match details["widgets"].as_array()?.as_slice() {
        [graph] if graph["type"] == "svggraph" => Some(false),
        [first, second]
            if matches!(
                (first["type"].as_str()?, second["type"].as_str()?),
                ("svggraph", "item") | ("item", "svggraph")
            ) =>
        {
            Some(true)
        }
        _ => None,
    }
}

fn graph_and_items_composition_sources(
    document: &Value,
    widgets: &[Value],
    readback: bool,
) -> Option<GraphSources> {
    let has_details_item = graph_and_items_composition_shape(document)?;
    let [first, second, third, details @ ..] = widgets else {
        return None;
    };
    if details.len() != 1 + usize::from(has_details_item) {
        return None;
    }
    let overview = [first, second, third];
    let kind =
        |widget: &Value| widget["pages"][0]["widgets"][0]["type"].as_str() == Some("svggraph");
    let graphs = [
        two_row_graph_ids(
            overview.iter().copied().find(|widget| kind(widget))?,
            readback,
        )?,
        two_row_graph_ids(details.iter().find(|widget| kind(widget))?, readback)?,
    ];
    let items: [String; 2] = overview
        .into_iter()
        .filter(|widget| !kind(widget))
        .map(|widget| direct_item_value_id(widget, readback))
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()?;
    let details_item = if has_details_item {
        Some(direct_item_value_id(
            details.iter().find(|widget| !kind(widget))?,
            readback,
        )?)
    } else {
        None
    };
    let distinct: BTreeSet<_> = graphs
        .iter()
        .flatten()
        .chain(&items)
        .chain(&details_item)
        .collect();
    (distinct.len() == 6 + usize::from(has_details_item)).then_some(
        GraphSources::GraphAndItemsComposition {
            graphs,
            items,
            details_item,
        },
    )
}

fn mixed_readback_sources(document: &Value) -> Option<GraphSources> {
    graph_and_item_sources(document, &split_graph_documents(document)?, true)
}

pub(super) async fn ordinary_mixed_evidence(
    client: &ReadWriteGateway,
    document: &Value,
) -> Option<GraphEvidence> {
    let sources = mixed_readback_sources(document)?;
    let inputs = sources.read_inputs(client).await.ok()??;
    matches!(&inputs, GraphInputs::Explicit(inputs) if inputs.discovered_origins.is_empty())
        .then_some(GraphEvidence { sources, inputs })
}

fn expanded_mixed_shape(document: &Value) -> Option<()> {
    let [overview, details] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    let [graph] = details["widgets"].as_array()?.as_slice() else {
        return None;
    };
    let [first, second, third, last] = overview["widgets"].as_array()?.as_slice() else {
        return None;
    };
    let existing = [first, second, third];
    (graph["type"] == "svggraph"
        && last["type"] == "item"
        && existing
            .iter()
            .filter(|widget| widget["type"] == "svggraph")
            .count()
            == 1
        && existing
            .iter()
            .filter(|widget| widget["type"] == "item")
            .count()
            == 2)
        .then_some(())
}

fn expanded_mixed_sources(
    document: &Value,
    widgets: &[Value],
    readback: bool,
) -> Option<GraphSources> {
    expanded_mixed_shape(document)?;
    let [first, second, third, fourth, details] = widgets else {
        return None;
    };
    let overview = [first, second, third, fourth];
    let graph = |widget: &Value| widget["pages"][0]["widgets"][0]["type"] == "svggraph";
    let rows = |widget| -> Option<[String; 3]> {
        let fields = graph_fields(widget, readback)?;
        if fields.len() != 7 {
            return None;
        }
        graph_item_ids(fields)?.try_into().ok()
    };
    let graphs = [
        rows(overview.iter().copied().find(|widget| graph(widget))?)?,
        rows(details)?,
    ];
    let items: [String; 3] = overview
        .into_iter()
        .filter(|widget| !graph(widget))
        .map(|item| direct_item_value_id(item, readback))
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()?;
    let distinct: BTreeSet<_> = graphs.iter().flatten().chain(&items).collect();
    (distinct.len() == 9).then_some(GraphSources::ExpandedGraphAndItems { graphs, items })
}

pub(super) fn expanded_mixed_readback(document: &Value) -> Option<bool> {
    expanded_mixed_shape(document)?;
    Some(
        dashboard_rotation(document) == Some(DashboardRotation::LEGACY_DEFAULT)
            && allowed_readback_dashboard_keys(document)
            && split_graph_documents(document)
                .is_some_and(|widgets| expanded_mixed_sources(document, &widgets, true).is_some())
            && unique_composition_ids(document).is_some(),
    )
}

fn mixed_composition_readback_sources(document: &Value) -> Option<GraphSources> {
    graph_and_items_composition_sources(document, &split_graph_documents(document)?, true)
}

pub(super) fn linked_reference_field(kind: &str) -> Option<&'static str> {
    match kind {
        "svggraph" => Some("ds.0.itemids.1"),
        "item" => Some("itemid.0"),
        _ => None,
    }
}

pub(super) fn composition_reference_fields(kind: &str) -> Option<&'static [&'static str]> {
    match kind {
        "svggraph" => Some(&["ds.0.itemids.0", "ds.0.itemids.1"]),
        "item" => Some(&["itemid.0"]),
        _ => None,
    }
}

/// Validate IDs for the exact mixed Create shape without tightening other
/// independently verified clone and read-back shapes.
pub(super) fn graph_and_item_readback(document: &Value) -> Option<bool> {
    let [page] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    let [first, second] = page["widgets"].as_array()?.as_slice() else {
        return None;
    };
    if !matches!(
        (first["type"].as_str()?, second["type"].as_str()?),
        ("svggraph", "item") | ("item", "svggraph")
    ) {
        return None;
    }
    if dashboard_rotation(document) != Some(DashboardRotation::LEGACY_DEFAULT) {
        return Some(false);
    }
    mixed_readback_sources(document)?;
    Some(unique_composition_ids(document).is_some() && allowed_readback_dashboard_keys(document))
}

pub(super) fn linked_mixed_pages_readback(document: &Value) -> Option<()> {
    let pages = document["pages"].as_array()?;
    if !(1..=3).contains(&pages.len()) {
        return None;
    }
    unique_composition_ids(document)?;
    let mut isolated = document.clone();
    for page in pages {
        isolated["pages"] = json!([page]);
        if graph_and_item_readback(&isolated) != Some(true) {
            return None;
        }
    }
    Some(())
}

pub(super) fn pattern_graph_and_item_readback(document: &Value) -> Option<bool> {
    pattern_graph_and_item_sources(document, &split_graph_documents(document)?, true)?;
    Some(
        dashboard_rotation(document) == Some(DashboardRotation::LEGACY_DEFAULT)
            && allowed_readback_dashboard_keys(document)
            && unique_composition_ids(document).is_some(),
    )
}

pub(super) fn direct_item_append_readback(document: &Value) -> Option<()> {
    direct_item_value_id(document, true)?;
    if dashboard_rotation(document) != Some(DashboardRotation::LEGACY_DEFAULT)
        || !allowed_readback_dashboard_keys(document)
    {
        return None;
    }
    unique_composition_ids(document)
}

pub(super) fn pattern_graph_and_cards_readback(document: &Value) -> Option<bool> {
    pattern_cards::PatternCards::from_document(document, &split_graph_documents(document)?, true)?;
    Some(
        dashboard_rotation(document) == Some(DashboardRotation::LEGACY_DEFAULT)
            && allowed_readback_dashboard_keys(document)
            && unique_composition_ids(document).is_some(),
    )
}

pub(super) fn linked_item_page_readback(document: &Value) -> Option<()> {
    linked_item_append_sources(document, &split_graph_documents(document)?, true)?;
    if dashboard_rotation(document) != Some(DashboardRotation::LEGACY_DEFAULT)
        || !allowed_readback_dashboard_keys(document)
    {
        return None;
    }
    unique_composition_ids(document)
}

pub(super) fn independent_role_pairs_readback(document: &Value) -> Option<bool> {
    independent_role_sources(document, &split_graph_documents(document)?, true)?;
    Some(
        dashboard_rotation(document) == Some(DashboardRotation::LEGACY_DEFAULT)
            && allowed_readback_dashboard_keys(document)
            && unique_composition_ids(document).is_some(),
    )
}

pub(super) fn independent_role_expansion_readback(document: &Value) -> Option<bool> {
    independent_role_expansion_sources(document, &split_graph_documents(document)?, true)?;
    Some(
        dashboard_rotation(document) == Some(DashboardRotation::LEGACY_DEFAULT)
            && allowed_readback_dashboard_keys(document)
            && unique_composition_ids(document).is_some(),
    )
}

pub(super) fn graph_and_items_composition_readback(document: &Value) -> Option<bool> {
    graph_and_items_composition_shape(document)?;
    let valid = dashboard_rotation(document) == Some(DashboardRotation::LEGACY_DEFAULT)
        && allowed_readback_dashboard_keys(document)
        && mixed_composition_readback_sources(document).is_some()
        && unique_composition_ids(document).is_some();
    Some(valid)
}

pub(super) fn unique_composition_ids(document: &Value) -> Option<()> {
    let valid_id = |id: &str| is_zabbix_id(id) && !id.starts_with('0');
    document["dashboardid"].as_str().filter(|id| valid_id(id))?;
    let mut page_ids = BTreeSet::new();
    let mut widget_ids = BTreeSet::new();
    for page in document["pages"].as_array()? {
        let id = page["dashboard_pageid"]
            .as_str()
            .filter(|id| valid_id(id))?;
        if !page_ids.insert(id) {
            return None;
        }
        for widget in page["widgets"].as_array()? {
            let id = widget["widgetid"].as_str().filter(|id| valid_id(id))?;
            if !widget_ids.insert(id) {
                return None;
            }
        }
    }
    Some(())
}

fn allowed_readback_dashboard_keys(document: &Value) -> bool {
    allowed_keys(
        document,
        &[
            "dashboardid",
            "name",
            "display_period",
            "auto_start",
            "pages",
            "private",
            "userid",
            "users",
            "userGroups",
        ],
        &["uuid"],
    )
}

pub(super) fn graph_readback_supported(document: &Value) -> bool {
    let Some(rotation) = dashboard_rotation(document) else {
        return false;
    };
    split_graph_documents(document).is_some_and(|widgets| {
        if rotation == DashboardRotation::LEGACY_DEFAULT && !has_nondefault_page_period(document) {
            return widgets.iter().all(|widget| GraphSources::from_document(widget, true).is_some());
        }
        let [widget] = widgets.as_slice() else { return false };
        matches!(GraphSources::from_document(widget, true), Some(GraphSources::Explicit(ids)) if ids.len() == 2)
    })
}

pub(super) fn page_display_period(page: &Value) -> Option<u32> {
    uint(&page["display_period"])
        .filter(|period| zdashstitch_core::formats::Page::valid_display_period(*period))
}

pub(super) fn has_nondefault_page_period(document: &Value) -> bool {
    document["pages"].as_array().is_some_and(|pages| {
        pages
            .iter()
            .any(|page| page_display_period(page) != Some(0))
    })
}

pub(super) fn dashboard_rotation(document: &Value) -> Option<DashboardRotation> {
    let auto_start = match uint(&document["auto_start"])? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let display_period = uint(&document["display_period"])?;
    DashboardRotation::valid_period(display_period).then_some(DashboardRotation {
        auto_start,
        display_period,
    })
}

fn split_graph_documents(document: &Value) -> Option<Vec<Value>> {
    let dashboard = document.as_object()?;
    let pages = dashboard.get("pages")?.as_array()?;
    if !(1..=MAX_PORTABLE_GRAPH_PAGES).contains(&pages.len()) {
        return None;
    }
    let dashboard_without_pages: serde_json::Map<_, _> = dashboard
        .iter()
        .filter(|(key, _)| key.as_str() != "pages")
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let mut single_widgets = Vec::new();
    for page in pages {
        let page = page.as_object()?;
        let widgets = page.get("widgets")?.as_array()?;
        if !(1..=super::MAX_PORTABLE_APPEND_WIDGETS).contains(&widgets.len()) {
            return None;
        }
        let page_without_widgets: serde_json::Map<_, _> = page
            .iter()
            .filter(|(key, _)| key.as_str() != "widgets")
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        for (index, widget) in widgets.iter().enumerate() {
            if !super::portable_update::has_room(&widgets[..index], widget)? {
                return None;
            }
            let mut isolated_page = page_without_widgets.clone();
            isolated_page.insert("widgets".into(), json!([widget]));
            let mut isolated = dashboard_without_pages.clone();
            isolated.insert("pages".into(), json!([isolated_page]));
            single_widgets.push(Value::Object(isolated));
        }
    }
    Some(single_widgets)
}

pub(super) fn allowed_keys(value: &Value, required: &[&str], extra: &[&str]) -> bool {
    value.as_object().is_some_and(|object| {
        required.iter().all(|key| object.contains_key(*key))
            && object
                .keys()
                .all(|key| required.contains(&key.as_str()) || extra.contains(&key.as_str()))
    })
}

fn uint(value: &Value) -> Option<u32> {
    text(Some(value))?.parse().ok()
}

fn graph_fields(document: &Value, readback: bool) -> Option<&[Value]> {
    let fields = widget_fields(document, readback, "svggraph")?;
    (5..=32).contains(&fields.len()).then_some(fields)
}

/// A single page with one isolated widget. Generated IDs are accepted only
/// when reading the resulting dashboard.
fn widget_fields<'a>(document: &'a Value, readback: bool, kind: &str) -> Option<&'a [Value]> {
    widget_fields_with_period(document, readback, kind, 0)
}

fn widget_fields_with_period<'a>(
    document: &'a Value,
    readback: bool,
    kind: &str,
    page_period: u32,
) -> Option<&'a [Value]> {
    if !readback
        && !allowed_keys(
            document,
            &["name", "display_period", "auto_start", "pages"],
            &[],
        )
    {
        return None;
    }
    let [page] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    let [widget] = page["widgets"].as_array()?.as_slice() else {
        return None;
    };
    let mut widget_keys = WIDGET_KEYS.to_vec();
    widget_keys.push("fields");
    if !allowed_keys(
        page,
        &["name", "display_period", "widgets"],
        if readback { &["dashboard_pageid"] } else { &[] },
    ) || !allowed_keys(
        widget,
        &widget_keys,
        if readback { &["widgetid"] } else { &[] },
    ) || page["name"].as_str().is_none()
        || widget["name"].as_str().is_none()
        || widget["type"] != kind
        || uint(&page["display_period"]) != Some(page_period)
        || uint(&widget["view_mode"]) != Some(0)
    {
        return None;
    }
    let (x, y, w, h) = (
        uint(&widget["x"])?,
        uint(&widget["y"])?,
        uint(&widget["width"])?,
        uint(&widget["height"])?,
    );
    if w == 0 || h == 0 || x.checked_add(w)? > 72 || y.checked_add(h)? > 64 {
        return None;
    }
    let fields = widget["fields"].as_array()?;
    if fields
        .iter()
        .any(|field| !allowed_keys(field, &["name", "type", "value"], &[]))
    {
        return None;
    }
    Some(fields)
}

fn field_value<'a>(fields: &'a [Value], name: &str, kind: u32) -> Option<&'a Value> {
    let mut matching = fields.iter().filter(|field| field["name"] == name);
    let found = matching.next()?;
    (matching.next().is_none() && uint(&found["type"]) == Some(kind)).then_some(&found["value"])
}

fn in_dataset(field: &Value, prefix: &str) -> bool {
    field["name"]
        .as_str()
        .is_some_and(|name| name.starts_with(prefix))
}

fn plain_three_host_pattern(fields: &[Value], dataset: u32) -> Option<patterns::PatternSpec> {
    let prefix = format!("ds.{dataset}.");
    let rows: Vec<_> = fields
        .iter()
        .filter(|field| in_dataset(field, &prefix))
        .cloned()
        .collect();
    if rows.len() != 6 {
        return None;
    }
    patterns::PatternSpec::from_fields(&rows, dataset)
}

pub(super) fn explicit_dataset_item_ids(
    fields: &[Value],
    dataset: usize,
    max: usize,
) -> Option<Vec<String>> {
    let prefix = format!("ds.{dataset}.");
    let count = fields
        .iter()
        .filter(|field| in_dataset(field, &prefix))
        .count();
    if count < 3
        || count % 2 != 1
        || count / 2 > max
        || uint(field_value(fields, &format!("{prefix}dataset_type"), 0)?) != Some(0)
    {
        return None;
    }
    let mut ids = Vec::with_capacity(count / 2);
    for slot in 0..count / 2 {
        let color = field_value(fields, &format!("{prefix}color.{slot}"), 1)?.as_str()?;
        let id = text(Some(field_value(
            fields,
            &format!("{prefix}itemids.{slot}"),
            4,
        )?))?;
        if color.len() != 6
            || !color.bytes().all(|byte| byte.is_ascii_hexdigit())
            || !is_zabbix_id(&id)
        {
            return None;
        }
        ids.push(id);
    }
    Some(ids)
}

fn graph_item_ids(fields: &[Value]) -> Option<Vec<String>> {
    let datasets = if field_value(fields, "ds.1.dataset_type", 0).is_some() {
        2
    } else {
        1
    };
    let max = if datasets == 1 { 6 } else { 3 };
    let mut ids = Vec::new();
    for dataset in 0..datasets {
        ids.extend(explicit_dataset_item_ids(fields, dataset, max)?);
    }
    (fields.len() == datasets + 2 * ids.len()
        && (2..=6).contains(&ids.len())
        && ids.iter().collect::<BTreeSet<_>>().len() == ids.len())
    .then_some(ids)
}

#[derive(Default)]
struct OrdinaryDataset<'a> {
    item_list: bool,
    rows: BTreeMap<usize, OrdinaryRow<'a>>,
}

#[derive(Default)]
struct OrdinaryRow<'a> {
    item: Option<String>,
    color: Option<&'a str>,
}

fn field_index(part: &str) -> Option<usize> {
    let index = part.parse::<usize>().ok()?;
    (part == index.to_string()).then_some(index)
}

/// Validate the indexed Item list fields in one pass before reading inventory.
/// Bound allocation by the fields received, even when an index is enormous.
pub(super) fn ordinary_explicit_item_ids(fields: &[Value]) -> Option<Vec<String>> {
    let mut datasets = BTreeMap::<usize, OrdinaryDataset<'_>>::new();
    for field in fields {
        if !allowed_keys(field, &["name", "type", "value"], &[]) {
            return None;
        }
        let mut path = field["name"].as_str()?.split('.');
        if path.next()? != "ds" {
            return None;
        }
        let dataset = datasets.entry(field_index(path.next()?)?).or_default();
        let kind = uint(&field["type"])?;
        let value = &field["value"];
        match (path.next()?, path.next(), kind) {
            ("dataset_type", None, 0) if uint(value) == Some(0) && !dataset.item_list => {
                dataset.item_list = true;
            }
            ("itemids", Some(index), 4) => {
                let id = text(Some(value)).filter(|id| is_zabbix_id(id))?;
                let row = dataset.rows.entry(field_index(index)?).or_default();
                if row.item.replace(id).is_some() {
                    return None;
                }
            }
            ("color", Some(index), 1) => {
                let color = value.as_str().filter(|color| {
                    color.len() == 6 && color.bytes().all(|byte| byte.is_ascii_hexdigit())
                })?;
                let row = dataset.rows.entry(field_index(index)?).or_default();
                if row.color.replace(color).is_some() {
                    return None;
                }
            }
            _ => return None,
        }
        if path.next().is_some() {
            return None;
        }
    }

    let mut ids = Vec::new();
    for (index, (dataset_index, dataset)) in datasets.into_iter().enumerate() {
        if index != dataset_index || !dataset.item_list || dataset.rows.is_empty() {
            return None;
        }
        for (index, (row_index, row)) in dataset.rows.into_iter().enumerate() {
            if index != row_index || row.color.is_none() {
                return None;
            }
            ids.push(row.item?);
        }
    }
    (!ids.is_empty() && ids.iter().collect::<BTreeSet<_>>().len() == ids.len()).then_some(ids)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum GraphAppearance {
    HostLabels,
    HiddenLegend,
    HostLabelsHiddenLegend,
}

impl GraphAppearance {
    fn contract(self) -> &'static str {
        match self {
            Self::HostLabels => "create_portable_graph_host_labels_8_0_0",
            Self::HiddenLegend => "create_portable_graph_hidden_legend_8_0_0",
            Self::HostLabelsHiddenLegend => "create_portable_graph_host_labels_hidden_legend_8_0_0",
        }
    }

    fn fingerprint(self, document: &Value) -> Option<String> {
        let domain: &[u8] = match self {
            Self::HostLabels => b"zdashstitch-create-graph-host-labels-8-0-0\0",
            Self::HiddenLegend => b"zdashstitch-create-graph-hidden-legend-8-0-0\0",
            Self::HostLabelsHiddenLegend => {
                b"zdashstitch-create-graph-host-labels-hidden-legend-8-0-0\0"
            }
        };
        content_fingerprint_with_domain(document, domain)
    }
}

fn explicit_graph_appearance(
    document: &Value,
    readback: bool,
) -> Option<(Vec<String>, GraphAppearance)> {
    if dashboard_rotation(document)? != DashboardRotation::LEGACY_DEFAULT {
        return None;
    }
    let fields = graph_fields(document, readback)?;
    let (ids, appearance) = explicit_graph_rows_and_appearance(fields)?;
    Some((ids, appearance?))
}

fn explicit_graph_rows_and_appearance(
    fields: &[Value],
) -> Option<(Vec<String>, Option<GraphAppearance>)> {
    let mut labels = false;
    let mut legend = false;
    let mut rows = Vec::new();
    for field in fields {
        if in_dataset(field, "ds.") {
            rows.push(field.clone());
            continue;
        }
        if text(field.get("type")).as_deref() != Some("0") {
            return None;
        }
        match (field["name"].as_str()?, text(field.get("value"))?.as_str()) {
            ("show_hostnames", "0" | "1" | "2") if !labels => labels = true,
            ("legend", "0") if !legend => legend = true,
            _ => return None,
        }
    }
    let appearance = match (labels, legend) {
        (true, false) => Some(GraphAppearance::HostLabels),
        (false, true) => Some(GraphAppearance::HiddenLegend),
        (true, true) => Some(GraphAppearance::HostLabelsHiddenLegend),
        (false, false) => None,
    };
    Some((graph_item_ids(&rows)?, appearance))
}

pub(super) fn appearance_readback_fingerprint(document: &Value) -> Option<String> {
    if !allowed_readback_dashboard_keys(document) || unique_composition_ids(document).is_none() {
        return None;
    }
    let (_, appearance) = explicit_graph_appearance(document, true)?;
    appearance.fingerprint(document)
}

pub(super) async fn monitored_hosts(
    reader: &ReadOnlyGateway,
    hostids: Vec<&str>,
) -> crate::Result<Option<Vec<Value>>> {
    monitored_hosts_except(reader, hostids, None).await
}

async fn monitored_hosts_except(
    reader: &ReadOnlyGateway,
    mut hostids: Vec<&str>,
    replaced_host: Option<&str>,
) -> crate::Result<Option<Vec<Value>>> {
    hostids.sort_unstable();
    if hostids.windows(2).any(|window| window[0] == window[1]) {
        return Ok(None);
    }
    let mut hosts = Vec::with_capacity(hostids.len());
    for batch in hostids.chunks(LOOKUP_BATCH) {
        let mut rows = reader
            .read_inventory_rows(
                ReadMethod::HostGet,
                json!({"hostids":batch,"output":["hostid","status"]}),
            )
            .await?;
        rows.sort_by(|a, b| a["hostid"].as_str().cmp(&b["hostid"].as_str()));
        if rows.len() != batch.len()
            || rows.iter().zip(batch).any(|(host, &id)| {
                host["hostid"] != id
                    || !matches!(
                        (uint(&host["status"]), replaced_host == Some(id)),
                        (Some(0), _) | (Some(1), true)
                    )
            })
        {
            return Ok(None);
        }
        hosts.extend(rows);
    }
    Ok(Some(hosts))
}

pub(crate) async fn current_lld_origin(
    reader: &ReadOnlyGateway,
    item: &Value,
) -> crate::Result<Option<(String, String)>> {
    let discovery = &item["discoveryData"];
    let Some(parent) = discovery["parent_itemid"]
        .as_str()
        .filter(|id| is_zabbix_id(id))
    else {
        return Ok(None);
    };
    if uint(&discovery["status"]) != Some(0) || discovery["key_"].as_str().is_none_or(str::is_empty)
    {
        return Ok(None);
    }
    let prototypes = reader.item_prototypes_by_ids(&[parent.to_owned()]).await?;
    if !matches!(prototypes.as_slice(), [prototype]
        if prototype.itemid == parent && prototype.templateid.is_some()
            && item["hostid"] == prototype.hostid.as_str()
            && discovery["key_"] == prototype.key.as_str()
            && item["units"] == prototype.units.as_str()
            && uint(&item["value_type"]) == Some(u32::from(prototype.value_type)))
    {
        return Ok(None);
    }
    reader.portable_prototype_identity(parent).await
}

#[derive(Clone, Copy)]
enum GraphVerification<'a> {
    Standard,
    OrdinaryLinked,
    DynamicGroup(&'a [ConfirmedPatternDataset]),
    LinkedPeriod {
        masks: &'a [ConfirmedPatternDataset],
        lld_rows: &'a [ConfirmedGraphLldRow],
        for_update: bool,
    },
    Appearance(GraphAppearance),
    CopiedGraphs(copied_pair::Composition),
    RepeatedItem,
    GraphAndRepeatedItems,
    RepeatedGrowth,
    SharedGrowth(&'a [usize]),
    SharedMixed {
        groups: &'a [(usize, bool)],
        role_len: usize,
    },
    HostExpansion,
    AppendLinkedItem,
    AppendDirectItem,
    AppendReferencePage,
}

impl ReadWriteGateway {
    pub async fn verify_eight_zero_ordinary_linked_create(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::OrdinaryLinked,
        )
        .await
    }

    pub async fn verify_eight_zero_linked_period_create(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
        review: &[ConfirmedPatternDataset],
        lld_rows: &[ConfirmedGraphLldRow],
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::LinkedPeriod {
                masks: review,
                lld_rows,
                for_update: false,
            },
        )
        .await
    }

    pub async fn verify_eight_zero_linked_period_update_proposal(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
        review: &[ConfirmedPatternDataset],
        lld_rows: &[ConfirmedGraphLldRow],
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::LinkedPeriod {
                masks: review,
                lld_rows,
                for_update: true,
            },
        )
        .await
    }

    pub async fn verify_eight_zero_dynamic_group_create(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
        review: &[ConfirmedPatternDataset],
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::DynamicGroup(review),
        )
        .await
    }

    async fn graph_create_inputs(
        &self,
        itemids: &[String],
        role: GraphCreateRole,
    ) -> crate::Result<Option<Inputs>> {
        let minimum_hosts = if itemids.len() == 1 { 1 } else { 2 };
        self.graph_create_inputs_for_hosts(itemids, role, minimum_hosts..=3, None)
            .await
    }

    async fn graph_create_inputs_for_hosts(
        &self,
        itemids: &[String],
        role: GraphCreateRole,
        host_count: std::ops::RangeInclusive<usize>,
        replaced_item: Option<&str>,
    ) -> crate::Result<Option<Inputs>> {
        self.graph_create_inputs_with_discovery_limit(itemids, role, host_count, replaced_item, 2)
            .await
    }

    async fn graph_create_inputs_with_discovery_limit(
        &self,
        itemids: &[String],
        role: GraphCreateRole,
        host_count: std::ops::RangeInclusive<usize>,
        replaced_item: Option<&str>,
        max_discovered: usize,
    ) -> crate::Result<Option<Inputs>> {
        let reader = self.reader();
        let Some(roleid) = role.read(reader).await? else {
            return Ok(None);
        };
        let mut expected = itemids.to_vec();
        expected.sort();
        let mut items = Vec::with_capacity(expected.len());
        for batch in expected.chunks(LOOKUP_BATCH) {
            let mut rows = reader.read_inventory_rows(ReadMethod::ItemGet, json!({
                "itemids":batch,"output":["itemid","hostid","key_","value_type","units","status","flags"],
                "selectDiscoveryData":["parent_itemid","key_","status"],
            })).await?;
            rows.sort_by(|a, b| a["itemid"].as_str().cmp(&b["itemid"].as_str()));
            if rows.len() != batch.len()
                || rows.iter().zip(batch).any(|(item, id)| {
                    item["itemid"] != id.as_str()
                        || item["key_"].as_str().is_none_or(str::is_empty)
                        || !matches!(uint(&item["value_type"]), Some(0 | 3))
                        || uint(&item["status"]) != Some(0)
                        || !matches!(uint(&item["flags"]), Some(0 | 4))
                })
            {
                return Ok(None);
            }
            items.extend(rows);
        }
        let mut discovered_origins = Vec::new();
        for item in items.iter().filter(|item| uint(&item["flags"]) == Some(4)) {
            if discovered_origins.len() == max_discovered {
                return Ok(None);
            }
            let Some(origin) = current_lld_origin(reader, item).await? else {
                return Ok(None);
            };
            discovered_origins.push(origin);
        }
        let hostids = items
            .iter()
            .map(|item| item["hostid"].as_str().filter(|id| is_zabbix_id(id)))
            .collect::<Option<BTreeSet<_>>>();
        let Some(hostids) = hostids else {
            return Ok(None);
        };
        if !host_count.contains(&hostids.len()) {
            return Ok(None);
        }
        let replaced_host = replaced_item.and_then(|id| {
            items
                .iter()
                .find(|row| row["itemid"] == id)
                .and_then(|row| row["hostid"].as_str())
        });
        if replaced_item.is_some() && replaced_host.is_none() {
            return Ok(None);
        }
        let Some(hosts) =
            monitored_hosts_except(reader, hostids.into_iter().collect(), replaced_host).await?
        else {
            return Ok(None);
        };
        if role.read(reader).await?.as_deref() != Some(&roleid) {
            return Ok(None);
        }
        Ok(Some(Inputs {
            roleid,
            items,
            hosts,
            discovered_origins,
        }))
    }

    async fn independent_role_inputs(
        &self,
        pages: &[[String; 2]; 2],
        replaced_item: Option<&str>,
    ) -> crate::Result<Option<GraphInputs>> {
        let ids: Vec<_> = pages.iter().flatten().cloned().collect();
        let Some(inputs) = self
            .graph_create_inputs_for_hosts(&ids, GraphCreateRole::Admin, 4..=4, replaced_item)
            .await?
            .filter(|inputs| inputs.discovered_origins.is_empty())
        else {
            return Ok(None);
        };
        let mut roots = Vec::with_capacity(pages.len());
        for [first, second] in pages {
            let roles_match = item_row(&inputs, first)
                .and_then(|a| same_item_definition(a, item_row(&inputs, second)?));
            if roles_match != Some(true) {
                return Ok(None);
            }
            let Some(first_root) = self.reader().portable_item_identity(first).await? else {
                return Ok(None);
            };
            if self.reader().portable_item_identity(second).await?.as_ref() != Some(&first_root) {
                return Ok(None);
            }
            roots.push(first_root);
        }
        let Ok(roots) = <[(String, String); 2]>::try_from(roots) else {
            return Ok(None);
        };
        Ok((roots[0].0 != roots[1].0).then_some(GraphInputs::IndependentRolePairs(inputs, roots)))
    }

    async fn independent_role_expansion_inputs(
        &self,
        pages: &[Vec<String>; 2],
    ) -> crate::Result<Option<GraphInputs>> {
        let ids: Vec<_> = pages.iter().flatten().cloned().collect();
        let Some(inputs) = self
            .graph_create_inputs_for_hosts(
                &ids,
                GraphCreateRole::Admin,
                ids.len()..=ids.len(),
                None,
            )
            .await?
            .filter(|inputs| inputs.discovered_origins.is_empty())
        else {
            return Ok(None);
        };
        let mut roots = Vec::with_capacity(2);
        let mut third = [None, None];
        for (index, page) in pages.iter().enumerate() {
            let [first, second, additional @ ..] = page.as_slice() else {
                return Ok(None);
            };
            let Some(root) = self.reader().portable_item_identity(first).await? else {
                return Ok(None);
            };
            let matching = item_row(&inputs, first)
                .and_then(|a| same_item_definition(a, item_row(&inputs, second)?));
            if matching != Some(true)
                || self.reader().portable_item_identity(second).await?.as_ref() != Some(&root)
            {
                return Ok(None);
            }
            if let [item] = additional {
                let Some(identity) = self.reader().portable_item_identity(item).await? else {
                    return Ok(None);
                };
                if identity.0 != root.0 {
                    return Ok(None);
                }
                third[index] = Some(identity);
            }
            roots.push(root);
        }
        let Ok(roots) = <[(String, String); 2]>::try_from(roots) else {
            return Ok(None);
        };
        Ok(
            (roots[0].0 != roots[1].0).then_some(GraphInputs::IndependentRoleExpansion(
                inputs,
                IndependentExpansionRoots { base: roots, third },
            )),
        )
    }

    /// Issue the 8.0.0 adapter token only for the independently verified
    /// Graph shape, live dashboard role and distinct monitored hosts.
    pub async fn verify_eight_zero_portable_graph_create(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::Standard,
        )
        .await
    }

    /// Also accept one independently verified appearance setting when creating a new private dashboard.
    pub async fn verify_eight_zero_portable_graph_new_dashboard(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        let scope = explicit_graph_appearance(document, false)
            .map_or(GraphVerification::Standard, |(_, appearance)| {
                GraphVerification::Appearance(appearance)
            });
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            scope,
        )
        .await
    }

    /// Create-only proof for a copied page with two explicitly bound graphs.
    pub async fn verify_eight_zero_copied_graph_pair_create(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::CopiedGraphs(copied_pair::Composition::Pair),
        )
        .await
    }

    /// Create-only proof for two copied graphs and one directly bound Item value widget.
    pub async fn verify_eight_zero_copied_graph_pair_and_item_create(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::CopiedGraphs(copied_pair::Composition::PairAndItem),
        )
        .await
    }

    /// Create-only proof for two copied graphs and two to four direct Item value widgets.
    pub async fn verify_eight_zero_copied_graph_pair_and_items_create(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::CopiedGraphs(copied_pair::Composition::PairAndItems),
        )
        .await
    }

    /// Create-only proof for a copied pair with direct cards and a singleton page.
    pub async fn verify_eight_zero_copied_graph_pair_and_items_two_pages_create(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::CopiedGraphs(copied_pair::Composition::PairAndItemsTwoPages),
        )
        .await
    }

    /// Create-only proof for a copied pair with direct cards, a graph page and a two-card page.
    pub async fn verify_eight_zero_copied_graph_pair_and_items_three_pages_create(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::CopiedGraphs(copied_pair::Composition::PairAndItemsThreePages),
        )
        .await
    }

    pub async fn verify_eight_zero_copied_graph_item_and_clocks_create(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::CopiedGraphs(copied_pair::Composition::GraphItemAndClocks),
        )
        .await
    }

    /// Verify a private create containing one logical Item value card expanded
    /// to two or three distinct, monitored hosts on a single page.
    pub async fn verify_eight_zero_portable_repeated_item_create(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::RepeatedItem,
        )
        .await
    }

    /// Verify a private create containing a two-row explicit Graph followed
    /// by two through sixteen Item value cards. For four or more cards,
    /// the Graph uses the first two card hosts in order. It may share both
    /// card items or use a metric distinct from the card metric in each row.
    /// Two or three cards also allow independent Graph sources elsewhere
    /// among the card hosts.
    pub async fn verify_eight_zero_portable_graph_and_repeated_items_create(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::GraphAndRepeatedItems,
        )
        .await
    }

    /// The three-host composition is verified only as input to linked Update.
    pub async fn verify_eight_zero_portable_host_expansion(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::HostExpansion,
        )
        .await
    }

    /// Verify all old and new sources for a linked Update that appends one Item.
    pub async fn verify_eight_zero_portable_linked_item_append(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::AppendLinkedItem,
        )
        .await
    }

    pub async fn verify_eight_zero_portable_direct_item_append(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::AppendDirectItem,
        )
        .await
    }

    pub async fn verify_eight_zero_portable_reference_page_append(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection_id,
            local_fingerprint,
            name,
            GraphVerification::AppendReferencePage,
        )
        .await
    }

    pub(super) async fn verify_repeated_growth_sources(
        &self,
        document: &Value,
        connection: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection,
            local_fingerprint,
            name,
            GraphVerification::RepeatedGrowth,
        )
        .await
    }

    pub(super) async fn verify_shared_growth_sources(
        &self,
        document: &Value,
        connection: &str,
        local_fingerprint: &str,
        name: &str,
        changed: &[usize],
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection,
            local_fingerprint,
            name,
            GraphVerification::SharedGrowth(changed),
        )
        .await
    }

    pub async fn verify_eight_zero_shared_mixed_create(
        &self,
        document: &Value,
        connection: &str,
        local_fingerprint: &str,
        name: &str,
        groups: &[(usize, bool)],
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_shared_mixed_sources(document, connection, local_fingerprint, name, groups, 2)
            .await
    }

    pub(super) async fn verify_shared_mixed_sources(
        &self,
        document: &Value,
        connection: &str,
        local_fingerprint: &str,
        name: &str,
        groups: &[(usize, bool)],
        role_len: usize,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        self.verify_eight_zero_portable_graphs(
            document,
            connection,
            local_fingerprint,
            name,
            GraphVerification::SharedMixed { groups, role_len },
        )
        .await
    }

    async fn verify_eight_zero_portable_graphs(
        &self,
        document: &Value,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
        scope: GraphVerification<'_>,
    ) -> std::result::Result<VerifiedDashboardCreate, CreateRejection> {
        let unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified).with(
                "contract",
                match scope {
                    GraphVerification::Standard => CONTRACT,
                    GraphVerification::OrdinaryLinked => ordinary_linked::CONTRACT,
                    GraphVerification::DynamicGroup(_) => dynamic_group::CONTRACT,
                    GraphVerification::LinkedPeriod { .. } => linked_period::CONTRACT,
                    GraphVerification::Appearance(appearance) => appearance.contract(),
                    GraphVerification::CopiedGraphs(composition) => composition.contract(),
                    GraphVerification::RepeatedItem => repeated_item::CONTRACT,
                    GraphVerification::GraphAndRepeatedItems => graph_and_repeated_items::CONTRACT,
                    GraphVerification::RepeatedGrowth => {
                        super::portable_update::REPEATED_GROWTH_CONTRACT
                    }
                    GraphVerification::SharedGrowth(_) => shared_growth::CONTRACT,
                    GraphVerification::SharedMixed { .. } => shared_mixed::CONTRACT,
                    GraphVerification::HostExpansion => HOST_EXPANSION_CONTRACT,
                    GraphVerification::AppendLinkedItem => LINKED_ITEM_APPEND_CONTRACT,
                    GraphVerification::AppendDirectItem => DIRECT_ITEM_APPEND_CONTRACT,
                    GraphVerification::AppendReferencePage => {
                        super::portable_update::reference_page::CONTRACT
                    }
                },
            )
        };
        let context = self.publication_context();
        let version = &context.capabilities().version;
        if !exact_version(version) || !context.is_live_authenticated() {
            return Err(unverified());
        }
        if !is_valid_dashboard_name(name) {
            return Err(CreateRejection::new(CreateRejectionCode::NameInvalid));
        }
        let reference_append = matches!(scope, GraphVerification::AppendReferencePage);
        let without_links = reference_append
            .then(|| {
                super::portable_update::reference_page::without_links(document)
                    .ok_or_else(|| shape("widget"))
            })
            .transpose()?;
        let widgets = split_graph_documents(without_links.as_ref().unwrap_or(document))
            .ok_or_else(|| shape("widget"))?;
        let rotation = dashboard_rotation(document).ok_or_else(|| shape("dashboard"))?;
        let nondefault_rotation = rotation != DashboardRotation::LEGACY_DEFAULT;
        let rotation_unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified)
                .with("contract", ROTATION_CONTRACT)
        };
        let widget_count = widgets.len();
        let standard_page_period = has_nondefault_page_period(document)
            && !matches!(scope, GraphVerification::LinkedPeriod { .. });
        let period_unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified)
                .with("contract", PAGE_PERIOD_CONTRACT)
        };
        if standard_page_period
            && !(matches!(scope, GraphVerification::Standard) && widget_count == 1)
        {
            return Err(period_unverified());
        }
        let mixed_shape = match scope {
            GraphVerification::DynamicGroup(_) => Some(GraphSources::DynamicGroup(
                dynamic_group::Sources::from_document(document, false)
                    .ok_or_else(|| shape("widget"))?,
            )),
            GraphVerification::LinkedPeriod {
                lld_rows,
                for_update,
                ..
            } => Some(GraphSources::LinkedPeriod(
                linked_period::Sources::from_document(document, &widgets, false)
                    .filter(|sources| for_update || !sources.is_growth_proposal())
                    .and_then(|sources| sources.with_lld_rows(lld_rows))
                    .ok_or_else(|| shape("widget"))?,
            )),
            GraphVerification::OrdinaryLinked => Some(GraphSources::OrdinaryLinked(
                ordinary_linked::item_ids(document, &widgets, false)
                    .ok_or_else(|| shape("widget"))?,
            )),
            GraphVerification::Appearance(expected) => {
                let (ids, appearance) = explicit_graph_appearance(document, false)
                    .filter(|(_, appearance)| *appearance == expected)
                    .ok_or_else(|| shape("widget"))?;
                Some(GraphSources::ExplicitAppearance(ids, appearance))
            }
            GraphVerification::CopiedGraphs(composition) => Some(GraphSources::CopiedGraphs(
                composition
                    .sources(document, &widgets, false)
                    .ok_or_else(|| shape("widget"))?,
            )),
            GraphVerification::RepeatedItem => Some(GraphSources::RepeatedItems(
                repeated_item::item_ids(document, &widgets, false)
                    .ok_or_else(|| shape("widget"))?,
            )),
            GraphVerification::GraphAndRepeatedItems => Some(GraphSources::GraphAndRepeatedItems(
                graph_and_repeated_items::Sources::from_document(document, &widgets, false)
                    .ok_or_else(|| shape("widget"))?,
            )),
            GraphVerification::RepeatedGrowth => Some(GraphSources::GraphAndRepeatedItems(
                graph_and_repeated_items::Sources::growth(document, false)
                    .ok_or_else(unverified)?,
            )),
            GraphVerification::SharedGrowth(changed) => Some(GraphSources::SharedGrowth(
                shared_growth::Sources::from_document(document, changed).ok_or_else(unverified)?,
            )),
            GraphVerification::SharedMixed { groups, role_len } => Some(GraphSources::SharedMixed(
                shared_mixed::Sources::from_document(document, groups, role_len)
                    .ok_or_else(unverified)?,
            )),
            GraphVerification::Standard => graph_and_item_sources(document, &widgets, false)
                .or_else(|| pattern_graph_and_item_sources(document, &widgets, false))
                .or_else(|| {
                    pattern_cards::PatternCards::from_document(document, &widgets, false)
                        .map(GraphSources::PatternGraphAndCards)
                })
                .or_else(|| independent_role_sources(document, &widgets, false))
                .or_else(|| graph_and_items_composition_sources(document, &widgets, false)),
            GraphVerification::HostExpansion => Some(
                independent_role_expansion_sources(document, &widgets, false)
                    .or_else(|| expanded_mixed_sources(document, &widgets, false))
                    .ok_or_else(|| shape("widget"))?,
            ),
            GraphVerification::AppendLinkedItem => Some(
                linked_item_append_sources(document, &widgets, false)
                    .filter(|_| (3..=4).contains(&widget_count))
                    .ok_or_else(|| shape("widget"))?,
            ),
            GraphVerification::AppendDirectItem => {
                let [item] = widgets.as_slice() else {
                    return Err(shape("widget"));
                };
                Some(GraphSources::DirectItemAppend(
                    direct_item_value_id(item, false).ok_or_else(|| shape("widget"))?,
                ))
            }
            GraphVerification::AppendReferencePage => None,
        };
        let sources = match mixed_shape {
            Some(sources) => vec![sources],
            None => widgets
                .iter()
                .map(|widget| {
                    GraphSources::from_document(widget, false).ok_or_else(|| shape("widget"))
                })
                .collect::<std::result::Result<_, _>>()?,
        };
        if nondefault_rotation
            && !(widget_count == 1
                && matches!(sources.as_slice(), [GraphSources::Explicit(ids)] if ids.len() == 2))
        {
            return Err(rotation_unverified());
        }
        let mut evidence: Vec<GraphEvidence> = Vec::new();
        for sources in sources {
            if evidence.iter().any(|verified| verified.sources == sources) {
                continue;
            }
            let inputs = sources
                .read_inputs(self)
                .await
                .ok()
                .flatten()
                .ok_or_else(|| {
                    CreateRejection::new(CreateRejectionCode::ContractUnverified)
                        .with("contract", sources.contract())
                })?;
            if let GraphVerification::DynamicGroup(review)
            | GraphVerification::LinkedPeriod { masks: review, .. } = scope
            {
                let read = match &inputs {
                    GraphInputs::DynamicGroup(read) => read.as_slice(),
                    GraphInputs::LinkedPeriod(_, read) => read.as_slice(),
                    _ => return Err(unverified()),
                };
                if read.len() != review.len()
                    || !read
                        .iter()
                        .zip(review)
                        .all(|(input, reviewed)| input.matches_review(reviewed))
                {
                    return Err(unverified());
                }
            }
            if standard_page_period
                && !matches!(&inputs, GraphInputs::Explicit(inputs) if inputs.hosts.len() == 2 && inputs.discovered_origins.is_empty())
            {
                return Err(period_unverified());
            }
            if nondefault_rotation
                && !matches!(&inputs, GraphInputs::Explicit(inputs) if inputs.hosts.len() == 2 && inputs.discovered_origins.is_empty())
            {
                return Err(rotation_unverified());
            }
            if evidence
                .first()
                .is_some_and(|verified| verified.inputs.role_id() != inputs.role_id())
            {
                return Err(unverified());
            }
            evidence.push(GraphEvidence { sources, inputs });
        }
        if reference_append
            && (nondefault_rotation
                || !evidence.iter().all(|proof| {
                    matches!((&proof.sources, &proof.inputs),
                        (GraphSources::Explicit(items), GraphInputs::Explicit(inputs))
                            if items.len() == 2 && inputs.discovered_origins.is_empty())
                }))
        {
            return Err(unverified());
        }
        let mut params = document.clone();
        params["name"] = json!(name);
        params["private"] = json!("1");
        let fingerprint = match scope {
            GraphVerification::DynamicGroup(_) => dynamic_group::fingerprint(&params),
            GraphVerification::LinkedPeriod { .. } => linked_period::fingerprint(&params),
            GraphVerification::OrdinaryLinked => ordinary_linked::fingerprint(&params),
            GraphVerification::Appearance(appearance) => appearance.fingerprint(&params),
            GraphVerification::CopiedGraphs(composition) => composition.fingerprint(&params),
            GraphVerification::RepeatedItem => repeated_item::fingerprint(&params),
            GraphVerification::GraphAndRepeatedItems => {
                graph_and_repeated_items::fingerprint(&params)
            }
            GraphVerification::SharedMixed { .. } => shared_mixed::create_fingerprint(&params),
            _ => content_fingerprint(&params),
        }
        .ok_or_else(|| shape("dashboard"))?;
        let page_count = params["pages"]
            .as_array()
            .ok_or_else(|| shape("dashboard"))?
            .len();
        let links = if matches!(scope, GraphVerification::OrdinaryLinked) {
            ordinary_linked::validate_links(&params).ok_or_else(unverified)?
        } else {
            ordinary_linked::LinkCounts::default()
        };
        Ok(VerifiedDashboardCreate {
            scoped_portable_fixed: None,
            portable: true,
            access: None,
            scoped_graph: Some(ScopedGraphCreate {
                evidence,
                widget_count,
                nondefault_rotation,
                reference_append,
                attempted: AtomicBool::new(false),
            }),
            scoped_clone: None,
            connection_id: connection_id.to_owned(),
            source_dashboardid: String::new(),
            server_version: version.clone(),
            authority_fingerprint: context.binding_fingerprint().to_owned(),
            local_fingerprint: local_fingerprint.to_owned(),
            name: name.to_owned(),
            create_params: params,
            content_fingerprint: fingerprint,
            requirements: CreateRequirements {
                contracts: Default::default(),
                unknown_widgets: Vec::new(),
                page_count,
                widget_count,
                reference_definitions: links.definitions,
                reference_consumers: links.edges,
                links_outside_page: Vec::new(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_composition_requires_one_complete_host_transition() {
        let change = |field, from_host, to_host| CompositionReferenceChange {
            field,
            from_host,
            to_host,
        };
        let old_hosts = [json!({"hostid":"10"}), json!({"hostid":"20"})];
        let new_hosts = [json!({"hostid":"10"}), json!({"hostid":"30"})];
        let old_items = vec![json!({"hostid":"20"}); 3];
        let allowed = |changes: &[CompositionReferenceChange<'_>]| {
            composition_reference_changes_allowed(changes, &old_items, &old_hosts, &new_hosts)
        };
        let transition = [
            change("ds.0.itemids.0", "20", "30"),
            change("ds.0.itemids.1", "20", "30"),
            change("itemid.0", "20", "30"),
        ];
        assert!(allowed(&transition));
        assert!(!allowed(&transition[..2]));
        assert!(!composition_reference_changes_allowed(
            &transition,
            &old_items,
            &old_hosts,
            &old_hosts
        ));
        assert!(!composition_reference_changes_allowed(
            &transition,
            &old_items,
            &new_hosts,
            &new_hosts
        ));
        assert!(!allowed(&[
            change("ds.0.itemids.0", "20", "30"),
            change("ds.0.itemids.1", "20", "30"),
            change("itemid.0", "10", "10"),
        ]));
        assert!(!allowed(&[
            change("ds.0.itemids.0", "20", "30"),
            change("ds.0.itemids.1", "20", "30"),
            change("itemid.0", "20", "10"),
        ]));
        assert!(!allowed(&[change("ds.0.itemids.0", "20", "20")]));
        assert!(allowed(&[change("ds.0.itemids.1", "20", "20")]));
        assert!(!allowed(&[]));
        let mut detail_items = old_items.clone();
        detail_items.push(json!({"hostid":"20"}));
        let allowed_detail = |changes: &[CompositionReferenceChange<'_>]| {
            composition_reference_changes_allowed(changes, &detail_items, &old_hosts, &new_hosts)
        };
        assert!(!allowed_detail(&transition));
        let complete: Vec<_> = transition
            .into_iter()
            .chain([change("itemid.0", "20", "30")])
            .collect();
        assert!(allowed_detail(&complete));
    }

    #[test]
    fn mixed_composition_host_replacement_keeps_metric_definition() {
        let item = json!({"key_":"probe.metric","value_type":"0","units":"ms"});
        assert_eq!(same_item_definition(&item, &item), Some(true));
        for (key, value) in [
            ("key_", json!("other.metric")),
            ("value_type", json!("3")),
            ("units", json!("s")),
        ] {
            let mut replacement = item.clone();
            replacement[key] = value;
            assert_eq!(same_item_definition(&item, &replacement), Some(false));
        }
    }

    #[test]
    fn graph_composition_uses_the_verified_page_and_widget_bounds() {
        let widgets: Vec<_> = (0..256)
            .map(|widget| {
                json!({
                    "x": (widget % 18) * 4, "y": (widget / 18) * 4, "width": 4, "height": 4,
                })
            })
            .collect();
        let mut document = json!({"pages":[{"widgets":widgets}]});
        assert_eq!(
            split_graph_documents(&document).map(|graphs| graphs.len()),
            Some(256)
        );
        document["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"))
            .push(json!({"x":64,"y":60,"width":4,"height":4}));
        assert!(split_graph_documents(&document).is_none());
        let page = json!({"widgets":[widgets[0]]});
        document["pages"] = json!(vec![page.clone(); 50]);
        assert_eq!(
            split_graph_documents(&document).map(|graphs| graphs.len()),
            Some(50)
        );
        document["pages"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("pages"))
            .push(page);
        assert!(split_graph_documents(&document).is_none());
    }

    fn explicit_graph() -> Value {
        json!({"name":"Graph","display_period":"30","auto_start":"1",
            "pages":[{"name":"Page","display_period":"0","widgets":[{
                "type":"svggraph","name":"Graph","x":"0","y":"0","width":"18","height":"4","view_mode":"0",
                "fields":[
                    {"name":"ds.0.dataset_type","type":"0","value":"0"},
                    {"name":"ds.0.itemids.0","type":"4","value":"11"},
                    {"name":"ds.0.color.0","type":"1","value":"FF0000"},
                    {"name":"ds.0.itemids.1","type":"4","value":"12"},
                    {"name":"ds.0.color.1","type":"1","value":"0040FF"},
                ]
            }]}],
        })
    }

    #[test]
    fn portable_graph_shape_rejects_unknown_fields_references_and_duplicates() {
        let graph = explicit_graph();
        assert!(
            matches!(GraphSources::from_document(&graph, false), Some(GraphSources::Explicit(ids)) if ids == ["11", "12"])
        );
        let mut unknown = graph.clone();
        unknown["pages"][0]["widgets"][0]["fields"][4]["name"] = json!("vendor.unknown");
        assert!(GraphSources::from_document(&unknown, false).is_none());
        let mut reference = graph.clone();
        reference["pages"][0]["widgets"][0]["fields"][1]["name"] =
            json!("ds.0.itemids.0._reference");
        assert!(GraphSources::from_document(&reference, false).is_none());
        let mut duplicate = graph;
        duplicate["pages"][0]["widgets"][0]["fields"][3]["value"] = json!("11");
        assert!(GraphSources::from_document(&duplicate, false).is_none());
    }

    #[test]
    fn host_labels_shape_preserves_the_field_without_extending_other_graph_contracts() {
        fn fields(graph: &mut Value) -> &mut Value {
            &mut graph["pages"][0]["widgets"][0]["fields"]
        }
        let mut graph = explicit_graph();
        let label_index = 5;
        fields(&mut graph)
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .push(json!({"name":"show_hostnames","type":"0","value":"0"}));
        let mut fingerprints = BTreeSet::new();
        for value in [json!("0"), json!(1), json!("2")] {
            fields(&mut graph)[label_index]["value"] = value;
            assert_eq!(
                explicit_graph_appearance(&graph, false),
                Some((vec!["11".into(), "12".into()], GraphAppearance::HostLabels))
            );
            assert!(
                fingerprints.insert(
                    GraphAppearance::HostLabels
                        .fingerprint(&graph)
                        .unwrap_or_else(|| panic!("fingerprint"))
                )
            );
            assert!(GraphSources::from_document(&graph, false).is_none());
            assert!(two_row_graph_ids(&graph, false).is_none());
        }
        for value in [json!("02"), json!(3), json!(-1), json!(true), json!(null)] {
            let mut invalid = graph.clone();
            fields(&mut invalid)[label_index]["value"] = value;
            assert!(explicit_graph_appearance(&invalid, false).is_none());
        }
        let mut invalid = graph.clone();
        fields(&mut invalid)[label_index]["type"] = json!("1");
        assert!(explicit_graph_appearance(&invalid, false).is_none());
        for extra in [
            fields(&mut graph)[label_index].clone(),
            json!({"name":"unsupported","type":0,"value":"0"}),
            json!({"name":"ds.0.hosts.0","type":1,"value":"*"}),
            json!({"name":"time_period._reference","type":1,"value":"ABCDE._timeperiod"}),
        ] {
            let mut invalid = graph.clone();
            fields(&mut invalid)
                .as_array_mut()
                .unwrap_or_else(|| panic!("fields"))
                .push(extra);
            assert!(explicit_graph_appearance(&invalid, false).is_none());
        }
        for (index, key, value) in [
            (0, "value", json!(1)),
            (3, "value", json!("11")),
            (4, "name", json!("ds.0.color.0")),
        ] {
            let mut invalid = graph.clone();
            fields(&mut invalid)[index][key] = value;
            assert!(explicit_graph_appearance(&invalid, false).is_none());
        }
        let mut nondefault = graph.clone();
        nondefault["auto_start"] = json!("0");
        assert!(explicit_graph_appearance(&nondefault, false).is_none());
        let mut multi = graph.clone();
        multi["pages"] = json!([graph["pages"][0], graph["pages"][0]]);
        assert!(explicit_graph_appearance(&multi, false).is_none());
    }

    #[test]
    fn host_labels_and_hidden_legend_are_bound_together() {
        let mut graph = explicit_graph();
        let fields = graph["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"));
        fields.push(json!({"name":"show_hostnames","type":0,"value":"2"}));
        fields.push(json!({"name":"legend","type":0,"value":"0"}));
        assert_eq!(
            explicit_graph_appearance(&graph, false),
            Some((
                vec!["11".into(), "12".into()],
                GraphAppearance::HostLabelsHiddenLegend
            ))
        );
        let original = GraphAppearance::HostLabelsHiddenLegend.fingerprint(&graph);
        let mut changed = graph.clone();
        changed["pages"][0]["widgets"][0]["fields"][5]["value"] = json!("1");
        assert_ne!(
            original,
            GraphAppearance::HostLabelsHiddenLegend.fingerprint(&changed)
        );
        changed["pages"][0]["widgets"][0]["fields"][6]["value"] = json!("1");
        assert!(explicit_graph_appearance(&changed, false).is_none());
        let mut duplicate = graph.clone();
        duplicate["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .push(json!({"name":"legend","type":0,"value":"0"}));
        assert!(explicit_graph_appearance(&duplicate, false).is_none());
    }

    #[test]
    fn hidden_legend_uses_its_own_fingerprint_and_accepts_only_the_disabled_form() {
        let mut graph = explicit_graph();
        assert!(super::super::clone_8_0::supported_content(&graph).is_some());
        graph["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .push(json!({"name":"legend","type":0,"value":"0"}));
        assert_eq!(
            explicit_graph_appearance(&graph, false),
            Some((
                vec!["11".into(), "12".into()],
                GraphAppearance::HiddenLegend
            ))
        );
        assert!(GraphSources::from_document(&graph, false).is_none());
        assert!(two_row_graph_ids(&graph, false).is_none());
        assert!(super::super::clone_8_0::supported_content(&graph).is_none());
        assert_ne!(
            GraphAppearance::HiddenLegend.fingerprint(&graph),
            GraphAppearance::HostLabels.fingerprint(&graph)
        );
        assert_ne!(
            GraphAppearance::HiddenLegend.fingerprint(&graph),
            content_fingerprint(&graph)
        );
        for field in [
            json!({"name":"legend","type":0,"value":"1"}),
            json!({"name":"legend","type":1,"value":"0"}),
            json!({"name":"legend","type":0,"value":"00"}),
            json!({"name":"legend_lines","type":0,"value":"2"}),
        ] {
            graph["pages"][0]["widgets"][0]["fields"][5] = field;
            assert!(explicit_graph_appearance(&graph, false).is_none());
        }
    }

    #[test]
    fn graph_and_item_shape_only_accepts_a_direct_distinct_item_on_the_same_page() {
        let mut mixed = explicit_graph();
        let item = json!({"type":"item","name":"Item","x":"18","y":"0","width":"12",
            "height":"4","view_mode":"0","fields":[{"name":"itemid.0","type":"4","value":"13"}]});
        mixed["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| unreachable!())
            .push(item);
        let supports_create = |doc: &Value| {
            split_graph_documents(doc)
                .and_then(|widgets| graph_and_item_sources(doc, &widgets, false))
                .is_some_and(|source| source.contract() == GRAPH_AND_ITEM_CONTRACT)
        };
        assert!(supports_create(&mixed));
        let mut reordered = mixed.clone();
        reordered["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| unreachable!())
            .reverse();
        assert!(supports_create(&reordered));
        let mut wrong_item = mixed.clone();
        for (key, value) in [
            ("name", json!("itemid.0._reference")),
            ("type", json!("1")),
            ("value", json!("11")),
        ] {
            wrong_item["pages"][0]["widgets"][1]["fields"][0][key] = value;
            assert!(!supports_create(&wrong_item));
            wrong_item["pages"][0]["widgets"][1]["fields"][0] =
                mixed["pages"][0]["widgets"][1]["fields"][0].clone();
        }
        let mut styled = mixed.clone();
        styled["pages"][0]["widgets"][1]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| unreachable!())
            .push(json!({"name":"show","type":"0","value":"1"}));
        assert!(!supports_create(&styled));
        let mut overlapping = mixed.clone();
        overlapping["pages"][0]["widgets"][1]["x"] = json!("17");
        assert!(!supports_create(&overlapping));
        let mut extra_page = mixed.clone();
        extra_page["pages"] = json!([mixed["pages"][0], explicit_graph()["pages"][0]]);
        assert!(!supports_create(&extra_page));

        mixed["dashboardid"] = json!("51");
        mixed["private"] = json!("1");
        mixed["userid"] = json!("52");
        mixed["users"] = json!([]);
        mixed["userGroups"] = json!([]);
        mixed["pages"][0]["dashboard_pageid"] = json!("53");
        mixed["pages"][0]["widgets"][0]["widgetid"] = json!("54");
        assert_eq!(graph_and_item_readback(&mixed), Some(false));
        mixed["pages"][0]["widgets"][1]["widgetid"] = json!("54");
        assert_eq!(graph_and_item_readback(&mixed), Some(false));
        mixed["pages"][0]["widgets"][1]["widgetid"] = json!("55");
        assert_eq!(graph_and_item_readback(&mixed), Some(true));
    }

    #[test]
    fn independent_role_update_changes_only_the_first_source_of_one_page() {
        let ids = |values: [[&str; 2]; 2]| values.map(|page| page.map(str::to_owned));
        let before = ids([["11", "12"], ["13", "14"]]);
        assert_eq!(
            replaced_independent_role(&before, &ids([["21", "12"], ["13", "14"]])),
            Some(0)
        );
        assert_eq!(
            replaced_independent_role(&before, &ids([["11", "12"], ["23", "14"]])),
            Some(1)
        );
        for unsupported in [
            [["11", "12"], ["13", "14"]],
            [["21", "12"], ["23", "14"]],
            [["11", "22"], ["13", "14"]],
            [["21", "22"], ["13", "14"]],
        ] {
            assert_eq!(replaced_independent_role(&before, &ids(unsupported)), None);
        }
    }

    #[test]
    fn mixed_pair_accepts_an_lld_instance_only_in_the_direct_item() {
        let mut inputs = Inputs {
            roleid: "7".to_owned(),
            items: vec![
                json!({"itemid":"11","flags":"0"}),
                json!({"itemid":"12","flags":"0"}),
                json!({"itemid":"13","flags":"0"}),
            ],
            hosts: Vec::new(),
            discovered_origins: Vec::new(),
        };
        assert!(mixed_pair_item_origin(&inputs, "13"));
        let lineage = ("template".to_owned(), "prototype".to_owned());
        inputs.discovered_origins.push(lineage.clone());
        inputs.items[0]["flags"] = json!("4");
        assert!(!mixed_pair_item_origin(&inputs, "13"));
        inputs.items[0]["flags"] = json!("0");
        inputs.items[2]["flags"] = json!("4");
        assert!(mixed_pair_item_origin(&inputs, "13"));
        inputs.discovered_origins.push(lineage);
        inputs.items[0]["flags"] = json!("4");
        assert!(!mixed_pair_item_origin(&inputs, "13"));
    }

    #[test]
    fn pattern_graph_and_item_requires_two_plain_selectors_and_distinct_readback_ids() {
        let mut dashboard = explicit_graph();
        dashboard["pages"][0]["widgets"][0]["fields"] = json!([
            {"name":"ds.0.dataset_type","type":"0","value":"1"},
            {"name":"ds.0.hosts.0","type":"1","value":"Host A"},
            {"name":"ds.0.hosts.1","type":"1","value":"Host B"},
            {"name":"ds.0.items.0","type":"1","value":"Metric *"},
            {"name":"ds.0.color","type":"1","value":"3366AA"},
        ]);
        let page = &mut dashboard["pages"][0];
        page["widgets"] = json!([page["widgets"][0], {
            "type":"item","name":"Item","x":"18","y":"0","width":"12","height":"4",
            "view_mode":"0","fields":[{"name":"itemid.0","type":"4","value":"13"}],
        }]);
        let supported = |raw: &Value| {
            let widgets = split_graph_documents(raw)?;
            assert!(graph_and_item_sources(raw, &widgets, false).is_none());
            pattern_graph_and_item_sources(raw, &widgets, false).map(|source| source.contract())
        };
        assert_eq!(supported(&dashboard), Some(PATTERN_GRAPH_AND_ITEM_CONTRACT));
        let mut exact = dashboard.clone();
        exact["pages"][0]["widgets"][0]["fields"][3]["value"] = json!("Metric");
        assert_eq!(supported(&exact), Some(PATTERN_GRAPH_AND_ITEM_CONTRACT));
        for (path, replacement) in [
            ("/pages/0/widgets/0/fields/1/value", json!("Host *")),
            ("/pages/0/widgets/0/fields/2/value", json!("Host A")),
            ("/pages/0/widgets/0/fields/3/value", json!("")),
            (
                "/pages/0/widgets/1/fields/0/name",
                json!("itemid.0._reference"),
            ),
            ("/pages/0/widgets/1/x", json!("17")),
        ] {
            let mut invalid = dashboard.clone();
            *invalid
                .pointer_mut(path)
                .unwrap_or_else(|| panic!("fixture path")) = replacement;
            assert!(supported(&invalid).is_none());
        }
        for (key, value) in [
            ("dashboardid", json!("51")),
            ("userid", json!("52")),
            ("private", json!("1")),
            ("users", json!([])),
            ("userGroups", json!([])),
        ] {
            dashboard[key] = value;
        }
        dashboard["pages"][0]["dashboard_pageid"] = json!("53");
        dashboard["pages"][0]["widgets"][0]["widgetid"] = json!("54");
        dashboard["pages"][0]["widgets"][1]["widgetid"] = json!("55");
        assert_eq!(pattern_graph_and_item_readback(&dashboard), Some(true));
        dashboard["pages"][0]["widgets"][1]["widgetid"] = json!("54");
        assert_eq!(pattern_graph_and_item_readback(&dashboard), Some(false));
    }

    #[test]
    fn mixed_composition_rejects_invalid_shape_and_server_ids() {
        let mut document = explicit_graph();
        let first = json!({"type":"item","name":"Item","x":"18","y":"0","width":"12",
            "height":"4","view_mode":"0","fields":[{"name":"itemid.0","type":"4","value":"13"}]});
        let mut second = first.clone();
        second["name"] = json!("Other Item");
        second["x"] = json!("30");
        second["fields"][0]["value"] = json!("14");
        let mut overview = document["pages"][0].clone();
        overview["widgets"] = json!([overview["widgets"][0], first, second]);
        let mut details = document["pages"][0].clone();
        details["name"] = json!("Details");
        details["widgets"][0]["fields"][1]["value"] = json!("15");
        details["widgets"][0]["fields"][3]["value"] = json!("16");
        document["pages"] = json!([overview, details]);
        let sources = |raw: &Value| {
            split_graph_documents(raw)
                .and_then(|widgets| graph_and_items_composition_sources(raw, &widgets, false))
        };
        assert_eq!(
            sources(&document).map(|sources| sources.contract()),
            Some(GRAPH_AND_ITEMS_COMPOSITION_CONTRACT)
        );
        let mut invalid = document.clone();
        invalid["pages"][0]["widgets"][2]["x"] = json!("29");
        assert!(sources(&invalid).is_none());
        let mut invalid = document.clone();
        invalid["pages"][1]["widgets"][0]["fields"][1]["value"] = json!("13");
        assert!(sources(&invalid).is_none());
        let mut invalid = document.clone();
        invalid["pages"][0]["widgets"][1]["fields"][0]["name"] = json!("itemid.0._reference");
        assert!(sources(&invalid).is_none());

        document["dashboardid"] = json!("51");
        document["userid"] = json!("52");
        document["private"] = json!("1");
        document["users"] = json!([]);
        document["userGroups"] = json!([]);
        document["pages"][0]["dashboard_pageid"] = json!("53");
        document["pages"][1]["dashboard_pageid"] = json!("54");
        document["pages"][0]["widgets"][0]["widgetid"] = json!("55");
        document["pages"][0]["widgets"][1]["widgetid"] = json!("56");
        document["pages"][0]["widgets"][2]["widgetid"] = json!("57");
        document["pages"][1]["widgets"][0]["widgetid"] = json!("58");
        assert_eq!(graph_and_items_composition_readback(&document), Some(true));
        for (pointer, value) in [
            ("/dashboardid", json!("0")),
            ("/pages/1/dashboard_pageid", json!("53")),
            ("/pages/1/widgets/0/widgetid", json!("55")),
            ("/pages/0/widgets/1/widgetid", Value::Null),
            ("/display_period", json!("120")),
        ] {
            let mut changed = document.clone();
            *changed
                .pointer_mut(pointer)
                .unwrap_or_else(|| panic!("fixture pointer")) = value;
            assert_eq!(graph_and_items_composition_readback(&changed), Some(false));
        }
        let details_item = json!({
            "widgetid":"59","type":"item","name":"Details Item","x":"18","y":"0","width":"12",
            "height":"4","view_mode":"0","fields":[{"name":"itemid.0","type":"4","value":"17"}],
        });
        document["pages"][1]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("details widgets"))
            .push(details_item);
        assert_eq!(graph_and_items_composition_readback(&document), Some(true));
        document["pages"][1]["widgets"][1]["fields"][0]["value"] = json!("13");
        assert_eq!(graph_and_items_composition_readback(&document), Some(false));
    }

    #[test]
    fn explicit_datasets_require_contiguous_rows_and_globally_distinct_items() {
        let fields = json!([
            {"name":"ds.0.dataset_type","type":"0","value":"0"},
            {"name":"ds.0.itemids.0","type":"4","value":"11"},
            {"name":"ds.0.color.0","type":"1","value":"FF0000"},
            {"name":"ds.1.dataset_type","type":"0","value":"0"},
            {"name":"ds.1.itemids.0","type":"4","value":"12"},
            {"name":"ds.1.color.0","type":"1","value":"0040FF"},
            {"name":"ds.1.itemids.1","type":"4","value":"13"},
            {"name":"ds.1.color.1","type":"1","value":"0040FF"},
        ]);
        let fields = fields.as_array().unwrap_or_else(|| unreachable!());
        assert_eq!(
            graph_item_ids(fields),
            Some(vec!["11".into(), "12".into(), "13".into()])
        );
        let mut duplicate = fields.clone();
        duplicate[4]["value"] = json!("11");
        assert!(graph_item_ids(&duplicate).is_none());
        let mut gap = fields.clone();
        gap[6]["name"] = json!("ds.1.itemids.2");
        assert!(graph_item_ids(&gap).is_none());
        let mut mixed = fields.clone();
        mixed[3]["value"] = json!("1");
        assert!(graph_item_ids(&mixed).is_none());
    }

    #[test]
    fn ordinary_item_lists_accept_one_row_and_contiguous_datasets_of_any_size() {
        let fields_for = |sizes: &[usize]| {
            let mut fields = Vec::new();
            let mut item = 11;
            for (dataset, rows) in sizes.iter().copied().enumerate() {
                fields.push(
                    json!({"type":"0","name":format!("ds.{dataset}.dataset_type"),"value":"0"}),
                );
                for row in 0..rows {
                    fields.push(
                        json!({"type":"4","name":format!("ds.{dataset}.itemids.{row}"),
                        "value":item.to_string()}),
                    );
                    fields.push(json!({"type":"1","name":format!("ds.{dataset}.color.{row}"),"value":"00B85C"}));
                    item += 1;
                }
            }
            fields.reverse();
            fields
        };
        for sizes in [
            &[1][..],
            &[8][..],
            &[2, 1, 21][..],
            &[49, 1][..],
            &[50][..],
            &[51][..],
            &[49, 2][..],
        ] {
            let fields = fields_for(sizes);
            assert_eq!(
                ordinary_explicit_item_ids(&fields),
                Some(
                    (11..11 + sizes.iter().sum::<usize>())
                        .map(|id| id.to_string())
                        .collect()
                )
            );
        }
        assert!(ordinary_explicit_item_ids(&[]).is_none());
        assert!(ordinary_explicit_item_ids(&fields_for(&[0])).is_none());
        let fields = fields_for(&[6, 8, 3]);
        for (name, value) in [
            ("ds.2.color.2", json!("oops")),
            ("ds.2.itemids.2", json!("11")),
            ("ds.1.dataset_type", json!("1")),
        ] {
            let mut malformed = fields.clone();
            malformed
                .iter_mut()
                .find(|field| field["name"] == name)
                .unwrap_or_else(|| panic!("fixture field"))["value"] = value;
            assert!(ordinary_explicit_item_ids(&malformed).is_none());
        }
        let mut sparse = fields.clone();
        sparse[0]["name"] = json!("ds.2.color.400000000");
        assert!(ordinary_explicit_item_ids(&sparse).is_none());
        let mut duplicate = fields;
        duplicate.push(duplicate[0].clone());
        assert!(ordinary_explicit_item_ids(&duplicate).is_none());
    }

    #[test]
    fn mixed_datasets_require_three_plain_masks_and_two_distinct_explicit_rows() {
        let fields = json!([
            {"name":"ds.0.dataset_type","type":"0","value":"1"},
            {"name":"ds.0.items.0","type":"1","value":"*ping*"},
            {"name":"ds.0.color","type":"1","value":"FF0000"},
            {"name":"ds.0.hosts.0","type":"1","value":"First*"},
            {"name":"ds.0.hosts.1","type":"1","value":"Second*"},
            {"name":"ds.0.hosts.2","type":"1","value":"Third*"},
            {"name":"ds.1.dataset_type","type":"0","value":"0"},
            {"name":"ds.1.itemids.0","type":"4","value":"11"},
            {"name":"ds.1.color.0","type":"1","value":"0040FF"},
            {"name":"ds.1.itemids.1","type":"4","value":"12"},
            {"name":"ds.1.color.1","type":"1","value":"00B85C"},
        ]);
        let fields = fields.as_array().unwrap_or_else(|| unreachable!());
        assert!(
            matches!(GraphSources::mixed(fields, 0, 1), Some(GraphSources::Mixed { explicit, .. }) if explicit == ["11", "12"])
        );
        let mut duplicate = fields.clone();
        duplicate[9]["value"] = json!("11");
        assert!(GraphSources::mixed(&duplicate, 0, 1).is_none());
        let mut with_tag = fields.clone();
        with_tag[5] = json!({"name":"ds.0.item_tags_evaltype","type":"0","value":"0"});
        assert!(GraphSources::mixed(&with_tag, 0, 1).is_none());
        let mut reversed = fields.clone();
        for field in &mut reversed {
            let name = field["name"].as_str().unwrap_or_else(|| unreachable!());
            field["name"] = if let Some(suffix) = name.strip_prefix("ds.0.") {
                json!(format!("ds.1.{suffix}"))
            } else {
                json!(name.replacen("ds.1.", "ds.0.", 1))
            };
        }
        assert!(
            matches!(GraphSources::mixed(&reversed, 1, 0), Some(GraphSources::Mixed { explicit, .. }) if explicit == ["11", "12"])
        );
        assert!(GraphSources::mixed(&reversed, 0, 1).is_none());
        assert!(graph_item_ids(&reversed).is_none());
    }

    #[test]
    fn paired_patterns_require_three_plain_masks_in_each_dataset() {
        let mut fields = paired_pattern_fields(["First*", "Second*", "Third*"]);
        assert!(matches!(
            GraphSources::paired_patterns(&fields),
            Some(GraphSources::PairedPatterns(_))
        ));
        fields[11]["name"] = json!("ds.1.item_tags.0.tag");
        assert!(GraphSources::paired_patterns(&fields).is_none());
        fields.pop();
        assert!(GraphSources::paired_patterns(&fields).is_none());
    }

    fn paired_pattern_fields(hosts: [&str; 3]) -> Vec<Value> {
        let mut fields = Vec::new();
        for (dataset, item) in [(0, "*ping*"), (1, "*uptime*")] {
            fields.extend([
                json!({"name":format!("ds.{dataset}.dataset_type"),"type":"0","value":"1"}),
                json!({"name":format!("ds.{dataset}.items.0"),"type":"1","value":item}),
                json!({"name":format!("ds.{dataset}.color"),"type":"1","value":"FF0000"}),
            ]);
            for (index, host) in hosts.into_iter().enumerate() {
                fields.push(
                    json!({"name":format!("ds.{dataset}.hosts.{index}"),"type":"1","value":host}),
                );
            }
        }
        fields
    }

    #[test]
    fn masked_graph_and_three_cards_reject_unproven_fields_sources_and_geometry() {
        let mut document = explicit_graph();
        let widgets = document["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("Graph fixture"));
        widgets[0]["fields"] = json!(paired_pattern_fields(["First", "Second", "Third"]));
        widgets.extend((0..3).map(|index| json!({
            "type":"item","name":"Card","x":(18 + 12 * index).to_string(),"y":"0","width":"12",
            "height":"4","view_mode":"0","fields":[{"name":"itemid.0","type":"4","value":(20 + index).to_string()}],
        })));
        let supported = |doc: &Value| {
            let Some(widgets) = split_graph_documents(doc) else {
                return false;
            };
            pattern_cards::PatternCards::from_document(doc, &widgets, false).is_some()
        };
        assert!(supported(&document));
        for (path, value) in [
            ("/pages/0/widgets/0/fields/3/value", json!("First*")),
            ("/pages/0/widgets/0/fields/6/value", json!("0")),
            ("/pages/0/widgets/3/fields/0/value", json!("21")),
            (
                "/pages/0/widgets/3/fields/0/name",
                json!("itemid.0._reference"),
            ),
            ("/pages/0/widgets/3/x", json!("30")),
        ] {
            let mut changed = document.clone();
            *changed
                .pointer_mut(path)
                .unwrap_or_else(|| panic!("fixture path")) = value;
            assert!(!supported(&changed), "{path}");
        }
        document["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("Graph and cards"))
            .pop();
        assert!(!supported(&document));
    }
}
