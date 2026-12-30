// SPDX-License-Identifier: MIT OR Apache-2.0

//! Application-use-case boundary.
//!
//! Planning, confirmation and the closed dashboard publication boundary.

mod clone_comparison;
mod clone_dashboard;
pub mod clone_mapping;
mod clone_preflight;
mod clone_setup;
pub use clone_comparison::CloneComparison;
pub mod catalog_library;
mod catalog_pin_lock;
mod compatibility;
pub mod connections;
mod copied_graph_rows;
mod create_dashboard;
pub mod dashboard_files;
mod direct_graph_rows;
mod generated_message_ids;
pub mod library_index;
pub mod offline_dashboards;
pub mod offline_page_sessions;
pub mod offline_pages;
mod offline_preview;
pub mod page_library;
mod portable_bindings;
mod portable_deployment;
mod portable_update;
#[cfg(test)]
mod universal_graph_audit_tests;
pub use portable_update::{
    PortableUpdateConfirmation, PortableUpdateIntent, PortableUpdateRequest,
    VerifiedPortableUpdatePlan, plan_portable_update,
};
pub mod portable_conversion;
pub use portable_bindings::{PortableHostChoice, PortableItemChoice, PortablePatternChoice};
mod portable_evidence;
pub use portable_evidence::{
    PortableBindingCandidate, PortableBindingHost, PortableBindingItem, PortableBindingPattern,
    PortableBindingSetup, PortableEvidenceSummary,
};
pub mod portable_import;
pub mod portable_lld_review;
pub use zdashstitch_zabbix::portable_create_requirements;
pub mod portable_pattern_review;
pub mod portable_redaction;
mod portable_save;
pub mod portable_scan;
mod project_storage_upgrade;
mod snapshot_guard;
pub mod snapshot_library;
pub use portable_save::PortableConversionOutcome;
pub mod publication;
pub mod publish_journal;
mod publisher;
pub mod replace_host;
mod replace_host_plan;
pub mod resolver;
pub mod reusable_library;
pub mod reusable_widgets;
mod session;
mod settings;
mod source_check;
pub mod workcopy;

use zdashstitch_core::ProductStage;
use zdashstitch_zabbix::{Result as ZabbixResult, SnapshotSummary, VersionedDashboardSnapshot};

pub use clone_dashboard::{
    CloneDashboardIntent, CloneReadBackVerdict, CloneSourceIdentity, CloneTargetAreaSelection,
    CloneWorkcopy, PrepareCloneIntentRequest, SavedCloneWorkcopy, validate_clone_references,
};
pub use clone_preflight::{CloneKeptSource, CloneLocalPreview};
pub use clone_setup::{
    CloneGrowthEdit, CloneGrowthEditRequest, CloneGrowthHost, CloneGrowthHosts, CloneGrowthPreview,
    CloneLldRow, ClonePatternReview, ClonePatternReviewRequest, CloneSeriesOption, CloneSetup,
    CloneSetupRequest, SavedCloneGrowth,
};
pub use compatibility::{
    CompatibilityKnowledge, CompatibilityNotice, CompatibilityNoticeLevel,
    DraftCompatibilityReport, DraftWidgetField, DraftWidgetUsage, PortableWidgetCreateError,
    analyze_draft_compatibility, analyze_project_compatibility,
    validate_portable_widget_for_create,
};
pub use create_dashboard::{
    ClonePublicationPreview, ClonePublicationRequest, ConfirmedCreatePlan, CreatePlanError,
    CreatePlanPreview, CreatePublishReport, CreateRecovery, CreateRefusal, NameCheck,
    PortableCreateRequest, SAVE_AS_COPY_OPERATION, SaveAsCopyRequest, SaveAsCopySource,
    VerifiedCreatePlan, plan_clone_dashboard, plan_clone_dashboard_with_access,
    plan_eight_zero_save_as_copy, plan_portable_dashboard, plan_portable_dashboard_with_access,
    plan_portable_dashboard_with_gateway, plan_save_as_copy, preflight_clone_publication,
    publish_clone_dashboard_plan, publish_portable_dashboard_plan, publish_save_as_copy_plan,
    reconcile_create, reconcile_save_as_copy,
};
pub use generated_message_ids::MessageId;
pub use publish_journal::{
    CloseManuallyRequest, DamagedJournal, JOURNAL_RETENTION_DAYS, JournalEntry, JournalError,
    JournalListing, JournalProgress, JournalSource, JournalTarget, JournalTransition,
    OperationKind, PublishJournal, QuarantineRequest, RecoveryReport, RetentionFailure,
    RetentionReport, StartupReport, TargetKey, TargetRef, UpdateEvidence,
    decide_update_reconciliation, reconcile_update,
};
pub use publisher::{
    CONTRACT_RESEND_WIDGET_TYPE, CapabilityCheck, CompatibilityFinding, CompatibilityReport,
    ConfirmedPlan, FindingCode, FindingGroup, FindingSeverity, FindingSubject, JournalState,
    PlanError, PlanInvalidReason, PlanPreview, PublishReport, VerifiedPlan, build_verified_plan,
    publish_confirmed_plan,
};
pub use replace_host_plan::{
    ReplaceHostPlanRequest, plan_replace_host, plan_workcopy_blueprint, plan_workcopy_style,
    publish_replace_host_plan,
};
pub use session::{
    EndSessionRequest, LocalSession, SessionEndError, SessionEnded, SessionGeneration, WriteStage,
};
pub use settings::{
    AppSettings, AutosavePreference, DiagnosticsLevel, DiagnosticsSettings, EditorSettings,
    ExistingFilePreference, ExportSettings, LocalePreference, ReducedMotionPreference,
    SettingsError, SettingsLoadError, SettingsStore, SettingsWarning, ThemePreference,
    WorkspaceSettings, ZoomPreference, check_storage_root,
};
pub use source_check::{ReplaceHostRecheck, SourceCheck, recheck_replace_host};

/// Non-sensitive status presented by the local HTTP shell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RuntimeStatus {
    /// Current implementation stage.
    pub stage: ProductStage,
    /// Whether any Zabbix dashboard write path exists.
    pub zabbix_writes_enabled: bool,
    /// First adapter family planned by the product contract.
    pub target_adapter_family: &'static str,
}

/// Build the current status from lower-level component boundaries.
#[must_use]
pub const fn runtime_status() -> RuntimeStatus {
    RuntimeStatus {
        stage: zdashstitch_template_import::stage(),
        zabbix_writes_enabled: zdashstitch_zabbix::DASHBOARD_WRITES_ENABLED,
        target_adapter_family: zdashstitch_zabbix::TARGET_ADAPTER_FAMILY,
    }
}

/// Build a non-sensitive aggregate report. Raw snapshots remain in the
/// versioned adapter and are never copied into the portable project model.
pub fn build_snapshot_report(
    snapshots: &[VersionedDashboardSnapshot],
) -> ZabbixResult<SnapshotSummary> {
    let analyses = snapshots
        .iter()
        .map(VersionedDashboardSnapshot::analyze)
        .collect::<ZabbixResult<Vec<_>>>()?;
    Ok(SnapshotSummary::from_analyses(&analyses))
}

pub use zdashstitch_zabbix::{
    DashboardAccessChoices, DashboardAccessSelection, DashboardAccessState,
};

#[cfg(test)]
mod tests {
    use super::runtime_status;

    #[test]
    fn application_reports_writes_disabled() {
        assert!(!runtime_status().zabbix_writes_enabled);
    }
}
