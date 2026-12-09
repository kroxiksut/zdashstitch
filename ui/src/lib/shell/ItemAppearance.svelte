<script lang="ts">
  import type { I18n } from '../i18n';
  import type { DraftWidget } from './drafts';
  import { readableWidgetColor } from '../library/blueprint-appearance';
  let { i18n, widget }: { i18n: I18n; widget: DraftWidget } = $props();
  const appearance = $derived(widget.item_appearance);
  const background = $derived(appearance?.background && /^[0-9a-f]{6}$/i.test(appearance.background) ? appearance.background : null);
</script>

<span class="item-appearance" style:background-color={background ? `#${background}` : undefined} style:color={readableWidgetColor(background)}>
{#if appearance?.description}<span>{appearance.description}</span>{/if}
<span class="item-value-placeholder" aria-label={i18n.t('server.preview.layout_only')} style:color={readableWidgetColor(background, appearance?.value_color)}>—</span>
{#if appearance?.host_name || appearance?.item_name}
  <span>{appearance.host_name ?? i18n.t('server.preview.source_host_unknown')} · {appearance.item_name ?? i18n.t('server.preview.source_item_unknown')}</span>
{:else if widget.sources?.length}
  {#each widget.sources as source}
    <span>{source.host_name ?? i18n.t('server.preview.source_host_unknown')} · {source.item_name ?? i18n.t('server.preview.source_item_unknown')}</span>
  {/each}
{/if}
</span>

<style>
  .item-value-placeholder { display: block; font-size: 1.5rem; text-align: center; width: 100%; }
  .item-appearance { display: block; width: 100%; }
</style>
