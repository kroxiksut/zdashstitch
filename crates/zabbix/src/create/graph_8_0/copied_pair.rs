// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;

use serde_json::Value;
use zdashstitch_core::formats::DashboardRotation;

use super::{
    allowed_readback_dashboard_keys, dashboard_rotation, direct_item_value_id,
    explicit_graph_rows_and_appearance, graph_fields, unique_composition_ids, widget_fields,
};
use crate::create::{canonical_content_with_widget_order, fingerprint_canonical_content, text};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Composition {
    Pair,
    PairAndItem,
    PairAndItems,
    PairAndItemsTwoPages,
    PairAndItemsThreePages,
    GraphItemAndClocks,
}

impl Composition {
    pub(super) fn for_widget_count(count: usize) -> Option<Self> {
        match count {
            2 => Some(Self::Pair),
            3 => Some(Self::PairAndItem),
            4..=6 => Some(Self::PairAndItems),
            _ => None,
        }
    }

    pub(super) fn contract(self) -> &'static str {
        match self {
            Self::Pair => "create_copied_graph_pair_8_0_0",
            Self::PairAndItem => "create_copied_graph_pair_and_item_8_0_0",
            Self::PairAndItems => "create_copied_graph_pair_and_items_8_0_0",
            Self::PairAndItemsTwoPages => "create_copied_graph_pair_and_items_two_pages_8_0_0",
            Self::PairAndItemsThreePages => "create_copied_graph_pair_and_items_three_pages_8_0_0",
            Self::GraphItemAndClocks => "create_copied_graph_item_and_clocks_8_0_0",
        }
    }

    pub(super) fn sources(
        self,
        document: &Value,
        isolated_widgets: &[Value],
        readback: bool,
    ) -> Option<Sources> {
        if dashboard_rotation(document)? != DashboardRotation::LEGACY_DEFAULT {
            return None;
        }
        if readback {
            if !allowed_readback_dashboard_keys(document)
                || matches!(
                    self,
                    Self::PairAndItemsTwoPages
                        | Self::PairAndItemsThreePages
                        | Self::GraphItemAndClocks
                ) && document
                    .get("uuid")
                    .is_some_and(|uuid| uuid.as_str() != Some(""))
            {
                return None;
            }
            unique_composition_ids(document)?;
        }
        if self == Self::PairAndItemsThreePages {
            return three_page_sources(document, isolated_widgets, readback);
        }
        if self == Self::GraphItemAndClocks {
            return graph_item_and_clocks_sources(document, isolated_widgets, readback);
        }
        let (main, singleton) = match document["pages"].as_array()?.as_slice() {
            [_] if Self::for_widget_count(isolated_widgets.len())? == self => {
                (isolated_widgets, None)
            }
            [first, second] if self == Self::PairAndItemsTwoPages => {
                let first_count = first["widgets"].as_array()?.len();
                let second_count = second["widgets"].as_array()?.len();
                let (first, second) = isolated_widgets.split_at_checked(first_count)?;
                match (first, second) {
                    ([single], main) if (4..=6).contains(&second_count) => (main, Some(single)),
                    (main, [single]) if (4..=6).contains(&first_count) => (main, Some(single)),
                    _ => return None,
                }
            }
            _ => return None,
        };
        let mut graphs = Vec::new();
        let mut items = Vec::new();
        for widget in main {
            collect_widget(widget, readback, &mut graphs, &mut items)?;
        }
        if graphs.len() != 2 {
            return None;
        }
        if let Some(widget) = singleton {
            collect_widget(widget, readback, &mut graphs, &mut items)?;
        }
        graphs
            .iter()
            .flatten()
            .chain(&items)
            .all(|id| !id.starts_with('0'))
            .then_some(Sources {
                composition: self,
                graphs,
                items,
            })
    }

    pub(super) fn fingerprint(self, document: &Value) -> Option<String> {
        let domain: &[u8] = match self {
            Self::Pair => b"zdashstitch-create-copied-graph-pair-8-0-0\0",
            Self::PairAndItem => b"zdashstitch-create-copied-graph-pair-and-item-8-0-0\0",
            Self::PairAndItems => b"zdashstitch-create-copied-graph-pair-and-items-8-0-0\0",
            Self::PairAndItemsTwoPages => {
                b"zdashstitch-create-copied-graph-pair-and-items-two-pages-8-0-0\0"
            }
            Self::PairAndItemsThreePages => {
                b"zdashstitch-create-copied-graph-pair-and-items-three-pages-8-0-0\0"
            }
            Self::GraphItemAndClocks => b"zdashstitch-create-copied-graph-item-and-clocks-8-0-0\0",
        };
        fingerprint_canonical_content(canonical_content_with_widget_order(document, true)?, domain)
    }
}

