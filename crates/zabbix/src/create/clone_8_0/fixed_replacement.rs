// SPDX-License-Identifier: MIT OR Apache-2.0

use super::top_hosts_replacement::{FixedTopHosts, TopHostsEvidence};
use super::{BTreeMap, BTreeSet, ReadMethod, ReadOnlyGateway, Value, VersionedDashboardSnapshot};
use super::{global_view, graph_8_0, is_zabbix_id, json, number};

mod dependent_composition;
use dependent_composition::Composition;

type Mapping = BTreeMap<String, String>;

pub(super) struct Changes {
    items: Mapping,
    top_hosts: Option<TopHostsChange>,
}

#[derive(Clone, Eq, PartialEq)]
struct TopHostsChange {
    widget: FixedTopHosts,
    target: String,
    evidence: String,
}

fn top_host_field(widget: &Value) -> Option<usize> {
    widget["fields"]
        .as_array()?
        .iter()
        .position(|field| field["name"] == "hostids.0" && number(&field["type"]) == Some(3))
}

fn direct_items(widget: &Value) -> impl Iterator<Item = (usize, &Value)> {
    let kind = widget["type"].as_str();
    widget["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter(move |(_, field)| {
            number(&field["type"]) == Some(4)
                && field["name"].as_str().is_some_and(|name| match kind {
                    Some("item") => name == "itemid.0",
                    Some("svggraph") => name.strip_prefix("ds.0.itemids.").is_some_and(|index| {
                        !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit())
                    }),
                    _ => false,
                })
        })
}

pub(super) fn changes(
    before: &VersionedDashboardSnapshot,
    after: &VersionedDashboardSnapshot,
    top_hosts_evidence: Option<&str>,
) -> Option<Changes> {
    let widgets = before.raw_api_document()["pages"][0]["widgets"].as_array()?;
    let edited = &after.raw_api_document()["pages"][0]["widgets"];
    let mut items = Mapping::new();
    for (widget_index, widget) in widgets.iter().enumerate() {
        for (field_index, field) in direct_items(widget) {
            let value = &edited[widget_index]["fields"][field_index]["value"];
            if field["value"] == *value {
                continue;
            }
            let old = field["value"].as_str().filter(|id| is_zabbix_id(id))?;
            let new = value.as_str().filter(|id| is_zabbix_id(id))?;
            if items
                .insert(old.to_owned(), new.to_owned())
                .is_some_and(|id| id != new)
            {
                return None;
            }
        }
    }
    let mut top_hosts = None;
    if let Some(widget) = FixedTopHosts::from_snapshot(before) {
        let index = widget.widget_index();
        let position = top_host_field(&widgets[index])?;
        let target = edited[index]["fields"][position]["value"].as_str()?;
        if target != widget.hostid() {
            if !is_zabbix_id(target) {
                return None;
            }
            top_hosts = Some(TopHostsChange {
                widget,
                target: target.to_owned(),
                evidence: top_hosts_evidence?.to_owned(),
            });
        }
    }
    let changes = Changes { items, top_hosts };
    if changes.items.is_empty()
        || materialize(before, &changes)?.raw_api_document() != after.raw_api_document()
    {
        return None;
    }
    Some(changes)
}

pub(super) fn materialize(
    source: &VersionedDashboardSnapshot,
    changes: &Changes,
) -> Option<VersionedDashboardSnapshot> {
    let raw = source.raw_api_document();
    let mut edited = raw.clone();
    let widgets = raw["pages"][0]["widgets"].as_array()?;
    let edited_widgets = edited["pages"][0]["widgets"].as_array_mut()?;
    let mut applied = BTreeSet::new();
    for (widget, edited) in widgets.iter().zip(edited_widgets.iter_mut()) {
        for (index, field) in direct_items(widget) {
            let id = field["value"].as_str()?;
            if let Some(new) = changes.items.get(id) {
                edited["fields"][index]["value"] = Value::String(new.clone());
                applied.insert(id);
            }
        }
    }
    if applied.len() != changes.items.len() {
        return None;
    }
    if let Some(change) = &changes.top_hosts {
        let widget = FixedTopHosts::from_snapshot(source)?;
        if widget != change.widget {
            return None;
        }
        let index = widget.widget_index();
        let position = top_host_field(&widgets[index])?;
        edited_widgets[index]["fields"][position]["value"] = Value::String(change.target.clone());
    }
    VersionedDashboardSnapshot::from_adapter_raw(
        source.connection_id().to_owned(),
        source.server_version().clone(),
        edited,
    )
    .ok()
}

