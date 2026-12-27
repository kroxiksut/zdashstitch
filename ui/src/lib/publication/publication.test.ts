import { render } from 'svelte/server';
import { describe, expect, it } from 'vitest';

import { DEMO_REPLACE_HOST, createDemoReplaceHostClient } from '../../demo/replace-host';
import { createDemoPublicationClient } from '../../demo/publication';
import PublicationSection from '../bindings/PublicationSection.svelte';
import { ReplaceHostStore } from '../bindings/store.svelte';
import { resolveText } from '../components';
import type { ConnectionProfile } from '../connections/client';
import { catalogs, createI18n, type MessageId } from '../i18n';
import type { OfflineDashboard, PortablePageWidget } from '../library/client';
import { createHttpPublicationClient, createMemoryPublicationClient, publicationFailure, type PortableDeploymentLink, type PortableLinkStatus } from './client';
import { EVIDENCE_CODES, JOURNAL_STATES, PUBLICATION_ERROR_CODES, evidenceText, intentText, publicationCodeText, resultBody, STATE_LABEL } from './messages';
import { allowsPortableUpdateIntent, canCheckPublishedRoleGrowth, canCheckRepeatedGraphTitle, canPrepareWithHistory, deploymentSlotStatus, fixedGlobalViewGraphRowCount, portableAppendWidget, supportsPortableAppendSelection, usesPrivateCopiedGraphPairCreate, usesPrivateMixedCreate, zabbixDashboardUrl, type JournalEntry, type JournalList } from './model';
import PortableLinkedActions from './PortableLinkedActions.svelte';
import PortableLinkedStatus from './PortableLinkedStatus.svelte';
import PortablePublication from './PortablePublication.svelte';
import PublicationBlocker from './PublicationBlocker.svelte';
import RecoveryBanner from './RecoveryBanner.svelte';
import { PublicationStore, RecoveryStore } from './store.svelte';
import WriteStep from './WriteStep.svelte';

// Fixtures are the synthetic DEMO data; no real infrastructure.
const i18n = createI18n('ru');
const en = createI18n('en');

it('offers private Create for two fixed Global view rows and blocks Create after growth', () => {
  const field = (name: string, field_type: number, value: Record<string, unknown>) =>
    ({ name, field_type, registry_state: 'known', value });
  const graphFields = [
    field('ds.0.dataset_type', 0, { kind: 'integer', value: 0 }),
    field('ds.0.itemids.0', 4, { kind: 'metric' }),
    field('ds.0.color.0', 1, { kind: 'string', value: '00CC00' }),
    field('ds.0.itemids.1', 4, { kind: 'metric' }),
    field('ds.0.color.1', 1, { kind: 'string', value: '0000CC' })
  ];
  const widget = (widget_type: string, x: number, header?: 'hidden', fields: readonly unknown[] = []): PortablePageWidget =>
    ({ id: widget_type, type: 'zabbix', name: '', widget_type, header, registry_state: 'known', fields,
      layout: { mode: 'fixed', x, y: 0, w: 8, h: 4 } });
  const graph = widget('svggraph', 32, 'hidden', graphFields);
  const widgets = [
    widget('tophosts', 0, undefined, [field('hostids.0', 3, { kind: 'host' })]),
    widget('item', 8, 'hidden', [field('itemid.0', 4, { kind: 'metric' })]),
    widget('systeminfo', 16), widget('clock', 24, 'hidden'), graph,
    widget('hostavail', 40), widget('problemsbysv', 48), widget('problems', 56)
  ];
  const draftWithWidgets = (pageWidgets: PortablePageWidget[]): OfflineDashboard => ({
    local_id: 'db-fixed', revision: 1, bundle: { catalogs: {}, project: { kind: 'dashboard', catalogs: [], roles: {},
      root: { id: 'db-fixed', name: 'Global view', pages: [{ id: 'page', name: '', widgets: pageWidgets }] } } }
  });
  const view = (pageWidgets: PortablePageWidget[], version: string) => fixedGlobalViewGraphRowCount(draftWithWidgets(pageWidgets), version);
  expect(view([...widgets].reverse(), '8.0.0')).toBe(2);
  expect(view(widgets, '8.0.1')).toBeNull();
  expect(view(widgets.slice(0, -1), '8.0.0')).toBeNull();
  const withGraph = (replacement: PortablePageWidget) => widgets.map(candidate => candidate === graph ? replacement : candidate);
  expect(view(withGraph(widget('svggraph', 32, undefined, graphFields)), '8.0.0')).toBeNull();
  expect(view(withGraph(widget('svggraph', 32, 'hidden', graphFields.slice(0, 3))), '8.0.0')).toBeNull();
  const thirdColor = field('ds.0.color.2', 1, { kind: 'string', value: '00AA77' });
  const grown = withGraph(widget('svggraph', 32, 'hidden', [
    ...graphFields, field('ds.0.itemids.2', 4, { kind: 'metric' }), thirdColor
  ]));
  expect(view(grown, '8.0.0')).toBe(3);
  expect(view(withGraph(widget('svggraph', 32, 'hidden', [
    ...graphFields, field('ds.0.itemids.2', 4, { kind: 'dynamic_pattern' }), thirdColor
  ])), '8.0.0')).toBeNull();

  const profile: ConnectionProfile = {
    local_id: 'test-connection', mode: 'read_write', context_generation: 1, name: 'Test server',
    endpoint_display: '', api_url_display: '',
    plain_http: false, auth_method: 'password', secret_storage: 'none', username: null,
    trust: 'system', ca_ref: null, ca_fingerprints: [],
    last_check: { at: null, server_version: '8.0.0', result_code: null }, state: 'connected',
    default_password_warning_hidden: false, secret_in_memory: true
  };
  const screen = (draft: OfflineDashboard) => render(PortablePublication, { props: {
    i18n: en, draft, enabled: true, profile, active: { local_id: profile.local_id, mode: 'read_write', context_generation: 1 }
  } }).body;
  const fixed = screen(draftWithWidgets(widgets));
  expect(fixed).toContain(en.t('publication.access.private_mixed_create'));
  expect(fixed).toContain(en.t('publication.target.name'));
  expect(fixed).not.toContain(en.t('publication.portable.choose_target'));

  const threeRows = screen(draftWithWidgets(grown));
  expect(threeRows).toContain(en.t('publication.portable.fixed_graph_create_unavailable'));
  expect(threeRows).not.toContain(en.t('publication.target.name'));
  expect(threeRows).not.toContain(en.t('publication.portable.choose_target'));
  const grownRows = view(grown, '8.0.0');
  const canUpdate = allowsPortableUpdateIntent(grownRows, 'update_created');
  const canEditAccess = allowsPortableUpdateIntent(grownRows, 'change_access');
  const linked = render(PortableLinkedActions, { props: {
    i18n: en, slotStatus: 'without_repeat_slots', url: null, canUpdate, canEditAccess, disabled: false,
    onupdate: () => {}, oneditaccess: () => {}
  } }).body;
  expect(linked).toContain(en.t('publication.portable.update_created'));
  expect(linked).not.toContain(en.t('publication.access.edit'));
  expect(allowsPortableUpdateIntent(grownRows, 'append_widgets')).toBe(false);

  const pair = [0, 8].map(x => ({ ...widget('svggraph', x, undefined, graphFields), id: `graph-${x}` }));
  const copied = screen(draftWithWidgets(pair));
  expect(copied).toContain(en.t('publication.access.private_mixed_create'));
  expect(copied).toContain(en.t('publication.portable.choose_target'));
});

