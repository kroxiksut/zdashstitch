// SPDX-License-Identifier: MIT OR Apache-2.0

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use zdashstitch_core::formats::{ProjectRoot, Widget};
use zdashstitch_zabbix::{
    DashboardPublishOutcome, LinkedGraphCompositionPage, LinkedGraphPage,
    MAX_PORTABLE_APPEND_WIDGETS, MAX_PORTABLE_GRAPH_PAGES, PortableGraphChange,
    PortableUpdateDifference, PortableUpdateReadback, ReadOnlyGateway, ReadWriteGateway,
    VerifiedPortableUpdate, VersionedDashboardSnapshot, is_valid_dashboard_name,
};

use crate::portable_deployment;
use crate::publish_journal::{
    Finish, JournalSource, JournalTarget, OperationKind, OperationRecord, PublishJournal,
    TargetKey, is_operation_id,
};
use crate::{
    CreatePlanError, JournalState, LocalSession, PlanInvalidReason, PublishReport,
    SessionGeneration, WriteStage,
    connections::ConnectionService,
    portable_lld_review::{PortableGraphSelection, VerifiedPortableLldEvidence},
    workcopy::{WorkcopyError, WorkcopyService},
};

mod fixed_clock_append;
mod fixed_global_view;
mod linked_period;
mod mixed_repeated_title;
mod repeated_growth;
mod shared_graph_growth;
mod shared_mixed_growth;

const MAX_AGE: Duration = Duration::from_secs(15 * 60);

async fn read_update_target(
    reader: &ReadOnlyGateway,
    connection_id: &str,
    dashboardid: &str,
) -> Result<VersionedDashboardSnapshot, CreatePlanError> {
    let target = reader
        .dashboard_snapshot(connection_id, dashboardid)
        .await
        .map_err(|error| CreatePlanError::Read(error.failure()))?
        .ok_or(CreatePlanError::Invalidated(
            PlanInvalidReason::TargetChanged,
        ))?;
    target
        .check_portable_update_scope()
        .map_err(CreatePlanError::Adapter)?;
    Ok(target)
}

fn target_geometry(page: &Value) -> Option<Vec<[u16; 4]>> {
    let number = |value: &Value| {
        value
            .as_u64()
            .or_else(|| value.as_str()?.parse().ok())
            .and_then(|v| u16::try_from(v).ok())
    };
    page.get("widgets")?
        .as_array()?
        .iter()
        .map(|widget| {
            Some([
                number(&widget["x"])?,
                number(&widget["y"])?,
                number(&widget["width"])?,
                number(&widget["height"])?,
            ])
        })
        .collect()
}

#[cfg(test)]
mod target_geometry_tests {
    use super::target_geometry;
    use serde_json::json;

