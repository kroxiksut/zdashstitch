import { describe, expect, it } from 'vitest';
import { ReviewLifetime, reviewConnectionKey, rolesWithoutSlots, sourceReviewScope } from './review-connection';

describe('portable review connection context', () => {
  it('identifies only roles without declared places for hosts', () => {
    expect(rolesWithoutSlots({
      declared: { cardinality: 'many', slots: ['host-01'] },
      empty: { cardinality: 'many', slots: [] },
      legacy: { cardinality: 'one' }
    })).toEqual(['empty', 'legacy']);
  });
  it('changes on disconnect, server switch, reconnect, or access mode change', () => {
    const first = { local_id: 'a', context_generation: 1, mode: 'read_only' as const };
    const key = reviewConnectionKey(first);
    expect(reviewConnectionKey({ ...first })).toBe(key);
    expect(reviewConnectionKey(null)).not.toBe(key);
    expect(reviewConnectionKey({ ...first, local_id: 'b' })).not.toBe(key);
    expect(reviewConnectionKey({ ...first, context_generation: 2 })).not.toBe(key);
    expect(reviewConnectionKey({ ...first, mode: 'read_write' })).not.toBe(key);
  });
  it('rejects late replies after invalidation or unmount', () => {
    const lifetime = new ReviewLifetime();
    const oldRequest = lifetime.capture();
    lifetime.invalidate();
    const currentRequest = lifetime.capture();
    expect(lifetime.current(oldRequest)).toBe(false);
    expect(lifetime.current(currentRequest)).toBe(true);
    lifetime.dispose();
    expect(lifetime.signal.aborted).toBe(true);
    expect(lifetime.current(currentRequest)).toBe(false);
  });

  it('rejects a reply from the old revision or connection before the reset runs', () => {
    const lifetime = new ReviewLifetime();
    const active = { local_id: 'a', context_generation: 1, mode: 'read_only' as const };
    const scope = sourceReviewScope(active, 'draft', 1, true);
    const sent = lifetime.capture();
    expect(lifetime.currentScope(sent, scope, scope)).toBe(true);
    for (const changed of [
      sourceReviewScope(active, 'draft', 2, true),
      sourceReviewScope(active, 'other-draft', 1, true),
      sourceReviewScope(active, 'draft', 1, false),
      sourceReviewScope(null, 'draft', 1, true),
      sourceReviewScope({ ...active, local_id: 'b' }, 'draft', 1, true),
      sourceReviewScope({ ...active, context_generation: 2 }, 'draft', 1, true)
    ]) expect(lifetime.currentScope(sent, scope, changed)).toBe(false);
    lifetime.invalidate();
    expect(lifetime.currentScope(sent, scope, scope)).toBe(false);
  });
});
