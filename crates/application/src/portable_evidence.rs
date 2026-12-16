// SPDX-License-Identifier: MIT OR Apache-2.0

//! Read-only source evidence for P4-08. No server IDs enter a portable file.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use zdashstitch_core::formats::{Metric, MetricCatalog, MetricOrigin};
use zdashstitch_zabbix::{
    AdapterRegistry, ItemDetails, ItemFlags, ReadOnlyGateway, VersionedDashboardSnapshot,
};

use crate::{
    PortableConversionOutcome,
    offline_dashboards::OfflineDashboardStore,
    offline_pages::OfflinePageStore,
    portable_bindings::{
        PortableHostChoice, PortableItemChoice, PortablePatternChoice, add_graphs,
        add_host_choices, add_pattern_choices, metric_matches, validate_choices,
    },
    portable_conversion::{
        append_converted_blueprints, apply_workcopy_name, convert_dashboard_bound,
        convert_page_bound, with_preview_evidence,
    },
    replace_host::materialize_existing_widgets,
    resolver::{
        SourceFacts, SourceKind, collect_source_facts, fixed_graph_copy_source_model, source_model,
    },
    workcopy::{DraftKind, WorkcopyError, WorkcopyService, operations::Operation},
};

/// Counts only: identifiers, item names, and keys are never returned here.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PortableEvidenceSummary {
    pub revision: u64,
    pub referenced_items: usize,
    pub visible_items: usize,
    pub missing_items: usize,
    pub missing_hosts: usize,
    pub plain_items: usize,
    pub discovered_items: usize,
    pub other_items: usize,
    pub inherited_items_with_visible_template: usize,
}

#[derive(Serialize)]
pub struct PortableBindingCandidate {
    pub catalog: String,
    pub catalog_name: String,
    pub metric: String,
    pub metric_name: String,
    pub lld_prototype: bool,
}

#[derive(Serialize)]
pub struct PortableBindingItem {
    pub itemid: String,
    pub name: Option<String>,
    pub host: Option<String>,
    pub hostid: Option<String>,
    pub candidates: Vec<PortableBindingCandidate>,
}

#[derive(Serialize)]
pub struct PortableBindingSetup {
    pub revision: u64,
    pub items: Vec<PortableBindingItem>,
    pub hosts: Vec<PortableBindingHost>,
    pub unresolved_graphs: usize,
    pub patterns: Vec<PortableBindingPattern>,
    pub catalogs: BTreeMap<String, zdashstitch_core::formats::MetricCatalog>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fixed_graph: bool,
}

#[derive(Serialize)]
pub struct PortableBindingHost {
    pub hostid: String,
    pub name: Option<String>,
}

#[derive(Serialize)]
pub struct PortableBindingPattern {
    pub page_index: usize,
    pub widget_index: usize,
    pub field_name: String,
    pub value: String,
}

async fn fixed_item_identity(
    reader: &ReadOnlyGateway,
    item: &ItemDetails,
) -> Result<Option<(String, String)>, WorkcopyError> {
    if item.flags != ItemFlags::Plain || item.templateid.is_none() {
        return Ok(None);
    }
    reader
        .portable_item_identity_for(item)
        .await
        .map_err(|_| binding_required())
}

fn matches_fixed_item(
    item: &ItemDetails,
    metric: &Metric,
    catalog: &MetricCatalog,
    identity: Option<&(String, String)>,
) -> bool {
    item.flags == ItemFlags::Plain
        && metric.units == item.units
        && match (metric.origin, item.templateid.as_ref(), identity) {
            (MetricOrigin::HostItem, None, None) => true,
            (MetricOrigin::TemplateItem, Some(_), Some((template, item))) => {
                catalog
                    .source
                    .template_uuid
                    .as_ref()
                    .is_some_and(|expected| template.eq_ignore_ascii_case(expected))
                    && metric
                        .uuid
                        .as_ref()
                        .is_some_and(|expected| item.eq_ignore_ascii_case(expected))
            }
            _ => false,
        }
}

