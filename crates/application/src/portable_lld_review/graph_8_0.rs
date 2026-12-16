// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use zdashstitch_core::formats::{
    Cardinality, DashboardRotation, ItemExpansion, Metric, MetricOrigin, MetricSelector, Page,
    ProjectRoot, RegistryState, Selection, TypedPortableBundle, Widget, ZabbixWidgetField,
    ZabbixWidgetFieldValue,
};

use super::{
    MaterializedPortableDashboard, VerifiedPortableLldEvidence, VerifiedSelection,
    sources::widget_sources,
};
use crate::workcopy::{WorkcopyError, WorkcopyService};
use crate::{clone_mapping::VisiblePatternMatch, portable_pattern_review::SavedPattern};
use zdashstitch_zabbix::{ConfirmedGraphOverlays, ConfirmedPatternDataset, SvgGraphItemMatch};

pub(crate) mod layout;
use zdashstitch_core::formats::Layout;

pub(crate) fn place_append_widgets(
    layouts: &[Layout],
    existing: &[[u16; 4]],
) -> Result<Vec<(u32, u32)>, WorkcopyError> {
    let auto: Vec<_> = layouts
        .iter()
        .map(|layout| match *layout {
            Layout::Auto { w, h } | Layout::Fixed { w, h, .. } => Layout::Auto { w, h },
        })
        .collect();
    Ok(layout::place_with_occupied(auto.iter(), None, existing)?
        .into_iter()
        .map(|[x, y, _, _]| (u32::from(x), u32::from(y)))
        .collect())
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Materialization<'a> {
    Graph,
    Create,
    RepeatedGrowth,
    SharedMixed,
    SharedGraphGrowth,
    LinkedUpdate,
    OrdinaryLinked,
    HostExpansion,
    LinkedMixedAppend,
    LinkedMixedItemAppend,
    Append(Option<&'a [(u32, u32)]>),
}

impl WorkcopyService {
    pub(crate) fn materialize_portable_graph_8_0(
        &self,
        evidence: &VerifiedPortableLldEvidence,
    ) -> Result<MaterializedPortableDashboard, WorkcopyError> {
        merge_dashboard(self.materialize_graph_groups(evidence, Materialization::Graph)?)
    }

    pub(crate) fn materialize_portable_create_8_0(
        &self,
        evidence: &VerifiedPortableLldEvidence,
    ) -> Result<MaterializedPortableDashboard, WorkcopyError> {
        merge_dashboard(self.materialize_graph_groups(evidence, Materialization::Create)?)
    }

    pub(crate) fn materialize_portable_repeated_growth_8_0(
        &self,
        evidence: &VerifiedPortableLldEvidence,
    ) -> Result<MaterializedPortableDashboard, WorkcopyError> {
        merge_dashboard(self.materialize_graph_groups(evidence, Materialization::RepeatedGrowth)?)
    }

    pub(crate) fn materialize_portable_shared_graph_growth_8_0(
        &self,
        evidence: &VerifiedPortableLldEvidence,
    ) -> Result<MaterializedPortableDashboard, WorkcopyError> {
        if !evidence.patterns.is_empty()
            || evidence
                .selections
                .iter()
                .any(|source| !source.require_saved_fingerprint)
        {
            return Err(unsupported());
        }
        merge_dashboard(
            self.materialize_graph_groups(evidence, Materialization::SharedGraphGrowth)?,
        )
    }

    pub(crate) fn materialize_portable_shared_mixed_8_0(
        &self,
        evidence: &VerifiedPortableLldEvidence,
    ) -> Result<MaterializedPortableDashboard, WorkcopyError> {
        merge_dashboard(self.materialize_graph_groups(evidence, Materialization::SharedMixed)?)
    }

    pub(crate) fn materialize_portable_linked_update_8_0(
        &self,
        evidence: &VerifiedPortableLldEvidence,
    ) -> Result<MaterializedPortableDashboard, WorkcopyError> {
        merge_dashboard(self.materialize_graph_groups(evidence, Materialization::LinkedUpdate)?)
    }

    /// Materialize a linked composition candidate. The adapter verifies its
    /// complete Create shape or the single mutation allowed on Update.
    pub(crate) fn materialize_portable_ordinary_linked_8_0(
        &self,
        evidence: &VerifiedPortableLldEvidence,
    ) -> Result<MaterializedPortableDashboard, WorkcopyError> {
        merge_dashboard(self.materialize_graph_groups(evidence, Materialization::OrdinaryLinked)?)
    }

    pub(crate) fn materialize_portable_host_expansion_8_0(
        &self,
        evidence: &VerifiedPortableLldEvidence,
    ) -> Result<MaterializedPortableDashboard, WorkcopyError> {
        merge_dashboard(self.materialize_graph_groups(evidence, Materialization::HostExpansion)?)
    }

    pub(crate) fn materialize_portable_linked_mixed_append_8_0(
        &self,
        evidence: &VerifiedPortableLldEvidence,
    ) -> Result<Vec<MaterializedPortableDashboard>, WorkcopyError> {
        self.materialize_graph_groups(evidence, Materialization::LinkedMixedAppend)?
            .into_iter()
            .map(|widgets| merge_dashboard(vec![widgets]))
            .collect()
    }

    pub(crate) fn materialize_portable_linked_mixed_item_append_8_0(
        &self,
        evidence: &VerifiedPortableLldEvidence,
    ) -> Result<MaterializedPortableDashboard, WorkcopyError> {
        merge_dashboard(
            self.materialize_graph_groups(evidence, Materialization::LinkedMixedItemAppend)?,
        )
    }

    pub(crate) fn materialize_portable_append_8_0(
        &self,
        evidence: &VerifiedPortableLldEvidence,
        placements: Option<&[(u32, u32)]>,
    ) -> Result<Vec<MaterializedPortableDashboard>, WorkcopyError> {
        let grouped =
            self.materialize_graph_groups(evidence, Materialization::Append(placements))?;
        if grouped
            .iter()
            .flatten()
            .any(|widget| widget.document["pages"][0]["widgets"][0]["type"] == "item")
        {
            return Ok(vec![merge_dashboard(grouped)?]);
        }
        Ok(grouped.into_iter().flatten().collect())
    }

    pub(crate) fn materialize_portable_graphs_8_0(
        &self,
        evidence: &VerifiedPortableLldEvidence,
    ) -> Result<Vec<MaterializedPortableDashboard>, WorkcopyError> {
        Ok(self
            .materialize_graph_groups(evidence, Materialization::Graph)?
            .into_iter()
            .flatten()
            .collect())
    }

    fn materialize_graph_groups(
        &self,
        evidence: &VerifiedPortableLldEvidence,
        mode: Materialization<'_>,
    ) -> Result<Vec<Vec<MaterializedPortableDashboard>>, WorkcopyError> {
        if evidence.version.to_string() != "8.0.0" {
            return Err(unsupported());
        }
        let (revision, bundle) = self.load_portable_source_draft(&evidence.local_id)?;
        if revision != evidence.revision
            || super::bundle_fingerprint(&bundle)? != evidence.draft_fingerprint
        {
            return Err(WorkcopyError::new("workcopy_revision_conflict"));
        }
        let (name, pages) = match &bundle.project.root {
            ProjectRoot::Dashboard(dashboard) => (&dashboard.name, dashboard.pages.as_slice()),
            ProjectRoot::Page(page) => (&page.name, std::slice::from_ref(page)),
        };
        if pages.iter().flat_map(|page| &page.widgets).any(|widget| {
            matches!(
                widget,
                Widget::Zabbix {
                    header: Some(_),
                    ..
                }
            )
        }) {
            return Err(unsupported());
        }
        let shared_mixed = (mode == Materialization::SharedMixed)
            .then(|| shared_mixed_shape(&bundle).ok_or_else(unsupported))
            .transpose()?;
        let with_item = match (mode, &evidence.scope) {
            (Materialization::Graph | Materialization::SharedGraphGrowth, _) => false,
            (Materialization::Create, _) => check_portable_item_create(&bundle)?,
            (Materialization::RepeatedGrowth, None) if repeated_growth_role(&bundle).is_some() => {
                true
            }
            (Materialization::RepeatedGrowth, _) => return Err(unsupported()),
            (Materialization::SharedMixed, None)
                if evidence.patterns.is_empty()
                    && evidence
                        .selections
                        .iter()
                        .all(|selection| selection.require_saved_fingerprint) =>
            {
                true
            }
            (Materialization::SharedMixed, _) => return Err(unsupported()),
            (Materialization::LinkedUpdate, None) => {
                supports_item_composition(&bundle)
                    || supports_pattern_cards(&bundle)
                    || supports_independent_role_pairs(&bundle)
                    || supports_independent_role_expansion(&bundle)
                    || check_portable_item_pair_in_dashboard(&bundle, true)
                        .ok_or_else(unsupported)?
            }
            (Materialization::LinkedUpdate, Some(_)) => return Err(unsupported()),
            (Materialization::OrdinaryLinked, None) if evidence.patterns.is_empty() => true,
            (Materialization::OrdinaryLinked, _) => return Err(unsupported()),
            (Materialization::HostExpansion, None) if supports_host_expansion(&bundle) => true,
            (Materialization::HostExpansion, _) => return Err(unsupported()),
            (Materialization::LinkedMixedAppend, None)
                if matches!(bundle.project.root, ProjectRoot::Dashboard(_))
                    && (2..=3).contains(&pages.len())
                    && pages.iter().all(|page| {
                        check_portable_item_pair(&bundle, page.widgets.iter(), false) == Some(true)
                    }) =>
            {
                true
            }
            (Materialization::LinkedMixedAppend, _) => return Err(unsupported()),
            (Materialization::LinkedMixedItemAppend, None)
                if matches!(bundle.project.root, ProjectRoot::Dashboard(_))
                    && matches!(pages, [page]
                        if (3..=4).contains(&page.widgets.len())
                            && page.widgets.iter().filter(|widget| known_graph(widget)).count() == 1
                            && page.widgets.iter().filter(|widget| portable_numeric_item(&bundle, widget)).count()
                                == page.widgets.len() - 1) =>
            {
                true
            }
            (Materialization::LinkedMixedItemAppend, _) => return Err(unsupported()),
            (Materialization::Append(_), None) => {
                check_portable_item_pair_in_dashboard(&bundle, false).ok_or_else(unsupported)?
            }
            (Materialization::Append(_), Some(scope)) => {
                let page = pages.get(scope.page_index).ok_or_else(unsupported)?;
                let widgets = scope
                    .widgets
                    .iter()
                    .filter_map(|index| page.widgets.get(*index));
                let direct_item = matches!(mode, Materialization::Append(Some([_])))
                    && widgets.clone().count() == 1
                    && widgets.clone().all(|widget| {
                        portable_numeric_item(&bundle, widget) || portable_lld_card(&bundle, widget)
                    });
                if direct_item || is_pattern_cards(&bundle, widgets.clone()) {
                    true
                } else {
                    check_portable_item_pair(&bundle, widgets, true).ok_or_else(unsupported)?
                }
            }
        };
        let rotation = match &bundle.project.root {
            ProjectRoot::Dashboard(dashboard) if mode == Materialization::Create => {
                dashboard.rotation
            }
            _ => None,
        }
        .unwrap_or(DashboardRotation::LEGACY_DEFAULT);
        let groups = match &evidence.scope {
            Some(scope) => vec![(
                scope.page_index,
                scope.widgets.iter().copied().collect::<Vec<_>>(),
            )],
            None if (1..=zdashstitch_zabbix::MAX_PORTABLE_GRAPH_PAGES).contains(&pages.len()) => {
                pages
                    .iter()
                    .enumerate()
                    .map(|(index, page)| (index, (0..page.widgets.len()).collect()))
                    .collect()
            }
            None => return Err(unsupported()),
        };
        let mut materialized_pages = Vec::with_capacity(groups.len());
        for (page_index, widgets) in groups {
            if !(1..=zdashstitch_zabbix::MAX_PORTABLE_APPEND_WIDGETS).contains(&widgets.len()) {
                return Err(unsupported());
            }
            let page = pages.get(page_index).ok_or_else(unsupported)?;
            let mut materialized_widgets = Vec::with_capacity(widgets.len());
            for widget_index in widgets {
                let widget = page.widgets.get(widget_index).ok_or_else(unsupported)?;
                let address = (page_index, widget_index);
                if mode == Materialization::OrdinaryLinked
                    && matches!(widget, Widget::Zabbix { registry_state, fields, .. }
                        if *registry_state != RegistryState::Known
                            || fields.iter().any(|field| field.registry_state != RegistryState::Known))
                {
                    return Err(unsupported());
                }
                if with_item
                    && let Widget::ItemValue {
                        expansion: ItemExpansion::WidgetPerHost,
                        title,
                        layout,
                        ..
                    } = widget
                {
                    if !matches!(
                        mode,
                        Materialization::Create
                            | Materialization::RepeatedGrowth
                            | Materialization::SharedMixed
                    ) || evidence.scope.is_some()
                    {
                        return Err(unsupported());
                    }
                    let (count, selections) = if let Some(shape) = &shared_mixed {
                        let start = evidence
                            .selections
                            .iter()
                            .position(|source| {
                                (source.page_index, source.widget_index, source.field_index)
                                    == (page_index, widget_index, 0)
                            })
                            .ok_or_else(unsupported)?;
                        let count = shape.slots.len();
                        (
                            count,
                            evidence
                                .selections
                                .get(start..start + count)
                                .ok_or_else(unsupported)?,
                        )
                    } else if mode == Materialization::RepeatedGrowth {
                        let (_, slots) = repeated_growth_role(&bundle).ok_or_else(unsupported)?;
                        (slots.len(), growth_card_selections(evidence, slots.len())?)
                    } else if let Some((count, mode)) = mixed_repeated_create_shape(&bundle) {
                        (count, mixed_card_selections(evidence, count, mode)?)
                    } else {
                        (
                            portable_repeated_item_count(&bundle).ok_or_else(unsupported)?,
                            evidence.selections.as_slice(),
                        )
                    };
                    let fields = repeated_item_value_fields(selections, address, count)?;
                    materialized_widgets.extend(
                        fields
                            .into_iter()
                            .map(|fields| (layout.clone(), "item", title.as_str(), fields)),
                    );
                    continue;
                }
                let (kind, title, fields) = match widget {
                    Widget::Graph { title, .. }
                        if !evidence.patterns.iter().any(|saved| {
                            (saved.review.page_index, saved.review.widget_index) == address
                        }) =>
                    {
                        (
                            "svggraph",
                            title.as_str(),
                            explicit_fields(
                                &bundle,
                                widget,
                                evidence,
                                address,
                                if matches!(
                                    mode,
                                    Materialization::RepeatedGrowth
                                        | Materialization::SharedGraphGrowth
                                        | Materialization::SharedMixed
                                ) {
                                    4
                                } else {
                                    3
                                },
                            )?,
                        )
                    }
                    Widget::Zabbix {
                        widget_type,
                        name,
                        fields,
                        ..
                    } if widget_type == "svggraph" => (
                        "svggraph",
                        name.as_str(),
                        portable_fields(fields, evidence, address, mode)?,
                    ),
                    Widget::Zabbix {
                        name, widget_type, ..
                    } if matches!(
                        mode,
                        Materialization::Create | Materialization::OrdinaryLinked
                    ) && widget_type == "clock" =>
                    {
                        let fields = copied_clock_fields(widget)
                            .ok_or_else(unsupported)?
                            .iter()
                            .map(|field| json!({"name":field.name,"type":"0","value":"1"}))
                            .collect();
                        ("clock", name.as_str(), fields)
                    }
                    _ if with_item => (
                        "item",
                        item_value_title(widget).ok_or_else(unsupported)?,
                        item_value_fields(&bundle, widget, evidence, address)?,
                    ),
                    _ => return Err(unsupported()),
                };
                materialized_widgets.push((widget.layout().clone(), kind, title, fields));
            }
            if materialized_widgets.len() > zdashstitch_zabbix::MAX_PORTABLE_APPEND_WIDGETS {
                return Err(unsupported());
            }
            let placements = match mode {
                Materialization::Append(placements) => placements,
                _ => None,
            };
            let geometry = layout::place(
                materialized_widgets.iter().map(|(layout, ..)| layout),
                placements,
            )?;
            let mut materialized_page = Vec::with_capacity(materialized_widgets.len());
            for ((_, kind, title, fields), [x, y, width, height]) in
                materialized_widgets.into_iter().zip(geometry)
            {
                materialized_page.push(MaterializedPortableDashboard {
                    document: json!({
                        "name":name,"display_period":rotation.display_period.to_string(),
                        "auto_start":u8::from(rotation.auto_start).to_string(),
                        "pages":[{"name":page.name,"display_period":page.display_period.unwrap_or(0).to_string(),"widgets":[{
                            "type":kind,"name":title,"x":x.to_string(),"y":y.to_string(),
                            "width":width.to_string(),"height":height.to_string(),"view_mode":"0","fields":fields,
                        }]}],
                    }),
                });
            }
            materialized_pages.push(materialized_page);
        }
        Ok(materialized_pages)
    }
}

fn merge_dashboard(
    grouped: Vec<Vec<MaterializedPortableDashboard>>,
) -> Result<MaterializedPortableDashboard, WorkcopyError> {
    let mut result = grouped
        .first()
        .and_then(|page| page.first())
        .ok_or_else(unsupported)?
        .document
        .clone();
    let mut pages = Vec::with_capacity(grouped.len());
    for page in grouped {
        let mut merged = page.first().ok_or_else(unsupported)?.document["pages"][0].clone();
        merged["widgets"] = json!(
            page.into_iter()
                .map(|widget| widget.document["pages"][0]["widgets"][0].clone())
                .collect::<Vec<_>>()
        );
        pages.push(merged);
    }
    result["pages"] = json!(pages);
    Ok(MaterializedPortableDashboard { document: result })
}

pub(crate) fn ordinary_linked_create(bundle: &TypedPortableBundle) -> bool {
    let Some(pages) = default_dashboard_pages(bundle) else {
        return false;
    };
    let mut has_consumer = false;
    pages.iter().flat_map(|page| &page.widgets).all(|widget| {
        if !matches!(widget.layout(), Layout::Fixed { .. }) {
            return false;
        }
        if let Widget::Zabbix {
            fields,
            widget_type,
            ..
        } = widget
            && widget_type == "svggraph"
            && fields
                .iter()
                .any(|field| field.name == "ds.0.itemids.0._reference")
        {
            has_consumer = true;
        }
        known_graph(widget) || portable_numeric_item(bundle, widget)
    }) && has_consumer
}

pub(crate) fn check_portable_item_create(
    bundle: &TypedPortableBundle,
) -> Result<bool, WorkcopyError> {
    if linked_period_fields(bundle).is_some() {
        return Ok(false);
    }
    if supports_item_composition(bundle)
        || supports_independent_role_pairs(bundle)
        || supports_pattern_cards(bundle)
        || copied_graph_pair_with_items(bundle).is_some()
        || copied_graph_pair_and_items_two_pages(bundle).is_some()
        || copied_graph_pair_and_items_three_pages(bundle).is_some()
        || copied_graph_item_and_clocks(bundle)?.is_some()
        || portable_repeated_item_count(bundle).is_some()
        || portable_graph_and_repeated_item_count(bundle).is_some()
    {
        return Ok(true);
    }
    check_portable_item_pair_in_dashboard(bundle, true)
        .ok_or_else(|| WorkcopyError::new("portable_create_item_unverified"))
}

pub(crate) fn portable_repeated_item_count(bundle: &TypedPortableBundle) -> Option<usize> {
    let [card] = single_default_dashboard_page_widgets(bundle)? else {
        return None;
    };
    let count = repeated_item_slots(bundle, card)?.len();
    matches!(count, 2 | 3).then_some(count)
}

pub(crate) fn portable_graph_and_repeated_item_count(
    bundle: &TypedPortableBundle,
) -> Option<usize> {
    mixed_repeated_create_shape(bundle).map(|(count, _)| count)
}

pub(crate) fn repeated_growth_role(bundle: &TypedPortableBundle) -> Option<(&str, &[String])> {
    let [Widget::Graph { series, .. }, card] = single_default_dashboard_page_widgets(bundle)?
    else {
        return None;
    };
    let [series] = series.as_slice() else {
        return None;
    };
    let Widget::ItemValue { hosts, metric, .. } = card else {
        return None;
    };
    let slots = repeating_slots(bundle, card)?;
    ((3..=4).contains(&slots.len()) && &series.hosts == hosts && &series.metric == metric)
        .then_some((hosts.role.as_str(), slots))
}

pub(crate) struct SharedMixedShape<'a> {
    pub(crate) role: &'a str,
    pub(crate) slots: &'a [String],
    pub(crate) groups: Vec<(usize, bool)>,
}

