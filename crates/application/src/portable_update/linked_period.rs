// SPDX-License-Identifier: MIT OR Apache-2.0

use std::time::SystemTime;

use zdashstitch_core::formats::{ProjectRoot, TypedPortableBundle};
use zdashstitch_zabbix::{LinkedGraphPage, ReadWriteGateway, VersionedDashboardSnapshot};

use super::{PortableUpdateRecord, PortableUpdateRequest, VerifiedPortableUpdatePlan};
use crate::{
    CreatePlanError, LocalSession, PlanInvalidReason,
    portable_deployment::{self, PlannedDeployment, StoredDeployment, mapped_pages},
    portable_lld_review::{bundle_fingerprint, linked_period_fields},
    publish_journal::{PublishJournal, TargetKey},
    workcopy::{WorkcopyError, WorkcopyService},
};

const ACTION: &str = "update_created";

fn stale() -> CreatePlanError {
    CreatePlanError::Invalidated(PlanInvalidReason::TargetChanged)
}

pub(super) fn still_current_deployment(
    service: &WorkcopyService,
    request: &PortableUpdateRequest,
    deployment_id: &str,
    target: &VersionedDashboardSnapshot,
) -> bool {
    portable_deployment::load(&service.store).is_ok_and(|deployments| {
        deployments.iter().any(|entry| {
            let state = &entry.state;
            state.deployment_id == deployment_id
                && state.project_id == request.local_id
                && state.connection_id == request.connection_id
                && state.source_revision <= request.revision
                && state.dashboard.dashboardid == target.dashboard_id()
                && state.dashboard.fingerprint == target.fingerprint()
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
    let ProjectRoot::Dashboard(root) = &bundle.project.root else {
        return Err(stale());
    };
    let state = &deployment.state;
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
        .filter(|target| target.fingerprint() == state.dashboard.fingerprint)
        .ok_or_else(stale)?;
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
    let links: Vec<_> = state
        .dashboard
        .pages
        .iter()
        .map(|page| LinkedGraphPage {
            pageid: page.dashboard_pageid.clone(),
            widgetids: page
                .widgets
                .iter()
                .map(|widget| widget.widgetid.clone())
                .collect(),
        })
        .collect();
    let masks = evidence.dynamic_group().ok_or_else(|| {
        CreatePlanError::Workcopy(WorkcopyError::new("portable_pattern_review_changed"))
    })?;
    // A replacement confirmed without editing the draft cannot rename a
    // deployment whose name was chosen separately at Create.
    let provider_grew = linked_period_fields(bundle)
        .is_some_and(|(_, _, masks)| matches!(masks.len(), 12 | 13))
        && document["pages"][0]["widgets"][0]["fields"]
            .as_array()
            .is_some_and(|fields| fields.len() == 8);
    let target_name = if request.revision == state.source_revision || provider_grew {
        &state.dashboard_name
    } else {
        &root.name
    };
    let proposal = client
        .verify_eight_zero_linked_period_update_proposal(
            document,
            &request.connection_id,
            evidence.draft_fingerprint(),
            target_name,
            masks,
            evidence.linked_period_lld_rows(),
        )
        .await
        .map_err(CreatePlanError::Adapter)?;
    let update = client
        .verify_eight_zero_portable_linked_period_update(target, proposal, &links)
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
    let metadata = PortableUpdateRecord {
        readback: update.readback().clone(),
        deployment_id: Some(state.deployment_id.clone()),
        mapping: None,
        mixed_title: None,
    };
    if !metadata.valid_source(ACTION, &request.local_id)
        || !still_current_deployment(service, &request, &state.deployment_id, update.target())
    {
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
