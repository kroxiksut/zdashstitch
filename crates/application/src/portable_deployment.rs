// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use zdashstitch_core::formats::{
    Cardinality, DeployedDashboard, DeployedPage, DeployedWidget, DeploymentFormatV2,
    DeploymentStateV2, DeploymentStatus, DeploymentStorageScope, ItemExpansion, ProjectRoot,
    Selection, TypedPortableBundle, TypedProject, Validate, Widget,
};
use zdashstitch_zabbix::{
    PortableUpdateReadback, ReadOnlyGateway, VersionedDashboardSnapshot,
    matches_created_dashboard_observation, same_copied_clock_created_dashboard_state,
    same_copied_graph_period_created_dashboard_state,
    same_copied_three_page_created_dashboard_state, same_mixed_created_dashboard_state,
};

use crate::offline_dashboards::OfflineDashboardStore;
use crate::publish_journal::{JournalEntry, JournalState, is_operation_id};
use crate::workcopy::{
    WorkcopyError, WorkcopyService,
    store::{LocalStore, read_bounded, write_atomic},
};

const PATH: &[&str] = &["deployments"];
const FILE: &str = "typed-v2.json";
const MAX_BYTES: usize = 8 * 1024 * 1024;
static WRITE_LOCK: Mutex<()> = Mutex::new(());

