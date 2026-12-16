// SPDX-License-Identifier: MIT OR Apache-2.0

//! P2-06 «Save as copy» (O-019): one [`VerifiedCreatePlan`] creates one new
//! private global dashboard from the Local of a workcopy in the same
//! connection; the source dashboard is never written. A dashboard draft
//! copies every page of Local; a page draft creates a dashboard of exactly
//! its page (owner decision 28.10.2026, item 2), with the dashboard
//! properties of Local. Everything else — plan invariants, journal,
//! reconciliation — is the same for both kinds.
//!
//! Verification steps of [`plan_save_as_copy`], in order (any failure means
//! no plan and no write):
//!
//! 1. the local session that admitted the request is still current, and no
//!    publication journal entry blocks the target (an unfinished create
//!    with the same name or from the same workcopy, P2-04D);
//! 2. the draft is the one previewed: `local_id`, `revision`, Base and
//!    Local fingerprints; the workcopy belongs to the requested connection;
//! 3. the target name is checked against visible dashboards — a hint only:
//!    another user's private dashboard with the name is invisible
//!    (P1-IN-04), so the server may still answer `already exists`;
//! 4. publication blockers: exact server version, live authority, every
//!    `dashboard.create` contract (`create_private_dashboard`,
//!    `create_copy_read_widgets`, `create_reconcile_unknown_outcome`, and
//!    `create_copy_unknown_widgets` for widgets the registry does not know),
//!    for a page draft no widget link to another page of Local
//!    (`scope_link_crossing`, side `provider_outside`), valid and not
//!    visibly taken name;
//! 5. the adapter builds the create bound to the live publication authority
//!    (endpoint, server identity, version, credential, write epoch).
//!
//! Every create contract is `Unsupported` until the P2-06A laboratory
//! contract passes, so step 4 blocks every real plan today.
//!
//! [`publish_save_as_copy_plan`] is the only send path: it repeats the
//! session, draft and authority checks right before send, opens the
//! publication journal entry (the target must still be free; the record
//! holds the [`CreateExpectation`], the durable reconciliation key), lets
//! the adapter re-check contracts and the name, commits `submitting` with
//! fsync, sends exactly one `dashboard.create`, reads back and appends the
//! outcome (state mapping in `create_dashboard/journaling.rs`).
//! `already exists` is the final `dashboard_name_taken`; an unknown outcome
//! is reconciled by reads only ([`reconcile_create`] after a restart);
//! nothing is ever retried or renamed.
//!
//! A `read_only` connection cannot plan at all:
//!
//! ```compile_fail
//! async fn read_only(
//!     service: &zdashstitch_application::workcopy::WorkcopyService,
//!     journal: &zdashstitch_application::PublishJournal,
//!     session: &zdashstitch_application::LocalSession,
//!     reader: &zdashstitch_zabbix::ReadOnlyGateway,
//!     request: &zdashstitch_application::SaveAsCopyRequest,
//! ) {
//!     let _ =
//!         zdashstitch_application::plan_save_as_copy(service, journal, session, reader, request)
//!             .await;
//! }
//! ```
//!
//! Control: the same call compiles with the read-write gateway.
//!
//! ```no_run
//! async fn read_write(
//!     service: &zdashstitch_application::workcopy::WorkcopyService,
//!     journal: &zdashstitch_application::PublishJournal,
//!     session: &zdashstitch_application::LocalSession,
//!     writer: &zdashstitch_zabbix::ReadWriteGateway,
//!     request: &zdashstitch_application::SaveAsCopyRequest,
//! ) {
//!     let _ =
//!         zdashstitch_application::plan_save_as_copy(service, journal, session, writer, request)
//!             .await;
//! }
//! ```

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use thiserror::Error;
use zdashstitch_zabbix::{
    AccessMode, CapabilityState, CreateExpectation, CreateReconciliation, CreateRejection,
    CreateRejectionCode, CreateScope, DashboardCreateOutcome, Failure, PublicationContext,
    ReadOnlyGateway, ReadWriteGateway, VerifiedDashboardCreate, VersionedDashboardSnapshot,
    ZabbixCapabilities, create_requirements_for, is_valid_dashboard_name,
    verify_dashboard_create_for,
};

use crate::offline_dashboards::CopiedGraphComposition;
use crate::publish_journal::{JournalError, PublishJournal, TargetKey, TargetRef};
use crate::publisher::{
    CapabilityCheck, CompatibilityFinding, CompatibilityReport, FindingCode, FindingGroup,
    FindingSeverity, FindingSubject, JournalState, PlanInvalidReason, plan_nonce,
};
use crate::replace_host::{SessionContext, materialize_local_operations, materialize_replacement};
use crate::workcopy::blueprint::AddWidgetEntry;
use crate::workcopy::formats::{CreatedDashboardRecord, WorkcopyFile};
use crate::workcopy::operations::Operation;
use crate::workcopy::{DraftKind, WorkcopyError, WorkcopyService, now_ms};
use crate::{LocalSession, SessionGeneration, WriteStage};

mod clone_publication;
mod journaling;
pub(crate) use journaling::expectation_of;

pub use clone_publication::{
    ClonePublicationPreview, ClonePublicationRequest, plan_clone_dashboard,
    plan_clone_dashboard_with_access, preflight_clone_publication, publish_clone_dashboard_plan,
};
pub(crate) use journaling::expectation_of as portable_create_expectation;
pub use journaling::{CreateRecovery, reconcile_create};

/// Intent code of this plan (ADR-006).
pub const SAVE_AS_COPY_OPERATION: &str = "save_as_copy";

/// What the user saw in the Save as copy preview. The plan is bound to
/// exactly this; any difference invalidates it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SaveAsCopyRequest {
    pub local_id: String,
    /// Connection profile of the active session.
    pub connection_id: String,
    /// Workcopy revision shown.
    pub revision: u64,
    /// Base fingerprint shown.
    pub base_fingerprint: String,
    /// Local fingerprint shown.
    pub local_fingerprint: String,
    /// New dashboard name typed by the user (user data).
    pub target_name: String,
    /// Generation the request was admitted under.
    pub session: SessionGeneration,
}

/// The saved workcopy revision and fingerprints used by the copy dialog.
#[derive(Debug, serde::Serialize)]
pub struct SaveAsCopySource {
    pub revision: u64,
    pub base_fingerprint: String,
    pub local_fingerprint: String,
}

impl WorkcopyService {
    fn eight_zero_copy_source(&self, local_id: &str) -> Result<EightZeroCopySource, WorkcopyError> {
        let (file, base, operations) = self.load_log(local_id)?;
        let blueprints: Vec<_> = operations
            .iter()
            .filter_map(|operation| match operation {
                Operation::AddWidget(entry) => Some(entry),
                _ => None,
            })
            .collect();
        let fixed_graph = operations.iter().find_map(|op| match op {
            Operation::FixedGraph(entry) => Some(entry),
            _ => None,
        });
        let replacement = operations.iter().find_map(|op| match op {
            Operation::ReplaceHost(entry) => Some(entry),
            _ => None,
        });
        let has_replacement = replacement.is_some();
        if operations
            .iter()
            .any(|op| matches!(op, Operation::Style(_)))
            || (fixed_graph.is_none()
                && !blueprints.is_empty()
                && blueprints.len() != operations.len())
        {
            return Err(WorkcopyError::new("reusable_workcopy_publish_unsupported"));
        }
        if file.kind != DraftKind::Dashboard
            || file.source.page.is_some()
            || base.server_version().to_string() != "8.0.0"
        {
            return Err(WorkcopyError::new("write_contract_unverified")
                .with("contract", "clone_dashboard_8_0_0"));
        }
        let (local, local_fingerprint) = if let Some(entry) = fixed_graph {
            let local = materialize_replacement(base.clone(), &operations)?;
            let fingerprint = if has_replacement {
                entry.replacement_copy_fingerprint(&operations)?
            } else {
                entry.copy_fingerprint(&blueprints)?
            };
            (local, fingerprint)
        } else if !blueprints.is_empty() {
            // The adapter materializes the addition after validating its shape.
            // The operation digest also commits to the locally selected binding.
            (base.clone(), AddWidgetEntry::copy_fingerprint(&blueprints)?)
        } else {
            let local = materialize_local_operations(base.clone(), &operations)?;
            let fingerprint = local.fingerprint().to_owned();
            (local, fingerprint)
        };
        Ok(EightZeroCopySource {
            file,
            base,
            local,
            local_fingerprint,
            blueprints: blueprints.into_iter().cloned().collect(),
            has_replacement,
            top_hosts_evidence: replacement
                .and_then(|entry| entry.calculation.top_hosts_evidence.clone()),
            fixed_graph: fixed_graph.cloned(),
        })
    }

