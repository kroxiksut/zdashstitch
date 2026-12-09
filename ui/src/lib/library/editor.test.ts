import { render } from 'svelte/server';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { EditorHistory } from './editor-history';
import { EditorAutosave } from './editor-autosave';
import { automaticLayoutPreview, firstFree, mixedLayoutPreview, pointerBox, repeatedItemLayoutPreview, resizeAutomaticRepeat, validBox } from './editor-geometry';
import { PageEditingSession, type EditorAccess } from './editor-session';
import { ApiFailure } from '../api';
import EditorCanvas from './EditorCanvas.svelte';
import { createI18n } from '../i18n';
import type { CatalogMetric, NewOfflinePage } from './client';

afterEach(() => vi.useRealTimers());

describe('local draft history', () => {
  it('restores complete objects with stable IDs and clears redo after a new command', () => {
    const history = new EditorHistory({ widgets: [{ id: 'stable', source: 'first' }] });
    history.commit({ widgets: [] }, 'delete');
    expect(history.undo()).toEqual({ widgets: [{ id: 'stable', source: 'first' }] });
    expect(history.redoAction).toBe('delete');
    history.commit({ widgets: [{ id: 'stable', source: 'second' }] }, 'source');
    expect(history.redo()).toBeNull();
    expect(history.undo()).toEqual({ widgets: [{ id: 'stable', source: 'first' }] });
  });
  it('keeps 200 steps, reports truncation and starts empty after reopen', () => {
    const history = new EditorHistory(0);
    for (let value = 1; value <= 205; value++) history.commit(value, 'step');
    expect(history.truncated).toBe(true);
    let oldest = 205;
    for (let count = 0; count < 200; count++) oldest = history.undo() ?? -1;
    expect(oldest).toBe(5); expect(history.undo()).toBeNull();
    const reopened = new EditorHistory(205);
    expect(reopened.undoAction).toBeNull(); expect(reopened.redoAction).toBeNull();
  });
  it('does not add steps for save/zoom or mutate caller snapshots', () => {
    const original = { x: 1 }; const history = new EditorHistory(original);
    original.x = 9;
    expect(history.commit({ x: 1 }, 'save')).toBe(false);
    history.commit({ x: 2 }, 'move');
    const undone = history.undo(); if (undone) undone.x = 20;
    expect(history.redo()).toEqual({ x: 2 });
  });
});

function autosaveFixture(save?: () => Promise<void>, retryable = true) {
  let dirty = true;
  const saved = vi.fn(async () => { if (save) await save(); dirty = false; });
  const failed = vi.fn();
  const controller = new EditorAutosave({ dirty: () => dirty, save: saved, retryable: () => retryable, failed });
  return { controller, saved, failed, setDirty: (value: boolean) => { dirty = value; } };
}

describe('serial autosave deadlines', () => {
  it('resumes after a user fixes a non-retryable error following an earlier transient failure', async () => {
    vi.useFakeTimers();
    let dirty = true;
    const saved = vi.fn()
      .mockRejectedValueOnce(new Error('network'))
      .mockRejectedValueOnce(new Error('conflict'))
      .mockImplementation(async () => { dirty = false; });
    const failed = vi.fn();
    const controller = new EditorAutosave({ dirty: () => dirty, save: saved,
      retryable: (error) => error instanceof Error && error.message === 'network', failed });
    controller.changed();
    await vi.advanceTimersByTimeAsync(2_000);
    expect(saved).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(saved).toHaveBeenCalledTimes(2);
    expect(failed.mock.calls[1]?.[1]).toBeNull();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(saved).toHaveBeenCalledTimes(2);
    controller.changed();
    await vi.advanceTimersByTimeAsync(2_000);
    expect(saved).toHaveBeenCalledTimes(3);
    controller.dispose();
  });
  it('saves after 2 seconds idle', async () => {
    vi.useFakeTimers(); const { controller, saved } = autosaveFixture();
    controller.changed(); await vi.advanceTimersByTimeAsync(1_999); expect(saved).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1); expect(saved).toHaveBeenCalledTimes(1); controller.dispose();
  });
  it('saves by 30 seconds under continuous editing', async () => {
    vi.useFakeTimers(); const { controller, saved } = autosaveFixture();
    controller.changed();
    for (let second = 1; second < 30; second++) { await vi.advanceTimersByTimeAsync(1_000); controller.changed(); }
    expect(saved).not.toHaveBeenCalled(); await vi.advanceTimersByTimeAsync(1_000);
    expect(saved).toHaveBeenCalledTimes(1); controller.dispose();
  });
  it('uses the configured 60-second ceiling and keeps manual save when disabled', async () => {
    vi.useFakeTimers(); const { controller, saved, setDirty } = autosaveFixture();
    controller.setMaxInterval(60); controller.changed();
    for (let second = 1; second < 60; second++) { await vi.advanceTimersByTimeAsync(1_000); controller.changed(); }
    expect(saved).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1_000); expect(saved).toHaveBeenCalledTimes(1);
    setDirty(true); controller.setEnabled(false); controller.changed();
    await vi.advanceTimersByTimeAsync(120_000); expect(saved).toHaveBeenCalledTimes(1);
    await controller.flush(); expect(saved).toHaveBeenCalledTimes(2); controller.dispose();
  });
  it('retries write failures after 5, 15 and 60 seconds, without a tight loop', async () => {
    vi.useFakeTimers(); const { controller, saved, failed } = autosaveFixture(async () => { throw new Error('disk'); });
    controller.changed(); await vi.advanceTimersByTimeAsync(2_000); expect(saved).toHaveBeenCalledTimes(1);
    expect(failed.mock.calls[0]?.[1]).toBe(5);
    await vi.advanceTimersByTimeAsync(5_000); expect(saved).toHaveBeenCalledTimes(2);
    expect(failed.mock.calls[1]?.[1]).toBe(15);
    await vi.advanceTimersByTimeAsync(15_000); expect(saved).toHaveBeenCalledTimes(3);
    expect(failed.mock.calls[2]?.[1]).toBe(60);
    await vi.advanceTimersByTimeAsync(59_999); expect(saved).toHaveBeenCalledTimes(3);
    await vi.advanceTimersByTimeAsync(1); expect(saved).toHaveBeenCalledTimes(4); controller.dispose();
  });
  it('stops automatic retries after a conflict and leaves explicit retry available', async () => {
    vi.useFakeTimers(); const { controller, saved } = autosaveFixture(async () => { throw new Error('conflict'); }, false);
    controller.changed(); await vi.advanceTimersByTimeAsync(2_000); await vi.advanceTimersByTimeAsync(120_000);
    expect(saved).toHaveBeenCalledTimes(1); await controller.flush(); expect(saved).toHaveBeenCalledTimes(2); controller.dispose();
  });
  it('shares an in-flight save and cancels timers on close or session disable', async () => {
    vi.useFakeTimers(); let finish = (): void => {};
    const { controller, saved, setDirty } = autosaveFixture(() => new Promise<void>((resolve) => { finish = resolve; }));
    const first = controller.flush(); const second = controller.flush(); expect(first).toBe(second); expect(saved).toHaveBeenCalledTimes(1);
    finish(); await first; setDirty(true); controller.setEnabled(false); controller.changed();
    await vi.advanceTimersByTimeAsync(40_000); expect(saved).toHaveBeenCalledTimes(1);
    controller.setEnabled(true); controller.dispose(); await vi.advanceTimersByTimeAsync(40_000); expect(saved).toHaveBeenCalledTimes(1);
  });
  it('resumes after undo returns to the saved checkpoint during retry backoff', async () => {
    vi.useFakeTimers(); let fail = true;
    const fixture = autosaveFixture(async () => { if (fail) throw new Error('disk'); });
    fixture.controller.changed(); await vi.advanceTimersByTimeAsync(2_000);
    fixture.setDirty(false); fixture.controller.changed(); await vi.advanceTimersByTimeAsync(10_000);
    fail = false; fixture.setDirty(true); fixture.controller.changed(); await vi.advanceTimersByTimeAsync(2_000);
    expect(fixture.saved).toHaveBeenCalledTimes(2); fixture.controller.dispose();
  });
});

