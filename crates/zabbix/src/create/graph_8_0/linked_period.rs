// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;

use serde_json::{Value, json};
use zdashstitch_core::formats::DashboardRotation;

use super::{
    GraphCreateRole, GraphEvidence, GraphInputs, GraphSources, Inputs, ReadWriteGateway,
    allowed_readback_dashboard_keys, dashboard_rotation, explicit_dataset_item_ids, field_value,
    patterns::{self, PatternInputs, PatternSpec},
    same_item_definition, split_graph_documents, uint, unique_composition_ids, widget_fields,
    widget_fields_with_period,
};
use crate::create::portable_update::reference_page::period_link;
use crate::{ReadMethod, ReadOnlyGateway, Result, is_zabbix_id};

pub(in crate::create) const CONTRACT: &str = "create_copied_graph_period_patterns_and_clock_8_0_0";

/// The selected live instance and portable identity carried into verification.
#[derive(Clone, Eq, PartialEq)]
pub struct ConfirmedGraphLldRow {
    pub itemid: String,
    pub hostid: String,
    pub key: String,
    pub parent_itemid: String,
    pub template_uuid: String,
    pub prototype_uuid: String,
}

impl ConfirmedGraphLldRow {
    async fn matches(&self, reader: &ReadOnlyGateway, inputs: &Inputs) -> Result<bool> {
        if !inputs
            .items
            .iter()
            .filter(|item| uint(&item["flags"]) == Some(4))
            .zip(&inputs.discovered_origins)
            .any(|(item, (template, prototype))| {
                item["itemid"] == self.itemid
                    && item["hostid"] == self.hostid
                    && item["key_"] == self.key
                    && template == &self.template_uuid
                    && prototype == &self.prototype_uuid
                    && item["discoveryData"]["parent_itemid"] == self.parent_itemid
            })
        {
            return Ok(false);
        }
        let rows = reader
            .read_inventory_rows(
                ReadMethod::ItemPrototypeGet,
                json!({
                    "itemids": [&self.parent_itemid],
                    "output": ["itemid", "hostid", "status", "discover"]
                }),
            )
            .await?;
        Ok(matches!(rows.as_slice(), [parent]
            if parent["itemid"] == self.parent_itemid && parent["hostid"] == self.hostid
                && uint(&parent["status"]) == Some(0) && uint(&parent["discover"]) == Some(0)))
    }
}

#[derive(Eq, PartialEq)]
pub(super) struct Sources {
    explicit: Vec<String>,
    masks: Vec<PatternSpec>,
    clock_period: u32,
    lld_rows: Vec<ConfirmedGraphLldRow>,
}

impl Sources {
    fn is_overlaid_clock(&self) -> bool {
        self.clock_period == 60 && matches!(self.masks.as_slice(), [spec] if spec.has_overlays())
    }

    pub(super) fn is_growth_proposal(&self) -> bool {
        self.explicit.len() == 3 && self.is_overlaid_clock()
    }

