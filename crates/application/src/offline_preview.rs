// SPDX-License-Identifier: MIT OR Apache-2.0

//! Local evidence for presentation only. The hash detects stale bindings;
//! anyone who can edit the store can replace both the data and the hash.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zdashstitch_core::formats::{
    Page, ProjectRoot, RegistryState, TypedPortableBundle, Widget, ZabbixWidgetFieldValue,
};
use zdashstitch_zabbix::{ReadOnlyGateway, VersionedDashboardSnapshot};

use crate::{
    copied_graph_rows::{GraphHostLabel, graph_fields},
    workcopy::{StaticWidgetAppearance, project_static_widget},
};

pub(crate) struct ConvertedDraft {
    pub bundle: TypedPortableBundle,
    pub preview: PreviewEvidence,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) enum ObservedVersion {
    #[serde(rename = "7.4.16")]
    V7_4_16,
    #[serde(rename = "8.0.0")]
    V8_0_0,
}

impl ObservedVersion {
    pub fn from_exact(version: &str) -> Option<Self> {
        match version {
            "7.4.16" => Some(Self::V7_4_16),
            "8.0.0" => Some(Self::V8_0_0),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::V7_4_16 => "7.4.16",
            Self::V8_0_0 => "8.0.0",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SnapshotObservation {
    version: ObservedVersion,
    fingerprint: String,
}

impl SnapshotObservation {
    pub async fn capture(
        reader: &ReadOnlyGateway,
        snapshot: &VersionedDashboardSnapshot,
        selected_page: Option<&str>,
    ) -> Option<Self> {
        let version = ObservedVersion::from_exact(&snapshot.server_version().to_string())?;
        let pages = snapshot.raw_api_document()["pages"].as_array()?;
        let contains_preview = pages
            .iter()
            .filter(|page| {
                selected_page.is_none_or(|id| page["dashboard_pageid"].as_str() == Some(id))
            })
            .filter_map(|page| page["widgets"].as_array())
            .flatten()
            .any(|widget| {
                project_static_widget(widget, version.as_str()).is_some()
                    || (version == ObservedVersion::V8_0_0 && widget["type"] == "svggraph")
            });
        // The adapter's version type normalizes a missing patch to zero.
        // Compare the original API reply before claiming an exact observation.
        if !contains_preview || !reader.matches_live_version().await.unwrap_or(false) {
            return None;
        }
        Some(Self {
            version,
            fingerprint: snapshot.storage_fingerprint().to_owned(),
        })
    }

    pub fn version_for(&self, snapshot: &VersionedDashboardSnapshot) -> Option<ObservedVersion> {
        (self.fingerprint == snapshot.storage_fingerprint()
            && self.version.as_str() == snapshot.server_version().to_string())
        .then_some(self.version)
    }

    pub fn decode<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Self>, D::Error> {
        Ok(serde_json::from_value(Value::deserialize(deserializer)?).ok())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    page_id: String,
    widget_id: String,
    version: ObservedVersion,
    explicit_header: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    copied_graph: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    source_hosts: Vec<GraphHostLabel>,
    fingerprint: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PreviewEvidence(BTreeMap<(String, String), Binding>);

pub(crate) type PreviewMap = BTreeMap<String, PreviewEvidence>;

/// Keep persisted evidence outside the portable bundle and the HTTP read model.
#[derive(Serialize)]
pub(crate) struct WithPreviews<'a, T> {
    #[serde(flatten)]
    pub file: &'a T,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub preview_evidence: BTreeMap<&'a str, &'a PreviewEvidence>,
}

pub(crate) fn decode_preview_map<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<PreviewMap, D::Error> {
    let value = Value::deserialize(deserializer)?;
    let Value::Object(scopes) = value else {
        return Ok(BTreeMap::new());
    };
    Ok(scopes
        .into_iter()
        .filter_map(|(id, rows)| {
            let mut evidence = BTreeMap::new();
            let mut seen = BTreeSet::new();
            for value in rows.as_array()? {
                let (Some(page_id), Some(widget_id)) =
                    (value["page_id"].as_str(), value["widget_id"].as_str())
                else {
                    continue;
                };
                let key = (page_id.to_owned(), widget_id.to_owned());
                if !seen.insert(key.clone()) {
                    evidence.remove(&key);
                    continue;
                }
                if let Ok(binding) = serde_json::from_value::<Binding>(value.clone()) {
                    evidence.insert(key, binding);
                }
            }
            let evidence = PreviewEvidence(evidence);
            (!evidence.is_empty()).then_some((id, evidence))
        })
        .collect())
}

impl Serialize for PreviewEvidence {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.values())
    }
}

impl PreviewEvidence {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn insert_observed(
        &mut self,
        owner: &str,
        page_id: &str,
        widget: &Widget,
        observed: &Value,
        version: ObservedVersion,
    ) {
        if version == ObservedVersion::V8_0_0
            && observed["type"] == "svggraph"
            && crate::copied_graph_rows::graph_fields(widget).is_some()
        {
            self.insert(owner, page_id, widget, version, false, Some(Vec::new()));
            return;
        }
        let Some(source) = project_static_widget(observed, version.as_str()) else {
            return;
        };
        // The current portable conversion accepts only an explicit zero or an
        // absent view mode. Keep that distinction without adding a wire field.
        let explicit_header = observed.get("view_mode").is_some();
        if project_current(widget, version, explicit_header).as_ref() == Some(&source) {
            self.insert(owner, page_id, widget, version, explicit_header, None);
        }
    }

    fn insert(
        &mut self,
        owner: &str,
        page_id: &str,
        widget: &Widget,
        version: ObservedVersion,
        explicit_header: bool,
        source_hosts: Option<Vec<GraphHostLabel>>,
    ) {
        if let Some(fingerprint) = fingerprint(
            owner,
            page_id,
            widget,
            version,
            explicit_header,
            source_hosts.as_deref(),
        ) {
            let key = (page_id.to_owned(), widget.id().to_owned());
            self.0.insert(
                key.clone(),
                Binding {
                    page_id: key.0,
                    widget_id: key.1,
                    version,
                    explicit_header,
                    copied_graph: source_hosts.is_some(),
                    source_hosts: source_hosts.unwrap_or_default(),
                    fingerprint,
                },
            );
        }
    }

    fn binding(&self, owner: &str, page_id: &str, widget: &Widget) -> Option<&Binding> {
        let binding = self.0.get(&(page_id.to_owned(), widget.id().to_owned()))?;
        (fingerprint(
            owner,
            page_id,
            widget,
            binding.version,
            binding.explicit_header,
            binding
                .copied_graph
                .then_some(binding.source_hosts.as_slice()),
        )? == binding.fingerprint)
            .then_some(binding)
    }

    pub fn observed_graph_hosts(
        &self,
        owner: &str,
        page_id: &str,
        widget: &Widget,
    ) -> Option<&[GraphHostLabel]> {
        self.binding(owner, page_id, widget)
            .filter(|binding| binding.copied_graph && binding.version == ObservedVersion::V8_0_0)
            .map(|binding| binding.source_hosts.as_slice())
    }

    pub fn label_graph_hosts(
        &mut self,
        bundle: &TypedPortableBundle,
        labels: &BTreeMap<(&str, &str), &str>,
    ) {
        let owner = &bundle.project.project_id;
        let pages = match &bundle.project.root {
            ProjectRoot::Page(page) => std::slice::from_ref(page),
            ProjectRoot::Dashboard(dashboard) => &dashboard.pages,
        };
        for page in pages {
            for widget in &page.widgets {
                if self.observed_graph_hosts(owner, &page.id, widget).is_none() {
                    continue;
                }
                let Some(fields) = graph_fields(widget) else {
                    continue;
                };
                let pairs: BTreeSet<_> = fields
                    .iter()
                    .filter_map(|field| {
                        let ZabbixWidgetFieldValue::Metric { hosts, .. } = &field.value else {
                            return None;
                        };
                        Some((hosts.role.as_str(), hosts.slot_id.as_deref()?))
                    })
                    .collect();
                let source_hosts = pairs
                    .into_iter()
                    .filter_map(|(role, slot)| {
                        let name = labels.get(&(role, slot))?;
                        Some(GraphHostLabel {
                            role: role.to_owned(),
                            slot: slot.to_owned(),
                            name: (*name).to_owned(),
                        })
                    })
                    .collect();
                self.insert(
                    owner,
                    &page.id,
                    widget,
                    ObservedVersion::V8_0_0,
                    false,
                    Some(source_hosts),
                );
            }
        }
    }

    /// Carry exact-version provenance through a validated local row edit.
    /// This is called by the existing page stores after composing the update.
    pub fn retain_graph_edits(&mut self, owner: &str, previous: &Page, next: &Page) {
        use crate::copied_graph_rows::{ITEM_REFERENCE, PERIOD_REFERENCE, is_row_field};
        let is_retained = |field: &&zdashstitch_core::formats::ZabbixWidgetField| {
            !is_row_field(&field.name)
                && !matches!(field.name.as_str(), ITEM_REFERENCE | PERIOD_REFERENCE)
        };
        for original in &previous.widgets {
            let Some(hosts) = self.observed_graph_hosts(owner, &previous.id, original) else {
                continue;
            };
            let Some(current) = next
                .widgets
                .iter()
                .find(|widget| widget.id() == original.id())
            else {
                continue;
            };
            if let (Some(before), Some(after)) = (graph_fields(original), graph_fields(current))
                && before
                    .iter()
                    .filter(is_retained)
                    .eq(after.iter().filter(is_retained))
            {
                self.insert(
                    owner,
                    &next.id,
                    current,
                    ObservedVersion::V8_0_0,
                    false,
                    Some(hosts.to_vec()),
                );
            }
        }
    }

    pub fn appearances(
        &self,
        owner: &str,
        page: &Page,
    ) -> BTreeMap<String, StaticWidgetAppearance> {
        page.widgets
            .iter()
            .filter_map(|widget| {
                let binding = self.binding(owner, &page.id, widget)?;
                let appearance = project_current(widget, binding.version, binding.explicit_header)?;
                Some((widget.id().to_owned(), appearance))
            })
            .collect()
    }

    /// Call only from an operation that copies the page in order and may
    /// change its scope or assign fresh logical widget IDs.
    pub fn copy_page(
        &mut self,
        evidence: &Self,
        source_owner: &str,
        source: &Page,
        owner: &str,
        destination: &Page,
    ) {
        if source.widgets.len() != destination.widgets.len() {
            return;
        }
        for (original, copied) in source.widgets.iter().zip(&destination.widgets) {
            let Some(binding) = evidence.binding(source_owner, &source.id, original) else {
                continue;
            };
            if settings(original) == settings(copied) {
                self.insert(
                    owner,
                    &destination.id,
                    copied,
                    binding.version,
                    binding.explicit_header,
                    binding.copied_graph.then(|| binding.source_hosts.clone()),
                );
            }
        }
    }

    pub fn retain_current(&mut self, bundle: &TypedPortableBundle, owner: &str) {
        let pages = match &bundle.project.root {
            ProjectRoot::Page(page) => std::slice::from_ref(page),
            ProjectRoot::Dashboard(dashboard) => &dashboard.pages,
        };
        let mut current = Self::default();
        for page in pages {
            current.copy_page(self, owner, page, owner, page);
        }
        *self = current;
    }
}

fn settings(widget: &Widget) -> Option<(&str, &[zdashstitch_core::formats::ZabbixWidgetField])> {
    let Widget::Zabbix {
        widget_type,
        fields,
        registry_state: RegistryState::Known,
        ..
    } = widget
    else {
        return None;
    };
    (fields.len() <= 512).then_some((widget_type, fields))
}

fn fingerprint(
    owner: &str,
    page_id: &str,
    widget: &Widget,
    version: ObservedVersion,
    explicit_header: bool,
    source_hosts: Option<&[GraphHostLabel]>,
) -> Option<String> {
    let settings = settings(widget)?;
    let payload = match source_hosts {
        Some(labels) => serde_json::to_vec(&(
            "offline-copied-graph/v1",
            owner,
            page_id,
            widget.id(),
            version,
            settings,
            labels,
        )),
        None => serde_json::to_vec(&(
            "offline-preview/v1",
            owner,
            page_id,
            widget.id(),
            version,
            explicit_header,
            settings,
        )),
    }
    .ok()?;
    Some(format!("{:x}", Sha256::digest(payload)))
}

fn project_current(
    widget: &Widget,
    version: ObservedVersion,
    explicit_header: bool,
) -> Option<StaticWidgetAppearance> {
    let (widget_type, fields) = settings(widget)?;
    let fields: Vec<_> = fields
        .iter()
        .map(|field| {
            let value = match (&field.registry_state, &field.value) {
                (RegistryState::Known, ZabbixWidgetFieldValue::Integer { value }) => json!(value),
                (RegistryState::Known, ZabbixWidgetFieldValue::String { value }) => json!(value),
                _ => Value::Null,
            };
            json!({ "name": field.name, "type": field.field_type, "value": value })
        })
        .collect();
    let document = json!({
        "type": widget_type,
        "view_mode": explicit_header.then_some(0),
        "fields": fields,
    });
    project_static_widget(&document, version.as_str())
}
