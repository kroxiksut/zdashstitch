// SPDX-License-Identifier: MIT OR Apache-2.0

//! The one-page 8.0.0 Global view composition, with verified exact sources.

use super::fixed_graph::{FixedGraphReview, FixedGraphSelection, Mask};
use super::{BTreeMap, BTreeSet, CopyContent, ReadMethod, ReadOnlyGateway, Value};
use super::{WIDGET_KEYS, graph_8_0, is_zabbix_id, json, number, reference};
use crate::SvgGraphItemTagFilter;
use crate::create::graph_8_0::patterns::{self, PatternInputs, PatternSpec};
use crate::create::portable_update::{has_room, rect};

#[derive(Eq, PartialEq)]
enum Graph {
    Dynamic(PatternSpec),
    Fixed {
        mask: Mask,
        selection: Option<(String, FixedGraphSelection)>,
    },
    FixedRows(Vec<String>),
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum GraphShape {
    Dynamic,
    FixedSource,
    FixedCopy,
}

#[derive(Eq, PartialEq)]
enum GraphEvidence {
    Dynamic(PatternInputs),
    Fixed(FixedGraphReview),
}

#[derive(Eq, PartialEq)]
pub(super) struct Scope {
    hostid: String,
    itemid: String,
    top_items: Vec<String>,
    graph: Graph,
}

#[derive(Eq, PartialEq)]
pub(super) struct Evidence {
    graph: GraphEvidence,
    matched_items: Vec<Value>,
}

impl Scope {
    pub(super) fn permits_float(&self, itemid: &str) -> bool {
        self.itemid == itemid
    }

    pub(super) fn fixed_mask(&self) -> Option<&Mask> {
        match &self.graph {
            Graph::Fixed { mask, .. } => Some(mask),
            Graph::Dynamic(_) | Graph::FixedRows(_) => None,
        }
    }

    pub(super) fn bind_fixed(&mut self, base: String, choice: FixedGraphSelection) -> Option<()> {
        let Graph::Fixed { selection, .. } = &mut self.graph else {
            return None;
        };
        *selection = Some((base, choice));
        Some(())
    }

    pub(super) fn fixed_review(evidence: &Evidence) -> Option<&FixedGraphReview> {
        match &evidence.graph {
            GraphEvidence::Fixed(review) => Some(review),
            GraphEvidence::Dynamic(_) => None,
        }
    }