    pub fn eight_zero_save_as_copy_source(
        &self,
        local_id: &str,
    ) -> Result<SaveAsCopySource, WorkcopyError> {
        let source = self.eight_zero_copy_source(local_id)?;
        Ok(SaveAsCopySource {
            revision: source.file.revision,
            base_fingerprint: source.base.fingerprint().to_owned(),
            local_fingerprint: source.local_fingerprint,
        })
    }
}

struct EightZeroCopySource {
    file: WorkcopyFile,
    base: VersionedDashboardSnapshot,
    local: VersionedDashboardSnapshot,
    local_fingerprint: String,
    blueprints: Vec<AddWidgetEntry>,
    has_replacement: bool,
    top_hosts_evidence: Option<String>,
    fixed_graph: Option<crate::workcopy::fixed_graph::FixedGraphEntry>,
}

impl EightZeroCopySource {
    async fn bindings_are_current(
        &self,
        service: &WorkcopyService,
        reader: &ReadOnlyGateway,
    ) -> Result<bool, WorkcopyError> {
        if !self.has_replacement {
            return Ok(self.base.fingerprint() == self.local.fingerprint());
        }
        let preview = service
            .revalidate_replace_host(
                reader,
                &self.file.workcopy_id,
                SessionContext::Connected {
                    access_mode: AccessMode::ReadWrite,
                    capabilities: reader.capabilities(),
                },
            )
            .await?;
        Ok(preview.checked_at_ms.is_some()
            && preview.revision == self.file.revision
            && preview.base_fingerprint == self.base.fingerprint()
            && preview.local_fingerprint == self.local.fingerprint()
            && !preview.changes.is_empty()
            && crate::publication::copy_blockers(&preview).is_empty())
    }
}

/// The name check before send. A hint, never a proof that the name is free.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NameCheck {
    /// No visible dashboard has the name; an invisible one may.
    NotVisible,
    /// A visible dashboard has the name: the plan is blocked.
    TakenVisible,
    /// The name is invalid, so it was not looked up.
    NotChecked,
}

impl NameCheck {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotVisible => "not_visible",
            Self::TakenVisible => "taken_visible",
            Self::NotChecked => "not_checked",
        }
    }
}

/// Why no create plan was built or a plan was dropped.
#[derive(Debug, Error)]
pub enum CreatePlanError {
    #[error("compatibility checks block publication")]
    Incompatible(CompatibilityReport),
    #[error("adapter validation rejected the create: {0}")]
    Adapter(CreateRejection),
    #[error("confirmation does not match the prepared plan")]
    ConfirmationMismatch,
    #[error("the plan inputs are no longer current: {}", .0.as_str())]
    Invalidated(PlanInvalidReason),
    #[error("{0}")]
    Workcopy(WorkcopyError),
    #[error("reading the server failed: {}", .0.code.as_str())]
    Read(Failure),
    /// The publication journal blocks the target or cannot be read
    /// (`target_blocked`, `journal_damaged`, storage codes).
    #[error("{0}")]
    Journal(JournalError),
}

/// What the plan was verified against; checked again right before send.
#[derive(Clone, Debug, Eq, PartialEq)]
struct CreateBinding {
    local_id: String,
    connection_id: String,
    revision: u64,
    base_fingerprint: String,
    local_fingerprint: String,
    source_dashboardid: String,
    clone: Option<ClonePlanBinding>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ClonePlanBinding {
    intent: crate::CloneDashboardIntent,
    kept_digest: Option<String>,
}

impl CreateBinding {
    const fn operation(&self) -> &'static str {
        if self.source_dashboardid.is_empty() {
            "create_dashboard"
        } else if self.clone.is_some() {
            crate::clone_dashboard::CLONE_OPERATION
        } else {
            SAVE_AS_COPY_OPERATION
        }
    }
}

/// Input for a private dashboard created from a portable dashboard draft.
pub struct PortableCreateRequest {
    pub local_id: String,
    pub connection_id: String,
    pub revision: u64,
    pub target_name: String,
    pub create_another: bool,
    pub session: SessionGeneration,
}

/// Build a one-shot create plan only after fresh binding, permission,
/// compatibility, authority, name and journal checks.
pub async fn plan_portable_dashboard(
    service: &WorkcopyService,
    journal: &PublishJournal,
    session: &LocalSession,
    connections: &crate::connections::ConnectionService,
    request: &PortableCreateRequest,
) -> Result<VerifiedCreatePlan, CreatePlanError> {
    plan_portable_dashboard_with_access(service, journal, session, connections, request, None).await
}

pub async fn plan_portable_dashboard_with_access(
    service: &WorkcopyService,
    journal: &PublishJournal,
    session: &LocalSession,
    connections: &crate::connections::ConnectionService,
    request: &PortableCreateRequest,
    access: Option<&zdashstitch_zabbix::DashboardAccessSelection>,
) -> Result<VerifiedCreatePlan, CreatePlanError> {
    if !session.is_current(request.session) {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::SessionEnded,
        ));
    }
    let client = connections
        .portable_writer()
        .filter(|_| {
            connections
                .active()
                .is_some_and(|(id, _, _)| id == request.connection_id)
        })
        .ok_or(CreatePlanError::Invalidated(
            PlanInvalidReason::ConnectionChanged,
        ))?;
    plan_portable_create(service, journal, session, client, request, access).await
}

/// Scoped planner used by an explicitly authorized live write gateway. The
/// normal local HTTP route still requires the active connection's writer.
pub async fn plan_portable_dashboard_with_gateway(
    service: &WorkcopyService,
    journal: &PublishJournal,
    session: &LocalSession,
    client: &ReadWriteGateway,
    request: &PortableCreateRequest,
) -> Result<VerifiedCreatePlan, CreatePlanError> {
    plan_portable_create(service, journal, session, client, request, None).await
}

