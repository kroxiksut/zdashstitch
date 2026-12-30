// SPDX-License-Identifier: MIT OR Apache-2.0

use zdashstitch_core::formats::{GraphSeries, HostSelection, Role, ZabbixWidgetField};

/// A logical row within its owning page and widget. The order and copied field
/// names describe storage positions; they do not identify confirmed sources.
pub(crate) struct DirectGraphRow<'a> {
    pub(crate) order: usize,
    pub(crate) catalog: &'a str,
    pub(crate) metric: &'a str,
    pub(crate) hosts: &'a HostSelection,
    pub(crate) color: Option<&'a str>,
    pub(crate) copied: Option<CopiedRowFields<'a>>,
}

pub(crate) struct CopiedRowFields<'a> {
    pub(crate) dataset: usize,
    pub(crate) item: &'a ZabbixWidgetField,
    pub(crate) color: &'a ZabbixWidgetField,
}

pub(crate) fn typed_rows(series: &[GraphSeries]) -> impl Iterator<Item = DirectGraphRow<'_>> {
    series
        .iter()
        .enumerate()
        .map(|(order, row)| DirectGraphRow {
            order,
            catalog: &row.metric.catalog,
            metric: &row.metric.metric,
            hosts: &row.hosts,
            color: row.color.as_deref(),
            copied: None,
        })
}

pub(crate) fn declared_slot<'a>(role: &Role, slot: Option<&'a str>) -> Option<&'a str> {
    slot.filter(|id| {
        role.slots
            .as_ref()
            .is_some_and(|slots| slots.iter().any(|slot| slot == id))
    })
}
