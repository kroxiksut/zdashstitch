// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::{
    LinkedGraphPage, PortableUpdateDifference, PortableUpdateReadback, VerifiedPortableUpdate,
    field_differences, graph_8_0,
};
use crate::create::{CreateRejection, CreateRejectionCode, shape};
use crate::{DashboardAccessState, ReadWriteGateway, VersionedDashboardSnapshot};
use graph_8_0::ordinary_linked::{
    ITEM_CHANNEL, ITEM_SOURCE, PERIOD_CHANNEL, REFERENCE, TIME_PERIOD, is_reference_field,
    linked_item_dataset, validate_links,
};

const CONTRACT: &str = "update_portable_ordinary_linked_graph_8_0_0";

pub(super) fn fingerprint(snapshot: &VersionedDashboardSnapshot) -> Option<String> {
    let raw = snapshot.raw_api_document();
    DashboardAccessState::read(raw)?;
    graph_8_0::unique_composition_ids(raw)?;
    validate_links(raw)?;
    // Include every reference together with its page and widget IDs. Keep this
    // observation stable for journal entries recorded by the earlier contract.
    snapshot
        .fingerprint_with_canonical_order(b"zdashstitch-ordinary-linked-graph-update-v1\0")
        .ok()
}

fn ordinary_rows_and_links(fields: &[Value]) -> (Vec<Value>, Vec<&Value>) {
    let (links, rows): (Vec<_>, Vec<_>) =
        fields.iter().partition(|field| is_reference_field(field));
    (rows.into_iter().cloned().collect(), links)
}

struct Mutation<'a> {
    page: usize,
    widget: usize,
    before: &'a Value,
    proposed: &'a Value,
    proofs: Vec<GraphProof<'a>>,
}

struct GraphProof<'a> {
    widget: &'a Value,
    previous_items: Vec<String>,
    proposed_rows: Vec<Value>,
}

impl<'a> GraphProof<'a> {
    fn new(before: &[Value], widget: &'a Value, proposed_rows: Vec<Value>) -> Option<Self> {
        let previous_items = graph_8_0::ordinary_explicit_item_ids(before)?;
        graph_8_0::ordinary_explicit_item_ids(&proposed_rows)?;
        Some(Self {
            widget,
            previous_items,
            proposed_rows,
        })
    }
}

fn linked_provider<'a>(widgets: &'a [Value], source: &Value, channel: &str) -> Option<&'a Value> {
    let code = source["value"].as_str()?.strip_suffix(channel)?;
    widgets.iter().find(|widget| {
        widget["type"] == "svggraph"
            && super::text(widget.get("view_mode")).as_deref() == Some("0")
            && widget["fields"].as_array().is_some_and(|fields| {
                fields
                    .iter()
                    .any(|field| field["name"] == REFERENCE && field["value"] == code)
                    && fields
                        .iter()
                        .all(|field| !is_reference_field(field) || field["name"] == REFERENCE)
            })
    })
}

fn linked_source_edits<'a>(
    before: &[Value],
    after: &[Value],
    widgets_before: &'a [Value],
    widgets_after: &'a [Value],
) -> Option<Vec<GraphProof<'a>>> {
    linked_item_dataset(before)?;
    linked_item_dataset(after)?;
    let unchanged =
        |field: &&Value| !matches!(field["name"].as_str(), Some(ITEM_SOURCE | TIME_PERIOD));
    if !before
        .iter()
        .filter(unchanged)
        .eq(after.iter().filter(unchanged))
    {
        return None;
    }
    let mut proofs = Vec::new();
    for (field, channel) in [(ITEM_SOURCE, ITEM_CHANNEL), (TIME_PERIOD, PERIOD_CHANNEL)] {
        let old_source = before.iter().find(|row| row["name"] == field);
        let new_source = after.iter().find(|row| row["name"] == field);
        if old_source == new_source {
            continue;
        }
        let old_provider = linked_provider(widgets_before, old_source?, channel)?;
        let new_provider = linked_provider(widgets_after, new_source?, channel)?;
        let (old_rows, _) = ordinary_rows_and_links(old_provider["fields"].as_array()?);
        let (new_rows, _) = ordinary_rows_and_links(new_provider["fields"].as_array()?);
        proofs.push(GraphProof::new(&old_rows, new_provider, new_rows)?);
    }
    (!proofs.is_empty()).then_some(proofs)
}

