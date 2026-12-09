<script lang="ts">
  import { onDestroy } from 'svelte';
  import type { I18n } from '../i18n';
  import { apiFailure } from '../api';
  import { resolveText, type LocalizedText } from '../components';
  import { CSRF_HEADER, loadCsrfToken } from '../session';
  import type { OfflinePage, OfflineDashboard, PortablePageWidget } from './client';
  import type { ActiveConnection } from '../connections/client';
  import { ReviewLifetime, sourceReviewScope } from './review-connection';
  import { duplicateHostNames } from './review-hosts';
  import { patternReviewFailure } from './review-error';
  import { reviewNeedsAttention } from './review-progress';

  let { i18n, draft, enabled, connection, onpending }: { i18n: I18n; draft: OfflinePage | OfflineDashboard; enabled: boolean; connection: ActiveConnection | null; onpending?: (pending: boolean) => void } = $props();
  const connected = $derived(connection !== null);
  const scope = $derived(sourceReviewScope(connection, draft.local_id, draft.revision, enabled));
  type Pattern = { page: number; widget: number; field: number; name: string; key: string; mask: string; role: string };
  type Host = { hostid: string; name: string };
  type VisibleMatch = { hostid: string; host_name: string; itemid: string | null; item_name: string | null; selected: boolean };
  type Review = { fingerprint: string; visible_matches: VisibleMatch[] };
  let patterns = $derived.by(() => {
    const root = draft.bundle.project.root;
    const pages = 'pages' in root ? root.pages : [root];
    const result: Pattern[] = [];
    pages.forEach((page, pi) => page.widgets.forEach((widget: PortablePageWidget, wi) => {
      if (widget.type !== 'zabbix') return;
      widget.fields.forEach((raw, fi) => {
        const field = raw as { name?: unknown; value?: { kind?: unknown; value?: unknown; role?: unknown } };
        if (typeof field.name === 'string' && field.value?.kind === 'dynamic_pattern' && typeof field.value.value === 'string' && typeof field.value.role === 'string')
          result.push({ page: pi, widget: wi, field: fi, name: `${page.name} / ${widget.name} / ${field.name}`, key: field.name, mask: field.value.value, role: field.value.role });
      });
    }));
    return result;
  });
  let selected = $state(0);
  let search = $state('');
  let hosts = $state<Host[]>([]);
  const duplicateNames = $derived(duplicateHostNames(hosts));
  let selections = $state<Record<string, string>>({});
  let targetCount = $state(1);
  let truncated = $state(false);
  let review = $state<Review | null>(null);
  let acknowledgeOutside = $state(false);
  let selectedMatches = $derived(review?.visible_matches.filter(match => match.selected) ?? []);
  let outsideMatches = $derived(review?.visible_matches.filter(match => !match.selected) ?? []);
  let hasOutside = $derived(outsideMatches.length > 0);
  let confirmed = $state(false);
  let busy = $state(false);
  let failure = $state<LocalizedText | null>(null);
  const pending = $derived(reviewNeedsAttention(busy, Object.values(selections).some(Boolean), confirmed));
  $effect(() => { onpending?.(pending); });
  const lifetime = new ReviewLifetime();
  onDestroy(() => { lifetime.dispose(); onpending?.(false); });
  const isCurrent = (requested: string, epoch: number) => lifetime.currentScope(epoch, requested, scope);
  let pattern = $derived(patterns[selected]);
  let role = $derived(pattern ? draft.bundle.project.roles[pattern.role] : undefined);
  let flexibleTargets = $derived(role?.cardinality === 'many' && role.slots === undefined);
  let slots = $derived(role?.slots?.length ? role.slots
    : flexibleTargets ? Array.from({ length: targetCount }, (_, index) => `target-${index + 1}`) : ['target']);
  let selectedIds = $derived(slots.map(slot => selections[slot]).filter(Boolean));
  let duplicateTargets = $derived(new Set(selectedIds).size !== selectedIds.length);
  let hostMaskOutside = $derived(hasOutside && pattern?.name.split('.').at(-2) === 'hosts');
  let checkedScope = '';
  $effect(() => {
    if (checkedScope === scope) return;
    checkedScope = scope;
    lifetime.invalidate();
    busy = false;
    selected = 0;
    targetCount = 1;
    hosts = [];
    selections = {};
    truncated = false;
    failure = null;
    clearReview();
  });
  const path = (action: string) => `/api/drafts/${encodeURIComponent(draft.local_id)}/portable-pattern-${action}`;
  function clearReview() { review = null; confirmed = false; acknowledgeOutside = false; }
  async function findHosts() {
    if (!enabled || !connected || busy) return;
    const requested = scope;
    const epoch = lifetime.capture();
    busy = true; failure = null; clearReview();
    try {
      const response = await fetch(`${path('hosts')}?${new URLSearchParams({ search: search.trim() })}`, {signal:lifetime.signal});
      if (!response.ok) throw await apiFailure(response);
      const result = await response.json() as { hosts: Host[]; truncated: boolean };
      if (!isCurrent(requested, epoch)) return;
      const retained = new Set(Object.values(selections));
      const options = new Map(hosts.filter(host => retained.has(host.hostid)).map(host => [host.hostid, host]));
      for (const host of result.hosts) options.set(host.hostid, host);
      hosts = [...options.values()];
      truncated = result.truncated;
    } catch (error) { if (isCurrent(requested, epoch)) failure = patternReviewFailure(error); } finally { if (isCurrent(requested, epoch)) busy = false; }
  }
  function changePattern(input: HTMLSelectElement): void {
    const next = Number(input.value);
    if (Object.values(selections).some(Boolean) && !confirmed && !window.confirm(i18n.t('portable_review.discard_unconfirmed'))) {
      input.value = String(selected); return;
    }
    const sameRole = pattern?.role === patterns[next]?.role;
    const reuse = confirmed && sameRole;
    selected = next;
    if (!sameRole) targetCount = 1;
    if (!reuse) selections = {};
    failure = null;
    clearReview();
  }
  function changeTargetCount(input: HTMLSelectElement): void {
    if (Object.values(selections).some(Boolean) && !confirmed && !window.confirm(i18n.t('portable_review.discard_unconfirmed'))) {
      input.value = String(targetCount);
      return;
    }
    targetCount = Number(input.value);
    selections = {};
    failure = null;
    clearReview();
  }
  function request() {
    if (!pattern) throw new Error();
    return { revision: draft.revision, page_index: pattern.page, widget_index: pattern.widget, field_index: pattern.field,
      targets: slots.map(slot_id => ({ slot_id, host: { hostid: selections[slot_id], host: '', name: '' } })) };
  }
  async function send(confirm: boolean) {
    if (!enabled || !connected || busy || duplicateTargets || selectedIds.length !== slots.length) return;
    if (confirm && (!review || (hasOutside && !acknowledgeOutside))) return;
    const requested = scope;
    const epoch = lifetime.capture();
    const endpoint = path(confirm ? 'confirm' : 'review');
    if (!confirm) clearReview();
    busy = true; failure = null;
    try {
      const body = confirm ? { review: request(), fingerprint: review?.fingerprint,
        acknowledge_visible_outside: acknowledgeOutside } : request();
      const token = await loadCsrfToken(fetch);
      if (!isCurrent(requested, epoch)) return;
      const response = await fetch(endpoint, { method: 'POST', headers: { 'Content-Type': 'application/json', [CSRF_HEADER]: token }, body: JSON.stringify(body), signal:lifetime.signal });
      if (!response.ok) throw await apiFailure(response);
      const result = await response.json() as Review;
      if (!isCurrent(requested, epoch)) return;
      review = result;
      confirmed = confirm;
    } catch (error) { if (isCurrent(requested, epoch)) { clearReview(); failure = patternReviewFailure(error); } } finally { if (isCurrent(requested, epoch)) busy = false; }
  }
