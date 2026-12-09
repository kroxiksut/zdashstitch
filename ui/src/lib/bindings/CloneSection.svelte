<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { apiFailure } from '../api';
  import { Button, Dialog, resolveText } from '../components';
  import type { I18n } from '../i18n';
  import type { MessageId } from '../i18n/generated';
  import { createHttpPublicationClient, outcomeFromWire, publicationFailure } from '../publication/client';
  import type { AccessChoices, AccessState } from '../publication/client';
  import DashboardAccessSummary from '../publication/DashboardAccessSummary.svelte';
  import { publicationCodeText, resultBody } from '../publication/messages';
  import type { Outcome, PublicationFailure } from '../publication/model';
  import { CSRF_HEADER, loadCsrfToken } from '../session';
  import { valueTypeText } from './messages';
  import { canGrowSeriesPair, extensionSearchCurrent, growthOptionLabel, growthReviewLabel } from './clone-growth';
  import CloneComparison from './CloneComparison.svelte';
  import type { CloneComparisonData } from './clone-comparison';
  import type { DraftDetail } from '../shell/drafts';
  import { numberedPageName, widgetTypeName, displayName } from '../shell/format';
  import { DEFAULT_SCREEN_WIDTH, previewAspectRatio, rowsUsed, widgetBox } from '../shell/preview';
  import GraphAppearance from '../shell/GraphAppearance.svelte';
  import ItemAppearance from '../shell/ItemAppearance.svelte';
  import StaticWidgetAppearance from '../shell/StaticWidgetAppearance.svelte';
  import { previewShowsHeader, staticWidgetShape } from '../shell/static-widget-preview';
  import CloneSeriesReview from './CloneSeriesReview.svelte';

  let { i18n, localId, draft, connected, writable, onjournal }: {
    i18n: I18n;
    localId: string;
    draft: DraftDetail;
    connected: boolean;
    writable: boolean;
    onjournal?: (operationId: string) => void;
  } = $props();

  interface Host { hostid: string; name: string }
  interface ExtensionHost extends Host { unavailable_reason: 'source' | 'selected' | null }
  interface ExtensionHosts { local_fingerprint: string; hosts: ExtensionHost[]; truncated: boolean }
  interface FieldAddress {
    widget: { page_index: number; widget_index: number; dashboard_pageid: string | null; widgetid: string | null };
    field_name: string;
  }
  interface LldItem {
    itemid: string; name: string; key: string; value_type: number; units: string;
  }
  interface LldRow {
    field: FieldAddress; slot_id: string; source: LldItem; source_host: string; target_host: string;
    prototype_key: string | null; candidates: LldItem[]; fingerprint: string;
  }
  interface PatternRequirement {
    field: FieldAddress; kind: 'host' | 'item'; source_pattern: string;
  }
  interface PatternPreview {
    fingerprint: string; match_count: number; matches: { host: string; name: string; outside: boolean }[]; truncated: boolean;
  }
  interface PatternEdit {
    action: '' | 'keep' | 'replace';
    value: string;
    review?: { signature: string; value: string; action: PatternEdit['action']; result: PatternPreview; acknowledgeOutside: boolean };
  }
  type PatternChoice = { field: FieldAddress; decision:
    { action: 'keep' } | { action: 'replace'; target_pattern: string; fingerprint: string; acknowledge_visible_outside: boolean } };
  interface SeriesLabel { host: string; item: string; key: string }
  interface SeriesOption {
    field: FieldAddress;
    hostid: string;
    widget_name: string;
    dataset_index: number;
    position: number;
    source: SeriesLabel;
  }
  interface GrowthPreview { fingerprint: string; before: SeriesLabel[]; after: SeriesLabel[] }
  interface SavedGrowth extends Pick<GrowthPreview, 'before' | 'after'> {
    sample: FieldAddress; widget_name: string; dataset_index: number;
  }
  interface Setup {
    revision: number;
    source_fingerprint: string;
    hosts: Host[];
    patterns: PatternRequirement[];
    unattributed: number;
    growth_samples: SeriesOption[];
    review_visible_patterns: boolean;
    keep_pair_growth: boolean;
  }
  interface Saved {
    clone_id: string;
    name: string;
    pages: number;
    widgets: number;
    changed: number;
    targets: string[];
    local_fingerprint: string;
    growth: SavedGrowth[];
    can_extend_growth: boolean;
    kept_fields: string[];
    kept_digest: string | null;
    missing_contracts: string[];
    can_copy_source_access: boolean;
    blocked: string | null;
    last_outcome: Parameters<typeof outcomeFromWire>[0] | null;
  }
  interface Plan {
    handle: string; plan_id: string; name: string; pages: number; widgets: number;
    access: AccessState | null; access_visible_only: boolean;
  }

  const publication = createHttpPublicationClient();
  const path = $derived(`/api/drafts/${encodeURIComponent(localId)}/clone`);
  let setup = $state<Setup | null>(null);
  let saved = $state<Saved | null>(null);
  let plan = $state<Plan | null>(null);
  let outcome = $state<Outcome | null>(null);
  let failure = $state<PublicationFailure | null>(null);
  let hosts = $state<Host[]>([]);
  let choices = $state<Record<string, string>>({});
  let name = $state('');
  let search = $state('');
  let truncated = $state(false);
  let patternEdits = $state<Record<string, PatternEdit>>({});
  let sampleIndex = $state('');
  let extraHost = $state('');
  let growthReview = $state<{ signature: string; preview: GrowthPreview } | null>(null);
  let extensionOptions = $state<SeriesOption[] | null>(null);
  let extensionHosts = $state<ExtensionHost[]>([]);
  let extensionTruncated = $state(false);
  let extensionSample = $state('');
  let extensionHost = $state('');
  let extensionReview = $state<{ signature: string; preview: GrowthPreview } | null>(null);
  let bindingReview = $state<{ signature: string; rows: LldRow[] } | null>(null);
  let lldSelections = $state<Record<string, string>>({});
  let kept = $state(false);
  let copySourceAccess = $state(true);
  let acknowledgePublicAccess = $state(false);
  let accessChoices = $state<AccessChoices | null>(null);
  let busy = $state(false);
  let visible = $state(false);
  let comparisonOpen = $state(false);
  let nameInput = $state<HTMLInputElement>();
  let savedHeading = $state<HTMLHeadingElement>();
  let previewPageIndex = $state(0);
  const previewPage = $derived(draft.pages[previewPageIndex] ?? draft.pages[0]);
  const previewRows = $derived(previewPage ? rowsUsed(previewPage.widgets) : 0);
  const setupErrors: Partial<Record<string, MessageId>> = {
    clone_intent_source_changed: 'clone.error.stale_source',
    clone_mapping_changed: 'clone.error.stale_source',
    clone_intent_server_changed: 'clone.error.stale_source',
    clone_mapping_invalid: 'clone.error.target_selection',
    clone_target_not_visible: 'clone.error.target_selection',
    clone_target_unresolved: 'clone.error.unresolved',
    clone_mapping_incomplete: 'clone.error.unresolved',
    clone_intent_target_name_invalid: 'clone.error.name',
    clone_growth_selection_invalid: 'clone.error.growth_selection',
    clone_growth_pair_replacement_required: 'clone.growth.replace_pair',
    clone_growth_single_host_widget: 'clone.error.growth_single_host',
    clone_growth_other_references: 'clone.error.growth_other_references',
    clone_growth_metric_incompatible: 'clone.error.growth_metric',
    clone_growth_preview_required: 'clone.error.growth_preview',
    clone_local_changed: 'clone.error.growth_preview',
    clone_template_color_missing: 'clone.error.growth_color',
    clone_lld_selection_required: 'clone.error.lld_required',
    clone_lld_selection_stale: 'clone.error.lld_stale',
    clone_lld_candidate_not_visible: 'clone.error.lld_stale',
    clone_lld_candidate_prototype_mismatch: 'clone.error.lld_stale',
    clone_pattern_decision_required: 'clone.error.pattern_required',
    clone_pattern_decision_invalid: 'clone.error.pattern_required',
    clone_pattern_invalid: 'clone.error.pattern_invalid',
    clone_pattern_preview_stale: 'clone.error.pattern_stale',
    clone_pattern_target_not_visible: 'clone.error.target_selection',
    clone_pattern_preview_truncated: 'clone.error.pattern_unverified',
    clone_pattern_preview_read_failed: 'clone.error.pattern_unverified'
  };

  async function request<T>(url: string, body?: unknown): Promise<T> {
    const headers: Record<string, string> = { Accept: 'application/json' };
    const init: RequestInit = { credentials: 'same-origin', headers };
    if (body !== undefined) {
      headers['Content-Type'] = 'application/json';
      headers[CSRF_HEADER] = await loadCsrfToken(fetch);
      init.method = 'POST';
      init.body = JSON.stringify(body);
    }
    const response = await fetch(url, init);
    if (!response.ok) throw await apiFailure(response);
    return (await response.json()) as T;
  }

  async function run(action: () => Promise<void>): Promise<void> {
    if (busy) return;
    busy = true;
    failure = null;
    try { await action(); }
    catch (error) {
      failure = publicationFailure(error);
      if (failure.code.startsWith('clone_lld_')) bindingReview = null;
      if (failure.code === 'clone_growth_preview_required' || failure.code === 'clone_local_changed') extensionReview = null;
      if (['clone_local_changed', 'clone_mapping_changed', 'clone_intent_source_changed', 'clone_intent_server_changed'].includes(failure.code)) {
        const cloneId = saved?.clone_id;
        cancelExtension();
        if (cloneId) {
          try {
            saved = await request<Saved>(`${path}/${encodeURIComponent(cloneId)}`);
            outcome = saved.last_outcome === null ? null : outcomeFromWire(saved.last_outcome);
            kept = false;
          } catch { saved = null; outcome = null; }
        }
      }
      if (failure.code === 'clone_pattern_preview_stale') {
        for (const edit of Object.values(patternEdits)) edit.review = undefined;
      }
    }
    finally { busy = false; }
  }

  function remember(cloneId: string | null): void {
    const url = new URL(window.location.href);
    if (cloneId) url.searchParams.set('clone', cloneId);
    else url.searchParams.delete('clone');
    window.history.replaceState(window.history.state, '', url);
  }

  onMount(() => {
    const cloneId = new URL(window.location.href).searchParams.get('clone');
    if (!cloneId) return;
    visible = true;
    void run(async () => {
      saved = await request<Saved>(`${path}/${encodeURIComponent(cloneId)}`);
      name = saved.name;
      outcome = saved.last_outcome === null ? null : outcomeFromWire(saved.last_outcome);
    });
  });

  async function findHosts(): Promise<void> {
    const found = await request<{ hosts: Host[]; truncated: boolean }>(
      `${path}/hosts?${new URLSearchParams({ search: search.trim() })}`
    );
    const selected = new Set([...Object.values(choices), extraHost, extensionHost]);
    const seen = new Set(found.hosts.map((host) => host.hostid));
    hosts = [...found.hosts, ...hosts.filter((host) => selected.has(host.hostid) && !seen.has(host.hostid))];
    truncated = found.truncated;
  }

  function begin(): void {
    visible = true;
    if (!connected) return;
    void run(async () => {
      const latest = await request<Setup>(path);
      const sourceChanged = setup?.revision !== latest.revision || setup.source_fingerprint !== latest.source_fingerprint;
      if (sourceChanged) choices = {};
      if (sourceChanged || JSON.stringify(setup?.growth_samples) !== JSON.stringify(latest.growth_samples)) {
        sampleIndex = '';
        extraHost = '';
        growthReview = null;
        bindingReview = null;
        lldSelections = {};
        patternEdits = Object.fromEntries(latest.patterns.map((row) => [fieldKey(row.field), { action: '', value: '' }]));
      }
      setup = latest;
      await findHosts();
    }).then(async () => {
      await tick();
      if (document.activeElement === document.body) nameInput?.focus();
    });
  }

  const sample = $derived(sampleIndex === '' ? undefined : setup?.growth_samples[Number(sampleIndex)]);
  function datasetRows(row: SeriesOption): SeriesOption[] {
    return setup?.growth_samples.filter((option) => option.dataset_index === row.dataset_index &&
      option.field.widget.page_index === row.field.widget.page_index &&
      option.field.widget.widget_index === row.field.widget.widget_index) ?? [];
  }
  function canGrowPair(row: SeriesOption): boolean {
    return canGrowSeriesPair(datasetRows(row).map((option) => choices[option.hostid]), setup?.keep_pair_growth === true);
  }
  function extraHostReason(row: SeriesOption, hostid: string): MessageId | null {
    if (hostid === row.hostid || datasetRows(row).some((option) => choices[option.hostid] === 'keep' && option.hostid === hostid)) {
      return 'clone.growth.host_source_used';
    }
    return Object.values(choices).includes(hostid) ? 'clone.growth.host_selected_used' : null;
  }
  const growth = $derived(sample && extraHost ? { sample: sample.field, target_hostid: extraHost } : null);
  const canCheckBindings = $derived(setup !== null && connected && setup.unattributed === 0 &&
    setup.hosts.every((host) => !!choices[host.hostid]) &&
    (growth !== null || setup.hosts.some((host) => choices[host.hostid] !== 'keep')) &&
    (sampleIndex === '' || (growth !== null && sample !== undefined && canGrowPair(sample) &&
      extraHostReason(sample, extraHost) === null)));
  const bindingSignature = $derived(JSON.stringify({ choices, growth }));
  const lldRows = $derived(bindingReview?.signature === bindingSignature ? bindingReview.rows : null);
  const lldChoices = $derived((lldRows ?? []).flatMap((row) => {
    const itemid = lldSelections[row.fingerprint];
    return itemid ? [{ field: row.field, slot_id: row.slot_id, fingerprint: row.fingerprint, itemid }] : [];
  }));
  const patternChoices = $derived.by(() => {
    const choices: PatternChoice[] = [];
    if (!setup) return choices;
    for (const row of setup.patterns) {
      const edit = patternEdits[fieldKey(row.field)];
      if (!edit?.action) continue;
      if (edit.action === 'keep' && !setup.review_visible_patterns) {
        choices.push({ field: row.field, decision: { action: 'keep' } });
        continue;
      }
      const preview = currentPatternReview(row, edit);
      if (preview && !preview.result.truncated &&
          (preview.acknowledgeOutside || !preview.result.matches.some(item => item.outside))) {
        choices.push({ field: row.field, decision: {
          action: 'replace', target_pattern: preview.value, fingerprint: preview.result.fingerprint,
          acknowledge_visible_outside: preview.acknowledgeOutside
        } });
      }
    }
    return choices;
  });
  const canPrepare = $derived(canCheckBindings && name.trim() !== '' && lldRows !== null &&
    lldRows.length === lldChoices.length && setup?.patterns.length === patternChoices.length);
  const canPreview = $derived(canPrepare && growth !== null);
  const signature = $derived(JSON.stringify({ name: name.trim(), bindingSignature, patternChoices, lldChoices }));
  const currentReview = $derived(growth !== null && growthReview?.signature === signature ? growthReview.preview : null);
  const canSave = $derived(canPrepare && (sampleIndex === '' || (canPreview && currentReview !== null)));

  function setupBody(input: Setup) {
    return {
      revision: input.revision, source_fingerprint: input.source_fingerprint, name: name.trim(),
      hosts: Object.fromEntries(input.hosts.map((host) => [
        host.hostid, choices[host.hostid] === 'keep' ? null : choices[host.hostid]
      ])),
      pattern_choices: patternChoices,
      growth,
      lld_choices: lldChoices
    };
  }

  function fieldKey(field: FieldAddress): string {
    return JSON.stringify([field.widget.page_index, field.widget.widget_index, field.field_name]);
  }

  function currentPatternReview(row: PatternRequirement, edit: PatternEdit): PatternEdit['review'] | null {
    const value = edit.action === 'keep' ? row.source_pattern : edit.value;
    return edit.review?.signature === bindingSignature && edit.review.value === value &&
      edit.review.action === edit.action ? edit.review : null;
  }

  function previewPattern(row: PatternRequirement): void {
    if (!setup || !canCheckBindings) return;
    const edit = patternEdits[fieldKey(row.field)];
    if (!edit?.action || (edit.action === 'keep' && !setup.review_visible_patterns)) return;
    const action = edit.action;
    const value = action === 'keep' ? row.source_pattern : edit.value;
    if (!value.trim()) return;
    const signature = bindingSignature;
    const body = { setup: setupBody(setup), field: row.field, target_pattern: value };
    void run(async () => {
      edit.review = undefined;
      const result = await request<PatternPreview>(`${path}/preview-pattern`, body);
      edit.review = { signature, value, action, result, acknowledgeOutside: false };
    });
  }

  function reviewBindings(): void {
    if (!setup || !canCheckBindings) return;
    const body = setupBody(setup);
    const reviewed = bindingSignature;
    void run(async () => {
      bindingReview = null;
      const result = await request<{ lld_rows: LldRow[] }>(`${path}/review-bindings`, body);
      lldSelections = Object.fromEntries(result.lld_rows.flatMap((row) => {
        const itemid = lldSelections[row.fingerprint];
        return itemid && row.candidates.some((item) => item.itemid === itemid) ? [[row.fingerprint, itemid]] : [];
      }));
      bindingReview = { signature: reviewed, rows: result.lld_rows };
    });
  }

  function previewGrowth(): void {
    if (!setup || !canPreview) return;
    const body = setupBody(setup);
    const reviewedSignature = signature;
    void run(async () => {
      growthReview = null;
      const preview = await request<GrowthPreview>(`${path}/preview-growth`, body);
      growthReview = { signature: reviewedSignature, preview };
    });
  }

  function save(): void {
    if (!setup || !canSave) return;
    const body = { ...setupBody(setup), growth_fingerprint: currentReview?.fingerprint ?? null };
    void run(async () => {
      saved = await request<Saved>(path, body);
      kept = false;
      copySourceAccess = true;
      outcome = null;
      comparisonOpen = true;
      remember(saved.clone_id);
      await tick();
      if (document.activeElement === document.body) savedHeading?.focus();
    });
  }

  function makePlan(): void {
    if (!saved || !writable || saved.blocked || saved.missing_contracts.length > 0 || (saved.kept_digest !== null && !kept)) return;
    const draft = saved;
    void run(async () => {
      const next = await request<Plan>(`${path}/${encodeURIComponent(draft.clone_id)}/plan`, {
        kept_digest: kept ? draft.kept_digest : null,
        ...(draft.can_copy_source_access ? { copy_source_access: copySourceAccess } : {})
      });
      acknowledgePublicAccess = false;
      accessChoices = next.access ? await publication.accessChoices().catch(() => null) : null;
      plan = next;
    });
  }

  function cancelPlan(): void {
    const current = plan;
    plan = null;
    if (current) {
      void run(async () => publication.discard(localId, current.handle)).then(async () => {
        await tick();
        if (document.activeElement === document.body) document.getElementById('clone-plan-trigger')?.focus();
      });
    }
  }

  function confirm(): void {
    if (!plan || !saved || busy || (plan.access?.private === false && !acknowledgePublicAccess)) return;
    const current = plan;
    const keptDigest = kept ? saved.kept_digest : null;
    plan = null;
    void run(async () => {
      outcome = await publication.confirm(localId, {
        handle: current.handle, plan_id: current.plan_id, name: current.name,
        kept_digest: keptDigest, confirmed: true,
        ...(current.access?.private === false ? { acknowledge_public_access: true } : {})
      });
    });
  }

  function edit(): void {
    if (!connected) return;
    // Keep the saved branch and URL until the replacement draft is saved.
    saved = null;
    outcome = null;
    begin();
  }

  const extensionPath = $derived(saved ? `${path}/${encodeURIComponent(saved.clone_id)}/growth` : null);
  const extensionSelection = $derived(extensionSample === '' ? undefined : extensionOptions?.[Number(extensionSample)]);
  const extensionHostEligible = $derived(extensionHosts.some((host) => host.hostid === extensionHost && host.unavailable_reason === null));
  const extensionSignature = $derived(JSON.stringify([saved?.local_fingerprint, extensionSample, extensionHost]));
  const currentExtension = $derived(extensionReview?.signature === extensionSignature ? extensionReview.preview : null);

  function beginExtension(): void {
    if (!extensionPath || !saved || !connected) return;
    const url = extensionPath;
    const draft = saved;
    void run(async () => {
      if (!await findExtensionHosts(draft)) return;
      let options: SeriesOption[];
      try { options = await request<SeriesOption[]>(url); }
      catch (error) {
        if (publicationFailure(error).code === 'clone_growth_selection_invalid') {
          cancelExtension();
          saved = await request<Saved>(`${path}/${encodeURIComponent(draft.clone_id)}`);
          outcome = saved.last_outcome === null ? null : outcomeFromWire(saved.last_outcome);
          kept = false;
        }
        throw error;
      }
      if (saved?.clone_id === draft.clone_id && saved.local_fingerprint === draft.local_fingerprint) extensionOptions = options;
    });
  }

  async function findExtensionHosts(draft: Saved): Promise<boolean> {
    const previous = extensionHost;
    extensionHosts = []; extensionHost = ''; extensionReview = null; extensionTruncated = false;
    const params = new URLSearchParams({ search: search.trim(), expected_local_fingerprint: draft.local_fingerprint });
    const found = await request<ExtensionHosts>(`${path}/${encodeURIComponent(draft.clone_id)}/growth/hosts?${params}`);
    if (!extensionSearchCurrent(draft, saved, found.local_fingerprint)) return false;
    extensionHosts = found.hosts; extensionTruncated = found.truncated;
    if (found.hosts.some((host) => host.hostid === previous && host.unavailable_reason === null)) extensionHost = previous;
    return true;
  }

  function cancelExtension(): void {
    extensionOptions = null;
    extensionHosts = [];
    extensionTruncated = false;
    extensionSample = '';
    extensionHost = '';
    extensionReview = null;
  }

  function extendGrowth(commit: boolean): void {
    if (!connected || !saved || !extensionPath || !extensionSelection || !extensionHostEligible || (commit && !currentExtension)) return;
    const url = extensionPath;
    const reviewed = extensionSignature;
    const body = {
      expected_local_fingerprint: saved.local_fingerprint,
      growth: { sample: extensionSelection.field, target_hostid: extensionHost },
      growth_fingerprint: commit ? currentExtension?.fingerprint : null
    };
    void run(async () => {
      extensionReview = null;
      if (commit) {
        saved = await request<Saved>(url, body);
        kept = false;
        comparisonOpen = true;
        cancelExtension();
      } else {
        extensionReview = { signature: reviewed, preview: await request<GrowthPreview>(url, body) };
      }
    });
  }

  function reconcile(): void {
    if (!outcome || !connected) return;
    const id = outcome.operation_id;
    void run(async () => { outcome = await publication.reconcile(id); });
  }
