// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;

use serde_json::Value;
use zdashstitch_core::formats::DashboardRotation;

use super::{
    Inputs, allowed_readback_dashboard_keys, dashboard_rotation, direct_item_value_id,
    graph_fields, graph_item_ids, item_host, item_row, repeated_item, same_item_definition,
    split_graph_documents, two_row_graph_ids, unique_composition_ids,
};
use crate::create::content_fingerprint_with_domain;
use crate::create::portable_update::{GRID_HEIGHT, GRID_WIDTH, rect, rectangles_overlap};

pub(super) const CONTRACT: &str = "create_portable_graph_and_repeated_items_8_0_0";

#[derive(Eq, PartialEq)]
pub(super) struct Sources {
    graph: Vec<String>,
    cards: Vec<String>,
}

impl Sources {
    pub(super) fn from_document(
        document: &Value,
        widgets: &[Value],
        readback: bool,
    ) -> Option<Self> {
        Self::with_graph_rows(document, widgets, readback, false)
    }

    pub(super) fn growth(document: &Value, readback: bool) -> Option<Self> {
        let widgets = split_graph_documents(document)?;
        let sources = Self::with_graph_rows(document, &widgets, readback, true)?;
        (sources.graph == sources.cards).then_some(sources)
    }

    fn with_graph_rows(
        document: &Value,
        widgets: &[Value],
        readback: bool,
        grows: bool,
    ) -> Option<Self> {
        let [_] = document["pages"].as_array()?.as_slice() else {
            return None;
        };
        if !(3..=17).contains(&widgets.len())
            || dashboard_rotation(document)? != DashboardRotation::LEGACY_DEFAULT
            || !document["name"].is_string()
        {
            return None;
        }
        if readback {
            if !allowed_readback_dashboard_keys(document) {
                return None;
            }
            unique_composition_ids(document)?;
        }

        let graph_index = widgets
            .iter()
            .position(|single| widget(single)["type"] == "svggraph")?;
        if !readback && graph_index != 0 {
            return None;
        }
        let graph = &widgets[graph_index];
        let graph_rect = rect(widget(graph))?;
        let graph = if grows {
            let fields = graph_fields(graph, readback)?;
            if !matches!(fields.len(), 7 | 9)
                || fields.iter().any(|field| !in_growth_dataset(field))
            {
                return None;
            }
            graph_item_ids(fields)?
        } else {
            two_row_graph_ids(graph, readback)?.into()
        };
        if !graph.iter().all(|id| repeated_item::valid_id(id)) {
            return None;
        }

        let mut cards = widgets
            .iter()
            .enumerate()
            .filter_map(|(index, single)| (index != graph_index).then_some(single))
            .map(|single| {
                let id = direct_item_value_id(single, readback)
                    .filter(|id| repeated_item::valid_id(id))?;
                let card = widget(single);
                Some((rect(card)?, card["name"].as_str()?, id))
            })
            .collect::<Option<Vec<_>>>()?;
        if readback {
            cards.sort_unstable_by_key(|([left, top, _, _], _, _)| (*top, *left));
        }
        let ([left, top, right, bottom], title, _) = cards.first()?;
        let (width, height) = (right - left, bottom - top);
        let mut occupied = vec![graph_rect];
        let mut card_ids = BTreeSet::new();
        for (rectangle, name, id) in &cards {
            if name != title
                || first_free_rectangle(&occupied, width, height)? != *rectangle
                || !card_ids.insert(id.as_str())
            {
                return None;
            }
            occupied.push(*rectangle);
        }
        let cards: Vec<_> = cards.into_iter().map(|(_, _, id)| id).collect();
        // Ordered sharing and fully disjoint item IDs each have their own
        // source proof. Partial or reordered sharing has neither.
        if !cards.starts_with(&graph) && graph.iter().any(|id| cards.contains(id)) {
            return None;
        }
        Some(Self { graph, cards })
    }

    pub(super) fn inventory_itemids(&self) -> Vec<String> {
        let mut seen = BTreeSet::new();
        // Keep each group's ordered evidence and request fields separate.
        // Only the item.get lookup may collapse shared IDs into one row.
        self.graph
            .iter()
            .chain(&self.cards)
            .filter(|id| seen.insert(id.as_str()))
            .cloned()
            .collect()
    }

    pub(super) fn host_count(&self) -> usize {
        self.cards.len()
    }

    pub(super) fn discovery_limit(&self) -> usize {
        if self.graph == self.cards && (2..=4).contains(&self.host_count()) {
            self.host_count()
        } else {
            0
        }
    }

    pub(super) fn accepts_inputs(&self, inputs: &Inputs) -> bool {
        if let Some((origin, others)) = inputs.discovered_origins.split_first() {
            let Some((first, rest)) = inputs.items.split_first() else {
                return false;
            };
            // Different concrete discovery keys are expected. Every item must
            // be discovered and resolve to the same inherited prototype.
            return inputs.discovered_origins.len() == self.discovery_limit()
                && inputs.items.len() == self.host_count()
                && inputs.hosts.len() == self.host_count()
                && inputs
                    .items
                    .iter()
                    .all(|item| super::uint(&item["flags"]) == Some(4))
                && others.iter().all(|other| other == origin)
                && rest.iter().all(|item| {
                    item["value_type"] == first["value_type"] && item["units"] == first["units"]
                });
        }
        if !inputs.items.iter().all(repeated_item::ordinary_source) {
            return false;
        }
        let Some(card_hosts) = self
            .cards
            .iter()
            .map(|id| item_host(inputs, id))
            .collect::<Option<BTreeSet<_>>>()
        else {
            return false;
        };
        if card_hosts.len() != self.host_count()
            || !matches!(
                (item_host(inputs, &self.graph[0]), item_host(inputs, &self.graph[1])),
                (Some(a), Some(b)) if a != b && card_hosts.contains(a) && card_hosts.contains(b)
            )
        {
            return false;
        }
        let Some((first, rest)) = self.cards.split_first() else {
            return false;
        };
        let Some(first) = item_row(inputs, first) else {
            return false;
        };
        if self.host_count() > 3 && !self.cards.starts_with(&self.graph) {
            let (Some(graph_first), Some(graph_second), Some(second_card)) = (
                item_row(inputs, &self.graph[0]),
                item_row(inputs, &self.graph[1]),
                rest.first().and_then(|id| item_row(inputs, id)),
            ) else {
                return false;
            };
            if graph_first["hostid"] != first["hostid"]
                || graph_second["hostid"] != second_card["hostid"]
                || !graph_first["units"].is_string()
                || !graph_second["units"].is_string()
                || (graph_first["key_"] == graph_second["key_"]
                    && same_item_definition(graph_first, graph_second) != Some(true))
                || graph_first["key_"] == first["key_"]
                || graph_second["key_"] == first["key_"]
            {
                return false;
            }
        }
        rest.iter().all(|id| {
            item_row(inputs, id).and_then(|row| same_item_definition(first, row)) == Some(true)
        })
    }
}

