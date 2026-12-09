<script lang="ts">
  import type { I18n } from '../i18n';
  import GraphAppearance from '../shell/GraphAppearance.svelte';
  import type { blueprintAppearance } from './blueprint-appearance';
  import { readableWidgetColor } from './blueprint-appearance';

  let { i18n, name, appearance }: {
    i18n: I18n; name: string; appearance: ReturnType<typeof blueprintAppearance> | null;
  } = $props();
</script>

{#if appearance?.kind === 'graph'}
  {#if appearance.appearance.show_header}<span class="widget-name">{name}</span>{/if}
  <GraphAppearance {i18n} appearance={appearance.appearance} />
{:else if appearance?.kind === 'item'}
  {#if appearance.showHeader}<span class="widget-name">{name}</span>{/if}
  {#if appearance.description}<span>{appearance.description}</span>{/if}
  <span class="item-placeholder" style:color={readableWidgetColor(appearance.background, appearance.valueColor)}>—</span>
{:else}
  <strong>{i18n.t('reusable.blueprint_placement_new')}</strong><span>{name}</span>
{/if}

<style>
  .item-placeholder { display: block; font-size: 1.5rem; text-align: center; }
</style>
