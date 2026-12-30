// Codes of the publication screens (P1-08D–G, P1-01G §4/§7) → message IDs. The backend never sends
// prose; unknown codes fall back to a message that shows the code, never to an empty text.

import type { LocalizedText } from '../components';
import type { I18n } from '../i18n';
import { planInvalidText, replaceHostCodeText } from '../bindings/messages';
import type { JournalState, PublicationFailure, RemoteChangeKind } from './model';

type Tone = 'success' | 'info' | 'warning' | 'danger';

export const STATE_LABEL: Readonly<Record<JournalState, LocalizedText>> = {
  confirmed: { id: 'publication.state.confirmed' },
  submitting: { id: 'publication.state.submitting' },
  verified: { id: 'publication.state.verified' },
  conflict: { id: 'publication.state.conflict' },
  failed_before_send: { id: 'publication.state.failed_before_send' },
  failed_after_response: { id: 'publication.state.failed_after_response' },
  unknown_outcome: { id: 'publication.state.unknown_outcome' },
  reconciled_verified: { id: 'publication.state.reconciled_verified' },
  reconciled_failed: { id: 'publication.state.reconciled_failed' },
  manual_check_required: { id: 'publication.state.manual_check_required' },
  closed_manually: { id: 'publication.state.closed_manually' }
};

export const STATE_TONE: Readonly<Record<JournalState, Tone>> = {
  confirmed: 'info',
  submitting: 'warning',
  verified: 'success',
  conflict: 'danger',
  failed_before_send: 'danger',
  failed_after_response: 'danger',
  unknown_outcome: 'warning',
  reconciled_verified: 'success',
  reconciled_failed: 'danger',
  manual_check_required: 'warning',
  closed_manually: 'info'
};

export const JOURNAL_STATES: ReadonlyArray<JournalState> = Object.keys(STATE_LABEL) as JournalState[];

export function stateLabel(state: string): LocalizedText {
  return state in STATE_LABEL ? STATE_LABEL[state as JournalState] : { id: 'publication.evidence.unknown', params: { code: state } };
}

/**
 * The result body of a final or pending state. `evidence` decides the special cases accepted on
 * 28.10.2026 (evening): `dashboard_name_taken` after send is the final «не записано» with «имя
 * занято, возможно, недоступной вам панелью» (item 3); zero candidates of a create reconciliation
 * is a manual check, never «Сверено: не записано» (item 1).
 */
export function resultBody(i18n: I18n, state: JournalState, kind: 'update' | 'create', evidence: string | null, invalidated: string | null): LocalizedText {
  switch (state) {
    case 'verified':
      return { id: 'publication.result.verified_body' };
    case 'reconciled_verified':
      return { id: 'publication.result.reconciled_verified_body' };
    case 'reconciled_failed':
      return evidence === 'dashboard_name_taken' ? { id: 'errors.publication.name_taken_maybe_hidden' } : { id: 'publication.result.reconciled_failed_body' };
    case 'unknown_outcome':
    case 'submitting':
      return { id: 'publication.result.unknown_body' };
    case 'failed_after_response':
      return { id: 'publication.result.failed_after_response_body' };
    case 'manual_check_required':
      return kind === 'create' ? { id: 'publication.result.manual_body' } : { id: 'publication.result.manual_update_body' };
    case 'closed_manually':
      return { id: 'publication.result.closed_manually_body' };
    case 'conflict':
      return { id: 'publication.conflict.body' };
    case 'failed_before_send':
    case 'confirmed':
      if (evidence === 'dashboard_name_taken') return { id: 'errors.publication.name_taken_maybe_hidden' };
      return {
        id: 'publication.result.failed_before_send_body',
        params: { reason: resolveInvalidated(i18n, invalidated ?? evidence) }
      };
  }
}

function resolveInvalidated(i18n: I18n, code: string | null): string {
  if (code === null) return i18n.t('publication.plan.reason.unknown', { code: '—' });
  const text = planInvalidText(i18n, code);
  return 'params' in text && text.params && 'reason' in text.params ? String(text.params.reason) : code;
}