    pub(super) async fn evidence(
        &self,
        reader: &ReadOnlyGateway,
        items: &[Value],
    ) -> crate::Result<Option<Evidence>> {
        if !items.iter().any(|item| {
            item["itemid"] == self.itemid
                && item["hostid"] == self.hostid
                && item["units"].is_string()
                && number(&item["flags"]) == Some(0)
        }) {
            return Ok(None);
        }
        let mut ids = BTreeMap::new();
        let graph = match &self.graph {
            Graph::Dynamic(spec) => {
                let Some(graph) = patterns::read_clone_inputs(reader, spec).await? else {
                    return Ok(None);
                };
                let Some((id, name)) = spec.exact_single_item(&graph, &self.hostid) else {
                    return Ok(None);
                };
                ids.insert(id.to_owned(), name.to_owned());
                GraphEvidence::Dynamic(graph)
            }
            Graph::Fixed {
                mask,
                selection: Some((base, choice)),
            } => {
                let Some(review) = mask.read(reader, base).await? else {
                    return Ok(None);
                };
                if !review.contains_selection(choice) {
                    return Ok(None);
                }
                GraphEvidence::Fixed(review)
            }
            Graph::Fixed {
                selection: None, ..
            }
            | Graph::FixedRows(_) => return Ok(None),
        };
        let mut top_ids = BTreeSet::new();
        for name in &self.top_items {
            let found = reader
                .portable_svggraph_item_matches(
                    std::slice::from_ref(&self.hostid),
                    name,
                    &SvgGraphItemTagFilter::default(),
                )
                .await?;
            let [item] = found.objects.as_slice() else {
                return Ok(None);
            };
            if found.truncated
                || item.hostid != self.hostid
                || item.name != *name
                || !top_ids.insert(item.itemid.clone())
                || ids
                    .insert(item.itemid.clone(), name.clone())
                    .is_some_and(|existing| existing != *name)
            {
                return Ok(None);
            }
        }
        let mut matched_items = reader
            .read_inventory_rows(
                ReadMethod::ItemGet,
                json!({
                    "itemids":ids.keys().collect::<Vec<_>>(),
                    "webitems":true,
                    "output":["itemid","hostid","name_resolved","key_","units","value_type","status","flags"],
                }),
            )
            .await?;
        matched_items.sort_by(|left, right| left["itemid"].as_str().cmp(&right["itemid"].as_str()));
        if matched_items.len() != ids.len()
            || matched_items.iter().zip(ids).any(|(item, (id, name))| {
                item["itemid"] != id
                    || item["hostid"] != self.hostid
                    || item["name_resolved"] != name
                    || item["key_"].as_str().is_none_or(str::is_empty)
                    || !item["units"].is_string()
                    || !matches!(number(&item["value_type"]), Some(0 | 3))
                    || number(&item["status"]) != Some(0)
                    || number(&item["flags"]) != Some(0)
            })
        {
            return Ok(None);
        }
        Ok(Some(Evidence {
            graph,
            matched_items,
        }))
    }
}

pub(super) fn content(document: &Value, with_additions: bool) -> Option<CopyContent> {
    content_with_graph(document, with_additions, GraphShape::Dynamic, false)
}

pub(super) fn fixed_source(document: &Value, with_additions: bool) -> Option<CopyContent> {
    content_with_graph(document, with_additions, GraphShape::FixedSource, false)
}

pub(super) fn fixed_copy(document: &Value) -> bool {
    content_with_graph(document, false, GraphShape::FixedCopy, false).is_some()
        || content_with_graph(document, true, GraphShape::FixedCopy, false).is_some()
}

pub(super) struct PortableFixedSources {
    pub item_value: String,
    pub graph_items: [String; 2],
    pub top_host: String,
    pub top_names: Vec<String>,
}

pub(super) fn portable_fixed_sources(document: &Value) -> Option<PortableFixedSources> {
    let content = content_with_graph(document, false, GraphShape::FixedCopy, true)?;
    let scope = content.global_view?;
    let Graph::FixedRows(rows) = scope.graph else {
        return None;
    };
    Some(PortableFixedSources {
        item_value: scope.itemid,
        graph_items: rows.try_into().ok()?,
        top_host: scope.hostid,
        top_names: scope.top_items,
    })
}

pub(super) fn portable_fixed_readback_shape(document: &Value) -> bool {
    content_with_graph(document, false, GraphShape::FixedCopy, false).is_some_and(|content| {
        content
            .global_view
            .is_some_and(|scope| matches!(scope.graph, Graph::FixedRows(rows) if rows.len() == 2))
    })
}

fn content_with_graph(
    document: &Value,
    with_additions: bool,
    graph_shape: GraphShape,
    portable: bool,
) -> Option<CopyContent> {
    let dashboard_keys = [
        "name",
        "display_period",
        "auto_start",
        "pages",
        "dashboardid",
    ];
    let page_keys = ["name", "display_period", "widgets", "dashboard_pageid"];
    let valid_dashboard = if portable {
        graph_8_0::allowed_keys(document, &dashboard_keys[..4], &[])
    } else {
        graph_8_0::allowed_keys(
            document,
            &dashboard_keys,
            &["private", "userid", "users", "userGroups", "uuid"],
        ) && document["dashboardid"].as_str().is_some_and(is_zabbix_id)
    };
    if !valid_dashboard
        || number(&document["display_period"]) != Some(30)
        || number(&document["auto_start"]) != Some(1)
    {
        return None;
    }
    let [page] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    let valid_page = if portable {
        graph_8_0::allowed_keys(page, &page_keys[..3], &[])
    } else {
        graph_8_0::allowed_keys(page, &page_keys, &[])
            && page["dashboard_pageid"].as_str().is_some_and(is_zabbix_id)
    };
    if !valid_page || page["name"] != "" || number(&page["display_period"]) != Some(0) {
        return None;
    }
    let widgets = page["widgets"].as_array()?;
    if !matches!((with_additions, widgets.len()), (false, 8) | (true, 9 | 10))
        || !layout(widgets, portable)?
    {
        return None;
    }
    let (additions, mut original): (Vec<_>, Vec<_>) =
        widgets.iter().partition(|widget| is_addition(widget));
    if with_additions || graph_shape == GraphShape::FixedCopy {
        // dashboard.get orders pages but does not order the widget rows.
        // The layout defines the original sequence in a copy read-back.
        original.sort_by_key(|widget| grid_position(widget));
    } else if !original
        .iter()
        .map(|widget| grid_position(widget))
        .is_sorted()
    {
        return None;
    }
    let [
        top,
        item,
        system,
        clock,
        graph,
        availability,
        severity,
        problems,
    ] = original.as_slice()
    else {
        return None;
    };
    let mut references = BTreeSet::new();
    let (hostid, top_items) = top_hosts(top, &mut references)?;
    let itemid = existing_item(item)?;
    Fields::widget(system, "systeminfo", 0)?.finish()?;
    let mut clock = Fields::widget(clock, "clock", 1)?;
    clock.integers(&[
        ("time_bold", 1),
        ("time_sec", 0),
        ("clock_type", 1),
        ("show.0", 2),
        ("show.1", 3),
    ])?;
    clock.finish()?;
    let graph = existing_graph(graph, &mut references, graph_shape)?;
    let mut availability = Fields::widget(availability, "hostavail", 0)?;
    availability.integer("interface_type.0", 1)?;
    availability.finish()?;
    let mut severity = Fields::widget(severity, "problemsbysv", 0)?;
    severity.integer("show_type", 1)?;
    severity.reference(&mut references)?;
    severity.finish()?;
    let mut problems = Fields::widget(problems, "problems", 0)?;
    problems.integers(&[("show", 3), ("show_tags", 3)])?;
    problems.reference(&mut references)?;
    problems.finish()?;

    let mut content = CopyContent::default();
    content.items.insert(itemid.into());
    content.item_value_ids.insert(itemid.into());
    let mut added_types = BTreeSet::new();
    for widget in additions {
        let kind = widget["type"].as_str()?;
        if !added_types.insert(kind) {
            return None;
        }
        match kind {
            "svggraph" => {
                let rows = graph_8_0::ordinary_explicit_item_ids(widget["fields"].as_array()?)?;
                for id in rows {
                    if !content.items.insert(id.clone()) {
                        return None;
                    }
                    content.float_graph_items.insert(id);
                }
            }
            "item" => {
                let mut card = Fields::widget(widget, "item", 0)?;
                let id = card.id("itemid.0", 4)?;
                card.finish()?;
                if !content.items.insert(id.into()) {
                    return None;
                }
                content.item_value_ids.insert(id.into());
            }
            _ => return None,
        }
    }
    content.global_view = Some(Scope {
        hostid: hostid.into(),
        itemid: itemid.into(),
        top_items,
        graph,
    });
    Some(content)
}

fn is_addition(widget: &Value) -> bool {
    matches!(widget["type"].as_str(), Some("svggraph" | "item"))
        && number(&widget["view_mode"]) == Some(0)
}

pub(super) fn grid_position(widget: &Value) -> Option<(u32, u32)> {
    let [x, y, _, _] = rect(widget)?;
    Some((y, x))
}

fn layout(widgets: &[Value], portable: bool) -> Option<bool> {
    let mut ids = BTreeSet::new();
    for (index, widget) in widgets.iter().enumerate() {
        if !graph_8_0::allowed_keys(widget, &WIDGET_KEYS, &["widgetid", "fields"])
            || !has_room(&widgets[..index], widget)?
        {
            return Some(false);
        }
        match widget.get("widgetid") {
            None if portable => {}
            Some(id)
                if !portable
                    && id
                        .as_str()
                        .is_some_and(|id| is_zabbix_id(id) && ids.insert(id)) => {}
            None if is_addition(widget) => {}
            _ => return Some(false),
        }
    }
    Some(true)
}

pub(super) fn top_hosts<'a>(
    widget: &'a Value,
    references: &mut BTreeSet<&'a str>,
) -> Option<(&'a str, Vec<String>)> {
    let mut fields = Fields::widget(widget, "tophosts", 0)?;
    let hostid = fields.id("hostids.0", 3)?;
    let mut names = Vec::new();
    for column in 0..6 {
        fields.string(&format!("columns.{column}.name"))?;
        fields.integer(
            &format!("columns.{column}.data"),
            if column == 0 { 2 } else { 1 },
        )?;
        let name = fields.string(&format!("columns.{column}.item"))?;
        if column != 0 {
            if name.is_empty()
                || name.len() > 255
                || !name.is_ascii()
                || name
                    .chars()
                    .any(|ch| ch.is_control() || matches!(ch, '*' | '{' | '}'))
            {
                return None;
            }
            names.push(name.to_owned());
        }
    }
    let min = fields.decimal("columns.1.min")?;
    let max = fields.decimal("columns.1.max")?;
    if min >= max || names.iter().collect::<BTreeSet<_>>().len() != names.len() {
        return None;
    }
    fields.integers(&[
        ("columns.1.display", 3),
        ("columns.5.decimal_places", 0),
        ("column", 1),
    ])?;
    fields.color("columns.1.base_color")?;
    let mut last = min;
    for index in 0..3 {
        fields.color(&format!("columnsthresholds.1.color.{index}"))?;
        let threshold = fields.decimal(&format!("columnsthresholds.1.threshold.{index}"))?;
        if threshold <= last || threshold > max {
            return None;
        }
        last = threshold;
    }
    fields.reference(references)?;
    fields.finish()?;
    Some((hostid, names))
}

