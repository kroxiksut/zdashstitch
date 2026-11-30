// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;

use serde_json::{Value, json};
use zdashstitch_core::formats::{
    DashboardRotation, ItemExpansion, MetricOrigin, ProjectRoot, RegistryState, Selection,
    TypedPortableBundle, Widget, ZabbixWidgetField, ZabbixWidgetFieldValue,
};

use super::{MaterializedPortableDashboard, VerifiedPortableLldEvidence, sources::widget_sources};
use crate::workcopy::{WorkcopyError, WorkcopyService};

mod layout;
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
    LinkedUpdate,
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

    pub(crate) fn materialize_portable_linked_update_8_0(
        &self,
        evidence: &VerifiedPortableLldEvidence,
    ) -> Result<MaterializedPortableDashboard, WorkcopyError> {
        merge_dashboard(self.materialize_graph_groups(evidence, Materialization::LinkedUpdate)?)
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
        let with_item = match (mode, &evidence.scope) {
            (Materialization::Graph, _) => false,
            (Materialization::Create, _) => check_portable_item_create(&bundle)?,
            (Materialization::LinkedUpdate, None) => {
                supports_item_composition(&bundle)
                    || supports_pattern_cards(&bundle)
                    || supports_independent_role_pairs(&bundle)
                    || supports_independent_role_expansion(&bundle)
                    || check_portable_item_pair_in_dashboard(&bundle, true)
                        .ok_or_else(unsupported)?
            }
            (Materialization::LinkedUpdate, Some(_)) => return Err(unsupported()),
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
                let (kind, title, fields) = match widget {
                    Widget::Graph { title, .. }
                        if !evidence.patterns.iter().any(|saved| {
                            (saved.review.page_index, saved.review.widget_index) == address
                        }) =>
                    {
                        (
                            "svggraph",
                            title.as_str(),
                            explicit_fields(&bundle, widget, evidence, address)?,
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
                        portable_fields(fields, evidence, address)?,
                    ),
                    _ if with_item => (
                        "item",
                        item_value_title(widget).ok_or_else(unsupported)?,
                        item_value_fields(&bundle, widget, evidence, address)?,
                    ),
                    _ => return Err(unsupported()),
                };
                materialized_widgets.push((widget.layout(), kind, title, fields));
            }
            let placements = match mode {
                Materialization::Append(placements) => placements,
                _ => None,
            };
            let geometry = layout::place(
                materialized_widgets.iter().map(|(layout, ..)| *layout),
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
                        "pages":[{"name":page.name,"display_period":"0","widgets":[{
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

pub(crate) fn check_portable_item_create(
    bundle: &TypedPortableBundle,
) -> Result<bool, WorkcopyError> {
    if supports_item_composition(bundle)
        || supports_independent_role_pairs(bundle)
        || supports_pattern_cards(bundle)
    {
        return Ok(true);
    }
    check_portable_item_pair_in_dashboard(bundle, true)
        .ok_or_else(|| WorkcopyError::new("portable_create_item_unverified"))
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
    bundle
        .catalogs
        .get(reference.catalog)
        .and_then(|catalog| {
            catalog
                .metrics
                .iter()
                .find(|metric| metric.id == reference.metric)
        })
        .filter(|metric| metric.value_type.is_numeric())
        .map(|metric| metric.origin)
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
    let sources = widget_sources(&bundle.project.roles, widget)?;
    let [source] = sources.as_slice() else {
        return Err(unsupported());
    };
    let mut selections = evidence
        .selections
        .iter()
        .filter(|selection| (selection.page_index, selection.widget_index) == address);
    let selection = selections
        .next()
        .filter(|selection| selection.field_index == source.field_index)
        .ok_or_else(unsupported)?;
    if selections.next().is_some() {
        return Err(unsupported());
    }
    let id = selection.itemid.as_deref().ok_or_else(unsupported)?;
    Ok(vec![json!({"type":"4","name":"itemid.0","value":id})])
}

fn unsupported() -> WorkcopyError {
    WorkcopyError::new("portable_materialization_unsupported")
}

fn explicit_fields(
    bundle: &zdashstitch_core::formats::TypedPortableBundle,
    graph: &Widget,
    evidence: &VerifiedPortableLldEvidence,
    address: (usize, usize),
) -> Result<Vec<Value>, WorkcopyError> {
    let sources = widget_sources(&bundle.project.roles, graph)?;
    const COLORS: [&str; 6] = ["FF0000", "0040FF", "00B85C", "BF00FF", "FF8000", "A94614"];
    let selections: Vec<_> = evidence
        .selections
        .iter()
        .filter(|selection| (selection.page_index, selection.widget_index) == address)
        .collect();
    if !(2..=COLORS.len()).contains(&sources.len()) || selections.len() != sources.len() {
        return Err(unsupported());
    }
    let mut hosts = BTreeSet::new();
    let mut items = BTreeSet::new();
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
        let id = selection.itemid.as_deref().ok_or_else(unsupported)?;
        hosts.insert(&selection.hostid);
        if !items.insert(id) {
            return Err(unsupported());
        }
        let color = source
            .color
            .and_then(|color| color.strip_prefix('#'))
            .unwrap_or(COLORS[slot]);
        fields.push(json!({"type":"4","name":format!("ds.0.itemids.{slot}"),"value":id}));
        fields.push(json!({"type":"1","name":format!("ds.0.color.{slot}"),"value":color.to_ascii_uppercase()}));
    }
    if !(2..=3).contains(&hosts.len()) {
        return Err(unsupported());
    }
    Ok(fields)
}

fn portable_fields(
    fields: &[ZabbixWidgetField],
    evidence: &VerifiedPortableLldEvidence,
    address: (usize, usize),
) -> Result<Vec<Value>, WorkcopyError> {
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
        || (selection_count == 0 && pattern_count == 0)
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
                    if !evidence.selected_single_host_patterns.contains(&(
                        address.0,
                        address.1,
                        field_index,
                    )) {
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
        || pattern_scope.is_some_and(|scope| {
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