async fn plan_portable_create(
    service: &WorkcopyService,
    journal: &PublishJournal,
    session: &LocalSession,
    client: &ReadWriteGateway,
    request: &PortableCreateRequest,
    access: Option<&zdashstitch_zabbix::DashboardAccessSelection>,
) -> Result<VerifiedCreatePlan, CreatePlanError> {
    if !session.is_current(request.session) {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::SessionEnded,
        ));
    }
    let reader = client.reader();
    let exact_eight_zero = reader.capabilities().version.to_string() == "8.0.0";
    if access.is_some() && !exact_eight_zero {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::ConnectionChanged,
        ));
    }
    journal
        .check_target(&create_target_key(
            &request.connection_id,
            reader.identity().endpoint_fingerprint(),
            &request.target_name,
            &request.local_id,
        ))
        .map_err(CreatePlanError::Journal)?;
    if !is_valid_dashboard_name(&request.target_name) {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::TargetChanged,
        ));
    }
    let draft = crate::offline_dashboards::OfflineDashboardStore::new(service.store.root_path())
        .get(&request.local_id)
        .map_err(CreatePlanError::Workcopy)?
        .ok_or(CreatePlanError::Invalidated(
            PlanInvalidReason::DraftChanged,
        ))?;
    if draft.revision != request.revision {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::DraftChanged,
        ));
    }
    if exact_eight_zero {
        let zdashstitch_core::formats::ProjectRoot::Dashboard(root) = &draft.bundle.project.root
        else {
            return Err(CreatePlanError::Invalidated(
                PlanInvalidReason::DraftChanged,
            ));
        };
        journal
            .check_portable_create(
                &create_target_key(
                    &request.connection_id,
                    reader.identity().endpoint_fingerprint(),
                    &request.target_name,
                    &request.local_id,
                ),
                &root.id,
                request.create_another,
            )
            .map_err(CreatePlanError::Journal)?;
    }
    let version = reader
        .capabilities()
        .version
        .to_string()
        .parse::<zdashstitch_core::Version>()
        .map_err(|_| CreatePlanError::Invalidated(PlanInvalidReason::ConnectionChanged))?;
    if !draft
        .bundle
        .project
        .declared_compatibility
        .contains(&version)
    {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::ConnectionChanged,
        ));
    }
    let graph_and_repeated_items = exact_eight_zero
        && crate::portable_lld_review::portable_graph_and_repeated_item_count(&draft.bundle)
            .is_some();
    let copied_graphs = if exact_eight_zero {
        draft
            .copied_graph_composition()
            .map_err(CreatePlanError::Workcopy)?
    } else {
        None
    };
    let shared_mixed = exact_eight_zero
        .then(|| crate::portable_lld_review::shared_mixed_shape(&draft.bundle))
        .flatten()
        .filter(|shape| shape.slots.len() == 2);
    let linked_period = exact_eight_zero
        && crate::portable_lld_review::linked_period_fields(&draft.bundle).is_some();
    let ordinary_linked =
        exact_eight_zero && crate::portable_lld_review::ordinary_linked_create(&draft.bundle);
    let fixed_global_view =
        exact_eight_zero && crate::portable_lld_review::has_fixed_global_view_graph(&draft.bundle);
    if exact_eight_zero && shared_mixed.is_none() && !ordinary_linked && !fixed_global_view {
        crate::portable_lld_review::check_portable_item_create(&draft.bundle)
            .map_err(CreatePlanError::Workcopy)?;
    }
    let proof = service
        .verify_portable_lld_for_plan(reader, &request.local_id, request.revision)
        .await
        .map_err(CreatePlanError::Workcopy)?;
    if (graph_and_repeated_items
        || copied_graphs.is_some()
        || shared_mixed.is_some()
        || linked_period
        || ordinary_linked
        || fixed_global_view)
        && crate::portable_lld_review::bundle_fingerprint(&draft.bundle)
            .map_err(CreatePlanError::Workcopy)?
            != proof.draft_fingerprint()
    {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::DraftChanged,
        ));
    }
    let scoped_graph = reader.capabilities().version.major == 8;
    let (materialized, fixed_bindings) = if fixed_global_view {
        service
            .materialize_portable_fixed_global_view(&proof)
            .map(|(document, bindings)| (document, Some(bindings)))
    } else if shared_mixed.is_some() {
        service
            .materialize_portable_shared_mixed_8_0(&proof)
            .map(|document| (document, None))
    } else if ordinary_linked {
        service
            .materialize_portable_ordinary_linked_8_0(&proof)
            .map(|document| (document, None))
    } else if scoped_graph {
        service
            .materialize_portable_create_8_0(&proof)
            .map(|document| (document, None))
    } else {
        service
            .materialize_portable_lld_dashboard(&proof)
            .map(|document| (document, None))
    }
    .map_err(CreatePlanError::Workcopy)?;
    let planned_deployment = exact_eight_zero
        .then(|| {
            crate::portable_deployment::PlannedDeployment::from_portable_create(
                &draft.bundle,
                request.create_another,
                materialized.as_document(),
                &request.target_name,
            )
        })
        .transpose()
        .map_err(CreatePlanError::Workcopy)?;
    if !scoped_graph && !matches!(reader.dashboard_create_permission().await, Ok(true)) {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::ConnectionChanged,
        ));
    }
    let named = reader
        .dashboards_named(&request.connection_id, &request.target_name)
        .await
        .map_err(|e| CreatePlanError::Read(e.failure()))?;
    if named.truncated || !named.dashboards.is_empty() {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::TargetChanged,
        ));
    }
    let context = client.publication_context();
    let repeated_item = exact_eight_zero
        && crate::portable_lld_review::portable_repeated_item_count(&draft.bundle).is_some();
    let create = if let Some(bindings) = fixed_bindings {
        client
            .verify_eight_zero_portable_fixed_global_view(
                materialized.as_document(),
                bindings,
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
            )
            .await
    } else if let Some(shape) = shared_mixed {
        client
            .verify_eight_zero_shared_mixed_create(
                materialized.as_document(),
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
                &shape.groups,
            )
            .await
    } else if graph_and_repeated_items {
        client
            .verify_eight_zero_portable_graph_and_repeated_items_create(
                materialized.as_document(),
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
            )
            .await
    } else if repeated_item {
        client
            .verify_eight_zero_portable_repeated_item_create(
                materialized.as_document(),
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
            )
            .await
    } else if matches!(
        copied_graphs,
        Some(CopiedGraphComposition::GraphItemAndClocks)
    ) {
        client
            .verify_eight_zero_copied_graph_item_and_clocks_create(
                materialized.as_document(),
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
            )
            .await
    } else if matches!(
        copied_graphs,
        Some(CopiedGraphComposition::PairAndItemsThreePages)
    ) {
        client
            .verify_eight_zero_copied_graph_pair_and_items_three_pages_create(
                materialized.as_document(),
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
            )
            .await
    } else if matches!(
        copied_graphs,
        Some(CopiedGraphComposition::PairAndItemsTwoPages)
    ) {
        client
            .verify_eight_zero_copied_graph_pair_and_items_two_pages_create(
                materialized.as_document(),
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
            )
            .await
    } else if matches!(copied_graphs, Some(CopiedGraphComposition::PairAndItems)) {
        client
            .verify_eight_zero_copied_graph_pair_and_items_create(
                materialized.as_document(),
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
            )
            .await
    } else if matches!(copied_graphs, Some(CopiedGraphComposition::PairAndItem)) {
        client
            .verify_eight_zero_copied_graph_pair_and_item_create(
                materialized.as_document(),
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
            )
            .await
    } else if matches!(copied_graphs, Some(CopiedGraphComposition::Pair)) {
        client
            .verify_eight_zero_copied_graph_pair_create(
                materialized.as_document(),
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
            )
            .await
    } else if ordinary_linked {
        client
            .verify_eight_zero_ordinary_linked_create(
                materialized.as_document(),
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
            )
            .await
    } else if linked_period {
        let review = proof.dynamic_group().ok_or_else(|| {
            CreatePlanError::Workcopy(WorkcopyError::new("portable_pattern_review_changed"))
        })?;
        client
            .verify_eight_zero_linked_period_create(
                materialized.as_document(),
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
                review,
                proof.linked_period_lld_rows(),
            )
            .await
    } else if let Some(review) = proof.dynamic_group() {
        client
            .verify_eight_zero_dynamic_group_create(
                materialized.as_document(),
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
                review,
            )
            .await
    } else if scoped_graph {
        client
            .verify_eight_zero_portable_graph_new_dashboard(
                materialized.as_document(),
                &request.connection_id,
                proof.draft_fingerprint(),
                &request.target_name,
            )
            .await
    } else {
        zdashstitch_zabbix::verify_portable_dashboard_create(
            materialized.as_document(),
            &request.connection_id,
            proof.draft_fingerprint(),
            &context,
            &request.target_name,
        )
    }
    .map_err(CreatePlanError::Adapter)?;
    let create = if let Some(selection) = access {
        client
            .verify_eight_zero_create_access(create, selection)
            .await
            .map_err(CreatePlanError::Adapter)?
    } else {
        create
    };
    if !session.is_current(request.session)
        || !service.portable_draft_matches(
            &request.local_id,
            request.revision,
            proof.draft_fingerprint(),
        )
    {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::DraftChanged,
        ));
    }
    if !service.portable_lld_binding_state_matches(&proof) {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::BindingsChanged,
        ));
    }
    let report = CompatibilityReport {
        checks: create
            .required_contracts()
            .iter()
            .map(|contract| CapabilityCheck {
                name: contract.as_str(),
                state: context
                    .capabilities()
                    .dashboard_create_contracts
                    .state(*contract),
                blocking: true,
            })
            .chain(create.scoped_contract().map(|name| CapabilityCheck {
                name,
                state: CapabilityState::Supported,
                blocking: true,
            }))
            .collect(),
        findings: Vec::new(),
    };
    if !report.allows_publication() {
        return Err(CreatePlanError::Incompatible(report));
    }
    let binding = CreateBinding {
        local_id: request.local_id.clone(),
        connection_id: request.connection_id.clone(),
        revision: request.revision,
        base_fingerprint: String::new(),
        local_fingerprint: proof.draft_fingerprint().to_owned(),
        source_dashboardid: String::new(),
        clone: None,
    };
    let mut plan = VerifiedCreatePlan::new(
        create,
        report,
        NameCheck::NotVisible,
        binding,
        request.session,
    );
    plan.portable_evidence = Some(proof);
    plan.planned_deployment = planned_deployment;
    Ok(plan)
}

