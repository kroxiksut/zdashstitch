// SPDX-License-Identifier: MIT OR Apache-2.0
// Isolated 8.0.0 fixture: one source per data set, plus a card per source.
import assert from 'node:assert/strict';
import { gapSeries } from './dashboard_values.mjs';

export const gapModes = ['none', 'connected', 'zero', 'last_known'];
export const combinations = [[0, 1], [2, 1], [2, 3], [0, 3]];
export const drawings = [[1, 3], [3, 1], [2, 0], [0, 2]];
export const drawTypes = ['line', 'points', 'staircase', 'bar'];

export function datasetSeries(epoch) {
  const [a, b] = gapSeries(epoch, 13);
  return [a, b.filter(point => a.some(p => p.clock === point.clock))];
}

export function datasetWidgets(items, modes = [0, 0]) {
  const fields = items.flatMap((id, i) => [
    { type: 0, name: 'ds.' + i + '.dataset_type', value: 0 },
    { type: 4, name: 'ds.' + i + '.itemids.0', value: id },
    { type: 1, name: 'ds.' + i + '.color.0', value: ['1A7C11', '2774A4'][i] },
    { type: 0, name: 'ds.' + i + '.missingdatafunc', value: modes[i] }
  ]);
  return [
    { type: 'svggraph', name: 'Catalog graph', x: 12, y: 0, width: 36, height: 6, fields },
    ...items.map((id, i) => ({
      type: 'item', name: ['Reading A', 'Reading B'][i], x: 48 + 12 * i, y: 0, width: 12, height: 4,
      fields: [{ type: 4, name: 'itemid.0', value: id }]
    }))
  ];
}

export function checkModes(fields, modes) {
  const settings = fields.filter(f => f.name.endsWith('.missingdatafunc'));
  assert.equal(settings.length, modes.length);
  for (const [i, mode] of modes.entries()) {
    const field = settings.find(f => f.name === 'ds.' + i + '.missingdatafunc');
    assert(field && Number(field.type) === 0);
    assert.equal(String(field.value), String(mode));
  }
}

export function checkDrawTypes(fields, draws) {
  for (const [i, draw] of draws.entries()) {
    const type = fields.filter(f => f.name === 'ds.' + i + '.type');
    assert(type.length === 1 || (draw === 0 && !type.length));
    if (type.length) {
      assert.equal(Number(type[0].type), 0);
      assert.equal(String(type[0].value), String(draw));
    }
  }
}

export async function selectGraph(card, modes, draws = modes.map(() => 0)) {
  await card.locator('button[id^="editor-list-widget-"]').filter({ hasText: 'Catalog graph' }).click();
  const selectors = card.locator(':scope > fieldset .gap-mode');
  await selectors.first().waitFor();
  assert.deepEqual(await selectors.evaluateAll(nodes => nodes.map(n => n.value)), modes.map(m => gapModes[m]));
  const types = card.locator(':scope > fieldset .draw-type');
  assert.deepEqual(await types.evaluateAll(nodes => nodes.map(n => n.value)), draws.map(d => drawTypes[d]));
  for (const [i, d] of draws.entries()) assert.equal(await selectors.nth(i).isDisabled(), d === 1 || d === 3);
  return selectors;
}