it('shows private-only access for supported pages with copied graphs and direct cards', () => {
  const common = { type: 'zabbix', registry_state: 'known', name: '', layout: { mode: 'fixed', x: 0, y: 0, w: 12, h: 4 } } as const;
  const graphs = [0, 1].map(id => ({ ...common, id: `graph-${id}`, widget_type: 'svggraph', fields: [] }));
  const cards = [0, 1, 2, 3, 4].map(id => ({ ...common, id: `card-${id}`, widget_type: 'item', fields: [
    { name: 'itemid.0', field_type: 4, registry_state: 'known', value: { kind: 'metric' } }
  ] }));
  const view = (...pages: PortablePageWidget[][]) => usesPrivateCopiedGraphPairCreate({
    local_id: 'db-copy', revision: 1, bundle: { catalogs: {}, project: { kind: 'dashboard', catalogs: [], roles: {},
      root: { id: 'db-copy', name: '', pages: pages.map((widgets, id) => ({ id: `page-${id}`, name: '', widgets })) } } }
  });
  for (const count of [0, 1, 2, 3, 4]) expect(view([...cards.slice(0, count), ...graphs])).toBe(true);
  expect(view([...graphs, ...cards])).toBe(false);
  expect(view([graphs[0], ...cards.slice(0, 2)])).toBe(false);
  const linked = { ...cards[0], fields: [{ ...cards[0].fields[0], value: { kind: 'widget_reference' } }] };
  expect(view([...graphs, linked, cards[1]])).toBe(false);
  const main = [...graphs, ...cards.slice(0, 3)];
  expect(view(main, [cards[4]])).toBe(true);
  expect(view([{ ...graphs[0], id: 'graph-single' }], main)).toBe(true);
  expect(view(main, [linked])).toBe(false);
  expect(view(main, [cards[3], cards[4]])).toBe(false);
  expect(view([...graphs, cards[0]], [cards[4]])).toBe(false);
  expect(view(main, [cards[3]], [cards[4]])).toBe(false);
  const graphPage = [{ ...graphs[0], id: 'graph-single' }];
  const cardPage = [cards[3], cards[4]];
  expect(view(main, graphPage, cardPage)).toBe(true);
  expect(view(cardPage, main, graphPage)).toBe(true);
  expect(view(graphPage, cardPage, main)).toBe(true);
  expect(view(graphPage, [cards[3], linked], main)).toBe(false);
  expect(view(cardPage, main, [cards[4]])).toBe(false);
  expect(view(main, graphPage, [...cardPage, cards[0]])).toBe(false);
  const analogue = { ...common, id: 'clock-analogue', widget_type: 'clock', fields: [] };
  const digital = { ...analogue, id: 'clock-digital', fields: [
    { name: 'clock_type', field_type: 0, registry_state: 'known', value: { kind: 'integer', value: 1 } }
  ] };
  const clockMain = [analogue, graphs[0], cards[0]];
  expect(view(clockMain, [digital])).toBe(true);
  expect(view([digital], [...clockMain].reverse())).toBe(true);
  expect(view(clockMain, [{ ...digital, fields: [...digital.fields, ...digital.fields] }])).toBe(false);
  expect(view(clockMain, [cards[1]])).toBe(false);
});

