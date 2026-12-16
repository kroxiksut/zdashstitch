<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte';
  import type { I18n } from '../i18n';
  import type { ActiveConnection, ConnectionProfile } from '../connections/client';
  import PortablePublication from '../publication/PortablePublication.svelte';
  import type { RecoveryStore } from '../publication/store.svelte';
  import { createCatalogClient, type OfflineDashboard, type OfflinePageSummary, type LibraryPageSummary } from './client';
  import { dashboardPagePath, draftPath, internalLinkPath } from '../shell/router';
  import { durationText } from '../shell/format';
  import { choosePageSource, loadPageSources, missingPageSources, reconcilePageSource } from './page-source-selection';
  import SensitivePreview from './SensitivePreview.svelte';
  import DashboardBindingReview from './DashboardBindingReview.svelte';
  import RedactionPreview from './RedactionPreview.svelte';
  import SaveAsButton from './SaveAsButton.svelte';
  import { LocalCreateGuard } from './local-create-guard';
  import { DashboardRevisionLoad } from './offline-edit';

  let { i18n, initialDashboard = null, minimumRevision = 0, active = null, profile = null, recovery, onchanged, onpreviewlinked, pageSourcesRevision = 0 }: {
    i18n: I18n;
    initialDashboard?: OfflineDashboard | null;
    minimumRevision?: number;
    active?: ActiveConnection | null;
    profile?: ConnectionProfile | null;
    recovery?: RecoveryStore;
    onchanged?: (dashboard: OfflineDashboard) => void;
    onpreviewlinked?: (connectionId: string, dashboardid: string) => void;
    pageSourcesRevision?: number;
  } = $props();
  const client = createCatalogClient();
  const revisionLoad = new DashboardRevisionLoad(client.dashboard);
  onDestroy(() => revisionLoad.cancel());
  const createGuard = new LocalCreateGuard();
  let createUncertain = $state(false);
  let createCheckLoading = $state(false);
  let createCheckFailed = $state(false);
  let createCandidates = $state<Array<{ local_id: string; name: string }> | null>(null);
  let createAttemptName = $state('');
  let opened = $state<OfflineDashboard | null>(untrack(() => initialDashboard));
  let reviewPending = $state(false);
  let reviewVersion = $state(0);
  let name = $state(untrack(() => initialDashboard?.bundle.project.root.name ?? ''));
  const displayPeriods = [10, 30, 60, 120, 600, 1800, 3600];
  let autoStart = $state(untrack(() => initialDashboard?.bundle.project.root.rotation?.auto_start ?? true));
  let displayPeriod = $state(untrack(() => initialDashboard?.bundle.project.root.rotation?.display_period ?? 30));
  const rotationChanged = $derived(autoStart !== (opened?.bundle.project.root.rotation?.auto_start ?? true)
    || displayPeriod !== (opened?.bundle.project.root.rotation?.display_period ?? 30));
  let existing = $state(untrack(() => (initialDashboard?.bundle.project.root.pages ?? []).map((page) => ({ id: page.id, name: page.name, widgets: page.widgets.length }))));
  let sources = $state<OfflinePageSummary[]>([]);
  let librarySources = $state<LibraryPageSummary[]>([]);
  let sourcesLoading = $state(true);
  let librarySourcesLoading = $state(true);
  let sourcesFailed = $state(false);
  let librarySourcesFailed = $state(false);
  let sourceRetry = $state(0);
  let append = $state<string[]>([]);
  let pendingNames = $state<Record<string, string>>({});
  let selectedSource = $state('');
  const sourceListsReady = $derived(!sourcesLoading && !librarySourcesLoading && !sourcesFailed && !librarySourcesFailed);
  const availableSourceIds = $derived([...sources.map((page) => page.local_id), ...librarySources.map((page) => page.library_id)]);
  const missingPending = $derived(sourceListsReady ? missingPageSources(append, availableSourceIds) : []);
  let busy = $state(false);
  let refreshing = $state(false);
  const locked = $derived(busy || refreshing);
  const revisionPending = $derived(opened !== null && opened.revision < minimumRevision);
  let failed = $state(false);
  let exportFailed = $state(false);
  let exportHash = $state<string | null>(null);
  let exportEntries = $state<Record<string, string> | null>(null);
  let redactionJump = $state<{ location: string; sequence: number } | null>(null);
  let exporting = $state(false);
  let conflict = $state(false);
  let reloadFailed = $state(false);
  let failureCode = $state('');
  let saved = $state(false);
  let dirty = $state(false);
  const draftReady = $derived(!dirty && !locked && !revisionPending);
  $effect(() => { if (dirty) { exportHash = null; exportEntries = null; } });

  $effect(() => {
    const revision = minimumRevision;
    untrack(() => {
      if (opened && opened.revision < revision) void reloadDashboard(true);
    });
  });

  $effect(() => {
    // A saved page can be created beside this form; refresh without resetting it.
    void pageSourcesRevision;
    void sourceRetry;
    sourcesLoading = true;
    sourcesFailed = false;
    return loadPageSources(() => client.pages(), (pages) => {
      sources = pages;
      sourcesLoading = false;
      const ids = pages.map((page) => page.local_id);
      selectedSource = !librarySourcesLoading && !librarySourcesFailed
        ? reconcilePageSource(selectedSource, ids, librarySources.map((page) => page.library_id))
        : choosePageSource(selectedSource, ids);
    }, () => { sourcesLoading = false; sourcesFailed = true; });
  });

  $effect(() => {
    void sourceRetry;
    librarySourcesLoading = true;
    librarySourcesFailed = false;
    return loadPageSources(() => client.libraryPages(), (pages) => {
      librarySources = pages;
      librarySourcesLoading = false;
      const ids = pages.map((page) => page.library_id);
      selectedSource = !sourcesLoading && !sourcesFailed
        ? reconcilePageSource(selectedSource, sources.map((page) => page.local_id), ids)
        : choosePageSource(selectedSource, ids);
    }, () => { librarySourcesLoading = false; librarySourcesFailed = true; });
  });

  onMount(() => {
    const currentPath = location.pathname;
    let bypass = false;
    const beforeUnload = (event: BeforeUnloadEvent): void => {
      if (dirty || busy) { event.preventDefault(); event.returnValue = ''; }
    };
    const clicked = (event: MouseEvent): void => {
      const anchor = event.target instanceof Element ? event.target.closest('a') : null;
      if (!anchor) return;
      const path = internalLinkPath(anchor, location.origin, event);
      if (path === null || path === location.pathname || bypass || (!dirty && !busy)) return;
      event.preventDefault(); event.stopImmediatePropagation();
      if (window.confirm(i18n.t('offline_dashboard.leave_dirty'))) { bypass = true; anchor.click(); }
    };
    const popped = (event: PopStateEvent): void => {
      if (bypass) { bypass = false; return; }
      if (!dirty && !busy) return;
      const target = location.pathname;
      history.pushState(null, '', currentPath);
      event.stopImmediatePropagation();
      if (window.confirm(i18n.t('offline_dashboard.leave_dirty'))) {
        bypass = true; history.replaceState(null, '', target); window.dispatchEvent(new PopStateEvent('popstate'));
      }
    };
    window.addEventListener('beforeunload', beforeUnload);
    window.addEventListener('popstate', popped, true);
    document.addEventListener('click', clicked, true);
    return () => {
      window.removeEventListener('beforeunload', beforeUnload);
      window.removeEventListener('popstate', popped, true);
      document.removeEventListener('click', clicked, true);
    };
  });

  function move(index: number, offset: number): void {
    const next = index + offset;
    if (next < 0 || next >= existing.length) return;
    const copy = [...existing];
    [copy[index], copy[next]] = [copy[next], copy[index]];
    existing = copy;
    dirty = true;
    saved = false;
  }

  function add(): void {
    if (!sourceListsReady || !availableSourceIds.includes(selectedSource) || append.includes(selectedSource) || existing.some((page) => page.id === selectedSource)) return;
    pendingNames = { ...pendingNames, [selectedSource]: sources.find((page) => page.local_id === selectedSource)?.name ?? librarySources.find((page) => page.library_id === selectedSource)?.name ?? '' };
    append = [...append, selectedSource];
    dirty = true;
    saved = false;
  }

  async function save(): Promise<void> {
    if (locked || revisionPending || conflict || createUncertain || !name.trim() || existing.length + append.length === 0 || (append.length > 0 && (!sourceListsReady || missingPending.length > 0))) return;
    busy = true;
    failed = false;
    exportFailed = false;
    exportHash = null;
    exportEntries = null;
    failureCode = '';
    saved = false;
    if (!opened) { createAttemptName = name; createCandidates = null; createCheckFailed = false; }
    try {
      const rotation = { auto_start: autoStart, display_period: displayPeriod };
      const dashboard = opened
        ? await client.updateDashboard(opened.local_id, opened.revision, name, existing.map((page) => page.id), append, rotationChanged ? rotation : undefined)
        : await createGuard.run(() => client.createDashboard(name, append, rotation));
      if (!opened) {
        dirty = false;
        busy = false;
        window.location.assign(draftPath(dashboard.local_id));
        return;
      }
      opened = dashboard;
      existing = dashboard.bundle.project.root.pages.map((page) => ({ id: page.id, name: page.name, widgets: page.widgets.length }));
      append = [];
      dirty = false;
      saved = true;
      onchanged?.(dashboard);
    } catch (error) {
      createUncertain = createGuard.blocked;
      failureCode = error instanceof Error && 'response' in error
        ? (error as { response?: { code?: string } }).response?.code ?? ''
        : '';
      conflict = failureCode === 'offline_dashboard_conflict';
      failed = true;
    } finally {
      busy = false;
    }
  }

  async function checkCreatedDashboards(): Promise<void> {
    if (createCheckLoading) return;
    createCheckLoading = true;
    createCheckFailed = false;
    try { createCandidates = (await client.dashboards()).filter((item) => item.name === createAttemptName); }
    catch { createCheckFailed = true; }
    finally { createCheckLoading = false; }
  }

  async function reloadDashboard(automatic = false): Promise<void> {
    if (!opened || busy || (!automatic && refreshing)
        || (dirty && (automatic || !window.confirm(i18n.t('offline_dashboard.reload_discard'))))) return;
    refreshing = true;
    reloadFailed = false;
    const revision = opened.revision;
    const result = await revisionLoad.load(opened.local_id, () => Math.max(revision, minimumRevision));
    if (result.status === 'superseded') return;
    refreshing = false;
    if (result.status !== 'ready') { reloadFailed = true; return; }
    if (automatic && dirty) return;
    const dashboard = result.dashboard;
    const root = dashboard.bundle.project.root;
    opened = dashboard;
    name = root.name;
    autoStart = root.rotation?.auto_start ?? true;
    displayPeriod = root.rotation?.display_period ?? 30;
    existing = root.pages.map((page) => ({ id: page.id, name: page.name, widgets: page.widgets.length }));
    append = []; pendingNames = {}; dirty = false; conflict = false; failed = false; saved = false;
    onchanged?.(dashboard);
  }

  async function exportPackage(yaml = false): Promise<void> {
    if (!opened || !draftReady || exporting) return;
    exporting = true;
    exportFailed = false;
    exportHash = null;
    exportEntries = null;
    try {
      const download = yaml ? await client.prepareDashboardYamlExport(opened.local_id, opened.revision) : await client.prepareDashboardExport(opened.local_id, opened.revision);
      exportHash = download.sha256;
      exportEntries = Object.keys(download.entry_hashes).length ? download.entry_hashes : null;
      const link = document.createElement('a');
      link.href = `/api/downloads/${encodeURIComponent(download.id)}`;
      link.download = download.display_name;
      document.body.append(link);
      link.click();
      link.remove();
    } catch {
      exportFailed = true;
    } finally {
      exporting = false;
    }
  }
  let exportPath = $state<string | null>(null);
  async function savePackage(yaml: boolean, jobId: string): Promise<{ cancelled: boolean }> {
    if (!opened || !draftReady || exporting) return { cancelled: true };
    exporting = true; exportFailed = false; exportPath = null; exportHash = null; exportEntries = null;
    try {
      const result = await client.saveExport('dashboard', opened.local_id, opened.revision, yaml, jobId);
      if (!result.cancelled) { exportPath = result.path ?? null; exportHash = result.sha256 ?? null; exportEntries = result.entry_hashes && Object.keys(result.entry_hashes).length ? result.entry_hashes : null; }
      return result;
    } catch (error) { exportFailed = true; throw error; }
    finally { exporting = false; }
  }
