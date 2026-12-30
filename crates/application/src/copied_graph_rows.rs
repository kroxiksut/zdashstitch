// SPDX-License-Identifier: MIT OR Apache-2.0

//! Local row edits for the explicit numeric datasets observed on Zabbix 8.0.0.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use zdashstitch_core::formats::{
    HostSelection, MAX_PORTABLE_WIDGET_FIELDS, MetricCatalog, MetricOrigin, MetricSelector,
    RegistryState, Role, Selection, Widget, ZabbixWidgetField,
    ZabbixWidgetFieldValue as FieldValue,
};
use zdashstitch_zabbix::{AdapterProfile, WidgetFieldType};

use crate::{
    direct_graph_rows::{CopiedRowFields, DirectGraphRow, declared_slot},
    workcopy::WorkcopyError,
};

// This is the current independently verified publication shape, not an
// editing limit or a claim about Zabbix's limits.
const VERIFIED_PUBLISH_ROWS: usize = 6;
pub(crate) const ITEM_REFERENCE: &str = "ds.0.itemids.0._reference";
pub(crate) const PERIOD_REFERENCE: &str = "time_period._reference";
const ITEM_CHANNEL: &str = "._itemid";
const PERIOD_CHANNEL: &str = "._timeperiod";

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
pub struct GraphItemSource {
    pub(crate) widget_id: String,
    title: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CopiedGraphRows {
    Editable {
        datasets: Vec<GraphDatasetRows>,
        basic_publish_shape: bool,
        max_total_rows: usize,
        source_hosts: Vec<GraphHostLabel>,
    },
    LinkedItem {
        source_widget_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        period_source_widget_id: Option<String>,
        sources: Vec<GraphItemSource>,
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

fn valid_code(code: &str) -> bool {
    code.len() == 5 && code.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn reference_value(field: &ZabbixWidgetField) -> Option<&str> {
    if field.field_type == 1
        && field.registry_state == RegistryState::Known
        && let FieldValue::String { value } = &field.value
    {
        return Some(value);
    }
    None
}

fn linked_codes(widget: &Widget) -> Option<(&str, Option<&str>)> {
    let Widget::Zabbix {
        registry_state: RegistryState::Known,
        ..
    } = widget
    else {
        return None;
    };
    let mut names = BTreeSet::new();
    let mut item = None;
    let mut period = None;
    for field in graph_fields(widget)? {
        if field.registry_state != RegistryState::Known || !names.insert(field.name.as_str()) {
            return None;
        }
        match (field.name.as_str(), &field.value) {
            (ITEM_REFERENCE, _) => item = Some(reference_value(field)?.strip_suffix(ITEM_CHANNEL)?),
            ("ds.0.dataset_type", FieldValue::Integer { value: 0 }) if field.field_type == 0 => {}
            ("ds.0.color.0", _) if valid_color(reference_value(field)?) => {}
            ("reference", _) if valid_code(reference_value(field)?) => {}
            (PERIOD_REFERENCE, _) => {
                let code = reference_value(field)?.strip_suffix(PERIOD_CHANNEL)?;
                period = Some(code).filter(|code| valid_code(code));
                period?;
            }
            _ => return None,
        }
    }
    let item = item.filter(|code| valid_code(code))?;
    (names.contains("ds.0.dataset_type") && names.contains("ds.0.color.0"))
        .then_some((item, period))
}

struct ItemProvider<'a> {
    id: &'a str,
    title: &'a str,
    code: &'a str,
}

struct Sources<'a> {
    choices: Vec<ItemProvider<'a>>,
    item: &'a str,
    period: Option<&'a str>,
}

fn item_sources<'a>(
    widget: &Widget,
    siblings: &'a [Widget],
    roles: &BTreeMap<String, Role>,
    catalogs: &BTreeMap<String, MetricCatalog>,
) -> Option<Sources<'a>> {
    let (item_code, period_code) = linked_codes(widget)?;
    let mut codes = BTreeSet::new();
    let mut choices = Vec::new();
    for sibling in siblings {
        let Widget::Zabbix {
            id, name, fields, ..
        } = sibling
        else {
            continue;
        };
        for field in fields.iter().filter(|field| field.name == "reference") {
            let code = reference_value(field).filter(|code| valid_code(code))?;
            if !codes.insert(code) {
                return None;
            }
            if id != widget.id()
                && graph_fields(sibling).is_some()
                && fields.iter().all(|field| {
                    field.name == "reference"
                        || field.name.ends_with(".dataset_type")
                        || is_row_field(&field.name)
                })
                && inspect_fields(sibling, fields, false)
                    .and_then(|rows| editor_datasets(&rows))
                    .is_ok_and(|rows| validate(&rows, roles, catalogs).is_ok())
            {
                choices.push(ItemProvider {
                    id,
                    title: name,
                    code,
                });
            }
        }
    }
    let find_id = |code| {
        choices
            .iter()
            .find(|choice| choice.code == code)
            .map(|choice| choice.id)
    };
    let item = find_id(item_code)?;
    let period = period_code.and_then(find_id);
    Some(Sources {
        choices,
        item,
        period,
    })
}