const EVIDENCE = {
  read_back_matches: 'publication.evidence.read_back_matches',
  read_back_mismatch: 'publication.evidence.read_back_mismatch',
  read_back_unavailable: 'publication.evidence.read_back_unavailable',
  reconcile_confirmed: 'publication.evidence.reconcile_confirmed',
  reconcile_read_failed: 'publication.evidence.reconcile_read_failed',
  dashboard_name_taken: 'publication.evidence.dashboard_name_taken',
  reconcile_not_found: 'publication.evidence.reconcile_not_found',
  reconcile_ambiguous: 'publication.evidence.reconcile_ambiguous',
  reconcile_structure_mismatch: 'publication.evidence.reconcile_structure_mismatch',
  expected_found: 'publication.evidence.expected_found',
  source_found: 'publication.evidence.source_found',
  other_found: 'publication.evidence.other_found',
  not_visible: 'publication.evidence.not_visible'
} as const;

export const EVIDENCE_CODES: ReadonlyArray<string> = Object.keys(EVIDENCE);

export function evidenceText(code: string): LocalizedText {
  if (code in EVIDENCE) return { id: EVIDENCE[code as keyof typeof EVIDENCE] };
  return { id: 'publication.evidence.unknown', params: { code } };
}

export const REMOTE_CHANGE_LABEL: Readonly<Record<RemoteChangeKind, LocalizedText>> = {
  dashboard_properties: { id: 'publication.conflict.change.dashboard_properties' },
  access: { id: 'publication.conflict.change.access' },
  page_added: { id: 'publication.conflict.change.page_added' },
  page_removed: { id: 'publication.conflict.change.page_removed' },
  page_renamed: { id: 'publication.conflict.change.page_renamed' },
  page_changed: { id: 'publication.conflict.change.page_changed' },
  widget_added: { id: 'publication.conflict.change.widget_added' },
  widget_removed: { id: 'publication.conflict.change.widget_removed' },
  widget_changed: { id: 'publication.conflict.change.widget_changed' },
  widget_moved: { id: 'publication.conflict.change.widget_moved' }
};

export function intentText(intent: string): LocalizedText {
  switch (intent) {
    case 'create_dashboard':
      return { id: 'startup.action.new_dashboard' };
    case 'append_page':
      return { id: 'intent.append_page' };
    case 'append_widgets':
      return { id: 'publication.portable.append_selected' };
    case 'update_created':
      return { id: 'publication.portable.update_created' };
    case 'replace_host':
      return { id: 'intent.replace_host' };
    case 'save_as_copy':
      return { id: 'intent.save_as_copy' };
    case 'replace_item_fields':
      return { id: 'intent.replace_item_fields' };
    case 'apply_style_profile':
      return { id: 'reusable.publish_style' };
    default:
      return { id: 'intent.unknown', params: { code: intent } };
  }
}

