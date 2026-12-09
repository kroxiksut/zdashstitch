import type { PortableSourceEntry } from './PortableSourceSelect.svelte';

type SourceListResult =
  | { status: 'ready'; entries: PortableSourceEntry[] }
  | { status: 'failed' | 'superseded' };

export class ReviewSourceList {
  private request: AbortController | null = null;

  cancel(): void {
    this.request?.abort();
    this.request = null;
  }

  async load(id: string, revision: number, fetcher: typeof fetch = fetch): Promise<SourceListResult> {
    this.cancel();
    const request = new AbortController();
    this.request = request;
    try {
      const response = await fetcher(`/api/drafts/${encodeURIComponent(id)}/portable-sources?${new URLSearchParams({ revision: String(revision) })}`, { signal: request.signal });
      if (!response.ok) return { status: request.signal.aborted ? 'superseded' : 'failed' };
      const entries: unknown = await response.json();
      if (request.signal.aborted) return { status: 'superseded' };
      return Array.isArray(entries) ? { status: 'ready', entries } : { status: 'failed' };
    } catch {
      return { status: request.signal.aborted ? 'superseded' : 'failed' };
    } finally {
      if (this.request === request) this.request = null;
    }
  }
}