describe('explicit grid edits', () => {
  const widgets: NewOfflinePage['widgets'] = [
    { kind: 'graph', widget_id: 'fixed-widget', title: 'Fixed', metrics: [], layout: { mode: 'fixed', x: 0, y: 0, w: 36, h: 5 } },
    { kind: 'graph', widget_id: 'auto-widget', title: 'Automatic', metrics: [], layout: { mode: 'auto', w: 36, h: 5 } }
  ];
  it('reserves fixed boxes first and previews automatic placement in page order', () => {
    const graph = (w: number, h: number): NewOfflinePage['widgets'][number] => ({ kind: 'graph', title: 'Graph', metrics: [], layout: { mode: 'auto', w, h } });
    const inputs: NewOfflinePage['widgets'] = [graph(28, 16), graph(28, 16), graph(40, 16),
      { ...graph(44, 48), layout: { mode: 'fixed', x: 0, y: 0, w: 44, h: 48 } },
      { ...graph(1, 1), layout: { mode: 'fixed', x: 71, y: 63, w: 1, h: 1 } }];
    expect(automaticLayoutPreview(inputs)).toEqual([
      { mode: 'fixed', x: 44, y: 0, w: 28, h: 16 },
      { mode: 'fixed', x: 44, y: 16, w: 28, h: 16 },
      { mode: 'fixed', x: 0, y: 48, w: 40, h: 16 }, null, null
    ]);
    expect(inputs[0].layout?.mode).toBe('auto');
    expect(automaticLayoutPreview([graph(73, 1)])).toBeNull();
    expect(automaticLayoutPreview([graph(1.5, 1)])).toBeNull();
    expect(automaticLayoutPreview([
      { ...graph(2, 2), layout: { mode: 'fixed', x: 0, y: 0, w: 2, h: 2 } },
      { ...graph(2, 2), layout: { mode: 'fixed', x: 1, y: 1, w: 2, h: 2 } }, graph(1, 1)
    ])).toBeNull();
    expect(automaticLayoutPreview([{ ...graph(72, 64), layout: { mode: 'fixed', x: 0, y: 0, w: 72, h: 64 } }, graph(1, 1)])).toBeNull();
    expect(automaticLayoutPreview([{ kind: 'item_value', title: 'Repeat', metric: { catalog_id: 'c', metric_id: 'm' }, hosts: { role: 'r', selection: 'all' }, expansion: 'widget_per_host' }])).toBeNull();
    expect(automaticLayoutPreview([{ kind: 'preserved', widget_id: 'unknown' }])).toBeNull();
  });
  it('places only the chosen widget in the first free box without shifting neighbours', () => {
    expect(firstFree(widgets, 1)).toEqual({ mode: 'fixed', x: 36, y: 0, w: 36, h: 5 });
    expect(widgets[1].layout?.mode).toBe('auto'); expect(widgets[0].layout).toMatchObject({ x: 0, y: 0 });
  });
  it('rejects overlap, fractions and bounds and never assigns one fixed box to a repeat', () => {
    for (const box of [{ x: 35, y: 0, w: 36, h: 5 }, { x: .5, y: 5, w: 12, h: 5 }, { x: 71, y: 63, w: 2, h: 2 }]) {
      expect(validBox({ mode: 'fixed', ...box }, widgets, 1)).toBe(false);
    }
    expect(firstFree([{ kind: 'item_value', title: 'Repeat', metric: { catalog_id: 'catalog', metric_id: 'metric' }, hosts: { role: 'workers', selection: 'all' }, expansion: 'widget_per_host', layout: { mode: 'auto', w: 12, h: 5 } }], 0)).toBeNull();
  });
  it('computes pointer previews in grid cells at different zoom levels without mutating the model', () => {
    const original = { mode: 'fixed' as const, x: 4, y: 7, w: 12, h: 5 };
    const full = pointerBox(original, 24, 67.2, 12, 33.6, false);
    expect(full).toEqual({ ...original, x: 6, y: 9 });
    expect(pointerBox(original, 12, 33.6, 6, 16.8, false)).toEqual(full);
    expect(pointerBox(original, 24, 33.6, 12, 33.6, true)).toEqual({ ...original, w: 14, h: 6 });
    const outside = pointerBox(original, -120, 0, 12, 33.6, false);
    expect(validBox(outside, widgets, 1)).toBe(false);
    expect(original).toEqual({ mode: 'fixed', x: 4, y: 7, w: 12, h: 5 });
  });
  it('renders actual geometry and named keyboard controls in both languages', () => {
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const showGrid = locale === 'en';
      const { body } = render(EditorCanvas, { props: { i18n, widgets, showGrid, defaultZoom: 'actual_size', titles: ['Fixed', 'Automatic'], onchange: () => {}, onremove: () => {}, onduplicate: () => {} } });
      expect(body).toContain(i18n.t('offline_editor.widget_box', { widget: 'Fixed', x: 0, y: 0, w: 36, h: 5 }));
      expect(body).toContain('width: 50%'); expect(body).toContain(i18n.t('offline_editor.place'));
      expect(body).toContain(`Automatic · ${i18n.t('offline_editor.auto_preview')}`);
      expect(body).toContain('preview-graph-placeholder');
      expect(/class="[^"]*\bshow-grid\b/u.test(body)).toBe(showGrid);
      expect(body).not.toContain('offline_editor.');
    }
  });
  it('explains why automatic positions are hidden when a page contains a repeat', () => {
    const repeat: NewOfflinePage['widgets'][number] = { kind: 'item_value', widget_id: 'repeat', title: 'Repeat', metric: { catalog_id: 'c', metric_id: 'm' }, hosts: { role: 'r', selection: 'all' }, expansion: 'widget_per_host', layout: { mode: 'auto', w: 12, h: 5 } };
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const { body } = render(EditorCanvas, { props: { i18n, widgets: [...widgets, repeat], titles: ['Fixed', 'Automatic', 'Repeat'], onchange: () => {}, onremove: () => {}, onduplicate: () => {} } });
      expect(body).toContain(i18n.t('offline_editor.auto_preview_unavailable'));
      expect(body).not.toContain(`Automatic · ${i18n.t('offline_editor.auto_preview')}`);
    }
  });
  it('does not draw a fixed-layout repeated widget as one actual card', () => {
    const repeat: NewOfflinePage['widgets'][number] = { kind: 'item_value', widget_id: 'repeat', title: 'Repeat', metric: { catalog_id: 'c', metric_id: 'm' }, hosts: { role: 'r', selection: 'all' }, expansion: 'widget_per_host', layout: { mode: 'fixed', x: 0, y: 0, w: 12, h: 5 } };
    const i18n = createI18n('en');
    const { body } = render(EditorCanvas, { props: { i18n, widgets: [repeat], titles: ['Repeat'], selectedIds: ['repeat'], onchange: () => {}, onremove: () => {}, onduplicate: () => {} } });
    expect(body).toContain(i18n.t('offline_editor.auto_preview_unavailable'));
    expect(body).toContain(i18n.t('offline_editor.repeat_auto'));
    expect(body).not.toContain(i18n.t('offline_editor.widget_box', { widget: 'Repeat', x: 0, y: 0, w: 12, h: 5 }));
    expect(body).not.toContain(i18n.t('offline_editor.geometry_for', { widget: 'Repeat' }));
  });
  it('lists only valid logical places of a repeated card in their saved order', () => {
    const repeat: NewOfflinePage['widgets'][number] = { kind: 'item_value', widget_id: 'repeat', title: 'Repeat', metric: { catalog_id: 'c', metric_id: 'm' }, hosts: { role: 'r', selection: 'all' }, expansion: 'widget_per_host', layout: { mode: 'auto', w: 12, h: 5 } };
    const i18n = createI18n('en');
    const view = (widget: NewOfflinePage['widgets'][number]) => render(EditorCanvas, { props: { i18n, widgets: [widget], roles: { r: { cardinality: 'many', slots: ['second', 'first'] } }, titles: ['Repeat'], onchange: () => {}, onremove: () => {}, onduplicate: () => {} } }).body;
    const body = view(repeat);
    expect(body).toContain(i18n.t('offline_editor.repeat_slots'));
    expect(body.indexOf('<bdi>second</bdi>')).toBeLessThan(body.indexOf('<bdi>first</bdi>'));
    expect(view({ ...repeat, hosts: { role: 'r', selection: 'slot', slot_id: 'missing' } })).not.toContain(i18n.t('offline_editor.repeat_slots'));
  });

  const repeatedItem = {
    kind: 'item_value', widget_id: 'repeat', title: 'Repeat', metric: { catalog_id: 'c', metric_id: 'm' },
    hosts: { role: 'r', selection: 'all' }, expansion: 'widget_per_host', layout: { mode: 'auto', w: 12, h: 4 }
  } as const;
  const dashboard = { pages: [{ id: 'page', name: 'Metrics', widgets: [] }] };
  const metric: CatalogMetric = { id: 'm', name: 'Metric', value_type: 'numeric_unsigned', origin: 'template_item', units: 'B' };
  const graphMetric: CatalogMetric = { ...metric, id: 'rate', name: 'Rate', value_type: 'numeric_float', units: '' };
  const mixedMetrics = { c: [metric, graphMetric] };
  const series = { catalog_id: 'c', metric_id: 'rate', hosts: { role: 'r', selection: 'all' } } as const;
  const mixedGraph = {
    kind: 'graph', widget_id: 'graph', title: 'Graph', metrics: [series], layout: { mode: 'auto', w: 18, h: 4 }
  } satisfies NewOfflinePage['widgets'][number];

  it.each([
    [2, { mode: 'auto', w: 18, h: 4 }, [12, 4], [[18, 0], [30, 0]]],
    [2, { mode: 'auto', w: 22, h: 5 }, [14, 4], [[22, 0], [36, 0]]],
    [3, { mode: 'fixed', x: 0, y: 0, w: 30, h: 6 }, [16, 6], [[30, 0], [46, 0], [0, 6]]],
    [3, { mode: 'fixed', x: 18, y: 0, w: 36, h: 6 }, [18, 4], [[0, 0], [54, 0], [0, 4]]]
  ] as const)('previews a graph and %i separately labelled card positions', (count, layout, [w, h], coordinates) => {
    const slots = ['slot-z', 'slot-a', 'slot-m'].slice(0, count);
    const roles = { r: { cardinality: 'many' as const, slots } };
    const graph = {
      ...mixedGraph,
      layout,
      metrics: count === 2 ? [series] : slots.slice(0, 2).map((slot_id) => ({
        ...series, hosts: { role: 'r', selection: 'slot' as const, slot_id }
      }))
    };
    const widgets = [graph, { ...repeatedItem, layout: { mode: 'auto' as const, w, h } }];
    const graphBox = layout.mode === 'fixed' ? layout : { ...layout, mode: 'fixed' as const, x: 0, y: 0 };
    const original = structuredClone(widgets);
    const mixedPreview = mixedLayoutPreview(dashboard, widgets, roles, mixedMetrics);
    expect(mixedPreview).toEqual({
      graph: graphBox,
      cards: coordinates.map(([x, y], index) => ({ slot: slots[index], box: { mode: 'fixed', x, y, w, h } }))
    });
    expect(widgets).toEqual(original);
    expect(repeatedItemLayoutPreview(dashboard, widgets, roles, mixedMetrics)).toBeNull();
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const { body } = render(EditorCanvas, { props: {
        i18n, widgets, roles, catalogs: mixedMetrics, mixedPreview, titles: ['Graph', 'Repeat'],
        onchange: () => {}, onremove: () => {}, onduplicate: () => {}
      } });
      expect(body).toContain(i18n.t('offline_editor.mixed_layout_preview'));
      expect(body).not.toContain(i18n.t('offline_editor.auto_preview_unavailable'));
      expect(body.match(/preview-graph-placeholder/g)).toHaveLength(1);
      expect(body).toContain('graph-datasets');
      expect(body).toContain('Rate');
      expect(body).toContain(i18n.t('offline_editor.preview_local_help'));
      const graphLabel = i18n.t('offline_editor.widget_box', { widget: 'Graph', ...graphBox });
      expect(body).toContain(graphLabel);
      let previous = body.indexOf(graphLabel);
      slots.forEach((slot, index) => {
        const [x, y] = coordinates[index];
        const label = i18n.t('offline_editor.widget_box', {
          widget: `Repeat · ${i18n.t('offline_editor.repeat_preview_slot', { slot })}`, x, y, w, h
        });
        const position = body.indexOf(label);
        expect(position).toBeGreaterThan(previous);
        expect(body).not.toContain(`Graph · ${i18n.t('offline_editor.repeat_preview_slot', { slot })}`);
        previous = position;
      });
    }
  });

  it('only previews the supported composition and leaves unsuitable drafts unplaced', () => {
    const roles = { r: { cardinality: 'many' as const, slots: ['slot-z', 'slot-a'] } };
    const widgets = [mixedGraph, repeatedItem];
    const unavailable: ReadonlyArray<readonly NewOfflinePage['widgets'][number][]> = [
      [repeatedItem, mixedGraph],
      [{ ...mixedGraph, layout: { mode: 'fixed', x: 60, y: 0, w: 18, h: 4 } }, repeatedItem],
      [{ ...mixedGraph, layout: { mode: 'auto', w: 73, h: 5 } }, repeatedItem],
      [mixedGraph, { ...repeatedItem, layout: { mode: 'auto', w: 12, h: 65 } }],
      [mixedGraph, { ...repeatedItem, layout: { mode: 'fixed', x: 18, y: 0, w: 12, h: 4 } }],
      [mixedGraph, { ...repeatedItem, expansion: 'single' }],
      [{ ...mixedGraph, metrics: [{ ...series, hosts: { role: 'r', selection: 'slot', slot_id: 'missing' } }] }, repeatedItem],
      [{ ...mixedGraph, metrics: [series, series] }, repeatedItem],
      [mixedGraph, repeatedItem, repeatedItem]
    ];
    for (const input of unavailable) expect(mixedLayoutPreview(dashboard, input, roles, mixedMetrics)).toBeNull();
    expect(mixedLayoutPreview(dashboard, widgets, { r: { ...roles.r, slots: [...roles.r.slots, 'slot-c'] } }, mixedMetrics)).toBeNull();
    expect(mixedLayoutPreview(dashboard, widgets, roles, { c: [metric, { ...graphMetric, origin: 'discovered_item' }] })).toBeNull();
    expect(mixedLayoutPreview(dashboard, widgets, roles, { c: [metric, { ...graphMetric, value_type: 'text' }] })).toBeNull();
    expect(mixedLayoutPreview(dashboard, widgets, roles, { c: [graphMetric] })).toBeNull();
    expect(mixedLayoutPreview(undefined, widgets, roles, mixedMetrics)).toBeNull();
    expect(mixedLayoutPreview({ ...dashboard, pages: [...dashboard.pages, { id: 'second', name: 'Other', widgets: [] }] }, widgets, roles, mixedMetrics)).toBeNull();
    expect(mixedLayoutPreview({ ...dashboard, rotation: { auto_start: true, display_period: 60 } }, widgets, roles, mixedMetrics)).toBeNull();
    const invalidWidgets: NewOfflinePage['widgets'] = [{ ...mixedGraph, layout: { mode: 'auto', w: 72, h: 64 } }, repeatedItem];
    expect(mixedLayoutPreview(dashboard, invalidWidgets, roles, mixedMetrics)).toBeNull();
    const i18n = createI18n('en');
    const { body } = render(EditorCanvas, { props: {
      i18n, widgets: invalidWidgets, roles, titles: ['Graph', 'Repeat'],
      mixedPreview: mixedLayoutPreview(dashboard, invalidWidgets, roles, mixedMetrics),
      onchange: () => {}, onremove: () => {}, onduplicate: () => {}
    } });
    expect(body).toContain(i18n.t('offline_editor.auto_preview_unavailable'));
    expect(body).not.toContain('preview-graph-placeholder');
  });

  it('previews two to four slots of the same discovered metric', () => {
    const graph = { ...mixedGraph, metrics: [{ ...series, metric_id: metric.id }] };
    const metrics = { c: [{ ...metric, origin: 'lld_prototype' as const }] };
    const widgets = [graph, repeatedItem];
    for (const count of [2, 3, 4]) {
      const slots = Array.from({ length: count }, (_, index) => `host-${index}`);
      const roles = { r: { cardinality: 'many' as const, slots } };
      expect(mixedLayoutPreview(dashboard, widgets, roles, metrics)?.cards.map((card) => card.slot)).toEqual(slots);
      expect(mixedLayoutPreview(dashboard, [mixedGraph, repeatedItem], roles, metrics)).toBeNull();
      expect(repeatedItemLayoutPreview(dashboard, [repeatedItem], roles, metrics)).toBeNull();
    }
    const roles = { r: { cardinality: 'many' as const, slots: ['a', 'b', 'c', 'd', 'e'] } };
    expect(mixedLayoutPreview(dashboard, widgets, roles, metrics)).toBeNull();
  });

  it.each(Array.from({ length: 15 }, (_, index) => index + 2))('previews %i cards when both graph rows share the first two logical places', (count) => {
    const slots = Array.from({ length: count }, (_, index) => `slot-${count - index}`);
    const roles = { r: { cardinality: 'many' as const, slots } };
    const shared = { ...series, metric_id: 'm' };
    const inSlot = (slot_id: string, metric_id = 'm') => ({
      ...shared, metric_id, hosts: { role: 'r', selection: 'slot' as const, slot_id }
    });
    const graph = {
      ...mixedGraph,
      layout: { mode: 'auto' as const, w: 36, h: 5 },
      metrics: count === 2 ? [shared] : [inSlot(slots[0]), inSlot(slots[1])]
    };
    const card = { ...repeatedItem, layout: { mode: 'auto' as const, w: 12, h: 5 } };
    const widgets = [graph, card];
    const mixedPreview = mixedLayoutPreview(dashboard, widgets, roles, mixedMetrics);
    expect(mixedPreview?.cards.map(({ slot }) => slot)).toEqual(slots);
    const origins = [
      [36, 0], [48, 0], [60, 0],
      [0, 5], [12, 5], [24, 5], [36, 5], [48, 5], [60, 5],
      [0, 10], [12, 10], [24, 10], [36, 10], [48, 10], [60, 10],
      [0, 15]
    ];
    expect(mixedPreview?.cards.map(({ box }) => [box.x, box.y])).toEqual(origins.slice(0, count));
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const { body } = render(EditorCanvas, { props: {
        i18n, widgets, roles, mixedPreview, titles: ['Memory graph', 'Memory card'],
        onchange: () => {}, onremove: () => {}, onduplicate: () => {}
      } });
      expect(body).toContain(i18n.t('offline_editor.mixed_layout_preview'));
      expect(body.match(/preview-graph-placeholder/g)).toHaveLength(1);
      let previous = -1;
      for (const [index, slot] of slots.entries()) {
        const label = i18n.t('offline_editor.repeat_preview_slot', { slot });
        const [x, y] = origins[index];
        const rectangle = i18n.t('offline_editor.widget_box', { widget: `Memory card · ${label}`, x, y, w: 12, h: 5 });
        const position = body.indexOf(rectangle);
        expect(position).toBeGreaterThan(previous);
        previous = position;
      }
    }
    for (const metrics of [
      [inSlot(slots[0]), inSlot(slots[1], 'rate')],
      [inSlot(slots[1]), inSlot(slots[0])],
      [inSlot(slots[0]), inSlot(slots[0])]
    ]) {
      expect(mixedLayoutPreview(dashboard, [{ ...graph, metrics }, repeatedItem], roles, mixedMetrics)).toBeNull();
    }
    if (count >= 3) {
      expect(mixedLayoutPreview(dashboard, [
        { ...graph, metrics: [inSlot(slots[0]), inSlot(slots[2])] }, repeatedItem
      ], roles, mixedMetrics)).toBeNull();
    }
    if (count >= 4) {
      expect(mixedLayoutPreview(dashboard, [
        { ...graph, metrics: [inSlot(slots[0], 'rate'), inSlot(slots[1], 'rate')] }, card
      ], roles, mixedMetrics)).toBeNull();
      expect(mixedLayoutPreview(dashboard, [
        { ...graph, metrics: [...graph.metrics, inSlot(slots[2])] }, card
      ], roles, mixedMetrics)).toBeNull();
      expect(mixedLayoutPreview(dashboard, [
        graph, { ...card, layout: { mode: 'auto', w: 72, h: 64 } }
      ], roles, mixedMetrics)).toBeNull();
      expect(repeatedItemLayoutPreview(dashboard, [card], roles, mixedMetrics)).toBeNull();
    }
  });

  it.each([17, 18])('explains unavailable automatic placement with %i shared cards', (count) => {
    const slots = Array.from({ length: count }, (_, index) => `slot-${index + 1}`);
    const roles = { r: { cardinality: 'many' as const, slots } };
    const graph = { ...mixedGraph, metrics: slots.slice(0, 2).map((slot_id) => ({
      ...series, metric_id: 'm', hosts: { role: 'r', selection: 'slot' as const, slot_id }
    })) };
    const widgets = [graph, repeatedItem];
    const mixedPreview = mixedLayoutPreview(dashboard, widgets, roles, mixedMetrics);
    expect(mixedPreview).toBeNull();
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const { body } = render(EditorCanvas, { props: {
        i18n, widgets, roles, mixedPreview, titles: ['Graph', 'Card'],
        onchange: () => {}, onremove: () => {}, onduplicate: () => {}
      } });
      expect(body).toContain(i18n.t('offline_editor.auto_preview_unavailable'));
      expect(body).not.toContain(i18n.t('offline_editor.mixed_layout_preview'));
    }
  });

  it.each(Array.from({ length: 15 }, (_, index) => index + 4))('previews %i cards with a different ordinary graph key on the first two slots', (count) => {
    const slots = Array.from({ length: count }, (_, index) => `slot-${count - index}`);
    const roles = { r: { cardinality: 'many' as const, slots } };
    const inSlot = (slot_id: string, metric_id = 'rate') => ({
      ...series, metric_id, hosts: { role: 'r', selection: 'slot' as const, slot_id }
    });
    const memory: CatalogMetric = { ...metric, selector: { kind: 'key', value: 'sample.memory' } };
    const cpu: CatalogMetric = { ...graphMetric, selector: { kind: 'key', value: 'sample.cpu' } };
    const io: CatalogMetric = { ...graphMetric, id: 'io', selector: { kind: 'key', value: 'sample.io' } };
    const metrics = { c: [memory, cpu, io] };
    const graph = {
      ...mixedGraph,
      layout: { mode: 'fixed' as const, x: 0, y: 0, w: 36, h: 5 },
      metrics: [inSlot(slots[0]), inSlot(slots[1])]
    };
    const card = { ...repeatedItem, layout: { mode: 'auto' as const, w: 16, h: 5 } };
    const widgets = [graph, card];
    const mixedPreview = mixedLayoutPreview(dashboard, widgets, roles, metrics);
    if (count > 16) {
      expect(mixedPreview).toBeNull();
      return;
    }
    expect(mixedPreview?.cards.map(({ slot }) => slot)).toEqual(slots);
    expect(mixedPreview?.cards.slice(0, 3).map(({ box }) => [box.x, box.y])).toEqual([[36, 0], [52, 0], [0, 5]]);
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const { body } = render(EditorCanvas, { props: {
        i18n, widgets, roles, mixedPreview, titles: ['CPU', 'Memory'],
        onchange: () => {}, onremove: () => {}, onduplicate: () => {}
      } });
      expect(body).toContain(i18n.t('offline_editor.mixed_layout_preview'));
      expect(body.match(/preview-graph-placeholder/g)).toHaveLength(1);
      for (const slot of slots) {
        expect(body).toContain(`Memory · ${i18n.t('offline_editor.repeat_preview_slot', { slot })}`);
      }
    }
    const distinctRows = [inSlot(slots[0]), inSlot(slots[1], 'io')];
    expect(mixedLayoutPreview(dashboard, [{ ...graph, metrics: distinctRows }, card], roles, metrics)).toEqual(mixedPreview);
    for (const invalidIo of [
      { ...io, selector: cpu.selector },
      { ...io, selector: memory.selector },
      { ...io, selector: { kind: 'alias' as const, value: 'IO' } },
      { ...io, origin: 'lld_prototype' }
    ]) {
      expect(mixedLayoutPreview(dashboard, [{ ...graph, metrics: distinctRows }, card], roles, {
        c: [memory, cpu, invalidIo]
      })).toBeNull();
    }
    for (const graphRows of [
      [inSlot(slots[0]), inSlot(slots[1], 'm')],
      [inSlot(slots[1]), inSlot(slots[0], 'io')],
      [inSlot(slots[1]), inSlot(slots[0])],
      [inSlot(slots[0]), inSlot(slots[2])]
    ]) {
      expect(mixedLayoutPreview(dashboard, [{ ...graph, metrics: graphRows }, card], roles, metrics)).toBeNull();
    }
    for (const entries of [
      [memory, graphMetric],
      [memory, { ...cpu, selector: memory.selector }],
      [memory, { ...cpu, selector: { kind: 'alias' as const, value: 'CPU' } }],
      [{ ...memory, selector: { kind: 'alias' as const, value: 'Memory' } }, cpu],
      [memory, { ...cpu, origin: 'lld_prototype' }]
    ]) {
      expect(mixedLayoutPreview(dashboard, widgets, roles, { c: entries })).toBeNull();
    }
    expect(mixedLayoutPreview(dashboard, [
      graph, { ...card, layout: { mode: 'auto', w: 72, h: 64 } }
    ], roles, metrics)).toBeNull();
  });

  it('reaches the mixed sizes by placing the graph and resizing both widget types', () => {
    const graph = { ...mixedGraph, layout: { mode: 'auto' as const, w: 36, h: 5 } };
    const card = { ...repeatedItem, layout: { mode: 'auto' as const, w: 12, h: 5 } };
    const roles = { r: { cardinality: 'many' as const, slots: ['slot-z', 'slot-a'] } };
    expect(mixedLayoutPreview(dashboard, [graph, card], roles, mixedMetrics)?.cards.map(({ box }) => [box.x, box.y])).toEqual([[36, 0], [48, 0]]);
    const graphPlacement = firstFree([graph, card], 0);
    expect(graphPlacement).toEqual({ mode: 'fixed', x: 0, y: 0, w: 36, h: 5 });
    if (!graphPlacement) throw new Error('graph placement');
    const graphSize = { ...graphPlacement, w: 18, h: 4 };
    expect(validBox(graphSize, [graph, card], 0)).toBe(true);
    const cardSize = resizeAutomaticRepeat(card, 12, 4);
    expect(cardSize).toEqual({ mode: 'auto', w: 12, h: 4 });
    if (!cardSize) throw new Error('card size');
    expect(mixedLayoutPreview(dashboard, [{ ...graph, layout: graphSize }, { ...card, layout: cardSize }], roles, mixedMetrics)?.cards).toHaveLength(2);
    expect(card.layout).toEqual({ mode: 'auto', w: 12, h: 5 });
    for (const [w, h] of [[0, 4], [73, 4], [12, 0], [12, 65], [12.5, 4], [12, NaN]]) {
      expect(resizeAutomaticRepeat(card, w, h)).toBeNull();
    }
    expect(resizeAutomaticRepeat(graph, 12, 4)).toBeNull();
    expect(resizeAutomaticRepeat({ ...card, layout: { mode: 'fixed', x: 18, y: 0, w: 12, h: 5 } }, 12, 4)).toBeNull();
  });

  it('offers only width and height for a selected automatic repeat in both languages', () => {
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const { body } = render(EditorCanvas, { props: {
        i18n, widgets: [repeatedItem], titles: ['Repeat'], selectedIds: ['repeat'],
        onchange: () => {}, onremove: () => {}, onduplicate: () => {}
      } });
      expect(body).toContain(i18n.t('offline_editor.size_for', { widget: 'Repeat' }));
      expect(body).toContain(i18n.t('offline_editor.apply_size'));
      expect(body).toContain(`<label for="editor-repeat-width">${i18n.t('offline_editor.w')}</label><input id="editor-repeat-width" name="width" type="number" min="1" max="72" step="1" value="12" required`);
      expect(body).toContain(`<label for="editor-repeat-height">${i18n.t('offline_editor.h')}</label><input id="editor-repeat-height" name="height" type="number" min="1" max="64" step="1" value="4" required`);
      expect(body).not.toContain('id="editor-box-x"');
      expect(body).not.toContain('id="editor-box-y"');
    }
  });

  it.each([2, 3])('previews %i logical places at the coordinates read back in the 8.0.0 lab', (count) => {
    const slots = ['slot-z', 'slot-a', 'slot-m'].slice(0, count);
    const roles = { r: { cardinality: 'many' as const, slots } };
    const widgets = [repeatedItem];
    const repeatedPreview = repeatedItemLayoutPreview(dashboard, widgets, roles, { c: [metric] });
    expect(repeatedPreview).toEqual(slots.map((slot, index) => ({
      slot, box: { mode: 'fixed', x: index * 12, y: 0, w: 12, h: 4 }
    })));
    for (const locale of ['en', 'ru'] as const) {
      const i18n = createI18n(locale);
      const { body } = render(EditorCanvas, { props: {
        i18n, widgets, roles, repeatedPreview, titles: ['Repeat'], selectedIds: ['repeat'],
        onchange: () => {}, onremove: () => {}, onduplicate: () => {}
      } });
      expect(body).toContain(i18n.t('offline_editor.auto_preview'));
      expect(body).not.toContain(i18n.t('offline_editor.auto_preview_unavailable'));
      expect(body).not.toContain(i18n.t('offline_editor.geometry_for', { widget: 'Repeat' }));
      const positions = slots.map((slot, index) => body.indexOf(i18n.t('offline_editor.widget_box', {
        widget: `Repeat · ${i18n.t('offline_editor.repeat_preview_slot', { slot })}`,
        x: index * 12, y: 0, w: 12, h: 4
      })));
      expect(positions[0]).toBeGreaterThan(-1);
      for (let index = 1; index < count; index++) expect(positions[index]).toBeGreaterThan(positions[index - 1]);
    }
    expect(repeatedItem.layout).toEqual({ mode: 'auto', w: 12, h: 4 });
  });

  it('wraps repeated layouts in row order and leaves incomplete or unsupported forms unplaced', () => {
    const roles = { r: { cardinality: 'many' as const, slots: ['slot-z', 'slot-a', 'slot-m'] } };
    const metrics = { c: [metric] };
    const wrap = { ...repeatedItem, layout: { mode: 'auto' as const, w: 30, h: 4 } };
    expect(repeatedItemLayoutPreview(dashboard, [wrap], roles, metrics)?.map(({ box }) => [box.x, box.y])).toEqual([[0, 0], [30, 0], [0, 4]]);
    expect(repeatedItemLayoutPreview(undefined, [repeatedItem], roles, metrics)).toBeNull();
    expect(repeatedItemLayoutPreview({ pages: [...dashboard.pages, { id: 'other', name: 'Other', widgets: [] }] }, [repeatedItem], roles, metrics)).toBeNull();
    expect(repeatedItemLayoutPreview({ ...dashboard, rotation: { auto_start: false, display_period: 30 } }, [repeatedItem], roles, metrics)).toBeNull();
    expect(repeatedItemLayoutPreview(dashboard, [repeatedItem, ...widgets], roles, metrics)).toBeNull();
    expect(repeatedItemLayoutPreview(dashboard, [repeatedItem], roles, {})).toBeNull();
    expect(repeatedItemLayoutPreview(dashboard, [repeatedItem], roles, { c: [{ ...metric, origin: 'discovered_item' }] })).toBeNull();
    expect(repeatedItemLayoutPreview(dashboard, [repeatedItem], roles, { c: [{ ...metric, value_type: 'text' }] })).toBeNull();
    expect(repeatedItemLayoutPreview(dashboard, [repeatedItem], { r: { cardinality: 'many', slots: ['slot-z', 'slot-z'] } }, metrics)).toBeNull();
    expect(repeatedItemLayoutPreview(dashboard, [repeatedItem], { r: { cardinality: 'many', slots: [...roles.r.slots, 'slot-b'] } }, metrics)).toBeNull();
    expect(repeatedItemLayoutPreview(dashboard, [{ ...repeatedItem, hosts: { role: 'r', selection: 'slot', slot_id: 'slot-z' } }], roles, metrics)).toBeNull();
    expect(repeatedItemLayoutPreview(dashboard, [{ ...repeatedItem, layout: { mode: 'fixed', x: 0, y: 0, w: 12, h: 4 } }], roles, metrics)).toBeNull();
    expect(repeatedItemLayoutPreview(dashboard, [{ ...repeatedItem, layout: { mode: 'auto', w: 72, h: 32 } }], roles, metrics)).toBeNull();
  });
});