fn graph_item_and_clocks_sources(
    document: &Value,
    widgets: &[Value],
    readback: bool,
) -> Option<Sources> {
    let [first, second] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    let (main, clock) = match (
        first["widgets"].as_array()?.len(),
        second["widgets"].as_array()?.len(),
        widgets,
    ) {
        (3, 1, [a, b, c, clock]) | (1, 3, [clock, a, b, c]) => ([a, b, c], clock),
        _ => return None,
    };
    verified_clock(clock, readback)?;
    let mut graphs = Vec::new();
    let mut items = Vec::new();
    let mut clock_count = 0;
    for widget in main {
        if widget["pages"][0]["widgets"][0]["type"] == "clock" {
            verified_clock(widget, readback)?;
            clock_count += 1;
        } else {
            collect_widget(widget, readback, &mut graphs, &mut items)?;
        }
    }
    (clock_count == 1
        && graphs.len() == 1
        && items.len() == 1
        && graphs
            .iter()
            .flatten()
            .chain(&items)
            .all(|id| !id.starts_with('0')))
    .then_some(Sources {
        composition: Composition::GraphItemAndClocks,
        graphs,
        items,
    })
}

fn verified_clock(document: &Value, readback: bool) -> Option<()> {
    match widget_fields(document, readback, "clock")? {
        [] => Some(()),
        [field]
            if field["name"] == "clock_type"
                && text(field.get("type")).as_deref() == Some("0")
                && text(field.get("value")).as_deref() == Some("1") =>
        {
            Some(())
        }
        _ => None,
    }
}

fn three_page_sources(document: &Value, mut widgets: &[Value], readback: bool) -> Option<Sources> {
    let pages = document["pages"].as_array()?;
    if pages.len() != 3 {
        return None;
    }
    let mut graphs = Vec::new();
    let mut items = Vec::new();
    let mut page_types = BTreeSet::new();
    for page in pages {
        let widget_count = page["widgets"].as_array()?.len();
        let expected_graphs = match widget_count {
            1 => 1,
            2 => 0,
            4..=6 => 2,
            _ => return None,
        };
        if !page_types.insert(expected_graphs) {
            return None;
        }
        let (page_widgets, remaining) = widgets.split_at_checked(widget_count)?;
        widgets = remaining;
        let graph_count = graphs.len();
        for widget in page_widgets {
            collect_widget(widget, readback, &mut graphs, &mut items)?;
        }
        if graphs.len() - graph_count != expected_graphs {
            return None;
        }
    }
    (widgets.is_empty()
        && graphs
            .iter()
            .flatten()
            .chain(&items)
            .all(|id| !id.starts_with('0')))
    .then_some(Sources {
        composition: Composition::PairAndItemsThreePages,
        graphs,
        items,
    })
}

