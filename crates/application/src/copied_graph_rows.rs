// SPDX-License-Identifier: MIT OR Apache-2.0

//! Local row edits for the explicit numeric datasets observed on Zabbix 8.0.0.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use zdashstitch_core::formats::{
    HostSelection, MetricCatalog, MetricOrigin, MetricSelector, RegistryState, Role, Selection,
    Widget, ZabbixWidgetField, ZabbixWidgetFieldValue as FieldValue,
};
use zdashstitch_zabbix::{AdapterProfile, WidgetFieldType};

use crate::workcopy::WorkcopyError;

const MAX_ROWS: usize = 6;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GraphRow {
    pub catalog_id: String,
    pub metric_id: String,
    pub hosts: HostSelection,
    pub color: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GraphDatasetRows {
    pub dataset: usize,
    pub rows: Vec<GraphRow>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GraphHostLabel {
    pub role: String,
    pub slot: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CopiedGraphRows {
    Editable {
        datasets: Vec<GraphDatasetRows>,
        basic_publish_shape: bool,
        source_hosts: Vec<GraphHostLabel>,
    },
    Blocked {
        reason: &'static str,
    },
}

pub(crate) fn graph_fields(widget: &Widget) -> Option<&[ZabbixWidgetField]> {
    match widget {
        Widget::Zabbix {
            widget_type,
            fields,
            ..
        } if widget_type == "svggraph" => Some(fields),
        _ => None,
    }
}

pub(crate) fn inspect(
    widget: &Widget,
    roles: &BTreeMap<String, Role>,
    catalogs: &BTreeMap<String, MetricCatalog>,
    observed: bool,
    source_hosts: &[GraphHostLabel],
) -> Option<CopiedGraphRows> {
    let fields = graph_fields(widget)?;
    let outcome = inspect_fields(widget, fields)
        .and_then(|datasets| validate(&datasets, roles, catalogs).map(|()| datasets))
        .and_then(|datasets| observed.then_some(datasets).ok_or("version"));
    Some(match outcome {
        Ok(datasets) => {
            let row_field_count: usize = datasets
                .iter()
                .map(|dataset| 1 + 2 * dataset.rows.len())
                .sum();
            let basic_publish_shape = fields.len() == row_field_count
                || ((fields.len() == row_field_count + 1 || fields.len() == row_field_count + 2)
                    && fields.iter().any(|field| {
                        field.field_type == 0
                            && matches!(
                                (field.name.as_str(), &field.value),
                                ("show_hostnames", FieldValue::Integer { value: 0..=2 })
                                    | ("legend", FieldValue::Integer { value: 0 })
                            )
                    })
                    && fields
                        .iter()
                        .filter(|field| {
                            field.field_type == 0
                                && matches!(
                                    (field.name.as_str(), &field.value),
                                    ("show_hostnames", FieldValue::Integer { value: 0..=2 })
                                        | ("legend", FieldValue::Integer { value: 0 })
                                )
                        })
                        .count()
                        == fields.len() - row_field_count);
            CopiedGraphRows::Editable {
                datasets,
                basic_publish_shape,
                source_hosts: source_hosts.to_vec(),
            }
        }
        Err(reason) => CopiedGraphRows::Blocked { reason },
    })
}

fn inspect_fields(
    widget: &Widget,
    fields: &[ZabbixWidgetField],
) -> Result<Vec<GraphDatasetRows>, &'static str> {
    let Widget::Zabbix {
        registry_state: RegistryState::Known,
        ..
    } = widget
    else {
        return Err("unknown");
    };
    let registry = AdapterProfile::V8_0.widget_capabilities();
    let rule = registry.find("svggraph").ok_or("unknown")?;
    let mut names = BTreeSet::new();
    let mut datasets = BTreeMap::<usize, Dataset>::new();
    for field in fields {
        if !names.insert(&field.name) {
            return Err("ambiguous");
        }
        if field.registry_state != RegistryState::Known
            || !WidgetFieldType::try_from(field.field_type)
                .is_ok_and(|kind| rule.knows_field(&field.name, kind))
        {
            return Err("unknown");
        }
        if field.name == "reference" || field.name.ends_with("._reference") {
            return Err("links");
        }
        if matches!(field.value, FieldValue::DynamicPattern { .. })
            || field.name.starts_with("or.")
            || field.name.starts_with("problemhosts.")
        {
            return Err("patterns");
        }
        if !field.name.starts_with("ds.") {
            if !matches!(
                field.value,
                FieldValue::Integer { .. } | FieldValue::String { .. }
            ) {
                return Err("links");
            }
            continue;
        }
        let (_, dataset, property, position) = dataset_field(&field.name).ok_or("ambiguous")?;
        let target = datasets.entry(dataset).or_default();
        match (property, position, &field.value) {
            ("dataset_type", None, FieldValue::Integer { value: 0 }) => target.explicit = true,
            ("dataset_type" | "hosts" | "items", _, _) => return Err("patterns"),
            (
                "itemids",
                Some(position),
                FieldValue::Metric {
                    catalog,
                    metric,
                    hosts,
                },
            ) => {
                target.items.insert(position, (catalog, metric, hosts));
            }
            ("itemids", _, FieldValue::LldInstance { .. }) => return Err("lld"),
            ("itemids", _, _) => return Err("source"),
            ("color", Some(position), FieldValue::String { value }) if valid_color(value) => {
                target.colors.insert(position, value);
            }
            ("color", _, _) => return Err("ambiguous"),
            (_, None, FieldValue::Integer { .. } | FieldValue::String { .. }) => {}
            _ => return Err("unknown"),
        }
    }
    if datasets.is_empty() || datasets.len() > 2 || !datasets.keys().copied().eq(0..datasets.len())
    {
        return Err("ambiguous");
    }
    let max = if datasets.len() == 1 {
        MAX_ROWS
    } else {
        MAX_ROWS / 2
    };
    datasets
        .into_iter()
        .map(|(dataset, source)| {
            if !source.explicit
                || !(1..=max).contains(&source.items.len())
                || !source.items.keys().copied().eq(0..source.items.len())
                || !source.colors.keys().eq(source.items.keys())
            {
                return Err("ambiguous");
            }
            let rows = source
                .items
                .into_iter()
                .zip(source.colors)
                .map(|((_, (catalog, metric, hosts)), (_, color))| GraphRow {
                    catalog_id: catalog.clone(),
                    metric_id: metric.clone(),
                    hosts: hosts.clone(),
                    color: color.clone(),
                })
                .collect();
            Ok(GraphDatasetRows { dataset, rows })
        })
        .collect()
}

#[derive(Default)]
struct Dataset<'a> {
    explicit: bool,
    items: BTreeMap<usize, (&'a String, &'a String, &'a HostSelection)>,
    colors: BTreeMap<usize, &'a String>,
}

fn index(input: &str) -> Option<usize> {
    let value = input.parse::<usize>().ok()?;
    (input == value.to_string()).then_some(value)
}

fn dataset_field(name: &str) -> Option<(&str, usize, &str, Option<usize>)> {
    let (prefix, rest) = name.split_once('.')?;
    let (dataset, rest) = rest.split_once('.')?;
    let (property, position) = match rest.split_once('.') {
        Some((property, position)) => (property, Some(index(position)?)),
        None => (rest, None),
    };
    Some((prefix, index(dataset)?, property, position))
}

fn valid_color(color: &str) -> bool {
    color.len() == 6 && color.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn validate(
    datasets: &[GraphDatasetRows],
    roles: &BTreeMap<String, Role>,
    catalogs: &BTreeMap<String, MetricCatalog>,
) -> Result<(), &'static str> {
    let mut sources = BTreeSet::new();
    for row in datasets.iter().flat_map(|dataset| &dataset.rows) {
        let slot = row
            .hosts
            .slot_id
            .as_deref()
            .filter(|slot| {
                row.hosts.selection == Selection::Slot
                    && roles
                        .get(&row.hosts.role)
                        .and_then(|role| role.slots.as_ref())
                        .is_some_and(|known| known.iter().any(|value| value == slot))
            })
            .ok_or("source")?;
        let metric = catalogs
            .get(&row.catalog_id)
            .and_then(|catalog| {
                catalog
                    .metrics
                    .iter()
                    .find(|metric| metric.id == row.metric_id)
            })
            .ok_or("source")?;
        if matches!(
            metric.origin,
            MetricOrigin::LldPrototype | MetricOrigin::DiscoveredItem
        ) {
            return Err("lld");
        }
        let MetricSelector::Key(key) = &metric.selector else {
            return Err("source");
        };
        if !metric.value_type.is_numeric() || !valid_color(&row.color) {
            return Err("source");
        }
        if !sources.insert((row.hosts.role.as_str(), slot, key)) {
            return Err("ambiguous");
        }
    }
    Ok(())
}

pub(crate) fn is_row_field(name: &str) -> bool {
    row_dataset(name).is_some()
}

fn row_dataset(name: &str) -> Option<usize> {
    match dataset_field(name) {
        Some(("ds", dataset, "color" | "itemids", Some(_))) => Some(dataset),
        _ => None,
    }
}

pub(crate) fn apply(
    widget: &mut Widget,
    expected: &[GraphDatasetRows],
    patch: Vec<GraphDatasetRows>,
    roles: &BTreeMap<String, Role>,
    catalogs: &BTreeMap<String, MetricCatalog>,
) -> Result<(), WorkcopyError> {
    let reject =
        |reason| WorkcopyError::new("offline_copied_graph_rows_blocked").with("reason", reason);
    if !expected
        .iter()
        .map(|dataset| dataset.dataset)
        .eq(patch.iter().map(|dataset| dataset.dataset))
    {
        return Err(reject("ambiguous"));
    }
    let max = if patch.len() == 1 {
        MAX_ROWS
    } else {
        MAX_ROWS / 2
    };
    if patch
        .iter()
        .any(|dataset| !(1..=max).contains(&dataset.rows.len()))
    {
        return Err(reject("ambiguous"));
    }
    validate(&patch, roles, catalogs).map_err(reject)?;
    if expected == patch {
        return Ok(());
    }
    let Widget::Zabbix { fields, .. } = widget else {
        return Err(reject("unknown"));
    };
    let amended: BTreeSet<_> = expected
        .iter()
        .zip(&patch)
        .filter_map(|(before, after)| (before != after).then_some(before.dataset))
        .collect();
    let mut replacements = BTreeMap::new();
    for dataset in patch
        .into_iter()
        .filter(|dataset| amended.contains(&dataset.dataset))
    {
        let mut rows = Vec::with_capacity(dataset.rows.len() * 2);
        let prefix = format!("ds.{}", dataset.dataset);
        for (index, row) in dataset.rows.into_iter().enumerate() {
            rows.push(ZabbixWidgetField {
                name: format!("{prefix}.itemids.{index}"),
                field_type: 4,
                registry_state: RegistryState::Known,
                value: FieldValue::Metric {
                    catalog: row.catalog_id,
                    metric: row.metric_id,
                    hosts: row.hosts,
                },
            });
            rows.push(ZabbixWidgetField {
                name: format!("{prefix}.color.{index}"),
                field_type: 1,
                registry_state: RegistryState::Known,
                value: FieldValue::String { value: row.color },
            });
        }
        replacements.insert(dataset.dataset, rows);
    }
    let mut result = Vec::with_capacity(fields.len());
    for field in std::mem::take(fields) {
        match row_dataset(&field.name) {
            Some(dataset) if amended.contains(&dataset) => {
                if let Some(rows) = replacements.remove(&dataset) {
                    result.extend(rows);
                }
            }
            _ => result.push(field),
        }
    }
    *fields = result;
    Ok(())
}
