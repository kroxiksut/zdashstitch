<script lang="ts">
  import { onMount } from 'svelte';
  import type { I18n } from '../i18n';
  import { createCatalogClient, type CatalogSummary, type DashboardFileEdit } from './client';
  import { guardEditorNavigation } from './navigation-guard';
  import DashboardFilePages from './DashboardFilePages.svelte';
  import { validInterval } from './graph-aggregation';

  let { i18n, catalogs = null }: { i18n: I18n; catalogs?: CatalogSummary[] | null } = $props();
  const client = createCatalogClient();
  let original = $state<File | null>(null);
  let edit = $state<DashboardFileEdit | null>(null);
  let baseline = $state('');
  let busy = $state(false);
  let downloaded = $state(false);
  let error = $state<'dashboard_file.invalid' | 'dashboard_file.save_error' | null>(null);
  const dirty = $derived(edit !== null && JSON.stringify(edit) !== baseline);
  const validNames = $derived.by(() => {
    const names = edit?.dashboards.map(d => d.name) ?? [];
    return names.every(name => name.length > 0 && name.trim() === name) && new Set(names).size === names.length;
  });
  const validGraphs = $derived(!edit?.dashboards.some(d => d.pages.some(p => p.widgets.some(w =>
    w.gaps?.some(g => !validInterval(g.style.aggregate_interval))))));
  const valid = $derived(validNames && validGraphs);
  onMount(() => guardEditorNavigation(() => dirty || busy, () => i18n.t('dashboard_file.discard')));

  async function open(input: HTMLInputElement): Promise<void> {
    const file = input.files?.[0];
    input.value = '';
    if (!file || busy || edit) return;
    if (file.size === 0 || file.size > 2 * 1024 * 1024) { error = 'dashboard_file.invalid'; return; }
    busy = true;
    error = null;
    try {
      const view = await client.inspectDashboardFile(file);
      original = file;
      baseline = JSON.stringify(view);
      edit = view;
      downloaded = false;
    } catch { error = 'dashboard_file.invalid'; }
    finally { busy = false; }
  }

  async function save(): Promise<void> {
    if (!original || !edit || !valid || busy) return;
    busy = true;
    error = null;
    const snapshot = $state.snapshot(edit);
    try {
      const download = await client.saveDashboardFile(original, snapshot);
      const link = document.createElement('a');
      link.href = `/api/downloads/${encodeURIComponent(download.id)}`;
      link.download = download.display_name;
      document.body.append(link);
      link.click();
      link.remove();
      baseline = JSON.stringify(snapshot);
      downloaded = true;
    } catch { error = 'dashboard_file.save_error'; }
    finally { busy = false; }
  }

  function close(): void {
    if (busy || (dirty && !window.confirm(i18n.t('dashboard_file.discard')))) return;
    original = null;
    edit = null;
    error = null;
    baseline = '';
  }
</script>

<section class="card dashboard-file" aria-labelledby="dashboard-file-title">
  <h2 id="dashboard-file-title">{i18n.t('dashboard_file.title')}</h2>
  <p>{i18n.t('dashboard_file.help')}</p>
  {#if edit && original}
    <bdi>{original.name}</bdi>
    <DashboardFilePages {i18n} {catalogs} bind:edit disabled={busy} />
    <p>{i18n.t('dashboard_file.warning')}</p>
    {#if !validNames}<p role="alert">{i18n.t('dashboard_file.names')}</p>{/if}
    {#if !validGraphs}<p role="alert">{i18n.t('dashboard_file.invalid_graph')}</p>{/if}
    <div class="actions">
      <button type="button" disabled={busy || !valid} onclick={() => void save()}>{i18n.t('dashboard_file.copy')}</button>
      <button type="button" disabled={busy} onclick={close}>{i18n.t('dashboard_file.close')}</button>
    </div>
    {#if dirty}<p role="status">{i18n.t('dashboard_file.dirty')}</p>
    {:else if downloaded}<p role="status">{i18n.t('dashboard_file.ready')}</p>{/if}
  {:else}
    <label class="button-link" for="dashboard-file-open">{i18n.t('dashboard_file.choose')}</label>
    <input id="dashboard-file-open" type="file" accept=".yaml,.yml,.json,.xml" class="visually-hidden"
      disabled={busy} onchange={event => void open(event.currentTarget)} />
  {/if}
  {#if busy}<p role="status">{i18n.t('common.state.loading')}</p>{/if}
  {#if error}<p role="alert">{i18n.t(error)}</p>{/if}
</section>

<style>
  .dashboard-file { min-inline-size: 0; gap: var(--space-3); overflow-wrap: anywhere; }
  h2, p { margin: 0; }
  .actions { display: flex; gap: var(--space-3); flex-wrap: wrap; }
  label { cursor: pointer; justify-self: start; }
  label:has(+ input:focus-visible) { outline: 2px solid currentColor; }
</style>