async fn verify_fixed_item_choices(
    reader: &ReadOnlyGateway,
    facts: &SourceFacts,
    catalogs: &BTreeMap<String, MetricCatalog>,
    choices: &[PortableItemChoice],
) -> Result<(), WorkcopyError> {
    for choice in choices {
        let item = facts
            .items
            .get(&choice.itemid)
            .ok_or_else(binding_required)?;
        let catalog = catalogs.get(&choice.catalog).ok_or_else(binding_required)?;
        let metric = catalog
            .metrics
            .iter()
            .find(|metric| metric.id == choice.metric)
            .ok_or_else(binding_required)?;
        let identity = fixed_item_identity(reader, item).await?;
        if !matches_fixed_item(item, metric, catalog, identity.as_ref()) {
            return Err(binding_required());
        }
    }
    Ok(())
}

impl WorkcopyService {
    /// Candidates are suggestions from exact key/type matches, never automatic choices.
    pub async fn portable_binding_setup(
        &self,
        reader: &ReadOnlyGateway,
        connection_id: &str,
        local_id: &str,
    ) -> Result<PortableBindingSetup, WorkcopyError> {
        let (file, base, operations) = self.load_log(local_id)?;
        if file.source.connection_id != connection_id {
            return Err(WorkcopyError::new("workcopy_other_connection"));
        }
        let fixed = fixed_selection(&operations)?;
        let local = self
            .portable_binding_snapshot(reader, local_id, &file, &base, &operations, fixed)
            .await?;
        if local.server_version() != &reader.capabilities().version {
            return Err(WorkcopyError::new("clone_intent_server_changed"));
        }
        let fingerprint = local.storage_fingerprint().to_owned();
        let scoped = if file.kind == DraftKind::Page {
            let page_id = &file
                .source
                .page
                .as_ref()
                .ok_or_else(|| WorkcopyError::new("workcopy_corrupt"))?
                .dashboard_pageid;
            let mut raw = local.raw_api_document().clone();
            let pages = raw["pages"]
                .as_array_mut()
                .ok_or_else(|| WorkcopyError::new("snapshot_corrupt"))?;
            pages.retain(|page| page["dashboard_pageid"].as_str() == Some(page_id));
            if pages.len() != 1 {
                return Err(WorkcopyError::new("workcopy_corrupt"));
            }
            VersionedDashboardSnapshot::from_adapter_raw(
                connection_id.to_owned(),
                local.server_version().clone(),
                raw,
            )
            .map_err(|_| WorkcopyError::new("snapshot_corrupt"))?
        } else {
            local
        };
        let registry = AdapterRegistry::widget_capabilities(scoped.server_version())
            .map_err(|_| WorkcopyError::new("clone_preview_adapter_missing"))?;
        let model = if fixed.is_some() {
            fixed_graph_copy_source_model(&scoped, &registry)
        } else {
            source_model(&scoped, &registry)
        }
        .map_err(|error| WorkcopyError::from_resolver(&error))?;
        let facts = collect_source_facts(reader, &model)
            .await
            .map_err(|error| WorkcopyError::from_resolver(&error))?;
        let library = crate::catalog_library::CatalogLibrary::new(self.store.root_path());
        let mut seen = BTreeSet::new();
        let mut available = Vec::new();
        for summary in library.list()? {
            if seen.insert(summary.catalog_id.clone()) {
                let template = library
                    .get(&summary.catalog_id, summary.version)?
                    .ok_or_else(|| WorkcopyError::new("library_corrupt"))?;
                available.push((summary.name, template.catalog));
            }
        }
        let mut catalogs = BTreeMap::new();
        let mut items = Vec::new();
        for itemid in model.itemids() {
            let item = facts.items.get(&itemid);
            let host = item.and_then(|i| facts.hosts.get(&i.hostid));
            let mut candidates = Vec::new();
            if let Some(item) =
                item.filter(|i| i.itemid == itemid && host.is_some_and(|h| h.hostid == i.hostid))
            {
                let identity = if fixed.is_some() {
                    fixed_item_identity(reader, item).await?
                } else {
                    None
                };
                for (name, catalog) in &available {
                    for metric in catalog.metrics.iter().filter(|metric| {
                        metric_matches(item, metric, &facts)
                            && (fixed.is_none()
                                || matches_fixed_item(item, metric, catalog, identity.as_ref()))
                    }) {
                        candidates.push(PortableBindingCandidate {
                            catalog: catalog.catalog_id.clone(),
                            catalog_name: name.clone(),
                            metric: metric.id.clone(),
                            metric_name: metric.name.clone(),
                            lld_prototype: metric.origin
                                == zdashstitch_core::formats::MetricOrigin::LldPrototype,
                        });
                        catalogs.insert(catalog.catalog_id.clone(), catalog.clone());
                    }
                }
            }
            items.push(PortableBindingItem {
                itemid,
                name: item.map(|i| i.name.clone()),
                host: host.map(|h| h.name.clone()),
                hostid: host.map(|h| h.hostid.clone()),
                candidates,
            });
        }
        let (current, current_base, current_operations) = self.load_log(local_id)?;
        if current.revision != file.revision
            || current_base.storage_fingerprint() != base.storage_fingerprint()
            || (fixed.is_none()
                && materialize_existing_widgets(current_base, &current_operations)?
                    .storage_fingerprint()
                    != fingerprint)
        {
            return Err(WorkcopyError::new("workcopy_revision_conflict"));
        }
        let hosts = model
            .host_field_ids()
            .into_iter()
            .map(|hostid| PortableBindingHost {
                name: facts
                    .hosts
                    .get(&hostid)
                    .filter(|h| h.hostid == hostid)
                    .map(|h| h.name.clone()),
                hostid,
            })
            .collect();
        let patterns = model
            .sources()
            .filter_map(|(_, source)| {
                let value = match &source.kind {
                    SourceKind::HostPattern { pattern, .. }
                    | SourceKind::ItemPattern { pattern, .. } => pattern.clone(),
                    _ => return None,
                };
                Some(PortableBindingPattern {
                    page_index: source.field.widget.page_index,
                    widget_index: source.field.widget.widget_index,
                    field_name: source.field.field_name.clone(),
                    value,
                })
            })
            .collect();
        Ok(PortableBindingSetup {
            revision: file.revision,
            items,
            hosts,
            unresolved_graphs: model.graphids().len() + model.graph_prototype_ids().len(),
            patterns,
            catalogs,
            fixed_graph: fixed.is_some(),
        })
    }
    /// Create a separate local draft from explicit, verified item choices.
    /// The Zabbix gateway is read-only and the original copy is never changed.
    #[allow(clippy::too_many_arguments)]
    pub async fn make_portable_with_choices(
        &self,
        reader: &ReadOnlyGateway,
        connection_id: &str,
        local_id: &str,
        expected_revision: u64,
        catalogs: &std::collections::BTreeMap<String, zdashstitch_core::formats::MetricCatalog>,
        choices: &[PortableItemChoice],
        host_choices: &[PortableHostChoice],
        pattern_choices: &[PortablePatternChoice],
    ) -> Result<PortableConversionOutcome, WorkcopyError> {
        let (file, base, operations) = self.load_log(local_id)?;
        if file.source.connection_id != connection_id {
            return Err(WorkcopyError::new("workcopy_other_connection"));
        }
        if file.revision != expected_revision {
            return Err(WorkcopyError::new("workcopy_revision_conflict"));
        }
        let fixed = fixed_selection(&operations)?;
        let local = self
            .portable_binding_snapshot(reader, local_id, &file, &base, &operations, fixed)
            .await?;
        if local.server_version() != &reader.capabilities().version {
            return Err(WorkcopyError::new("clone_intent_server_changed"));
        }
        let fingerprint = local.storage_fingerprint().to_owned();
        let page_id = match file.kind {
            DraftKind::Dashboard => None,
            DraftKind::Page => Some(
                file.source
                    .page
                    .as_ref()
                    .ok_or_else(|| WorkcopyError::new("workcopy_corrupt"))?
                    .dashboard_pageid
                    .clone(),
            ),
        };
        let scoped = if let Some(id) = &page_id {
            let mut raw = local.raw_api_document().clone();
            let pages = raw["pages"]
                .as_array_mut()
                .ok_or_else(|| WorkcopyError::new("snapshot_corrupt"))?;
            pages.retain(|page| page["dashboard_pageid"].as_str() == Some(id));
            if pages.len() != 1 {
                return Err(WorkcopyError::new("workcopy_corrupt"));
            }
            VersionedDashboardSnapshot::from_adapter_raw(
                connection_id.to_owned(),
                local.server_version().clone(),
                raw,
            )
            .map_err(|_| WorkcopyError::new("snapshot_corrupt"))?
        } else {
            local.clone()
        };
        let registry = AdapterRegistry::widget_capabilities(scoped.server_version())
            .map_err(|_| WorkcopyError::new("clone_preview_adapter_missing"))?;
        let model = if fixed.is_some() {
            fixed_graph_copy_source_model(&scoped, &registry)
        } else {
            source_model(&scoped, &registry)
        }
        .map_err(|error| WorkcopyError::from_resolver(&error))?;
        let facts = collect_source_facts(reader, &model)
            .await
            .map_err(|error| WorkcopyError::from_resolver(&error))?;
        let mut bindings = validate_choices(&model.itemids(), &facts, catalogs, choices)?;
        if fixed.is_some() {
            verify_fixed_item_choices(reader, &facts, catalogs, choices).await?;
        }
        add_host_choices(&mut bindings, &model.host_field_ids(), &facts, host_choices)?;
        add_graphs(
            &mut bindings,
            &model.graphids(),
            &model.graph_prototype_ids(),
            &facts,
        )?;
        add_pattern_choices(&mut bindings, &model, pattern_choices)?;
        let evidence = bindings.for_snapshot(&scoped);
        let verified_implicit_page_order = page_id.is_none()
            && scoped.has_implicit_page_order()
            && file
                .base
                .preview_observation
                .as_ref()
                .and_then(|observation| observation.version_for(&base))
                .is_some()
            && reader.matches_live_version().await.unwrap_or(false);
        let mut bundle = match &page_id {
            Some(id) => convert_page_bound(&scoped, id, "portable".to_owned(), Some(evidence))?,
            None => convert_dashboard_bound(
                &scoped,
                "portable".to_owned(),
                Some(evidence),
                verified_implicit_page_order,
            )?,
        };
        append_converted_blueprints(&mut bundle, &scoped, page_id.as_deref(), &operations)?;
        apply_workcopy_name(&mut bundle, &file.name)?;
        if let Some(selection) = fixed {
            let verified = self
                .portable_binding_snapshot(
                    reader,
                    local_id,
                    &file,
                    &base,
                    &operations,
                    Some(selection),
                )
                .await?;
            if verified.storage_fingerprint() != fingerprint {
                return Err(WorkcopyError::new("fixed_graph_selection_changed"));
            }
            let fresh_facts = collect_source_facts(reader, &model)
                .await
                .map_err(|error| WorkcopyError::from_resolver(&error))?;
            validate_choices(&model.itemids(), &fresh_facts, catalogs, choices)?;
            verify_fixed_item_choices(reader, &fresh_facts, catalogs, choices).await?;
            if choices.iter().any(|choice| {
                facts.items.get(&choice.itemid) != fresh_facts.items.get(&choice.itemid)
            }) {
                return Err(binding_required());
            }
        }
        let (current, current_base, current_operations) = self.load_log(local_id)?;
        if current.revision != expected_revision
            || current_base.storage_fingerprint() != base.storage_fingerprint()
            || (fixed.is_none()
                && materialize_existing_widgets(current_base, &current_operations)?
                    .storage_fingerprint()
                    != fingerprint)
        {
            return Err(WorkcopyError::new("workcopy_revision_conflict"));
        }
        let root = self.store.root_path();
        let mut converted = with_preview_evidence(
            bundle,
            file.base.preview_observation.as_ref(),
            &base,
            &scoped,
            page_id.as_deref(),
        );
        if file.source.matches_publication_identity(reader) {
            let labels = choices
                .iter()
                .filter_map(|choice| {
                    let item = facts.items.get(&choice.itemid)?;
                    let host = facts.hosts.get(&item.hostid)?;
                    Some((
                        (choice.role.as_str(), choice.slot.as_str()),
                        host.name.as_str(),
                    ))
                })
                .collect();
            converted
                .preview
                .label_graph_hosts(&converted.bundle, &labels);
        }
        let saved_id = match file.kind {
            DraftKind::Page => {
                OfflinePageStore::new(root)
                    .save_converted(converted)?
                    .local_id
            }
            DraftKind::Dashboard => {
                OfflineDashboardStore::new(root)
                    .save_converted(converted)?
                    .local_id
            }
        };
        Ok(PortableConversionOutcome {
            local_id: saved_id,
            kind: file.kind,
        })
    }

