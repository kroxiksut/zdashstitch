// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use zdashstitch_core::formats::DashboardRotation;

use super::{
    allowed_keys, allowed_readback_dashboard_keys, content_fingerprint_with_domain,
    dashboard_rotation, direct_item_value_id, field_value, ordinary_explicit_item_ids,
    split_graph_documents, unique_composition_ids, widget_fields,
};
use crate::create::portable_update::reference_page::valid_reference;

pub(in crate::create) const CONTRACT: &str = "create_portable_ordinary_linked_graph_8_0_0";
pub(in crate::create) const REFERENCE: &str = "reference";
pub(in crate::create) const TIME_PERIOD: &str = "time_period._reference";
pub(in crate::create) const ITEM_SOURCE: &str = "ds.0.itemids.0._reference";
pub(in crate::create) const ITEM_CHANNEL: &str = "._itemid";
pub(in crate::create) const PERIOD_CHANNEL: &str = "._timeperiod";

pub(in crate::create) fn is_reference_field(field: &Value) -> bool {
    field["name"]
        .as_str()
        .is_some_and(|name| name == REFERENCE || name.ends_with("._reference"))
}

#[derive(Default)]
pub(in crate::create) struct LinkCounts {
    pub definitions: usize,
    pub edges: usize,
}

pub(in crate::create) fn validate_links(document: &Value) -> Option<LinkCounts> {
    // Zabbix generates codes across the dashboard and offers suppliers from
    // the consumer's page. JSON-RPC stores fields without these checks.
    let mut codes = BTreeSet::new();
    let mut counts = LinkCounts::default();
    for page in document["pages"].as_array()? {
        let widgets = page["widgets"].as_array()?;
        let mut providers = BTreeMap::new();
        let mut edges = Vec::new();
        for (index, widget) in widgets.iter().enumerate() {
            let fields = widget["fields"].as_array()?;
            let mut names = BTreeSet::new();
            for field in fields.iter().filter(|field| is_reference_field(field)) {
                let name = field["name"].as_str()?;
                let value = field["value"].as_str()?;
                if widget["type"] != "svggraph"
                    || super::uint(&widget["view_mode"]) != Some(0)
                    || !names.insert(name)
                    || !allowed_keys(field, &["name", "type", "value"], &[])
                    || super::uint(&field["type"]) != Some(1)
                {
                    return None;
                }
                match name {
                    REFERENCE if valid_reference(value) && codes.insert(value) => {
                        providers.insert(value, index);
                    }
                    TIME_PERIOD => {
                        let code = value.strip_suffix(PERIOD_CHANNEL)?;
                        edges.push((index, code));
                    }
                    ITEM_SOURCE => edges.push((index, linked_item_dataset(fields)?)),
                    _ => return None,
                }
            }
        }

        let mut successors = vec![Vec::new(); widgets.len()];
        let mut incoming = vec![0; widgets.len()];
        for &(consumer, code) in &edges {
            let &provider = providers.get(code)?;
            successors[provider].push(consumer);
            incoming[consumer] += 1;
        }
        let mut ready: Vec<_> = (0..widgets.len()).filter(|&i| incoming[i] == 0).collect();
        let mut checked = 0;
        while let Some(provider) = ready.pop() {
            checked += 1;
            for &consumer in &successors[provider] {
                incoming[consumer] -= 1;
                if incoming[consumer] == 0 {
                    ready.push(consumer);
                }
            }
        }
        if checked != widgets.len() {
            return None;
        }
        for &provider in providers.values() {
            if !successors[provider].is_empty() {
                let fields = widgets[provider]["fields"].as_array()?;
                let rows: Vec<_> = fields
                    .iter()
                    .filter(|field| !is_reference_field(field))
                    .cloned()
                    .collect();
                ordinary_explicit_item_ids(&rows)?;
            }
        }
        counts.definitions += providers.len();
        counts.edges += edges.len();
    }
    Some(counts)
}

pub(in crate::create) fn linked_item_dataset(fields: &[Value]) -> Option<&str> {
    let rows = fields
        .iter()
        .filter(|field| !matches!(field["name"].as_str(), Some(REFERENCE | TIME_PERIOD)));
    if fields
        .iter()
        .any(|field| !allowed_keys(field, &["name", "type", "value"], &[]))
        || rows.count() != 3
        || super::uint(field_value(fields, "ds.0.dataset_type", 0)?) != Some(0)
    {
        return None;
    }
    let color = field_value(fields, "ds.0.color.0", 1)?.as_str()?;
    if color.len() != 6 || !color.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    field_value(fields, ITEM_SOURCE, 1)?
        .as_str()?
        .strip_suffix(ITEM_CHANNEL)
        .filter(|code| valid_reference(code))
}

