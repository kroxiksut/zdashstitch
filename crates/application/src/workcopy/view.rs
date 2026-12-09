// SPDX-License-Identifier: MIT OR Apache-2.0

//! Draft read model (P1-03H «Данные строки черновика», `ui/src/lib/shell/drafts.ts`)
//! and its materialization from Base + operations.
//!
//! Server data (dashboard, page and widget names) is returned as data and
//! never translated. Widget types are technical IDs; the UI translates them
//! through `widget.type.<id>` (O-035).

use serde_json::Value;
use zdashstitch_zabbix::{WidgetCapabilityRegistry, WidgetFieldType};

use super::WorkcopyError;
use super::formats::{DraftKind, WorkcopyFile};

mod static_widget;
pub use static_widget::StaticWidgetAppearance;
pub(crate) use static_widget::project as project_static_widget;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DraftOrigin {
    /// «Локальная»: created here or imported from a file (P4).
    Local,
    /// «Копия с сервера»: a workcopy over a server snapshot.
    ServerCopy,
}

impl DraftOrigin {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::ServerCopy => "server_copy",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DraftLocalState {
    Saved,
    Dirty,
}

impl DraftLocalState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Saved => "saved",
            Self::Dirty => "dirty",
        }
    }
}

/// Freshness axis E of P1-01C.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DraftFreshnessState {
    NotChecked,
    Current,
    Stale,
    Conflict,
    SourceMissing,
}