/// Trusted planner output: one `dashboard.create` of Local under a new
/// name, bound to the publication authority, the exact server version,
/// the create contracts, the previewed draft (revision, Base, Local) and
/// the local session generation.
///
/// The constructor is private to this module, the type is not `Clone` and
/// not deserializable, and confirmation consumes it (one-shot).
///
/// ```compile_fail
/// fn forge() -> zdashstitch_application::VerifiedCreatePlan {
///     zdashstitch_application::VerifiedCreatePlan { plan_id: String::new() }
/// }
/// ```
///
/// ```compile_fail
/// fn from_http(body: &str) -> zdashstitch_application::VerifiedCreatePlan {
///     serde_json::from_str(body).unwrap_or_else(|_| panic!())
/// }
/// ```
///
/// ```compile_fail
/// fn replay(
///     plan: &zdashstitch_application::VerifiedCreatePlan,
/// ) -> zdashstitch_application::VerifiedCreatePlan {
///     plan.clone()
/// }
/// ```
///
/// Control: reading the preview of a plan compiles.
///
/// ```no_run
/// fn shown(plan: &zdashstitch_application::VerifiedCreatePlan) -> String {
///     plan.preview().plan_id
/// }
/// ```
pub struct VerifiedCreatePlan {
    plan_id: String,
    created_at: SystemTime,
    create: VerifiedDashboardCreate,
    compatibility: CompatibilityReport,
    name_check: NameCheck,
    binding: CreateBinding,
    session: SessionGeneration,
    portable_evidence: Option<crate::portable_lld_review::VerifiedPortableLldEvidence>,
    planned_deployment: Option<crate::portable_deployment::PlannedDeployment>,
}

/// A plan the user confirmed; consumed by the send.
pub struct ConfirmedCreatePlan {
    plan_id: String,
    created_at: SystemTime,
    confirmed_at: SystemTime,
    create: VerifiedDashboardCreate,
    compatibility: CompatibilityReport,
    binding: CreateBinding,
    session: SessionGeneration,
    portable_evidence: Option<crate::portable_lld_review::VerifiedPortableLldEvidence>,
    planned_deployment: Option<crate::portable_deployment::PlannedDeployment>,
}

/// What the confirmation dialog shows (P1-08F); no payload.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreatePlanPreview {
    pub plan_id: String,
    /// The bound create intent.
    pub operation: &'static str,
    /// Always `dashboard.create`.
    pub api_method: &'static str,
    /// Always 1: one plan, one write request.
    pub write_requests: u8,
    pub created_at_ms: u64,
    pub local_id: String,
    pub revision: u64,
    /// Source dashboard (server ID); never written.
    pub source_dashboardid: String,
    /// New dashboard name (user data).
    pub target_name: String,
    /// Always `true` until access writes are proven (P5-08, O-031).
    pub private: bool,
    pub rotation: Option<zdashstitch_core::formats::DashboardRotation>,
    pub access: Option<zdashstitch_zabbix::DashboardAccessState>,
    pub access_visible_only: bool,
    /// Pages of the new dashboard: 1 for a page draft.
    pub page_count: usize,
    pub widget_count: usize,
    pub reference_definitions: usize,
    pub reference_consumers: usize,
    /// Widgets the registry does not know, copied as read.
    pub unknown_widgets: usize,
    /// Laboratory contracts the create relies on.
    pub contracts: Vec<&'static str>,
    pub base_fingerprint: String,
    pub local_fingerprint: String,
    /// Fingerprint the read-back and the reconciliation compare.
    pub content_fingerprint: String,
    pub name_check: NameCheck,
    pub compatibility: CompatibilityReport,
}

/// Result of a create send for the publication journal and the screens.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreatePublishReport {
    pub plan_id: String,
    /// `None`: refused by the application before the adapter (see
    /// `invalidated` and `journal_error`); nothing was sent.
    pub outcome: Option<DashboardCreateOutcome>,
    pub invalidated: Option<PlanInvalidReason>,
    /// Recording the confirmed dashboard in the workcopy (O-022) failed;
    /// the outcome itself stands.
    pub record_error: Option<WorkcopyError>,
    /// Independent observation of the original after a Clone was sent.
    pub clone_source: Option<Result<crate::SourceCheck, WorkcopyError>>,
    /// The last state committed to the publication journal; `None` when no
    /// entry was opened.
    pub journal_state: Option<JournalState>,
    /// The journal refused the operation (`target_blocked`,
    /// `journal_damaged`, `journal_write_failed`, …; nothing was sent) or
    /// could not record the outcome (the entry then stays `submitting` and
    /// needs reconciliation).
    pub journal_error: Option<JournalError>,
}

impl CreatePublishReport {
    /// Whether `dashboard.create` was dispatched (0 or 1 times).
    #[must_use]
    pub fn sent(&self) -> bool {
        self.outcome
            .as_ref()
            .is_some_and(DashboardCreateOutcome::sent)
    }
}

/// A confirmed plan dropped by the checks right before send; nothing was
/// sent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreateRefusal {
    pub plan_id: String,
    pub reason: PlanInvalidReason,
}

impl From<CreateRefusal> for CreatePublishReport {
    fn from(refusal: CreateRefusal) -> Self {
        Self {
            plan_id: refusal.plan_id,
            outcome: None,
            invalidated: Some(refusal.reason),
            record_error: None,
            clone_source: None,
            journal_state: None,
            journal_error: None,
        }
    }
}

static PLAN_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |elapsed| {
        u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
    })
}

fn prefix(fingerprint: &str) -> &str {
    fingerprint.get(..12).unwrap_or(fingerprint)
}

impl VerifiedCreatePlan {
    pub fn copies_visible_access_only(&self) -> bool {
        self.create.copies_visible_access_only()
    }

    pub fn requires_public_acknowledgement(&self) -> bool {
        self.create.access().is_some_and(|access| !access.private)
    }

    fn new(
        create: VerifiedDashboardCreate,
        compatibility: CompatibilityReport,
        name_check: NameCheck,
        binding: CreateBinding,
        session: SessionGeneration,
    ) -> Self {
        let sequence = PLAN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let created_at = SystemTime::now();
        // The journal file name: unique across restarts (64 random bits,
        // as for update plans); a collision is refused by the journal.
        let plan_id = format!(
            "zds-create-{}-{}-{sequence:08x}-{:016x}",
            prefix(create.local_fingerprint()),
            prefix(create.content_fingerprint()),
            plan_nonce(created_at),
        );
        Self {
            plan_id,
            created_at,
            create,
            compatibility,
            name_check,
            binding,
            session,
            portable_evidence: None,
            planned_deployment: None,
        }
    }