mod mixed_title_baseline;
pub(crate) use mixed_title_baseline::{MixedTitleBaseline, MixedTitleBundleFingerprint};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlannedDeployment {
    pub root_id: String,
    pub page_id: String,
    pub widget_id: String,
    pub create_another: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<PlannedPage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mixed_title_bundle: Option<MixedTitleBundleFingerprint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_from_draft_name: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlannedPage {
    pub page_id: String,
    pub widgets: Vec<PlannedWidget>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlannedWidget {
    pub widget_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_id: Option<String>,
    pub geometry: [u16; 4],
}

impl PlannedDeployment {
    pub(crate) fn from_portable_create(
        bundle: &TypedPortableBundle,
        create_another: bool,
        document: &Value,
        target_name: &str,
    ) -> Result<Self, WorkcopyError> {
        let mixed_count =
            crate::portable_lld_review::portable_graph_and_repeated_item_count(bundle);
        let mut mapping =
            Self::from_documents(&bundle.project, create_another, [document], mixed_count)?;
        if let ProjectRoot::Dashboard(root) = &bundle.project.root {
            mapping.created_from_draft_name = Some(root.name.clone());
        }
        if matches!(mixed_count, Some(2 | 3))
            && matches!(&bundle.project.root, ProjectRoot::Dashboard(root) if root.name == target_name)
        {
            mapping.mixed_title_bundle = MixedTitleBundleFingerprint::from_bundle(bundle)?;
        }
        if crate::portable_lld_review::shared_mixed_shape(bundle)
            .is_some_and(|shape| shape.slots.len() == 2)
            && matches!(&bundle.project.root, ProjectRoot::Dashboard(root) if root.name == target_name)
        {
            mapping.mixed_title_bundle = Some(MixedTitleBundleFingerprint::exact_bundle(bundle)?);
        }
        Ok(mapping)
    }

    pub(crate) fn from_materialized<'a>(
        project: &TypedProject,
        create_another: bool,
        documents: impl IntoIterator<Item = &'a Value>,
    ) -> Result<Self, WorkcopyError> {
        Self::from_documents(project, create_another, documents, None)
    }

    pub(crate) fn from_repeated_growth(
        bundle: &TypedPortableBundle,
        document: &Value,
        count: usize,
    ) -> Result<Self, WorkcopyError> {
        let mut mapping = Self::from_documents(&bundle.project, false, [document], Some(count))?;
        mapping.mixed_title_bundle = MixedTitleBundleFingerprint::from_bundle(bundle)?;
        mapping
            .valid_pages()
            .then_some(mapping)
            .ok_or_else(unverified)
    }

    pub(crate) fn from_shared_mixed_growth(
        bundle: &TypedPortableBundle,
        document: &Value,
        count: usize,
    ) -> Result<Self, WorkcopyError> {
        let mut mapping = Self::from_documents(&bundle.project, false, [document], Some(count))?;
        mapping.mixed_title_bundle = Some(MixedTitleBundleFingerprint::exact_bundle(bundle)?);
        mapping
            .valid_pages()
            .then_some(mapping)
            .ok_or_else(unverified)
    }

    fn from_documents<'a>(
        project: &TypedProject,
        create_another: bool,
        documents: impl IntoIterator<Item = &'a Value>,
        mixed_create_count: Option<usize>,
    ) -> Result<Self, WorkcopyError> {
        let ProjectRoot::Dashboard(root) = &project.root else {
            return Err(unverified());
        };
        let page = root.pages.first().ok_or_else(unverified)?;
        let widget = page.widgets.first().ok_or_else(unverified)?;
        let mut physical_pages = Vec::new();
        for document in documents {
            physical_pages.extend(document["pages"].as_array().ok_or_else(unverified)?);
        }
        if root.pages.len() != physical_pages.len() {
            return Err(unverified());
        }
        let pages = root
            .pages
            .iter()
            .zip(physical_pages)
            .map(|(page, physical)| {
                let physical_widgets = physical["widgets"].as_array().ok_or_else(unverified)?;
                let mut widgets = Vec::new();
                let mut physical = physical_widgets.iter();
                for widget in &page.widgets {
                    let slots: Vec<Option<&str>> = match widget {
                        Widget::ItemValue {
                            expansion: ItemExpansion::WidgetPerHost,
                            hosts,
                            ..
                        } if hosts.selection == Selection::All && hosts.slot_id.is_none() => {
                            let role = project.roles.get(&hosts.role).ok_or_else(unverified)?;
                            if role.cardinality != Cardinality::Many {
                                return Err(unverified());
                            }
                            let slots = role
                                .slots
                                .as_ref()
                                .filter(|slots| {
                                    matches!(slots.len(), 2 | 3)
                                        || mixed_create_count == Some(slots.len())
                                })
                                .ok_or_else(unverified)?;
                            slots.iter().map(|slot| Some(slot.as_str())).collect()
                        }
                        Widget::ItemValue {
                            expansion: ItemExpansion::WidgetPerHost,
                            ..
                        } => return Err(unverified()),
                        _ => vec![None],
                    };
                    for slot in slots {
                        let physical = physical.next().ok_or_else(unverified)?;
                        widgets.push(PlannedWidget {
                            widget_id: widget.id().to_owned(),
                            slot_id: slot.map(str::to_owned),
                            geometry: widget_geometry(physical).ok_or_else(unverified)?,
                        });
                    }
                }
                if physical.next().is_some() {
                    return Err(unverified());
                }
                Ok(PlannedPage {
                    page_id: page.id.clone(),
                    widgets,
                })
            })
            .collect::<Result<Vec<_>, WorkcopyError>>()?;
        let mapping = Self {
            root_id: root.id.clone(),
            page_id: page.id.clone(),
            widget_id: widget.id().to_owned(),
            create_another,
            pages,
            mixed_title_bundle: None,
            created_from_draft_name: None,
        };
        mapping
            .valid_pages()
            .then_some(mapping)
            .ok_or_else(unverified)
    }

    pub(crate) fn valid_pages(&self) -> bool {
        if !valid_created_from_draft_name(self.created_from_draft_name.as_deref()) {
            return false;
        }
        if let Some(bundle) = &self.mixed_title_bundle
            && !bundle.is_exact_bundle()
        {
            let [page] = self.pages.as_slice() else {
                return false;
            };
            let [graph, cards @ ..] = page.widgets.as_slice() else {
                return false;
            };
            if !bundle.valid()
                || graph.slot_id.is_some()
                || !(2..=4).contains(&cards.len())
                || cards.iter().any(|card| {
                    card.slot_id.is_none()
                        || card.widget_id == graph.widget_id
                        || card.widget_id != cards[0].widget_id
                })
            {
                return false;
            }
        }
        if let Some(bundle) = &self.mixed_title_bundle
            && bundle.is_exact_bundle()
            && (!bundle.valid()
                || !(2..=4).contains(&self.pages.len())
                || self
                    .pages
                    .iter()
                    .filter(|page| page.widgets.iter().any(|widget| widget.slot_id.is_some()))
                    .count()
                    < 2)
        {
            return false;
        }
        if self.pages.is_empty() {
            return true;
        }
        let mut ids = BTreeSet::new();
        if self.pages.len() > zdashstitch_zabbix::MAX_PORTABLE_GRAPH_PAGES
            || self.pages[0].page_id != self.page_id
            || self.pages[0]
                .widgets
                .first()
                .is_none_or(|widget| widget.widget_id != self.widget_id)
        {
            return false;
        }
        self.pages.iter().all(|page| {
            let mut widget_ids = BTreeSet::new();
            let mut geometry = BTreeSet::new();
            valid_logical_id(&page.page_id)
                && ids.insert(&page.page_id)
                && (1..=zdashstitch_zabbix::MAX_PORTABLE_APPEND_WIDGETS)
                    .contains(&page.widgets.len())
                && page.widgets.iter().all(|widget| {
                    let [x, y, w, h] = widget.geometry;
                    valid_logical_id(&widget.widget_id)
                        && widget.slot_id.as_deref().is_none_or(valid_logical_id)
                        && widget_ids.insert((&widget.widget_id, &widget.slot_id))
                        && !page.widgets.iter().any(|other| {
                            other.widget_id == widget.widget_id
                                && other.slot_id.is_some() != widget.slot_id.is_some()
                        })
                        && w > 0
                        && h > 0
                        && x.checked_add(w).is_some_and(|edge| edge <= 72)
                        && y.checked_add(h).is_some_and(|edge| edge <= 64)
                        && geometry.insert(widget.geometry)
                })
        })
    }
}

pub(crate) fn valid_logical_id(id: &str) -> bool {
    (2..=64).contains(&id.len())
        && id.as_bytes()[0].is_ascii_lowercase()
        && id.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
        })
}

fn remote_id(value: &Value) -> Result<String, WorkcopyError> {
    value
        .as_str()
        .filter(|id| zdashstitch_zabbix::is_zabbix_id(id))
        .map(str::to_owned)
        .ok_or_else(unverified)
}

fn mapped_widget(
    logical_id: &str,
    slot_id: Option<&str>,
    remote: &Value,
) -> Result<DeployedWidget, WorkcopyError> {
    Ok(DeployedWidget {
        logical_id: logical_id.into(),
        slot_id: slot_id.map(str::to_owned),
        widgetid: remote_id(&remote["widgetid"])?,
        reference: None,
    })
}

