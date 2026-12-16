// SPDX-License-Identifier: MIT OR Apache-2.0

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{BTreeSet, ReadMethod, ReadOnlyGateway, VersionedDashboardSnapshot, global_view};
use super::{graph_8_0, is_zabbix_id, number};

mod dependent_items;

use dependent_items::{VerifiedChainShape, is_dependent};

const COLUMN_FIELDS: &[&str] = &[
    "itemid",
    "hostid",
    "name_resolved",
    "name",
    "key_",
    "type",
    "units",
    "value_type",
    "status",
    "state",
    "flags",
    "templateid",
    "interfaceid",
    "delay",
    "valuemapid",
    "history",
    "trends",
];

/// The single host field of a supported Zabbix 8.0.0 Top hosts widget in
/// the fixed Graph composition. Construction checks the entire shape.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FixedTopHosts {
    widget_index: usize,
    hostid: String,
    columns: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum TopHostsEvidence {
    Verified(String),
    #[default]
    Unverified,
    Unsupported,
}

enum EvidenceScope<'a> {
    Preview,
    Copy(Option<[&'a str; 2]>),
}

impl FixedTopHosts {
    #[must_use]
    pub fn from_snapshot(snapshot: &VersionedDashboardSnapshot) -> Option<Self> {
        let raw = snapshot.raw_api_document();
        let widgets = raw["pages"][0]["widgets"].as_array()?;
        if !graph_8_0::exact_version(snapshot.server_version())
            || widgets.len() != 10
            || !global_view::fixed_copy(raw)
        {
            return None;
        }
        let (widget_index, widget) = widgets
            .iter()
            .enumerate()
            .find(|(_, widget)| widget["type"] == "tophosts")?;
        let (hostid, columns) = global_view::top_hosts(widget, &mut BTreeSet::new())?;
        Some(Self {
            widget_index,
            hostid: hostid.to_owned(),
            columns,
        })
    }

    #[must_use]
    pub const fn widget_index(&self) -> usize {
        self.widget_index
    }

    #[must_use]
    pub fn hostid(&self) -> &str {
        &self.hostid
    }

    /// Binding evidence for the wizard and the private create plan. Names
    /// remain in the widget. Freeze the exact items Zabbix would select.
    pub async fn replacement_evidence(
        &self,
        reader: &ReadOnlyGateway,
        target: &str,
    ) -> crate::Result<TopHostsEvidence> {
        self.read_evidence(reader, target, EvidenceScope::Preview)
            .await
    }

    pub(super) async fn replacement_evidence_for_copy(
        &self,
        reader: &ReadOnlyGateway,
        target: &str,
        dependent_card_pair: Option<[&str; 2]>,
    ) -> crate::Result<TopHostsEvidence> {
        self.read_evidence(reader, target, EvidenceScope::Copy(dependent_card_pair))
            .await
    }

    async fn read_evidence(
        &self,
        reader: &ReadOnlyGateway,
        target: &str,
        scope: EvidenceScope<'_>,
    ) -> crate::Result<TopHostsEvidence> {
        if self.hostid == target
            || !nonzero_id(target)
            || !nonzero_id(self.hostid())
            || !graph_8_0::exact_version(&reader.capabilities().version)
        {
            return Ok(TopHostsEvidence::Unverified);
        }
        let mut hostids = [self.hostid(), target];
        hostids.sort_unstable();
        let mut hosts = reader
            .read_inventory_rows(
                ReadMethod::HostGet,
                json!({
                    "hostids": hostids,
                    "monitored_hosts": true,
                    "filter": {"maintenance_status": 0},
                    "output": ["hostid", "status", "maintenance_status"],
                }),
            )
            .await?;
        hosts.sort_by(|left, right| left["hostid"].as_str().cmp(&right["hostid"].as_str()));
        if hosts.len() != hostids.len()
            || hosts.iter().zip(hostids).any(|(host, id)| {
                host["hostid"] != id
                    || number(&host["status"]) != Some(0)
                    || number(&host["maintenance_status"]) != Some(0)
            })
        {
            return Ok(TopHostsEvidence::Unverified);
        }
        let mut columns = Vec::new();
        let mut chains = Vec::new();
        let mut trapper_columns = true;
        for (index, name) in self.columns.iter().enumerate() {
            // 8.0.0 TopHosts WidgetView::getItems uses an exact name_resolved
            // filter and includes web items. Query a superset of columns'
            // value-type filters so a duplicate cannot be hidden by them.
            // CItem applies permissions by host_hgset, not by individual
            // item. The owner of the verified private copy sees this same
            // inventory when the frontend renders either explicit host.
            let rows = reader
                .bounded_inventory_rows(
                    ReadMethod::ItemGet,
                    json!({
                        "hostids": [self.hostid(), target],
                        "monitored": true,
                        "webitems": true,
                        "filter": {"name_resolved": name, "status": 0},
                        "output": COLUMN_FIELDS,
                        "selectPreprocessing": ["type"],
                        "limit": 3,
                    }),
                    2,
                    true,
                )
                .await?;
            let [first, second] = rows.as_slice() else {
                return Ok(TopHostsEvidence::Unverified);
            };
            let (old, new) = if first["hostid"] == self.hostid() {
                (first, second)
            } else {
                (second, first)
            };
            if old["hostid"] != self.hostid() || new["hostid"] != target {
                return Ok(TopHostsEvidence::Unverified);
            }
            if [old, new].into_iter().any(is_dependent) {
                let shape = match index {
                    1 => VerifiedChainShape::ScaledBytes,
                    2 => VerifiedChainShape::NestedQueries,
                    _ => return Ok(TopHostsEvidence::Unsupported),
                };
                if ![old, new].into_iter().all(is_dependent) {
                    return Ok(TopHostsEvidence::Unsupported);
                }
                if !matching_items(name, old, new) {
                    return Ok(TopHostsEvidence::Unverified);
                }
                let Some(evidence) = dependent_items::verify(reader, [old, new], shape).await
                else {
                    return Ok(TopHostsEvidence::Unverified);
                };
                columns.push(json!({"dependent": evidence.fingerprint}));
                chains.push(evidence);
                continue;
            }
            if !supported_item(old) || !supported_item(new) {
                return Ok(TopHostsEvidence::Unsupported);
            }
            if !matching_items(name, old, new) {
                return Ok(TopHostsEvidence::Unverified);
            }
            trapper_columns &= [old, new].into_iter().all(is_proven_trapper_column)
                && ["history", "trends"]
                    .into_iter()
                    .all(|field| old[field] == new[field]);
            columns.push(json!([old, new]));
        }
        if !chains.is_empty() {
            // The 8.0.0 contract covers the two dependent columns together.
            // The copy proof also binds column 1 to the Item value replacement.
            let [direct, nested] = chains.as_slice() else {
                return Ok(TopHostsEvidence::Unsupported);
            };
            if !trapper_columns {
                return Ok(TopHostsEvidence::Unsupported);
            }
            if !direct.has_same_root_evidence(nested) {
                return Ok(TopHostsEvidence::Unverified);
            }
            if let EvidenceScope::Copy(pair) = scope
                && !pair.is_some_and(|[old, new]| {
                    columns[0][0]["itemid"] == old && columns[0][1]["itemid"] == new
                })
            {
                return Ok(TopHostsEvidence::Unverified);
            }
        }
        Ok(TopHostsEvidence::Verified(format!(
            "{:x}",
            Sha256::digest(json!([hosts, columns]).to_string())
        )))
    }
}

fn is_proven_trapper_column(item: &Value) -> bool {
    item.as_object().is_some_and(|fields| {
        fields.len() == COLUMN_FIELDS.len() + 1
            && COLUMN_FIELDS
                .iter()
                .all(|field| fields.contains_key(*field))
    }) && number(&item["type"]) == Some(2)
        && number(&item["value_type"]) == Some(3)
        && item["units"] == "B"
        && item["delay"] == "0"
        && item["templateid"] == "0"
        && item["interfaceid"] == "0"
}

fn nonzero_id(id: &str) -> bool {
    id != "0" && is_zabbix_id(id)
}

fn supported_item(item: &Value) -> bool {
    let inherited = item["templateid"].as_str().is_some_and(nonzero_id);
    let interface = item["interfaceid"].as_str().is_some_and(nonzero_id);
    let kind_supported = match number(&item["type"]) {
        Some(0) => inherited && interface,
        Some(7) => inherited,
        Some(2) => true,
        _ => false,
    };
    kind_supported
        && number(&item["flags"]) == Some(0)
        && matches!(number(&item["value_type"]), Some(0 | 3))
        && item["valuemapid"] == "0"
        && item["preprocessing"].as_array().is_some_and(Vec::is_empty)
}

fn matching_items(name: &str, old: &Value, new: &Value) -> bool {
    [old, new].into_iter().all(|item| {
        item["itemid"].as_str().is_some_and(nonzero_id)
            && item["name_resolved"] == name
            && item["name"] == name
            && item["key_"].as_str().is_some_and(|key| !key.is_empty())
            && item["units"].is_string()
            && item["delay"].is_string()
            && item["history"].is_string()
            && item["trends"].is_string()
            && number(&item["status"]) == Some(0)
            && number(&item["state"]) == Some(0)
            && item["templateid"]
                .as_str()
                .is_some_and(|id| id == "0" || is_zabbix_id(id))
    }) && old["itemid"] != new["itemid"]
        && ["key_", "units", "value_type", "type", "delay", "templateid"]
            .into_iter()
            .all(|field| old[field] == new[field])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_hosts_requires_the_same_numeric_trapper_item_without_transformations() {
        let old = json!({
            "itemid":"100", "name_resolved":"Load", "name":"Load", "key_":"test.load", "type":"2",
            "units":"%", "value_type":"3", "status":"0", "state":"0", "flags":"0", "templateid":"12",
            "interfaceid":"0", "delay":"0", "valuemapid":"0", "history":"31d", "trends":"365d", "preprocessing":[]
        });
        let mut new = old.clone();
        new["itemid"] = json!("101");
        assert!(supported_item(&old) && supported_item(&new) && matching_items("Load", &old, &new));
        for (field, invalid) in [
            ("itemid", json!("100")),
            ("itemid", json!("0")),
            ("name_resolved", json!("load")),
            ("name", json!("{HOST.HOST}")),
            ("key_", json!("different.metric")),
            ("units", json!("B")),
            ("value_type", json!("0")),
            ("type", json!("0")),
            ("status", json!("1")),
            ("state", json!("1")),
            ("flags", json!("4")),
            ("templateid", json!("13")),
            ("valuemapid", json!("5")),
            ("preprocessing", json!([{"type":"1"}])),
            ("preprocessing", Value::Null),
        ] {
            let mut changed = new.clone();
            changed[field] = invalid;
            assert!(
                !supported_item(&changed) || !matching_items("Load", &old, &changed),
                "{field}"
            );
        }

        for kind in ["0", "7"] {
            let mut agent = new.clone();
            agent["type"] = json!(kind);
            agent["interfaceid"] = json!("50");
            assert!(supported_item(&agent));
            agent["templateid"] = json!("0");
            assert!(!supported_item(&agent));
        }
    }
}
