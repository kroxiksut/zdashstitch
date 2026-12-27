// Data of the publication screens (P1-08D–G, P1-01G §4/§7, P2-04E/F). Everything here comes from
// the local server as codes, counts, fingerprints and server/user data; the browser never sees a
// plan, a payload or Zabbix JSON-RPC. Times are epoch milliseconds (parsed from RFC 3339, O-035).

import type { CompatibilityReport, ReplaceHostPreview } from '../bindings/model';
import type { OfflineDashboard, OfflinePage, PortablePageWidget } from '../library/client';
import { mixedLayoutPreview, overlaps, supportsMixedRepeatedCardCount } from '../library/editor-geometry';
import { widgetRequestFromSaved } from '../library/offline-edit';
import type { AccessState, PortableDeploymentLink, PortableUpdateIntent } from './client';

/** Do not prepare writes while local deployment and recovery state is unavailable. */
export function canPrepareWithHistory(ready: boolean, loaded: boolean, loading: boolean, failed: boolean): boolean {
  return ready && loaded && !loading && !failed;
}

/** Present the access options of the mixed Create shape; authority stays with the planner. */
export function usesPrivateMixedCreate(draft: OfflineDashboard | OfflinePage): boolean {
  const { project, catalogs } = draft.bundle;
  if (project.kind !== 'dashboard') return false;
  if (project.root.pages.length !== 1) return sharedMixedSlots(draft)?.length === 2;
  const widgets = project.root.pages[0].widgets.map(widgetRequestFromSaved);
  const metrics = Object.fromEntries(Object.entries(catalogs).map(([id, catalog]) => [id, catalog.metrics]));
  return mixedLayoutPreview(project.root, widgets, project.roles, metrics) !== null;
}

/** Present private-only access for the copied graph pair; the server checks the write contract. */
export function usesPrivateCopiedGraphPairCreate(draft: OfflineDashboard | OfflinePage): boolean {
  const { project } = draft.bundle;
  if (project.kind !== 'dashboard') return false;
  const { pages } = project.root;
  if (pages.length === 1) return isCopiedGraphPair(pages[0].widgets, 2);
  if (pages.length === 3) {
    return pages.some(({ widgets }) => isCopiedGraphPair(widgets, 4)) &&
      pages.some(({ widgets }) => widgets.length === 1 && isFixedCopiedWidget(widgets[0]) &&
        isAppendGraph(widgets[0])) &&
      pages.some(({ widgets }) => widgets.length === 2 && widgets.every(widget =>
        isFixedCopiedWidget(widget) && copiedItemSourceKind(widget) === 'metric'));
  }
  if (pages.length !== 2) return false;
  return pages.some((main, index) => {
    const { widgets } = pages[1 - index];
    if (widgets.length === 1 && isCopiedClock(widgets[0])) {
      return main.widgets.length === 3 && main.widgets.every(isFixedCopiedWidget) &&
        main.widgets.filter(isAppendGraph).length === 1 &&
        main.widgets.filter(widget => copiedItemSourceKind(widget) === 'metric').length === 1 &&
        main.widgets.filter(isCopiedClock).length === 1;
    }
    return isCopiedGraphPair(main.widgets, 4) && widgets.length === 1 &&
      isFixedCopiedWidget(widgets[0]) &&
      (isAppendGraph(widgets[0]) || copiedItemSourceKind(widgets[0]) === 'metric');
  });
}

