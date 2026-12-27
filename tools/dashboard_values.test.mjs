// SPDX-License-Identifier: MIT OR Apache-2.0
import assert from 'node:assert/strict';
import test from 'node:test';
import {
  checkCards, checkHeights, checkHint, checkHistory, checkPaths, checkSeries, checkTimeAxis,
  decimalSeries, expectedSeries, gapSeries, unitSeries
} from './dashboard_values.mjs';
import { changedWidgets, refreshSeries, verifyRefresh } from './dashboard_refresh.mjs';
import { runDashboardValuesLab } from './dashboard_values_lab.mjs';
import { checkFourBindings, fourSeries } from './dashboard_multi.mjs';
import { hourly, vertices } from './dashboard_details.mjs';
import { signedSeries, steps } from './dashboard_signed.mjs';
import { aggregationSeries, checkAggregation, reduceSeries } from './dashboard_aggregation.mjs';
import { combinations, checkModes, datasetSeries, datasetWidgets } from './dashboard_datasets.mjs';
import { markers, staircase } from './dashboard_draw.mjs';
import { checkStroke, checkStyleFields, styles } from './dashboard_style.mjs';

const ids = ['101', '202'];
const before = expectedSeries(5000, 4);
const after = expectedSeries(5000, 5);

test('bin reductions preserve time order, coincident readings and per-set sums', () => {
  const [a,b] = aggregationSeries(9000);
  assert.equal(a.length, 21);
  assert.equal(a[1].clock, a[2].clock);
  assert.notEqual(a[1].ns, a[2].ns);
  assert.deepEqual(reduceSeries(a, 'min', 300), [2,4,6,8,10,12]);
  assert.deepEqual(reduceSeries(a, 'max', 600), [14,18,22]);
  assert.deepEqual(reduceSeries(a, 'avg', 600), [8,12,16]);
  assert.deepEqual(reduceSeries(a, 'first', 600), [7,11,15]);
  assert.deepEqual(reduceSeries(a, 'last', 300), [9,11,13,15,17,19]);
  assert.deepEqual(reduceSeries(a, 'count', 300), [4,3,4,3,4,3]);
  assert.deepEqual(reduceSeries([...a,...b], 'sum', 300), [164,123,196,147,228,171]);
  assert.deepEqual(['min','avg','max'].map(fn => reduceSeries(a, fn, 1)[1]), [2,8,14]);
});

test('all requires both bounds at the right pixel, not only the average', () => {
  const expected = aggregationSeries(9000);
  const path = values => values.map((value,i) => (i ? 'L' : 'M') + (10*i) + ',' + (300-3*value)).join(' ');
  const graph = expected.map((data,id) => {
    const labels = reduceSeries(data, 'avg', 1);
    const aux = id < 2 ? [] : ['min','max'].map(fn => path(reduceSeries(data, fn, 1)));
    return { id, labels, aux, d: path(labels) };
  });
  checkAggregation(graph, expected, 5);
  const broken = structuredClone(graph);
  broken[2].aux.reverse();
  assert.throws(() => checkAggregation(broken, expected, 5));
  broken[2].aux = [graph[2].aux[0].replace('M0,', 'M1,'), graph[2].aux[1]];
  assert.throws(() => checkAggregation(broken, expected, 5));
  broken[2].aux = [];
  assert.throws(() => checkAggregation(broken, expected, 5));
});

test('signed series contain a six-slot gap and one sign change', () => {
  const [a,b,c,d] = signedSeries(5000);
  assert.deepEqual([a,b,c,d].map(row => row.length), [14,9,14,14]);
  assert.equal(b[4].clock - b[3].clock, 720);
  assert(c.every(p => p.value < 0));
  assert(d.slice(0,7).every(p => p.value > 0) && d.slice(7).every(p => p.value < 0));
});

test('stacked staircase checker rejects missing corners, diagonal treads and shifted rises', () => {
  const labels = '-6,,-9';
  const d = 'M1,10 L3,10 L3,10 L3,10 L3,16';
  assert.deepEqual(steps({d,labels}).labels, [-6,-9]);
  assert.throws(() => steps({d,labels:'-6,-9'}));
  assert.throws(() => steps({d:d.replace('L3,10','L3,11'),labels}));
  assert.throws(() => steps({d:d.replace('L3,16','L4,16'),labels}));
});

