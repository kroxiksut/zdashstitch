<script module lang="ts">
  import type { I18n } from '../i18n';
  import type { OfflineDashboard, OfflinePage, PortablePageWidget } from './client';
  import type { ReviewSourceAddress } from './review-hosts';

  export type PortableSourceEntry = ReviewSourceAddress & {
    page_name: string; widget_name: string; field_name: string | null;
    metric_name: string | null; source_key: string | null;
  };

  function sourceKind(widget: PortablePageWidget | undefined): 'widget.type.svggraph' | 'widget.type.item' | null {
    if (widget?.type === 'graph' || (widget?.type === 'zabbix' && widget.widget_type === 'svggraph')) {
      return 'widget.type.svggraph';
    }
    if (widget?.type === 'item_value' || (widget?.type === 'zabbix' && widget.widget_type === 'item')) {
      return 'widget.type.item';
    }
    return null;
  }

  export function portableSourceLabel(i18n: I18n, draft: OfflinePage | OfflineDashboard, entry: PortableSourceEntry): string {
    const project = draft.bundle.project;
    const pages = project.kind === 'dashboard' ? project.root.pages : [project.root];
    const kind = sourceKind(pages[entry.page_index]?.widgets[entry.widget_index]);
    const widget = kind === null
      ? entry.widget_name
      : i18n.t('portable_lld.source_widget', { name: entry.widget_name, kind: i18n.t(kind) });
    const address = i18n.t('portable_lld.source_address', {
      page: entry.page_index + 1, widget: entry.widget_index + 1, field: entry.field_index + 1
    });
    const row = kind === 'widget.type.svggraph' && entry.field_name?.match(/^ds\.(\d+)\.itemids\.(\d+)$/);
    const field = row
      ? i18n.t('portable_lld.graph_row', { dataset: Number(row[1]) + 1, row: Number(row[2]) + 1 })
      : entry.field_name;
    const details = [address, field, entry.role, entry.slot, entry.metric_name, entry.source_key].filter(Boolean).join(' / ');
    return i18n.t('portable_lld.source_location', { page: entry.page_name, widget, details });
  }
</script>

<script lang="ts">
  let { i18n, draft, entries, selected, disabled, onchange, checkedSources, suggestedHostName = null, onusehost }: {
    i18n: I18n;
    draft: OfflinePage | OfflineDashboard;
    entries: readonly PortableSourceEntry[];
    selected: number;
    disabled: boolean;
    onchange: (index: number) => boolean;
    checkedSources?: ReadonlySet<number>;
    suggestedHostName?: string | null;
    onusehost?: () => void;
  } = $props();
</script>

<label>
  {i18n.t('portable_lld.field')}
  <select value={selected} {disabled} onchange={(event) => {
    if (!onchange(Number(event.currentTarget.value))) event.currentTarget.value = String(selected);
  }}>
    {#each entries as entry, index}
      {@const source = portableSourceLabel(i18n, draft, entry)}
      <option value={index}>{checkedSources?.has(index) ? i18n.t('portable_lld.source_checked', { source }) : source}</option>
    {/each}
  </select>
</label>
{#if suggestedHostName !== null && onusehost}
  <button type="button" {disabled} onclick={onusehost}>{i18n.t('portable_lld.reuse_host', { name: suggestedHostName })}</button>
{/if}
