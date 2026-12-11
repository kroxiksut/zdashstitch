<script lang="ts">
  import { tick } from 'svelte';
  import { ApiFailure } from '../api';
  import { Dialog } from '../components';
  import type { I18n, MessageId } from '../i18n';
  import { portableWidgetTitle } from './client';
  import type { createCatalogClient, OfflinePage, RoleGrowthPreview, RoleGrowthRequest } from './client';

  let { i18n, client, page, disabled, selectedWidgetIds, onpending, onupdated, onrefused }: {
    i18n: I18n;
    client: Pick<ReturnType<typeof createCatalogClient>, 'growRole' | 'page'>;
    page: OfflinePage;
    disabled: boolean;
    selectedWidgetIds: string[];
    onpending: (pending: boolean) => void;
    onupdated: (page: OfflinePage) => void;
    onrefused: (code: string) => void;
  } = $props();

  const roles = $derived(Object.entries(page.bundle.project.roles).filter(([, role]) =>
    role.cardinality === 'many' && (role.slots?.length ?? 0) > 0));
  let open = $state(false);
  let busy = $state(false);
  let role = $state('');
  let scope = $state<'shared' | 'separate' | 'linked_period'>('shared');
  let graph = $state('');
  let consumerHost = $state('');
  const graphs = $derived(page.bundle.project.root.widgets.filter((widget) =>
    widget.type === 'graph' && widget.series.some(({ hosts }) => hosts.role === role && hosts.selection === 'all')));
  const canGrowLinkedPeriod = $derived.by(() => {
    const [provider, consumer, ...other] = page.bundle.project.root.widgets;
    if (provider?.type !== 'zabbix' || consumer?.type !== 'zabbix' || other.length ||
        page.bundle.project.roles[role]?.slots?.length !== 2 || provider.fields.length !== 6 ||
        consumer.fields.length !== 12) return false;
    const providerFields = provider.fields as { name: string; value: { kind?: string; hosts?: { role: string } } }[];
    const consumerFields = consumer.fields as { name: string }[];
    return providerFields.some(field => field.name === 'reference') && providerFields.some(field =>
      field.value.kind === 'lld_instance' && field.value.hosts?.role === role) &&
      consumerFields.some(field => field.name === 'time_period._reference');
  });
  let reviewed = $state<{ request: RoleGrowthRequest; preview: RoleGrowthPreview } | null>(null);
  let error = $state<MessageId | null>(null);
  let trigger = $state<HTMLButtonElement>();

  function chooseRole(next: string): void {
    role = next;
    scope = 'shared';
    graph = '';
    consumerHost = '';
    resetReview();
  }

  function start(): void {
    const widget = page.bundle.project.root.widgets.find(({ id }) =>
      selectedWidgetIds.length === 1 && selectedWidgetIds[0] === id);
    const preferred = widget?.type === 'graph' ? widget.series.find(({ hosts }) =>
      hosts.selection === 'all' && roles.some(([id]) => id === hosts.role))?.hosts.role : undefined;
    chooseRole(preferred ?? roles[0]?.[0] ?? '');
    open = true;
  }

  function resetReview(): void {
    reviewed = null;
    error = null;
  }

  async function close(): Promise<void> {
    open = false;
    await tick();
    trigger?.focus();
  }

  function fail(code: string | undefined): void {
    if (code === 'offline_page_conflict' || code === 'offline_page_edit_lost') onrefused(code);
    error = code === 'offline_page_conflict' ? 'offline_builder.conflict'
      : code === 'offline_page_edit_lost' ? 'offline_editor.open_elsewhere'
      : code === 'offline_dashboard_sources_conflict' ? 'offline_dashboard.role_growth_unsupported'
      : 'offline_dashboard.role_growth_failed';
  }

  async function review(): Promise<void> {
    if (disabled || busy || !role || (scope === 'separate' && !graphs.some(({ id }) => id === graph)) ||
        (scope === 'linked_period' && (!canGrowLinkedPeriod || !consumerHost.trim()))) return;
    const operation: RoleGrowthRequest['operation'] = scope === 'linked_period'
      ? { kind: 'linked_period', consumer_host: consumerHost.trim() }
      : scope === 'separate' ? { kind: 'separate', widget_id: graph } : { kind: 'shared' };
    const request: RoleGrowthRequest = {
      expected_revision: page.revision,
      role_id: role,
      operation
    };
    resetReview();
    busy = true;
    onpending(true);
    try {
      const { preview } = await client.growRole(page.local_id, request);
      reviewed = { request, preview };
    } catch (failure) {
      fail(failure instanceof ApiFailure ? failure.response?.code : undefined);
    } finally {
      busy = false;
      onpending(false);
    }
  }

  async function apply(): Promise<void> {
    if (disabled || busy || !reviewed || reviewed.request.expected_revision !== page.revision) return;
    const { request, preview } = $state.snapshot(reviewed);
    const pageId = page.local_id;
    busy = true;
    error = null;
    onpending(true);
    let saved = false;
    try {
      const result = await client.growRole(pageId, { ...request, confirmation: preview.fingerprint });
      if (!result.page) throw new Error('offline_role_growth_missing_page');
      onupdated(result.page);
      saved = true;
    } catch (failure) {
      reviewed = null;
      const code = failure instanceof ApiFailure ? failure.response?.code : undefined;
      if (code === 'offline_page_conflict' || code === 'offline_page_edit_lost' || code === 'offline_dashboard_sources_conflict') {
        fail(code);
      } else {
        // A missing response does not imply the atomic local save failed.
        try {
          const current = await client.page(pageId);
          onupdated(current);
          error = 'offline_dashboard.role_growth_reloaded';
        } catch {
          onrefused('offline_page_conflict');
          error = 'offline_dashboard.role_growth_unknown';
        }
      }
    } finally {
      busy = false;
      onpending(false);
    }
    if (saved) await close();
  }