    #[must_use]
    pub fn preview(&self) -> CreatePlanPreview {
        let requirements = self.create.requirements();
        CreatePlanPreview {
            plan_id: self.plan_id.clone(),
            operation: self.binding.operation(),
            api_method: "dashboard.create",
            write_requests: 1,
            created_at_ms: millis(self.created_at),
            local_id: self.binding.local_id.clone(),
            revision: self.binding.revision,
            source_dashboardid: self.binding.source_dashboardid.clone(),
            target_name: self.create.name().to_owned(),
            private: self.create.access().is_none_or(|access| access.private),
            rotation: self.create.portable_rotation(),
            access: self.create.access().cloned(),
            access_visible_only: self.create.copies_visible_access_only(),
            page_count: requirements.page_count,
            widget_count: requirements.widget_count,
            reference_definitions: requirements.reference_definitions,
            reference_consumers: requirements.reference_consumers,
            unknown_widgets: requirements.unknown_widgets.len(),
            contracts: self
                .create
                .required_contracts()
                .iter()
                .map(|contract| contract.as_str())
                .chain(self.create.scoped_contract())
                .collect(),
            base_fingerprint: self.binding.base_fingerprint.clone(),
            local_fingerprint: self.binding.local_fingerprint.clone(),
            content_fingerprint: self.create.content_fingerprint().to_owned(),
            name_check: self.name_check,
            compatibility: self.compatibility.clone(),
        }
    }

    /// Session generation the plan was admitted under.
    #[must_use]
    pub const fn session(&self) -> SessionGeneration {
        self.session
    }

    /// Consumes the plan when the user confirmed exactly the displayed
    /// `plan_id`; a mismatch drops the plan.
    pub fn confirm(self, displayed_plan_id: &str) -> Result<ConfirmedCreatePlan, CreatePlanError> {
        if displayed_plan_id != self.plan_id {
            return Err(CreatePlanError::ConfirmationMismatch);
        }
        Ok(ConfirmedCreatePlan {
            plan_id: self.plan_id,
            created_at: self.created_at,
            confirmed_at: SystemTime::now(),
            create: self.create,
            compatibility: self.compatibility,
            binding: self.binding,
            session: self.session,
            portable_evidence: self.portable_evidence,
            planned_deployment: self.planned_deployment,
        })
    }
}

impl ConfirmedCreatePlan {
    #[must_use]
    pub fn plan_id(&self) -> &str {
        &self.plan_id
    }

    /// Session generation to open the write stage under.
    #[must_use]
    pub const fn session(&self) -> SessionGeneration {
        self.session
    }

    fn refusal(self, reason: PlanInvalidReason) -> CreateRefusal {
        CreateRefusal {
            plan_id: self.plan_id,
            reason,
        }
    }

    fn refuse(self, reason: PlanInvalidReason) -> CreatePublishReport {
        self.refusal(reason).into()
    }
}

/// Facts gathered by [`plan_save_as_copy`]; verified by a pure function.
pub(crate) struct CreatePlanInputs<'a> {
    pub request: &'a SaveAsCopyRequest,
    pub kind: DraftKind,
    /// `dashboard_pageid` selected by a page draft.
    pub page: Option<&'a str>,
    /// Current workcopy revision.
    pub revision: u64,
    /// Current Base fingerprint.
    pub base_fingerprint: &'a str,
    /// Workcopy connection.
    pub connection_id: &'a str,
    /// Materialized Local.
    pub local: &'a VersionedDashboardSnapshot,
    pub name_check: NameCheck,
    pub context: &'a PublicationContext,
}

/// The journal target of a create of `name` from workcopy `local_id`.
pub(crate) fn create_target_key(
    connection_id: &str,
    endpoint_fingerprint: &str,
    name: &str,
    local_id: &str,
) -> TargetKey {
    TargetKey {
        connection_id: connection_id.to_owned(),
        endpoint_fingerprint: Some(endpoint_fingerprint.to_owned()),
        target: TargetRef::NewDashboard {
            name: name.to_owned(),
            source_local_id: Some(local_id.to_owned()),
        },
    }
}

/// Builds the Save as copy plan of a workcopy (steps in the module docs).
/// Reads only; never writes. No plan while the journal blocks the target
/// (`CreatePlanError::Journal`).
pub async fn plan_save_as_copy(
    service: &WorkcopyService,
    journal: &PublishJournal,
    session: &LocalSession,
    gateway: &ReadWriteGateway,
    request: &SaveAsCopyRequest,
) -> Result<VerifiedCreatePlan, CreatePlanError> {
    if !session.is_current(request.session) {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::SessionEnded,
        ));
    }
    journal
        .check_target(&create_target_key(
            &request.connection_id,
            gateway.reader().identity().endpoint_fingerprint(),
            &request.target_name,
            &request.local_id,
        ))
        .map_err(CreatePlanError::Journal)?;
    let file = service
        .load(&request.local_id)
        .map_err(CreatePlanError::Workcopy)?;
    let local = service
        .local_snapshot(&request.local_id)
        .map_err(CreatePlanError::Workcopy)?;
    let name_check = if is_valid_dashboard_name(&request.target_name) {
        let named = gateway
            .reader()
            .dashboards_named(local.connection_id(), &request.target_name)
            .await
            .map_err(|error| CreatePlanError::Read(error.failure()))?;
        if named.dashboards.is_empty() && !named.truncated {
            NameCheck::NotVisible
        } else {
            NameCheck::TakenVisible
        }
    } else {
        NameCheck::NotChecked
    };
    verify_save_as_copy_plan(&CreatePlanInputs {
        request,
        kind: file.kind,
        page: file
            .source
            .page
            .as_ref()
            .map(|page| page.dashboard_pageid.as_str()),
        revision: file.revision,
        base_fingerprint: &file.base.fingerprint,
        connection_id: &file.source.connection_id,
        local: &local,
        name_check,
        context: &gateway.publication_context(),
    })
}

