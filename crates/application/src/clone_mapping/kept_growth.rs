// SPDX-License-Identifier: MIT OR Apache-2.0

use serde::{Deserialize, Serialize};
use zdashstitch_zabbix::{ItemDetails, ItemFlags, is_zabbix_id};

use super::{SourceHostDecision, SourceHostMapping, TargetMetricResolution, TargetSlot};
use crate::resolver::{Evidence, FieldAddress, SourceValue, TargetValue};

/// Evidence for appending one explicit item to a retained two-host data set.
/// Source rows stay in display order. Their host decisions carry no replacements.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AddedCloneSeries {
    pub(crate) sample: FieldAddress,
    pub(crate) dataset_index: u32,
    pub(crate) retained: [ItemDetails; 2],
    pub(crate) slot: TargetSlot,
    pub(crate) item: ItemDetails,
    pub(crate) resolution: TargetMetricResolution,
}

impl AddedCloneSeries {
    pub(crate) fn independent_of(&self, other: &Self) -> bool {
        self.sample.widget != other.sample.widget
            && self.item.key != other.item.key
            && [self, other].into_iter().all(|series| {
                series.items().all(|item| {
                    item.key == series.item.key
                        && item.units == series.item.units
                        && item.value_type == 3
                        && item.flags == ItemFlags::Plain
                })
            })
            && self
                .items()
                .all(|item| other.items().all(|row| row.hostid != item.hostid))
    }

    pub(crate) fn field(&self, position: usize) -> FieldAddress {
        FieldAddress {
            widget: self.sample.widget.clone(),
            field_name: format!("ds.{}.itemids.{position}", self.dataset_index),
        }
    }

    pub(crate) fn items(&self) -> impl Iterator<Item = &ItemDetails> {
        self.retained.iter().chain(std::iter::once(&self.item))
    }

    pub(crate) fn valid_for(&self, mapping: &SourceHostMapping) -> bool {
        let sample = self
            .retained
            .iter()
            .enumerate()
            .find(|(i, _)| self.field(*i) == self.sample);
        mapping.decision == SourceHostDecision::KeepSource
            && sample.is_some_and(|(_, item)| {
                item.hostid == mapping.source_host.hostid
                    && item.value_type == self.item.value_type
                    && item.units == self.item.units
                    && item.key == self.item.key
            })
            && self.retained[0].hostid != self.retained[1].hostid
            && self
                .retained
                .iter()
                .all(|item| item.hostid != self.item.hostid)
            && self.slot.host.hostid == self.item.hostid
            && self.slot.slot_id.0 == format!("extra-{}", mapping.source_host.hostid)
            && self.slot.slot_id == self.resolution.slot_id
            && matches!(&self.resolution.target, Some(TargetValue::Item {itemid}) if itemid == &self.item.itemid)
            && matches!(&self.resolution.evidence, Some(Evidence::Item(item)) if item.itemid == self.item.itemid
                && item.key == self.item.key && item.units == self.item.units && item.value_type == self.item.value_type)
            && self.resolution.is_resolved_for_clone()
            && self.items().all(|item| {
                is_zabbix_id(&item.itemid)
                    && is_zabbix_id(&item.hostid)
                    && matches!(item.value_type, 0 | 3)
                    && item.enabled == Some(true)
                    && match item.flags {
                        ItemFlags::Plain => item.discovery.is_none(),
                        ItemFlags::Discovered => item
                            .discovery
                            .as_ref()
                            .is_some_and(|link| link.currently_discovered == Some(true)),
                        ItemFlags::Other(_) => false,
                    }
            })
    }

    pub(crate) fn retained_mapping<'a>(
        &self,
        mappings: &'a [SourceHostMapping],
        position: usize,
    ) -> Option<&'a SourceHostMapping> {
        let item = &self.retained[position];
        let field = self.field(position);
        mappings.iter().find(|mapping| mapping.source_host.hostid == item.hostid
            && mapping.decision == SourceHostDecision::KeepSource
            && mapping.references.iter().any(|row| row.field == field && row.widget_type == "svggraph"
                && matches!(&row.source, SourceValue::Item {itemid} if itemid == &item.itemid)
                && matches!(&row.source_evidence, Some(Evidence::Item(e)) if e.itemid == item.itemid
                    && e.key == item.key && e.units == item.units && e.value_type == item.value_type)))
    }
}
