// SPDX-License-Identifier: MIT OR Apache-2.0

use serde_json::{Value, json};
use std::time::SystemTime;
use zdashstitch_core::formats::{Layout, ProjectRoot, RegistryState, TypedPortableBundle, Widget};
use zdashstitch_zabbix::{
    PortableUpdateReadback, ReadOnlyGateway, ReadWriteGateway, VersionedDashboardSnapshot,
};

use super::{PortableUpdateRecord, PortableUpdateRequest, VerifiedPortableUpdatePlan};
use crate::{
    CreatePlanError, LocalSession, PlanInvalidReason,
    portable_deployment::{self, StoredDeployment},
    portable_lld_review::bundle_fingerprint,
    publish_journal::{PublishJournal, TargetKey},
    workcopy::WorkcopyService,
};

fn stale() -> CreatePlanError {
    CreatePlanError::Invalidated(PlanInvalidReason::TargetChanged)
}

pub(super) fn clock_page(
    bundle: &TypedPortableBundle,
    source_page_id: Option<&str>,
) -> Option<Value> {
    let ProjectRoot::Page(page) = &bundle.project.root else {
        return None;
    };
    if source_page_id.is_some_and(|id| id != page.id) || page.display_period.unwrap_or(0) != 0 {
        return None;
    }
    let [
        Widget::Zabbix {
            widget_type,
            name,
            header: None,
            registry_state: RegistryState::Known,
            layout: Layout::Fixed { x, y, w, h },
            fields,
            ..
        },
    ] = page.widgets.as_slice()
    else {
        return None;
    };
    if widget_type != "clock" || !fields.is_empty() {
        return None;
    }
    Some(json!({
        "name":page.name,"display_period":"0","widgets":[{
            "type":"clock","name":name,"x":x.to_string(),"y":y.to_string(),
            "width":w.to_string(),"height":h.to_string(),"view_mode":"0","fields":[]
        }]
    }))
}

fn linked_target(
    entry: &StoredDeployment,
    reader: &ReadOnlyGateway,
    request: &PortableUpdateRequest,
    dashboardid: &str,
) -> bool {
    let state = &entry.state;
    state.project_id != request.local_id
        && state.connection_id == request.connection_id
        && state.server_identity_fingerprint == reader.identity().fingerprint()
        && entry.endpoint_fingerprint == reader.identity().endpoint_fingerprint()
        && state.target_server_version == "8.0.0"
        && state.dashboard.dashboardid == dashboardid
        && entry.mixed_title_baseline.is_none()
        && matches!(state.dashboard.pages.as_slice(), [page] if page.widgets.len() == 8)
        && entry.raw_snapshot["pages"]
            .as_array()
            .is_some_and(|pages| pages.len() == 1)
}

pub(super) fn still_current_deployment(
    service: &WorkcopyService,
    reader: &ReadOnlyGateway,
    request: &PortableUpdateRequest,
    id: &str,
    target: &VersionedDashboardSnapshot,
) -> bool {
    portable_deployment::load(&service.store).is_ok_and(|entries| {
        entries.iter().any(|entry| {
            entry.state.deployment_id == id
                && linked_target(entry, reader, request, target.dashboard_id())
                && entry.state.dashboard.fingerprint == target.fingerprint()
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
    clock: Value,
) -> Result<VerifiedPortableUpdatePlan, CreatePlanError> {
    let super::PortableUpdateIntent::AppendPage {
        dashboardid,
        after_pageid: Some(anchor),
        ..
    } = &request.intent
    else {
        return Err(stale());
    };
    let reader = client.reader();
    journal
        .check_target(&TargetKey::dashboard(
            &request.connection_id,
            Some(reader.identity().endpoint_fingerprint().to_owned()),
            dashboardid,
        ))
        .map_err(CreatePlanError::Journal)?;
    let entries = portable_deployment::load(&service.store).map_err(CreatePlanError::Workcopy)?;
    let mut matching = entries
        .iter()
        .filter(|entry| linked_target(entry, reader, &request, dashboardid));
    let entry = matching.next().ok_or_else(stale)?;
    if matching.next().is_some()
        || entry.state.dashboard.pages[0].dashboard_pageid != anchor.as_str()
    {
        return Err(stale());
    }
    let baseline = entry.snapshot().map_err(CreatePlanError::Workcopy)?;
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
    let update = client
        .verify_eight_zero_portable_fixed_clock_append(baseline, &clock, anchor)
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
    let deployment_id = &entry.state.deployment_id;
    let metadata = PortableUpdateRecord {
        readback: PortableUpdateReadback::AppendedFixedGlobalViewClockPage,
        deployment_id: Some(deployment_id.clone()),
        mapping: None,
        mixed_title: None,
    };
    if !metadata.valid_source("append_page", &request.local_id)
        || !still_current_deployment(service, reader, &request, deployment_id, update.target())
    {
        return Err(stale());
    }
    let source_name = clock["name"].as_str().ok_or_else(stale)?.to_owned();
    let created = SystemTime::now();
    let nonce = crate::publisher::plan_nonce(created);
    Ok(VerifiedPortableUpdatePlan {
        id: format!("zds-portable-update-{nonce:016x}"),
        update,
        evidence,
        metadata,
        request,
        action: "append_page",
        created,
        source_name,
    })
}
