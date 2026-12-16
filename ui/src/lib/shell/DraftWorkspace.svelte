<script lang="ts">
  import { tick, untrack } from 'svelte';
  import type { I18n } from '../i18n';
  import BindingsSection from '../bindings/BindingsSection.svelte';
  import CloneSection from '../bindings/CloneSection.svelte';
  import PublicationSection from '../bindings/PublicationSection.svelte';
  import type { ReplaceHostStore } from '../bindings/store.svelte';
  import type { PublicationStore, RecoveryStore } from '../publication/store.svelte';
  import RecoveryBanner from '../publication/RecoveryBanner.svelte';
  import SaveCopyPublication from '../publication/SaveCopyPublication.svelte';
  import FixedGraphRows from '../publication/FixedGraphRows.svelte';
  import StylePublication from '../publication/StylePublication.svelte';
  import { copyDraftName, copyNaming } from '../workcopy/server';
  import { createHttpWorkcopyClients, type PortableConversionOutcome } from '../workcopy/client';
  import { Breadcrumb, EmptyState, Icon, Skeleton, StatusBadge, resolveText, type LocalizedText } from '../components';
  import RenameDialog from './RenameDialog.svelte';
  import type { DraftRenameResult } from './drafts';
  import ChecksSection from './ChecksSection.svelte';
  import OverviewSection from './OverviewSection.svelte';
  import StructureSection from './StructureSection.svelte';
  import WorkcopyPortableConversion from './WorkcopyPortableConversion.svelte';
  import { widgetCount, type DraftDetail, type DraftLoadResult } from './drafts';
  import { originSummaryText, sourceText } from './format';
  import { rowsUsed } from './preview';
  import {
    DRAFT_SECTION_LABEL,
    KIND_LABEL,
    LOCAL_STATE_LABEL,
    LOCAL_STATE_TONE,
    ORIGIN_LABEL,
    freshnessLabel,
    freshnessTone
  } from './labels';
  import { DRAFT_SECTIONS, draftPath, type DraftSection } from './router';
  import { workcopyCodeText } from '../workcopy/messages';

  // Draft workspace (P1-01B §2): side column with sections, context line, section content.
  // `result` is null while the draft is loading. «Publication» is visible offline and shows
  // requirements without any write action (P1-01B §2).
  let {
    i18n,
    localId,
    section,
    result,
    connected = false,
    replaceHost,
    activeConnectionId = null,
    connection = null,
    demo = false,
    publication,
    recovery,
    onportablecreated,
    onrename,
    profileName = () => null,
    draftNames = []
  }: {
    i18n: I18n;
    localId: string;
    section: DraftSection;
    result: DraftLoadResult | null;
    /** A connection to Zabbix is active (read-only or read-write). */
    connected?: boolean;
    /** ReplaceHost of the draft: «Привязки» (P2-03E) and the preview of «Публикация» (P2-03D). */
    replaceHost?: ReplaceHostStore;
    /** Opaque ID of the active connection profile, if any. */
    activeConnectionId?: string | null;
    /** Profile name, mode, version and address of the active connection, for publication. */
    connection?: { name: string; mode: LocalizedText; writable?: boolean; version?: string | null; endpoint?: string | null; localId?: string | null; contextGeneration?: number } | null;
    /** DEMO build: synthetic data stands in for the server reads. */
    demo?: boolean;
    /** Steps 1, 4 and 5 of «Публикация» (P2-04F). */
    publication?: PublicationStore;
    /** Unfinished journal operations (P1-01G §4): shown in the workspace of the affected draft. */
    recovery?: RecoveryStore;
    onportablecreated?: (outcome: PortableConversionOutcome) => void;
    onrename?: (localId: string, name: string) => Promise<DraftRenameResult>;
    profileName?: (connectionLocalId: string) => string | null;
    /** Names of the known local drafts, for «… (копия N)». */
    draftNames?: ReadonlyArray<string>;
  } = $props();


  $effect(() => {
    if (!replaceHost || (section !== 'overview' && section !== 'bindings' && section !== 'publication')) return;
    const id = localId;
    untrack(() => replaceHost.open(id));
  });

  let refreshed = $state<DraftDetail | null>(null);
  let renaming = $state(false);
  let renameTrigger = $state<HTMLButtonElement>();
  async function closeRename(renamed: boolean): Promise<void> {
    renaming = false;
    if (renamed) { refreshed = null; await refreshCopy(); }
    await tick();
    renameTrigger?.focus();
  }
  const draft = $derived(result?.status === 'ready'
    ? (refreshed?.local_id === result.draft.local_id && refreshed.updated_at >= result.draft.updated_at
      ? refreshed : result.draft)
    : null);
  const { drafts: draftClient, portable, refreshGraphNames } = createHttpWorkcopyClients();
  let namesBusy = $state(false);
  let namesFailed = $state(false);
  let fixedCopyRevision = $state(0);
  async function updateGraphNames(): Promise<void> {
    if (!activeConnectionId || namesBusy) return;
    namesBusy = true; namesFailed = false;
    try { await refreshGraphNames(activeConnectionId, localId); await refreshCopy(); }
    catch { namesFailed = true; }
    finally { namesBusy = false; }
  }
  async function refreshCopy(): Promise<void> {
    const id = localId;
    const loaded = await draftClient.load(id);
    if (id === localId && loaded.status === 'ready') refreshed = loaded.draft;
  }
  function copyCompositionChanged(): void {
    fixedCopyRevision += 1;
    void refreshCopy();
    if (replaceHost?.localId === localId) {
      void replaceHost.load();
      if (serverReads) void replaceHost.loadInventory();
    }
  }
  // Server reads for bindings go only through the connection the copy was made with.
  const serverReads = $derived(
    demo || (activeConnectionId !== null && draft?.source?.connection_local_id !== undefined && activeConnectionId === draft.source.connection_local_id)
  );
  $effect(() => {
    if (section !== 'overview' || !replaceHost || replaceHost.localId !== localId || !serverReads || draft?.origin !== 'server_copy') return;
    if (replaceHost.inventory === null && !replaceHost.inventoryLoading && replaceHost.inventoryFailure === null) {
      untrack(() => { void replaceHost.loadInventory(); });
    }
  });
  const originSummary = $derived(draft ? originSummaryText(i18n, draft) : null);
  // «Скопировать заново» names the new local copy «… (копия N)» (P2-08A).
  const refetchName = $derived(
    draft ? (copyDraftName(copyNaming(i18n, draft.source?.page_name ?? draft.source?.dashboard_name ?? draft.name), true, [...draftNames, draft.name]) ?? '') : ''
  );
  const draftName = (id: string): string | null => (draft && id === draft.local_id ? draft.name : null);
