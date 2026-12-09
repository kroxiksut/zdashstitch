// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;

use serde_json::Value;
use zdashstitch_core::formats::DashboardRotation;

use super::{
    allowed_readback_dashboard_keys, dashboard_rotation,
    patterns::{self, PatternInputs, PatternSpec},
    uint, unique_composition_ids, widget_fields,
};
use crate::{ReadOnlyGateway, SvgGraphItemMatch, is_zabbix_id};

pub(super) const CONTRACT: &str = "create_portable_dynamic_graph_group_8_0_0";

/// Constraints from the application's freshly reread confirmations. The
/// adapter independently reads the target inventory before accepting them.
#[derive(Eq, PartialEq)]
pub struct ConfirmedPatternDataset {
    pub target_hosts: BTreeSet<String>,
    pub host_masks: Vec<BTreeSet<String>>,
    pub item_matches: Vec<SvgGraphItemMatch>,
    pub overlays: Option<ConfirmedGraphOverlays>,
}

#[derive(Eq, PartialEq)]
pub struct ConfirmedGraphOverlays {
    pub override_hosts: BTreeSet<String>,
    pub override_items: Vec<SvgGraphItemMatch>,
    pub problem_host: String,
}

#[derive(Eq, PartialEq)]
pub(super) struct Sources(Vec<PatternSpec>);

