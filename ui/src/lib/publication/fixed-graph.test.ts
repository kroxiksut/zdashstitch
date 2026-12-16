import { render } from 'svelte/server';
import { describe, expect, it } from 'vitest';

import type { CommandFailure } from '../connections/client';
import { createI18n, type Locale } from '../i18n';
import { CSRF_HEADER, SESSION_ENDPOINT } from '../session';
import { createHttpWorkcopyClients, type FixedGraphDraft } from '../workcopy/client';
import FixedGraphReview from './FixedGraphReview.svelte';

const review: FixedGraphDraft = {
  revision: 3,
  saved_count: 0,
  selected_item_ids: [],
  review: {
    fingerprint: 'a'.repeat(64),
    host_pattern: 'Example*',
    item_pattern: 'Load*',
    rows: [
      { item_id: '101', host_name: 'Example A', name: 'Load average', units: '', color: '102030' },
      { item_id: '102', host_name: 'Example B', name: 'Load CPU', units: '%', color: '405060' }
    ]
  }
};

function markup(locale: Locale, draft: FixedGraphDraft | null, selected: string[] = [], failure: CommandFailure | null = null): string {
  return render(FixedGraphReview, { props: {
    i18n: createI18n(locale), draft, selected, failure, busy: false, onsave: () => {}, onreload: () => {}
  } }).body;
}

describe.each(['en', 'ru'] as const)('fixed Graph rows in %s', (locale) => {
  const i18n = createI18n(locale);

  it('explains the loss of automatic growth and requires an explicit selection and save', () => {
    const empty = markup(locale, review);
    expect(empty).toContain(i18n.t('publication.fixed_graph.help'));
    expect(empty).toContain(i18n.t('publication.fixed_graph.visible'));
    expect(empty).toContain(i18n.t('publication.fixed_graph.selected', { count: 0 }));
    expect(empty).toContain('Example B · Load CPU (%)');
    expect(empty).toMatch(/<button[^>]*disabled[^>]*>/);
    expect(empty).not.toContain(i18n.t('publication.fixed_graph.dynamic'));

    const checked = markup(locale, review, ['102']);
    expect(checked).toContain(i18n.t('publication.fixed_graph.selected', { count: 1 }));
    expect(checked).toContain(i18n.t('publication.fixed_graph.save'));
    expect(checked).not.toMatch(/<button[^>]*disabled[^>]*>/);
  });

  it('shows the saved count and the explicit return to the dynamic pattern', () => {
    const saved = markup(locale, { ...review, saved_count: 1, selected_item_ids: ['101'] }, ['101']);
    expect(saved).toContain(i18n.t('publication.fixed_graph.saved', { count: 1 }));
    expect(saved).toContain(i18n.t('publication.fixed_graph.dynamic'));
  });

  it('does not expose rows or offer a save when the account cannot verify the review', () => {
    const denied = markup(locale, { ...review, saved_count: 1, review: null });
    expect(denied).toContain(i18n.t('publication.fixed_graph.unavailable'));
    expect(denied).not.toContain(i18n.t('publication.fixed_graph.changed'));
    expect(denied).toContain(i18n.t('publication.fixed_graph.reload'));
    expect(denied).not.toContain('Example A');
    expect(denied).not.toContain('101');
    expect(denied).not.toContain(i18n.t('publication.fixed_graph.save'));
  });

  it('explains an unsupported graph without showing the editor or inviting a retry', () => {
    const unavailable = markup(locale, null, [], { code: 'fixed_graph_unavailable', params: {}, status: 422 });
    expect(unavailable).toContain(i18n.t('publication.fixed_graph.unavailable'));
    expect(unavailable).not.toContain(i18n.t('publication.fixed_graph.changed'));
    expect(unavailable).not.toContain(i18n.t('publication.fixed_graph.reload'));
    expect(unavailable).not.toContain(i18n.t('publication.fixed_graph.title'));
  });

  it('offers to reload after the server reports a selection change', () => {
    const changed = markup(locale, { ...review, review: null }, [], {
      code: 'fixed_graph_selection_changed', params: {}, status: 422
    });
    expect(changed).toContain(i18n.t('publication.fixed_graph.changed'));
    expect(changed).toContain(i18n.t('publication.fixed_graph.reload'));
    expect(changed).not.toContain(i18n.t('publication.fixed_graph.unavailable'));
  });
});

it('reviews by GET and sends explicit save and restore decisions with revision and CSRF', async () => {
  const requests: { method: string | undefined; path: string; body: unknown; csrf: string | null }[] = [];
  const client = createHttpWorkcopyClients(async (resource, request) => {
    const path = String(resource);
    requests.push({
      method: request?.method,
      path,
      body: typeof request?.body === 'string' ? JSON.parse(request.body) : undefined,
      csrf: new Headers(request?.headers).get(CSRF_HEADER)
    });
    return Response.json(path === SESSION_ENDPOINT ? { csrf_token: 'csrf-fixture' } : review);
  });
  const path = '/api/server/fixture%20profile/drafts/fixture%20draft/fixed-graph';
  await client.fixedGraph('fixture profile', 'fixture draft');
  expect(requests).toEqual([{ method: 'GET', path, body: undefined, csrf: null }]);

  const selection = { fingerprint: 'a'.repeat(64), item_ids: ['102'] };
  await client.saveFixedGraph('fixture profile', 'fixture draft', 3, selection);
  await client.saveFixedGraph('fixture profile', 'fixture draft', 4, null);
  expect(requests.filter((request) => request.path === path).slice(1)).toEqual([
    { method: 'POST', path, body: { revision: 3, selection }, csrf: 'csrf-fixture' },
    { method: 'POST', path, body: { revision: 4, selection: null }, csrf: 'csrf-fixture' }
  ]);
});
