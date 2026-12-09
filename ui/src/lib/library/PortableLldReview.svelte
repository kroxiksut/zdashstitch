<script lang="ts">
  import { onDestroy } from 'svelte';
  import type { I18n } from '../i18n';
  import { apiFailure } from '../api';
  import { resolveText, type LocalizedText } from '../components';
  import { CSRF_HEADER, loadCsrfToken } from '../session';
  import type { ActiveConnection } from '../connections/client';
  import type { OfflinePage, OfflineDashboard } from './client';
  import { ReviewLifetime, rolesWithoutSlots, sourceReviewScope } from './review-connection';
  import { nextUncheckedSource, reviewNeedsAttention } from './review-progress';
  import { duplicateHostNames, ReviewHostHints, type ReviewHost } from './review-hosts';
  import { fetchForReview, lldReviewFailure, reviewRefreshFailure } from './review-error';
  import { ReviewSourceList } from './review-source-list';
  import PortableSourceSelect, { type PortableSourceEntry } from './PortableSourceSelect.svelte';
  let { i18n, draft, enabled, connection, onpending }: {
    i18n: I18n; draft: OfflinePage | OfflineDashboard; enabled: boolean; connection: ActiveConnection | null; onpending?: (pending: boolean) => void;
  } = $props();
  const connected = $derived(connection !== null);
  type Candidate = { itemid: string; name: string; key: string };
  type Review = { candidates: Candidate[]; fingerprint?: string; host?: ReviewHost };
  let entries = $state<PortableSourceEntry[]>([]);
  let selected = $state(0); let search = $state(''); let hosts = $state<ReviewHost[]>([]);
  const duplicateNames = $derived(duplicateHostNames(hosts));
  let hostid = $state(''); let itemid = $state(''); let review = $state<Review | null>(null);
  let truncated = $state(false); let confirmed = $state(false); let failure = $state<LocalizedText | null>(null); let busy = $state(false);
  let listFailed = $state(false); let listLoading = $state(false);
  let reopeningUncertain = $state(false);
  const missingSlots = $derived(rolesWithoutSlots(draft.bundle.project.roles));
  const pending = $derived(listFailed || listLoading || reviewNeedsAttention(busy, !!hostid, confirmed));
  $effect(() => { onpending?.(pending); });
  let checkedSources = $state<Set<number>>(new Set());
  const nextSource = $derived(nextUncheckedSource(entries.length, selected, checkedSources));
  const hintScope = $derived(sourceReviewScope(connection, draft.local_id, draft.revision, enabled));
  let hostHints = $state(new ReviewHostHints(''));
  const suggestedHost = $derived(!busy && !hostid && enabled && connected && entries[selected]
    ? hostHints.forSource(hintScope, draft.bundle.project.roles, entries[selected])
    : null);
  const suggestedHostName = $derived(suggestedHost && hosts.some((host) => host.name === suggestedHost.name && host.hostid !== suggestedHost.hostid)
    ? i18n.t('portable_lld.duplicate_host', { name: suggestedHost.name, id: suggestedHost.hostid })
    : suggestedHost?.name ?? null);
  const lifetime = new ReviewLifetime();
  const sourceList = new ReviewSourceList();
  onDestroy(() => { lifetime.dispose(); onpending?.(false); });
  $effect(() => {
    const {local_id, revision} = draft;
    const scope = hintScope;
    lifetime.invalidate();
    hostHints = new ReviewHostHints(scope);
    entries = []; selected = 0; hosts = []; hostid = ''; checkedSources = new Set(); clear(); listFailed = false; listLoading = false; failure = null; truncated = false; busy = false;
    if (enabled) void loadEntries(local_id, revision, scope);
    return () => sourceList.cancel();
  });
  async function loadEntries(id: string, revision: number, scope: string) {
    listLoading = true;
    const result = await sourceList.load(id, revision);
    if (scope !== hintScope || !enabled || result.status === 'superseded') return;
    listLoading = false;
    listFailed = result.status === 'failed';
    if (result.status === 'ready') entries = result.entries;
  }
  function retryEntries() {
    if (enabled && listFailed && !listLoading) void loadEntries(draft.local_id, draft.revision, hintScope);
  }
  function clear() { review = null; itemid = ''; confirmed = false; reopeningUncertain = false; }
  function forgetCurrent() { checkedSources = new Set([...checkedSources].filter((index) => index !== selected)); failure = null; clear(); }
  function changeSource(index: number): boolean {
    if (busy) return false;
    if (hostid && !confirmed && !window.confirm(i18n.t('portable_review.discard_unconfirmed'))) return false;
    lifetime.invalidate();
    selected = index; hostid = ''; failure = null; clear(); return true;
  }
  function changeHost(): void {
    const entry = entries[selected];
    if (entry) hostHints.edit(entry);
    lifetime.invalidate();
    forgetCurrent();
  }
  function useHostHint(): void {
    const host = suggestedHost;
    if (!host) return;
    if (!hosts.some((candidate) => candidate.hostid === host.hostid)) hosts = [...hosts, host];
    hostid = host.hostid;
    changeHost();
  }
  const path = (suffix: string) => `/api/drafts/${encodeURIComponent(draft.local_id)}/${suffix}`;
  function request() {
    const entry = entries[selected]; if (!entry) throw new Error();
    const {page_index, widget_index, field_index} = entry;
    return {revision: draft.revision, page_index, widget_index, field_index, hostid};
  }
  const isCurrent = (scope: string, epoch: number) => lifetime.currentScope(epoch, scope, hintScope) && enabled && connected;
  const readForReview: typeof fetch = (input, init) => fetchForReview(fetch, input, init);

  function refreshFailed(error: unknown, operation: 'search' | 'reopen'): void {
    const treatment = reviewRefreshFailure(error, confirmed || reopeningUncertain, operation);
    if (treatment === 'clear') {
      forgetCurrent();
    } else if (treatment === 'retry_reopen') {
      confirmed = false;
      reopeningUncertain = true;
    }
    failure = lldReviewFailure(error);
  }
  async function find() {
    if (!enabled || !connected || busy) return;
    if (hostid && !confirmed && !window.confirm(i18n.t('portable_review.discard_unconfirmed'))) return;
    const scope = hintScope; const epoch = lifetime.capture(); busy = true; failure = null;
    try { const response = await readForReview(`${path('portable-pattern-hosts')}?${new URLSearchParams({search: search.trim()})}`, {signal:lifetime.signal}); if (!response.ok) throw await apiFailure(response);
      const result = await response.json() as {hosts: typeof hosts; truncated: boolean}; if (!isCurrent(scope, epoch)) return;
      if (!Array.isArray(result?.hosts) || typeof result.truncated !== 'boolean') throw new Error();
      forgetCurrent(); hosts = result.hosts; truncated = result.truncated; hostid = '';
    } catch (error) { if (isCurrent(scope, epoch)) refreshFailed(error, 'search'); } finally { if (isCurrent(scope, epoch)) busy = false; }
  }
  async function send(confirm: boolean) {
    const entry = entries[selected];
    if (!enabled || !connected || busy || !hostid || !entry || (confirm && (!review?.fingerprint || confirmed || (!review.host && !itemid)))) return;
    const scope = hintScope;
    const epoch = lifetime.capture();
    const target = request();
    const host = hosts.find((candidate) => candidate.hostid === target.hostid);
    const body = confirm ? {review: target, itemid: review?.host ? null : itemid, fingerprint: review?.fingerprint} : target;
    const current = () => isCurrent(scope, epoch) && entries[selected] === entry && hostid === target.hostid;
    busy = true; failure = null;
    if (!confirm) forgetCurrent();
    try {
      const token = await loadCsrfToken(fetch);
      if (!current()) return;
      const response = await fetch(path(confirm ? 'portable-lld-confirm' : 'portable-lld-review'), {method:'POST', headers:{'Content-Type':'application/json',[CSRF_HEADER]:token},body:JSON.stringify(body),signal:lifetime.signal});
      if (!response.ok) throw await apiFailure(response); const result = await response.json() as Review; if (!current()) return;
      review = confirm ? { candidates: result.candidates, host: result.host } : result; confirmed = confirm;
      if (confirm) {
        checkedSources = new Set([...checkedSources, selected]);
        if (host) hostHints.remember(draft.bundle.project.roles, entry, host);
      }
    } catch (error) { if (current()) { clear(); failure = lldReviewFailure(error); } } finally { if (current()) busy = false; }
  }
  async function reopen() {
    if (!enabled || !connected || busy) return;
    if (hostid && !confirmed && !reopeningUncertain && !window.confirm(i18n.t('portable_review.discard_unconfirmed'))) return;
    const entry = entries[selected]; if (!entry) return;
    const revision = draft.revision; const scope = hintScope; const epoch = lifetime.capture(); busy = true; failure = null;
    try {
      const token = await loadCsrfToken(readForReview);
      if (!isCurrent(scope, epoch)) return;
      const {page_index, widget_index, field_index} = entry;
      const response = await readForReview(path('portable-lld-reopen'), {method:'POST', headers:{'Content-Type':'application/json',[CSRF_HEADER]:token}, body:JSON.stringify({revision, page_index, widget_index, field_index}),signal:lifetime.signal});
      if (!response.ok) throw await apiFailure(response);
      const result = await response.json() as {review: Review; hostid: string; itemid: string | null};
      if (!isCurrent(scope, epoch)) return;
      if (typeof result?.hostid !== 'string' || !result.hostid || !Array.isArray(result.review?.candidates) ||
          !result.review.fingerprint || (result.itemid !== null && typeof result.itemid !== 'string')) throw new Error();
      if (!hosts.some(host => host.hostid === result.hostid)) hosts = [...hosts, {hostid: result.hostid, name: result.review.host?.name ?? i18n.t('portable_lld.saved_host')}];
      hostid = result.hostid; review = { candidates: result.review.candidates, host: result.review.host }; itemid = result.itemid ?? ''; confirmed = true; reopeningUncertain = false;
      hostHints.edit(entry);
      checkedSources = new Set([...checkedSources, selected]);
    } catch (error) { if (isCurrent(scope, epoch)) refreshFailed(error, 'reopen'); } finally { if (isCurrent(scope, epoch)) busy = false; }
  }