pub(crate) fn shared_mixed_shape(bundle: &TypedPortableBundle) -> Option<SharedMixedShape<'_>> {
    let ProjectRoot::Dashboard(root) = &bundle.project.root else {
        return None;
    };
    if !(2..=4).contains(&root.pages.len())
        || root
            .rotation
            .is_some_and(|rotation| rotation != DashboardRotation::LEGACY_DEFAULT)
    {
        return None;
    }
    let card = root
        .pages
        .iter()
        .flat_map(|page| &page.widgets)
        .find(|widget| matches!(widget, Widget::ItemValue { .. }))?;
    let Widget::ItemValue { hosts, .. } = card else {
        return None;
    };
    let role = hosts.role.as_str();
    let slots = repeated_item_slots(bundle, card)?;
    if !(2..=4).contains(&slots.len()) {
        return None;
    }
    let mut groups = Vec::new();
    let (mut graphs, mut cards, mut unchanged, mut card_pages) = (0, 0, 0, 0);
    for page in &root.pages {
        let old_cards = cards;
        for widget in &page.widgets {
            match widget {
                Widget::Graph { series, .. } => {
                    let shares_role = matches!(series.as_slice(), [row] if row.hosts == *hosts);
                    let sources = widget_sources(&bundle.project.roles, widget).ok()?;
                    if !sources.iter().all(|source| {
                        source.metric.is_some_and(|metric| {
                            ordinary_numeric_metric(bundle, metric.catalog, metric.metric)
                        })
                    }) {
                        return None;
                    }
                    if shares_role {
                        graphs += 1;
                    } else if sources.len() == 2
                        && !series.iter().any(|row| {
                            row.hosts.role == role && row.hosts.selection != Selection::Slot
                        })
                    {
                        unchanged += 1;
                    } else {
                        return None;
                    }
                    groups.push((1, shares_role));
                }
                Widget::ItemValue {
                    hosts: card_hosts, ..
                } if card_hosts == hosts => {
                    repeated_item_slots(bundle, widget)?;
                    cards += 1;
                    groups.push((slots.len(), true));
                }
                _ => return None,
            }
        }
        card_pages += usize::from(cards != old_cards);
    }
    ((2..=4).contains(&graphs)
        && (2..=3).contains(&cards)
        && card_pages >= 2
        && unchanged <= 1
        && groups.iter().map(|(width, _)| width).sum::<usize>() <= 16)
        .then_some(SharedMixedShape {
            role,
            slots,
            groups,
        })
}

enum MixedSourceMode {
    Legacy,
    Shared,
    Disjoint,
}

fn mixed_repeated_create_shape(bundle: &TypedPortableBundle) -> Option<(usize, MixedSourceMode)> {
    let [graph @ Widget::Graph { .. }, card] = single_default_dashboard_page_widgets(bundle)?
    else {
        return None;
    };
    let slots = repeating_slots(bundle, card)?;
    let count = slots.len();
    let Widget::ItemValue { hosts, metric, .. } = card else {
        return None;
    };
    if numeric_metric_origin(bundle, &metric.catalog, &metric.metric)
        == Some(MetricOrigin::LldPrototype)
    {
        let Widget::Graph { series, .. } = graph else {
            return None;
        };
        // A discovered source is allowed only for the two-slot starting shape
        // that can grow: one shared role, one prototype, one choice per slot.
        return matches!(series.as_slice(), [row] if count == 2
            && row.hosts == *hosts && row.metric == *metric)
        .then_some((count, MixedSourceMode::Shared));
    }
    if !(2..=16).contains(&count) {
        return None;
    }
    let sources = widget_sources(&bundle.project.roles, graph).ok()?;
    let [first, second] = sources.as_slice() else {
        return None;
    };
    if ![first, second].into_iter().all(|source| {
        source
            .metric
            .is_some_and(|metric| ordinary_numeric_metric(bundle, metric.catalog, metric.metric))
    }) {
        return None;
    }
    if count <= 3 {
        return Some((count, MixedSourceMode::Legacy));
    }
    if ![first, second]
        .into_iter()
        .zip(slots)
        .all(|(source, slot)| source.role == hosts.role && source.slot == Some(slot.as_str()))
    {
        return None;
    }
    let first_metric = first.metric?;
    let second_metric = second.metric?;
    let first_ref = (first_metric.catalog, first_metric.metric);
    let second_ref = (second_metric.catalog, second_metric.metric);
    let card_ref = (metric.catalog.as_str(), metric.metric.as_str());
    if first_ref == card_ref && second_ref == card_ref {
        return Some((count, MixedSourceMode::Shared));
    }
    let key = |(catalog, metric)| match &numeric_metric(bundle, catalog, metric)?.selector {
        MetricSelector::Key(key) if !key.is_empty() => Some(key),
        _ => None,
    };
    let (first_key, second_key, card_key) = (key(first_ref)?, key(second_ref)?, key(card_ref)?);
    (first_key != card_key
        && second_key != card_key
        && (first_key != second_key || first_ref == second_ref))
        .then_some((count, MixedSourceMode::Disjoint))
}

fn default_dashboard_pages(bundle: &TypedPortableBundle) -> Option<&[Page]> {
    let ProjectRoot::Dashboard(dashboard) = &bundle.project.root else {
        return None;
    };
    if dashboard
        .rotation
        .unwrap_or(DashboardRotation::LEGACY_DEFAULT)
        != DashboardRotation::LEGACY_DEFAULT
    {
        return None;
    }
    Some(&dashboard.pages)
}

fn single_default_dashboard_page_widgets(bundle: &TypedPortableBundle) -> Option<&[Widget]> {
    let [page] = default_dashboard_pages(bundle)? else {
        return None;
    };
    Some(&page.widgets)
}

pub(crate) fn copied_graph_pair_with_items(
    bundle: &TypedPortableBundle,
) -> Option<([&Widget; 2], usize)> {
    let widgets = single_default_dashboard_page_widgets(bundle)?;
    if !(3..=6).contains(&widgets.len()) {
        return None;
    }
    Some((copied_graph_pair(bundle, widgets)?, widgets.len() - 2))
}

