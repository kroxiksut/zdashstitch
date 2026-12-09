<script lang="ts">
  import type { I18n } from '../i18n';
  export interface SeriesLabel { host: string; item: string; key: string }
  let { i18n, before, after }: { i18n: I18n; before: SeriesLabel[]; after: SeriesLabel[] } = $props();
</script>

<div class="growth-comparison">
  <div><h4>{i18n.t('clone.growth.before')}</h4>
    <ol>{#each before as row}<li><bdi>{row.host}</bdi> · <bdi>{row.item}</bdi><details><summary>{i18n.t('clone.growth.metric_key')}</summary><code>{row.key}</code></details></li>{/each}</ol>
  </div>
  <div><h4>{i18n.t('clone.growth.after')}</h4>
    <ol>{#each after as row, index}<li><bdi>{row.host}</bdi> · <bdi>{row.item}</bdi>
      {#if index >= before.length}<strong>{i18n.t('clone.growth.added')}</strong>{/if}
      <details><summary>{i18n.t('clone.growth.metric_key')}</summary><code>{row.key}</code></details>
    </li>{/each}</ol>
  </div>
</div>

<style>
  .growth-comparison { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 16rem), 1fr)); gap: var(--space-3); width: 100%; }
  .growth-comparison h4 { margin-block: var(--space-2); }
  .growth-comparison li, .growth-comparison code { overflow-wrap: anywhere; }
</style>