    pub(super) fn from_document(
        document: &Value,
        widgets: &[Value],
        readback: bool,
    ) -> Option<Self> {
        if dashboard_rotation(document)? != DashboardRotation::LEGACY_DEFAULT {
            return None;
        }
        if readback {
            if !allowed_readback_dashboard_keys(document)
                || document
                    .get("uuid")
                    .is_some_and(|uuid| uuid.as_str() != Some(""))
            {
                return None;
            }
            unique_composition_ids(document)?;
        }
        let [page, clock_page] = document["pages"].as_array()?.as_slice() else {
            return None;
        };
        let [provider, consumer, clock] = widgets else {
            return None;
        };
        if clock_page["widgets"].as_array()?.len() != 1 {
            return None;
        }
        let clock_period = uint(&clock_page["display_period"])?;
        if !matches!(clock_period, 0 | 60) {
            return None;
        }
        let clock = widget_fields_with_period(clock, readback, "clock", clock_period)?;
        if clock.len() != 1 || uint(field_value(clock, "clock_type", 0)?) != Some(1) {
            return None;
        }

        let link = period_link(page)?;
        if !link.code.bytes().all(|byte| byte.is_ascii_uppercase())
            || (link.provider.0, link.consumer.0) != (0, 1)
            || [provider, consumer].into_iter().any(|graph| {
                graph["pages"][0]["widgets"][0]["name"]
                    .as_str()
                    .is_none_or(|name| name.trim().is_empty())
            })
        {
            return None;
        }
        let mut provider = widget_fields(provider, readback, "svggraph")?.to_vec();
        provider.remove(link.provider.1);
        let explicit = explicit_dataset_item_ids(&provider, 0, 3)?;
        if !(2..=3).contains(&explicit.len())
            || provider.len() != 1 + 2 * explicit.len()
            || explicit.iter().collect::<BTreeSet<_>>().len() != explicit.len()
        {
            return None;
        }

        let mut fields = widget_fields(consumer, readback, "svggraph")?.to_vec();
        fields.remove(link.consumer.1);
        let (second, first): (Vec<_>, Vec<_>) = fields.into_iter().partition(|field| {
            field["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("ds.1."))
        });
        let masks = if second.is_empty() {
            let spec = if first.len() == 5
                || (first.len() == 9 && explicit.len() == 2)
                || (first.len() == 11 && clock_period == 60)
                || (first.len() == 12 && clock_period == 60 && explicit.len() == 3)
            {
                PatternSpec::from_fields(&first, 0)?
            } else {
                return None;
            };
            if uint(field_value(&first, "ds.0.dataset_type", 0)?) != Some(1) {
                return None;
            }
            vec![spec]
        } else if explicit.len() == 2 && clock_period == 0 {
            vec![
                PatternSpec::plain_dataset(&first, 0)?,
                PatternSpec::plain_dataset(&second, 1)?,
            ]
        } else {
            return None;
        };
        masks
            .iter()
            .all(|mask| {
                mask.has_item_wildcard()
                    && (mask.has_exact_hosts(2)
                        || (explicit.len() == 3
                            && clock_period == 60
                            && mask.has_exact_hosts(3)
                            && mask.has_overlays()))
            })
            .then_some(Self {
                explicit,
                masks,
                clock_period,
                lld_rows: Vec::new(),
            })
    }

    pub(super) fn with_lld_rows(mut self, rows: &[ConfirmedGraphLldRow]) -> Option<Self> {
        let max_lld = match self.masks.as_slice() {
            [dataset] if dataset.has_overlays() => 2,
            [_] => 1,
            _ => 0,
        };
        if (self.clock_period == 60 && rows.is_empty())
            || (self.is_growth_proposal() && rows.len() != 2)
            || rows.len() > max_lld
            || rows
                .iter()
                .map(|row| &row.itemid)
                .collect::<BTreeSet<_>>()
                .len()
                != rows.len()
            || rows.iter().any(|row| !self.explicit.contains(&row.itemid))
        {
            return None;
        }
        self.lld_rows = rows.to_vec();
        Some(self)
    }

    pub(super) async fn read_inputs(
        &self,
        client: &ReadWriteGateway,
    ) -> Result<Option<(Inputs, Vec<PatternInputs>)>> {
        let Some(explicit) = self
            .read_explicit_inputs(client, self.lld_rows.len())
            .await?
        else {
            return Ok(None);
        };
        self.validate_inputs(client.reader(), explicit).await
    }

    async fn read_explicit_inputs(
        &self,
        client: &ReadWriteGateway,
        max_discovered: usize,
    ) -> Result<Option<Inputs>> {
        let rows = self.explicit.len();
        client
            .graph_create_inputs_with_discovery_limit(
                &self.explicit,
                GraphCreateRole::SuperAdmin,
                rows..=rows,
                None,
                max_discovered,
            )
            .await
    }

    async fn validate_inputs(
        &self,
        reader: &ReadOnlyGateway,
        explicit: Inputs,
    ) -> Result<Option<(Inputs, Vec<PatternInputs>)>> {
        if explicit.discovered_origins.len() != self.lld_rows.len() {
            return Ok(None);
        }
        for row in &self.lld_rows {
            if !row.matches(reader, &explicit).await? {
                return Ok(None);
            }
        }
        let mut masks = Vec::with_capacity(self.masks.len());
        for spec in &self.masks {
            let Some(mask) = patterns::read_clone_inputs(reader, spec).await? else {
                return Ok(None);
            };
            let host_count = if spec.has_exact_hosts(3) { 3 } else { 2 };
            if !mask.accepts_linked_period_provider(&explicit, host_count) {
                return Ok(None);
            }
            masks.push(mask);
        }
        if let [first, second] = masks.as_slice()
            && !first.accepts_clone_companion(second)
        {
            return Ok(None);
        }
        Ok(Some((explicit, masks)))
    }
}

fn observed_lld_rows(inputs: &Inputs) -> Option<Vec<ConfirmedGraphLldRow>> {
    inputs
        .items
        .iter()
        .filter(|item| uint(&item["flags"]) == Some(4))
        .zip(&inputs.discovered_origins)
        .map(|(item, (template, prototype))| {
            Some(ConfirmedGraphLldRow {
                itemid: item["itemid"].as_str()?.to_owned(),
                hostid: item["hostid"].as_str()?.to_owned(),
                key: item["key_"].as_str()?.to_owned(),
                parent_itemid: item["discoveryData"]["parent_itemid"].as_str()?.to_owned(),
                template_uuid: template.clone(),
                prototype_uuid: prototype.clone(),
            })
        })
        .collect()
}

fn same_series(before: &Value, after: &Value, old: &Sources, new: &Sources) -> bool {
    let lld = |sources: &Sources, item: &Value| {
        sources
            .lld_rows
            .iter()
            .position(|row| item["itemid"] == row.itemid)
    };
    match (lld(old, before), lld(new, after)) {
        (None, None) => same_item_definition(before, after) == Some(true),
        (Some(a), Some(b)) => {
            old.lld_rows[a].template_uuid == new.lld_rows[b].template_uuid
                && old.lld_rows[a].prototype_uuid == new.lld_rows[b].prototype_uuid
                && before["value_type"] == after["value_type"]
                && before["units"] == after["units"]
        }
        _ => false,
    }
}

impl super::ScopedGraphCreate {
    /// Observe the existing sources as well as the confirmed replacements.
    /// Preserve the source definition at each provider row when the live item changes.
    pub(in crate::create) async fn linked_period_update_baseline(
        &self,
        client: &ReadWriteGateway,
        document: &Value,
    ) -> Result<Option<GraphEvidence>> {
        let [
            GraphEvidence {
                sources: GraphSources::LinkedPeriod(new),
                inputs: GraphInputs::LinkedPeriod(after, after_masks),
            },
        ] = self.evidence.as_slice()
        else {
            return Ok(None);
        };
        let Some(old) = split_graph_documents(document)
            .and_then(|widgets| Sources::from_document(document, &widgets, true))
            .filter(|old| {
                old.explicit.len() == 2
                    && old.is_overlaid_clock()
                    && new.is_overlaid_clock()
                    && if new.is_growth_proposal() {
                        new.explicit.starts_with(&old.explicit)
                            && (old.masks == new.masks
                                || old.masks[0].appended_exact_host(&new.masks[0]).is_some())
                    } else {
                        old.masks[0].keeps_problem_selector(&new.masks[0])
                    }
            })
        else {
            return Ok(None);
        };
        let Some(before) = old.read_explicit_inputs(client, 2).await? else {
            return Ok(None);
        };
        let Some(old) = observed_lld_rows(&before).and_then(|rows| old.with_lld_rows(&rows)) else {
            return Ok(None);
        };
        if new.is_growth_proposal()
            && !matches!(old.lld_rows.as_slice(), [existing]
                if new.lld_rows.contains(existing)
                    && new.lld_rows.iter().any(|added| added.itemid == new.explicit[2]
                        && added.hostid != existing.hostid)
                    && matches!((super::item_row(&before, &existing.itemid), super::item_row(after, &new.explicit[2])),
                        (Some(sibling), Some(added)) if same_series(sibling, added, &old, new)))
        {
            return Ok(None);
        }
        if before.roleid != after.roleid
            || !old.explicit.iter().zip(&new.explicit).all(|(from, to)| {
                matches!((super::item_row(&before, from), super::item_row(after, to)),
                    (Some(before), Some(after)) if same_series(before, after, &old, new))
            })
        {
            return Ok(None);
        }
        let Some((before, masks)) = old.validate_inputs(client.reader(), before).await? else {
            return Ok(None);
        };
        if let Some(name) = old.masks[0].appended_exact_host(&new.masks[0]) {
            let Some(added) = new
                .lld_rows
                .iter()
                .find(|row| row.itemid == new.explicit[2])
            else {
                return Ok(None);
            };
            if !masks[0].confirms_linked_period_host_append(&after_masks[0], name, &added.hostid) {
                return Ok(None);
            }
        }
        Ok(Some(GraphEvidence {
            sources: GraphSources::LinkedPeriod(old),
            inputs: GraphInputs::LinkedPeriod(before, masks),
        }))
    }
}

fn sources_from_readback(document: &Value) -> Option<Sources> {
    split_graph_documents(document)
        .and_then(|widgets| Sources::from_document(document, &widgets, true))
}

pub(super) fn fingerprint(document: &Value) -> Option<String> {
    super::super::fingerprint_canonical_content(
        super::super::canonical_content_with_widget_order(document, true)?,
        b"zdashstitch-create-copied-graph-period-patterns-and-clock-8-0-0\0",
    )
}

pub(in crate::create) fn readback_fingerprint(document: &Value) -> Option<String> {
    if uint(&document["private"]) != Some(1)
        || !document["userid"]
            .as_str()
            .is_some_and(|id| is_zabbix_id(id) && !id.starts_with('0'))
        || !document["users"].as_array().is_some_and(Vec::is_empty)
        || !document["userGroups"].as_array().is_some_and(Vec::is_empty)
        || sources_from_readback(document).is_none()
    {
        return None;
    }
    fingerprint(document)
}

#[cfg(test)]
pub(in crate::create) mod tests {
    use super::*;
    use serde_json::json;

