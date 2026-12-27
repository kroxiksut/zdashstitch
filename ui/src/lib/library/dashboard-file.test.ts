import { render } from 'svelte/server';
import { describe, expect, it } from 'vitest';
import { createI18n } from '../i18n';
import { CSRF_HEADER } from '../session';
import { defaultDisplay, defaultLegend, eligibleMetric, replaceHost, restructure } from './file-actions';
import DashboardFileLegend from './DashboardFileLegend.svelte';
import { validInterval, reconcileDrawing } from './graph-aggregation';
import { createCatalogClient, type CatalogMetric, type DashboardFileEdit, type FileMetricAction } from './client';
import DashboardFileEditor from './DashboardFileEditor.svelte';
import DashboardFilePages from './DashboardFilePages.svelte';
import DashboardFileGaps from './DashboardFileGaps.svelte';

const edit: DashboardFileEdit = {
  series_palette: ['1A7C11', '2774A4', 'F63100'],
  fingerprint: 'synthetic',
  actions: [],
  dashboards: [
    { name: 'DB', display_period: 30, auto_start: true, pages: [
      { known: true, name: 'Overview', display_period: 0, widgets: [
        { independent: true, name: '<img src=x>', widget_type: 'clock', x: 0, y: 0, w: 12, h: 4, hosts: [] },
        { independent: false, name: '', widget_type: 'future_widget', x: 12, y: 0, w: 5, h: 4, hosts: [] }
      ] },
      { known: true, name: 'Second page', display_period: 60, widgets: [] }
    ] },
    { name: 'Another dashboard', display_period: 60, auto_start: false, pages: [] }
  ]
};

