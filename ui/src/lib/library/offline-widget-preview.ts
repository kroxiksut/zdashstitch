import type { I18n } from '../i18n';
import type { GraphAppearance } from '../shell/drafts';
import type { CatalogMetric, NewOfflinePage, PageHostSelection, PageMetricChoice, PortablePageWidget, ReusableBlueprint } from './client';
import { graphSourcePlaces, validSource } from './offline-roles';
import { blueprintAppearance } from './blueprint-appearance';
import { staticAppearanceFor, staticColumnLabel, staticWidgetSettings, staticWidgetShape } from '../shell/static-widget-preview';
import type { StaticAppearance } from '../shell/drafts';

type Widget = NewOfflinePage['widgets'][number];
type Catalogs = Readonly<Record<string, readonly CatalogMetric[]>>;
export type SavedWidgets = Readonly<Record<string, PortablePageWidget>>;
const MAX_GRAPH_PREVIEW_ROWS = 512;
type GraphReference = NonNullable<GraphAppearance['references']>[number];

function namedFields(widget: Extract<PortablePageWidget, { type: 'zabbix' }>, name: string) {
  return widget.fields.filter((field): field is Record<string, unknown> =>
    !!field && typeof field === 'object' && 'name' in field && field.name === name);
}

function fieldString(field: Record<string, unknown>, verifyType = true): string | undefined {
  if (verifyType && (field.field_type !== 1 || field.registry_state !== 'known')) return undefined;
  const typed = field.value;
  return typed && typeof typed === 'object' && 'kind' in typed && typed.kind === 'string'
    && 'value' in typed && typeof typed.value === 'string' ? typed.value : undefined;
}

function periodReference(graph: Extract<PortablePageWidget, { type: 'zabbix' }>, page: SavedWidgets): GraphReference[] {
  const refs = namedFields(graph, 'time_period._reference');
  if (!refs.length) return [];
  const unknown = { kind: 'time', source_kind: 'unknown', target_name: null } as const;
  const value = refs.length === 1 ? fieldString(refs[0]) : undefined;
  if (!value || namedFields(graph, 'time_period.from').length || namedFields(graph, 'time_period.to').length) return [unknown];
  if (value === 'DASHBOARD._timeperiod') return [{ kind: 'time', source_kind: 'dashboard', target_name: null }];
  const token = /^([A-Z]{5})\._timeperiod$/.exec(value)?.[1];
  if (!token) return [unknown];
  const providers = Object.values(page).flatMap((widget) => widget.type === 'zabbix'
    ? namedFields(widget, 'reference').filter((field) => fieldString(field, false) === token).map((field) => ({ widget, field }))
    : []);
  if (providers.length !== 1) return [unknown];
  const [{ widget, field }] = providers;
  if (widget.id === graph.id || widget.registry_state !== 'known' || widget.widget_type !== 'svggraph'
    || !widget.name.trim() || !fieldString(field) || namedFields(widget, 'reference').length !== 1) return [unknown];
  return [{ kind: 'time', source_kind: 'widget', target_name: widget.name }];
}

/** Project only registered scalar fields; unknown fields still count for ambiguity. */
function portableSource(raw: unknown, roles: NewOfflinePage['roles'], catalogs: Catalogs, i18n: I18n) {
  if (!raw || typeof raw !== 'object' || !('registry_state' in raw) || raw.registry_state !== 'known'
    || !('field_type' in raw) || raw.field_type !== 4 || !('value' in raw) || !raw.value || typeof raw.value !== 'object') return null;
  const value = raw.value;
  if (!('kind' in value) || value.kind !== 'metric'
    || !('catalog' in value) || typeof value.catalog !== 'string' || !('metric' in value) || typeof value.metric !== 'string'
    || !('hosts' in value) || !value.hosts || typeof value.hosts !== 'object'
    || !('role' in value.hosts) || typeof value.hosts.role !== 'string'
    || !('selection' in value.hosts) || !['one', 'all', 'slot'].includes(String(value.hosts.selection))) return null;
  const hosts: PageHostSelection = { role: value.hosts.role, selection: value.hosts.selection as PageHostSelection['selection'],
    ...('slot_id' in value.hosts && typeof value.hosts.slot_id === 'string' ? { slot_id: value.hosts.slot_id } : {}) };
  return { host_name: sourceName(hosts, roles, i18n), item_name: metricName({ catalog_id: value.catalog, metric_id: value.metric }, catalogs, i18n), units: '',
    resolved: value.kind === 'metric' && validSource(hosts, roles) && !!catalogs[value.catalog]?.some((metric) => metric.id === value.metric) };
}

