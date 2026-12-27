// SPDX-License-Identifier: MIT OR Apache-2.0

//! Offline dashboard drafts assembled from independent, saved local pages.
//! A page is copied at insertion time; later changes to its source do not
//! silently alter an existing dashboard.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use zdashstitch_core::formats::{
    Cardinality, CatalogReference, Dashboard, DashboardKind, DashboardRotation, HostSelection,
    Layout, MetricCatalog, Page, ProjectKind, ProjectProvenance, ProjectRoot, RegistryState, Role,
    Selection, TypedPortableBundle, TypedProject, TypedProjectFormat, Widget,
    ZabbixWidgetFieldValue, build_typed_package_bytes, validate_typed_project,
};
use zdashstitch_zabbix::{WidgetCapabilityRegistry, WidgetFieldType};

use crate::{
    compatibility::project_evaluation_profile,
    offline_pages::{
        self, CatalogChoice, OfflinePage, OfflinePageStore, OfflinePageView, RemovedWidgets,
        UpdatePage,
    },
    page_library::PageLibrary,
    reusable_library::ReusableLibrary,
    reusable_widgets::{
        self, PageReusableState, ReusableAction, ReusableActionResult, ReusableHistoryAction,
        ReusableOperation,
    },
    workcopy::{WorkcopyError, store::LocalStore},
};

mod role_growth;
pub use role_growth::{RoleGrowthRequest, RoleGrowthResult};

const PATH: &[&str] = &["drafts", "offline-dashboards"];
const FILE: &str = "dashboards.json";
const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_DASHBOARDS: usize = 2_000;
static WRITE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateDashboard {
    pub name: String,
    pub page_ids: Vec<String>,
    pub rotation: Option<DashboardRotation>,
}

