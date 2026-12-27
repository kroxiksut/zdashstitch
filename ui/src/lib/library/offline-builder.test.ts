import { render } from 'svelte/server';
import { describe, expect, it } from 'vitest';
import { createI18n } from '../i18n';
import { CSRF_HEADER } from '../session';
import OfflinePageBuilder from './OfflinePageBuilder.svelte';
import OfflineDashboardBuilder from './OfflineDashboardBuilder.svelte';
import PortablePatternReview from './PortablePatternReview.svelte';
import PortablePublication from '../publication/PortablePublication.svelte';
import type { ActiveConnection, ConnectionProfile } from '../connections/client';
import { createCatalogClient, type NewOfflinePage, type OfflineDashboard, type OfflinePage, type PageRole, type PageSeriesChoice } from './client';
import { canSavePageName, DashboardRevisionLoad, duplicateMetricNames, filterCatalogMetrics, hasPendingEditorInput, isPageSaveRetryable, pageRequestFromSaved, savedCatalogChoices, savedMetricName, saveKnownPage, widgetFormChanged } from './offline-edit';
import { ApiFailure } from '../api';
import { createHttpWorkcopyClients } from '../workcopy/client';
import DraftsScreen from '../shell/DraftsScreen.svelte';
import type { PortableDeploymentLink } from '../publication/client';
import { canCheckPublishedRoleGrowth, canCheckRepeatedGraphTitle, unsupportedMixedRepeatedCardCount, usesPrivateMixedCreate } from '../publication/model';
import { appendsThirdSlot, canAppendDashboardRoleSlot, nextSlotId, singleSource, validNewRole, validSource } from './offline-roles';
import { compositionFindings, freeGraphPlaces, graphRowCount, graphRowForFreeSlot, moveGraphSource } from './editor-composition';
import { offlineWidgetPreviewText } from './offline-widget-preview';
import { resizeAutomaticRepeat } from './editor-geometry';

const roles: Record<string, PageRole> = {
  primary: { cardinality: 'one', slots: ['primary-01'] },
  workers: { cardinality: 'many', slots: ['worker-b', 'worker-a'] }
};

const seriesColor = '#' + (0x102030).toString(16);
const savedPage: OfflinePage = {
  local_id: 'pg-synthetic', created_at_ms: 1, updated_at_ms: 2, revision: 3,
  catalog_versions: [{ catalog_id: 'synthetic', version: 2 }],
  widget_evaluation: { profile: '7.4', unrecognized: [] },
  bundle: {
    project: {
      kind: 'page', catalogs: [{ id: 'synthetic', file: 'metrics/synthetic.yaml' }], roles,
      root: { id: 'stable-page', name: 'Saved synthetic page', widgets: [
        { id: 'stable-graph', type: 'graph', title: 'Graph', expansion: 'series_per_host', series: [{ metric: { catalog: 'synthetic', metric: 'rate' }, hosts: { role: 'workers', selection: 'slot', slot_id: 'worker-a' }, color: seriesColor }], layout: { mode: 'fixed', x: 5, y: 7, w: 30, h: 9 } },
        { id: 'stable-item', type: 'item_value', title: 'Repeated', expansion: 'widget_per_host', metric: { catalog: 'synthetic', metric: 'rate' }, hosts: { role: 'workers', selection: 'all' }, layout: { mode: 'auto', w: 12, h: 5 } }
      ] }
    },
    catalogs: { synthetic: { catalog_id: 'synthetic', source: { template_name: 'Pinned catalog', export_format_version: '7.4' }, metrics: [{ id: 'rate', name: 'Rate', value_type: 'numeric_float', units: '', origin: 'template_item' }] } }
  },
  composition: { slots_declared: true, instance_count: 3, source_count: 3, truncated: false, instances: [] }
};

const savedDashboard: OfflineDashboard = {
  local_id: 'db-synthetic', revision: 3,
  bundle: {
    catalogs: savedPage.bundle.catalogs,
    project: {
      kind: 'dashboard', catalogs: savedPage.bundle.project.catalogs, roles,
      root: { id: 'db-synthetic', name: 'Memory', pages: [{
        id: 'stable-page', name: 'Memory metrics', widgets: [
          { id: 'memory-graph', type: 'graph', title: 'Graph', expansion: 'series_per_host',
            series: [{ metric: { catalog: 'synthetic', metric: 'rate' }, hosts: { role: 'workers', selection: 'all' } }],
            layout: { mode: 'auto', w: 36, h: 5 } },
          savedPage.bundle.project.root.widgets[1]
        ]
      }] }
    }
  }
};

it('can save the new fixed Graph row and a third slot without naming an existing unnamed page', async () => {
  const page = structuredClone(savedPage);
  const root = page.bundle.project.root;
  root.name = '';
  const rows = ['worker-b', 'worker-a'].map((slot_id) => ({
    catalog_id: 'synthetic', metric_id: 'rate', color: '102030',
    hosts: { role: 'workers', selection: 'slot' as const, slot_id }
  }));
  const graph = {
    id: 'fixed-graph', type: 'zabbix', name: '', widget_type: 'svggraph', registry_state: 'known',
    layout: { mode: 'fixed', x: 0, y: 0, w: 12, h: 5 },
    fields: rows.map(({ hosts }, index) => ({
      name: `ds.0.itemids.${index}`, field_type: 4, registry_state: 'known',
      value: { kind: 'metric', catalog: 'synthetic', metric: 'rate', hosts }
    }))
  } as const;
  root.widgets = [graph, {
    ...graph, id: 'top', widget_type: 'tophosts', fields: [{
      name: 'hostids.0', field_type: 3, registry_state: 'known', value: { kind: 'host', ...rows[0].hosts }
    }]
  }];
  page.copied_graph_rows = {
    [graph.id]: { state: 'editable', basic_publish_shape: false, source_hosts: [], datasets: [{ dataset: 0, rows }] }
  };
  expect(canAppendDashboardRoleSlot('workers', page, [root])).toBe(true);
  expect(canSavePageName('', root.name)).toBe(true);
  expect(canSavePageName('', undefined)).toBe(false);
  expect(canSavePageName('', 'Named page')).toBe(false);
  expect(canSavePageName(' ', '')).toBe(false);
  expect(canSavePageName('Renamed page', '')).toBe(true);

  const content = pageRequestFromSaved(page);
  const { workers } = content.roles;
  const grownRole = { ...workers, slots: [...workers.slots!, 'worker-c'] };
  expect(appendsThirdSlot(workers, grownRole)).toBe(true);
  content.roles.workers = grownRole;
  const preservedGraph = content.widgets[0];
  if (preservedGraph.kind !== 'preserved') throw new Error('Expected preserved Graph');
  preservedGraph.graph_rows = [{ dataset: 0, rows: [
    ...rows, { ...rows[0], metric_id: 'another-rate', hosts: { ...rows[0].hosts, slot_id: 'worker-c' } }
  ] }];
  const requests: NewOfflinePage[] = [];
  await saveKnownPage({
    updatePage: async (_id, _revision, patch) => { requests.push(patch); return page; },
    page: async () => page
  }, page, content);
  expect(requests).toEqual([expect.objectContaining({
    name: '', roles: expect.objectContaining({ workers: grownRole }),
    widgets: expect.arrayContaining([preservedGraph])
  })]);

  const sibling = { ...savedPage.bundle.project.root, id: 'sibling' };
  expect(canAppendDashboardRoleSlot('workers', page, [root, sibling])).toBe(false);
  for (const field of [
    { ...graph.fields[0], registry_state: 'unknown' },
    { ...graph.fields[0], name: 'ds.0.itemids.0._reference' },
    { ...graph.fields[0], value: { kind: 'dynamic_pattern' } },
    { ...graph.fields[0], value: { ...graph.fields[0].value, hosts: { role: 'workers', selection: 'all' } } }
  ]) {
    const invalid = structuredClone(page);
    invalid.bundle.project.root.widgets[0] = { ...graph, fields: [field] };
    expect(canAppendDashboardRoleSlot('workers', invalid, [root])).toBe(false);
  }
  expect(canAppendDashboardRoleSlot('workers', { ...page, copied_graph_rows: undefined }, [root])).toBe(false);
});

