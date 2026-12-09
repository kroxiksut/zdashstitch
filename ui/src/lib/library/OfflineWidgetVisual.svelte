<script lang="ts">
  import type { I18n } from '../i18n';
  import type { CatalogMetric, NewOfflinePage, OfflinePage } from './client';
  import GraphAppearance from '../shell/GraphAppearance.svelte';
  import { offlineWidgetPreview } from './offline-widget-preview';
  import type { SavedWidgets } from './offline-widget-preview';
  import BlueprintVisual from './BlueprintVisual.svelte';
  import { readableWidgetColor } from './blueprint-appearance';
  import StaticWidgetAppearance from '../shell/StaticWidgetAppearance.svelte';

  let { i18n, widget, roles, catalogs, slot, savedWidgets = {}, staticAppearances }: {
    i18n: I18n; widget: NewOfflinePage['widgets'][number]; roles: NewOfflinePage['roles'];
    catalogs: Readonly<Record<string, readonly CatalogMetric[]>>; slot?: string; savedWidgets?: SavedWidgets;
    staticAppearances?: OfflinePage['static_appearances'];
  } = $props();
  const appearance = $derived(offlineWidgetPreview(widget, roles, catalogs, i18n, slot, savedWidgets, staticAppearances));
</script>

{#if appearance.kind === 'graph'}
  <GraphAppearance {i18n} appearance={appearance.appearance} />
  {#if appearance.truncated}<span>{appearance.truncated}</span>{/if}
{:else if appearance.kind === 'item'}
  <span class="offline-item-metric">{appearance.metric}</span>
  <span class="offline-item-placeholder">—</span>
  <span class="offline-item-source">{appearance.source}</span>
{:else if appearance.kind === 'saved'}
  {#if appearance.appearance.kind === 'item'}
    <span class="offline-saved-visual" style:background-color={appearance.appearance.background ? `#${appearance.appearance.background}` : undefined} style:color={readableWidgetColor(appearance.appearance.background)}>
      <BlueprintVisual {i18n} name="" appearance={appearance.appearance} />
      {#each appearance.sources as source}<span>{source.item_name} · {source.host_name}</span>{/each}
    </span>
  {:else}
    <BlueprintVisual {i18n} name="" appearance={appearance.appearance} />
  {/if}
{:else if appearance.kind === 'static'}
  <StaticWidgetAppearance {i18n} type={appearance.type} appearance={appearance.appearance} />
{:else}
  <span>{i18n.t('offline_editor.preview_preserved')}</span>
{/if}

<style>
  .offline-item-metric, .offline-item-source { display: block; overflow: hidden; text-overflow: ellipsis; }
  .offline-item-placeholder { display: block; font-size: 1.5rem; text-align: center; }
  .offline-saved-visual { display: block; width: 100%; }
</style>