</script>

{#snippet seriesReview(review: Pick<GrowthPreview, 'before' | 'after'>)}
  <CloneSeriesReview {i18n} before={review.before} after={review.after} />
{/snippet}

<section class:clone-has-preview={visible && !!previewPage} aria-labelledby="clone-title">
  <div class="clone-controls">
  <h2 id="clone-title">{i18n.t('clone.title')}</h2>
  {#if !visible}
    <Button {i18n} label={{ id: 'clone.open' }} onclick={begin} disabled={!connected} />
  {:else if saved}
    <h3 bind:this={savedHeading} tabindex="-1">{saved.name}</h3>
    <p>{i18n.t('clone.summary', { pages: saved.pages, widgets: saved.widgets, changes: saved.changed })}</p>
    {#if saved.can_copy_source_access}
      <label><input type="checkbox" bind:checked={copySourceAccess} disabled={busy || plan !== null} /> {i18n.t('clone.copy_source_access')}</label>
    {:else}
      <p>{i18n.t('clone.private_copy')}</p>
    {/if}
    <ul aria-label={i18n.t('clone.targets')}>{#each saved.targets as target}<li>{target}</li>{/each}</ul>
    {#each saved.growth ?? [] as review (fieldKey(review.sample))}
      <fieldset>
        <legend>{growthReviewLabel(i18n, review, saved.growth ?? [])}</legend>
        {@render seriesReview(review)}
      </fieldset>
    {/each}
    {#if extensionOptions !== null}
      <fieldset class="mapping">
        <legend>{i18n.t('clone.growth.extend')}</legend>
        <p>{i18n.t('clone.growth.help')}</p>
        <form onsubmit={(event) => { event.preventDefault(); if (saved) void run(async () => { await findExtensionHosts(saved!); }); }}>
          <label class="mapping">{i18n.t('clone.search')} <input bind:value={search} maxlength="128" disabled={busy} /></label>
          <button type="submit" disabled={busy || !connected}>{i18n.t('clone.find')}</button>
        </form>
        {#if extensionTruncated}<p>{i18n.t('clone.narrow_search')}</p>{/if}
        {#if extensionOptions.length === 0}<p role="status">{i18n.t('clone.growth.no_eligible')}</p>{/if}
        <label class="mapping">{i18n.t('clone.growth.sample')}
          <select bind:value={extensionSample} disabled={busy}>
            <option value="">{i18n.t('clone.choose')}</option>
            {#each extensionOptions as row, index}
              <option value={String(index)}>{growthOptionLabel(i18n, row, extensionOptions)}</option>
            {/each}
          </select>
        </label>
        {#if extensionSelection}
          <label class="mapping">{i18n.t('clone.growth.host')}
            <select bind:value={extensionHost} disabled={busy}>
              <option value="">{i18n.t('clone.choose')}</option>
              {#each extensionHosts as host (host.hostid)}
                <option value={host.hostid} disabled={host.unavailable_reason !== null}>{host.name}{host.unavailable_reason !== null ? ` · ${i18n.t(host.unavailable_reason === 'source' ? 'clone.growth.host_source_used' : 'clone.growth.host_selected_used')}` : ''}</option>
              {/each}
            </select>
          </label>
        {/if}
        <div aria-live="polite">{#if currentExtension}{@render seriesReview(currentExtension)}{/if}</div>
        <div class="actions">
          <Button {i18n} label={{ id: 'clone.growth.preview' }} onclick={() => extendGrowth(false)} disabled={busy || !extensionSelection || !extensionHostEligible} />
          <Button {i18n} variant="primary" label={{ id: 'clone.save' }} onclick={() => extendGrowth(true)} disabled={busy || currentExtension === null} />
          <Button {i18n} label={{ id: 'clone.cancel' }} onclick={cancelExtension} disabled={busy} />
        </div>
      </fieldset>
    {/if}
    {#if saved.kept_fields.length}
      <h4>{i18n.t('clone.kept')}</h4>
      <ul>{#each saved.kept_fields as field}<li><code>{field}</code></li>{/each}</ul>
    {/if}
    {#if saved.kept_digest !== null}
      <label><input type="checkbox" bind:checked={kept} disabled={busy || plan !== null} /> {i18n.t('clone.confirm_kept')}</label>
    {/if}
    {#if saved.blocked || saved.missing_contracts.length}
      <p role="status">{i18n.t('clone.blocked')}</p>
    {:else if !writable}
      <p>{i18n.t('clone.read_only')}</p>
    {/if}
    <div class="actions">
      <Button {i18n} id="clone-edit-trigger" label={{ id: 'clone.edit' }} onclick={edit} disabled={busy || !connected || plan !== null || extensionOptions !== null} />
      {#if saved.can_extend_growth && extensionOptions === null}
        <Button {i18n} label={{ id: 'clone.growth.extend' }} onclick={beginExtension} disabled={busy || !connected || plan !== null} />
      {/if}
      <Button {i18n} id="clone-plan-trigger" variant="primary" label={{ id: 'clone.plan' }} onclick={makePlan}
        disabled={busy || plan !== null || extensionOptions !== null || !writable || !!saved.blocked || saved.missing_contracts.length > 0 || (saved.kept_digest !== null && !kept) || outcome?.sent === true} />
    </div>
    {@const comparisonPath = `${path}/${encodeURIComponent(saved.clone_id)}/comparison`}
    <details class="clone-comparison" bind:open={comparisonOpen}>
      <summary>{i18n.t('clone.compare.title')}</summary>
      {#if comparisonOpen}
        {#key `${comparisonPath}:${saved.local_fingerprint}:${outcome?.operation_id ?? ''}:${outcome?.state ?? ''}`}
          <CloneComparison {i18n} {onjournal} load={() => request<CloneComparisonData>(comparisonPath)} />
        {/key}
      {/if}
    </details>
  {:else if setup}
    <p>{i18n.t('clone.mapping.help')}</p>
    <label class="mapping">{i18n.t('clone.name')} <input bind:this={nameInput} bind:value={name} maxlength="255" disabled={busy} /></label>
    <form onsubmit={(event) => { event.preventDefault(); void run(findHosts); }}>
      <label class="mapping">{i18n.t('clone.search')} <input bind:value={search} maxlength="128" disabled={busy} /></label>
      <button type="submit" disabled={busy || !connected}>{i18n.t('clone.find')}</button>
    </form>
    {#if truncated}<p>{i18n.t('clone.narrow_search')}</p>{/if}
    {#each setup.hosts as source (source.hostid)}
      <label class="mapping">
        {i18n.t('clone.target_for', { host: source.name })}
        <select bind:value={choices[source.hostid]} disabled={busy}>
          <option value="">{i18n.t('clone.choose')}</option>
          <option value="keep">{i18n.t('clone.keep_source')}</option>
          {#each hosts.filter((host) => host.hostid !== source.hostid) as host (host.hostid)}
            {@const used = setup.hosts.some((other) => other.hostid !== source.hostid && choices[other.hostid] === host.hostid)}
            <option value={host.hostid} disabled={used}>{host.name}{used ? ` · ${i18n.t('clone.growth.host_selected_used')}` : ''}</option>
          {/each}
        </select>
      </label>
    {/each}
    {#if setup.growth_samples.length}
      <fieldset class="mapping">
        <legend>{i18n.t('clone.growth.title')}</legend>
        <p>{i18n.t('clone.growth.help')}</p>
        {#if !setup.growth_samples.some(canGrowPair) || (sample && !canGrowPair(sample))}
          <p id="clone-growth-pair" role="status">{i18n.t(setup.keep_pair_growth ? 'clone.growth.keep_or_replace_pair' : 'clone.growth.replace_pair')}</p>
        {/if}
        <label class="mapping">{i18n.t('clone.growth.sample')}
          <select bind:value={sampleIndex} disabled={busy} aria-describedby={!setup.growth_samples.some(canGrowPair) || (sample && !canGrowPair(sample)) ? 'clone-growth-pair' : undefined}>
            <option value="">{i18n.t('clone.growth.none')}</option>
            {#each setup.growth_samples as row, index}
              <option value={String(index)} disabled={!canGrowPair(row)}>{growthOptionLabel(i18n, row, setup.growth_samples)}</option>
            {/each}
          </select>
        </label>
        {#if sample}
          <label class="mapping">{i18n.t('clone.growth.host')}
            <select bind:value={extraHost} disabled={busy}>
              <option value="">{i18n.t('clone.choose')}</option>
              {#each hosts as host (host.hostid)}
                {@const reason = extraHostReason(sample, host.hostid)}
                <option value={host.hostid} disabled={reason !== null}>{host.name}{reason ? ` · ${i18n.t(reason)}` : ''}</option>
              {/each}
            </select>
          </label>
        {/if}
        <div aria-live="polite">
          {#if currentReview}{@render seriesReview(currentReview)}{/if}
        </div>
      </fieldset>
    {/if}
    <Button {i18n} label={{ id: 'clone.lld.review' }} onclick={reviewBindings} disabled={busy || !canCheckBindings} />
    {#if !busy && !canCheckBindings}
      <p role="status" class="muted">{i18n.t(!connected ? 'clone.mapping.connect_required' : setup.unattributed > 0 ? 'clone.mapping.unsupported_sources' : setup.hosts.some((host) => !choices[host.hostid]) ? 'clone.mapping.choose_hosts' : growth === null && setup.hosts.every((host) => choices[host.hostid] === 'keep') ? 'clone.mapping.choose_change' : 'clone.mapping.review_growth')}</p>
    {/if}
    <div aria-live="polite">
      {#if lldRows?.length === 0}<p>{i18n.t('clone.lld.none_required')}</p>{/if}
    </div>
    {#each lldRows ?? [] as row (row.fingerprint)}
      <fieldset class="mapping">
        <legend>{i18n.t('clone.lld.row', { page: row.field.widget.page_index + 1, widget: row.field.widget.widget_index + 1, host: row.target_host })}</legend>
        <p>{row.source_host} · {row.source.name} <code>{row.source.key}</code></p>
        {#if row.prototype_key}<p>{i18n.t('clone.lld.prototype')} <code>{row.prototype_key}</code></p>{/if}
        {#each row.candidates as candidate (candidate.itemid)}
          <label class="lld-choice">
            <input type="radio" name={`clone-lld-${row.fingerprint}`} value={candidate.itemid}
              checked={lldSelections[row.fingerprint] === candidate.itemid}
              onchange={() => { lldSelections[row.fingerprint] = candidate.itemid; }}
              disabled={busy || candidate.value_type !== row.source.value_type} />
            <span>{candidate.name} · <code>{candidate.key}</code><br />
              {valueTypeText(i18n, candidate.value_type)}{candidate.units ? ` · ${candidate.units}` : ''}
              {#if candidate.value_type !== row.source.value_type} · {i18n.t('bindings.reason.value_type_incompatible')}{/if}</span>
          </label>
        {:else}
          <p>{i18n.t('bindings.candidates.none')}</p>
        {/each}
      </fieldset>
    {/each}
    {#if setup.patterns.length}
      <h3>{i18n.t('clone.pattern.title')}</h3>
      {#each setup.patterns as row (fieldKey(row.field))}
        {@const edit = patternEdits[fieldKey(row.field)]}
        {@const review = currentPatternReview(row, edit)}
        {@const preview = review?.result}
        <fieldset class="mapping">
          <legend>{i18n.t(row.kind === 'host' ? 'clone.pattern.host_row' : 'clone.pattern.item_row', {
            page: row.field.widget.page_index + 1, widget: row.field.widget.widget_index + 1
          })}</legend>
          <p><code>{row.source_pattern}</code></p>
          <details><summary>{i18n.t('clone.mapping.technical')}</summary><code>{row.field.field_name}</code></details>
          <label class="mapping">{i18n.t('clone.pattern.decision')}
            <select bind:value={edit.action} disabled={busy} onchange={() => { edit.review = undefined; }}>
              <option value="">{i18n.t('clone.pattern.choose')}</option>
              <option value="keep">{i18n.t('clone.pattern.keep')}</option>
              <option value="replace">{i18n.t('clone.pattern.replace')}</option>
            </select>
          </label>
          {#if edit.action === 'keep'}
            <p>{i18n.t('clone.keep_patterns')}</p>
          {:else if edit.action === 'replace'}
            <label class="mapping">{i18n.t('clone.pattern.value')}
              <input type="text" maxlength="255" bind:value={edit.value} disabled={busy} oninput={() => { edit.review = undefined; }} />
            </label>
          {/if}
          {#if edit.action === 'replace' || (edit.action === 'keep' && setup.review_visible_patterns)}
            <p>{i18n.t(setup.review_visible_patterns ? 'clone.pattern.visible_scope' : 'clone.pattern.scope')}</p>
            <Button {i18n} label={{ id: 'clone.pattern.preview' }} onclick={() => previewPattern(row)}
              disabled={busy || !canCheckBindings || (edit.action === 'replace' && !edit.value.trim())} />
            <div aria-live="polite">
              {#if preview}
                <p>{i18n.t(setup.review_visible_patterns ? 'portable_review.matches' : 'clone.pattern.count', { count: preview.match_count })}</p>
                {#if preview.matches.length}
                  <ul>{#each preview.matches as item}
                    <li>{!item.name || item.host === item.name ? item.host : `${item.host} · ${item.name}`}
                      {#if item.outside} · {i18n.t('portable_review.outside')}{/if}
                    </li>
                  {/each}</ul>
                {/if}
                {#if preview.truncated}<p>{i18n.t('clone.pattern.truncated')}</p>{/if}
                {#if review && preview.matches.some(item => item.outside)}
                  <label><input type="checkbox" bind:checked={review.acknowledgeOutside} disabled={busy} />
                    {i18n.t('portable_review.acknowledge_outside')}
                  </label>
                {/if}
              {/if}
            </div>
          {/if}
        </fieldset>
      {/each}
    {/if}
    {#if setup.unattributed > 0}<p role="status">{i18n.t('clone.blocked')}</p>{/if}
    {#if sample}<Button {i18n} label={{ id: 'clone.growth.preview' }} onclick={previewGrowth} disabled={busy || !canPreview} />{/if}
    <Button {i18n} variant="primary" label={{ id: 'clone.save' }} onclick={save} disabled={busy || !canSave} />
    {#if !busy && !canSave && canCheckBindings}
      <p role="status" class="muted">{i18n.t(!name.trim() ? 'clone.mapping.name_required' : lldRows === null ? 'clone.mapping.check_required' : lldRows.length !== lldChoices.length ? 'clone.mapping.select_instances' : setup.patterns.length !== patternChoices.length ? 'clone.mapping.review_patterns' : 'clone.mapping.review_growth')}</p>
    {/if}
  {:else if !busy}
    <Button {i18n} label={{ id: 'clone.open' }} onclick={begin} disabled={!connected} />
  {/if}
  {#if busy}<p role="status">{i18n.t('clone.working')}</p>{/if}
  {#if failure}
    {@const message = failure.code === 'clone_growth_selection_invalid' && extensionOptions !== null ? 'clone.growth.extension_invalid' : setupErrors[failure.code]}
    <p role="alert">{message ? i18n.t(message) : resolveText(i18n, publicationCodeText(i18n, failure))}</p>
  {/if}
  {#if outcome}
    <p role="status">{resolveText(i18n, resultBody(i18n, outcome.state, outcome.kind, outcome.evidence, outcome.invalidated))}</p>
    {#if outcome.clone_source_check}
      <p>{i18n.t(outcome.clone_source_check === 'current' ? 'clone.source_current' :
        outcome.clone_source_check === 'changed' ? 'clone.source_changed' : 'clone.source_unavailable')}</p>
    {/if}
    {#if outcome.entry?.progress === 'needs_reconciliation'}
      <Button {i18n} label={{ id: 'clone.reconcile' }} onclick={reconcile} disabled={busy || !connected} />
    {/if}
  {/if}
  </div>
  {#if visible && previewPage}
    <aside class="clone-source-preview" aria-labelledby="clone-source-preview-title">
      <h3 id="clone-source-preview-title">{i18n.t('clone.mapping.preview_title')}</h3>
      <p class="muted">{i18n.t('clone.mapping.preview_help')}</p>
      {#if previewPage.widgets.some((widget) => staticWidgetShape(widget.type))}<p class="muted">{i18n.t('draft.preview.static_note')}</p>{/if}
      {#if draft.pages.length > 1}
        <label for="clone-preview-page">{i18n.t('draft.overview.preview_page')}</label>
        <select id="clone-preview-page" bind:value={previewPageIndex}>
          {#each draft.pages as page, index (page.id)}<option value={index}>{numberedPageName(i18n, page.name, index + 1)}</option>{/each}
        </select>
      {/if}
      <div class="preview-canvas" style:aspect-ratio={previewAspectRatio(DEFAULT_SCREEN_WIDTH, previewRows)}>
        {#each previewPage.widgets as widget (widget.id)}
          {@const box = widgetBox(widget, previewRows)}
          <div class="preview-widget" class:graph-preview={widget.type === 'svggraph'} style:left={`${box.left}%`} style:width={`${box.width}%`} style:top={`${box.top}%`} style:height={`${box.height}%`}>
            <span class={previewShowsHeader(widget) ? 'widget-name' : 'visually-hidden'}>{displayName(widget.name, widgetTypeName(i18n, widget.type))}</span>
            {#if widget.type === 'svggraph'}<GraphAppearance {i18n} appearance={widget.graph_appearance} />{:else if widget.type === 'item'}<ItemAppearance {i18n} {widget} />{:else if staticWidgetShape(widget.type)}<StaticWidgetAppearance {i18n} type={widget.type} appearance={widget.static_appearance} />{:else}<span class="muted">{widgetTypeName(i18n, widget.type)}</span>{/if}
          </div>
        {/each}
      </div>
    </aside>
  {/if}
</section>

<Dialog {i18n} id="clone-confirm" title={{ id: 'clone.confirm_title' }}
  description={{ id: 'publication.confirm.question_create', params: { name: plan?.name ?? '' } }}
  open={plan !== null} onclose={cancelPlan}>
  {#if plan}
    {#if plan.access}
      <DashboardAccessSummary {i18n} access={plan.access} choices={accessChoices} label={i18n.t('publication.access.after')} />
      {#if plan.access_visible_only}<p>{i18n.t('clone.copied_access_visible_part')}</p>{/if}
      {#if !plan.access.private}
        <label><input type="checkbox" bind:checked={acknowledgePublicAccess} /> {i18n.t('publication.access.public_warning')}</label>
      {/if}
    {:else}
      <p>{i18n.t('clone.private_copy')}</p>
    {/if}
  {/if}
  {#snippet actions()}
    <Button {i18n} label={{ id: 'clone.cancel' }} onclick={cancelPlan} />
    <Button {i18n} variant="primary" label={{ id: 'clone.write' }} onclick={confirm}
      disabled={plan?.access?.private === false && !acknowledgePublicAccess} />
  {/snippet}
</Dialog>

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    align-items: start;
    gap: var(--space-3, .75rem);
    overflow-wrap: anywhere;
  }
  .clone-has-preview { grid-template-columns: minmax(0, 1fr) minmax(18rem, 1fr); }
  .clone-controls { display: grid; justify-items: start; gap: var(--space-3, .75rem); min-inline-size: 0; }
  .clone-controls > *, form > label { min-inline-size: 0; max-inline-size: 100%; }
  .clone-controls > .mapping, .clone-controls > form { inline-size: min(100%, 48rem); }
  .clone-controls > form > .mapping { flex: 1 1 18rem; }
  .clone-source-preview { min-inline-size: 0; position: sticky; top: var(--space-3); }
  @media (max-width: 64rem) { .clone-has-preview { grid-template-columns: minmax(0, 1fr); } .clone-source-preview { position: static; } }
  .actions, form { display: flex; flex-wrap: wrap; gap: var(--space-2, .5rem); align-items: end; }
  .mapping { display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--space-1, .25rem); }
  fieldset { min-inline-size: 0; max-inline-size: 100%; margin-inline: 0; }
  input:not([type='checkbox']), select, button { min-block-size: 32px; min-inline-size: 0; max-inline-size: 100%; }
  label:has(input[type='checkbox']) { min-block-size: 32px; display: inline-flex; align-items: center; gap: .5rem; }
  .lld-choice { min-block-size: 32px; display: flex; align-items: center; gap: .5rem; }
  .clone-comparison { inline-size: 100%; }
  .clone-comparison summary { min-block-size: 32px; }
</style>