/** Identify the two Create rows and the three linked Update rows. The planner verifies the write contract. */
export function fixedGlobalViewGraphRowCount(draft: OfflineDashboard | OfflinePage, version?: string | null): 2 | 3 | null {
  const { project } = draft.bundle;
  if (version !== '8.0.0' || project.kind !== 'dashboard') return null;
  const { pages, rotation } = project.root;
  const [page] = pages;
  if (pages.length !== 1 || page.name !== '' || (page.display_period ?? 0) !== 0 ||
      (rotation && (!rotation.auto_start || rotation.display_period !== 30))) return null;

  const shape = ['tophosts', 'item', 'systeminfo', 'clock', 'svggraph', 'hostavail', 'problemsbysv', 'problems'];
  const widgets = page.widgets.flatMap(widget => widget.type === 'zabbix' && widget.registry_state === 'known' &&
    widget.layout.mode === 'fixed' ? [{ ...widget, layout: widget.layout }] : []);
  if (page.widgets.length !== shape.length || widgets.length !== shape.length) return null;
  widgets.sort((a, b) => a.layout.y - b.layout.y || a.layout.x - b.layout.x);
  if (!widgets.every((widget, index) => widget.widget_type === shape[index] &&
    (widget.header === 'hidden') === ['item', 'clock', 'svggraph'].includes(widget.widget_type) &&
    widgets.slice(0, index).every(previous => !overlaps(widget.layout, previous.layout)))) return null;

  const [top, item, , , graph] = widgets;
  const dataset = graph.fields.filter(field => field && typeof field === 'object' && 'name' in field &&
    typeof field.name === 'string' && field.name.startsWith('ds.'));
  const rowCount = (dataset.length - 1) / 2;
  if ((rowCount !== 2 && rowCount !== 3) || fixedField(top.fields, 'hostids.0', 3)?.kind !== 'host' ||
      fixedField(item.fields, 'itemid.0', 4)?.kind !== 'metric' || fixedField(dataset, 'ds.0.dataset_type', 0)?.value !== 0) return null;
  for (let index = 0; index < rowCount; index += 1) {
    const color = fixedField(dataset, `ds.0.color.${index}`, 1)?.value;
    if (fixedField(dataset, `ds.0.itemids.${index}`, 4)?.kind !== 'metric' ||
        typeof color !== 'string' || !/^[0-9a-f]{6}$/i.test(color)) return null;
  }
  return rowCount;
}

export function allowsPortableUpdateIntent(fixedGlobalViewRows: 2 | 3 | null, kind: PortableUpdateIntent['kind']): boolean {
  return fixedGlobalViewRows === null || (fixedGlobalViewRows === 3 && kind === 'update_created');
}

function fixedField(fields: readonly unknown[], name: string, type: number): Record<string, unknown> | undefined {
  const matches = fields.filter((field): field is Record<string, unknown> =>
    !!field && typeof field === 'object' && 'name' in field && field.name === name);
  const [field] = matches;
  if (matches.length !== 1 || field.field_type !== type || field.registry_state !== 'known' ||
      !field.value || typeof field.value !== 'object') return undefined;
  return field.value as Record<string, unknown>;
}

function isCopiedClock(widget: PortablePageWidget): boolean {
  if (widget.type !== 'zabbix' || widget.registry_state !== 'known' ||
      widget.layout.mode !== 'fixed' || widget.widget_type !== 'clock') return false;
  if (widget.fields.length === 0) return true;
  const [field] = widget.fields;
  return widget.fields.length === 1 && !!field && typeof field === 'object' &&
    'name' in field && field.name === 'clock_type' && 'field_type' in field && field.field_type === 0 &&
    'registry_state' in field && field.registry_state === 'known' &&
    'value' in field && !!field.value && typeof field.value === 'object' &&
    'kind' in field.value && field.value.kind === 'integer' && 'value' in field.value && field.value.value === 1;
}

function isFixedCopiedWidget(widget: PortablePageWidget): boolean {
  return widget.type === 'zabbix' && widget.layout.mode === 'fixed';
}

function isCopiedGraphPair(widgets: readonly PortablePageWidget[], minimum: number): boolean {
  if (widgets.length < minimum || widgets.length > 6) return false;
  let graphs = 0;
  for (const widget of widgets) {
    if (!isFixedCopiedWidget(widget)) return false;
    if (isAppendGraph(widget)) graphs += 1;
    else if (copiedItemSourceKind(widget) !== 'metric') return false;
  }
  return graphs === 2;
}

/** A known unsupported count in a saved Graph and repeated-card draft. */
export function unsupportedMixedRepeatedCardCount(draft: OfflineDashboard | OfflinePage): number | null {
  const { project } = draft.bundle;
  if (project.kind !== 'dashboard' || project.root.pages.length !== 1) return null;
  const widgets = project.root.pages[0].widgets;
  const [graph, card] = widgets;
  if (widgets.length !== 2 || graph.type !== 'graph' || card.type !== 'item_value' ||
      card.expansion !== 'widget_per_host' || card.hosts.selection !== 'all') return null;
  const role = project.roles[card.hosts.role];
  const count = role?.slots?.length;
  return role?.cardinality === 'many' && count && !supportsMixedRepeatedCardCount(count) ? count : null;
}