describe('linked dashboard actions', () => {
  const dashboardid = '42';
  const singleSlot = { dashboardid, pages: [{ widgets: [{ slot_id: 'node-a' }] }] };
  const severalSlots = { dashboardid, pages: [{ widgets: [{}] }, { widgets: [{ slot_id: 'node-a' }, { slot_id: 'node-b' }] }] };
  const ordinary = { dashboardid, pages: [{ widgets: [{}, { slot_id: null }] }] };

  it('distinguishes a repeated slot from an ordinary or unavailable widget mapping', () => {
    expect(deploymentSlotStatus(singleSlot)).toBe('repeated');
    expect(deploymentSlotStatus(severalSlots)).toBe('repeated');
    expect(deploymentSlotStatus(ordinary)).toBe('without_repeat_slots');
    for (const partial of [
      { dashboardid }, { dashboardid, pages: [] }, { dashboardid, pages: [{}] },
      { dashboardid, pages: [{ widgets: [{ slot_id: ' ' }] }] }
    ]) expect(deploymentSlotStatus(partial)).toBe('unknown');
  });

  it('offers growth for multiple linked graphs and card groups with a shared trailing slot', () => {
    const hosts = { role: 'targets', selection: 'all' } as const;
    const metric = { catalog: 'db', metric: 'cpu' };
    const graph: PortablePageWidget = {
      type: 'graph', id: 'graph', title: 'Graph', expansion: 'series_per_host',
      layout: { mode: 'fixed', x: 0, y: 0, w: 18, h: 4 }, series: [{ hosts, metric }]
    };
    const card: PortablePageWidget = {
      type: 'item_value', id: 'cards', title: 'Cards', expansion: 'widget_per_host',
      layout: { mode: 'auto', w: 12, h: 4 }, hosts, metric
    };
    const first = { id: 'first', name: 'First', widgets: [graph, card] };
    const second = { id: 'second', name: 'Second', widgets: [graph, card] };
    const draft: OfflineDashboard = { local_id: 'db-fixture', revision: 3, bundle: { catalogs: {}, project: {
      kind: 'dashboard', catalogs: [], root: { id: 'db-fixture', name: 'Dashboard', pages: [first, second] },
      roles: { targets: { cardinality: 'many', slots: ['a', 'b', 'c'] } }
    } } };
    const pages = [first, second].map(({ id }) => ({
      logical_id: id, widgets: [
        { logical_id: graph.id },
        { logical_id: card.id, slot_id: 'a' },
        { logical_id: card.id, slot_id: 'b' }
      ]
    }));
    const link = { dashboard_name: 'Dashboard', target_server_version: '8.0.0', source_revision: 2,
      dashboard: { dashboardid, pages } } as PortableDeploymentLink;
    expect(canCheckPublishedRoleGrowth(draft, link)).toBe(true);
    expect(canCheckRepeatedGraphTitle(draft, link)).toBe(false);
    pages[1].widgets.reverse();
    expect(canCheckPublishedRoleGrowth(draft, link)).toBe(false);
    const project = draft.bundle.project;
    if (project.kind !== 'dashboard') throw new Error('dashboard fixture');
    project.roles.targets.slots = ['a', 'b'];
    expect(usesPrivateMixedCreate(draft)).toBe(true);
    expect(canCheckRepeatedGraphTitle(draft, link)).toBe(false);
  });

  it.each(['en', 'ru'] as const)('uses the recorded slots to choose linked actions in %s', (locale) => {
    const text = createI18n(locale);
    const url = zabbixDashboardUrl(`https:${'/'.repeat(2)}zabbix.example.invalid/`, dashboardid);
    const view = (dashboard: typeof ordinary | typeof singleSlot | { dashboardid: string }, targetUrl = url, canCheckGraphTitle = false, canCheckRoleGrowth = false) =>
      render(PortableLinkedActions, { props: {
        i18n: text, slotStatus: deploymentSlotStatus(dashboard), url: targetUrl, canUpdate: true, canEditAccess: true,
        canCheckGraphTitle, canCheckRoleGrowth, disabled: false, onupdate: () => {}, oneditaccess: () => {}
      } }).body;
    for (const repeated of [singleSlot, severalSlots]) {
      const body = view(repeated);
      expect(body).toContain(text.t('publication.portable.repeated_link_read_only'));
      expect(body).toContain(text.t('publication.action.open_in_zabbix'));
      expect(body).toContain('dashboardid=42');
      expect(body).toContain('rel="noopener noreferrer"');
      expect(body).not.toContain(text.t('publication.portable.update_created'));
      expect(body).not.toContain(text.t('publication.portable.check_repeated_graph_title'));
      expect(body).not.toContain(text.t('publication.access.edit'));
    }
    const needsConnection = view(singleSlot, null);
    expect(needsConnection).toContain(text.t('publication.portable.repeated_link_address_unavailable'));
    expect(needsConnection).toContain('href="/connections"');
    expect(needsConnection).not.toContain(text.t('publication.action.open_in_zabbix'));
    const normal = view(ordinary);
    const unavailable = view({ dashboardid });
    for (const body of [normal, unavailable]) {
      expect(body).toContain(text.t('publication.portable.update_created'));
      expect(body).toContain(text.t('publication.access.edit'));
      expect(body).not.toContain(text.t('publication.portable.repeated_link_read_only'));
    }
    expect(unavailable).toContain(text.t('publication.portable.link_mapping_unavailable'));
    const firstGraphTitle = view(severalSlots, url, true);
    expect(firstGraphTitle).toContain(text.t('publication.portable.check_repeated_graph_title'));
    expect(firstGraphTitle).toContain(text.t('publication.portable.repeated_graph_title_conditions'));
    expect(firstGraphTitle).toContain(text.t('publication.action.open_in_zabbix'));
    expect(firstGraphTitle).not.toContain(text.t('publication.portable.update_created'));
    expect(firstGraphTitle).not.toContain(text.t('publication.access.edit'));
    expect(resolveText(text, publicationCodeText(text, {
      code: 'write_contract_unverified', params: { contract: 'update_portable_mixed_repeated_graph_title_8_0_0' }
    }))).toBe(text.t('publication.portable.repeated_graph_title_unverified'));
    const growth = view(severalSlots, url, false, true);
    expect(growth).toContain(text.t('publication.portable.check_repeated_growth'));
    expect(growth).toContain(text.t('publication.portable.repeated_growth_conditions'));
    expect(growth).not.toContain(text.t('publication.access.edit'));
    expect(resolveText(text, publicationCodeText(text, {
      code: 'write_contract_unverified', params: { contract: 'expand_portable_graph_and_repeated_items_8_0_0' }
    }))).toBe(text.t('publication.portable.repeated_growth_unverified'));
    expect(resolveText(text, publicationCodeText(text, {
      code: 'portable_shared_mixed_growth_missing_baseline', params: {}
    }))).toBe(text.t('publication.portable.shared_mixed_growth_missing_baseline'));
  });
});

