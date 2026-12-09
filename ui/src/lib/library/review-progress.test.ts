import { describe, expect, it } from 'vitest';
import { nextUncheckedSource, reviewNeedsAttention } from './review-progress';

describe('portable source progress', () => {
  it('finds the next unchecked source and wraps without skipping earlier rows', () => {
    expect(nextUncheckedSource(3, 0, new Set([0]))).toBe(1);
    expect(nextUncheckedSource(3, 2, new Set([1, 2]))).toBe(0);
    expect(nextUncheckedSource(3, 1, new Set([0, 1, 2]))).toBeNull();
    expect(nextUncheckedSource(0, 0, new Set())).toBeNull();
  });
  it('blocks preparation for in-flight or unconfirmed choices, but not a confirmed or cancelled choice', () => {
    expect(reviewNeedsAttention(true, false, false)).toBe(true);
    expect(reviewNeedsAttention(true, true, true)).toBe(true);
    expect(reviewNeedsAttention(false, true, false)).toBe(true);
    expect(reviewNeedsAttention(false, true, true)).toBe(false);
    expect(reviewNeedsAttention(false, false, false)).toBe(false);
  });
});
