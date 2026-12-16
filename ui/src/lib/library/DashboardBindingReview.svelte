<script lang="ts">
  import { onDestroy } from 'svelte';
  import { ApiFailure } from '../api';
  import { resolveText, type LocalizedText } from '../components';
  import type { ActiveConnection } from '../connections/client';
  import type { I18n, MessageId } from '../i18n';
  import type { OfflineDashboard } from './client';
  import { bindingDecision, bindingHasSelection, bindingRequest, bindingSlots, bindingTargetKey, DashboardBindingClient,
    dashboardBindingGroups, reviewBindingRows, type BindingReview, type BindingRow,
    type BindingSelections, type SavedBinding, type VisibleMatch } from './portable-binding-review';
  import { portableSourceLabel, type PortableSourceEntry } from './PortableSourceSelect.svelte';
  import { rolesWithoutSlots, sourceReviewScope } from './review-connection';
  import { lldReviewFailure, patternReviewFailure } from './review-error';
  import { duplicateHostNames, type ReviewHost } from './review-hosts';
  import { ReviewSourceList } from './review-source-list';

  let { i18n, draft, enabled, connection, onpending, onedit }: {
    i18n: I18n; draft: OfflineDashboard; enabled: boolean; connection: ActiveConnection | null;
    onpending: (pending: boolean) => void; onedit: () => void;
  } = $props();

  type State =
    | { kind: 'queued' }
    | { kind: 'reviewed'; value: BindingReview }
    | { kind: 'saved'; value: SavedBinding }
    | { kind: 'failed'; message: LocalizedText };
  const kindLabels: Record<BindingRow['kind'], MessageId> = {
    host: 'binding_review.host', metric: 'binding_review.metric', lld: 'binding_review.lld', mask: 'binding_review.mask'
  };
  let entries = $state<PortableSourceEntry[]>([]);
  let rowsState = $state<Record<string, State>>({});
  let selections = $state<BindingSelections>({});
  let counts = $state<Record<string, number>>({});
  let choices = $state<Record<string, string>>({});
  let acknowledged = $state<Record<string, boolean>>({});
  let hosts = $state<ReviewHost[]>([]);
  let search = $state('');
  let truncated = $state(false);
  let searchFailed = $state(false);
  let loading = $state(false);
  let listFailed = $state(false);
  let busy = $state(false);
  let scope = $derived(sourceReviewScope(connection, draft.local_id, draft.revision, enabled));
  const pages = $derived(dashboardBindingGroups(draft, entries));
  const rows = $derived(pages.flatMap(page => page.widgets.flatMap(widget => widget.rows)));
  const roles = $derived(draft.bundle.project.roles);
  const roleIds = $derived([...new Set(rows.map(row => row.role))]);
  const duplicateNames = $derived(duplicateHostNames(hosts));
  const savedCount = $derived(rows.filter(row => rowsState[row.key]?.kind === 'saved').length);
  const readyRows = $derived(rows.filter(row => {
    const state = rowsState[row.key];
    return state?.kind === 'reviewed' && bindingDecision(state.value) === 'ready';
  }));
  const pending = $derived(loading || listFailed || busy ||
    Object.values(rowsState).some(state => state.kind !== 'saved'));
  $effect(() => { onpending(pending); });
  const sourceList = new ReviewSourceList();
  let operation: AbortController | null = null;
  onDestroy(() => {
    operation?.abort();
    sourceList.cancel();
    onpending(false);
  });
  $effect(() => {
    const requested = scope;
    operation?.abort();
    rowsState = {}; selections = {}; counts = {}; choices = {}; acknowledged = {};
    entries = []; hosts = []; truncated = false; searchFailed = false; listFailed = false; busy = false; loading = false;
    if (enabled) void loadEntries(requested);
    return () => sourceList.cancel();
  });

  async function loadEntries(requested: string) {
    loading = true;
    const result = await sourceList.load(draft.local_id, draft.revision);
    if (requested !== scope || result.status === 'superseded') return;
    loading = false;
    listFailed = result.status === 'failed';
    if (result.status === 'ready') entries = result.entries;
  }

  function slots(role: string): readonly string[] {
    return bindingSlots(roles[role], counts[role] ?? 1);
  }

  function roleChanged(role: string, slot?: string): void {
    onedit();
    for (const row of rows) {
      if (row.role !== role || (slot !== undefined && row.kind !== 'mask' && row.slot !== slot)) continue;
      rowsState[row.key] = { kind: 'queued' };
      delete choices[row.key];
      delete acknowledged[row.key];
    }
  }

  function clearSelections(): void {
    onedit();
    selections = {}; counts = {}; choices = {}; acknowledged = {};
    rowsState = Object.fromEntries(Object.entries(rowsState).filter(([, state]) => state.kind === 'saved'));
  }

  function input(row: BindingRow) {
    const request = bindingRequest(row, draft.revision, slots(row.role), selections);
    const saved = rowsState[row.key];
    if (request || row.kind === 'mask' || saved?.kind !== 'saved' || saved.value.kind !== 'source') return request;
    return bindingRequest(row, draft.revision, slots(row.role),
      { ...selections, [bindingTargetKey(row.role, row.slot)]: saved.value.hostid });
  }

  function operationForScope() {
    const controller = new AbortController();
    const requested = scope;
    operation = controller;
    busy = true;
    return {
      client: new DashboardBindingClient(draft.local_id, controller.signal),
      current: () => !controller.signal.aborted && scope === requested,
      finish() {
        if (operation === controller) {
          operation = null;
          busy = false;
        }
      }
    };
  }

  async function findHosts() {
    if (!enabled || !connection || busy) return;
    const { client, current, finish } = operationForScope();
    searchFailed = false;
    try {
      const result = await client.hosts(search);
      if (!current()) return;
      const keep = new Set(Object.values(selections));
      const next = new Map(hosts.filter(host => keep.has(host.hostid)).map(host => [host.hostid, host]));
      for (const host of result.hosts) next.set(host.hostid, host);
      hosts = [...next.values()];
      truncated = result.truncated;
    } catch { if (current()) searchFailed = true; }
    finally { finish(); }
  }

  function failure(row: BindingRow, error: unknown): State {
    const code = error instanceof ApiFailure ? error.response?.code : undefined;
    const message = code === 'workcopy_revision_conflict'
      ? { id: 'binding_review.revision_changed' as const }
      : row.kind === 'mask' ? patternReviewFailure(error) : lldReviewFailure(error);
    return { kind: 'failed', message };
  }

  async function checkRows(only?: BindingRow) {
    if (!enabled || !connection || busy) return;
    const jobs = (only ? [only] : rows).flatMap(row => {
      const request = input(row);
      return request && (only || rowsState[row.key]?.kind !== 'saved') ? [{ row, request }] : [];
    });
    if (!jobs.length) return;
    onedit();
    const { client, current, finish } = operationForScope();
    try {
      await reviewBindingRows(jobs, current, ({ request }) => client.review(request), ({ row }, outcome) => {
        delete choices[row.key];
        delete acknowledged[row.key];
        rowsState[row.key] = 'result' in outcome ? { kind: 'reviewed', value: outcome.result } : failure(row, outcome.error);
      });
    } finally { finish(); }
  }

  async function reopenRows(targetRows: readonly BindingRow[]) {
    if (!enabled || !connection || busy || !targetRows.length) return;
    const revision = draft.revision;
    const jobs = targetRows.flatMap(row => {
      const roleSlots = slots(row.role);
      const selection = bindingRequest(row, revision, roleSlots, selections);
      const targetEdited = bindingHasSelection(row, roleSlots, selections) ||
        (row.kind === 'mask' && Object.hasOwn(counts, row.role));
      return selection || !targetEdited ? [{ row, selection }] : [];
    });
    if (!jobs.length) return;
    const { client, current, finish } = operationForScope();
    onedit();
    try {
      await reviewBindingRows(jobs, current, ({ row, selection }) => client.reopen(row, revision, selection ?? undefined), ({ row }, outcome) => {
        rowsState[row.key] = 'result' in outcome ? { kind: 'saved', value: outcome.result } : failure(row, outcome.error);
      });
    } finally { finish(); }
  }

  async function confirmRows(selected: readonly BindingRow[], allowIndividual = false) {
    if (!enabled || !connection || busy) return;
    const jobs = selected.flatMap(row => {
      const state = rowsState[row.key];
      if (state?.kind !== 'reviewed') return [];
      const decision = bindingDecision(state.value);
      const itemid = choices[row.key];
      const acknowledge = acknowledged[row.key] === true;
      return (decision === 'ready' || (allowIndividual && (decision === 'empty_mask' ||
        (decision === 'choice' && itemid) || (decision === 'outside' && acknowledge))))
        ? [{ row, binding: state.value, itemid, acknowledge }] : [];
    });
    if (!jobs.length) return;
    const { client, current, finish } = operationForScope();
    onedit();
    try {
      await reviewBindingRows(jobs, current, job => client.confirm(job.binding, job.itemid, job.acknowledge), ({ row }, outcome) => {
        rowsState[row.key] = 'result' in outcome ? { kind: 'saved', value: outcome.result } : failure(row, outcome.error);
      });
    } finally { finish(); }
  }

  function hostName(host: ReviewHost): string {
    return duplicateNames.has(host.name) ? i18n.t('portable_lld.duplicate_host', { name: host.name, id: host.hostid }) : host.name;
  }
