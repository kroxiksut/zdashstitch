<script lang="ts">
  import type { I18n } from '../i18n';
  let { i18n, row, value, onchange }: {
    i18n: I18n; row: number | null; value: string; onchange: (value: string) => void;
  } = $props();
</script>

<label>
  {row === null ? i18n.t('dashboard_file.base_color') : i18n.t('dashboard_file.series_color', { number: row + 1 })}
  <span>
    <input type="color" value={'#' + value} onchange={event => onchange(event.currentTarget.value.slice(1).toUpperCase())} />
    <code>{'#' + value}</code>
  </span>
</label>

<style>
  span { display: flex; gap: var(--space-2); align-items: center; }
  input { cursor: pointer; }
</style>
