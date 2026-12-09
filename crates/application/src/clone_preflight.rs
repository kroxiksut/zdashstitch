// SPDX-License-Identifier: MIT OR Apache-2.0

//! Local preparation and read-only revalidation for a pinned Clone branch.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use zdashstitch_zabbix::{
    AdapterRegistry, CreateScope, ReadOnlyGateway, VersionedDashboardSnapshot,
    create_requirements_for, eight_zero_clone_create_requirements,
};

use crate::clone_dashboard::{SavedCloneWorkcopy, validate_clone_references};
use crate::clone_mapping::{
    ClonePatternAction, CloneRevalidationContext, SourceHostDecision,
    revalidate_clone_mapping_from_source,
};
use crate::resolver::{
    Applicability, Evidence, FieldAddress, SourceKind, SourceValue, clone_source_model,
    collect_source_facts, host_inventory,
};
use crate::workcopy::{WorkcopyError, WorkcopyService};

fn retained_item_matches(
    current: Option<&zdashstitch_zabbix::ItemDetails>,
    saved: &crate::resolver::ItemEvidence,
    hostid: &str,
) -> bool {
    current.is_some_and(|item| {
        let same_origin = match &saved.origin {
            crate::resolver::ItemOrigin::Own => {
                item.templateid.is_none() && item.flags == zdashstitch_zabbix::ItemFlags::Plain
            }
            crate::resolver::ItemOrigin::Template {
                template_itemid, ..
            } => item.templateid.as_ref() == Some(template_itemid),
            crate::resolver::ItemOrigin::Discovered { prototype_key } => {
                item.flags == zdashstitch_zabbix::ItemFlags::Discovered
                    && item.discovery.as_ref().is_some_and(|link| {
                        &link.prototype_key == prototype_key
                            && link.currently_discovered != Some(false)
                    })
            }
        };
        item.itemid == saved.itemid
            && item.hostid == hostid
            && item.key == saved.key
            && item.value_type == saved.value_type
            && item.units == saved.units
            && item.enabled != Some(false)
            && same_origin
    })
}

#[cfg(test)]
mod retained_item_tests {
    use super::retained_item_matches;
    use crate::resolver::{ItemEvidence, ItemOrigin};
    use zdashstitch_zabbix::{ItemDetails, ItemDiscoveryLink, ItemFlags};

