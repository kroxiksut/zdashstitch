<script lang="ts">
  import { Dialog } from '../components';
  import type { I18n } from '../i18n';
  import type { DraftPage, DraftWidget } from '../shell/drafts';
  import { DEFAULT_SCREEN_WIDTH, previewAspectRatio } from '../shell/preview';
  import { displayName, widgetTypeName } from '../shell/format';
  import GraphAppearance from '../shell/GraphAppearance.svelte';
  import ItemAppearance from '../shell/ItemAppearance.svelte';
  import StaticWidgetAppearance from '../shell/StaticWidgetAppearance.svelte';
  import { previewShowsHeader, staticWidgetShape } from '../shell/static-widget-preview';
  import { firstAvailableWorkcopyPosition, workcopyPlacementPreview } from './workcopy-blueprint-preview';
  import { blueprintAppearance, readableWidgetColor } from './blueprint-appearance';
  import BlueprintVisual from './BlueprintVisual.svelte';
  import {
    createCatalogClient, reusableId, type CatalogMetric, type CatalogSummary,
    type CopyBlueprintMetric, type CopyBlueprintPreview, type CopyBlueprintRequest, type ReusableEntry
  } from './client';
  import { displayReusableName, reusableError } from './reusable';

  let { i18n, id, serverVersion, pageId, page, connected, rebind, onchanged }: {
    i18n: I18n; id: string; serverVersion: string; pageId: string; page: DraftPage; connected: boolean; rebind?: DraftWidget; onchanged: () => void;
  } = $props();
  const client = createCatalogClient();
  let open = $state(false);
  let busy = $state(false);
  let entries = $state<ReusableEntry[]>([]);
  let catalogs = $state<CatalogSummary[]>([]);
  let inventory = $state<Record<number, CatalogMetric[]>>({});
  let hosts = $state<Array<{ hostid: string; name: string }>>([]);
  let search = $state('');
  let truncated = $state(false);
  let chosen = $state('');
  let roles = $state<CopyBlueprintRequest['roles']>({});
  let choices = $state<Record<string, { catalog: string; metric: string; itemid: string }>>({});
  let lldCandidates = $state<Record<string, Array<{ itemid: string; name: string; key: string }>>>({});
  let patterns = $state<Record<string, string>>({});
  let acknowledgeOutside = $state(false);
  let x = $state<number | undefined>(0);
  let y = $state<number | undefined>(0);
  let noSuggestedPlace = $state(false);
  let revision = $state(0);
  let preview = $state<{ request: CopyBlueprintRequest; result: CopyBlueprintPreview } | null>(null);
  let allowUnbound = $state(false);
  let message = $state('');
  const entry = $derived(entries.find((candidate) => reusableId(candidate.asset) === chosen));
  const blueprint = $derived(entry?.asset.kind === 'widget_blueprint' ? entry.asset.document : null);
  const title = $derived(rebind ? 'reusable.blueprint_rebind' : 'reusable.blueprint_action');
  const placement = $derived(preview && page.id === pageId ? workcopyPlacementPreview(page.widgets, preview.result.widget, rebind?.id) : null);
  const selectedAppearance = $derived(blueprint ? blueprintAppearance(blueprint, preview?.request.patterns) : null);
  const previewHosts = $derived.by(() => {
    if (!preview) return [];
    const ids = new Set(Object.values(preview.request.roles).flatMap((role) => [role.host, ...Object.values(role.slots)]).filter((value): value is string => !!value));
    return [...ids].map((hostid) => hosts.find((host) => host.hostid === hostid)?.name).filter((name): name is string => !!name);
  });
  const previewMetrics = $derived.by(() => {
    if (!preview) return [];
    return Object.values(preview.request.metrics).flatMap((choice) => {
      if (!choice) return [];
      const index = catalogs.findIndex((catalog) => catalog.catalog_id === choice.catalog_id && catalog.version === choice.version);
      const metric = inventory[index]?.find((item) => item.id === choice.metric_id);
      const instance = choice.itemid ? Object.values(lldCandidates).flat().find((item) => item.itemid === choice.itemid) : undefined;
      return instance?.name ? [instance.name] : metric?.name ? [metric.name] : [];
    });
  });

  async function run(action: () => Promise<void>): Promise<void> {
    if (busy) return;
    busy = true;
    message = '';
    try { await action(); }
    catch (error) { message = reusableError(i18n, error); }
    finally { busy = false; }
  }

  function show(): void {
    open = true; chosen = ''; preview = null; inventory = {}; hosts = []; search = ''; truncated = false; noSuggestedPlace = false;
    x = rebind?.x ?? 0;
    y = rebind?.y ?? 0;
    void run(async () => {
      const [objects, library, draft] = await Promise.all([client.reusable(), client.list(), client.copyStyleState(id)]);
      entries = objects.filter((item) => item.asset.kind === 'widget_blueprint'
        && item.asset.document.adapter === serverVersion.split('.').slice(0, 2).join('.')
        && (!rebind || item.asset.document.blueprint_id === rebind.blueprint_id));
      catalogs = library;
      revision = draft.revision;
      if (rebind && entries[0]) {
        chosen = reusableId(entries[0].asset);
        choose();
      }
    });
  }

  function choose(): void {
    preview = null;
    noSuggestedPlace = false;
    if (!rebind && blueprint?.default_size) {
      const position = firstAvailableWorkcopyPosition(page.widgets, blueprint.default_size.width, blueprint.default_size.height);
      x = position?.x;
      y = position?.y;
      noSuggestedPlace = position === null;
    }
    roles = Object.fromEntries((blueprint?.parameters.roles ?? []).map((role) => [
      role.param, { host: null, slots: Object.fromEntries((role.slots ?? []).map((slot) => [slot, null])) }
    ]));
    choices = Object.fromEntries((blueprint?.parameters.metrics ?? []).map((metric) => [metric.param, { catalog: '', metric: '', itemid: '' }]));
    lldCandidates = {};
    patterns = Object.fromEntries((blueprint?.fields ?? []).filter((field) => field.field_type === 1
      && ['host', 'metric'].includes(field.value.kind)).map((field) => [field.name, '']));
    acknowledgeOutside = false;
  }

  function selectCatalog(param: string): void {
    preview = null;
    choices[param].metric = '';
    choices[param].itemid = '';
    delete lldCandidates[param];
    if (!choices[param].catalog) return;
    const index = Number(choices[param].catalog);
    const catalog = catalogs[index];
    if (inventory[index] || !catalog) return;
    void run(async () => { inventory[index] = (await client.catalog(catalog.catalog_id, catalog.version)).metrics; });
  }

  function clearHostReview(): void {
    preview = null;
    lldCandidates = {};
    for (const choice of Object.values(choices)) choice.itemid = '';
  }

  function selectedMetric(param: string): CatalogMetric | undefined {
    const choice = choices[param];
    if (!choice?.catalog) return undefined;
    return inventory[Number(choice.catalog)]?.find((metric) => metric.id === choice.metric);
  }

  function lldHost(param: string): string | null {
    const uses = blueprint?.fields.filter((field) => field.value.kind === 'metric' && field.value.metric === `$${param}`) ?? [];
    const selected = uses.map((field) => {
      const role = roles[field.value.role?.replace(/^\$/, '') ?? ''];
      return field.value.selection === 'one' ? role?.host : role?.slots[field.value.slot_id ?? ''];
    });
    return selected.length > 0 && selected[0] && selected.every((host) => host === selected[0]) ? selected[0] : null;
  }

  function reviewLld(param: string): void {
    const hostid = lldHost(param);
    const choice = choices[param];
    const catalog = catalogs[Number(choice?.catalog)];
    if (!hostid || !choice?.metric || !catalog) return;
    choice.itemid = '';
    preview = null;
    void run(async () => {
      lldCandidates[param] = await client.copyBlueprintLld(id, {
        revision, hostid, catalog_id: catalog.catalog_id, version: catalog.version, metric_id: choice.metric
      });
    });
  }

  function findHosts(): void {
    if (!connected) return;
    void run(async () => {
      const result = await client.copyBlueprintHosts(id, search);
      hosts = [...new Map([...hosts, ...result.hosts].map((host) => [host.hostid, host])).values()];
      truncated = result.truncated;
    });
  }

  function review(): void {
    if (!blueprint || !entry || x === undefined || y === undefined) return;
    allowUnbound = false;
    const metrics: Record<string, CopyBlueprintMetric | null> = {};
    for (const [param, choice] of Object.entries(choices)) {
      const catalog = catalogs[Number(choice.catalog)];
      metrics[param] = choice.metric && catalog ? { catalog_id: catalog.catalog_id, version: catalog.version, metric_id: choice.metric,
        ...(choice.itemid ? { itemid: choice.itemid } : {}) } : null;
    }
    const request = { expected_revision: revision, blueprint_id: blueprint.blueprint_id,
      blueprint_revision: entry.revision, page_id: pageId, rebind_widget: rebind?.id,
      roles: $state.snapshot(roles), metrics, patterns: $state.snapshot(patterns), x, y };
    void run(async () => { preview = { request, result: await client.copyBlueprint(id, request) }; });
  }

  function insert(): void {
    const current = preview;
    if (!current || (current.result.unresolved.length > 0 && !allowUnbound)) return;
    void run(async () => {
      await client.copyBlueprint(id, { ...$state.snapshot(current.request), acknowledge_outside: acknowledgeOutside }, current.result.fingerprint, allowUnbound);
      onchanged();
      close();
    });
  }

  function close(): void { open = false; preview = null; }