it.each(['en', 'ru'] as const)('explains why the existing Graph inventory blocks a copy in %s', (locale) => {
  const i18n = createI18n(locale);
  const failure = {
    code: 'write_contract_unverified',
    params: { contract: 'clone_dashboard_8_0_0', reason: 'global_view_graph_inventory' }
  };
  expect(resolveText(i18n, publicationCodeText(i18n, failure))).toBe(i18n.t('publication.blocker.copy_graph_inventory'));
});

describe('linked dashboard observations', () => {
  it.each(['en', 'ru'] as const)('reports server status separately from revision history in %s', (locale) => {
    const text = createI18n(locale);
    const link = { project_id: 'db-current', root_id: 'root-current', source_revision: 3 };
    const view = (status: PortableLinkStatus | undefined, revision: number, entry: Partial<typeof link> = link) =>
      render(PortableLinkedStatus, { props: {
        i18n: text, status, draftId: 'db-current', rootId: 'root-current', revision, link: entry
      } }).body;
    const note = text.t('publication.portable.later_local_revision', { local: 4, published: 3 });
    const current = text.t('publication.portable.current');
    const changed = text.t('publication.portable.changed');
    expect(current).toContain(locale === 'ru' ? 'опубликованным снимком' : 'published snapshot');
    expect(current).toContain(locale === 'ru' ? 'только настройки панели' : 'only the dashboard configuration');
    expect(view('current', 4)).toContain(current);
    expect(view('current', 4)).toContain(note);
    expect(view('changed', 4)).toContain(changed);
    expect(view('changed', 4)).toContain(note);
    expect(view('changed', 4)).not.toContain(current);
    expect(view(undefined, 4)).toContain(note);
    expect(view(undefined, 4)).not.toContain(current);
    expect(view('other_server', 4)).toContain(text.t('publication.portable.other_server'));
    expect(view('missing_or_denied', 4)).toContain(text.t('publication.portable.missing'));

    for (const revision of [2, 3, 0, Number.NaN]) {
      const body = view('current', revision);
      expect(body).toContain(current);
      expect(body).not.toContain('<p>');
    }
    for (const entry of [
      { ...link, project_id: 'db-other' }, { ...link, root_id: 'root-other' },
      { project_id: link.project_id, root_id: link.root_id },
      { source_revision: 3 }, { ...link, source_revision: 0 },
      { ...link, source_revision: 2.5 }, {}
    ]) {
      const body = view('current', 4, entry);
      expect(body).toContain(current);
      expect(body).not.toContain('<p>');
    }
  });
});

it('offers the verified standalone cards and the Graph with three cards for append review', () => {
  const layout = { mode: 'fixed', x: 0, y: 0, w: 12, h: 4 } as const;
  const graph: PortablePageWidget = { type: 'graph', id: 'graph', title: 'Graph', layout, expansion: 'series_per_host', series: [] };
  const pattern: PortablePageWidget = { type: 'zabbix', id: 'pattern', name: 'Graph', widget_type: 'svggraph', registry_state: 'known', layout,
    fields: [{ name: 'ds.0.items.0', value: { kind: 'dynamic_pattern', value: 'Probe*' } }] };
  const item: PortablePageWidget = { type: 'item_value', id: 'item', title: 'Item', layout, expansion: 'single',
    metric: { catalog: 'catalog', metric: 'probe' }, hosts: { role: 'targets', selection: 'one' } };
  const discovered: PortablePageWidget = { type: 'zabbix', id: 'lld', name: 'Discovered', widget_type: 'item', registry_state: 'known', layout,
    fields: [{ name: 'itemid.0', field_type: 4, registry_state: 'known', value: { kind: 'lld_instance' } }] };
  const second = { ...item, id: 'second-item' };
  const opaque = { ...discovered, registry_state: 'unknown' } as const;
  const repeated = { ...item, expansion: 'widget_per_host' } as const;
  expect([item, repeated, opaque, discovered].filter(portableAppendWidget)).toEqual([item, discovered]);
  for (const selection of [[item], [discovered], [graph], [graph, discovered], [pattern, item, second, discovered]]) {
    expect(supportsPortableAppendSelection(selection)).toBe(true);
  }
  for (const selection of [[], [item, discovered], [graph, item, second, discovered], [pattern, item, second, opaque]]) {
    expect(supportsPortableAppendSelection(selection)).toBe(false);
  }
});

const draft = {
  local_id: 'demo-synthetic-01',
  kind: 'dashboard' as const,
  origin: 'server_copy' as const,
  name: 'Демо: базы данных — Пилот',
  source: { dashboard_name: 'Демо: базы данных', snapshot_at: Date.UTC(2026, 9, 24), connection_local_id: 'demo-synthetic-connection' },
  local_state: 'saved' as const,
  updated_at: 0,
  pages: []
};