export type DeploymentSlotStatus = 'repeated' | 'without_repeat_slots' | 'unknown';

/** Classify the recorded mapping only. The server determines write capabilities. */
export function deploymentSlotStatus(dashboard: PortableDeploymentLink['dashboard']): DeploymentSlotStatus {
  const pages = dashboard.pages;
  const widgets = pages?.flatMap((page) => page.widgets ?? []) ?? [];
  if (widgets.some((widget) => typeof widget.slot_id === 'string' && widget.slot_id.trim().length > 0)) return 'repeated';
  if (!pages?.length || pages.some((page) => !page.widgets?.length) || widgets.some((widget) => widget.slot_id != null)) return 'unknown';
  return 'without_repeat_slots';
}

export function canCheckPublishedRoleGrowth(draft: OfflineDashboard | OfflinePage, link: PortableDeploymentLink): boolean {
  const { project } = draft.bundle;
  const [linkedPage, ...otherLinks] = link.dashboard.pages ?? [];
  if (project.kind !== 'dashboard' || draft.revision <= link.source_revision ||
      link.target_server_version !== '8.0.0' || !linkedPage) return false;
  if (otherLinks.length) {
    const slots = sharedMixedSlots(draft);
    const linkedPages = [linkedPage, ...otherLinks];
    if (!slots || slots.length < 3 || linkedPages.length !== project.root.pages.length || link.dashboard_name !== project.root.name) return false;
    return project.root.pages.every((page, p) => {
      const linked = linkedPages[p];
      const expected = page.widgets.flatMap<{ id: string; slot?: string }>(widget =>
        widget.type === 'item_value'
          ? slots.slice(0, -1).map(slot => ({ id: widget.id, slot }))
          : [{ id: widget.id }]
      );
      return linked.logical_id === page.id && linked.widgets?.length === expected.length &&
        expected.every(({ id, slot }, w) =>
          linked.widgets?.[w].logical_id === id && (linked.widgets?.[w].slot_id ?? undefined) === slot);
    });
  }
  const [page, ...otherPages] = project.root.pages;
  if (!page || otherPages.length || page.id !== linkedPage.logical_id) return false;
  const [graph, card] = page.widgets;
  const series = graph?.type === 'graph' && graph.series.length === 1 ? graph.series[0] : null;
  if (page.widgets.length !== 2 || graph?.type !== 'graph' || card?.type !== 'item_value' ||
      card.expansion !== 'widget_per_host' || card.hosts.selection !== 'all' ||
      series?.hosts.selection !== 'all' || series.hosts.role !== card.hosts.role ||
      series.metric.catalog !== card.metric.catalog || series.metric.metric !== card.metric.metric) return false;
  const role = project.roles[card.hosts.role];
  const slots = role?.slots ?? [];
  const [linkedGraph, ...linkedCards] = linkedPage.widgets ?? [];
  return role?.cardinality === 'many' && (slots.length === 3 || slots.length === 4) &&
    linkedGraph?.logical_id === graph.id && linkedGraph.slot_id == null &&
    slots.length === linkedCards.length + 1 &&
    linkedCards.every((linked, index) => linked.logical_id === card.id && linked.slot_id === slots[index]);
}

function sharedMixedSlots(draft: OfflineDashboard | OfflinePage): readonly string[] | undefined {
  const { project } = draft.bundle;
  if (project.kind !== 'dashboard' || project.root.pages.length < 2 || project.root.pages.length > 4) return;
  const widgets = project.root.pages.flatMap(page => page.widgets);
  const cards = widgets.filter(widget => widget.type === 'item_value');
  if (cards.length < 2 || cards.length > 3) return;
  const roleId = cards[0].hosts.role;
  const role = project.roles[roleId];
  const slots = role?.slots;
  if (role?.cardinality !== 'many' || !slots || slots.length < 2 || slots.length > 4 ||
      !cards.every(card => card.expansion === 'widget_per_host' && card.layout.mode === 'auto' &&
        card.hosts.role === roleId && card.hosts.selection === 'all' && card.hosts.slot_id == null)) return;
  const graphs = widgets.filter(widget => widget.type === 'graph');
  const shared = graphs.filter(graph => graph.series.length === 1 && graph.series[0].hosts.role === roleId &&
    graph.series[0].hosts.selection === 'all' && graph.series[0].hosts.slot_id == null);
  const cardPages = project.root.pages.filter(page => page.widgets.some(widget => widget.type === 'item_value'));
  if (shared.length < 2 || shared.length > 4 || graphs.length > shared.length + 1 ||
      graphs.length + cards.length !== widgets.length || cardPages.length < 2 ||
      graphs.length + cards.length * slots.length > 16) return;
  return slots;
}

