// SPDX-License-Identifier: MIT OR Apache-2.0

use std::time::SystemTime;

use zdashstitch_core::formats::{ProjectRoot, TypedPortableBundle};
use zdashstitch_zabbix::{LinkedGraphPage, PortableUpdateReadback, ReadWriteGateway};

use super::{
    PortableUpdateRecord, PortableUpdateRequest, VerifiedPortableUpdatePlan, linked_period,
};
use crate::{
    CreatePlanError, LocalSession, PlanInvalidReason,
    portable_deployment::{PlannedDeployment, StoredDeployment, mapped_pages},
    portable_lld_review::bundle_fingerprint,
    publish_journal::{PublishJournal, TargetKey},
    workcopy::WorkcopyService,
};

const ACTION: &str = "update_created";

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
    let ProjectRoot::Dashboard(root) = &bundle.project.root else {
        return Err(stale());
    };
    let state = &deployment.state;
    let [linked] = state.dashboard.pages.as_slice() else {
        return Err(stale());
    };
    if !deployment.matches_linked_rows_draft_name(&root.name) {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::DraftChanged,
        ));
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
    let baseline = deployment.snapshot().map_err(CreatePlanError::Workcopy)?;
    let readback = PortableUpdateReadback::UpdatedFixedGlobalViewGraph;
    let baseline_content = readback.fingerprint(&baseline).ok_or_else(stale)?;
    let target = reader
        .dashboard_snapshot(&request.connection_id, dashboardid)
        .await
        .map_err(|error| CreatePlanError::Read(error.failure()))?
        .filter(|target| readback.matches_fingerprint(target, &baseline_content))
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
    let (materialized, bindings) = service
        .materialize_portable_fixed_global_view(&evidence)
        .map_err(CreatePlanError::Workcopy)?;
    let mut desired = materialized.as_document().clone();
    let mapping = PlannedDeployment::from_materialized(&bundle.project, false, [&desired])
        .map_err(CreatePlanError::Workcopy)?;
    let mut managed = target.raw_api_document().clone();
    managed["pages"] = serde_json::json!([target.raw_api_document()["pages"][0]]);
    if mapped_pages(&mapping, &managed).map_err(CreatePlanError::Workcopy)? != state.dashboard.pages
    {
        return Err(stale());
    }
    desired["name"] = target.raw_api_document()["name"].clone();
    let link = LinkedGraphPage {
        pageid: linked.dashboard_pageid.clone(),
        widgetids: linked
            .widgets
            .iter()
            .map(|widget| widget.widgetid.clone())
            .collect(),
    };
    // Keep the journal's source fingerprint tied to the stored deployment.
    // The adapter independently compares its full content to a live read.
    let update = client
        .verify_eight_zero_portable_fixed_graph_update(
            baseline,
            &desired,
            bindings,
            &link,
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
    let metadata = PortableUpdateRecord {
        readback: update.readback().clone(),
        deployment_id: Some(state.deployment_id.clone()),
        mapping: None,
        mixed_title: None,
    };
    if !metadata.valid_source(ACTION, &request.local_id)
        || !linked_period::still_current_deployment(
            service,
            &request,
            &state.deployment_id,
            update.target(),
        )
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
