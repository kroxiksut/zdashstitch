import { render } from 'svelte/server';
import { describe, expect, it } from 'vitest';
import { createI18n } from '../i18n';
import type { CatalogMetric, NewOfflinePage, OfflinePage, PortablePageWidget } from './client';
import { offlineWidgetPreview, offlineWidgetPreviewText } from './offline-widget-preview';
import OfflineWidgetVisual from './OfflineWidgetVisual.svelte';
import EditorCanvas from './EditorCanvas.svelte';

const ru = createI18n('ru');
const roles: NewOfflinePage['roles'] = { nodes: { cardinality: 'many', slots: ['b', 'a'], description: 'Серверы' } };
const catalogs: Record<string, CatalogMetric[]> = { c: [{ id: 'm', name: 'Память', value_type: 'numeric_unsigned', units: 'B', origin: 'template_item' }] };
const graph: NewOfflinePage['widgets'][number] = { kind: 'graph', title: 'Память', metrics: [
  { catalog_id: 'c', metric_id: 'm', hosts: { role: 'nodes', selection: 'all' }, color: '#' + '12AB34' },
  { catalog_id: 'c', metric_id: 'missing', hosts: { role: 'nodes', selection: 'slot', slot_id: 'b' }, color: 'url(unsafe)' }
] };

