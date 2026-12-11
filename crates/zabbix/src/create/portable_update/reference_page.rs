// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{
    PortableUpdateDifference, graph_8_0, has_room, is_private_owner, supported_target, text,
};

pub(in crate::create) const CONTRACT: &str = "append_portable_graph_reference_page_8_0_0";
const PROVIDER: &str = "reference";
const CONSUMER: &str = "time_period._reference";
const CHANNEL: &str = "._timeperiod";

fn is_reference_field(name: &str) -> bool {
    name == PROVIDER || name.ends_with("._reference")
}

pub(in crate::create) fn valid_reference(value: &str) -> bool {
    value.len() == 5 && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

pub(in crate::create) struct Pair<'a> {
    pub(in crate::create) code: &'a str,
    pub(in crate::create) provider: (usize, usize),
    pub(in crate::create) consumer: (usize, usize),
}

/// Resolves a single period edge in a two-Graph page, independently of the
/// datasets supported by the calling contract.
pub(in crate::create) fn period_link(page: &Value) -> Option<Pair<'_>> {
    let [first, second] = page["widgets"].as_array()?.as_slice() else {
        return None;
    };
    if text(page.get("display_period"))?.as_str() != "0"
        || !has_room(&[], first)?
        || !has_room(std::slice::from_ref(first), second)?
    {
        return None;
    }
    let mut provider = None;
    let mut consumer = None;
    for (index, widget) in [first, second].into_iter().enumerate() {
        if widget["type"] != "svggraph" || text(widget.get("view_mode"))?.as_str() != "0" {
            return None;
        }
        let fields = widget["fields"].as_array()?;
        let mut names = BTreeSet::new();
        let mut links = 0;
        for (field_index, field) in fields.iter().enumerate() {
            let name = field["name"].as_str()?;
            if !names.insert(name) || field.as_object()?.len() != 3 {
                return None;
            }
            if !is_reference_field(name) {
                continue;
            }
            if text(field.get("type"))?.as_str() != "1" {
                return None;
            }
            let value = field["value"].as_str()?;
            let position = (index, field_index);
            match name {
                PROVIDER if valid_reference(value) && provider.is_none() => {
                    provider = Some((value, position));
                }
                CONSUMER if consumer.is_none() => {
                    consumer = Some((value.strip_suffix(CHANNEL)?, position));
                }
                _ => return None,
            }
            links += 1;
        }
        if links != 1 {
            return None;
        }
    }
    let (code, provider) = provider?;
    let (used, consumer) = consumer?;
    (code == used).then_some(Pair {
        code,
        provider,
        consumer,
    })
}

pub(super) fn pair(page: &Value) -> Option<Pair<'_>> {
    let link = period_link(page)?;
    for (widget, field) in [link.provider, link.consumer] {
        let mut dataset = page["widgets"][widget]["fields"].as_array()?.clone();
        dataset.remove(field);
        let ids = graph_8_0::explicit_dataset_item_ids(&dataset, 0, 2)?;
        if dataset.len() != 5 || !matches!(ids.as_slice(), [a, b] if a != b) {
            return None;
        }
    }
    Some(link)
}

pub(in crate::create) fn without_links(document: &Value) -> Option<Value> {
    let [page] = document["pages"].as_array()?.as_slice() else {
        return None;
    };
    let Pair {
        provider, consumer, ..
    } = pair(page)?;
    let mut document = document.clone();
    for (widget, field) in [provider, consumer] {
        document["pages"][0]["widgets"][widget]["fields"]
            .as_array_mut()?
            .remove(field);
    }
    Some(document)
}