impl DraftFreshnessState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotChecked => "not_checked",
            Self::Current => "current",
            Self::Stale => "stale",
            Self::Conflict => "conflict",
            Self::SourceMissing => "source_missing",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DraftFreshness {
    pub state: DraftFreshnessState,
    /// Only for `current`: the last time the source was found unchanged.
    pub checked_at_ms: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DraftSource {
    /// Source `dashboardid` (server ID, local use only, never displayed).
    pub dashboardid: String,
    /// Server data captured at import.
    pub dashboard_name: String,
    /// Only for page copies; server data.
    pub page_name: Option<String>,
    /// 1-based position of the source page in Base; only for page copies.
    pub page_number: Option<u32>,
    /// Connection profile ID; the HTTP layer resolves the profile name.
    pub connection_id: String,
    pub server_version: String,
    /// Time of the final consistent read of Base.
    pub snapshot_at_ms: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DraftWidgetCounts {
    pub pages: u32,
    pub widgets: u32,
}

/// A dashboard created from this copy (O-022).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreatedDashboard {
    pub connection_id: String,
    /// Server data.
    pub name: String,
    pub created_at_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DraftSummary {
    pub local_id: String,
    pub kind: DraftKind,
    pub origin: DraftOrigin,
    /// User data.
    pub name: String,
    pub source: DraftSource,
    pub freshness: DraftFreshness,
    pub local_state: DraftLocalState,
    pub updated_at_ms: u64,
    pub counts: DraftWidgetCounts,
    pub created_dashboards: Vec<CreatedDashboard>,
}

/// A workcopy that could not be read. Listed so the user sees it; the file
/// is never modified or deleted by listing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DamagedDraft {
    pub local_id: String,
    pub code: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DraftList {
    /// Newest first, then by `local_id`.
    pub drafts: Vec<DraftSummary>,
    pub damaged: Vec<DamagedDraft>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DraftWidget {
    /// Server `widgetid`, a stable local address of the widget in Base.
    pub id: String,
    pub name: String,
    pub widget_type: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// The capability registry (P0-09) knows the type and every field and
    /// allows editing; `false` means «Editing not supported».
    pub editable: bool,
    pub unbound_sources: u32,
    pub blueprint_id: Option<String>,
    pub graph_appearance: Option<GraphAppearance>,
    pub item_appearance: Option<ItemAppearance>,
    pub static_appearance: Option<StaticWidgetAppearance>,
}

/// Local display-only projection; no values, server identifiers or raw fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ItemAppearance {
    pub background: Option<String>,
    pub value_color: Option<String>,
    pub description: Option<String>,
    pub host_name: Option<String>,
    pub item_name: Option<String>,
}

pub(crate) fn item_appearance(
    widget: &Value,
    registry: &WidgetCapabilityRegistry,
) -> Option<ItemAppearance> {
    if widget.get("type").and_then(Value::as_str) != Some("item") {
        return None;
    }
    let capability = registry.find("item")?;
    let fields = widget.get("fields").and_then(Value::as_array)?;
    if fields.len() > 512 {
        return None;
    }
    let text = |name: &str, max: usize| {
        let mut matches = fields
            .iter()
            .filter(|f| f.get("name").and_then(Value::as_str) == Some(name));
        let field = matches.next()?;
        if matches.next().is_some()
            || number(field.get("type")) != Some(1)
            || !capability.knows_field(name, WidgetFieldType::String)
        {
            return None;
        }
        field
            .get("value")?
            .as_str()
            .filter(|s| {
                !s.is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control)
            })
            .map(str::to_owned)
    };
    let color = |name: &str| {
        text(name, 6)
            .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(|s| s.to_ascii_uppercase())
    };
    Some(ItemAppearance {
        background: color("bg_color"),
        value_color: color("value_color"),
        description: text("description", 255),
        host_name: None,
        item_name: None,
    })
}

/// Restricted, non-secret presentation data. It is not a rendering or publish contract.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GraphAppearance {
    pub show_header: Option<bool>,
    pub colors: Vec<String>,
    pub legend: Option<bool>,
    pub legend_columns: Option<u8>,
    pub legend_statistic: Option<bool>,
    pub left_axis: Option<bool>,
    pub right_axis: Option<bool>,
    pub time_axis: Option<bool>,
    pub left_min: Option<String>,
    pub left_max: Option<String>,
    pub right_min: Option<String>,
    pub right_max: Option<String>,
    pub left_units: Option<String>,
    pub right_units: Option<String>,
    pub datasets: Vec<GraphDataset>,
    pub references: Vec<GraphReference>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GraphReference {
    pub kind: &'static str,
    pub target_name: Option<String>,
    pub source_kind: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GraphDataset {
    pub index: u16,
    pub label: Option<String>,
    pub colors: Vec<String>,
    pub host_patterns: Vec<String>,
    pub item_patterns: Vec<String>,
    pub draw_type: Option<u8>,
    pub width: Option<u8>,
    pub fill: Option<u8>,
    pub stacked: Option<bool>,
    pub unresolved_items: u32,
    pub sources: Vec<GraphSource>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GraphSource {
    pub host_name: Option<String>,
    pub item_name: Option<String>,
    pub units: String,
    pub color: Option<String>,
}

pub(crate) fn graph_appearance(widget: &Value) -> Option<GraphAppearance> {
    if widget.get("type").and_then(Value::as_str) != Some("svggraph") {
        return None;
    }
    let fields = widget.get("fields").and_then(Value::as_array)?;
    if fields.len() > 512 {
        return None;
    }
    let flag = |name: &str| {
        let mut matches = fields
            .iter()
            .filter(|f| f.get("name").and_then(Value::as_str) == Some(name));
        let field = matches.next()?;
        if matches.next().is_some() || number(field.get("type")) != Some(0) {
            return None;
        }
        match number(field.get("value")) {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        }
    };
    let small_setting = |name: &str, max: u8| {
        let mut matches = fields
            .iter()
            .filter(|field| field.get("name").and_then(Value::as_str) == Some(name));
        let field = matches.next()?;
        if matches.next().is_some() || number(field.get("type")) != Some(0) {
            return None;
        }
        number(field.get("value"))
            .and_then(|value| u8::try_from(value).ok())
            .filter(|value| (1..=max).contains(value))
    };
    let mut colors = Vec::new();
    let mut datasets: std::collections::BTreeMap<u16, GraphDataset> =
        std::collections::BTreeMap::new();
    let axis_text = |name: &str| {
        let mut matches = fields
            .iter()
            .filter(|f| f.get("name").and_then(Value::as_str) == Some(name));
        let field = matches.next()?;
        if matches.next().is_some() || number(field.get("type")) != Some(1) {
            return None;
        }
        field
            .get("value")?
            .as_str()
            .filter(|text| {
                !text.is_empty()
                    && text.chars().count() <= 64
                    && !text.chars().any(char::is_control)
            })
            .map(str::to_owned)
    };
    for field in fields.iter().take(512) {
        let Some(name) = field.get("name").and_then(Value::as_str) else {
            continue;
        };
        // Ambiguous duplicate names must never choose an arbitrary presentation value.
        if fields
            .iter()
            .filter(|other| other.get("name").and_then(Value::as_str) == Some(name))
            .take(2)
            .count()
            > 1
        {
            continue;
        }
        let parts: Vec<_> = name.split('.').collect();
        if let ["ds", dataset, rest @ ..] = parts.as_slice()
            && let Ok(index) = dataset.parse::<u16>()
            && index < 64
        {
            let dataset = datasets.entry(index).or_insert_with(|| GraphDataset {
                index,
                label: None,
                colors: Vec::new(),
                host_patterns: Vec::new(),
                item_patterns: Vec::new(),
                draw_type: None,
                width: None,
                fill: None,
                stacked: None,
                unresolved_items: 0,
                sources: Vec::new(),
            });
            let safe_text = || {
                field
                    .get("value")
                    .and_then(Value::as_str)
                    .filter(|v| {
                        !v.is_empty()
                            && v.chars().count() <= 255
                            && !v.chars().any(char::is_control)
                    })
                    .map(str::to_owned)
            };
            match rest {
                ["data_set_label"] if number(field.get("type")) == Some(1) => {
                    dataset.label = safe_text()
                }
                ["hosts", row]
                    if row.parse::<u16>().is_ok() && number(field.get("type")) == Some(1) =>
                {
                    if let Some(value) = safe_text() {
                        dataset.host_patterns.push(value);
                    }
                }
                ["items", row]
                    if row.parse::<u16>().is_ok() && number(field.get("type")) == Some(1) =>
                {
                    if let Some(value) = safe_text() {
                        dataset.item_patterns.push(value);
                    }
                }
                ["type"] if number(field.get("type")) == Some(0) => {
                    dataset.draw_type = number(field.get("value"))
                        .and_then(|v| u8::try_from(v).ok())
                        .filter(|v| *v <= 3)
                }
                ["width"] if number(field.get("type")) == Some(0) => {
                    dataset.width = number(field.get("value"))
                        .and_then(|v| u8::try_from(v).ok())
                        .filter(|v| *v <= 10)
                }
                ["fill"] if number(field.get("type")) == Some(0) => {
                    dataset.fill = number(field.get("value"))
                        .and_then(|v| u8::try_from(v).ok())
                        .filter(|v| *v <= 10)
                }
                ["stacked"] if number(field.get("type")) == Some(0) => {
                    dataset.stacked = match number(field.get("value")) {
                        Some(0) => Some(false),
                        Some(1) => Some(true),
                        _ => None,
                    }
                }
                ["itemids", row]
                    if row.parse::<u16>().is_ok() && number(field.get("type")) == Some(4) =>
                {
                    dataset.unresolved_items = dataset.unresolved_items.saturating_add(1)
                }
                ["itemids", _, "_reference"] => {
                    dataset.unresolved_items = dataset.unresolved_items.saturating_add(1)
                }
                ["color"] | ["color", _] if number(field.get("type")) == Some(1) => {
                    if let Some(value) = field
                        .get("value")
                        .and_then(Value::as_str)
                        .filter(|v| v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))
                    {
                        dataset.colors.push(value.to_ascii_uppercase());
                    }
                }
                _ => {}
            }
        }
        if !matches!(parts.as_slice(), ["ds", dataset, "color"] if dataset.parse::<u16>().is_ok())
            && !matches!(parts.as_slice(), ["ds", dataset, "color", row] if dataset.parse::<u16>().is_ok() && row.parse::<u16>().is_ok())
        {
            continue;
        }
        if number(field.get("type")) != Some(1) {
            continue;
        }
        if let Some(value) = field
            .get("value")
            .and_then(Value::as_str)
            .filter(|v| v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            colors.push(value.to_ascii_uppercase());
        }
    }
    Some(GraphAppearance {
        show_header: match number(widget.get("view_mode")) {
            Some(0) => Some(true),
            Some(1) => Some(false),
            _ => None,
        },
        colors,
        legend: flag("legend"),
        legend_columns: small_setting("legend_columns", 4),
        legend_statistic: flag("legend_statistic"),
        left_axis: flag("lefty"),
        right_axis: flag("righty"),
        time_axis: flag("axisx"),
        left_min: axis_text("lefty_min"),
        left_max: axis_text("lefty_max"),
        right_min: axis_text("righty_min"),
        right_max: axis_text("righty_max"),
        left_units: if flag("lefty_units") == Some(true) {
            axis_text("lefty_static_units")
        } else {
            None
        },
        right_units: if flag("righty_units") == Some(true) {
            axis_text("righty_static_units")
        } else {
            None
        },
        datasets: datasets.into_values().collect(),
        references: Vec::new(),
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DraftPage {
    /// Server `dashboard_pageid`.
    pub id: String,
    pub name: String,
    /// Seconds; `None` means the dashboard default.
    pub display_period: Option<u32>,
    pub widgets: Vec<DraftWidget>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DashboardProperties {
    pub display_period: u32,
    pub auto_start: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DraftDetail {
    pub summary: DraftSummary,
    pub pages: Vec<DraftPage>,
    /// Only for dashboard drafts.
    pub properties: Option<DashboardProperties>,
}

pub(crate) fn summary(file: &WorkcopyFile) -> DraftSummary {
    DraftSummary {
        local_id: file.workcopy_id.clone(),
        kind: file.kind,
        origin: DraftOrigin::ServerCopy,
        name: file.name.clone(),
        source: DraftSource {
            dashboardid: file.source.dashboardid.clone(),
            dashboard_name: file.source.dashboard_name.clone(),
            page_name: file.source.page.as_ref().map(|page| page.page_name.clone()),
            page_number: file.source.page.as_ref().map(|page| page.page_number),
            connection_id: file.source.connection_id.clone(),
            server_version: file.source.server_version.clone(),
            snapshot_at_ms: file.base.read_at_ms,
        },
        freshness: DraftFreshness {
            state: DraftFreshnessState::Current,
            checked_at_ms: Some(file.base.source_checked_at_ms),
        },
        local_state: DraftLocalState::Saved,
        updated_at_ms: file.updated_at_ms,
        counts: DraftWidgetCounts {
            pages: file.base.page_count,
            widgets: file.base.widget_count,
        },
        created_dashboards: file
            .created_dashboards
            .iter()
            .map(|created| CreatedDashboard {
                connection_id: created.connection_id.clone(),
                name: created.name.clone(),
                created_at_ms: created.created_at_ms,
            })
            .collect(),
    }
}

fn number(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

fn small(value: Option<&Value>) -> u32 {
    number(value)
        .and_then(|number| u32::try_from(number).ok())
        .unwrap_or(0)
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Whether the registry allows editing this widget: known type with the
/// `edit` flag and every field known with its type and not fixed — the mark
/// is per field, so a simple classic graph (`itemid.#`, only resent
/// unchanged) is not editable while a `graphid` graph is.
pub(crate) fn widget_editable(widget: &Value, registry: &WidgetCapabilityRegistry) -> bool {
    let Some(capability) = widget
        .get("type")
        .and_then(Value::as_str)
        .and_then(|widget_type| registry.find(widget_type))
    else {
        return false;
    };
    capability.flags.edit
        && widget
            .get("fields")
            .and_then(Value::as_array)
            .is_some_and(|fields| {
                fields.iter().all(|field| {
                    let name = field.get("name").and_then(Value::as_str);
                    let field_type = number(field.get("type"))
                        .and_then(|number| u16::try_from(number).ok())
                        .and_then(|number| WidgetFieldType::try_from(number).ok());
                    matches!((name, field_type), (Some(name), Some(field_type))
                        if capability.field_editable(name, field_type))
                })
            })
}

#[cfg(test)]
pub(crate) fn page_view(page: &Value, registry: &WidgetCapabilityRegistry) -> DraftPage {
    page_view_for_version(page, registry, None)
}

pub(super) fn page_view_for_version(
    page: &Value,
    registry: &WidgetCapabilityRegistry,
    server_version: Option<&str>,
) -> DraftPage {
    let widgets = page
        .get("widgets")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    DraftPage {
        id: text(page, "dashboard_pageid"),
        name: text(page, "name"),
        display_period: number(page.get("display_period"))
            .and_then(|seconds| u32::try_from(seconds).ok())
            .filter(|seconds| *seconds > 0),
        widgets: widgets
            .iter()
            .map(|widget| DraftWidget {
                id: text(widget, "widgetid"),
                name: text(widget, "name"),
                widget_type: text(widget, "type"),
                x: small(widget.get("x")),
                y: small(widget.get("y")),
                width: small(widget.get("width")),
                height: small(widget.get("height")),
                editable: widget_editable(widget, registry),
                unbound_sources: 0,
                blueprint_id: None,
                graph_appearance: graph_appearance(widget),
                item_appearance: item_appearance(widget, registry),
                static_appearance: server_version
                    .and_then(|version| static_widget::project(widget, version)),
            })
            .collect(),
    }
}

pub(super) fn attach_graph_names(
    page: &Value,
    view: &mut DraftPage,
    metadata: &super::formats::LocalMetadata,
) {
    attach_graph_names_for_version(page, view, metadata, None);
}

fn attach_graph_names_for_version(
    page: &Value,
    view: &mut DraftPage,
    metadata: &super::formats::LocalMetadata,
    version: Option<&str>,
) {
    let is_v8 = version.is_some_and(|v| v.starts_with("8.0."));
    let Some(widgets) = page.get("widgets").and_then(Value::as_array) else {
        return;
    };
    type Provider<'a> = (usize, &'a str, Option<&'a str>);
    let mut providers: std::collections::BTreeMap<&str, Vec<Provider<'_>>> =
        std::collections::BTreeMap::new();
    for (index, raw) in widgets.iter().enumerate() {
        let Some(fields) = raw.get("fields").and_then(Value::as_array) else {
            continue;
        };
        let name = raw.get("name").and_then(Value::as_str).filter(|v| {
            !v.is_empty() && v.chars().count() <= 255 && !v.chars().any(char::is_control)
        });
        for field in fields {
            if field.get("name").and_then(Value::as_str) == Some("reference")
                && number(field.get("type")) == Some(1)
                && let Some(value) = field
                    .get("value")
                    .and_then(Value::as_str)
                    .filter(|v| !v.is_empty() && v.len() <= 32)
            {
                let widget_type = raw.get("type").and_then(Value::as_str).unwrap_or_default();
                providers
                    .entry(value)
                    .or_default()
                    .push((index, widget_type, name));
            }
        }
    }
    for (consumer_index, (raw, widget)) in widgets.iter().zip(&mut view.widgets).enumerate() {
        if let Some(item) = widget.item_appearance.as_mut()
            && let Some(fields) = raw.get("fields").and_then(Value::as_array)
            && fields.len() <= 512
        {
            let mut candidates = fields.iter().filter(|f| {
                f.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| name == "itemid" || name.starts_with("itemid."))
            });
            let override_present = fields.iter().any(|f| {
                f.get("name").and_then(Value::as_str).is_some_and(|name| {
                    name == "override_hostid" || name.starts_with("override_hostid.")
                })
            });
            if let Some(field) = candidates.next()
                && candidates.next().is_none()
                && !override_present
                && field.get("name").and_then(Value::as_str) == Some("itemid.0")
                && number(field.get("type")) == Some(4)
                && let Some(stored) = field
                    .get("value")
                    .and_then(Value::as_str)
                    .filter(|id| *id != "0" && zdashstitch_zabbix::is_zabbix_id(id))
                    .and_then(|id| metadata.items.get(id))
            {
                let safe = |name: &Option<String>| {
                    name.as_ref()
                        .filter(|s| {
                            !s.trim().is_empty()
                                && s.chars().count() <= 255
                                && !s.chars().any(char::is_control)
                        })
                        .cloned()
                };
                item.host_name = safe(&stored.owner_name);
                item.item_name = safe(&stored.display_name);
            }
        }
        let Some(appearance) = widget.graph_appearance.as_mut() else {
            continue;
        };
        let Some(fields) = raw.get("fields").and_then(Value::as_array) else {
            continue;
        };
        for field in fields.iter().take(512) {
            let Some(name) = field
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| name.ends_with("._reference"))
            else {
                continue;
            };
            let parts: Vec<_> = name.split('.').collect();
            let kind = match parts.as_slice() {
                ["time_period", "_reference"] => "time",
                ["ds", dataset, "itemids", item, "_reference"]
                    if dataset.parse::<u16>().is_ok() && item.parse::<u16>().is_ok() =>
                {
                    "item"
                }
                ["ds", dataset, "override_hostid", "_reference"]
                    if dataset.parse::<u16>().is_ok() =>
                {
                    "host"
                }
                _ => "other",
            };
            let duplicate = fields
                .iter()
                .filter(|other| other.get("name").and_then(Value::as_str) == Some(name))
                .take(2)
                .count()
                > 1;
            let target_name = if number(field.get("type")) == Some(1) && !duplicate {
                field
                    .get("value")
                    .and_then(Value::as_str)
                    .and_then(|value| value.split_once('.'))
                    .filter(|(reference, _)| *reference != "DASHBOARD")
                    .filter(|(_, channel)| {
                        matches!(
                            (kind, *channel),
                            ("time", "_timeperiod") | ("item", "_itemid") | ("host", "_hostid")
                        )
                    })
                    .and_then(|(reference, _)| providers.get(reference))
                    .and_then(|sources| match sources.as_slice() {
                        [(index, widget_type, Some(name))]
                            if *index != consumer_index
                                && match kind {
                                    "time" => {
                                        matches!(
                                            *widget_type,
                                            "svggraph" | "graph" | "graphprototype"
                                        ) || (*widget_type == "scatterplot" && is_v8)
                                    }
                                    "item" => {
                                        matches!(*widget_type, "itemhistory" | "itemnavigator")
                                            || (matches!(
                                                *widget_type,
                                                "svggraph" | "honeycomb" | "scatterplot"
                                            ) && is_v8)
                                    }
                                    "host" => {
                                        matches!(
                                            *widget_type,
                                            "geomap" | "map" | "honeycomb" | "tophosts"
                                        ) || (*widget_type == "hostnavigator" && is_v8)
                                    }
                                    _ => false,
                                } =>
                        {
                            Some((*name).to_owned())
                        }
                        _ => None,
                    })
            } else {
                None
            };
            let dashboard_source = number(field.get("type")) == Some(1)
                && !duplicate
                && matches!(
                    (kind, field.get("value").and_then(Value::as_str)),
                    ("time", Some("DASHBOARD._timeperiod")) | ("host", Some("DASHBOARD._hostid"))
                );
            let source_kind = if dashboard_source {
                "dashboard"
            } else if target_name.is_some() {
                "widget"
            } else {
                "unknown"
            };
            if appearance.references.len() < 64 {
                appearance.references.push(GraphReference {
                    kind,
                    target_name,
                    source_kind,
                });
            }
        }
        for field in fields.iter().take(512) {
            let Some(name) = field.get("name").and_then(Value::as_str) else {
                continue;
            };
            if fields
                .iter()
                .filter(|other| other.get("name").and_then(Value::as_str) == Some(name))
                .take(2)
                .count()
                > 1
            {
                continue;
            }
            let parts: Vec<_> = name.split('.').collect();
            let ["ds", dataset, "itemids", row] = parts.as_slice() else {
                continue;
            };
            let (Ok(dataset), Ok(_)) = (dataset.parse::<u16>(), row.parse::<u16>()) else {
                continue;
            };
            if number(field.get("type")) != Some(4) {
                continue;
            }
            let Some(item) = field
                .get("value")
                .and_then(Value::as_str)
                .and_then(|id| metadata.items.get(id))
            else {
                continue;
            };
            let Some(dataset) = appearance
                .datasets
                .iter_mut()
                .find(|entry| entry.index == dataset)
            else {
                continue;
            };
            if item.display_name.is_none() && item.owner_name.is_none() {
                continue;
            }
            let color_name = format!("ds.{}.color.{row}", dataset.index);
            let mut colors = fields.iter().filter(|field| {
                field.get("name").and_then(Value::as_str) == Some(color_name.as_str())
            });
            let color = colors.next().and_then(|field| {
                (number(field.get("type")) == Some(1))
                    .then(|| field.get("value").and_then(Value::as_str))
                    .flatten()
                    .filter(|v| v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))
                    .map(str::to_ascii_uppercase)
            });
            let color = if colors.next().is_some() { None } else { color };
            dataset.sources.push(GraphSource {
                host_name: item.owner_name.clone(),
                item_name: item.display_name.clone(),
                units: item.units.clone(),
                color,
            });
            if item.display_name.is_some() && item.owner_name.is_some() {
                dataset.unresolved_items = dataset.unresolved_items.saturating_sub(1);
            }
        }
    }
    for widget in &mut view.widgets {
        if widget.item_appearance.as_ref().is_some_and(|item| {
            item.background.is_none()
                && item.value_color.is_none()
                && item.description.is_none()
                && item.host_name.is_none()
                && item.item_name.is_none()
        }) {
            widget.item_appearance = None;
        }
    }
}

/// Dashboard properties as in Zabbix (P1-01B §2a): default page period and
/// «Start slideshow automatically».
pub(crate) fn dashboard_properties(raw: &Value) -> DashboardProperties {
    DashboardProperties {
        display_period: small(raw.get("display_period")),
        auto_start: number(raw.get("auto_start")) == Some(1),
    }
}

/// Position of the selected page in Base.
pub(crate) fn find_page<'a>(raw: &'a Value, dashboard_pageid: &str) -> Option<(usize, &'a Value)> {
    raw.get("pages")
        .and_then(Value::as_array)?
        .iter()
        .enumerate()
        .find(|(_, page)| {
            page.get("dashboard_pageid").and_then(Value::as_str) == Some(dashboard_pageid)
        })
}

fn unique_page<'a>(pages: &'a [Value], id: &str) -> Option<&'a Value> {
    if id == "0" || !zdashstitch_zabbix::is_zabbix_id(id) {
        return None;
    }
    let mut matches = pages
        .iter()
        .filter(|raw| raw.get("dashboard_pageid").and_then(Value::as_str) == Some(id));
    let page = matches.next()?;
    matches.next().is_none().then_some(page)
}

/// Pages, widgets and geometry from Base. The service applies local
/// structural operations after building this view.
pub(crate) fn materialize(
    file: &WorkcopyFile,
    raw: &Value,
    registry: &WidgetCapabilityRegistry,
) -> Result<DraftDetail, WorkcopyError> {
    let summary = summary(file);
    let all_pages = raw
        .get("pages")
        .and_then(Value::as_array)
        .ok_or_else(|| WorkcopyError::new("snapshot_corrupt"))?;
    let version = Some(file.source.server_version.as_str());
    let (mut pages, properties) = match (&file.kind, &file.source.page) {
        (DraftKind::Dashboard, _) => (
            all_pages
                .iter()
                .map(|page| page_view_for_version(page, registry, version))
                .collect(),
            Some(dashboard_properties(raw)),
        ),
        (DraftKind::Page, Some(selector)) => {
            let (_, page) = find_page(raw, &selector.dashboard_pageid)
                .ok_or_else(|| WorkcopyError::new("workcopy_corrupt"))?;
            (vec![page_view_for_version(page, registry, version)], None)
        }
        (DraftKind::Page, None) => return Err(WorkcopyError::new("workcopy_corrupt")),
    };
    for page in &mut pages {
        if let Some(raw) = unique_page(all_pages, &page.id) {
            attach_graph_names_for_version(
                raw,
                page,
                &file.local_metadata,
                Some(&file.source.server_version),
            );
        }
        for widget in &mut page.widgets {
            if widget.item_appearance.as_ref().is_some_and(|item| {
                item.background.is_none()
                    && item.value_color.is_none()
                    && item.description.is_none()
                    && item.host_name.is_none()
                    && item.item_name.is_none()
            }) {
                widget.item_appearance = None;
            }
        }
    }
    Ok(DraftDetail {
        summary,
        pages,
        properties,
    })
}

#[cfg(test)]
mod graph_preview_tests {
    use super::{
        attach_graph_names, attach_graph_names_for_version, graph_appearance, page_view,
        unique_page,
    };
    use crate::workcopy::formats::{ItemMetadataState, LocalMetadata};
    use serde_json::json;
    use zdashstitch_zabbix::WidgetCapabilityRegistry;

    #[test]
    fn preview_names_require_a_unique_page_identity() {
        let pages = vec![
            json!({"dashboard_pageid":"1"}),
            json!({"dashboard_pageid":"2"}),
        ];
        assert!(unique_page(&pages, "1").is_some());
        assert!(unique_page(&pages, "3").is_none());
        let duplicates = vec![
            json!({"dashboard_pageid":"1"}),
            json!({"dashboard_pageid":"1"}),
        ];
        assert!(unique_page(&duplicates, "1").is_none());
    }

    #[test]
    fn item_preview_uses_versioned_fields_and_only_unambiguous_local_names() {
        use crate::workcopy::formats::StoredItemMetadata;
        let mut page = json!({"widgets":[{"type":"item","fields":[
            {"type":4,"name":"itemid.0","value":"123"},
            {"type":1,"name":"bg_color","value":"aabbcc"},
            {"type":1,"name":"description","value":"CPU"},
            {"type":1,"name":"value_color","value":"bad;css"}
        ]}]});
        let metadata = LocalMetadata {
            items_state: ItemMetadataState::Complete,
            items: [(
                "123".into(),
                StoredItemMetadata {
                    value_type: 3,
                    units: "secret".into(),
                    valuemapid: None,
                    display_name: Some("Memory".into()),
                    owner_name: Some("Node".into()),
                },
            )]
            .into(),
            value_maps: Default::default(),
            missing_items: 0,
        };
        let mut result = page_view(&page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&page, &mut result, &metadata);
        let item = result.widgets[0]
            .item_appearance
            .as_ref()
            .unwrap_or_else(|| panic!("item appearance"));
        assert_eq!(item.background.as_deref(), Some("AABBCC"));
        assert_eq!(item.description, None);
        assert_eq!(item.value_color, None);
        assert_eq!(item.host_name.as_deref(), Some("Node"));
        assert_eq!(item.item_name.as_deref(), Some("Memory"));
        assert!(!format!("{item:?}").contains("123"));
        assert!(!format!("{item:?}").contains("secret"));
        let mut partial = metadata.clone();
        partial
            .items
            .get_mut("123")
            .unwrap_or_else(|| panic!("fixture item"))
            .owner_name = Some("   ".into());
        let mut partial_view = page_view(&page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&page, &mut partial_view, &partial);
        let partial_item = partial_view.widgets[0]
            .item_appearance
            .as_ref()
            .unwrap_or_else(|| panic!("partial item appearance"));
        assert_eq!(partial_item.host_name, None);
        assert_eq!(partial_item.item_name.as_deref(), Some("Memory"));
        let mut invalid_page = page.clone();
        invalid_page["widgets"][0]["fields"][0]["value"] = json!("0");
        partial
            .items
            .insert("0".into(), metadata.items["123"].clone());
        let mut invalid_view = page_view(&invalid_page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&invalid_page, &mut invalid_view, &partial);
        assert_eq!(
            invalid_view.widgets[0]
                .item_appearance
                .as_ref()
                .unwrap_or_else(|| panic!("item appearance for invalid ID"))
                .item_name,
            None
        );
        let mut reference_page = page.clone();
        reference_page["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture widget fields"))
            .push(json!({"type":1,"name":"itemid._reference","value":"ABCDE._itemid"}));
        let mut reference_view = page_view(&reference_page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&reference_page, &mut reference_view, &metadata);
        assert_eq!(
            reference_view.widgets[0]
                .item_appearance
                .as_ref()
                .unwrap_or_else(|| panic!("item appearance for reference"))
                .item_name,
            None
        );
        let mut old = page_view(&page, &WidgetCapabilityRegistry::v7_4());
        attach_graph_names(&page, &mut old, &metadata);
        assert_eq!(
            old.widgets[0]
                .item_appearance
                .as_ref()
                .unwrap_or_else(|| panic!("7.4 item appearance"))
                .description
                .as_deref(),
            Some("CPU")
        );
        page["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture widget fields"))
            .push(json!({"type":3,"name":"override_hostid.0","value":"456"}));
        let mut overridden = page_view(&page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&page, &mut overridden, &metadata);
        assert_eq!(
            overridden.widgets[0]
                .item_appearance
                .as_ref()
                .unwrap_or_else(|| panic!("item appearance with override"))
                .host_name,
            None
        );
        page["widgets"][0]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fixture widget fields"))
            .push(json!({"type":1,"name":"bg_color","value":"000000"}));
        let mut ambiguous = page_view(&page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&page, &mut ambiguous, &metadata);
        assert!(ambiguous.widgets[0].item_appearance.is_none());
    }

    #[test]
    fn graph_appearance_accepts_only_safe_display_fields() {
        let graph = json!({"type":"svggraph", "fields":[
            {"name":"ds.0.color.0", "type":"1", "value":"ab12ef"},
            {"name":"ds.0.color.1", "type":"1", "value":"red;display:none"},
            {"name":"ds.1.color", "type":1, "value":"012345"},
            {"name":"legend", "type":"0", "value":"0"},
            {"name":"legend_columns", "type":0, "value":3},
            {"name":"lefty", "type":0, "value":1},
            {"name":"axisx", "type":0, "value":0},
            {"name":"lefty_min", "type":1, "value":"0"},
            {"name":"lefty_max", "type":1, "value":"100"},
            {"name":"lefty_units", "type":0, "value":1},
            {"name":"lefty_static_units", "type":1, "value":"%"},
            {"name":"ds.0.hosts.0", "type":1, "value":"db-*"},
            {"name":"ds.0.items.0", "type":1, "value":"Memory*"},
            {"name":"ds.0.type", "type":0, "value":3},
            {"name":"ds.0.width", "type":0, "value":4},
            {"name":"ds.0.fill", "type":0, "value":7},
            {"name":"ds.0.stacked", "type":0, "value":1},
            {"name":"legend_statistic", "type":0, "value":1},
            {"name":"ds.0.itemids.0", "type":4, "value":"987654321"},
            {"name":"itemid.0", "type":4, "value":"123"}
        ]});
        let style = graph_appearance(&graph).unwrap_or_else(|| panic!("graph appearance"));
        assert_eq!(style.colors, ["AB12EF", "012345"]);
        assert_eq!(style.legend, Some(false));
        assert_eq!(style.legend_columns, Some(3));
        assert_eq!(style.left_axis, Some(true));
        assert_eq!(style.time_axis, Some(false));
        assert_eq!(style.right_axis, None);
        assert_eq!(style.left_min.as_deref(), Some("0"));
        assert_eq!(style.left_max.as_deref(), Some("100"));
        assert_eq!(style.left_units.as_deref(), Some("%"));
        assert_eq!(style.datasets[0].host_patterns, ["db-*"]);
        assert_eq!(style.datasets[0].item_patterns, ["Memory*"]);
        assert_eq!(style.datasets[0].draw_type, Some(3));
        assert_eq!(style.datasets[0].width, Some(4));
        assert_eq!(style.datasets[0].fill, Some(7));
        assert_eq!(style.datasets[0].stacked, Some(true));
        assert_eq!(style.legend_statistic, Some(true));
        assert_eq!(style.datasets[0].colors, ["AB12EF"]);
        assert_eq!(style.datasets[1].colors, ["012345"]);
        assert_eq!(style.datasets[0].unresolved_items, 1);
        assert!(!format!("{style:?}").contains("987654321"));
        let automatic = json!({"type":"svggraph", "fields":[
            {"name":"lefty_units", "type":0, "value":0},
            {"name":"lefty_static_units", "type":1, "value":"stale"},
            {"name":"ds.0.itemids.0._reference", "type":1, "value":"hidden"}
        ]});
        let automatic = graph_appearance(&automatic).unwrap_or_else(|| panic!("graph appearance"));
        assert_eq!(automatic.left_units, None);
        assert_eq!(automatic.datasets[0].unresolved_items, 1);
        assert!(!format!("{automatic:?}").contains("hidden"));
        assert!(graph_appearance(&json!({"type":"clock", "fields":[]})).is_none());
        let duplicate = json!({"type":"svggraph", "fields":[
            {"name":"ds.0.width", "type":0, "value":2},
            {"name":"ds.0.width", "type":0, "value":7}
        ]});
        let duplicate = graph_appearance(&duplicate).unwrap_or_else(|| panic!("graph"));
        assert!(duplicate.datasets.is_empty());
        let oversized = json!({"type":"svggraph", "fields":vec![json!({}); 513]});
        assert!(graph_appearance(&oversized).is_none());
    }

    #[test]
    fn references_identify_only_unique_named_widgets_on_the_same_page() {
        let mut page = json!({"dashboard_pageid":"1", "widgets":[
            {"widgetid":"2", "type":"svggraph", "name":"Consumer", "fields":[{"name":"time_period._reference","type":1,"value":"ABCDE._timeperiod"}]},
            {"widgetid":"3", "type":"graph", "name":"Provider", "fields":[{"name":"reference","type":1,"value":"ABCDE"}]}
        ]});
        let metadata = LocalMetadata {
            items_state: ItemMetadataState::NotNeeded,
            items: Default::default(),
            value_maps: Default::default(),
            missing_items: 0,
        };
        let mut result = page_view(&page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&page, &mut result, &metadata);
        let reference = &result.widgets[0]
            .graph_appearance
            .as_ref()
            .unwrap_or_else(|| panic!("graph"))
            .references[0];
        assert_eq!(reference.target_name.as_deref(), Some("Provider"));
        assert!(!format!("{reference:?}").contains("ABCDE"));
        page["widgets"][1]["type"] = json!("clock");
        let mut incompatible = page_view(&page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&page, &mut incompatible, &metadata);
        assert!(
            incompatible.widgets[0]
                .graph_appearance
                .as_ref()
                .unwrap_or_else(|| panic!("graph"))
                .references[0]
                .target_name
                .is_none()
        );
        page["widgets"][1]["type"] = json!("graph");
        page["widgets"][0]["fields"][0]["value"] = json!("ABCDE._hostid");
        let mut wrong_channel = page_view(&page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&page, &mut wrong_channel, &metadata);
        assert!(
            wrong_channel.widgets[0]
                .graph_appearance
                .as_ref()
                .unwrap_or_else(|| panic!("graph"))
                .references[0]
                .target_name
                .is_none()
        );
        page["widgets"][0]["fields"][0]["value"] = json!("ABCDE._timeperiod");
        let mut other_page = page.clone();
        other_page["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"))
            .pop();
        let mut separated = page_view(&other_page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&other_page, &mut separated, &metadata);
        assert!(
            separated.widgets[0]
                .graph_appearance
                .as_ref()
                .unwrap_or_else(|| panic!("graph"))
                .references[0]
                .target_name
                .is_none()
        );
        let mut unnamed_duplicate = page.clone();
        unnamed_duplicate["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"))
            .push(
                json!({"type":"graph", "fields":[{"name":"reference","type":1,"value":"ABCDE"}]}),
            );
        let mut ambiguous = page_view(&unnamed_duplicate, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&unnamed_duplicate, &mut ambiguous, &metadata);
        assert!(
            ambiguous.widgets[0]
                .graph_appearance
                .as_ref()
                .unwrap_or_else(|| panic!("graph"))
                .references[0]
                .target_name
                .is_none()
        );
        page["widgets"][1]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .push(json!({"name":"reference","type":1,"value":"ABCDE"}));
        let mut result = page_view(&page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&page, &mut result, &metadata);
        assert!(
            result.widgets[0]
                .graph_appearance
                .as_ref()
                .unwrap_or_else(|| panic!("graph"))
                .references[0]
                .target_name
                .is_none()
        );
    }

    #[test]
    fn synthetic_zabbix_8_snapshot_handles_item_and_dashboard_references_conservatively() {
        // The base fixture is synthetic, not a laboratory capture. Field forms are documented
        // by Zabbix 8.0 Graph widget fields and the itemnavigator manifest.
        let dashboard: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../fixtures/zabbix/8.0/dashboard-get-synthetic.json"
        ))
        .unwrap_or_else(|error| panic!("synthetic dashboard: {error}"));
        let mut page = dashboard["pages"][0].clone();
        let widgets = page["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"));
        widgets.push(json!({"widgetid":"8290", "type":"itemnavigator", "name":"Navigator", "fields":[{"name":"reference","type":"1","value":"NAVIG"}]}));
        let graph = &mut widgets[1];
        graph["fields"].as_array_mut().unwrap_or_else(|| panic!("fields")).extend([
            json!({"name":"ds.1.itemids.0._reference","type":"1","value":"NAVIG._itemid"}),
            json!({"name":"time_period._reference","type":"1","value":"DASHBOARD._timeperiod"}),
            json!({"name":"ds.1.override_hostid._reference","type":"1","value":"DASHBOARD._hostid"}),
        ]);
        let metadata = LocalMetadata {
            items_state: ItemMetadataState::NotNeeded,
            items: Default::default(),
            value_maps: Default::default(),
            missing_items: 0,
        };
        let mut view = page_view(&page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&page, &mut view, &metadata);
        let refs = &view.widgets[1]
            .graph_appearance
            .as_ref()
            .unwrap_or_else(|| panic!("graph"))
            .references;
        assert_eq!(refs.len(), 3);
        assert_eq!(refs[0].kind, "item");
        assert_eq!(refs[0].target_name.as_deref(), Some("Navigator"));
        assert_eq!(refs[0].source_kind, "widget");
        assert_eq!(refs[1].kind, "time");
        assert_eq!(refs[1].target_name, None);
        assert_eq!(refs[1].source_kind, "dashboard");
        assert_eq!(refs[2].kind, "host");
        assert_eq!(refs[2].target_name, None);
        assert_eq!(refs[2].source_kind, "dashboard");

        let mut invalid = page.clone();
        invalid["widgets"][1]["fields"].as_array_mut().unwrap_or_else(|| panic!("fields")).extend([
            json!({"name":"ds.2.override_hostid._reference","type":"1","value":"DASHBOARD._timeperiod"}),
            json!({"name":"unknown_hostid._reference","type":"1","value":"DASHBOARD._hostid"}),
            json!({"name":"time_period._reference","type":"1","value":"DASHBOARD._timeperiod"})
        ]);
        let mut invalid_view = page_view(&invalid, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&invalid, &mut invalid_view, &metadata);
        let invalid_refs = &invalid_view.widgets[1]
            .graph_appearance
            .as_ref()
            .unwrap_or_else(|| panic!("graph"))
            .references;
        assert!(
            invalid_refs
                .iter()
                .filter(|r| r.kind == "time")
                .all(|r| r.source_kind == "unknown")
        );
        assert_eq!(invalid_refs[3].source_kind, "unknown");
        assert_eq!(invalid_refs[4].source_kind, "unknown");

        // The same Graph output exists in 8.0 but is not advertised by 7.4.
        page["widgets"][7]["type"] = json!("svggraph");
        let mut eight = page_view(&page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names_for_version(&page, &mut eight, &metadata, Some("8.0.0"));
        assert_eq!(
            eight.widgets[1]
                .graph_appearance
                .as_ref()
                .unwrap_or_else(|| panic!("graph"))
                .references[0]
                .target_name
                .as_deref(),
            Some("Navigator")
        );
        let mut seven = page_view(&page, &WidgetCapabilityRegistry::v7_4());
        attach_graph_names_for_version(&page, &mut seven, &metadata, Some("7.4.16"));
        assert!(
            seven.widgets[1]
                .graph_appearance
                .as_ref()
                .unwrap_or_else(|| panic!("graph"))
                .references[0]
                .target_name
                .is_none()
        );

        // Duplicate receiving fields are ambiguous even if both names exist.
        page["widgets"][7]["type"] = json!("itemnavigator");
        page["widgets"][1]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("fields"))
            .push(json!({"name":"ds.1.itemids.0._reference","type":"1","value":"NAVIG._itemid"}));
        let mut view = page_view(&page, &WidgetCapabilityRegistry::v8_0());
        attach_graph_names(&page, &mut view, &metadata);
        assert!(
            view.widgets[1]
                .graph_appearance
                .as_ref()
                .unwrap_or_else(|| panic!("graph"))
                .references
                .iter()
                .filter(|r| r.kind == "item")
                .all(|r| r.target_name.is_none())
        );
    }

    #[test]
    fn lab_8_widget_channels_are_versioned_and_incompatible_links_stay_unknown() {
        // Channels inspected from installed manifests on the isolated 8.0.0 lab.
        // The input is synthetic; it contains no names, IDs or raw lab snapshots.
        let metadata = LocalMetadata {
            items_state: ItemMetadataState::NotNeeded,
            items: Default::default(),
            value_maps: Default::default(),
            missing_items: 0,
        };
        for (field, channel, producer, allowed) in [
            ("ds.0.itemids.0._reference", "_itemid", "svggraph", true),
            ("ds.0.itemids.0._reference", "_itemid", "itemhistory", true),
            (
                "ds.0.itemids.0._reference",
                "_itemid",
                "itemnavigator",
                true,
            ),
            ("ds.0.itemids.0._reference", "_itemid", "honeycomb", true),
            ("ds.0.itemids.0._reference", "_itemid", "scatterplot", true),
            ("ds.0.override_hostid._reference", "_hostid", "geomap", true),
            ("ds.0.override_hostid._reference", "_hostid", "map", true),
            (
                "ds.0.override_hostid._reference",
                "_hostid",
                "honeycomb",
                true,
            ),
            (
                "ds.0.override_hostid._reference",
                "_hostid",
                "tophosts",
                true,
            ),
            (
                "ds.0.override_hostid._reference",
                "_hostid",
                "hostnavigator",
                true,
            ),
            ("time_period._reference", "_timeperiod", "scatterplot", true),
            ("time_period._reference", "_timeperiod", "svggraph", true),
            ("time_period._reference", "_timeperiod", "graph", true),
            (
                "time_period._reference",
                "_timeperiod",
                "graphprototype",
                true,
            ),
            // These shapes occurred in existing lab data, but the producers do not
            // broadcast the requested channel according to their manifests.
            ("ds.0.itemids.0._reference", "_itemid", "item", false),
            (
                "ds.0.override_hostid._reference",
                "_hostid",
                "svggraph",
                false,
            ),
        ] {
            let page = json!({"dashboard_pageid":"1", "widgets":[
                {"widgetid":"1", "type":"svggraph", "name":"Consumer", "fields":[{"name":field,"type":1,"value":format!("ABCDE.{channel}")}]},
                {"widgetid":"2", "type":producer, "name":"Source", "fields":[{"name":"reference","type":1,"value":"ABCDE"}]}
            ]});
            let mut view = page_view(&page, &WidgetCapabilityRegistry::v8_0());
            attach_graph_names_for_version(&page, &mut view, &metadata, Some("8.0.0"));
            let reference = &view.widgets[0]
                .graph_appearance
                .as_ref()
                .unwrap_or_else(|| panic!("graph"))
                .references[0];
            assert_eq!(
                reference.source_kind,
                if allowed { "widget" } else { "unknown" },
                "{producer} {field}"
            );
            if allowed
                && (producer == "scatterplot"
                    || producer == "hostnavigator"
                    || (channel == "_itemid" && matches!(producer, "svggraph" | "honeycomb")))
            {
                let mut old = page_view(&page, &WidgetCapabilityRegistry::v7_4());
                attach_graph_names_for_version(&page, &mut old, &metadata, Some("7.4.16"));
                assert_eq!(
                    old.widgets[0]
                        .graph_appearance
                        .as_ref()
                        .unwrap_or_else(|| panic!("graph"))
                        .references[0]
                        .source_kind,
                    "unknown"
                );
            }
        }
    }
}
