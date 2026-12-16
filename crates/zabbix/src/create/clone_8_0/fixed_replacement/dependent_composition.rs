// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{BTreeMap, BTreeSet, Mapping, Value, graph_8_0, is_zabbix_id, number};

/// The item roles of the witnessed private copy, in the order of the
/// verified renderer projection. Presentation fields use the existing
/// Global view validator and complete Create read-back.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Composition {
    original_card: String,
    original_graph: [String; 2],
    added_graph: [String; 3],
    added_card: String,
}

impl Composition {
    pub(super) fn of(projected: &Value) -> Option<Self> {
        let widgets = projected["pages"][0]["widgets"].as_array()?;
        let original_card = widget(widgets, "item", 1)?;
        let description = field(original_card, "description", 1)?;
        if description
            .chars()
            .any(|c| c.is_control() || matches!(c, '{' | '}'))
        {
            return None;
        }
        let added_graph = widget(widgets, "svggraph", 0)?;
        let fields = added_graph["fields"].as_array()?;
        // One Item list data set with three ordered rows and their colors.
        if fields.len() != 7 {
            return None;
        }
        let scope = Self {
            original_card: field(original_card, "itemid.0", 4)?.into(),
            original_graph: rows(widget(widgets, "svggraph", 1)?)?,
            added_graph: graph_8_0::ordinary_explicit_item_ids(fields)?
                .try_into()
                .ok()?,
            added_card: field(widget(widgets, "item", 0)?, "itemid.0", 4)?.into(),
        };
        let ids = [&scope.original_card, &scope.added_card]
            .into_iter()
            .chain(&scope.original_graph)
            .chain(&scope.added_graph)
            .collect::<BTreeSet<_>>();
        (ids.len() == 7 && ids.into_iter().all(|id| id != "0" && is_zabbix_id(id))).then_some(scope)
    }

    pub(super) fn replacement_card_pair<'a>(
        &'a self,
        mapping: &'a Mapping,
        facts: &BTreeMap<&str, &Value>,
        source: &str,
        target: &str,
    ) -> Option<[&'a str; 2]> {
        let [first, retained] = &self.original_graph;
        let [added_first, added_second, added_third] = &self.added_graph;
        let moves = [&self.original_card, first, added_first, &self.added_card];
        if mapping.len() != moves.len()
            || moves.iter().any(|id| {
                !mapping.contains_key(*id)
                    || facts
                        .get(id.as_str())
                        .is_none_or(|item| item["hostid"] != source)
            })
        {
            return None;
        }
        let mut retained_hosts = BTreeSet::new();
        for id in [retained, added_second, added_third] {
            let host = facts.get(id.as_str())?["hostid"].as_str()?;
            if host == "0"
                || !is_zabbix_id(host)
                || host == source
                || host == target
                || !retained_hosts.insert(host)
            {
                return None;
            }
        }
        for (id, value_type, units) in [
            (&self.original_card, 3, "B"),
            (first, 0, "%"),
            (retained, 3, "B"),
            (added_first, 0, "%"),
            (added_second, 0, "%"),
            (added_third, 3, "B"),
            (&self.added_card, 3, "B"),
        ] {
            let item = facts.get(id.as_str())?;
            if item["itemid"] != id.as_str()
                || number(&item["value_type"]) != Some(value_type)
                || item["units"] != units
                || number(&item["flags"]) != Some(0)
                || number(&item["status"]) != Some(0)
            {
                return None;
            }
        }
        let key = facts.get(added_first.as_str())?.get("key_")?.as_str()?;
        let last_key = facts.get(added_third.as_str())?.get("key_")?.as_str()?;
        if key.is_empty()
            || last_key.is_empty()
            || facts.get(added_second.as_str())?["key_"] != key
            || last_key == key
        {
            return None;
        }
        Some([
            &self.original_card,
            mapping.get(&self.original_card)?.as_str(),
        ])
    }
}

