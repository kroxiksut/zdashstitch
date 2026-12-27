// SPDX-License-Identifier: MIT OR Apache-2.0
// Lab-only assertions for two numeric trapper items in a private test copy.
// Browser login, writes and cleanup belong to the isolated lab harness.
import assert from 'node:assert/strict';
import { readMarkers, staircase } from './dashboard_draw.mjs';
import { checkStroke } from './dashboard_style.mjs';

const samples = [
  [11, 42, 19, 37, 29, 53, 14, 47, 26],
  [86, 63, 97, 72, 88, 61, 92, 79, 99]
];

// Use the VM's clock. Every observation is inside the default last hour and
// falls in a separate graph pixel at the lab viewport width.
export function expectedSeries(epoch, count) {
  assert(Number.isSafeInteger(epoch) && epoch > 1080);
  assert(Number.isInteger(count) && count >= 4 && count <= 9);
  return samples.map(series => series.slice(0, count).map((value, i) => ({
    clock: epoch - 1080 + i * 120, ns: 0, value
  })));
}

export function decimalSeries(epoch, count) {
  const raw = [
    [-6.25, 1.5, 0, -3.124, 4.876, -2.346, 8.234, -4.756, 2.184],
    [45.25, 31.75, 60.125, 37.816, 53.174, 32.564, 49.876, 31.254, 65.436]
  ];
  // Specify the expected card readings independently of the renderer.
  const cards = [
    ['-6.25', '1.50', '0.00', '-3.12', '4.88', '-2.35', '8.23', '-4.76', '2.18'],
    ['45.25', '31.75', '60.13', '37.82', '53.17', '32.56', '49.88', '31.25', '65.44']
  ];
  return expectedSeries(epoch, count).map((series, i) => series.map((p, j) => ({
    ...p, value: raw[i][j], card: cards[i][j]
  })));
}

export function unitSeries(epoch, count) {
  const percent = [20, 85, 10, 75, 25, 90, 30, 95, 20];
  // Raw bytes and the independently expected values after binary scaling.
  const bytes = [768, 1536, 512, 2048, 1280, 1792, 640, 1024, 1536];
  const scaled = [768, 1.5, 512, 2, 1.25, 1.75, 640, 1, 1.5];
  return expectedSeries(epoch, count).map((series, i) => series.map((p, j) => {
    const display = i ? scaled[j] : percent[j];
    return {
      ...p, value: i ? bytes[j] : percent[j], display, card: display.toFixed(2),
      unit: i ? (bytes[j] >= 1024 ? 'KB' : 'B') : '%'
    };
  }));
}

export function gapSeries(epoch, count) {
  assert(Number.isSafeInteger(epoch) && epoch > 2280);
  assert(Number.isInteger(count) && count >= 13 && count <= 18);
  const raw = [
    [12, 26, 0, 33, null, null, null, null, null, 22, 44, 13, 35, 20, 37, 11, 45, 21],
    [85, 63, 97, 72, 88, 61, 92, 79, 99, 65, 93, 76, 80, 68, 96, 71, 84, 62]
  ];
  return raw.map(series => series.slice(0, count).flatMap((value, i) =>
    value === null ? [] : [{ clock: epoch - 2280 + i * 120, ns: 0, value }]
  ));
}

function numeric(text) {
  const clean = String(text).trim();
  assert(/^-?\d+(?:[.,]\d+)?$/.test(clean), 'Missing or unexpected numeric value');
  return Number(clean.replace(',', '.'));
}

export function checkHistory(rows, item, expected) {
  assert.equal(rows.length, expected.length, 'Unexpected number of samples');
  for (const [i, row] of rows.entries()) {
    assert(String(row.itemid) === item, 'Wrong item in history');
    for (const field of ['clock', 'ns', 'value']) {
      assert.equal(numeric(row[field]), expected[i][field], 'Unexpected history ' + field);
    }
  }
}

function checkDisplay(text, point) {
  const match = /^(-?\d+(?:[.,]\d+)?)\s*(%|KB|B)?$/.exec(text.trim());
  assert(match, 'Malformed graph reading');
  assert.equal(match[2], point.unit, 'Wrong graph units');
  assert.equal(numeric(match[1]), point.display ?? point.value, 'Wrong graph reading');
}

function vertices(path, expected) {
  const labels = path.labels.split(',');
  assert.equal(labels.length, expected.length, 'Unexpected number of labels');
  labels.forEach((text, i) => checkDisplay(text, expected[i]));
  const points = path.d.trim().split(/\s+/).map((token, i) => {
    const match = /^([ML])(-?\d+(?:\.\d+)?),(-?\d+(?:\.\d+)?)$/.exec(token);
    assert(match && match[1] === (i === 0 ? 'M' : 'L'), 'Expected a continuous SVG line');
    return { x: Number(match[2]), y: Number(match[3]) };
  });
  assert.equal(points.length, labels.length, 'Missing SVG point');
  return points;
}