fn existing_item(widget: &Value) -> Option<&str> {
    let mut fields = Fields::widget(widget, "item", 1)?;
    let itemid = fields.id("itemid.0", 4)?;
    fields.integers(&[
        ("show.0", 1),
        ("show.1", 2),
        ("show.2", 4),
        ("units_show", 0),
        ("units_bold", 0),
        ("desc_bold", 1),
    ])?;
    fields.string("description")?;
    fields.finish()?;
    Some(itemid)
}

fn existing_graph<'a>(
    widget: &'a Value,
    references: &mut BTreeSet<&'a str>,
    shape: GraphShape,
) -> Option<Graph> {
    let mut fields = Fields::widget(widget, "svggraph", 1)?;
    let graph = match shape {
        GraphShape::Dynamic | GraphShape::FixedSource => {
            let host = fields.string("ds.0.hosts.0")?;
            let item = fields.string("ds.0.items.0")?;
            let color = fields.color("ds.0.color")?;
            if shape == GraphShape::FixedSource {
                Graph::Fixed {
                    mask: Mask::new(widget["widgetid"].as_str()?, host, item, color)?,
                    selection: None,
                }
            } else {
                Graph::Dynamic(PatternSpec::exact_single_host(host, item)?)
            }
        }
        GraphShape::FixedCopy => {
            fields.integer("ds.0.dataset_type", 0)?;
            let count = fields
                .0
                .keys()
                .filter(|name| name.starts_with("ds.0.itemids."))
                .count();
            if !(1..=super::fixed_graph::PATTERN_RENDER_LIMIT).contains(&count) {
                return None;
            }
            let mut item_ids = BTreeSet::new();
            let mut rows = Vec::with_capacity(count);
            for index in 0..count {
                let id = fields.id(&format!("ds.0.itemids.{index}"), 4)?;
                if !item_ids.insert(id) {
                    return None;
                }
                rows.push(id.to_owned());
                fields.color(&format!("ds.0.color.{index}"))?;
            }
            Graph::FixedRows(rows)
        }
    };
    fields.integers(&[
        ("lefty", 0),
        ("righty", 0),
        ("axisx", 0),
        ("legend", 0),
        ("show_hostnames", 1),
    ])?;
    if fields.string("time_period.from")? != "now-1h" || fields.string("time_period.to")? != "now" {
        return None;
    }
    fields.reference(references)?;
    fields.finish()?;
    Some(graph)
}