</script>

<section class="card dashboard-builder" aria-labelledby="offline-dashboard-title">
  <h2 id="offline-dashboard-title">{i18n.t(opened ? 'offline_dashboard.edit_title' : 'offline_dashboard.title')}</h2>
  <p class="muted">{i18n.t('offline_dashboard.help')}</p>
  {#if refreshing}
    <p role="status">{i18n.t('common.state.loading')}</p>
  {:else if reloadFailed}
    <p role="alert">{i18n.t('offline_dashboard.reload_failed')}</p>
  {:else if revisionPending}
    <p role="status">{i18n.t('offline_dashboard.reload_required')}</p>
  {/if}
  {#if revisionPending || reloadFailed || conflict}
    <button type="button" disabled={locked} onclick={() => void reloadDashboard()}>{i18n.t('offline_builder.reload')}</button>
  {/if}
  {#if opened}
    <div id="portable-source-bindings" tabindex="-1">
      <DashboardBindingReview {i18n} draft={opened} enabled={draftReady} connection={active}
        onpending={(pending) => { reviewPending = pending; }} onedit={() => { reviewVersion += 1; }} />
    </div>
  {/if}
  {#if opened}<PortablePublication {i18n} draft={opened} enabled={draftReady} {reviewPending} {reviewVersion} {active} {profile} {recovery} {onpreviewlinked} />{/if}
  <label for="offline-dashboard-name">{i18n.t('offline_dashboard.name')}</label>
  <input id="offline-dashboard-name" maxlength="120" bind:value={name} oninput={() => { dirty = true; saved = false; }} disabled={locked || conflict} />

  <label>
    <input type="checkbox" bind:checked={autoStart} onchange={() => { dirty = true; saved = false; }} disabled={locked || conflict} />
    {i18n.t('offline_dashboard.auto_start')}
  </label>
  <label for="offline-dashboard-period">{i18n.t('offline_dashboard.display_period')}</label>
  <select id="offline-dashboard-period" bind:value={displayPeriod} onchange={() => { dirty = true; saved = false; }} disabled={locked || conflict}>
    {#each displayPeriods as seconds (seconds)}
      <option value={seconds}>{durationText(i18n, seconds)}</option>
    {/each}
  </select>

  {#if existing.length > 0}
    <h3>{i18n.t('offline_dashboard.pages')}</h3>
    <ol class="page-list">
      {#each existing as page, index (page.id)}
        <li>
          {#if opened}<a href={dashboardPagePath(opened.local_id, page.id)}><bdi>{page.name || i18n.t('object.page.unnamed', { number: index + 1 })}</bdi></a>{:else}<bdi>{page.name || i18n.t('object.page.unnamed', { number: index + 1 })}</bdi>{/if}
          <span class="muted">{i18n.t('offline_dashboard.widget_count', { count: page.widgets })}</span>
          <button type="button" disabled={locked || conflict || index === 0} onclick={() => move(index, -1)} aria-label={i18n.t('offline_dashboard.move_up')}>{i18n.t('offline_dashboard.move_up')}</button>
          <button type="button" disabled={locked || conflict || index === existing.length - 1} onclick={() => move(index, 1)} aria-label={i18n.t('offline_dashboard.move_down')}>{i18n.t('offline_dashboard.move_down')}</button>
          <button type="button" disabled={locked || conflict} onclick={() => { existing = existing.filter((entry) => entry.id !== page.id); dirty = true; saved = false; }}>{i18n.t('offline_dashboard.remove')}</button>
        </li>
      {/each}
    </ol>
  {/if}

  <label for="offline-dashboard-source">{i18n.t('offline_dashboard.add_page')}</label>
  <div class="source-row">
    <select id="offline-dashboard-source" bind:value={selectedSource} disabled={locked || conflict || sources.length + librarySources.length === 0}>
      {#each sources as source (source.local_id)}
        <option value={source.local_id}>{i18n.t('page_library.draft_source')}: {source.name}</option>
      {/each}
      {#each librarySources as source (source.library_id)}
        <option value={source.library_id}>{i18n.t('page_library.library_source')}: {source.name}</option>
      {/each}
    </select>
    <button type="button" disabled={locked || conflict || !sourceListsReady || !availableSourceIds.includes(selectedSource) || append.includes(selectedSource)} onclick={add}>{i18n.t('offline_dashboard.add')}</button>
  </div>
  {#if sourcesLoading || librarySourcesLoading}
    <p role="status" class="muted">{i18n.t('offline_dashboard.pages_loading')}</p>
  {:else if sourcesFailed || librarySourcesFailed}
    <div role="alert"><p>{i18n.t('offline_dashboard.pages_load_failed')}</p><button type="button" onclick={() => { sourceRetry += 1; }}>{i18n.t('offline_dashboard.pages_retry')}</button></div>
  {:else if sources.length + librarySources.length === 0}
    <p class="muted">{i18n.t('offline_dashboard.no_pages')}</p>
  {/if}
  {#if append.length > 0}
    <h3>{i18n.t('offline_dashboard.pending')}</h3>
    {#if missingPending.length > 0}<p role="alert">{i18n.t('offline_dashboard.pending_missing')}</p>{/if}
    <ul>
      {#each append as id (id)}
        <li><bdi>{sources.find((page) => page.local_id === id)?.name ?? librarySources.find((page) => page.library_id === id)?.name ?? pendingNames[id]}</bdi>
          <button type="button" disabled={locked} onclick={() => { append = append.filter((candidate) => candidate !== id); dirty = true; }}>{i18n.t('offline_dashboard.remove')}</button>
        </li>
      {/each}
    </ul>
  {/if}
  {#if createUncertain}
    <p role="alert">{i18n.t('offline_dashboard.uncertain_create')}</p>
    <button type="button" disabled={createCheckLoading} onclick={() => void checkCreatedDashboards()}>{i18n.t('offline_dashboard.check_drafts')}</button>
    {#if createCheckFailed}<p role="alert">{i18n.t('offline_dashboard.check_failed')}</p>{/if}
    {#if createCandidates}
      <p>{i18n.t('offline_dashboard.matching_drafts', { count: createCandidates.length, name: createAttemptName })}</p>
      <ul>{#each createCandidates as candidate (candidate.local_id)}<li><a href={draftPath(candidate.local_id)}><bdi>{candidate.name}</bdi> · <bdi>{candidate.local_id}</bdi></a></li>{/each}</ul>
    {/if}
    <button type="button" disabled={createCheckLoading || createCandidates === null} onclick={() => { createGuard.permitRetry(); createUncertain = false; failed = false; }}>{i18n.t('offline_dashboard.retry_checked')}</button>
  {/if}
  <button type="button" disabled={locked || revisionPending || conflict || createUncertain || !name.trim() || existing.length + append.length === 0 || (append.length > 0 && (!sourceListsReady || missingPending.length > 0))} onclick={() => void save()}>{i18n.t('offline_dashboard.save')}</button>
  {#if opened}
    <details>
    <summary>{i18n.t('offline_builder.export_tools')}</summary>
    <SensitivePreview {i18n} kind="dashboard" id={opened.local_id} revision={opened.revision} enabled={draftReady} onFinding={(location) => { redactionJump = { location, sequence: (redactionJump?.sequence ?? 0) + 1 }; }} />
    <RedactionPreview {i18n} kind="dashboard" id={opened.local_id} revision={opened.revision} enabled={draftReady} pages={opened.bundle.project.root.pages} roles={opened.bundle.project.roles} catalogs={opened.bundle.catalogs} jump={redactionJump} />
    <button type="button" disabled={!draftReady || exporting} onclick={() => void exportPackage()}>{i18n.t('offline_dashboard.export')}</button>
    <SaveAsButton {i18n} messageId="redaction.save_zip_as" disabled={!draftReady || exporting} run={(job) => savePackage(false, job)} onDone={() => {}} onError={() => { exportFailed = true; }} />
    {#if opened.bundle.project.catalogs.length === 0}<button type="button" disabled={!draftReady || exporting} onclick={() => void exportPackage(true)}>{i18n.t('package_import.export_yaml')}</button>{/if}
    {#if opened.bundle.project.catalogs.length === 0}<SaveAsButton {i18n} messageId="redaction.save_yaml_as" disabled={!draftReady || exporting} run={(job) => savePackage(true, job)} onDone={() => {}} onError={() => { exportFailed = true; }} />{/if}
    <p class="muted">{i18n.t('redaction.save_no_overwrite')}</p>
    {#if exportPath}<p role="status">{i18n.t('redaction.saved')}: <bdi>{exportPath}</bdi></p>{/if}
    <p class="muted">{i18n.t('offline_dashboard.export_caution')}</p>
    {#if exportHash}<p role="status">{i18n.t('package_import.export_hash')}: <code>{exportHash}</code></p>{/if}
    {#if exportEntries}<details><summary>{i18n.t('package_import.file_hashes')}</summary><ul>{#each Object.entries(exportEntries) as [name, hash] (name)}<li><bdi>{name}</bdi>: <code>{hash}</code></li>{/each}</ul></details>{/if}
    {#if dirty}<p class="muted">{i18n.t('offline_dashboard.save_before_export')}</p>{/if}
    </details>
  {/if}
  <div aria-live="polite">
    {#if saved}<p>{i18n.t('offline_dashboard.saved')}</p>{/if}
    {#if failed && !createUncertain}<p role="alert">{i18n.t(
      conflict ? 'offline_dashboard.conflict'
        : failureCode === 'offline_dashboard_reference_conflict' ? 'offline_dashboard.reference_conflict'
          : failureCode === 'offline_dashboard_reference_unresolved' ? 'offline_dashboard.reference_unresolved'
            : 'offline_dashboard.failed'
    )}</p>{/if}
    {#if exportFailed}<p role="alert">{i18n.t('offline_dashboard.export_failed')}</p>{/if}
  </div>
</section>

<style>
  .dashboard-builder { display: grid; gap: var(--space-3); max-inline-size: 52rem; }
  .dashboard-builder h2, .dashboard-builder h3, .dashboard-builder p { margin: 0; }
  .source-row, .page-list li { display: flex; flex-wrap: wrap; align-items: center; gap: var(--space-2); }
  .page-list { display: grid; gap: var(--space-2); }
</style>