</script>
{#if entries.length}
  <section aria-label={i18n.t('portable_lld.title')}>
    <h3>{i18n.t('portable_lld.title')}</h3><p>{i18n.t('portable_lld.help')}</p>
    {#if !connected}<p role="status">{i18n.t('portable_lld.connect_first')}</p>{/if}
    <p role="status">{i18n.t('portable_lld.progress', {count: checkedSources.size, total: entries.length})}</p>
    <PortableSourceSelect {i18n} {draft} {entries} {selected} {checkedSources} {suggestedHostName} onusehost={useHostHint} disabled={busy || !enabled} onchange={changeSource} />
    <button type="button" disabled={busy || !enabled || !connected} onclick={() => void reopen()}>{i18n.t('portable_lld.reopen')}</button>
    <label>{i18n.t('portable_review.search')} <input bind:value={search} maxlength="128" disabled={busy || !enabled} /></label>
    <button type="button" disabled={busy || !enabled || !connected} onclick={() => void find()}>{i18n.t('portable_review.find')}</button>
    {#if truncated}<p>{i18n.t('portable_review.truncated')}</p>{/if}
    <label>{i18n.t('portable_review.choose')} <select bind:value={hostid} disabled={busy || !enabled} onchange={changeHost}><option value="">{i18n.t('portable_review.choose')}</option>{#each hosts as host}<option value={host.hostid}>{duplicateNames.has(host.name) ? i18n.t('portable_lld.duplicate_host', {name: host.name, id: host.hostid}) : host.name}</option>{/each}</select></label>
    <button type="button" disabled={busy || !enabled || !connected || !hostid} onclick={() => void send(false)}>{i18n.t('portable_lld.find')}</button>
    {#if hostid && !confirmed}
      {#if !reopeningUncertain}<p role="status">{i18n.t('portable_review.unconfirmed')}</p>{/if}
      <button type="button" disabled={busy} onclick={() => { hostid = ''; changeHost(); }}>{i18n.t('portable_review.cancel_unconfirmed')}</button>
    {/if}
    {#if review}
      {#if review.host}
        <p>{duplicateNames.has(review.host.name) ? i18n.t('portable_lld.duplicate_host', {name: review.host.name, id: review.host.hostid}) : review.host.name}</p>
      {:else}
        <label>{i18n.t('portable_lld.candidate')} <select bind:value={itemid} disabled={busy || !enabled || confirmed || reopeningUncertain}><option value="">{i18n.t('portable_lld.choose')}</option>{#each review.candidates as candidate}<option value={candidate.itemid}>{candidate.name}: {candidate.key}</option>{/each}</select></label>
        {#if review.candidates.length === 0}<p>{i18n.t('portable_lld.empty')}</p>{/if}
      {/if}
      <button type="button" disabled={busy || !enabled || !connected || (!review.host && !itemid) || !review.fingerprint || confirmed} onclick={() => void send(true)}>{i18n.t('portable_lld.confirm')}</button>
      {#if reopeningUncertain}<p role="status">{i18n.t('portable_lld.reopen_retry_required')}</p>{/if}
      {#if confirmed}
        <p role="status">{i18n.t('portable_lld.confirmed')}</p>
        {#if nextSource !== null}<button type="button" disabled={busy || !enabled} onclick={() => changeSource(nextSource)}>{i18n.t('portable_lld.next_source')}</button>{/if}
      {/if}
    {/if}
    {#if failure}<p role="alert">{resolveText(i18n, failure)}</p>{/if}
  </section>
{/if}
{#if listFailed}
  <div role="alert">
    <p>{i18n.t('portable_lld.sources_failed')}</p>
    {#if missingSlots.length}
      <p>{i18n.t('portable_lld.missing_slots')}</p>
      <ul>{#each missingSlots as role (role)}<li><bdi>{role}</bdi></li>{/each}</ul>
    {/if}
  </div>
  <button type="button" disabled={!enabled || listLoading} onclick={retryEntries}>{i18n.t('portable_lld.retry_sources')}</button>
{/if}
