import { failureOf, type CommandFailure } from '../connections/client';
import type { ImportPreview, ServerClient, ServerDashboardList } from '../workcopy/client';
import { pageCount, SERVER_PAGE_SIZE } from '../workcopy/server';

/** The current result page and explicit destination of a portable append operation. */
export class TargetPicker {
  searchInput = $state('');
  page = $state(1);
  pages = $state(1);
  list = $state<ServerDashboardList | null>(null);
  rows = $derived(this.list?.rows.filter((row) => row.owner === 'me' && row.access === 'private') ?? []);
  selectedId = $state('');
  preview = $state<ImportPreview | null>(null);
  loading = $state<'list' | 'preview' | null>(null);
  failure = $state<CommandFailure | null>(null);

  #request: AbortController | null = null;
  #search = '';

  constructor(readonly server: Pick<ServerClient, 'list' | 'preview'>) {}

  reset(): void {
    this.#request?.abort();
    this.#request = null;
    this.searchInput = '';
    this.#search = '';
    this.page = 1;
    this.pages = 1;
    this.list = null;
    this.selectedId = '';
    this.preview = null;
    this.loading = null;
    this.failure = null;
  }

  applySearch(connectionId: string): Promise<void> {
    this.#search = this.searchInput.trim();
    this.pages = 1;
    return this.load(connectionId, 1);
  }

  async load(connectionId: string, page = this.page): Promise<void> {
    this.page = page;
    this.list = null;
    this.selectedId = '';
    this.preview = null;
    await this.#read('list', async (signal) => {
      const list = await this.server.list(connectionId, {
        search: this.#search, access: 'mine', offset: (page - 1) * SERVER_PAGE_SIZE, limit: SERVER_PAGE_SIZE
      }, signal);
      if (signal.aborted) return;
      this.list = list;
      // Keep Previous available if records disappeared between page requests.
      this.pages = Math.max(page, pageCount(list));
    });
  }

  async select(connectionId: string, dashboardId: string): Promise<void> {
    if (!this.list || (dashboardId && !this.rows.some((row) => row.dashboardid === dashboardId))) return;
    this.selectedId = dashboardId;
    this.preview = null;
    await this.#read('preview', async (signal) => {
      if (!dashboardId) return;
      const preview = await this.server.preview(connectionId, dashboardId, signal);
      if (!signal.aborted && preview.dashboardid === dashboardId) this.preview = preview;
    });
  }

  async #read(kind: 'list' | 'preview', read: (signal: AbortSignal) => Promise<void>): Promise<void> {
    this.#request?.abort();
    const request = new AbortController();
    this.#request = request;
    this.loading = kind;
    this.failure = null;
    try {
      await read(request.signal);
    } catch (error) {
      if (!request.signal.aborted) this.failure = failureOf(error);
    } finally {
      if (!request.signal.aborted) this.loading = null;
    }
  }
}