struct Fields<'a>(BTreeMap<&'a str, (u32, &'a Value)>);

impl<'a> Fields<'a> {
    fn widget(widget: &'a Value, kind: &str, mode: u32) -> Option<Self> {
        if widget["type"] != kind || number(&widget["view_mode"]) != Some(mode) {
            return None;
        }
        let mut fields = BTreeMap::new();
        for field in widget["fields"].as_array()? {
            if !graph_8_0::allowed_keys(field, &["type", "name", "value"], &[])
                || fields
                    .insert(
                        field["name"].as_str()?,
                        (number(&field["type"])?, &field["value"]),
                    )
                    .is_some()
            {
                return None;
            }
        }
        Some(Self(fields))
    }

    fn value(&mut self, field: &str, kind: u32) -> Option<&'a Value> {
        let (actual, value) = self.0.remove(field)?;
        (actual == kind).then_some(value)
    }

    fn integer(&mut self, field: &str, value: u32) -> Option<()> {
        (number(self.value(field, 0)?)? == value).then_some(())
    }

    fn integers(&mut self, fields: &[(&str, u32)]) -> Option<()> {
        for (field, value) in fields {
            self.integer(field, *value)?;
        }
        Some(())
    }

    fn string(&mut self, field: &str) -> Option<&'a str> {
        self.value(field, 1)?.as_str()
    }

    fn id(&mut self, field: &str, kind: u32) -> Option<&'a str> {
        self.value(field, kind)?
            .as_str()
            .filter(|id| is_zabbix_id(id))
    }

    fn color(&mut self, field: &str) -> Option<&'a str> {
        let color = self.string(field)?;
        (color.len() == 6 && color.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(color)
    }

    fn decimal(&mut self, field: &str) -> Option<f64> {
        let number = self.string(field)?.parse::<f64>().ok()?;
        number.is_finite().then_some(number)
    }

    fn reference(&mut self, references: &mut BTreeSet<&'a str>) -> Option<()> {
        let id = self.string("reference")?;
        (reference(id) && references.insert(id)).then_some(())
    }

    fn finish(self) -> Option<()> {
        self.0.is_empty().then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create::clone_8_0::{BlueprintItemBinding, append_to_copy};
    use crate::create::content_fingerprint;

    fn adjacent_graph() -> Value {
        json!({"type":"svggraph","view_mode":"1","fields":[
            {"type":1,"name":"ds.0.hosts.0","value":"Fixture host"},
            {"type":1,"name":"ds.0.items.0","value":"Test CPU utilization"},
            {"type":1,"name":"ds.0.color","value":"CC2200"},
            {"type":0,"name":"lefty","value":0},
            {"type":0,"name":"righty","value":0},
            {"type":0,"name":"axisx","value":0},
            {"type":0,"name":"legend","value":0},
            {"type":1,"name":"reference","value":"ABCDE"},
            {"type":1,"name":"time_period.from","value":"now-1h"},
            {"type":1,"name":"time_period.to","value":"now"},
            {"type":0,"name":"show_hostnames","value":1}
        ]})
    }

    #[test]
    fn adjacent_graph_requires_a_complete_supported_shape_and_unique_reference() {
        let graph = adjacent_graph();
        let mut references = BTreeSet::new();
        assert!(existing_graph(&graph, &mut references, GraphShape::Dynamic).is_some());
        assert!(existing_graph(&graph, &mut references, GraphShape::Dynamic).is_none());
        for (index, key, value) in [
            (0, "value", json!("Fixture *")),
            (1, "value", json!("{HOST.NAME}")),
            (6, "name", json!("unsupported")),
            (6, "name", json!("axisx")),
            (7, "name", json!("time_period._reference")),
            (7, "type", json!(0)),
            (8, "value", json!("now-2h")),
        ] {
            let mut changed = graph.clone();
            changed["fields"][index][key] = value;
            assert!(existing_graph(&changed, &mut BTreeSet::new(), GraphShape::Dynamic).is_none());
        }
    }

    #[test]
    fn fixed_graph_accepts_the_proven_mask_shape_without_accepting_dynamic_copy() {
        let mut graph = adjacent_graph();
        graph["widgetid"] = json!("101");
        graph["fields"][0]["value"] = json!("Fixture *");
        graph["fields"][1]["value"] = json!("Test CPU *");
        assert!(existing_graph(&graph, &mut BTreeSet::new(), GraphShape::FixedSource).is_some());
        assert!(existing_graph(&graph, &mut BTreeSet::new(), GraphShape::Dynamic).is_none());
        for field in [
            json!({"type":0,"name":"ds.0.type","value":2}),
            json!({"type":1,"name":"or.0.items.0","value":"*"}),
            json!({"type":1,"name":"ds.0.items.1","value":"Other metric"}),
            json!({"type":1,"name":"unexpected","value":"synthetic-sensitive-marker"}),
        ] {
            let mut altered = graph.clone();
            altered["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("fixture Graph fields"))
                .push(field);
            assert!(
                existing_graph(&altered, &mut BTreeSet::new(), GraphShape::FixedSource).is_none()
            );
        }
    }

    fn source_dashboard() -> Value {
        let field =
            |name: &str, kind: u32, value: Value| json!({"name":name,"type":kind,"value":value});
        let mut top = vec![field("hostids.0", 3, json!("80"))];
        for column in 0..6 {
            let name = format!("Metric {column}");
            top.extend([
                field(&format!("columns.{column}.name"), 1, json!(name)),
                field(
                    &format!("columns.{column}.data"),
                    0,
                    json!(if column == 0 { 2 } else { 1 }),
                ),
                field(&format!("columns.{column}.item"), 1, json!(name)),
            ]);
        }
        top.extend([
            field("columns.1.min", 1, json!("0")),
            field("columns.1.max", 1, json!("100")),
            field("columns.1.display", 0, json!(3)),
            field("columns.5.decimal_places", 0, json!(0)),
            field("column", 0, json!(1)),
            field("columns.1.base_color", 1, json!("3366FF")),
            field("reference", 1, json!("FGHIJ")),
        ]);
        for (index, value) in ["25", "50", "75"].into_iter().enumerate() {
            top.extend([
                field(
                    &format!("columnsthresholds.1.color.{index}"),
                    1,
                    json!("CC0000"),
                ),
                field(
                    &format!("columnsthresholds.1.threshold.{index}"),
                    1,
                    json!(value),
                ),
            ]);
        }
        let mut widgets = [
            json!({"type":"tophosts","view_mode":0,"fields":top}),
            json!({"type":"item","view_mode":1,"fields":[
                field("itemid.0", 4, json!("91")), field("show.0", 0, json!(1)),
                field("show.1", 0, json!(2)), field("show.2", 0, json!(4)),
                field("units_show", 0, json!(0)), field("units_bold", 0, json!(0)),
                field("desc_bold", 0, json!(1)), field("description", 1, json!("CPU")),
            ]}),
            json!({"type":"systeminfo","view_mode":0,"fields":[]}),
            json!({"type":"clock","view_mode":1,"fields":[
                field("time_bold", 0, json!(1)), field("time_sec", 0, json!(0)),
                field("clock_type", 0, json!(1)), field("show.0", 0, json!(2)),
                field("show.1", 0, json!(3)),
            ]}),
            adjacent_graph(),
            json!({"type":"hostavail","view_mode":0,"fields":[
                field("interface_type.0", 0, json!(1)),
            ]}),
            json!({"type":"problemsbysv","view_mode":0,"fields":[
                field("show_type", 0, json!(1)), field("reference", 1, json!("KLMNO")),
            ]}),
            json!({"type":"problems","view_mode":0,"fields":[
                field("show", 0, json!(3)), field("show_tags", 0, json!(3)),
                field("reference", 1, json!("PQRST")),
            ]}),
        ];
        for (i, widget) in widgets.iter_mut().enumerate() {
            widget["widgetid"] = json!((100 + i).to_string());
            widget["name"] = json!("");
            widget["x"] = json!(0);
            widget["y"] = json!(6 * i);
            widget["width"] = json!(24);
            widget["height"] = json!(6);
        }
        json!({"name":"Fixture Dashboard","dashboardid":"30","display_period":30,"auto_start":1,
            "pages":[{"dashboard_pageid":"40","name":"","display_period":0,"widgets":widgets}]})
    }

    #[test]
    fn top_hosts_scope_refuses_groups_other_hosts_links_and_name_patterns() {
        let source = source_dashboard();
        let top = &source["pages"][0]["widgets"][0];
        assert!(top_hosts(top, &mut BTreeSet::new()).is_some());
        for field in [
            json!({"name":"groupids.0", "type":2, "value":"71"}),
            json!({"name":"hostids.1", "type":3, "value":"81"}),
            json!({"name":"hostids._reference", "type":1, "value":"ABCDE._hostids"}),
            json!({"name":"columns.1.time_period._reference", "type":1, "value":"ABCDE._timeperiod"}),
            json!({"name":"unverified", "type":0, "value":"0"}),
        ] {
            let mut changed = top.clone();
            changed["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("Top hosts fields"))
                .push(field);
            assert!(top_hosts(&changed, &mut BTreeSet::new()).is_none());
        }
        for name in ["Metric *", "{HOST.NAME}"] {
            let mut changed = top.clone();
            let field = changed["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("Top hosts fields"))
                .iter_mut()
                .find(|field| field["name"] == "columns.1.item")
                .unwrap_or_else(|| panic!("first metric column"));
            field["value"] = json!(name);
            assert!(top_hosts(&changed, &mut BTreeSet::new()).is_none());
        }
    }

    fn fixed_rows_dashboard() -> Value {
        let mut document = source_dashboard();
        let fields = document["pages"][0]["widgets"][4]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture Graph fields"));
        fields.drain(0..3);
        fields.extend([
            json!({"name":"ds.0.dataset_type","type":0,"value":"0"}),
            json!({"name":"ds.0.itemids.0","type":4,"value":"201"}),
            json!({"name":"ds.0.itemids.1","type":4,"value":"202"}),
            json!({"name":"ds.0.color.0","type":1,"value":"ABCDEF"}),
            json!({"name":"ds.0.color.1","type":1,"value":"414243"}),
        ]);
        document
    }

    #[test]
    fn portable_append_clock_candidate_preserves_whole_fixed_dashboard() {
        crate::create::portable_update::fixed_clock_append::run_candidate_checks(
            fixed_rows_dashboard(),
        );
    }

    #[test]
    fn fixed_graph_readback_keeps_indexed_row_ids_colors_and_full_dashboard() {
        use super::super::fixed_graph::readback_fingerprint;
        let mut document = fixed_rows_dashboard();
        let before = readback_fingerprint(&document)
            .unwrap_or_else(|| panic!("fixture fixed Graph fingerprint"));
        assert!(portable_fixed_readback_shape(&document));
        assert!(portable_fixed_sources(&document).is_none());
        let mut portable = document.clone();
        portable
            .as_object_mut()
            .unwrap_or_else(|| panic!("dashboard"))
            .remove("dashboardid");
        portable["pages"][0]
            .as_object_mut()
            .unwrap_or_else(|| panic!("page"))
            .remove("dashboard_pageid");
        for widget in portable["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"))
        {
            widget
                .as_object_mut()
                .unwrap_or_else(|| panic!("widget"))
                .remove("widgetid");
        }
        let sources =
            portable_fixed_sources(&portable).unwrap_or_else(|| panic!("exact portable sources"));
        assert_eq!(sources.graph_items, ["201", "202"]);
        assert_eq!(sources.item_value, "91");
        assert_eq!(sources.top_host, "80");
        assert_eq!(sources.top_names.len(), 5);
        assert!(!portable_fixed_readback_shape(&portable));
        for index in [1, 3, 4] {
            let mut shown = portable.clone();
            shown["pages"][0]["widgets"][index]["view_mode"] = json!(0);
            assert!(portable_fixed_sources(&shown).is_none());
        }
        document["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture page widgets"))
            .reverse();
        assert_eq!(
            readback_fingerprint(&document).as_deref(),
            Some(before.as_str())
        );
        let fields = document["pages"][0]["widgets"][3]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture Graph fields"));
        let first = fields.len() - 4;
        fields[first]["value"] = json!("202");
        fields[first + 1]["value"] = json!("201");
        assert_ne!(
            readback_fingerprint(&document).as_deref(),
            Some(before.as_str())
        );
        document["pages"][0]["widgets"][3]["fields"][first]["value"] = json!("201");
        assert!(readback_fingerprint(&document).is_none());
        document["pages"][0]["widgets"][3]["fields"][first]["value"] = json!("202");
        let fields = document["pages"][0]["widgets"][3]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture Graph fields"));
        let limit = super::super::fixed_graph::PATTERN_RENDER_LIMIT;
        for index in 2..limit {
            fields.push(json!({"name":format!("ds.0.itemids.{index}"),"type":4,
                "value":(index + 201).to_string()}));
            fields.push(json!({"name":format!("ds.0.color.{index}"),"type":1,"value":"ABCDEF"}));
        }
        assert!(readback_fingerprint(&document).is_some());
        assert!(!portable_fixed_readback_shape(&document));
        let fields = document["pages"][0]["widgets"][3]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture Graph fields"));
        fields.push(json!({"name":format!("ds.0.itemids.{limit}"),"type":4,"value":"999"}));
        fields.push(json!({"name":format!("ds.0.color.{limit}"),"type":1,"value":"ABCDEF"}));
        assert!(readback_fingerprint(&document).is_none());
    }

    #[test]
    fn portable_update_fixed_graph_readback_preserves_every_id_and_other_widget() {
        use crate::{PortableUpdateReadback, VersionedDashboardSnapshot};

        let snapshot = |raw| {
            VersionedDashboardSnapshot::from_adapter_raw(
                "connection".into(),
                "8.0.0".parse().unwrap_or_else(|_| panic!("version")),
                raw,
            )
            .unwrap_or_else(|error| panic!("snapshot: {error}"))
        };
        let mut raw = fixed_rows_dashboard();
        raw["private"] = json!("1");
        raw["userid"] = json!("3");
        raw["users"] = json!([]);
        raw["userGroups"] = json!([]);
        let readback = PortableUpdateReadback::UpdatedFixedGlobalViewGraph;
        let expected = readback
            .fingerprint(&snapshot(raw.clone()))
            .unwrap_or_else(|| panic!("complete fixed Global view"));

        let mut reordered = raw.clone();
        let widgets = reordered["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"));
        widgets.reverse();
        for widget in widgets {
            widget["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("fields"))
                .reverse();
        }
        assert!(readback.matches_fingerprint(&snapshot(reordered), &expected));
        for (path, value) in [
            ("/dashboardid", json!("31")),
            ("/userid", json!("5")),
            ("/private", json!("0")),
            ("/users", json!([{"userid":"20","permission":"2"}])),
            ("/pages/0/dashboard_pageid", json!("42")),
            ("/pages/0/widgets/0/widgetid", json!("109")),
            ("/pages/0/widgets/1/fields/0/value", json!("92")),
            ("/pages/0/widgets/4/fields/10/value", json!("203")),
        ] {
            let mut changed = raw.clone();
            *changed
                .pointer_mut(path)
                .unwrap_or_else(|| panic!("fixture path {path}")) = value;
            assert!(
                !readback.matches_fingerprint(&snapshot(changed), &expected),
                "{path}"
            );
        }
    }

    fn binding(id: &str, host: &str) -> BlueprintItemBinding {
        BlueprintItemBinding {
            itemid: id.into(),
            hostid: host.into(),
            key: "test.metric".into(),
            units: "B".into(),
            value_type: 3,
            discovery: None,
        }
    }

    #[test]
    fn fixed_copy_addition_requires_the_explicit_path_and_preserves_readback() {
        use super::super::fixed_graph::readback_fingerprint;
        let mut source = source_dashboard();
        let graph_fields = &mut source["pages"][0]["widgets"][4]["fields"];
        graph_fields[0]["value"] = json!("fixture-host-*");
        graph_fields[1]["value"] = json!("fixture metric *");
        let card = (
            json!({"type":"item","name":"New card","view_mode":0,
            "x":24,"y":6,"width":24,"height":6,"fields":[
                {"name":"itemid.0","type":4,"value":"94"},
            ]}),
            vec![binding("94", "83")],
        );
        assert!(append_to_copy(&source, "40", vec![card.clone()], false).is_none());
        let (mut combined, _, _) = append_to_copy(&source, "40", vec![card], true)
            .unwrap_or_else(|| panic!("fixed Graph source with Item value addition"));
        assert!(readback_fingerprint(&combined).is_none());
        let fields = combined["pages"][0]["widgets"]
            .as_array_mut()
            .and_then(|widgets| {
                widgets
                    .iter_mut()
                    .find(|widget| widget["type"] == "svggraph")
            })
            .and_then(|graph| graph["fields"].as_array_mut())
            .unwrap_or_else(|| panic!("fixture Graph fields"));
        fields.splice(
            0..3,
            [
                json!({"name":"ds.0.dataset_type","type":0,"value":"0"}),
                json!({"name":"ds.0.itemids.0","type":4,"value":"201"}),
                json!({"name":"ds.0.color.0","type":1,"value":"ABCDEF"}),
            ],
        );
        let expected = readback_fingerprint(&combined)
            .unwrap_or_else(|| panic!("fixed copy fingerprint including addition"));
        assert!(content(&combined, true).is_none());
        let added = combined["pages"][0]["widgets"]
            .as_array_mut()
            .and_then(|widgets| {
                widgets
                    .iter_mut()
                    .find(|widget| widget["name"] == "New card")
            })
            .unwrap_or_else(|| panic!("added Item value"));
        added["fields"][0]["value"] = json!("95");
        assert_ne!(
            readback_fingerprint(&combined).as_deref(),
            Some(expected.as_str())
        );
    }

    #[test]
    fn copy_additions_preserve_grid_positions_and_validate_unordered_readback() {
        let source = source_dashboard();
        let graph = (
            json!({"type":"svggraph","name":"New Graph","view_mode":0,
            "x":48,"y":12,"width":24,"height":6,"fields":[
                {"name":"ds.0.dataset_type","type":0,"value":0},
                {"name":"ds.0.itemids.0","type":4,"value":"92"},
                {"name":"ds.0.color.0","type":1,"value":"CC0000"},
                {"name":"ds.0.itemids.1","type":4,"value":"93"},
                {"name":"ds.0.color.1","type":1,"value":"3366FF"},
            ]}),
            vec![binding("92", "81"), binding("93", "82")],
        );
        let card = (
            json!({"type":"item","name":"New card","view_mode":0,
            "x":24,"y":6,"width":24,"height":6,"fields":[
                {"name":"itemid.0","type":4,"value":"94"},
            ]}),
            vec![binding("94", "83")],
        );
        assert!(content(&source, false).is_some());
        assert!(append_to_copy(&source, "40", vec![], false).is_none());
        for additions in [
            vec![graph.clone()],
            vec![card.clone()],
            vec![graph.clone(), card.clone()],
        ] {
            let count = additions.len();
            let (planned, _, scoped) = append_to_copy(&source, "40", additions, false)
                .unwrap_or_else(|| panic!("valid copy additions"));
            assert!(scoped);
            assert!(content(&planned, false).is_none());
            assert!(content(&planned, true).is_some());
            let mut observed = planned.clone();
            observed["dashboardid"] = json!("31");
            observed["pages"][0]["dashboard_pageid"] = json!("41");
            let widgets = observed["pages"][0]["widgets"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("widgets"));
            assert_eq!(widgets.len(), 8 + count);
            assert!(widgets.iter().map(grid_position).is_sorted());
            let originals: Vec<_> = widgets
                .iter()
                .filter(|widget| !is_addition(widget))
                .cloned()
                .collect();
            assert_eq!(json!(originals), source["pages"][0]["widgets"]);
            for (i, widget) in widgets.iter_mut().enumerate() {
                widget["widgetid"] = json!((200 + i).to_string());
            }
            widgets.reverse();
            assert!(content(&observed, true).is_some());
            assert_eq!(
                content_fingerprint(&observed),
                content_fingerprint(&planned)
            );
            observed["pages"][0]["widgets"][0]["x"] = json!(1);
            assert!(content(&observed, true).is_some());
            assert_ne!(
                content_fingerprint(&observed),
                content_fingerprint(&planned)
            );
            observed["pages"][0]["widgets"][0]["widgetid"] =
                observed["pages"][0]["widgets"][1]["widgetid"].clone();
            assert!(content(&observed, true).is_none());
        }
        assert!(append_to_copy(&source, "40", vec![graph.clone(), graph.clone()], false).is_none());
        let mut wrong_row = graph.clone();
        wrong_row.1[0].itemid = "99".into();
        let mut unknown = graph.clone();
        unknown.0["fields"][0]["name"] = json!("time_period._reference");
        let mut wrong_card = card.clone();
        wrong_card.0["fields"][0]["value"] = json!("92");
        wrong_card.1[0].itemid = "92".into();
        let mut overlap = card.clone();
        overlap.0["x"] = json!(48);
        overlap.0["y"] = json!(12);
        let mut outside = card.clone();
        outside.0["x"] = json!(49);
        let mut bottom_corner = card.clone();
        bottom_corner.0["x"] = json!(48);
        bottom_corner.0["y"] = json!(58);
        assert!(append_to_copy(&source, "40", vec![bottom_corner], false).is_some());
        assert!(append_to_copy(&source, "40", vec![wrong_row], false).is_none());
        assert!(append_to_copy(&source, "40", vec![unknown], false).is_none());
        assert!(append_to_copy(&source, "40", vec![outside], false).is_none());
        assert!(append_to_copy(&source, "40", vec![graph.clone(), wrong_card], false).is_none());
        assert!(append_to_copy(&source, "40", vec![graph, overlap], false).is_none());
        assert!(append_to_copy(&source, "41", vec![card], false).is_none());
    }
}
