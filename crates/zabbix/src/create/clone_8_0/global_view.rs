// SPDX-License-Identifier: MIT OR Apache-2.0

//! The one-page 8.0.0 Global view composition, with verified exact sources.

use super::{BTreeMap, BTreeSet, CopyContent, ReadMethod, ReadOnlyGateway, Value};
use super::{WIDGET_KEYS, graph_8_0, is_zabbix_id, json, number, reference};
use crate::SvgGraphItemTagFilter;
use crate::create::graph_8_0::patterns::{self, PatternInputs, PatternSpec};
use crate::create::portable_update::{has_room, rect};

#[derive(Eq, PartialEq)]
pub(super) struct Scope {
    hostid: String,
    itemid: String,
    top_items: Vec<String>,
    graph: PatternSpec,
}

#[derive(Eq, PartialEq)]
pub(super) struct Evidence {
    graph: PatternInputs,
    matched_items: Vec<Value>,
}

impl Scope {
    pub(super) fn permits_float(&self, itemid: &str) -> bool {
        self.itemid == itemid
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
        let Some(graph) = patterns::read_clone_inputs(reader, &self.graph).await? else {
            return Ok(None);
        };
        let Some((graph_id, graph_name)) = self.graph.exact_single_item(&graph, &self.hostid)
        else {
            return Ok(None);
        };
        let mut ids = BTreeMap::new();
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
                || ids.insert(item.itemid.clone(), name.as_str()).is_some()
            {
                return Ok(None);
            }
        }
        if ids
            .insert(graph_id.to_owned(), graph_name)
            .is_some_and(|name| name != graph_name)
        {
            return Ok(None);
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
    if !graph_8_0::allowed_keys(
        document,
        &[
            "name",
            "display_period",
            "auto_start",
            "pages",
            "dashboardid",
        ],
        &["private", "userid", "users", "userGroups", "uuid"],
    ) || number(&document["display_period"]) != Some(30)
        || number(&document["auto_start"]) != Some(1)
        || !document["dashboardid"].as_str().is_some_and(is_zabbix_id)
    {
        return None;
    }
    let [page] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    if !graph_8_0::allowed_keys(
        page,
        &["dashboard_pageid", "name", "display_period", "widgets"],
        &[],
    ) || !page["dashboard_pageid"].as_str().is_some_and(is_zabbix_id)
        || page["name"] != ""
        || number(&page["display_period"]) != Some(0)
    {
        return None;
    }
    let widgets = page["widgets"].as_array()?;
    if !matches!((with_additions, widgets.len()), (false, 8) | (true, 9 | 10)) || !layout(widgets)?
    {
        return None;
    }
    let (additions, mut original): (Vec<_>, Vec<_>) =
        widgets.iter().partition(|widget| is_addition(widget));
    if with_additions {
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
    let graph = existing_graph(graph, &mut references)?;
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

fn layout(widgets: &[Value]) -> Option<bool> {
    let mut ids = BTreeSet::new();
    for (index, widget) in widgets.iter().enumerate() {
        if !graph_8_0::allowed_keys(widget, &WIDGET_KEYS, &["widgetid", "fields"])
            || !has_room(&widgets[..index], widget)?
        {
            return Some(false);
        }
        match widget.get("widgetid") {
            Some(id)
                if id
                    .as_str()
                    .is_some_and(|id| is_zabbix_id(id) && ids.insert(id)) => {}
            None if is_addition(widget) => {}
            _ => return Some(false),
        }
    }
    Some(true)
}

fn top_hosts<'a>(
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
) -> Option<PatternSpec> {
    let mut fields = Fields::widget(widget, "svggraph", 1)?;
    let spec = PatternSpec::exact_single_host(
        fields.string("ds.0.hosts.0")?,
        fields.string("ds.0.items.0")?,
    )?;
    fields.color("ds.0.color")?;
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
    Some(spec)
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

    fn color(&mut self, field: &str) -> Option<()> {
        let color = self.string(field)?;
        (color.len() == 6 && color.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(())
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
        assert!(existing_graph(&graph, &mut references).is_some());
        assert!(existing_graph(&graph, &mut references).is_none());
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
            assert!(existing_graph(&changed, &mut BTreeSet::new()).is_none());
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
        assert!(append_to_copy(&source, "40", vec![]).is_none());
        for additions in [
            vec![graph.clone()],
            vec![card.clone()],
            vec![graph.clone(), card.clone()],
        ] {
            let count = additions.len();
            let (planned, _, scoped) = append_to_copy(&source, "40", additions)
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
        assert!(append_to_copy(&source, "40", vec![graph.clone(), graph.clone()]).is_none());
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
        assert!(append_to_copy(&source, "40", vec![bottom_corner]).is_some());
        assert!(append_to_copy(&source, "40", vec![wrong_row]).is_none());
        assert!(append_to_copy(&source, "40", vec![unknown]).is_none());
        assert!(append_to_copy(&source, "40", vec![outside]).is_none());
        assert!(append_to_copy(&source, "40", vec![graph.clone(), wrong_card]).is_none());
        assert!(append_to_copy(&source, "40", vec![graph, overlap]).is_none());
        assert!(append_to_copy(&source, "41", vec![card]).is_none());
    }
}