    pub(in crate::create) fn document() -> Value {
        let field = |name: &str, ty: u32, value: &str| json!({"name":name,"type":ty.to_string(),"value":value});
        let mut consumer = vec![field("time_period._reference", 1, "ABCDE._timeperiod")];
        for index in 0..=1 {
            for (tail, ty, value) in [
                ("dataset_type", 0, "1"),
                ("hosts.0", 1, "primary"),
                ("hosts.1", 1, "replica"),
                ("items.0", 1, if index == 0 { "CPU *" } else { "Memory *" }),
                ("color", 1, "0033FF"),
            ] {
                consumer.push(field(&format!("ds.{index}.{tail}"), ty, value));
            }
        }
        let provider = vec![
            field("reference", 1, "ABCDE"),
            field("ds.0.dataset_type", 0, "0"),
            field("ds.0.itemids.0", 4, "321"),
            field("ds.0.color.0", 1, "332211"),
            field("ds.0.itemids.1", 4, "322"),
            field("ds.0.color.1", 1, "998877"),
        ];
        let graph = |id, name, x, fields| {
            json!({"widgetid":id,"type":"svggraph",
            "name":name,"x":x,"y":"0","width":"20","height":"5","view_mode":"0","fields":fields})
        };
        json!({"dashboardid":"2","userid":"3","name":"Period source and masks","display_period":"30",
        "auto_start":"1","private":"1","users":[],"userGroups":[],
        "pages":[
            {"dashboard_pageid":"4","name":"Graphs","display_period":"0",
             "widgets":[graph("6","Period source","0",provider),graph("7","Consumer","20",consumer)]},
            {"dashboard_pageid":"5","name":"Clock","display_period":"0",
             "widgets":[{"widgetid":"8","type":"clock","name":"Clock","x":"1","y":"0","width":"15",
             "height":"4","view_mode":"0","fields":[field("clock_type",0,"1")]}]}
        ]})
    }