function savedAppearance(widget: Extract<Widget, { kind: 'preserved' }>, saved: PortablePageWidget | undefined,
  roles: NewOfflinePage['roles'], catalogs: Catalogs, i18n: I18n, page: SavedWidgets) {
  if (!saved || saved.id !== widget.widget_id || saved.type !== 'zabbix' || saved.registry_state !== 'known'
    || (saved.widget_type !== 'svggraph' && saved.widget_type !== 'item')) return null;
  const fields: ReusableBlueprint['fields'] = [];
  if (saved.fields.length > 512) return null;
  for (const raw of saved.fields) {
    if (!raw || typeof raw !== 'object' || !('name' in raw) || typeof raw.name !== 'string'
      || !('field_type' in raw) || typeof raw.field_type !== 'number') continue;
    let value: ReusableBlueprint['fields'][number]['value'] = { kind: 'unknown' };
    if ('registry_state' in raw && raw.registry_state === 'known' && 'value' in raw
      && raw.value && typeof raw.value === 'object' && 'kind' in raw.value && 'value' in raw.value) {
      const kind = raw.value.kind;
      const v = raw.value.value;
      if (kind === 'integer' && typeof v === 'number') value = { kind, value: v };
      if (kind === 'string' && typeof v === 'string') value = { kind, value: v };
      if (kind === 'dynamic_pattern' && typeof v === 'string') {
        value = { kind: 'string', value: widget.patterns?.[raw.name] ?? v };
      }
    }
    fields.push({ name: raw.name, field_type: raw.field_type, value });
  }
  const appearance = blueprintAppearance({ format: 'zdashstitch.widget-blueprint/v1', blueprint_id: '', name: '', version: 1,
    adapter: '', widget_type: saved.widget_type, parameters: { roles: [], metrics: [] }, fields });
  const sourceFields = saved.fields.filter((raw): raw is Record<string, unknown> => !!raw && typeof raw === 'object' && 'name' in raw && typeof raw.name === 'string');
  if (appearance.kind === 'item') {
    const candidates = sourceFields.filter((field) => /^itemid(?:\.0)?$/.test(field.name as string));
    const source = candidates.length === 1 ? portableSource(candidates[0], roles, catalogs, i18n) : null;
    return { appearance, sources: source ? [source] : [] };
  }
  const indices = [...new Set(fields.map((field) => /^ds\.(\d+)\./.exec(field.name)?.[1]).filter((value): value is string => value !== undefined && Number(value) < 64).map(Number))].sort((a, b) => a - b);
  const datasets = appearance.appearance.datasets?.map((dataset, position) => {
    const candidates = sourceFields.filter((field) => new RegExp(`^ds\\.${indices[position]}\\.itemids\\.\\d+$`).test(field.name as string))
      .sort((left, right) => Number((left.name as string).split('.').at(-1)) - Number((right.name as string).split('.').at(-1)));
    const edited = widget.graph_rows?.find((dataset) => dataset.dataset === indices[position]);
    const sources = edited ? edited.rows.map((row) => {
      const metric = catalogs[row.catalog_id]?.find((entry) => entry.id === row.metric_id);
      return { host_name: sourceName(row.hosts, roles, i18n), item_name: metricName(row, catalogs, i18n),
        units: metric?.units ?? '', color: row.color, resolved: !!metric && validSource(row.hosts, roles) };
    }) : candidates.filter((field) => candidates.filter((other) => other.name === field.name).length === 1).flatMap((field) => {
      const source = portableSource(field, roles, catalogs, i18n);
      if (!source) return [];
      const index = (field.name as string).split('.').at(-1);
      let colorFields = fields.filter((entry) => entry.name === `ds.${indices[position]}.color.${index}`);
      if (!colorFields.length && candidates.length === 1) colorFields = fields.filter((entry) => entry.name === `ds.${indices[position]}.color`);
      const colorField = colorFields.length === 1 ? colorFields[0] : undefined;
      const color = colorField?.field_type === 1 && colorField.value.kind === 'string' && typeof colorField.value.value === 'string'
        && /^[0-9a-f]{6}$/i.test(colorField.value.value) ? colorField.value.value.toUpperCase() : undefined;
      return [{ ...source, ...(color ? { color } : {}) }];
    });
    return { ...dataset, sources, unresolved_items: edited
      ? sources.filter((source) => !source.resolved).length
      : Math.max(0, dataset.unresolved_items - sources.filter((source) => source.resolved).length) };
  });
  const references = periodReference(saved, page);
  return { appearance: { ...appearance, appearance: { ...appearance.appearance, datasets, references } }, sources: [] };
}

function metricName(choice: PageMetricChoice, catalogs: Catalogs, i18n: I18n): string {
  const name = catalogs[choice.catalog_id]?.find((metric) => metric.id === choice.metric_id)?.name?.trim();
  return name || i18n.t('offline_editor.preview_metric_missing');
}

function sourceName(hosts: PageHostSelection, roles: NewOfflinePage['roles'], i18n: I18n): string {
  if (!validSource(hosts, roles)) return i18n.t('offline_editor.preview_source_missing');
  const role = roles[hosts.role].description?.trim() || hosts.role;
  if (hosts.selection === 'slot') return i18n.t('offline_editor.preview_source_slot', { role, slot: hosts.slot_id ?? '' });
  return i18n.t(hosts.selection === 'all' ? 'offline_editor.preview_source_all' : 'offline_editor.preview_source_one', { role });
}

