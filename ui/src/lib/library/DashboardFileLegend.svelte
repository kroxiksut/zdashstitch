<script lang="ts">
  import type { I18n } from '../i18n';
  import type { GraphLegend } from './client';

  let { i18n, legend = $bindable() }: { i18n: I18n; legend: GraphLegend } = $props();
  const levels = Array.from({ length: 10 }, (_, i) => i + 1);
</script>

<fieldset class="graph-legend">
  <legend>{i18n.t('dashboard_file.legend')}</legend>
  <div class="flags">
    <label><input class="legend-visible" type="checkbox" bind:checked={legend.visible} /> {i18n.t('dashboard_file.legend_show')}</label>
    <label><input class="legend-statistics" type="checkbox" disabled={!legend.visible} bind:checked={legend.statistics} /> {i18n.t('dashboard_file.legend_statistics')}</label>
    <label><input class="legend-aggregation" type="checkbox" disabled={!legend.visible} bind:checked={legend.aggregation} /> {i18n.t('dashboard_file.legend_aggregation')}</label>
  </div>
  <div class="counts">
    <label>{i18n.t('dashboard_file.legend_mode')}
      <select class="legend-mode" bind:value={legend.variable} disabled={!legend.visible}>
        <option value={false}>{i18n.t('dashboard_file.legend_fixed')}</option>
        <option value={true}>{i18n.t('dashboard_file.legend_variable')}</option>
      </select>
    </label>
    <label>{i18n.t('dashboard_file.legend_rows')}
      <select class="legend-rows" bind:value={legend.rows} disabled={!legend.visible}>
        {#each levels as n}<option value={n}>{n}</option>{/each}
      </select>
    </label>
    <label>{i18n.t('dashboard_file.legend_columns')}
      <select class="legend-columns" bind:value={legend.columns} disabled={!legend.visible || legend.statistics}>
        {#each levels.slice(0, 4) as n}<option value={n}>{n}</option>{/each}
      </select>
    </label>
  </div>
</fieldset>

<style>
  fieldset { min-inline-size: 0; padding: var(--space-3); margin-block: var(--space-2); }
  .flags { display: flex; flex-wrap: wrap; gap: var(--space-3); }
  .counts {
    display: grid; gap: var(--space-2); margin-block-start: var(--space-2);
    grid-template-columns: repeat(auto-fit, minmax(min(12rem, 100%), 1fr));
  }
  select { display: block; inline-size: 100%; }
</style>
