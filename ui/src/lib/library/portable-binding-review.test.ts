import { render } from 'svelte/server';
import { describe, expect, it, vi } from 'vitest';
import { createI18n } from '../i18n';
import { CSRF_HEADER } from '../session';
import type { OfflineDashboard, PortablePageWidget } from './client';
import DashboardBindingReview from './DashboardBindingReview.svelte';
import type { PortableSourceEntry } from './PortableSourceSelect.svelte';
import { bindingDecision, bindingHasSelection, bindingRequest, bindingTargetKey, DashboardBindingClient,
  dashboardBindingGroups, reviewBindingRows } from './portable-binding-review';
import { createHttpPublicationClient } from '../publication/client';

const provider: PortablePageWidget = {
  id: 'provider', type: 'zabbix', name: 'Time provider', widget_type: 'svggraph', registry_state: 'known',
  layout: { mode: 'fixed', x: 0, y: 0, w: 30, h: 8 },
  fields: ['metric', 'lld_instance', 'host'].map((kind, index) => ({ name: `source${index}`, value: { kind } }))
};
const consumer: PortablePageWidget = {
  ...provider, id: 'consumer', name: 'Time consumer', fields: [
    { name: 'ds.0.hosts.0', value: { kind: 'dynamic_pattern', role: 'rendered', value: 'App One' } },
    { name: 'ds.0.items.0', value: { kind: 'dynamic_pattern', role: 'rendered', value: 'Rate *' } },
    { name: 'or.0.items.0', value: { kind: 'dynamic_pattern', role: 'rendered', value: 'Rate *' } },
    { name: 'problemhosts.0', value: { kind: 'dynamic_pattern', role: 'rendered', value: 'App Two' } }
  ]
};
const draft: OfflineDashboard = {
  local_id: 'db-test', revision: 3, bundle: { catalogs: {}, project: {
    kind: 'dashboard', catalogs: [], roles: {
      detail: { cardinality: 'one', slots: ['primary'] },
      rendered: { cardinality: 'many', slots: ['second', 'first'] }
    },
    root: { id: 'dashboard', name: 'Operations', pages: [{ id: 'page', name: 'Overview', widgets: [provider, consumer] }] }
  } }
};
const entries: PortableSourceEntry[] = ['Rate', 'By database', null].map((metric_name, field_index) => ({
  page_index: 0, widget_index: 0, field_index, page_name: 'Overview', widget_name: 'Time provider',
  field_name: `source${field_index}`, metric_name, role: 'detail', slot: 'primary', source_key: null
}));
const groups = dashboardBindingGroups(draft, entries);
const rows = groups.flatMap(page => page.widgets.flatMap(widget => widget.rows));
const selected = {
  [bindingTargetKey('detail', 'primary')]: '100',
  [bindingTargetKey('rendered', 'second')]: '200',
  [bindingTargetKey('rendered', 'first')]: '300'
};
const candidate = { itemid: '1001', name: 'Rate db-a', key: 'rate[a]' };
const outside = { hostid: '400', host_name: 'Other app', itemid: '4001', item_name: 'Rate external', selected: false };
const inside = { ...outside, hostid: '200', host_name: 'App One', itemid: '2001', item_name: 'Rate internal', selected: true };

function request(row: (typeof rows)[number], revision: number) {
  return bindingRequest(row, revision, draft.bundle.project.roles[row.role].slots ?? [], selected)!;
}

