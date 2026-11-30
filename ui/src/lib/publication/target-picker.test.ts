import { describe, expect, it, vi } from 'vitest';
import type { ImportPreview, ServerClient, ServerDashboardList, ServerDashboardRow } from '../workcopy/client';
import { TargetPicker } from './target-picker.svelte';

function row(dashboardid: string, access: ServerDashboardRow['access'] = 'private', owner: ServerDashboardRow['owner'] = 'me'): ServerDashboardRow {
  return { dashboardid, name: `Synthetic ${dashboardid}`, owner, access, page_count: 0, widget_count: 0, editable_widget_count: 0, existing_copies: [] };
}

function list(rows: ServerDashboardRow[], total = rows.length, offset = 0): ServerDashboardList {
  return { rows, total, counts: { all: total, mine: total, shared: 0 }, offset, limit: 50, truncated: false, empty_reason: null, existing_copies_known: true };
}

function preview(dashboardid: string): ImportPreview {
  return {
    ...row(dashboardid), pages: [], properties: { display_period: 30, auto_start: true },
    dependencies: { hosts: 0, host_patterns: 0, items: 0, item_patterns: 0, graphs: 0, widget_references: 0, unknown: 0 },
    unknown_widget_types: [], unknown_field_count: 0
  };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((complete) => { resolve = complete; });
  return { promise, resolve };
}

describe('portable publication target picker', () => {
  it('pages through mine results even when the first page has no eligible target', async () => {
    const shared = Array.from({ length: 50 }, (_, index) => row(String(index + 1), 'shared'));
    const readList = vi.fn<ServerClient['list']>()
      .mockResolvedValueOnce(list(shared, 52))
      .mockResolvedValueOnce(list([row('51'), row('52', 'private', 'other')], 52, 50))
      .mockResolvedValueOnce(list(shared, 52));
    const readPreview = vi.fn<ServerClient['preview']>().mockResolvedValue(preview('51'));
    const picker = new TargetPicker({ list: readList, preview: readPreview });

    await picker.load('connection');
    expect(picker.rows).toEqual([]);
    expect(picker.pages).toBe(2);
    await picker.load('connection', 2);
    expect(picker.rows.map((entry) => entry.dashboardid)).toEqual(['51']);
    await picker.select('connection', '50');
    await picker.select('connection', '52');
    expect(readPreview).not.toHaveBeenCalled();
    await picker.select('connection', '51');
    expect(picker.preview?.dashboardid).toBe('51');

    await picker.load('connection', 1);
    expect(picker.selectedId).toBe('');
    expect(picker.preview).toBeNull();
    expect(readList.mock.calls.map(([, query]) => query)).toEqual([0, 50, 0].map((offset) => (
      { search: '', access: 'mine', offset, limit: 50 }
    )));
  });

  it('starts a changed search on page one and keeps the applied search when paging', async () => {
    const readList = vi.fn<ServerClient['list']>()
      .mockResolvedValueOnce(list([row('51')], 51, 50))
      .mockResolvedValueOnce(list([row('61')], 51))
      .mockResolvedValueOnce(list([row('62')], 51, 50));
    const picker = new TargetPicker({ list: readList, preview: async () => preview('51') });
    await picker.load('connection', 2);
    await picker.select('connection', '51');

    picker.searchInput = '  Pilot  ';
    const searching = picker.applySearch('connection');
    expect(picker.page).toBe(1);
    expect(picker.rows).toEqual([]);
    expect(picker.selectedId).toBe('');
    expect(picker.preview).toBeNull();
    await searching;
    expect(picker.rows.map((entry) => entry.dashboardid)).toEqual(['61']);

    picker.searchInput = 'Unsubmitted text';
    await picker.load('connection', 2);
    expect(readList.mock.calls.slice(1).map(([, query]) => query)).toEqual([0, 50].map((offset) => (
      { search: 'Pilot', access: 'mine', offset, limit: 50 }
    )));
    expect(picker.rows.map((entry) => entry.dashboardid)).toEqual(['62']);
  });

  it('ignores superseded list and preview responses', async () => {
    const previousList = deferred<ServerDashboardList>();
    const previousPreview = deferred<ImportPreview>();
    const readList = vi.fn<ServerClient['list']>()
      .mockReturnValueOnce(previousList.promise)
      .mockResolvedValueOnce(list([row('21')], 52))
      .mockResolvedValueOnce(list([row('71')], 52, 50));
    const readPreview = vi.fn<ServerClient['preview']>().mockReturnValue(previousPreview.promise);
    const picker = new TargetPicker({ list: readList, preview: readPreview });
    const opening = picker.load('connection');
    picker.searchInput = 'Pilot';
    await picker.applySearch('connection');
    expect(readList.mock.calls[0][2]?.aborted).toBe(true);
    previousList.resolve(list([row('1')]));
    await opening;
    expect(picker.rows.map((entry) => entry.dashboardid)).toEqual(['21']);

    const selecting = picker.select('connection', '21');
    await picker.load('connection', 2);
    expect(readPreview.mock.calls[0][2]?.aborted).toBe(true);
    previousPreview.resolve(preview('21'));
    await selecting;
    expect(picker.rows.map((entry) => entry.dashboardid)).toEqual(['71']);
    expect(picker.selectedId).toBe('');
    expect(picker.preview).toBeNull();
  });

  it('forgets query and result data when the publication context resets', async () => {
    const previousList = deferred<ServerDashboardList>();
    const readList = vi.fn<ServerClient['list']>()
      .mockReturnValueOnce(previousList.promise)
      .mockResolvedValueOnce(list([row('81')]));
    const picker = new TargetPicker({ list: readList, preview: async () => preview('81') });
    picker.searchInput = 'Pilot';
    const searching = picker.applySearch('connection');
    picker.reset();
    expect(picker.searchInput).toBe('');
    expect(picker.loading).toBeNull();
    await picker.load('other');
    expect(readList.mock.calls[1].slice(0, 2)).toEqual(['other', { search: '', access: 'mine', offset: 0, limit: 50 }]);
    previousList.resolve(list([row('21')]));
    await searching;
    expect(picker.rows.map((entry) => entry.dashboardid)).toEqual(['81']);
  });
});
