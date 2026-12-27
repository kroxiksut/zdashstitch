import type { CatalogMetric, DashboardFileAction, DashboardFileEdit, DashboardFileWidget, FileMetricAction, GraphDisplay, GraphLegend, NewOfflinePage } from './client';
import { acceptsMetricType } from './editor-composition';
import { firstFree } from './editor-geometry';

type FileDashboard = DashboardFileEdit['dashboards'][number];
type FilePage = FileDashboard['pages'][number];
export type StructureAction = Exclude<DashboardFileAction, { kind: 'replace_host' }>;

export function standalone(page: FilePage) {
  return page.known && page.widgets.every(w => w.independent);
}

function cloneWidget(w: DashboardFileWidget) {
  return { ...w, legend: w.legend && { ...w.legend }, hosts: w.hosts.map(h => ({ ...h })), gaps: w.gaps?.map(g => ({
    ...g, style: { ...g.style, colors: g.style.colors.map(c => ({ ...c })) }
  })) };
}

export function canvasWidgets(widgets: DashboardFileWidget[]): NewOfflinePage['widgets'] {
  return widgets.map(({ x, y, w, h }, index) => ({
    kind: 'preserved', widget_id: `file-${index}`, layout: { mode: 'fixed', x, y, w, h }
  }));
}

export function eligibleMetric(widget: FileMetricAction['widget'], metric: CatalogMetric) {
  const key = metric.selector;
  return metric.origin === 'template_item' && key?.kind === 'key' && !!key.value.trim()
    && !key.value.includes('{#') && !/[\p{Cc}]/u.test(key.value)
    && acceptsMetricType(widget === 'svggraph' ? 'graph' : 'item_value', metric.value_type);
}

export function defaultDisplay(): GraphDisplay {
  return { draw_type: 'line', mode: 'none', style: {
    aggregate_function: 'none', aggregate_interval: '1h', aggregate_grouping: 'item', approximation: 'avg',
    fill: 3, point_size: 3, stacked: false, width: 1, transparency: 5, axis: 'left', colors: []
  } };
}

export function defaultLegend(): GraphLegend {
  return { visible: true, statistics: false, aggregation: false, variable: false, rows: 1, columns: 4 };
}

export function hasDuplicateSources(sources: FileMetricAction['sources']) {
  return new Set(sources.map(s => JSON.stringify([s.host, s.key]))).size !== sources.length;
}

function fromCatalog(action: FileMetricAction, title: string, displays: GraphDisplay[], legend: GraphLegend): DashboardFileWidget | null {
  const graph = action.widget === 'svggraph';
  const { sources } = action;
  if (!sources.length || (!graph && sources.length !== 1)
    || sources.some(s => !validHostTarget('', s.host) || !s.key) || hasDuplicateSources(sources)) return null;
  const hosts: DashboardFileWidget['hosts'] = [];
  let current = -1;
  let row = 0;
  for (const source of sources) {
    const dataset = source.dataset ?? 0;
    if (!Number.isInteger(dataset) || dataset < 0 || dataset < current || dataset > current + 1) return null;
    if (dataset !== current) { current = dataset; row = 0; }
    hosts.push({ host: source.host, field: graph ? `ds.${dataset}.itemids.${row++}` : 'itemid.0', supported: true });
  }
  if (displays.length !== current + 1) return null;
  return { name: title, widget_type: action.widget, independent: true,
    legend: graph ? legend : undefined,
    gaps: graph ? displays.map((display, dataset) => ({ dataset, ...display })) : undefined,
    hosts,
    x: 0, y: 0, w: graph ? 36 : 12, h: graph ? 6 : 4 };
}

export function restructure(edit: DashboardFileEdit, action: StructureAction, title = '', displays = [defaultDisplay()], legend = defaultLegend()) {
  const pages = edit.dashboards[action.dashboard]?.pages;
  if (!pages || edit.actions.length >= 64) return null;
  let page = 'page' in action ? action.page : pages.length;
  let selection: string[] = [];
  const current = pages[page];
  if (action.kind !== 'add_page' && !current) return null;
  switch (action.kind) {
    case 'add_page':
      if (pages.length >= 50) return null;
      pages.push({ known: true, name: '', display_period: 0, widgets: [] });
      break;
    case 'copy_page':
      if (!standalone(current) || pages.length >= 50) return null;
      page = pages.length;
      pages.push({ ...current, widgets: current.widgets.map(cloneWidget) });
      break;
    case 'remove_page':
      if (!standalone(current) || pages.length <= 1) return null;
      pages.splice(page, 1);
      page = Math.min(page, pages.length - 1);
      break;
    case 'remove_widget':
      if (!current.widgets[action.widget]?.independent) return null;
      current.widgets.splice(action.widget, 1);
      break;
    case 'add_metric':
    case 'copy_widget':
    case 'add_clock': {
      const source = action.kind === 'add_metric' ? fromCatalog(action, title, displays, legend) :
        action.kind === 'copy_widget' ? current.widgets[action.widget] :
        { name: '', widget_type: 'clock', independent: true, hosts: [], x: 0, y: 0, w: 12, h: 4 };
      if (action.kind === 'copy_widget') page = action.target_page;
      const target = pages[page]?.widgets;
      if (!target || !source?.independent) return null;
      const layout = firstFree(canvasWidgets([...target, source]), target.length);
      if (!layout) return null;
      selection = [`file-${target.length}`];
      target.push({ ...cloneWidget(source), x: layout.x, y: layout.y });
      break;
    }
  }
  edit.actions.push(action);
  return { page, selection };
}

export function hostUses(dashboard: FileDashboard) {
  return dashboard.pages.flatMap((page, p) => page.widgets.flatMap((widget, w) =>
    widget.hosts.map(ref => ({ p, w, ref }))));
}

export function validHostTarget(from: string, to: string) {
  return from !== to && to === to.trim() && /^[a-zA-Z0-9._ -]{1,128}$/.test(to);
}

export function replaceHost(edit: DashboardFileEdit, dashboard: number, from: string, to: string): boolean {
  if (edit.actions.length >= 64 || !validHostTarget(from, to)) return false;
  const uses = hostUses(edit.dashboards[dashboard]).filter(u => u.ref.host === from);
  if (!uses.length || uses.some(u => !u.ref.supported)) return false;
  for (const { ref } of uses) ref.host = to;
  edit.actions.push({ kind: 'replace_host', dashboard, from, to });
  return true;
}