</script>

{#if roles.length}
  <button type="button" bind:this={trigger} {disabled} onclick={start}>{i18n.t('offline_dashboard.role_growth_title')}</button>
{/if}

{#if open}
  <Dialog {i18n} id="role-growth" title={{ id: 'offline_dashboard.role_growth_title' }}
    description={{ id: 'offline_dashboard.role_growth_help' }} open={true} cancellable={!busy} onclose={close}>
    <fieldset disabled={busy || disabled}>
      <label for="role-growth-role">{i18n.t('offline_builder.source_role')}</label>
      <select id="role-growth-role" value={role} onchange={(event) => chooseRole(event.currentTarget.value)}>
        {#each roles as [id] (id)}<option value={id}>{id}</option>{/each}
      </select>
      <label for="role-growth-scope">{i18n.t('offline_dashboard.role_growth_scope')}</label>
      <select id="role-growth-scope" value={scope} onchange={(event) => {
        const next = event.currentTarget.value;
        scope = next === 'linked_period' || next === 'separate' ? next : 'shared';
        graph = graphs.find(({ id }) => selectedWidgetIds.includes(id))?.id ?? graphs[0]?.id ?? '';
        resetReview();
      }}>
        <option value="shared">{i18n.t('offline_dashboard.role_growth_shared')}</option>
        <option value="separate" disabled={!graphs.length}>{i18n.t('offline_dashboard.role_growth_separate')}</option>
        {#if canGrowLinkedPeriod}
          <option value="linked_period">{i18n.t('offline_dashboard.role_growth_linked_period')}</option>
        {/if}
      </select>
      {#if scope === 'separate'}
        <label for="role-growth-graph">{i18n.t('offline_dashboard.role_growth_graph')}</label>
        <select id="role-growth-graph" value={graph}
          onchange={(event) => { graph = event.currentTarget.value; resetReview(); }}>
          {#each graphs as widget (widget.id)}<option value={widget.id}>{portableWidgetTitle(widget)} · {widget.id}</option>{/each}
        </select>
      {/if}
      {#if scope === 'linked_period'}
        <label for="role-growth-host">{i18n.t('offline_dashboard.role_growth_host_name')}</label>
        <input id="role-growth-host" type="text" maxlength="255" value={consumerHost}
          oninput={(event) => { consumerHost = event.currentTarget.value; resetReview(); }} />
      {/if}
    </fieldset>
    {#if error}<p role="alert">{i18n.t(error)}</p>{/if}
    {#if reviewed}
      <p>{i18n.t('offline_dashboard.role_growth_slot', { role: reviewed.preview.role_id, slot: reviewed.preview.added_slot })}</p>
      {#if reviewed.preview.copied_slots.length}
        <p>{i18n.t('offline_dashboard.role_growth_rebind')}</p>
        <ul>{#each reviewed.preview.copied_slots as copy (copy.from)}<li><bdi>{copy.from}</bdi> → <bdi>{copy.to}</bdi></li>{/each}</ul>
      {/if}
      <h3>{i18n.t('offline_dashboard.role_growth_affected')}</h3>
      <ul>{#each reviewed.preview.pages as changedPage (changedPage.id)}
        <li><bdi>{changedPage.name}</bdi> <small><bdi>{changedPage.id}</bdi></small>
          <ul>{#each changedPage.widgets as widget (widget.id)}
            <li><bdi>{widget.name || widget.id}</bdi> <small><bdi>{widget.id}</bdi></small>
              {#if widget.added_rows} · {i18n.t('offline_dashboard.role_growth_rows', { count: widget.added_rows })}{/if}
              {#if widget.added_host_pattern} · {i18n.t('offline_dashboard.role_growth_added_host', { name: widget.added_host_pattern })}{/if}
              {#if widget.added_cards} · {i18n.t('offline_dashboard.role_growth_cards', { count: widget.added_cards })}{/if}
              {#if widget.placement_changes} · {i18n.t('offline_dashboard.role_growth_moves')}{/if}
            </li>
          {/each}</ul>
        </li>
      {/each}</ul>
    {/if}
    {#snippet actions()}
      <button type="button" disabled={busy} onclick={close}>{i18n.t('common.action.cancel')}</button>
      {#if reviewed}
        <button type="button" class="primary" disabled={busy || disabled} onclick={() => void apply()}>{i18n.t('offline_dashboard.role_growth_apply')}</button>
      {:else}
        <button type="button" class="primary" disabled={busy || disabled || !role || (scope === 'separate' && !graph) ||
          (scope === 'linked_period' && !consumerHost.trim())}
          onclick={() => void review()}>{i18n.t('offline_dashboard.role_growth_review')}</button>
      {/if}
    {/snippet}
  </Dialog>
{/if}