const activeWriter: ActiveConnection = { local_id: 'test', mode: 'read_write', context_generation: 1 };
const writerProfile: ConnectionProfile = {
  local_id: 'test', name: 'Test', endpoint_display: '', api_url_display: '', plain_http: false,
  auth_method: 'api_token', secret_storage: 'none', username: null, trust: 'system', ca_ref: null,
  ca_fingerprints: [], last_check: { at: null, server_version: '8.0.0', result_code: null },
  state: 'connected', mode: 'read_write', context_generation: 1,
  default_password_warning_hidden: false, secret_in_memory: true
};

describe('saved dashboard revisions', () => {
  it.each([2, 3])('offers the next linked growth step after %s published slots', (deployedCount) => {
    const saved = structuredClone(savedDashboard);
    const { project } = saved.bundle;
    const [page] = project.root.pages;
    const [graph, card] = page.widgets;
    const slots = ['worker-b', 'worker-a', 'worker-d', 'worker-c'].slice(0, deployedCount + 1);
    project.roles.workers.slots = slots;
    const widgets = [
      { logical_id: graph.id },
      ...slots.slice(0, -1).map(slot_id => ({ logical_id: card.id, slot_id }))
    ];
    const link: PortableDeploymentLink = {
      deployment_id: 'zds-create', last_operation_id: deployedCount === 2 ? 'zds-create' : 'zds-update',
      connection_id: 'test', source_revision: saved.revision - 1, dashboard_name: project.root.name,
      target_server_version: '8.0.0', dashboard: { dashboardid: '42', pages: [{ logical_id: page.id, widgets }] }
    };
    expect(canCheckPublishedRoleGrowth(saved, link)).toBe(true);
    project.roles.workers.slots = [...slots, 'another'];
    expect(canCheckPublishedRoleGrowth(saved, link)).toBe(false);
    project.roles.workers.slots = slots;
    [widgets[1], widgets[2]] = [widgets[2], widgets[1]];
    expect(canCheckPublishedRoleGrowth(saved, link)).toBe(false);
  });

  it.each(Array.from({ length: 18 }, (_, index) => index + 1))('recognizes the mixed Create shape but keeps separate title Update limits for %s slots', (count) => {
    const saved = structuredClone(savedDashboard);
    const { project } = saved.bundle;
    const slots = Array.from({ length: count }, (_, index) => `worker-${count - index}`);
    project.roles.workers.slots = slots;
    const [page] = project.root.pages;
    const [graph, card] = page.widgets;
    if (graph.type !== 'graph' || card.type !== 'item_value') throw new Error('invalid fixture');
    graph.series = slots.slice(0, 2).map((slot) => ({
      metric: { ...card.metric }, hosts: { role: 'workers', selection: 'slot', slot_id: slot }
    }));
    const link: PortableDeploymentLink = {
      deployment_id: 'zds-create', last_operation_id: 'zds-create', connection_id: 'test',
      source_revision: 2, dashboard_name: project.root.name, target_server_version: '8.0.0',
      dashboard: { dashboardid: '42', pages: [{ logical_id: page.id, widgets: [
        { logical_id: graph.id }, ...slots.map((slot_id) => ({ logical_id: card.id, slot_id }))
      ] }] }
    };
    const titleUpdate = count === 2 || count === 3;
    const privateCreate = count >= 2 && count <= 16;
    expect(canCheckRepeatedGraphTitle(saved, link)).toBe(titleUpdate);
    expect(canCheckRepeatedGraphTitle(saved, { ...link, last_operation_id: 'zds-update' })).toBe(titleUpdate);
    expect(usesPrivateMixedCreate(saved)).toBe(privateCreate);
    expect(unsupportedMixedRepeatedCardCount(saved)).toBe(privateCreate ? null : count);
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const body = render(PortablePublication, { props: {
        i18n, draft: saved, enabled: true, active: activeWriter, profile: writerProfile
      } }).body;
      const unsupported = i18n.t('publication.portable.mixed_repeat_count_unavailable', { count });
      expect(unsupported).toContain('2–16');
      if (privateCreate) {
        expect(body).toContain(i18n.t('publication.access.private_mixed_create'));
        expect(body).not.toContain(unsupported);
      } else {
        expect(body).not.toContain(i18n.t('publication.access.private_mixed_create'));
        expect(body).toContain(unsupported);
      }
    }
    for (const patch of [
      { source_revision: saved.revision },
      { target_server_version: '8.0.1' }, { dashboard_name: 'Published under another name' },
      { dashboard: { dashboardid: '42' } }
    ]) expect(canCheckRepeatedGraphTitle(saved, { ...link, ...patch })).toBe(false);
    const misplacedSlots = structuredClone(link);
    misplacedSlots.dashboard.pages?.[0].widgets?.reverse();
    expect(canCheckRepeatedGraphTitle(saved, misplacedSlots)).toBe(false);
    const wrongPage = structuredClone(link);
    if (wrongPage.dashboard.pages) wrongPage.dashboard.pages[0].logical_id = 'other-page';
    expect(canCheckRepeatedGraphTitle(saved, wrongPage)).toBe(false);
    const otherMetric = { ...saved.bundle.catalogs.synthetic.metrics[0], id: 'memory' };
    saved.bundle.catalogs.synthetic.metrics.push(otherMetric);
    graph.series.forEach((row) => row.metric.metric = otherMetric.id);
    expect(usesPrivateMixedCreate(saved)).toBe(titleUpdate);
    expect(canCheckRepeatedGraphTitle(saved, link)).toBe(false);
    saved.bundle.catalogs.synthetic.metrics[0].selector = { kind: 'key', value: 'sample.rate' };
    otherMetric.selector = { kind: 'key', value: 'sample.memory' };
    expect(usesPrivateMixedCreate(saved)).toBe(privateCreate);
    expect(canCheckRepeatedGraphTitle(saved, link)).toBe(false);
    if (privateCreate) {
      for (const locale of ['en', 'ru'] as const) {
        const i18n = createI18n(locale);
        const body = render(PortablePublication, { props: {
          i18n, draft: saved, enabled: true, active: activeWriter, profile: writerProfile
        } }).body;
        expect(body).toContain(i18n.t('publication.access.private_mixed_create'));
      }
    }
  });

  it('ignores a delayed response superseded by navigation and another dashboard read', async () => {
    let finishOld = (_response: Response) => {};
    const oldResponse = new Promise<Response>((resolve) => { finishOld = resolve; });
    const current = { ...savedDashboard, local_id: 'db-next', revision: 5 };
    const client = createCatalogClient(async (input) => {
      expect(String(input)).toMatch(/^\/api\/library\/offline-dashboards\/db-/);
      return String(input).endsWith('/db-next') ? Response.json(current) : oldResponse;
    });
    const loader = new DashboardRevisionLoad(client.dashboard);
    const beforeNavigation = loader.load(savedDashboard.local_id, () => 4);
    loader.cancel();
    expect(await loader.load(current.local_id, () => 5)).toEqual({ status: 'ready', dashboard: current });
    finishOld(Response.json({ ...savedDashboard, revision: 4 }));
    expect(await beforeNavigation).toEqual({ status: 'superseded' });
  });

  it('rejects a failed read and an outdated response until a retry reaches the saved revision', async () => {
    let finishOld = (_response: Response) => {};
    const oldResponse = new Promise<Response>((resolve) => { finishOld = resolve; });
    const fresh = { ...savedDashboard, revision: 5 };
    const replies = [Response.json({}, { status: 503 }), oldResponse, Response.json(fresh)];
    const client = createCatalogClient(async (input) => {
      expect(String(input)).toBe('/api/library/offline-dashboards/db-synthetic');
      const reply = replies.shift();
      if (!reply) throw new Error('unexpected dashboard read');
      return reply;
    });
    const loader = new DashboardRevisionLoad(client.dashboard);
    let required = 4;
    expect(await loader.load(savedDashboard.local_id, () => required)).toEqual({ status: 'failed' });
    const delayedRead = loader.load(savedDashboard.local_id, () => required);
    required = 5;
    finishOld(Response.json({ ...savedDashboard, revision: 4 }));
    expect(await delayedRead).toEqual({ status: 'failed' });
    expect(savedDashboard.revision).toBe(3);
    expect(await loader.load(savedDashboard.local_id, () => required)).toEqual({ status: 'ready', dashboard: fresh });
  });

  it('blocks publication from the cached revision in both languages and offers reload', () => {
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const overview = (minimumRevision: number) => render(OfflineDashboardBuilder, { props: {
        i18n, initialDashboard: savedDashboard, minimumRevision, active: activeWriter, profile: writerProfile
      } }).body;
      const pending = overview(4);
      expect(pending).toContain(i18n.t('offline_dashboard.reload_required'));
      expect(pending).toContain(i18n.t('offline_builder.reload'));
      expect(pending).not.toContain(i18n.t('publication.target.name'));
      const current = overview(3);
      expect(current).not.toContain(i18n.t('offline_dashboard.reload_required'));
      expect(current).toContain(i18n.t('publication.target.name'));
    }
  });

  it('explains private Create for the recognized mixed shape only', () => {
    const graphOnly = structuredClone(savedDashboard);
    graphOnly.bundle.project.root.pages[0].widgets.pop();
    const threeGraphRows = structuredClone(savedDashboard);
    threeGraphRows.bundle.project.roles.workers.slots?.push('worker-c');
    expect(usesPrivateMixedCreate(savedDashboard)).toBe(true);
    expect(usesPrivateMixedCreate(graphOnly)).toBe(false);
    expect(usesPrivateMixedCreate(threeGraphRows)).toBe(false);
    expect(usesPrivateMixedCreate(savedPage)).toBe(false);
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const form = (draft: OfflineDashboard | OfflinePage) => render(PortablePublication, { props: {
        i18n, draft, enabled: true, active: activeWriter, profile: writerProfile
      } }).body;
      const message = i18n.t('publication.access.private_mixed_create');
      expect(form(savedDashboard)).toContain(message);
      expect(form(graphOnly)).not.toContain(message);
      expect(form(savedPage)).not.toContain(message);
    }
  });
});