    #[test]
    fn retained_item_must_still_exist_on_the_same_host_with_the_same_metric_shape() {
        let saved = ItemEvidence {
            itemid: "10".into(),
            key: "memory.used".into(),
            name: "Memory".into(),
            value_type: 3,
            units: "B".into(),
            origin: ItemOrigin::Own,
        };
        let mut item = ItemDetails {
            itemid: "10".into(),
            hostid: "20".into(),
            key: "memory.used".into(),
            name: "Memory".into(),
            value_type: 3,
            units: "B".into(),
            flags: ItemFlags::Plain,
            enabled: Some(true),
            templateid: None,
            discovery: None,
            owner_name: None,
        };
        assert!(retained_item_matches(Some(&item), &saved, "20"));
        assert!(!retained_item_matches(None, &saved, "20"));
        assert!(!retained_item_matches(Some(&item), &saved, "21"));
        item.key = "different".into();
        assert!(!retained_item_matches(Some(&item), &saved, "20"));
        item.key = saved.key.clone();
        item.units = "%".into();
        assert!(!retained_item_matches(Some(&item), &saved, "20"));
        item.units = saved.units.clone();
        item.enabled = Some(false);
        assert!(!retained_item_matches(Some(&item), &saved, "20"));
        item.enabled = Some(true);
        item.templateid = Some("30".into());
        assert!(!retained_item_matches(Some(&item), &saved, "20"));

        let mut template = saved.clone();
        template.origin = ItemOrigin::Template {
            template_itemid: "30".into(),
            template_name: None,
        };
        assert!(retained_item_matches(Some(&item), &template, "20"));
        item.templateid = None;
        item.flags = ItemFlags::Discovered;
        item.discovery = Some(ItemDiscoveryLink {
            parent_itemid: "40".into(),
            prototype_key: "memory[{#ID}]".into(),
            currently_discovered: Some(true),
        });
        let mut discovered = saved.clone();
        discovered.origin = ItemOrigin::Discovered {
            prototype_key: "memory[{#ID}]".into(),
        };
        assert!(retained_item_matches(Some(&item), &discovered, "20"));
        item.discovery
            .as_mut()
            .unwrap_or_else(|| panic!("discovery"))
            .currently_discovered = Some(false);
        assert!(!retained_item_matches(Some(&item), &discovered, "20"));
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CloneKeptSource {
    pub field: FieldAddress,
    pub explicit_keep: bool,
}

/// Local preview evidence. A preview carries no write authority.
#[must_use]
pub struct CloneLocalPreview {
    local: VersionedDashboardSnapshot,
    kept: Vec<CloneKeptSource>,
    kept_digest: Option<String>,
    missing_contracts: Vec<&'static str>,
}

impl CloneLocalPreview {
    #[must_use]
    pub const fn local(&self) -> &VersionedDashboardSnapshot {
        &self.local
    }

    #[must_use]
    pub fn kept_on_source(&self) -> &[CloneKeptSource] {
        &self.kept
    }

    #[must_use]
    pub fn kept_digest(&self) -> Option<&str> {
        self.kept_digest.as_deref()
    }

    #[must_use]
    pub fn missing_contracts(&self) -> &[&'static str] {
        &self.missing_contracts
    }

    /// Checks the acknowledgement of this exact list and the local codec
    /// requirements. Live write permission is checked separately.
    pub fn check_confirmation(&self, kept_digest: Option<&str>) -> Result<(), WorkcopyError> {
        if let Some(contract) = self.missing_contracts.first() {
            return Err(WorkcopyError::new("write_contract_unverified").with("contract", *contract));
        }
        if self.kept_digest() != kept_digest {
            return Err(WorkcopyError::new("clone_kept_confirmation_required"));
        }
        Ok(())
    }
}

fn number(value: &Value) -> Option<usize> {
    value
        .as_u64()
        .and_then(|value| usize::try_from(value).ok())
        .or_else(|| value.as_str()?.parse().ok())
}

fn check_layout(local: &VersionedDashboardSnapshot) -> Result<(), WorkcopyError> {
    const COLUMNS: usize = 72;
    const ROWS: usize = 64;
    let invalid = || WorkcopyError::new("clone_layout_invalid");
    let pages = local.raw_api_document()["pages"]
        .as_array()
        .ok_or_else(invalid)?;
    for page in pages {
        let mut occupied = [0_u128; ROWS];
        for widget in page["widgets"].as_array().ok_or_else(invalid)? {
            let x = number(&widget["x"]).ok_or_else(invalid)?;
            let y = number(&widget["y"]).ok_or_else(invalid)?;
            let width = number(&widget["width"]).ok_or_else(invalid)?;
            let height = number(&widget["height"]).ok_or_else(invalid)?;
            if width == 0
                || height == 0
                || x.saturating_add(width) > COLUMNS
                || y.saturating_add(height) > ROWS
            {
                return Err(invalid());
            }
            let span = ((1_u128 << width) - 1) << x;
            for row in &mut occupied[y..y + height] {
                if *row & span != 0 {
                    return Err(WorkcopyError::new("clone_layout_overlap"));
                }
                *row |= span;
            }
        }
    }
    Ok(())
}

pub(crate) fn kept_sources(
    source: &VersionedDashboardSnapshot,
    branch: &SavedCloneWorkcopy,
) -> Result<Vec<CloneKeptSource>, WorkcopyError> {
    let mapping = branch.draft().mapping();
    let registry = AdapterRegistry::widget_capabilities(source.server_version())
        .map_err(|_| WorkcopyError::new("clone_preview_adapter_missing"))?;
    let model = clone_source_model(source, &registry)
        .map_err(|error| WorkcopyError::from_resolver(&error))?;
    let patterns = mapping
        .pattern_decisions
        .iter()
        .map(|decision| (&decision.requirement.field, &decision.action))
        .collect::<BTreeMap<_, _>>();
    let mut mapped = BTreeMap::new();
    for host in &mapping.mappings {
        let keep = host.decision == SourceHostDecision::KeepSource;
        for row in &host.references {
            if !patterns.contains_key(&row.field) && mapped.insert(&row.field, keep).is_some() {
                return Err(WorkcopyError::new("clone_field_mapped_twice"));
            }
        }
    }
    let mut kept = Vec::new();
    for (_, source) in model.sources() {
        let field = &source.field;
        if let Some(action) = patterns.get(field) {
            if **action == ClonePatternAction::KeepAsIs {
                kept.push(CloneKeptSource {
                    field: field.clone(),
                    explicit_keep: false,
                });
            }
            continue;
        }
        let decision = mapped.remove(field);
        if decision == Some(true) {
            kept.push(CloneKeptSource {
                field: field.clone(),
                explicit_keep: true,
            });
            continue;
        }
        if matches!(
            source.kind,
            SourceKind::Item { .. }
                | SourceKind::Graph { .. }
                | SourceKind::Host { .. }
                | SourceKind::ItemPrototype { .. }
                | SourceKind::GraphPrototype { .. }
                | SourceKind::HostPattern { .. }
        ) {
            if source.applicability == Applicability::Editable {
                if decision != Some(false) {
                    return Err(WorkcopyError::new("clone_mapping_incomplete"));
                }
            } else {
                if decision.is_some() {
                    return Err(WorkcopyError::new("clone_mapping_unsupported_field"));
                }
                kept.push(CloneKeptSource {
                    field: field.clone(),
                    explicit_keep: false,
                });
            }
        } else if decision.is_some() {
            return Err(WorkcopyError::new("clone_mapping_unsupported_field"));
        }
    }
    if !mapped.is_empty() {
        return Err(WorkcopyError::new("clone_mapping_incomplete"));
    }
    kept.sort_by(|left, right| left.field.cmp(&right.field));
    Ok(kept)
}

impl WorkcopyService {
    /// Checks the pinned Local against the current source and codec requirements.
    pub fn preview_clone_local(&self, local_id: &str) -> Result<CloneLocalPreview, WorkcopyError> {
        let branch = self.open_clone_workcopy(local_id)?;
        let source = self.local_snapshot(&branch.draft().intent().source().source_workcopy_id)?;
        self.preview_saved_clone(&branch, &source)
    }

    fn preview_saved_clone(
        &self,
        branch: &SavedCloneWorkcopy,
        source: &VersionedDashboardSnapshot,
    ) -> Result<CloneLocalPreview, WorkcopyError> {
        let intent = branch.draft().intent();
        let mapping = branch.draft().mapping();
        self.validate_saved_clone_current(branch)?;
        let kept = kept_sources(source, branch)?;
        let local = branch.local();
        if mapping
            .mappings
            .iter()
            .any(|host| host.added_series.is_some())
        {
            let rebuilt = crate::clone_mapping::materialize_clone(
                source,
                &mapping.mappings,
                &[],
                &mapping.pattern_decisions,
            )
            .map_err(|error| WorkcopyError::new(error.code()))?;
            if rebuilt.storage_fingerprint() != local.storage_fingerprint() {
                return Err(WorkcopyError::new("clone_local_changed"));
            }
        }
        validate_clone_references(local)?;
        check_layout(local)?;
        let missing_contracts = if local.server_version().major == 8 {
            eight_zero_clone_create_requirements(local, intent.target_name())
                .map_err(|error| WorkcopyError::new(error.code().as_str()))?;
            Vec::new()
        } else {
            let capabilities = AdapterRegistry::resolve(local.server_version().clone())
                .map_err(|_| WorkcopyError::new("clone_preview_adapter_missing"))?;
            create_requirements_for(local, CreateScope::Dashboard, intent.target_name())
                .map_err(|error| WorkcopyError::new(error.code().as_str()))?
                .missing_contracts(&capabilities.dashboard_create_contracts)
                .into_iter()
                .map(|contract| contract.as_str())
                .collect()
        };
        let kept_digest = if kept.iter().any(|entry| !entry.explicit_keep) {
            let encoded = serde_json::to_vec(&(
                branch.local_id(),
                intent.mapping_revision(),
                local.fingerprint(),
                &kept,
            ))
            .map_err(|_| WorkcopyError::new("clone_kept_digest_failed"))?;
            Some(format!("{:x}", Sha256::digest(encoded)))
        } else {
            None
        };
        Ok(CloneLocalPreview {
            local: local.clone(),
            kept,
            kept_digest,
            missing_contracts,
        })
    }

    /// Rechecks source freshness and binding evidence through read methods.
    pub async fn revalidate_clone_preview(
        &self,
        reader: &ReadOnlyGateway,
        local_id: &str,
    ) -> Result<CloneLocalPreview, WorkcopyError> {
        let branch = self.open_clone_workcopy(local_id)?;
        self.revalidate_saved_clone(reader, &branch).await
    }

    pub(crate) async fn revalidate_saved_clone(
        &self,
        reader: &ReadOnlyGateway,
        branch: &SavedCloneWorkcopy,
    ) -> Result<CloneLocalPreview, WorkcopyError> {
        let intent = branch.draft().intent();
        let source = intent.source();
        if reader.identity().fingerprint() != intent.server_identity_fingerprint()
            || reader.capabilities().version.to_string() != intent.server_version()
        {
            return Err(WorkcopyError::new("clone_intent_server_changed"));
        }
        let source_local = self.local_snapshot(&source.source_workcopy_id)?;
        let preview = self.preview_saved_clone(branch, &source_local)?;
        if !crate::source_check::check_snapshot_source(
            reader,
            branch.local_id(),
            branch.draft().base(),
        )
        .await?
        .is_current()
        {
            return Err(WorkcopyError::new("clone_remote_changed"));
        }
        let mapping = branch.draft().mapping();
        let selected = &intent.target().hosts;
        let selected_ids = selected
            .iter()
            .map(|host| host.hostid.clone())
            .collect::<Vec<_>>();
        let visible = reader
            .hosts_by_ids(&selected_ids)
            .await
            .map_err(|error| WorkcopyError::from_zabbix(&error))?;
        let mut visible_by_id = BTreeMap::new();
        for host in &visible {
            if visible_by_id.insert(host.hostid.as_str(), host).is_some() {
                return Err(WorkcopyError::new("clone_target_selection_changed"));
            }
        }
        for host in selected {
            let observed = visible_by_id
                .remove(host.hostid.as_str())
                .ok_or_else(|| WorkcopyError::new("clone_target_not_visible"))?;
            if observed.host != host.host || observed.name != host.name {
                return Err(WorkcopyError::new("clone_target_selection_changed"));
            }
        }
        if !visible_by_id.is_empty() {
            return Err(WorkcopyError::new("clone_target_selection_changed"));
        }
        let registry = AdapterRegistry::widget_capabilities(preview.local.server_version())
            .map_err(|_| WorkcopyError::new("clone_preview_adapter_missing"))?;
        let model = clone_source_model(&source_local, &registry)
            .map_err(|error| WorkcopyError::from_resolver(&error))?;
        let facts = collect_source_facts(reader, &model)
            .await
            .map_err(|error| WorkcopyError::from_resolver(&error))?;
        let inventory = host_inventory(&model, &facts);
        if !inventory.unattributed.is_empty() {
            return Err(WorkcopyError::new("clone_source_dependencies_unverified"));
        }
        for host in &mapping.mappings {
            if host.decision == SourceHostDecision::KeepSource
                && facts.hosts.get(&host.source_host.hostid) != Some(&host.source_host)
            {
                return Err(WorkcopyError::new("clone_mapping_changed"));
            }
            if host.decision == SourceHostDecision::KeepSource {
                for reference in &host.references {
                    if let SourceValue::Item { itemid } = &reference.source {
                        let Some(Evidence::Item(saved)) = &reference.source_evidence else {
                            return Err(WorkcopyError::new("clone_mapping_changed"));
                        };
                        if !retained_item_matches(
                            facts.items.get(itemid),
                            saved,
                            &host.source_host.hostid,
                        ) {
                            return Err(WorkcopyError::new("clone_mapping_changed"));
                        }
                    }
                }
            }
        }
        let fresh = revalidate_clone_mapping_from_source(
            reader,
            branch.draft().base(),
            &source_local,
            mapping,
            &CloneRevalidationContext {
                connection_id: source.connection_id.clone(),
                server_identity_fingerprint: intent.server_identity_fingerprint().to_owned(),
                server_version: intent.server_version().to_owned(),
                local_fingerprint: preview.local.fingerprint().to_owned(),
            },
        )
        .await
        .map_err(|error| WorkcopyError::new(error.code()))?;
        if &fresh != mapping {
            return Err(WorkcopyError::new("clone_mapping_changed"));
        }
        // This can detect a visible collision; the create method remains
        // the authority for an invisible dashboard with the same name.
        let named = reader
            .dashboards_named(&source.connection_id, intent.target_name())
            .await
            .map_err(|error| WorkcopyError::from_zabbix(&error))?;
        if !named.dashboards.is_empty() {
            return Err(WorkcopyError::new("dashboard_name_taken"));
        }
        if named.truncated {
            return Err(WorkcopyError::new("clone_name_visibility_incomplete"));
        }
        self.validate_saved_clone_current(branch)?;
        Ok(preview)
    }
}
