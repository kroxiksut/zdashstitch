<script lang="ts">
  import type { I18n } from '../i18n';
  import { durationText } from '../shell/format';
  import EditorCanvas from './EditorCanvas.svelte';
  import DashboardFileHosts from './DashboardFileHosts.svelte';
  import DashboardFileMetrics from './DashboardFileMetrics.svelte';
  import DashboardFileGaps from './DashboardFileGaps.svelte';
  import DashboardFileLegend from './DashboardFileLegend.svelte';
  import type { CatalogSummary, DashboardFileEdit, GraphDisplay, GraphLegend, PageLayout } from './client';
  import { canvasWidgets, hostUses, restructure, standalone, type StructureAction } from './file-actions';

  let { i18n, edit = $bindable(), disabled = false, catalogs = null }: {
    i18n: I18n; edit: DashboardFileEdit; disabled?: boolean; catalogs?: CatalogSummary[] | null;
  } = $props();
  const periods = [10, 30, 60, 120, 600, 1800, 3600];
  let dashboardIndex = $state(0);
  let pageIndex = $state(0);
  let selection = $state<string[]>([]);
  const dashboard = $derived(edit.dashboards[dashboardIndex]);
  const page = $derived(dashboard.pages[pageIndex]);
  const widgets = $derived(canvasWidgets(page?.widgets ?? []));
  const titles = $derived(page?.widgets.map(w => w.name || w.widget_type) ?? []);
  const widget = $derived(selection.length === 1 ? widgets.findIndex(w => w.widget_id === selection[0]) : -1);
  const selected = $derived(page?.widgets[widget]);
  const limited = $derived(edit.actions.length >= 64);
  const location = $derived({ dashboard: dashboardIndex, page: pageIndex });
  let destination = $state<number | null>(null);
  let noSpace = $state(false);

  function reset() { selection = []; destination = null; noSpace = false; }

  function change(action: StructureAction, title = '', displays?: GraphDisplay[], legend?: GraphLegend) {
    if (disabled || limited) return;
    if (action.kind === 'remove_page' && !window.confirm(i18n.t('dashboard_file.confirm_page'))) return;
    if (action.kind === 'remove_widget' && !window.confirm(i18n.t('dashboard_file.confirm_widget'))) return;
    const result = restructure(edit, action, title, displays, legend);
    if (!result) { noSpace = true; return false; }
    reset();
    pageIndex = result.page;
    selection = result.selection;
    return true;
  }

  function setLayout(index: number, layout: PageLayout): void {
    if (!disabled && layout.mode === 'fixed') {
      const { x, y, w, h } = layout;
      Object.assign(page.widgets[index], { x, y, w, h });
    }
  }
</script>

