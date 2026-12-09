import { describe, expect, it } from 'vitest';
import { ReviewSourceList } from './review-source-list';

const source = { page_index: 0, widget_index: 1, field_index: 0, role: 'nodes', slot: 'node-1',
  page_name: 'Overview', widget_name: 'Card', field_name: null, metric_name: 'Memory', source_key: null };

describe('binding source list requests', () => {
  it('retries the same revision after a failed request and keeps the returned addresses', async () => {
    const list = new ReviewSourceList();
    let attempts = 0;
    const fetcher: typeof fetch = async (input) => {
      expect(String(input)).toBe('/api/drafts/db-test/portable-sources?revision=7');
      return ++attempts === 1 ? Response.json({}, { status: 503 }) : Response.json([source]);
    };
    expect(await list.load('db-test', 7, fetcher)).toEqual({ status: 'failed' });
    expect(await list.load('db-test', 7, fetcher)).toEqual({ status: 'ready', entries: [source] });
  });

  it('aborts an old scope and ignores a delayed reply even when fetch does not stop', async () => {
    const list = new ReviewSourceList();
    let finish = (_response: Response) => {};
    const delayed = new Promise<Response>((resolve) => { finish = resolve; });
    let oldSignal: AbortSignal | undefined;
    const old = list.load('db-test', 7, async (_input, init) => {
      oldSignal = init?.signal ?? undefined;
      return delayed;
    });
    list.cancel();
    expect(oldSignal?.aborted).toBe(true);
    const next = { ...source, slot: 'node-2' };
    expect(await list.load('db-other', 8, async () => Response.json([next]))).toEqual({ status: 'ready', entries: [next] });
    finish(Response.json([source]));
    expect(await old).toEqual({ status: 'superseded' });
  });
});
