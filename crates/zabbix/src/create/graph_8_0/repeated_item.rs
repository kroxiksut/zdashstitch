// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;

use serde_json::Value;
use zdashstitch_core::formats::DashboardRotation;

use super::{
    Inputs, allowed_keys, allowed_readback_dashboard_keys, dashboard_rotation,
    direct_item_value_id, is_zabbix_id, same_item_definition, split_graph_documents, uint,
    unique_composition_ids,
};
use crate::create::content_fingerprint_with_domain;

pub(super) const CONTRACT: &str = "create_portable_repeated_item_8_0_0";

pub(super) fn item_ids(document: &Value, widgets: &[Value], readback: bool) -> Option<Vec<String>> {
    let [_] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    if !(2..=3).contains(&widgets.len())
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
    } else if !allowed_keys(
        document,
        &["name", "display_period", "auto_start", "pages"],
        &[],
    ) {
        return None;
    }
    let first = &widgets[0]["pages"][0]["widgets"][0];
    let width = uint(&first["width"])?;
    let height = uint(&first["height"])?;
    let columns = 72_u32.checked_div(width)?;
    if columns == 0 || height == 0 {
        return None;
    }
    // The logical slot order determines the automatic grid positions. Zabbix
    // may reorder the widget array on read, so recover its order by position.
    let mut placed = widgets
        .iter()
        .map(|single| {
            let id = direct_item_value_id(single, readback).filter(|id| valid_id(id))?;
            let card = &single["pages"][0]["widgets"][0];
            if card["name"] != first["name"]
                || uint(&card["width"])? != width
                || uint(&card["height"])? != height
            {
                return None;
            }
            Some((uint(&card["y"])?, uint(&card["x"])?, id))
        })
        .collect::<Option<Vec<_>>>()?;
    if readback {
        placed.sort_unstable_by_key(|(y, x, _)| (*y, *x));
    }
    let mut itemids = BTreeSet::new();
    for (index, (y, x, id)) in (0u32..).zip(&placed) {
        if *x != (index % columns) * width
            || *y != (index / columns) * height
            || !itemids.insert(id)
        {
            return None;
        }
    }
    Some(placed.into_iter().map(|(_, _, id)| id).collect())
}

pub(super) fn valid_id(id: &str) -> bool {
    is_zabbix_id(id) && !id.starts_with('0')
}

pub(super) fn ordinary_source(item: &Value) -> bool {
    uint(&item["flags"]) == Some(0) && item["hostid"].as_str().is_some_and(valid_id)
}

pub(super) fn ordinary_same_metric(inputs: &Inputs) -> bool {
    let Some((first, rest)) = inputs.items.split_first() else {
        return false;
    };
    inputs.discovered_origins.is_empty()
        && inputs.items.iter().all(ordinary_source)
        && rest
            .iter()
            .all(|item| same_item_definition(first, item) == Some(true))
}

pub(super) fn fingerprint(document: &Value) -> Option<String> {
    // The legacy Clone read-back can also understand two item cards. Keep
    // these expectations distinct so its looser ID checks cannot verify a
    // repeated-item create during reconciliation.
    content_fingerprint_with_domain(document, b"zdashstitch-create-repeated-item-8-0-0\0")
}

