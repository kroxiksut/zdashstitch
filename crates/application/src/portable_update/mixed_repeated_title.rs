// SPDX-License-Identifier: MIT OR Apache-2.0

use std::time::SystemTime;

use zdashstitch_core::formats::{ProjectRoot, TypedPortableBundle, Widget};
use zdashstitch_zabbix::{
    LinkedGraphPage, PortableUpdateReadback, ReadWriteGateway, VersionedDashboardSnapshot,
    is_valid_dashboard_name, matches_created_dashboard_observation,
};

use super::{PortableUpdateRecord, PortableUpdateRequest, VerifiedPortableUpdatePlan};
use crate::{
    CreatePlanError, JournalState, LocalSession, PlanInvalidReason,
    portable_deployment::{
        self, MixedTitleBaseline, MixedTitleBundleFingerprint, PlannedDeployment, StoredDeployment,
        mapped_pages,
    },
    portable_lld_review::{bundle_fingerprint, portable_graph_and_repeated_item_count},
    publish_journal::{JournalEntry, OperationKind, PublishJournal, TargetKey},
    workcopy::{WorkcopyError, WorkcopyService},
};

const ACTION: &str = "update_created";

fn stale() -> CreatePlanError {
    CreatePlanError::Invalidated(PlanInvalidReason::TargetChanged)
}

pub(super) fn original_create_matches(
    deployment: &StoredDeployment,
    create: &JournalEntry,
) -> bool {
    let state = &deployment.state;
    state.last_operation_id == state.deployment_id
        && create.operation_id == state.deployment_id
        && create.kind == OperationKind::Create
        && create.intent == "create_dashboard"
        && matches!(
            create.state,
            JournalState::Verified | JournalState::ReconciledVerified
        )
        && create.sends == 1
        && create.created_dashboardid.as_deref() == Some(state.dashboard.dashboardid.as_str())
        && create.source.as_ref().is_some_and(|source| {
            source.local_id == state.project_id && source.revision == state.source_revision
        })
        && create.connection_id == state.connection_id
        && create.endpoint_fingerprint == deployment.endpoint_fingerprint
        && create.server_identity == state.server_identity_fingerprint
        && create.server_version == state.target_server_version
}

fn has_only_changed_title(
    bundle: &TypedPortableBundle,
    previous_title: &str,
    source_fingerprint: &str,
) -> Result<bool, WorkcopyError> {
    let mut baseline = bundle.clone();
    let ProjectRoot::Dashboard(root) = &mut baseline.project.root else {
        return Ok(false);
    };
    let [page] = root.pages.as_mut_slice() else {
        return Ok(false);
    };
    let [Widget::Graph { title, .. }, Widget::ItemValue { .. }] = page.widgets.as_mut_slice()
    else {
        return Ok(false);
    };
    if title == previous_title || !is_valid_dashboard_name(title) {
        return Ok(false);
    }
    previous_title.clone_into(title);
    Ok(bundle_fingerprint(&baseline)? == source_fingerprint)
}

pub(super) fn linked_widgets(
    baseline: &VersionedDashboardSnapshot,
    deployment: &StoredDeployment,
) -> Result<(LinkedGraphPage, String), CreatePlanError> {
    let [linked_page] = deployment.state.dashboard.pages.as_slice() else {
        return Err(stale());
    };
    let [graph_link, cards @ ..] = linked_page.widgets.as_slice() else {
        return Err(stale());
    };
    if graph_link.slot_id.is_some() || !(2..=3).contains(&cards.len()) {
        return Err(stale());
    }
    let widgets = baseline.raw_api_document()["pages"][0]["widgets"]
        .as_array()
        .ok_or_else(stale)?;
    let graph = widgets
        .iter()
        .find(|widget| widget["widgetid"] == graph_link.widgetid && widget["type"] == "svggraph")
        .ok_or_else(stale)?;
    let title = graph["name"].as_str().ok_or_else(stale)?;
    let links = LinkedGraphPage {
        pageid: linked_page.dashboard_pageid.clone(),
        widgetids: linked_page
            .widgets
            .iter()
            .map(|widget| widget.widgetid.clone())
            .collect(),
    };
    Ok((links, title.to_owned()))
}

pub(super) fn still_current_deployment(
    service: &WorkcopyService,
    deployment_id: &str,
    proof: &MixedTitleBaseline,
) -> bool {
    portable_deployment::load(&service.store).is_ok_and(|deployments| {
        deployments.into_iter().any(|entry| {
            entry.state.deployment_id == deployment_id
                && proof.matches(&entry.state, &entry.endpoint_fingerprint)
                && entry
                    .mixed_title_baseline
                    .as_ref()
                    .is_none_or(|baseline| baseline == proof)
        })
    })
}

