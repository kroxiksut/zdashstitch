import { apiFailure } from '../api';
import { CSRF_HEADER, loadCsrfToken } from '../session';
import type { OfflineDashboard, PageRole, PortablePageWidget } from './client';
import { portableWidgetTitle } from './client';
import type { PortableSourceEntry } from './PortableSourceSelect.svelte';
import type { ReviewHost } from './review-hosts';

type Address = Pick<PortableSourceEntry, 'page_index' | 'widget_index' | 'field_index'>;
type SourceKind = 'host' | 'metric' | 'lld';
type Source = { kind: SourceKind; key: string; entry: PortableSourceEntry; role: string; slot: string; address: Address };
type Mask = { kind: 'mask'; key: string; field: string; mask: string; role: string; address: Address };
export type BindingRow = Source | Mask;
type WidgetBindings = { id: string; title: string; rows: BindingRow[] };
type PageBindings = { id: string; name: string; widgets: WidgetBindings[] };
type Target = { slot_id: string; host: { hostid: string; host: string; name: string } };
type BaseRequest = Address & { revision: number };
type SourceRequest = BaseRequest & { hostid: string };
type PatternRequest = BaseRequest & { targets: Target[] };
export type Candidate = { itemid: string; name: string; key: string };
export type VisibleMatch = { hostid: string; host_name: string; itemid: string | null; item_name: string | null; selected: boolean };
type SourceReview = { fingerprint: string; candidates: Candidate[]; host?: ReviewHost };
type PatternReview = { fingerprint: string; visible_matches: VisibleMatch[] };
export type BindingReview =
  | { kind: 'source'; request: SourceRequest; review: SourceReview }
  | { kind: 'mask'; request: PatternRequest; review: PatternReview };
export type SavedBinding =
  | { kind: 'source'; review: SourceReview; hostid: string; itemid: string | null }
  | { kind: 'mask'; review: PatternReview };
export type BindingSelections = Record<string, string>;

export function bindingHasSelection(row: BindingRow, slots: readonly string[], selections: BindingSelections): boolean {
  const relevant = row.kind === 'mask' ? slots : [row.slot];
  return relevant.some(slot => bindingTargetKey(row.role, slot) in selections);
}

function addressKey({ page_index, widget_index, field_index }: Address): string {
  return `${page_index}:${widget_index}:${field_index}`;
}

export function bindingTargetKey(role: string, slot: string): string {
  return JSON.stringify([role, slot]);
}

function sourceKind(draft: OfflineDashboard, widget: PortablePageWidget, entry: PortableSourceEntry): SourceKind {
  if (widget.type === 'zabbix') {
    const field = widget.fields[entry.field_index] as { value?: { kind?: string } } | undefined;
    if (field?.value?.kind === 'host') return 'host';
    if (field?.value?.kind === 'lld_instance') return 'lld';
    return 'metric';
  }
  const projectRoles = draft.bundle.project.roles;
  const metric = widget.type === 'item_value' ? widget.metric : widget.series.flatMap(series => {
    const role = projectRoles[series.hosts.role];
    const count = series.hosts.selection === 'all' && role?.cardinality === 'many' ? role.slots?.length ?? 0 : 1;
    return Array.from({ length: count }, () => series.metric);
  })[entry.field_index];
  return metric && draft.bundle.catalogs[metric.catalog]?.metrics.some(
    catalogMetric => catalogMetric.id === metric.metric && catalogMetric.origin === 'lld_prototype'
  ) ? 'lld' : 'metric';
}

export function dashboardBindingGroups(draft: OfflineDashboard, entries: readonly PortableSourceEntry[]): PageBindings[] {
  const byWidget = new Map<string, PortableSourceEntry[]>();
  for (const entry of entries) {
    const key = `${entry.page_index}:${entry.widget_index}`;
    const group = byWidget.get(key);
    if (group) group.push(entry);
    else byWidget.set(key, [entry]);
  }
  return draft.bundle.project.root.pages.flatMap((page, page_index) => {
    const widgets = page.widgets.flatMap((widget, widget_index) => {
      const rows: BindingRow[] = (byWidget.get(`${page_index}:${widget_index}`) ?? []).map(entry => ({
        kind: sourceKind(draft, widget, entry), key: addressKey(entry), entry,
        role: entry.role, slot: entry.slot ?? 'target',
        address: { page_index, widget_index, field_index: entry.field_index }
      }));
      if (widget.type === 'zabbix') widget.fields.forEach((raw, field_index) => {
        const field = raw as { name?: unknown; value?: { kind?: string; value?: unknown; role?: unknown } };
        if (typeof field.name !== 'string' || field.value?.kind !== 'dynamic_pattern' ||
            typeof field.value.value !== 'string' || typeof field.value.role !== 'string') return;
        const address = { page_index, widget_index, field_index };
        rows.push({ kind: 'mask', key: addressKey(address), field: field.name, mask: field.value.value, role: field.value.role, address });
      });
      return rows.length ? [{ id: widget.id, title: portableWidgetTitle(widget), rows }] : [];
    });
    return widgets.length ? [{ id: page.id, name: page.name, widgets }] : [];
  });
}

export function bindingSlots(role: PageRole | undefined, count: number): readonly string[] {
  return role?.slots ?? (role?.cardinality === 'many'
    ? Array.from({ length: count }, (_, index) => `target-${index + 1}`)
    : ['target']);
}