/** Local selections only: role/slot labels are not names of Zabbix hosts. */
export function offlineWidgetPreview(widget: Widget, roles: NewOfflinePage['roles'], catalogs: Catalogs, i18n: I18n, slot?: string, savedWidgets: SavedWidgets = {}, staticAppearances: Readonly<Record<string, StaticAppearance>> = {}) {
  if (widget.kind === 'preserved') {
    const stored = savedWidgets[widget.widget_id];
    if (stored?.type === 'zabbix' && staticWidgetShape(stored.widget_type)) {
      const appearance = stored.registry_state === 'known' && Object.hasOwn(staticAppearances, widget.widget_id)
        ? staticAppearanceFor(stored.widget_type, staticAppearances[widget.widget_id])
        : undefined;
      return { kind: 'static' as const, type: stored.widget_type, appearance };
    }
    const saved = savedAppearance(widget, stored, roles, catalogs, i18n, savedWidgets);
    return saved ? { kind: 'saved' as const, ...saved } : { kind: 'preserved' as const };
  }
  if (widget.kind === 'item_value') {
    const hosts: PageHostSelection = slot && widget.hosts.selection === 'all'
      ? { role: widget.hosts.role, selection: 'slot', slot_id: slot } : widget.hosts;
    return { kind: 'item' as const, metric: metricName(widget.metric, catalogs, i18n), source: sourceName(hosts, roles, i18n) };
  }
  const datasets: Array<NonNullable<GraphAppearance['datasets']>[number]> = [];
  let totalRows = 0;
  for (const series of widget.metrics) {
    const sources = graphSourcePlaces(series.hosts, roles);
    totalRows += sources.length;
    const color = series.color && /^#[0-9a-f]{6}$/i.test(series.color) ? series.color.slice(1).toUpperCase() : null;
    datasets.push(...sources.slice(0, MAX_GRAPH_PREVIEW_ROWS - datasets.length).map((hosts) => ({
      label: i18n.t('offline_editor.preview_series', { metric: metricName(series, catalogs, i18n), source: sourceName(hosts, roles, i18n) }),
      colors: color ? [color] : [], host_patterns: [], item_patterns: [], draw_type: null, unresolved_items: 0
    })));
  }
  const appearance: GraphAppearance = { colors: datasets.flatMap((dataset) => dataset.colors),
    legend: null, left_axis: null, right_axis: null, time_axis: null, datasets };
  return { kind: 'graph' as const, appearance, truncated: totalRows > datasets.length
    ? i18n.t('offline_editor.preview_graph_truncated', { count: datasets.length }) : null };
}

export function offlineWidgetPreviewText(widget: Widget, roles: NewOfflinePage['roles'], catalogs: Catalogs, i18n: I18n, slot?: string, savedWidgets: SavedWidgets = {}, staticAppearances: Readonly<Record<string, StaticAppearance>> = {}): string {
  const preview = offlineWidgetPreview(widget, roles, catalogs, i18n, slot, savedWidgets, staticAppearances);
  if (preview.kind === 'preserved') return i18n.t('offline_editor.preview_preserved');
  if (preview.kind === 'static') {
    if (!preview.appearance) return i18n.t('draft.preview.schematic');
    const settings = staticWidgetSettings(i18n, preview.appearance);
    if (preview.appearance.kind === 'tophosts' && Array.isArray(preview.appearance.column_titles)) {
      settings.push(...preview.appearance.column_titles.slice(0, 16).map((code) => staticColumnLabel(i18n, code)).filter(Boolean));
    }
    return settings.join(' · ') || i18n.t('draft.preview.schematic');
  }
  if (preview.kind === 'saved') {
    if (preview.appearance.kind === 'item') return [preview.appearance.description, ...preview.sources.map((source) => `${source.item_name} · ${source.host_name}`)].filter(Boolean).join('; ');
    const { datasets = [], references = [], overlays } = preview.appearance.appearance;
    return [
      ...references.map((ref) => i18n.t('draft.preview.reference_time', {
        name: ref.source_kind === 'dashboard' ? i18n.t('draft.preview.graph_reference_dashboard') : ref.target_name ?? i18n.t('draft.preview.graph_reference_unknown')
      })),
      ...(overlays ? [
        i18n.t('draft.preview.graph_inverted_rows', { pattern: overlays.inverted_items }),
        i18n.t('draft.preview.graph_problem_host', { host: overlays.problem_host }),
      ] : []),
      ...datasets.flatMap((dataset) => [dataset.label, ...dataset.host_patterns, ...dataset.item_patterns, ...(dataset.sources ?? []).map((source) => `${source.item_name} · ${source.host_name}`), dataset.unresolved_items ? i18n.t('draft.preview.graph_unresolved', { count: dataset.unresolved_items }) : ''])
    ].filter(Boolean).join('; ');
  }
  if (preview.kind === 'item') return `${preview.metric} · ${preview.source}`;
  return [preview.truncated, ...(preview.appearance.datasets ?? []).map((dataset) => dataset.label)].filter(Boolean).join('; ');
}