pub(super) fn target_references<'a>(raw: &'a Value, account: &str) -> Option<BTreeSet<&'a str>> {
    if !is_private_owner(raw, account)
        || graph_8_0::dashboard_rotation(raw)
            != Some(zdashstitch_core::formats::DashboardRotation::LEGACY_DEFAULT)
    {
        return None;
    }
    graph_8_0::unique_composition_ids(raw)?;
    let pages = raw["pages"].as_array()?;
    if !(1..=50).contains(&pages.len()) {
        return None;
    }
    let mut references = BTreeSet::new();
    let mut plain_pages = Vec::new();
    for page in pages {
        if let Some(link) = pair(page) {
            if !references.insert(link.code) {
                return None;
            }
        } else {
            plain_pages.push(page);
        }
    }
    if !plain_pages.is_empty() {
        let mut plain = raw.clone();
        plain["pages"] = json!(plain_pages);
        supported_target(&plain, account)?;
    }
    Some(references)
}

pub(super) fn resolve_collision(page: &mut Value, used: &BTreeSet<&str>) -> Option<()> {
    let link = pair(page)?;
    if !used.contains(link.code) {
        return Some(());
    }
    let replacement = (0..26_u32.pow(4))
        .map(|mut number| {
            let mut chars = ['Z', 'A', 'A', 'A', 'A'];
            for character in chars[1..].iter_mut().rev() {
                *character = char::from(b'A' + (number % 26) as u8);
                number /= 26;
            }
            chars.into_iter().collect::<String>()
        })
        .find(|candidate| !used.contains(candidate.as_str()))?;
    let Pair {
        provider, consumer, ..
    } = link;
    replace(page, provider, consumer, &replacement);
    Some(())
}

pub(super) fn comparable(page: &Value) -> Option<Value> {
    let Pair {
        provider, consumer, ..
    } = pair(page)?;
    let mut page = page.clone();
    replace(&mut page, provider, consumer, "AAAAA");
    crate::create::canonical_page(&page)
}

pub(super) fn add_rewrite_differences(
    before: &Value,
    after: &Value,
    differences: &mut Vec<PortableUpdateDifference>,
) -> Option<()> {
    let old = pair(before)?;
    let new = pair(after)?;
    if old.code == new.code {
        return Some(());
    }
    for (widget, field) in [new.provider, new.consumer] {
        let added = &after["widgets"][widget];
        let row = &added["fields"][field];
        differences.push(PortableUpdateDifference::Field {
            page: after["name"].as_str()?.to_owned(),
            widget: added["name"].as_str()?.to_owned(),
            name: row["name"].as_str()?.to_owned(),
            before: Some(
                before["widgets"][widget]["fields"][field]["value"]
                    .as_str()?
                    .to_owned(),
            ),
            after: row["value"].as_str()?.to_owned(),
        });
    }
    Some(())
}

