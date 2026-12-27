// SPDX-License-Identifier: MIT OR Apache-2.0
// Observe the already open page, without switching dashboard pages or
// touching a widget until both cards and both SVG series show the new data.
import assert from 'node:assert/strict';
import { verifyDashboardValues } from './dashboard_values.mjs';

export function refreshSeries(epoch, count) {
  assert(Number.isSafeInteger(epoch) && epoch > 1320);
  assert(Number.isInteger(count) && count >= 4 && count <= 12);
  return [
    [11, 42, 19, 37, 29, 53, 14, 47, 26, 34, 17, 41],
    [86, 63, 97, 72, 88, 61, 92, 79, 99, 65, 93, 76]
  ].map(series => series.slice(0, count).map((value, i) => ({
    clock: epoch - 1320 + i * 120, ns: 0, value
  })));
}

export function changedWidgets(state, expected) {
  const match = (reading, value) => /^\d+(?:[.,]0+)?$/.test(reading)
    && Number(reading.replace(',', '.')) === value;
  return [
    ...expected.map((series, i) => match(state.cards[i], series.at(-1).value)),
    expected.every((series, i) => state.graph[i]?.length === series.length &&
      series.every((p, j) => match(state.graph[i][j], p.value)))
  ];
}

async function visibleValues(page, items) {
  return page.evaluate(ids => {
    const widgets = [...document.querySelectorAll('.dashboard-grid-widget')];
    const visible = node => node?.getClientRects().length > 0;
    const find = title => widgets.find(w => visible(w) && w.innerText.includes(title));
    const cards = ['Reading A', 'New B'].map(title => {
      const row = find(title)?.querySelector('.item-value-content');
      return visible(row) ? [...row.querySelectorAll('.value, .decimals')].map(e => e.innerText.trim()).join('') : '';
    });
    const graph = ids.map(id => {
      const path = find('Catalog graph')?.querySelector('g[data-itemid="' + id + '"] path[label]');
      return visible(path) ? path.getAttribute('label').split(',') : [];
    });
    return { cards, graph, origin: performance.timeOrigin };
  }, items);
}

export async function verifyRefresh(page, items, next, pushAndRead) {
  await page.bringToFront();
  const baseline = await visibleValues(page, items);
  assert.deepEqual(changedWidgets(baseline, next.map(series => series.slice(0, -1))), [true, true, true]);
  assert.deepEqual(changedWidgets(baseline, next), [false, false, false]);
  let navigated = false;
  const navigation = frame => { if (frame === page.mainFrame()) navigated = true; };
  page.on('framenavigated', navigation);
  try {
    const start = performance.now();
    const elapsed = () => Math.round(performance.now() - start);
    const times = {};
    let active = true;
    const stored = pushAndRead().then(() => { times.history = elapsed(); });
    const observed = (async () => {
      while (active && elapsed() < 150000) {
        const state = await visibleValues(page, items);
        assert(!navigated && state.origin === baseline.origin, 'Document changed while waiting for refresh');
        const ready = changedWidgets(state, next);
        for (const [i, key] of ['cardA', 'cardB', 'graph'].entries()) {
          if (ready[i]) times[key] ??= elapsed();
        }
        if (ready.every(Boolean)) return;
        await page.waitForTimeout(250);
      }
      if (active) assert.fail('Widget refresh timeout');
    })();
    try {
      await Promise.all([stored, observed]);
    } finally {
      // Do not race lab cleanup against a pending write or a browser poll.
      active = false;
      await Promise.allSettled([stored, observed]);
    }
    await verifyDashboardValues(page, items, next, true);
    assert(!navigated);
    return { values: next.map(series => series.at(-1).value), milliseconds: times };
  } finally {
    page.off('framenavigated', navigation);
  }
}
