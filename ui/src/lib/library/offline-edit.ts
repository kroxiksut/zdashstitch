import type { NewOfflinePage, OfflineDashboard, OfflinePage, CatalogSummary, CatalogMetric, PortablePageWidget, PageSeriesChoice } from './client';
import { ApiFailure } from '../api';

/** Use the draft's own catalog copy, including when the library has changed. */
export function savedMetricName(page: OfflinePage, catalogId: string, metricId: string): string {
  return page.bundle.catalogs[catalogId]?.metrics.find((metric) => metric.id === metricId)?.name || metricId;
}

export function duplicateMetricNames(metrics: readonly CatalogMetric[]): Set<string> {
  const seen = new Set<string>(); const duplicates = new Set<string>();
  for (const metric of metrics) {
    if (seen.has(metric.name)) duplicates.add(metric.name);
    else seen.add(metric.name);
  }
  return duplicates;
}

/** Search is local to the visible catalog and never changes the selected rows. */
export function filterCatalogMetrics(metrics: readonly CatalogMetric[], input: string): readonly CatalogMetric[] {
  const query = input.trim().toLowerCase();
  if (!query) return metrics;
  return metrics.filter((metric) => [metric.name, metric.id, metric.selector?.value]
    .some((value) => value?.toLowerCase().includes(query)));
}

/** Local validation and source conflicts need an edit, not an automatic retry. */
export function isPageSaveRetryable(failure: unknown): boolean {
  if (failure instanceof ApiFailure) return ![
    'offline_page_invalid', 'offline_page_conflict', 'offline_page_edit_lost', 'offline_page_widget_removal_dependency',
    'offline_dashboard_sources_conflict', 'offline_copied_graph_rows_blocked'
  ].includes(failure.response?.code ?? '');
  return !(failure instanceof Error && failure.message === 'offline_page_invalid');
}

export function canSavePageName(name: string, savedName?: string): boolean {
  return !!name.trim() || (name === '' && savedName === '');
}

/** Reconcile a lost local HTTP response by reading, never by a blind second write. */
export async function saveKnownPage(client: {
  updatePage: (id: string, revision: number, content: NewOfflinePage, confirmedRemovals?: string[]) => Promise<OfflinePage>;
  page: (id: string) => Promise<OfflinePage>;
}, before: OfflinePage, content: NewOfflinePage, confirmedRemovals?: string[]): Promise<OfflinePage> {
  const patch = {
    ...content,
    widgets: content.widgets.map((widget) => {
      if (widget.kind !== 'preserved') return widget;
      const saved = before.copied_graph_rows?.[widget.widget_id];
      if (saved?.state !== 'linked_item') return widget;
      const patch = { ...widget };
      if (saved.source_widget_id === patch.graph_item_source_widget_id) delete patch.graph_item_source_widget_id;
      if (saved.period_source_widget_id === patch.graph_period_source_widget_id) delete patch.graph_period_source_widget_id;
      return patch;
    })
  };
  try { return await client.updatePage(before.local_id, before.revision, patch, confirmedRemovals); }
  catch (failure) {
    if (failure instanceof ApiFailure) throw failure;
    const latest = await client.page(before.local_id);
    if (latest.revision === before.revision + 1 && canonicalEditorState(pageRequestFromSaved(latest)) === canonicalEditorState(content)) return latest;
    if (latest.revision !== before.revision) throw new ApiFailure(409, { code: 'offline_page_conflict', params: {} });
    throw failure;
  }
}

type DashboardRevisionResult = { status: 'ready'; dashboard: OfflineDashboard } | { status: 'failed' | 'superseded' };

/** A page save makes earlier dashboard revisions unusable for the overview. */
export class DashboardRevisionLoad {
  private request = 0;

  constructor(private readonly read: (id: string) => Promise<OfflineDashboard>) {}

  cancel(): void { this.request += 1; }

  async load(id: string, minimumRevision: () => number): Promise<DashboardRevisionResult> {
    const request = ++this.request;
    let dashboard: OfflineDashboard | undefined;
    try { dashboard = await this.read(id); } catch { /* Leave the last successful form intact. */ }
    if (request !== this.request) return { status: 'superseded' };
    if (!dashboard || dashboard.local_id !== id || !Number.isSafeInteger(dashboard.revision)
      || dashboard.revision < minimumRevision()) return { status: 'failed' };
    return { status: 'ready', dashboard };
  }
}

export function canonicalEditorState(value: unknown): string {
  return JSON.stringify(value, (_key, item: unknown) => item !== null && typeof item === 'object' && !Array.isArray(item)
    ? Object.fromEntries(Object.entries(item).sort(([left], [right]) => left.localeCompare(right))) : item);
}