pub(super) async fn plan(
    service: &WorkcopyService,
    journal: &PublishJournal,
    session: &LocalSession,
    client: &ReadWriteGateway,
    request: PortableUpdateRequest,
    bundle: &TypedPortableBundle,
    deployment: &StoredDeployment,
) -> Result<VerifiedPortableUpdatePlan, CreatePlanError> {
    let state = &deployment.state;
    let Some(count @ (2 | 3)) = portable_graph_and_repeated_item_count(bundle) else {
        return Err(stale());
    };
    let ProjectRoot::Dashboard(root) = &bundle.project.root else {
        return Err(stale());
    };
    if request.revision <= state.source_revision || root.name != state.dashboard_name {
        return Err(stale());
    }
    let [page] = root.pages.as_slice() else {
        return Err(stale());
    };
    let [Widget::Graph { title, .. }, Widget::ItemValue { .. }] = page.widgets.as_slice() else {
        return Err(stale());
    };
    let baseline = deployment.snapshot().map_err(CreatePlanError::Workcopy)?;
    let (links, previous_title) = linked_widgets(&baseline, deployment)?;
    if title == &previous_title || !is_valid_dashboard_name(title) {
        return Err(stale());
    }
    let normalized = MixedTitleBundleFingerprint::from_bundle(bundle)
        .map_err(CreatePlanError::Workcopy)?
        .ok_or_else(stale)?;
    let proof = normalized
        .bind(state, &deployment.endpoint_fingerprint)
        .map_err(CreatePlanError::Workcopy)?;
    let legacy_create = match &deployment.mixed_title_baseline {
        Some(baseline) if *baseline == proof => None,
        Some(_) => return Err(stale()),
        None => {
            let create = journal.entry(&state.deployment_id).map_err(|_| stale())?;
            if !original_create_matches(deployment, &create)
                || !has_only_changed_title(bundle, &previous_title, &create.source_fingerprint)
                    .map_err(CreatePlanError::Workcopy)?
            {
                return Err(stale());
            }
            Some(create)
        }
    };
    let reader = client.reader();
    let dashboardid = &state.dashboard.dashboardid;
    journal
        .check_target(&TargetKey::dashboard(
            &request.connection_id,
            Some(reader.identity().endpoint_fingerprint().to_owned()),
            dashboardid,
        ))
        .map_err(CreatePlanError::Journal)?;
    let target = reader
        .dashboard_snapshot(&request.connection_id, dashboardid)
        .await
        .map_err(|error| CreatePlanError::Read(error.failure()))?
        .ok_or_else(stale)?;
    let baseline_fingerprint =
        PortableUpdateReadback::mixed_title_fingerprint(&baseline).ok_or_else(stale)?;
    if PortableUpdateReadback::mixed_title_fingerprint(&target).as_deref()
        != Some(baseline_fingerprint.as_str())
    {
        return Err(stale());
    }
    if let Some(create) = &legacy_create {
        let expectation =
            crate::create_dashboard::portable_create_expectation(create).map_err(|_| stale())?;
        if !create
            .observed_fingerprint
            .as_deref()
            .is_some_and(|observed| {
                matches_created_dashboard_observation(&target, &expectation, observed)
            })
        {
            return Err(stale());
        }
    }

    let evidence = service
        .verify_portable_lld_for_plan(reader, &request.local_id, request.revision)
        .await
        .map_err(CreatePlanError::Workcopy)?;
    if bundle_fingerprint(bundle).map_err(CreatePlanError::Workcopy)?
        != evidence.draft_fingerprint()
    {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::DraftChanged,
        ));
    }
    evidence
        .require_full_mixed_sharing(count)
        .map_err(CreatePlanError::Workcopy)?;
    let materialized = service
        .materialize_portable_create_8_0(&evidence)
        .map_err(CreatePlanError::Workcopy)?;
    let document = materialized.as_document();
    let mapping = PlannedDeployment::from_materialized(&bundle.project, false, [document])
        .map_err(CreatePlanError::Workcopy)?;
    if mapped_pages(&mapping, target.raw_api_document()).map_err(CreatePlanError::Workcopy)?
        != state.dashboard.pages
    {
        return Err(stale());
    }
    if let Some(create) = &legacy_create {
        let original = create.planned_deployment.as_ref().ok_or_else(stale)?;
        if original.root_id != mapping.root_id
            || original.pages != mapping.pages
            || original
                .mixed_title_bundle
                .as_ref()
                .is_some_and(|bundle| bundle != &normalized)
        {
            return Err(stale());
        }
    }
    let proposal = client
        .verify_eight_zero_portable_graph_and_repeated_items_create(
            document,
            &request.connection_id,
            evidence.draft_fingerprint(),
            &root.name,
        )
        .await
        .map_err(CreatePlanError::Adapter)?;
    let update = client
        .verify_eight_zero_portable_mixed_repeated_graph_title_update(target, proposal, &links)
        .await
        .map_err(CreatePlanError::Adapter)?;
    if !session.is_current(request.session) {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::SessionEnded,
        ));
    }
    if !service.portable_draft_matches(
        &request.local_id,
        request.revision,
        evidence.draft_fingerprint(),
    ) {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::DraftChanged,
        ));
    }
    if !service.portable_lld_binding_state_matches(&evidence) {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::BindingsChanged,
        ));
    }
    if !still_current_deployment(service, &state.deployment_id, &proof) {
        return Err(stale());
    }
    let metadata = PortableUpdateRecord {
        readback: update.readback().clone(),
        deployment_id: Some(state.deployment_id.clone()),
        mapping: None,
        mixed_title: Some(proof),
    };
    if !metadata.valid_source(ACTION, &request.local_id) {
        return Err(stale());
    }
    let created = SystemTime::now();
    let nonce = crate::publisher::plan_nonce(created);
    Ok(VerifiedPortableUpdatePlan {
        id: format!("zds-portable-update-{nonce:016x}"),
        update,
        evidence,
        metadata,
        request,
        action: ACTION,
        created,
        source_name: root.name.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portable_lld_review::mixed_draft;
    use serde_json::json;

    #[test]
    fn create_bundle_fingerprint_allows_changing_only_a_nonempty_graph_title()
    -> Result<(), Box<dyn std::error::Error>> {
        for slots in [&["last", "first"][..], &["last", "first", "middle"][..]] {
            let original = mixed_draft(slots);
            let original_bundle = serde_json::from_value(original.clone())?;
            let fingerprint = bundle_fingerprint(&original_bundle)?;
            assert!(!has_only_changed_title(
                &original_bundle,
                "CPU",
                &fingerprint
            )?);
            let mut titled = original;
            titled["project"]["root"]["pages"][0]["widgets"][0]["title"] = json!("CPU trend");
            let current = serde_json::from_value(titled.clone())?;
            assert!(has_only_changed_title(&current, "CPU", &fingerprint)?);
            assert!(!has_only_changed_title(
                &current,
                "Previous title",
                &fingerprint
            )?);

            for (path, value) in [
                ("/project/root/name", json!("Dashboard alias")),
                ("/project/root/pages/0/name", json!("New page title")),
                ("/project/root/pages/0/widgets/0/title", json!("")),
                ("/project/root/pages/0/widgets/0/layout/w", json!(20)),
                ("/project/root/pages/0/widgets/1/title", json!("Card title")),
                ("/project/roles/hosts/slots/0", json!("relabelled-slot")),
                ("/catalogs/metrics/metrics/0/name", json!("Renamed metric")),
            ] {
                let mut changed = titled.clone();
                *changed.pointer_mut(path).ok_or("missing fixture field")? = value;
                let changed = serde_json::from_value(changed)?;
                assert!(
                    !has_only_changed_title(&changed, "CPU", &fingerprint)?,
                    "{path}",
                );
            }

            let mut renamed_role = titled;
            let roles = renamed_role["project"]["roles"]
                .as_object_mut()
                .ok_or("missing fixture roles")?;
            let hosts = roles.remove("hosts").ok_or("missing fixture role")?;
            roles.insert("servers".into(), hosts);
            let widgets = &mut renamed_role["project"]["root"]["pages"][0]["widgets"];
            for series in widgets[0]["series"]
                .as_array_mut()
                .ok_or("missing fixture series")?
            {
                series["hosts"]["role"] = json!("servers");
            }
            widgets[1]["hosts"]["role"] = json!("servers");
            let aliased: TypedPortableBundle = serde_json::from_value(renamed_role)?;
            aliased.validate()?;
            assert!(!has_only_changed_title(&aliased, "CPU", &fingerprint)?);
        }
        Ok(())
    }
}