fn collect_widget(
    widget: &Value,
    readback: bool,
    graphs: &mut Vec<Vec<String>>,
    items: &mut Vec<String>,
) -> Option<()> {
    match widget["pages"][0]["widgets"][0]["type"].as_str()? {
        "svggraph" => {
            let (rows, _) = explicit_graph_rows_and_appearance(graph_fields(widget, readback)?)?;
            graphs.push(rows);
        }
        "item" => items.push(direct_item_value_id(widget, readback)?),
        _ => return None,
    }
    Some(())
}

#[derive(Eq, PartialEq)]
pub(super) struct Sources {
    pub(super) composition: Composition,
    pub(super) graphs: Vec<Vec<String>>,
    pub(super) items: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document() -> Value {
        let first = json!({
            "type":"svggraph","name":"Edited","x":"32","y":"1","width":"20","height":"4","view_mode":"0",
            "fields":[{"type":"0","name":"ds.0.dataset_type","value":"0"},
                      {"type":"4","name":"ds.0.itemids.0","value":"101"},
                      {"type":"1","name":"ds.0.color.0","value":"A04050"},
                      {"type":"4","name":"ds.0.itemids.1","value":"102"},
                      {"type":"1","name":"ds.0.color.1","value":"4080B0"},
                      {"type":"0","name":"show_hostnames","value":"0"},
                      {"type":"0","name":"legend","value":"0"}]
        });
        let mut second = first.clone();
        second["name"] = json!("Preserved");
        second["x"] = json!("2");
        json!({"name":"Pair","display_period":"30","auto_start":"1",
            "pages":[{"name":"Page","display_period":"0","widgets":[first, second]}]})
    }

    fn sources(document: &Value) -> Option<Sources> {
        Composition::Pair.sources(
            document,
            &super::super::split_graph_documents(document)?,
            false,
        )
    }