</script>

{#snippet matches(rows: VisibleMatch[])}
  <ul>
    {#each rows as match (`${match.hostid}:${match.itemid ?? ''}`)}
      <li><bdi>{match.host_name}</bdi>{#if match.item_name} · <bdi>{match.item_name}</bdi>{/if}</li>
    {/each}
  </ul>
{/snippet}

{#snippet visibleMatches(rows: VisibleMatch[])}
  {@const selected = rows.filter(match => match.selected)}
  {@const outside = rows.filter(match => !match.selected)}
  <div>
    <p>{i18n.t('portable_review.selected_matches', { count: selected.length })}</p>
    {#if selected.length}{@render matches(selected)}{/if}
    {#if outside.length}
      <p class="outside"><strong>{i18n.t('portable_review.outside')}</strong></p>
      {@render matches(outside)}
    {/if}
  </div>
{/snippet}

{#if loading}<p role="status">{i18n.t('common.state.loading')}</p>{/if}
{#if listFailed}
  <div role="alert">
    <p>{i18n.t('portable_lld.sources_failed')}</p>
    {#if rolesWithoutSlots(roles).length}
      <p>{i18n.t('portable_lld.missing_slots')}</p>
      <ul>{#each rolesWithoutSlots(roles) as role (role)}<li><bdi>{role}</bdi></li>{/each}</ul>
    {/if}
  </div>
  <button type="button" disabled={!enabled || loading} onclick={() => void loadEntries(scope)}>{i18n.t('portable_lld.retry_sources')}</button>
{/if}
{#if rows.length}
  <section class="bindings" aria-label={i18n.t('portable_lld.title')}>
    <h3>{i18n.t('portable_lld.title')}</h3>
    {#if !connection}<p role="status">{i18n.t('portable_lld.connect_first')}</p>{/if}
    <p role="status">{i18n.t('portable_lld.progress', { count: savedCount, total: rows.length })}</p>
    <fieldset disabled={!enabled || !connection || busy || loading || listFailed}>
      <legend>{i18n.t('binding_review.targets')}</legend>
      <div class="actions">
        <label>{i18n.t('portable_review.search')} <input type="search" bind:value={search} maxlength="128" /></label>
        <button type="button" onclick={findHosts}>{i18n.t('portable_review.find')}</button>
      </div>
      {#if truncated}<p role="status">{i18n.t('portable_review.truncated')}</p>{/if}
      {#if searchFailed}<p role="alert">{i18n.t('portable_lld.failed')}</p>{/if}
      {#each roleIds as role (role)}
        {@const assigned = slots(role).map(slot => selections[bindingTargetKey(role, slot)]).filter(Boolean)}
        <fieldset class="role-targets">
          <legend><bdi>{role}</bdi></legend>
          {#if roles[role]?.cardinality === 'many' && !roles[role]?.slots}
            <label>{i18n.t('portable_review.target_count')}
              <select value={counts[role] ?? 1} onchange={(event) => {
                for (const slot of slots(role)) delete selections[bindingTargetKey(role, slot)];
                counts[role] = Number(event.currentTarget.value);
                roleChanged(role);
              }}>
                {#each [1, 2, 3] as count (count)}<option value={count}>{count}</option>{/each}
              </select>
            </label>
          {/if}
          {#each slots(role) as slot, index (slot)}
            {@const key = bindingTargetKey(role, slot)}
            <label>{roles[role]?.slots?.length ? slot : i18n.t('portable_review.target_slot', { number: index + 1 })}
              <select value={selections[key] ?? ''} onchange={(event) => {
                selections[key] = event.currentTarget.value;
                roleChanged(role, slot);
              }}>
                <option value="">{i18n.t('portable_review.choose')}</option>
                {#each hosts as host (host.hostid)}<option value={host.hostid}>{hostName(host)}</option>{/each}
              </select>
            </label>
          {/each}
          {#if assigned.length > new Set(assigned).size}<p role="status">{i18n.t('portable_review.duplicate_target')}</p>{/if}
        </fieldset>
      {/each}
      <div class="actions">
        <button type="button" disabled={!rows.some(row => rowsState[row.key]?.kind !== 'saved' && input(row))} onclick={() => checkRows()}>{i18n.t('binding_review.check')}</button>
        <button type="button" onclick={() => reopenRows(rows)}>{i18n.t('binding_review.reopen')}</button>
        {#if Object.keys(selections).length || Object.values(rowsState).some(state => state.kind !== 'saved')}
          <button type="button" onclick={clearSelections}>{i18n.t('binding_review.clear_selections')}</button>
        {/if}
        {#if readyRows.length}
          <button type="button" onclick={() => confirmRows(readyRows)}>{i18n.t('binding_review.confirm_ready', { count: readyRows.length })}</button>
        {/if}
      </div>
    </fieldset>
    {#if busy}<p role="status">{i18n.t('common.state.loading')}</p>{/if}
    {#each pages as page, index (page.id)}
      <section>
        <h4><bdi>{page.name || i18n.t('object.page.unnamed', { number: index + 1 })}</bdi></h4>
        {#each page.widgets as widget (widget.id)}
          <section class="widget">
            <h5><bdi>{widget.title}</bdi></h5>
            {#each widget.rows as row (row.key)}
              {@const state = rowsState[row.key]}
              <div class="binding">
                <p>
                  <strong>{i18n.t(kindLabels[row.kind])}</strong>
                  {#if row.kind === 'mask'}
                    · <bdi>{row.field}</bdi> · <bdi>{row.mask}</bdi> · <bdi>{row.role}</bdi>
                  {:else}
                    · <bdi>{portableSourceLabel(i18n, draft, row.entry)}</bdi>
                  {/if}
                </p>
                {#if row.kind === 'mask' && (row.field === 'or.0.hosts.0' || row.field === 'or.0.items.0')}
                  <p>{i18n.t('portable_review.graph_override_scope')}</p>
                {:else if row.kind === 'mask' && row.field === 'problemhosts.0'}
                  <p>{i18n.t('portable_review.graph_problems_scope')}</p>
                {/if}
                {#if state?.kind === 'saved'}
                  <p class="saved">{i18n.t('binding_review.saved')}</p>
                  {#if state.value.kind === 'mask'}
                    {@render visibleMatches(state.value.review.visible_matches)}
                  {:else}
                    {@const value = state.value}
                    {@const candidate = value.review.candidates.find(candidate => candidate.itemid === value.itemid)}
                    {@const host = value.review.host ?? hosts.find(host => host.hostid === value.hostid)}
                    <p><bdi>{host ? hostName(host) : i18n.t('binding_review.host_id', { id: value.hostid })}</bdi>
                      {#if candidate} · <bdi>{candidate.name}</bdi> · <bdi>{candidate.key}</bdi>{/if}
                    </p>
                  {/if}
                {:else if state?.kind === 'failed'}
                  <p role="status">{resolveText(i18n, state.message)}</p>
                {:else if state?.kind === 'reviewed'}
                  {@const decision = bindingDecision(state.value)}
                  {@const binding = state.value}
                  {#if binding.kind === 'mask'}
                    {@render visibleMatches(binding.review.visible_matches)}
                    {#if decision === 'outside'}
                      {#if row.kind === 'mask' && /^ds\.\d+\.hosts\./.test(row.field)}
                        <p>{i18n.t('portable_review.host_outside_scope')}</p>
                      {/if}
                      <label><input type="checkbox" bind:checked={acknowledged[row.key]} disabled={!enabled || busy} />{i18n.t('portable_review.acknowledge_outside')}</label>
                      <button type="button" disabled={!enabled || busy || !acknowledged[row.key]} onclick={() => confirmRows([row], true)}>{i18n.t('portable_review.confirm')}</button>
                    {:else if decision === 'empty_mask'}
                      <p role="status">{i18n.t('binding_review.empty_mask')}</p>
                      <button type="button" disabled={!enabled || busy} onclick={() => confirmRows([row], true)}>{i18n.t('portable_review.confirm')}</button>
                    {/if}
                  {:else}
                    {@const host = binding.review.host ?? hosts.find(host => host.hostid === binding.request.hostid)}
                    {#if host}<p><bdi>{hostName(host)}</bdi></p>{/if}
                    {#if decision === 'unavailable'}
                      <p role="status">{i18n.t('portable_lld.empty')}</p>
                    {:else if decision === 'choice'}
                      <p>{i18n.t('binding_review.choice_required')}</p>
                      <label>{i18n.t('portable_lld.candidate')}
                        <select bind:value={choices[row.key]} disabled={!enabled || busy}>
                          <option value="">{i18n.t('portable_lld.choose')}</option>
                          {#each binding.review.candidates as candidate (candidate.itemid)}
                            <option value={candidate.itemid}>{candidate.name} · {candidate.key}</option>
                          {/each}
                        </select>
                      </label>
                      <button type="button" disabled={!enabled || busy || !choices[row.key]} onclick={() => confirmRows([row], true)}>{i18n.t('portable_lld.confirm')}</button>
                    {:else if binding.review.candidates[0]}
                      <p><bdi>{binding.review.candidates[0].name}</bdi> · <bdi>{binding.review.candidates[0].key}</bdi></p>
                    {/if}
                  {/if}
                  {#if decision === 'ready'}<p>{i18n.t('binding_review.ready')}</p>{/if}
                {:else}
                  <p>{i18n.t('binding_review.unchecked')}</p>
                {/if}
                <div class="actions">
                  {#if state?.kind !== 'saved'}
                    <button type="button" disabled={!enabled || !connection || busy || loading || listFailed} onclick={() => reopenRows([row])}>{i18n.t('portable_lld.reopen')}</button>
                  {:else if input(row)}
                    <button type="button" disabled={!enabled || !connection || busy || loading || listFailed} onclick={() => checkRows(row)}>{i18n.t('binding_review.review_again')}</button>
                  {/if}
                </div>
              </div>
            {/each}
          </section>
        {/each}
      </section>
    {/each}
  </section>
{/if}

<style>
  .bindings, .widget { display: grid; gap: var(--space-2); }
  .widget, fieldset {
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-panel);
    min-width: 0;
    padding: var(--space-3);
  }
  .widget p, .widget h5 { margin: 0; overflow-wrap: anywhere; }
  .binding { display: grid; gap: var(--space-2); border-top: 1px solid var(--border-subtle); padding-top: var(--space-2); }
  .binding button { justify-self: start; }
  .actions, .role-targets { display: flex; flex-wrap: wrap; gap: var(--space-2); align-items: end; }
  .role-targets { margin-block: var(--space-2); }
</style>
