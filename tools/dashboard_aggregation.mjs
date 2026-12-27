// SPDX-License-Identifier: MIT OR Apache-2.0
import assert from 'node:assert/strict';
import { checkHeights } from './dashboard_values.mjs';

export function aggregationSeries(epoch) {
  const start = Math.floor((epoch - 120) / 600) * 600 - 1800;
  return [0,1,2,3].map(i => Array.from({length:6}, (_,bin) =>
    [20,72,72,196].flatMap((t,j) => j === 2 && bin % 2 ? [] : [{
      clock: start + bin * 300 + t, ns: j === 2 ? 200 : 0,
      value: i*25 + bin*2 + [7,2,14,9][j]
    }])).flat());
}

const cases = [
  [['min','5m','min'], ['max','10m','max']],
  [['avg','10m','avg'], ['count','5m','min']],
  [['sum','5m','avg','dataset'], ['first','10m','max']],
  [['last','5m','avg'], ['none','1h','all']],
  [['none','1h','min'], ['none','1h','max']],
  [['none','1h','avg'], ['none','1h','all']]
];

// Compute expectations directly from the pushed history. Without aggregation
// our coincident samples share a pixel and the other samples are far apart.
export function reduceSeries(series, fn, seconds) {
  const bins = new Map();
  for (const p of series) {
    const key = Math.floor(p.clock / seconds);
    if (!bins.has(key)) bins.set(key, []);
    bins.get(key).push(p.value);
  }
  return [...bins.values()].map(v => {
    const sum = v.reduce((a,b) => a+b);
    switch (fn) {
      case 'min': return Math.min(...v);
      case 'max': return Math.max(...v);
      case 'avg': return sum / v.length;
      case 'count': return v.length;
      case 'sum': return sum;
      case 'first': return v[0];
      case 'last': return v.at(-1);
      default: assert.fail('Unexpected aggregation');
    }
  });
}

export function checkAggregation(graph, expected, round) {
  const lines = [], values = [];
  const add = (path, numbers) => {
    const points = path.trim().split(/\s+/).map((token,i) => {
      const m = /^([ML])(-?\d+),(-?\d+)$/.exec(token);
      assert(m && m[1] === (i ? 'L' : 'M'));
      return { x: Number(m[2]), y: Number(m[3]) };
    });
    assert.equal(points.length, numbers.length);
    assert(points.every((p,i) => !i || p.x > points[i-1].x));
    lines.push(points);
    values.push(numbers.map(value => ({ value })));
    return points.map(p => p.x);
  };
  let index = 0;
  for (const [i,[fn,interval,approx,group]] of cases[round].entries()) {
    const pair = expected.slice(2*i, 2*i+2);
    const rows = group === 'dataset' ? [pair.flat()] : pair;
    for (const [j, data] of rows.entries()) {
      const { id, labels, d, aux } = graph[index++];
      if (group !== 'dataset') assert.equal(id, 2*i+j);
      const main = fn === 'none'
        ? reduceSeries(data, approx === 'all' ? 'avg' : approx, 1)
        : reduceSeries(data, fn, interval === '5m' ? 300 : 600);
      if (fn === 'count') {
        const start = labels.findIndex(n => n !== 0);
        assert(start >= 0 && start + main.length <= labels.length);
        assert([12,13].includes(labels.length));
        main.unshift(...Array(start).fill(0));
        main.push(...Array(labels.length - main.length).fill(0));
      }
      assert.deepEqual(labels, main);
      const xs = add(d, main);
      assert.equal(aux.length, approx === 'all' ? 2 : 0);
      for (const [k,path] of aux.entries()) {
        assert.deepEqual(add(path, reduceSeries(data, k ? 'max' : 'min', 1)), xs);
      }
    }
  }
  assert.equal(index, graph.length);
  checkHeights(lines, values);
}

export const aggregation = {
  rounds: cases.length,
  async configure(root, round) {
    for (const [i, [fn, interval, approx, group = 'item']] of cases[round].entries()) {
      const field = name => root.locator('.' + name).nth(i);
      await field('aggregate-function').selectOption(fn);
      if (fn !== 'none') {
        if (round === 0 && !i) {
          await field('aggregate-interval').fill('0s');
          assert(await root.locator('.insert').isDisabled());
        }
        await field('aggregate-interval').fill(interval);
        await field('aggregate-grouping').selectOption(group);
      }
      await field('approximation').selectOption(approx);
    }
  },
  async controls(root, round) {
    for (const [i, [fn, interval, approx, group = 'item']] of cases[round].entries()) {
      const field = name => root.locator('.' + name).nth(i);
      assert.equal(await field('aggregate-function').inputValue(), fn);
      assert.equal(await field('aggregate-interval').inputValue(), interval);
      assert.equal(await field('aggregate-grouping').inputValue(), group);
      assert.equal(await field('aggregate-interval').isDisabled(), fn === 'none');
      assert.equal(await field('aggregate-grouping').isDisabled(), fn === 'none');
      assert.equal(await field('approximation').inputValue(), approx);
    }
  },
  async verify(z, fields, items, expected, round) {
    const svg = z.locator('svg.svg-graph');
    await svg.waitFor();
    const graph = await svg.locator('g[data-set="line"]').evaluateAll((groups, ids) => groups.map(g => {
      const line = g.querySelector('path[label]');
      return {
        id: ids.indexOf(g.dataset.itemid),
        labels: line.getAttribute('label').split(',').map(Number),
        d: line.getAttribute('d'),
        aux: [...g.querySelectorAll('path.svg-graph-line-auxiliary')].map(p => p.getAttribute('d'))
      };
    }), items);
    checkAggregation(graph, expected, round);
  }
};
