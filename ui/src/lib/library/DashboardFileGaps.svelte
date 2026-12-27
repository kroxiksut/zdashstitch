<script lang="ts">
  import type { I18n } from '../i18n';
  import type { GapMode, DrawType, GraphStyle } from './client';
  import DashboardFileColor from './DashboardFileColor.svelte';
  import { reconcileDrawing } from './graph-aggregation';
  import DashboardFileAggregation from './DashboardFileAggregation.svelte';

  let { i18n, dataset, mode = $bindable(), drawType = $bindable(), style = $bindable() }: {
    i18n: I18n; dataset: number; mode: GapMode; drawType: DrawType; style: GraphStyle;
  } = $props();
  const levels = Array.from({ length: 11 }, (_, i) => i);
  const inactive = $derived(drawType === 'points' || drawType === 'bar');
</script>

<div class="display">
  <label>
    {i18n.t('dashboard_file.draw_type', { number: dataset + 1 })}
    <select class="draw-type" bind:value={drawType}
      onchange={event => reconcileDrawing(style, event.currentTarget.value as DrawType, style.stacked)}>
      <option value="line">{i18n.t('dashboard_file.draw_line')}</option>
      <option value="points">{i18n.t('dashboard_file.draw_points')}</option>
      <option value="staircase">{i18n.t('dashboard_file.draw_staircase')}</option>
      <option value="bar">{i18n.t('dashboard_file.draw_bar')}</option>
    </select>
  </label>
  <label>
    {i18n.t('dashboard_file.missing_data', { number: dataset + 1 })}
    <select class="gap-mode" bind:value={mode} disabled={inactive}>
      <option value="none">{i18n.t('dashboard_file.gap_none')}</option>
      <option value="connected">{i18n.t('dashboard_file.gap_connected')}</option>
      <option value="zero">{i18n.t('dashboard_file.gap_zero')}</option>
      <option value="last_known">{i18n.t('dashboard_file.gap_last')}</option>
    </select>
  </label>
  <small>{i18n.t(inactive ? 'dashboard_file.gap_inactive' : 'dashboard_file.gap_help')}</small>
  <label>
    {i18n.t('dashboard_file.axis')}
    <select class="axis" bind:value={style.axis}>
      <option value="left">{i18n.t('dashboard_file.left')}</option>
      <option value="right">{i18n.t('dashboard_file.right')}</option>
    </select>
  </label>
  <label>
    {i18n.t('dashboard_file.line_width')}
    <select class="line-width" bind:value={style.width} disabled={inactive}>
      {#each levels as n}<option value={n}>{n}</option>{/each}
    </select>
  </label>
  <label>
    {i18n.t('dashboard_file.fill')}
    <select class="fill" bind:value={style.fill} disabled={inactive}>
      {#each levels as n}<option value={n}>{n}</option>{/each}
    </select>
  </label>
  <label>
    {i18n.t('dashboard_file.point_size')}
    <select class="point-size" bind:value={style.point_size} disabled={drawType !== 'points'}>
      {#each levels.slice(1) as n}<option value={n}>{n}</option>{/each}
    </select>
  </label>
  <label>
    <input type="checkbox" class="stacked" checked={style.stacked} disabled={drawType === 'points'}
      onchange={event => reconcileDrawing(style, drawType, event.currentTarget.checked)} />
    {i18n.t('dashboard_file.stacked')}
  </label>
  {#if drawType === 'bar' && style.stacked}<small>{i18n.t('dashboard_file.stacked_bar_help')}</small>{/if}
  <DashboardFileAggregation {i18n} {drawType} bind:style />
  <label>
    {i18n.t('dashboard_file.transparency')}
    <select class="transparency" bind:value={style.transparency}>
      {#each levels as n}<option value={n}>{n}</option>{/each}
    </select>
  </label>
  {#each style.colors as color}
    <DashboardFileColor {i18n} row={color.row} value={color.value} onchange={v => color.value = v} />
  {/each}
  <small>{i18n.t('dashboard_file.style_help')}</small>
</div>

<style>
  .display {
    display: grid; gap: var(--space-2); min-inline-size: 0; align-content: start;
    grid-template-columns: repeat(auto-fit, minmax(min(14rem, 100%), 1fr));
    margin-block: var(--space-2);
  }
  small { grid-column: 1 / -1; }
  label, select { display: block; min-inline-size: 0; max-inline-size: 100%; }
  select { inline-size: 100%; }
</style>