test('stacked curves keep original labels, repeated coordinates and summed heights', () => {
  const series = [2, 5, 6].map(value => ({ value }));
  const d = 'M1,80 L2,50 L2,50 L3,30';
  const top = vertices(d, '2,5,,6', series);
  const base = [{y:100}, {y:100}, {y:90}];
  const bottom = [1,1,2].map(value => ({value}));
  checkHeights([base,top], [bottom, [3,6,8].map(value => ({value}))]);
  assert.throws(() => checkHeights([base,top], [bottom,series]));
  assert.throws(() => vertices(d.replace('L2,50', 'L2,54'), '2,5,,6', series));
  assert.throws(() => vertices(d, '3,6,,8', series));
  assert.throws(() => vertices(d, '2,5,6', series));
});

test('hourly averages split a short series at the exact hour', () => {
  assert.deepEqual(hourly([{clock:3599,value:7}, {clock:3600,value:1}, {clock:3605,value:4}]),
    [{value:7}, {value:2.5}]);
});

test('four rows use the right data set, source, color and hint even with identical keys', () => {
  const items = ['101', '102', '103', '104'];
  const fields = items.flatMap((id, i) => [
    { name: 'ds.' + Math.floor(i / 2) + '.itemids.' + (i % 2), value: id },
    { name: 'ds.' + Math.floor(i / 2) + '.color.' + (i % 2), value: ['B32649','087C52','1769AF','803FA5'][i] }
  ]);
  checkFourBindings(fields, items);
  assert.throws(() => checkFourBindings(fields, [items[0],items[2],items[1],items[3]]));
  fields[5].value = fields[1].value;
  assert.throws(() => checkFourBindings(fields, items));
  const last = fourSeries(5000).map(s => s.at(-1));
  const rows = items.map((item, i) => ({ item, text: 'Example: ' + [13,27,59,84][i] }));
  checkHint(rows, items, last);
  assert.throws(() => checkHint(rows.slice(1), items, last));
});

test('style assertions reject the wrong axis, color, line width and inverted opacity', () => {
  const pair = styles[0];
  const fields = pair.flatMap((s, i) => [
    { name: 'ds.' + i + '.color.0', value: s.color },
    { name: 'ds.' + i + '.width', value: s.width },
    { name: 'ds.' + i + '.transparency', value: s.transparency },
    { name: 'ds.' + i + '.axisy', value: i }
  ]);
  checkStyleFields(fields, pair);
  fields.at(-1).value = 0;
  assert.throws(() => checkStyleFields(fields, pair));
  const actual = { color: 'rgb(179, 38, 73)', width: 3, opacity: 0.8 };
  checkStroke(actual, pair[0]);
  for (const bad of [{ color: 'rgb(179, 38, 74)' }, { width: 4 }, { opacity: 0.2 }]) {
    assert.throws(() => checkStroke({ ...actual, ...bad }, pair[0]));
  }
});

test('staircase requires one horizontal tread then a vertical riser for every sample', () => {
  const steps = { labels: '12,26,0', d: 'M100,88 L120,88 L120,74 L140,74 L140,100' };
  assert.deepEqual(staircase(steps), { labels: steps.labels, d: 'M100,88 L120,74 L140,100' });
  assert.throws(() => staircase({ ...steps, d: steps.d.replace('120,88', '120,90') }));
  assert.throws(() => staircase({ ...steps, d: steps.d.replace('140,74', '135,74') }));
  assert.throws(() => staircase({ ...steps, d: 'M100,88 L120,74 L140,100' }));
});

