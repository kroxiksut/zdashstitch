// SPDX-License-Identifier: MIT OR Apache-2.0
import assert from 'node:assert/strict';
import { checkHeights } from './dashboard_values.mjs';
import { readMarkers } from './dashboard_draw.mjs';

export async function configureDetails(root, round) {
  const set = (selector, i = 0) => root.locator(selector).nth(i);
  if (!round) {
    await set('.fill').selectOption('8');
    await set('.stacked').check();
    await set('.draw-type', 1).selectOption('points');
    await set('.point-size', 1).selectOption('8');
    await set('.legend-mode').selectOption({ index: 1 });
    await set('.legend-rows').selectOption('4');
    await set('.legend-aggregation').check();
    await set('.legend-statistics').check();
  } else if (round === 1) {
    await set('.draw-type').selectOption('points');
    assert(!(await set('.stacked').isChecked()));
    await set('.point-size').selectOption('5');
    await set('.draw-type', 1).selectOption('line');
    await set('.fill', 1).selectOption('0');
    await set('.legend-statistics').uncheck();
    await set('.legend-mode').selectOption({ index: 0 });
    await set('.legend-rows').selectOption('2');
    await set('.legend-columns').selectOption('2');
  } else if (round === 2) {
    await set('.draw-type').selectOption('bar');
    await set('.stacked').check();
  } else {
    await set('.legend-visible').uncheck();
  }
}

export async function checkControls(root, round) {
  const first = root.locator('.display').first();
  assert.equal(await first.locator('.stacked').isChecked(), round !== 1);
  assert.equal(await first.locator('.stacked').isDisabled(), round === 1);
  assert.equal(await first.locator('.fill').inputValue(), '8');
  assert.equal(await root.locator('.point-size').last().inputValue(), '8');
  assert.equal(await root.locator('.legend-visible').isChecked(), round !== 3);
  assert.equal(await root.locator('.legend-statistics').isChecked(), !round);
  assert.equal(await root.locator('.legend-aggregation').isChecked(), true);
  assert.equal(await root.locator('.legend-mode').evaluate(n => n.selectedIndex), Number(!round));
  assert.equal(await root.locator('.legend-rows').inputValue(), round ? '2' : '4');
  assert.equal(await root.locator('.legend-columns').isDisabled(), !round || round === 3);
  assert.equal(await root.locator('.legend-columns').inputValue(), round ? '2' : '4');
}

// Stacked paths may include duplicate vertices with empty labels at
// intersections. Check those before comparing the actual samples.
export function vertices(d, labels, expected) {
  const coords = d.split(/\s+/);
  const points = [];
  assert.equal(coords.length, labels.split(',').length);
  for (const [i, label] of labels.split(',').entries()) {
    const m = /^([ML])(\d+),(\d+)$/.exec(coords[i]);
    assert(m && m[1] === (i ? 'L' : 'M'));
    const p = { x: Number(m[2]), y: Number(m[3]) };
    if (!label) assert.deepEqual(p, points.at(-1));
    else {
      assert.equal(label, String(expected[points.length].value));
      points.push(p);
    }
  }
  assert.equal(points.length, expected.length);
  return points;
}

export function hourly(series) {
  const bins = new Map();
  for (const {clock, value} of series) {
    const key = Math.floor(clock / 3600);
    if (!bins.has(key)) bins.set(key, []);
    bins.get(key).push(value);
  }
  return [...bins.values()].map(v => ({ value: v.reduce((a,b) => a+b) / v.length }));
}

async function legend(z, expected, round) {
  const box = z.locator('.svg-graph-legend');
  assert.equal(await box.count(), Number(round !== 3));
  if (round === 3) return;
  assert.equal(await box.evaluate(n => n.style.getPropertyValue('--lines').trim()), round ? '2' : '5');
  const names = box.locator('.svg-graph-legend-item');
  assert.equal(await names.count(), 4);
  if (round) {
    assert.equal(await box.evaluate(n => n.style.getPropertyValue('--columns').trim()), '2');
    assert.equal(await box.locator('.svg-graph-legend-value').count(), 0);
    if (round === 2) assert.deepEqual(await names.evaluateAll(ns => ns.map(n => /avg\(/i.test(n.textContent))),
      [true, true, false, false]);
    return;
  }
  const stats = await box.locator('.svg-graph-legend-value').allTextContents();
  assert.equal(stats.length, 12);
  for (const [i, series] of expected.entries()) {
    const v = series.map(p => p.value);
    const numbers = [Math.min(...v), v.reduce((a,b) => a+b) / v.length, Math.max(...v)];
    for (const [j, value] of numbers.entries()) {
      const actual = Number(stats[i*3+j].trim().replace(',', '.'));
      assert.equal(actual, Number(value.toFixed(4)));
    }
  }
}

export async function verifyDetails(z, fields, items, expected, round) {
  const svg = z.locator('svg.svg-graph');
  await svg.waitFor();
  const rows = [];
  const values = expected.map((s, i) => round >= 2 && i < 2 ? hourly(s) : s);
  const bars = [];
  for (const [i, item] of items.entries()) {
    const kind = i < 2 ? ['line', 'points', 'bar', 'bar'][round] : round ? 'line' : 'points';
    const group = svg.locator('g[data-set="' + kind + '"][data-itemid="' + item + '"]');
    assert.equal(await group.count(), 1);
    if (kind === 'points') {
      const points = await readMarkers(group, values[i], 1);
      const radii = await group.locator('circle[label]').evaluateAll(ns => ns.map(n => Number(n.getAttribute('r'))));
      for (const radius of radii) assert.equal(radius, round ? 2.5 : 4);
      rows.push(points);
    } else if (kind === 'line') {
      const path = group.locator('path[label]');
      rows.push(vertices(await path.getAttribute('d'), await path.getAttribute('label'), values[i]));
      assert.equal(await group.locator('path:not([label])').evaluate(n => Number(getComputedStyle(n).fillOpacity)), round ? 0 : 0.8);
    } else {
      const polygons = await group.locator('polygon[label]').evaluateAll(ns => ns.map(n => ({
        points: n.getAttribute('points').split(/\s+/).map(pair => pair.split(',').map(Number)),
        value: Number(n.getAttribute('label').replace(',', '.'))
      })));
      assert.equal(polygons.length, values[i].length);
      rows.push(polygons.map(({points, value}, j) => {
        assert.equal(value, Number(values[i][j].value.toFixed(4)));
        const [[x, y], [right, top], [end, bottom], [left, base]] = points;
        assert(x < right && y < bottom);
        assert.deepEqual([left, top, end, base], [x, y, right, bottom]);
        if (i) assert.deepEqual([x, right, base], bars[j]);
        else bars.push([x, right, y]);
        return { x, y };
      }));
    }
  }
  if (round >= 2) assert.equal(String(fields.find(f => f.name === 'ds.0.aggregate_function')?.value), '3');
  if (round !== 1) values[1] = values[1].map((p,j) => ({ value: p.value + values[0][j].value }));
  checkHeights(rows, values, round >= 2 ? [3,3] : []);
  await legend(z, expected, round);
}