describe('offline widget preview', () => {
  it('shows selected metrics, logical places and explicit colors without claiming live values', () => {
    const result = offlineWidgetPreview(graph, roles, catalogs, ru);
    expect(result.kind).toBe('graph');
    if (result.kind !== 'graph') throw new Error('expected graph');
    expect(result.appearance.datasets?.map(({label, colors}) => ({label, colors}))).toEqual([
      { label: 'Память · Группа: Серверы, место: b', colors: ['12AB34'] },
      { label: 'Память · Группа: Серверы, место: a', colors: ['12AB34'] },
      { label: 'Метрика недоступна · Группа: Серверы, место: b', colors: [] },
    ]);
    const body = render(OfflineWidgetVisual, { props: { i18n: ru, widget: graph, roles, catalogs } }).body;
    expect(body).toContain('Память');
    expect(body).toContain('Группа: Серверы, место: a');
    expect(body).toContain(`#${result.appearance.colors[0]}`);
    expect(body).not.toContain('url(unsafe)');
  });

  it('bounds a large graph preview and announces the first rows shown', () => {
    const many = { nodes: { cardinality: 'many' as const, slots: Array.from({ length: 256 }, (_, index) => `node-${index}`) } };
    if (graph.kind !== 'graph') throw new Error('expected graph');
    const expanded = { ...graph, metrics: Array.from({ length: 3 }, () => graph.metrics[0]) };
    const view = offlineWidgetPreview(expanded, many, catalogs, ru);
    if (view.kind !== 'graph') throw new Error('expected graph preview');
    expect(view.appearance.datasets).toHaveLength(512);
    expect(view.truncated).toBe(ru.t('offline_editor.preview_graph_truncated', { count: 512 }));
    expect(offlineWidgetPreviewText(expanded, many, catalogs, ru)).toContain(view.truncated);
  });

  it('shows a value card with no invented value and reports invalid selections', () => {
    const item: NewOfflinePage['widgets'][number] = { kind: 'item_value', title: 'Карточка',
      metric: { catalog_id: 'c', metric_id: 'm' }, hosts: { role: 'nodes', selection: 'slot', slot_id: 'missing' }, expansion: 'single' };
    expect(offlineWidgetPreview(item, roles, catalogs, ru)).toEqual({ kind: 'item', metric: 'Память', source: 'Выбор узла не завершён' });
    const body = render(OfflineWidgetVisual, { props: { i18n: ru, widget: item, roles, catalogs } }).body;
    expect(body).toContain('Память');
    expect(body).toContain('—');
    expect(body).toContain('Выбор узла не завершён');
  });

  it('labels each expanded card with its logical place, not a server host', () => {
    const item: NewOfflinePage['widgets'][number] = { kind: 'item_value', title: 'Card',
      metric: { catalog_id: 'c', metric_id: 'm' }, hosts: { role: 'nodes', selection: 'all' }, expansion: 'widget_per_host' };
    expect(offlineWidgetPreview(item, roles, catalogs, ru, 'b')).toEqual({ kind: 'item', metric: 'Память', source: 'Группа: Серверы, место: b' });
    expect(offlineWidgetPreview(item, roles, catalogs, ru, 'not-present')).toEqual({ kind: 'item', metric: 'Память', source: 'Выбор узла не завершён' });
  });

  it('does not pretend a preserved widget has a known visual', () => {
    const widget: NewOfflinePage['widgets'][number] = { kind: 'preserved', widget_id: 'p' };
    const body = render(OfflineWidgetVisual, { props: { i18n: ru, widget, roles, catalogs } }).body;
    expect(body).toContain('Сохранённый виджет; вид не проверен');
  });

  it('announces type-only schematics as illustrative and preserves unknown status', () => {
    const widget: NewOfflinePage['widgets'][number] = { kind: 'preserved', widget_id: 'p' };
    const saved: PortablePageWidget = { type: 'zabbix', id: 'p', name: 'Clock', widget_type: 'clock', registry_state: 'unknown', layout: { mode: 'auto', w: 12, h: 5 }, fields: [] };
    const body = render(OfflineWidgetVisual, { props: { i18n: ru, widget, roles, catalogs, savedWidgets: { p: saved } } }).body;
    const accessible = offlineWidgetPreviewText(widget, roles, catalogs, ru, undefined, { p: saved });
    expect(body).toContain(ru.t('draft.preview.schematic'));
    expect(accessible).toContain(ru.t('draft.preview.schematic'));
  });

  it('keeps recognizable static widgets schematic when the exact source version is unavailable', () => {
    const widget: NewOfflinePage['widgets'][number] = { kind: 'preserved', widget_id: 'p' };
    const savedWidgets = { p: {
      type: 'zabbix', id: 'p', name: 'Clock', widget_type: 'clock', registry_state: 'known',
      layout: { mode: 'auto', w: 12, h: 5 },
      fields: [
        { name: 'clock_type', field_type: 0, registry_state: 'known', value: { kind: 'integer', value: 1 } },
        { name: 'time_sec', field_type: 0, registry_state: 'known', value: { kind: 'integer', value: 1 } },
        { name: 'unverified', value: 'do-not-display' },
      ],
    } } as const;
    const body = render(OfflineWidgetVisual, { props: { i18n: ru, widget, roles, catalogs, savedWidgets } }).body;
    const accessible = offlineWidgetPreviewText(widget, roles, catalogs, ru, undefined, savedWidgets);
    expect(body).toContain('clock-placeholder');
    expect(body).toContain(ru.t('draft.preview.schematic'));
    expect(accessible).toBe(ru.t('draft.preview.schematic'));
    expect(body).not.toContain(ru.t('draft.preview.static_digital'));
    expect(body).not.toContain('--:--:--');
    expect(body).not.toContain('do-not-display');
  });

  it('renders proven page-scoped settings and falls back when the type or widget differs', () => {
    const widget: NewOfflinePage['widgets'][number] = { kind: 'preserved', widget_id: 'p' };
    const saved: PortablePageWidget = {
      type: 'zabbix', id: 'p', name: 'Clock', widget_type: 'clock', registry_state: 'known',
      layout: { mode: 'fixed', x: 0, y: 0, w: 12, h: 5 }, fields: []
    };
    const clock = {
      kind: 'clock', show_header: true, clock_type: 1, time_type: null, time_format: null, time_seconds: true,
    } as const;
    const props = { i18n: ru, widget, roles, catalogs, savedWidgets: { p: saved } };
    const body = render(OfflineWidgetVisual, { props: { ...props, staticAppearances: { p: clock } } }).body;
    expect(body).toContain(ru.t('draft.preview.static_settings'));
    expect(body).toContain(ru.t('draft.preview.static_digital'));
    expect(body).toContain('--:--:--');
    expect(offlineWidgetPreviewText(widget, roles, catalogs, ru, undefined, { p: saved }, { p: clock }))
      .toContain(ru.t('draft.preview.static_digital'));
    const wrongAppearances: Array<NonNullable<OfflinePage['static_appearances']>> = [
      { other: clock },
      { p: { kind: 'hostavail', show_header: true, layout: 1, only_totals: null } },
    ];
    for (const staticAppearances of wrongAppearances) {
      const body = render(OfflineWidgetVisual, { props: { ...props, staticAppearances } }).body;
      expect(body).toContain(ru.t('draft.preview.schematic'));
      expect(body).not.toContain('--:--:--');
    }
  });

  it('projects known saved graph fields and the current pattern, preserving ambiguity', () => {
    const widget: NewOfflinePage['widgets'][number] = { kind: 'preserved', widget_id: 'p', patterns: { 'ds.0.items.0': 'Memory*' } };
    const saved: PortablePageWidget = { type: 'zabbix', id: 'p', name: 'Graph', widget_type: 'svggraph', registry_state: 'known', layout: { mode: 'fixed', x: 0, y: 0, w: 12, h: 5 }, fields: [
      { name: 'ds.0.items.0', field_type: 1, registry_state: 'known', value: { kind: 'dynamic_pattern', value: 'Old*' } },
      { name: 'ds.0.color', field_type: 1, registry_state: 'known', value: { kind: 'string', value: '11AA55' } },
      { name: 'ds.0.itemids.0', field_type: 4, registry_state: 'known', value: { kind: 'metric', catalog: 'c', metric: 'm', hosts: { role: 'nodes', selection: 'slot', slot_id: 'a' } } },
      { name: 'legend', field_type: 0, registry_state: 'known', value: { kind: 'integer', value: 1 } },
      { name: 'legend', field_type: 0, registry_state: 'unknown', value: { kind: 'integer', value: 0 } }
    ] };
    const result = offlineWidgetPreview(widget, roles, catalogs, ru, undefined, { p: saved });
    expect(result.kind).toBe('saved');
    if (result.kind !== 'saved' || result.appearance.kind !== 'graph') throw new Error('expected saved graph');
    expect(result.appearance.appearance.datasets?.[0]).toMatchObject({ item_patterns: ['Memory*'], colors: ['11AA55'] });
    expect(result.appearance.appearance.datasets?.[0].sources).toEqual([{ host_name: 'Группа: Серверы, место: a', item_name: 'Память', units: '', resolved: true, color: '11AA55' }]);
    expect(result.appearance.appearance.datasets?.[0].unresolved_items).toBe(0);
    expect(result.appearance.appearance.legend).toBeNull();
    const body = render(OfflineWidgetVisual, { props: { i18n: ru, widget, roles, catalogs, savedWidgets: { p: saved } } }).body;
    expect(body).toContain('Memory*');
    expect(body).toContain('#' + '11AA55');
    expect(body).not.toContain('Old*');
    expect(body).not.toContain('Сохранённый виджет; вид не проверен');
    const canvas = render(EditorCanvas, { props: { i18n: ru, widgets: [{ ...widget, layout: saved.layout }], titles: ['Graph'], roles, catalogs,
      savedWidgets: { p: saved }, onchange() {}, onremove() {}, onduplicate() {} } }).body;
    expect(canvas).toContain('graph-preview');
    expect(canvas).toContain('Memory*');
  });

  it('distinguishes a same-page period provider, dashboard selector and an unresolved edge', () => {
    const widget: NewOfflinePage['widgets'][number] = { kind: 'preserved', widget_id: 'p' };
    const field = (name: string, value: string) => ({
      name, field_type: 1, registry_state: 'known', value: { kind: 'string', value }
    });
    const graph = (id: string, name: string, fields: unknown[]): PortablePageWidget => ({
      type: 'zabbix', id, name, widget_type: 'svggraph', registry_state: 'known',
      layout: { mode: 'fixed', x: 0, y: 0, w: 12, h: 5 }, fields
    });
    const p = graph('p', 'Signals', [field('time_period._reference', 'ABCDE._timeperiod')]);
    const g = graph('g', 'Период нагрузки', [field('reference', 'ABCDE')]);
    const named = { p, g };
    const body = render(OfflineWidgetVisual, { props: { i18n: ru, widget, roles, catalogs, savedWidgets: named } }).body;
    expect(body).toContain(ru.t('draft.preview.reference_time', { name: 'Период нагрузки' }));
    expect(body).not.toContain('ABCDE');
    expect(offlineWidgetPreviewText(widget, roles, catalogs, ru, undefined, named)).toContain('Период нагрузки');
    const unresolved: Array<Record<string, PortablePageWidget>> = [
      { p }, { p, g, duplicate: graph('duplicate', 'Duplicate', [field('reference', 'ABCDE')]) }
    ];
    for (const saved of unresolved) {
      expect(offlineWidgetPreviewText(widget, roles, catalogs, ru, undefined, saved))
        .toContain(ru.t('draft.preview.graph_reference_unknown'));
    }
    const dashboard = graph('p', 'Signals', [field('time_period._reference', 'DASHBOARD._timeperiod')]);
    const en = createI18n('en');
    expect(offlineWidgetPreviewText(widget, roles, catalogs, en, undefined, { p: dashboard, g }))
      .toContain(en.t('draft.preview.graph_reference_dashboard'));
  });

  it('shows known saved item appearance without exposing an unresolved value, and refuses unknown widgets', () => {
    const widget: NewOfflinePage['widgets'][number] = { kind: 'preserved', widget_id: 'p' };
    const saved: PortablePageWidget = { type: 'zabbix', id: 'p', name: 'Card', widget_type: 'item', registry_state: 'known', layout: { mode: 'auto', w: 12, h: 5 }, fields: [
      { name: 'description', field_type: 1, registry_state: 'known', value: { kind: 'string', value: 'CPU' } },
      { name: 'value_color', field_type: 1, registry_state: 'known', value: { kind: 'string', value: 'red;url(unsafe)' } },
      { name: 'itemid', field_type: 4, registry_state: 'known', value: { kind: 'metric', catalog: 'c', metric: 'm', hosts: { role: 'nodes', selection: 'slot', slot_id: 'a' } } }
    ] };
    const body = render(OfflineWidgetVisual, { props: { i18n: ru, widget, roles, catalogs, savedWidgets: { p: saved } } }).body;
    expect(body).toContain('CPU');
    expect(body).toContain('—');
    expect(body).toContain('Группа: Серверы, место: a');
    expect(body).toContain('Память');
    expect(body).not.toContain('unsafe');
    expect(offlineWidgetPreview(widget, roles, catalogs, ru, undefined, { p: { ...saved, registry_state: 'unknown' } })).toEqual({ kind: 'preserved' });
  });

  it('does not present an LLD prototype as a selected instance or resolve ambiguous source fields', () => {
    const widget: NewOfflinePage['widgets'][number] = { kind: 'preserved', widget_id: 'p' };
    const instance = { name: 'itemid', field_type: 4, registry_state: 'known', value: { kind: 'lld_instance', catalog: 'c', metric: 'm', hosts: { role: 'nodes', selection: 'slot', slot_id: 'a' }, source_key: 'private-key' } };
    const saved: PortablePageWidget = { type: 'zabbix', id: 'p', name: 'Card', widget_type: 'item', registry_state: 'known', layout: { mode: 'auto', w: 12, h: 5 }, fields: [instance] };
    const view = offlineWidgetPreview(widget, roles, catalogs, ru, undefined, { p: saved });
    if (view.kind !== 'saved') throw new Error('expected saved item');
    expect(view.sources).toEqual([]);
    const body = render(OfflineWidgetVisual, { props: { i18n: ru, widget, roles, catalogs, savedWidgets: { p: saved } } }).body;
    expect(body).not.toContain('private-key');
    const ambiguous = { ...saved, fields: [instance, { ...instance, value: { ...instance.value, kind: 'metric' } }] };
    const duplicate = offlineWidgetPreview(widget, roles, catalogs, ru, undefined, { p: ambiguous });
    if (duplicate.kind !== 'saved') throw new Error('expected saved item');
    expect(duplicate.sources).toEqual([]);
  });

  it('includes unresolved graph sources in its accessible description', () => {
    const widget: NewOfflinePage['widgets'][number] = { kind: 'preserved', widget_id: 'p' };
    const saved: PortablePageWidget = { type: 'zabbix', id: 'p', name: 'Graph', widget_type: 'svggraph', registry_state: 'known', layout: { mode: 'auto', w: 12, h: 5 }, fields: [
      { name: 'ds.0.itemids.0', field_type: 4, registry_state: 'known', value: { kind: 'unresolved', object_kind: 'item', display_name: '' } }
    ] };
    const text = offlineWidgetPreviewText(widget, roles, catalogs, ru, undefined, { p: saved });
    expect(text).toContain(ru.t('draft.preview.graph_unresolved', { count: 1 }));
  });

  it('orders saved explicit graph sources by numeric row, independent of stored field order', () => {
    const widget: NewOfflinePage['widgets'][number] = { kind: 'preserved', widget_id: 'p' };
    const source = (index: number, slot: string) => ({
      name: `ds.0.itemids.${index}`, field_type: 4, registry_state: 'known',
      value: { kind: 'metric', catalog: 'c', metric: 'm', hosts: { role: 'nodes', selection: 'slot', slot_id: slot } },
    });
    const saved: PortablePageWidget = { type: 'zabbix', id: 'p', name: 'Graph', widget_type: 'svggraph',
      registry_state: 'known', layout: { mode: 'auto', w: 12, h: 5 }, fields: [source(10, 'a'), source(2, 'b')] };
    const result = offlineWidgetPreview(widget, roles, catalogs, ru, undefined, { p: saved });
    if (result.kind !== 'saved' || result.appearance.kind !== 'graph') throw new Error('expected saved graph');
    expect(result.appearance.appearance.datasets?.[0].sources?.map((row) => row.host_name)).toEqual([
      'Группа: Серверы, место: b', 'Группа: Серверы, место: a',
    ]);
  });

  it('retains a second unresolved graph row and associates a known color only with its own source', () => {
    const widget: NewOfflinePage['widgets'][number] = { kind: 'preserved', widget_id: 'p' };
    const saved: PortablePageWidget = { type: 'zabbix', id: 'p', name: 'Graph', widget_type: 'svggraph', registry_state: 'known', layout: { mode: 'auto', w: 12, h: 5 }, fields: [
      { name: 'ds.0.itemids.0', field_type: 4, registry_state: 'known', value: { kind: 'metric', catalog: 'c', metric: 'm', hosts: { role: 'nodes', selection: 'slot', slot_id: 'a' } } },
      { name: 'ds.0.itemids.1', field_type: 4, registry_state: 'known', value: { kind: 'unresolved', object_kind: 'item', display_name: '' } },
      { name: 'ds.0.color.0', field_type: 1, registry_state: 'known', value: { kind: 'string', value: '00AAFF' } },
      { name: 'ds.0.color.1', field_type: 1, registry_state: 'known', value: { kind: 'string', value: 'FF0000' } }
    ] };
    const view = offlineWidgetPreview(widget, roles, catalogs, ru, undefined, { p: saved });
    if (view.kind !== 'saved' || view.appearance.kind !== 'graph') throw new Error('expected saved graph');
    const dataset = view.appearance.appearance.datasets?.[0];
    expect(dataset?.unresolved_items).toBe(1);
    expect(dataset?.sources).toHaveLength(1);
    expect(dataset?.sources?.[0].color).toBe('00AAFF');
    const body = render(OfflineWidgetVisual, { props: { i18n: ru, widget, roles, catalogs, savedWidgets: { p: saved } } }).body;
    expect(body).toContain('#' + '00AAFF');
    expect(body).toContain('#' + 'FF0000');
    expect(offlineWidgetPreviewText(widget, roles, catalogs, ru, undefined, { p: saved })).toContain(ru.t('draft.preview.graph_unresolved', { count: 1 }));
  });
});