test('markers preserve actual samples and distinguish zero from an absent or malformed bar', () => {
  const series = [{ value: 12 }, { value: 0 }];
  const points = [{ x: 100, y: 88, label: '12', r: 1.5 }, { x: 120, y: 100, label: '0', r: 1.5 }];
  const bars = [{ label: '12', points: '92,88 108,88 108,100 92,100' },
    { label: '0', points: '112,100 128,100 128,100 112,100' }];
  assert.deepEqual(markers(bars, series, 3), markers(points, series, 1));
  assert.throws(() => markers(bars.slice(0, 1), series, 3));
  assert.throws(() => markers(points.toReversed(), series, 1));
  bars[0].points = '92,85 108,88 108,100 92,100';
  assert.throws(() => markers(bars, series, 3));
  points[0].r = 0;
  assert.throws(() => markers(points, series, 1));
});

test('shared heights account for opposite rounding of bars and points', () => {
  const series = [[{ value: 0 }, { value: 12 }], [{ value: 85 }, { value: 63 }]];
  const lines = [[{ y: 332 }, { y: 305 }], [{ y: 136 }, { y: 187 }]];
  checkHeights(lines, series, [1, 3]);
  lines[1][1].y += 4;
  assert.throws(() => checkHeights(lines, series, [1, 3]));
});

test('data sets share the missing interval but each setting targets only its own item', () => {
  const [a, b] = datasetSeries(5000);
  assert.equal(a.length, 8);
  assert.deepEqual(a.map(p => p.clock), b.map(p => p.clock));
  assert.equal(b[4].clock - b[3].clock, 720);
  const fields = datasetWidgets(ids)[0].fields;
  for (const [i, id] of ids.entries()) {
    assert.equal(fields.find(f => f.name === 'ds.' + i + '.itemids.0').value, id);
  }
  for (const pair of combinations) {
    const changed = pair.filter((v, i) => v !== fields.find(f => f.name === 'ds.' + i + '.missingdatafunc').value);
    assert.equal(changed.length, 1);
    pair.forEach((v, i) => { fields.find(f => f.name === 'ds.' + i + '.missingdatafunc').value = v; });
    checkModes(fields, pair);
    assert.throws(() => checkModes(fields, pair.toReversed()));
    assert.throws(() => checkModes([...fields, fields.at(-1)], pair));
  }
});

test('unsupported scenarios and VM versions stop before creating lab objects', async () => {
  const calls = [];
  const rpc = async method => { calls.push(method); return '7.4.0'; };
  await assert.rejects(runDashboardValuesLab({ rpc }, 'unknown'), assert.AssertionError);
  assert.deepEqual(calls, []);
  await assert.rejects(runDashboardValuesLab({ rpc }, 'gaps'), assert.AssertionError);
  assert.deepEqual(calls, ['apiinfo.version']);
});

test('a real zero remains a sample and a gap is neither zero-filled nor bridged', () => {
  const [a, b] = gapSeries(5000, 13);
  assert.equal(a.length, 8);
  assert.equal(b.length, 13);
  assert.equal(a[2].value, 0);
  assert.equal(a[4].clock - a[3].clock, 720);
  const paths = [
    { labels: '12,26,0,33', d: 'M100,88 L120,74 L140,100 L160,67' },
    { labels: '22,44,13,35', d: 'M280,78 L300,56 L320,87 L340,65' }
  ];
  const lines = [checkPaths(paths, a), b.map((_, i) => ({ x: 100 + 20 * i }))];
  checkTimeAxis(lines, [a, b]);
  assert.throws(() => checkPaths([{
    labels: paths.map(p => p.labels).join(','), d: paths.map(p => p.d).join(' ').replace(' M', ' L')
  }], a), /segments/);
  lines[0].slice(4).forEach(p => { p.x -= 100; });
  assert.throws(() => checkTimeAxis(lines, [a, b]), /Shifted/);
  const rows = a.map(p => ({ ...p, itemid: '101' }));
  rows.splice(4, 0, { ...b[4], itemid: '101', value: 0 });
  assert.throws(() => checkHistory(rows, '101', a));
});