fn in_growth_dataset(field: &Value) -> bool {
    field["name"]
        .as_str()
        .is_some_and(|name| name.starts_with("ds.0."))
}

fn widget(document: &Value) -> &Value {
    &document["pages"][0]["widgets"][0]
}

/// Match the application's placement order after the Graph is reserved. The
/// remaining widgets share a size, so each placement advances in row order.
fn first_free_rectangle(occupied: &[[u32; 4]], width: u32, height: u32) -> Option<[u32; 4]> {
    let last_top = GRID_HEIGHT.checked_sub(height)?;
    let last_left = GRID_WIDTH.checked_sub(width)?;
    (0..=last_top)
        .flat_map(|top| (0..=last_left).map(move |left| [left, top, left + width, top + height]))
        .find(|candidate| {
            occupied
                .iter()
                .all(|other| !rectangles_overlap(*candidate, *other))
        })
}

pub(super) fn fingerprint(document: &Value) -> Option<String> {
    content_fingerprint_with_domain(
        document,
        b"zdashstitch-create-graph-and-repeated-items-8-0-0\0",
    )
}

pub(in crate::create) fn readback_fingerprint(document: &Value) -> Option<String> {
    Sources::from_document(document, &split_graph_documents(document)?, true)?;
    fingerprint(document)
}