export function checkSeries(path, expected) {
  const points = vertices(path, expected);
  const dx = (points.at(-1).x - points[0].x) / (points.length - 1);
  assert(dx > 2, 'Samples occupy the same pixel');
  for (const [i, point] of points.entries()) {
    assert(Math.abs(point.x - points[0].x - dx * i) <= 1, 'Uneven sample spacing');
    if (i > 0) {
      // SVG y increases downward. The two test series never have adjacent ties.
      assert((point.y - points[i - 1].y) * (expected[i].value - expected[i - 1].value) < 0, 'Wrong slope');
    }
  }
  return points;
}

// Split only where the synthetic history deliberately skipped samples.
// The control series supplies the X position for every time slot.
export function checkPaths(paths, series, mode = 0) {
  const segments = [];
  for (const [i, p] of series.entries()) {
    if (!i || p.clock - series[i - 1].clock > 120) segments.push([]);
    segments.at(-1).push(p);
  }
  if (mode && segments.length > 1) {
    assert.equal(segments.length, 2);
    assert.equal(paths.length, 1, 'Expected one continuous path');
    const split = segments[0].length;
    const previous = series[split - 1];
    const extra = mode === 2 ? [{ value: 0 }, { value: 0 }] : mode === 3 ? [previous] : [];
    const points = vertices(paths[0], [...segments[0], ...extra, ...segments[1]]);
    const inserted = points.splice(split, extra.length);
    if (mode === 2) {
      const zero = points[series.findIndex(p => p.value === 0)];
      assert(inserted.every(p => p.y === zero.y), 'Expected the real zero height');
      assert(Math.abs(inserted[0].x - points[split - 1].x) <= 1);
    }
    if (mode === 3) assert.equal(inserted[0].y, points[split - 1].y, 'Expected previous height');
    if (extra.length) assert(Math.abs(inserted.at(-1).x - points[split].x) <= 1);
    return points;
  }
  assert.equal(paths.length, segments.length, 'Unexpected number of SVG segments');
  return paths.flatMap((path, i) => checkSeries(path, segments[i]));
}

export function checkTimeAxis(lines, expected, tolerance = 0) {
  const timeline = new Map(expected[1].map((p, i) => [p.clock, lines[1][i].x]));
  for (const [i, p] of expected[0].entries()) {
    assert(Math.abs(lines[0][i].x - timeline.get(p.clock)) <= tolerance, 'Shifted sample');
  }
}

// Both series share one linear Y axis. Two extreme observations establish
// the scale without assuming any particular chart size or axis padding.
export function checkHeights(lines, expected, styles = []) {
  // Zabbix rounds line/point Y up and truncates positive bar Y. Compare
  // the upper ends of their one-pixel intervals on the same axis.
  const points = lines.flatMap((line, i) => line.map(({ y }, j) => ({
    y: y + (styles[i] === 3 ? 1 : 0), value: expected[i][j].value
  })));
  const low = points.reduce((a, b) => a.value < b.value ? a : b);
  const high = points.reduce((a, b) => a.value > b.value ? a : b);
  assert(low.y > high.y && low.value < high.value);
  for (const { y, value } of points) {
    const fraction = (value - low.value) / (high.value - low.value);
    const position = low.y + fraction * (high.y - low.y);
    assert(Math.abs(y - position) <= 1.001, 'Graph height differs from the shared scale');
  }
}

export function checkCards(readings, expected, units = ['', '']) {
  assert.equal(readings.length, 2);
  for (let i = 0; i < 2; i++) {
    const point = expected[i].at(-1);
    assert.equal(units[i], point.unit ?? '', 'Wrong card units');
    if (point.card !== undefined) {
      assert.equal(readings[i].trim().replace(',', '.'), point.card, 'Wrong card precision or rounding');
    } else {
      assert.equal(numeric(readings[i]), point.value, 'Wrong or stale item value');
    }
  }
}

export function checkHint(rows, items, values) {
  assert.equal(rows.length, items.length, 'Expected every series in the tooltip');
  for (const [i, item] of items.entries()) {
    const matches = rows.filter(row => row.item === item);
    assert.equal(matches.length, 1, 'Missing or repeated tooltip item');
    checkDisplay(matches[0].text.split(':').at(-1), values[i]);
  }
}

export async function until(page, check) {
  const deadline = Date.now() + 10000;
  for (;;) {
    try {
      return await check();
    } catch (error) {
      if (Date.now() >= deadline) throw error;
      await page.waitForTimeout(100);
    }
  }
}