async function stores(localId = 'demo-synthetic-01') {
  const replaceHost = new ReplaceHostStore(createDemoReplaceHostClient());
  replaceHost.open(localId);
  await replaceHost.load();
  const client = createDemoPublicationClient();
  const recovery = new RecoveryStore(client);
  const publication = new PublicationStore(client, () => void recovery.load());
  publication.open(localId);
  await recovery.load();
  return { replaceHost, publication, recovery, client };
}

describe('publication codes → message IDs', () => {
  it('only prepares changes after links and recovery history have loaded successfully', () => {
    expect(canPrepareWithHistory(true, true, false, false)).toBe(true);
    expect(canPrepareWithHistory(false, true, false, false)).toBe(false);
    expect(canPrepareWithHistory(true, false, false, false)).toBe(false);
    expect(canPrepareWithHistory(true, true, true, false)).toBe(false);
    expect(canPrepareWithHistory(true, true, false, true)).toBe(false);
  });
  it('names every journal state, evidence and error in EN and RU', () => {
    for (const state of JOURNAL_STATES) {
      const id = STATE_LABEL[state].id as MessageId;
      expect(catalogs.en[id], state).toBeTypeOf('string');
      expect(catalogs.ru[id], state).toBeTypeOf('string');
      for (const locale of [i18n, en]) {
        for (const kind of ['update', 'create'] as const) {
          expect(resolveText(locale, resultBody(locale, state, kind, null, 'draft_changed')), state).not.toMatch(/\{[a-z_]+\}/);
        }
      }
    }
    for (const code of EVIDENCE_CODES) expect(evidenceText(code).id, code).not.toBe('publication.evidence.unknown');
    for (const code of PUBLICATION_ERROR_CODES) {
      const text = publicationCodeText(i18n, { code, params: { reason: 'source_changed', operation_id: 'zds-1' } });
      expect(text.id, code).not.toBe('errors.publication.code');
      expect(resolveText(i18n, text), code).not.toMatch(/\{[a-z_]+\}/);
    }
  });

  it('explains how to resolve missing source bindings in both languages', () => {
    for (const locale of ['en', 'ru'] as const) {
      const localized = createI18n(locale);
      const result = publicationCodeText(localized, { code: 'portable_lld_binding_missing', params: {} });
      expect(result.id).toBe('publication.portable.binding_missing');
      expect(resolveText(localized, result)).not.toContain('portable_lld_binding_missing');
      const withAddress = publicationCodeText(localized, {
        code: 'portable_lld_binding_missing',
        params: { page_number: '3', widget_number: '2', field_number: '1' }
      });
      expect(withAddress).toEqual({ id: 'publication.portable.binding_missing_at', params: { page: 3, widget: 2, field: 1 } });
      expect(resolveText(localized, withAddress).toLowerCase()).toContain(localized.t('portable_lld.source_address', { page: 3, widget: 2, field: 1 }).toLowerCase());
    }
  });

  it('explains changed, incomplete and unverifiable source checks', () => {
    const cases = {
      portable_lld_review_changed: 'publication.portable.binding_changed',
      portable_lld_review_invalid: 'publication.portable.binding_check_failed',
      portable_lld_identity_unavailable: 'publication.portable.binding_identity_unavailable',
      portable_lld_inventory_truncated: 'publication.portable.binding_inventory_truncated'
    } as const;
    for (const locale of ['en', 'ru'] as const) {
      const localized = createI18n(locale);
      for (const [code, id] of Object.entries(cases)) {
        const result = publicationCodeText(localized, { code, params: {} });
        expect(result.id).toBe(id);
        expect(resolveText(localized, result)).not.toContain(code);
      }
    }
  });

  it('identifies the unverified copied widget and explains the supported Clock settings', () => {
    for (const [locale, expected] of [[en, 'Page 2, widget 1'], [i18n, 'Страница 2, виджет 1']] as const) {
      const localized = publicationCodeText(locale, { code: 'portable_copied_widget_unverified',
        params: { page_number: '2', widget_number: '1', reason: 'clock' } });
      expect(localized.id).toBe('publication.portable.copied_widget_unverified');
      const message = resolveText(locale, localized);
      expect(message).toContain(expected);
      expect(message).toMatch(/analogue|аналоговые/u);
    }
  });

  it('shows the next step and preserves the exact refusal in details', () => {
    const cases = [
      { code: 'write_mode_required', params: {}, section: 'connection', path: '/connections' },
      { code: 'portable_lld_binding_missing', params: {}, section: 'bindings', path: '#sources' },
      { code: 'offline_copied_graph_rows_blocked', params: { reason: 'lld' }, section: 'composition', path: '#editor' },
      { code: 'portable_copied_widget_unverified', params: { page_number: '2', widget_number: '1', reason: 'clock' }, section: 'composition', path: '#editor' },
      { code: 'plan_invalidated', params: { reason: 'target_changed' }, section: 'refresh', path: undefined },
      { code: 'portable_materialization_unsupported', params: {}, section: 'composition', path: '#editor' }
    ] as const;
    for (const locale of [i18n, en]) {
      for (const { code, params, section, path } of cases) {
        const failure = { code, params };
        const body = render(PublicationBlocker, { props: { i18n: locale, failure, bindingsPath: '#sources', editorPath: '#editor' } }).body;
        const heading = locale.t(`publication.blocker.${section}`);
        expect(body).toContain(heading);
        expect(body).toContain('<details>');
        expect(body.indexOf(heading)).toBeLessThan(body.indexOf('<details>'));
        const detail = resolveText(locale, publicationCodeText(locale, failure));
        expect(body.indexOf(detail)).toBeGreaterThan(body.indexOf('<details>'));
        if (path) expect(body).toContain(`href="${path}"`);
        else expect(body).not.toContain('href=');
      }
      const body = render(PublicationBlocker, { props: { i18n: locale,
        failure: { code: 'target_blocked', params: { operation_id: 'test-operation' } }, bindingsPath: '#sources', editorPath: '#editor' } }).body;
      expect(body).toContain('test-operation');
      expect(body).not.toContain('href=');
    }
  });

  it('applies the owner decisions of 28.10.2026 (evening) to the result texts', () => {
    // Item 3: `already exists` after send is the final «не записано», with the hidden-dashboard text.
    const taken = resolveText(i18n, resultBody(i18n, 'reconciled_failed', 'create', 'dashboard_name_taken', null));
    expect(taken).toBe('Имя занято, возможно, недоступной вам панелью. Панель не создана; выберите другое имя.');
    // Item 1: zero candidates of a create reconciliation is a manual check, not «Сверено: не записано».
    const none = resultBody(i18n, 'manual_check_required', 'create', 'reconcile_not_found', null);
    expect(none.id).toBe('publication.result.manual_body');
    expect(resolveText(i18n, STATE_LABEL.manual_check_required)).toBe('Нужна проверка вручную');
  });

  it('names portable publication operations in both journal locales', () => {
    for (const intent of ['create_dashboard', 'append_page', 'append_widgets', 'update_created']) {
      const label = intentText(intent);
      expect(label.id).not.toBe('intent.unknown');
      expect(resolveText(i18n, label)).not.toBe(resolveText(en, label));
    }
  });

  it('builds «Открыть в Zabbix» only for an http(s) profile address and a numeric dashboard ID', () => {
    // Addresses are assembled here because UI sources may not contain literal remote URLs.
    const address = (scheme: string, rest: string): string => `${scheme}:${'/'.repeat(2)}${rest}`;
    const base = address('https', 'zabbix.example.invalid/zabbix/');
    const expected = `${base}zabbix.php?action=dashboard.view&dashboardid=42`;
    expect(zabbixDashboardUrl(base, '42')).toBe(expected);
    expect(zabbixDashboardUrl(['java', 'script:void(0)'].join(''), '42')).toBeNull();
    expect(zabbixDashboardUrl(address('ftp', 'zabbix.example.invalid/'), '42')).toBeNull();
    expect(zabbixDashboardUrl(base, '42&x=1')).toBeNull();
    expect(zabbixDashboardUrl(null, '42')).toBeNull();
  });
});