fn ordinary_graph_items(fields: &[Value]) -> Option<Vec<String>> {
    let items = ordinary_explicit_item_ids(fields)?;
    // The verified linked composition uses one explicit dataset per Graph.
    (items.len() * 2 + 1 == fields.len()).then_some(items)
}

pub(super) fn item_ids(document: &Value, widgets: &[Value], readback: bool) -> Option<Vec<String>> {
    if dashboard_rotation(document)? != DashboardRotation::LEGACY_DEFAULT
        || readback
            && (!allowed_readback_dashboard_keys(document)
                || unique_composition_ids(document).is_none())
    {
        return None;
    }
    let links = validate_links(document)?;
    if links.edges == 0 {
        return None;
    }
    let mut ids = BTreeSet::new();
    let mut isolated = widgets.iter();
    for page in document["pages"].as_array()? {
        for _ in page["widgets"].as_array()? {
            let widget = isolated.next()?;
            if widget["pages"][0]["widgets"][0]["type"] == "item" {
                ids.insert(direct_item_value_id(widget, readback)?);
                continue;
            }
            let fields = widget_fields(widget, readback, "svggraph")?;
            if fields.iter().any(|field| field["name"] == ITEM_SOURCE) {
                if fields.len() != 4 || field_value(fields, TIME_PERIOD, 1).is_none() {
                    return None;
                }
            } else if fields.iter().any(|field| field["name"] == REFERENCE) {
                let rows: Vec<_> = fields
                    .iter()
                    .filter(|field| field["name"] != REFERENCE)
                    .cloned()
                    .collect();
                ids.extend(ordinary_graph_items(&rows)?);
            } else {
                ids.extend(ordinary_graph_items(fields)?);
            }
        }
    }
    Some(ids.into_iter().collect())
}

pub(super) fn fingerprint(document: &Value) -> Option<String> {
    content_fingerprint_with_domain(document, b"zdashstitch-create-ordinary-linked-graph-v1\0")
}