/** Offer a check for the linked shape. Only the server can verify its current or legacy baseline. */
export function canCheckRepeatedGraphTitle(draft: OfflineDashboard | OfflinePage, link: PortableDeploymentLink): boolean {
  const { project } = draft.bundle;
  if (project.kind !== 'dashboard' || draft.revision <= link.source_revision ||
      project.root.pages.length !== 1 ||
      link.target_server_version !== '8.0.0' ||
      link.dashboard_name !== project.root.name || !usesPrivateMixedCreate(draft)) return false;
  const [page] = project.root.pages;
  const [graph, card] = page.widgets;
  if (graph.type !== 'graph' || card.type !== 'item_value' || !graph.series.every(({ metric, hosts }) =>
    hosts.role === card.hosts.role && metric.catalog === card.metric.catalog && metric.metric === card.metric.metric
  )) return false;
  const slots = project.roles[card.hosts.role]?.slots;
  const pages = link.dashboard.pages;
  if (!slots || (slots.length !== 2 && slots.length !== 3) ||
      !pages || pages.length !== 1 || pages[0].logical_id !== page.id) return false;
  const deployed = pages[0].widgets;
  if (!deployed || deployed.length !== slots.length + 1) return false;
  const [linkedGraph, ...linkedCards] = deployed;
  return linkedGraph.logical_id === graph.id && linkedGraph.slot_id == null &&
    linkedCards.every((linked, index) => linked.logical_id === card.id && linked.slot_id === slots[index]);
}

function isAppendGraph(widget: PortablePageWidget): boolean {
  return widget.type === 'graph' ||
    (widget.type === 'zabbix' && widget.registry_state === 'known' && widget.widget_type === 'svggraph');
}

function copiedItemSourceKind(widget: PortablePageWidget): 'metric' | 'lld_instance' | undefined {
  if (widget.type !== 'zabbix' || widget.registry_state !== 'known' || widget.widget_type !== 'item' || widget.fields.length !== 1) return;
  const [field] = widget.fields;
  if (!field || typeof field !== 'object' || !('name' in field) || field.name !== 'itemid.0' ||
      !('field_type' in field) || field.field_type !== 4 || !('registry_state' in field) || field.registry_state !== 'known' ||
      !('value' in field) || !field.value || typeof field.value !== 'object' || !('kind' in field.value)) return;
  if (field.value.kind === 'metric' || field.value.kind === 'lld_instance') return field.value.kind;
}

function isAppendItem(widget: PortablePageWidget): boolean {
  return widget.type === 'item_value' ? widget.expansion === 'single' : copiedItemSourceKind(widget) !== undefined;
}

export function portableAppendWidget(widget: PortablePageWidget): boolean {
  return isAppendGraph(widget) || isAppendItem(widget);
}

export function supportsPortableAppendSelection(widgets: readonly PortablePageWidget[]): boolean {
  if (widgets.length === 0) return false;
  const graphs = widgets.filter(isAppendGraph);
  if (graphs.length === widgets.length) return true;
  if (!widgets.every(portableAppendWidget)) return false;
  if (widgets.length === 1) return true;
  if (graphs.length !== 1) return false;
  if (widgets.length === 2) return true;

  const [graph] = graphs;
  return widgets.length === 4 && graph?.type === 'zabbix' && graph.fields.some((field) =>
    field !== null && typeof field === 'object' && 'value' in field && field.value !== null &&
    typeof field.value === 'object' && 'kind' in field.value && field.value.kind === 'dynamic_pattern');
}

/** P1-08E: the action is always chosen explicitly; there is no default. */
export type PublicationAction = 'update_source' | 'save_as_copy';

export type FreshnessState = 'current' | 'conflict' | 'source_missing' | 'stale';