/// Exact 8.0.0 full server workcopy in the same live connection. Verify
/// the source and saved access again before journaling the create.
pub async fn plan_eight_zero_save_as_copy(
    service: &WorkcopyService,
    journal: &PublishJournal,
    session: &LocalSession,
    gateway: &ReadWriteGateway,
    request: &SaveAsCopyRequest,
    restore_access: bool,
) -> Result<VerifiedCreatePlan, CreatePlanError> {
    let invalid = CreatePlanError::Invalidated;
    if !session.is_current(request.session) {
        return Err(invalid(PlanInvalidReason::SessionEnded));
    }
    let source = service
        .eight_zero_copy_source(&request.local_id)
        .map_err(CreatePlanError::Workcopy)?;
    if source.file.source.connection_id != request.connection_id {
        return Err(invalid(PlanInvalidReason::ConnectionChanged));
    }
    if request.revision != source.file.revision
        || request.base_fingerprint != source.base.fingerprint()
        || request.local_fingerprint != source.local_fingerprint
    {
        return Err(invalid(PlanInvalidReason::DraftChanged));
    }
    let reader = gateway.reader();
    if !source.file.source.matches_publication_identity(reader) {
        return Err(invalid(PlanInvalidReason::ConnectionChanged));
    }
    if !crate::source_check::check_snapshot_source(reader, &request.local_id, &source.base)
        .await
        .map_err(CreatePlanError::Workcopy)?
        .is_current()
    {
        return Err(invalid(PlanInvalidReason::SourceChanged));
    }
    if !source
        .bindings_are_current(service, reader)
        .await
        .map_err(CreatePlanError::Workcopy)?
    {
        return Err(invalid(PlanInvalidReason::BindingsChanged));
    }
    journal
        .check_target(&create_target_key(
            &request.connection_id,
            reader.identity().endpoint_fingerprint(),
            &request.target_name,
            &request.local_id,
        ))
        .map_err(CreatePlanError::Journal)?;
    let name_check = if is_valid_dashboard_name(&request.target_name) {
        let named = reader
            .dashboards_named(&request.connection_id, &request.target_name)
            .await
            .map_err(|error| CreatePlanError::Read(error.failure()))?;
        if named.dashboards.is_empty() && !named.truncated {
            NameCheck::NotVisible
        } else {
            NameCheck::TakenVisible
        }
    } else {
        NameCheck::NotChecked
    };
    let context = gateway.publication_context();
    let compatibility = create_report(
        if source.fixed_graph.is_some() {
            &source.base
        } else {
            &source.local
        },
        DraftKind::Dashboard,
        Some(if source.fixed_graph.is_some() {
            CreateReportScope::EightZeroFixedGraphCopy
        } else if source.blueprints.is_empty() {
            CreateReportScope::EightZeroClone
        } else {
            CreateReportScope::EightZeroCopyAdditions
        }),
        &request.target_name,
        name_check,
        context.capabilities(),
        context.is_live_authenticated(),
    )?;
    if !compatibility.allows_publication() {
        return Err(CreatePlanError::Incompatible(compatibility));
    }
    if source.fixed_graph.is_some() && restore_access {
        return Err(CreatePlanError::Workcopy(WorkcopyError::new(
            "fixed_graph_private_required",
        )));
    }
    let create = if let Some(first) = source.blueprints.first() {
        let additions = source
            .blueprints
            .iter()
            .map(|entry| {
                let (widget, bindings, None) = entry
                    .publication_input()
                    .filter(|_| entry.page_id == first.page_id)
                    .ok_or_else(unsupported_copy_blueprint)?
                else {
                    return Err(unsupported_copy_blueprint());
                };
                Ok((widget, bindings))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(entry) = &source.fixed_graph {
            if source.has_replacement {
                gateway
                    .verify_eight_zero_fixed_graph_replacement_copy(
                        &source.base,
                        &source.local,
                        &entry.selection,
                        (&first.page_id, additions),
                        &request.target_name,
                        source.top_hosts_evidence.as_deref(),
                    )
                    .await
            } else {
                gateway
                    .verify_eight_zero_save_as_fixed_graph_copy_with_widgets(
                        &source.base,
                        &entry.selection,
                        &first.page_id,
                        additions,
                        &request.target_name,
                    )
                    .await
            }
        } else {
            gateway
                .verify_eight_zero_save_as_copy_with_widgets(
                    &source.base,
                    &first.page_id,
                    additions,
                    &request.target_name,
                    restore_access,
                )
                .await
        }
    } else if let Some(entry) = &source.fixed_graph {
        if source.has_replacement {
            return Err(CreatePlanError::Workcopy(WorkcopyError::new(
                "fixed_graph_unavailable",
            )));
        }
        gateway
            .verify_eight_zero_save_as_fixed_graph_copy(
                &source.base,
                &entry.selection,
                &request.target_name,
            )
            .await
    } else {
        gateway
            .verify_eight_zero_save_as_copy(
                &source.base,
                &source.local,
                &request.target_name,
                restore_access,
            )
            .await
    }
    .map_err(CreatePlanError::Adapter)?;
    let binding = CreateBinding {
        local_id: request.local_id.clone(),
        connection_id: request.connection_id.clone(),
        revision: source.file.revision,
        base_fingerprint: source.file.base.fingerprint,
        local_fingerprint: source.local_fingerprint,
        source_dashboardid: source.base.dashboard_id().to_owned(),
        clone: None,
    };
    Ok(VerifiedCreatePlan::new(
        create,
        compatibility,
        name_check,
        binding,
        request.session,
    ))
}

fn unsupported_copy_blueprint() -> CreatePlanError {
    CreatePlanError::Workcopy(WorkcopyError::new("reusable_blueprint_shape_unsupported"))
}

fn check_draft(inputs: &CreatePlanInputs<'_>) -> Result<(), CreatePlanError> {
    let request = inputs.request;
    let invalid = |reason| Err(CreatePlanError::Invalidated(reason));
    if inputs.connection_id != request.connection_id
        || inputs.local.connection_id() != request.connection_id
    {
        return invalid(PlanInvalidReason::ConnectionChanged);
    }
    if inputs.revision != request.revision
        || inputs.base_fingerprint != request.base_fingerprint
        || inputs.local.fingerprint() != request.local_fingerprint
    {
        return invalid(PlanInvalidReason::DraftChanged);
    }
    Ok(())
}

fn blocker(code: FindingCode, group: FindingGroup) -> CompatibilityFinding {
    CompatibilityFinding::new(code, FindingSeverity::BlocksPublication, group)
}

fn supported(condition: bool) -> CapabilityState {
    if condition {
        CapabilityState::Supported
    } else {
        CapabilityState::Unsupported
    }
}

/// The pages of Local the draft copies; `None` for an inconsistent kind.
fn create_scope<'a>(inputs: &CreatePlanInputs<'a>) -> Option<CreateScope<'a>> {
    match (inputs.kind, inputs.page) {
        (DraftKind::Dashboard, None) => Some(CreateScope::Dashboard),
        (DraftKind::Page, Some(dashboard_pageid)) => Some(CreateScope::Page { dashboard_pageid }),
        _ => None,
    }
}

enum CreateReportScope<'a> {
    CopiedPages(CreateScope<'a>),
    EightZeroClone,
    EightZeroCopyAdditions,
    EightZeroFixedGraphCopy,
}

/// Capability checks and findings of a create (no prose; the UI renders
/// codes).
fn create_report(
    local: &VersionedDashboardSnapshot,
    kind: DraftKind,
    scope: Option<CreateReportScope<'_>>,
    target_name: &str,
    name_check: NameCheck,
    capabilities: &ZabbixCapabilities,
    live_authenticated: bool,
) -> Result<CompatibilityReport, CreatePlanError> {
    let mut report = CompatibilityReport {
        checks: vec![
            CapabilityCheck {
                name: "exact_server_version",
                state: supported(capabilities.version == *local.server_version()),
                blocking: true,
            },
            CapabilityCheck {
                name: "authenticated_connection_and_principal_binding",
                state: supported(live_authenticated),
                blocking: true,
            },
        ],
        findings: Vec::new(),
    };
    if scope.is_none() {
        report.findings.push(
            blocker(FindingCode::DraftKindUnsupported, FindingGroup::Plan)
                .with_param("kind", kind.as_str()),
        );
    }
    match name_check {
        NameCheck::NotChecked => report.findings.push(blocker(
            FindingCode::DashboardNameInvalid,
            FindingGroup::Plan,
        )),
        NameCheck::TakenVisible => report
            .findings
            .push(blocker(FindingCode::DashboardNameTaken, FindingGroup::Plan)),
        NameCheck::NotVisible => {}
    }
    if let (Some(scope), true) = (scope, name_check != NameCheck::NotChecked) {
        let requirements = match scope {
            CreateReportScope::EightZeroClone => {
                zdashstitch_zabbix::eight_zero_clone_create_requirements(local, target_name)
            }
            CreateReportScope::EightZeroCopyAdditions => {
                zdashstitch_zabbix::eight_zero_copy_additions_requirements(local, target_name)
            }
            CreateReportScope::EightZeroFixedGraphCopy => {
                zdashstitch_zabbix::eight_zero_fixed_graph_copy_requirements(local, target_name)
            }
            CreateReportScope::CopiedPages(scope) => {
                create_requirements_for(local, scope, target_name)
            }
        }
        .map_err(CreatePlanError::Adapter)?;
        for link in &requirements.links_outside_page {
            report.findings.push(
                blocker(FindingCode::ScopeLinkCrossing, FindingGroup::Widgets)
                    .with_subject(FindingSubject {
                        page_index: link.page_index,
                        widget_index: link.widget_index,
                        widgetid: None,
                        field: Some(link.field.clone()),
                    })
                    .with_param("side", "provider_outside"),
            );
        }
        let contracts = &capabilities.dashboard_create_contracts;
        report.checks.extend(
            requirements
                .contracts
                .iter()
                .map(|contract| CapabilityCheck {
                    name: contract.as_str(),
                    state: contracts.state(*contract),
                    blocking: true,
                }),
        );
        if !contracts.is_verified(zdashstitch_zabbix::CreateContract::CopyUnknownWidgets) {
            for widget in &requirements.unknown_widgets {
                report.findings.push(
                    blocker(FindingCode::WriteContractUnverified, FindingGroup::Widgets)
                        .with_subject(FindingSubject {
                            page_index: widget.page_index,
                            widget_index: widget.widget_index,
                            widgetid: None,
                            field: None,
                        })
                        .with_param(
                            "contract",
                            zdashstitch_zabbix::CreateContract::CopyUnknownWidgets.as_str(),
                        )
                        .with_param("widget_type", widget.widget_type.clone())
                        .with_param("reason", widget.reason.as_str()),
                );
            }
        }
    }
    let unverified = report
        .checks
        .iter()
        .filter(|check| check.blocking && check.state != CapabilityState::Supported)
        .map(|check| {
            blocker(FindingCode::CapabilityNotVerified, FindingGroup::Connection)
                .with_param("capability", check.name)
        })
        .collect::<Vec<_>>();
    report.findings.extend(unverified);
    Ok(report)
}

