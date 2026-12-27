// SPDX-License-Identifier: MIT OR Apache-2.0
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { checkHeights, checkHint, checkSeries, until } from './dashboard_values.mjs';
import { checkStroke } from './dashboard_style.mjs';
import { configureDetails, verifyDetails, checkControls } from './dashboard_details.mjs';
import { signed } from './dashboard_signed.mjs';
import { aggregation } from './dashboard_aggregation.mjs';

export function fourSeries(epoch) {
  return [
    [6, 12, 8, 14, 9, 13], [25, 19, 29, 21, 32, 27],
    [43, 54, 46, 57, 51, 59], [82, 73, 91, 76, 88, 84]
  ].map(values => values.map((value, i) => ({ value, clock: epoch - 1320 + 180 * i, ns: 0 })));
}

const colors = ['B32649', '087C52', '1769AF', '803FA5'];

export function checkFourBindings(fields, items) {
  assert.equal(fields.filter(f => /^ds\.\d+\.itemids\.\d+$/.test(f.name)).length, 4);
  for (const [i, id] of items.entries()) {
    const ds = 'ds.' + Math.floor(i / 2);
    const field = name => fields.find(f => f.name === ds + '.' + name + '.' + (i % 2));
    assert(String(field('itemids')?.value) === id, 'Incorrect row binding');
    assert.equal(field('color')?.value, colors[i]);
  }
}

async function configure(root, axis) {
  for (const [i, color] of colors.entries()) await root.locator('input[type=color]').nth(i).fill('#' + color);
  await root.locator('.axis').nth(1).selectOption(axis);
}

async function verifyGraph(z, items, expected, round) {
  const svg = z.locator('svg.svg-graph');
  await svg.waitFor();
  const lines = [];
  for (const [i, item] of items.entries()) {
    assert(/^\d+$/.test(item));
    const path = svg.locator('g[data-set="line"][data-itemid="' + item + '"] path[label]');
    await path.waitFor();
    const data = await path.evaluate(p => {
      const css = getComputedStyle(p);
      return { labels: p.getAttribute('label'), d: p.getAttribute('d'), color: css.stroke,
        width: parseFloat(css.strokeWidth), opacity: Number(css.strokeOpacity) };
    });
    checkStroke(data, { color: colors[i], width: 1, transparency: 5 });
    lines.push(checkSeries(data, expected[i]));
  }
  assert.equal(await svg.locator('.svg-graph-axis-left:visible').count(), 1);
  assert.equal(await svg.locator('.svg-graph-axis-right:visible').count(), Number(!round));
  if (round) checkHeights(lines, expected);
  else for (const i of [0, 2]) checkHeights(lines.slice(i, i + 2), expected.slice(i, i + 2));
  for (const [j, point] of lines[0].entries()) {
    assert(lines.every(line => line[j].x === point.x));
    const y = [118, 158, 198, 238, 278].find(y => lines.every(line => Math.abs(y - line[j].y) > 14));
    await svg.hover({ position: { x: point.x + 2, y } });
    await until(z, async () => {
      const rows = await z.locator('.svg-graph-hintbox:visible li.has-broadcast-data')
        .evaluateAll(nodes => nodes.map(n => ({ item: n.dataset.itemid, text: n.innerText })));
      checkHint(rows, items, expected.map(s => s[j]));
    });
  }
  await z.mouse.move(1, 1);
}

export async function runFourSeries({ scenario, formats, expected, items, z, rpc, view, create, open, save }) {
  const profile = {
    details: { configure: configureDetails, verify: verifyDetails, controls: checkControls },
    signed, aggregation
  }[scenario];
  const axis = round => profile || round ? 'left' : 'right';
  const setup = async (root, round) => {
    await configure(root, axis(round));
    if (profile) await profile.configure(root, round);
  };
  const results = [];
  for (const fmt of formats) {
    let card = await create(fmt, form => setup(form, 0));
    const rounds = profile?.rounds ?? (profile ? 4 : 2);
    for (let round = 0; round < rounds; round++) {
      if (round) await setup(card.locator(':scope > fieldset'), round);
      const [download] = await Promise.all([
        card.page().waitForEvent('download'), card.locator(':scope > .actions button').first().click()
      ]);
      const d = await save(fmt, await readFile(await download.path()), round > 0);
      assert.equal(d.pages[0].widgets.length, 2);
      const graph = d.pages[0].widgets.find(w => w.type === 'svggraph');
      checkFourBindings(graph.fields, items);
      await view(d.dashboardid);
      if (profile) await profile.verify(z, graph.fields, items, expected, round);
      else await verifyGraph(z, items, expected, round);
      await card.locator(':scope > .actions button').last().click();
      const raw = await rpc('configuration.export', { format: fmt, options: { dashboards: [d.dashboardid] } });
      card = await open(raw, fmt);
      await card.locator('button[id^="editor-list-widget-"]').filter({ hasText: 'Catalog graph' }).click();
      const section = card.locator(':scope > fieldset');
      if (profile) await profile.controls(section, round);
      assert.equal(await section.locator('.axis').nth(1).inputValue(), axis(round));
      assert.deepEqual(await section.locator('input[type=color]').evaluateAll(nodes =>
        nodes.map(n => n.value.slice(1).toUpperCase())), colors);
      results.push({ fmt, round, samples: expected.map(s => s.length) });
    }
    await card.locator(':scope > .actions button').last().click();
  }
  return results;
}