test('connected, zero and last known draw different bridges without changing history', () => {
  const [a] = gapSeries(5000, 13);
  const path = (labels, points) => ({
    labels: '12,26,0,33,' + labels + '22,44,13,35',
    d: 'M100,88 L120,74 L140,100 L160,67 ' + points + 'L280,78 L300,56 L320,87 L340,65'
  });
  const connected = path('', '');
  const zero = path('0,0,', 'L160,100 L279,100 ');
  const last = path('33,', 'L279,67 ');
  const real = checkPaths([connected], a, 1);
  assert.deepEqual(checkPaths([zero], a, 2), real);
  assert.deepEqual(checkPaths([last], a, 3), real);
  assert.deepEqual(a, gapSeries(5000, 13)[0]);
  assert.throws(() => checkPaths([connected], a, 0));
  assert.throws(() => checkPaths([zero], a, 1));
  assert.throws(() => checkPaths([last], a, 2));
  assert.throws(() => checkPaths([connected], a, 3));
  assert.throws(() => checkPaths([path('0,0,', 'L160,98 L279,100 ')], a, 2));
  assert.throws(() => checkPaths([path('33,', 'L240,67 ')], a, 3));
  assert.throws(() => checkPaths([path('33,', 'L279,78 ')], a, 3));
});

test('signed raw data stays precise while the card rounds to two places', () => {
  const expected = decimalSeries(5000, 4);
  const line = { labels: '-6.25,1.5,0,-3.124', d: 'M100,100 L120,40 L140,55 L160,80' };
  checkSeries(line, expected[0]);
  checkCards(['-3.12', '37.82'], expected);
  assert.throws(() => checkCards(['-3.124', '37.82'], expected));
  assert.throws(() => checkCards(['3.12', '37.82'], expected));
  assert.throws(() => checkSeries({ ...line, labels: '-6.25,1.5,0,-3.12' }, expected[0]));
  const history = expected[0].map(p => ({ ...p, itemid: '101' }));
  checkHistory(history, '101', expected[0]);
  history.at(-1).value = '-3.12';
  assert.throws(() => checkHistory(history, '101', expected[0]));
});

function snapshot(series) {
  return {
    cards: series.map(s => s.at(-1).value.toFixed(2)),
    graph: series.map(s => s.map(p => String(p.value))),
    origin: 1
  };
}

test('refresh waits independently for both cards and both complete lines', () => {
  for (const count of [6, 9, 12]) {
    const expected = refreshSeries(5000, count);
    const now = snapshot(expected);
    const old = snapshot(refreshSeries(5000, count - 1));
    assert.deepEqual(changedWidgets(old, expected), [false, false, false]);
    old.cards[1] = now.cards[1];
    old.graph[1] = now.graph[1];
    assert.deepEqual(changedWidgets(old, expected), [false, true, false]);
    assert.deepEqual(changedWidgets(now, expected), [true, true, true]);
    now.graph[0][0] = '';
    assert.deepEqual(changedWidgets(now, expected), [true, true, false]);
  }
});

test('a document reload cannot pass as a widget timer refresh', async () => {
  const series = refreshSeries(5000, 6);
  let state = snapshot(refreshSeries(5000, 5));
  const page = { bringToFront() {}, evaluate: () => state, on() {}, off() {} };
  await assert.rejects(verifyRefresh(page, ids, series, async () => {
    state = { ...snapshot(series), origin: 2 };
  }), /Document changed/);
});

test('a navigation aborts observation but finishes the pending lab write before returning', async () => {
  const frame = {};
  const events = [];
  let navigate;
  const page = {
    bringToFront() {},
    mainFrame: () => frame,
    evaluate: () => snapshot(refreshSeries(5000, 5)),
    on(name, callback) { assert.equal(name, 'framenavigated'); navigate = callback; },
    off(name, callback) { assert.equal(callback, navigate); events.push('detached'); }
  };
  await assert.rejects(verifyRefresh(page, ids, refreshSeries(5000, 6), async () => {
    navigate(frame);
    await new Promise(resolve => setImmediate(resolve));
    events.push('stored');
  }), /Document changed/);
  assert.deepEqual(events, ['stored', 'detached']);
});