</script>

<button type="button" disabled={busy} onclick={show}>{i18n.t(title)}</button>
{#if open}
  <Dialog {i18n} id="workcopy-blueprint" title={{ id: title }}
    description={{ id: rebind ? 'reusable.blueprint_rebind_hint' : 'reusable.blueprint_copy_hint' }} open cancellable={!busy} onclose={close}>
    {#if entries.length}
      <label>{i18n.t('reusable.choose')}
        <select bind:value={chosen} disabled={busy || !!rebind} onchange={choose}>
          <option value="">{i18n.t('reusable.choose_value')}</option>
          {#each entries as item (reusableId(item.asset))}
            <option value={reusableId(item.asset)}>{displayReusableName(i18n, item)}</option>
          {/each}
        </select>
      </label>
    {:else if !busy && !message}<p>{i18n.t('reusable.no_objects')}</p>{/if}
    {#if blueprint}
      {#if connected && blueprint.parameters.roles.length}
        <label>{i18n.t('reusable.blueprint_host_search')} <input bind:value={search} maxlength="255" disabled={busy} /></label>
        <button type="button" disabled={busy} onclick={findHosts}>{i18n.t('reusable.blueprint_host_search')}</button>
        {#if truncated}<p>{i18n.t('reusable.blueprint_host_truncated')}</p>{/if}
      {/if}
      {#each blueprint.parameters.roles as role (role.param)}
        {#if roles[role.param]}
          <fieldset disabled={busy}>
            <legend>{i18n.t('reusable.role', { param: role.description?.trim() || role.param })}</legend>
            {#if role.cardinality === 'one'}
              <label>{i18n.t('reusable.blueprint_host')}
                <select bind:value={roles[role.param].host} onchange={clearHostReview}>
                  <option value={null}>{i18n.t('reusable.unbound')}</option>
                  {#each hosts as host (host.hostid)}<option value={host.hostid}>{host.name}</option>{/each}
                </select>
              </label>
            {:else}
              {#each role.slots ?? [] as slot (slot)}
                <label>{i18n.t('reusable.slot', { slot })}
                  <select bind:value={roles[role.param].slots[slot]} onchange={clearHostReview}>
                    <option value={null}>{i18n.t('reusable.unbound')}</option>
                    {#each hosts as host (host.hostid)}<option value={host.hostid}>{host.name}</option>{/each}
                  </select>
                </label>
              {/each}
            {/if}
          </fieldset>
        {/if}
      {/each}
      {#each blueprint.parameters.metrics as metric (metric.param)}
        {#if choices[metric.param]}
          <fieldset disabled={busy}>
            <legend>{i18n.t('reusable.metric', { param: metric.description?.trim() || metric.param })}</legend>
            <label>{i18n.t('reusable.blueprint_catalog')}
              <select bind:value={choices[metric.param].catalog} onchange={() => selectCatalog(metric.param)}>
                <option value="">{i18n.t('reusable.choose_value')}</option>
                {#each catalogs as catalog, index (catalog.catalog_id + '/' + catalog.version)}
                  <option value={String(index)}>{catalog.name} · {catalog.version}</option>
                {/each}
              </select>
            </label>
            {#if choices[metric.param].catalog}
              <label>{i18n.t('reusable.metric', { param: metric.description?.trim() || metric.param })}
                  <select bind:value={choices[metric.param].metric} onchange={() => { preview = null; choices[metric.param].itemid = ''; delete lldCandidates[metric.param]; }}>
                  <option value="">{i18n.t('reusable.unbound')}</option>
                  {#each (inventory[Number(choices[metric.param].catalog)] ?? [])
                    .filter((option) => ['numeric_float', 'numeric_unsigned'].includes(option.value_type)
                      && ['template_item', 'host_item', 'lld_prototype'].includes(option.origin)
                      && (metric.value_type === undefined || metric.value_type === option.value_type)
                      && (metric.units === undefined || metric.units === option.units)) as option (option.id)}
                    <option value={option.id}>{option.name}</option>
                  {/each}
                </select>
              </label>
              {#if selectedMetric(metric.param)?.origin === 'lld_prototype'}
                <button type="button" disabled={busy || !connected || !lldHost(metric.param)} onclick={() => reviewLld(metric.param)}>{i18n.t('bindings.mapping.choose_lld_instance')}</button>
                {#if lldCandidates[metric.param]}
                  <label>{i18n.t('portable_lld.candidate')}
                    <select bind:value={choices[metric.param].itemid} onchange={() => preview = null}>
                      <option value="">{i18n.t('portable_lld.choose')}</option>
                      {#each lldCandidates[metric.param] as candidate (candidate.itemid)}<option value={candidate.itemid}>{candidate.name}: {candidate.key}</option>{/each}
                    </select>
                  </label>
                  {#if lldCandidates[metric.param].length === 0}<p>{i18n.t('portable_lld.empty')}</p>{/if}
                {/if}
              {/if}
            {/if}
          </fieldset>
        {/if}
      {/each}
      {#if Object.keys(patterns).length}
        <p>{i18n.t('portable_review.help')}</p>
        {#each Object.keys(patterns) as field (field)}
          <label>{i18n.t('portable_review.pattern')} · {field}
            <input bind:value={patterns[field]} maxlength="255" disabled={busy} oninput={() => { preview = null; acknowledgeOutside = false; }} />
          </label>
        {/each}
      {/if}
      {#if !rebind}
        {#if noSuggestedPlace}<p role="status">{i18n.t('reusable.blueprint_no_suggested_place')}</p>{:else if blueprint.default_size}<p>{i18n.t('reusable.blueprint_suggested_place')}</p>{/if}
        <details open={noSuggestedPlace}>
          <summary>{i18n.t('reusable.blueprint_position_settings')}</summary>
          <label>{i18n.t('reusable.blueprint_x')} <input type="number" min="0" max="71" bind:value={x} disabled={busy} oninput={() => preview = null} /></label>
          <label>{i18n.t('reusable.blueprint_y')} <input type="number" min="0" max="63" bind:value={y} disabled={busy} oninput={() => preview = null} /></label>
        </details>
      {/if}
    {/if}
    {#if preview}
      <p>{preview.result.widget.name}</p>
      {#if placement}
        <section class="placement-preview" aria-labelledby="workcopy-placement-title">
          <h3 id="workcopy-placement-title">{i18n.t('reusable.blueprint_placement_title')}</h3>
          <p>{i18n.t('reusable.blueprint_placement_help')}</p>
          {#if page.widgets.some((widget) => staticWidgetShape(widget.type))}
            <p>{i18n.t('draft.preview.static_note')}</p>
          {/if}
          <div class="preview-canvas" style:aspect-ratio={previewAspectRatio(DEFAULT_SCREEN_WIDTH, placement.rows)}>
            {#each placement.existing as { widget, box } (widget.id)}
              <div class="preview-widget" class:graph-preview={widget.type === 'svggraph'} style:left={`${box.left}%`} style:width={`${box.width}%`} style:top={`${box.top}%`} style:height={`${box.height}%`}>
                <span class={previewShowsHeader(widget) ? 'widget-name' : 'visually-hidden'}>{displayName(widget.name, widgetTypeName(i18n, widget.type))}</span>
                {#if widget.type === 'svggraph'}<GraphAppearance {i18n} appearance={widget.graph_appearance} />{:else if widget.type === 'item'}<ItemAppearance {i18n} {widget} />{:else if staticWidgetShape(widget.type)}<StaticWidgetAppearance {i18n} type={widget.type} appearance={widget.static_appearance} />{:else}<span>{widgetTypeName(i18n, widget.type)}</span>{/if}
              </div>
            {/each}
            <div class="preview-widget placement-target" class:graph-preview={selectedAppearance?.kind === 'graph'} style:left={`${placement.target.left}%`} style:width={`${placement.target.width}%`} style:top={`${placement.target.top}%`} style:height={`${placement.target.height}%`} style:background-color={selectedAppearance?.kind === 'item' && selectedAppearance.background ? `#${selectedAppearance.background}` : undefined} style:color={selectedAppearance?.kind === 'item' ? readableWidgetColor(selectedAppearance.background) : undefined}>
              <BlueprintVisual {i18n} name={preview.result.widget.name} appearance={selectedAppearance} />
            </div>
          </div>
        </section>
      {:else}
        <p role="status">{i18n.t('reusable.blueprint_placement_unavailable')}</p>
      {/if}
      {#if previewHosts.length || previewMetrics.length}
        <section class="preview-sources" aria-labelledby="workcopy-preview-sources-title">
          <h3 id="workcopy-preview-sources-title">{i18n.t('reusable.blueprint_preview_sources')}</h3>
          {#if previewHosts.length}<p>{i18n.t('reusable.blueprint_preview_hosts', { names: previewHosts.join(', ') })}</p>{/if}
          {#if previewMetrics.length}<p>{i18n.t('reusable.blueprint_preview_metrics', { names: previewMetrics.join(', ') })}</p>{/if}
          <p>{i18n.t('reusable.blueprint_preview_sources_help')}</p>
        </section>
      {/if}
      {#if preview.result.pattern_matches}
        <p>{i18n.t('clone.pattern.visible_scope')}</p>
        <p>{i18n.t('portable_review.matches', { count: preview.result.pattern_matches.length })}</p>
        <ul>{#each preview.result.pattern_matches as match (match.itemid)}
          <li>{match.host_name} — {match.item_name}{!match.selected ? ` · ${i18n.t('portable_review.outside')}` : ''}</li>
        {/each}</ul>
        {#if preview.result.pattern_matches.some((match) => !match.selected)}
          <label><input type="checkbox" bind:checked={acknowledgeOutside} disabled={busy} /> {i18n.t('portable_review.acknowledge_outside')}</label>
        {/if}
      {/if}
      {#if preview.result.unresolved.length}
        <p>{i18n.t('reusable.unresolved', { count: preview.result.unresolved.length })}</p>
        <label><input type="checkbox" bind:checked={allowUnbound} disabled={busy} /> {i18n.t('reusable.blueprint_keep_unbound')}</label>
      {:else}
        <p>{i18n.t('reusable.insert_ready')}</p>
      {/if}
    {/if}
    {#if message}<p role="alert">{message}</p>{/if}
    {#snippet actions()}
      {#if preview}
        <button type="button" disabled={busy || (preview.result.unresolved.length > 0 && !allowUnbound) || (preview.result.pattern_matches?.some((match) => !match.selected) && !acknowledgeOutside)} onclick={insert}>{i18n.t(rebind ? 'reusable.apply' : 'reusable.insert')}</button>
      {:else}
        <button type="button" disabled={busy || !blueprint || x === undefined || y === undefined} onclick={review}>{i18n.t('reusable.review')}</button>
      {/if}
      <button type="button" disabled={busy} onclick={close}>{i18n.t('reusable.cancel')}</button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .placement-preview { margin-block: var(--space-3); min-inline-size: 0; }
  .placement-target { border: 2px solid var(--border-selected); background: var(--surface-selected); }
</style>
