<script lang="ts">
  import type { I18n } from '../i18n';
  import type { DraftWidget } from './drafts';

  let { i18n, widget }: { i18n: I18n; widget: DraftWidget } = $props();
  const graph = $derived(widget.type === 'svggraph' ? widget.graph_appearance : undefined);
  const datasets = $derived((graph?.datasets ?? []).filter((dataset) =>
    dataset.host_patterns.length || dataset.item_patterns.length || dataset.sources?.length || dataset.unresolved_items > 0));
  const item = $derived(widget.type === 'item' ? widget.item_appearance : undefined);
</script>

{#snippet source(host: string | null, metric: string | null, units?: string)}
  <bdi>{host ?? i18n.t('server.preview.source_host_unknown')}</bdi> ·
  <bdi>{metric ?? i18n.t('server.preview.source_item_unknown')}</bdi>{units ? ` (${units})` : ''}
{/snippet}

<div class="widget-source-details">
  {#if datasets.length}
    <ol>
      {#each datasets as dataset}
        <li>
          {#if dataset.label}<strong><bdi>{dataset.label}</bdi></strong>{/if}
          {#if dataset.host_patterns.length}<div>{i18n.t('draft.preview.graph_hosts', { patterns: dataset.host_patterns.join(', ') })}</div>{/if}
          {#if dataset.item_patterns.length}<div>{i18n.t('draft.preview.graph_items', { patterns: dataset.item_patterns.join(', ') })}</div>{/if}
          {#if dataset.sources?.length}
            <ol>
              {#each dataset.sources as row}
                <li>{@render source(row.host_name, row.item_name, row.units)}</li>
              {/each}
            </ol>
          {/if}
          {#if dataset.unresolved_items}<div class="muted">{i18n.t('draft.preview.graph_unresolved', { count: dataset.unresolved_items })}</div>{/if}
        </li>
      {/each}
    </ol>
  {:else if widget.sources?.length}
    <ol>{#each widget.sources as row}<li>{@render source(row.host_name, row.item_name)}</li>{/each}</ol>
  {:else if item?.host_name || item?.item_name}
    <p>{@render source(item.host_name, item.item_name)}</p>
  {:else if !graph?.references?.length && !widget.sources_partial}
    <p class="muted">{i18n.t(widget.sources === undefined
      ? 'server.preview.sources_unavailable' : 'server.preview.source_empty')}</p>
  {/if}
  {#each graph?.references ?? [] as reference}
    <p>{i18n.t(reference.kind === 'time' ? 'draft.preview.reference_time' : reference.kind === 'item' ? 'draft.preview.reference_item' : reference.kind === 'host' ? 'draft.preview.reference_host' : 'draft.preview.reference_other', {
      name: reference.source_kind === 'dashboard' ? i18n.t('draft.preview.graph_reference_dashboard') : reference.target_name ?? i18n.t('draft.preview.graph_reference_unknown')
    })}</p>
  {/each}
  {#if widget.sources_partial}<p class="muted">{i18n.t('server.preview.sources_partial')}</p>{/if}
  {#if widget.unbound_sources}<p class="muted">{i18n.t('draft.preview.widget_sources_unbound', { count: widget.unbound_sources })}</p>{/if}
</div>

<style>
  .widget-source-details { overflow-wrap: anywhere; }
  ol { padding-inline-start: var(--space-5); }
</style>