pub(crate) fn copied_graph_pair_and_items_two_pages(
    bundle: &TypedPortableBundle,
) -> Option<Vec<(&Page, &Widget)>> {
    let [first, second] = default_dashboard_pages(bundle)? else {
        return None;
    };
    let (main, other, singleton) = match (first.widgets.as_slice(), second.widgets.as_slice()) {
        ([singleton], main) if (4..=6).contains(&main.len()) => (second, first, singleton),
        (main, [singleton]) if (4..=6).contains(&main.len()) => (first, second, singleton),
        _ => return None,
    };
    if !matches!(singleton.layout(), Layout::Fixed { .. }) {
        return None;
    }
    let mut graphs = copied_graph_pair(bundle, &main.widgets)?
        .map(|widget| (main, widget))
        .to_vec();
    if copied_graph(singleton) {
        graphs.push((other, singleton));
    } else if !copied_numeric_item(bundle, singleton) {
        return None;
    }
    Some(graphs)
}

fn copied_graph(widget: &Widget) -> bool {
    matches!(widget, Widget::Zabbix { .. }) && known_graph(widget)
}

fn is_clock(widget: &Widget) -> bool {
    matches!(widget, Widget::Zabbix { widget_type, .. } if widget_type == "clock")
}

fn copied_clock_fields(widget: &Widget) -> Option<&[ZabbixWidgetField]> {
    let Widget::Zabbix {
        widget_type,
        registry_state: RegistryState::Known,
        fields,
        layout: Layout::Fixed { .. },
        ..
    } = widget
    else {
        return None;
    };
    if widget_type != "clock" {
        return None;
    }
    match fields.as_slice() {
        [] => Some(fields),
        [field]
            if field.name == "clock_type"
                && field.field_type == 0
                && field.registry_state == RegistryState::Known
                && matches!(field.value, ZabbixWidgetFieldValue::Integer { value: 1 }) =>
        {
            Some(fields)
        }
        _ => None,
    }
}

pub(crate) fn copied_widget_blocker(
    page_index: usize,
    widget_index: usize,
    reason: &'static str,
) -> WorkcopyError {
    WorkcopyError::new("portable_copied_widget_unverified")
        .with("page_number", (page_index + 1).to_string())
        .with("widget_number", (widget_index + 1).to_string())
        .with("reason", reason)
}

pub(crate) fn copied_graph_item_and_clocks(
    bundle: &TypedPortableBundle,
) -> Result<Option<(usize, usize)>, WorkcopyError> {
    let Some([first, second]) = default_dashboard_pages(bundle) else {
        return Ok(None);
    };
    let (main_index, main, other_index, clock) =
        match (first.widgets.as_slice(), second.widgets.as_slice()) {
            ([_, _, _], [clock]) => (0, first, 1, clock),
            ([clock], [_, _, _]) => (1, second, 0, clock),
            _ => return Ok(None),
        };
    if !is_clock(clock) && !main.widgets.iter().any(is_clock) {
        return Ok(None);
    }
    if copied_clock_fields(clock).is_none() {
        return Err(copied_widget_blocker(other_index, 0, "clock"));
    }
    let mut kinds = BTreeSet::new();
    let mut graph_index = None;
    for (index, widget) in main.widgets.iter().enumerate() {
        let blocked = |reason| copied_widget_blocker(main_index, index, reason);
        if !matches!(widget.layout(), Layout::Fixed { .. }) {
            return Err(blocked("layout"));
        }
        let kind = if copied_graph(widget) {
            graph_index = Some(index);
            "graph"
        } else if copied_numeric_item(bundle, widget) {
            "item"
        } else if copied_clock_fields(widget).is_some() {
            "clock"
        } else {
            return Err(blocked(if is_clock(widget) { "clock" } else { "widget" }));
        };
        if !kinds.insert(kind) {
            return Err(blocked("duplicate"));
        }
    }
    Ok(graph_index.map(|index| (main_index, index)))
}

pub(crate) fn copied_graph_pair_and_items_three_pages(
    bundle: &TypedPortableBundle,
) -> Option<Vec<(&Page, &Widget)>> {
    let pages = default_dashboard_pages(bundle)?;
    if pages.len() != 3 {
        return None;
    }
    let mut main = None;
    let mut graph = None;
    let mut cards = None;
    for page in pages {
        match page.widgets.as_slice() {
            [widget]
                if graph.is_none()
                    && matches!(widget.layout(), Layout::Fixed { .. })
                    && copied_graph(widget) =>
            {
                graph = Some((page, widget));
            }
            [first, second]
                if cards.is_none()
                    && [first, second].iter().all(|widget| {
                        matches!(widget.layout(), Layout::Fixed { .. })
                            && copied_numeric_item(bundle, widget)
                    }) =>
            {
                cards = Some(());
            }
            widgets if main.is_none() && (4..=6).contains(&widgets.len()) => {
                main = Some(copied_graph_pair(bundle, widgets)?.map(|widget| (page, widget)));
            }
            _ => return None,
        }
    }
    cards?;
    let [first, second] = main?;
    Some(vec![first, second, graph?])
}

fn copied_numeric_item(bundle: &TypedPortableBundle, widget: &Widget) -> bool {
    matches!(widget, Widget::Zabbix { widget_type, fields, .. }
    if widget_type == "item" && matches!(fields.as_slice(), [ZabbixWidgetField {
        value: ZabbixWidgetFieldValue::Metric { .. }, ..
    }])) && portable_numeric_item(bundle, widget)
}

fn copied_graph_pair<'a>(
    bundle: &TypedPortableBundle,
    widgets: &'a [Widget],
) -> Option<[&'a Widget; 2]> {
    let mut graphs = Vec::new();
    for widget in widgets {
        if !matches!(widget.layout(), Layout::Fixed { .. }) {
            return None;
        }
        if copied_graph(widget) {
            graphs.push(widget);
        } else if !copied_numeric_item(bundle, widget) {
            return None;
        }
    }
    graphs.try_into().ok()
}

fn repeated_item_slots<'a>(
    bundle: &'a TypedPortableBundle,
    widget: &Widget,
) -> Option<&'a [String]> {
    let Widget::ItemValue { metric, .. } = widget else {
        return None;
    };
    if !ordinary_numeric_metric(bundle, &metric.catalog, &metric.metric) {
        return None;
    }
    repeating_slots(bundle, widget)
}

fn repeating_slots<'a>(bundle: &'a TypedPortableBundle, widget: &Widget) -> Option<&'a [String]> {
    let Widget::ItemValue {
        expansion: ItemExpansion::WidgetPerHost,
        metric,
        hosts,
        layout: Layout::Auto { .. },
        ..
    } = widget
    else {
        return None;
    };
    if hosts.selection != Selection::All || hosts.slot_id.is_some() {
        return None;
    }
    let role = bundle.project.roles.get(&hosts.role)?;
    (role.cardinality == Cardinality::Many
        && matches!(
            numeric_metric_origin(bundle, &metric.catalog, &metric.metric),
            Some(MetricOrigin::HostItem | MetricOrigin::TemplateItem | MetricOrigin::LldPrototype)
        ))
    .then_some(role.slots.as_deref()?)
}

fn ordinary_numeric_metric(bundle: &TypedPortableBundle, catalog: &str, metric: &str) -> bool {
    matches!(
        numeric_metric_origin(bundle, catalog, metric),
        Some(MetricOrigin::HostItem | MetricOrigin::TemplateItem)
    )
}

fn supports_pattern_cards(bundle: &TypedPortableBundle) -> bool {
    let ProjectRoot::Dashboard(dashboard) = &bundle.project.root else {
        return false;
    };
    let [page] = dashboard.pages.as_slice() else {
        return false;
    };
    is_pattern_cards(bundle, page.widgets.iter())
}

fn is_pattern_cards<'a>(
    bundle: &TypedPortableBundle,
    widgets: impl Iterator<Item = &'a Widget> + Clone,
) -> bool {
    let mut cards = widgets.clone().filter(|widget| !known_graph(widget));
    widgets.clone().count() == 4
        && widgets.clone().any(|widget| {
            matches!(widget,
            Widget::Zabbix { widget_type, registry_state: RegistryState::Known, fields, .. }
            if widget_type == "svggraph" && fields.iter().any(|field| matches!(field.value,
                ZabbixWidgetFieldValue::DynamicPattern { .. })))
        })
        && matches!((cards.next(), cards.next(), cards.next(), cards.next()), (Some(a), Some(b), Some(c), None)
            if portable_numeric_item(bundle, a) && portable_numeric_item(bundle, b)
                && (portable_numeric_item(bundle, c) || portable_lld_card(bundle, c)))
}

fn supports_item_composition(bundle: &TypedPortableBundle) -> bool {
    let ProjectRoot::Dashboard(dashboard) = &bundle.project.root else {
        return false;
    };
    let [overview, details] = dashboard.pages.as_slice() else {
        return false;
    };
    let page = |widgets: &[Widget], items| {
        widgets.len() == items + 1
            && widgets.iter().filter(|widget| known_graph(widget)).count() == 1
            && widgets
                .iter()
                .filter(|widget| portable_numeric_item(bundle, widget))
                .count()
                == items
    };
    page(&overview.widgets, 2) && (page(&details.widgets, 0) || page(&details.widgets, 1))
}

fn supports_independent_role_pairs(bundle: &TypedPortableBundle) -> bool {
    let ProjectRoot::Dashboard(dashboard) = &bundle.project.root else {
        return false;
    };
    let [first, second] = dashboard.pages.as_slice() else {
        return false;
    };
    let pair = |page: &zdashstitch_core::formats::Page| {
        let [
            Widget::Graph { series, .. },
            item @ Widget::ItemValue { metric, hosts, .. },
        ] = page.widgets.as_slice()
        else {
            return None;
        };
        let [a, b] = series.as_slice() else {
            return None;
        };
        (a.metric == b.metric
            && *metric == a.metric
            && *hosts == a.hosts
            && a.hosts.role == b.hosts.role
            && a.hosts.selection == Selection::Slot
            && b.hosts.selection == Selection::Slot
            && a.hosts.slot_id != b.hosts.slot_id
            && portable_numeric_item_origin(bundle, item) == Some(MetricOrigin::TemplateItem))
        .then(|| (a.hosts.role.clone(), a.metric.catalog.clone()))
    };
    matches!((pair(first), pair(second)),
        (Some((first_role, first_catalog)), Some((second_role, second_catalog)))
            if first_role != second_role && first_catalog != second_catalog)
}

fn supports_independent_role_expansion(bundle: &TypedPortableBundle) -> bool {
    let ProjectRoot::Dashboard(dashboard) = &bundle.project.root else {
        return false;
    };
    let [first, second] = dashboard.pages.as_slice() else {
        return false;
    };
    let pair = |page: &zdashstitch_core::formats::Page| {
        let [
            Widget::Graph { series, .. },
            item @ Widget::ItemValue { metric, hosts, .. },
        ] = page.widgets.as_slice()
        else {
            return None;
        };
        let first = series.first()?;
        let slots = series
            .iter()
            .map(|s| s.hosts.slot_id.as_ref())
            .collect::<BTreeSet<_>>();
        ((2..=3).contains(&series.len())
            && *metric == first.metric
            && *hosts == first.hosts
            && series[1].metric == first.metric
            && series.iter().all(|s| {
                s.metric.catalog == first.metric.catalog
                    && s.hosts.role == first.hosts.role
                    && s.hosts.selection == Selection::Slot
                    && s.hosts.slot_id.is_some()
            })
            && slots.len() == series.len()
            && portable_numeric_item_origin(bundle, item) == Some(MetricOrigin::TemplateItem))
        .then(|| {
            (
                first.hosts.role.clone(),
                first.metric.catalog.clone(),
                series.len(),
            )
        })
    };
    matches!((pair(first), pair(second)),
        (Some((a, ac, al)), Some((b, bc, bl))) if a != b && ac != bc && al + bl >= 5)
}

fn supports_host_expansion(bundle: &TypedPortableBundle) -> bool {
    let ProjectRoot::Dashboard(dashboard) = &bundle.project.root else {
        return false;
    };
    let [overview, details] = dashboard.pages.as_slice() else {
        return false;
    };
    matches!(details.widgets.as_slice(), [graph] if known_graph(graph))
        && overview.widgets.len() == 4
        && overview
            .widgets
            .iter()
            .filter(|widget| known_graph(widget))
            .count()
            == 1
        && overview
            .widgets
            .iter()
            .filter(|widget| portable_numeric_item(bundle, widget))
            .count()
            == 3
        && overview
            .widgets
            .last()
            .is_some_and(|widget| portable_numeric_item(bundle, widget))
}

fn check_portable_item_pair_in_dashboard(
    bundle: &TypedPortableBundle,
    allow_lld_instance: bool,
) -> Option<bool> {
    let ProjectRoot::Dashboard(dashboard) = &bundle.project.root else {
        return Some(false);
    };
    let pair = check_portable_item_pair(
        bundle,
        dashboard.pages.iter().flat_map(|page| &page.widgets),
        allow_lld_instance,
    );
    pair.filter(|with_item| !with_item || dashboard.pages.len() == 1)
}