pub(crate) fn inspect_linked_item(
    widget: &Widget,
    siblings: &[Widget],
    roles: &BTreeMap<String, Role>,
    catalogs: &BTreeMap<String, MetricCatalog>,
    observed: bool,
) -> Option<CopiedGraphRows> {
    if !graph_fields(widget)?
        .iter()
        .any(|field| field.name == ITEM_REFERENCE)
    {
        return None;
    }
    if !observed {
        return Some(CopiedGraphRows::Blocked { reason: "version" });
    }
    Some(match item_sources(widget, siblings, roles, catalogs) {
        Some(sources) => CopiedGraphRows::LinkedItem {
            source_widget_id: sources.item.to_owned(),
            period_source_widget_id: sources.period.map(str::to_owned),
            sources: sources
                .choices
                .into_iter()
                .map(|choice| GraphItemSource {
                    widget_id: choice.id.to_owned(),
                    title: choice.title.to_owned(),
                })
                .collect(),
        },
        None => CopiedGraphRows::Blocked { reason: "links" },
    })
}

pub(crate) fn rebind_linked_sources(
    widgets: &mut [Widget],
    consumer: &str,
    item: Option<&str>,
    period: Option<&str>,
    roles: &BTreeMap<String, Role>,
    catalogs: &BTreeMap<String, MetricCatalog>,
) -> Option<()> {
    let index = widgets.iter().position(|widget| widget.id() == consumer)?;
    let sources = item_sources(&widgets[index], widgets, roles, catalogs)?;
    if period.is_some() && sources.period.is_none() {
        return None;
    }
    let mut edits = Vec::new();
    for (provider, field, channel) in [
        (item, ITEM_REFERENCE, ITEM_CHANNEL),
        (period, PERIOD_REFERENCE, PERIOD_CHANNEL),
    ] {
        if let Some(provider) = provider {
            let code = sources
                .choices
                .iter()
                .find(|choice| choice.id == provider)?
                .code;
            edits.push((field, format!("{code}{channel}")));
        }
    }
    let Widget::Zabbix { fields, .. } = &mut widgets[index] else {
        return None;
    };
    for (name, value) in edits {
        fields.iter_mut().find(|field| field.name == name)?.value = FieldValue::String { value };
    }
    Some(())
}

pub(crate) fn inspect(
    widget: &Widget,
    roles: &BTreeMap<String, Role>,
    catalogs: &BTreeMap<String, MetricCatalog>,
    observed: bool,
    source_hosts: &[GraphHostLabel],
) -> Option<CopiedGraphRows> {
    let fields = graph_fields(widget)?;
    let outcome = inspect_fields(widget, fields, observed)
        .and_then(|rows| editor_datasets(&rows))
        .and_then(|datasets| validate(&datasets, roles, catalogs).map(|()| datasets))
        .and_then(|datasets| observed.then_some(datasets).ok_or("version"));
    Some(match outcome {
        Ok(datasets) => {
            let row_field_count: usize = datasets
                .iter()
                .map(|dataset| 1 + 2 * dataset.rows.len())
                .sum();
            let verified_rows = if datasets.len() == 1 {
                VERIFIED_PUBLISH_ROWS
            } else {
                VERIFIED_PUBLISH_ROWS / 2
            };
            let within_verified_rows = datasets
                .iter()
                .all(|dataset| dataset.rows.len() <= verified_rows);
            let non_row_fields = fields.len().saturating_sub(
                datasets
                    .iter()
                    .map(|dataset| dataset.rows.len() * 2)
                    .sum::<usize>(),
            );
            let max_total_rows = MAX_PORTABLE_WIDGET_FIELDS.saturating_sub(non_row_fields) / 2;
            let basic_publish_shape = within_verified_rows
                && (fields.len() == row_field_count
                    || ((fields.len() == row_field_count + 1
                        || fields.len() == row_field_count + 2)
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
                            == fields.len() - row_field_count));
            CopiedGraphRows::Editable {
                datasets,
                basic_publish_shape,
                max_total_rows,
                source_hosts: source_hosts.to_vec(),
            }
        }
        Err(reason) => CopiedGraphRows::Blocked { reason },
    })
}