fn widget<'a>(widgets: &'a [Value], kind: &str, mode: u32) -> Option<&'a Value> {
    let mut matched = widgets
        .iter()
        .filter(|widget| widget["type"] == kind && number(&widget["view_mode"]) == Some(mode));
    let first = matched.next()?;
    matched.next().is_none().then_some(first)
}

fn rows(graph: &Value) -> Option<[String; 2]> {
    let fields = graph["fields"].as_array()?;
    if fields
        .iter()
        .filter(|field| {
            field["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("ds.0.itemids."))
        })
        .count()
        != 2
    {
        return None;
    }
    Some([
        field(graph, "ds.0.itemids.0", 4)?.into(),
        field(graph, "ds.0.itemids.1", 4)?.into(),
    ])
}

fn field<'a>(widget: &'a Value, name: &str, kind: u32) -> Option<&'a str> {
    let field = widget["fields"]
        .as_array()?
        .iter()
        .find(|field| field["name"] == name)?;
    if number(&field["type"]) != Some(kind) {
        return None;
    }
    field["value"].as_str()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document() -> Value {
        let graph = |mode: u32, items: &[&str]| {
            let mut fields = vec![json!({"name":"ds.0.dataset_type","type":0,"value":"0"})];
            for (index, item) in items.iter().enumerate() {
                fields.extend([
                    json!({"name":format!("ds.0.itemids.{index}"),"type":4,"value":item}),
                    json!({"name":format!("ds.0.color.{index}"),"type":1,"value":"A8C71D"}),
                ]);
            }
            json!({"type":"svggraph","view_mode":mode,"fields":fields})
        };
        json!({"pages":[{"widgets":[
            graph(1, &["102", "103"]),
            {"type":"item","view_mode":0,"fields":[{"name":"itemid.0","type":4,"value":"107"}]},
            graph(0, &["104", "105", "106"]),
            {"type":"item","view_mode":1,"fields":[
                {"name":"description","type":1,"value":"DB throughput"},
                {"name":"itemid.0","type":4,"value":"101"}
            ]}
        ]}]})
    }

    fn mapping() -> Mapping {
        [
            ("101", "201"),
            ("102", "202"),
            ("104", "204"),
            ("107", "207"),
        ]
        .map(|(old, new)| (old.into(), new.into()))
        .into_iter()
        .collect()
    }

    fn facts() -> BTreeMap<&'static str, Value> {
        [
            ("101", "30", "db throughput", "B", 3),
            ("102", "30", "db.utilization", "%", 0),
            ("103", "31", "db volume", "B", 3),
            ("104", "30", "cpu.utilization", "%", 0),
            ("105", "32", "cpu.utilization", "%", 0),
            ("106", "33", "db volume", "B", 3),
            ("107", "30", "replica traffic", "B", 3),
        ]
        .map(|(id, host, key, units, kind)| {
            (
                id,
                json!({
                    "itemid":id, "hostid":host, "key_":key, "units":units,
                    "value_type":kind, "flags":"0", "status":"0"
                }),
            )
        })
        .into_iter()
        .collect()
    }

    fn resolve<'a>(
        scope: &'a Composition,
        mapping: &'a Mapping,
        facts: &BTreeMap<&str, Value>,
    ) -> Option<[&'a str; 2]> {
        let facts = facts.iter().map(|(id, item)| (*id, item)).collect();
        scope.replacement_card_pair(mapping, &facts, "30", "40")
    }

    #[test]
    fn derives_roles_from_widget_shape_and_rendered_order() {
        let raw = document();
        let composition = Composition::of(&raw).unwrap_or_else(|| panic!("composition"));
        let mapping = mapping();
        let facts = facts();
        assert_eq!(
            resolve(&composition, &mapping, &facts),
            Some(["101", "201"])
        );

        let mut changed = raw.clone();
        let widgets = changed["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"));
        widgets[0]["x"] = json!(42);
        widgets[0]["fields"][2]["value"] = json!("01C583");
        widgets[3]["fields"][0]["value"] = json!("Архив по строкам");
        widgets.reverse();
        assert_eq!(Composition::of(&changed).as_ref(), Some(&composition));

        for offset in [0, 2] {
            let mut swapped_rows = raw.clone();
            let fields = swapped_rows["pages"][0]["widgets"][offset]["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("Graph fields"));
            let first_id = fields[1]["value"].clone();
            fields[1]["value"] = fields[3]["value"].clone();
            fields[3]["value"] = first_id;
            let wrong = Composition::of(&swapped_rows).unwrap_or_else(|| panic!("indexed rows"));
            assert!(resolve(&wrong, &mapping, &facts).is_none());
        }
    }

    #[test]
    fn refuses_unsupported_datasets_repeated_roles_and_unproven_macros() {
        let raw = document();
        let mut extra_dataset = raw.clone();
        extra_dataset["pages"][0]["widgets"][2]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("added Graph fields"))
            .extend([
                json!({"name":"ds.1.dataset_type","type":0,"value":"0"}),
                json!({"name":"ds.1.itemids.0","type":4,"value":"108"}),
                json!({"name":"ds.1.color.0","type":1,"value":"7634AA"}),
            ]);
        assert!(Composition::of(&extra_dataset).is_none());

        let mut extra_original_row = raw.clone();
        extra_original_row["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("original Graph fields"))
            .push(json!({"name":"ds.0.itemids.2","type":4,"value":"108"}));
        assert!(Composition::of(&extra_original_row).is_none());

        let mut duplicate_role = raw.clone();
        duplicate_role["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"))
            .push(raw["pages"][0]["widgets"][1].clone());
        assert!(Composition::of(&duplicate_role).is_none());

        let mut repeated_item = raw.clone();
        repeated_item["pages"][0]["widgets"][1]["fields"][0]["value"] = json!("101");
        assert!(Composition::of(&repeated_item).is_none());

        let mut macro_description = raw;
        macro_description["pages"][0]["widgets"][3]["fields"][0]["value"] = json!("{$EXAMPLE}");
        assert!(Composition::of(&macro_description).is_none());
    }

    #[test]
    fn refuses_missing_or_extra_replacements_and_inconsistent_inventory() {
        let composition = Composition::of(&document()).unwrap_or_else(|| panic!("composition"));
        let mapping = mapping();
        let facts = facts();

        for old in mapping.keys() {
            let mut missing = mapping.clone();
            missing.remove(old);
            assert!(resolve(&composition, &missing, &facts).is_none(), "{old}");
        }
        for retained in ["103", "105", "106"] {
            let mut extra = mapping.clone();
            extra.insert(retained.into(), "299".into());
            assert!(
                resolve(&composition, &extra, &facts).is_none(),
                "{retained}"
            );
            extra.remove("104");
            assert!(
                resolve(&composition, &extra, &facts).is_none(),
                "{retained}"
            );
        }
        for id in facts.keys() {
            let mut incomplete = facts.clone();
            incomplete.remove(id);
            assert!(
                resolve(&composition, &mapping, &incomplete).is_none(),
                "{id}"
            );
        }
        for (id, field, value) in [
            ("101", "hostid", json!("31")),
            ("103", "hostid", json!("30")),
            ("103", "hostid", json!("40")),
            ("103", "hostid", json!("32")),
            ("102", "units", json!("B")),
            ("104", "value_type", json!(3)),
            ("105", "key_", json!("other.utilization")),
            ("106", "key_", json!("cpu.utilization")),
            ("107", "flags", json!(4)),
            ("107", "status", json!(1)),
        ] {
            let mut changed = facts.clone();
            changed.get_mut(id).unwrap_or_else(|| panic!("item {id}"))[field] = value;
            assert!(
                resolve(&composition, &mapping, &changed).is_none(),
                "{id} {field}"
            );
        }
    }
}
