// SPDX-License-Identifier: MIT OR Apache-2.0

use std::time::SystemTime;

use zdashstitch_core::formats::{ProjectRoot, TypedPortableBundle};
use zdashstitch_zabbix::{
    LinkedGraphCompositionPage, PortableUpdateReadback, ReadWriteGateway,
    VersionedDashboardSnapshot, matches_created_dashboard_observation,
};

use super::{PortableUpdateRecord, PortableUpdateRequest, VerifiedPortableUpdatePlan};
use crate::{
    CreatePlanError, JournalState, LocalSession, PlanInvalidReason,
    portable_deployment::{
        MixedTitleBundleFingerprint, PlannedDeployment, StoredDeployment, mapped_pages,
    },
    portable_lld_review::{bundle_fingerprint, shared_mixed_shape},
    publish_journal::{JournalTarget, OperationKind, PublishJournal, TargetKey},
    workcopy::{WorkcopyError, WorkcopyService},
};

const ACTION: &str = "update_created";

pub(super) fn missing_baseline() -> CreatePlanError {
    CreatePlanError::Workcopy(WorkcopyError::new(
        "portable_shared_mixed_growth_missing_baseline",
    ))
}

fn historical_proof(
    journal: &PublishJournal,
    deployment: &StoredDeployment,
    previous: &MixedTitleBundleFingerprint,
    baseline: &VersionedDashboardSnapshot,
) -> bool {
    let state = &deployment.state;
    let Ok(entry) = journal.entry(&state.last_operation_id) else {
        return false;
    };
    if state.last_operation_id == state.deployment_id {
        return super::mixed_repeated_title::original_create_matches(deployment, &entry)
            && entry.planned_deployment.as_ref().is_some_and(|mapping| {
                mapping.mixed_title_bundle.as_ref() == Some(previous)
                    && mapped_pages(mapping, baseline.raw_api_document())
                        .is_ok_and(|pages| pages == state.dashboard.pages)
            })
            && crate::create_dashboard::portable_create_expectation(&entry).is_ok_and(
                |expectation| {
                    entry
                        .observed_fingerprint
                        .as_deref()
                        .is_some_and(|observed| {
                            matches_created_dashboard_observation(baseline, &expectation, observed)
                        })
                },
            );
    }
    entry.kind == OperationKind::Update
        && entry.intent == ACTION
        && matches!(
            entry.state,
            JournalState::Verified | JournalState::ReconciledVerified
        )
        && entry.sends == 1
        && entry.connection_id == state.connection_id
        && entry.server_version == state.target_server_version
        && entry.server_identity == state.server_identity_fingerprint
        && entry.endpoint_fingerprint == deployment.endpoint_fingerprint
        && matches!(entry.target, JournalTarget::ExistingDashboard { ref dashboardid, .. }
            if dashboardid == &state.dashboard.dashboardid)
        && entry.source.as_ref().is_some_and(|source| {
            source.local_id == state.project_id && source.revision == state.source_revision
        })
        && entry.observed_fingerprint.as_deref() == Some(entry.expected_fingerprint.as_str())
        && entry.portable_update.as_ref().is_some_and(|update| {
            update.deployment_id.as_ref() == Some(&state.deployment_id)
                && matches!(
                    update.readback,
                    PortableUpdateReadback::ExpandedSharedMixed { .. }
                )
                && update.mapping.as_ref().is_some_and(|mapping| {
                    mapping.mixed_title_bundle.as_ref() == Some(previous)
                        && mapped_pages(mapping, baseline.raw_api_document())
                            .is_ok_and(|pages| pages == state.dashboard.pages)
                })
                && update
                    .readback
                    .matches_fingerprint(baseline, &entry.expected_fingerprint)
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
    let stale = || CreatePlanError::Invalidated(PlanInvalidReason::TargetChanged);
    let unverified = |reason| {
        CreatePlanError::Workcopy(
            WorkcopyError::new("portable_shared_mixed_growth_unverified").with("reason", reason),
        )
    };
    let shape = shared_mixed_shape(bundle)
        .filter(|shape| (3..=4).contains(&shape.slots.len()))
        .ok_or_else(|| unverified("shape"))?;
    let ProjectRoot::Dashboard(root) = &bundle.project.root else {
        return Err(unverified("root"));
    };
    let state = &deployment.state;
    if request.revision <= state.source_revision || root.name != state.dashboard_name {
        return Err(unverified("source_revision_or_name"));
    }
    // The full old bundle must be recoverable by removing exactly one slot.
    // A server snapshot alone does not establish a local catalog or role.
    let mut previous = bundle.clone();
    previous
        .project
        .roles
        .get_mut(shape.role)
        .and_then(|role| role.slots.as_mut())
        .and_then(Vec::pop)
        .ok_or_else(|| unverified("missing_new_slot"))?;
    let previous =
        MixedTitleBundleFingerprint::exact_bundle(&previous).map_err(CreatePlanError::Workcopy)?;
    let proof = previous
        .bind(state, &deployment.endpoint_fingerprint)
        .map_err(CreatePlanError::Workcopy)?;
    let baseline = deployment.snapshot().map_err(CreatePlanError::Workcopy)?;
    match &deployment.mixed_title_baseline {
        Some(stored) if stored == &proof => {}
        Some(_) => return Err(unverified("draft_baseline_differs")),
        None if historical_proof(journal, deployment, &previous, &baseline) => {}
        None => return Err(missing_baseline()),
    }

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
    if target.fingerprint() != baseline.fingerprint() {
        return Err(stale());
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
    let document = service
        .materialize_portable_shared_mixed_8_0(&evidence)
        .map_err(CreatePlanError::Workcopy)?;
    let mapping = PlannedDeployment::from_shared_mixed_growth(
        bundle,
        document.as_document(),
        shape.slots.len(),
    )
    .map_err(CreatePlanError::Workcopy)?;
    if mapping.pages.len() != state.dashboard.pages.len() {
        return Err(unverified("page_count"));
    }
    let new_slot = shape
        .slots
        .last()
        .ok_or_else(|| unverified("missing_new_slot"))?;
    let links = mapping
        .pages
        .iter()
        .zip(&state.dashboard.pages)
        .map(|(page, linked)| {
            if page.page_id != linked.logical_id {
                return Err(unverified("page_mapping"));
            }
            let mut old = linked.widgets.iter();
            let widgetids = page
                .widgets
                .iter()
                .map(|widget| {
                    if widget.slot_id.as_ref() == Some(new_slot) {
                        return Ok(None);
                    }
                    old.next()
                        .filter(|old| {
                            old.logical_id == widget.widget_id && old.slot_id == widget.slot_id
                        })
                        .map(|old| Some(old.widgetid.clone()))
                        .ok_or_else(|| unverified("widget_mapping"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            if old.next().is_some() {
                return Err(unverified("widget_mapping_count"));
            }
            Ok(LinkedGraphCompositionPage {
                pageid: Some(linked.dashboard_pageid.clone()),
                widgetids,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let update = client
        .verify_eight_zero_portable_shared_mixed_growth(
            target,
            document.as_document(),
            &links,
            &shape.groups,
            shape.slots.len(),
            evidence.draft_fingerprint(),
        )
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
    if !super::mixed_repeated_title::still_current_deployment(service, &state.deployment_id, &proof)
    {
        return Err(stale());
    }
    let metadata = PortableUpdateRecord {
        readback: update.readback().clone(),
        deployment_id: Some(state.deployment_id.clone()),
        mapping: Some(mapping),
        mixed_title: Some(proof),
    };
    if !metadata.valid_source(ACTION, &request.local_id) {
        return Err(unverified("operation_metadata"));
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