// These exact settings belong to the independently observed fixed Global view
// Graph. They are retained verbatim by a row edit. The general 8.0 registry
// deliberately does not admit arbitrary values for them.
fn fixed_global_view_setting(field: &ZabbixWidgetField) -> bool {
    match (field.name.as_str(), field.field_type, &field.value) {
        (
            "lefty" | "righty" | "axisx" | "legend" | "ds.0.dataset_type",
            0,
            FieldValue::Integer { value: 0 },
        ) => true,
        ("show_hostnames", 0, FieldValue::Integer { value: 1 }) => true,
        ("time_period.from", 1, FieldValue::String { value }) => value == "now-1h",
        ("time_period.to", 1, FieldValue::String { value }) => value == "now",
        ("reference", 1, FieldValue::String { value }) => valid_code(value),
        _ => false,
    }
}

fn fixed_global_view_settings(widget: &Widget, fields: &[ZabbixWidgetField]) -> bool {
    matches!(
        widget,
        Widget::Zabbix {
            header: Some(zdashstitch_core::formats::WidgetHeader::Hidden),
            ..
        }
    ) && fields
        .iter()
        .filter(|field| fixed_global_view_setting(field))
        .count()
        == 9
        && fields
            .iter()
            .all(|field| fixed_global_view_setting(field) || row_dataset(&field.name) == Some(0))
}

