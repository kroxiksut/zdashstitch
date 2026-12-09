import type { LocalizedText } from '../components';
import type { CatalogMetric, NewOfflinePage, OfflineWidgetEvaluation, PageMetricChoice, PageSeriesChoice } from './client';
import { overlaps, validBox } from './editor-geometry';
import { singleSource, validSource } from './offline-roles';

export interface EditorFinding {
  id: string;
  code: string;
  widget_ids: string[];
  level: 'blocking' | 'warning';
  blocks: Array<'export' | 'publication'>;
  message: LocalizedText;
}

export const MAX_GRAPH_SERIES = 32;

/** Counts logical graph rows without resolving slots to Zabbix hosts or items. */
export function graphRowCount(sources: Array<{ hosts: { role: string; selection: string } }>, roles: NewOfflinePage['roles']): number {
  return sources.reduce((count, source) => count + (source.hosts.selection === 'all'
    ? (roles[source.hosts.role]?.slots?.length ?? 0) : 1), 0);
}

export function sameMetric(first: PageMetricChoice, second: PageMetricChoice): boolean {
  return first.catalog_id === second.catalog_id && first.metric_id === second.metric_id;
}

/** Reorder whole sources, preserving their slot selectors and styling. */
export function moveGraphSource<T extends PageSeriesChoice>(sources: readonly T[], index: number, offset: -1 | 1): T[] | null {
  const target = index + offset;
  if (!Number.isInteger(index) || index < 0 || target < 0 || index >= sources.length || target >= sources.length) return null;
  const next = [...sources];
  [next[index], next[target]] = [next[target], next[index]];
  return next;
}

export function freeGraphPlaces(sources: readonly PageSeriesChoice[], index: number, roles: NewOfflinePage['roles']): string[] {
  const source = sources[index];
  if (!source || sources.length >= MAX_GRAPH_SERIES || source.hosts.selection !== 'slot' || !validSource(source.hosts, roles)) return [];
  const role = source.hosts.role;
  if (roles[role]?.cardinality !== 'many') return [];
  const peers = sources.filter((other) => sameMetric(source, other) && other.hosts.role === role);
  if (peers.some((other) => other.hosts.selection !== 'slot')) return [];
  const used = new Set(peers.map((other) => other.hosts.slot_id));
  return (roles[role].slots ?? []).filter((slot) => !used.has(slot));
}

export function graphRowForFreeSlot(
  sources: readonly PageSeriesChoice[], index: number, roles: NewOfflinePage['roles'], place: string
): PageSeriesChoice | undefined {
  if (!freeGraphPlaces(sources, index, roles).includes(place)) return;
  const { catalog_id, metric_id, hosts } = sources[index];
  return { catalog_id, metric_id, hosts: { role: hosts.role, selection: 'slot', slot_id: place } };
}

export function acceptsMetricType(kind: 'graph' | 'item_value', valueType: string): boolean {
  return kind === 'graph'
    ? valueType === 'numeric_float' || valueType === 'numeric_unsigned'
    : valueType !== 'binary' && valueType !== 'json';
}

/** One UI projection for canvas, outline and Checks; the server revalidates saves. */
export function compositionFindings(page: NewOfflinePage, metrics: Record<string, CatalogMetric[]>, evaluation?: OfflineWidgetEvaluation, embeddedCatalogs: readonly string[] = []): EditorFinding[] {
  const findings: EditorFinding[] = [];
  const add = (code: string, ids: string[], message: LocalizedText, blocks: EditorFinding['blocks'] = ['export', 'publication']): void => {
    const id = `${code}/${ids.join('/')}`;
    if (!findings.some((finding) => finding.id === id)) findings.push({ id, code, widget_ids: ids, level: blocks.length ? 'blocking' : 'warning', blocks, message });
  };
  if (!page.name.trim()) add('name_empty', [], { id: 'offline_editor.check.name' });
  if (!page.widgets.length) add('page_empty', [], { id: 'offline_editor.check.empty' }, []);
  const unrecognized = new Map(evaluation?.unrecognized.map((widget) => [widget.widget_id, widget]));
  const ids = new Set<string>();
  for (const [index, widget] of page.widgets.entries()) {
    const id = widget.widget_id ?? `widget-index-${index}`;
    if (ids.has(id)) add('duplicate_widget', [id], { id: 'offline_editor.check.ids' });
    ids.add(id);
    const box = widget.layout;
    if (box?.mode === 'fixed') {
      if (!validBox(box, [], -1)) add('layout_bounds', [id], { id: 'offline_editor.check.bounds' });
      for (let prior = 0; prior < index; prior++) {
        const other = page.widgets[prior];
        if (other.layout?.mode === 'fixed' && overlaps(box, other.layout)) add('layout_overlap', [other.widget_id ?? `widget-index-${prior}`, id], { id: 'offline_editor.check.overlap' });
      }
    }
    const issue = unrecognized.get(id);
    if (issue?.unknown_type) add('unrecognized_widget_type', [id], { id: 'compatibility.unknown_widget_type', params: { widget_type: issue.widget_type } }, []);
    if (issue && issue.unknown_field_count > 0) add('unrecognized_widget_fields', [id], { id: 'offline_editor.check.unrecognized_fields', params: { count: issue.unknown_field_count } }, []);
    if (widget.kind === 'preserved' && !widget.graph_rows) {
      if (!widget.patterns) add('opaque_read_only', [id], { id: 'offline_editor.opaque' }, []);
      continue;
    }
    const sources = widget.kind === 'graph' ? widget.metrics : widget.kind === 'preserved'
      ? widget.graph_rows?.flatMap((dataset) => dataset.rows) ?? [] : [{ ...widget.metric, hosts: widget.hosts }];
    if (!sources.length) add('widget_incomplete', [id], { id: 'offline_editor.check.incomplete' });
    if (widget.kind !== 'item_value') {
      const units = new Set(sources.map((source) => metrics[source.catalog_id]?.find((metric) => metric.id === source.metric_id)?.units).filter((unit): unit is string => unit !== undefined));
      if (units.size > 1) add('graph_mixed_units', [id], { id: 'offline_editor.check.mixed_units' }, []);
    }
    for (const source of sources) {
      if (!page.catalogs.some((pin) => pin.catalog_id === source.catalog_id) && !embeddedCatalogs.includes(source.catalog_id)) add('catalog_missing', [id], { id: 'offline_editor.check.catalog', params: { catalog: source.catalog_id } });
      const metric = metrics[source.catalog_id]?.find((metric) => metric.id === source.metric_id);
      if (!metric) add('unknown_metric', [id], { id: 'offline_editor.check.metric', params: { metric: source.metric_id } });
      else if (!acceptsMetricType(widget.kind === 'item_value' ? 'item_value' : 'graph', metric.value_type)) add('metric_type', [id], { id: 'offline_editor.check.metric_type' });
      if (!validSource(source.hosts, page.roles) || (widget.kind === 'item_value' && (widget.expansion === 'single' ? !singleSource(source.hosts, page.roles) : source.hosts.selection !== 'all'))) add('selector_invalid', [id], { id: 'offline_editor.check.role', params: { role: source.hosts.role } });
    }
    if (sources.length) add('source_binding_required', [id], { id: 'offline_editor.check.binding' }, ['publication']);
  }
  return findings;
}