describe('native dashboard files', () => {
  it('creates separate data sets with local row indices and rejects missing sets', () => {
    const view = structuredClone(edit);
    const sources = ['A', 'B', 'C'].map((host, i) => ({
      dataset: i < 2 ? 0 : 1, catalog_id: host, version: 1, metric_id: 'm', host, key: 'db.rate'
    }));
    const action: FileMetricAction = { kind: 'add_metric', dashboard: 0, page: 1, widget: 'svggraph', sources };
    const displays = [{ ...defaultDisplay(), mode: 'zero', draw_type: 'staircase' },
      { ...defaultDisplay(), mode: 'last_known', draw_type: 'line' }] as const;
    expect(restructure(view, action)).toBeNull();
    expect(restructure(view, { ...action, sources: [...sources].reverse() }, '', [...displays])).toBeNull();
    expect(restructure(view, action, 'Graph', [...displays])).toBeTruthy();
    const graph = view.dashboards[0].pages[1].widgets[0];
    expect(graph.hosts.map(h => h.field)).toEqual(['ds.0.itemids.0', 'ds.0.itemids.1', 'ds.1.itemids.0']);
    expect(graph.gaps).toEqual(displays.map((display, dataset) => ({ dataset, ...display })));
    expect(replaceHost(view, 0, 'C', 'Pilot')).toBe(true);
    expect(graph.hosts[2].host).toBe('Pilot');
  });

  it.each([16, 17, 50, 51])('keeps %i explicitly selected series across data sets', count => {
    const view = structuredClone(edit);
    const sources = Array.from({ length: count }, (_, index) => ({
      dataset: index < 15 ? 0 : 1,
      catalog_id: 'a', version: 1, metric_id: 'm', host: `Host${index}`, key: 'db.rate'
    }));
    const action: FileMetricAction = { kind: 'add_metric', dashboard: 0, page: 1, widget: 'svggraph', sources };
    const displays = [defaultDisplay(), defaultDisplay()];
    expect(restructure(view, { ...action, sources: [...sources, sources[count - 1]] }, 'Graph', displays)).toBeNull();
    expect(restructure(view, action, 'Graph', displays)).toBeTruthy();
    const graph = view.dashboards[0].pages[1].widgets[0];
    expect(graph.hosts).toHaveLength(count);
    expect(graph.hosts[15].field).toBe('ds.1.itemids.0');
    expect(graph.hosts.at(-1)?.field).toBe(`ds.1.itemids.${count - 16}`);
  });
  it('allows direct numeric graph sources and non-binary, non-JSON values only', () => {
    const metric: CatalogMetric = { id: 'm', name: 'DB', selector: { kind: 'key', value: 'db.rate' },
      origin: 'template_item', value_type: 'numeric_float', units: '' };
    expect(eligibleMetric('svggraph', metric)).toBe(true);
    expect(eligibleMetric('svggraph', { ...metric, value_type: 'text' })).toBe(false);
    expect(eligibleMetric('item', { ...metric, value_type: 'text' })).toBe(true);
    for (const kind of ['item','svggraph'] as const) {
      expect(eligibleMetric(kind, { ...metric, value_type: 'binary' })).toBe(false);
      expect(eligibleMetric(kind, { ...metric, value_type: 'json' })).toBe(false);
      expect(eligibleMetric(kind, { ...metric, origin: 'lld_prototype' })).toBe(false);
      expect(eligibleMetric(kind, { ...metric, selector: { kind: 'key', value: 'db[{#ID}]' } })).toBe(false);
      expect(eligibleMetric(kind, { ...metric, selector: { kind: 'alias', value: 'alias' } })).toBe(false);
    }
  });

  it('adds a graph across catalogs and a value, then replaces a host without rewriting the action log', () => {
    const view = structuredClone(edit);
    const first = { catalog_id: 'a', version: 2, metric_id: 'm', host: 'First', key: 'db.rate' };
    const second = { ...first, catalog_id: 'b', version: 1, host: 'Second' };
    const action: FileMetricAction = { kind: 'add_metric', dashboard: 0, page: 1, widget: 'svggraph', sources: [first, second] };
    expect(restructure(view, { ...action, sources: [first, first] })).toBeNull();
    expect(restructure(view, { ...action, widget: 'item' })).toBeNull();
    expect(restructure(view, { ...action, sources: [{ ...first, host: '*' }] })).toBeNull();
    expect(view.actions).toHaveLength(0);
    expect(restructure(view, action, 'Graph', [{ ...defaultDisplay(), mode: 'zero', draw_type: 'staircase' }])?.selection).toEqual(['file-0']);
    expect(restructure(view, { ...action, widget: 'item', sources: [second] }, 'Value')?.selection).toEqual(['file-1']);
    const [graph, item] = view.dashboards[0].pages[1].widgets;
    expect(graph.gaps).toEqual([{ ...defaultDisplay(), dataset: 0, mode: 'zero', draw_type: 'staircase' }]);
    expect(item.gaps).toBeUndefined();
    expect(graph.legend).toEqual(defaultLegend());
    expect(item.legend).toBeUndefined();
    expect(graph).toMatchObject({ name: 'Graph', w: 36, h: 6, x: 0, y: 0, independent: true });
    expect(item).toMatchObject({ name: 'Value', w: 12, h: 4, x: 36, y: 0 });
    expect(replaceHost(view, 0, 'Second', 'New')).toBe(true);
    expect(graph.hosts.map(h => [h.host, h.field])).toEqual([['First','ds.0.itemids.0'],['New','ds.0.itemids.1']]);
    expect(item.hosts[0]).toEqual({ host: 'New', field: 'itemid.0', supported: true });
    expect(second.host).toBe('Second');
    expect(view.actions).toHaveLength(3);
  });
  it('protects linked content, places copies, and logs only successful changes', () => {
    const v = structuredClone(edit);
    const pages = v.dashboards[0].pages;
    const here = { dashboard: 0, page: 0 };
    expect(restructure(v, { ...here, kind: 'remove_page' })).toBeNull();
    expect(restructure(v, { ...here, kind: 'remove_widget', widget: 1 })).toBeNull();
    expect(restructure(v, { ...here, kind: 'copy_widget', widget: 0, target_page: 0 })?.selection).toEqual(['file-2']);
    expect(pages[0].widgets[2].x).toBe(17);
    expect(restructure(v, { ...here, kind: 'copy_widget', widget: 2, target_page: 1 })?.page).toBe(1);
    expect(pages[1].widgets[0].x).toBe(0);
    expect(restructure(v, { dashboard: 0, kind: 'copy_page', page: 1 })?.page).toBe(2);
    pages[2].widgets[0].name = 'Copy';
    expect(pages[1].widgets[0].name).not.toBe('Copy');
    expect(restructure(v, { dashboard: 0, kind: 'remove_page', page: 2 })?.page).toBe(1);
    expect(restructure(v, { dashboard: 0, kind: 'add_page' })?.page).toBe(2);
    expect(restructure(v, { dashboard: 0, kind: 'add_clock', page: 2 })?.selection).toEqual(['file-0']);
    Object.assign(pages[2].widgets[0], { w: 72, h: 64 });
    expect(restructure(v, { dashboard: 0, kind: 'add_clock', page: 2 })).toBeNull();
    expect(v.actions).toHaveLength(6);
  });
  it('previews precise references, blocks partial changes and records a scoped replacement', () => {
    const view = structuredClone(edit);
    const widget = view.dashboards[0].pages[0].widgets[0];
    widget.hosts = [{ host: 'original', field: 'itemid.0', supported: true }];
    view.dashboards[0].pages[1].widgets.push(structuredClone(widget));
    view.dashboards[1].pages.push(structuredClone(view.dashboards[0].pages[0]));
    const second = view.dashboards[0].pages[1].widgets[0].hosts[0];
    second.supported = false;
    expect(replaceHost(view, 0, 'original', 'pilot')).toBe(false);
    expect(widget.hosts[0].host).toBe('original');
    second.supported = true;
    expect(replaceHost(view, 0, 'original', 'pilot*')).toBe(false);
    expect(replaceHost(view, 0, 'original', 'pilot')).toBe(true);
    expect(second.host).toBe('pilot');
    expect(view.dashboards[1].pages[0].widgets[0].hosts[0].host).toBe('original');
    expect(view.actions).toEqual([{ kind: 'replace_host', dashboard: 0, from: 'original', to: 'pilot' }]);
  });
  it('accepts whole-second intervals in the supported Zabbix range', () => {
    for (const v of ['1','1s','25y','1M','5m','788400000','1d','3h','1w','1000ms','1000000us','788400000000000000ns']) {
      expect(validInterval(v), v).toBe(true);
    }
    for (const v of ['','01m','0','0s','26y','1.5h','1h30m','1m ',' 1s','999ms','1500ms','1ns','788400001','788400000000000001ns','{$MACRO}']) {
      expect(validInterval(v), v).toBe(false);
    }
  });
  it('reconciles incompatible draw types without overwriting custom aggregation', () => {
    const { style } = defaultDisplay();
    style.approximation = 'all';
    reconcileDrawing(style, 'line', false);
    expect(style.approximation).toBe('all');
    reconcileDrawing(style, 'line', true);
    expect(style.approximation).toBe('avg');
    reconcileDrawing(style, 'bar', true);
    expect(style.aggregate_function).toBe('avg');
    style.aggregate_function = 'first';
    style.aggregate_interval = '15m';
    reconcileDrawing(style, 'bar', true);
    reconcileDrawing(style, 'points', true);
    expect(style.stacked).toBe(false);
    expect(style.aggregate_function).toBe('first');
    expect(style.aggregate_interval).toBe('15m');
  });
  it('keeps the modes of copied graph data sets independent', () => {
    const view = structuredClone(edit);
    const original = view.dashboards[0].pages[0].widgets[0];
    original.widget_type = 'svggraph';
    original.legend = defaultLegend();
    original.gaps = [{ ...defaultDisplay(), dataset: 0 }, { ...defaultDisplay(), dataset: 1, mode: 'connected', draw_type: 'points' }];
    original.gaps[1].style.colors.push({ row: 0, value: '173DBB' });
    restructure(view, { kind: 'copy_widget', dashboard: 0, page: 0, widget: 0, target_page: 1 });
    const copy = view.dashboards[0].pages[1].widgets[0];
    copy.gaps![1].mode = 'last_known';
    copy.gaps![1].draw_type = 'bar';
    copy.gaps![1].style.colors[0].value = '123ABC';
    copy.gaps![1].style.axis = 'right';
    copy.legend!.rows = 9;
    copy.gaps![0].style.fill = 10;
    copy.gaps![0].style.aggregate_function = 'sum';
    copy.gaps![0].style.aggregate_grouping = 'dataset';
    expect(original.gaps[0].style.aggregate_function).toBe('none');
    expect(original.gaps[0].style.aggregate_grouping).toBe('item');
    expect(original.legend.rows).toBe(1);
    expect(original.gaps[0].style.fill).toBe(3);
    expect(original.gaps[1].style.colors[0].value).toBe('173DBB');
    expect(original.gaps[1].style.axis).toBe('left');
    expect(original.gaps[1].draw_type).toBe('points');
    expect(copy.gaps![0].draw_type).toBe('line');
    expect(original.gaps[1].mode).toBe('connected');
    expect(copy.gaps![0].mode).toBe('none');
  });
  for (const locale of ['en', 'ru'] as const) {
    it('validates aggregation controls in ' + locale, () => {
      const i18n = createI18n(locale);
      const { style } = defaultDisplay();
      const draw = () => render(DashboardFileGaps, { props: {
        i18n, dataset: 0, mode: 'none', drawType: 'line', style
      } }).body;
      expect(draw()).toMatch(/class="aggregate-interval\b[^>]*disabled/);
      expect(draw()).toContain(i18n.t('dashboard_file.agg_last'));
      style.aggregate_function = 'min';
      style.aggregate_interval = '0m';
      expect(draw()).toContain(i18n.t('dashboard_file.bad_interval'));
      style.aggregate_interval = '15m';
      expect(draw()).not.toContain(i18n.t('dashboard_file.bad_interval'));
      expect(draw()).not.toMatch(/class="aggregate-grouping\b[^>]*disabled/);
      style.stacked = true;
      expect(draw()).toMatch(/value="all"[^>]*disabled/);
    });
    it('controls legend layout and statistics in ' + locale, () => {
      const i18n = createI18n(locale);
      for (const visible of [true, false]) for (const statistics of [true, false]) {
        const legend = { ...defaultLegend(), visible, statistics };
        const { body } = render(DashboardFileLegend, { props: { i18n, legend } });
        expect(body).toContain(i18n.t('dashboard_file.legend_statistics'));
        expect(body).toMatch(/class="legend-columns\b/);
        expect(body).toMatch(/class="legend-rows\b/);
        expect(/class="legend-columns\b[^>]*disabled/.test(body)).toBe(!visible || statistics);
        expect(/class="legend-rows\b[^>]*disabled/.test(body)).toBe(!visible);
      }
    });
    it(`labels all draw types and disables only inactive gap modes in ${locale}`, () => {
      const i18n = createI18n(locale);
      for (const drawType of ['line', 'points', 'staircase', 'bar'] as const) {
        const { body } = render(DashboardFileGaps, { props: { i18n, dataset: 1, mode: 'zero', drawType, style: defaultDisplay().style } });
        expect(body).toContain(i18n.t('dashboard_file.line_width'));
        expect(body).toContain(i18n.t('dashboard_file.axis'));
        expect(body).toContain(i18n.t('dashboard_file.transparency'));
        const inactive = drawType === 'points' || drawType === 'bar';
        expect(/class="fill\b[^>]*disabled/.test(body)).toBe(inactive);
        expect(/class="point-size\b[^>]*disabled/.test(body)).toBe(drawType !== 'points');
        expect(/class="stacked\b[^>]*disabled/.test(body)).toBe(drawType === 'points');
        expect(body).toContain(i18n.t('dashboard_file.draw_type', { number: 2 }));
        expect(body).toContain(i18n.t(inactive ? 'dashboard_file.gap_inactive' : 'dashboard_file.gap_help'));
        const gapSelect = body.match(/<select\b[^>]*\bgap-mode\b[^>]*>/)?.[0];
        expect(gapSelect).toBeDefined();
        expect(/\bdisabled\b/.test(gapSelect!)).toBe(inactive);
        for (const key of ['draw_line', 'draw_points', 'draw_staircase', 'draw_bar'] as const) {
          expect(body).toContain(i18n.t(`dashboard_file.${key}`));
        }
      }
    });
    it(`renders file controls, existing editor and escaped titles in ${locale}`, () => {
      const i18n = createI18n(locale);
      const entry = render(DashboardFileEditor, { props: { i18n } }).body;
      expect(entry).toContain(i18n.t('dashboard_file.choose'));
      const { body } = render(DashboardFilePages, { props: { i18n, edit } });
      for (const text of ['Another dashboard', 'Second page', 'future_widget', '&lt;img src=x',
        i18n.t('dashboard_file.canvas_help'), i18n.t('offline_editor.canvas')]) expect(body).toContain(text);
      expect(body).not.toContain('<img src=x>');
      expect(body).not.toContain(i18n.t('offline_editor.canvas_help'));
      expect(body).toContain(i18n.t('dashboard_file.no_catalog'));
      const withCatalog = render(DashboardFilePages, { props: { i18n, edit, catalogs: [
        { name: 'DB <test>', version: 3, catalog_id: 'a', metrics: 2, export_format_version: '8.0',
          discovery_rules: 0, metrics_with_hints: 0, omitted_template_dashboards: 0, diagnostics: [] }
      ] } }).body;
      expect(withCatalog).toContain('DB &lt;test');
      expect(withCatalog).toContain(i18n.t('dashboard_file.metrics'));
      expect(withCatalog).toContain(i18n.t('dashboard_file.value'));
      expect(withCatalog).toContain(i18n.t('dashboard_file.extra'));
      expect(withCatalog).toContain(i18n.t('dashboard_file.add_dataset'));
      expect(withCatalog).toContain(i18n.t('dashboard_file.missing_data', { number: 1 }));
      for (const key of ['gap_none', 'gap_connected', 'gap_zero', 'gap_last'] as const) {
        expect(withCatalog).toContain(i18n.t(`dashboard_file.${key}`));
      }
    });
  }

  it('uses separate protected uploads for inspect and copy and returns the original fingerprint', async () => {
    const file = new File(['synthetic'], 'DB 8.xml');
    const paths: string[] = [];
    let counter = 0;
    const client = createCatalogClient(async (path, init) => {
      const uri = String(path);
      if (uri === '/api/session') return Response.json({ csrf_token: 'local' });
      expect(init?.credentials).toBe('same-origin');
      expect(init?.method).toBe('POST');
      expect(new Headers(init?.headers).get(CSRF_HEADER)).toBe('local');
      paths.push(uri);
      if (uri === '/api/upload-sets') return Response.json({ id: String(++counter) });
      if (uri.startsWith('/api/uploads/')) {
        expect(init?.body).toBe(file);
        return Response.json({});
      }
      if (uri.endsWith('/inspect')) return Response.json(edit);
      expect(JSON.parse(String(init?.body))).toEqual(edit);
      return Response.json({ id: 'copy', display_name: 'edited.xml' });
    });
    const view = await client.inspectDashboardFile(file);
    expect((await client.saveDashboardFile(file, view)).display_name).toBe('edited.xml');
    expect(paths).toEqual([
      '/api/upload-sets', '/api/uploads/1/files/DB%208.xml', '/api/library/dashboard-files/1/inspect',
      '/api/upload-sets', '/api/uploads/2/files/DB%208.xml', '/api/library/dashboard-files/2/copy'
    ]);
  });
});