    #[test]
    fn rejects_missing_malformed_negative_and_oversized_coordinates() {
        assert_eq!(
            target_geometry(&json!({"widgets":[{"x":"1","y":2,"width":"3","height":4}]})),
            Some(vec![[1, 2, 3, 4]])
        );
        for widget in [
            json!({"x":0,"y":0,"width":3}),
            json!({"x":"bad","y":0,"width":3,"height":4}),
            json!({"x":-1,"y":0,"width":3,"height":4}),
            json!({"x":65536,"y":0,"width":3,"height":4}),
        ] {
            assert_eq!(target_geometry(&json!({"widgets":[widget]})), None);
        }
        assert_eq!(target_geometry(&json!({})), None);
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PortableUpdateIntent {
    AppendPage {
        dashboardid: String,
        after_pageid: Option<String>,
        source_page_id: Option<String>,
    },
    AppendWidget {
        dashboardid: String,
        pageid: String,
        x: u32,
        y: u32,
    },
    AppendWidgets {
        dashboardid: String,
        pageid: String,
        source_page_id: String,
        widgets: Vec<SelectedWidgetPlacement>,
        #[serde(default)]
        auto_place: bool,
    },
    UpdateCreated {
        deployment_id: String,
    },
    ChangeAccess {
        deployment_id: String,
        access: zdashstitch_zabbix::DashboardAccessSelection,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedWidgetPlacement {
    widget_id: String,
    #[serde(default)]
    x: Option<u32>,
    #[serde(default)]
    y: Option<u32>,
}

pub struct PortableUpdateRequest {
    pub local_id: String,
    pub connection_id: String,
    pub revision: u64,
    pub session: SessionGeneration,
    pub intent: PortableUpdateIntent,
}

pub struct PortableUpdateConfirmation<'a> {
    pub plan_id: &'a str,
    pub acknowledge_deletions: bool,
    pub acknowledge_repeat_append: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PortableUpdateRecord {
    pub readback: PortableUpdateReadback,
    pub deployment_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping: Option<portable_deployment::PlannedDeployment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mixed_title: Option<portable_deployment::MixedTitleBaseline>,
}

impl PortableUpdateRecord {
    pub(crate) fn valid_source(&self, intent: &str, id: &str) -> bool {
        let page = id.strip_prefix("pg-").is_some_and(|tail| {
            tail.len() == 32
                && tail
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        });
        let dashboard = crate::workcopy::is_offline_dashboard_id(id);
        if let Some(proof) = &self.mixed_title {
            let valid_change = match (&self.readback, &self.mapping) {
                (PortableUpdateReadback::Exact, None) => true,
                (PortableUpdateReadback::ExpandedRepeatedRole, Some(mapping)) => {
                    mapping.root_id == id
                        && !mapping.create_another
                        && mapping.valid_pages()
                        && matches!(mapping.pages.as_slice(), [page]
                            if matches!(page.widgets.as_slice(), [graph, cards @ ..]
                                if graph.slot_id.is_none() && (3..=4).contains(&cards.len())
                                    && (cards.len() == 3 || mapping.mixed_title_bundle.is_some())
                                    && cards.iter().all(|card| card.slot_id.is_some()
                                        && card.widget_id == cards[0].widget_id
                                        && card.widget_id != graph.widget_id)))
                }
                (PortableUpdateReadback::ExpandedSharedMixed { additions }, Some(mapping)) => {
                    proof.bundle.is_exact_bundle()
                        && mapping.root_id == id
                        && !mapping.create_another
                        && mapping.valid_pages()
                        && mapping
                            .mixed_title_bundle
                            .as_ref()
                            .is_some_and(|bundle| bundle.is_exact_bundle())
                        && additions.len() == mapping.pages.len()
                        && (2..=3).contains(&additions.iter().map(Vec::len).sum::<usize>())
                        && additions
                            .iter()
                            .zip(&mapping.pages)
                            .all(|(additions, page)| {
                                additions.iter().all(|rect| {
                                    page.widgets.iter().any(|widget| {
                                        widget.slot_id.is_some()
                                            && widget.geometry.map(u32::from) == *rect
                                    })
                                })
                            })
                }
                _ => false,
            };
            return proof.valid()
                && intent == "update_created"
                && dashboard
                && self.deployment_id.as_deref().is_some_and(is_operation_id)
                && valid_change;
        }
        if let Some(mapping) = &self.mapping {
            let valid_mapping = match &self.readback {
                PortableUpdateReadback::LinkedComposition { pages } => {
                    pages.len() == mapping.pages.len()
                        && pages.iter().zip(&mapping.pages).all(|(proof, page)| {
                            proof.new_widgets <= page.widgets.len()
                                && (!proof.new_page || proof.new_widgets == page.widgets.len())
                        })
                }
                PortableUpdateReadback::ExpandedMixedHosts => {
                    matches!(mapping.pages.as_slice(), [overview, details]
                        if overview.widgets.len() == 4 && details.widgets.len() == 1)
                }
                PortableUpdateReadback::AppendedLinkedMixedPage { page_count } => {
                    (2..=3).contains(page_count)
                        && mapping.pages.len() == *page_count
                        && mapping.pages.iter().all(|page| page.widgets.len() == 2)
                }
                PortableUpdateReadback::AppendedLinkedMixedItem { widget_count } => {
                    (3..=4).contains(widget_count)
                        && matches!(mapping.pages.as_slice(), [page] if page.widgets.len() == *widget_count)
                }
                _ => false,
            };
            return valid_mapping
                && intent == "update_created"
                && dashboard
                && self.deployment_id.as_deref().is_some_and(is_operation_id)
                && mapping.root_id == id
                && !mapping.create_another
                && !mapping.pages.is_empty()
                && mapping.mixed_title_bundle.is_none()
                && mapping.valid_pages();
        }
        match (intent, &self.readback, &self.deployment_id) {
            ("append_page", PortableUpdateReadback::AppendedFixedGlobalViewClockPage, Some(id)) => {
                page && is_operation_id(id)
            }
            ("append_blueprint", PortableUpdateReadback::AppendedBlueprint, None) => {
                crate::workcopy::is_workcopy_id(id)
            }
            (
                "append_blueprint",
                PortableUpdateReadback::AppendedBlueprintAt {
                    page: 0..=49,
                    widget: 0..=255,
                },
                None,
            ) => crate::workcopy::is_workcopy_id(id),
            ("append_page", PortableUpdateReadback::AddedPage { page: 1..=49 }, None) => {
                page || dashboard
            }
            (
                "append_page",
                PortableUpdateReadback::InsertedPage {
                    page: index @ 1..=48,
                    page_count: count @ 3..=50,
                },
                None,
            ) => (page || dashboard) && index + 1 < *count,
            (
                "append_page",
                PortableUpdateReadback::AddedGraphAndItemPage {
                    page: index @ 1..=49,
                    page_count: count @ 2..=50,
                }
                | PortableUpdateReadback::AddedReferencePage {
                    page: index @ 1..=49,
                    page_count: count @ 2..=50,
                }
                | PortableUpdateReadback::AddedPatternCardsPage {
                    page: index @ 0..=49,
                    page_count: count @ 2..=50,
                }
                | PortableUpdateReadback::AddedPageWidgets {
                    page: index @ 1..=49,
                    page_count: count @ 2..=50,
                    widgets: 2..=MAX_PORTABLE_APPEND_WIDGETS,
                },
                None,
            ) => (page || dashboard) && index < count,
            (
                "append_widgets",
                PortableUpdateReadback::AddedWidget {
                    page: 0..=49,
                    widget: 0..=4607,
                }
                | PortableUpdateReadback::AddedDirectItem {
                    page: 0..=49,
                    widget: 0..=255,
                },
                None,
            ) => page || dashboard,
            (
                "append_widgets",
                PortableUpdateReadback::AddedGraphAndItem {
                    page: 0..=49,
                    first_widget: 0..=254,
                },
                None,
            ) => page || dashboard,
            (
                "append_widgets",
                PortableUpdateReadback::AddedPatternCards {
                    page: 0..=49,
                    first_widget: 0..=252,
                },
                None,
            ) => page || dashboard,
            (
                "append_widgets",
                PortableUpdateReadback::AddedWidgets {
                    page: 0..=49,
                    first_widget,
                    widgets: count @ 2..=MAX_PORTABLE_APPEND_WIDGETS,
                },
                None,
            ) => {
                (page || dashboard)
                    && first_widget
                        .checked_add(*count)
                        .is_some_and(|total| total <= 4608)
            }
            (
                "update_created",
                PortableUpdateReadback::Exact
                | PortableUpdateReadback::UpdatedGraph
                | PortableUpdateReadback::UpdatedFixedGlobalViewGraph
                | PortableUpdateReadback::UpdatedOrdinaryLinkedGraph
                | PortableUpdateReadback::UpdatedGraphAndItemReferences
                | PortableUpdateReadback::UpdatedGraphAndItemGeometry
                | PortableUpdateReadback::UpdatedLldItem
                | PortableUpdateReadback::UpdatedPatternItemName
                | PortableUpdateReadback::UpdatedPatternExpression
                | PortableUpdateReadback::UpdatedIndependentRolePairs { page: 0..=1 }
                | PortableUpdateReadback::ExpandedIndependentRole { page: 0..=1 }
                | PortableUpdateReadback::ExpandedSharedGraphs
                | PortableUpdateReadback::UpdatedLinkedPeriod
                | PortableUpdateReadback::UpdatedGraphAndItemsCompositionReferences,
                Some(id),
            ) => dashboard && is_operation_id(id),
            _ => false,
        }
    }
}

/// Only the live planner can issue this value, and confirmation consumes it.
pub struct VerifiedPortableUpdatePlan {
    id: String,
    update: VerifiedPortableUpdate,
    evidence: VerifiedPortableLldEvidence,
    metadata: PortableUpdateRecord,
    request: PortableUpdateRequest,
    action: &'static str,
    created: SystemTime,
    source_name: String,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PortableUpdatePreviewChange {
    UnchangedWidget {
        page: String,
        name: String,
        x: u32,
        y: u32,
    },
    AddPage {
        name: String,
        number: usize,
    },
    AddWidget {
        page: String,
        name: String,
        x: u32,
        y: u32,
    },
    RemovePage {
        name: String,
        number: usize,
    },
    RemoveWidget {
        page: String,
        name: String,
        x: u32,
        y: u32,
    },
    MovePage {
        name: String,
        from: usize,
        to: usize,
    },
    Geometry {
        page: String,
        widget: String,
        before: [u32; 4],
        after: [u32; 4],
    },
    Name {
        object: &'static str,
        before: String,
        after: String,
    },
    Field {
        page: String,
        widget: String,
        name: String,
        before: Option<String>,
        after: String,
    },
}

impl VerifiedPortableUpdatePlan {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn action(&self) -> &'static str {
        self.action
    }

    pub fn dashboardid(&self) -> &str {
        self.update.target().dashboard_id()
    }

    pub fn target_name(&self) -> &str {
        self.update.target().raw_api_document()["name"]
            .as_str()
            .unwrap_or_default()
    }

    pub fn source_name(&self) -> &str {
        &self.source_name
    }

    pub fn removes_content(&self) -> bool {
        self.update.differences().iter().any(|change| {
            matches!(
                change,
                PortableUpdateDifference::RemovePage { .. }
                    | PortableUpdateDifference::RemoveWidget { .. }
            )
        })
    }

    pub fn repeats_append(&self) -> bool {
        self.update.repeats_append()
    }

    pub fn access_change(
        &self,
    ) -> Option<(
        &zdashstitch_zabbix::DashboardAccessState,
        &zdashstitch_zabbix::DashboardAccessState,
    )> {
        self.update.access_change()
    }

    pub fn requires_public_acknowledgement(&self) -> bool {
        self.access_change()
            .is_some_and(|(before, after)| before.private && !after.private)
    }

    pub async fn preview_changes(
        &self,
        reader: &ReadOnlyGateway,
    ) -> Result<Vec<PortableUpdatePreviewChange>, CreatePlanError> {
        let item_field = |name: &str| {
            name == "itemid.0"
                || matches!(
                    name.split('.').collect::<Vec<_>>().as_slice(),
                    ["ds", _, "itemids", _]
                )
        };
        let mut id_set = BTreeSet::new();
        for difference in self.update.differences() {
            if let PortableUpdateDifference::Field {
                name,
                before,
                after,
                ..
            } = difference
                && item_field(name)
            {
                if !after.is_empty() {
                    id_set.insert(after.clone());
                }
                id_set.extend(before.iter().cloned());
            }
        }
        let ids: Vec<_> = id_set
            .into_iter()
            .filter(|id| self.update.fixed_clickhouse_preview_item(id).is_none())
            .collect();
        let items = reader
            .items_by_ids(&ids)
            .await
            .map_err(|error| CreatePlanError::Read(error.failure()))?;
        let not_visible =
            || CreatePlanError::Workcopy(WorkcopyError::new("portable_diff_item_not_visible"));
        let item = |id: &str| {
            if let Some((host, name, key)) = self.update.fixed_clickhouse_preview_item(id) {
                return Ok((host, Some(name), key));
            }
            items
                .iter()
                .find(|item| item.itemid == id)
                .map(|item| {
                    (
                        item.hostid.as_str(),
                        item.owner_name.as_deref(),
                        item.name.as_str(),
                    )
                })
                .ok_or_else(not_visible)
        };
        use PortableUpdateDifference::*;
        self.update
            .differences()
            .iter()
            .map(|difference| {
                Ok(match difference {
                    UnchangedWidget { page, name, x, y } => {
                        PortableUpdatePreviewChange::UnchangedWidget {
                            page: page.clone(),
                            name: name.clone(),
                            x: *x,
                            y: *y,
                        }
                    }
                    AddPage { name, number } => PortableUpdatePreviewChange::AddPage {
                        name: name.clone(),
                        number: *number,
                    },
                    AddWidget { page, name, x, y } => PortableUpdatePreviewChange::AddWidget {
                        page: page.clone(),
                        name: name.clone(),
                        x: *x,
                        y: *y,
                    },
                    RemovePage { name, number } => PortableUpdatePreviewChange::RemovePage {
                        name: name.clone(),
                        number: *number,
                    },
                    RemoveWidget { page, name, x, y } => {
                        PortableUpdatePreviewChange::RemoveWidget {
                            page: page.clone(),
                            name: name.clone(),
                            x: *x,
                            y: *y,
                        }
                    }
                    MovePage { name, from, to } => PortableUpdatePreviewChange::MovePage {
                        name: name.clone(),
                        from: *from,
                        to: *to,
                    },
                    Geometry {
                        page,
                        widget,
                        before,
                        after,
                    } => PortableUpdatePreviewChange::Geometry {
                        page: page.clone(),
                        widget: widget.clone(),
                        before: *before,
                        after: *after,
                    },
                    Name {
                        object,
                        before,
                        after,
                    } => PortableUpdatePreviewChange::Name {
                        object,
                        before: before.clone(),
                        after: after.clone(),
                    },
                    Field {
                        page,
                        widget,
                        name,
                        before,
                        after,
                    } if item_field(name) => {
                        let previous = before.as_deref().map(item).transpose()?;
                        let next = (!after.is_empty()).then(|| item(after)).transpose()?;
                        let show_owner = previous
                            .zip(next)
                            .is_some_and(|(previous, next)| previous.0 != next.0)
                            || next.is_none()
                            || (previous.is_none()
                                && (self.update.fixed_clickhouse_preview_item(after).is_some()
                                    || matches!(
                                        self.metadata.readback,
                                        PortableUpdateReadback::ExpandedMixedHosts
                                            | PortableUpdateReadback::ExpandedRepeatedRole
                                            | PortableUpdateReadback::ExpandedSharedGraphs
                                            | PortableUpdateReadback::ExpandedSharedMixed { .. }
                                            | PortableUpdateReadback::ExpandedIndependentRole { .. }
                                    )));
                        let display = |(_, owner, name): (&str, Option<&str>, &str)| {
                            if show_owner {
                                owner
                                    .filter(|owner| !owner.is_empty())
                                    .map(|owner| format!("{owner} / {name}"))
                                    .ok_or_else(not_visible)
                            } else {
                                Ok(name.to_owned())
                            }
                        };
                        PortableUpdatePreviewChange::Field {
                            page: page.clone(),
                            widget: widget.clone(),
                            name: name.clone(),
                            before: previous.map(display).transpose()?,
                            after: next.map(display).transpose()?.unwrap_or_default(),
                        }
                    }
                    Field {
                        page,
                        widget,
                        name,
                        before,
                        after,
                    } => PortableUpdatePreviewChange::Field {
                        page: page.clone(),
                        widget: widget.clone(),
                        name: name.clone(),
                        before: before.clone(),
                        after: after.clone(),
                    },
                })
            })
            .collect()
    }

    pub async fn confirm(
        self,
        confirmation: PortableUpdateConfirmation<'_>,
        service: &WorkcopyService,
        client: &ReadWriteGateway,
        journal: &PublishJournal,
        stage: &WriteStage,
    ) -> Result<(PublishReport, Option<WorkcopyError>), CreatePlanError> {
        let now = SystemTime::now();
        let id = confirmation.plan_id;
        if id != self.id
            || self.removes_content() != confirmation.acknowledge_deletions
            || self.repeats_append() != confirmation.acknowledge_repeat_append
        {
            return Err(CreatePlanError::ConfirmationMismatch);
        }
        if stage.generation() != self.request.session
            || now
                .duration_since(self.created)
                .map_or(true, |age| age >= MAX_AGE)
        {
            return Err(CreatePlanError::Invalidated(
                PlanInvalidReason::SessionEnded,
            ));
        }
        let reader = client.reader();
        let target = self.update.target();
        let endpoint = reader.identity().endpoint_fingerprint();
        let authority = reader.identity().fingerprint();
        service
            .revalidate_portable_lld_for_plan(reader, &self.evidence)
            .await
            .map_err(CreatePlanError::Workcopy)?;
        let record = OperationRecord {
            kind: OperationKind::Update,
            intent: self.action,
            connection_id: self.request.connection_id.clone(),
            server_version: target.server_version().to_string(),
            endpoint_fingerprint: endpoint.to_owned(),
            server_identity: authority.to_owned(),
            target: JournalTarget::ExistingDashboard {
                dashboardid: target.dashboard_id().to_owned(),
                name: None,
            },
            source: Some(JournalSource {
                local_id: self.request.local_id.clone(),
                revision: self.request.revision,
            }),
            planned_deployment: None,
            portable_update: Some(self.metadata.clone()),
            source_fingerprint: target.fingerprint().to_owned(),
            expected_fingerprint: self.update.expected_fingerprint().to_owned(),
            owner_userid: None,
            plan_created_at_ms: crate::create_dashboard::millis(self.created),
            confirmed_at_ms: crate::create_dashboard::millis(now),
        };
        let mut handle = journal
            .begin(id, &record)
            .map_err(CreatePlanError::Journal)?;
        let outcome = client
            .publish_verified_portable_update(&self.update, || {
                service.portable_draft_matches(
                    &self.request.local_id,
                    self.request.revision,
                    self.evidence.draft_fingerprint(),
                ) && service.portable_lld_binding_state_matches(&self.evidence)
                    && self.metadata.mixed_title.as_ref().is_none_or(|proof| {
                        self.metadata.deployment_id.as_deref().is_some_and(|id| {
                            mixed_repeated_title::still_current_deployment(service, id, proof)
                        })
                    })
                    && (self.metadata.readback != PortableUpdateReadback::ExpandedSharedGraphs
                        || self.metadata.deployment_id.as_deref().is_some_and(|id| {
                            shared_graph_growth::still_current_deployment(
                                service,
                                &self.request,
                                id,
                                target,
                            )
                        }))
                    && (!matches!(
                        self.metadata.readback,
                        PortableUpdateReadback::UpdatedLinkedPeriod
                            | PortableUpdateReadback::UpdatedFixedGlobalViewGraph
                    ) || self.metadata.deployment_id.as_deref().is_some_and(|id| {
                        linked_period::still_current_deployment(service, &self.request, id, target)
                    }))
                    && (self.metadata.readback
                        != PortableUpdateReadback::AppendedFixedGlobalViewClockPage
                        || self.metadata.deployment_id.as_deref().is_some_and(|id| {
                            fixed_clock_append::still_current_deployment(
                                service,
                                reader,
                                &self.request,
                                id,
                                target,
                            )
                        }))
                    && handle.admit_send()
            })
            .await;
        use DashboardPublishOutcome::*;
        let state = match outcome {
            Conflict => JournalState::Conflict,
            Verified => JournalState::Verified,
            FailedBeforeSend => JournalState::FailedBeforeSend,
            FailedAfterResponse => JournalState::FailedAfterResponse,
            UnknownOutcome => JournalState::UnknownOutcome,
            ReconciledVerified => JournalState::ReconciledVerified,
            ReconciledFailed => JournalState::ReconciledFailed,
        };
        let verified = matches!(outcome, Verified | ReconciledVerified);
        let journal_error = match handle.take_submit_error() {
            Some(error) => Some(error),
            None => handle
                .finish_with(Finish {
                    observed_fingerprint: verified.then(|| record.expected_fingerprint.clone()),
                    evidence: match outcome {
                        Conflict => Some("source_changed"),
                        Verified | ReconciledVerified => Some("expected_found"),
                        _ => None,
                    },
                    ..Finish::state(state)
                })
                .err(),
        };
        let entry = journal.entry(id).ok();
        let record_error = if verified && journal_error.is_none() {
            match &entry {
                Some(entry) => service.project_portable_update(reader, entry).await.err(),
                None => Some(WorkcopyError::new("deployment_read_back_unverified")),
            }
        } else {
            None
        };
        let report = PublishReport {
            plan_id: self.id,
            states: entry
                .map(|entry| {
                    entry
                        .transitions
                        .into_iter()
                        .map(|line| line.state)
                        .collect()
                })
                .unwrap_or_default(),
            deployment_state_may_advance: verified
                && journal_error.is_none()
                && record_error.is_none(),
            invalidated: (outcome == Conflict).then_some(PlanInvalidReason::TargetChanged),
            journal_error,
        };
        Ok((report, record_error))
    }
}

pub async fn plan_portable_update(
    service: &WorkcopyService,
    journal: &PublishJournal,
    session: &LocalSession,
    connections: &ConnectionService,
    request: PortableUpdateRequest,
) -> Result<VerifiedPortableUpdatePlan, CreatePlanError> {
    let stale = || CreatePlanError::Invalidated(PlanInvalidReason::TargetChanged);
    if !session.is_current(request.session) {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::SessionEnded,
        ));
    }
    let client = connections
        .portable_writer()
        .filter(|gateway| {
            gateway.reader().capabilities().version.to_string() == "8.0.0"
                && connections
                    .active()
                    .is_some_and(|(id, _, _)| id == request.connection_id)
        })
        .ok_or(CreatePlanError::Invalidated(
            PlanInvalidReason::ConnectionChanged,
        ))?;
    let reader = client.reader();
    let (revision, bundle) = service
        .load_portable_source_draft(&request.local_id)
        .map_err(CreatePlanError::Workcopy)?;
    let source_name = match &bundle.project.root {
        ProjectRoot::Dashboard(dashboard) => dashboard.name.clone(),
        ProjectRoot::Page(page) => page.name.clone(),
    };
    if revision != request.revision
        || !bundle
            .project
            .declared_compatibility
            .contains(&zdashstitch_core::Version::new(8, 0, 0))
    {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::DraftChanged,
        ));
    }
    let source_pages = match &bundle.project.root {
        ProjectRoot::Dashboard(dashboard) => dashboard.pages.as_slice(),
        ProjectRoot::Page(page) => std::slice::from_ref(page),
    };
    let choose_page = |id: Option<&str>| -> Result<_, CreatePlanError> {
        match id {
            Some(id) => source_pages
                .iter()
                .enumerate()
                .find(|(_, page)| page.id == id)
                .ok_or_else(stale),
            None if matches!(&bundle.project.root, ProjectRoot::Page(_)) => {
                source_pages.first().map(|page| (0, page)).ok_or_else(stale)
            }
            None => Err(stale()),
        }
    };
    let mut source_name = source_name;
    if let PortableUpdateIntent::AppendPage {
        after_pageid: Some(_),
        source_page_id,
        ..
    } = &request.intent
        && let Some(clock) = fixed_clock_append::clock_page(&bundle, source_page_id.as_deref())
        && client.portable_fixed_clock_append_contract_ready()
    {
        return fixed_clock_append::plan(
            service, journal, session, client, request, &bundle, clock,
        )
        .await;
    }
    let mut map_deployment = false;
    let mut ordinary_link = None;
    let mut scope = None;
    let mut auto_layouts = None;
    let (action, dashboardid, deployment_id, mut change) = match &request.intent {
        PortableUpdateIntent::AppendPage {
            dashboardid,
            after_pageid,
            source_page_id,
        } => {
            let (page_index, page) = choose_page(source_page_id.as_deref())?;
            if !(1..=MAX_PORTABLE_APPEND_WIDGETS).contains(&page.widgets.len()) {
                return Err(stale());
            }
            scope = Some(PortableGraphSelection {
                page_index,
                widgets: (0..page.widgets.len()).collect(),
            });
            source_name.clone_from(&page.name);
            (
                "append_page",
                dashboardid.clone(),
                None,
                PortableGraphChange::AppendPage {
                    after_pageid: after_pageid.clone(),
                },
            )
        }
        PortableUpdateIntent::AppendWidget {
            dashboardid,
            pageid,
            x,
            y,
        } => (
            "append_widgets",
            dashboardid.clone(),
            None,
            PortableGraphChange::AppendWidget {
                pageid: pageid.clone(),
                x: *x,
                y: *y,
            },
        ),
        PortableUpdateIntent::AppendWidgets {
            dashboardid,
            pageid,
            source_page_id,
            widgets,
            auto_place,
        } => {
            let (page_index, page) = choose_page(Some(source_page_id))?;
            if !(1..=MAX_PORTABLE_APPEND_WIDGETS).contains(&widgets.len()) {
                return Err(stale());
            }
            let mut positions = BTreeMap::new();
            for placement in widgets {
                let index = page
                    .widgets
                    .iter()
                    .position(|widget| widget.id() == placement.widget_id)
                    .ok_or_else(stale)?;
                let coordinates = if *auto_place {
                    if placement.x.is_some() != placement.y.is_some() {
                        return Err(stale());
                    }
                    (0, 0)
                } else {
                    (
                        placement.x.ok_or_else(stale)?,
                        placement.y.ok_or_else(stale)?,
                    )
                };
                if positions.insert(index, coordinates).is_some() {
                    return Err(stale());
                }
            }
            scope = Some(PortableGraphSelection {
                page_index,
                widgets: positions.keys().copied().collect(),
            });
            if *auto_place {
                auto_layouts = Some(
                    positions
                        .keys()
                        .map(|index| page.widgets[*index].layout().clone())
                        .collect::<Vec<_>>(),
                );
            }
            source_name.clone_from(&page.name);
            (
                "append_widgets",
                dashboardid.clone(),
                None,
                PortableGraphChange::AppendWidgets {
                    pageid: pageid.clone(),
                    placements: positions.into_values().collect(),
                },
            )
        }
        PortableUpdateIntent::UpdateCreated { deployment_id }
        | PortableUpdateIntent::ChangeAccess { deployment_id, .. } => {
            let ProjectRoot::Dashboard(root) = &bundle.project.root else {
                return Err(stale());
            };
            let entry = portable_deployment::load(&service.store)
                .map_err(CreatePlanError::Workcopy)?
                .into_iter()
                .find(|entry| entry.state.deployment_id == *deployment_id)
                .ok_or_else(stale)?;
            let state = &entry.state;
            if state.project_id != request.local_id
                || state.source_revision > request.revision
                || root.id != state.root_id
                || state.connection_id != request.connection_id
                || state.target_server_version != "8.0.0"
                || state.server_identity_fingerprint != reader.identity().fingerprint()
                || entry.endpoint_fingerprint != reader.identity().endpoint_fingerprint()
            {
                return Err(stale());
            }
            let linked_pages = &state.dashboard.pages;
            if client.portable_fixed_update_contract_ready()
                && matches!(&request.intent, PortableUpdateIntent::UpdateCreated { .. })
                && crate::portable_lld_review::has_fixed_global_view_graph(&bundle)
            {
                return fixed_global_view::plan(
                    service, journal, session, client, request, &bundle, &entry,
                )
                .await;
            }
            if matches!(&request.intent, PortableUpdateIntent::UpdateCreated { .. })
                && let Some(growth) = shared_graph_growth::candidate(&bundle, &entry)
            {
                return shared_graph_growth::plan(
                    service, journal, session, client, request, &entry, growth,
                )
                .await;
            }
            if linked_pages
                .iter()
                .flat_map(|page| &page.widgets)
                .any(|widget| widget.slot_id.is_some())
            {
                if !matches!(&request.intent, PortableUpdateIntent::UpdateCreated { .. }) {
                    return Err(stale());
                }
                if linked_pages.len() > 1 {
                    return shared_mixed_growth::plan(
                        service, journal, session, client, request, &bundle, &entry,
                    )
                    .await;
                }
                if repeated_growth::grows_deployed_role(&bundle, &entry) {
                    return repeated_growth::plan(
                        service, journal, session, client, request, &bundle, &entry,
                    )
                    .await;
                }
                return mixed_repeated_title::plan(
                    service, journal, session, client, request, &bundle, &entry,
                )
                .await;
            }
            let same_structure = root.pages.len() == linked_pages.len()
                && root.pages.iter().zip(linked_pages).all(|(source, linked)| {
                    source.id == linked.logical_id
                        && source.widgets.iter().map(|widget| widget.id()).eq(linked
                            .widgets
                            .iter()
                            .map(|widget| widget.logical_id.as_str()))
                });
            if same_structure
                && matches!(&request.intent, PortableUpdateIntent::UpdateCreated { .. })
                && crate::portable_lld_review::linked_period_fields(&bundle).is_some()
            {
                return linked_period::plan(
                    service, journal, session, client, request, &bundle, &entry,
                )
                .await;
            }
            if same_structure
                && matches!(&request.intent, PortableUpdateIntent::UpdateCreated { .. })
                && linked_pages
                    .iter()
                    .map(|page| page.widgets.len())
                    .sum::<usize>()
                    > 1
            {
                if entry.matches_linked_rows_draft_name(&root.name) {
                    ordinary_link = Some((
                        entry.snapshot().map_err(CreatePlanError::Workcopy)?,
                        linked_pages
                            .iter()
                            .map(|page| LinkedGraphPage {
                                pageid: page.dashboard_pageid.clone(),
                                widgetids: page
                                    .widgets
                                    .iter()
                                    .map(|widget| widget.widgetid.clone())
                                    .collect(),
                            })
                            .collect::<Vec<_>>(),
                    ));
                } else if crate::portable_lld_review::ordinary_linked_create(&bundle) {
                    return Err(CreatePlanError::Invalidated(
                        PlanInvalidReason::DraftChanged,
                    ));
                }
            }
            let graph_composition = entry.covers_graph_composition();
            let append_mixed_item = !graph_composition
                && matches!((root.pages.as_slice(), linked_pages.as_slice()), ([source], [old])
                    if (2..=3).contains(&old.widgets.len())
                        && source.id == old.logical_id
                        && source.widgets.len() == old.widgets.len() + 1
                        && source.widgets.iter().take(old.widgets.len()).map(|widget| widget.id())
                            .eq(old.widgets.iter().map(|widget| widget.logical_id.as_str())));
            let append_mixed_page = !graph_composition
                && (1..=2).contains(&linked_pages.len())
                && root.pages.len() == linked_pages.len() + 1
                && root.pages.iter().all(|page| page.widgets.len() == 2)
                && root.pages.iter().zip(linked_pages).all(|(source, linked)| {
                    source.id == linked.logical_id
                        && source.widgets.iter().map(|widget| widget.id()).eq(linked
                            .widgets
                            .iter()
                            .map(|widget| widget.logical_id.as_str()))
                });
            let host_expansion = !graph_composition
                && matches!(
                    (root.pages.as_slice(), linked_pages.as_slice()),
                    ([overview, details], [old_overview, old_details])
                        if overview.widgets.len() == 4 && details.widgets.len() == 1
                            && old_overview.widgets.len() == 3 && old_details.widgets.len() == 1
                )
                && root.pages.iter().zip(linked_pages).all(|(source, linked)| {
                    source.id == linked.logical_id
                        && source
                            .widgets
                            .iter()
                            .take(linked.widgets.len())
                            .map(|widget| widget.id())
                            .eq(linked
                                .widgets
                                .iter()
                                .map(|widget| widget.logical_id.as_str()))
                });
            let change = if let PortableUpdateIntent::ChangeAccess { access, .. } = &request.intent
            {
                if state.source_revision != request.revision || !same_structure {
                    return Err(stale());
                }
                PortableGraphChange::ChangeAccess(access.clone())
            } else if same_structure
                && let [page] = linked_pages.as_slice()
                && let [widget] = page.widgets.as_slice()
            {
                PortableGraphChange::UpdateCreated {
                    pageid: page.dashboard_pageid.clone(),
                    widgetid: widget.widgetid.clone(),
                }
            } else if graph_composition || host_expansion || append_mixed_page || append_mixed_item
            {
                let pages: Vec<_> = root
                    .pages
                    .iter()
                    .map(|source| {
                        let linked = linked_pages
                            .iter()
                            .find(|page| page.logical_id == source.id);
                        LinkedGraphCompositionPage {
                            pageid: linked.map(|page| page.dashboard_pageid.clone()),
                            widgetids: source
                                .widgets
                                .iter()
                                .map(|widget| {
                                    linked?
                                        .widgets
                                        .iter()
                                        .find(|deployed| deployed.logical_id == widget.id())
                                        .map(|deployed| deployed.widgetid.clone())
                                })
                                .collect(),
                        }
                    })
                    .collect();
                map_deployment = true;
                if append_mixed_page {
                    PortableGraphChange::AppendLinkedMixedPage { pages }
                } else if append_mixed_item {
                    PortableGraphChange::AppendLinkedMixedItem {
                        page: pages.into_iter().next().ok_or_else(stale)?,
                    }
                } else if host_expansion {
                    PortableGraphChange::ExpandMixedHosts { pages }
                } else {
                    PortableGraphChange::UpdateGraphComposition { pages }
                }
            } else if same_structure {
                let pages = linked_pages
                    .iter()
                    .map(|linked| LinkedGraphPage {
                        pageid: linked.dashboard_pageid.clone(),
                        widgetids: linked
                            .widgets
                            .iter()
                            .map(|widget| widget.widgetid.clone())
                            .collect(),
                    })
                    .collect();
                PortableGraphChange::UpdateGraphLabels { pages }
            } else {
                return Err(stale());
            };
            (
                "update_created",
                state.dashboard.dashboardid.clone(),
                Some((deployment_id.clone(), state.dashboard.fingerprint.clone())),
                change,
            )
        }
    };
    journal
        .check_target(&TargetKey::dashboard(
            &request.connection_id,
            Some(reader.identity().endpoint_fingerprint().to_owned()),
            &dashboardid,
        ))
        .map_err(CreatePlanError::Journal)?;
    let target = read_update_target(reader, &request.connection_id, &dashboardid).await?;
    if let Some(layouts) = auto_layouts {
        let PortableGraphChange::AppendWidgets { pageid, placements } = &mut change else {
            return Err(stale());
        };
        let pages = target.raw_api_document()["pages"]
            .as_array()
            .ok_or_else(stale)?;
        let mut matching = pages
            .iter()
            .filter(|page| page["dashboard_pageid"] == pageid.as_str());
        let page = matching.next().ok_or_else(stale)?;
        if matching.next().is_some() {
            return Err(stale());
        }
        let occupied = target_geometry(page).ok_or_else(stale)?;
        *placements = crate::portable_lld_review::place_append_widgets(&layouts, &occupied)
            .map_err(CreatePlanError::Workcopy)?;
    }
    let target_differs = deployment_id
        .as_ref()
        .is_some_and(|(_, fingerprint)| fingerprint != target.fingerprint());
    if target_differs
        && !ordinary_link.as_ref().is_some_and(|(baseline, _)| {
            let readback = PortableUpdateReadback::UpdatedOrdinaryLinkedGraph;
            readback
                .fingerprint(baseline)
                .is_some_and(|expected| readback.matches_fingerprint(&target, &expected))
        })
    {
        return Err(stale());
    }
    if matches!(request.intent, PortableUpdateIntent::UpdateCreated { .. })
        && let ProjectRoot::Dashboard(root) = &bundle.project.root
        && let Some(rotation) = root.rotation
    {
        let raw = target.raw_api_document();
        let number = |value: &Value| value.as_u64().or_else(|| value.as_str()?.parse().ok());
        if number(&raw["auto_start"]) != Some(u64::from(rotation.auto_start))
            || number(&raw["display_period"]) != Some(u64::from(rotation.display_period))
        {
            return Err(CreatePlanError::Workcopy(WorkcopyError::new(
                "portable_dashboard_rotation_update_unverified",
            )));
        }
    }
    let target_pages = target.raw_api_document()["pages"]
        .as_array()
        .ok_or_else(stale)?;
    match &change {
        PortableGraphChange::AppendPage { .. }
            if target_pages.len() >= MAX_PORTABLE_GRAPH_PAGES =>
        {
            return Err(stale());
        }
        PortableGraphChange::AppendWidget { pageid, .. }
        | PortableGraphChange::AppendWidgets { pageid, .. } => {
            let additions = match &change {
                PortableGraphChange::AppendWidgets { placements, .. } => placements.len(),
                _ => 1,
            };
            let used = target_pages
                .iter()
                .find(|page| page["dashboard_pageid"] == pageid.as_str())
                .and_then(|page| page["widgets"].as_array())
                .map(Vec::len)
                .ok_or_else(stale)?;
            if used.saturating_add(additions) > MAX_PORTABLE_APPEND_WIDGETS {
                return Err(stale());
            }
        }
        _ => {}
    }
    let append_page_widgets = match &change {
        PortableGraphChange::AppendPage { .. } => scope.as_ref().map(|scope| scope.widgets.len()),
        _ => None,
    };
    let append_reference_page = append_page_widgets == Some(2)
        && scope.as_ref().is_some_and(|scope| {
            source_pages[scope.page_index].widgets.iter().any(|widget| {
                matches!(widget, Widget::Zabbix { fields, .. } if fields.iter().any(|field| {
                    field.name == "reference" || field.name.ends_with("._reference")
                }))
            })
        });
    let evidence = service
        .verify_portable_lld_for_selection(reader, &request.local_id, request.revision, scope)
        .await
        .map_err(CreatePlanError::Workcopy)?;
    let ordinary_update = if let Some((baseline, links)) = ordinary_link
        && let Ok(document) = service.materialize_portable_ordinary_linked_8_0(&evidence)
    {
        // The deployment proves the draft name at Create and the target's
        // current name. Compare and patch the target under that server name.
        let server_name = &baseline.raw_api_document()["name"];
        if target.raw_api_document()["name"] != *server_name {
            return Err(stale());
        }
        let mut desired = document.as_document().clone();
        desired["name"] = server_name.clone();
        client
            .verify_eight_zero_ordinary_linked_graph_update(
                &baseline,
                &desired,
                &links,
                evidence.draft_fingerprint(),
            )
            .await
            .map_err(CreatePlanError::Adapter)?
    } else {
        None
    };
    if target_differs && ordinary_update.is_none() {
        return Err(stale());
    }
    let documents = if ordinary_update.is_some() {
        map_deployment = false;
        Ok(Vec::new())
    } else if matches!(&change, PortableGraphChange::ChangeAccess(_)) {
        Ok(Vec::new())
    } else if append_reference_page {
        service
            .materialize_portable_graph_8_0(&evidence)
            .map(|document| vec![document])
    } else if let PortableGraphChange::AppendWidgets { placements, .. } = &change {
        service.materialize_portable_append_8_0(&evidence, Some(placements))
    } else if matches!(append_page_widgets, Some(2 | 4)) {
        service.materialize_portable_append_8_0(&evidence, None)
    } else if matches!(&change, PortableGraphChange::ExpandMixedHosts { .. }) {
        service
            .materialize_portable_host_expansion_8_0(&evidence)
            .map(|document| vec![document])
    } else if matches!(&change, PortableGraphChange::AppendLinkedMixedPage { .. }) {
        service.materialize_portable_linked_mixed_append_8_0(&evidence)
    } else if matches!(&change, PortableGraphChange::AppendLinkedMixedItem { .. }) {
        service
            .materialize_portable_linked_mixed_item_append_8_0(&evidence)
            .map(|document| vec![document])
    } else if matches!(&change, PortableGraphChange::UpdateGraphLabels { .. }) {
        service
            .materialize_portable_linked_update_8_0(&evidence)
            .map(|document| vec![document])
    } else if append_page_widgets == Some(MAX_PORTABLE_APPEND_WIDGETS)
        || matches!(&change, PortableGraphChange::UpdateGraphComposition { .. })
    {
        service
            .materialize_portable_graph_8_0(&evidence)
            .map(|document| vec![document])
    } else {
        service.materialize_portable_graphs_8_0(&evidence)
    }
    .map_err(CreatePlanError::Workcopy)?;
    let deployment_mapping = map_deployment
        .then(|| {
            portable_deployment::PlannedDeployment::from_materialized(
                &bundle.project,
                false,
                documents.iter().map(|document| document.as_document()),
            )
        })
        .transpose()
        .map_err(CreatePlanError::Workcopy)?;
    let mut graphs = Vec::with_capacity(documents.len());
    for document in documents {
        let name = document.as_document()["name"]
            .as_str()
            .filter(|name| is_valid_dashboard_name(name))
            .ok_or_else(stale)?;
        let independent_expansion = matches!(&change, PortableGraphChange::UpdateGraphLabels { pages }
            if pages.len() == 2 && pages.iter().all(|page| page.widgetids.len() == 2))
            && document.as_document()["pages"]
                .as_array()
                .is_some_and(|pages| {
                    pages
                        .iter()
                        .flat_map(|page| page["widgets"].as_array().into_iter().flatten())
                        .any(|widget| {
                            widget["type"] == "svggraph"
                                && widget["fields"].as_array().is_some_and(|fields| {
                                    fields.iter().any(|field| field["name"] == "ds.0.itemids.2")
                                })
                        })
                });
        let proof = if append_reference_page {
            client
                .verify_eight_zero_portable_reference_page_append(
                    document.as_document(),
                    &request.connection_id,
                    evidence.draft_fingerprint(),
                    name,
                )
                .await
        } else if matches!(&change, PortableGraphChange::ExpandMixedHosts { .. })
            || independent_expansion
        {
            client
                .verify_eight_zero_portable_host_expansion(
                    document.as_document(),
                    &request.connection_id,
                    evidence.draft_fingerprint(),
                    name,
                )
                .await
        } else if matches!(&change, PortableGraphChange::AppendLinkedMixedItem { .. }) {
            client
                .verify_eight_zero_portable_linked_item_append(
                    document.as_document(),
                    &request.connection_id,
                    evidence.draft_fingerprint(),
                    name,
                )
                .await
        } else if matches!(&change, PortableGraphChange::AppendWidgets { placements, .. } if placements.len() == 1)
            && document.as_document()["pages"][0]["widgets"][0]["type"] == "item"
        {
            client
                .verify_eight_zero_portable_direct_item_append(
                    document.as_document(),
                    &request.connection_id,
                    evidence.draft_fingerprint(),
                    name,
                )
                .await
        } else {
            client
                .verify_eight_zero_portable_graph_create(
                    document.as_document(),
                    &request.connection_id,
                    evidence.draft_fingerprint(),
                    name,
                )
                .await
        };
        graphs.push(proof.map_err(CreatePlanError::Adapter)?);
    }
    let update = if let Some(update) = ordinary_update {
        update
    } else {
        client
            .verify_eight_zero_portable_update(graphs, target, change)
            .await
            .map_err(CreatePlanError::Adapter)?
    };
    let metadata = PortableUpdateRecord {
        readback: update.readback().clone(),
        deployment_id: deployment_id.map(|(id, _)| id),
        mapping: deployment_mapping,
        mixed_title: None,
    };
    if !metadata.valid_source(action, &request.local_id) {
        return Err(stale());
    }
    let created = SystemTime::now();
    let nonce = crate::publisher::plan_nonce(created);
    let id = format!("zds-portable-update-{nonce:016x}");
    Ok(VerifiedPortableUpdatePlan {
        id,
        update,
        evidence,
        metadata,
        request,
        action,
        created,
        source_name,
    })
}