impl Sources {
    pub(super) fn from_document(document: &Value, readback: bool) -> Option<Self> {
        if dashboard_rotation(document)? != DashboardRotation::LEGACY_DEFAULT {
            return None;
        }
        let fields = widget_fields(document, readback, "svggraph")?;
        let (first, second): (Vec<_>, Vec<_>) = fields.iter().cloned().partition(|field| {
            field["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("ds.0."))
        });
        let mut sets = vec![PatternSpec::plain_dataset(&first, 0)?];
        if !second.is_empty() {
            sets.push(PatternSpec::plain_dataset(&second, 1)?);
        }
        sets.iter()
            .any(PatternSpec::has_host_wildcard)
            .then_some(Self(sets))
    }

    pub(super) async fn read_inputs(
        &self,
        reader: &ReadOnlyGateway,
    ) -> crate::Result<Option<Vec<PatternInputs>>> {
        let mut inputs = Vec::with_capacity(self.0.len());
        for spec in &self.0 {
            let Some(current) = patterns::read_group_inputs(reader, spec).await? else {
                return Ok(None);
            };
            if inputs
                .first()
                .is_some_and(|first: &PatternInputs| !first.accepts_clone_companion(&current))
            {
                return Ok(None);
            }
            inputs.push(current);
        }
        Ok(Some(inputs))
    }
}

pub(super) fn fingerprint(document: &Value) -> Option<String> {
    super::super::fingerprint_canonical_content(
        super::super::canonical_content_with_widget_order(document, true)?,
        b"zdashstitch-create-dynamic-graph-group-8-0-0\0",
    )
}

pub(in crate::create) fn readback_fingerprint(document: &Value) -> Option<String> {
    if !allowed_readback_dashboard_keys(document)
        || uint(&document["private"]) != Some(1)
        || !document["userid"]
            .as_str()
            .is_some_and(|id| is_zabbix_id(id) && !id.starts_with('0'))
    {
        return None;
    }
    unique_composition_ids(document)?;
    Sources::from_document(document, true)?;
    fingerprint(document)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document() -> Value {
        let fields = json!([
            {"type":"0","name":"ds.0.dataset_type","value":"1"},
            {"type":"1","name":"ds.0.hosts.0","value":"db-primary*"},
            {"type":"1","name":"ds.0.hosts.1","value":"db-secondary*"},
            {"type":"1","name":"ds.0.items.0","value":"Read *"},
            {"type":"1","name":"ds.0.color","value":"2288BB"},
        ]);
        json!({"dashboardid":"2","userid":"3","name":"Database latency","display_period":"30",
            "auto_start":"1","private":"1","users":[],"userGroups":[],
            "pages":[{"dashboard_pageid":"4","name":"Overview","display_period":"0",
                "widgets":[{"widgetid":"5","type":"svggraph","name":"Latency","x":"1","y":"0","width":"20",
                    "height":"4","view_mode":"0","fields":fields}]}]})
    }

    fn fields(document: &mut Value) -> &mut Vec<Value> {
        document["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("graph fields"))
    }

    #[test]
    fn dynamic_group_readback_normalizes_field_serialization_and_keeps_indexed_selectors() {
        let mut readback = document();
        let expected = readback_fingerprint(&readback);
        assert!(expected.is_some());
        fields(&mut readback).reverse();
        assert_eq!(readback_fingerprint(&readback), expected);
        fields(&mut readback)[2]["name"] = json!("ds.0.hosts.0");
        fields(&mut readback)[3]["name"] = json!("ds.0.hosts.1");
        assert_ne!(readback_fingerprint(&readback), expected);
        let mut altered = document();
        fields(&mut altered)[3]["value"] = json!("Read total *");
        assert_ne!(readback_fingerprint(&altered), expected);
    }

    #[test]
    fn dynamic_group_requires_strict_shape_and_server_ids() {
        let mut altered = document();
        altered["pages"][0]["widgets"][0]["widgetid"] = json!("0");
        assert!(readback_fingerprint(&altered).is_none());
        for field in [
            json!({"type":"1","name":"time_period._reference","value":"A2345._timeperiod"}),
            json!({"type":"1","name":"ds.0.hosts.1","value":"db-other*"}),
            json!({"type":"1","name":"ds.0.items.1","value":"Write *"}),
        ] {
            let mut altered = document();
            fields(&mut altered).push(field);
            assert!(readback_fingerprint(&altered).is_none());
        }
        let mut duplicated = document();
        fields(&mut duplicated)[2]["value"] = json!("db-primary*");
        assert!(readback_fingerprint(&duplicated).is_none());
    }

    #[test]
    fn dynamic_group_observation_keeps_geometry_owner_access_and_generated_ids() {
        use crate::create::{
            CreateExpectation, ReadBackVerdict, check_created_dashboard,
            created_dashboard_observation_fingerprint, matches_created_dashboard_observation,
        };
        use crate::snapshot::VersionedDashboardSnapshot;

        let expected = document();
        let version: crate::ZabbixVersion = "8.0.0".parse().unwrap_or_else(|_| panic!("version"));
        let expectation = CreateExpectation {
            server_version: version.clone(),
            connection_id: "target".into(),
            owner_userid: "3".into(),
            name: "Database latency".into(),
            content_fingerprint: fingerprint(&expected).unwrap_or_else(|| panic!("fingerprint")),
        };
        let snapshot = |raw| {
            VersionedDashboardSnapshot::from_adapter_raw("target".into(), version.clone(), raw)
                .unwrap_or_else(|_| panic!("snapshot"))
        };
        let original = snapshot(expected.clone());
        let observation = created_dashboard_observation_fingerprint(&original, &expectation);
        assert_ne!(observation, original.fingerprint());
        let mut reordered = expected.clone();
        fields(&mut reordered).reverse();
        assert!(matches_created_dashboard_observation(
            &snapshot(reordered),
            &expectation,
            &observation
        ));

        for (pointer, replacement) in [
            ("/userid", json!("7")),
            ("/private", json!("0")),
            ("/users", json!([{"userid":"8","permission":"2"}])),
            ("/userGroups", json!([{"usrgrpid":"9","permission":"2"}])),
            ("/pages/0/widgets/0/x", json!("2")),
            ("/pages/0/widgets/0/fields/3/value", json!("Changed *")),
            ("/pages/0/widgets/0/fields/4/value", json!("1188BB")),
        ] {
            let mut changed = expected.clone();
            *changed
                .pointer_mut(pointer)
                .unwrap_or_else(|| panic!("test value")) = replacement;
            assert_ne!(
                check_created_dashboard(&snapshot(changed), &expectation),
                ReadBackVerdict::Matches
            );
        }
        let mut changed_id = expected;
        changed_id["pages"][0]["widgets"][0]["widgetid"] = json!("6");
        assert!(!matches_created_dashboard_observation(
            &snapshot(changed_id),
            &expectation,
            &observation
        ));
    }
}
