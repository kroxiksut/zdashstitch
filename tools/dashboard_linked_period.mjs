// SPDX-License-Identifier: MIT OR Apache-2.0
// Lab-only Playwright assertion. The caller opens its private test copy.
// Consumer follows the provider. Control has a fixed 3h range, or follows
// the dashboard when the provider has a custom 2h range (fixedSource).
import assert from 'node:assert/strict';

export async function verifyLinkedPeriod(page, open, source, fixedSource = false) {
  const values = new Map();
  let selected = null;
  const observe = async response => {
    const action = new URL(response.url()).searchParams.get('action');
    if (!['widget.svggraph.view', 'timeselector.calc'].includes(action)) return;
    const data = await response.json().catch(() => null);
    if (!data) return;
    if (action === 'timeselector.calc') selected = data;
    if (data.svg_options) values.set(data.name, data.svg_options.data.time_period);
  };
  const wait = async (check, message) => {
    const limit = Date.now() + 12000;
    while (!await check()) {
      if (Date.now() > limit) throw new Error(message);
      await page.waitForTimeout(100);
    }
  };
  const same = (a, b) => a && b && a.from === b.from && a.to === b.to;
  const graph = name => page.locator('.dashboard-grid-widget').filter({ hasText: name }).locator('svg.svg-graph');
  const axes = name => graph(name).locator('text').allTextContents();
  page.on('response', observe);
  try {
    await open();
    await wait(() => [source, 'Consumer', 'Control'].every(n => values.has(n)), 'initial');
    for (const n of [source, 'Consumer', 'Control']) await graph(n).waitFor({ state: 'visible' });
    // Allow the dashboard grid to finish its initial resize before sampling SVG ticks.
    await page.waitForTimeout(1400);
    const control = values.get('Control');
    const before = values.get(source);
    assert(same(before, values.get('Consumer')));
    if (fixedSource) {
      assert.equal(before.from, 'now-2h');
      assert(!same(control, before));
    } else {
      assert.equal(control.from, 'now-3h');
    }
    const controlAxis = await axes('Control');
    const sourceAxis = await axes(source);
    const consumerAxis = await axes('Consumer');
    const moving = fixedSource ? 'Control' : source;
    const rect = await graph(moving).boundingBox();
    const dragY = rect.y + rect.height * 0.45;
    await page.mouse.move(rect.x + rect.width * 0.31, dragY);
    await page.mouse.down();
    await page.mouse.move(rect.x + rect.width * 0.68, dragY, { steps: 12 });
    await page.mouse.up();
    const initial = fixedSource ? control : before;
    await wait(() => selected && same(selected, values.get(moving)), 'selection');
    assert(selected.to_ts - selected.from_ts < initial.to_ts - initial.from_ts);
    assert(selected.to_ts > selected.from_ts);
    const changed = async (name, previous) => {
      const current = await axes(name);
      return current.length > 0 && JSON.stringify(current) !== JSON.stringify(previous);
    };
    if (fixedSource) {
      await wait(() => changed('Control', controlAxis), 'control');
      await page.waitForTimeout(1000);
      assert(same(before, values.get(source)) && same(before, values.get('Consumer')));
      assert.deepEqual(await axes(source), sourceAxis);
      assert.deepEqual(await axes('Consumer'), consumerAxis);
    } else {
      await wait(() => same(selected, values.get('Consumer')), 'linked period');
      await wait(async () => await changed(source, sourceAxis) && await changed('Consumer', consumerAxis), 'render');
      assert(same(control, values.get('Control')));
      assert.deepEqual(await axes('Control'), controlAxis);
    }
    return [initial.to_ts - initial.from_ts, selected.to_ts - selected.from_ts];
  } finally {
    page.off('response', observe);
  }
}
