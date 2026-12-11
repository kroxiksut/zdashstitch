<script lang="ts">
  import type { I18n } from '../i18n';
  import type { CatalogMetric, CopiedGraphDataset, CopiedGraphHost, CopiedGraphRow, PageHostSelection, PageRole } from './client';
  import { moveGraphSource } from './editor-composition';

  let { i18n, datasets, roles, catalogs, catalogNames, sourceHosts, publishShape, maxTotalRows, disabled, onchange }: {
    i18n: I18n;
    datasets: CopiedGraphDataset[];
    roles: Record<string, PageRole>;
    catalogs: Record<string, CatalogMetric[]>;
    catalogNames: Record<string, string>;
    sourceHosts: CopiedGraphHost[];
    publishShape: boolean;
    maxTotalRows?: number;
    disabled: boolean;
    onchange: (datasets: CopiedGraphDataset[]) => void;
  } = $props();

  let query = $state('');
  const places = $derived(Object.entries(roles).flatMap(([role, entry]) =>
    (entry.slots ?? []).map((slot) => {
      const place = i18n.t('offline_editor.preview_source_slot', { role: entry.description?.trim() || role, slot });
      const copied = sourceHosts.find((host) => host.role === role && host.slot === slot)?.name;
      return { role, slot, label: copied ? i18n.t('copied_graph.source_host', { name: copied, place }) : place };
    })));
  const metrics = $derived(Object.entries(catalogs).flatMap(([catalog, entries]) => entries
    .filter((metric) => metric.selector?.kind === 'key'
      && (metric.origin === 'template_item' || metric.origin === 'host_item')
      && (metric.value_type === 'numeric_float' || metric.value_type === 'numeric_unsigned'))
    .map((metric) => ({ catalog, metric, key: metric.selector!.value }))));
  const filtered = $derived(metrics.map((choice, index) => ({ ...choice, index }))
    .filter(({ catalog, metric, key }) => !query.trim() || [catalogNames[catalog] ?? catalog, metric.name, key]
      .some((value) => value.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()))));
  const metricIndices = $derived(new Map(metrics.map(({ catalog, metric }, index) => [`${catalog}/${metric.id}`, index])));
  const placeIndices = $derived(new Map(places.map(({ role, slot }, index) => [`${role}/${slot}`, index])));
  const allRows = $derived(datasets.flatMap((dataset) => dataset.rows));
  // Older local servers do not report the portable format's field budget.
  const limit = $derived(maxTotalRows ?? 6);
  const currentPublishShape = $derived(publishShape && datasets.every((dataset) => dataset.rows.length <= (datasets.length === 1 ? 6 : 3)));

  function metricIndex(row: CopiedGraphRow): number {
    return metricIndices.get(`${row.catalog_id}/${row.metric_id}`) ?? -1;
  }
  function placeIndex(hosts: PageHostSelection): number {
    return placeIndices.get(`${hosts.role}/${hosts.slot_id}`) ?? -1;
  }
  function canUse(place: number, metric: number, current?: CopiedGraphRow): boolean {
    const key = metrics[metric]?.key;
    return place >= 0 && key !== undefined && !allRows.some((row) => row !== current
      && placeIndex(row.hosts) === place && metrics[metricIndex(row)]?.key === key);
  }
  const nextRow = $derived.by(() => {
    for (const [place, { role, slot }] of places.entries()) {
      const source = metrics.findIndex((_, metric) => canUse(place, metric));
      if (source !== -1) return {
        catalog_id: metrics[source].catalog, metric_id: metrics[source].metric.id,
        hosts: { role, selection: 'slot' as const, slot_id: slot }, color: '4A81D4'
      };
    }
    return null;
  });
  function setRows(dataset: number, rows: CopiedGraphRow[]): void {
    onchange(datasets.map((entry) => entry.dataset === dataset ? { ...entry, rows } : entry));
  }
  function replace(dataset: CopiedGraphDataset, index: number, row: CopiedGraphRow): void {
    setRows(dataset.dataset, dataset.rows.map((entry, position) => position === index ? row : entry));
  }
  function move(dataset: CopiedGraphDataset, index: number, direction: -1 | 1): void {
    const rows = moveGraphSource(dataset.rows, index, direction);
    if (rows) setRows(dataset.dataset, rows);
  }
</script>