fn check_portable_item_pair<'a>(
    bundle: &TypedPortableBundle,
    widgets: impl Iterator<Item = &'a Widget>,
    allow_lld_instance: bool,
) -> Option<bool> {
    let widgets: Vec<_> = widgets.collect();
    if !widgets.iter().any(|widget| {
        matches!(widget, Widget::ItemValue { .. })
            || matches!(widget, Widget::Zabbix { widget_type, .. } if widget_type == "item")
    }) {
        return Some(false);
    }
    let &[first, second] = widgets.as_slice() else {
        return None;
    };
    let (item, graph) = if item_value_title(first).is_some() {
        (first, second)
    } else {
        (second, first)
    };
    let direct_lld_instance = allow_lld_instance && portable_lld_card(bundle, item);
    (known_graph(graph) && (direct_lld_instance || portable_numeric_item(bundle, item)))
        .then_some(true)
}

fn portable_lld_card(bundle: &TypedPortableBundle, widget: &Widget) -> bool {
    matches!(widget, Widget::Zabbix { fields, .. }
    if matches!(fields.as_slice(), [ZabbixWidgetField {
        value: ZabbixWidgetFieldValue::LldInstance { .. }, ..
    }])) && portable_numeric_item_origin(bundle, widget) == Some(MetricOrigin::LldPrototype)
}

fn known_graph(widget: &Widget) -> bool {
    match widget {
        Widget::Graph { .. } => true,
        Widget::Zabbix {
            widget_type,
            registry_state: RegistryState::Known,
            ..
        } => widget_type == "svggraph",
        _ => false,
    }
}

fn portable_numeric_item(bundle: &TypedPortableBundle, widget: &Widget) -> bool {
    matches!(
        portable_numeric_item_origin(bundle, widget),
        Some(MetricOrigin::HostItem | MetricOrigin::TemplateItem)
    )
}

fn portable_numeric_item_origin(
    bundle: &TypedPortableBundle,
    widget: &Widget,
) -> Option<MetricOrigin> {
    item_value_title(widget)?;
    let sources = widget_sources(&bundle.project.roles, widget).ok()?;
    let [source] = sources.as_slice() else {
        return None;
    };
    let reference = source.metric?;
    numeric_metric_origin(bundle, reference.catalog, reference.metric)
}

fn numeric_metric_origin(
    bundle: &TypedPortableBundle,
    catalog: &str,
    metric_id: &str,
) -> Option<MetricOrigin> {
    numeric_metric(bundle, catalog, metric_id).map(|metric| metric.origin)
}

fn numeric_metric<'a>(
    bundle: &'a TypedPortableBundle,
    catalog: &str,
    metric_id: &str,
) -> Option<&'a Metric> {
    bundle
        .catalogs
        .get(catalog)?
        .metrics
        .iter()
        .find(|metric| metric.id == metric_id)
        .filter(|metric| metric.value_type.is_numeric())
}

fn item_value_title(widget: &Widget) -> Option<&str> {
    match widget {
        Widget::ItemValue {
            title,
            expansion: ItemExpansion::Single,
            ..
        } => Some(title),
        Widget::Zabbix {
            widget_type,
            name,
            registry_state: RegistryState::Known,
            fields,
            ..
        } if widget_type == "item"
            && matches!(fields.as_slice(), [ZabbixWidgetField {
                name, field_type: 4, registry_state: RegistryState::Known,
                value: ZabbixWidgetFieldValue::Metric { .. } | ZabbixWidgetFieldValue::LldInstance { .. },
            }] if name == "itemid.0") =>
        {
            Some(name)
        }
        _ => None,
    }
}

fn item_value_fields(
    bundle: &TypedPortableBundle,
    widget: &Widget,
    evidence: &VerifiedPortableLldEvidence,
    address: (usize, usize),
) -> Result<Vec<Value>, WorkcopyError> {
    let fields = item_value_field_sets(bundle, widget, evidence, address)?;
    let [fields] = <[Vec<Value>; 1]>::try_from(fields).map_err(|_| unsupported())?;
    Ok(fields)
}

fn item_value_field_sets(
    bundle: &TypedPortableBundle,
    widget: &Widget,
    evidence: &VerifiedPortableLldEvidence,
    address: (usize, usize),
) -> Result<Vec<Vec<Value>>, WorkcopyError> {
    let sources = widget_sources(&bundle.project.roles, widget)?;
    let selections: Vec<_> = evidence
        .selections
        .iter()
        .filter(|selection| (selection.page_index, selection.widget_index) == address)
        .map(|selection| (selection.field_index, selection.itemid.as_deref()))
        .collect();
    let indices: Vec<_> = sources.iter().map(|source| source.field_index).collect();
    checked_item_value_fields(&indices, &selections)
}

fn mixed_card_selections(
    evidence: &VerifiedPortableLldEvidence,
    count: usize,
    mode: MixedSourceMode,
) -> Result<&[VerifiedSelection], WorkcopyError> {
    let [first, second, cards @ ..] = evidence.selections.as_slice() else {
        return Err(unsupported());
    };
    if cards.len() != count
        || !evidence.patterns.is_empty()
        || first.hostid == second.hostid
        || first.itemid == second.itemid
        || ![first, second]
            .into_iter()
            .enumerate()
            .all(|(index, series)| {
                (series.page_index, series.widget_index, series.field_index) == (0, 0, index)
                    && cards.iter().any(|card| card.hostid == series.hostid)
            })
        || !evidence.selections.iter().all(|selection| {
            selection.require_saved_fingerprint
                && valid_source_id(&selection.hostid)
                && selection.itemid.as_deref().is_some_and(valid_source_id)
        })
    {
        return Err(unsupported());
    }
    let [first_card, second_card, ..] = cards else {
        return Err(unsupported());
    };
    let paired_hosts = first.hostid == first_card.hostid && second.hostid == second_card.hostid;
    let shared_first_two =
        paired_hosts && first.itemid == first_card.itemid && second.itemid == second_card.itemid;
    let any_shared_item = [first, second]
        .iter()
        .any(|row| cards.iter().any(|card| row.itemid == card.itemid));
    let valid = match mode {
        MixedSourceMode::Legacy => !any_shared_item || shared_first_two,
        MixedSourceMode::Shared => shared_first_two,
        MixedSourceMode::Disjoint => paired_hosts && !any_shared_item,
    };
    if !valid {
        return Err(unsupported());
    }
    Ok(cards)
}

impl VerifiedPortableLldEvidence {
    pub(crate) fn require_full_mixed_sharing(&self, count: usize) -> Result<(), WorkcopyError> {
        mixed_card_selections(self, count, MixedSourceMode::Shared).map(|_| ())
    }
}

fn growth_card_selections(
    evidence: &VerifiedPortableLldEvidence,
    count: usize,
) -> Result<&[VerifiedSelection], WorkcopyError> {
    let (rows, cards) = evidence
        .selections
        .split_at_checked(count)
        .ok_or_else(unsupported)?;
    if cards.len() != count
        || !evidence.patterns.is_empty()
        || !rows
            .iter()
            .zip(cards)
            .enumerate()
            .all(|(index, (row, card))| {
                (row.page_index, row.widget_index, row.field_index) == (0, 0, index)
                    && row.require_saved_fingerprint
                    && card.require_saved_fingerprint
                    && row.hostid == card.hostid
                    && row.itemid == card.itemid
            })
    {
        return Err(unsupported());
    }
    Ok(cards)
}

fn valid_source_id(id: &str) -> bool {
    zdashstitch_zabbix::is_zabbix_id(id) && !id.starts_with('0')
}

fn repeated_item_value_fields(
    selections: &[VerifiedSelection],
    address: (usize, usize),
    count: usize,
) -> Result<Vec<Vec<Value>>, WorkcopyError> {
    if selections.len() != count {
        return Err(unsupported());
    }
    let mut hosts = BTreeSet::new();
    let mut items = BTreeSet::new();
    selections
        .iter()
        .enumerate()
        .map(|(index, selection)| {
            let itemid = selection.itemid.as_deref().ok_or_else(unsupported)?;
            let hostid = selection.hostid.as_str();
            if (selection.page_index, selection.widget_index) != address
                || selection.field_index != index
                || ![hostid, itemid].into_iter().all(valid_source_id)
                || !hosts.insert(hostid)
                || !items.insert(itemid)
            {
                return Err(unsupported());
            }
            Ok(vec![item_value_field(itemid)])
        })
        .collect()
}

fn item_value_field(id: &str) -> Value {
    json!({"type":"4","name":"itemid.0","value":id})
}

/// Bind each logical card to its own independently verified source, in slot order.
fn checked_item_value_fields(
    indices: &[usize],
    selections: &[(usize, Option<&str>)],
) -> Result<Vec<Vec<Value>>, WorkcopyError> {
    if indices.is_empty() || indices.len() > 256 || indices.len() != selections.len() {
        return Err(unsupported());
    }
    let mut seen = BTreeSet::new();
    indices
        .iter()
        .zip(selections)
        .map(|(&expected, &(actual, item))| {
            let id = item
                .filter(|id| zdashstitch_zabbix::is_zabbix_id(id))
                .ok_or_else(unsupported)?;
            if expected != actual || !seen.insert(expected) {
                return Err(unsupported());
            }
            Ok(vec![item_value_field(id)])
        })
        .collect()
}

fn unsupported() -> WorkcopyError {
    WorkcopyError::new("portable_materialization_unsupported")
}

fn explicit_fields(
    bundle: &zdashstitch_core::formats::TypedPortableBundle,
    graph: &Widget,
    evidence: &VerifiedPortableLldEvidence,
    address: (usize, usize),
    max_discovered_graph_hosts: usize,
) -> Result<Vec<Value>, WorkcopyError> {
    let sources = widget_sources(&bundle.project.roles, graph)?;
    const COLORS: [&str; 6] = ["FF0000", "0040FF", "00B85C", "BF00FF", "FF8000", "A94614"];
    let selections: Vec<_> = evidence
        .selections
        .iter()
        .filter(|selection| (selection.page_index, selection.widget_index) == address)
        .collect();
    if sources.is_empty() || selections.len() != sources.len() {
        return Err(unsupported());
    }
    let mut hosts = BTreeSet::new();
    let mut items = BTreeSet::new();
    let mut has_discovered = false;
    let mut fields = vec![json!({"type":"0","name":"ds.0.dataset_type","value":"0"})];
    for (slot, (source, selection)) in sources.into_iter().zip(selections).enumerate() {
        if selection.field_index != source.field_index {
            return Err(unsupported());
        }
        let reference = source.metric.ok_or_else(unsupported)?;
        let metric = bundle
            .catalogs
            .get(reference.catalog)
            .and_then(|catalog| {
                catalog
                    .metrics
                    .iter()
                    .find(|metric| metric.id == reference.metric)
            })
            .ok_or_else(unsupported)?;
        if !metric.value_type.is_numeric() {
            return Err(unsupported());
        }
        has_discovered |= matches!(
            metric.origin,
            MetricOrigin::LldPrototype | MetricOrigin::DiscoveredItem
        );
        let id = selection.itemid.as_deref().ok_or_else(unsupported)?;
        hosts.insert(&selection.hostid);
        if !items.insert(id) {
            return Err(unsupported());
        }
        let color = source
            .color
            .and_then(|color| color.strip_prefix('#'))
            .unwrap_or(COLORS[slot % COLORS.len()]);
        fields.push(json!({"type":"4","name":format!("ds.0.itemids.{slot}"),"value":id}));
        fields.push(json!({"type":"1","name":format!("ds.0.color.{slot}"),"value":color.to_ascii_uppercase()}));
    }
    if has_discovered
        && (!(2..=max_discovered_graph_hosts).contains(&hosts.len()) || items.len() > COLORS.len())
    {
        return Err(unsupported());
    }
    Ok(fields)
}

pub(super) fn dynamic_group_fields(bundle: &TypedPortableBundle) -> Option<&[ZabbixWidgetField]> {
    let [widget] = single_default_dashboard_page_widgets(bundle)? else {
        return None;
    };
    let Widget::Zabbix {
        fields,
        widget_type,
        ..
    } = widget
    else {
        return None;
    };
    let mut wildcard = false;
    if widget_type != "svggraph"
        || !fields.iter().all(|field| {
            let parts: Vec<_> = field.name.split('.').collect();
            match (parts.as_slice(), &field.value) {
                (
                    ["ds", "0" | "1", "hosts", "0" | "1" | "2"],
                    ZabbixWidgetFieldValue::DynamicPattern { value, .. },
                ) => {
                    wildcard |= value.contains('*');
                    field.field_type == 1
                }
                (
                    ["ds", "0" | "1", "items", "0"],
                    ZabbixWidgetFieldValue::DynamicPattern { .. },
                )
                | (["ds", "0" | "1", "color"], ZabbixWidgetFieldValue::String { .. }) => {
                    field.field_type == 1
                }
                (
                    ["ds", "0" | "1", "dataset_type"],
                    ZabbixWidgetFieldValue::Integer { value: 1 },
                ) => field.field_type == 0,
                _ => false,
            }
        })
    {
        return None;
    }
    wildcard.then_some(fields)
}