// The caller supplies an already open test dashboard and the two item IDs,
// in expected series order. No rendered host names or item IDs are logged.
export async function verifyDashboardValues(page, items, expected, updated, mode = 0, draws = [0], appearance) {
  const dual = appearance && appearance[0].axis !== appearance[1].axis;
  const styles = items.map((_, i) => draws[i] ?? draws[0]);
  const modes = styles.map((d, i) => d === 1 || d === 3 ? 0 : Array.isArray(mode) ? mode[i] : mode);
  assert(items.length === 2 && items[0] !== items[1]);
  const widget = title => page.locator('.dashboard-grid-widget').filter({ hasText: title });
  const svg = widget('Catalog graph').locator('svg.svg-graph');
  await svg.waitFor({ state: 'visible' });
  const cards = ['Reading A', updated ? 'New B' : 'Reading B'].map(
    title => widget(title).locator('.item-value-content')
  );
  for (const card of cards) await card.waitFor({ state: 'visible' });
  const lines = await until(page, async () => {
    const readings = await Promise.all(cards.map(card => card.evaluate(node => ({
      number: [...node.querySelectorAll('.value, .decimals')].map(e => e.innerText.trim()).join(''),
      unit: node.closest('.item-value').querySelector('.units')?.innerText.trim() ?? ''
    }))));
    checkCards(readings.map(r => r.number), expected, readings.map(r => r.unit));
    const groups = svg.locator('g[data-set][data-itemid]');
    assert.equal(await groups.count(), 2);
    const result = [];
    for (const [i, item] of items.entries()) {
      assert(/^\d+$/.test(item));
      const group = svg.locator('g[data-set][data-itemid="' + item + '"]');
      const style = styles[i];
      assert.equal(await group.getAttribute('data-set'), ['line', 'points', 'staircase', 'bar'][style]);
      assert(await group.isVisible());
      if (style === 1 || style === 3) {
        result.push(await readMarkers(group, expected[i], style));
        continue;
      }
      const paths = group.locator('path[label]');
      if (appearance) {
        checkStroke(await paths.first().evaluate(p => {
          const css = getComputedStyle(p);
          return { color: css.stroke, width: parseFloat(css.strokeWidth),
            opacity: Number(css.strokeOpacity) * Number(css.opacity) };
        }), appearance[i]);
      }
      for (const path of await paths.all()) assert(await path.isVisible(), 'Series not visible');
      const raw = await paths.evaluateAll(nodes => nodes.map(p => ({
        labels: p.getAttribute('label'), d: p.getAttribute('d')
      })));
      result.push(checkPaths(style === 2 ? raw.map(staircase) : raw, expected[i], modes[i]));
    }
    checkTimeAxis(result, expected, styles.includes(3) ? 1.5 : 0);
    if (appearance) {
      for (const axis of ['left', 'right']) {
        const shown = appearance.some(style => style.axis === axis);
        assert.equal(await svg.locator('.svg-graph-axis-' + axis + ':visible').count(), Number(shown));
      }
    }
    if (dual) {
      result.forEach((line, i) => checkHeights([line], [expected[i]]));
      const spans = result.map(line => Math.max(...line.map(p => p.y)) - Math.min(...line.map(p => p.y)));
      assert(spans[0] > 120 && spans[1] > 120, 'Expected two independently scaled axes');
    } else checkHeights(result, expected, styles);
    return result;
  });

  // Hover between the lines, just past each X coordinate. Hovering directly
  // on a point makes Zabbix restrict the hint to that series only.
  const hints = page.locator('.svg-graph-hintbox:visible li.has-broadcast-data');
  const slots = lines[1].flatMap((point, i, line) => {
    const steps = i + 1 < line.length ? (expected[1][i + 1].clock - expected[1][i].clock) / 120 : 1;
    return Array.from({ length: steps }, (_, k) => ({
      i, x: point.x + (k ? Math.round((line[i + 1].x - point.x) * k / steps) : 0)
    }));
  });
  for (const { i, x } of slots) {
    const other = lines[1][i];
    // Inside a gap Zabbix selects the most recent point to the left for
    // each series independently. This is not a new sample in history.
    const j = expected[0].findLastIndex(p => p.clock <= expected[1][i].clock);
    const point = lines[0][j];
    if (!dual) assert(point.y > other.y, 'The low series must be below the high series');
    const y = dual ? [120, 185, 240].find(v => Math.abs(v - point.y) > 15 && Math.abs(v - other.y) > 15)
      : Math.round((point.y + other.y) / 2);
    await svg.hover({ position: { x: x + 2, y } });
    await until(page, async () => {
      const rows = await hints.evaluateAll(nodes => nodes.map(n => ({ item: n.dataset.itemid, text: n.innerText })));
      // The zero path drops within a pixel of the last real point.
      // Our cursor is two pixels to its right, already on that plateau.
      checkHint(rows, items, expected.map((series, s) => {
        const n = s ? i : j;
        const gap = series[n + 1]?.clock - series[n].clock > 120;
        return gap && modes[s] === 2 ? { value: 0 } : series[n];
      }));
    });
  }
  await page.mouse.move(1, 1);
}