test('the six imports append exactly one observation per item after the first import', () => {
  let previous = before;
  for (let count = 4; count <= 9; count++) {
    const current = expectedSeries(5000, count);
    for (const [i, series] of current.entries()) {
      assert.deepEqual(series.slice(0, previous[i].length), previous[i]);
      assert.equal(series.length, count);
      assert(series.at(-1).clock < 5000);
      assert.equal(series.at(-1).clock - series.at(-2).clock, 120);
    }
    previous = current;
  }
  assert.throws(() => expectedSeries(5000, 10));
});

test('history checks identity, time, nanoseconds, order, count and exact value', () => {
  const rows = before[0].map(p => ({
    itemid: '101', clock: String(p.clock), ns: '0', value: String(p.value)
  }));
  checkHistory(rows, ids[0], before[0]);
  for (const change of [{ itemid: '202' }, { clock: '3921' }, { ns: '1' }, { value: '12' }]) {
    assert.throws(() => checkHistory([{ ...rows[0], ...change }, ...rows.slice(1)], ids[0], before[0]));
  }
  assert.throws(() => checkHistory(rows.slice(1), ids[0], before[0]));
  assert.throws(() => checkHistory(rows.toReversed(), ids[0], before[0]));
});

test('a matching last point alone cannot hide a missing point, wrong label or wrong line', () => {
  const line = { labels: '11,42,19,37', d: 'M100,100 L120,38 L140,84 L160,48' };
  assert.equal(checkSeries(line, before[0]).length, 4);
  assert.throws(() => checkSeries(line, before[1]));
  for (const change of [
    { labels: '11,41,19,37' }, { labels: '11,,19,37' },
    { d: 'M100,100 L140,84 L160,48' }, { d: 'M100,100 L121,38 L129,84 L160,48' },
    { d: 'M100,100 L120,38 L140,12 L160,48' }
  ]) assert.throws(() => checkSeries({ ...line, ...change }, before[0]));
});

test('one wrong height fails even where the order and slopes are unchanged', () => {
  const lines = before.map(series => series.map(({ value }) => ({ y: Math.round(360 - 2.3 * value) })));
  checkHeights(lines, before);
  lines[0][1].y += 8;
  assert.throws(() => checkHeights(lines, before));
});

test('tooltip order is irrelevant but both item associations must match', () => {
  const rows = [{ item: '202', text: 'Example B: 72' }, { item: '101', text: 'Example A: 37' }];
  const pair = before.map(series => series.at(-1));
  checkHint(rows, ids, pair);
  assert.throws(() => checkHint(rows, ids, pair.toReversed()));
  assert.throws(() => checkHint([rows[0]], ids, pair));
  assert.throws(() => checkHint([rows[0], rows[0]], ids, pair));
});

test('units follow each item, slopes use raw bytes even across the KB boundary', () => {
  const expected = unitSeries(5000, 4);
  const line = { labels: '768 B,1.5 KB,512 B,2 KB', d: 'M100,100 L120,40 L140,120 L160,0' };
  checkSeries(line, expected[1]);
  for (const bad of ['1536 KB', '1.5 B', '1.5', '1.536 KB']) {
    assert.throws(() => checkSeries({ ...line, labels: line.labels.replace('1.5 KB', bad) }, expected[1]));
  }
  const pair = expected.map(series => series.at(-1));
  const rows = [{ item: '101', text: 'Example A: 75%' }, { item: '202', text: 'Example B: 2 KB' }];
  checkHint(rows, ids, pair);
  rows[0].text = 'Example A: 75';
  assert.throws(() => checkHint(rows, ids, pair));
  checkCards(['75.00', '2.00'], expected, ['%', 'KB']);
  assert.throws(() => checkCards(['75.00', '2.00'], expected, ['%', 'B']));
  assert.throws(() => checkCards(['75.00', '2048.00'], expected, ['%', 'KB']));
});

test('cards reject previous, swapped, fractional, missing and malformed readings', () => {
  checkCards(['37.00', '72,00'], before);
  checkCards(['29', '88'], after);
  for (const pair of [['37', '72'], ['88', '29'], ['29.50', '88'], ['', '88'], ['29', 'No data'], ['29', '88x']]) {
    assert.throws(() => checkCards(pair, after));
  }
});