pub(crate) fn linked_period_fields(
    bundle: &TypedPortableBundle,
) -> Option<(usize, usize, &[ZabbixWidgetField])> {
    let ProjectRoot::Dashboard(root) = &bundle.project.root else {
        return None;
    };
    if root.rotation.unwrap_or(DashboardRotation::LEGACY_DEFAULT)
        != DashboardRotation::LEGACY_DEFAULT
    {
        return None;
    }
    let [first, second] = root.pages.as_slice() else {
        return None;
    };
    let clock_period = second.display_period.unwrap_or(0);
    if first.display_period.unwrap_or(0) != 0 || !matches!(clock_period, 0 | 60) {
        return None;
    }
    let ([provider, consumer], [clock]) = (first.widgets.as_slice(), second.widgets.as_slice())
    else {
        return None;
    };
    if copied_clock_fields(clock)?.len() != 1 {
        return None;
    }
    let [provider_fields, consumer_fields] = [provider, consumer].map(|widget| match widget {
        Widget::Zabbix {
            widget_type,
            registry_state: RegistryState::Known,
            layout: Layout::Fixed { .. },
            fields,
            ..
        } if widget_type == "svggraph" => Some(fields.as_slice()),
        _ => None,
    });
    let (provider, consumer) = (provider_fields?, consumer_fields?);
    let lld = provider
        .iter()
        .filter(|field| matches!(field.value, ZabbixWidgetFieldValue::LldInstance { .. }))
        .count();
    let rows = lld
        + provider
            .iter()
            .filter(|field| matches!(field.value, ZabbixWidgetFieldValue::Metric { .. }))
            .count();
    let masks = consumer
        .iter()
        .filter(|field| matches!(field.value, ZabbixWidgetFieldValue::DynamicPattern { .. }))
        .count();
    if (clock_period == 60 && lld == 0) || provider.len() != 2 + 2 * rows {
        return None;
    }
    let standard = matches!(
        (rows, consumer.len(), masks),
        (2 | 3, 6, 3) | (2, 10, 3) | (2, 11, 6)
    ) && (lld == 0 || (lld == 1 && masks == 3));
    let overlaid = clock_period == 60
        && matches!(
            (rows, lld, consumer.len(), masks),
            (2, 1 | 2, 12, 6) | (3, 2, 12, 6) | (3, 2, 13, 7)
        )
        && linked_period_overlay_problem_selector(consumer).is_some();
    if !standard && !overlaid {
        return None;
    }
    fn link<'a>(fields: &'a [ZabbixWidgetField], key: &str) -> Option<&'a str> {
        let mut links = fields
            .iter()
            .filter(|field| field.name == "reference" || field.name.ends_with("._reference"));
        let field = links.next()?;
        if links.next().is_some()
            || field.name != key
            || field.field_type != 1
            || field.registry_state != RegistryState::Known
        {
            return None;
        }
        match &field.value {
            ZabbixWidgetFieldValue::String { value } => Some(value),
            _ => None,
        }
    }
    let reference = link(provider, "reference")?;
    let consumed = link(consumer, "time_period._reference")?.strip_suffix("._timeperiod")?;
    (reference == consumed
        && reference.len() == 5
        && reference.bytes().all(|byte| byte.is_ascii_uppercase()))
    .then_some((0, 1, consumer))
}

fn linked_period_overlay_problem_selector(fields: &[ZabbixWidgetField]) -> Option<usize> {
    let field = |key| fields.iter().find(|field| field.name == key);
    let mask = |key| match field(key)? {
        ZabbixWidgetField {
            field_type: 1,
            registry_state: RegistryState::Known,
            value: ZabbixWidgetFieldValue::DynamicPattern { value, .. },
            ..
        } => Some(value.as_str()),
        _ => None,
    };
    let enabled = |key| {
        matches!(
            field(key),
            Some(ZabbixWidgetField {
                field_type: 0,
                registry_state: RegistryState::Known,
                value: ZabbixWidgetFieldValue::Integer { value: 1 },
                ..
            })
        )
    };
    let items = mask("ds.0.items.0")?;
    let problem_host = mask("problemhosts.0")?;
    if mask("or.0.hosts.0")? != "*"
        || mask("or.0.items.0")? != items
        || !items.is_ascii()
        || !items.contains('*')
        || !enabled("or.0.invert_values")
        || !enabled("show_problems")
        || !enabled("graph_item_problems")
    {
        return None;
    }
    ["ds.0.hosts.0", "ds.0.hosts.1"]
        .into_iter()
        .position(|key| mask(key) == Some(problem_host))
}