/** Editing an existing widget remains unfinished even when every field is cleared. */
export function hasPendingEditorInput(editingWidget: number | null, title: string, selected: readonly PageSeriesChoice[], roleId: string, slots: string): boolean {
  return editingWidget !== null || selected.length > 0 || !!title.trim() || !!roleId.trim() || !!slots.trim();
}

/** A form being edited is separate from the last applied widget in the page. */
export function widgetFormChanged(previous: NewOfflinePage['widgets'][number] | null, title: string, selected: PageSeriesChoice[]): boolean {
  if (previous === null) return !!title.trim() || selected.length > 0;
  if (previous.kind === 'preserved') return true;
  const sources = previous.kind === 'graph' ? previous.metrics : [{ ...previous.metric, hosts: previous.hosts }];
  return title !== previous.title || canonicalEditorState(selected) !== canonicalEditorState(sources);
}

function editableGraphPatterns(widget: Extract<PortablePageWidget, { type: 'zabbix' }>): Record<string, string> {
  if (widget.widget_type !== 'svggraph' || widget.registry_state !== 'known') return {};
  const patterns: Array<[string, string]> = [];
  for (const field of widget.fields) {
    if (!field || typeof field !== 'object' || !('name' in field) || typeof field.name !== 'string'
      || !/^(?:(?:ds|or)\.\d+\.(?:hosts|items)\.\d+|problemhosts\.\d+)$/.test(field.name)
      || !('field_type' in field) || field.field_type !== 1
      || !('registry_state' in field) || field.registry_state !== 'known'
      || !('value' in field) || !field.value || typeof field.value !== 'object'
      || !('kind' in field.value) || field.value.kind !== 'dynamic_pattern'
      || !('value' in field.value) || typeof field.value.value !== 'string') continue;
    patterns.push([field.name, field.value.value]);
  }
  return Object.fromEntries(patterns);
}

/** Address only existing editable expressions. The other fields stay in the saved bundle. */
export function widgetRequestFromSaved(widget: PortablePageWidget): NewOfflinePage['widgets'][number] {
  if (widget.type === 'graph') return {
    kind: 'graph', widget_id: widget.id, layout: { ...widget.layout }, title: widget.title,
    metrics: widget.series.map((series) => ({
      catalog_id: series.metric.catalog, metric_id: series.metric.metric,
      hosts: { ...series.hosts }, ...(series.color === undefined ? {} : { color: series.color })
    }))
  };
  if (widget.type === 'item_value') return {
    kind: 'item_value', widget_id: widget.id, layout: { ...widget.layout }, title: widget.title,
    metric: { catalog_id: widget.metric.catalog, metric_id: widget.metric.metric },
    hosts: { ...widget.hosts }, expansion: widget.expansion
  };
  const patterns = editableGraphPatterns(widget);
  return { kind: 'preserved', widget_id: widget.id, layout: { ...widget.layout }, ...(Object.keys(patterns).length ? { patterns } : {}) };
}

export function pageRequestFromSaved(page: OfflinePage): NewOfflinePage {
  return {
    name: page.bundle.project.root.name,
    display_period: page.bundle.project.root.display_period,
    catalogs: page.catalog_versions.map((pin) => ({ ...pin })),
    roles: Object.fromEntries(Object.entries(page.bundle.project.roles).map(([id, role]) => [id, { ...role, ...(role.slots ? { slots: [...role.slots] } : {}) }])),
    widgets: page.bundle.project.root.widgets.map((saved) => {
      const request = widgetRequestFromSaved(saved);
      const graph = page.copied_graph_rows?.[saved.id];
      if (request.kind !== 'preserved') return request;
      if (graph?.state === 'linked_item') return {
        ...request, graph_item_source_widget_id: graph.source_widget_id,
        ...(graph.period_source_widget_id === undefined ? {} : { graph_period_source_widget_id: graph.period_source_widget_id })
      };
      return graph?.state === 'editable'
        ? { ...request, graph_rows: graph.datasets.map((dataset) => ({
          dataset: dataset.dataset, rows: dataset.rows.map((row) => ({ ...row, hosts: { ...row.hosts } }))
        })) }
        : request;
    })
  };
}

/** Pinned catalog copies keep the form useful even when the library is unavailable. */
export function savedCatalogChoices(page: OfflinePage): CatalogSummary[] {
  return page.catalog_versions.map((pin) => {
    const catalog = page.bundle.catalogs[pin.catalog_id];
    if (!catalog) throw new Error('offline_page_missing_catalog');
    return {
      ...pin, name: catalog.source.template_name ?? pin.catalog_id,
      export_format_version: catalog.source.export_format_version ?? null,
      metrics: catalog.metrics.length, discovery_rules: 0, metrics_with_hints: 0,
      omitted_template_dashboards: 0, diagnostics: []
    };
  });
}
