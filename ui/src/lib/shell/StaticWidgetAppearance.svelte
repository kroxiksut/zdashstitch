<script lang="ts">
  import type { I18n } from '../i18n';
  import type { StaticAppearance } from './drafts';
  import { staticAppearanceFor, staticColumnLabel, staticWidgetSettings, staticWidgetShape } from './static-widget-preview';
  let { i18n, type, appearance }: { i18n: I18n; type: string; appearance?: StaticAppearance } = $props();
  const shape = $derived(staticWidgetShape(type));
  const config = $derived(staticAppearanceFor(type, appearance));
  const settings = $derived(staticWidgetSettings(i18n, config));
  const headings = $derived(config?.kind === 'tophosts' && Array.isArray(config.column_titles)
    ? config.column_titles.slice(0, 16).map((code) => staticColumnLabel(i18n, code)) : []);
  const vertical = $derived((config?.kind === 'hostavail' || config?.kind === 'problemsbysv' && config.show_type === 1)
    && config.layout === 1);
</script>

{#if shape}
  <span class="schematic-label">{i18n.t(settings.length || headings.some(Boolean) ? 'draft.preview.static_settings' : 'draft.preview.schematic')}</span>
  {#if settings.length}<span class="schematic-label">{settings.join(' · ')}</span>{/if}
  <span class="schematic">
    {#if config?.kind === 'clock' && config.clock_type === 0}
      <span class="analog-placeholder" aria-hidden="true"></span>
    {:else if config?.kind === 'clock' && config.clock_type === 1}
      <span class="clock-placeholder" aria-hidden="true">{config.time_seconds === null ? '—' : config.time_seconds ? '--:--:--' : '--:--'}</span>
    {:else if shape === 'clock'}
      <span class="clock-placeholder" aria-hidden="true">—</span>
    {:else if config?.kind === 'hostavail' && config.only_totals === true || config?.kind === 'problemsbysv' && config.show_type === 1}
      <span class="totals-placeholder" class:vertical aria-hidden="true"><span>—</span><span>—</span><span>—</span></span>
    {:else if config?.kind === 'systeminfo' && config.info_type === 0}
      <span class="stats-placeholder" aria-hidden="true"><span>—</span><span>—</span><span>—</span><span>—</span></span>
    {:else if headings.some(Boolean)}
      <span class="column-headings">
        {#each headings as title}<span>{title || '—'}</span>{/each}
      </span>
    {:else if config?.kind === 'hostavail' && config.only_totals === false}
      <span class="table-placeholder" class:vertical aria-hidden="true"><span>—　—　—</span><span>—　—　—</span></span>
    {:else}
      <span class="table-placeholder" aria-hidden="true"><span>—　—　—</span><span>—　—　—</span></span>
    {/if}
  </span>
{/if}

<style>
  .schematic { display: block; width: 100%; color: var(--text-muted); }
  .clock-placeholder { display: block; text-align: center; font-size: 1.5rem; }
  .analog-placeholder {
    display: block; width: 2rem; aspect-ratio: 1;
    margin-inline: auto; border: 2px solid var(--border-subtle); border-radius: 50%;
    background: radial-gradient(circle, var(--text-muted) 0 1px, transparent 2px);
  }
  .totals-placeholder { display: flex; justify-content: space-around; gap: var(--space-1); }
  .totals-placeholder.vertical { flex-direction: column; width: max-content; }
  .totals-placeholder span { border: 1px solid var(--border-subtle); padding: var(--space-1); flex: 1; text-align: center; }
  .table-placeholder { display: flex; flex-direction: column; border-block-start: 1px solid var(--border-subtle); }
  .table-placeholder span { border-block-end: 1px solid var(--border-subtle); }
  .table-placeholder.vertical { flex-direction: row; gap: var(--space-1); }
  .stats-placeholder { display: grid; grid-template-columns: repeat(2, 1fr); gap: var(--space-1); }
  .column-headings { display: flex; width: 100%; }
  .column-headings span { flex: 1; min-width: 0; overflow-wrap: anywhere; padding-inline: var(--space-1); border-block-end: 1px solid var(--border-subtle); }
  .schematic-label { display: block; color: var(--text-muted); font-size: 0.75rem; white-space: normal; }
</style>