describe('saved dashboard binding review', () => {
  it('keeps ordinary, discovered and host fields with the provider and all mask addresses with the consumer', () => {
    expect(groups[0].widgets.map(widget => [widget.title, widget.rows.map(row => row.kind)])).toEqual([
      ['Time provider', ['metric', 'lld', 'host']], ['Time consumer', ['mask', 'mask', 'mask', 'mask']]
    ]);
    expect(rows.map(row => row.key)).toEqual(['0:0:0', '0:0:1', '0:0:2', '0:1:0', '0:1:1', '0:1:2', '0:1:3']);
    const text = render(DashboardBindingReview, {
      props: { i18n: createI18n('en'), draft, enabled: true, connection: null, onpending: vi.fn(), onedit: vi.fn() }
    }).body;
    expect(text).toContain('Time consumer');
    expect(text).toContain('problemhosts.0');
    expect(text).toContain('Rate *');
  });

  it('preserves ordered mask slots and refuses incomplete or duplicate targets', () => {
    const row = rows[3];
    expect(request(row, 4)).toMatchObject({
      request: { revision: 4, widget_index: 1, field_index: 0,
        targets: [{ slot_id: 'second', host: { hostid: '200' } }, { slot_id: 'first', host: { hostid: '300' } }] }
    });
    expect(bindingRequest(row, 4, ['second', 'first'], { [bindingTargetKey('rendered', 'first')]: '300' })).toBeNull();
    expect(bindingRequest(row, 4, ['second', 'first'], { ...selected, [bindingTargetKey('rendered', 'second')]: '300' })).toBeNull();
  });

  it('uses separate addresses and complete target sets for both added graph sources', () => {
    const grown = structuredClone(draft);
    grown.revision++;
    const project = grown.bundle.project;
    project.roles.third = { cardinality: 'one', slots: ['source-third'] };
    project.roles.rendered.slots?.push('third');
    project.root.pages[0].widgets = [
      { ...provider, fields: [...provider.fields, { name: 'ds.0.itemids.2', value: { kind: 'lld_instance' } }] },
      { ...consumer, fields: [...consumer.fields, { name: 'ds.0.hosts.2',
        value: { kind: 'dynamic_pattern', role: 'rendered', value: 'App Three' } }] }
    ];
    const addedSource = { ...entries[1], field_index: 3, field_name: 'ds.0.itemids.2', role: 'third', slot: 'source-third' };
    const [page] = dashboardBindingGroups(grown, [...entries, addedSource]);
    const [providerGroup, consumerGroup] = page.widgets;
    const lld = providerGroup.rows[3];
    const mask = consumerGroup.rows[4];
    expect(lld).toMatchObject({ kind: 'lld', key: '0:0:3' });
    expect(mask).toMatchObject({ kind: 'mask', key: '0:1:4', field: 'ds.0.hosts.2', mask: 'App Three' });
    const slots = ['second', 'first', 'third'];
    expect(bindingRequest(mask, grown.revision, slots, selected)).toBeNull();
    const targets = { ...selected, [bindingTargetKey('third', 'source-third')]: '500',
      [bindingTargetKey('rendered', 'third')]: '500' };
    expect(bindingRequest(lld, grown.revision, ['source-third'], targets)).toMatchObject({
      kind: 'source', request: { widget_index: 0, field_index: 3, hostid: '500' }
    });
    expect(bindingRequest(mask, grown.revision, slots, targets)).toMatchObject({
      kind: 'mask', request: { widget_index: 1, field_index: 4, targets: [
        { host: { hostid: '200' } }, { host: { hostid: '300' } }, { host: { hostid: '500' } }
      ] }
    });
  });

  it('keeps an incomplete edit pending and compares a reopened proof with the selected target', async () => {
    const mask = rows[3];
    const partial = { [bindingTargetKey('rendered', 'first')]: '300' };
    expect(bindingHasSelection(mask, ['second', 'first'], partial)).toBe(true);
    expect(bindingRequest(mask, 4, ['second', 'first'], partial)).toBeNull();
    expect(bindingHasSelection(rows[0], ['primary'], partial)).toBe(false);
    const fetcher: typeof fetch = async path => {
      if (path === '/api/session') return Response.json({ csrf_token: 'csrf-test' });
      return Response.json({
        fingerprint: String(path).endsWith('reopen') ? 'saved-target' : 'different-target',
        visible_matches: [inside]
      });
    };
    const client = new DashboardBindingClient(draft.local_id, new AbortController().signal, fetcher);
    await expect(client.reopen(mask, 3)).resolves.toMatchObject({ review: { fingerprint: 'saved-target' } });
    await expect(client.reopen(mask, 3, request(mask, 3))).rejects.toThrow();
  });

  it.each([3, 4])('gates planning on address evidence at revision %i and surfaces partial confirmation', async revision => {
    const saved = new Set<string>();
    let changed = true;
    const fetcher: typeof fetch = async (path, init) => {
      if (path === '/api/session') return Response.json({ csrf_token: 'csrf-test' });
      expect(new Headers(init?.headers).get(CSRF_HEADER)).toBe('csrf-test');
      const endpoint = String(path);
      const body = JSON.parse(String(init?.body));
      if (endpoint.includes('/portable-publication/')) {
        expect(body.revision).toBe(revision);
        expect(body.intent?.kind).toBe(revision === 4 ? 'update_created' : undefined);
        return saved.size === rows.length
          ? Response.json({ handle: 'opaque', plan: { write_requests: 1 } })
          : Response.json({ code: 'portable_lld_binding_missing' }, { status: 409 });
      }
      const target = body.review ?? body;
      const fingerprint = JSON.stringify([target.revision, target.page_index, target.widget_index, target.field_index]);
      const result = endpoint.includes('pattern-')
        ? { fingerprint, visible_matches: target.field_index === 1 ? [inside, outside] : [inside] }
        : { fingerprint,
          candidates: target.field_index === 0 ? [candidate] : target.field_index === 1 ? [candidate, { ...candidate, itemid: '1002' }] : [],
          ...(target.field_index === 2 ? { host: { hostid: '100', name: 'App' } } : {})
        };
      if (endpoint.endsWith('-confirm')) {
        expect(body.fingerprint).toBe(fingerprint);
        if (endpoint.includes('pattern-') && target.field_index === 2 && changed) {
          return Response.json({ code: 'portable_pattern_review_changed' }, { status: 409 });
        }
        saved.add(fingerprint);
      }
      return Response.json(result);
    };
    const client = new DashboardBindingClient(draft.local_id, new AbortController().signal, fetcher);
    const publication = createHttpPublicationClient(fetcher);
    const plan = () => revision === 3
      ? publication.planPortable(draft.local_id, { connection_id: 'test', revision, name: 'Operations', create_another: false })
      : publication.planPortableUpdate(draft.local_id, { connection_id: 'test', revision, intent: { kind: 'update_created', deployment_id: 'copy' } });
    const reviewed = await Promise.all(rows.map(row => client.review(request(row, revision))));
    expect(reviewed.map(bindingDecision)).toEqual(['ready', 'choice', 'ready', 'ready', 'outside', 'ready', 'ready']);
    const outcomes: string[] = [];
    await reviewBindingRows(reviewed.filter(binding => bindingDecision(binding) === 'ready'), () => true,
      (binding) => client.confirm(binding), (_binding, outcome) => outcomes.push('result' in outcome ? 'saved' : 'failed'));
    expect(outcomes).toEqual(['saved', 'saved', 'saved', 'failed', 'saved']);
    expect(saved.size).toBe(4);
    await expect(plan()).rejects.toThrow();
    await expect(client.confirm(reviewed[1])).rejects.toThrow();
    await expect(client.confirm(reviewed[1], 'invented')).rejects.toThrow();
    await expect(client.confirm(reviewed[4])).rejects.toThrow();
    expect(saved.size).toBe(4);
    await client.confirm(reviewed[1], '1002');
    await client.confirm(reviewed[4], undefined, true);
    changed = false;
    await client.confirm(await client.review(request(rows[5], revision)));
    await expect(plan()).resolves.toMatchObject({ handle: 'opaque' });
  });

  it('distinguishes an unavailable item and a mask with an empty result from a ready binding', () => {
    const address = { page_index: 0, widget_index: 0, field_index: 0, revision: 3 };
    expect(bindingDecision({ kind: 'source', request: { ...address, hostid: '100' },
      review: { fingerprint: 'proof', candidates: [] } })).toBe('unavailable');
    expect(bindingDecision({ kind: 'mask', request: { ...address, targets: [] },
      review: { fingerprint: 'proof', visible_matches: [] } })).toBe('empty_mask');
  });

  it('drops an in-flight result and does not send the next row after scope invalidation', async () => {
    let active = true;
    const request = vi.fn(async () => { active = false; return 'old'; });
    const report = vi.fn();
    await reviewBindingRows(rows, () => active, request, report);
    expect(request).toHaveBeenCalledTimes(1);
    expect(report).not.toHaveBeenCalled();
  });
});