<section aria-label={i18n.t('copied_graph.title')}>
  <h3>{i18n.t('copied_graph.title')}</h3>
  <p>{i18n.t('copied_graph.help')}</p>
  {#if !currentPublishShape || allRows.length < 2}
    <p role="status">{i18n.t('copied_graph.publication_shape')}</p>
  {/if}
  <label class="metric-search">{i18n.t('copied_graph.metric_search')}
    <input type="search" bind:value={query} />
  </label>
  {#if filtered.length > 80}<p>{i18n.t('copied_graph.metric_search_more')}</p>{/if}
  {#if maxTotalRows !== undefined && allRows.length >= limit}
    <p role="status">{i18n.t('copied_graph.format_capacity')}</p>
  {/if}
  {#each datasets as dataset (dataset.dataset)}
    <fieldset {disabled}>
      <legend>{i18n.t('copied_graph.dataset', { number: dataset.dataset + 1 })}</legend>
      <ol class="graph-rows">
        {#each dataset.rows as row, index}
          {@const selectedPlace = placeIndex(row.hosts)}
          {@const selectedMetric = metricIndex(row)}
          {@const current = metrics[selectedMetric]}
          <li>
            <label>{i18n.t('copied_graph.host')}
              <select value={selectedPlace} onchange={(event) => {
                const place = places[Number(event.currentTarget.value)];
                if (place) replace(dataset, index, { ...row, hosts: { role: place.role, selection: 'slot', slot_id: place.slot } });
              }}>
                {#each places as place, position}
                  <option value={position} disabled={position !== selectedPlace && !canUse(position, selectedMetric, row)}>
                    {place.label}
                  </option>
                {/each}
              </select>
            </label>
            <label>{i18n.t('copied_graph.metric')}
              <select value={selectedMetric} onchange={(event) => {
                const choice = metrics[Number(event.currentTarget.value)];
                if (choice) replace(dataset, index, { ...row, catalog_id: choice.catalog, metric_id: choice.metric.id });
              }}>
                {#if current && !filtered.slice(0, 80).some((choice) => choice.index === selectedMetric)}
                  <option value={selectedMetric}>{current.metric.name} · {current.key} · {catalogNames[current.catalog] ?? current.catalog}</option>
                {/if}
                {#each filtered.slice(0, 80) as choice (choice.index)}
                  <option value={choice.index} disabled={choice.index !== selectedMetric && !canUse(selectedPlace, choice.index, row)}>
                    {choice.metric.name} · {choice.key} · {catalogNames[choice.catalog] ?? choice.catalog}
                  </option>
                {/each}
              </select>
            </label>
            <label>{i18n.t('copied_graph.color')}
              <input type="color" value={'#' + row.color} onchange={(event) => replace(dataset, index, { ...row, color: event.currentTarget.value.slice(1).toUpperCase() })} />
              <span>{row.color.toUpperCase()}</span>
            </label>
            <div class="row-actions">
              <button type="button" disabled={index === 0} onclick={() => move(dataset, index, -1)}>{i18n.t('copied_graph.up', { number: index + 1 })}</button>
              <button type="button" disabled={index + 1 === dataset.rows.length} onclick={() => move(dataset, index, 1)}>{i18n.t('copied_graph.down', { number: index + 1 })}</button>
              <button type="button" disabled={dataset.rows.length === 1}
                onclick={() => setRows(dataset.dataset, dataset.rows.filter((_, position) => index !== position))}>{i18n.t('copied_graph.remove', { number: index + 1 })}</button>
            </div>
          </li>
        {/each}
      </ol>
      <button type="button" disabled={!nextRow || allRows.length >= limit || (maxTotalRows === undefined && datasets.length > 1 && dataset.rows.length >= 3)}
        onclick={() => { if (nextRow) setRows(dataset.dataset, [...dataset.rows, nextRow]); }}>{i18n.t('copied_graph.add')}</button>
    </fieldset>
  {/each}
</section>

<style>
  .metric-search { display: grid; gap: var(--space-1); max-inline-size: 32rem; }
  .graph-rows { padding-inline-start: var(--space-6); margin-block: 0 var(--space-3); }
  .graph-rows li + li { margin-block-start: var(--space-3); }
  .graph-rows label { display: flex; gap: var(--space-2); align-items: center; flex-wrap: wrap; margin-block: var(--space-1); }
  .graph-rows select { max-inline-size: 100%; }
  .row-actions { display: flex; gap: var(--space-2); flex-wrap: wrap; }
</style>