    async fn portable_binding_snapshot(
        &self,
        reader: &ReadOnlyGateway,
        local_id: &str,
        file: &crate::workcopy::formats::WorkcopyFile,
        base: &VersionedDashboardSnapshot,
        operations: &[Operation],
        fixed: Option<&zdashstitch_zabbix::FixedGraphSelection>,
    ) -> Result<VersionedDashboardSnapshot, WorkcopyError> {
        let Some(selection) = fixed else {
            return materialize_existing_widgets(base.clone(), operations);
        };
        let changed = || WorkcopyError::new("fixed_graph_selection_changed");
        if file.kind != DraftKind::Dashboard
            || base.server_version().to_string() != "8.0.0"
            || !file.source.matches_publication_identity(reader)
        {
            return Err(WorkcopyError::new("fixed_graph_unavailable"));
        }
        if !reader.matches_live_version().await.unwrap_or(false)
            || !crate::source_check::check_snapshot_source(reader, local_id, base)
                .await?
                .is_current()
        {
            return Err(changed());
        }
        let snapshot = reader
            .fixed_graph_conversion_snapshot(base, selection)
            .await
            .map_err(|_| changed())?
            .ok_or_else(changed)?;
        if !crate::source_check::check_snapshot_source(reader, local_id, base)
            .await?
            .is_current()
            || !reader.matches_live_version().await.unwrap_or(false)
        {
            return Err(changed());
        }
        Ok(snapshot)
    }
    /// Read current source facts through the read-only gateway. This is not a
    /// conversion plan and does not authorize a save or any Zabbix write.
    pub async fn portable_source_evidence(
        &self,
        reader: &ReadOnlyGateway,
        connection_id: &str,
        local_id: &str,
    ) -> Result<PortableEvidenceSummary, WorkcopyError> {
        let (file, base, operations) = self.load_log(local_id)?;
        if file.source.connection_id != connection_id {
            return Err(WorkcopyError::new("workcopy_other_connection"));
        }
        let local = materialize_existing_widgets(base, &operations)?;
        if local.server_version() != &reader.capabilities().version {
            return Err(WorkcopyError::new("clone_intent_server_changed"));
        }
        let local_fingerprint = local.storage_fingerprint().to_owned();
        let scoped = match file.kind {
            DraftKind::Dashboard => local,
            DraftKind::Page => {
                let page_id = &file
                    .source
                    .page
                    .as_ref()
                    .ok_or_else(|| WorkcopyError::new("workcopy_corrupt"))?
                    .dashboard_pageid;
                let mut raw = local.raw_api_document().clone();
                let pages = raw["pages"]
                    .as_array_mut()
                    .ok_or_else(|| WorkcopyError::new("snapshot_corrupt"))?;
                pages.retain(|page| page["dashboard_pageid"].as_str() == Some(page_id));
                if pages.len() != 1 {
                    return Err(WorkcopyError::new("workcopy_corrupt"));
                }
                VersionedDashboardSnapshot::from_adapter_raw(
                    connection_id.to_owned(),
                    local.server_version().clone(),
                    raw,
                )
                .map_err(|_| WorkcopyError::new("snapshot_corrupt"))?
            }
        };
        let registry = AdapterRegistry::widget_capabilities(scoped.server_version())
            .map_err(|_| WorkcopyError::new("clone_preview_adapter_missing"))?;
        let model = source_model(&scoped, &registry)
            .map_err(|error| WorkcopyError::from_resolver(&error))?;
        let facts = collect_source_facts(reader, &model)
            .await
            .map_err(|error| WorkcopyError::from_resolver(&error))?;
        // The workcopy can change while the network request is in flight.
        let (current, current_base, current_operations) = self.load_log(local_id)?;
        let current_local = materialize_existing_widgets(current_base, &current_operations)?;
        if current.revision != file.revision
            || current_local.storage_fingerprint() != local_fingerprint
        {
            return Err(WorkcopyError::new("workcopy_revision_conflict"));
        }
        Ok(summarize(file.revision, &model.itemids(), &facts))
    }
}