pub(super) fn confirmed_group(
    fields: &[ZabbixWidgetField],
    patterns: &[SavedPattern],
    reviews: &BTreeMap<usize, Vec<VisiblePatternMatch>>,
) -> Result<Vec<ConfirmedPatternDataset>, WorkcopyError> {
    let changed = || WorkcopyError::new("portable_pattern_review_changed");
    let by_name: BTreeMap<_, _> = patterns
        .iter()
        .map(|saved| {
            (
                fields[saved.review.field_index].name.as_str(),
                &saved.review,
            )
        })
        .collect();
    if by_name.len() != patterns.len() {
        return Err(changed());
    }
    let mut sets = Vec::new();
    let targets = |review: &crate::portable_pattern_review::PortablePatternReviewRequest| {
        review
            .targets
            .iter()
            .map(|slot| slot.host.hostid.clone())
            .collect::<BTreeSet<_>>()
    };
    let matching_items = |rows: &[VisiblePatternMatch]| {
        let mut items = rows
            .iter()
            .map(|matched| {
                Ok(SvgGraphItemMatch {
                    hostid: matched.hostid.clone(),
                    itemid: matched.itemid.clone().ok_or_else(changed)?,
                    name: matched.item_name.clone().ok_or_else(changed)?,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        items.sort_by(|a, b| a.itemid.cmp(&b.itemid));
        Ok::<_, WorkcopyError>(items)
    };
    let problem_selector = linked_period_overlay_problem_selector(fields);
    let overlay_count = if problem_selector.is_some() { 3 } else { 0 };
    for dataset in 0..=1 {
        let Some(item) = by_name.get(format!("ds.{dataset}.items.0").as_str()) else {
            continue;
        };
        let target_hosts = targets(item);
        let mut host_masks = Vec::new();
        let mut covered = BTreeSet::new();
        for row in 0..=2 {
            let Some(hosts) = by_name.get(format!("ds.{dataset}.hosts.{row}").as_str()) else {
                break;
            };
            if targets(hosts) != target_hosts {
                return Err(changed());
            }
            let mut matching_hosts = BTreeSet::new();
            for matched in reviews.get(&hosts.field_index).ok_or_else(changed)? {
                if !matched.selected
                    || matched.itemid.is_some()
                    || !covered.insert(matched.hostid.clone())
                {
                    return Err(changed());
                }
                matching_hosts.insert(matched.hostid.clone());
            }
            if matching_hosts.is_empty() {
                return Err(changed());
            }
            host_masks.push(matching_hosts);
        }
        if !(2..=3).contains(&target_hosts.len()) || covered != target_hosts {
            return Err(changed());
        }
        let item_matches = matching_items(reviews.get(&item.field_index).ok_or_else(changed)?)?;
        let overlays = if dataset == 0
            && let Some(selector) = problem_selector
        {
            let matches = |name| {
                let review = by_name.get(name).ok_or_else(changed)?;
                if targets(review) != target_hosts {
                    return Err(changed());
                }
                reviews.get(&review.field_index).ok_or_else(changed)
            };
            let override_hosts = matches("or.0.hosts.0")?
                .iter()
                .map(|row| {
                    if !row.selected || row.itemid.is_some() {
                        return Err(changed());
                    }
                    Ok(row.hostid.clone())
                })
                .collect::<Result<BTreeSet<_>, _>>()?;
            let override_items = matching_items(matches("or.0.items.0")?)?;
            let [problem] = matches("problemhosts.0")?.as_slice() else {
                return Err(changed());
            };
            if override_hosts != target_hosts
                || !item_matches
                    .iter()
                    .filter(|item| target_hosts.contains(&item.hostid))
                    .eq(&override_items)
                || problem.itemid.is_some()
                || !problem.selected
                || host_masks
                    .get(selector)
                    .is_none_or(|hosts| hosts.len() != 1 || !hosts.contains(&problem.hostid))
            {
                return Err(changed());
            }
            Some(ConfirmedGraphOverlays {
                override_hosts,
                override_items,
                problem_host: problem.hostid.clone(),
            })
        } else {
            None
        };
        sets.push(ConfirmedPatternDataset {
            target_hosts,
            host_masks,
            item_matches,
            overlays,
        });
    }
    if sets.is_empty()
        || sets
            .iter()
            .map(|dataset| dataset.host_masks.len() + 1)
            .sum::<usize>()
            + overlay_count
            != patterns.len()
    {
        return Err(changed());
    }
    Ok(sets)
}

fn portable_fields(
    fields: &[ZabbixWidgetField],
    evidence: &VerifiedPortableLldEvidence,
    address: (usize, usize),
    mode: Materialization<'_>,
) -> Result<Vec<Value>, WorkcopyError> {
    let dynamic_group = mode == Materialization::Create && evidence.dynamic_group.is_some();
    let pattern_count = evidence
        .patterns
        .iter()
        .filter(|saved| (saved.review.page_index, saved.review.widget_index) == address)
        .count();
    let selection_count = evidence
        .selections
        .iter()
        .filter(|selection| (selection.page_index, selection.widget_index) == address)
        .count();
    if (pattern_count != 0 && evidence.visibility_role.is_none())
        || (selection_count == 0
            && pattern_count == 0
            && !(mode == Materialization::OrdinaryLinked
                && fields.iter().any(|field| {
                    field.name == "ds.0.itemids.0._reference"
                        && field.field_type == 1
                        && matches!(field.value, ZabbixWidgetFieldValue::String { .. })
                })))
    {
        return Err(unsupported());
    }
    let mut used_patterns = 0;
    let mut used_items = 0;
    let mut dataset_host_masks = [0; 2];
    let mut pattern_scope = None;
    let mut rows = Vec::with_capacity(fields.len());
    for (field_index, field) in fields.iter().enumerate() {
        let value = match &field.value {
            ZabbixWidgetFieldValue::Integer { value } => value.to_string(),
            ZabbixWidgetFieldValue::String { value } => value.clone(),
            ZabbixWidgetFieldValue::DynamicPattern { value, .. } => {
                let saved = evidence
                    .patterns
                    .iter()
                    .find(|saved| {
                        (saved.review.page_index, saved.review.widget_index) == address
                            && saved.review.field_index == field_index
                    })
                    .ok_or_else(unsupported)?;
                let targets: BTreeSet<_> = saved
                    .review
                    .targets
                    .iter()
                    .map(|slot| slot.host.hostid.as_str())
                    .collect();
                if !(2..=3).contains(&targets.len())
                    || pattern_scope.get_or_insert_with(|| targets.clone()) != &targets
                {
                    return Err(unsupported());
                }
                if let Some(dataset) = ["ds.0.hosts.", "ds.1.hosts."]
                    .into_iter()
                    .position(|prefix| field.name.starts_with(prefix))
                {
                    if !dynamic_group
                        && !evidence.selected_single_host_patterns.contains(&(
                            address.0,
                            address.1,
                            field_index,
                        ))
                    {
                        return Err(unsupported());
                    }
                    dataset_host_masks[dataset] += 1;
                }
                used_patterns += 1;
                value.clone()
            }
            ZabbixWidgetFieldValue::Metric { .. } | ZabbixWidgetFieldValue::LldInstance { .. } => {
                let selection = evidence
                    .selections
                    .iter()
                    .find(|selection| {
                        (selection.page_index, selection.widget_index) == address
                            && selection.field_index == field_index
                    })
                    .ok_or_else(unsupported)?;
                used_items += 1;
                selection.itemid.clone().ok_or_else(unsupported)?
            }
            _ => return Err(unsupported()),
        };
        rows.push(json!({"name":field.name,"type":field.field_type.to_string(),"value":value}));
    }
    if used_patterns != pattern_count
        || used_items != selection_count
        || !dynamic_group
            && pattern_scope.is_some_and(|scope| {
                dataset_host_masks == [0, 0]
                    || dataset_host_masks
                        .iter()
                        .any(|&count| count != 0 && count != scope.len())
            })
    {
        return Err(unsupported());
    }
    Ok(rows)
}

#[cfg(test)]
pub(crate) mod repeated_item_tests {
    use super::*;
    use crate::{
        offline_dashboards::{OfflineDashboard, OfflineDashboardStore},
        portable_lld_review::PortableSourceEntry,
    };
    use zdashstitch_core::formats::{HostSelection, MetricReference};

    fn repeated_draft(slots: &[&str], width: u16, height: u16) -> Value {
        json!({
            "project":{
                "format":"zdashstitch.project/v5","project_id":"demo","kind":"dashboard",
                "declared_compatibility":{"minimum":"8.0.0"},"provenance":{"kind":"local"},
                "roles":{"hosts":{"cardinality":"many","slots":slots}},
                "catalogs":[{"id":"metrics","file":"metrics/metrics.yaml"}],
                "root":{"kind":"global","id":"demo","name":"Repeated items",
                    "rotation":{"auto_start":true,"display_period":30},"pages":[
                    {"id":"page","name":"Overview","widgets":[
                        {"id":"repeat","type":"item_value","title":"Memory",
                            "expansion":"widget_per_host",
                            "hosts":{"role":"hosts","selection":"all"},
                            "metric":{"catalog":"metrics","metric":"memory"},
                            "layout":{"mode":"auto","w":width,"h":height}}
                    ]}
                ]}
            },
            "catalogs":{"metrics":{"format":"zdashstitch.metrics/v1","catalog_id":"metrics",
                "source":{"kind":"manual"},"export_profile":"portable_with_public_keys",
                "diagnostics":[],"metrics":[
                    {"id":"memory","name":"Memory","selector":{"kind":"key","value":"demo.memory"},
                        "value_type":"numeric_unsigned","units":"B","origin":"host_item"}
                ]
            }}
        })
    }

    pub(crate) fn mixed_draft(slots: &[&str]) -> Value {
        let mut draft = repeated_draft(slots, 12, 4);
        let graph_slots = if slots.len() == 2 {
            vec![json!({"role":"hosts","selection":"all"})]
        } else {
            [slots[0], slots[1]]
                .map(|slot| json!({"role":"hosts","selection":"slot","slot_id":slot}))
                .to_vec()
        };
        let series: Vec<_> = graph_slots
            .into_iter()
            .map(|hosts| json!({"metric":{"catalog":"metrics","metric":"cpu"},"hosts":hosts}))
            .collect();
        let widgets = &mut draft["project"]["root"]["pages"][0]["widgets"];
        *widgets = json!([{
            "id":"graph","type":"graph","title":"CPU","expansion":"series_per_host",
            "series":series,"layout":{"mode":"auto","w":18,"h":4}
        }, widgets[0]]);
        let metrics = &mut draft["catalogs"]["metrics"]["metrics"];
        *metrics = json!([metrics[0], {
            "id":"cpu","name":"CPU","selector":{"kind":"key","value":"demo.cpu"},
            "value_type":"numeric_float","units":"%","origin":"host_item"
        }]);
        draft
    }

    fn mixed_proof(
        draft: &OfflineDashboard,
        sources: &[PortableSourceEntry],
    ) -> Result<VerifiedPortableLldEvidence, Box<dyn std::error::Error>> {
        Ok(VerifiedPortableLldEvidence {
            local_id: draft.local_id.clone(),
            revision: draft.revision,
            server: "test".into(),
            version: "8.0.0".parse()?,
            visibility_role: None,
            draft_fingerprint: super::super::bundle_fingerprint(&draft.bundle)?,
            selections: sources
                .iter()
                .map(|source| {
                    let item_base = if source.widget_index == 0 { 100 } else { 300 };
                    let item_offset = match source.field_index {
                        0 => 2,
                        1 => 1,
                        index => index + 1,
                    };
                    VerifiedSelection {
                        page_index: source.page_index,
                        widget_index: source.widget_index,
                        field_index: source.field_index,
                        hostid: (source.field_index + 200).to_string(),
                        itemid: Some((item_base + item_offset).to_string()),
                        review_fingerprint: format!(
                            "review-{}-{}-{}",
                            source.page_index, source.widget_index, source.field_index
                        ),
                        require_saved_fingerprint: true,
                    }
                })
                .collect(),
            patterns: Vec::new(),
            selected_single_host_patterns: BTreeSet::new(),
            dynamic_group: None,
            linked_period_lld_rows: Vec::new(),
            scope: None,
        })
    }

    #[test]
    fn ordinary_linked_materializes_graph_card_and_clock_without_opening_create()
    -> Result<(), Box<dyn std::error::Error>> {
        let storage = tempfile::tempdir()?;
        let store = OfflineDashboardStore::new(storage.path().into());
        let service = WorkcopyService::new(storage.path().into());
        let mut input = mixed_draft(&["first", "second"]);
        let widgets = &mut input["project"]["root"]["pages"][0]["widgets"];
        widgets[0]["layout"] = json!({"mode":"fixed","x":0,"y":0,"w":18,"h":4});
        widgets[1]["expansion"] = json!("single");
        widgets[1]["hosts"] = json!({"role":"hosts","selection":"slot","slot_id":"first"});
        widgets[1]["layout"] = json!({"mode":"fixed","x":18,"y":0,"w":12,"h":4});
        input["project"]["root"]["pages"]
            .as_array_mut()
            .ok_or("pages")?
            .push(json!({
                "id":"clock-page","name":"Clock","widgets":[{
                    "id":"clock","type":"zabbix","widget_type":"clock","name":"Time",
                    "registry_state":"known","fields":[],
                    "layout":{"mode":"fixed","x":0,"y":0,"w":12,"h":4}
                }]
            }));
        let mut unknown_input = input.clone();
        unknown_input["project"]["root"]["pages"][1]["widgets"][0]["registry_state"] =
            json!("unknown");
        let mut hidden_input = input.clone();
        hidden_input["project"]["root"]["pages"][1]["widgets"][0]["header"] = json!("hidden");
        let bundle: TypedPortableBundle = serde_json::from_value(input)?;
        let draft = store.save_imported(bundle)?;
        let sources = service.portable_source_entries(&draft.local_id, draft.revision)?;
        let mut proof = mixed_proof(&draft, &sources)?;
        let document = service
            .materialize_portable_ordinary_linked_8_0(&proof)?
            .document;
        assert_eq!(document["pages"][0]["widgets"][0]["type"], "svggraph");
        assert_eq!(document["pages"][0]["widgets"][1]["type"], "item");
        assert_eq!(document["pages"][1]["widgets"][0]["type"], "clock");
        assert!(service.materialize_portable_create_8_0(&proof).is_err());
        proof.version = "7.4.16".parse()?;
        assert!(
            service
                .materialize_portable_ordinary_linked_8_0(&proof)
                .is_err()
        );
        let unknown: TypedPortableBundle = serde_json::from_value(unknown_input)?;
        let unknown = store.save_imported(unknown)?;
        let sources = service.portable_source_entries(&unknown.local_id, unknown.revision)?;
        let proof = mixed_proof(&unknown, &sources)?;
        assert!(
            service
                .materialize_portable_ordinary_linked_8_0(&proof)
                .is_err()
        );
        let hidden = store.save_imported(serde_json::from_value(hidden_input)?)?;
        let sources = service.portable_source_entries(&hidden.local_id, hidden.revision)?;
        let proof = mixed_proof(&hidden, &sources)?;
        assert_eq!(
            service
                .materialize_portable_ordinary_linked_8_0(&proof)
                .err()
                .map(|error| error.code()),
            Some("portable_materialization_unsupported")
        );
        Ok(())
    }

    #[test]
    fn mixed_create_materializes_two_graph_rows_and_each_card_in_slot_order()
    -> Result<(), Box<dyn std::error::Error>> {
        let storage = tempfile::tempdir()?;
        let store = OfflineDashboardStore::new(storage.path().into());
        let service = WorkcopyService::new(storage.path().into());
        let slots = ["last", "first", "middle"];
        for (graph_layout, [width, height], graph_box, card_origins) in [
            (
                Layout::Auto { w: 18, h: 4 },
                [12, 4],
                [0, 0, 18, 4],
                &[[18, 0], [30, 0]][..],
            ),
            (
                Layout::Auto { w: 22, h: 5 },
                [14, 4],
                [0, 0, 22, 5],
                &[[22, 0], [36, 0]][..],
            ),
            (
                Layout::Fixed {
                    x: 0,
                    y: 0,
                    w: 30,
                    h: 6,
                },
                [16, 6],
                [0, 0, 30, 6],
                &[[30, 0], [46, 0], [0, 6]][..],
            ),
            (
                Layout::Fixed {
                    x: 18,
                    y: 0,
                    w: 36,
                    h: 6,
                },
                [18, 4],
                [18, 0, 36, 6],
                &[[0, 0], [54, 0], [0, 4]][..],
            ),
        ] {
            let count = card_origins.len();
            let mut input = mixed_draft(&slots[..count]);
            let widgets = &mut input["project"]["root"]["pages"][0]["widgets"];
            widgets[0]["layout"] = serde_json::to_value(graph_layout)?;
            widgets[1]["layout"] = json!({"mode":"auto","w":width,"h":height});
            let bundle: TypedPortableBundle = serde_json::from_value(input)?;
            bundle.validate()?;
            let draft = store.save_imported(bundle)?;
            assert!(check_portable_item_create(&draft.bundle)?);
            assert_eq!(
                portable_graph_and_repeated_item_count(&draft.bundle),
                Some(count)
            );
            assert_eq!(portable_repeated_item_count(&draft.bundle), None);

            let sources = service.portable_source_entries(&draft.local_id, draft.revision)?;
            let expected: Vec<_> = slots[..2]
                .iter()
                .enumerate()
                .map(|(index, slot)| (0, 0, index, Some(*slot)))
                .chain(
                    slots[..count]
                        .iter()
                        .enumerate()
                        .map(|(index, slot)| (0, 1, index, Some(*slot))),
                )
                .collect();
            assert_eq!(
                sources
                    .iter()
                    .map(|source| (
                        source.page_index,
                        source.widget_index,
                        source.field_index,
                        source.slot.as_deref()
                    ))
                    .collect::<Vec<_>>(),
                expected
            );
            let mut proof = mixed_proof(&draft, &sources)?;
            assert!(proof.require_full_mixed_sharing(count).is_err());
            let document = service.materialize_portable_create_8_0(&proof)?.document;
            let widgets = document["pages"][0]["widgets"]
                .as_array()
                .ok_or("materialized widgets")?;
            assert_eq!(widgets.len(), count + 1);
            let [x, y, graph_width, graph_height] = graph_box.map(|value| value.to_string());
            assert_eq!(
                widgets[0],
                json!({
                    "type":"svggraph","name":"CPU","x":x,"y":y,"width":graph_width,"height":graph_height,
                    "view_mode":"0","fields":[
                        {"type":"0","name":"ds.0.dataset_type","value":"0"},
                        {"type":"4","name":"ds.0.itemids.0","value":"102"},
                        {"type":"1","name":"ds.0.color.0","value":"FF0000"},
                        {"type":"4","name":"ds.0.itemids.1","value":"101"},
                        {"type":"1","name":"ds.0.color.1","value":"0040FF"}
                    ]
                })
            );
            for ((widget, [x, y]), item) in widgets[1..]
                .iter()
                .zip(card_origins)
                .zip(["302", "301", "303"])
            {
                assert_eq!(
                    *widget,
                    json!({
                        "type":"item","name":"Memory","x":x.to_string(),"y":y.to_string(),
                        "width":width.to_string(),"height":height.to_string(),
                        "view_mode":"0","fields":[{"type":"4","name":"itemid.0","value":item}]
                    })
                );
            }
            assert!(
                service
                    .materialize_portable_linked_update_8_0(&proof)
                    .is_err()
            );
            assert!(
                service
                    .materialize_portable_append_8_0(&proof, None)
                    .is_err()
            );

            proof.version = "8.0.1".parse()?;
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
            proof.version = "8.0.0".parse()?;
            proof.selections[0].hostid = "999".into();
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
            proof.selections[0].hostid = "200".into();
            proof.selections[2].require_saved_fingerprint = false;
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
            proof.selections[2].require_saved_fingerprint = true;
            for invalid in [Some("102"), Some("0302"), Some("0"), None] {
                proof.selections[2].itemid = invalid.map(str::to_owned);
                assert!(service.materialize_portable_create_8_0(&proof).is_err());
            }
            proof.selections[2].itemid = Some("302".into());
            proof.selections[2].widget_index = 0;
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
            proof.selections[2].widget_index = 1;
            proof.selections.swap(2, 3);
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
            proof.selections.swap(2, 3);
            proof.selections.pop();
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
        }
        Ok(())
    }

    #[test]
    fn mixed_create_rejects_unproven_layouts_and_sources() -> Result<(), Box<dyn std::error::Error>>
    {
        let input = mixed_draft(&["first", "second", "third"]);
        for (path, replacement) in [
            ("/project/root/rotation/auto_start", json!(false)),
            (
                "/project/root/pages/0/widgets/1/layout",
                json!({"mode":"fixed","x":18,"y":0,"w":12,"h":4}),
            ),
            ("/project/roles/hosts/slots", json!(["first"])),
            ("/catalogs/metrics/metrics/1/value_type", json!("text")),
            (
                "/catalogs/metrics/metrics/1/origin",
                json!("discovered_item"),
            ),
            (
                "/project/root/pages/0/widgets/0/series/0/hosts",
                json!({"role":"hosts","selection":"all"}),
            ),
        ] {
            let mut edited = input.clone();
            *edited.pointer_mut(path).ok_or("fixture path")? = replacement;
            let bundle = serde_json::from_value(edited)?;
            assert!(
                portable_graph_and_repeated_item_count(&bundle).is_none(),
                "{path}"
            );
            assert!(check_portable_item_create(&bundle).is_err(), "{path}");
        }
        let mut edited = input.clone();
        let widgets = edited["project"]["root"]["pages"][0]["widgets"]
            .as_array_mut()
            .ok_or("fixture widgets")?;
        widgets.swap(0, 1);
        assert!(check_portable_item_create(&serde_json::from_value(edited)?).is_err());

        let mut edited = input;
        let pages = edited["project"]["root"]["pages"]
            .as_array_mut()
            .ok_or("fixture pages")?;
        let graph = pages[0]["widgets"][0].clone();
        pages.push(json!({
            "id":"second","name":"Second","widgets":[graph]
        }));
        assert!(check_portable_item_create(&serde_json::from_value(edited)?).is_err());
        Ok(())
    }

    #[test]
    fn mixed_create_checks_grid_and_refuses_when_the_graph_leaves_no_room()
    -> Result<(), Box<dyn std::error::Error>> {
        let storage = tempfile::tempdir()?;
        let store = OfflineDashboardStore::new(storage.path().into());
        let service = WorkcopyService::new(storage.path().into());
        let mut input = mixed_draft(&["first", "second"]);
        let layout = "/project/root/pages/0/widgets/0/layout";
        for invalid in [
            json!({"mode":"auto","w":73,"h":4}),
            json!({"mode":"fixed","x":60,"y":0,"w":13,"h":4}),
            json!({"mode":"fixed","x":0,"y":62,"w":12,"h":4}),
        ] {
            *input.pointer_mut(layout).ok_or("fixture layout")? = invalid;
            let bundle: TypedPortableBundle = serde_json::from_value(input.clone())?;
            assert!(bundle.validate().is_err());
        }
        *input.pointer_mut(layout).ok_or("fixture layout")? = json!({"mode":"auto","w":72,"h":64});
        let draft = store.save_imported(serde_json::from_value(input)?)?;
        let sources = service.portable_source_entries(&draft.local_id, draft.revision)?;
        assert!(matches!(
            service.materialize_portable_create_8_0(&mixed_proof(&draft, &sources)?),
            Err(error) if error.code() == "no_layout_space"
        ));
        Ok(())
    }

    #[test]
    fn mixed_create_allows_shared_items_only_with_matching_confirmed_addresses_in_slot_order()
    -> Result<(), Box<dyn std::error::Error>> {
        let storage = tempfile::tempdir()?;
        let store = OfflineDashboardStore::new(storage.path().into());
        let service = WorkcopyService::new(storage.path().into());
        let slots = ["last", "first", "middle"];
        for count in [2, 3] {
            let mut input = mixed_draft(&slots[..count]);
            let series = input["project"]["root"]["pages"][0]["widgets"][0]["series"]
                .as_array_mut()
                .ok_or("fixture series")?;
            for row in series {
                row["metric"]["metric"] = json!("memory");
            }
            let draft = store.save_imported(serde_json::from_value(input)?)?;
            let sources = service.portable_source_entries(&draft.local_id, draft.revision)?;
            assert_eq!(sources.len(), 2 + count);
            let shared_proof = || -> Result<_, Box<dyn std::error::Error>> {
                let mut proof = mixed_proof(&draft, &sources)?;
                for index in 0..2 {
                    assert_eq!(sources[index].slot, sources[index + 2].slot);
                    proof.selections[index].itemid = proof.selections[index + 2].itemid.clone();
                }
                Ok(proof)
            };
            let shared = shared_proof()?;
            shared.require_full_mixed_sharing(count)?;
            let materialized = service.materialize_portable_create_8_0(&shared)?;
            let widgets = materialized.document["pages"][0]["widgets"]
                .as_array()
                .ok_or("materialized widgets")?;
            assert_eq!(widgets.len(), 1 + count);
            assert_eq!(widgets[0]["fields"][1]["value"], "302");
            assert_eq!(widgets[0]["fields"][3]["value"], "301");
            for (widget, id) in widgets[1..].iter().zip(["302", "301", "303"]) {
                assert_eq!(widget["fields"], json!([item_value_field(id)]));
            }

            let mut partial = shared_proof()?;
            partial.selections[1].itemid = Some("900".into());
            assert!(partial.require_full_mixed_sharing(count).is_err());
            assert!(service.materialize_portable_create_8_0(&partial).is_err());

            let mut swapped = shared_proof()?;
            swapped.selections.swap(0, 1);
            swapped.selections[0].field_index = 0;
            swapped.selections[1].field_index = 1;
            assert!(service.materialize_portable_create_8_0(&swapped).is_err());
            swapped.selections[0].hostid = "200".into();
            swapped.selections[1].hostid = "201".into();
            assert!(service.materialize_portable_create_8_0(&swapped).is_err());

            let mut duplicate_graph = shared_proof()?;
            duplicate_graph.selections[1].itemid = duplicate_graph.selections[0].itemid.clone();
            assert!(
                service
                    .materialize_portable_create_8_0(&duplicate_graph)
                    .is_err()
            );
            let mut duplicate_card = shared_proof()?;
            duplicate_card.selections[count + 1].itemid =
                duplicate_card.selections[2].itemid.clone();
            assert!(
                service
                    .materialize_portable_create_8_0(&duplicate_card)
                    .is_err()
            );

            for index in [0, 2] {
                let mut unconfirmed = shared_proof()?;
                unconfirmed.selections[index].require_saved_fingerprint = false;
                assert!(unconfirmed.require_full_mixed_sharing(count).is_err());
                assert!(
                    service
                        .materialize_portable_create_8_0(&unconfirmed)
                        .is_err()
                );
                unconfirmed.selections.remove(index);
                assert!(
                    service
                        .materialize_portable_create_8_0(&unconfirmed)
                        .is_err()
                );
            }
            if count == 3 {
                let mut third_used = shared_proof()?;
                third_used.selections[1].hostid = third_used.selections[4].hostid.clone();
                third_used.selections[1].itemid = third_used.selections[4].itemid.clone();
                assert!(
                    service
                        .materialize_portable_create_8_0(&third_used)
                        .is_err()
                );
            }
        }
        Ok(())
    }

    const EXTENDED_MIXED_SLOTS: [&str; 18] = [
        "last",
        "first",
        "third",
        "fourth",
        "fifth",
        "sixth",
        "seventh",
        "eighth",
        "ninth",
        "tenth",
        "eleventh",
        "twelfth",
        "thirteenth",
        "fourteenth",
        "fifteenth",
        "sixteenth",
        "seventeenth",
        "eighteenth",
    ];

    #[test]
    fn extended_mixed_create_materializes_only_shared_cards_and_maps_slots_after_wrap()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::portable_deployment::{PlannedDeployment, mapped_pages};

        let storage = tempfile::tempdir()?;
        let store = OfflineDashboardStore::new(storage.path().into());
        let service = WorkcopyService::new(storage.path().into());
        let origins = [
            [36, 0],
            [48, 0],
            [60, 0],
            [0, 5],
            [12, 5],
            [24, 5],
            [36, 5],
            [48, 5],
            [60, 5],
            [0, 10],
            [12, 10],
            [24, 10],
            [36, 10],
            [48, 10],
            [60, 10],
            [0, 15],
        ];
        for count in 4..=16 {
            let slots = &EXTENDED_MIXED_SLOTS[..count];
            let mut input = mixed_draft(slots);
            let widgets = &mut input["project"]["root"]["pages"][0]["widgets"];
            widgets[0]["series"][0]["metric"]["metric"] = json!("memory");
            widgets[0]["series"][1]["metric"]["metric"] = json!("memory");
            widgets[0]["layout"] = json!({"mode":"auto","w":36,"h":5});
            widgets[1]["layout"] = json!({"mode":"auto","w":12,"h":5});
            let draft = store.save_imported(serde_json::from_value(input.clone())?)?;
            assert_eq!(
                portable_graph_and_repeated_item_count(&draft.bundle),
                Some(count)
            );
            let sources = service.portable_source_entries(&draft.local_id, draft.revision)?;
            assert_eq!(
                sources
                    .iter()
                    .map(|source| (
                        source.widget_index,
                        source.field_index,
                        source.slot.as_deref()
                    ))
                    .collect::<Vec<_>>(),
                slots[..2]
                    .iter()
                    .enumerate()
                    .map(|(i, slot)| (0, i, Some(*slot)))
                    .chain(
                        slots
                            .iter()
                            .enumerate()
                            .map(|(i, slot)| (1, i, Some(*slot)))
                    )
                    .collect::<Vec<_>>(),
            );
            let disjoint = mixed_proof(&draft, &sources)?;
            assert!(service.materialize_portable_create_8_0(&disjoint).is_err());
            let mut shared = disjoint;
            shared.selections[0].itemid = shared.selections[2].itemid.clone();
            assert!(service.materialize_portable_create_8_0(&shared).is_err());
            shared.selections[1].itemid = shared.selections[3].itemid.clone();
            let materialized = service.materialize_portable_create_8_0(&shared)?;
            let document = materialized.as_document();
            let physical = document["pages"][0]["widgets"]
                .as_array()
                .ok_or("physical widgets")?;
            assert_eq!(physical.len(), count + 1);
            assert_eq!(physical[0]["type"], "svggraph");
            assert_eq!(
                physical[0]["fields"][1]["value"],
                physical[1]["fields"][0]["value"]
            );
            assert_eq!(
                physical[0]["fields"][3]["value"],
                physical[2]["fields"][0]["value"]
            );
            for (index, card) in physical[1..].iter().enumerate() {
                assert_eq!(card["type"], "item");
                assert_eq!(
                    card["fields"][0]["value"].as_str(),
                    shared.selections[index + 2].itemid.as_deref(),
                );
            }
            let mapping = PlannedDeployment::from_portable_create(
                &draft.bundle,
                false,
                document,
                document["name"].as_str().ok_or("dashboard name")?,
            )?;
            assert!(
                PlannedDeployment::from_materialized(&draft.bundle.project, false, [document])
                    .is_err()
            );
            assert_eq!(
                mapping.pages[0]
                    .widgets
                    .iter()
                    .map(|widget| (widget.slot_id.as_deref(), widget.geometry))
                    .collect::<Vec<_>>(),
                std::iter::once((None, [0, 0, 36, 5]))
                    .chain(
                        slots
                            .iter()
                            .zip(origins)
                            .map(|(slot, [x, y])| (Some(*slot), [x, y, 12, 5]))
                    )
                    .collect::<Vec<_>>(),
            );
            let mut raw = document.clone();
            raw["pages"][0]["dashboard_pageid"] = json!("40");
            let physical = raw["pages"][0]["widgets"]
                .as_array_mut()
                .ok_or("physical widgets")?;
            for (index, widget) in physical.iter_mut().enumerate() {
                widget["widgetid"] = json!((50 + index).to_string());
            }
            physical.reverse();
            let mapped = mapped_pages(&mapping, &raw)?;
            assert_eq!(mapped[0].widgets[0].widgetid, "50");
            for (index, (linked, expected_slot)) in
                mapped[0].widgets[1..].iter().zip(slots).enumerate()
            {
                assert_eq!(linked.slot_id.as_deref(), Some(*expected_slot));
                assert_eq!(linked.widgetid, (51 + index).to_string());
            }
            assert!(service.materialize_portable_graph_8_0(&shared).is_err());

            let mut mismatched = mixed_proof(&draft, &sources)?;
            mismatched.selections[0].itemid = shared.selections[1].itemid.clone();
            mismatched.selections[1].itemid = shared.selections[0].itemid.clone();
            assert!(
                service
                    .materialize_portable_create_8_0(&mismatched)
                    .is_err()
            );
            shared.selections[count + 1].require_saved_fingerprint = false;
            assert!(service.materialize_portable_create_8_0(&shared).is_err());
            shared.selections.pop();
            assert!(service.materialize_portable_create_8_0(&shared).is_err());

            input["project"]["root"]["pages"][0]["widgets"][1]["layout"] =
                json!({"mode":"auto","w":72,"h":64});
            let no_space = store.save_imported(serde_json::from_value(input)?)?;
            let mut proof = mixed_proof(&no_space, &sources)?;
            for index in 0..2 {
                proof.selections[index].itemid = proof.selections[index + 2].itemid.clone();
            }
            assert!(matches!(
                service.materialize_portable_create_8_0(&proof),
                Err(error) if error.code() == "no_layout_space"
            ));
        }
        Ok(())
    }

    #[test]
    fn extended_mixed_create_rejects_other_counts_and_source_shapes()
    -> Result<(), Box<dyn std::error::Error>> {
        for count in 4..=18 {
            let mut input = mixed_draft(&EXTENDED_MIXED_SLOTS[..count]);
            let graph = &mut input["project"]["root"]["pages"][0]["widgets"][0];
            graph["series"][0]["metric"]["metric"] = json!("memory");
            graph["series"][1]["metric"]["metric"] = json!("memory");
            let valid = count <= 16;
            let bundle: TypedPortableBundle = serde_json::from_value(input.clone())?;
            assert_eq!(
                portable_graph_and_repeated_item_count(&bundle),
                valid.then_some(count)
            );
            assert_eq!(check_portable_item_create(&bundle).is_ok(), valid);
            if !valid {
                continue;
            }
            for (path, value) in [
                (
                    "/project/root/pages/0/widgets/0/series/0/hosts/slot_id",
                    json!("third"),
                ),
                (
                    "/project/root/pages/0/widgets/0/series/0/metric/metric",
                    json!("cpu"),
                ),
                ("/catalogs/metrics/metrics/0/origin", json!("lld_prototype")),
            ] {
                let mut bad = input.clone();
                *bad.pointer_mut(path).ok_or("missing fixture field")? = value;
                assert!(
                    check_portable_item_create(&serde_json::from_value(bad)?).is_err(),
                    "{path}"
                );
            }
            let graph = &mut input["project"]["root"]["pages"][0]["widgets"][0];
            let mut third = graph["series"][1].clone();
            third["hosts"]["slot_id"] = json!("third");
            graph["series"]
                .as_array_mut()
                .ok_or("fixture series")?
                .push(third);
            assert!(check_portable_item_create(&serde_json::from_value(input)?).is_err());
            let repeated = repeated_draft(&EXTENDED_MIXED_SLOTS[..count], 12, 5);
            assert!(check_portable_item_create(&serde_json::from_value(repeated)?).is_err());
        }
        Ok(())
    }

    #[test]
    fn extended_disjoint_mixed_create_requires_each_address_and_distinct_wire_sources()
    -> Result<(), Box<dyn std::error::Error>> {
        let storage = tempfile::tempdir()?;
        let store = OfflineDashboardStore::new(storage.path().into());
        let service = WorkcopyService::new(storage.path().into());
        for (count, distinct_keys) in (4..=18).flat_map(|count| [(count, false), (count, true)]) {
            let mut input = mixed_draft(&EXTENDED_MIXED_SLOTS[..count]);
            if distinct_keys {
                input["catalogs"]["metrics"]["metrics"]
                    .as_array_mut()
                    .ok_or("catalog metrics")?
                    .push(json!({
                        "id":"io","name":"Disk read","selector":{"kind":"key","value":"demo.io"},
                        "value_type":"numeric_unsigned","units":"Bps","origin":"host_item"
                    }));
                input["project"]["root"]["pages"][0]["widgets"][0]["series"][1]["metric"]["metric"] =
                    json!("io");
            }
            let widgets = &mut input["project"]["root"]["pages"][0]["widgets"];
            widgets[0]["layout"] = json!({"mode":"fixed","x":0,"y":0,"w":36,"h":5});
            widgets[1]["layout"] = json!({"mode":"auto","w":16,"h":5});
            let bundle: TypedPortableBundle = serde_json::from_value(input.clone())?;
            if count > 16 {
                assert!(check_portable_item_create(&bundle).is_err());
                continue;
            }
            assert!(matches!(
                mixed_repeated_create_shape(&bundle),
                Some((n, MixedSourceMode::Disjoint)) if n == count
            ));
            let draft = store.save_imported(bundle)?;
            let reopened = store.get(&draft.local_id)?.ok_or("reopened draft")?;
            assert_eq!(reopened.bundle, draft.bundle);
            let sources = service.portable_source_entries(&draft.local_id, draft.revision)?;
            assert_eq!(sources.len(), count + 2);
            assert_eq!(
                sources[0].metric_name != sources[1].metric_name,
                distinct_keys
            );
            assert_eq!(sources[0].slot, sources[2].slot);
            assert_eq!(sources[1].slot, sources[3].slot);
            let mut proof = mixed_proof(&draft, &sources)?;
            assert_eq!(
                proof
                    .selections
                    .iter()
                    .map(|source| &source.review_fingerprint)
                    .collect::<BTreeSet<_>>()
                    .len(),
                count + 2,
            );
            let materialized = service.materialize_portable_create_8_0(&proof)?;
            let widgets = materialized.document["pages"][0]["widgets"]
                .as_array()
                .ok_or("physical widgets")?;
            assert_eq!(widgets.len(), count + 1);
            assert_eq!(widgets[3]["x"], "0");
            assert_eq!(widgets[3]["y"], "5");
            let mut itemids = vec![
                &widgets[0]["fields"][1]["value"],
                &widgets[0]["fields"][3]["value"],
            ];
            itemids.extend(widgets[1..].iter().map(|card| &card["fields"][0]["value"]));
            let ids: Vec<_> = itemids.iter().map(|id| id.as_str()).collect();
            assert_eq!(
                ids,
                proof
                    .selections
                    .iter()
                    .map(|source| source.itemid.as_deref())
                    .collect::<Vec<_>>()
            );
            assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), count + 2);

            proof.revision += 1;
            assert!(matches!(service.materialize_portable_create_8_0(&proof),
                Err(error) if error.code() == "workcopy_revision_conflict"));
            proof.revision = draft.revision;

            let first_host = proof.selections[0].hostid.clone();
            let second_host = proof.selections[1].hostid.clone();
            proof.selections[0].hostid.clone_from(&second_host);
            proof.selections[1].hostid.clone_from(&first_host);
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
            proof.selections[0].hostid = first_host;
            proof.selections[1].hostid = second_host;

            let first_item = proof.selections[0].itemid.clone();
            let second_item = proof.selections[1].itemid.clone();
            proof.selections[0].itemid = proof.selections[2].itemid.clone();
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
            proof.selections[1].itemid = proof.selections[3].itemid.clone();
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
            proof.selections[0].itemid = first_item;
            proof.selections[1].itemid = second_item;

            proof.selections[0].require_saved_fingerprint = false;
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
            proof.selections[0].require_saved_fingerprint = true;
            proof.selections.pop();
            assert!(service.materialize_portable_create_8_0(&proof).is_err());

            for (path, value) in [
                (
                    "/catalogs/metrics/metrics/0/selector",
                    json!({"kind":"alias","value":"Memory"}),
                ),
                (
                    "/catalogs/metrics/metrics/1/selector",
                    json!({"kind":"alias","value":"CPU"}),
                ),
                (
                    "/catalogs/metrics/metrics/1/selector/value",
                    json!("demo.memory"),
                ),
                ("/catalogs/metrics/metrics/1/origin", json!("lld_prototype")),
                (
                    "/project/root/pages/0/widgets/0/series/1/metric/metric",
                    json!("memory"),
                ),
                (
                    "/project/root/pages/0/widgets/0/series/0/hosts/slot_id",
                    json!("third"),
                ),
            ] {
                let mut bad = input.clone();
                *bad.pointer_mut(path).ok_or("missing fixture field")? = value;
                let bad = serde_json::from_value(bad)?;
                assert!(check_portable_item_create(&bad).is_err(), "{path}");
            }
            if distinct_keys {
                for selector in [
                    json!({"kind":"key","value":"demo.cpu"}),
                    json!({"kind":"key","value":"demo.memory"}),
                    json!({"kind":"alias","value":"Disk read"}),
                ] {
                    let mut bad = input.clone();
                    bad["catalogs"]["metrics"]["metrics"][2]["selector"] = selector;
                    assert!(check_portable_item_create(&serde_json::from_value(bad)?).is_err());
                }
            }

            input["project"]["root"]["pages"][0]["widgets"][1]["layout"] =
                json!({"mode":"auto","w":72,"h":64});
            let no_space = store.save_imported(serde_json::from_value(input)?)?;
            assert!(matches!(
                service.materialize_portable_create_8_0(&mixed_proof(&no_space, &sources)?),
                Err(error) if error.code() == "no_layout_space"
            ));
        }
        Ok(())
    }

    #[test]
    fn card_sources_are_complete_unique_and_ordered() {
        let fields = checked_item_value_fields(
            &[0, 1, 2],
            &[(0, Some("101")), (1, Some("102")), (2, Some("103"))],
        )
        .unwrap_or_else(|_| panic!("fields"));
        assert_eq!(
            fields
                .iter()
                .map(|field| field[0]["value"].as_str())
                .collect::<Vec<_>>(),
            vec![Some("101"), Some("102"), Some("103")]
        );
        for invalid in [
            vec![],
            vec![(0, Some("101"))],
            vec![(1, Some("102")), (0, Some("101")), (2, Some("103"))],
            vec![(0, Some("101")), (1, None), (2, Some("103"))],
            vec![(0, Some("101")), (1, Some("bad")), (2, Some("103"))],
        ] {
            assert!(checked_item_value_fields(&[0, 1, 2], &invalid).is_err());
        }
        assert!(checked_item_value_fields(&[0, 0], &[(0, Some("101")), (0, Some("102"))]).is_err());
    }

    #[test]
    fn repeated_create_materializes_slot_order_and_requires_every_binding()
    -> Result<(), Box<dyn std::error::Error>> {
        let storage = tempfile::tempdir()?;
        let store = OfflineDashboardStore::new(storage.path().into());
        let service = WorkcopyService::new(storage.path().into());
        let slots = ["last", "first", "middle"];
        for count in [2, 3] {
            let bundle: TypedPortableBundle =
                serde_json::from_value(repeated_draft(&slots[..count], 30, 5))?;
            bundle.validate()?;
            let draft = store.save_imported(bundle)?;
            assert!(check_portable_item_create(&draft.bundle)?);
            let sources = service.portable_source_entries(&draft.local_id, draft.revision)?;
            assert_eq!(
                sources
                    .iter()
                    .map(|source| (
                        source.page_index,
                        source.widget_index,
                        source.field_index,
                        source.slot.as_deref()
                    ))
                    .collect::<Vec<_>>(),
                slots[..count]
                    .iter()
                    .enumerate()
                    .map(|(index, slot)| (0, 0, index, Some(*slot)))
                    .collect::<Vec<_>>()
            );
            let mut proof = VerifiedPortableLldEvidence {
                local_id: draft.local_id,
                revision: draft.revision,
                server: "test".into(),
                version: "8.0.0".parse()?,
                visibility_role: None,
                draft_fingerprint: super::super::bundle_fingerprint(&draft.bundle)?,
                selections: ["301", "105", "203"][..count]
                    .iter()
                    .enumerate()
                    .map(|(index, id)| VerifiedSelection {
                        page_index: 0,
                        widget_index: 0,
                        field_index: index,
                        hostid: (index + 200).to_string(),
                        itemid: Some((*id).into()),
                        review_fingerprint: String::new(),
                        require_saved_fingerprint: true,
                    })
                    .collect(),
                patterns: Vec::new(),
                selected_single_host_patterns: BTreeSet::new(),
                dynamic_group: None,
                linked_period_lld_rows: Vec::new(),
                scope: None,
            };
            let materialized = service.materialize_portable_create_8_0(&proof)?;
            let expected = [("0", "0", "301"), ("30", "0", "105"), ("0", "5", "203")];
            let widgets: Vec<_> = expected[..count]
                .iter()
                .map(|(x, y, item)| {
                    json!({
                        "type":"item","name":"Memory","x":x,"y":y,"width":"30","height":"5",
                        "view_mode":"0","fields":[{"type":"4","name":"itemid.0","value":item}]
                    })
                })
                .collect();
            assert_eq!(
                materialized.document,
                json!({"name":"Repeated items","display_period":"30","auto_start":"1",
                    "pages":[{"name":"Overview","display_period":"0","widgets":widgets}]})
            );
            assert!(
                service
                    .materialize_portable_linked_update_8_0(&proof)
                    .is_err()
            );

            proof.selections.swap(0, 1);
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
            proof.selections.swap(0, 1);
            proof.selections[1].itemid = Some("301".into());
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
            proof.selections[1].itemid = Some("105".into());
            proof.selections[1].hostid = "200".into();
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
            for hostid in ["", "0", "0200"] {
                proof.selections[1].hostid = hostid.into();
                assert!(service.materialize_portable_create_8_0(&proof).is_err());
            }
            proof.selections[1].hostid = "201".into();
            for itemid in ["", "0", "0301"] {
                proof.selections[1].itemid = Some(itemid.into());
                assert!(service.materialize_portable_create_8_0(&proof).is_err());
            }
            proof.selections[1].itemid = Some("105".into());
            proof.selections[1].widget_index = 1;
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
            proof.selections[1].widget_index = 0;
            proof.selections.pop();
            assert!(service.materialize_portable_create_8_0(&proof).is_err());
        }
        Ok(())
    }

    #[test]
    fn repeated_create_rejects_unproven_compositions() -> Result<(), Box<dyn std::error::Error>> {
        let draft = repeated_draft(&["first", "second", "third"], 12, 5);
        for (path, value) in [
            ("/project/roles/hosts/slots", json!(["first"])),
            (
                "/project/roles/hosts/slots",
                json!(["first", "second", "third", "fourth"]),
            ),
            (
                "/project/root/rotation",
                json!({"auto_start":false,"display_period":30}),
            ),
            (
                "/project/root/pages/0/widgets/0/layout",
                json!({"mode":"fixed","x":0,"y":0,"w":12,"h":5}),
            ),
            ("/catalogs/metrics/metrics/0/value_type", json!("text")),
            (
                "/catalogs/metrics/metrics/0/origin",
                json!("discovered_item"),
            ),
        ] {
            let mut draft = draft.clone();
            *draft
                .pointer_mut(path)
                .unwrap_or_else(|| panic!("fixture path {path}")) = value;
            assert_eq!(
                check_portable_item_create(&serde_json::from_value(draft)?)
                    .err()
                    .map(|error| error.code().to_owned()),
                Some("portable_create_item_unverified".into()),
                "{path}",
            );
        }
        assert!(matches!(
            layout::place([const { Layout::Auto { w: 72, h: 33 } }; 2].iter(), None),
            Err(error) if error.code() == "no_layout_space"
        ));
        Ok(())
    }

    #[test]
    fn repeated_item_is_not_accepted_as_a_single_published_widget() {
        let widget = Widget::ItemValue {
            id: "repeat".into(),
            title: "Memory".into(),
            expansion: ItemExpansion::WidgetPerHost,
            metric: MetricReference {
                catalog: "metrics".into(),
                metric: "memory".into(),
            },
            hosts: HostSelection {
                role: "hosts".into(),
                selection: Selection::All,
                slot_id: None,
            },
            layout: Layout::Auto { w: 12, h: 5 },
        };
        assert!(item_value_title(&widget).is_none());
        let Widget::ItemValue {
            id,
            title,
            metric,
            hosts,
            layout,
            ..
        } = widget
        else {
            unreachable!()
        };
        let single = Widget::ItemValue {
            id,
            title,
            metric,
            hosts,
            layout,
            expansion: ItemExpansion::Single,
        };
        assert_eq!(item_value_title(&single), Some("Memory"));
    }
}