pub(in crate::create) fn full_sharing_readback_fingerprint(document: &Value) -> Option<String> {
    let sources = Sources::from_document(document, &split_graph_documents(document)?, true)?;
    // Linked title Update has a separate proof for two or three cards.
    if !(2..=3).contains(&sources.host_count()) || !sources.cards.starts_with(&sources.graph) {
        return None;
    }
    fingerprint(document)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use axum::{Json, Router, extract::State, routing::post};
    use secrecy::SecretString;
    use serde_json::json;
    use tokio::sync::Notify;

    use super::*;
    use crate::create::{
        CreateExpectation, CreateReconciliation, CreateSendRefusal, DashboardCreateOutcome,
        NamedDashboards, ReadBackVerdict, check_created_dashboard, content_fingerprint,
        matches_created_dashboard_observation, reconcile_created_dashboard,
    };
    use crate::{
        Authentication, DashboardAccessSelection, DashboardRecipient, ReadWriteGateway,
        SharingPermission, VersionedDashboardSnapshot, ZabbixClient, ZabbixEndpoint, ZabbixVersion,
    };

    const DENIED_ROLE: u8 = 1;
    const CHANGED_ACCOUNT: u8 = 2;
    const CHANGED_VERSION: u8 = 3;

    fn document(card_count: u32) -> Value {
        let mut widgets = vec![json!({
            "type":"svggraph", "name":"Load", "x":0, "y":0,
            "width":18, "height":4, "view_mode":0,
            "fields":[
                {"type":0,"name":"ds.0.dataset_type","value":0},
                {"type":4,"name":"ds.0.itemids.0","value":"100"},
                {"type":1,"name":"ds.0.color.0","value":"F44336"},
                {"type":4,"name":"ds.0.itemids.1","value":"101"},
                {"type":1,"name":"ds.0.color.1","value":"2196F3"},
            ],
        })];
        let positions = [18, 30, 42, 54]
            .into_iter()
            .map(|x| (x, 0))
            .chain((1..16).flat_map(|row| (0..6).map(move |col| (12 * col, 4 * row))));
        widgets.extend((0..card_count).zip(positions).map(|(index, (x, y))| {
            json!({
                "type":"item", "name":"Memory", "x":x, "y":y,
                "width":12, "height":4, "view_mode":0,
                "fields":[{"type":4,"name":"itemid.0","value":(200 + index).to_string()}],
            })
        }));
        json!({
            "name":"Metrics", "display_period":30, "auto_start":1,
            "pages":[{"name":"Metrics", "display_period":0, "widgets":widgets}],
        })
    }

    fn source_shape(document: &Value) -> Option<Sources> {
        Sources::from_document(document, &split_graph_documents(document)?, false)
    }

    fn document_with_layout(
        graph: [u32; 4],
        card_size: [u32; 2],
        card_origins: &[[u32; 2]],
    ) -> Value {
        let count = u32::try_from(card_origins.len()).unwrap_or_else(|_| panic!("fixture size"));
        let mut document = document(count);
        let widgets = document["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture widgets"));
        let boxes = std::iter::once(graph).chain(
            card_origins
                .iter()
                .map(|[x, y]| [*x, *y, card_size[0], card_size[1]]),
        );
        for (widget, rectangle) in widgets.iter_mut().zip(boxes) {
            for (key, value) in ["x", "y", "width", "height"].into_iter().zip(rectangle) {
                widget[key] = json!(value);
            }
        }
        document
    }

    fn replace(document: &Value, path: &str, value: Value) -> Value {
        let mut changed = document.clone();
        *changed
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("fixture path {path}")) = value;
        changed
    }

    #[test]
    fn mixed_create_checks_layout_and_all_explicit_ids() {
        for count in 2..=16 {
            let sources = source_shape(&document(count)).unwrap_or_else(|| panic!("mixed shape"));
            let expected: Vec<_> = (100..=101)
                .chain(200..200 + count)
                .map(|id| id.to_string())
                .collect();
            assert_eq!(sources.inventory_itemids(), expected);
        }
        assert!(source_shape(&document(1)).is_none());
        let valid = document(3);
        for (path, value) in [
            ("/auto_start", json!(0)),
            ("/pages/0/display_period", json!(60)),
            ("/pages/0/widgets/0/x", json!(1)),
            ("/pages/0/widgets/1/x", json!(19)),
            ("/pages/0/widgets/2/y", json!(1)),
            ("/pages/0/widgets/3/height", json!(3)),
            ("/pages/0/widgets/2/name", json!("Other")),
            ("/pages/0/widgets/0/fields/2/value", json!("not a color")),
            ("/pages/0/widgets/0/fields/3/value", json!("0101")),
            ("/pages/0/widgets/1/fields/0/value", json!("100")),
            ("/pages/0/widgets/3/fields/0/value", json!("201")),
            (
                "/pages/0/widgets/2/fields",
                json!([
                    {"type":4,"name":"itemid.0","value":"201"},
                    {"type":1,"name":"reference","value":"ABCDE"}
                ]),
            ),
        ] {
            assert!(
                source_shape(&replace(&valid, path, value)).is_none(),
                "{path}"
            );
        }
        let mut extra = valid.clone();
        extra["private"] = json!(0);
        assert!(source_shape(&extra).is_none());
        let mut extra_page = valid.clone();
        extra_page["pages"] = json!([valid["pages"][0], valid["pages"][0]]);
        assert!(source_shape(&extra_page).is_none());
        let mut reordered = valid.clone();
        reordered["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture widgets"))
            .reverse();
        assert!(source_shape(&reordered).is_none());
    }

    fn shared_document(count: u32) -> Value {
        let mut document = if (9..=16).contains(&count) {
            let origins = [
                [30, 0],
                [44, 0],
                [58, 0],
                [0, 6],
                [14, 6],
                [28, 6],
                [42, 6],
                [56, 6],
                [0, 12],
                [14, 12],
                [28, 12],
                [42, 12],
                [56, 12],
                [0, 18],
                [14, 18],
                [28, 18],
            ];
            document_with_layout([0, 0, 30, 6], [14, 6], &origins[..count as usize])
        } else {
            document(count)
        };
        document["pages"][0]["widgets"][0]["fields"][1]["value"] = json!("200");
        document["pages"][0]["widgets"][0]["fields"][3]["value"] = json!("201");
        document
    }

    #[test]
    fn mixed_sharing_requires_both_graph_items_in_the_first_two_card_slots() {
        for count in 2..=16 {
            let shared = shared_document(count);
            let sources = source_shape(&shared).unwrap_or_else(|| panic!("full sharing {count}"));
            let expected: Vec<_> = (200..200 + count).map(|id| id.to_string()).collect();
            assert_eq!(sources.graph, ["200", "201"]);
            assert_eq!(sources.cards, expected);
            assert_eq!(sources.inventory_itemids(), expected);
        }
        let shared = shared_document(3);
        for (path, value) in [
            ("/pages/0/widgets/0/fields/1/value", json!("100")), // One shared ID.
            ("/pages/0/widgets/0/fields/1/value", json!("201")), // Duplicate Graph row.
            ("/pages/0/widgets/2/fields/0/value", json!("200")), // Duplicate card.
            ("/pages/0/widgets/2/fields/0/value", json!("205")), // Missing second shared ID.
        ] {
            assert!(
                source_shape(&replace(&shared, path, value)).is_none(),
                "{path}"
            );
        }
        for ordered_ids in [
            ["201", "200", "202"],
            ["200", "202", "201"],
            ["202", "200", "201"],
        ] {
            let mut permuted = shared.clone();
            for (index, id) in ordered_ids.into_iter().enumerate() {
                permuted["pages"][0]["widgets"][index + 1]["fields"][0]["value"] = json!(id);
            }
            assert!(source_shape(&permuted).is_none(), "{ordered_ids:?}");
        }
    }

    #[test]
    fn larger_mixed_create_accepts_only_the_proven_sizes_and_sharing() {
        for count in [0, 1, 17, 18, 19] {
            assert!(source_shape(&shared_document(count)).is_none(), "{count}");
        }
        for count in 4..=16 {
            let shared = shared_document(count);
            let last = format!("/pages/0/widgets/{count}");
            for (path, value) in [
                ("/pages/0/widgets/0/fields/1/value".into(), json!("100")),
                ("/pages/0/widgets/0/fields/1/value".into(), json!("201")),
                ("/pages/0/widgets/0/fields/3/value".into(), json!("200")),
                (format!("{last}/fields/0/value"), json!("200")),
                (format!("{last}/x"), json!(72)),
                (format!("{last}/y"), json!(63)),
            ] {
                assert!(
                    source_shape(&replace(&shared, &path, value)).is_none(),
                    "{count} {path}"
                );
            }
            for field in [
                json!({"type":1,"name":"ds.0.hosts.0","value":"*"}),
                json!({"type":4,"name":"ds.0.itemids.2","value":"202"}),
            ] {
                let mut extra = shared.clone();
                extra["pages"][0]["widgets"][0]["fields"]
                    .as_array_mut()
                    .unwrap_or_else(|| panic!("fixture fields"))
                    .push(field);
                assert!(source_shape(&extra).is_none());
            }
        }
    }

    #[test]
    fn mixed_layout_wraps_and_reserves_fixed_graph_before_card_placement() {
        let version = ZabbixVersion {
            major: 8,
            minor: 0,
            patch: 0,
        };
        let cases = [
            ([0, 0, 22, 5], [14, 4], vec![[22, 0], [36, 0]]),
            ([0, 0, 30, 6], [16, 6], vec![[30, 0], [46, 0], [0, 6]]),
            ([12, 2, 48, 6], [12, 5], vec![[0, 0], [60, 0], [0, 5]]),
            ([0, 5, 72, 59], [24, 5], vec![[0, 0], [24, 0], [48, 0]]),
        ];
        for (graph, size, origins) in cases {
            let request = document_with_layout(graph, size, &origins);
            let proof =
                source_shape(&request).unwrap_or_else(|| panic!("request layout {graph:?}"));
            let stored = snapshot(request.clone(), &version);
            let raw = stored.raw_api_document();
            let isolated =
                split_graph_documents(raw).unwrap_or_else(|| panic!("readback layout {graph:?}"));
            let reread = Sources::from_document(raw, &isolated, true)
                .unwrap_or_else(|| panic!("readback layout {graph:?}"));
            assert_eq!(reread.graph, proof.graph, "{graph:?}");
            assert_eq!(reread.cards, proof.cards, "{graph:?}");
            assert_eq!(readback_fingerprint(raw), fingerprint(&request));
        }
    }

    #[test]
    fn mixed_layout_rejects_offset_skips_overlaps_and_out_of_bounds_boxes() {
        let valid = document_with_layout([12, 2, 48, 6], [12, 5], &[[0, 0], [60, 0]]);
        assert!(source_shape(&valid).is_some());
        for (path, value) in [
            ("/pages/0/widgets/2/y", json!(1)), // Still nonoverlapping but skips the first fit.
            ("/pages/0/widgets/2/x", json!(59)),
            ("/pages/0/widgets/2/x", json!(61)),
            ("/pages/0/widgets/0/x", json!(u32::MAX)),
            ("/pages/0/widgets/0/y", json!(-1)),
            ("/pages/0/widgets/0/height", json!(0)),
            ("/pages/0/widgets/2/height", json!(4)), // Different size from the preceding card.
        ] {
            assert!(
                source_shape(&replace(&valid, path, value)).is_none(),
                "{path}"
            );
        }
        let no_space = document_with_layout([0, 0, 72, 64], [12, 5], &[[0, 0], [12, 0]]);
        assert!(source_shape(&no_space).is_none());
        let mut out_of_order = valid.clone();
        out_of_order["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture widgets"))
            .swap(1, 2);
        assert!(source_shape(&out_of_order).is_none());
    }

    fn stored_document(mut document: Value) -> Value {
        document["dashboardid"] = json!("2");
        document["pages"][0]["dashboard_pageid"] = json!("6");
        let widgets = document["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture widgets"));
        for (index, widget) in widgets.iter_mut().enumerate() {
            widget["widgetid"] = json!((10 + index).to_string());
        }
        widgets.reverse();
        document["private"] = json!("1");
        document["userid"] = json!("5");
        document["users"] = json!([]);
        document["userGroups"] = json!([]);
        document
    }

    fn snapshot(document: Value, version: &ZabbixVersion) -> VersionedDashboardSnapshot {
        VersionedDashboardSnapshot::from_adapter_raw(
            "connection".into(),
            version.clone(),
            stored_document(document),
        )
        .unwrap_or_else(|error| panic!("snapshot: {error}"))
    }

    #[test]
    fn fully_shared_readback_preserves_the_sources_at_their_verified_positions() {
        let version = ZabbixVersion {
            major: 8,
            minor: 0,
            patch: 0,
        };
        for count in 2..=16 {
            let requested = shared_document(count);
            let expected = CreateExpectation {
                connection_id: "connection".into(),
                server_version: version.clone(),
                name: "Metrics".into(),
                content_fingerprint: fingerprint(&requested)
                    .unwrap_or_else(|| panic!("shared fingerprint")),
                owner_userid: "5".into(),
            };
            // Snapshot returns widgets in reverse array order.
            let observed = snapshot(requested.clone(), &version);
            assert_eq!(
                check_created_dashboard(&observed, &expected),
                ReadBackVerdict::Matches
            );
            assert_eq!(
                full_sharing_readback_fingerprint(observed.raw_api_document()).is_some(),
                count <= 3
            );
            let mut swapped = requested;
            swapped["pages"][0]["widgets"][1]["fields"][0]["value"] = json!("201");
            swapped["pages"][0]["widgets"][2]["fields"][0]["value"] = json!("200");
            assert_eq!(
                check_created_dashboard(&snapshot(swapped.clone(), &version), &expected),
                ReadBackVerdict::ShapeInvalid
            );
            swapped["pages"][0]["widgets"][0]["fields"][1]["value"] = json!("201");
            swapped["pages"][0]["widgets"][0]["fields"][3]["value"] = json!("200");
            assert_eq!(
                check_created_dashboard(&snapshot(swapped, &version), &expected),
                ReadBackVerdict::ContentDiffers
            );
        }
    }

    #[test]
    fn mixed_status_compares_full_identity_but_not_known_array_order() {
        let version = ZabbixVersion {
            major: 8,
            minor: 0,
            patch: 0,
        };
        for requested in (2..=16).map(document).chain((4..=16).map(shared_document)) {
            let baseline = snapshot(requested, &version);
            let raw = baseline.raw_api_document();
            let mut reordered = raw.clone();
            let widgets = reordered["pages"][0]["widgets"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("widgets"));
            widgets.reverse();
            widgets[0]["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("fields"))
                .reverse();
            let make = |connection: &str, doc| {
                VersionedDashboardSnapshot::from_adapter_raw(
                    connection.into(),
                    version.clone(),
                    doc,
                )
                .unwrap_or_else(|error| panic!("snapshot: {error}"))
            };
            assert!(crate::create::same_mixed_created_dashboard_state(
                &baseline,
                &make("connection", reordered.clone())
            ));
            assert!(!crate::create::same_mixed_created_dashboard_state(
                &baseline,
                &make("other", reordered.clone())
            ));
            for (path, value) in [
                ("/dashboardid", json!("90")),
                ("/pages/0/dashboard_pageid", json!("91")),
                ("/pages/0/widgets/0/widgetid", json!("92")),
                ("/pages/0/widgets/0/x", json!(1)),
                ("/users", json!([{"userid":"8","permission":"2"}])),
                ("/userid", json!("9")),
                ("/pages/0/widgets/0/fields/0/value", json!("900")),
            ] {
                let changed = make("connection", replace(&reordered, path, value));
                assert!(
                    !crate::create::same_mixed_created_dashboard_state(&baseline, &changed),
                    "{path}"
                );
            }
        }
    }

    #[test]
    fn mixed_readback_and_recovery_only_match_the_scoped_shape_and_fingerprint() {
        let version = ZabbixVersion {
            major: 8,
            minor: 0,
            patch: 0,
        };
        for intended in (2..=16).map(document).chain((4..=16).map(shared_document)) {
            let stored = snapshot(intended.clone(), &version);
            let expected = CreateExpectation {
                connection_id: "connection".into(),
                server_version: version.clone(),
                name: "Metrics".into(),
                content_fingerprint: fingerprint(&intended)
                    .unwrap_or_else(|| panic!("mixed fingerprint")),
                owner_userid: "5".into(),
            };
            assert_eq!(
                check_created_dashboard(&stored, &expected),
                ReadBackVerdict::Matches
            );
            let exact = NamedDashboards {
                dashboards: vec![stored.clone()],
                truncated: false,
            };
            let CreateReconciliation::Confirmed {
                dashboardid,
                fingerprint,
            } = reconcile_created_dashboard(Ok(&exact), &expected)
            else {
                panic!("expected confirmation");
            };
            assert_eq!(dashboardid, "2");
            assert_ne!(fingerprint, stored.fingerprint());
            assert!(matches_created_dashboard_observation(
                &stored,
                &expected,
                &fingerprint
            ));
            // Existing mixed journals saved the raw snapshot fingerprint.
            assert!(matches_created_dashboard_observation(
                &stored,
                &expected,
                stored.fingerprint()
            ));

            let standard = CreateExpectation {
                content_fingerprint: content_fingerprint(&intended)
                    .unwrap_or_else(|| panic!("standard fingerprint")),
                ..expected.clone()
            };
            assert_ne!(standard.content_fingerprint, expected.content_fingerprint);
            assert!(!reconcile_created_dashboard(Ok(&exact), &standard).is_confirmed());

            let raw = stored.raw_api_document();
            let graph_index = raw["pages"][0]["widgets"]
                .as_array()
                .unwrap_or_else(|| panic!("read-back widgets"))
                .len()
                - 1;
            let second_graph_row = format!("/pages/0/widgets/{graph_index}/fields/3/value");
            let sources = source_shape(&intended).unwrap_or_else(|| panic!("mixed shape"));
            let changed_graph_verdict = if sources.cards.starts_with(&sources.graph) {
                ReadBackVerdict::ShapeInvalid
            } else {
                ReadBackVerdict::ContentDiffers
            };
            for (path, value, verdict) in [
                (
                    "/pages/0/widgets/0/fields/0/value",
                    json!("299"),
                    ReadBackVerdict::ContentDiffers,
                ),
                (
                    second_graph_row.as_str(),
                    json!("102"),
                    changed_graph_verdict,
                ),
                (
                    "/pages/0/widgets/0/widgetid",
                    raw["pages"][0]["widgets"][1]["widgetid"].clone(),
                    ReadBackVerdict::ShapeInvalid,
                ),
                (
                    "/pages/0/widgets/0/x",
                    json!(58),
                    ReadBackVerdict::ShapeInvalid,
                ),
                ("/private", json!(0), ReadBackVerdict::NotPrivate),
                ("/userid", json!("12"), ReadBackVerdict::OwnerDiffers),
                (
                    "/users",
                    json!([{"userid":"11","permission":"2"}]),
                    ReadBackVerdict::Shared,
                ),
                (
                    "/userGroups",
                    json!([{"usrgrpid":"11","permission":"2"}]),
                    ReadBackVerdict::Shared,
                ),
            ] {
                let changed = VersionedDashboardSnapshot::from_adapter_raw(
                    "connection".into(),
                    version.clone(),
                    replace(raw, path, value),
                )
                .unwrap_or_else(|error| panic!("snapshot: {error}"));
                assert_eq!(
                    check_created_dashboard(&changed, &expected),
                    verdict,
                    "{path}"
                );
                let named = NamedDashboards {
                    dashboards: vec![changed],
                    truncated: false,
                };
                assert!(!reconcile_created_dashboard(Ok(&named), &expected).is_confirmed());
            }
        }
    }

    fn inventory() -> Vec<Value> {
        let mut rows: Vec<_> = [("100", "20"), ("101", "21")]
            .into_iter()
            .map(|(itemid, hostid)| {
                json!({
                    "itemid":itemid, "hostid":hostid, "key_":"load", "value_type":"0",
                    "units":"", "status":"0", "flags":"0",
                })
            })
            .collect();
        rows.extend((0..16).map(|offset| {
            json!({
                "itemid":(200 + offset).to_string(), "hostid":(20 + offset).to_string(),
                "key_":"memory", "value_type":"3", "units":"B", "status":"0", "flags":"0",
            })
        }));
        rows
    }

    #[test]
    fn shared_growth_requires_current_discovered_items_from_one_prototype() {
        for count in 2..=4 {
            let mut rows = inventory()
                .into_iter()
                .skip(2)
                .take(count)
                .collect::<Vec<_>>();
            for (index, row) in rows.iter_mut().enumerate() {
                row["key_"] = json!(format!("source[{index}]"));
                row["flags"] = json!("4");
            }
            let ids = rows
                .iter()
                .map(|row| row["itemid"].as_str().unwrap_or_default().into())
                .collect::<Vec<_>>();
            let sources = Sources {
                graph: ids.clone(),
                cards: ids.clone(),
            };
            let origin = ("parent-template".to_owned(), "item-prototype".to_owned());
            let inputs = || Inputs {
                roleid: "3".into(),
                hosts: rows
                    .iter()
                    .map(|row| json!({"hostid":row["hostid"]}))
                    .collect(),
                items: rows.clone(),
                discovered_origins: vec![origin.clone(); count],
            };
            assert!(sources.accepts_inputs(&inputs()), "{count} hosts");

            let mut different_prototype = inputs();
            different_prototype.discovered_origins[count - 1].1 = "another-prototype".into();
            assert!(!sources.accepts_inputs(&different_prototype));
            let mut missing_proof = inputs();
            missing_proof.discovered_origins.pop();
            assert!(!sources.accepts_inputs(&missing_proof));
            let mut ordinary_item = inputs();
            ordinary_item.items[count - 1]["flags"] = json!("0");
            assert!(!sources.accepts_inputs(&ordinary_item));
            let mut different_units = inputs();
            different_units.items[count - 1]["units"] = json!("ms");
            assert!(!sources.accepts_inputs(&different_units));

            let mut disjoint = Sources {
                graph: ids.clone(),
                cards: ids,
            };
            disjoint.graph.reverse();
            assert!(!disjoint.accepts_inputs(&inputs()));
        }
    }

    #[test]
    fn mixed_source_evidence_checks_the_graph_and_every_card_subgroup() {
        let sources = source_shape(&document(3)).unwrap_or_else(|| panic!("mixed shape"));
        let items = inventory().into_iter().take(5).collect::<Vec<_>>();
        let mut inputs = Inputs {
            roleid: "3".into(),
            items: items.clone(),
            hosts: vec![],
            discovered_origins: vec![],
        };
        assert!(sources.accepts_inputs(&inputs));
        for (index, key, value) in [
            (0, "flags", json!("4")),
            (1, "hostid", json!("20")),
            (1, "hostid", json!("23")),
            (2, "key_", json!("other")),
            (3, "value_type", json!("0")),
            (3, "units", json!("ms")),
            (4, "hostid", json!("21")),
            (4, "hostid", json!("0")),
        ] {
            inputs.items = items.clone();
            inputs.items[index][key] = value;
            assert!(!sources.accepts_inputs(&inputs), "{index}/{key}");
        }
    }

    #[test]
    fn larger_disjoint_graph_uses_separate_metrics_on_the_first_two_hosts() {
        for count in 4..=16 {
            let sources = source_shape(&document(count)).unwrap_or_else(|| panic!("mixed shape"));
            let items = inventory()
                .into_iter()
                .take(count as usize + 2)
                .collect::<Vec<_>>();
            let mut inputs = Inputs {
                roleid: "3".into(),
                items: items.clone(),
                hosts: vec![],
                discovered_origins: vec![],
            };
            assert!(sources.accepts_inputs(&inputs), "{count} cards");

            for (index, key, value) in [
                (0, "hostid", json!("22")),
                (0, "key_", json!("memory")),
                (1, "key_", json!("memory")),
                (1, "value_type", json!("3")),
                (1, "units", json!("B")),
                (1, "flags", json!("4")),
                (count as usize + 1, "key_", json!("other")),
            ] {
                inputs.items = items.clone();
                inputs.items[index][key] = value;
                assert!(
                    !sources.accepts_inputs(&inputs),
                    "{count} cards, {index}/{key}"
                );
            }

            inputs.items = items.clone();
            inputs.items[0]["hostid"] = json!("21");
            inputs.items[1]["hostid"] = json!("20");
            assert!(!sources.accepts_inputs(&inputs), "reordered Graph hosts");

            inputs.items = items;
            inputs.items[1]["key_"] = json!("disk.read");
            inputs.items[1]["value_type"] = json!("3");
            inputs.items[1]["units"] = json!("Bps");
            assert!(
                sources.accepts_inputs(&inputs),
                "independent row definitions"
            );
            inputs.items[0]["hostid"] = json!("21");
            inputs.items[1]["hostid"] = json!("20");
            assert!(
                !sources.accepts_inputs(&inputs),
                "reordered distinct Graph hosts"
            );
            inputs.items[0]["hostid"] = json!("20");
            inputs.items[1]["hostid"] = json!("21");
            inputs.items[1]["units"] = Value::Null;
            assert!(!sources.accepts_inputs(&inputs), "incomplete second metric");
        }
    }

    #[derive(Default)]
    struct MockInventory {
        stale: AtomicBool,
        stale_itemid: AtomicUsize,
        missing_itemid: AtomicUsize,
        duplicate_tail_item: AtomicBool,
        stall_item_read: AtomicBool,
        stalled: Notify,
        drift_after_host_read: AtomicU8,
        live_drift: AtomicU8,
        item_queries: Mutex<Vec<Value>>,
        host_queries: Mutex<Vec<Value>>,
        writes: AtomicUsize,
        create_params: Mutex<Option<Value>>,
    }

    async fn private_access_rpc(
        State(state): State<Arc<MockInventory>>,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        let params = &body["params"];
        let drift = state.live_drift.load(Ordering::SeqCst);
        let result = match body["method"].as_str() {
            Some("apiinfo.version") => json!(if drift == CHANGED_VERSION {
                "8.0.1"
            } else {
                "8.0.0"
            }),
            Some("user.checkAuthentication") => json!({
                "userid":if drift == CHANGED_ACCOUNT { "7" } else { "5" },
                "username":"writer","roleid":"2","type":"2"
            }),
            Some("role.get") => json!([{
                "roleid":"2", "type":"2", "rules":{
                    "api.access":"1", "api.mode":"0", "api":[],
                    "actions":[{"name":"edit_dashboards","status":if drift == DENIED_ROLE { "0" } else { "1" }}],
                },
            }]),
            Some("item.get") => {
                state
                    .item_queries
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(params["itemids"].clone());
                if state.stall_item_read.load(Ordering::SeqCst) {
                    state.stalled.notify_one();
                    return std::future::pending().await;
                }
                let stale = state.stale.load(Ordering::SeqCst);
                let stale_id = state.stale_itemid.load(Ordering::SeqCst).to_string();
                let missing_id = state.missing_itemid.load(Ordering::SeqCst).to_string();
                let items = inventory()
                    .into_iter()
                    .rev()
                    .filter(|item| {
                        item["itemid"] != missing_id
                            && params["itemids"]
                                .as_array()
                                .is_some_and(|ids| ids.contains(&item["itemid"]))
                    })
                    .map(|mut item| {
                        if stale && item["key_"] == "memory" {
                            item["key_"] = json!("renamed.memory");
                        }
                        if item["itemid"] == stale_id {
                            item["status"] = json!("1");
                        }
                        if state.duplicate_tail_item.load(Ordering::SeqCst)
                            && item["itemid"] == "215"
                        {
                            item["itemid"] = json!("214");
                        }
                        item
                    })
                    .collect();
                Value::Array(items)
            }
            Some("host.get") => {
                state
                    .host_queries
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(params["hostids"].clone());
                let result = Value::Array(
                    params["hostids"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .rev()
                        .map(|hostid| json!({"hostid":hostid,"status":"0"}))
                        .collect(),
                );
                state.live_drift.store(
                    state.drift_after_host_read.load(Ordering::SeqCst),
                    Ordering::SeqCst,
                );
                result
            }
            Some("dashboard.get") if params["dashboardids"] == json!(["2"]) => state
                .create_params
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .map_or_else(
                    || json!([]),
                    |document| json!([stored_document(document.clone())]),
                ),
            Some("dashboard.get") => json!([]),
            Some("dashboard.create") => {
                state.writes.fetch_add(1, Ordering::SeqCst);
                state
                    .create_params
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .replace(params.clone());
                json!({"dashboardids":["2"]})
            }
            method => panic!("unexpected API method {method:?}"),
        };
        Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result}))
    }

    async fn mixed_mock_gateway(
        state: Arc<MockInventory>,
    ) -> (ReadWriteGateway, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|error| panic!("mock bind: {error}"));
        let address = listener
            .local_addr()
            .unwrap_or_else(|error| panic!("mock address: {error}"));
        let app = Router::new()
            .route("/api_jsonrpc.php", post(private_access_rpc))
            .with_state(state);
        let task = tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, app).await {
                panic!("mock API failed: {error}");
            }
        });
        let endpoint = ZabbixEndpoint::parse(&format!("http://{address}/api_jsonrpc.php"))
            .unwrap_or_else(|error| panic!("mock endpoint: {error}"));
        let gateway = ZabbixClient::new(endpoint)
            .unwrap_or_else(|error| panic!("mock client: {error}"))
            .authenticate(Authentication::ApiToken(SecretString::from(
                "test-token".to_owned(),
            )))
            .await
            .unwrap_or_else(|error| panic!("mock authentication: {error}"))
            .enable_writes();
        (gateway, task)
    }

    #[tokio::test]
    async fn mixed_create_access_keeps_default_private_proof_and_rejects_overrides() {
        let (gateway, task) = mixed_mock_gateway(Arc::new(MockInventory::default())).await;
        let document = document(3);
        let verify = async || {
            gateway
                .verify_eight_zero_portable_graph_and_repeated_items_create(
                    &document,
                    "connection",
                    "draft",
                    "Metrics",
                )
                .await
                .unwrap_or_else(|error| panic!("scoped create: {error} {:?}", error.params()))
        };
        let private = DashboardAccessSelection {
            private: Some(true),
            users: Some(vec![]),
            groups: Some(vec![]),
            ..DashboardAccessSelection::default()
        };
        let create = verify().await;
        let fingerprint = create.content_fingerprint().to_owned();
        let params = create.create_params.clone();
        let kept = gateway
            .verify_eight_zero_create_access(create, &private)
            .await
            .unwrap_or_else(|error| panic!("explicit private access: {error}"));
        assert_eq!(kept.scoped_contract(), Some(CONTRACT));
        assert_eq!(kept.content_fingerprint(), fingerprint);
        assert_eq!(kept.create_params, params);
        assert!(kept.access().is_none());
        let recipient = DashboardRecipient {
            id: "6".into(),
            permission: SharingPermission::ReadOnly,
        };
        for selection in [
            DashboardAccessSelection {
                private: Some(false),
                ..private.clone()
            },
            DashboardAccessSelection {
                owner: Some("5".into()),
                ..private.clone()
            },
            DashboardAccessSelection {
                users: Some(vec![recipient.clone()]),
                ..private.clone()
            },
            DashboardAccessSelection {
                groups: Some(vec![recipient]),
                ..private
            },
        ] {
            assert!(
                gateway
                    .verify_eight_zero_create_access(verify().await, &selection)
                    .await
                    .is_err()
            );
        }
        task.abort();
    }

    #[tokio::test]
    async fn fully_shared_create_rechecks_deduplicated_inventory_with_no_stale_write() {
        for count in 2..=16 {
            let state = Arc::new(MockInventory::default());
            let (gateway, task) = mixed_mock_gateway(Arc::clone(&state)).await;
            let document = shared_document(count);
            let create = gateway
                .verify_eight_zero_portable_graph_and_repeated_items_create(
                    &document,
                    "connection",
                    "draft",
                    "Metrics",
                )
                .await
                .unwrap_or_else(|error| {
                    panic!("shared create proof: {error} {:?}", error.params())
                });
            assert_eq!(create.create_params["pages"], document["pages"]);
            // All card metrics still match one another after the rename.
            // Rechecking the original inventory proof must still fail.
            if count <= 3 {
                state.stale.store(true, Ordering::SeqCst);
            } else {
                // Recheck the last and penultimate slots across the sizes.
                let itemid = if count.is_multiple_of(2) { 199 } else { 198 } + count;
                state.stale_itemid.store(itemid as usize, Ordering::SeqCst);
            }
            let outcome = gateway
                .create_verified_portable_dashboard(
                    &create,
                    async || true,
                    || panic!("stale sources reached admission"),
                )
                .await;
            assert!(
                matches!(
                    outcome,
                    DashboardCreateOutcome::FailedBeforeSend(
                        CreateSendRefusal::CreatePermissionUnverified
                    )
                ),
                "stale shared sources in {count} cards"
            );
            let requested: Vec<_> = (200..200 + count).map(|id| id.to_string()).collect();
            assert_eq!(
                *state
                    .item_queries
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
                [json!(requested), json!(requested)]
            );
            assert_eq!(state.writes.load(Ordering::SeqCst), 0);
            task.abort();
        }
    }

    #[tokio::test]
    async fn mixed_create_checks_late_role_account_and_version_after_inventory() {
        for (count, drift) in [
            (5, DENIED_ROLE),
            (6, CHANGED_ACCOUNT),
            (7, CHANGED_VERSION),
            (9, DENIED_ROLE),
            (12, CHANGED_ACCOUNT),
            (16, CHANGED_VERSION),
        ] {
            let state = Arc::new(MockInventory::default());
            let (gateway, task) = mixed_mock_gateway(Arc::clone(&state)).await;
            let create = gateway
                .verify_eight_zero_portable_graph_and_repeated_items_create(
                    &shared_document(count),
                    "connection",
                    "draft",
                    "Metrics",
                )
                .await
                .unwrap_or_else(|error| panic!("mixed Create: {error}"));
            state.drift_after_host_read.store(drift, Ordering::SeqCst);
            let outcome = gateway
                .create_verified_portable_dashboard(
                    &create,
                    async || true,
                    || panic!("Create with late identity or authority drift reached admission"),
                )
                .await;
            assert!(
                matches!(
                    outcome,
                    DashboardCreateOutcome::FailedBeforeSend(
                        CreateSendRefusal::CreatePermissionUnverified
                    )
                ),
                "{count} cards, drift {drift}: {outcome:?}"
            );
            let requested: Vec<_> = (200..200 + count).map(|id| id.to_string()).collect();
            assert_eq!(
                *state
                    .item_queries
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
                [json!(requested), json!(requested)]
            );
            assert_eq!(state.writes.load(Ordering::SeqCst), 0);
            task.abort();
        }
    }

    #[tokio::test]
    async fn mixed_create_refuses_a_missing_final_item_or_inventory_timeout() {
        let count = 16;
        for timeout in [false, true] {
            let state = Arc::new(MockInventory::default());
            let (gateway, task) = mixed_mock_gateway(Arc::clone(&state)).await;
            let create = gateway
                .verify_eight_zero_portable_graph_and_repeated_items_create(
                    &shared_document(count),
                    "connection",
                    "draft",
                    "Metrics",
                )
                .await
                .unwrap_or_else(|error| panic!("mixed Create: {error}"));
            let send = gateway.create_verified_portable_dashboard(
                &create,
                async || true,
                || panic!("incomplete inventory reached Create admission"),
            );
            let outcome = if timeout {
                state.stall_item_read.store(true, Ordering::SeqCst);
                let advance = async {
                    tokio::time::timeout(Duration::from_secs(5), state.stalled.notified())
                        .await
                        .unwrap_or_else(|_| panic!("pre-send inventory request did not start"));
                    tokio::time::pause();
                    tokio::time::advance(Duration::from_secs(31)).await;
                };
                let (outcome, ()) =
                    tokio::join!(tokio::time::timeout(Duration::from_secs(35), send), advance);
                tokio::time::resume();
                outcome
                    .unwrap_or_else(|_| panic!("transport did not enforce its inventory timeout"))
            } else {
                state.missing_itemid.store(215, Ordering::SeqCst);
                send.await
            };
            assert!(
                matches!(
                    outcome,
                    DashboardCreateOutcome::FailedBeforeSend(
                        CreateSendRefusal::CreatePermissionUnverified
                    )
                ),
                "timeout {timeout}: {outcome:?}"
            );
            let requested: Vec<_> = (200..200 + count).map(|id| id.to_string()).collect();
            assert_eq!(
                *state
                    .item_queries
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
                [json!(requested), json!(requested)]
            );
            assert_eq!(state.writes.load(Ordering::SeqCst), 0);
            task.abort();
        }
    }

    #[tokio::test]
    async fn larger_disjoint_create_rejects_missing_duplicate_and_stale_items_before_send() {
        let count = 16;
        for (missing, stale, duplicate) in [
            (101, 0, false),
            (215, 0, false),
            (0, 100, false),
            (0, 214, false),
            (0, 0, true),
        ] {
            let state = Arc::new(MockInventory::default());
            let (gateway, task) = mixed_mock_gateway(Arc::clone(&state)).await;
            let create = gateway
                .verify_eight_zero_portable_graph_and_repeated_items_create(
                    &document(count),
                    "connection",
                    "draft",
                    "Metrics",
                )
                .await
                .unwrap_or_else(|error| panic!("disjoint Create: {error}"));
            state.missing_itemid.store(missing, Ordering::SeqCst);
            state.stale_itemid.store(stale, Ordering::SeqCst);
            state.duplicate_tail_item.store(duplicate, Ordering::SeqCst);
            let outcome = gateway
                .create_verified_portable_dashboard(
                    &create,
                    async || true,
                    || panic!("changed disjoint inventory reached Create admission"),
                )
                .await;
            assert!(
                matches!(
                    outcome,
                    DashboardCreateOutcome::FailedBeforeSend(
                        CreateSendRefusal::CreatePermissionUnverified
                    )
                ),
                "{missing}/{stale}/{duplicate}: {outcome:?}"
            );
            let requested: Vec<_> = (100..=101)
                .chain(200..200 + count)
                .map(|id| id.to_string())
                .collect();
            assert_eq!(
                *state
                    .item_queries
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
                [json!(requested), json!(requested)]
            );
            assert_eq!(state.writes.load(Ordering::SeqCst), 0);
            task.abort();
        }
    }

    #[tokio::test]
    async fn larger_mixed_create_sends_the_verified_payload_once() {
        for (count, mut document) in
            (4..=16).flat_map(|count| [(count, document(count)), (count, shared_document(count))])
        {
            let state = Arc::new(MockInventory::default());
            let (gateway, task) = mixed_mock_gateway(Arc::clone(&state)).await;
            let sources = source_shape(&document).unwrap_or_else(|| panic!("mixed shape"));
            let create = gateway
                .verify_eight_zero_portable_graph_and_repeated_items_create(
                    &document,
                    "connection",
                    "draft",
                    "Metrics",
                )
                .await
                .unwrap_or_else(|error| panic!("large mixed Create: {error}"));
            let admissions = AtomicUsize::new(0);
            let outcome = gateway
                .create_verified_portable_dashboard(
                    &create,
                    async || true,
                    || {
                        admissions.fetch_add(1, Ordering::SeqCst);
                        true
                    },
                )
                .await;
            assert!(
                matches!(outcome, DashboardCreateOutcome::Verified { .. }),
                "{outcome:?}"
            );
            assert_eq!(
                *state
                    .item_queries
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
                [
                    json!(sources.inventory_itemids()),
                    json!(sources.inventory_itemids())
                ]
            );
            let requested_hosts: Vec<_> = (20..20 + count).map(|id| id.to_string()).collect();
            assert_eq!(
                *state
                    .host_queries
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
                [json!(requested_hosts), json!(requested_hosts)]
            );
            assert!(matches!(
                gateway
                    .create_verified_portable_dashboard(
                        &create,
                        async || true,
                        || { panic!("verified Create reached admission again") }
                    )
                    .await,
                DashboardCreateOutcome::FailedBeforeSend(CreateSendRefusal::AuthorityChanged)
            ));
            assert_eq!(admissions.load(Ordering::SeqCst), 1);
            assert_eq!(state.writes.load(Ordering::SeqCst), 1);
            document["private"] = json!("1");
            assert_eq!(
                *state
                    .create_params
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
                Some(document)
            );
            task.abort();
        }
    }
}
