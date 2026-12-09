// SPDX-License-Identifier: MIT OR Apache-2.0

use std::{collections::BTreeMap, time::SystemTime};

use zdashstitch_core::formats::{
    Cardinality, DashboardRotation, ProjectRoot, Selection, TypedPortableBundle, Widget,
};
use zdashstitch_zabbix::{LinkedGraphPage, ReadWriteGateway, VersionedDashboardSnapshot};

use super::{PortableUpdateRecord, PortableUpdateRequest, VerifiedPortableUpdatePlan};
use crate::{
    CreatePlanError, LocalSession, PlanInvalidReason,
    portable_deployment::{self, StoredDeployment},
    portable_lld_review::bundle_fingerprint,
    publish_journal::{PublishJournal, TargetKey},
    workcopy::WorkcopyService,
};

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
                && state.source_revision < request.revision
                && state.dashboard.dashboardid == target.dashboard_id()
                && state.dashboard.fingerprint == target.fingerprint()
        })
    })
}

pub(super) struct SharedGraphGrowth<'a> {
    bundle: &'a TypedPortableBundle,
    changed: Vec<(usize, usize)>,
}

pub(super) fn candidate<'a>(
    bundle: &'a TypedPortableBundle,
    deployment: &StoredDeployment,
) -> Option<SharedGraphGrowth<'a>> {
    let ProjectRoot::Dashboard(root) = &bundle.project.root else {
        return None;
    };
    if root
        .rotation
        .is_some_and(|rotation| rotation != DashboardRotation::LEGACY_DEFAULT)
    {
        return None;
    }
    let baseline = deployment.snapshot().ok()?;
    let linked = &deployment.state.dashboard.pages;
    if root.pages.len() != linked.len() {
        return None;
    }
    let mut groups: BTreeMap<&str, Vec<(usize, usize, bool)>> = BTreeMap::new();
    for (p, (page, linked)) in root.pages.iter().zip(linked).enumerate() {
        if page.id != linked.logical_id || page.widgets.len() != linked.widgets.len() {
            return None;
        }
        let raw_widgets = baseline.raw_api_document()["pages"][p]["widgets"].as_array()?;
        for (w, (widget, link)) in page.widgets.iter().zip(&linked.widgets).enumerate() {
            let Widget::Graph { id, series, .. } = widget else {
                return None;
            };
            if id != &link.logical_id || link.slot_id.is_some() {
                return None;
            }
            let [series] = series.as_slice() else {
                continue;
            };
            if series.hosts.selection != Selection::All || series.hosts.slot_id.is_some() {
                continue;
            }
            let role = bundle.project.roles.get(&series.hosts.role)?;
            let count = role.slots.as_ref()?.len();
            if role.cardinality != Cardinality::Many || !(3..=4).contains(&count) {
                continue;
            }
            let raw = raw_widgets
                .iter()
                .find(|widget| widget["widgetid"] == link.widgetid)?;
            let fields = raw["fields"].as_array()?;
            groups.entry(&series.hosts.role).or_default().push((
                p,
                w,
                fields.len() + 2 == count * 2 + 1,
            ));
        }
    }
    let mut changed = groups
        .values()
        .filter(|group| group.len() >= 2 && group.iter().all(|(_, _, expands)| *expands));
    let group = changed.next()?;
    if changed.next().is_some() {
        return None;
    }
    Some(SharedGraphGrowth {
        bundle,
        changed: group.iter().map(|(p, w, _)| (*p, *w)).collect(),
    })
}

pub(super) async fn plan(
    service: &WorkcopyService,
    journal: &PublishJournal,
    session: &LocalSession,
    client: &ReadWriteGateway,
    request: PortableUpdateRequest,
    deployment: &StoredDeployment,
    growth: SharedGraphGrowth<'_>,
) -> Result<VerifiedPortableUpdatePlan, CreatePlanError> {
    let stale = || CreatePlanError::Invalidated(PlanInvalidReason::TargetChanged);
    let state = &deployment.state;
    if request.revision <= state.source_revision {
        return Err(stale());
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
    if target.fingerprint() != state.dashboard.fingerprint {
        return Err(stale());
    }
    let evidence = service
        .verify_portable_lld_for_plan(reader, &request.local_id, request.revision)
        .await
        .map_err(CreatePlanError::Workcopy)?;
    if bundle_fingerprint(growth.bundle).map_err(CreatePlanError::Workcopy)?
        != evidence.draft_fingerprint()
    {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::DraftChanged,
        ));
    }
    let document = service
        .materialize_portable_shared_graph_growth_8_0(&evidence)
        .map_err(CreatePlanError::Workcopy)?;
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
    let update = client
        .verify_eight_zero_portable_shared_graph_growth(
            target,
            document.as_document(),
            &links,
            &growth.changed,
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
    let action = "update_created";
    if !metadata.valid_source(action, &request.local_id) {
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
        action,
        created,
        source_name: state.dashboard_name.clone(),
    })
}