pub(in crate::create) fn readback_fingerprint(document: &Value) -> Option<String> {
    item_ids(document, &split_graph_documents(document)?, true)?;
    fingerprint(document)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn create_sources(document: &Value) -> Option<Vec<String>> {
        item_ids(document, &split_graph_documents(document)?, false)
    }

    fn field(name: &str, kind: &str, value: &str) -> Value {
        json!({"name":name,"type":kind,"value":value})
    }

    fn widget(x: u32, fields: Vec<Value>) -> Value {
        json!({"type":"svggraph","name":"Graph","view_mode":"0","x":x.to_string(),"y":"0",
            "width":"10","height":"4","fields":fields})
    }

    fn document() -> Value {
        let provider = |x, code, id| {
            widget(
                x,
                vec![
                    field(REFERENCE, "1", code),
                    field("ds.0.dataset_type", "0", "0"),
                    field("ds.0.itemids.0", "4", id),
                    field("ds.0.color.0", "1", "123ABC"),
                ],
            )
        };
        json!({"name":"Graph","display_period":"30","auto_start":"1",
        "pages":[{"name":"Sources","display_period":"0","widgets":[
            provider(0, "PRIOD", "40"),
            widget(10, vec![
                field(ITEM_SOURCE, "1", "PRIOD._itemid"),
                field(TIME_PERIOD, "1", "PRIOD._timeperiod"),
                field("ds.0.dataset_type", "0", "0"), field("ds.0.color.0", "1", "ABCDEF"),
            ]),
            provider(20, "ITEMS", "41"),
        ]}]})
    }

    #[test]
    fn linked_create_requires_complete_acyclic_links_with_exact_channels() {
        let baseline = document();
        assert_eq!(
            create_sources(&baseline),
            Some(vec!["40".into(), "41".into()])
        );
        let mut rebind = baseline.clone();
        rebind["pages"][0]["widgets"][1]["fields"][0]["value"] = json!("ITEMS._itemid");
        assert_eq!(create_sources(&rebind), create_sources(&baseline));
        assert_ne!(fingerprint(&rebind), fingerprint(&baseline));
        for value in [
            "GHOST._itemid",
            "PRIOD._timeperiod",
            "PRIOD._itemid._itemid",
        ] {
            rebind["pages"][0]["widgets"][1]["fields"][0]["value"] = json!(value);
            assert!(create_sources(&rebind).is_none());
        }
        let mut missing = baseline.clone();
        missing["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"))
            .remove(0);
        assert!(create_sources(&missing).is_none());
        let mut cycle = baseline.clone();
        cycle["pages"][0]["widgets"][1]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("consumer fields"))
            .push(field(REFERENCE, "1", "CYCLE"));
        cycle["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("provider fields"))
            .push(field(TIME_PERIOD, "1", "CYCLE._timeperiod"));
        assert!(create_sources(&cycle).is_none());
        let mut duplicate = baseline;
        duplicate["pages"][0]["widgets"][2]["fields"][0]["value"] = json!("PRIOD");
        assert!(create_sources(&duplicate).is_none());
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn linked_create_resolves_each_page_locally_and_reserves_codes_dashboard_wide() {
        let mut baseline = document();
        let mut other = baseline["pages"][0].clone();
        other["name"] = json!("Independent");
        other["widgets"][0]["fields"][0]["value"] = json!("THIRD");
        other["widgets"][1]["fields"][0]["value"] = json!("THIRD._itemid");
        other["widgets"][1]["fields"][1]["value"] = json!("THIRD._timeperiod");
        other["widgets"][2]["fields"][0]["value"] = json!("FOURT");
        baseline["pages"].as_array_mut().expect("pages").push(other);
        assert!(create_sources(&baseline).is_some());

        let mut duplicate = baseline.clone();
        // Even an unused definition must have a unique code.
        duplicate["pages"][1]["widgets"][2]["fields"][0]["value"] = json!("ITEMS");
        assert!(create_sources(&duplicate).is_none());

        let mut cross_page = baseline.clone();
        cross_page["pages"][1]["widgets"][1]["fields"][0]["value"] = json!("PRIOD._itemid");
        assert!(create_sources(&cross_page).is_none());

        baseline["pages"][1]["widgets"][0]["type"] = json!("item");
        assert!(validate_links(&baseline).is_none());
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn linked_create_checks_extended_rows_and_untouched_pages() {
        let mut baseline = document();
        let first = &mut baseline["pages"][0]["widgets"][0];
        let rows = first["fields"].as_array_mut().expect("fields");
        for row in 1..9 {
            rows.push(field(
                &format!("ds.0.itemids.{row}"),
                "4",
                &(50 + row).to_string(),
            ));
            rows.push(field(&format!("ds.0.color.{row}"), "1", "123ABC"));
        }
        let provider = baseline["pages"][0]["widgets"][2].clone();
        let mut card = widget(0, vec![field("itemid.0", "4", "90")]);
        card["type"] = json!("item");
        baseline["pages"]
            .as_array_mut()
            .expect("pages")
            .push(json!({"name":"Other", "display_period":"0", "widgets":[card]}));
        let ids = create_sources(&baseline).expect("all sources");
        assert_eq!(ids.len(), 11);
        assert!(ids.contains(&"90".to_owned()));

        let mut other_page_provider = baseline.clone();
        other_page_provider["pages"][0]["widgets"]
            .as_array_mut()
            .expect("widgets")
            .pop();
        other_page_provider["pages"][1]["widgets"]
            .as_array_mut()
            .expect("widgets")
            .push(provider);
        other_page_provider["pages"][0]["widgets"][1]["fields"][0]["value"] =
            json!("ITEMS._itemid");
        assert!(create_sources(&other_page_provider).is_none());

        for (path, value) in [
            ("/pages/1/widgets/0/type", json!("unknown")),
            (
                "/pages/1/widgets/0/fields/0/name",
                json!("itemid.0._reference"),
            ),
            ("/pages/0/widgets/0/fields/4/name", json!("ds.1.itemids.1")),
            ("/pages/0/widgets/0/fields/4/value", json!("40")),
        ] {
            let mut malformed = baseline.clone();
            *malformed.pointer_mut(path).expect("field") = value;
            assert!(create_sources(&malformed).is_none(), "{path}");
        }
    }
}