/// Steps 2–5 of the module docs on gathered facts. Pure.
pub(crate) fn verify_save_as_copy_plan(
    inputs: &CreatePlanInputs<'_>,
) -> Result<VerifiedCreatePlan, CreatePlanError> {
    check_draft(inputs)?;
    let scope = create_scope(inputs);
    let report = create_report(
        inputs.local,
        inputs.kind,
        scope.map(CreateReportScope::CopiedPages),
        &inputs.request.target_name,
        inputs.name_check,
        inputs.context.capabilities(),
        inputs.context.is_live_authenticated(),
    )?;
    if !report.allows_publication() {
        return Err(CreatePlanError::Incompatible(report));
    }
    let scope = scope.ok_or(CreatePlanError::Invalidated(
        PlanInvalidReason::DraftChanged,
    ))?;
    let create = verify_dashboard_create_for(
        inputs.local,
        scope,
        inputs.context,
        &inputs.request.target_name,
    )
    .map_err(CreatePlanError::Adapter)?;
    if create.local_fingerprint() != inputs.request.local_fingerprint {
        return Err(CreatePlanError::Invalidated(
            PlanInvalidReason::DraftChanged,
        ));
    }
    let request = inputs.request;
    let binding = CreateBinding {
        local_id: request.local_id.clone(),
        connection_id: request.connection_id.clone(),
        revision: request.revision,
        base_fingerprint: request.base_fingerprint.clone(),
        local_fingerprint: request.local_fingerprint.clone(),
        source_dashboardid: inputs.local.dashboard_id().to_owned(),
        clone: None,
    };
    Ok(VerifiedCreatePlan::new(
        create,
        report,
        inputs.name_check,
        binding,
        request.session,
    ))
}

/// A confirmed plan that passed every check right before send. Holds the
/// expectation the publication journal records before the send.
pub(crate) struct PreparedCreateSend {
    plan: ConfirmedCreatePlan,
    expectation: CreateExpectation,
    clone_base: Option<VersionedDashboardSnapshot>,
}

impl PreparedCreateSend {
    #[must_use]
    pub(crate) fn plan_id(&self) -> &str {
        &self.plan.plan_id
    }

    /// What the created dashboard must look like; the durable key of a
    /// later read-only reconciliation.
    #[must_use]
    pub(crate) const fn expectation(&self) -> &CreateExpectation {
        &self.expectation
    }
}

/// The draft is still exactly the planned one.
fn draft_unchanged(service: &WorkcopyService, plan: &ConfirmedCreatePlan) -> bool {
    let binding = &plan.binding;
    if binding.source_dashboardid.is_empty() {
        return service.portable_draft_matches(
            &binding.local_id,
            binding.revision,
            &binding.local_fingerprint,
        );
    }
    if let Some(clone) = &binding.clone {
        let Ok(branch) = service.open_clone_workcopy(&binding.local_id) else {
            return false;
        };
        let intent = branch.draft().intent();
        return intent == &clone.intent
            && branch.draft().base().fingerprint() == binding.base_fingerprint
            && branch.local().fingerprint() == binding.local_fingerprint
            && service.validate_saved_clone_current(&branch).is_ok();
    }
    if plan.create.is_scoped_snapshot_copy() {
        return service
            .eight_zero_copy_source(&binding.local_id)
            .is_ok_and(|source| {
                source.file.revision == binding.revision
                    && source.file.base.fingerprint == binding.base_fingerprint
                    && source.file.source.connection_id == binding.connection_id
                    && source.local_fingerprint == binding.local_fingerprint
            });
    }
    let Ok(file) = service.load(&binding.local_id) else {
        return false;
    };
    let Ok(local) = service.local_snapshot(&binding.local_id) else {
        return false;
    };
    file.revision == binding.revision
        && file.base.fingerprint == binding.base_fingerprint
        && file.source.connection_id == binding.connection_id
        && local.fingerprint() == binding.local_fingerprint
}

/// Checks right before send: session generation of `stage`, unchanged
/// draft (revision, Base, Local, connection), the same publication
/// authority and version. The journal records
/// [`PreparedCreateSend::expectation`] and then [`send_prepared_create`]
/// runs while the caller holds `stage`.
pub(crate) fn prepare_save_as_copy_send(
    service: &WorkcopyService,
    client: &ReadWriteGateway,
    plan: ConfirmedCreatePlan,
    stage: &WriteStage,
) -> Result<PreparedCreateSend, CreateRefusal> {
    if plan.binding.clone.is_some() {
        return Err(plan.refusal(PlanInvalidReason::TargetChanged));
    }
    let base = if plan.create.is_scoped_snapshot_copy() {
        let Ok(source) = service.base_snapshot(&plan.binding.local_id) else {
            return Err(plan.refusal(PlanInvalidReason::DraftChanged));
        };
        Some(source)
    } else {
        None
    };
    prepare_create_send(service, client, plan, stage, base)
}

fn prepare_create_send(
    service: &WorkcopyService,
    client: &ReadWriteGateway,
    plan: ConfirmedCreatePlan,
    stage: &WriteStage,
    clone_base: Option<VersionedDashboardSnapshot>,
) -> Result<PreparedCreateSend, CreateRefusal> {
    if plan.binding.source_dashboardid.is_empty() != plan.portable_evidence.is_some() {
        return Err(plan.refusal(PlanInvalidReason::TargetChanged));
    }
    if (plan.binding.clone.is_some() || plan.create.is_scoped_snapshot_copy())
        != clone_base.is_some()
    {
        return Err(plan.refusal(PlanInvalidReason::TargetChanged));
    }
    if stage.generation() != plan.session {
        return Err(plan.refusal(PlanInvalidReason::SessionEnded));
    }
    if !draft_unchanged(service, &plan) {
        return Err(plan.refusal(PlanInvalidReason::DraftChanged));
    }
    if client.publication_context().binding_fingerprint() != plan.create.authority_fingerprint()
        || client.capabilities().version != *plan.create.server_version()
    {
        return Err(plan.refusal(PlanInvalidReason::ConnectionChanged));
    }
    if plan.confirmed_at < plan.created_at || !plan.compatibility.allows_publication() {
        return Err(plan.refusal(PlanInvalidReason::TargetChanged));
    }
    let expectation = client.create_expectation(&plan.create);
    Ok(PreparedCreateSend {
        plan,
        expectation,
        clone_base,
    })
}