#[derive(Eq, PartialEq)]
pub(super) struct Checked {
    mapping: Mapping,
    items: Vec<Value>,
    hosts: Vec<Value>,
    top_hosts: Option<TopHostsChange>,
    dependent_composition: Option<Composition>,
}

impl Checked {
    pub(super) async fn new(
        reader: &ReadOnlyGateway,
        old: &[Value],
        changes: &Changes,
        projected: &VersionedDashboardSnapshot,
    ) -> crate::Result<Option<Self>> {
        let document = projected.raw_api_document();
        let dependent_composition = changes
            .top_hosts
            .as_ref()
            .filter(|_| global_view::fixed_copy(document))
            .and_then(|_| Composition::of(document));
        Self::check(
            reader,
            old,
            &changes.items,
            changes.top_hosts.as_ref(),
            dependent_composition.as_ref(),
        )
        .await
    }

    async fn check(
        reader: &ReadOnlyGateway,
        old: &[Value],
        mapping: &Mapping,
        top_hosts: Option<&TopHostsChange>,
        dependent_composition: Option<&Composition>,
    ) -> crate::Result<Option<Self>> {
        let old_by_id: BTreeMap<_, _> = old
            .iter()
            .filter_map(|item| Some((item["itemid"].as_str()?, item)))
            .collect();
        let Some(old_host) = mapping
            .first_key_value()
            .and_then(|(id, _)| old_by_id.get(id.as_str()))
            .and_then(|item| item["hostid"].as_str())
        else {
            return Ok(None);
        };
        let old_ids: BTreeSet<_> = old_by_id
            .iter()
            .filter_map(|(id, item)| (item["hostid"] == old_host).then_some(*id))
            .collect();
        if old_ids.len() != mapping.len() || !mapping.keys().all(|id| old_ids.contains(id.as_str()))
        {
            return Ok(None);
        }
        let new_ids: BTreeSet<_> = mapping.values().map(String::as_str).collect();
        if new_ids.len() != mapping.len() || new_ids.iter().any(|id| old_by_id.contains_key(id)) {
            return Ok(None);
        }
        let mut items = reader
            .read_inventory_rows(
                ReadMethod::ItemGet,
                json!({
                    "itemids": new_ids,
                    "output": ["itemid", "hostid", "key_", "units", "value_type", "status", "flags"]
                }),
            )
            .await?;
        items.sort_by(|left, right| left["itemid"].as_str().cmp(&right["itemid"].as_str()));
        if items.len() != new_ids.len()
            || items
                .iter()
                .zip(&new_ids)
                .any(|(item, id)| item["itemid"] != *id)
        {
            return Ok(None);
        }
        let Some(new_host) = items
            .first()
            .and_then(|item| item["hostid"].as_str())
            .filter(|host| is_zabbix_id(host) && *host != old_host)
        else {
            return Ok(None);
        };
        let new_by_id: BTreeMap<_, _> = new_ids.into_iter().zip(&items).collect();
        if mapping.iter().any(|(old, new)| {
            let old = old_by_id[old.as_str()];
            let new = new_by_id[new.as_str()];
            new["hostid"] != new_host
                || old["key_"] != new["key_"]
                || !old["units"].is_string()
                || old["units"] != new["units"]
                || number(&old["value_type"]) != number(&new["value_type"])
                || number(&old["flags"]) != Some(0)
                || number(&new["flags"]) != Some(0)
                || number(&new["status"]) != Some(0)
        }) {
            return Ok(None);
        }
        let Some(hosts) = graph_8_0::monitored_hosts(reader, vec![new_host]).await? else {
            return Ok(None);
        };
        if let Some(change) = top_hosts
            && (change.widget.hostid() != old_host
                || change.target != new_host
                || change
                    .widget
                    .replacement_evidence_for_copy(
                        reader,
                        new_host,
                        dependent_composition.and_then(|scope| {
                            scope.replacement_card_pair(mapping, &old_by_id, old_host, new_host)
                        }),
                    )
                    .await?
                    != TopHostsEvidence::Verified(change.evidence.clone()))
        {
            return Ok(None);
        }
        Ok(Some(Self {
            mapping: mapping.clone(),
            items,
            hosts,
            top_hosts: top_hosts.cloned(),
            dependent_composition: dependent_composition.cloned(),
        }))
    }

    pub(super) async fn recheck(&self, reader: &ReadOnlyGateway, old: &[Value]) -> bool {
        matches!(Self::check(reader, old, &self.mapping, self.top_hosts.as_ref(), self.dependent_composition.as_ref()).await,
            Ok(Some(current)) if current == *self)
    }
}
