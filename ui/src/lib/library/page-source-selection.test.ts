import { describe, expect, it } from 'vitest';
import { choosePageSource, loadPageSources, missingPageSources, reconcilePageSource } from './page-source-selection';

describe('asynchronous dashboard page sources', () => {
  it('keeps a library choice when the empty draft list arrives later', () => {
    let selected = choosePageSource('', ['lp-first']);
    selected = choosePageSource(selected, []);
    expect(selected).toBe('lp-first');
  });

  it('selects a library page when the empty draft list arrives first', () => {
    let selected = choosePageSource('', []);
    selected = choosePageSource(selected, ['lp-first']);
    expect(selected).toBe('lp-first');
  });

  it('preserves a user choice when the other response arrives', () => {
    let selected = choosePageSource('', ['pg-first', 'pg-second']);
    selected = 'pg-second';
    selected = choosePageSource(selected, ['lp-first']);
    expect(selected).toBe('pg-second');
  });

  it('keeps an available choice and replaces a removed one after both lists load', () => {
    expect(reconcilePageSource('lp-b', ['pg-a'], ['lp-b'])).toBe('lp-b');
    expect(reconcilePageSource('pg-removed', ['pg-a'], ['lp-b'])).toBe('pg-a');
    expect(reconcilePageSource('pg-removed', [], ['lp-b'])).toBe('lp-b');
    expect(reconcilePageSource('pg-removed', [], [])).toBe('');
  });

  it('identifies removed pending pages without dropping the remaining selection', () => {
    expect(missingPageSources(['pg-kept', 'lp-removed'], ['pg-kept', 'lp-another'])).toEqual(['lp-removed']);
    expect(missingPageSources(['pg-kept'], ['pg-kept'])).toEqual([]);
  });

  it('keeps the refreshed pages and the user choice when an older request finishes last', async () => {
    let finishOld!: (pages: string[]) => void;
    let finishNew!: (pages: string[]) => void;
    const oldRequest = new Promise<string[]>((resolve) => { finishOld = resolve; });
    const newRequest = new Promise<string[]>((resolve) => { finishNew = resolve; });
    let pages: string[] = [];
    let selected = 'lp-user-choice';
    const apply = (arrived: string[]) => { pages = arrived; selected = choosePageSource(selected, arrived); };
    const cancelOld = loadPageSources(() => oldRequest, apply, () => { throw new Error('unexpected failure'); });
    cancelOld();
    loadPageSources(() => newRequest, apply, () => { throw new Error('unexpected failure'); });
    finishNew(['pg-new']);
    await newRequest;
    finishOld([]);
    await oldRequest;
    expect(pages).toEqual(['pg-new']);
    expect(selected).toBe('lp-user-choice');
  });

  it('ignores a failed request after unmount but reports the current failure', async () => {
    let rejectOld!: (reason: Error) => void;
    let rejectNew!: (reason: Error) => void;
    const oldRequest = new Promise<string[]>((_, reject) => { rejectOld = reject; });
    const newRequest = new Promise<string[]>((_, reject) => { rejectNew = reject; });
    let failures = 0;
    const cancel = loadPageSources(() => oldRequest, () => {}, () => { failures += 1; });
    cancel();
    loadPageSources(() => newRequest, () => {}, () => { failures += 1; });
    rejectOld(new Error('old'));
    rejectNew(new Error('new'));
    await Promise.allSettled([oldRequest, newRequest]);
    await Promise.resolve();
    expect(failures).toBe(1);
  });
});