fn changed_graphs<'a>(
    target: &'a Value,
    proposed: &'a Value,
    links: &[LinkedGraphPage],
) -> Option<Vec<Mutation<'a>>> {
    let pages = target["pages"].as_array()?;
    let draft_pages = proposed["pages"].as_array()?;
    if pages.len() != links.len()
        || pages.len() != draft_pages.len()
        || links.iter().map(|page| page.widgetids.len()).sum::<usize>() < 2
        || target["name"] != proposed["name"]
        || graph_8_0::dashboard_rotation(target) != graph_8_0::dashboard_rotation(proposed)
    {
        return None;
    }
    validate_links(target)?;
    validate_links(proposed)?;

    let mut changes = Vec::new();
    for (page, ((current, desired), link)) in pages.iter().zip(draft_pages).zip(links).enumerate() {
        if current["dashboard_pageid"] != link.pageid
            || current["name"] != desired["name"]
            || current["display_period"] != desired["display_period"]
        {
            return None;
        }
        let current = current["widgets"].as_array()?;
        let desired = desired["widgets"].as_array()?;
        if current.len() != desired.len() || desired.len() != link.widgetids.len() {
            return None;
        }
        let mut intended: BTreeMap<_, _> = link
            .widgetids
            .iter()
            .map(String::as_str)
            .zip(desired)
            .collect();
        for (widget, old) in current.iter().enumerate() {
            let id = old["widgetid"].as_str()?;
            let new = intended.remove(id)?;
            let mut attributes = old.clone();
            attributes.as_object_mut()?.remove("widgetid")?;
            let mut old_fields = attributes.as_object_mut()?.remove("fields")?;
            let mut desired_attributes = new.clone();
            let mut new_fields = desired_attributes.as_object_mut()?.remove("fields")?;
            let old_fields = old_fields.as_array_mut()?;
            let new_fields = new_fields.as_array_mut()?;
            old_fields.sort_by_cached_key(Value::to_string);
            new_fields.sort_by_cached_key(Value::to_string);
            if attributes == desired_attributes && old_fields == new_fields {
                continue;
            }
            attributes["name"] = desired_attributes["name"].clone();
            if attributes != desired_attributes
                || old["type"] != "svggraph"
                || old_fields == new_fields
            {
                return None;
            }
            let (previous_rows, old_links) = ordinary_rows_and_links(old_fields);
            let (proposed_rows, new_links) = ordinary_rows_and_links(new_fields);
            let proofs = if old_links == new_links {
                vec![GraphProof::new(&previous_rows, new, proposed_rows)?]
            } else if old["name"] == new["name"]
                && super::text(old.get("view_mode")).as_deref() == Some("0")
            {
                linked_source_edits(old_fields, new_fields, current, desired)?
            } else {
                return None;
            };
            changes.push(Mutation {
                page,
                widget,
                before: old,
                proposed: new,
                proofs,
            });
        }
    }
    (!changes.is_empty()).then_some(changes)
}