    #[test]
    fn copied_clock_composition_rejects_unproven_create_payloads() {
        let composition = Composition::GraphItemAndClocks;
        let checked = |document: &Value| {
            composition.sources(
                document,
                &super::super::split_graph_documents(document)?,
                false,
            )
        };
        let mut document = document();
        let clock = json!({"type":"clock","name":"Time","x":"0","y":"0","width":"8","height":"4",
            "view_mode":"0","fields":[{"type":"0","name":"clock_type","value":"1"}]});
        document["pages"][0]["widgets"][1] = clock.clone();
        document["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"))
            .push(
                json!({"type":"item","name":"Value","x":"16","y":"0","width":"8","height":"4",
                "view_mode":"0","fields":[{"type":"4","name":"itemid.0","value":"102"}]}),
            );
        document["pages"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("pages"))
            .push(json!({
                "name":"Clock page","display_period":"0","widgets":[clock]
            }));
        assert!(checked(&document).is_some());
        assert_ne!(
            composition.fingerprint(&document),
            Composition::Pair.fingerprint(&document)
        );
        for (path, value) in [
            ("/pages/0/widgets/1/fields/0/type", json!(1)),
            ("/pages/0/widgets/1/fields/0/name", json!("unknown")),
            ("/pages/0/widgets/1/fields/0/value", json!("01")),
            ("/pages/0/widgets/1/view_mode", json!(1)),
            ("/pages/0/widgets/1/x", json!(16)),
            (
                "/pages/0/widgets/2/fields/0/name",
                json!("itemid.0._reference"),
            ),
            ("/pages/1/widgets/0/view_mode", json!(1)),
            (
                "/pages/1/widgets/0/fields",
                json!([
                    {"type":"0","name":"clock_type","value":"1"},
                    {"type":"0","name":"clock_type","value":"1"}
                ]),
            ),
            (
                "/pages/1/widgets/0/fields",
                json!([
                    {"type":"0","name":"clock_type","value":"1"},
                    {"type":"0","name":"time_type","value":"2"}
                ]),
            ),
        ] {
            let mut changed = document.clone();
            *changed
                .pointer_mut(path)
                .unwrap_or_else(|| panic!("test path {path}")) = value;
            assert!(checked(&changed).is_none(), "{path}");
        }
    }

    #[test]
    fn copied_pair_and_item_has_its_own_scope_and_checks_the_direct_field() {
        let mut document = document();
        document["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"))
            .insert(
                1,
                json!({
                    "type":"item","name":"Reading","x":"24","y":"1","width":"8","height":"4",
                    "view_mode":"0","fields":[{"type":"4","name":"itemid.0","value":"101"}]
                }),
            );
        let composition = Composition::PairAndItem;
        let checked = |document: &Value| {
            composition.sources(
                document,
                &super::super::split_graph_documents(document)?,
                false,
            )
        };
        assert_eq!(
            checked(&document).map(|sources| sources.items),
            Some(vec!["101".to_owned()])
        );
        assert!(sources(&document).is_none());
        assert_ne!(
            composition.fingerprint(&document),
            Composition::Pair.fingerprint(&document)
        );
        for field in [
            json!({"type":"4","name":"itemid.0","value":"0"}),
            json!({"type":"1","name":"itemid.0._reference","value":"ABCDE._itemid"}),
            json!({"type":"1","name":"itemid.0","value":"101"}),
        ] {
            let mut changed = document.clone();
            changed["pages"][0]["widgets"][1]["fields"] = json!([field]);
            assert!(checked(&changed).is_none());
        }
        let mut extra = document;
        extra["pages"][0]["widgets"][1]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .push(json!({"type":"0","name":"show","value":"2"}));
        assert!(checked(&extra).is_none());
    }

    #[test]
    fn copied_graph_pair_shape_rejects_unknown_duplicate_or_referenced_fields() {
        let document = document();
        assert!(sources(&document).is_some());
        for field in [
            json!({"type":"0","name":"show_hostnames","value":"1"}),
            json!({"type":"0","name":"lefty","value":"1"}),
            json!({"type":"1","name":"ds.0.hosts.0","value":"*"}),
            json!({"type":"1","name":"reference","value":"ABCDE"}),
        ] {
            let mut changed = document.clone();
            changed["pages"][0]["widgets"][1]["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("fixture fields"))
                .push(field);
            assert!(sources(&changed).is_none());
        }
        for (index, value) in [(0, "1"), (1, "0"), (3, "101"), (5, "3"), (6, "1")] {
            let mut changed = document.clone();
            changed["pages"][0]["widgets"][0]["fields"][index]["value"] = json!(value);
            assert!(sources(&changed).is_none());
        }
        let mut overlapping = document;
        overlapping["pages"][0]["widgets"][0]["x"] = json!("10");
        assert!(sources(&overlapping).is_none());
    }

    #[test]
    fn copied_graph_pair_and_items_bounds_and_fields_are_checked_for_each_card() {
        let composition = Composition::PairAndItems;
        let checked = |document: &Value| {
            composition.sources(
                document,
                &super::super::split_graph_documents(document)?,
                false,
            )
        };
        let mut document = document();
        assert!(checked(&document).is_none());
        for count in 1..=5 {
            document["pages"][0]["widgets"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("widgets"))
                .push(json!({
                    "type":"item","name":format!("Card {count}"),"x":"55","y":(count * 4).to_string(),
                    "width":"10","height":"4","view_mode":"0",
                    "fields":[{"type":"4","name":"itemid.0","value":"101"}]
                }));
            assert_eq!(
                checked(&document).map(|sources| sources.items),
                (2..=4)
                    .contains(&count)
                    .then(|| vec!["101".to_owned(); count])
            );
            if (2..=4).contains(&count) {
                for position in 2..2 + count {
                    for field in [
                        json!({"type":"1","name":"itemid.0._reference","value":"ABCDE._itemid"}),
                        json!({"type":"4","name":"itemid.0","value":"0"}),
                        json!({"type":"1","name":"itemid.0","value":"101"}),
                    ] {
                        let mut changed = document.clone();
                        changed["pages"][0]["widgets"][position]["fields"] = json!([field]);
                        assert!(checked(&changed).is_none());
                    }
                    let mut extra = document.clone();
                    extra["pages"][0]["widgets"][position]["fields"]
                        .as_array_mut()
                        .unwrap_or_else(|| panic!("fields"))
                        .push(json!({"type":"0","name":"show","value":"2"}));
                    assert!(checked(&extra).is_none());
                }
                assert_ne!(
                    composition.fingerprint(&document),
                    Composition::PairAndItem.fingerprint(&document)
                );
                assert_ne!(
                    composition.fingerprint(&document),
                    Composition::Pair.fingerprint(&document)
                );
            }
        }
    }

    fn three_page_document() -> Value {
        let mut document = document();
        let graph = document["pages"][0]["widgets"][0].clone();
        let card = json!({
            "type":"item","name":"Reading","x":"55","y":"1","width":"10","height":"4",
            "view_mode":"0","fields":[{"type":"4","name":"itemid.0","value":"101"}]
        });
        let mut second_card = card.clone();
        second_card["y"] = json!("5");
        document["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("main widgets"))
            .extend([card.clone(), second_card.clone()]);
        document["pages"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("pages"))
            .extend([
                json!({"name":"Details","display_period":"0","widgets":[graph]}),
                json!({"name":"Readings","display_period":"0","widgets":[card, second_card]}),
            ]);
        document
    }

    #[test]
    fn three_pages_require_a_mixed_page_a_graph_page_and_a_direct_two_card_page() {
        let composition = Composition::PairAndItemsThreePages;
        let checked = |document: &Value| {
            composition.sources(
                document,
                &super::super::split_graph_documents(document)?,
                false,
            )
        };
        let document = three_page_document();
        let sources = checked(&document).unwrap_or_else(|| panic!("three page shape"));
        assert_eq!(sources.graphs.len(), 3);
        assert_eq!(sources.items, vec!["101".to_owned(); 4]);

        for (path, value) in [
            ("/pages/1/widgets/0/type", json!("unknown")),
            ("/pages/1/widgets/0/fields/0/value", json!("1")),
            (
                "/pages/2/widgets/0/fields/0/name",
                json!("itemid.0._reference"),
            ),
            ("/pages/2/widgets/0/fields/0/type", json!("1")),
            ("/pages/2/widgets/1/view_mode", json!("1")),
            ("/pages/2/widgets/1/y", json!("1")),
        ] {
            let mut invalid = document.clone();
            *invalid
                .pointer_mut(path)
                .unwrap_or_else(|| panic!("shape path {path}")) = value;
            assert!(checked(&invalid).is_none());
        }
        let mut extra = document.clone();
        extra["pages"][2]["widgets"] = document["pages"][0]["widgets"].clone();
        assert!(checked(&extra).is_none());
        for field in [
            json!({"type":"1","name":"ds.0.hosts.0","value":"*"}),
            json!({"type":"1","name":"reference","value":"ABCDE"}),
        ] {
            let mut invalid = document.clone();
            invalid["pages"][1]["widgets"][0]["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("graph fields"))
                .push(field);
            assert!(checked(&invalid).is_none());
        }
        let mut reversed = document.clone();
        reversed["pages"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("pages"))
            .reverse();
        assert!(checked(&reversed).is_some());
        assert_ne!(
            composition.fingerprint(&document),
            composition.fingerprint(&reversed)
        );
    }

    #[test]
    fn three_page_observation_accepts_only_field_serialization_permutations() {
        use crate::create::{
            CreateExpectation, created_dashboard_observation_fingerprint,
            matches_created_dashboard_observation, same_copied_three_page_created_dashboard_state,
        };
        use crate::snapshot::VersionedDashboardSnapshot;

        let mut document = three_page_document();
        let content_fingerprint = Composition::PairAndItemsThreePages
            .fingerprint(&document)
            .unwrap_or_else(|| panic!("content fingerprint"));
        let version: crate::ZabbixVersion = "8.0.0".parse().unwrap_or_else(|_| panic!("version"));
        let expectation = CreateExpectation {
            content_fingerprint,
            connection_id: "synthetic".into(),
            owner_userid: "7".into(),
            name: "Pair".into(),
            server_version: version.clone(),
        };
        document["dashboardid"] = json!("570");
        document["userid"] = json!("7");
        document["private"] = json!("1");
        document["users"] = json!([]);
        document["userGroups"] = json!([]);
        for (page_index, page) in document["pages"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("pages"))
            .iter_mut()
            .enumerate()
        {
            page["dashboard_pageid"] = json!((600 + page_index).to_string());
            for (widget_index, widget) in page["widgets"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("widgets"))
                .iter_mut()
                .enumerate()
            {
                widget["widgetid"] = json!((800 + page_index * 10 + widget_index).to_string());
            }
        }
        let snapshot = |raw| {
            VersionedDashboardSnapshot::from_adapter_raw("synthetic".into(), version.clone(), raw)
                .unwrap_or_else(|error| panic!("snapshot: {error}"))
        };
        let baseline = snapshot(document.clone());
        let fingerprint = created_dashboard_observation_fingerprint(&baseline, &expectation);
        assert_ne!(fingerprint, baseline.fingerprint());
        let mut permuted = document.clone();
        permuted["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .reverse();
        let observed = snapshot(permuted.clone());
        assert_ne!(baseline.fingerprint(), observed.fingerprint());
        assert!(same_copied_three_page_created_dashboard_state(
            &baseline, &observed
        ));
        assert!(matches_created_dashboard_observation(
            &observed,
            &expectation,
            &fingerprint
        ));
        assert!(matches_created_dashboard_observation(
            &baseline,
            &expectation,
            baseline.fingerprint()
        ));
        assert!(!matches_created_dashboard_observation(
            &observed,
            &expectation,
            baseline.fingerprint()
        ));

        let rejects = |changed| {
            let changed = snapshot(changed);
            assert!(!same_copied_three_page_created_dashboard_state(
                &baseline, &changed
            ));
            assert!(!matches_created_dashboard_observation(
                &changed,
                &expectation,
                &fingerprint
            ));
        };
        for (path, value) in [
            ("/pages/1/widgets/0/fields/2/value", json!("F0F0F0")),
            ("/pages/0/widgets/0/widgetid", json!("8010")),
            ("/pages/2/widgets/0/fields/0/type", json!("1")),
            ("/userid", json!("8")),
        ] {
            let mut changed = document.clone();
            *changed
                .pointer_mut(path)
                .unwrap_or_else(|| panic!("shape path {path}")) = value;
            rejects(changed);
        }
        for path in ["/pages", "/pages/0/widgets"] {
            let mut changed = document.clone();
            changed
                .pointer_mut(path)
                .and_then(Value::as_array_mut)
                .unwrap_or_else(|| panic!("ordered array {path}"))
                .swap(0, 1);
            rejects(changed);
        }
        let fields = "/pages/0/widgets/0/fields";
        let mut changed = document.clone();
        let rows = changed
            .pointer_mut(fields)
            .and_then(Value::as_array_mut)
            .unwrap_or_else(|| panic!("fields"));
        let first = rows[1]["value"].take();
        rows[1]["value"] = rows[3]["value"].take();
        rows[3]["value"] = first;
        rejects(changed);
        let mut changed = document.clone();
        let rows = changed
            .pointer_mut(fields)
            .and_then(Value::as_array_mut)
            .unwrap_or_else(|| panic!("fields"));
        rows.push(rows[1].clone());
        rejects(changed);
        for raw in [&mut document, &mut permuted] {
            raw["pages"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("pages"))
                .pop();
        }
        assert!(!same_copied_three_page_created_dashboard_state(
            &snapshot(document),
            &snapshot(permuted)
        ));
    }

    #[test]
    fn two_pages_require_main_pair_and_two_to_four_cards_plus_one_direct_widget() {
        let composition = Composition::PairAndItemsTwoPages;
        let checked = |document: &Value| {
            composition.sources(
                document,
                &super::super::split_graph_documents(document)?,
                false,
            )
        };
        let mut document = document();
        let card = json!({
            "type":"item","name":"Reading","x":"54","y":"1","width":"12","height":"4",
            "view_mode":"0","fields":[{"type":"4","name":"itemid.0","value":"101"}]
        });
        let graph = document["pages"][0]["widgets"][0].clone();
        document["pages"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("pages"))
            .push(json!({"name":"Details","display_period":"0","widgets":[card]}));
        for count in 0..=5 {
            assert_eq!(checked(&document).is_some(), (2..=4).contains(&count));
            let mut singleton_graph = document.clone();
            singleton_graph["pages"][1]["widgets"][0] = graph.clone();
            assert_eq!(
                checked(&singleton_graph).map(|sources| sources.graphs.len()),
                (2..=4).contains(&count).then_some(3)
            );
            if count == 3 {
                let mut reversed = singleton_graph.clone();
                reversed["pages"]
                    .as_array_mut()
                    .unwrap_or_else(|| panic!("pages"))
                    .reverse();
                assert!(checked(&reversed).is_some());
                assert_ne!(
                    composition.fingerprint(&reversed),
                    composition.fingerprint(&singleton_graph)
                );
                assert_ne!(
                    composition.fingerprint(&document),
                    Composition::PairAndItems.fingerprint(&document)
                );
                for (path, value) in [
                    ("/display_period", json!("60")),
                    ("/pages/1/display_period", json!("60")),
                    ("/pages/1/widgets/0/view_mode", json!("1")),
                    ("/pages/1/widgets/0/type", json!("unknown")),
                    (
                        "/pages/1/widgets/0/fields/0/name",
                        json!("itemid.0._reference"),
                    ),
                    ("/pages/1/widgets/0/fields/0/type", json!("1")),
                ] {
                    let mut modified = document.clone();
                    *modified
                        .pointer_mut(path)
                        .unwrap_or_else(|| panic!("field {path}")) = value;
                    assert!(checked(&modified).is_none());
                }
                let mut modified = singleton_graph.clone();
                modified["pages"][1]["widgets"][0]["fields"][0]["value"] = json!("1");
                assert!(checked(&modified).is_none());
                modified["pages"][1]["widgets"] = json!([card, graph]);
                assert!(checked(&modified).is_none());

                let mut observed = document.clone();
                observed["dashboardid"] = json!("90000");
                observed["userid"] = json!("6");
                observed["private"] = json!("1");
                observed["users"] = json!([]);
                observed["userGroups"] = json!([]);
                observed["uuid"] = json!("");
                for (p, page) in observed["pages"]
                    .as_array_mut()
                    .unwrap_or_else(|| panic!("pages"))
                    .iter_mut()
                    .enumerate()
                {
                    page["dashboard_pageid"] = json!((90_010 + p).to_string());
                    for (w, widget) in page["widgets"]
                        .as_array_mut()
                        .unwrap_or_else(|| panic!("widgets"))
                        .iter_mut()
                        .enumerate()
                    {
                        widget["widgetid"] = json!((90_100 + p * 10 + w).to_string());
                    }
                }
                let readback = |document: &Value| {
                    composition.sources(
                        document,
                        &super::super::split_graph_documents(document)?,
                        true,
                    )
                };
                assert!(readback(&observed).is_some());
                observed["uuid"] = json!("unexpected-template-identity");
                assert!(readback(&observed).is_none());
            }
            let mut next = card.clone();
            next["y"] = json!((5 + count * 4).to_string());
            document["pages"][0]["widgets"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("main widgets"))
                .push(next);
        }
    }
}