const ERRORS = {
  write_mode_required: 'publication.finding.write_mode_required',
  plan_not_found: 'errors.publication.plan_not_found',
  plan_mismatch: 'errors.publication.plan_mismatch',
  publication_blocked: 'errors.publication.blocked',
  local_mismatch: 'errors.publication.local_mismatch',
  reconcile_server_changed: 'errors.publication.reconcile_server_changed',
  reconcile_partial_visibility: 'errors.publication.reconcile_partial_visibility',
  reconcile_not_needed: 'errors.publication.reconcile_not_needed',
  operation_running: 'errors.publication.operation_running',
  operation_not_found: 'errors.publication.operation_not_found',
  journal_not_damaged: 'errors.publication.journal_not_damaged',
  quarantine_exists: 'errors.publication.quarantine_exists',
  journal_write_failed: 'errors.publication.journal_write_failed',
  dashboard_name_taken: 'errors.publication.name_taken_maybe_hidden',
  portable_already_deployed: 'publication.portable.already_deployed',
  portable_create_item_unverified: 'publication.portable.create_item_unverified',
  repeated_graph_title_unverified: 'publication.portable.repeated_graph_title_unverified',
  portable_lld_binding_missing: 'publication.portable.binding_missing',
  portable_lld_review_changed: 'publication.portable.binding_changed',
  portable_lld_review_invalid: 'publication.portable.binding_check_failed',
  portable_lld_review_ambiguous: 'publication.portable.binding_ambiguous',
  portable_lld_review_incompatible: 'publication.portable.binding_incompatible',
  portable_lld_identity_unavailable: 'publication.portable.binding_identity_unavailable',
  portable_lld_inventory_truncated: 'publication.portable.binding_inventory_truncated',
  portable_materialization_unsupported: 'publication.portable.materialization_unsupported',
  portable_repeated_growth_unverified: 'publication.portable.repeated_growth_unverified',
  portable_shared_mixed_growth_unverified: 'publication.portable.shared_mixed_growth_unverified',
  portable_shared_mixed_growth_missing_baseline: 'publication.portable.shared_mixed_growth_missing_baseline',
  no_layout_space: 'publication.portable.no_layout_space',
  portable_dashboard_rotation_create_unverified: 'publication.portable.rotation_create_unverified',
  portable_dashboard_rotation_update_unverified: 'publication.portable.rotation_update_unverified',
  portable_diff_item_not_visible: 'publication.portable.diff_unavailable'
} as const;

/** Every code the publication routes add to the draft and connection codes. */
export const PUBLICATION_ERROR_CODES: ReadonlyArray<string> = [...Object.keys(ERRORS), 'plan_invalidated', 'target_blocked', 'journal_damaged', 'offline_copied_graph_rows_blocked', 'portable_copied_widget_unverified'];

export type PublicationRecovery = 'connection' | 'bindings' | 'refresh' | 'composition';

/** Present a next action only where the server's diagnostic identifies one. */
export function publicationRecovery({ code, params }: Pick<PublicationFailure, 'code' | 'params'>): PublicationRecovery | null {
  switch (code) {
    case 'connection_required':
    case 'write_mode_required':
      return 'connection';
    case 'portable_lld_binding_missing':
    case 'portable_lld_review_changed':
    case 'portable_lld_review_invalid':
    case 'portable_lld_review_ambiguous':
    case 'portable_lld_review_incompatible':
    case 'portable_lld_identity_unavailable':
    case 'portable_lld_inventory_truncated':
    case 'portable_diff_item_not_visible':
      return 'bindings';
    case 'plan_invalidated':
      if (params.reason === 'connection_changed' || params.reason === 'session_ended') return 'connection';
      if (params.reason === 'bindings_changed') return 'bindings';
      return 'refresh';
    case 'plan_not_found':
    case 'plan_mismatch':
    case 'local_mismatch':
      return 'refresh';
    case 'portable_create_item_unverified':
    case 'offline_copied_graph_rows_blocked':
    case 'portable_copied_widget_unverified':
    case 'portable_materialization_unsupported':
    case 'portable_repeated_growth_unverified':
    case 'portable_shared_mixed_growth_unverified':
    case 'repeated_graph_title_unverified':
    case 'portable_dashboard_rotation_create_unverified':
    case 'portable_dashboard_rotation_update_unverified':
      return 'composition';
    default:
      return null;
  }
}

