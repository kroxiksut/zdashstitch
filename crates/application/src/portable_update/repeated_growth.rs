// SPDX-License-Identifier: MIT OR Apache-2.0

use std::time::SystemTime;

use zdashstitch_core::formats::{ProjectRoot, TypedPortableBundle, Widget};
use zdashstitch_zabbix::{
    PortableUpdateReadback, ReadWriteGateway, matches_created_dashboard_observation,
};

use super::{
    PortableUpdateRecord, PortableUpdateRequest, VerifiedPortableUpdatePlan,
    mixed_repeated_title::{linked_widgets, original_create_matches, still_current_deployment},
};
use crate::{
    CreatePlanError, JournalState, LocalSession, PlanInvalidReason,
    portable_deployment::{MixedTitleBundleFingerprint, PlannedDeployment, StoredDeployment},
    portable_lld_review::{bundle_fingerprint, repeated_growth_role},
    publish_journal::{JournalTarget, OperationKind, PublishJournal, TargetKey},
    workcopy::{WorkcopyError, WorkcopyService},
};

pub(super) fn grows_deployed_role(
    bundle: &TypedPortableBundle,
    deployment: &StoredDeployment,
) -> bool {
    let ProjectRoot::Dashboard(root) = &bundle.project.root else {
        return false;
    };
    let [page] = root.pages.as_slice() else {
        return false;
    };
    let [_, Widget::ItemValue { hosts, .. }] = page.widgets.as_slice() else {
        return false;
    };
    let Some(slots) = bundle
        .project
        .roles
        .get(&hosts.role)
        .and_then(|role| role.slots.as_ref())
    else {
        return false;
    };
    let [linked] = deployment.state.dashboard.pages.as_slice() else {
        return false;
    };
    slots.len()
        > linked
            .widgets
            .iter()
            .filter(|widget| widget.slot_id.is_some())
            .count()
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
    const ACTION: &str = "update_created";
    let stale = || CreatePlanError::Invalidated(PlanInvalidReason::TargetChanged);
    let unverified =
        || CreatePlanError::Workcopy(WorkcopyError::new("portable_repeated_growth_unverified"));
    let historical_entry = |id| {
        journal.entry(id).map_err(|error| {
            if error.code() == "operation_not_found" {
                super::shared_mixed_growth::missing_baseline()
            } else {
                CreatePlanError::Journal(error)
            }
        })
    };
    let (role, slots) = repeated_growth_role(bundle).ok_or_else(unverified)?;
    let ProjectRoot::Dashboard(root) = &bundle.project.root else {
        return Err(unverified());
    };
    let [page] = root.pages.as_slice() else {
        return Err(unverified());
    };
    let [
        Widget::Graph { id, title, .. },
        Widget::ItemValue { id: card_id, .. },
    ] = page.widgets.as_slice()
    else {
        return Err(unverified());
    };
    let state = &deployment.state;
    if request.revision <= state.source_revision || root.name != state.dashboard_name {
        return Err(unverified());
    }
    let [linked] = state.dashboard.pages.as_slice() else {
        return Err(unverified());
    };
    let [graph, cards @ ..] = linked.widgets.as_slice() else {
        return Err(unverified());
    };
    if linked.logical_id != page.id
        || graph.logical_id != *id
        || graph.slot_id.is_some()
        || cards.len() + 1 != slots.len()
        || !cards
            .iter()
            .zip(slots)
            .all(|(card, slot)| card.logical_id == *card_id && card.slot_id.as_ref() == Some(slot))
    {
        return Err(unverified());
    }
    let baseline = deployment.snapshot().map_err(CreatePlanError::Workcopy)?;
    let (links, previous_title) = linked_widgets(&baseline, deployment)?;
    if title != &previous_title {
        return Err(unverified());
    }

    // Undo exactly the trailing slot in the new bundle. The complete portable
    // fingerprint then has to prove that no secondary local edits are included.
    let mut previous = bundle.clone();
    previous
        .project
        .roles
        .get_mut(role)
        .and_then(|role| role.slots.as_mut())
        .and_then(Vec::pop)
        .ok_or_else(unverified)?;
    let normalized = MixedTitleBundleFingerprint::from_bundle(&previous)
        .map_err(CreatePlanError::Workcopy)?
        .ok_or_else(unverified)?;
    let proof = normalized
        .bind(state, &deployment.endpoint_fingerprint)
        .map_err(CreatePlanError::Workcopy)?;
    let legacy_create = match &deployment.mixed_title_baseline {
        Some(baseline) if *baseline == proof => None,
        Some(_) => return Err(unverified()),
        None if cards.len() == 2 => {
            let create = historical_entry(&state.deployment_id)?;
            if !original_create_matches(deployment, &create)
                || bundle_fingerprint(&previous).map_err(CreatePlanError::Workcopy)?
                    != create.source_fingerprint
            {
                return Err(unverified());
            }
            Some(create)
        }
        None => {
            // Legacy 2-to-3 records kept the proof of the two-slot draft.
            // The observed three-slot snapshot supplies the remaining fields.
            let last = historical_entry(&state.last_operation_id)?;
            let metadata = last.portable_update.as_ref().ok_or_else(unverified)?;
            previous
                .project
                .roles
                .get_mut(role)
                .and_then(|role| role.slots.as_mut())
                .and_then(Vec::pop)
                .ok_or_else(unverified)?;
            let legacy_bundle = MixedTitleBundleFingerprint::from_bundle(&previous)
                .map_err(CreatePlanError::Workcopy)?
                .ok_or_else(unverified)?;
            if last.kind != OperationKind::Update
                || last.intent != ACTION
                || !matches!(
                    last.state,
                    JournalState::Verified | JournalState::ReconciledVerified
                )
                || last.sends != 1
                || last.connection_id != state.connection_id
                || last.server_version != state.target_server_version
                || last.server_identity != state.server_identity_fingerprint
                || last.endpoint_fingerprint != deployment.endpoint_fingerprint
                || !matches!(last.target, JournalTarget::ExistingDashboard { ref dashboardid, .. }
                    if dashboardid == &state.dashboard.dashboardid)
                || !last.source.as_ref().is_some_and(|source| {
                    source.local_id == state.project_id && source.revision == state.source_revision
                })
                || metadata.deployment_id.as_ref() != Some(&state.deployment_id)
                || metadata.readback != PortableUpdateReadback::ExpandedRepeatedRole
                || !metadata
                    .mixed_title
                    .as_ref()
                    .is_some_and(|baseline| baseline.bundle == legacy_bundle)
                || !metadata
                    .readback
                    .matches_fingerprint(&baseline, &last.expected_fingerprint)
            {
                return Err(unverified());
            }
            None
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
    let before = PortableUpdateReadback::repeated_growth_baseline_fingerprint(&baseline)
        .ok_or_else(stale)?;
    if PortableUpdateReadback::repeated_growth_baseline_fingerprint(&target).as_deref()
        != Some(&before)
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
    let materialized = service
        .materialize_portable_repeated_growth_8_0(&evidence)
        .map_err(CreatePlanError::Workcopy)?;
    let document = materialized.as_document();
    let mapping = PlannedDeployment::from_repeated_growth(bundle, document, slots.len())
        .map_err(CreatePlanError::Workcopy)?;
    let update = client
        .verify_eight_zero_portable_repeated_growth(
            target,
            document,
            &links,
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
    if !still_current_deployment(service, &state.deployment_id, &proof) {
        return Err(stale());
    }
    let metadata = PortableUpdateRecord {
        readback: update.readback().clone(),
        deployment_id: Some(state.deployment_id.clone()),
        mapping: Some(mapping),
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