fn replace(page: &mut Value, provider: (usize, usize), consumer: (usize, usize), code: &str) {
    page["widgets"][provider.0]["fields"][provider.1]["value"] = json!(code);
    page["widgets"][consumer.0]["fields"][consumer.1]["value"] = json!(format!("{code}{CHANNEL}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Value {
        let widget = |name, x, field, value| {
            json!({"type":"svggraph", "name":name, "x":x, "y":"0", "width":"18", "height":"4",
            "view_mode":"0", "fields":[
                {"type":"0","name":"ds.0.dataset_type","value":"0"},
                {"type":"4","name":"ds.0.itemids.0","value":"100"},
                {"type":"4","name":"ds.0.itemids.1","value":"101"},
                {"type":"1","name":"ds.0.color.0","value":"FF0000"},
                {"type":"1","name":"ds.0.color.1","value":"00A0FF"},
                {"type":"1","name":field,"value":value}
            ]})
        };
        json!({"name":"Transferred", "display_period":"0", "widgets":[
            widget("Provider","0",PROVIDER,"ABCDE"),
            widget("Consumer","18",CONSUMER,"ABCDE._timeperiod"),
        ]})
    }

    #[test]
    fn collision_rewrites_only_the_provider_and_consumer_and_keeps_repeat_identity() {
        let before = page();
        let mut candidate = before.clone();
        assert_eq!(
            resolve_collision(&mut candidate, &BTreeSet::from(["ZAAAA"])),
            Some(())
        );
        assert_eq!(candidate, before);

        assert_eq!(
            resolve_collision(&mut candidate, &BTreeSet::from(["ABCDE", "ZAAAA"])),
            Some(())
        );
        let mut expected = before.clone();
        expected["widgets"][0]["fields"][5]["value"] = json!("ZAAAB");
        expected["widgets"][1]["fields"][5]["value"] = json!("ZAAAB._timeperiod");
        assert_eq!(candidate, expected);
        assert_eq!(comparable(&before), comparable(&candidate));
    }

    #[test]
    fn rejects_ambiguous_or_unrecognized_time_period_links() {
        assert!(pair(&page()).is_some());
        for wrong_value in [
            "OTHER._timeperiod",
            "DASHBOARD._timeperiod",
            "ABCDE._hostid",
            "ABCDE",
        ] {
            let mut invalid = page();
            invalid["widgets"][1]["fields"][5]["value"] = json!(wrong_value);
            assert!(pair(&invalid).is_none());
        }
        let mut invalid = page();
        invalid["widgets"][1]["fields"][5]["name"] = json!("hostid._reference");
        assert!(pair(&invalid).is_none());
        invalid["widgets"][1]["fields"][5] = invalid["widgets"][0]["fields"][5].clone();
        assert!(pair(&invalid).is_none());
        let mut invalid = page();
        invalid["widgets"][0]["fields"][5]["type"] = json!("4");
        assert!(pair(&invalid).is_none());
    }

    #[test]
    fn fingerprints_bind_target_ids_fields_and_references() {
        let mut existing = page();
        existing["dashboard_pageid"] = json!("2");
        existing["widgets"][0]["widgetid"] = json!("4");
        existing["widgets"][1]["widgetid"] = json!("5");
        let mut added = page();
        assert_eq!(
            resolve_collision(&mut added, &BTreeSet::from(["ABCDE"])),
            Some(())
        );
        added["dashboard_pageid"] = json!("3");
        added["widgets"][0]["widgetid"] = json!("6");
        added["widgets"][1]["widgetid"] = json!("7");
        let raw = json!({
            "dashboardid":"10","name":"Target","display_period":"30","auto_start":"1",
            "userid":"9","private":"1","users":[],"userGroups":[],"pages":[existing,added]
        });
        let readback = super::super::PortableUpdateReadback::AddedReferencePage {
            page: 1,
            page_count: 2,
        };
        let fingerprint = |raw: Value| {
            let snapshot = crate::VersionedDashboardSnapshot::from_adapter_raw(
                "connection".to_owned(),
                "8.0.0".parse().ok()?,
                raw,
            )
            .ok()?;
            readback.fingerprint(&snapshot)
        };
        let expected = fingerprint(raw.clone());
        assert!(expected.is_some());
        let mut allocated = raw.clone();
        allocated["pages"][1]["dashboard_pageid"] = json!("8");
        allocated["pages"][1]["widgets"][0]["widgetid"] = json!("20");
        let Some(fields) = allocated["pages"][1]["widgets"][1]["fields"].as_array_mut() else {
            panic!("Missing fixture fields");
        };
        fields.reverse();
        assert_eq!(fingerprint(allocated), expected);
        let mut reused = raw.clone();
        reused["pages"][1]["widgets"][0]["widgetid"] = json!("4");
        assert!(fingerprint(reused).is_none());
        let mut modified = raw.clone();
        modified["pages"][0]["widgets"][0]["fields"][3]["value"] = json!("FF00FF");
        assert_ne!(fingerprint(modified), expected);
        let mut duplicate = raw;
        duplicate["pages"][1]["widgets"][0]["fields"][5]["value"] = json!("ABCDE");
        duplicate["pages"][1]["widgets"][1]["fields"][5]["value"] = json!("ABCDE._timeperiod");
        assert!(fingerprint(duplicate).is_none());
    }
}