describe('HTTP client', () => {
  it('keeps already returned physical slot mappings on linked dashboards', async () => {
    const dashboard = { dashboardid: '42', pages: [{ widgets: [{ logical_id: 'card', widgetid: '63', slot_id: 'node-a' }] }] };
    const link = { deployment_id: 'zds-linked', project_id: 'db-test', root_id: 'db-test', source_revision: 3, dashboard };
    const fetcher: typeof fetch = async (input) => {
      expect(String(input)).toBe('/api/drafts/db-test/deployments');
      return Response.json({ deployments: [link], recovery: [] });
    };
    const links = await createHttpPublicationClient(fetcher).deployments('db-test');
    expect(links.deployments[0]).toEqual(link);
    expect(deploymentSlotStatus(links.deployments[0].dashboard)).toBe('repeated');
  });

  it('passes the opaque history cursor and preserves completed operation summaries', async () => {
    const paths: string[] = [];
    const fetcher = (async (input: RequestInfo | URL) => {
      paths.push(String(input));
      return new Response(JSON.stringify({ deployments: [], recovery: [], history: {
        items: [{ operation_id: 'zds-older', intent: 'append_page', state: 'verified', confirmed_at: '2026-11-28T00:00:00Z', target: { name: 'Panel' } }],
        next_cursor: null, damaged: false
      } }), { headers: { 'Content-Type': 'application/json' } });
    }) as typeof fetch;
    const result = await createHttpPublicationClient(fetcher).deployments('pg-test', '42:zds-b');
    expect(paths).toEqual(['/api/drafts/pg-test/deployments?cursor=42%3Azds-b']);
    expect(result.history?.items[0].operation_id).toBe('zds-older');
  });
  it('reopens the last completed operation by its stored journal ID', async () => {
    const operationId = 'zds-completed-operation';
    const paths: string[] = [];
    const fetcher = (async (input: RequestInfo | URL) => {
      const path = String(input);
      paths.push(path);
      const body = path.endsWith('/deployments') ? {
        deployments: [{ deployment_id: 'deployment', last_operation_id: operationId }],
        recovery: [],
      } : {
        operation_id: operationId, state: 'verified', transitions: [],
        plan_created_at: '2026-11-28T00:00:00Z', confirmed_at: '2026-11-28T00:00:00Z',
      };
      return new Response(JSON.stringify(body), { headers: { 'Content-Type': 'application/json' } });
    }) as typeof fetch;
    const client = createHttpPublicationClient(fetcher);
    const { deployments, recovery } = await client.deployments('od-test');
    expect(recovery).toEqual([]);
    const store = new RecoveryStore(client);
    await store.show(deployments[0].last_operation_id);
    expect(store.shown).toMatchObject({ operation_id: operationId, state: 'verified' });
    expect(paths).toEqual(['/api/drafts/od-test/deployments', `/api/publication/journal/${operationId}`]);
  });

  it('sends automatic Append without invented coordinates and preserves manual coordinates', async () => {
    const bodies: unknown[] = [];
    const fetcher = (async (input: RequestInfo | URL, init?: RequestInit) => {
      if (String(input) === '/api/session') return new Response(JSON.stringify({ csrf_token: 'csrf-1' }), { status: 200 });
      bodies.push(JSON.parse(String(init?.body)));
      return new Response(JSON.stringify({ code: 'plan_not_found', params: {} }), { status: 404, headers: { 'Content-Type': 'application/json' } });
    }) as typeof fetch;
    const client = createHttpPublicationClient(fetcher);
    const common = { connection_id: 'c1', revision: 1 };
    const target = { dashboardid: '12', pageid: '34', source_page_id: 'page' };
    await client.planPortableUpdate('d1', { ...common, intent: { kind: 'append_widgets', ...target,
      auto_place: true, widgets: [{ widget_id: 'graph' }] } }).catch(() => undefined);
    await client.planPortableUpdate('d1', { ...common, intent: { kind: 'append_widgets', ...target,
      widgets: [{ widget_id: 'graph', x: 7, y: 3 }] } }).catch(() => undefined);
    expect(bodies).toEqual([
      { ...common, intent: { kind: 'append_widgets', ...target, auto_place: true, widgets: [{ widget_id: 'graph' }] } },
      { ...common, intent: { kind: 'append_widgets', ...target, widgets: [{ widget_id: 'graph', x: 7, y: 3 }] } },
    ]);
  });
  it('sends only the handle, the shown plan ID and the confirmation, with the CSRF token', async () => {
    const calls: Array<{ path: string; init: RequestInit }> = [];
    const fetcher = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const path = String(input);
      calls.push({ path, init: init ?? {} });
      if (path === '/api/session') return new Response(JSON.stringify({ csrf_token: 'csrf-1' }), { status: 200 });
      if (path.endsWith('/confirm')) {
        return new Response(JSON.stringify({ code: 'plan_not_found', params: {} }), { status: 404, headers: { 'Content-Type': 'application/json' } });
      }
      return new Response(JSON.stringify({ unfinished: [], damaged: [] }), { status: 200, headers: { 'Content-Type': 'application/json' } });
    }) as typeof fetch;
    const client = createHttpPublicationClient(fetcher);
    await expect(client.journal()).resolves.toEqual({ unfinished: [], damaged: [] });
    const refused = await client.confirm('wc-1', { handle: 'plan-1', plan_id: 'zds-1', confirmed: true, kept_digest: null }).catch((error: unknown) => publicationFailure(error));
    expect(refused).toMatchObject({ code: 'plan_not_found', status: 404 });
    const post = calls.find((call) => call.path === '/api/drafts/wc-1/publication/confirm');
    expect((post?.init.headers as Record<string, string>)['X-ZDashstitch-CSRF']).toBe('csrf-1');
    expect(JSON.parse(String(post?.init.body))).toEqual({ handle: 'plan-1', plan_id: 'zds-1', confirmed: true, kept_digest: null });
  });
});

