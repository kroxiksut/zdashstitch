<script lang="ts">
  import type { I18n } from '../i18n';
  import type { DrawType, GraphStyle } from './client';
  import { validInterval } from './graph-aggregation';

  let { i18n, drawType, style = $bindable() }: {
    i18n: I18n; drawType: DrawType; style: GraphStyle;
  } = $props();
  const functions = ['none', 'min', 'max', 'avg', 'count', 'sum', 'first', 'last'] as const;
  const approximations = ['min', 'avg', 'max', 'all'] as const;
  const inactive = $derived(style.aggregate_function === 'none');
  const valid = $derived(validInterval(style.aggregate_interval));
</script>

<fieldset class="aggregation">
  <legend>{i18n.t('dashboard_file.grouping')}</legend>
  <div>
    <label>{i18n.t('dashboard_file.aggregate')}
      <select class="aggregate-function" bind:value={style.aggregate_function}
        onchange={e => {
          if (e.currentTarget.value === 'none') {
            style.aggregate_interval = '1h';
            style.aggregate_grouping = 'item';
          }
        }}>
        {#each functions as f}
          <option value={f} disabled={f === 'none' && style.stacked && drawType === 'bar'}>{i18n.t(`dashboard_file.agg_${f}`)}</option>
        {/each}
      </select>
    </label>
    <label>{i18n.t('dashboard_file.interval')}
      <input class="aggregate-interval" maxlength="20" bind:value={style.aggregate_interval} disabled={inactive} aria-invalid={!valid} />
    </label>
    <label>{i18n.t('dashboard_file.grouping')}
      <select class="aggregate-grouping" bind:value={style.aggregate_grouping} disabled={inactive}>
        <option value="item">{i18n.t('dashboard_file.per_item')}</option>
        <option value="dataset">{i18n.t('dashboard_file.per_set')}</option>
      </select>
    </label>
    <label>{i18n.t('dashboard_file.approximation')}
      <select class="approximation" bind:value={style.approximation}>
        {#each approximations as a}
          <option value={a} disabled={a === 'all' && (style.stacked || drawType !== 'line')}>{i18n.t(`dashboard_file.agg_${a}`)}</option>
        {/each}
      </select>
    </label>
  </div>
  {#if !valid}<small role="alert">{i18n.t('dashboard_file.bad_interval')}</small>
  {:else if !inactive}<small>{i18n.t('dashboard_file.interval_help')}</small>{/if}
  <small>{i18n.t('dashboard_file.approx_help')}</small>
</fieldset>

<style>
  fieldset { grid-column: 1 / -1; min-inline-size: 0; padding: var(--space-2); }
  div { display: grid; gap: var(--space-2); grid-template-columns: repeat(auto-fit, minmax(min(12rem, 100%), 1fr)); }
  label, select, input, small { display: block; min-inline-size: 0; }
  select, input { inline-size: 100%; }
  small { margin-block-start: var(--space-2); }
</style>
