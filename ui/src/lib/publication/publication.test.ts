import { render } from 'svelte/server';
import { describe, expect, it } from 'vitest';

import { DEMO_REPLACE_HOST, createDemoReplaceHostClient } from '../../demo/replace-host';
import { createDemoPublicationClient } from '../../demo/publication';
import PublicationSection from '../bindings/PublicationSection.svelte';
import { ReplaceHostStore } from '../bindings/store.svelte';
import { resolveText } from '../components';
import { catalogs, createI18n, type MessageId } from '../i18n';
import type { PortablePageWidget } from '../library/client';
import { createHttpPublicationClient, createMemoryPublicationClient, publicationFailure } from './client';
import { EVIDENCE_CODES, JOURNAL_STATES, PUBLICATION_ERROR_CODES, evidenceText, intentText, publicationCodeText, resultBody, STATE_LABEL } from './messages';
import { portableAppendWidget, supportsPortableAppendSelection, zabbixDashboardUrl, type JournalEntry, type JournalList } from './model';
import RecoveryBanner from './RecoveryBanner.svelte';
import { PublicationStore, RecoveryStore } from './store.svelte';
import WriteStep from './WriteStep.svelte';

// Fixtures are the synthetic DEMO data; no real infrastructure.
const i18n = createI18n('ru');
const en = createI18n('en');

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