pub(crate) fn fixed_selection(
    operations: &[Operation],
) -> Result<Option<&zdashstitch_zabbix::FixedGraphSelection>, WorkcopyError> {
    let fixed = operations.iter().find_map(|op| match op {
        Operation::FixedGraph(entry) => Some(&entry.selection),
        _ => None,
    });
    if fixed.is_some()
        && operations
            .iter()
            .any(|op| !matches!(op, Operation::FixedGraph(_) | Operation::AddWidget(_)))
    {
        return Err(WorkcopyError::new("fixed_graph_unavailable"));
    }
    Ok(fixed)
}

fn binding_required() -> WorkcopyError {
    WorkcopyError::new("portable_conversion_binding_required")
}

fn summarize(
    revision: u64,
    ids: &BTreeSet<String>,
    facts: &SourceFacts,
) -> PortableEvidenceSummary {
    let items: Vec<_> = ids
        .iter()
        .filter_map(|id| facts.items.get(id).filter(|item| &item.itemid == id))
        .collect();
    PortableEvidenceSummary {
        revision,
        referenced_items: ids.len(),
        visible_items: items.len(),
        missing_items: ids.len() - items.len(),
        missing_hosts: items
            .iter()
            .filter(|item| {
                facts
                    .hosts
                    .get(&item.hostid)
                    .is_none_or(|host| host.hostid != item.hostid)
            })
            .count(),
        plain_items: items
            .iter()
            .filter(|item| item.flags == ItemFlags::Plain)
            .count(),
        discovered_items: items
            .iter()
            .filter(|item| item.flags == ItemFlags::Discovered)
            .count(),
        other_items: items
            .iter()
            .filter(|item| matches!(item.flags, ItemFlags::Other(_)))
            .count(),
        inherited_items_with_visible_template: items
            .iter()
            .filter(|item| {
                item.templateid
                    .as_ref()
                    .is_some_and(|id| facts.template_names.contains_key(id))
            })
            .count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zdashstitch_zabbix::{HostDetails, ItemDetails};

    #[test]
    fn reports_missing_sources_without_disclosing_values() {
        let mut facts = SourceFacts::default();
        facts.items.insert(
            "10".into(),
            ItemDetails {
                itemid: "10".into(),
                hostid: "20".into(),
                key: "private.key".into(),
                name: "private name".into(),
                value_type: 0,
                units: "".into(),
                flags: ItemFlags::Plain,
                enabled: None,
                templateid: Some("30".into()),
                discovery: None,
                owner_name: None,
            },
        );
        let ids = ["10".to_owned(), "11".to_owned()].into_iter().collect();
        let summary = summarize(3, &ids, &facts);
        assert_eq!(
            (
                summary.visible_items,
                summary.missing_items,
                summary.missing_hosts
            ),
            (1, 1, 1)
        );
        assert_eq!(summary.inherited_items_with_visible_template, 0);
        let serialized = serde_json::to_string(&summary).unwrap_or_default();
        assert!(!serialized.contains("private"));
        facts.hosts.insert(
            "20".into(),
            HostDetails {
                hostid: "20".into(),
                host: "host".into(),
                name: "host".into(),
            },
        );
        facts.template_names.insert("30".into(), "template".into());
        let summary = summarize(3, &ids, &facts);
        assert_eq!(summary.missing_hosts, 0);
        assert_eq!(summary.inherited_items_with_visible_template, 1);
    }
}