/** User-facing text of a refused publication command. */
export function publicationCodeText(i18n: I18n, failure: Pick<PublicationFailure, 'code' | 'params'>): LocalizedText {
  const { code, params } = failure;
  if (params.step === 'blueprint_target' || params.step === 'blueprint_widget' || code === 'reusable_blueprint_shape_unsupported') {
    return { id: 'reusable.unverified_blueprint_publish' };
  }
  if (params.step === 'blueprint_binding_or_permission') return { id: 'reusable.copy_blueprint_publish' };
  if (code === 'portable_lld_review_incompatible' && params.reason === 'units') {
    return { id: 'publication.portable.binding_incompatible_units' };
  }
  if (code === 'portable_lld_binding_missing') {
    const page = Number(params.page_number);
    const widget = Number(params.widget_number);
    const field = Number(params.field_number);
    if ([page, widget, field].every(value => Number.isSafeInteger(value) && value > 0)) {
      return { id: 'publication.portable.binding_missing_at', params: { page, widget, field } };
    }
  }
  if (code === 'offline_copied_graph_rows_blocked') {
    return { id: 'copied_graph.publish_blocked', params: { reason: params.reason ?? 'other' } };
  }
  if (code === 'portable_copied_widget_unverified') {
    const page = Number(params.page_number);
    const widget = Number(params.widget_number);
    if ([page, widget].every(value => Number.isSafeInteger(value) && value > 0)) {
      return { id: 'publication.portable.copied_widget_unverified', params: { page, widget, reason: params.reason ?? 'other' } };
    }
    return { id: 'publication.portable.materialization_unsupported' };
  }
  if (Object.hasOwn(ERRORS, code)) return { id: ERRORS[code as keyof typeof ERRORS] } as LocalizedText;
  switch (code) {
    case 'connection_required':
      return { id: 'publication.finding.connection_required' };
    case 'plan_invalidated':
      return planInvalidText(i18n, params.reason ?? 'unknown');
    case 'target_blocked':
      return { id: 'errors.publication.target_blocked', params: { operation_id: params.operation_id ?? '—' } };
    case 'journal_damaged':
      return { id: 'errors.publication.journal_damaged', params: { operation_id: params.operation_id ?? '—' } };
    case 'fixed_graph_unavailable': return { id: 'publication.fixed_graph.unavailable' };
    case 'fixed_graph_selection_changed': return { id: 'publication.fixed_graph.changed' };
    case 'fixed_graph_private_required': return { id: 'publication.fixed_graph.private_required' };
    case 'replace_host_composition_changed': return { id: 'publication.fixed_graph.recalculate_required' };
    case 'write_contract_unverified':
      if (params.contract === 'clone_dashboard_8_0_0' && params.reason === 'global_view_graph_inventory') return { id: 'publication.blocker.copy_graph_inventory' };
      if (params.contract === 'clone_dashboard_8_0_0' && params.reason === 'fixed_graph_selection_changed') return { id: 'publication.fixed_graph.changed' };
      if (params.contract === 'clone_dashboard_8_0_0' && params.reason === 'fixed_graph_replacement_scope') return { id: 'publication.fixed_graph.replacement_scope' };
      if (params.contract === 'create_portable_graph_8_0_0') return { id: 'publication.portable.graph_create_unverified' };
      if (params.contract === 'dashboard_access_8_0_0') return { id: 'publication.access.rejected' };
      if (params.contract === 'create_portable_graph_dashboard_rotation_8_0_0') return { id: 'publication.portable.rotation_create_unverified' };
      if (params.contract === 'create_or_append_portable_graph_page_period_8_0_0') return { id: 'publication.portable.page_period_unverified' };
      if (params.contract === 'update_portable_mixed_repeated_graph_title_8_0_0') return { id: 'publication.portable.repeated_graph_title_unverified' };
      if (params.contract === 'expand_portable_graph_and_repeated_items_8_0_0') return { id: 'publication.portable.repeated_growth_unverified' };
      if (params.contract === 'portable_shared_graphs_and_cards_8_0_0') return { id: 'publication.portable.shared_mixed_growth_unverified' };
      return { id: 'errors.publication.code', params: { code } };
    case 'changed_page_widget_unproven':
    case 'create_link_outside_page':
    case 'publication_authority_offline':
      return { id: 'errors.publication.code', params: { code } };
    default: {
      const text = replaceHostCodeText(code, params);
      return text.id === 'errors.connection.unknown' ? { id: 'errors.publication.code', params: { code } } : text;
    }
  }
}
