import { describe, expect, it } from 'vitest';
import { duplicateHostNames, ReviewHostHints, type ReviewSourceAddress } from './review-hosts';
import { sourceReviewScope } from './review-connection';
import type { PageRole } from './client';

describe('host choices', () => {
  it('only marks names that need disambiguation', () => {
    const hosts = [{hostid: '1', name: 'DB'}, {hostid: '2', name: 'DB'}, {hostid: '3', name: 'Web'}];
    expect([...duplicateHostNames(hosts)]).toEqual(['DB']);
    expect(duplicateHostNames(hosts.slice(0, 1)).size).toBe(0);
    expect(hosts[0].name).toBe('DB');
  });
});

describe('host hints for a newly selected source', () => {
  const roles: Record<string, PageRole> = {
    primary: { cardinality: 'many', slots: ['first', 'second'] },
    secondary: { cardinality: 'one', slots: ['first'] },
    missing: { cardinality: 'many' },
    ambiguous: { cardinality: 'many', slots: ['first', 'first'] }
  };
  const graph: ReviewSourceAddress = { page_index: 0, widget_index: 0, field_index: 0, role: 'primary', slot: 'first' };
  const card = { ...graph, widget_index: 1 };
  const active = { local_id: 'test', context_generation: 1, mode: 'read_write' as const };
  const current = sourceReviewScope(active, 'draft', 1, true);
  const host = { hostid: '100', name: 'DB' };

  it('reuses just the host at an untouched address with the same role and slot', () => {
    const hints = new ReviewHostHints(current);
    expect(hints.forSource(current, roles, card)).toBeNull();
    const confirmedHost = { ...host, itemid: '5', fingerprint: 'proof', confirmed: true };
    hints.remember(roles, graph, confirmedHost);
    expect(hints.forSource(current, roles, card)).toEqual(host);
    expect(hints.forSource(current, roles, graph)).toBeNull();
    for (const source of [
      { ...card, role: 'secondary' }, { ...card, slot: 'second' },
      { ...card, role: 'unknown' }, { ...card, role: 'missing' },
      { ...card, role: 'ambiguous' }, { ...card, slot: null }
    ]) {
      expect(hints.forSource(current, roles, source)).toBeNull();
    }
    hints.edit(card);
    expect(hints.forSource(current, roles, card)).toBeNull();
  });

  it('does not reoffer a hint after the user edits another address or confirms conflicting hosts', () => {
    const hints = new ReviewHostHints(current);
    const unedited = { ...card, widget_index: 2 };
    hints.edit(card);
    hints.remember(roles, graph, host);
    expect(hints.forSource(current, roles, card)).toBeNull();
    expect(hints.forSource(current, roles, unedited)).toEqual(host);
    hints.remember(roles, card, { hostid: '101', name: host.name });
    expect(hints.forSource(current, roles, unedited)).toBeNull();
    hints.remember(roles, graph, host);
    expect(hints.forSource(current, roles, unedited)).toBeNull();
  });

  it('isolates host hints after a new revision, a connection switch, a reconnect or disconnect', () => {
    const hints = new ReviewHostHints(current);
    hints.remember(roles, graph, host);
    for (const scope of [
      sourceReviewScope(active, 'draft', 2, true),
      sourceReviewScope(null, 'draft', 1, true),
      sourceReviewScope({ ...active, local_id: 'other' }, 'draft', 1, true),
      sourceReviewScope({ ...active, context_generation: 2 }, 'draft', 1, true)
    ]) expect(hints.forSource(scope, roles, card)).toBeNull();
    expect(new ReviewHostHints(current).forSource(current, roles, card)).toBeNull();
  });
});