export interface SourceCheck {
  readonly state: FreshnessState;
  /** Epoch milliseconds; only for `current`. */
  readonly checked_at: number;
  /** Technical details. */
  readonly base_fingerprint: string;
  readonly remote_fingerprint: string | null;
  /** `publication.plan.reason.*` code when Remote differs from Base. */
  readonly invalidated: string | null;
}

export type RemoteChangeKind =
  | 'dashboard_properties'
  | 'access'
  | 'page_added'
  | 'page_removed'
  | 'page_renamed'
  | 'page_changed'
  | 'widget_added'
  | 'widget_removed'
  | 'widget_changed'
  | 'widget_moved';

/** One row of «На сервере: база → Zabbix сейчас». Names are server data. */
export interface RemoteChange {
  readonly kind: RemoteChangeKind;
  readonly page_name: string | null;
  readonly page_number: number | null;
  readonly widget_name: string | null;
  readonly widget_type: string | null;
  readonly widgetid: string | null;
  /** The widget is also changed by this draft. */
  readonly overlaps: boolean;
}

export interface RemoteDiff {
  readonly missing: boolean;
  readonly changes: ReadonlyArray<RemoteChange>;
  readonly truncated: number;
  readonly overlapping_widgets: number;
}

export interface CodeWithParams {
  readonly code: string;
  readonly params: Readonly<Record<string, string>>;
}

/** `publication.recheck`: fresh read of the source and of the replacement. */
export interface CheckResult {
  readonly source: SourceCheck;
  readonly preview: ReplaceHostPreview;
  readonly remote: RemoteDiff | null;
  readonly mode: 'read_only' | 'read_write';
  /** An unfinished operation or a damaged journal file blocks this dashboard. */
  readonly journal_block: CodeWithParams | null;
}

export type PlanRequest =
  | {
      readonly action: 'update_style' | 'update_blueprint';
      readonly revision: number;
      readonly base_fingerprint: string;
      readonly local_fingerprint: string;
    }
  | {
      readonly action: 'update_source';
      readonly revision: number;
      readonly base_fingerprint: string;
      readonly local_fingerprint: string;
      readonly kept_digest: string | null;
    }
  | {
      readonly action: 'save_as_copy';
      readonly revision: number;
      readonly base_fingerprint: string;
      readonly local_fingerprint: string;
      /** User data: the new dashboard name. */
      readonly name: string;
      readonly restore_source_access?: boolean;
    };

export interface FieldKindCount {
  readonly contract: string;
  readonly count: number;
}

/** What the confirmation dialog shows (P1-08F); never a payload. */
export type PlanPreview =
  | {
      readonly action: 'update_source';
      readonly plan_id: string;
      readonly write_requests: number;
      readonly created_at: number;
      readonly dashboardid: string;
      readonly replacement_count: number;
      readonly changed_pages: ReadonlyArray<number>;
      readonly contracts: ReadonlyArray<string>;
      readonly replacement_kinds: ReadonlyArray<FieldKindCount>;
      readonly revision: number | null;
      readonly kept_digest: string | null;
      readonly source_fingerprint: string;
      readonly expected_fingerprint: string;
      readonly report: CompatibilityReport;
    }
  | {
      readonly action: 'save_as_copy';
      readonly plan_id: string;
      readonly write_requests: number;
      readonly created_at: number;
      readonly target_name: string;
      readonly private: boolean;
      readonly access?: AccessState;
      readonly access_visible_only?: boolean;
      readonly page_count: number;
      readonly widget_count: number;
      readonly unknown_widgets: number;
      readonly contracts: ReadonlyArray<string>;
      /** `not_visible`: free among visible dashboards — a hint, never a proof. */
      readonly name_check: string;
      readonly revision: number;
      readonly local_fingerprint: string;
      readonly content_fingerprint: string;
      readonly report: CompatibilityReport;
    };

export interface PlanResult {
  /** Opaque handle: the only reference to the plan the UI holds. */
  readonly handle: string;
  readonly plan: PlanPreview;
}

export interface ConfirmRequest {
  acknowledge_deletions?: boolean;
  acknowledge_repeat_append?: boolean;
  acknowledge_public_access?: boolean;
  readonly handle: string;
  readonly plan_id: string;
  readonly confirmed: true;
  readonly kept_digest?: string | null;
  readonly name?: string;
}