</script>

{#snippet matches(rows: VisibleMatch[])}
  <ul>
    {#each rows as match (`${match.hostid}:${match.itemid ?? ''}`)}
      <li>{match.host_name}{#if match.item_name} · {match.item_name}{/if}</li>
    {/each}
  </ul>
{/snippet}

{#if patterns.length}
  <section aria-label={i18n.t('portable_review.title')}>
    <h3>{i18n.t('portable_review.title')}</h3>
    <p>{i18n.t('portable_review.help')}</p>
    {#if !connected}<p role="status">{i18n.t('portable_lld.connect_first')}</p>{/if}
    <label>{i18n.t('portable_review.pattern')}
      <select value={selected} disabled={busy || !enabled} onchange={(event) => changePattern(event.currentTarget)}>
        {#each patterns as entry, index}<option value={index}>{entry.name}: {entry.mask}</option>{/each}
      </select>
    </label>
    {#if pattern?.key === 'or.0.hosts.0' || pattern?.key === 'or.0.items.0'}
      <p>{i18n.t('portable_review.graph_override_scope')}</p>
    {:else if pattern?.key === 'problemhosts.0'}
      <p>{i18n.t('portable_review.graph_problems_scope')}</p>
    {/if}
    <label>{i18n.t('portable_review.search')} <input bind:value={search} maxlength="128" disabled={busy || !enabled} /></label>
    <button type="button" disabled={!enabled || !connected || busy} onclick={() => void findHosts()}>{i18n.t('portable_review.find')}</button>
    {#if truncated}<p role="status">{i18n.t('portable_review.truncated')}</p>{/if}
    {#if flexibleTargets}
      <label>{i18n.t('portable_review.target_count')}
        <select value={targetCount} disabled={busy || !enabled} onchange={(event) => changeTargetCount(event.currentTarget)}>
          {#each [1, 2, 3] as count}<option value={count}>{count}</option>{/each}
        </select>
      </label>
    {/if}
    {#each slots as slot, index (slot)}
      <label>{flexibleTargets ? i18n.t('portable_review.target_slot', { number: index + 1 }) : slot}
        <select disabled={busy || !enabled} value={selections[slot] ?? ''} onchange={(event) => { selections = { ...selections, [slot]: event.currentTarget.value }; failure = null; clearReview(); }}>
          <option value="">{i18n.t('portable_review.choose')}</option>
          {#each hosts as host}<option value={host.hostid}>{duplicateNames.has(host.name) ? i18n.t('portable_lld.duplicate_host', {name: host.name, id: host.hostid}) : host.name}</option>{/each}
        </select>
      </label>
    {/each}
    {#if duplicateTargets}<p role="status">{i18n.t('portable_review.duplicate_target')}</p>{/if}
    <button type="button" disabled={!enabled || !connected || busy || duplicateTargets || selectedIds.length !== slots.length} onclick={() => void send(false)}>{i18n.t('portable_review.preview')}</button>
    {#if Object.values(selections).some(Boolean) && !confirmed}<p role="status">{i18n.t('portable_review.unconfirmed')}</p><button type="button" disabled={busy} onclick={() => { selections = {}; failure = null; clearReview(); }}>{i18n.t('portable_review.cancel_unconfirmed')}</button>{/if}
    {#if review}
      <p role="status">{i18n.t('portable_review.matches', { count: review.visible_matches.length })}</p>
      <h4>{i18n.t('portable_review.selected_matches', { count: selectedMatches.length })}</h4>
      {#if selectedMatches.length}{@render matches(selectedMatches)}{/if}
      {#if hasOutside}
        <h4>{i18n.t('portable_review.outside')}</h4>
        {@render matches(outsideMatches)}
        {#if hostMaskOutside}<p>{i18n.t('portable_review.host_outside_scope')}</p>{/if}
        <label><input type="checkbox" bind:checked={acknowledgeOutside} disabled={!enabled || busy || confirmed} />
          {i18n.t('portable_review.acknowledge_outside')}
        </label>
      {/if}
      <button type="button" disabled={!enabled || !connected || busy || confirmed || (hasOutside && !acknowledgeOutside)} onclick={() => void send(true)}>{i18n.t('portable_review.confirm')}</button>
      {#if confirmed}<p role="status">{i18n.t('portable_review.confirmed')}</p>{/if}
    {/if}
    {#if failure}<p role="alert">{resolveText(i18n, failure)}</p>{/if}
  </section>
{/if}