/// Sends a prepared create through the closed adapter path: contracts and
/// name re-checked, `before_send` (the journal's durable `submitting`
/// record; `false` sends nothing), exactly one `dashboard.create`, read-back
/// or read-only reconciliation. A confirmed dashboard is added to the
/// workcopy's list of created dashboards (O-022); that record never changes
/// the outcome. Crate-private: every send goes through the journal
/// ([`publish_save_as_copy_plan`]).
pub(crate) async fn send_prepared_create<G>(
    service: &WorkcopyService,
    client: &ReadWriteGateway,
    prepared: PreparedCreateSend,
    stage: &WriteStage,
    before_send: G,
) -> CreatePublishReport
where
    G: FnOnce() -> bool + Send,
{
    let PreparedCreateSend {
        plan,
        expectation,
        clone_base,
    } = prepared;
    if stage.generation() != plan.session {
        return plan.refuse(PlanInvalidReason::SessionEnded);
    }
    if !draft_unchanged(service, &plan) {
        return plan.refuse(PlanInvalidReason::DraftChanged);
    }
    let mut draft_changed = false;
    let mut bindings_changed = false;
    let is_portable = plan.portable_evidence.is_some();
    let outcome = match (&clone_base, &plan.portable_evidence) {
        (Some(base), None) => {
            if plan.binding.clone.is_none() {
                let Ok(source) = service.eight_zero_copy_source(&plan.binding.local_id) else {
                    return plan.refuse(PlanInvalidReason::DraftChanged);
                };
                if !source
                    .bindings_are_current(service, client.reader())
                    .await
                    .is_ok_and(|current| current)
                {
                    return plan.refuse(PlanInvalidReason::BindingsChanged);
                }
            }
            client
                .create_verified_clone_dashboard(&plan.create, base, || {
                    draft_changed = !draft_unchanged(service, &plan);
                    !draft_changed && before_send()
                })
                .await
        }
        (None, Some(evidence)) => {
            client
                .create_verified_portable_dashboard(
                    &plan.create,
                    async || {
                        service
                            .revalidate_portable_lld_for_plan(client.reader(), evidence)
                            .await
                            .is_ok()
                            && stage.generation() == plan.session
                            && draft_unchanged(service, &plan)
                    },
                    || {
                        draft_changed = !draft_unchanged(service, &plan);
                        bindings_changed = !service.portable_lld_binding_state_matches(evidence);
                        !draft_changed && !bindings_changed && before_send()
                    },
                )
                .await
        }
        (None, None) => {
            client
                .create_verified_dashboard(&plan.create, before_send)
                .await
        }
        (Some(_), Some(_)) => return plan.refuse(PlanInvalidReason::TargetChanged),
    };
    if draft_changed {
        return plan.refuse(PlanInvalidReason::DraftChanged);
    }
    if bindings_changed {
        return plan.refuse(PlanInvalidReason::BindingsChanged);
    }
    let record_error = if clone_base.is_none() && !is_portable {
        outcome
            .confirmed_dashboard()
            .and_then(|(dashboardid, fingerprint)| {
                service
                    .record_created_dashboard(
                        &plan.binding.local_id,
                        &expectation,
                        dashboardid,
                        fingerprint,
                    )
                    .err()
            })
    } else {
        // Clone links are projected only after the outcome is durable.
        None
    };
    CreatePublishReport {
        plan_id: plan.plan_id,
        outcome: Some(outcome),
        invalidated: None,
        record_error,
        clone_source: None,
        journal_state: None,
        journal_error: None,
    }
}

/// Sends a confirmed Save as copy plan (the only create send path). The
/// caller holds `stage`, opened under the plan's session generation, until
/// this returns with an outcome (including an unknown one).
///
/// 1. checks right before send (session, draft, authority, version);
/// 2. the journal opens the operation (`confirmed` on disk with the
///    reconciliation key) only when no entry blocks the target;
/// 3. the adapter re-checks contracts and the name and, right before the
///    one write request, the journal commits `submitting` with fsync —
///    when that fails nothing is sent;
/// 4. the outcome is appended (mapping in `journaling.rs`). If that append
///    fails, the entry stays `submitting` and needs reconciliation.
pub async fn publish_save_as_copy_plan(
    service: &WorkcopyService,
    client: &ReadWriteGateway,
    journal: &PublishJournal,
    plan: ConfirmedCreatePlan,
    stage: &WriteStage,
) -> CreatePublishReport {
    if plan.portable_evidence.is_some() {
        return plan.refuse(PlanInvalidReason::TargetChanged);
    }
    let prepared = match prepare_save_as_copy_send(service, client, plan, stage) {
        Ok(prepared) => prepared,
        Err(refusal) => return refusal.into(),
    };
    let source = prepared.clone_base.clone();
    let local_id = prepared.plan.binding.local_id.clone();
    let expectation = prepared.expectation.clone();
    let mut report = publish_prepared_create(service, client, journal, prepared, stage).await;
    if let Some(source) = source {
        if report.sent() {
            report.clone_source = Some(
                crate::source_check::check_snapshot_source(client.reader(), &local_id, &source)
                    .await,
            );
        }
        if report.journal_error.is_none()
            && matches!(
                report.journal_state,
                Some(JournalState::Verified | JournalState::ReconciledVerified)
            )
            && let Some((dashboardid, fingerprint)) = report
                .outcome
                .as_ref()
                .and_then(DashboardCreateOutcome::confirmed_dashboard)
        {
            report.record_error = service
                .record_created_dashboard(&local_id, &expectation, dashboardid, fingerprint)
                .err();
        }
    }
    report
}

/// Journal and send one confirmed portable plan. The adapter revalidates
/// its stored LLD evidence asynchronously immediately before admission.
pub async fn publish_portable_dashboard_plan(
    service: &WorkcopyService,
    client: &ReadWriteGateway,
    journal: &PublishJournal,
    plan: ConfirmedCreatePlan,
    stage: &WriteStage,
) -> CreatePublishReport {
    if plan.portable_evidence.is_none() {
        return plan.refuse(PlanInvalidReason::TargetChanged);
    }
    let prepared = match prepare_create_send(service, client, plan, stage, None) {
        Ok(prepared) => prepared,
        Err(refusal) => return refusal.into(),
    };
    publish_prepared_create(service, client, journal, prepared, stage).await
}

async fn publish_prepared_create(
    service: &WorkcopyService,
    client: &ReadWriteGateway,
    journal: &PublishJournal,
    prepared: PreparedCreateSend,
    stage: &WriteStage,
) -> CreatePublishReport {
    let identity = client.reader().identity();
    let authority = journaling::JournalAuthority {
        endpoint_fingerprint: identity.endpoint_fingerprint(),
        server_identity: identity.fingerprint(),
    };
    let mut report =
        journaling::journaled_create(journal, prepared, &authority, async |prepared, handle| {
            send_prepared_create(service, client, prepared, stage, || handle.admit_send()).await
        })
        .await;
    if report.journal_error.is_none()
        && let Ok(entry) = journal.entry(&report.plan_id)
        && entry.planned_deployment.is_some()
        && matches!(
            entry.state,
            JournalState::Verified | JournalState::ReconciledVerified
        )
    {
        report.record_error = service
            .project_portable_create(client.reader(), &entry)
            .await
            .err();
    }
    report
}

/// Read-only reconciliation of a create with an unknown outcome or an
/// unverified read-back (P2-06D), also after a restart: by the reported
/// `dashboardid` when known, otherwise by exact name and content
/// fingerprint. Only `Confirmed` is a result; anything else stays
/// undetermined. Never sends a create.
pub async fn reconcile_save_as_copy(
    reader: &ReadOnlyGateway,
    expectation: &CreateExpectation,
    known_dashboardid: Option<&str>,
) -> CreateReconciliation {
    reader
        .reconcile_dashboard_create(expectation, known_dashboardid)
        .await
}

impl WorkcopyService {
    /// Adds a confirmed created dashboard to the workcopy (O-022). Idempotent
    /// per connection and `dashboardid`; a later confirmation of the same
    /// dashboard does not add a second row.
    pub fn record_created_dashboard(
        &self,
        local_id: &str,
        expectation: &CreateExpectation,
        dashboardid: &str,
        fingerprint: &str,
    ) -> Result<(), WorkcopyError> {
        if !zdashstitch_zabbix::is_zabbix_id(dashboardid)
            || !crate::workcopy::is_fingerprint(fingerprint)
        {
            return Err(WorkcopyError::new("created_dashboard_invalid"));
        }
        let mut file = self.load(local_id)?;
        if file.source.connection_id != expectation.connection_id {
            return Err(WorkcopyError::new("created_dashboard_invalid"));
        }
        if file.created_dashboards.iter().any(|record| {
            record.connection_id == expectation.connection_id && record.dashboardid == dashboardid
        }) {
            return Ok(());
        }
        let now = now_ms();
        file.created_dashboards.push(CreatedDashboardRecord {
            connection_id: expectation.connection_id.clone(),
            dashboardid: dashboardid.to_owned(),
            fingerprint: fingerprint.to_owned(),
            created_at_ms: now,
            name: expectation.name.clone(),
        });
        let revision = file.revision;
        file.revision = file.revision.saturating_add(1);
        file.updated_at_ms = now.max(file.updated_at_ms);
        self.store.replace_workcopy_if_revision(&file, revision)
    }
}

impl CreatePlanError {
    /// Stable code of an adapter rejection, for screens.
    #[must_use]
    pub fn adapter_code(&self) -> Option<CreateRejectionCode> {
        match self {
            Self::Adapter(rejection) => Some(rejection.code()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
