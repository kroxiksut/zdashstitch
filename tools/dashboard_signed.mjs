// SPDX-License-Identifier: MIT OR Apache-2.0
import assert from 'node:assert/strict';
import { gapModes } from './dashboard_datasets.mjs';
import { checkHeights } from './dashboard_values.mjs';

export function signedSeries(epoch) {
  return [
    [5, 6, 8, 7, 9, 6, 8, 11, 6, 10, 7, 12, 8, 9],
    [16, 11, 15, 13, null, null, null, null, null, 18, 12, 16, 10, 19],
    [-8, -9, -6, -7, -10, -5, -12, -9, -6, -8, -7, -10, -6, -8],
    [12, 13, 14, 17, 15, 16, 12, -12, -14, -11, -17, -15, -12, -16]
  ].map(s => s.flatMap((value,i) => value === null ? [] : [{ value, clock: epoch - 1980 + 120*i, ns: 0 }]));
}

// Each pair of vertices in a stacked staircase represents a tread and
// a rise. Empty label slots include changes in the underlying surface.
export function steps({d, labels}, crossing = false) {
  const points = d.split(/\s+/).map((token, i) => {
    const m = /^([ML])(\d+),(\d+)$/.exec(token);
    assert(m && m[1] === (i ? 'L' : 'M'));
    return { x: Number(m[2]), y: Number(m[3]) };
  });
  const slots = labels.split(',');
  assert.equal(points.length, 2 * slots.length - 1);
  for (let i = 1; i < points.length; i += 2) {
    assert(points[i].x >= points[i-1].x);
    // At a sign change 8.0.0 joins the negative surface to zero.
    if (i !== 1 || !crossing) assert.equal(points[i].y, points[i-1].y);
    assert.equal(points[i].x, points[i+1].x);
  }
  return { points, labels: slots.filter(Boolean).map(Number) };
}

export function checkSigned(paths, series, mode) {
  const [a,b,c,d] = series;
  assert.deepEqual(paths.map(p => p.length), [1, mode ? 1 : 2, 1, 2]);
  const rows = paths.map((row,i) => row.map((p,j) => steps(p, i === 3 && j === 1)));
  const expected = series.map(s => s.map(p => p.value));
  if (mode === 2) expected[1].splice(4,0,0,0);
  if (mode === 3) expected[1].splice(4,0,13);
  assert.deepEqual(rows.map(row => row.flatMap(p => p.labels)), expected);
  const base = rows[0][0].points.filter((_,i) => i % 4 === 0);
  assert.equal(base.length, a.length);
  const xs = base.map(p => p.x);
  const dx = (xs.at(-1) - xs[0]) / (a.length - 1);
  assert(dx > 2);
  xs.forEach((x,i) => assert(Math.abs(x - xs[0] - i*dx) <= 1));
  const lines = rows.map(row => row.flatMap(p => p.points));
  const samples = [], values = [];
  function add(point, value) {
    assert(point);
    samples.push(point);
    values.push({value});
  }
  for (const [j,x] of xs.entries()) {
    const at = i => lines[i].findLast(p => p.x === x);
    add(at(0), a[j].value);
    add(at(2), c[j].value);
    // At a fragment's final X the stacked step still uses the preceding
    // lower tread, including the last sample of the entire series.
    const last = j === xs.length - 1;
    add(at(3), d[j].value + (d[j].value < 0 ? c[last ? j-1 : j].value : 0));
    const upper = b.find(p => p.clock === a[j].clock);
    if (!upper && !mode) assert.equal(at(1), undefined);
    else if (j === 3 && mode === 2) {
      // The leading synthetic zero may share a pixel with the last sample.
      const step = lines[1].findLastIndex(p => p.x === x && p.y !== base[j].y);
      add(lines[1][step], a[j].value + upper.value);
    } else {
      // The split path ends on the previous step of the lower surface.
      const lower = last || (!mode && j === 3) ? a[j-1] : a[j];
      add(at(1), lower.value + (upper?.value ?? (mode === 2 ? 0 : 13)));
    }
  }
  const end = rows[3][0].points.at(-1);
  const start = rows[3][1].points[0];
  assert(Math.abs(end.x - (xs[6] + xs[7])/2) <= 1);
  assert.equal(start.x, end.x);
  add(end, 0);
  add(start, c[6].value);
  checkHeights([samples], [values]);
}

export const signed = {
  async configure(root, round) {
    for (const i of [0,1]) {
      await root.locator('.draw-type').nth(i).selectOption('staircase');
      await root.locator('.stacked').nth(i).check();
      await root.locator('.gap-mode').nth(i).selectOption(gapModes[round]);
    }
  },
  async controls(root, round) {
    for (const i of [0,1]) {
      assert.equal(await root.locator('.draw-type').nth(i).inputValue(), 'staircase');
      assert(await root.locator('.stacked').nth(i).isChecked());
      assert.equal(await root.locator('.gap-mode').nth(i).inputValue(), gapModes[round]);
    }
  },
  async verify(z, fields, items, expected, round) {
    const svg = z.locator('svg.svg-graph');
    await svg.waitFor();
    const paths = [];
    for (const item of items) {
      const lines = svg.locator('g[data-set="staircase"][data-itemid="' + item + '"] path[label]');
      paths.push(await lines.evaluateAll(ns => ns.map(n => ({
        d: n.getAttribute('d'), labels: n.getAttribute('label')
      }))));
    }
    checkSigned(paths, expected, round);
  }
};