export type JournalState =
  | 'confirmed'
  | 'submitting'
  | 'verified'
  | 'conflict'
  | 'failed_before_send'
  | 'failed_after_response'
  | 'unknown_outcome'
  | 'reconciled_verified'
  | 'reconciled_failed'
  | 'manual_check_required'
  | 'closed_manually';

export type JournalProgress = 'running' | 'needs_reconciliation' | 'abandoned' | 'finished';

export interface JournalTarget {
  readonly kind: 'existing_dashboard' | 'new_dashboard';
  /** Zabbix ID: used only for «Открыть в Zabbix». */
  readonly dashboardid: string | null;
  /** Server or user data. */
  readonly name: string | null;
}

export interface JournalEntry {
  readonly operation_id: string;
  readonly kind: 'update' | 'create';
  readonly intent: string;
  readonly connection_local_id: string;
  readonly server_version: string;
  readonly target: JournalTarget;
  readonly source: { readonly local_id: string; readonly revision: number } | null;
  readonly state: JournalState;
  readonly progress: JournalProgress;
  readonly sends: number;
  readonly transitions: ReadonlyArray<{ readonly state: JournalState; readonly at: number }>;
  readonly plan_created_at: number;
  readonly confirmed_at: number;
  readonly submitted_at: number | null;
  readonly evidence: string | null;
  readonly created_dashboardid: string | null;
  readonly reported_dashboardid: string | null;
  readonly closed_by: string | null;
  readonly source_fingerprint: string;
  readonly expected_fingerprint: string;
  readonly observed_fingerprint: string | null;
}

export interface DamagedJournal {
  readonly operation_id: string;
  readonly code: string;
  readonly connection_local_id: string | null;
  readonly target: JournalTarget | null;
}

export interface JournalList {
  readonly unfinished: ReadonlyArray<JournalEntry>;
  readonly damaged: ReadonlyArray<DamagedJournal>;
}

/** Result of a write or of a reconciliation (P1-08G). */
export interface Outcome {
  readonly clone_source_check?: 'current' | 'changed' | 'unavailable';
  readonly operation_id: string;
  readonly kind: 'update' | 'create';
  readonly state: JournalState;
  readonly sent: boolean;
  readonly invalidated: string | null;
  readonly journal_error: CodeWithParams | null;
  readonly evidence: string | null;
  readonly created_dashboardid: string | null;
  /** User data: the new dashboard name of a copy. */
  readonly target_name: string | null;
  readonly base_advanced: { readonly revision: number; readonly base_fingerprint: string; readonly read_at: number } | null;
  readonly base_advance_error: CodeWithParams | null;
  readonly record_error: CodeWithParams | null;
  readonly entry: JournalEntry | null;
}

export interface RefetchResult {
  readonly local_id: string;
  readonly kind: 'dashboard' | 'page';
  /** User data. */
  readonly name: string;
  readonly replayed: boolean;
  readonly replay_code: string | null;
}

/** A refused command: code, safe parameters and, for blockers, the report. */
export interface PublicationFailure extends CodeWithParams {
  readonly status: number;
  readonly report?: CompatibilityReport;
}

/** States after which the target is free again and a new plan may be built. */
export const FINAL_STATES: ReadonlySet<JournalState> = new Set([
  'verified',
  'conflict',
  'failed_before_send',
  'reconciled_verified',
  'reconciled_failed',
  'closed_manually'
]);

/** States that need «Проверить результат» before any new write to the target. */
export const NEEDS_RECONCILIATION: ReadonlySet<JournalState> = new Set([
  'submitting',
  'unknown_outcome',
  'failed_after_response',
  'manual_check_required'
]);

/** «Открыть в Zabbix»: the dashboard page of the profile's frontend; `null` without a usable address. */
export function zabbixDashboardUrl(endpoint: string | null | undefined, dashboardid: string | null): string | null {
  if (!endpoint || dashboardid === null || !/^[1-9][0-9]{0,19}$/.test(dashboardid)) return null;
  let url: URL;
  try {
    url = new URL(endpoint);
  } catch {
    return null;
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') return null;
  url.pathname = url.pathname.replace(/api_jsonrpc\.php$/, '').replace(/\/?$/, '/') + 'zabbix.php';
  url.search = `?action=dashboard.view&dashboardid=${dashboardid}`;
  url.hash = '';
  url.username = '';
  url.password = '';
  return url.toString();
}
