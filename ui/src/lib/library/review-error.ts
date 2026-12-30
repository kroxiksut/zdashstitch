import { ApiFailure } from '../api';
import type { LocalizedText } from '../components';
import type { MessageId } from '../i18n';

class ReviewTransportError extends Error {}

/** Classify fetch rejection separately from HTTP and response decoding errors. */
export async function fetchForReview(fetcher: typeof fetch, input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  try {
    return await fetcher(input, init);
  } catch (error) {
    if (error instanceof TypeError && !init?.signal?.aborted) throw new ReviewTransportError();
    throw error;
  }
}

export function reviewRefreshFailure(error: unknown, hadConfirmation: boolean, operation: 'search' | 'reopen'): 'clear' | 'keep' | 'retry_reopen' {
  const transient = error instanceof ReviewTransportError ||
    (error instanceof ApiFailure && error.status === 502 && error.response?.code === 'host_unreachable_or_timeout');
  if (!hadConfirmation || !transient) return 'clear';
  return operation === 'reopen' ? 'retry_reopen' : 'keep';
}

const LLD_FAILURES: Readonly<Record<string, MessageId>> = {
  portable_lld_binding_missing: 'publication.portable.binding_missing',
  portable_lld_review_changed: 'publication.portable.binding_changed',
  portable_lld_review_invalid: 'publication.portable.binding_check_failed',
  portable_lld_review_ambiguous: 'publication.portable.binding_ambiguous',
  portable_lld_review_incompatible: 'publication.portable.binding_incompatible',
  portable_lld_identity_unavailable: 'publication.portable.binding_identity_unavailable',
  portable_lld_inventory_truncated: 'publication.portable.binding_inventory_truncated'
};
const PATTERN_FAILURES: Readonly<Record<string, MessageId>> = {
  portable_pattern_review_changed: 'portable_review.changed',
  clone_pattern_preview_truncated: 'portable_review.too_many_matches',
  clone_pattern_decision_required: 'portable_review.decision_required'
};

/** Only explicitly mapped codes are displayed; unknown response data stays private. */
export function lldReviewFailure(error: unknown): LocalizedText {
  const response = error instanceof ApiFailure ? error.response : undefined;
  const code = response?.code;
  if (code === 'portable_lld_review_incompatible' && response?.params?.reason === 'units') {
    return { id: 'publication.portable.binding_incompatible_units' };
  }
  return { id: code && Object.hasOwn(LLD_FAILURES, code) ? LLD_FAILURES[code] : 'portable_lld.failed' } as LocalizedText;
}

export function patternReviewFailure(error: unknown): LocalizedText {
  const code = error instanceof ApiFailure ? error.response?.code : undefined;
  return { id: code && Object.hasOwn(PATTERN_FAILURES, code) ? PATTERN_FAILURES[code] : 'portable_review.failed' } as LocalizedText;
}
