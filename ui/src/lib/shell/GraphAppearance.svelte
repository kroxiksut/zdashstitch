<script lang="ts">
  import type { I18n } from '../i18n';
  import type { DraftWidget } from './drafts';
  let { i18n, appearance }: { i18n: I18n; appearance?: DraftWidget['graph_appearance'] } = $props();
  const colors = $derived((appearance?.colors ?? []).filter((color) => /^[0-9a-fA-F]{6}$/.test(color)));
</script>

<span class="graph-plot">
  {#if appearance?.left_axis !== false && (appearance?.left_min || appearance?.left_max)}
    <span class="graph-axis-labels"><span>{appearance.left_max ?? ''}{appearance.left_units ? ` ${appearance.left_units}` : ''}</span><span>{appearance.left_min ?? ''}{appearance.left_units ? ` ${appearance.left_units}` : ''}</span></span>
  {/if}
  <span class="preview-graph-placeholder" class:no-left-axis={appearance?.left_axis === false} class:no-time-axis={appearance?.time_axis === false} class:right-axis={appearance?.right_axis === true} aria-hidden="true"></span>
  {#if appearance?.right_axis === true && (appearance?.right_min || appearance?.right_max)}
    <span class="graph-axis-labels"><span>{appearance.right_max ?? ''}{appearance.right_units ? ` ${appearance.right_units}` : ''}</span><span>{appearance.right_min ?? ''}{appearance.right_units ? ` ${appearance.right_units}` : ''}</span></span>
  {/if}
</span>
{#if appearance?.legend !== false && colors.length && !appearance?.datasets?.length}
  <span class="graph-swatches" aria-label={i18n.t('draft.preview.graph_colors')}>
    {#each colors as color, index (`${index}-${color}`)}<span class="graph-swatch" style:background-color={`#${color}`} aria-hidden="true"></span>{/each}
  </span>
{/if}
{#if appearance?.legend !== false && appearance?.datasets?.length}
  <span class="graph-datasets" style:grid-template-columns={appearance.legend_columns && appearance.legend_columns >= 1 && appearance.legend_columns <= 4 ? `repeat(${appearance.legend_columns}, minmax(0, 1fr))` : undefined}>
    {#each appearance.datasets as dataset}
      <span class="graph-dataset">
        {#if !(dataset.sources?.length)}{#each dataset.colors.filter((color) => /^[0-9a-fA-F]{6}$/.test(color)) as color, index (`${index}-${color}`)}<span class="graph-swatch" style:background-color={`#${color}`} style:height={(dataset.draw_type === 0 || dataset.draw_type === 2) && dataset.width !== null && dataset.width !== undefined && dataset.width >= 0 && dataset.width <= 10 ? `${dataset.width}px` : undefined} aria-hidden="true"></span>{/each}{/if}
        {#if dataset.label}<span>{dataset.label}</span>{/if}
        {#if dataset.host_patterns.length}<span>{i18n.t('draft.preview.graph_hosts', { patterns: dataset.host_patterns.join(', ') })}</span>{/if}
        {#if dataset.item_patterns.length}<span>{i18n.t('draft.preview.graph_items', { patterns: dataset.item_patterns.join(', ') })}</span>{/if}
        {#each dataset.sources ?? [] as source}
          <span>{#if source.color && /^[0-9a-fA-F]{6}$/.test(source.color)}<span class="graph-swatch" style:background-color={`#${source.color}`} style:height={(dataset.draw_type === 0 || dataset.draw_type === 2) && dataset.width !== null && dataset.width !== undefined && dataset.width >= 0 && dataset.width <= 10 ? `${dataset.width}px` : undefined} aria-hidden="true"></span>{/if} {source.host_name ?? i18n.t('server.preview.source_host_unknown')} · {source.item_name ?? i18n.t('server.preview.source_item_unknown')}{source.units ? ` (${source.units})` : ''}</span>
        {/each}
        {#if dataset.unresolved_items}<span>{i18n.t('draft.preview.graph_unresolved', { count: dataset.unresolved_items })}</span>{/if}
        {#if dataset.draw_type !== null && dataset.draw_type >= 0 && dataset.draw_type <= 3}<span>{i18n.t(dataset.draw_type === 0 ? 'draft.preview.draw.line' : dataset.draw_type === 1 ? 'draft.preview.draw.points' : dataset.draw_type === 2 ? 'draft.preview.draw.steps' : 'draft.preview.draw.bars')}</span>{/if}
        {#if (dataset.draw_type === 0 || dataset.draw_type === 2) && dataset.fill !== null && dataset.fill !== undefined}<span>{i18n.t('draft.preview.graph_fill', { value: dataset.fill })}</span>{/if}
        {#if dataset.stacked && dataset.draw_type !== null && dataset.draw_type !== 1}<span>{i18n.t('draft.preview.graph_stacked')}</span>{/if}
      </span>
    {/each}
  </span>
{/if}
{#if appearance?.legend !== false && appearance?.legend_statistic}<span>{i18n.t('draft.preview.graph_stats_empty')}</span>{/if}
{#each appearance?.references ?? [] as reference}
  <span>{i18n.t(reference.kind === 'time' ? 'draft.preview.reference_time' : reference.kind === 'item' ? 'draft.preview.reference_item' : reference.kind === 'host' ? 'draft.preview.reference_host' : 'draft.preview.reference_other', { name: reference.source_kind === 'dashboard' ? i18n.t('draft.preview.graph_reference_dashboard') : reference.target_name ?? i18n.t('draft.preview.graph_reference_unknown') })}</span>
{/each}