fn inspect_fields<'a>(
    widget: &Widget,
    fields: &'a [ZabbixWidgetField],
    observed: bool,
) -> Result<Vec<DirectGraphRow<'a>>, &'static str> {
    let Widget::Zabbix {
        registry_state: RegistryState::Known,
        ..
    } = widget
    else {
        return Err("unknown");
    };
    let registry = AdapterProfile::V8_0.widget_capabilities();
    let rule = registry.find("svggraph").ok_or("unknown")?;
    let fixed_view = observed && fixed_global_view_settings(widget, fields);
    let mut names = BTreeSet::new();
    let mut datasets = BTreeMap::<usize, Dataset>::new();
    for field in fields {
        if !names.insert(&field.name) {
            return Err("ambiguous");
        }
        if field.registry_state != RegistryState::Known
            || !(WidgetFieldType::try_from(field.field_type)
                .is_ok_and(|kind| rule.knows_field(&field.name, kind))
                || (fixed_view && fixed_global_view_setting(field)))
        {
            return Err("unknown");
        }
        if matches!(field.name.as_str(), "reference" | "time_period._reference") {
            if let FieldValue::String { value } = &field.value
                && let Some(code) = if field.name == "reference" {
                    Some(value.as_str())
                } else {
                    value.strip_suffix("._timeperiod")
                }
                && valid_code(code)
            {
                continue;
            }
            return Err("links");
        }
        if field.name.ends_with("._reference") {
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
            ("itemids", Some(position), FieldValue::Metric { .. }) => {
                target.items.insert(position, field);
            }
            ("itemids", _, FieldValue::LldInstance { .. }) => return Err("lld"),
            ("itemids", _, _) => return Err("source"),
            ("color", Some(position), FieldValue::String { value }) if valid_color(value) => {
                target.colors.insert(position, field);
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
    let mut rows = Vec::new();
    for (dataset, source) in datasets {
        if !source.explicit
            || source.items.is_empty()
            || !source.items.keys().copied().eq(0..source.items.len())
            || !source.colors.keys().eq(source.items.keys())
        {
            return Err("ambiguous");
        }
        for ((order, item), (_, color)) in source.items.into_iter().zip(source.colors) {
            let FieldValue::Metric {
                catalog,
                metric,
                hosts,
            } = &item.value
            else {
                return Err("source");
            };
            let FieldValue::String { value } = &color.value else {
                return Err("ambiguous");
            };
            rows.push(DirectGraphRow {
                order,
                catalog,
                metric,
                hosts,
                color: Some(value),
                copied: Some(CopiedRowFields {
                    dataset,
                    item,
                    color,
                }),
            });
        }
    }
    Ok(rows)
}

fn editor_datasets(rows: &[DirectGraphRow<'_>]) -> Result<Vec<GraphDatasetRows>, &'static str> {
    let mut datasets: Vec<GraphDatasetRows> = Vec::new();
    for row in rows {
        let fields = row.copied.as_ref().ok_or("ambiguous")?;
        if row.order == 0 {
            datasets.push(GraphDatasetRows {
                dataset: fields.dataset,
                rows: Vec::new(),
            });
        }
        let current = datasets.last_mut().ok_or("ambiguous")?;
        current.rows.push(GraphRow {
            catalog_id: row.catalog.to_owned(),
            metric_id: row.metric.to_owned(),
            hosts: row.hosts.clone(),
            color: row.color.ok_or("ambiguous")?.to_owned(),
        });
    }
    Ok(datasets)
}

#[derive(Default)]
struct Dataset<'a> {
    explicit: bool,
    items: BTreeMap<usize, &'a ZabbixWidgetField>,
    colors: BTreeMap<usize, &'a ZabbixWidgetField>,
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
        if row.hosts.selection != Selection::Slot {
            return Err("source");
        }
        let slot = roles
            .get(&row.hosts.role)
            .and_then(|role| declared_slot(role, row.hosts.slot_id.as_deref()))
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
    let Widget::Zabbix { fields, .. } = &*widget else {
        return Err(reject("unknown"));
    };
    let non_row_fields = fields
        .iter()
        .filter(|field| !is_row_field(&field.name))
        .count();
    let total_rows = patch.iter().try_fold(0usize, |total, dataset| {
        total.checked_add(dataset.rows.len())
    });
    if patch.iter().any(|dataset| dataset.rows.is_empty())
        || total_rows
            .and_then(|total| total.checked_mul(2))
            .and_then(|total| total.checked_add(non_row_fields))
            .is_none_or(|total| total > MAX_PORTABLE_WIDGET_FIELDS)
    {
        return Err(reject("ambiguous"));
    }
    validate(&patch, roles, catalogs).map_err(reject)?;
    let original_rows = inspect_fields(widget, fields, true).map_err(reject)?;
    if editor_datasets(&original_rows).map_err(reject)? != expected {
        return Err(reject("ambiguous"));
    }
    if expected == patch {
        return Ok(());
    }
    let mut replacements = BTreeMap::new();
    for row in original_rows {
        let original = row.copied.ok_or_else(|| reject("ambiguous"))?;
        let dataset = patch
            .get(original.dataset)
            .ok_or_else(|| reject("ambiguous"))?;
        let desired = dataset.rows.get(row.order);
        replacements.insert(original.item.name.as_str(), desired.map(item_value));
        replacements.insert(original.color.name.as_str(), desired.map(color_value));
    }
    let mut additions = BTreeMap::new();
    for (before, after) in expected.iter().zip(&patch) {
        if after.rows.len() <= before.rows.len() {
            continue;
        }
        // Keep new sources next to their dataset in the physical field order.
        let last = fields
            .iter()
            .rfind(|field| row_dataset(&field.name) == Some(after.dataset))
            .ok_or_else(|| reject("ambiguous"))?;
        let prefix = format!("ds.{}", after.dataset);
        let mut added = Vec::new();
        for (order, row) in after.rows.iter().enumerate().skip(before.rows.len()) {
            added.push(ZabbixWidgetField {
                name: format!("{prefix}.itemids.{order}"),
                field_type: 4,
                registry_state: RegistryState::Known,
                value: item_value(row),
            });
            added.push(ZabbixWidgetField {
                name: format!("{prefix}.color.{order}"),
                field_type: 1,
                registry_state: RegistryState::Known,
                value: color_value(row),
            });
        }
        additions.insert(last.name.as_str(), added);
    }
    let mut result = Vec::with_capacity(fields.len());
    for field in fields {
        match replacements.remove(field.name.as_str()) {
            Some(None) => {}
            Some(Some(value)) => result.push(ZabbixWidgetField {
                value,
                ..field.clone()
            }),
            None => result.push(field.clone()),
        }
        if let Some(rows) = additions.remove(field.name.as_str()) {
            result.extend(rows);
        }
    }
    let actual = inspect_fields(widget, &result, true)
        .and_then(|rows| editor_datasets(&rows))
        .map_err(reject)?;
    if !replacements.is_empty() || !additions.is_empty() || actual != patch {
        return Err(reject("ambiguous"));
    }
    let Widget::Zabbix { fields, .. } = widget else {
        return Err(reject("unknown"));
    };
    *fields = result;
    Ok(())
}

fn item_value(row: &GraphRow) -> FieldValue {
    FieldValue::Metric {
        catalog: row.catalog_id.clone(),
        metric: row.metric_id.clone(),
        hosts: row.hosts.clone(),
    }
}

fn color_value(row: &GraphRow) -> FieldValue {
    FieldValue::String {
        value: row.color.clone(),
    }
}