<fieldset disabled={disabled}>
  <legend>{i18n.t('dashboard_file.dashboard')}</legend>
  <div class="properties">
    <label>{i18n.t('dashboard_file.dashboard')}
      <select bind:value={dashboardIndex} onchange={() => { pageIndex = 0; reset(); }}>
        {#each edit.dashboards as d, i}<option value={i}>{i + 1} · {d.name}</option>{/each}
      </select>
    </label>
    <label>{i18n.t('offline_dashboard.name')}<input maxlength="255" required bind:value={dashboard.name} /></label>
    <label>{i18n.t('offline_dashboard.display_period')}
      <select bind:value={dashboard.display_period}>
        {#each periods as seconds}<option value={seconds}>{durationText(i18n, seconds)}</option>{/each}
      </select>
    </label>
    <label><input type="checkbox" bind:checked={dashboard.auto_start} /> {i18n.t('offline_dashboard.auto_start')}</label>
  </div>
  {#if page}
    <div class="properties">
      <label>{i18n.t('dashboard_file.page')}
        <select bind:value={pageIndex} onchange={reset}>
          {#each dashboard.pages as p, i}<option value={i}>{i + 1} · {p.name}</option>{/each}
        </select>
      </label>
      <label>{i18n.t('offline_builder.page_name')}<input maxlength="255" bind:value={page.name} /></label>
      <label>{i18n.t('offline_builder.page_display_period')}
        <select bind:value={page.display_period}>
          <option value={0}>{i18n.t('offline_builder.page_period_inherit')}</option>
          {#each periods as seconds}<option value={seconds}>{durationText(i18n, seconds)}</option>{/each}
        </select>
      </label>
    </div>
  {/if}
  <div class="actions">
    <button type="button" disabled={limited || dashboard.pages.length >= 50}
      onclick={() => change({ kind: 'add_page', dashboard: dashboardIndex })}>{i18n.t('dashboard_file.add_page')}</button>
    {#if page}
      <button type="button" disabled={limited || dashboard.pages.length >= 50 || !standalone(page)}
        onclick={() => change({ kind: 'copy_page', ...location })}>{i18n.t('dashboard_file.copy_page')}</button>
      <button type="button" disabled={limited || dashboard.pages.length <= 1 || !standalone(page)}
        onclick={() => change({ kind: 'remove_page', ...location })}>{i18n.t('dashboard_file.remove_page')}</button>
      <button type="button" disabled={limited}
        onclick={() => change({ kind: 'add_clock', ...location })}>{i18n.t('dashboard_file.add_clock')}</button>
    {/if}
  </div>
  {#if page && !standalone(page)}<p>{i18n.t('dashboard_file.protected')}</p>{/if}
  {#if selected}
    <div class="actions">
      <label>{i18n.t('offline_builder.widget_title')} · <bdi>{selected.widget_type}</bdi>
        <input maxlength="255" bind:value={selected.name} />
      </label>
      <label>{i18n.t('dashboard_file.destination')}
        <select value={destination ?? pageIndex} disabled={limited || !selected.independent}
          onchange={event => { destination = Number(event.currentTarget.value); noSpace = false; }}>
          {#each dashboard.pages as p, i}<option value={i}>{i + 1} · {p.name}</option>{/each}
        </select>
      </label>
      <button type="button" disabled={limited || !selected.independent}
        onclick={() => change({ kind: 'copy_widget', ...location, widget, target_page: destination ?? pageIndex })}>{i18n.t('dashboard_file.copy_widget')}</button>
      <button type="button" disabled={limited || !selected.independent}
        onclick={() => change({ kind: 'remove_widget', ...location, widget })}>{i18n.t('dashboard_file.remove_widget')}</button>
    </div>
    {#if selected.gaps?.length}
      <div class="properties">
        {#each selected.gaps as gap (gap.dataset)}
          <DashboardFileGaps {i18n} dataset={gap.dataset} bind:mode={gap.mode} bind:drawType={gap.draw_type} bind:style={gap.style} />
        {/each}
      </div>
    {/if}
    {#if selected.legend}<DashboardFileLegend {i18n} bind:legend={selected.legend} />{/if}
  {/if}
  {#if noSpace}<p role="alert">{i18n.t('dashboard_file.full')}</p>{/if}
</fieldset>
{#key dashboardIndex}
  {#if page}
    {#key page}
      <DashboardFileMetrics {catalogs} {i18n} palette={edit.series_palette} disabled={disabled || limited}
        hosts={[...new Set(hostUses(dashboard).map(use => use.ref.host))]}
        onadd={(widget, sources, title, displays, legend) => change({ kind: 'add_metric', ...location, widget, sources }, title, displays, legend) === true} />
    {/key}
  {/if}
  <DashboardFileHosts {i18n} bind:edit index={dashboardIndex} {disabled} />
{/key}
{#if edit.actions.length >= 64}<p role="status">{i18n.t('dashboard_file.limit')}</p>{/if}
{#if page?.widgets.length}
  {#key page}
    <EditorCanvas {i18n} {widgets} {titles} {disabled} selectedIds={selection}
      onselection={ids => selection = ids} onchange={setLayout}
      ongroupmove={changes => changes.forEach(change => setLayout(change.index, change.layout))} />
  {/key}
{/if}

<style>
  .actions { display: flex; flex-wrap: wrap; align-items: end; gap: var(--space-2); margin-block: var(--space-2); }
  fieldset { min-inline-size: 0; padding: var(--space-3); }
  .properties { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(14rem, 100%), 1fr)); gap: var(--space-3); margin-block: var(--space-3); align-items: end; }
  label, select, input { min-inline-size: 0; max-inline-size: 100%; }
  input:not([type="checkbox"]), select { display: block; inline-size: 100%; }
</style>