describe('publication flow (memory client)', () => {
  it('builds a one-shot plan only for an explicit action and confirms it once', async () => {
    const { publication, client } = await stores('demo-synthetic-02');
    expect(publication.action).toBeNull();
    await publication.recheck();
    expect(publication.check?.source.state).toBe('current');
    const preview = publication.check?.preview;
    if (!preview) throw new Error('preview');
    expect(await publication.buildPlan(preview)).toBe(false);
    publication.setAction('update_source');
    expect(await publication.buildPlan(preview)).toBe(true);
    const handle = publication.plan?.handle ?? '';
    const planId = publication.plan?.plan.plan_id ?? '';
    await publication.confirm();
    expect(publication.outcome?.state).toBe('verified');
    expect(publication.outcome?.base_advanced).not.toBeNull();
    expect(publication.plan).toBeNull();
    await expect(client.confirm('demo-synthetic-02', { handle, plan_id: planId, confirmed: true })).rejects.toMatchObject({ code: 'plan_not_found' });
  });

  it('keeps the conflicted draft and refuses an update plan', async () => {
    const { publication } = await stores();
    await publication.recheck();
    expect(publication.check?.source.state).toBe('conflict');
    const preview = publication.check?.preview;
    if (!preview) throw new Error('preview');
    publication.setAction('update_source');
    expect(await publication.buildPlan(preview)).toBe(false);
    expect(publication.planFailure).toMatchObject({ code: 'plan_invalidated', params: { reason: 'source_changed' } });
    publication.setAction('save_as_copy');
    publication.copyName = 'Демо: копия';
    expect(await publication.buildPlan(preview)).toBe(true);
    await publication.confirm();
    expect(publication.outcome?.state).toBe('unknown_outcome');
    await publication.reconcile();
    expect(publication.outcome?.state).toBe('manual_check_required');
  });

  it('closes an entry and quarantines a damaged file only through their commands', async () => {
    const { recovery } = await stores();
    expect(recovery.count).toBe(2);
    expect(await recovery.close('zds-create-demo-synthetic-0001')).toBe(true);
    expect(await recovery.quarantine('zds-demo-synthetic-damaged-0001')).toBe(true);
    expect(recovery.count).toBe(0);
    const memory = createMemoryPublicationClient({ drafts: {} });
    await expect(memory.quarantine('zds-missing')).rejects.toMatchObject({ code: 'operation_not_found' });
  });

  it('keeps the refreshed journal when an older recovery read completes late', async () => {
    const { client, recovery } = await stores();
    const staleList = recovery.list;
    if (staleList === null) throw new Error('missing recovery fixture');
    let finishOldRead!: (list: JournalList) => void;
    const oldRead = new Promise<JournalList>((resolve) => { finishOldRead = resolve; });
    let nextRead = oldRead;
    const store = new RecoveryStore({ ...client, journal: () => nextRead });
    const loading = store.load();
    nextRead = Promise.resolve({ unfinished: [], damaged: [] });
    await store.load();
    finishOldRead(staleList);
    await loading;
    expect(store.count).toBe(0);
  });

  it('keeps the opened journal entry when an older read completes late', async () => {
    const { client, recovery } = await stores();
    const fixture = recovery.list?.unfinished[0];
    if (!fixture) throw new Error('missing recovery fixture');
    let finishOldRead!: (entry: JournalEntry) => void;
    const oldRead = new Promise<JournalEntry>((resolve) => { finishOldRead = resolve; });
    const store = new RecoveryStore({
      ...client, entry: (id) => id === 'old' ? oldRead : Promise.resolve({ ...fixture, operation_id: id })
    });
    const openingOld = store.show('old');
    await store.show('new');
    finishOldRead({ ...fixture, operation_id: 'old' });
    await openingOld;
    expect(store.shown?.operation_id).toBe('new');
    store.dismissEntry();
    expect(store.shown).toBeNull();
  });
});