pub(in crate::create) fn readback_fingerprint(document: &Value) -> Option<String> {
    let [page] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    let cards = page["widgets"].as_array()?;
    if !(2..=3).contains(&cards.len()) || cards.iter().any(|card| card["type"] != "item") {
        return None;
    }
    item_ids(document, &split_graph_documents(document)?, true)?;
    fingerprint(document)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::create::{CreateExpectation, ReadBackVerdict, check_created_dashboard};
    use crate::{VersionedDashboardSnapshot, ZabbixVersion};

    fn document(count: u32) -> Value {
        let widgets: Vec<_> = (0..count)
            .map(|index| {
                json!({
                    "type":"item", "name":"Metric",
                    "x":(index % 2) * 30, "y":(index / 2) * 4,
                    "width":30, "height":4, "view_mode":0,
                    "fields":[{"type":4, "name":"itemid.0", "value":(100 + index).to_string()}],
                })
            })
            .collect();
        json!({
            "name":"Two or three cards", "display_period":30, "auto_start":1,
            "pages":[{"name":"Metrics", "display_period":0, "widgets":widgets}],
        })
    }

    fn readback(mut document: Value) -> Value {
        document["dashboardid"] = json!("2");
        document["userid"] = json!("4");
        document["private"] = json!("1");
        document["users"] = json!([]);
        document["userGroups"] = json!([]);
        document["pages"][0]["dashboard_pageid"] = json!("6");
        let widgets = document["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("generated widgets"));
        for (index, widget) in widgets.iter_mut().enumerate() {
            widget["widgetid"] = json!((10 + index).to_string());
        }
        widgets.reverse();
        document
    }

    #[test]
    fn repeated_item_write_shape_checks_every_field_and_ordered_position() {
        let valid = document(3);
        let validated = |document: &Value| {
            item_ids(
                document,
                &split_graph_documents(document).unwrap_or_default(),
                false,
            )
        };
        assert_eq!(
            validated(&valid),
            Some(["100", "101", "102"].map(str::to_owned).to_vec())
        );
        for (path, replacement) in [
            ("/auto_start", json!(0)),
            ("/pages/0/widgets/1/x", json!(31)),
            ("/pages/0/widgets/1/name", json!("Different title")),
            ("/pages/0/widgets/1/width", json!(31)),
            ("/pages/0/widgets/1/fields/0/type", json!(1)),
            ("/pages/0/widgets/2/fields/0/value", json!("101")),
            ("/pages/0/widgets/2/fields/0/value", json!("0")),
        ] {
            let mut changed = valid.clone();
            *changed
                .pointer_mut(path)
                .unwrap_or_else(|| panic!("fixture path {path}")) = replacement;
            assert!(validated(&changed).is_none(), "{path}");
        }
        assert!(validated(&document(1)).is_none());
        assert!(validated(&document(4)).is_none());
    }

    #[test]
    fn repeated_item_readback_checks_id_uniqueness_and_each_item_at_its_position() {
        let version = ZabbixVersion {
            major: 8,
            minor: 0,
            patch: 0,
        };
        for count in [2, 3] {
            let request = document(count);
            let expectation = CreateExpectation {
                connection_id: "connection".into(),
                server_version: version.clone(),
                name: "Two or three cards".into(),
                content_fingerprint: fingerprint(&request)
                    .unwrap_or_else(|| panic!("expected fingerprint")),
                owner_userid: "4".into(),
            };
            let stored = readback(request);
            let verdict = |raw| {
                let snapshot = VersionedDashboardSnapshot::from_adapter_raw(
                    "connection".into(),
                    version.clone(),
                    raw,
                )
                .unwrap_or_else(|error| panic!("readable snapshot: {error}"));
                check_created_dashboard(&snapshot, &expectation)
            };
            assert_eq!(verdict(stored.clone()), ReadBackVerdict::Matches);
            let mut changed = stored.clone();
            changed["pages"][0]["widgets"][1]["widgetid"] =
                stored["pages"][0]["widgets"][0]["widgetid"].clone();
            assert_ne!(verdict(changed), ReadBackVerdict::Matches);
            let mut changed = stored.clone();
            changed["pages"][0]["widgets"][0]["fields"][0]["value"] = json!("303");
            assert_eq!(verdict(changed), ReadBackVerdict::ContentDiffers);
            let mut swapped = stored.clone();
            let original = &stored["pages"][0]["widgets"];
            swapped["pages"][0]["widgets"][0]["fields"] = original[1]["fields"].clone();
            swapped["pages"][0]["widgets"][1]["fields"] = original[0]["fields"].clone();
            assert_eq!(verdict(swapped), ReadBackVerdict::ContentDiffers);
            let mut changed = stored.clone();
            changed["pages"][0]["widgets"][0]["extra"] = json!("unrecognized");
            assert_ne!(verdict(changed), ReadBackVerdict::Matches);
            let mut shared = stored;
            shared["private"] = json!("0");
            assert_eq!(verdict(shared), ReadBackVerdict::NotPrivate);
        }
    }

    #[test]
    fn repeated_item_evidence_checks_the_definition_of_each_ordinary_item() {
        let first = json!({
            "itemid":"100", "hostid":"20", "key_":"same.key", "flags":"0",
            "value_type":"3", "units":"B", "status":"0",
        });
        let mut second = first.clone();
        second["itemid"] = json!("101");
        second["hostid"] = json!("21");
        let mut inputs = Inputs {
            roleid: "3".into(),
            items: vec![first, second.clone()],
            hosts: vec![],
            discovered_origins: vec![],
        };
        assert!(ordinary_same_metric(&inputs));
        for (field, value) in [
            ("key_", json!("different.key")),
            ("flags", json!("4")),
            ("value_type", json!("0")),
            ("units", json!("s")),
            ("hostid", json!("0")),
        ] {
            inputs.items[1] = second.clone();
            inputs.items[1][field] = value;
            assert!(!ordinary_same_metric(&inputs), "{field}");
        }
    }
}