fn widget_geometry(widget: &Value) -> Option<[u16; 4]> {
    let coordinate = |key| match widget.get(key)? {
        Value::String(number) => number.parse().ok(),
        Value::Number(number) => u16::try_from(number.as_u64()?).ok(),
        _ => None,
    };
    let [x, y, width, height] = ["x", "y", "width", "height"].map(coordinate);
    Some([x?, y?, width?, height?])
}

pub(crate) fn mapped_pages(
    mapping: &PlannedDeployment,
    raw: &Value,
) -> Result<Vec<DeployedPage>, WorkcopyError> {
    let pages = raw["pages"].as_array().ok_or_else(unverified)?;
    if mapping.pages.is_empty() {
        let [page] = pages.as_slice() else {
            return Err(unverified());
        };
        let [widget] = page["widgets"]
            .as_array()
            .map(Vec::as_slice)
            .ok_or_else(unverified)?
        else {
            return Err(unverified());
        };
        return Ok(vec![DeployedPage {
            logical_id: mapping.page_id.clone(),
            dashboard_pageid: remote_id(&page["dashboard_pageid"])?,
            widgets: vec![mapped_widget(&mapping.widget_id, None, widget)?],
        }]);
    }
    if pages.len() != mapping.pages.len() {
        return Err(unverified());
    }
    pages
        .iter()
        .zip(&mapping.pages)
        .map(|(page, intended)| {
            let widgets = page["widgets"].as_array().ok_or_else(unverified)?;
            if widgets.len() != intended.widgets.len() {
                return Err(unverified());
            }
            let widgets = intended
                .widgets
                .iter()
                .map(|expected| {
                    let mut candidates = widgets
                        .iter()
                        .filter(|widget| widget_geometry(widget) == Some(expected.geometry));
                    let Some(widget) = candidates.next() else {
                        return Err(unverified());
                    };
                    if candidates.next().is_some() {
                        return Err(unverified());
                    }
                    mapped_widget(&expected.widget_id, expected.slot_id.as_deref(), widget)
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(DeployedPage {
                logical_id: intended.page_id.clone(),
                dashboard_pageid: remote_id(&page["dashboard_pageid"])?,
                widgets,
            })
        })
        .collect()
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredDeployment {
    pub state: DeploymentStateV2,
    pub endpoint_fingerprint: String,
    pub raw_snapshot: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mixed_title_baseline: Option<MixedTitleBaseline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_from_draft_name: Option<String>,
}

impl StoredDeployment {
    pub(crate) fn matches_linked_rows_draft_name(&self, draft_name: &str) -> bool {
        self.created_from_draft_name
            .as_deref()
            .unwrap_or(&self.state.dashboard_name)
            == draft_name
    }

    pub(crate) fn covers_graph_composition(&self) -> bool {
        covers_graph_composition(&self.state.dashboard.pages, &self.raw_snapshot)
    }

    pub(crate) fn snapshot(&self) -> Result<VersionedDashboardSnapshot, WorkcopyError> {
        let version = self
            .state
            .target_server_version
            .parse()
            .map_err(|_| corrupt())?;
        let snapshot = VersionedDashboardSnapshot::from_adapter_raw(
            self.state.connection_id.clone(),
            version,
            self.raw_snapshot.clone(),
        )
        .map_err(|_| corrupt())?;
        if snapshot.fingerprint() != self.state.dashboard.fingerprint
            || snapshot.adapter_id() != self.state.adapter_id
            || snapshot.raw_api_document()["name"] != self.state.dashboard_name
            || snapshot.raw_api_document()["dashboardid"]
                != self.state.dashboard.dashboardid.as_str()
        {
            return Err(corrupt());
        }
        let pages = snapshot.raw_api_document()["pages"]
            .as_array()
            .ok_or_else(corrupt)?;
        for mapped in &self.state.dashboard.pages {
            let page = pages
                .iter()
                .find(|page| page["dashboard_pageid"] == mapped.dashboard_pageid)
                .ok_or_else(corrupt)?;
            let widgets = page["widgets"].as_array().ok_or_else(corrupt)?;
            if mapped.widgets.iter().any(|mapped| {
                widgets
                    .iter()
                    .filter(|widget| widget["widgetid"] == mapped.widgetid)
                    .count()
                    != 1
            }) {
                return Err(corrupt());
            }
        }
        Ok(snapshot)
    }
}

fn valid_created_from_draft_name(name: Option<&str>) -> bool {
    name.is_none_or(|name| (1..=200).contains(&name.chars().count()))
}

fn covers_graph_composition(mapped: &[DeployedPage], raw: &Value) -> bool {
    raw["pages"].as_array().is_some_and(|pages| {
        pages.len() == mapped.len()
            && pages.iter().zip(mapped).all(|(page, linked)| {
                page["dashboard_pageid"] == linked.dashboard_pageid
                    && page["widgets"].as_array().is_some_and(|widgets| {
                        widgets.len() == linked.widgets.len()
                            && widgets.iter().all(|widget| widget["type"] == "svggraph")
                            && linked
                                .widgets
                                .iter()
                                .all(|entry| entry.slot_id.is_none() && entry.reference.is_none())
                    })
            })
    })
}

fn corrupt() -> WorkcopyError {
    WorkcopyError::new("deployment_state_corrupt")
}

fn unverified() -> WorkcopyError {
    WorkcopyError::new("deployment_read_back_unverified")
}

pub(crate) fn load(store: &LocalStore) -> Result<Vec<StoredDeployment>, WorkcopyError> {
    let Some(directory) = store.path(PATH, false)? else {
        return Ok(Vec::new());
    };
    let Some(raw) = read_bounded(&directory, FILE, MAX_BYTES)? else {
        return Ok(Vec::new());
    };
    let entries: Vec<StoredDeployment> = serde_json::from_slice(&raw).map_err(|_| corrupt())?;
    let mut ids = BTreeSet::new();
    for entry in &entries {
        entry.state.validate().map_err(|_| corrupt())?;
        if !ids.insert(&entry.state.deployment_id)
            || !is_operation_id(&entry.state.deployment_id)
            || !crate::workcopy::is_fingerprint(&entry.endpoint_fingerprint)
            || !valid_created_from_draft_name(entry.created_from_draft_name.as_deref())
        {
            return Err(corrupt());
        }
        entry.snapshot()?;
        if entry
            .mixed_title_baseline
            .as_ref()
            .is_some_and(|baseline| !baseline.matches(&entry.state, &entry.endpoint_fingerprint))
        {
            return Err(corrupt());
        }
    }
    Ok(entries)
}

fn persist(store: &LocalStore, entry: StoredDeployment) -> Result<(), WorkcopyError> {
    let _lock = WRITE_LOCK
        .lock()
        .map_err(|_| WorkcopyError::new("storage_unavailable"))?;
    let mut entries = load(store)?;
    if entries
        .iter()
        .any(|stored| stored.state.deployment_id == entry.state.deployment_id)
    {
        return Ok(());
    }
    entries.push(entry);
    persist_entries(store, &entries)
}

fn persist_entries(store: &LocalStore, entries: &[StoredDeployment]) -> Result<(), WorkcopyError> {
    let raw = serde_json::to_vec(&entries).map_err(|_| corrupt())?;
    if raw.len() > MAX_BYTES {
        return Err(WorkcopyError::new("storage_limit_reached"));
    }
    let directory = store
        .path(PATH, true)?
        .ok_or_else(|| WorkcopyError::new("storage_unavailable"))?;
    write_atomic(&directory, FILE, &raw)
}

fn verified_at(entry: &JournalEntry) -> Result<String, WorkcopyError> {
    let millis = entry.transitions.last().ok_or_else(unverified)?.at_ms;
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(millis) * 1_000_000)
        .map_err(|_| unverified())?
        .format(&Rfc3339)
        .map_err(|_| unverified())
}

impl WorkcopyService {
    pub async fn portable_deployment_status(
        &self,
        reader: &ReadOnlyGateway,
        active: &str,
        local_id: &str,
        deployment_id: &str,
    ) -> Result<(&'static str, Option<crate::publication::RemoteDiff>), crate::CreatePlanError>
    {
        let stored = load(&self.store)
            .map_err(crate::CreatePlanError::Workcopy)?
            .into_iter()
            .find(|stored| {
                stored.state.deployment_id == deployment_id
                    && stored.state.project_id == local_id
                    && stored.state.root_id == local_id
            })
            .ok_or_else(|| {
                crate::CreatePlanError::Workcopy(WorkcopyError::new("workcopy_not_found"))
            })?;
        let deployment = &stored.state;
        if deployment.connection_id != active
            || deployment.server_identity_fingerprint != reader.identity().fingerprint()
            || deployment.target_server_version != reader.capabilities().version.to_string()
            || !reader
                .matches_live_version()
                .await
                .map_err(|error| crate::CreatePlanError::Read(error.failure()))?
        {
            return Ok(("other_server", None));
        }
        let snapshot = reader
            .dashboard_snapshot(active, &deployment.dashboard.dashboardid)
            .await
            .map_err(|error| crate::CreatePlanError::Read(error.failure()))?;
        Ok(match snapshot {
            None => ("missing_or_denied", None),
            Some(snapshot) if snapshot.fingerprint() == deployment.dashboard.fingerprint => {
                ("current", None)
            }
            Some(snapshot) => {
                let baseline = stored
                    .snapshot()
                    .map_err(crate::CreatePlanError::Workcopy)?;
                if same_mixed_created_dashboard_state(&baseline, &snapshot)
                    || same_copied_three_page_created_dashboard_state(&baseline, &snapshot)
                    || same_copied_clock_created_dashboard_state(&baseline, &snapshot)
                    || same_copied_graph_period_created_dashboard_state(&baseline, &snapshot)
                    || PortableUpdateReadback::UpdatedFixedGlobalViewGraph
                        .fingerprint(&baseline)
                        .is_some_and(|expected| {
                            PortableUpdateReadback::UpdatedFixedGlobalViewGraph
                                .matches_fingerprint(&snapshot, &expected)
                        })
                {
                    return Ok(("current", None));
                }
                (
                    "changed",
                    Some(crate::publication::remote_changes(
                        &baseline,
                        Some(&snapshot),
                        &BTreeSet::new(),
                    )),
                )
            }
        })
    }

    /// Lists only durable confirmed dashboard deployments of this local draft.
    pub fn portable_deployments(
        &self,
        local_id: &str,
    ) -> Result<Vec<DeploymentStateV2>, WorkcopyError> {
        if local_id.starts_with("pg-") {
            self.load_portable_source_draft(local_id)?;
            return Ok(Vec::new());
        }
        let draft = OfflineDashboardStore::new(self.store.root_path())
            .get(local_id)?
            .ok_or_else(|| WorkcopyError::new("workcopy_not_found"))?;
        Ok(load(&self.store)?
            .into_iter()
            .filter(|entry| {
                entry.state.project_id == draft.local_id && entry.state.root_id == draft.local_id
            })
            .map(|entry| entry.state)
            .collect())
    }

    pub(crate) async fn project_portable_create(
        &self,
        reader: &ReadOnlyGateway,
        entry: &JournalEntry,
    ) -> Result<(), WorkcopyError> {
        let Some(mapping) = &entry.planned_deployment else {
            return Ok(());
        };
        let source = entry.source.as_ref().ok_or_else(unverified)?;
        let expectation = crate::create_dashboard::portable_create_expectation(entry)
            .map_err(|_| unverified())?;
        let dashboardid = entry
            .created_dashboardid
            .as_deref()
            .ok_or_else(unverified)?;
        if !matches!(
            entry.state,
            JournalState::Verified | JournalState::ReconciledVerified
        ) || entry.sends != 1
            || entry.server_identity != reader.identity().fingerprint()
            || entry.server_version != reader.capabilities().version.to_string()
            || entry.endpoint_fingerprint != reader.identity().endpoint_fingerprint()
        {
            return Err(unverified());
        }
        if load(&self.store)?
            .iter()
            .any(|stored| stored.state.deployment_id == entry.operation_id)
        {
            return Ok(());
        }
        if !reader
            .matches_live_version()
            .await
            .map_err(|_| unverified())?
        {
            return Err(unverified());
        }
        let snapshot = reader
            .dashboard_snapshot(&entry.connection_id, dashboardid)
            .await
            .map_err(|_| unverified())?
            .ok_or_else(unverified)?;
        if !entry
            .observed_fingerprint
            .as_deref()
            .is_some_and(|fingerprint| {
                matches_created_dashboard_observation(&snapshot, &expectation, fingerprint)
            })
        {
            return Err(unverified());
        }
        let raw = snapshot.raw_api_document();
        let state = DeploymentStateV2 {
            format: DeploymentFormatV2::V2,
            storage_scope: DeploymentStorageScope::LocalOnly,
            project_id: source.local_id.clone(),
            root_id: mapping.root_id.clone(),
            source_revision: source.revision,
            connection_id: entry.connection_id.clone(),
            deployment_id: entry.operation_id.clone(),
            adapter_id: snapshot.adapter_id().to_owned(),
            target_server_version: entry.server_version.clone(),
            server_identity_fingerprint: entry.server_identity.clone(),
            status: DeploymentStatus::Verified,
            last_verified_at: verified_at(entry)?,
            last_operation_id: entry.operation_id.clone(),
            dashboard_name: expectation.name,
            dashboard: DeployedDashboard {
                logical_id: mapping.root_id.clone(),
                dashboardid: dashboardid.to_owned(),
                fingerprint: snapshot.fingerprint().to_owned(),
                pages: mapped_pages(mapping, raw)?,
            },
        };
        state.validate().map_err(|_| unverified())?;
        let mixed_title_baseline = mapping
            .mixed_title_bundle
            .as_ref()
            .filter(|bundle| {
                bundle.is_exact_bundle()
                    || PortableUpdateReadback::mixed_title_fingerprint(&snapshot).is_some()
            })
            .map(|bundle| bundle.bind(&state, &entry.endpoint_fingerprint))
            .transpose()?;
        persist(
            &self.store,
            StoredDeployment {
                state,
                endpoint_fingerprint: entry.endpoint_fingerprint.clone(),
                raw_snapshot: raw.clone(),
                mixed_title_baseline,
                created_from_draft_name: mapping.created_from_draft_name.clone(),
            },
        )
    }

    /// Advance an existing verified link after an exact, journaled update.
    pub async fn project_portable_update(
        &self,
        reader: &ReadOnlyGateway,
        entry: &JournalEntry,
    ) -> Result<(), WorkcopyError> {
        let Some(update) = &entry.portable_update else {
            return Ok(());
        };
        let Some(deployment_id) = &update.deployment_id else {
            return Ok(());
        };
        let source = entry.source.as_ref().ok_or_else(unverified)?;
        let append = entry.is_fixed_clock_append();
        let crate::publish_journal::JournalTarget::ExistingDashboard { dashboardid, .. } =
            &entry.target
        else {
            return Err(unverified());
        };
        if !matches!(
            entry.state,
            JournalState::Verified | JournalState::ReconciledVerified
        ) || entry.sends != 1
            || entry.observed_fingerprint.as_deref() != Some(&entry.expected_fingerprint)
            || entry.server_identity != reader.identity().fingerprint()
            || entry.server_version != reader.capabilities().version.to_string()
            || entry.endpoint_fingerprint != reader.identity().endpoint_fingerprint()
        {
            return Err(unverified());
        }
        let load_entry = || -> Result<StoredDeployment, WorkcopyError> {
            load(&self.store)?
                .into_iter()
                .find(|entry| entry.state.deployment_id == *deployment_id)
                .ok_or_else(unverified)
        };
        if entry.fixed_clock_projection_committed {
            return Ok(());
        }
        let commit_append = || {
            if append {
                crate::publish_journal::PublishJournal::new(self.store.root_path())
                    .commit_fixed_clock_projection(&entry.operation_id)
                    .map_err(|error| WorkcopyError::new(error.code()))?;
            }
            Ok(())
        };
        if load_entry()?.state.last_operation_id == entry.operation_id {
            return commit_append();
        }
        if !reader
            .matches_live_version()
            .await
            .map_err(|_| unverified())?
        {
            return Err(unverified());
        }
        let snapshot = reader
            .dashboard_snapshot(&entry.connection_id, dashboardid)
            .await
            .map_err(|_| unverified())?
            .ok_or_else(unverified)?;
        if !update
            .readback
            .matches_fingerprint(&snapshot, &entry.expected_fingerprint)
        {
            return Err(unverified());
        }
        let _lock = WRITE_LOCK
            .lock()
            .map_err(|_| WorkcopyError::new("storage_unavailable"))?;
        let mut entries = load(&self.store)?;
        let stored = entries
            .iter_mut()
            .find(|entry| entry.state.deployment_id == *deployment_id)
            .ok_or_else(unverified)?;
        let state = &mut stored.state;
        if state.last_operation_id == entry.operation_id {
            return commit_append();
        }
        if (!append
            && (state.project_id != source.local_id || state.source_revision > source.revision))
            || (append
                && (state.project_id == source.local_id
                    || stored.mixed_title_baseline.is_some()
                    || !matches!(state.dashboard.pages.as_slice(), [page] if page.widgets.len() == 8)
                    || stored.raw_snapshot["pages"]
                        .as_array()
                        .is_none_or(|pages| pages.len() != 1)))
            || state.connection_id != entry.connection_id
            || stored.endpoint_fingerprint != entry.endpoint_fingerprint
            || state.target_server_version != entry.server_version
            || state.server_identity_fingerprint != entry.server_identity
            || state.dashboard.dashboardid != *dashboardid
            || !entry.matches_portable_update_base(state)
        {
            return Err(unverified());
        }
        let role_growth = matches!(
            update.readback,
            PortableUpdateReadback::ExpandedRepeatedRole
                | PortableUpdateReadback::ExpandedSharedMixed { .. }
        );
        match (&stored.mixed_title_baseline, &update.mixed_title) {
            (Some(_), None) => return Err(unverified()),
            (previous, Some(proof))
                if state.source_revision >= source.revision
                    || previous.as_ref().map_or(
                        state.last_operation_id != state.deployment_id && !role_growth,
                        |baseline| baseline != proof,
                    )
                    || (!role_growth
                        && PortableUpdateReadback::mixed_title_fingerprint(&snapshot)
                            .as_deref()
                            != Some(entry.expected_fingerprint.as_str())) =>
            {
                return Err(unverified());
            }
            _ => {}
        }
        if !append {
            state.source_revision = source.revision;
        }
        state.last_operation_id = entry.operation_id.clone();
        state.last_verified_at = verified_at(entry)?;
        state.dashboard.fingerprint = snapshot.fingerprint().to_owned();
        if let Some(mapping) = &update.mapping {
            if mapping.root_id != state.root_id {
                return Err(unverified());
            }
            let pages = mapped_pages(mapping, snapshot.raw_api_document())?;
            if update.readback == PortableUpdateReadback::ExpandedRepeatedRole
                && !matches!((state.dashboard.pages.as_slice(), pages.as_slice()), ([before], [after])
                    if before.dashboard_pageid == after.dashboard_pageid
                        && before.logical_id == after.logical_id
                        && after.widgets.len() == before.widgets.len() + 1
                        && after.widgets.starts_with(&before.widgets))
            {
                return Err(unverified());
            }
            if matches!(
                update.readback,
                PortableUpdateReadback::ExpandedSharedMixed { .. }
            ) && (pages.len() != state.dashboard.pages.len()
                || !state
                    .dashboard
                    .pages
                    .iter()
                    .zip(&pages)
                    .all(|(before, after)| {
                        before.dashboard_pageid == after.dashboard_pageid
                            && before.logical_id == after.logical_id
                            && before
                                .widgets
                                .iter()
                                .all(|widget| after.widgets.contains(widget))
                    }))
            {
                return Err(unverified());
            }
            state.dashboard.pages = pages;
        }
        state.dashboard_name = snapshot.raw_api_document()["name"]
            .as_str()
            .ok_or_else(unverified)?
            .to_owned();
        stored.raw_snapshot = snapshot.raw_api_document().clone();
        state.validate().map_err(|_| unverified())?;
        let next_bundle = if role_growth {
            update
                .mapping
                .as_ref()
                .and_then(|mapping| mapping.mixed_title_bundle.as_ref())
        } else {
            update.mixed_title.as_ref().map(|proof| &proof.bundle)
        };
        stored.mixed_title_baseline = next_bundle
            .map(|bundle| bundle.bind(state, &stored.endpoint_fingerprint))
            .transpose()?;
        persist_entries(&self.store, &entries)?;
        commit_append()
    }
}

#[cfg(test)]
mod create_observation_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::publish_journal::{
        Finish, JournalSource, JournalTarget, OperationKind, OperationRecord, PublishJournal,
    };
    use serde_json::json;

    #[test]
    fn composed_link_maps_widget_geometry_and_refuses_ambiguous_readback() {
        let mapping = PlannedDeployment {
            root_id: "dashboard".into(),
            page_id: "page".into(),
            widget_id: "first".into(),
            create_another: false,
            pages: vec![PlannedPage {
                page_id: "page".into(),
                widgets: vec![
                    PlannedWidget {
                        widget_id: "first".into(),
                        slot_id: None,
                        geometry: [0, 0, 18, 4],
                    },
                    PlannedWidget {
                        widget_id: "second".into(),
                        slot_id: None,
                        geometry: [18, 0, 18, 4],
                    },
                ],
            }],
            mixed_title_bundle: None,
            created_from_draft_name: None,
        };
        let mut raw = json!({"pages":[{"dashboard_pageid":"100","widgets":[
            {"widgetid":"102","type":"svggraph","x":18,"y":"0","width":"18","height":4},
            {"widgetid":"101","type":"svggraph","x":"0","y":0,"width":18,"height":"4"}
        ]}]});
        let pages =
            mapped_pages(&mapping, &raw).unwrap_or_else(|_| panic!("mapped by unique geometry"));
        assert_eq!(pages[0].widgets[0].widgetid, "101");
        assert_eq!(pages[0].widgets[1].widgetid, "102");
        assert!(covers_graph_composition(&pages, &raw));
        let mut partial = pages.clone();
        partial[0].widgets.pop();
        assert!(!covers_graph_composition(&partial, &raw));
        raw["pages"][0]["widgets"][1]["x"] = json!("18");
        assert!(mapped_pages(&mapping, &raw).is_err());
    }

    #[test]
    fn deployment_geometry_rejects_non_integer_and_out_of_range_coordinates() {
        let valid = json!({"x":0,"y":"0","width":18,"height":"4"});
        assert_eq!(widget_geometry(&valid), Some([0, 0, 18, 4]));
        for invalid in [
            json!(-1),
            json!("-1"),
            json!(1.5),
            json!(18.0),
            json!("18.0"),
            json!(u32::from(u16::MAX) + 1),
            json!("65536"),
            json!(u64::MAX),
            json!(" 0"),
            json!(true),
            Value::Null,
        ] {
            for key in ["x", "y", "width", "height"] {
                let mut widget = valid.clone();
                widget[key] = invalid.clone();
                assert!(widget_geometry(&widget).is_none(), "{key}: {invalid}");
            }
        }
    }

    #[test]
    fn repeated_card_mapping_persists_slot_identity_and_reads_old_plans() {
        let project: TypedProject = serde_json::from_value(json!({
            "format":"zdashstitch.project/v5","project_id":"dashboard","kind":"dashboard",
            "declared_compatibility":{"minimum":"8.0.0"},"provenance":{"kind":"local"},
            "catalogs":[{"id":"metrics","file":"metrics/metrics.yaml"}],
            "roles":{"hosts":{"cardinality":"many","slots":["second","first","third"]}},
            "root":{"id":"dashboard","name":"Dashboard","kind":"global","pages":[{"id":"page","name":"Page","widgets":[
                {"type":"item_value","id":"memory","title":"Memory","expansion":"widget_per_host",
                 "metric":{"catalog":"metrics","metric":"memory"},"hosts":{"role":"hosts","selection":"all"},
                 "layout":{"mode":"auto","w":12,"h":5}}
            ]}]}
        })).unwrap_or_else(|error| panic!("project: {error}"));
        let document = json!({"pages":[{"dashboard_pageid":"100","widgets":[
            {"widgetid":"101","x":"0","y":"0","width":"12","height":"5"},
            {"widgetid":"102","x":"12","y":"0","width":"12","height":"5"},
            {"widgetid":"103","x":"24","y":"0","width":"12","height":"5"}
        ]}]});
        let mapping = PlannedDeployment::from_materialized(&project, false, [&document])
            .unwrap_or_else(|error| panic!("plan: {error}"));
        let saved = serde_json::to_string(&mapping).unwrap_or_default();
        let reopened: PlannedDeployment =
            serde_json::from_str(&saved).unwrap_or_else(|error| panic!("reopen: {error}"));
        assert_eq!(reopened, mapping);
        let slots: Vec<_> = mapping.pages[0]
            .widgets
            .iter()
            .map(|widget| widget.slot_id.as_deref())
            .collect();
        assert_eq!(slots, vec![Some("second"), Some("first"), Some("third")]);
        let mut reordered = document.clone();
        reordered["pages"][0]["widgets"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("widgets"))
            .reverse();
        let mapped =
            mapped_pages(&mapping, &reordered).unwrap_or_else(|error| panic!("mapping: {error}"));
        assert_eq!(
            mapped[0]
                .widgets
                .iter()
                .map(|widget| (widget.slot_id.as_deref(), widget.widgetid.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (Some("second"), "101"),
                (Some("first"), "102"),
                (Some("third"), "103")
            ]
        );
        let mut ambiguous = reordered.clone();
        ambiguous["pages"][0]["widgets"][0]["x"] = json!("12");
        assert!(mapped_pages(&mapping, &ambiguous).is_err());
        let mut duplicate = mapping.clone();
        duplicate.pages[0].widgets[1].slot_id = duplicate.pages[0].widgets[0].slot_id.clone();
        assert!(!duplicate.valid_pages());
        let mut mixed = mapping.clone();
        mixed.pages[0].widgets[1].slot_id = None;
        assert!(!mixed.valid_pages());
        let legacy = json!({"root_id":"dashboard","page_id":"page","widget_id":"memory","create_another":false,
            "pages":[{"page_id":"page","widgets":[{"widget_id":"memory","geometry":[0,0,12,5]}]}]});
        let old: PlannedDeployment =
            serde_json::from_value(legacy).unwrap_or_else(|error| panic!("legacy: {error}"));
        assert!(old.valid_pages());
        assert_eq!(old.pages[0].widgets[0].slot_id, None);
    }

    #[test]
    fn mixed_graph_and_repeated_cards_map_from_replayed_journal()
    -> Result<(), Box<dyn std::error::Error>> {
        let slots = ["slot-z", "slot-a", "slot-m"];
        let expected = [
            ("trend", None, "700"),
            ("memory", Some("slot-z"), "701"),
            ("memory", Some("slot-a"), "702"),
            ("memory", Some("slot-m"), "703"),
        ];
        let root = "db-00112233445566778899aabbccddeeff";
        for count in [2, 3] {
            let project: TypedProject = serde_json::from_value(json!({
                "format":"zdashstitch.project/v5","project_id":root,"kind":"dashboard",
                "declared_compatibility":{"minimum":"8.0.0"},"provenance":{"kind":"local"},
                "catalogs":[{"id":"metrics","file":"metrics/metrics.yaml"}],
                "roles":{"hosts":{"cardinality":"many","slots":&slots[..count]}},
                "root":{"id":root,"name":"Mixed","kind":"global","pages":[
                    {"id":"page","name":"Page","widgets":[
                        {"type":"graph","id":"trend","title":"Trend","expansion":"series_per_host",
                            "series":[
                                {"metric":{"catalog":"metrics","metric":"trend"},
                                 "hosts":{"role":"hosts","selection":"slot","slot_id":"slot-z"}},
                                {"metric":{"catalog":"metrics","metric":"trend"},
                                 "hosts":{"role":"hosts","selection":"slot","slot_id":"slot-a"}}
                            ],
                            "layout":{"mode":"fixed","x":0,"y":0,"w":72,"h":8}},
                        {"type":"item_value","id":"memory","title":"Memory","expansion":"widget_per_host",
                            "metric":{"catalog":"metrics","metric":"memory"},
                            "hosts":{"role":"hosts","selection":"all"},
                            "layout":{"mode":"auto","w":12,"h":5}}
                    ]}
                ]}
            }))?;
            project.validate()?;
            let mut widgets =
                vec![json!({"type":"svggraph","x":"0","y":"0","width":"72","height":"8"})];
            widgets.extend((0..count).map(|index| {
                json!({"type":"item","x":(index * 12).to_string(),"y":"8","width":"12","height":"5"})
            }));
            let document = json!({"pages":[{"widgets":widgets}]});
            let mapping = PlannedDeployment::from_materialized(&project, false, [&document])?;
            let directory = tempfile::tempdir()?;
            let journal = PublishJournal::new(directory.path().to_owned());
            let operation_id = format!("zds-unit-mixed-deployment-{count}");
            let record = OperationRecord {
                kind: OperationKind::Create,
                intent: "create_dashboard",
                connection_id: "conn-0123456789abcdef0123456789abcdef".into(),
                server_version: "8.0.0".into(),
                endpoint_fingerprint: "a".repeat(64),
                server_identity: "b".repeat(64),
                target: JournalTarget::NewDashboard {
                    name: "Mixed".into(),
                },
                source: Some(JournalSource {
                    local_id: root.into(),
                    revision: 1,
                }),
                planned_deployment: Some(mapping.clone()),
                portable_update: None,
                source_fingerprint: "c".repeat(64),
                expected_fingerprint: "d".repeat(64),
                owner_userid: Some("3".into()),
                plan_created_at_ms: 10,
                confirmed_at_ms: 11,
            };
            let mut handle = journal.begin(&operation_id, &record)?;
            assert!(handle.admit_send());
            handle.finish_with(Finish::state(JournalState::UnknownOutcome))?;
            let replay = PublishJournal::new(directory.path().to_owned()).entry(&operation_id)?;
            assert_eq!(replay.state, JournalState::UnknownOutcome);
            assert_eq!(replay.sends, 1);
            let restored = replay.planned_deployment.ok_or_else(unverified)?;
            assert_eq!(restored, mapping);

            let mut raw = document;
            raw["pages"][0]["dashboard_pageid"] = json!("100");
            let widgets = raw["pages"][0]["widgets"]
                .as_array_mut()
                .ok_or_else(unverified)?;
            for (widget, (_, _, remote_id)) in widgets.iter_mut().zip(&expected) {
                widget["widgetid"] = json!(remote_id);
            }
            widgets.reverse();
            let pages = mapped_pages(&restored, &raw)?;
            assert_eq!(pages[0].logical_id, "page");
            assert_eq!(pages[0].dashboard_pageid, "100");
            assert_eq!(
                pages[0]
                    .widgets
                    .iter()
                    .map(|widget| (
                        widget.logical_id.as_str(),
                        widget.slot_id.as_deref(),
                        widget.widgetid.as_str()
                    ))
                    .collect::<Vec<_>>(),
                expected[..=count]
            );
            assert!(!covers_graph_composition(&pages, &raw));
            raw["pages"][0]["widgets"][0]["x"] = json!("0");
            assert!(matches!(
                mapped_pages(&restored, &raw),
                Err(error) if error.code() == "deployment_read_back_unverified"
            ));
        }
        Ok(())
    }
}