    #[test]
    fn fingerprints_the_complete_composition_and_ignores_only_field_serialization_order() {
        let document = document();
        let expected = readback_fingerprint(&document);
        assert!(expected.is_some());
        let mut reordered = document.clone();
        reordered["pages"][0]["widgets"][1]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture fields"))
            .reverse();
        assert_eq!(readback_fingerprint(&reordered), expected);
        reordered["pages"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture pages"))
            .reverse();
        assert_ne!(readback_fingerprint(&reordered), expected);
        for (pointer, value) in [
            ("/pages/0/widgets/0/name", json!("Other graph")),
            ("/pages/0/widgets/1/y", json!("2")),
            ("/pages/0/widgets/1/fields/4/value", json!("Other *")),
            ("/pages/0/widgets/0/fields/3/value", json!("224466")),
            ("/pages/1/widgets/0/fields/0/value", json!("2")),
        ] {
            let mut mutated = document.clone();
            *mutated
                .pointer_mut(pointer)
                .unwrap_or_else(|| panic!("fixture path {pointer}")) = value;
            assert_ne!(readback_fingerprint(&mutated), expected, "{pointer}");
        }
    }

    #[test]
    fn rejects_dangling_ambiguous_malformed_or_conflicting_period_sources() {
        let document = document();
        for (pointer, value) in [
            ("/pages/0/widgets/0/fields/0/name", json!("vendor.unknown")),
            ("/pages/0/widgets/0/fields/0/value", json!("DASHBOARD")),
            ("/pages/0/widgets/1/fields/0/type", json!("4")),
            ("/pages/0/widgets/1/fields/0/value", json!("ABCDE._hostid")),
            (
                "/pages/0/widgets/1/fields/0/value",
                json!("DASHBOARD._timeperiod"),
            ),
            ("/pages/0/widgets/1/fields/6/name", json!("reference")),
            ("/pages/0/widgets/1/fields/2/value", json!("pri*")),
            (
                "/pages/0/widgets/1/fields/7/name",
                json!("ds.1.override_hostid"),
            ),
            ("/pages/0/widgets/1/widgetid", json!("6")),
            ("/pages/1/dashboard_pageid", json!("4")),
            ("/pages/1/display_period", json!("60")),
            ("/private", json!("0")),
            ("/users", json!([{"userid":"91","permission":"3"}])),
        ] {
            let mut mutated = document.clone();
            *mutated
                .pointer_mut(pointer)
                .unwrap_or_else(|| panic!("fixture path {pointer}")) = value;
            assert!(readback_fingerprint(&mutated).is_none(), "{pointer}");
        }
    }

    #[test]
    fn one_dataset_admits_two_or_three_explicit_rows_and_only_the_proven_tag_option() {
        let mut single = document();
        single["pages"][0]["widgets"][1]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("consumer fields"))
            .retain(|field| {
                !field["name"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("ds.1.")
            });
        let two = readback_fingerprint(&single);
        assert!(two.is_some());
        let mut clock_duration = single.clone();
        clock_duration["pages"][1]["display_period"] = json!("60");
        let clock_fingerprint = readback_fingerprint(&clock_duration);
        assert!(clock_fingerprint.is_some());
        assert_ne!(clock_fingerprint, two);
        clock_duration["pages"][1]["display_period"] = json!("120");
        assert!(readback_fingerprint(&clock_duration).is_none());

        let mut three = single.clone();
        let provider = three["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("provider fields"));
        provider.extend([
            json!({"name":"ds.0.itemids.2","type":"4","value":"323"}),
            json!({"name":"ds.0.color.2","type":"1","value":"113355"}),
        ]);
        let three_fingerprint = readback_fingerprint(&three);
        assert!(three_fingerprint.is_some());
        assert_ne!(three_fingerprint, two);
        let mut duplicate = three.clone();
        duplicate["pages"][0]["widgets"][0]["fields"][6]["value"] = json!("321");
        assert!(readback_fingerprint(&duplicate).is_none());

        let tags = [
            json!({"name":"ds.0.item_tags_evaltype","type":"0","value":"0"}),
            json!({"name":"ds.0.item_tags.0.tag","type":"1","value":"component"}),
            json!({"name":"ds.0.item_tags.0.operator","type":"0","value":"4"}),
            json!({"name":"ds.0.item_tags.0.value","type":"1","value":""}),
        ];
        for document in [&mut single, &mut three] {
            document["pages"][0]["widgets"][1]["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("consumer fields"))
                .extend(tags.clone());
        }
        let tagged = readback_fingerprint(&single);
        assert!(tagged.is_some());
        assert_ne!(tagged, two);
        assert!(readback_fingerprint(&three).is_none());
        single["pages"][0]["widgets"][1]["fields"][8]["value"] = json!("2");
        assert!(readback_fingerprint(&single).is_none());
    }

    #[test]
    fn the_confirmed_lld_row_must_be_one_of_the_provider_items_of_a_single_mask_dataset() {
        let mut document = document();
        let row = ConfirmedGraphLldRow {
            itemid: "321".into(),
            hostid: "324".into(),
            key: "period.discovered[instance]".into(),
            parent_itemid: "325".into(),
            template_uuid: "a".repeat(32),
            prototype_uuid: "b".repeat(32),
        };
        fn source(wire: &Value) -> Option<Sources> {
            Sources::from_document(wire, &split_graph_documents(wire)?, true)
        }
        assert!(
            source(&document)
                .and_then(|sources| sources.with_lld_rows(std::slice::from_ref(&row)))
                .is_none()
        );
        document["pages"][0]["widgets"][1]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("consumer fields"))
            .retain(|field| {
                !field["name"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("ds.1.")
            });
        assert!(
            source(&document)
                .and_then(|sources| sources.with_lld_rows(std::slice::from_ref(&row)))
                .is_some()
        );
        document["pages"][1]["display_period"] = json!("60");
        assert!(
            source(&document)
                .and_then(|sources| sources.with_lld_rows(&[]))
                .is_none()
        );
        assert!(
            source(&document)
                .and_then(|sources| sources.with_lld_rows(std::slice::from_ref(&row)))
                .is_some()
        );
        document["pages"][0]["widgets"][0]["fields"][2]["value"] = json!("326");
        assert!(
            source(&document)
                .and_then(|sources| sources.with_lld_rows(std::slice::from_ref(&row)))
                .is_none()
        );
    }

    #[test]
    fn reads_back_the_combined_overlays_only_with_the_observed_dataset_and_clock_period() {
        let mut source = document();
        let fields = source["pages"][0]["widgets"][1]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("consumer fields"));
        fields.truncate(6);
        fields.extend([
            json!({"name":"or.0.hosts.0","type":"1","value":"*"}),
            json!({"name":"or.0.items.0","type":"1","value":"CPU *"}),
            json!({"name":"or.0.invert_values","type":"0","value":"1"}),
            json!({"name":"show_problems","type":"0","value":"1"}),
            json!({"name":"graph_item_problems","type":"0","value":"1"}),
            json!({"name":"problemhosts.0","type":"1","value":"replica"}),
        ]);
        source["pages"][1]["display_period"] = json!("60");
        let fingerprint = readback_fingerprint(&source);
        assert!(fingerprint.is_some());
        let lld = |id: &str, host: &str, lineage: &str| ConfirmedGraphLldRow {
            itemid: id.into(),
            hostid: host.into(),
            key: format!("synthetic[{lineage}]"),
            parent_itemid: format!("{id}0"),
            template_uuid: "a".repeat(32),
            prototype_uuid: lineage.repeat(32),
        };
        let lld_rows = [lld("321", "10", "b"), lld("322", "11", "c")];
        let bind = |rows: &[ConfirmedGraphLldRow]| {
            Sources::from_document(&source, &split_graph_documents(&source)?, true)?
                .with_lld_rows(rows)
        };
        assert!(bind(&lld_rows).is_some());
        assert!(bind(&[lld_rows[0].clone(), lld_rows[0].clone()]).is_none());
        assert!(bind(&[lld_rows[0].clone(), lld("323", "11", "c")]).is_none());
        let mut changed = source.clone();
        changed["pages"][0]["widgets"][1]["fields"][11]["value"] = json!("primary");
        assert!(readback_fingerprint(&changed).is_some());
        assert_ne!(readback_fingerprint(&changed), fingerprint);
        for (path, mutation) in [
            ("/pages/1/display_period", json!("0")),
            ("/pages/0/widgets/1/fields/6/value", json!("rep*")),
            ("/pages/0/widgets/1/fields/7/value", json!("Other *")),
            ("/pages/0/widgets/1/fields/8/value", json!("0")),
            ("/pages/0/widgets/1/fields/9/value", json!("0")),
            ("/pages/0/widgets/1/fields/10/value", json!("0")),
            ("/pages/0/widgets/1/fields/11/value", json!("other")),
            ("/pages/0/widgets/1/fields/11/name", json!("problemhosts.1")),
            ("/pages/0/widgets/1/fields/10/type", json!("1")),
        ] {
            let mut changed = source.clone();
            *changed
                .pointer_mut(path)
                .unwrap_or_else(|| panic!("{path}")) = mutation;
            assert!(readback_fingerprint(&changed).is_none(), "{path}");
        }
    }
}
