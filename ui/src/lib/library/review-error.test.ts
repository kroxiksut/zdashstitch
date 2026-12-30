import { describe, expect, it } from 'vitest';
import { ApiFailure } from '../api';
import { fetchForReview, lldReviewFailure, patternReviewFailure, reviewRefreshFailure } from './review-error';

describe('portable source review errors', () => {
  it('keeps already confirmed display on a typed timeout and requires another reopen after a lost response', async () => {
    const fetcher: typeof fetch = async () => { throw new TypeError('fetch transport rejected'); };
    const droppedResponse: unknown = await fetchForReview(fetcher, '/api/drafts/db-test/portable-lld-reopen').catch((error: unknown) => error);
    for (const error of [droppedResponse, new ApiFailure(502, { code: 'host_unreachable_or_timeout', params: {} })]) {
      expect(reviewRefreshFailure(error, true, 'search')).toBe('keep');
      expect(reviewRefreshFailure(error, true, 'reopen')).toBe('retry_reopen');
      expect(reviewRefreshFailure(error, false, 'search')).toBe('clear');
      expect(reviewRefreshFailure(error, false, 'reopen')).toBe('clear');
    }
  });

  it('drops previous review state on stale, permission, version, decoding and unknown HTTP errors', async () => {
    const aborted = new AbortController();
    aborted.abort();
    const abortedResponse = await fetchForReview(async () => { throw new TypeError('aborted'); }, '/api/drafts/db-test/portable-lld-reopen', { signal: aborted.signal }).catch((error: unknown) => error);
    for (const error of [
      abortedResponse, new SyntaxError('invalid response'), new TypeError('not from fetch'),
      new ApiFailure(409, { code: 'portable_lld_review_changed', params: {} }),
      new ApiFailure(409, { code: 'portable_lld_review_invalid', params: {} }),
      new ApiFailure(502, { code: 'api_method_denied', params: {} }),
      new ApiFailure(502, { code: 'unsupported_version', params: {} }),
      new ApiFailure(503, null)
    ]) {
      expect(reviewRefreshFailure(error, true, 'search')).toBe('clear');
      expect(reviewRefreshFailure(error, true, 'reopen')).toBe('clear');
    }
  });

  it('explains recognized changed, unavailable and incomplete source evidence', () => {
    expect(lldReviewFailure(new ApiFailure(409, { code: 'portable_lld_review_changed', params: {} })).id).toBe('publication.portable.binding_changed');
    expect(lldReviewFailure(new ApiFailure(409, { code: 'portable_lld_identity_unavailable', params: {} })).id).toBe('publication.portable.binding_identity_unavailable');
    expect(lldReviewFailure(new ApiFailure(409, { code: 'portable_lld_inventory_truncated', params: {} })).id).toBe('publication.portable.binding_inventory_truncated');
  });
  it('distinguishes ambiguous matches from incompatible items and different units', () => {
    expect(lldReviewFailure(new ApiFailure(409, { code: 'portable_lld_review_ambiguous', params: {} })).id).toBe('publication.portable.binding_ambiguous');
    expect(lldReviewFailure(new ApiFailure(409, { code: 'portable_lld_review_incompatible', params: {} })).id).toBe('publication.portable.binding_incompatible');
    expect(lldReviewFailure(new ApiFailure(409, { code: 'portable_lld_review_incompatible', params: { reason: 'units' } })).id).toBe('publication.portable.binding_incompatible_units');
  });
  it('does not expose unrecognized server data or network exceptions', () => {
    expect(lldReviewFailure(new ApiFailure(500, { code: 'untrusted-value', params: { detail: 'private' } }))).toEqual({ id: 'portable_lld.failed' });
    expect(lldReviewFailure(new ApiFailure(500, { code: 'toString', params: {} }))).toEqual({ id: 'portable_lld.failed' });
    expect(lldReviewFailure(new TypeError('network'))).toEqual({ id: 'portable_lld.failed' });
    expect(patternReviewFailure(new ApiFailure(500, { code: 'toString', params: {} }))).toEqual({ id: 'portable_review.failed' });
  });
  it('distinguishes an outdated pattern from a truncated inventory', () => {
    expect(patternReviewFailure(new ApiFailure(409, { code: 'portable_pattern_review_changed', params: {} })).id).toBe('portable_review.changed');
    expect(patternReviewFailure(new ApiFailure(409, { code: 'clone_pattern_preview_truncated', params: {} })).id).toBe('portable_review.too_many_matches');
  });
});