impl ReadWriteGateway {
    /// Attempt ordinary Graph row edits and/or same-page source rebindings on a fully
    /// mapped deployment. Other shapes use their existing adapter contracts.
    pub async fn verify_eight_zero_ordinary_linked_graph_update(
        &self,
        target: &VersionedDashboardSnapshot,
        desired: &Value,
        links: &[LinkedGraphPage],
        local_fingerprint: &str,
    ) -> Result<Option<VerifiedPortableUpdate>, CreateRejection> {
        target.check_portable_update_scope()?;
        let raw = target.raw_api_document();
        let Some(changes) = changed_graphs(raw, desired, links) else {
            return Ok(None);
        };
        let unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified).with("contract", CONTRACT)
        };
        if !graph_8_0::exact_version(target.server_version())
            || DashboardAccessState::read(raw)
                .is_none_or(|access| access.owner != self.reader().identity().account_userid())
            || graph_8_0::unique_composition_ids(raw).is_none()
            || !self
                .portable_target_is_editable(target.dashboard_id())
                .await
        {
            return Err(unverified());
        }
        let pages = raw["pages"].as_array().ok_or_else(unverified)?;
        let name = raw["name"].as_str().ok_or_else(unverified)?;
        let mut payload_pages: Vec<_> = pages
            .iter()
            .map(|page| json!({"dashboard_pageid": page["dashboard_pageid"]}))
            .collect();
        let mut previous_items = BTreeSet::new();
        let mut graphs = Vec::new();
        let mut verified_widgets = BTreeSet::new();
        let mut differences = Vec::new();
        let mut expected = raw.clone();
        for change in changes {
            let old_page = &pages[change.page];
            for proof in change.proofs {
                previous_items.extend(proof.previous_items);
                let mut proof_widget = proof.widget.clone();
                proof_widget["fields"] = json!(proof.proposed_rows);
                let standalone = json!({
                    "name": name, "display_period": "30", "auto_start": "1",
                    "pages": [{"name": old_page["name"], "display_period": "0", "widgets": [proof_widget]}]
                });
                if !verified_widgets.insert(standalone.to_string()) {
                    continue;
                }
                let graph = self
                    .verify_eight_zero_portable_graph_create(
                        &standalone,
                        target.connection_id(),
                        local_fingerprint,
                        name,
                    )
                    .await?;
                if !matches!(
                    graph.scoped_graph.as_ref().and_then(
                        |source| source.portable_update_sources(proof.proposed_rows.len())
                    ),
                    Some(graph_8_0::PortableUpdateSources::Ordinary)
                ) {
                    return Err(unverified());
                }
                graphs.push(graph);
            }

            let payload_page = &mut payload_pages[change.page];
            if payload_page.get("widgets").is_none() {
                let widgets: Vec<_> = old_page["widgets"]
                    .as_array()
                    .ok_or_else(unverified)?
                    .iter()
                    .map(|widget| json!({"widgetid": widget["widgetid"]}))
                    .collect();
                payload_page["widgets"] = json!(widgets);
            }
            let payload_widget = &mut payload_page["widgets"][change.widget];
            let expected_widget = &mut expected["pages"][change.page]["widgets"][change.widget];
            payload_widget["fields"] = change.proposed["fields"].clone();
            expected_widget["fields"] = change.proposed["fields"].clone();
            if change.before["name"] != change.proposed["name"] {
                payload_widget["name"] = change.proposed["name"].clone();
                expected_widget["name"] = change.proposed["name"].clone();
                differences.push(PortableUpdateDifference::Name {
                    object: "widget",
                    before: change.before["name"]
                        .as_str()
                        .ok_or_else(unverified)?
                        .to_owned(),
                    after: change.proposed["name"]
                        .as_str()
                        .ok_or_else(unverified)?
                        .to_owned(),
                });
            }
            field_differences(
                &mut differences,
                change.before,
                change.proposed,
                old_page["name"].as_str().ok_or_else(unverified)?,
            )
            .ok_or_else(unverified)?;
        }
        let previous = graph_8_0::GraphEvidence::ordinary_update_items(
            self,
            previous_items.into_iter().collect(),
        )
        .await
        .ok_or_else(unverified)?;
        let candidate = VersionedDashboardSnapshot::from_adapter_raw(
            target.connection_id().to_owned(),
            target.server_version().clone(),
            expected,
        )
        .map_err(|_| shape("target"))?;
        let readback = PortableUpdateReadback::UpdatedOrdinaryLinkedGraph;
        let expected = readback.fingerprint(&candidate).ok_or_else(unverified)?;
        Ok(Some(VerifiedPortableUpdate {
            target: target.clone(),
            graphs,
            params: json!({"dashboardid": target.dashboard_id(), "pages": payload_pages}),
            expected,
            readback,
            differences,
            repeats_append: false,
            access: None,
            previous_mixed_sources: Some(previous),
            fixed_clock_append: None,
        }))
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn changed_graph<'a>(
        target: &'a Value,
        proposed: &'a Value,
        links: &[LinkedGraphPage],
    ) -> Option<Mutation<'a>> {
        let [change]: [_; 1] = changed_graphs(target, proposed, links)?.try_into().ok()?;
        Some(change)
    }

    fn fixture() -> (Value, Value, Vec<LinkedGraphPage>) {
        let graph = json!({
            "widgetid":"308","type":"svggraph","name":"Rows","x":"0","y":"0","width":"18","height":"4",
            "view_mode":"0","fields":[
                {"type":"0","name":"ds.0.dataset_type","value":"0"},
                {"type":"4","name":"ds.0.itemids.0","value":"51"},
                {"type":"1","name":"ds.0.color.0","value":"123456"}
            ]
        });
        let mut provider = graph.clone();
        provider["widgetid"] = json!("305");
        provider["x"] = json!("18");
        provider["fields"]
            .as_array_mut()
            .expect("fields")
            .push(json!({"type":"1","name":"reference","value":"ABCDE"}));
        let clock = json!({
            "widgetid":"306","type":"clock","name":"Clock","x":"0","y":"0","width":"9","height":"4",
            "view_mode":"0","fields":[{"type":"0","name":"clock_type","value":"1"}]
        });
        let target = json!({
            "dashboardid":"200","name":"Dashboard","display_period":"30","auto_start":"1",
            "userid":"3","private":"1","users":[{"userid":"90","permission":"2"}],
            "userGroups":[{"usrgrpid":"91","permission":"3"}],"pages":[
                {"dashboard_pageid":"301","name":"Clock","display_period":"60","widgets":[clock]},
                {"dashboard_pageid":"302","name":"Graphs","display_period":"0","widgets":[provider,graph]}
            ]
        });
        let mut desired = target.clone();
        for page in desired["pages"].as_array_mut().expect("pages") {
            for widget in page["widgets"].as_array_mut().expect("widgets") {
                widget.as_object_mut().expect("widget").remove("widgetid");
            }
        }
        desired["pages"][1]["widgets"][1]["fields"][1]["value"] = json!("52");
        desired["pages"][1]["widgets"]
            .as_array_mut()
            .expect("widgets")
            .swap(0, 1);
        let links = vec![
            LinkedGraphPage {
                pageid: "301".into(),
                widgetids: vec!["306".into()],
            },
            LinkedGraphPage {
                pageid: "302".into(),
                widgetids: vec!["308".into(), "305".into()],
            },
        ];
        (target, desired, links)
    }

    #[test]
    fn refuses_changes_to_other_widgets_or_the_page_geometry() {
        let (target, desired, mut links) = fixture();
        let change =
            changed_graph(&target, &desired, &links).expect("only the ordinary Graph changed");
        assert_eq!((change.page, change.widget), (1, 1));
        for key in ["name", "display_period"] {
            let mut changed = desired.clone();
            changed["pages"][0][key] = json!("90");
            assert!(changed_graph(&target, &changed, &links).is_none());
        }
        for (page, widget, key, value) in [
            (1, 0, "x", json!("1")),
            (1, 1, "name", json!("Other title")),
            (1, 1, "fields", json!([])),
            (0, 0, "width", json!("20")),
        ] {
            let mut changed = desired.clone();
            changed["pages"][page]["widgets"][widget][key] = value;
            assert!(changed_graph(&target, &changed, &links).is_none());
        }
        links[1].widgetids.swap(0, 1);
        assert!(changed_graph(&target, &desired, &links).is_none());
    }

    #[test]
    fn verifies_every_ordinary_graph_in_a_row_update() {
        let (target, mut desired, links) = fixture();
        desired["pages"][1]["widgets"][1]["fields"][1]["value"] = json!("53");
        let changes = changed_graphs(&target, &desired, &links).expect("two ordinary Graph edits");
        let changes: Vec<_> = changes
            .iter()
            .map(|change| {
                let [proof] = change.proofs.as_slice() else {
                    panic!("each row edit needs its own proof")
                };
                (
                    change.widget,
                    proof.previous_items.as_slice(),
                    graph_8_0::ordinary_explicit_item_ids(&proof.proposed_rows)
                        .expect("ordinary items"),
                )
            })
            .collect();
        assert_eq!(
            changes,
            [
                (0, &["51".into()][..], vec!["53".to_owned()]),
                (1, &["51".into()][..], vec!["52".to_owned()])
            ]
        );
        desired["pages"][1]["widgets"][1]["fields"][1]["name"] = json!("ds.0.itemids.1");
        assert!(changed_graphs(&target, &desired, &links).is_none());
    }

    #[test]
    fn keeps_unchanged_item_and_clock_but_rejects_an_item_change() {
        let (mut target, mut desired, links) = fixture();
        let item = json!({
            "widgetid":"305","type":"item","name":"Memory","x":"18","y":"0",
            "width":"18","height":"4","view_mode":"0",
            "fields":[{"type":"4","name":"itemid.0","value":"99"}]
        });
        target["pages"][1]["widgets"][0] = item.clone();
        let mut wanted = item;
        wanted.as_object_mut().expect("item").remove("widgetid");
        desired["pages"][1]["widgets"][1] = wanted;
        let change = changed_graph(&target, &desired, &links).expect("only graph changed");
        assert_eq!((change.page, change.widget), (1, 1));
        desired["pages"][1]["widgets"][1]["fields"][0]["value"] = json!("100");
        assert!(changed_graph(&target, &desired, &links).is_none());
    }

    #[test]
    fn validates_source_and_period_links_even_in_unchanged_widgets() {
        let (mut target, mut desired, links) = fixture();
        let provider = json!({"type":"1","name":"reference","value":"ABCDE"});
        let consumer = json!([
            {"type":"0","name":"ds.0.dataset_type","value":"0"},
            {"type":"1","name":"ds.0.color.0","value":"321321"},
            {"type":"1","name":"ds.0.itemids.0._reference","value":"ABCDE._itemid"},
            {"type":"1","name":"time_period._reference","value":"ABCDE._timeperiod"}
        ]);
        for (document, (from, to)) in [(&mut target, (1, 0)), (&mut desired, (0, 1))] {
            document["pages"][1]["widgets"][from]["fields"]
                .as_array_mut()
                .expect("provider fields")
                .push(provider.clone());
            document["pages"][1]["widgets"][to]["fields"] = consumer.clone();
        }
        assert!(changed_graph(&target, &desired, &links).is_some());

        let mut rewired = desired.clone();
        rewired["pages"][1]["widgets"][0]["fields"][3]["value"] = json!("OTHER");
        assert!(changed_graph(&target, &rewired, &links).is_none());

        for (index, key, value) in [
            (2, "value", json!("ABCDE._hostid")),
            (2, "name", json!("ds.1.itemids.0._reference")),
            (3, "value", json!("OTHER._timeperiod")),
            (3, "value", json!("DASHBOARD._timeperiod")),
            (3, "type", json!("0")),
        ] {
            let mut invalid = target.clone();
            invalid["pages"][1]["widgets"][0]["fields"][index][key] = value;
            assert!(validate_links(&invalid).is_none());
        }
        for (additional, cyclic) in [
            (provider, false),
            (consumer[3].clone(), false),
            (json!({"type":"1","name":"reference","value":"OTHER"}), true),
        ] {
            let mut invalid = target.clone();
            invalid["pages"][1]["widgets"][0]["fields"]
                .as_array_mut()
                .expect("consumer fields")
                .push(additional);
            if cyclic {
                invalid["pages"][1]["widgets"][1]["fields"]
                    .as_array_mut()
                    .expect("provider fields")
                    .push(json!({"type":"1","name":"time_period._reference","value":"OTHER._timeperiod"}));
            }
            assert!(validate_links(&invalid).is_none());
        }
        let mut across_pages = target.clone();
        let provider = across_pages["pages"][1]["widgets"]
            .as_array_mut()
            .expect("widgets")
            .pop()
            .expect("provider");
        across_pages["pages"][0]["widgets"]
            .as_array_mut()
            .expect("widgets")
            .push(provider);
        assert!(validate_links(&across_pages).is_none());
    }

    #[test]
    fn retargets_one_item_edge_between_ordinary_graphs_on_the_same_page() {
        let (mut current, mut proposed, mut links) = fixture();
        let consumer = json!([
            {"type":"0","name":"ds.0.dataset_type","value":"0"},
            {"type":"1","name":"ds.0.color.0","value":"321321"},
            {"type":"1","name": ITEM_SOURCE,"value":"ABCDE._itemid"},
            {"type":"1","name": TIME_PERIOD,"value":"ABCDE._timeperiod"}
        ]);
        current["pages"][1]["widgets"][1]["fields"] = consumer.clone();
        proposed["pages"][1]["widgets"][0]["fields"] = consumer;
        proposed["pages"][1]["widgets"][0]["fields"][2]["value"] = json!("OTHER._itemid");
        let mut provider = current["pages"][1]["widgets"][0].clone();
        provider["x"] = json!("36");
        provider["widgetid"] = json!("309");
        provider["fields"][1]["value"] = json!("53");
        provider["fields"][3]["value"] = json!("OTHER");
        current["pages"][1]["widgets"]
            .as_array_mut()
            .expect("widgets")
            .push(provider.clone());
        provider.as_object_mut().expect("widget").remove("widgetid");
        proposed["pages"][1]["widgets"]
            .as_array_mut()
            .expect("widgets")
            .push(provider);
        links[1].widgetids.push("309".into());
        let edit = changed_graph(&current, &proposed, &links).expect("ordinary providers");
        assert_eq!(edit.proofs[0].previous_items, ["51"]);
        assert_eq!(
            graph_8_0::ordinary_explicit_item_ids(&edit.proofs[0].proposed_rows),
            Some(vec!["53".into()])
        );

        let mut both = proposed.clone();
        both["pages"][1]["widgets"][0]["fields"][3]["value"] = json!("OTHER._timeperiod");
        both["pages"][1]["widgets"][2]["fields"][1]["value"] = json!("54");
        let edits = changed_graphs(&current, &both, &links).expect("row edit and both links");
        assert_eq!(edits.len(), 2);
        assert_eq!(edits[0].proofs.len(), 2);
        assert_eq!(edits[1].before["widgetid"], "309");
        assert_eq!(edits[1].proofs[0].previous_items, ["53"]);
        assert_eq!(
            graph_8_0::ordinary_explicit_item_ids(&edits[0].proofs[1].proposed_rows),
            Some(vec!["54".into()])
        );

        for (index, key, value) in [
            (1, "value", "123456"),
            (2, "value", "OTHER._itemids"),
            (2, "value", "FOREN._itemid"),
            (2, "name", "ds.0.itemids.1._reference"),
            (2, "type", "4"),
            (3, "value", "OTHER._itemid"),
            (3, "value", "FOREN._timeperiod"),
        ] {
            let mut invalid = proposed.clone();
            invalid["pages"][1]["widgets"][0]["fields"][index][key] = json!(value);
            assert!(
                changed_graph(&current, &invalid, &links).is_none(),
                "{index} {key} {value}"
            );
        }

        let non_ordinary = json!({"type":"0","name":"ds.0.dataset_type","value":"1"});
        current["pages"][1]["widgets"][2]["fields"][0] = non_ordinary.clone();
        proposed["pages"][1]["widgets"][2]["fields"][0] = non_ordinary;
        assert!(changed_graph(&current, &proposed, &links).is_none());
    }

    #[test]
    fn readback_checks_ids_acl_links_and_page_order() {
        let (target, _, _) = fixture();
        let observe = |raw| {
            let snapshot = VersionedDashboardSnapshot::from_adapter_raw(
                "fixture".into(),
                "8.0.0".parse().expect("version"),
                raw,
            )
            .expect("snapshot");
            PortableUpdateReadback::UpdatedOrdinaryLinkedGraph.fingerprint(&snapshot)
        };
        let expected = observe(target.clone()).expect("full fingerprint");
        let mut reordered = target.clone();
        reordered["pages"][1]["widgets"]
            .as_array_mut()
            .expect("widgets")
            .reverse();
        reordered["pages"][1]["widgets"][0]["fields"]
            .as_array_mut()
            .expect("fields")
            .reverse();
        assert_eq!(observe(reordered), Some(expected.clone()));
        for key in ["userid", "private", "users", "userGroups"] {
            let mut changed = target.clone();
            changed[key] = if matches!(key, "users" | "userGroups") {
                json!([])
            } else {
                json!("0")
            };
            assert_ne!(observe(changed).as_deref(), Some(expected.as_str()));
        }
        let mut changed = target.clone();
        changed["pages"][1]["widgets"][0]["fields"][3]["value"] = json!("FGHIJ");
        assert_ne!(observe(changed).as_deref(), Some(expected.as_str()));
        let mut changed = target.clone();
        changed["pages"].as_array_mut().expect("pages").reverse();
        assert_ne!(observe(changed).as_deref(), Some(expected.as_str()));
    }
}