</script>

<div class="workspace">
  {#if draft}
    <!-- P2-08A: the sections are titled and drawn as a list of links so that they are noticed. -->
    <nav class="side-nav" aria-label={i18n.t('draft.a11y.sections')}>
      <p id="workspace-nav-title" class="side-nav-title">{i18n.t('draft.nav.title')}</p>
      <ul class="section-links">
        {#each DRAFT_SECTIONS as item (item)}
          <li><a href={draftPath(localId, item)} aria-current={item === section ? 'page' : undefined}>{resolveText(i18n, DRAFT_SECTION_LABEL[item])}</a></li>
        {/each}
      </ul>
      <section class="side-summary" aria-labelledby="workspace-origin-title">
        <p id="workspace-origin-title" class="eyebrow">{i18n.t('draft.overview.origin')}</p>
        <p>{resolveText(i18n, ORIGIN_LABEL[draft.origin])}</p>
        {#if originSummary}<p class="muted">{originSummary}</p>{/if}
        <p class="muted">{i18n.t('object.page.widget_count', { count: widgetCount(draft.pages) })}</p>
        {#if draft.kind === 'page' && draft.pages[0]}
          <p class="muted">{i18n.t('draft.overview.grid_rows_used', { rows: rowsUsed(draft.pages[0].widgets) })}</p>
        {/if}
      </section>
    </nav>
  {/if}

  <main id="main-content" tabindex="-1">
    {#if result === null}
      <Skeleton {i18n} label={{ id: 'common.state.loading' }} lines={4} />
    {:else if draft === null}
      <EmptyState
        {i18n}
        level={1}
        heading={{ id: 'drafts.title' }}
        reason={result.status === 'failed' ? workcopyCodeText(result.failure.code, result.failure.params) : { id: 'startup.draft.missing' }}
      >
        {#snippet action()}<a href="/drafts">{i18n.t('startup.action.all_drafts')}</a>{/snippet}
      </EmptyState>
    {:else}
      <Breadcrumb
        {i18n}
        label={{ id: 'shell.a11y.breadcrumbs' }}
        items={[
          { label: { id: 'drafts.title' }, href: '/drafts' },
          { label: { value: draft.name, kind: 'user' }, href: draftPath(localId, 'overview') },
          { label: DRAFT_SECTION_LABEL[section] }
        ]}
      />
      <header class="context-line">
        <div class="draft-title-row"><h1>{draft.name}</h1>{#if onrename}<button bind:this={renameTrigger} class="draft-rename-button" type="button" aria-label={i18n.t('drafts.rename.title')} title={i18n.t('drafts.rename.title')} onclick={() => (renaming = true)}><Icon name="pencil" size={20} /></button>{/if}</div>
        <div class="badges">
          <StatusBadge {i18n} label={KIND_LABEL[draft.kind]} tone="info" />
          <StatusBadge {i18n} label={ORIGIN_LABEL[draft.origin]} tone="info" />
          <StatusBadge {i18n} label={LOCAL_STATE_LABEL[draft.local_state]} tone={LOCAL_STATE_TONE[draft.local_state]} />
          {#if draft.freshness}<StatusBadge {i18n} label={freshnessLabel(draft.freshness)} tone={freshnessTone(draft.freshness)} />{/if}
          {#if draft.compatibility}<StatusBadge {i18n} label={{ id: 'draft.compat.label', params: { min_version: draft.compatibility.min_version } }} tone="info" />{/if}
        </div>
        {#if draft.origin === 'server_copy'}<p class="muted">{i18n.t('draft.overview.local_changes_note')}</p>{/if}
        {#if draft.source}<p class="muted">{i18n.t('draft.context.source', { source: sourceText(i18n, draft.source) })}</p>{/if}
        {#if draft.target}<p class="muted">{i18n.t('draft.context.target', { target: draft.target.dashboard_name })}</p>{/if}
      </header>

      {#if recovery && section !== 'publication'}
        <RecoveryBanner {i18n} store={recovery} {localId} {profileName} {draftName} activeConnectionId={activeConnectionId} />
      {/if}
      {#if !demo && section === 'publication' && draft.origin === 'server_copy' && draft.source?.server_version === '8.0.0'}
        {#key localId}
          <StylePublication {i18n} {draft} writable={serverReads && connection?.writable === true} />
          <StylePublication {i18n} {draft} blueprint writable={serverReads && connection?.writable === true} onchanged={() => void refreshCopy()} />
        {/key}
      {/if}

      {#if section === 'overview'}
        {#snippet prepareAppendPage()}
          {#if onportablecreated}
            {#key localId}
              <WorkcopyPortableConversion {i18n} {draft} {portable} {onportablecreated}
                actionLabel={{ id: 'intent.append_page' }} describedby="overview-target-title" />
            {/key}
          {/if}
        {/snippet}
        {#if !demo && draft.kind === 'dashboard' && draft.origin === 'server_copy' && onportablecreated}
          <section class="workspace-section" aria-labelledby="prepare-editor-title">
            <h2 id="prepare-editor-title">{i18n.t('drafts.editor.prepare_title')}</h2>
            <p>{i18n.t('drafts.editor.prepare_help')}</p>
            <WorkcopyPortableConversion {i18n} {draft} {portable} {onportablecreated} actionLabel={{ id: 'drafts.editor.prepare_action' }} />
            <p><a href={draftPath(localId, 'structure')}>{i18n.t('drafts.editor.add_from_library')}</a></p>
            <p class="muted">{i18n.t('drafts.editor.add_from_library_help')}</p>
          </section>
        {/if}
        <OverviewSection {i18n} {draft} {connected}
          refreshNames={!demo && draft.source?.connection_local_id === activeConnectionId && activeConnectionId !== null ? updateGraphNames : undefined}
          {namesBusy} {namesFailed}
          inventory={replaceHost?.localId === localId ? replaceHost.inventory : null}
          inventoryLoading={replaceHost?.localId === localId && replaceHost.inventoryLoading}
          inventoryUnavailable={replaceHost?.localId === localId && !!replaceHost.inventoryFailure}
          appendPage={!demo && draft.kind === 'page' && draft.origin === 'server_copy' && draft.source?.server_version === '8.0.0' && onportablecreated
            ? prepareAppendPage : undefined} />
      {:else if section === 'structure'}
        <StructureSection {i18n} {draft}
          editorPath={!demo && draft.kind === 'dashboard' && draft.origin === 'server_copy' && onportablecreated ? draftPath(localId, 'overview') : undefined}
          clonePath={!demo && replaceHost && draft.kind === 'dashboard' && draft.origin === 'server_copy' && draft.source?.server_version === '8.0.0' ? draftPath(localId, 'bindings') : undefined}
          copyStyle={draft.origin === 'server_copy' && draft.source?.server_version ? { id: draft.local_id, serverVersion: draft.source.server_version } : undefined}
          copyBlueprint={!demo && draft.origin === 'server_copy' && draft.source?.server_version
            ? { id: draft.local_id, serverVersion: draft.source.server_version, connected: serverReads, onchanged: copyCompositionChanged } : undefined} />
      {:else if section === 'bindings' && replaceHost}
        {#if !demo && draft.kind === 'dashboard' && draft.origin === 'server_copy'}
          {#key localId}
            <CloneSection {i18n} {localId} {draft} connected={serverReads} writable={serverReads && connection?.writable === true}
              onjournal={recovery ? (id) => { void recovery?.show(id); } : undefined} />
          {/key}
        {/if}
        <BindingsSection {i18n} store={replaceHost} {localId} {serverReads} />
      {:else if section === 'bindings'}
        <EmptyState {i18n} heading={{ id: 'draft.nav.bindings' }} reason={{ id: 'common.state.coming_later' }} />
      {:else if section === 'checks'}
        <ChecksSection {i18n} {draft} />
      {:else if !demo && draft.origin === 'server_copy' && draft.kind === 'dashboard' && draft.source?.server_version === '8.0.0'}
        {#if replaceHost && replaceHost.localId === localId && replaceHost.preview}
          <PublicationSection {i18n} store={replaceHost} {draft} {localId} {serverReads} {connection} {publication} {recovery} {profileName} {draftName} copyName={refetchName} separateCopy />
        {:else if recovery}
          <RecoveryBanner {i18n} store={recovery} {localId} {profileName} {draftName} activeConnectionId={activeConnectionId} />
        {/if}
        {#if serverReads && activeConnectionId && draft.pages.some((page) => page.widgets.some((widget) =>
          widget.graph_appearance?.datasets?.some((dataset) => dataset.host_patterns.length && dataset.item_patterns.length)))}
          {#key `${localId}:${activeConnectionId}:${connection?.contextGeneration}`}
            <FixedGraphRows {i18n} {localId} connectionId={activeConnectionId} onchanged={copyCompositionChanged} />
          {/key}
        {/if}
        {#key `${localId}:${activeConnectionId}:${connection?.contextGeneration}:${fixedCopyRevision}`}
          <SaveCopyPublication {i18n} {localId} sourceName={draft.name}
            connected={serverReads && connection?.version === '8.0.0'} writable={serverReads && connection?.version === '8.0.0' && connection.writable === true} />
        {/key}
      {:else if replaceHost}
        <PublicationSection {i18n} store={replaceHost} {draft} {localId} {serverReads} {connection} {publication} {recovery} {profileName} {draftName} copyName={refetchName} />
      {:else}
        <EmptyState {i18n} heading={{ id: 'draft.nav.publication' }} reason={{ id: 'publication.requirement.no_connection' }} />
      {/if}
    {/if}
  </main>
</div>

{#if renaming && draft && onrename}
  <RenameDialog {i18n} {draft} {onrename} onclose={(renamed) => void closeRename(renamed)} />
{/if}

<style>
  .draft-title-row { display: flex; align-items: center; gap: var(--space-2); }
  .draft-rename-button { display: inline-flex; align-items: center; justify-content: center; min-width: 32px; min-height: 32px; color: var(--text-primary); background: transparent; border: 0; cursor: pointer; }
</style>