describe('offline page source choices', () => {
  it('filters catalog metrics by name or key without changing the catalog', () => {
    const metrics = [
      { id: 'm1', name: 'Память', selector: { kind: 'key' as const, value: 'vm.memory.used' }, value_type: 'numeric_unsigned', units: 'B', origin: 'template_item' },
      { id: 'm2', name: 'CPU', value_type: 'numeric_float', units: '%', origin: 'template_item' }
    ];
    expect(filterCatalogMetrics(metrics, '  ПАМЯТЬ ')).toEqual([metrics[0]]);
    expect(filterCatalogMetrics(metrics, 'memory.used')).toEqual([metrics[0]]);
    expect(filterCatalogMetrics([{ ...metrics[0], name: 'ITEM' }], 'item')).toHaveLength(1);
    expect(filterCatalogMetrics(metrics, 'missing')).toEqual([]);
    expect(filterCatalogMetrics(metrics, ' ')).toEqual(metrics);
    expect(metrics).toHaveLength(2);
  });
  it('keeps publication blocked while an existing widget form is completely cleared', () => {
    expect(hasPendingEditorInput(0, '', [], '', '')).toBe(true);
    expect(hasPendingEditorInput(null, '', [], '', '')).toBe(false);
    expect(hasPendingEditorInput(null, 'New graph', [], '', '')).toBe(true);
    expect(hasPendingEditorInput(null, '', [], 'new-role', '')).toBe(true);
  });
  it('uses the saved catalog name and keeps unknown source identities visible', () => {
    expect(savedMetricName(savedPage, 'synthetic', 'rate')).toBe('Rate');
    const differentCatalog: OfflinePage = { ...savedPage, bundle: { ...savedPage.bundle, catalogs: {
      ...savedPage.bundle.catalogs,
      other: { catalog_id: 'other', source: {}, metrics: [{ id: 'rate', name: 'Other rate', value_type: 'numeric_float', units: '', origin: 'template_item' }] }
    } } };
    expect(savedMetricName(differentCatalog, 'other', 'rate')).toBe('Other rate');
    expect(savedMetricName(differentCatalog, 'synthetic', 'rate')).toBe('Rate');
    expect(savedMetricName(savedPage, 'synthetic', 'missing')).toBe('missing');
    expect(savedMetricName(savedPage, 'missing', 'rate')).toBe('rate');
  });
  it('only exposes an identifier when a catalog has duplicate metric names', () => {
    const metric = savedPage.bundle.catalogs.synthetic.metrics[0];
    expect(duplicateMetricNames([metric]).size).toBe(0);
    expect(duplicateMetricNames([metric, { ...metric, id: 'other' }]).has('Rate')).toBe(true);
    expect(duplicateMetricNames([metric, { ...metric, id: 'other', name: 'Different' }]).size).toBe(0);
  });
  it('explains whether publication awaits a saved draft, a connection, or a reviewed source', () => {
    const i18n = createI18n('en');
    const text = (enabled: boolean, connection: ActiveConnection | null, reviewPending: boolean, profile = writerProfile) =>
      render(PortablePublication, { props: { i18n, draft: savedPage, enabled, active: connection, profile, reviewPending } }).body;
    expect(text(false, activeWriter, false)).toContain(i18n.t('publication.portable.finish_edit'));
    expect(text(true, null, false)).toContain(i18n.t('publication.portable.require_connection'));
    expect(text(true, { ...activeWriter, mode: 'read_only' }, false)).toContain(i18n.t('publication.portable.enable_writes'));
    expect(text(true, activeWriter, false, { ...writerProfile, last_check: { ...writerProfile.last_check!, server_version: '7.4.16' } }))
      .toContain(i18n.t('publication.portable.require_version'));
    const pending = text(true, activeWriter, true);
    expect(pending).toContain('Confirm or cancel the new source selection');
    expect(pending).not.toContain(i18n.t('publication.portable.require_connection'));
  });
  it('accepts an embedded catalog without masking a genuinely missing catalog', () => {
    const page = pageRequestFromSaved(savedPage);
    page.catalogs = [];
    const metrics = { synthetic: savedPage.bundle.catalogs.synthetic.metrics };
    expect(compositionFindings(page, metrics).some((finding) => finding.code === 'catalog_missing')).toBe(true);
    expect(compositionFindings(page, metrics, undefined, ['synthetic']).some((finding) => finding.code === 'catalog_missing')).toBe(false);
    expect(compositionFindings(page, {}, undefined, ['synthetic']).some((finding) => finding.code === 'unknown_metric')).toBe(true);
  });
  it('distinguishes unchanged and unfinished widget forms before replacing them', () => {
    const graph = pageRequestFromSaved(savedPage).widgets[0];
    if (graph.kind !== 'graph') throw new Error('expected graph');
    expect(widgetFormChanged(null, '', [])).toBe(false);
    expect(widgetFormChanged(null, 'New graph', [])).toBe(true);
    expect(widgetFormChanged(graph, graph.title, structuredClone(graph.metrics))).toBe(false);
    expect(widgetFormChanged(graph, 'Changed title', graph.metrics)).toBe(true);
    expect(widgetFormChanged(graph, graph.title, [])).toBe(true);
    const changed = structuredClone(graph.metrics);
    changed[0].hosts = { role: 'workers', selection: 'slot', slot_id: 'worker-b' };
    expect(widgetFormChanged(graph, graph.title, changed)).toBe(true);
  });
  it('moves complete metric sources without losing slot or color and keeps invalid moves unchanged', () => {
    const sources: PageSeriesChoice[] = [
      { catalog_id: 'memory', metric_id: 'used', hosts: { role: 'workers', selection: 'all' }, color: seriesColor },
      { catalog_id: 'cpu', metric_id: 'load', hosts: { role: 'workers', selection: 'slot', slot_id: 'worker-a' }, color: '#' + (0x445566).toString(16) },
      { catalog_id: 'memory', metric_id: 'free', hosts: { role: 'workers', selection: 'slot', slot_id: 'worker-b' } }
    ];
    const moved = moveGraphSource(sources, 1, -1);
    expect(moved).toEqual([sources[1], sources[0], sources[2]]);
    expect(graphRowCount(moved ?? [], roles)).toBe(4);
    expect(sources.map((source) => source.metric_id)).toEqual(['used', 'load', 'free']);
    expect(moveGraphSource(sources, 0, -1)).toBeNull();
    expect(moveGraphSource(sources, 2, 1)).toBeNull();
  });
  it('explains why host mask review needs a connection while the draft remains offline', () => {
    const draft = structuredClone(savedPage);
    draft.bundle.project.root.widgets = [{
      id: 'pattern-widget', type: 'zabbix', name: 'Graph',
      fields: [{ name: 'ds.0.hosts.0', value: { kind: 'dynamic_pattern', value: 'db-*', role: 'workers' } }]
    }] as unknown as OfflinePage['bundle']['project']['root']['widgets'];
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const { body } = render(PortablePatternReview, { props: { i18n, draft, enabled: true, connection: null } });
      expect(body).toContain(i18n.t('portable_lld.connect_first'));
      expect(body).toMatch(/<button[^>]*disabled[^>]*>/);
      const slotsOptional = structuredClone(draft);
      slotsOptional.bundle.project.roles.workers = { cardinality: 'many' };
      const flexible = render(PortablePatternReview, { props: { i18n, draft: slotsOptional, enabled: true, connection: null } }).body;
      expect(flexible).toContain(i18n.t('portable_review.target_count'));
      expect(flexible).toContain(i18n.t('portable_review.target_slot', { number: 1 }));
    }
  });
  it('does not retry a dashboard source conflict as if it were a transient failure', () => {
    expect(isPageSaveRetryable(new ApiFailure(409, { code: 'offline_dashboard_sources_conflict', params: {} }))).toBe(false);
    expect(isPageSaveRetryable(new ApiFailure(409, { code: 'offline_page_widget_removal_dependency', params: {} }))).toBe(false);
    expect(isPageSaveRetryable(new Error('offline_page_invalid'))).toBe(false);
    expect(isPageSaveRetryable(new Error('network unavailable'))).toBe(true);
  });
  it('shows loading instead of claiming there are no pages before the lists arrive', () => {
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const { body } = render(OfflineDashboardBuilder, { props: { i18n } });
      expect(body).toContain(i18n.t('offline_dashboard.pages_loading'));
      expect(body).not.toContain(i18n.t('offline_dashboard.no_pages'));
      expect(body).not.toContain(i18n.t('offline_dashboard.failed'));
    }
  });
  it('takes a library page through the protected local API', async () => {
    const calls: Array<{ path: string; method: string; csrf?: string }> = [];
    const fetcher: typeof fetch = async (input, init) => {
      const path = String(input);
      calls.push({ path, method: init?.method ?? 'GET', csrf: new Headers(init?.headers).get(CSRF_HEADER) ?? undefined });
      if (path === '/api/session') return Response.json({ csrf_token: 'test-csrf' });
      return Response.json(savedPage);
    };
    const taken = await createCatalogClient(fetcher).takeLibraryPage('lp-synthetic');
    expect(taken.local_id).toBe('pg-synthetic');
    expect(calls.some((call) => call.path === '/api/library/pages/lp-synthetic/take' && call.method === 'POST' && call.csrf === 'test-csrf')).toBe(true);
  });
  it('keeps many slots as rows of one graph and updates counts and diagnostics when slots change', () => {
    const graph = { kind: 'graph' as const, widget_id: 'cpu-memory', title: 'CPU and memory', metrics: [
      { catalog_id: 'synthetic', metric_id: 'cpu', hosts: { role: 'workers', selection: 'all' as const } },
      { catalog_id: 'synthetic', metric_id: 'memory', hosts: { role: 'workers', selection: 'all' as const } }
    ] };
    const page = { name: 'Metrics', catalogs: [{ catalog_id: 'synthetic', version: 1 }], roles: structuredClone(roles), widgets: [graph] };
    const metrics = { synthetic: [
      { id: 'cpu', name: 'CPU iowait', value_type: 'numeric_float', units: '%', origin: 'item' },
      { id: 'memory', name: 'Memory', value_type: 'numeric_unsigned', units: 'B', origin: 'item' }
    ] };
    expect(graphRowCount(graph.metrics, page.roles)).toBe(4);
    expect(page.widgets).toHaveLength(1);
    expect(compositionFindings(page, metrics).map((finding) => finding.code)).toContain('graph_mixed_units');
    page.roles.workers.slots?.push('worker-c');
    expect(graphRowCount(graph.metrics, page.roles)).toBe(6);
  });
  it('allows singleton and explicit slots but never silently picks the first of many', () => {
    expect(singleSource({ role: 'primary', selection: 'one' }, roles)).toBe(true);
    expect(singleSource({ role: 'primary', selection: 'all' }, roles)).toBe(true);
    expect(validSource({ role: 'workers', selection: 'all' }, roles)).toBe(true);
    expect(singleSource({ role: 'workers', selection: 'all' }, roles)).toBe(false);
    expect(validSource({ role: 'workers', selection: 'one' }, roles)).toBe(false);
    expect(singleSource({ role: 'workers', selection: 'slot', slot_id: 'worker-a' }, roles)).toBe(true);
    expect(singleSource({ role: 'workers', selection: 'slot', slot_id: '' }, roles)).toBe(false);
    expect(singleSource({ role: 'workers', selection: 'slot', slot_id: 'primary-01' }, roles)).toBe(false);
    expect(validSource({ role: 'workers', selection: 'all', slot_id: 'worker-a' }, roles)).toBe(false);
    expect(validSource({ role: 'missing', selection: 'all' }, roles)).toBe(false);
  });

  it('requires globally unique ordered slots and validates cardinality', () => {
    expect(validNewRole('storage', { cardinality: 'many', slots: ['storage-b', 'storage-a'] }, roles)).toBe(true);
    expect(validNewRole('primary', { cardinality: 'one', slots: ['new-slot'] }, roles)).toBe(false);
    for (const slots of [[], ['same-slot', 'same-slot'], ['worker-a'], ['bad slot']]) {
      expect(validNewRole('storage', { cardinality: 'many', slots }, roles)).toBe(false);
    }
    expect(validNewRole('storage', { cardinality: 'one', slots: ['first-slot', 'second-slot'] }, roles)).toBe(false);
    expect(validNewRole('Bad ID', { cardinality: 'one', slots: ['new-slot'] }, roles)).toBe(false);
  });

  it('suggests a unique slot without changing existing roles, including after 256 slots', () => {
    const used: Record<string, PageRole> = { first: { cardinality: 'many', slots: ['node-1', 'node-3'] }, second: { cardinality: 'one', slots: ['node-2'] } };
    const role: PageRole = { cardinality: 'many', slots: ['node-4'] };
    expect(nextSlotId(role, used)).toBe('node-5');
    expect(used.first.slots).toEqual(['node-1', 'node-3']);
    expect(role.slots).toEqual(['node-4']);
    expect(nextSlotId({ cardinality: 'one', slots: ['one'] }, used)).toBeNull();
    expect(nextSlotId({ cardinality: 'many', slots: Array.from({length: 256}, (_, index) => `slot-${index}`) }, used)).toBe('node-4');
    const original: PageRole = { cardinality: 'many', slots: ['node-1', 'node-3'] };
    const suggested = nextSlotId(original, used);
    expect(suggested).not.toBeNull();
    expect(appendsThirdSlot(original, { cardinality: 'many', slots: [...(original.slots ?? []), suggested ?? ''] })).toBe(true);
  });

  it('renders accessible role controls in both complete catalogs', () => {
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const { body } = render(OfflinePageBuilder, { props: { i18n } });
      expect(body).toContain('for="offline-role-id"');
      expect(body).toContain('id="offline-role-slots"');
      expect(body).toContain(i18n.t('offline_builder.add_slot'));
      expect(body).toContain(i18n.t('offline_builder.add_slot_help'));
      expect(body).toContain('value="one"');
      expect(body).toContain('value="many"');
      expect(body).toContain('for="offline-evaluation-profile"');
      expect(body).toContain('value="8.0" selected');
      expect(body).toContain('value="7.4"');
      expect(body).toContain(i18n.t('offline_builder.roles'));
      expect(body).not.toContain('offline_builder.');
    }
  });

  it('only appends a third named slot without changing the previous order', () => {
    const saved = roles.workers;
    expect(appendsThirdSlot(saved, { cardinality: 'many', slots: ['worker-b', 'worker-a', 'worker-c'] })).toBe(true);
    expect(appendsThirdSlot(saved, { cardinality: 'many', slots: ['worker-a', 'worker-b', 'worker-c'] })).toBe(false);
    expect(appendsThirdSlot(saved, { cardinality: 'many', slots: ['worker-b', 'worker-a'] })).toBe(false);
    expect(appendsThirdSlot(saved, { cardinality: 'many', slots: ['worker-b', 'worker-a', 'worker-c', 'worker-d'] })).toBe(false);
    expect(appendsThirdSlot(roles.primary, { cardinality: 'many', slots: ['primary-01', 'worker-a', 'worker-b'] })).toBe(false);
  });

  it('uses the same catalog and metric for explicit rows on separate hosts', () => {
    const initial: PageSeriesChoice = { catalog_id: 'postgresql', metric_id: 'connections',
      hosts: { role: 'workers', selection: 'slot', slot_id: 'worker-b' } };
    const second = graphRowForFreeSlot([initial], 0, roles, 'worker-a');
    expect(second).toEqual({ ...initial, hosts: { role: 'workers', selection: 'slot', slot_id: 'worker-a' } });
    if (!second) throw new Error('expected a free named slot');
    expect(graphRowForFreeSlot([initial, second], 0, roles, 'worker-a')).toBeUndefined();
    expect(graphRowForFreeSlot([{ ...initial, hosts: { role: 'workers', selection: 'all' } }], 0, roles, 'worker-a')).toBeUndefined();
    expect(graphRowCount([initial, second], roles)).toBe(2);
  });

  it('lets the editor choose a specific unused place and rechecks the choice when adding the row', () => {
    const groups = { workers: { cardinality: 'many' as const, slots: ['worker-b', 'worker-a', 'worker-c'] } };
    const row: PageSeriesChoice = { catalog_id: 'postgresql', metric_id: 'connections',
      hosts: { role: 'workers', selection: 'slot', slot_id: 'worker-b' } };
    const otherMetric = { ...row, metric_id: 'queries', hosts: { ...row.hosts, slot_id: 'worker-c' } };
    expect(freeGraphPlaces([row, otherMetric], 0, groups)).toEqual(['worker-a', 'worker-c']);
    const newRow = graphRowForFreeSlot([row, otherMetric], 0, groups, 'worker-c');
    expect(newRow).toEqual({ catalog_id: 'postgresql', metric_id: 'connections',
      hosts: { role: 'workers', selection: 'slot', slot_id: 'worker-c' } });
    if (!newRow) throw new Error('expected the chosen place');
    expect(graphRowForFreeSlot([row, newRow], 0, groups, 'worker-c')).toBeUndefined();
    expect(graphRowForFreeSlot([row], 0, groups, 'worker-removed')).toBeUndefined();
    const many = [row, ...Array.from({ length: 31 }, (_, index) => ({ ...row, metric_id: `metric-${index}` }))];
    expect(graphRowForFreeSlot(many, 0, groups, 'worker-a')).toEqual({ ...row, hosts: { ...row.hosts, slot_id: 'worker-a' } });
    expect(row.hosts.slot_id).toBe('worker-b');
  });

  it('sends explicit role order and per-series sources through the protected local API', async () => {
    const page: NewOfflinePage = {
      name: 'Synthetic page', catalogs: [{ catalog_id: 'synthetic', version: 2 }], roles,
      evaluation_profile: '8.0',
      widgets: [
        { kind: 'graph', title: 'Graph', metrics: [{ catalog_id: 'synthetic', metric_id: 'rate', hosts: { role: 'workers', selection: 'all' } }] },
        { kind: 'item_value', title: 'Repeated values', metric: { catalog_id: 'synthetic', metric_id: 'rate' }, hosts: { role: 'workers', selection: 'all' }, expansion: 'widget_per_host' }
      ]
    };
    const calls: string[] = [];
    const fetcher: typeof fetch = async (input, init) => {
      const path = String(input);
      calls.push(path);
      if (path === '/api/session') return Response.json({ csrf_token: 'test-csrf' });
      expect(path).toBe('/api/library/offline-pages');
      expect(init?.method).toBe('POST');
      expect(new Headers(init?.headers).get(CSRF_HEADER)).toBe('test-csrf');
      expect(new Headers(init?.headers).get('Content-Type')).toBe('application/json');
      expect(JSON.parse(String(init?.body))).toEqual(page);
      return Response.json({ local_id: 'pg-synthetic' }, { status: 201 });
    };
    expect((await createCatalogClient(fetcher).createPage(page)).local_id).toBe('pg-synthetic');
    expect(calls).toEqual(['/api/session', '/api/library/offline-pages']);
  });

  it('reconstructs editable fields from the saved bundle without losing widget identities or series colors', () => {
    const editable = pageRequestFromSaved(savedPage);
    expect(editable.name).toBe('Saved synthetic page');
    expect(editable.catalogs).toEqual([{ catalog_id: 'synthetic', version: 2 }]);
    expect(editable.widgets.map((widget) => widget.widget_id)).toEqual(['stable-graph', 'stable-item']);
    expect(editable.widgets[0]).toMatchObject({ kind: 'graph', metrics: [{ hosts: { role: 'workers', selection: 'slot', slot_id: 'worker-a' }, color: seriesColor }] });
    editable.roles.workers.slots?.reverse();
    expect(savedPage.bundle.project.roles.workers.slots).toEqual(['worker-b', 'worker-a']);
    expect(savedCatalogChoices(savedPage)[0]).toMatchObject({ name: 'Pinned catalog', version: 2, metrics: 1 });
  });

  it('saves automatic repeat dimensions through the dashboard page endpoint and restores them on reopen', async () => {
    const editable = pageRequestFromSaved(savedPage);
    const original = editable.widgets[1];
    const layout = resizeAutomaticRepeat(original, 12, 4);
    if (!layout) throw new Error('automatic size');
    editable.widgets[1] = { ...original, layout };
    const reopened = structuredClone(savedPage);
    reopened.revision += 1;
    reopened.bundle.project.root.widgets[1].layout = layout;
    const methods: string[] = [];
    const fetcher: typeof fetch = async (input, init) => {
      if (String(input) === '/api/session') return Response.json({ csrf_token: 'test-csrf' });
      expect(String(input)).toBe(`/api/library/offline-dashboards/dashboard-test/pages/${savedPage.local_id}`);
      const method = init?.method ?? 'GET';
      methods.push(method);
      if (method === 'GET') return Response.json(reopened);
      expect(method).toBe('POST');
      const request = JSON.parse(String(init?.body));
      expect(request.expected_revision).toBe(savedPage.revision);
      expect(request.page.widgets).toEqual([pageRequestFromSaved(savedPage).widgets[0], {
        ...original, layout: { mode: 'auto', w: 12, h: 4 }
      }]);
      return Response.json(reopened);
    };
    const client = createCatalogClient(fetcher, 'dashboard-test');
    expect((await saveKnownPage(client, savedPage, editable)).revision).toBe(reopened.revision);
    expect(pageRequestFromSaved(await client.page(savedPage.local_id))).toEqual(editable);
    expect(methods).toEqual(['POST', 'GET']);
    expect(savedPage.bundle.project.root.widgets[1].layout).toEqual({ mode: 'auto', w: 12, h: 5 });
  });

  it('keeps one fixed graph and its geometry when reopened roles grow from two to three hosts', () => {
    const page = structuredClone(savedPage);
    page.bundle.project.root.widgets = [{
      id: 'cpu-iowait', type: 'graph', title: 'CPU iowait', expansion: 'series_per_host',
      series: [{ metric: { catalog: 'synthetic', metric: 'rate' }, hosts: { role: 'workers', selection: 'all' } }],
      layout: { mode: 'fixed', x: 5, y: 7, w: 30, h: 9 }
    }];
    const editable = pageRequestFromSaved(page);
    expect(editable.widgets).toHaveLength(1);
    expect(graphRowCount(editable.widgets[0].kind === 'graph' ? editable.widgets[0].metrics : [], editable.roles)).toBe(2);
    editable.roles.workers.slots?.push('worker-c');
    expect(editable.widgets[0]).toMatchObject({ widget_id: 'cpu-iowait', layout: { mode: 'fixed', x: 5, y: 7, w: 30, h: 9 }, metrics: [{ hosts: { role: 'workers', selection: 'all' } }] });
    expect(graphRowCount(editable.widgets[0].kind === 'graph' ? editable.widgets[0].metrics : [], editable.roles)).toBe(3);
    expect(page.bundle.project.roles.workers.slots).toEqual(['worker-b', 'worker-a']);
  });

  it('keeps local page summaries and load results distinct from Workcopy details', async () => {
    const summary = { storage_kind: 'offline_page', local_id: savedPage.local_id, kind: 'page', origin: 'local', name: savedPage.bundle.project.root.name, local_state: 'saved', updated_at: '2026-11-07T04:00:00Z', counts: { pages: 1, widgets: 2 } };
    const fetcher: typeof fetch = async (input) => String(input) === '/api/drafts'
      ? Response.json({ drafts: [summary], damaged: [] })
      : Response.json({ storage_kind: 'offline_page', page: savedPage });
    const client = createHttpWorkcopyClients(fetcher).drafts;
    const list = await client.list();
    expect(list.status).toBe('ready');
    if (list.status !== 'ready') throw new Error('ready list');
    expect(list.drafts[0]).toMatchObject({ storage_kind: 'offline_page', origin: 'local', provenance: { kind: 'created_here' } });
    expect(list.drafts[0].source).toBeUndefined();
    expect(await client.load(savedPage.local_id)).toEqual({ status: 'offline_page', page: savedPage });
    const { body } = render(DraftsScreen, { props: { i18n: createI18n('en'), drafts: list } });
    expect(body).toContain(`/draft/${savedPage.local_id}/overview`);
    expect(body).toContain('Saved synthetic page');
    expect(body).not.toContain('Saved local pages');
  });

  it('updates the same page with its loaded revision and surfaces conflicts without retrying', async () => {
    const calls: string[] = [];
    const fetcher: typeof fetch = async (input, init) => {
      const path = String(input); calls.push(path);
      if (path === '/api/session') return Response.json({ csrf_token: 'test-csrf' });
      expect(path).toBe('/api/library/offline-pages/pg-synthetic');
      expect(new Headers(init?.headers).get(CSRF_HEADER)).toBe('test-csrf');
      expect(JSON.parse(String(init?.body))).toEqual({ expected_revision: 3, page: pageRequestFromSaved(savedPage) });
      return Response.json({ code: 'offline_page_conflict', params: {} }, { status: 409 });
    };
    await expect(createCatalogClient(fetcher).updatePage(savedPage.local_id, savedPage.revision, pageRequestFromSaved(savedPage))).rejects.toMatchObject({ response: { code: 'offline_page_conflict' } });
    expect(calls).toEqual(['/api/session', '/api/library/offline-pages/pg-synthetic']);
  });

  it('retains opaque fields on the server instead of round-tripping them through editable fields', () => {
    const page = structuredClone(savedPage);
    page.bundle.project.root.widgets.push({ id: 'opaque', type: 'zabbix', name: 'Opaque widget', widget_type: 'vendor.status', registry_state: 'unknown', fields: [{ vendor: 'preserve' }], layout: { mode: 'fixed', x: 40, y: 20, w: 12, h: 5 } });
    const request = pageRequestFromSaved(page);
    expect(request.widgets.at(-1)).toEqual({ kind: 'preserved', widget_id: 'opaque', layout: { mode: 'fixed', x: 40, y: 20, w: 12, h: 5 } });
    expect(JSON.stringify(request)).not.toContain('vendor.status');
    expect(page.bundle.project.root.widgets.at(-1)).toHaveProperty('fields');
  });

  it('addresses a known Graph mask by field while retaining its role in the saved bundle', async () => {
    const page = structuredClone(savedPage);
    const mask = { name: 'ds.0.items.0', field_type: 1, registry_state: 'known', value: { kind: 'dynamic_pattern', role: 'workers', value: 'Probe old*' } };
    const layout = { mode: 'fixed', x: 40, y: 20, w: 12, h: 5 } as const;
    page.bundle.project.root.widgets.push({
      id: 'masked-graph', type: 'zabbix', name: 'Masked Graph', widget_type: 'svggraph', registry_state: 'known',
      fields: [mask, { ...mask, name: 'ds.0.items.1', registry_state: 'unknown' }, { ...mask, name: 'ds.0.color' }], layout
    });
    const content = pageRequestFromSaved(page);
    const graph = content.widgets.at(-1);
    expect(graph).toEqual({ kind: 'preserved', widget_id: 'masked-graph', layout, patterns: { 'ds.0.items.0': 'Probe old*' } });
    if (graph?.kind !== 'preserved' || !graph.patterns) throw new Error('expected editable Graph mask');
    const i18n = createI18n('ru');
    const original = page.bundle.project.root.widgets.at(-1)!;
    expect(offlineWidgetPreviewText(graph, content.roles, {}, i18n, undefined, { 'masked-graph': original })).toContain('Probe old*');
    graph.patterns['ds.0.items.0'] = 'Probe new*';
    expect(offlineWidgetPreviewText(graph, content.roles, {}, i18n, undefined, { 'masked-graph': original })).toContain('Probe new*');
    const latest = structuredClone(page);
    latest.revision++;
    const savedGraph = latest.bundle.project.root.widgets.at(-1);
    if (savedGraph?.type !== 'zabbix') throw new Error('expected saved Graph');
    (savedGraph.fields[0] as typeof mask).value.value = 'Probe new*';
    const writes: NewOfflinePage[] = [];
    const client = {
      updatePage: async (_id: string, revision: number, request: NewOfflinePage) => {
        expect(revision).toBe(page.revision);
        writes.push(request);
        throw new TypeError('response lost after commit');
      },
      page: async () => latest
    };
    expect(await saveKnownPage(client, page, content)).toEqual(latest);
    expect(writes).toHaveLength(1);
    expect(mask.value).toEqual({ kind: 'dynamic_pattern', role: 'workers', value: 'Probe old*' });
    const reopened = pageRequestFromSaved(latest).widgets.at(-1)!;
    expect(offlineWidgetPreviewText(reopened, content.roles, {}, i18n, undefined, { 'masked-graph': savedGraph })).toContain('Probe new*');
    expect(i18n.t('offline_editor.pattern_expression', { field: 'ds.0.items.0' })).toContain('ds.0.items.0');
  });

  it('shows persisted registry findings and rejects a JSON metric in either logical widget', () => {
    const page = structuredClone(savedPage);
    page.widget_evaluation = {
      profile: '8.0',
      unrecognized: [{ widget_id: 'opaque', widget_type: 'svggraph', unknown_type: false, unknown_field_count: 1 }]
    };
    page.bundle.project.root.widgets.push({
      id: 'opaque', type: 'zabbix', name: 'Preserved graph', widget_type: 'svggraph',
      registry_state: 'known', fields: [{ name: 'vendor.hint' }], layout: { mode: 'auto', w: 12, h: 5 }
    });
    page.bundle.catalogs.synthetic.metrics[0].value_type = 'json';
    const findings = compositionFindings(pageRequestFromSaved(page), { synthetic: page.bundle.catalogs.synthetic.metrics }, page.widget_evaluation);
    expect(findings).toContainEqual(expect.objectContaining({
      code: 'unrecognized_widget_fields', widget_ids: ['opaque'], blocks: [],
      message: { id: 'offline_editor.check.unrecognized_fields', params: { count: 1 } }
    }));
    expect(findings.filter(({ code }) => code === 'metric_type').map(({ widget_ids }) => widget_ids)).toEqual([['stable-graph'], ['stable-item']]);
    const i18n = createI18n('ru');
    const { body } = render(OfflinePageBuilder, { props: { i18n, initialPage: page } });
    expect(body).toContain(i18n.t('offline_builder.profile_current', { version: '8.0' }));
  });

  it('reconciles a lost save response by one read, with no second write', async () => {
    const content = pageRequestFromSaved(savedPage); content.name = 'Recovered save';
    const latest = structuredClone(savedPage); latest.revision++; latest.bundle.project.root.name = content.name;
    const calls: string[] = [];
    const fetcher: typeof fetch = async (input, init) => {
      const path = String(input); calls.push(`${init?.method ?? 'GET'} ${path}`);
      if (path === '/api/session') return Response.json({ csrf_token: 'test-csrf' });
      if (init?.method === 'POST') throw new TypeError('response lost after commit');
      return Response.json(latest);
    };
    expect(await saveKnownPage(createCatalogClient(fetcher), savedPage, content)).toEqual(latest);
    expect(calls.filter((call) => call.startsWith('POST'))).toHaveLength(1);
    expect(calls.at(-1)).toBe('GET /api/library/offline-pages/pg-synthetic');
  });

  it('saves rows from both copied graphs together with changed sources and reconciles a lost response', async () => {
    const page = structuredClone(savedPage);
    for (const [id, x] of [['provider-a', 0], ['provider-b', 6]] as const) {
      page.bundle.project.root.widgets.push({
        id, type: 'zabbix', name: id, widget_type: 'svggraph',
        registry_state: 'known', fields: [], layout: { mode: 'fixed', x, y: 0, w: 6, h: 4 }
      });
    }
    page.bundle.project.root.widgets.push({
      id: 'consumer', type: 'zabbix', name: 'Linked graph', widget_type: 'svggraph',
      registry_state: 'known', fields: [], layout: { mode: 'fixed', x: 12, y: 0, w: 6, h: 4 }
    });
    const graphRows = (slot: string) => ({
      state: 'editable' as const, basic_publish_shape: true, source_hosts: [],
      datasets: [{ dataset: 0, rows: ['rate', 'count'].map((metric_id) => ({
        catalog_id: 'synthetic', metric_id, hosts: { role: 'workers', selection: 'slot' as const, slot_id: slot },
        color: seriesColor
      })) }]
    });
    page.copied_graph_rows = {
      'provider-a': graphRows('worker-a'), 'provider-b': graphRows('worker-b'),
      consumer: {
        state: 'linked_item', source_widget_id: 'provider-a', period_source_widget_id: 'provider-b',
        sources: [{ widget_id: 'provider-a', title: 'Graph' }, { widget_id: 'provider-b', title: 'Graph' }]
      }
    };
    const content = pageRequestFromSaved(page);
    const [providerA, providerB, widget] = content.widgets.slice(-3);
    if (widget?.kind !== 'preserved') throw new Error('expected linked graph');
    if (providerA?.kind !== 'preserved' || !providerA.graph_rows ||
        providerB?.kind !== 'preserved' || !providerB.graph_rows) throw new Error('expected ordinary graphs');
    expect(widget.graph_item_source_widget_id).toBe('provider-a');
    expect(widget.graph_period_source_widget_id).toBe('provider-b');
    await saveKnownPage({
      updatePage: async (_id, _revision, patch) => {
        expect(patch.widgets.at(-1)).not.toHaveProperty('graph_item_source_widget_id');
        expect(patch.widgets.at(-1)).not.toHaveProperty('graph_period_source_widget_id');
        return page;
      },
      page: async () => page
    }, page, content);

    widget.graph_item_source_widget_id = 'provider-b';
    widget.graph_period_source_widget_id = 'provider-a';
    providerA.graph_rows[0].rows.reverse();
    const newColor = '#' + (0x406080).toString(16);
    providerB.graph_rows[0].rows[0].color = newColor;
    const latest = structuredClone(page);
    latest.revision++;
    const latestGraph = latest.copied_graph_rows?.consumer;
    if (latestGraph?.state !== 'linked_item') throw new Error('expected saved link');
    latestGraph.source_widget_id = 'provider-b';
    latestGraph.period_source_widget_id = 'provider-a';
    const savedA = latest.copied_graph_rows?.['provider-a'];
    const savedB = latest.copied_graph_rows?.['provider-b'];
    if (savedA?.state !== 'editable' || savedB?.state !== 'editable') throw new Error('expected saved rows');
    savedA.datasets[0].rows.reverse();
    savedB.datasets[0].rows[0].color = newColor;
    expect(await saveKnownPage({
      updatePage: async (_id, _revision, patch) => {
        expect(patch.widgets.slice(-3, -1)).toEqual([providerA, providerB]);
        expect(patch.widgets.at(-1)).toMatchObject({
          graph_item_source_widget_id: 'provider-b', graph_period_source_widget_id: 'provider-a'
        });
        expect(patch.widgets.at(-1)).not.toHaveProperty('graph_rows');
        throw new TypeError('response lost after commit');
      },
      page: async () => latest
    }, page, content)).toEqual(latest);
    expect(pageRequestFromSaved(latest).widgets.slice(-3, -1)).toEqual([providerA, providerB]);
    expect(pageRequestFromSaved(latest).widgets.at(-1)).toMatchObject({
      graph_item_source_widget_id: 'provider-b', graph_period_source_widget_id: 'provider-a'
    });
  });

  it('turns a different read-back into a conflict instead of blindly retrying', async () => {
    const content = pageRequestFromSaved(savedPage); content.name = 'Our edit';
    const latest = structuredClone(savedPage); latest.revision++; latest.bundle.project.root.name = 'Other tab';
    let writes = 0;
    const client = { updatePage: async () => { writes++; throw new TypeError('lost'); }, page: async () => latest };
    await expect(saveKnownPage(client, savedPage, content)).rejects.toMatchObject({ response: { code: 'offline_page_conflict' } });
    expect(writes).toBe(1);
  });
  it('keeps edit tokens in memory and sends them only in protected request headers', async () => {
    const token = 'synthetic-editor-token'; const calls: string[] = [];
    const fetcher: typeof fetch = async (input, init) => {
      const path = String(input); calls.push(path);
      if (path === '/api/session') return Response.json({ csrf_token: 'test-csrf' });
      expect(new Headers(init?.headers).get(CSRF_HEADER)).toBe('test-csrf');
      expect(path).not.toContain(token); expect(String(init?.body)).not.toContain(token);
      if (path.endsWith('/edit-session')) { expect(JSON.parse(String(init?.body))).toEqual({ take_over: false }); return Response.json({ state: 'editing', token }); }
      expect(new Headers(init?.headers).get('X-ZDashstitch-Editor')).toBe(token);
      if (path.endsWith('/release')) expect(init?.keepalive).toBe(true);
      return Response.json(savedPage);
    };
    const client = createCatalogClient(fetcher);
    expect(await client.acquirePage(savedPage.local_id)).toBe('editing');
    await client.updatePage(savedPage.local_id, savedPage.revision, pageRequestFromSaved(savedPage));
    await client.renewPage(savedPage.local_id); await client.releasePage(savedPage.local_id);
    expect(calls).toHaveLength(5);
  });
});
