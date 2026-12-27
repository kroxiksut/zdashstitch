<script lang="ts">
  import type { I18n } from '../i18n';
  import { createCatalogClient, type CatalogMetric, type CatalogSummary, type FileMetricAction, type FileMetricSource, type GraphDisplay, type GraphLegend } from './client';
  import DashboardFileLegend from './DashboardFileLegend.svelte';
  import DashboardFileGaps from './DashboardFileGaps.svelte';
  import { validInterval } from './graph-aggregation';
  import DashboardFileColor from './DashboardFileColor.svelte';
  import { defaultDisplay, defaultLegend, eligibleMetric, hasDuplicateSources, validHostTarget } from './file-actions';
  import { filterCatalogMetrics } from './offline-edit';

  type Kind = FileMetricAction['widget'];
  type Row = { catalog: string; host: string; query: string; metric: string; color?: string };
  let { i18n, catalogs, disabled, hosts, palette, onadd }: {
    palette: string[];
    i18n: I18n; catalogs: CatalogSummary[] | null; disabled: boolean; hosts: string[];
    onadd: (kind: Kind, sources: FileMetricSource[], title: string, displays: GraphDisplay[], legend: GraphLegend) => boolean;
  } = $props();

  const client = createCatalogClient();
  // The native editor accepts Zabbix 8.0 files. CSvgGraphHelper applies this
  // display budget across item-list data sets.
  const itemListDisplayLimit = 50;
  const catalogKey = (c: CatalogSummary) => JSON.stringify([c.catalog_id, c.version]);
  const blank = (host = '', catalog = ''): Row => ({ host, catalog, query: '', metric: '' });
  const newSet = (row?: Row) => ({ rows: [blank(row?.host, row?.catalog)], display: defaultDisplay() });
  let sets = $state([newSet()]);
  let legend = $state(defaultLegend());
  const rows = $derived(sets.flatMap(set => set.rows));
  const rowColors = $derived(new Map(rows.map((row, i) => [row, palette[i % palette.length]])));
  const rowColor = (row: Row) => row.color ?? rowColors.get(row) ?? palette[0];
  let kind = $state<Kind>('svggraph');
  let title = $state('');
  let added = $state(false);
  let cache = $state<Record<string, CatalogMetric[] | 'loading' | 'error'>>({});

  async function choose(row: Row, id: string) {
    row.catalog = id;
    row.query = row.metric = '';
    const c = catalogs?.find(c => catalogKey(c) === id);
    if (!c || (cache[id] && cache[id] !== 'error')) return;
    cache[id] = 'loading';
    try { cache[id] = (await client.catalog(c.catalog_id, c.version)).metrics; }
    catch { cache[id] = 'error'; }
  }

  function options(row: Row) {
    const metrics = cache[row.catalog];
    return Array.isArray(metrics)
      ? filterCatalogMetrics(metrics, row.query).filter(m => eligibleMetric(kind, m)) : [];
  }

  const sources = $derived.by(() => {
    const result: FileMetricSource[] = [];
    for (const [dataset, set] of sets.entries()) {
      for (const row of set.rows) {
        const c = catalogs?.find(c => catalogKey(c) === row.catalog);
        const m = options(row).find(m => m.id === row.metric);
        if (!c || !m?.selector || !validHostTarget('', row.host)) return [];
        result.push({ dataset, catalog_id: c.catalog_id, version: c.version, metric_id: m.id, key: m.selector.value, host: row.host });
      }
    }
    return result;
  });
  const duplicate = $derived(hasDuplicateSources(sources));
  const invalidInterval = $derived(kind === 'svggraph' && sets.some(s => !validInterval(s.display.style.aggregate_interval)));

  function add() {
    if (disabled || !sources.length || duplicate || invalidInterval) return;
    const first = rows[0];
    const fallback = options(first).find(m => m.id === first.metric)?.name ?? '';
    const displays = sets.map(set => ({
      ...set.display,
      style: { ...set.display.style, colors: set.rows.map((r, row) => ({ row, value: rowColor(r) })) }
    }));
    if (onadd(kind, sources, title.trim() || Array.from(fallback).slice(0, 200).join(''), displays, legend)) {
      legend = defaultLegend();
      sets = [newSet(first)];
      title = '';
      added = true;
    }
  }
</script>