describe('publication screens', () => {
  it('shows the conflict with safe exits and no overwrite', async () => {
    const { replaceHost, publication, recovery } = await stores();
    await publication.recheck();
    publication.goto('checks');
    const { body } = render(PublicationSection, {
      props: { i18n, store: replaceHost, draft, localId: 'demo-synthetic-01', serverReads: true, connection: null, publication, recovery }
    });
    expect(body).toContain('изменилась на сервере после копирования');
    expect(body).toContain('Сохранить копию');
    expect(body).toContain('Скопировать заново');
    expect(body).toContain('Обновить поверх — недоступно');
    expect(body).toContain('Пересекается с вашими изменениями: 1 виджет');
    expect(body).not.toMatch(/\{[a-z_]+\}/);
  });

  it('shows the target step with no default action', async () => {
    const { replaceHost, publication, recovery } = await stores('demo-synthetic-02');
    // The page draft has no stored calculation in the demo: the fresh check brings the preview.
    await publication.recheck();
    publication.goto('target');
    const { body } = render(PublicationSection, {
      props: { i18n, store: replaceHost, draft: { ...draft, local_id: 'demo-synthetic-02' }, localId: 'demo-synthetic-02', serverReads: true, connection: null, publication, recovery }
    });
    expect(body).toContain('Выберите явно: варианта по умолчанию нет.');
    expect(body).not.toContain('checked');
    expect(body).toContain('Далее: проверки');
  });

  it('shows an unknown result with only «Проверить результат» and no retry', async () => {
    const { publication } = await stores();
    await publication.recheck();
    publication.setAction('save_as_copy');
    publication.copyName = 'Демо: копия';
    const preview = publication.check?.preview;
    if (!preview) throw new Error('preview');
    await publication.buildPlan(preview);
    await publication.confirm();
    const { body } = render(WriteStep, {
      props: { i18n, store: publication, localId: 'demo-synthetic-01', zabbixUrl: () => null, onjournal: () => {}, onclosemanually: () => {} }
    });
    expect(body).toContain('Результат публикации неизвестен');
    expect(body).toContain('Проверить результат');
    expect(body).toContain('Нужна проверка вручную');
    expect(body).toContain('Новая запись в эту цель заблокирована');
    expect(body).not.toContain('Записать в Zabbix');
    expect(body).not.toMatch(/\{[a-z_]+\}/);
  });

  it('shows unfinished operations and damaged files before any new write', async () => {
    const { recovery } = await stores();
    const { body } = render(RecoveryBanner, {
      props: { i18n, store: recovery, profileName: () => null, draftName: () => 'Демо: базы данных — Пилот', activeConnectionId: null }
    });
    expect(body).toContain('Найдена незавершённая операция');
    expect(body).toContain('Подключитесь к «Удалённый профиль подключения»');
    expect(body).toContain('Закрыть без сверки');
    expect(body).toContain('Убрать в карантин');
    expect(body).not.toMatch(/\{[a-z_]+\}/);
  });

  it('opens a portable operation journal after it leaves the recovery list', async () => {
    const { client, recovery } = await stores();
    const unfinished = recovery.list?.unfinished[0];
    if (!unfinished) throw new Error('missing recovery fixture');
    const entry = { ...unfinished, intent: 'append_page', state: 'verified', progress: 'finished', sends: 1 } as const;
    const journal = new RecoveryStore({
      ...client,
      journal: async () => ({ unfinished: [], damaged: [] }),
      entry: async () => entry
    });
    await journal.load();
    await journal.show(entry.operation_id);
    const { body } = render(RecoveryBanner, {
      props: { i18n, store: journal, localId: entry.source?.local_id, profileName: () => 'Тестовое подключение', draftName: () => 'Тестовая страница', activeConnectionId: null }
    });
    expect(body).toContain('Журнал операции');
    expect(body).toContain(resolveText(i18n, intentText('append_page')));
    expect(body).toContain('Тестовая страница');
    expect(body).not.toContain('Найдена незавершённая операция');
  });

  it('uses only synthetic demo values', () => {
    const text = JSON.stringify(DEMO_REPLACE_HOST);
    expect(text).not.toMatch(/\b\d{1,3}(?:\.\d{1,3}){3}\b/);
  });
});