export function bindingRequest(row: BindingRow, revision: number, slots: readonly string[], selections: BindingSelections):
  { kind: 'source'; request: SourceRequest } | { kind: 'mask'; request: PatternRequest } | null {
  const base = { ...row.address, revision };
  if (row.kind !== 'mask') {
    const hostid = selections[bindingTargetKey(row.role, row.slot)];
    return hostid ? { kind: 'source', request: { ...base, hostid } } : null;
  }
  const targets = slots.map(slot_id => ({ slot_id, host: { hostid: selections[bindingTargetKey(row.role, slot_id)], host: '', name: '' } }));
  if (!targets.length || targets.some(target => !target.host.hostid) ||
      new Set(targets.map(target => target.host.hostid)).size !== targets.length) return null;
  return { kind: 'mask', request: { ...base, targets } };
}

export function bindingDecision(binding: BindingReview): 'ready' | 'choice' | 'outside' | 'empty_mask' | 'unavailable' {
  if (binding.kind === 'mask') {
    if (!binding.review.visible_matches.length) return 'empty_mask';
    return binding.review.visible_matches.some(match => !match.selected) ? 'outside' : 'ready';
  }
  if (binding.review.host) return 'ready';
  if (binding.review.candidates.length === 0) return 'unavailable';
  return binding.review.candidates.length === 1 ? 'ready' : 'choice';
}

/** Reuse the address-bound local API for every row, including grouped actions. */
export class DashboardBindingClient {
  private readonly path: string;

  constructor(localId: string, private readonly signal: AbortSignal, private readonly fetcher: typeof fetch = fetch) {
    this.path = `/api/drafts/${encodeURIComponent(localId)}/portable-`;
  }

  async hosts(search: string): Promise<{ hosts: ReviewHost[]; truncated: boolean }> {
    const response = await this.fetcher(`${this.path}pattern-hosts?${new URLSearchParams({ search: search.trim() })}`, { signal: this.signal });
    if (!response.ok) throw await apiFailure(response);
    const result = await response.json();
    if (!Array.isArray(result?.hosts) || typeof result.truncated !== 'boolean') throw new Error();
    return result;
  }

  private async post(suffix: string, body: unknown): Promise<unknown> {
    const token = await loadCsrfToken((input, init) => this.fetcher(input, { ...init, signal: this.signal }));
    this.signal.throwIfAborted();
    const response = await this.fetcher(this.path + suffix, {
      method: 'POST', headers: { 'Content-Type': 'application/json', [CSRF_HEADER]: token },
      body: JSON.stringify(body), signal: this.signal
    });
    if (!response.ok) throw await apiFailure(response);
    return response.json();
  }

  async review(input: NonNullable<ReturnType<typeof bindingRequest>>): Promise<BindingReview> {
    if (input.kind === 'mask') {
      return { ...input, review: patternReview(await this.post('pattern-review', input.request)) };
    }
    return { ...input, review: sourceReview(await this.post('lld-review', input.request)) };
  }

  async reopen(row: BindingRow, revision: number,
    selection?: NonNullable<ReturnType<typeof bindingRequest>>): Promise<SavedBinding> {
    const body = { ...row.address, revision };
    let saved: SavedBinding;
    if (row.kind === 'mask') {
      saved = { kind: 'mask', review: patternReview(await this.post('pattern-reopen', body)) };
    } else {
      const result = await this.post('lld-reopen', body) as { review?: unknown; hostid?: string; itemid?: string | null } | null;
      if (!result || typeof result.hostid !== 'string' || (result.itemid !== null && typeof result.itemid !== 'string')) throw new Error();
      saved = { kind: 'source', review: sourceReview(result.review), hostid: result.hostid, itemid: result.itemid };
    }
    if (selection && (await this.review(selection)).review.fingerprint !== saved.review.fingerprint) throw new Error();
    return saved;
  }

  async confirm(binding: BindingReview, itemid = '', acknowledgeOutside = false): Promise<SavedBinding> {
    const decision = bindingDecision(binding);
    const body = { review: binding.request, fingerprint: binding.review.fingerprint };
    if (binding.kind === 'mask') {
      if (decision === 'outside' && !acknowledgeOutside) throw new Error();
      const review = patternReview(await this.post('pattern-confirm', { ...body, acknowledge_visible_outside: acknowledgeOutside }));
      return { kind: 'mask', review };
    }
    const selected = binding.review.host ? null : decision === 'ready' ? binding.review.candidates[0].itemid : itemid;
    if (decision === 'unavailable' || (selected !== null && !binding.review.candidates.some(candidate => candidate.itemid === selected))) throw new Error();
    const review = sourceReview(await this.post('lld-confirm', { ...body, itemid: selected }));
    return { kind: 'source', review, hostid: binding.request.hostid, itemid: selected };
  }
}

function sourceReview(raw: unknown): SourceReview {
  const result = raw as SourceReview | null;
  if (!result || typeof result.fingerprint !== 'string' || !result.fingerprint || !Array.isArray(result.candidates)) throw new Error();
  return result;
}

function patternReview(raw: unknown): PatternReview {
  const result = raw as PatternReview | null;
  if (!result || typeof result.fingerprint !== 'string' || !result.fingerprint || !Array.isArray(result.visible_matches)) throw new Error();
  return result;
}

/** Report each outcome. A failed address neither rolls back an earlier address nor approves a later one. */
export async function reviewBindingRows<T, R>(rows: readonly T[], current: () => boolean, run: (row: T) => Promise<R>,
  report: (row: T, outcome: { result: R } | { error: unknown }) => void): Promise<void> {
  for (const row of rows) {
    if (!current()) return;
    let outcome: { result: R } | { error: unknown };
    try { outcome = { result: await run(row) }; }
    catch (error) { outcome = { error }; }
    if (current()) report(row, outcome);
  }
}