impl CreateDashboard {
    #[must_use]
    pub fn parse_json(raw: &[u8]) -> Option<Self> {
        zdashstitch_core::formats::strict::json_from_str(std::str::from_utf8(raw).ok()?).ok()
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateDashboard {
    pub expected_revision: u64,
    pub name: String,
    pub page_order: Vec<String>,
    pub append_page_ids: Vec<String>,
    pub rotation: Option<DashboardRotation>,
}

impl UpdateDashboard {
    #[must_use]
    pub fn parse_json(raw: &[u8]) -> Option<Self> {
        zdashstitch_core::formats::strict::json_from_str(std::str::from_utf8(raw).ok()?).ok()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OfflineDashboard {
    pub local_id: String,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    pub revision: u64,
    pub catalog_versions: Vec<CatalogChoice>,
    #[serde(default)]
    pub embedded_catalogs: Vec<String>,
    pub bundle: TypedPortableBundle,
    #[serde(skip)]
    preview: crate::offline_preview::PreviewEvidence,
}

#[derive(Clone, Debug, Serialize)]
pub struct OfflineDashboardSummary {
    pub local_id: String,
    pub name: String,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    pub pages: usize,
    pub widgets: usize,
}

pub(crate) enum CopiedGraphComposition {
    Pair,
    PairAndItem,
    PairAndItems,
    PairAndItemsTwoPages,
    PairAndItemsThreePages,
    GraphItemAndClocks,
}

impl OfflineDashboard {
    pub(crate) fn copied_graph_composition(
        &self,
    ) -> Result<Option<CopiedGraphComposition>, WorkcopyError> {
        let ProjectRoot::Dashboard(root) = &self.bundle.project.root else {
            return Err(corrupt());
        };
        let clock_graph = crate::portable_lld_review::copied_graph_item_and_clocks(&self.bundle)?;
        let (graphs, composition) = if let Some((page_index, widget_index)) = clock_graph {
            let page = &root.pages[page_index];
            (
                vec![(page, &page.widgets[widget_index])],
                CopiedGraphComposition::GraphItemAndClocks,
            )
        } else if let [page] = root.pages.as_slice() {
            let (widgets, composition) = match page.widgets.as_slice() {
                [first, second] => ([first, second], CopiedGraphComposition::Pair),
                _ => {
                    let Some((graphs, cards)) =
                        crate::portable_lld_review::copied_graph_pair_with_items(&self.bundle)
                    else {
                        return Ok(None);
                    };
                    let composition = if cards == 1 {
                        CopiedGraphComposition::PairAndItem
                    } else {
                        CopiedGraphComposition::PairAndItems
                    };
                    (graphs, composition)
                }
            };
            (widgets.map(|widget| (page, widget)).to_vec(), composition)
        } else if let Some(graphs) =
            crate::portable_lld_review::copied_graph_pair_and_items_two_pages(&self.bundle)
        {
            (graphs, CopiedGraphComposition::PairAndItemsTwoPages)
        } else if let Some(graphs) =
            crate::portable_lld_review::copied_graph_pair_and_items_three_pages(&self.bundle)
        {
            (graphs, CopiedGraphComposition::PairAndItemsThreePages)
        } else {
            return Ok(None);
        };
        if !graphs
            .iter()
            .all(|(_, widget)| crate::copied_graph_rows::graph_fields(widget).is_some())
        {
            return Ok(None);
        }
        let graphs: Vec<_> = graphs
            .into_iter()
            .map(|(page, widget)| {
                let hosts = self.preview.observed_graph_hosts(
                    &self.bundle.project.project_id,
                    &page.id,
                    widget,
                );
                (widget, hosts)
            })
            .collect();
        if clock_graph.is_none() && graphs.iter().all(|(_, hosts)| hosts.is_none()) {
            return Ok(None);
        }
        let blocked = |reason| match clock_graph {
            Some((page, widget)) => {
                crate::portable_lld_review::copied_widget_blocker(page, widget, reason)
            }
            None => WorkcopyError::new("offline_copied_graph_rows_blocked").with("reason", reason),
        };
        for (widget, hosts) in graphs {
            let hosts = hosts.ok_or_else(|| blocked("version"))?;
            if !matches!(widget.layout(), Layout::Fixed { .. }) {
                return Err(WorkcopyError::new("portable_create_item_unverified"));
            }
            match crate::copied_graph_rows::inspect(
                widget,
                &self.bundle.project.roles,
                &self.bundle.catalogs,
                true,
                hosts,
            ) {
                Some(crate::copied_graph_rows::CopiedGraphRows::Editable {
                    basic_publish_shape: true,
                    ..
                }) => {}
                Some(crate::copied_graph_rows::CopiedGraphRows::Blocked { reason }) => {
                    return Err(blocked(reason));
                }
                _ if clock_graph.is_some() => return Err(blocked("graph_fields")),
                _ => return Err(WorkcopyError::new("portable_create_item_unverified")),
            }
        }
        Ok(Some(composition))
    }

    pub fn summary(&self) -> Result<OfflineDashboardSummary, WorkcopyError> {
        let ProjectRoot::Dashboard(root) = &self.bundle.project.root else {
            return Err(corrupt());
        };
        Ok(OfflineDashboardSummary {
            local_id: self.local_id.clone(),
            name: root.name.clone(),
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
            pages: root.pages.len(),
            widgets: root.pages.iter().map(|page| page.widgets.len()).sum(),
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DashboardFile {
    format: String,
    dashboards: Vec<OfflineDashboard>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    removed_widgets: BTreeMap<String, BTreeMap<String, RemovedWidgets>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    reusable: BTreeMap<String, BTreeMap<String, PageReusableState>>,
    #[serde(
        default,
        skip_serializing,
        deserialize_with = "crate::offline_preview::decode_preview_map"
    )]
    preview_evidence: crate::offline_preview::PreviewMap,
}

struct Composition {
    bundle: TypedPortableBundle,
    pins: Vec<CatalogChoice>,
    preview: crate::offline_preview::PreviewEvidence,
}

pub struct OfflineDashboardStore {
    root: PathBuf,
}

impl OfflineDashboardStore {
    pub(crate) fn save_converted(
        &self,
        converted: crate::offline_preview::ConvertedDraft,
    ) -> Result<OfflineDashboard, WorkcopyError> {
        if converted.bundle.project.provenance != ProjectProvenance::ServerSnapshot {
            return Err(WorkcopyError::new("portable_conversion_unsupported_data"));
        }
        self.save_bundle(converted.bundle, converted.preview)
    }

    pub fn save_imported(
        &self,
        bundle: TypedPortableBundle,
    ) -> Result<OfflineDashboard, WorkcopyError> {
        self.save_bundle(bundle, Default::default())
    }

    fn save_bundle(
        &self,
        mut bundle: TypedPortableBundle,
        preview: crate::offline_preview::PreviewEvidence,
    ) -> Result<OfflineDashboard, WorkcopyError> {
        let _pin_lock = crate::catalog_pin_lock::lock()?;
        let _lock = WRITE_LOCK
            .lock()
            .map_err(|_| WorkcopyError::new("storage_write_failed"))?;
        let mut file = self.load()?;
        if file.dashboards.len() >= MAX_DASHBOARDS {
            return Err(WorkcopyError::new("storage_limit_reached"));
        }
        if !matches!(bundle.project.root, ProjectRoot::Dashboard(_)) || bundle.validate().is_err() {
            return Err(WorkcopyError::new("portable_conversion_unsupported_data"));
        }
        let id = random_id()?;
        if file
            .dashboards
            .iter()
            .any(|dashboard| dashboard.local_id == id)
        {
            return Err(WorkcopyError::new("storage_write_failed"));
        }
        let source_owner = std::mem::replace(&mut bundle.project.project_id, id.clone());
        let ProjectRoot::Dashboard(root) = &mut bundle.project.root else {
            return Err(corrupt());
        };
        root.id.clone_from(&id);
        let mut metadata = crate::offline_preview::PreviewEvidence::default();
        if !preview.is_empty() {
            for page in &root.pages {
                metadata.copy_page(&preview, &source_owner, page, &id, page);
            }
        }
        bundle
            .validate()
            .map_err(|_| WorkcopyError::new("portable_conversion_unsupported_data"))?;
        let now = now_ms();
        let embedded_catalogs = bundle.catalogs.keys().cloned().collect();
        let dashboard = OfflineDashboard {
            local_id: id,
            created_at_ms: now,
            updated_at_ms: now,
            revision: 1,
            catalog_versions: Vec::new(),
            embedded_catalogs,
            bundle,
            preview: metadata,
        };
        file.dashboards.push(dashboard.clone());
        self.write(&file)?;
        Ok(dashboard)
    }
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn load(&self) -> Result<DashboardFile, WorkcopyError> {
        let Some(dir) = LocalStore::at(self.root.clone()).path(PATH, false)? else {
            return Ok(DashboardFile::default());
        };
        Ok(crate::project_storage_upgrade::read_project_store(
            &dir,
            FILE,
            MAX_BYTES,
            "dashboards",
            Self::parse_store,
        )?
        .unwrap_or_default())
    }

    fn parse_store(raw: &[u8]) -> Result<DashboardFile, WorkcopyError> {
        let mut file: DashboardFile = serde_json::from_slice(raw).map_err(|_| corrupt())?;
        if file.format != "zdashstitch.offline-dashboards/v0"
            || file.dashboards.len() > MAX_DASHBOARDS
        {
            return Err(corrupt());
        }
        let mut ids = BTreeSet::new();
        for dashboard in &mut file.dashboards {
            dashboard.preview = file
                .preview_evidence
                .remove(&dashboard.local_id)
                .unwrap_or_default();
            let pin_ids: BTreeSet<_> = dashboard
                .catalog_versions
                .iter()
                .map(|pin| &pin.catalog_id)
                .collect();
            if !ids.insert(&dashboard.local_id)
                || !dashboard.local_id.starts_with("db-")
                || dashboard.revision == 0
                || dashboard.local_id != dashboard.bundle.project.project_id
                || dashboard.bundle.project.kind != ProjectKind::Dashboard
                || !matches!(&dashboard.bundle.project.root, ProjectRoot::Dashboard(root) if root.id == dashboard.local_id)
                || dashboard.bundle.validate().is_err()
                || pin_ids.len() != dashboard.catalog_versions.len()
                || !offline_pages::catalog_sources_valid(
                    &dashboard.catalog_versions,
                    &dashboard.embedded_catalogs,
                    &dashboard.bundle,
                )
                || dashboard
                    .catalog_versions
                    .iter()
                    .any(|pin| pin.version == 0)
            {
                return Err(corrupt());
            }
        }
        for (id, archived) in &file.removed_widgets {
            let root = file
                .dashboards
                .iter()
                .find_map(|draft| match &draft.bundle.project.root {
                    ProjectRoot::Dashboard(dashboard) if &draft.local_id == id => Some(dashboard),
                    _ => None,
                })
                .ok_or_else(corrupt)?;
            if archived.is_empty()
                || archived.iter().any(|(page_id, archive)| {
                    !root.pages.iter().any(|page| {
                        &page.id == page_id && offline_pages::valid_removed_widgets(archive, page)
                    })
                })
            {
                return Err(corrupt());
            }
        }
        Ok(file)
    }

    pub fn summaries(&self) -> Result<Vec<OfflineDashboardSummary>, WorkcopyError> {
        self.load()?
            .dashboards
            .iter()
            .map(OfflineDashboard::summary)
            .collect()
    }

    pub(crate) fn entries(&self) -> Result<Vec<OfflineDashboard>, WorkcopyError> {
        Ok(self.load()?.dashboards)
    }

    pub fn get(&self, id: &str) -> Result<Option<OfflineDashboard>, WorkcopyError> {
        Ok(self
            .load()?
            .dashboards
            .into_iter()
            .find(|item| item.local_id == id))
    }

    pub fn export_package(&self, id: &str) -> Result<Option<Vec<u8>>, WorkcopyError> {
        self.get(id)?
            .map(|dashboard| {
                build_typed_package_bytes(&dashboard.bundle)
                    .map_err(|_| WorkcopyError::new("offline_dashboard_export_failed"))
            })
            .transpose()
    }

    pub fn export_yaml(&self, id: &str) -> Result<Option<Vec<u8>>, WorkcopyError> {
        self.get(id)?
            .map(|dashboard| {
                zdashstitch_core::formats::build_typed_yaml_bytes(&dashboard.bundle)
                    .map_err(|_| WorkcopyError::new("offline_dashboard_export_failed"))
            })
            .transpose()
    }

    pub fn page(
        &self,
        dashboard_id: &str,
        page_id: &str,
    ) -> Result<Option<OfflinePageView>, WorkcopyError> {
        let mut file = self.load()?;
        let Some(index) = file
            .dashboards
            .iter()
            .position(|entry| entry.local_id == dashboard_id)
        else {
            return Ok(None);
        };
        let dashboard = file.dashboards.swap_remove(index);
        let ProjectRoot::Dashboard(root) = &dashboard.bundle.project.root else {
            return Err(corrupt());
        };
        let Some(page) = root.pages.iter().find(|page| page.id == page_id) else {
            return Ok(None);
        };
        let mut view = self.page_snapshot(&dashboard, page.clone())?.view()?;
        set_reusable_info(&mut view, &file.reusable, dashboard_id, page_id);
        Ok(Some(view))
    }

    fn page_snapshot(
        &self,
        dashboard: &OfflineDashboard,
        page: Page,
    ) -> Result<OfflinePage, WorkcopyError> {
        let mut preview = crate::offline_preview::PreviewEvidence::default();
        preview.copy_page(
            &dashboard.preview,
            &dashboard.local_id,
            &page,
            &page.id,
            &page,
        );
        let mut project = dashboard.bundle.project.clone();
        project.project_id.clone_from(&page.id);
        project.kind = ProjectKind::Page;
        project.root = ProjectRoot::Page(page);
        let snapshot = OfflinePage {
            local_id: project.project_id.clone(),
            created_at_ms: dashboard.created_at_ms,
            updated_at_ms: dashboard.updated_at_ms,
            revision: dashboard.revision,
            catalog_versions: dashboard.catalog_versions.clone(),
            embedded_catalogs: dashboard.embedded_catalogs.clone(),
            preview,
            bundle: TypedPortableBundle {
                project,
                catalogs: dashboard.bundle.catalogs.clone(),
            },
        };
        snapshot.bundle.validate().map_err(|_| corrupt())?;
        Ok(snapshot)
    }

    pub fn update_page(
        &self,
        dashboard_id: &str,
        page_id: &str,
        request: UpdatePage,
    ) -> Result<OfflinePageView, WorkcopyError> {
        let _pin_lock = crate::catalog_pin_lock::lock()?;
        let _lock = WRITE_LOCK
            .lock()
            .map_err(|_| WorkcopyError::new("storage_write_failed"))?;
        let mut file = self.load()?;
        let dashboard = file
            .dashboards
            .iter_mut()
            .find(|item| item.local_id == dashboard_id)
            .ok_or_else(|| WorkcopyError::new("offline_dashboard_not_found"))?;
        if dashboard.revision != request.expected_revision {
            return Err(WorkcopyError::new("offline_page_conflict"));
        }
        let ProjectRoot::Dashboard(root) = &dashboard.bundle.project.root else {
            return Err(corrupt());
        };
        let old_page = root
            .pages
            .iter()
            .find(|page| page.id == page_id)
            .ok_or_else(|| WorkcopyError::new("offline_page_not_found"))?;
        let old = self.page_snapshot(dashboard, old_page.clone())?;
        // Sources belong to the dashboard. An append preserves existing
        // bindings only when every use of the role selects a named slot.
        if request.page.catalogs != dashboard.catalog_versions
            || (request.page.roles != dashboard.bundle.project.roles
                && !allows_third_role_slot(
                    root,
                    &dashboard.bundle.project.roles,
                    &request.page.roles,
                ))
        {
            return Err(sources_conflict());
        }
        let archived = file
            .removed_widgets
            .entry(dashboard_id.to_owned())
            .or_default();
        let mut removed = archived.remove(page_id).unwrap_or_default();
        let edited = offline_pages::compose_edit(
            &self.root,
            &old,
            &dashboard.bundle.project,
            request,
            &mut removed,
        )?;
        if !removed.is_empty() {
            archived.insert(page_id.to_owned(), removed);
        }
        if archived.is_empty() {
            file.removed_widgets.remove(dashboard_id);
        }
        let ProjectRoot::Page(new_page) = edited.project.root else {
            return Err(corrupt());
        };
        let ProjectRoot::Dashboard(root) = &mut dashboard.bundle.project.root else {
            return Err(corrupt());
        };
        let target = root
            .pages
            .iter_mut()
            .find(|page| page.id == page_id)
            .ok_or_else(corrupt)?;
        dashboard
            .preview
            .retain_graph_edits(dashboard_id, target, &new_page);
        *target = new_page.clone();
        dashboard.bundle.project.roles = edited.project.roles;
        validate_typed_project(&dashboard.bundle.project, &dashboard.bundle.catalogs)
            .map_err(|_| invalid())?;
        dashboard
            .preview
            .retain_current(&dashboard.bundle, dashboard_id);
        dashboard.revision = dashboard.revision.checked_add(1).ok_or_else(corrupt)?;
        dashboard.updated_at_ms = now_ms().max(dashboard.updated_at_ms);
        if let Some(state) = file
            .reusable
            .get_mut(dashboard_id)
            .and_then(|pages| pages.get_mut(page_id))
        {
            state.edited(&new_page);
        }
        let mut snapshot = self.page_snapshot(dashboard, new_page)?.view()?;
        set_reusable_info(&mut snapshot, &file.reusable, dashboard_id, page_id);
        self.write(&file)?;
        Ok(snapshot)
    }

    pub fn reusable_action(
        &self,
        dashboard_id: &str,
        page_id: &str,
        request: &ReusableAction,
        apply: bool,
    ) -> Result<ReusableActionResult, WorkcopyError> {
        let _lock = WRITE_LOCK
            .lock()
            .map_err(|_| WorkcopyError::new("storage_write_failed"))?;
        let mut file = self.load()?;
        let dashboard = file
            .dashboards
            .iter_mut()
            .find(|entry| entry.local_id == dashboard_id)
            .ok_or_else(|| WorkcopyError::new("offline_dashboard_not_found"))?;
        if dashboard.revision != request.expected_revision {
            return Err(WorkcopyError::new("offline_page_conflict"));
        }
        let asset = ReusableLibrary::new(self.root.clone()).get(&request.asset_id)?;
        let states = file.reusable.get(dashboard_id);
        let state = states.and_then(|pages| pages.get(page_id));
        dashboard_page(&dashboard.bundle, page_id)?;
        let (next, preview) = if matches!(
            request.operation,
            ReusableOperation::Style {
                entire_dashboard: true,
                ..
            }
        ) {
            reusable_widgets::plan_dashboard_style(&dashboard.bundle, &asset, request, states)?
        } else {
            reusable_widgets::plan(&dashboard.bundle, page_id, &asset, request, state)?
        };
        if !apply || !preview.has_changes() {
            return Ok(ReusableActionResult {
                preview,
                page: None,
            });
        }
        dashboard.revision = dashboard.revision.checked_add(1).ok_or_else(corrupt)?;
        dashboard.updated_at_ms = now_ms().max(dashboard.updated_at_ms);
        let states = file.reusable.entry(dashboard_id.to_owned()).or_default();
        for changed_page in preview.changed_pages(page_id) {
            let old_page = dashboard_page(&dashboard.bundle, &changed_page)?.clone();
            states.entry(changed_page).or_default().record(
                old_page,
                dashboard.revision,
                dashboard.updated_at_ms,
                &asset,
                &preview,
            );
        }
        dashboard.preview.retain_current(&next, dashboard_id);
        dashboard.bundle = next;
        let page = dashboard_page(&dashboard.bundle, page_id)?;
        let mut view = self.page_snapshot(dashboard, page.clone())?.view()?;
        set_reusable_info(&mut view, &file.reusable, dashboard_id, page_id);
        self.write(&file)?;
        Ok(ReusableActionResult {
            preview,
            page: Some(view),
        })
    }

    pub fn reusable_history(
        &self,
        dashboard_id: &str,
        page_id: &str,
        revision: u64,
        action: &ReusableHistoryAction,
    ) -> Result<OfflinePageView, WorkcopyError> {
        let _lock = WRITE_LOCK
            .lock()
            .map_err(|_| WorkcopyError::new("storage_write_failed"))?;
        let mut file = self.load()?;
        let dashboard = file
            .dashboards
            .iter_mut()
            .find(|entry| entry.local_id == dashboard_id)
            .ok_or_else(|| WorkcopyError::new("offline_dashboard_not_found"))?;
        if dashboard.revision != revision {
            return Err(WorkcopyError::new("offline_page_conflict"));
        }
        let ProjectRoot::Dashboard(root) = &mut dashboard.bundle.project.root else {
            return Err(corrupt());
        };
        let states = file
            .reusable
            .get_mut(dashboard_id)
            .ok_or_else(|| WorkcopyError::new("reusable_history_unavailable"))?;
        match action {
            ReusableHistoryAction::Switch { redo } => {
                let mut restored = false;
                for page in &mut root.pages {
                    if let Some(state) = states.get_mut(&page.id) {
                        let info = state.info(revision);
                        if if *redo { info.redo } else { info.undo } {
                            state.history(page, revision, *redo)?;
                            restored = true;
                        }
                    }
                }
                if !restored {
                    return Err(WorkcopyError::new("reusable_history_unavailable"));
                }
            }
            ReusableHistoryAction::Detach { widget_id } => {
                let page = root
                    .pages
                    .iter()
                    .find(|page| page.id == page_id)
                    .ok_or_else(|| WorkcopyError::new("offline_page_not_found"))?;
                let state = states
                    .get_mut(page_id)
                    .ok_or_else(|| WorkcopyError::new("reusable_history_unavailable"))?;
                state.detach(page, revision, widget_id)?;
            }
        }
        let page = root
            .pages
            .iter()
            .find(|page| page.id == page_id)
            .cloned()
            .ok_or_else(corrupt)?;
        dashboard.bundle.validate().map_err(|_| corrupt())?;
        dashboard
            .preview
            .retain_current(&dashboard.bundle, dashboard_id);
        dashboard.revision = dashboard.revision.checked_add(1).ok_or_else(corrupt)?;
        dashboard.updated_at_ms = now_ms().max(dashboard.updated_at_ms);
        let mut view = self.page_snapshot(dashboard, page)?.view()?;
        set_reusable_info(&mut view, &file.reusable, dashboard_id, page_id);
        self.write(&file)?;
        Ok(view)
    }

    pub fn create(&self, request: CreateDashboard) -> Result<OfflineDashboard, WorkcopyError> {
        let _pin_lock = crate::catalog_pin_lock::lock()?;
        let _lock = WRITE_LOCK
            .lock()
            .map_err(|_| WorkcopyError::new("storage_write_failed"))?;
        let mut file = self.load()?;
        if file.dashboards.len() >= MAX_DASHBOARDS {
            return Err(WorkcopyError::new("storage_limit_reached"));
        }
        let id = random_id()?;
        let rotation = request
            .rotation
            .unwrap_or(DashboardRotation::LEGACY_DEFAULT);
        let Composition {
            bundle,
            pins,
            preview,
        } = self.compose(
            &id,
            &request.name,
            &[],
            &request.page_ids,
            None,
            Some(rotation),
        )?;
        let now = now_ms();
        let embedded_catalogs = bundle
            .catalogs
            .keys()
            .filter(|id| !pins.iter().any(|pin| &pin.catalog_id == *id))
            .cloned()
            .collect();
        let dashboard = OfflineDashboard {
            local_id: id,
            created_at_ms: now,
            updated_at_ms: now,
            revision: 1,
            catalog_versions: pins,
            embedded_catalogs,
            bundle,
            preview,
        };
        file.dashboards.push(dashboard.clone());
        self.write(&file)?;
        Ok(dashboard)
    }

    pub fn update(
        &self,
        id: &str,
        request: UpdateDashboard,
    ) -> Result<OfflineDashboard, WorkcopyError> {
        let _pin_lock = crate::catalog_pin_lock::lock()?;
        let _lock = WRITE_LOCK
            .lock()
            .map_err(|_| WorkcopyError::new("storage_write_failed"))?;
        let mut file = self.load()?;
        let existing = file
            .dashboards
            .iter()
            .find(|item| item.local_id == id)
            .ok_or_else(|| WorkcopyError::new("offline_dashboard_not_found"))?;
        if existing.revision != request.expected_revision {
            return Err(WorkcopyError::new("offline_dashboard_conflict"));
        }
        let Composition {
            bundle,
            pins,
            preview,
        } = self.compose(
            id,
            &request.name,
            &request.page_order,
            &request.append_page_ids,
            Some(existing),
            request.rotation,
        )?;
        let dashboard = file
            .dashboards
            .iter_mut()
            .find(|item| item.local_id == id)
            .ok_or_else(corrupt)?;
        dashboard.bundle = bundle;
        dashboard.preview = preview;
        if let Some(states) = file.reusable.get_mut(id) {
            let ProjectRoot::Dashboard(root) = &dashboard.bundle.project.root else {
                return Err(corrupt());
            };
            states.retain(|page_id, state| {
                let Some(page) = root.pages.iter().find(|page| &page.id == page_id) else {
                    return false;
                };
                state.edited(page);
                !state.is_empty()
            });
            if states.is_empty() {
                file.reusable.remove(id);
            }
        }
        if let Some(archived) = file.removed_widgets.get_mut(id) {
            let ProjectRoot::Dashboard(root) = &dashboard.bundle.project.root else {
                return Err(corrupt());
            };
            archived.retain(|page_id, _| root.pages.iter().any(|page| &page.id == page_id));
            if archived.is_empty() {
                file.removed_widgets.remove(id);
            }
        }
        dashboard.catalog_versions = pins;
        dashboard.embedded_catalogs = dashboard
            .bundle
            .catalogs
            .keys()
            .filter(|id| {
                !dashboard
                    .catalog_versions
                    .iter()
                    .any(|pin| &pin.catalog_id == *id)
            })
            .cloned()
            .collect();
        dashboard.revision = dashboard.revision.checked_add(1).ok_or_else(corrupt)?;
        dashboard.updated_at_ms = now_ms().max(dashboard.updated_at_ms);
        let result = dashboard.clone();
        self.write(&file)?;
        Ok(result)
    }

    fn compose(
        &self,
        id: &str,
        name: &str,
        page_order: &[String],
        append: &[String],
        existing: Option<&OfflineDashboard>,
        mut rotation: Option<DashboardRotation>,
    ) -> Result<Composition, WorkcopyError> {
        if name.trim().is_empty() {
            return Err(invalid());
        }
        let mut pages = Vec::<Page>::new();
        let mut catalogs = BTreeMap::<String, MetricCatalog>::new();
        let mut pins = BTreeMap::<String, u32>::new();
        let mut embedded = BTreeSet::<String>::new();
        let mut roles = BTreeMap::<String, Role>::new();
        let mut compatibility = None;
        let mut composition_profile = None;
        let mut registry = None;
        let mut preview = crate::offline_preview::PreviewEvidence::default();
        if let Some(existing) = existing {
            let ProjectRoot::Dashboard(root) = &existing.bundle.project.root else {
                return Err(corrupt());
            };
            rotation = rotation.or(root.rotation);
            let mut seen = BTreeSet::new();
            for page_id in page_order {
                if !seen.insert(page_id) {
                    return Err(invalid());
                }
                pages.push(
                    root.pages
                        .iter()
                        .find(|page| &page.id == page_id)
                        .ok_or_else(invalid)?
                        .clone(),
                );
            }
            catalogs.clone_from(&existing.bundle.catalogs);
            pins.extend(
                existing
                    .catalog_versions
                    .iter()
                    .map(|pin| (pin.catalog_id.clone(), pin.version)),
            );
            embedded.extend(existing.embedded_catalogs.iter().cloned());
            roles.clone_from(&existing.bundle.project.roles);
            compatibility = Some(existing.bundle.project.declared_compatibility.clone());
            composition_profile = project_evaluation_profile(&existing.bundle.project);
            if !append.is_empty() || pages.len() != root.pages.len() {
                let capabilities = composition_profile
                    .ok_or_else(sources_conflict)?
                    .widget_capabilities();
                for page in &mut pages {
                    ensure_composable_fields(page, &capabilities)?;
                    // Retained pages must still resolve their own references
                    // when the set of pages changes. An empty reservation set
                    // checks each page without renaming its providers.
                    rewrite_page_references(page, &mut BTreeSet::new())?;
                }
                registry = Some(capabilities);
            }
            for page in &pages {
                preview.copy_page(&existing.preview, id, page, id, page);
            }
        } else if !page_order.is_empty() {
            return Err(invalid());
        }
        if pages.len() + append.len() == 0 || pages.len() + append.len() > 50 {
            return Err(invalid());
        }
        let mut used_references = BTreeSet::new();
        for page in &pages {
            for reference in page_references(page)? {
                if !used_references.insert(reference) {
                    return Err(reference_conflict());
                }
            }
        }
        let store = OfflinePageStore::new(self.root.clone());
        let library = PageLibrary::new(self.root.clone());
        let mut page_ids: BTreeSet<String> = pages.iter().map(|page| page.id.clone()).collect();
        for source_id in append {
            let (bundle, catalog_versions, embedded_catalogs, source_preview) =
                if source_id.starts_with("lp-") {
                    let source = library
                        .get(source_id)?
                        .ok_or_else(|| WorkcopyError::new("page_library_not_found"))?;
                    (
                        source.bundle,
                        source.catalog_versions,
                        source.embedded_catalogs,
                        source.preview,
                    )
                } else {
                    let source = store
                        .get(source_id)?
                        .ok_or_else(|| WorkcopyError::new("offline_page_not_found"))?;
                    (
                        source.bundle,
                        source.catalog_versions,
                        source.embedded_catalogs,
                        source.preview,
                    )
                };
            let ProjectRoot::Page(page) = &bundle.project.root else {
                return Err(corrupt());
            };
            let mut appended = page.clone();
            if source_id.starts_with("lp-") {
                appended.id.clone_from(source_id);
            }
            if !page_ids.insert(appended.id.clone()) {
                return Err(invalid());
            }
            let profile =
                project_evaluation_profile(&bundle.project).ok_or_else(sources_conflict)?;
            if let Some(range) = &compatibility {
                // A dashboard has one evaluation profile. There is no page-
                // scoped codec in project/v2, so intersect only within it.
                if composition_profile != Some(profile) {
                    return Err(sources_conflict());
                }
                compatibility = Some(
                    range
                        .intersection(&bundle.project.declared_compatibility)
                        .ok_or_else(sources_conflict)?,
                );
            } else {
                composition_profile = Some(profile);
                compatibility = Some(bundle.project.declared_compatibility.clone());
            }
            let registry = registry.get_or_insert_with(|| profile.widget_capabilities());
            ensure_composable_fields(&appended, registry)?;
            for pin in &catalog_versions {
                if embedded.contains(&pin.catalog_id) {
                    return Err(sources_conflict());
                }
                if pins
                    .get(&pin.catalog_id)
                    .is_some_and(|version| *version != pin.version)
                {
                    return Err(sources_conflict());
                }
                pins.insert(pin.catalog_id.clone(), pin.version);
            }
            for id in embedded_catalogs {
                if pins.contains_key(&id) {
                    return Err(sources_conflict());
                }
                embedded.insert(id);
            }
            for (key, catalog) in &bundle.catalogs {
                if catalogs.get(key).is_some_and(|old| old != catalog) {
                    return Err(sources_conflict());
                }
                catalogs.insert(key.clone(), catalog.clone());
            }
            for (key, role) in &bundle.project.roles {
                if roles.get(key).is_some_and(|old| old != role) {
                    return Err(sources_conflict());
                }
                roles.insert(key.clone(), role.clone());
            }
            rewrite_page_references(&mut appended, &mut used_references)?;
            preview.copy_page(&source_preview, source_id, page, id, &appended);
            pages.push(appended);
        }
        let references: Vec<CatalogReference> = catalogs
            .keys()
            .map(|key| CatalogReference {
                id: key.clone(),
                file: format!("metrics/{key}.yaml"),
            })
            .collect();
        if rotation
            .is_some_and(|settings| !DashboardRotation::valid_period(settings.display_period))
        {
            return Err(invalid());
        }
        let project = TypedProject {
            format: TypedProjectFormat::V5,
            project_id: id.to_owned(),
            kind: ProjectKind::Dashboard,
            declared_compatibility: compatibility.ok_or_else(invalid)?,
            provenance: existing.map_or(ProjectProvenance::Local, |dashboard| {
                dashboard.bundle.project.provenance.clone()
            }),
            catalogs: references,
            roles,
            root: ProjectRoot::Dashboard(Dashboard {
                id: id.to_owned(),
                name: name.to_owned(),
                kind: DashboardKind::Global,
                rotation,
                pages,
            }),
        };
        validate_typed_project(&project, &catalogs).map_err(|_| sources_conflict())?;
        Ok(Composition {
            bundle: TypedPortableBundle { project, catalogs },
            pins: pins
                .into_iter()
                .map(|(catalog_id, version)| CatalogChoice {
                    catalog_id,
                    version,
                })
                .collect(),
            preview,
        })
    }

    fn write(&self, file: &DashboardFile) -> Result<(), WorkcopyError> {
        let raw = serde_json::to_vec(&crate::offline_preview::WithPreviews {
            file,
            preview_evidence: file
                .dashboards
                .iter()
                .filter(|dashboard| !dashboard.preview.is_empty())
                .map(|dashboard| (dashboard.local_id.as_str(), &dashboard.preview))
                .collect(),
        })
        .map_err(|_| corrupt())?;
        if raw.len() > MAX_BYTES {
            return Err(WorkcopyError::new("storage_limit_reached"));
        }
        let dir = LocalStore::at(self.root.clone())
            .path(PATH, true)?
            .ok_or_else(|| WorkcopyError::new("storage_unavailable"))?;
        crate::project_storage_upgrade::write_project_store(&dir, FILE, &raw)
    }
}

impl Default for DashboardFile {
    fn default() -> Self {
        Self {
            format: "zdashstitch.offline-dashboards/v0".to_owned(),
            dashboards: Vec::new(),
            removed_widgets: BTreeMap::new(),
            reusable: BTreeMap::new(),
            preview_evidence: BTreeMap::new(),
        }
    }
}

fn dashboard_page<'a>(
    bundle: &'a TypedPortableBundle,
    page_id: &str,
) -> Result<&'a Page, WorkcopyError> {
    let ProjectRoot::Dashboard(root) = &bundle.project.root else {
        return Err(corrupt());
    };
    root.pages
        .iter()
        .find(|page| page.id == page_id)
        .ok_or_else(|| WorkcopyError::new("offline_page_not_found"))
}

fn set_reusable_info(
    view: &mut OfflinePageView,
    states: &BTreeMap<String, BTreeMap<String, PageReusableState>>,
    dashboard_id: &str,
    page_id: &str,
) {
    if let Some(pages) = states.get(dashboard_id) {
        if let Some(state) = pages.get(page_id) {
            view.reusable = state.info(view.page.revision);
        }
        for state in pages.values() {
            let info = state.info(view.page.revision);
            view.reusable.undo |= info.undo;
            view.reusable.redo |= info.redo;
        }
    }
}

fn random_id() -> Result<String, WorkcopyError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| WorkcopyError::new("random_source_unavailable"))?;
    Ok(format!(
        "db-{}",
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    ))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}
fn invalid() -> WorkcopyError {
    WorkcopyError::new("offline_dashboard_invalid")
}
fn corrupt() -> WorkcopyError {
    WorkcopyError::new("offline_dashboards_corrupt")
}
fn sources_conflict() -> WorkcopyError {
    WorkcopyError::new("offline_dashboard_sources_conflict")
}

fn allows_third_role_slot(
    dashboard: &Dashboard,
    previous: &BTreeMap<String, Role>,
    requested: &BTreeMap<String, Role>,
) -> bool {
    if requested.len() != previous.len() {
        return false;
    }
    let mut changed = previous
        .iter()
        .filter(|(id, role)| requested.get(*id) != Some(*role));
    let Some(((id, old), new)) = changed
        .next()
        .and_then(|entry @ (id, _)| requested.get(id).map(|new| (entry, new)))
    else {
        return false;
    };
    if changed.next().is_some()
        || old.cardinality != Cardinality::Many
        || new.cardinality != old.cardinality
        || new.description != old.description
        || !matches!((old.slots.as_deref(), new.slots.as_deref()),
            (Some([a, b]), Some([first, second, _])) if a == first && b == second)
    {
        return false;
    }
    let preserves_source = |source: &HostSelection| {
        source.role.as_str() != id.as_str() || source.selection == Selection::Slot
    };
    dashboard
        .pages
        .iter()
        .flat_map(|page| &page.widgets)
        .all(|widget| match widget {
            Widget::Graph { series, .. } => {
                series.iter().all(|series| preserves_source(&series.hosts))
            }
            Widget::ItemValue { hosts, .. } => preserves_source(hosts),
            Widget::Zabbix {
                registry_state,
                fields,
                ..
            } => {
                *registry_state == RegistryState::Known
                    && fields.iter().all(|field| {
                        field.registry_state == RegistryState::Known
                            && !field.name.ends_with("._reference")
                            && match &field.value {
                                ZabbixWidgetFieldValue::Host {
                                    role, selection, ..
                                } => role != id || *selection == Selection::Slot,
                                ZabbixWidgetFieldValue::Metric { hosts, .. } => {
                                    preserves_source(hosts)
                                }
                                ZabbixWidgetFieldValue::LldInstance { .. }
                                | ZabbixWidgetFieldValue::DynamicPattern { .. } => false,
                                ZabbixWidgetFieldValue::Integer { .. }
                                | ZabbixWidgetFieldValue::String { .. } => true,
                                ZabbixWidgetFieldValue::Unresolved { .. } => false,
                            }
                    })
            }
        })
}

#[cfg(test)]
#[test]
fn third_role_slot_preserves_named_sibling_bindings() {
    let mut dashboard: Dashboard = serde_json::from_value(serde_json::json!({
        "id":"draft","name":"Draft","kind":"global","pages":[
            {"id":"first","name":"First","widgets":[]},
            {"id":"second","name":"Second","widgets":[
                {"type":"graph","id":"graph","title":"Rate","expansion":"series_per_host",
                 "layout":{"mode":"fixed","x":0,"y":0,"w":18,"h":4},"series":[
                    {"metric":{"catalog":"monitoring","metric":"rate"},
                     "hosts":{"role":"nodes","selection":"slot","slot_id":"node-a"}}
                 ]}
            ]}
        ]
    }))
    .unwrap_or_else(|error| panic!("dashboard fixture: {error}"));
    let mut previous = BTreeMap::from([(
        "nodes".to_owned(),
        Role {
            cardinality: Cardinality::Many,
            description: None,
            slots: Some(vec!["node-a".to_owned(), "node-b".to_owned()]),
        },
    )]);
    let mut requested = previous.clone();
    requested
        .get_mut("nodes")
        .and_then(|role| role.slots.as_mut())
        .unwrap_or_else(|| panic!("named slots"))
        .push("node-c".to_owned());
    assert!(allows_third_role_slot(&dashboard, &previous, &requested));
    previous
        .get_mut("nodes")
        .unwrap_or_else(|| panic!("role"))
        .description = Some("Changed".into());
    assert!(!allows_third_role_slot(&dashboard, &previous, &requested));
    previous
        .get_mut("nodes")
        .unwrap_or_else(|| panic!("role"))
        .description = None;
    let Widget::Graph { series, .. } = &mut dashboard.pages[1].widgets[0] else {
        panic!("fixture Graph");
    };
    series[0].hosts.selection = Selection::All;
    series[0].hosts.slot_id = None;
    assert!(!allows_third_role_slot(&dashboard, &previous, &requested));
}

#[cfg(test)]
#[test]
#[allow(clippy::expect_used)]
fn third_role_slot_requires_known_fixed_widget_sources_and_no_channels() {
    let document = serde_json::json!({
        "id":"draft","name":"Draft","kind":"global","pages":[
            {"id":"page","name":"Page","widgets":[
                {"type":"zabbix","id":"graph","name":"Graph","widget_type":"svggraph",
                "registry_state":"known","layout":{"mode":"fixed","x":0,"y":0,"w":18,"h":4},
                "fields":[{"name":"ds.0.itemids.0","field_type":4,"registry_state":"known",
                    "value":{"kind":"metric","catalog":"catalog","metric":"metric",
                    "hosts":{"role":"nodes","selection":"slot","slot_id":"node-a"}}}]}
            ]}
        ]
    });
    let old = serde_json::from_value(serde_json::json!({
        "nodes":{"cardinality":"many","slots":["node-a","node-b"]}
    }))
    .expect("old named role");
    let new = serde_json::from_value(serde_json::json!({
        "nodes":{"cardinality":"many","slots":["node-a","node-b","node-c"]}
    }))
    .expect("grown role");
    let dashboard = serde_json::from_value(document.clone()).expect("fixed fixture");
    assert!(allows_third_role_slot(&dashboard, &old, &new));
    for (path, value) in [
        (
            "/pages/0/widgets/0/registry_state",
            serde_json::json!("unknown"),
        ),
        (
            "/pages/0/widgets/0/fields/0/registry_state",
            serde_json::json!("unknown"),
        ),
        (
            "/pages/0/widgets/0/fields/0/name",
            serde_json::json!("ds.0.itemids.0._reference"),
        ),
        (
            "/pages/0/widgets/0/fields/0/value",
            serde_json::json!({
            "kind":"dynamic_pattern","value":"*","role":"nodes"}),
        ),
        (
            "/pages/0/widgets/0/fields/0/value/hosts",
            serde_json::json!({
            "role":"nodes","selection":"all"}),
        ),
    ] {
        let mut changed = document.clone();
        *changed.pointer_mut(path).expect("fixture path") = value;
        let dashboard = serde_json::from_value(changed).expect("negative fixture");
        assert!(!allows_third_role_slot(&dashboard, &old, &new), "{path}");
    }
    let reordered = serde_json::from_value(serde_json::json!({
        "nodes":{"cardinality":"many","slots":["node-b","node-a","node-c"]}
    }))
    .expect("reordered role");
    assert!(!allows_third_role_slot(&dashboard, &old, &reordered));
}

fn reference_conflict() -> WorkcopyError {
    WorkcopyError::new("offline_dashboard_reference_conflict")
}

fn reference_unresolved() -> WorkcopyError {
    WorkcopyError::new("offline_dashboard_reference_unresolved")
}

fn ensure_composable_fields(
    page: &Page,
    registry: &WidgetCapabilityRegistry,
) -> Result<(), WorkcopyError> {
    for widget in &page.widgets {
        let Widget::Zabbix {
            widget_type,
            registry_state,
            fields,
            ..
        } = widget
        else {
            continue;
        };
        let capability = registry
            .find(widget_type)
            .filter(|capability| !capability.fields.is_empty())
            .ok_or_else(sources_conflict)?;
        if *registry_state != RegistryState::Known
            || fields.iter().any(|field| {
                field.registry_state != RegistryState::Known
                    || WidgetFieldType::try_from(field.field_type)
                        .map_or(true, |kind| !capability.knows_field(&field.name, kind))
            })
        {
            return Err(sources_conflict());
        }
    }
    Ok(())
}

fn page_references(page: &Page) -> Result<BTreeSet<String>, WorkcopyError> {
    let mut references = BTreeSet::new();
    for widget in &page.widgets {
        let Widget::Zabbix { fields, .. } = widget else {
            continue;
        };
        for field in fields.iter().filter(|field| field.name == "reference") {
            let ZabbixWidgetFieldValue::String { value } = &field.value else {
                return Err(reference_unresolved());
            };
            if field.field_type != 1
                || (!value.is_empty()
                    && (value.len() != 5
                        || !value.bytes().all(|byte| byte.is_ascii_alphanumeric())))
            {
                return Err(reference_unresolved());
            }
            if !value.is_empty() && !references.insert(value.clone()) {
                return Err(reference_conflict());
            }
        }
    }
    Ok(references)
}

pub(crate) fn validate_restored_page_links(
    page: &Page,
    target: &ProjectRoot,
) -> Result<(), WorkcopyError> {
    rewrite_page_references(&mut page.clone(), &mut BTreeSet::new())?;
    if let ProjectRoot::Dashboard(dashboard) = target {
        let restored = page_references(page)?;
        for sibling in dashboard
            .pages
            .iter()
            .filter(|sibling| sibling.id != page.id)
        {
            if !restored.is_disjoint(&page_references(sibling)?) {
                return Err(reference_conflict());
            }
        }
    }
    Ok(())
}

/// Keeps each inserted page's links local when its provider code collides with
/// a provider already in the target dashboard. A link to a provider outside
/// this page is ambiguous until P4-09 carries source dashboard identity.
pub(crate) fn rewrite_page_references(
    page: &mut Page,
    used: &mut BTreeSet<String>,
) -> Result<(), WorkcopyError> {
    let local = page_references(page)?;
    let mut reserved = used.clone();
    reserved.extend(local.iter().cloned());
    let mut rewritten = BTreeMap::<String, String>::new();
    for reference in &local {
        if used.contains(reference) {
            let replacement = (0..=0xFFFF)
                .map(|number| format!("R{number:04X}"))
                .find(|candidate| !reserved.contains(candidate))
                .ok_or_else(reference_conflict)?;
            reserved.insert(replacement.clone());
            used.insert(replacement.clone());
            rewritten.insert(reference.clone(), replacement);
        } else {
            used.insert(reference.clone());
        }
    }
    for widget in &mut page.widgets {
        let Widget::Zabbix { fields, .. } = widget else {
            continue;
        };
        for field in fields {
            if field.name == "reference" {
                let ZabbixWidgetFieldValue::String { value } = &mut field.value else {
                    return Err(reference_unresolved());
                };
                if let Some(replacement) = rewritten.get(value) {
                    *value = replacement.clone();
                }
            } else if field.name.ends_with("._reference") {
                let ZabbixWidgetFieldValue::String { value } = &mut field.value else {
                    return Err(reference_unresolved());
                };
                if field.field_type != 1 {
                    return Err(reference_unresolved());
                }
                if value.is_empty() {
                    continue;
                }
                let provider = value
                    .split_once("._")
                    .map_or(value.as_str(), |(provider, _)| provider);
                if provider == "DASHBOARD" {
                    continue;
                }
                if !local.contains(provider) {
                    return Err(reference_unresolved());
                }
                if let Some(replacement) = rewritten.get(provider) {
                    *value = value.replacen(provider, replacement, 1);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod reference_tests {
    use super::*;
    use zdashstitch_core::formats::{Layout, RegistryState, ZabbixWidgetField};

    fn field(name: &str, value: &str) -> ZabbixWidgetField {
        ZabbixWidgetField {
            name: name.to_owned(),
            field_type: 1,
            registry_state: RegistryState::Known,
            value: ZabbixWidgetFieldValue::String {
                value: value.to_owned(),
            },
        }
    }

    fn linked_page(id: &str, reference: &str) -> Page {
        Page {
            display_period: None,
            id: id.to_owned(),
            name: id.to_owned(),
            widgets: vec![
                Widget::Zabbix {
                    header: None,
                    id: "provider".to_owned(),
                    widget_type: "item".to_owned(),
                    name: String::new(),
                    registry_state: RegistryState::Known,
                    fields: vec![field("reference", reference)],
                    layout: Layout::Auto { w: 12, h: 5 },
                },
                Widget::Zabbix {
                    header: None,
                    id: "consumer".to_owned(),
                    widget_type: "svggraph".to_owned(),
                    name: String::new(),
                    registry_state: RegistryState::Known,
                    fields: vec![
                        field(
                            "ds.0.override_hostid._reference",
                            &format!("{reference}._hostid"),
                        ),
                        field("time_period._reference", "DASHBOARD._hostid"),
                    ],
                    layout: Layout::Auto { w: 12, h: 5 },
                },
            ],
        }
    }

    fn values(page: &Page) -> Vec<String> {
        page.widgets
            .iter()
            .flat_map(|widget| match widget {
                Widget::Zabbix { fields, .. } => fields
                    .iter()
                    .filter_map(|field| match &field.value {
                        ZabbixWidgetFieldValue::String { value } => Some(value.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn three_pages_with_same_provider_keep_their_own_consumers() {
        let source = linked_page("third", "ABCDE");
        let mut used = BTreeSet::new();
        let mut first = linked_page("first", "ABCDE");
        let mut second = linked_page("second", "ABCDE");
        let mut third = source.clone();
        rewrite_page_references(&mut first, &mut used)
            .unwrap_or_else(|error| panic!("first: {error}"));
        rewrite_page_references(&mut second, &mut used)
            .unwrap_or_else(|error| panic!("second: {error}"));
        rewrite_page_references(&mut third, &mut used)
            .unwrap_or_else(|error| panic!("third: {error}"));
        assert_eq!(
            values(&first),
            ["ABCDE", "ABCDE._hostid", "DASHBOARD._hostid"]
        );
        assert_eq!(
            values(&second),
            ["R0000", "R0000._hostid", "DASHBOARD._hostid"]
        );
        assert_eq!(
            values(&third),
            ["R0001", "R0001._hostid", "DASHBOARD._hostid"]
        );
        assert_eq!(
            values(&source),
            ["ABCDE", "ABCDE._hostid", "DASHBOARD._hostid"]
        );
    }

    #[test]
    fn missing_or_duplicate_provider_is_rejected_before_save() {
        let mut used = BTreeSet::new();
        let mut missing = linked_page("missing", "ABCDE");
        if let Widget::Zabbix { fields, .. } = &mut missing.widgets[1] {
            fields[0] = field("ds.0.override_hostid._reference", "OTHER._hostid");
        }
        let Err(error) = rewrite_page_references(&mut missing, &mut used) else {
            panic!("dangling link must be rejected");
        };
        assert_eq!(error.code(), "offline_dashboard_reference_unresolved");

        let mut duplicate = linked_page("duplicate", "ABCDE");
        if let Widget::Zabbix { fields, .. } = &mut duplicate.widgets[1] {
            fields.push(field("reference", "ABCDE"));
        }
        let Err(error) = rewrite_page_references(&mut duplicate, &mut BTreeSet::new()) else {
            panic!("duplicate provider must be rejected");
        };
        assert_eq!(error.code(), "offline_dashboard_reference_conflict");
    }
}