describe('page ownership lifecycle', () => {
  it('releases once on a real unload but keeps ownership for a cached page', async () => {
    vi.useFakeTimers();
    const client = { acquirePage: vi.fn(async () => 'editing' as const), renewPage: vi.fn(async () => ({})), releasePage: vi.fn(async () => ({})) };
    const session = new PageEditingSession(client, () => {});
    await session.open('page');
    session.pageHidden(true);
    expect(client.releasePage).not.toHaveBeenCalled();
    session.pageHidden(false);
    session.dispose();
    expect(client.releasePage).toHaveBeenCalledTimes(1);
    expect(client.releasePage).toHaveBeenCalledWith('page');
  });
  it('releases a lease that arrives after the page was unloaded', async () => {
    let finishAcquire: (value: 'editing' | 'read_only') => void = () => {};
    const client = { acquirePage: vi.fn(() => new Promise<'editing' | 'read_only'>((resolve) => { finishAcquire = resolve; })), renewPage: vi.fn(async () => ({})), releasePage: vi.fn(async () => ({})) };
    const states: EditorAccess[] = [];
    const session = new PageEditingSession(client, (state) => states.push(state));
    const opening = session.open('page');
    session.pageHidden(false);
    finishAcquire('editing');
    await opening;
    expect(client.releasePage).toHaveBeenCalledTimes(2);
    expect(states).not.toContain('editing');
  });
  it('keeps a second tab read-only, requires explicit takeover, renews and releases on close', async () => {
    vi.useFakeTimers(); const states: EditorAccess[] = [];
    const client = { acquirePage: vi.fn(async (_id: string, takeOver?: boolean) => takeOver ? 'editing' as const : 'read_only' as const), renewPage: vi.fn(async () => ({})), releasePage: vi.fn(async () => ({})) };
    const session = new PageEditingSession(client, (state) => states.push(state));
    await session.open('page'); expect(states.at(-1)).toBe('read_only');
    await vi.advanceTimersByTimeAsync(40_000); expect(client.renewPage).not.toHaveBeenCalled();
    await session.open('page', true); expect(client.acquirePage).toHaveBeenLastCalledWith('page', true);
    await vi.advanceTimersByTimeAsync(20_000); expect(client.renewPage).toHaveBeenCalledTimes(1);
    session.dispose(); await vi.advanceTimersByTimeAsync(40_000); expect(client.renewPage).toHaveBeenCalledTimes(1); expect(client.releasePage).toHaveBeenCalledWith('page');
  });
  it('stops renewal when ownership is lost and never reacquires automatically', async () => {
    vi.useFakeTimers(); const states: EditorAccess[] = [];
    const client = { acquirePage: vi.fn(async () => 'editing' as const), renewPage: vi.fn(async () => { throw new ApiFailure(409, { code: 'offline_page_edit_lost', params: {} }); }), releasePage: vi.fn(async () => ({})) };
    const session = new PageEditingSession(client, (state) => states.push(state));
    await session.open('page'); await vi.advanceTimersByTimeAsync(20_000); expect(states.at(-1)).toBe('read_only');
    await vi.advanceTimersByTimeAsync(120_000); expect(client.renewPage).toHaveBeenCalledTimes(1); expect(client.acquirePage).toHaveBeenCalledTimes(1); session.dispose();
  });
  it('ignores a stale heartbeat reply after an explicit new acquisition', async () => {
    vi.useFakeTimers(); const states: EditorAccess[] = []; let rejectOld = (_error: unknown): void => {};
    const client = { acquirePage: vi.fn(async () => 'editing' as const), renewPage: vi.fn(() => new Promise((_resolve, reject) => { rejectOld = reject; })), releasePage: vi.fn(async () => ({})) };
    const session = new PageEditingSession(client, (state) => states.push(state));
    await session.open('page'); const old = session.check(); await session.open('page', true);
    rejectOld(new ApiFailure(409, { code: 'offline_page_edit_lost', params: {} })); await old;
    expect(states.at(-1)).toBe('editing'); session.dispose();
  });
});