<details class="file-metrics">
  <summary>{i18n.t('dashboard_file.metrics')}</summary>
  {#if !catalogs?.length}
    <p>{i18n.t('dashboard_file.no_catalog')}</p>
  {:else}
    <p>{i18n.t('dashboard_file.metric_help')}</p>
    <fieldset disabled={disabled} oninput={() => added = false}>
      <legend>{i18n.t('offline_builder.choose_metrics')}</legend>
      <div class="inputs">
        <label>{i18n.t('dashboard_file.widget_kind')}
          <select class="widget-kind" bind:value={kind} disabled={rows.length > 1}
            onchange={() => { rows[0].metric = ''; rows[0].query = ''; }}>
            <option value="svggraph">{i18n.t('dashboard_file.graph')}</option>
            <option value="item">{i18n.t('dashboard_file.value')}</option>
          </select>
        </label>
        <label>{i18n.t('offline_builder.widget_title')}<input maxlength="200" bind:value={title} /></label>
      </div>
      <datalist id="file-host-options">{#each hosts as host}<option value={host}></option>{/each}</datalist>
      {#if kind === 'svggraph'}<small>{i18n.t('dashboard_file.dataset_help')}</small>{/if}
      {#each sets as set, dataset (set)}
        <fieldset class="dataset">
          <legend>{kind === 'svggraph' ? i18n.t('dashboard_file.dataset', { number: dataset + 1 }) : i18n.t('dashboard_file.value')}</legend>
          {#if kind === 'svggraph'}
            <DashboardFileGaps {i18n} {dataset} bind:mode={set.display.mode} bind:drawType={set.display.draw_type} bind:style={set.display.style} />
          {/if}
          {#each set.rows as row, i (row)}
            {@const available = options(row)}
            <fieldset class="series">
              <legend>{kind === 'item' ? i18n.t('dashboard_file.value') : i18n.t('dashboard_file.series', { number: i + 1 })}</legend>
              {#if kind === 'svggraph'}
                <DashboardFileColor {i18n} row={i} value={rowColor(row)} onchange={v => row.color = v} />
              {/if}
              <div class="inputs">
                <label>{i18n.t('dashboard_file.catalog')}
                  <select class="catalog" value={row.catalog} onchange={event => void choose(row, event.currentTarget.value)}>
                    <option value="">{i18n.t('offline_builder.choose_catalogs')}</option>
                    {#each catalogs as c}
                      <option value={catalogKey(c)}>{c.name} · {i18n.t('offline_builder.version', { version: c.version })}</option>
                    {/each}
                  </select>
                </label>
                <label>{i18n.t('dashboard_file.host')}
                  <input list="file-host-options" maxlength="128" bind:value={row.host} />
                </label>
                <label>{i18n.t('offline_builder.metric_search')}
                  <input type="search" bind:value={row.query} oninput={() => row.metric = ''} />
                </label>
              </div>
              <label>{i18n.t('dashboard_file.metric')}
                <select class="metric" bind:value={row.metric} disabled={!available.length}>
                  <option value="">{i18n.t('dashboard_file.pick')}</option>
                  {#each available as metric}
                    <option value={metric.id}>{metric.name} · {metric.selector?.value}</option>
                  {/each}
                </select>
              </label>
              {#if row.host && !validHostTarget('', row.host)}<p role="alert">{i18n.t('dashboard_file.bad_host')}</p>{/if}
              {#if cache[row.catalog] === 'loading'}<p role="status">{i18n.t('common.state.loading')}</p>
              {:else if cache[row.catalog] === 'error'}<p role="alert">{i18n.t('dashboard_file.unavailable')}</p>
              {:else if row.catalog && !available.length}<p>{i18n.t('offline_builder.metric_search_empty')}</p>{/if}
              {#if set.rows.length > 1}
                <button type="button" onclick={() => set.rows.splice(i, 1)}>{i18n.t('dashboard_file.drop')}</button>
              {/if}
            </fieldset>
          {/each}
          {#if kind === 'svggraph'}
            <button type="button" class="more" disabled={!sources.length || duplicate}
              onclick={() => set.rows.push(blank(set.rows.at(-1)?.host, set.rows.at(-1)?.catalog))}>{i18n.t('dashboard_file.extra')}</button>
            {#if sets.length > 1}
              <button type="button" class="drop-set" onclick={() => sets.splice(dataset, 1)}>{i18n.t('dashboard_file.drop_dataset', { number: dataset + 1 })}</button>
            {/if}
          {/if}
        </fieldset>
      {/each}
      {#if duplicate}<p role="alert">{i18n.t('dashboard_file.duplicate')}</p>{/if}
      {#if kind === 'svggraph'}
        <button type="button" class="add-set" disabled={!sources.length || duplicate}
          onclick={() => sets.push(newSet(rows.at(-1)))}>{i18n.t('dashboard_file.add_dataset')}</button>
        {#if rows.length > itemListDisplayLimit}
          <p role="status">{i18n.t('dashboard_file.series_display_limit', { limit: itemListDisplayLimit })}</p>
        {/if}
      {/if}
      {#if kind === 'svggraph'}<DashboardFileLegend {i18n} bind:legend />{/if}
      <button type="button" class="insert" disabled={!sources.length || duplicate || invalidInterval} onclick={add}>
        {kind === 'svggraph' ? i18n.t('offline_builder.add_graph') : i18n.t('offline_builder.add_item')}
      </button>
      {#if added}<p role="status">{i18n.t('dashboard_file.added')}</p>{/if}
    </fieldset>
  {/if}
</details>

<style>
  summary { cursor: pointer; font-weight: 600; }
  fieldset { min-inline-size: 0; padding: var(--space-3); margin-block: var(--space-2); }
  .inputs { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(14rem, 100%), 1fr)); gap: var(--space-2); }
  label, input, select { display: block; min-inline-size: 0; inline-size: 100%; }
  button { margin-block-start: var(--space-2); }
</style>
