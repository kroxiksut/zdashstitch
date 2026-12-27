// SPDX-License-Identifier: MIT OR Apache-2.0
// Opt-in integration test for an authorized, isolated lab. No connection
// details, credentials, application bootstrap URLs or browser profiles here.
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import {
  checkHistory, decimalSeries, expectedSeries, gapSeries, unitSeries, verifyDashboardValues
} from './dashboard_values.mjs';
import { refreshSeries, verifyRefresh } from './dashboard_refresh.mjs';
import { fourSeries, runFourSeries } from './dashboard_multi.mjs';
import { signedSeries } from './dashboard_signed.mjs';
import { aggregationSeries } from './dashboard_aggregation.mjs';
import { setStyles, checkControls, checkStyleFields, styles } from './dashboard_style.mjs';
import {
  combinations, checkDrawTypes, checkModes, datasetSeries, datasetWidgets, drawings, drawTypes, gapModes, selectGraph
} from './dashboard_datasets.mjs';

const key = 'zds.test.value';
const catalogs = ['Example One', 'Example Two'];
const formats = ['yaml', 'json', 'xml'];
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));

async function history(rpc, items, expected, types) {
  for (const [i, id] of items.entries()) {
    const rows = await rpc('history.get', {
      history: types[i], itemids: [id], output: ['itemid', 'clock', 'ns', 'value'],
      sortfield: 'clock', sortorder: 'ASC'
    });
    if (rows.length < expected[i].length) return false;
    // history.get sorts by second. Dense observations can share a second.
    checkHistory(rows.sort((a,b) => a.clock - b.clock || a.ns - b.ns), id, expected[i]);
  }
  return true;
}

async function appendSamples(rpc, items, expected, start, types) {
  let pending = expected.flatMap((series, i) => series.slice(start[i]).map(p => ({
    clock: p.clock, ns: p.ns, itemid: items[i], value: String(p.value)
  })));
  // A new trapper can take a cache refresh to become available. Retry only
  // explicit per-row rejections, never an ambiguous or successful push.
  for (let attempt = 0; pending.length; attempt++) {
    assert(attempt < 30, 'New trapper did not become available');
    const { data } = await rpc('history.push', pending);
    assert.equal(data.length, pending.length);
    pending = pending.filter((sample, i) => {
      if (data[i].error) return true;
      assert(String(data[i].itemid) === sample.itemid, 'Unexpected push result');
      return false;
    });
    if (pending.length) await pause(3000);
  }
  for (let i = 0; i < 30; i++) {
    if (await history(rpc, items, expected, types)) return;
    await pause(1000);
  }
  assert.fail('Timed out waiting for the complete history');
}

async function loadCatalogs(editor, types, units) {
  const templates = catalogs.map((template, i) => ({
    template, items: [
      { key, name: 'Synthetic value', value_type: types[i] === 0 ? 'FLOAT' : 'UNSIGNED', units: units[i] },
      { key: 'zds.test.text', name: 'Text', value_type: 'TEXT' }
    ]
  }));
  const buffer = Buffer.from(JSON.stringify({ zabbix_export: { version: '8.0', templates } }));
  await editor.locator('#template-import-file').setInputFiles({
    name: 'metrics.json', mimeType: 'application/json', buffer
  });
  const form = editor.locator('#template-import');
  await form.locator('.actions button').first().click();
  await form.locator('[aria-live] button').click();
  await form.locator('.preview').waitFor({ state: 'hidden' });
}

async function openFile(editor, raw, fmt) {
  await editor.locator('#dashboard-file-open').setInputFiles({
    name: 'original.' + fmt, mimeType: 'application/octet-stream', buffer: Buffer.from(raw)
  });
  return editor.locator('section.dashboard-file');
}

async function editCopy(editor, raw, fmt, name, hosts, { initialMode, draw = 0, appearance, configure }) {
  const card = await openFile(editor, raw, fmt);
  await card.locator('input[maxlength="255"]').first().fill(name);
  const form = card.locator('details.file-metrics');
  await form.locator('summary').click();
  const select = async (rowNumber, index, graph) => {
    const row = form.locator('.series').nth(rowNumber);
    await row.locator('.catalog option').nth(2).waitFor({ state: 'attached' });
    assert.equal(await row.locator('.catalog option').count(), 3, 'Expected an isolated library');
    const option = row.locator('.catalog option').filter({ hasText: catalogs[index % catalogs.length] });
    await row.locator('.catalog').selectOption(await option.getAttribute('value'));
    await row.locator('input[list]').fill(hosts[index]);
    await row.locator('select.metric:enabled').waitFor();
    assert.equal(await row.locator('select.metric option').count(), graph ? 2 : 3);
    await row.locator('input[type=search]').fill(key);
    await row.locator('select.metric').selectOption({ index: 1 });
  };
  const add = async (title, index) => {
    await form.locator('input[maxlength="200"]').fill(title);
    await form.locator('.insert').click();
    await card.locator('#editor-list-widget-file-' + index).waitFor();
  };
  await select(0, 0, true);
  if (configure) {
    assert.equal(hosts.length, 4);
    await form.locator('.more').click();
    await select(1, 1, true);
    await form.locator('.add-set').click();
    await select(2, 2, true);
    await form.locator('.more').last().click();
    await select(3, 3, true);
    await configure(form);
    await add('Catalog graph', 1);
    return card;
  }
  const multiple = Array.isArray(initialMode);
  await form.locator(multiple ? 'button.add-set' : 'button.more').click();
  if (multiple) {
    assert(await form.locator('.insert').isDisabled());
    await form.locator('.drop-set').last().click();
    assert.equal(await form.locator('.dataset').count(), 1);
    await form.locator('.add-set').click();
  }
  await select(1, 1, true);
  if (multiple) {
    for (const [i, mode] of initialMode.entries()) {
      await form.locator('.gap-mode').nth(i).selectOption(gapModes[mode]);
      await form.locator('.draw-type').nth(i).selectOption(drawTypes[draw[i]]);
    }
  } else if (initialMode !== undefined) {
    assert.equal(await form.locator('.gap-mode').inputValue(), 'none');
    await form.locator('.gap-mode').selectOption(gapModes[initialMode]);
    assert.equal(await form.locator('.draw-type').inputValue(), 'line');
    await form.locator('.draw-type').selectOption(drawTypes[draw]);
  }
  if (appearance) await setStyles(form, appearance);
  await add('Catalog graph', 1);
  await form.locator('.widget-kind').selectOption('item');
  assert.equal(await form.locator('.gap-mode').count(), 0);
  assert.equal(await form.locator('.draw-type').count(), 0);
  await select(0, 0, false);
  await add('Reading A', 2);
  await select(0, 1, false);
  await add('Reading B', 3);
  return card;
}

async function importCopy(z, list, fmt, buffer, source, name, update, find, created) {
  await list();
  await z.locator('button.js-import').first().click();
  const file = z.locator('#import_file');
  await file.waitFor({ state: 'attached' });
  const form = z.locator('.overlay-dialogue').filter({ has: file });
  for (const [rule, enabled] of [['updateExisting', update], ['createMissing', !update]]) {
    const box = form.locator('input[type=checkbox][name*="dashboards"][name*="' + rule + '"]');
    if (await box.isChecked() !== enabled) await box.evaluate(el => el.click());
    assert.equal(await box.isChecked(), enabled);
  }
  await file.setInputFiles({ name: 'copy.' + fmt, mimeType: 'application/octet-stream', buffer });
  await form.locator('button.js-import').click();
  const diff = z.locator('.overlay-dialogue:visible').nth(1);
  await diff.waitFor();
  const text = await diff.innerText();
  assert(text.includes(name) && !text.includes(source), 'Unexpected import target');
  assert.equal(await diff.locator('.msg-warning, .msg-bad').count(), 0);
  const previous = await find(name);
  if (update) assert(previous && created.has(previous.dashboardid));
  else assert(!previous);
  await diff.locator('button.js-import').click();
  await z.locator('.msg-good:visible').first().waitFor();
  const result = await find(name);
  assert(result);
  if (update) assert(result.dashboardid === previous.dashboardid);
  else created.add(result.dashboardid);
  return result;
}

function checkBindings(d, original, items, update, split) {
  assert(d.userid === original.userid && d.private === original.private);
  assert.deepEqual(d.users, original.users);
  assert.deepEqual(d.userGroups, original.userGroups);
  assert.equal(d.pages.length, 2);
  assert.equal(d.pages[1].widgets[0].name, 'Keep clock');
  const widgets = d.pages[0].widgets;
  assert.equal(widgets.length, 4);
  const graph = widgets.find(w => w.type === 'svggraph');
  assert(graph?.name === 'Catalog graph' && Number(graph.x) === 12);
  const field = (w, n) => String(w.fields.find(f => f.name === n).value);
  for (const [i, title] of ['Reading A', update ? 'New B' : 'Reading B'].entries()) {
    const card = widgets.find(w => w.type === 'item' && w.name === title);
    assert(card && Number(card.x) === 48 + 12 * i);
    assert(field(graph, split ? 'ds.' + i + '.itemids.0' : 'ds.0.itemids.' + i) === items[i], 'Wrong graph source');
    assert(field(card, 'itemid.0') === items[i], 'Wrong card source');
  }
}

// Supply a signed-in Playwright page on the test VM, a matching lab RPC
// function, and an isolated ZDashstitch page with its empty library open.
// list() opens the lab dashboard list. view(id) opens a dashboard on that VM.
export async function runDashboardValuesLab({ z, editor, rpc, list, view }, scenario = 'unsigned') {
  const scenarios = {
    unsigned: expectedSeries, refresh: refreshSeries, decimal: decimalSeries, units: unitSeries, gaps: gapSeries,
    multi: fourSeries,
    details: fourSeries,
    signed: signedSeries,
    aggregation: aggregationSeries,
    referenceModes: gapSeries, editorModes: gapSeries, datasets: datasetSeries,
    mixedDraw: datasetSeries, catalogDraw: gapSeries, catalogSets: datasetSeries, styles: datasetSeries
  };
  assert(Object.hasOwn(scenarios, scenario));
  const refresh = scenario === 'refresh';
  const mixed = scenario === 'mixedDraw';
  const catalogDraw = scenario === 'catalogDraw';
  const styled = scenario === 'styles';
  const catalogSets = scenario === 'catalogSets' || styled;
  const split = scenario === 'datasets' || mixed || catalogSets;
  const initialModes = mixed || catalogSets ? [2, 3] : [0, 0];
  const drawPairs = catalogSets ? [[2, 0], [0, 2]] : drawings;
  const multi = ['multi', 'details', 'signed', 'aggregation'].includes(scenario);
  const types = Array(multi ? 4 : 2).fill(['signed', 'decimal'].includes(scenario) ? 0 : 3);
  const units = scenario === 'units' ? ['%', 'B'] : [];
  const seriesFor = scenarios[scenario];
  assert.equal(await rpc('apiinfo.version', {}), '8.0.0');
  await z.setViewportSize({ width: 1720, height: 960 });
  await loadCatalogs(editor, types, units);
  const prefix = 'ZDS-Values-' + randomUUID();
  const source = prefix + '-source';
  const names = [source, ...formats.map(fmt => prefix + '-' + fmt)];
  const read = () => rpc('dashboard.get', {
    filter: { name: names }, output: 'extend', selectPages: 'extend', selectUsers: 'extend', selectUserGroups: 'extend'
  });
  const find = async name => (await read()).find(d => d.name === name);
  assert.equal((await read()).length, 0);
  const created = new Set();
  const hosts = types.map((_, i) => prefix + '-' + 'ABCD'[i]);
  const hostids = [];
  const items = [];
  const results = [];
  const groupid = (await rpc('hostgroup.create', { name: prefix })).groupids[0];
  try {
    for (const [i, host] of hosts.entries()) {
      const hostid = (await rpc('host.create', { host, status: 0, groups: [{ groupid }] })).hostids[0];
      hostids.push(hostid);
      const item = await rpc('item.create', {
        hostid, name: 'Synthetic value', key_: key, type: 2, value_type: types[i], units: units[i],
        delay: '0', trapper_hosts: '127.0.0.1'
      });
      items.push(item.itemids[0]);
    }
    const sourceId = (await rpc('dashboard.create', {
      name: source, private: 1, auto_start: 1, display_period: 30,
      pages: [
        { name: 'Overview', widgets: [
          { type: 'clock', name: 'Clock', width: 12, height: 4, x: 0, y: 0 },
          ...(split && !catalogSets ? datasetWidgets(items, initialModes) : [])
        ] },
        { name: 'Keep', display_period: 60, widgets: [{ type: 'clock', name: 'Keep clock', width: 8, height: 3, x: 4, y: 3 }] }
      ]
    })).dashboardids[0];
    created.add(sourceId);
    const original = await find(source);
    assert(original.dashboardid === sourceId);
    const epoch = Math.floor(Date.parse((await z.request.get(z.url())).headers().date) / 1000);
    if (multi) {
      const expected = seriesFor(epoch);
      await appendSamples(rpc, items, expected, items.map(() => 0), types);
      return await runFourSeries({
        scenario, formats, expected, items, z, rpc, view,
        create: async (fmt, configure) => {
          const raw = await rpc('configuration.export', { format: fmt, options: { dashboards: [sourceId] } });
          return editCopy(editor, raw, fmt, prefix + '-' + fmt, hosts, { configure });
        },
        open: (raw, fmt) => openFile(editor, raw, fmt),
        save: async (fmt, bytes, update) => {
          const copy = await importCopy(z, list, fmt, bytes, source, prefix + '-' + fmt, update, find, created);
          assert.deepEqual(await find(source), original);
          assert(await history(rpc, items, expected, types));
          assert.equal(copy.pages[1].widgets[0].name, 'Keep clock');
          return copy;
        }
      });
    }
    let lengths = [0, 0];
    const reference = scenario === 'referenceModes';
    const controls = split || catalogDraw || scenario === 'editorModes';
    const modes = mixed || catalogSets ? drawPairs.map(() => initialModes) : split ? combinations
      : catalogDraw ? [1] : reference ? [0, 1, 2, 3] : controls ? [1, 2, 3, 0] : [0, 0];
    let count = split ? 8 : seriesFor === gapSeries ? 13 : 4;
    for (const fmt of reference ? ['json'] : formats) {
      const name = prefix + '-' + fmt;
      const raw = await rpc('configuration.export', { format: fmt, options: { dashboards: [sourceId] } });
      assert(raw.includes(source));
      let card = split && !catalogSets ? await openFile(editor, raw, fmt)
        : await editCopy(editor, raw, fmt, name, hosts, {
          initialMode: controls ? modes[0] : undefined,
          draw: catalogSets ? drawPairs[0] : catalogDraw ? 2 : 0,
          appearance: styled ? styles[0] : undefined
        });
      let selectors;
      if (split) {
        await card.locator('input[maxlength="255"]').first().fill(name);
        selectors = await selectGraph(card, initialModes, catalogSets ? drawPairs[0] : undefined);
      }
      if (refresh) await card.locator('input[type="checkbox"]').first().uncheck();
      for (const [round, mode] of modes.entries()) {
        const update = round > 0;
        const rename = !controls && update;
        if (rename) await card.locator('input[maxlength="255"]').nth(2).fill('New B');
        const draws = mixed || catalogSets ? drawPairs[round] : catalogDraw ? [2] : undefined;
        if (mixed || catalogSets) {
          const types = card.locator(':scope > fieldset .draw-type');
          if (!catalogSets || update) {
            for (const [i, draw] of draws.entries()) await types.nth(i).selectOption(drawTypes[draw]);
          }
        } else if (split) {
          const previous = modes[round - 1] ?? [0, 0];
          const index = mode.findIndex((value, i) => value !== previous[i]);
          await selectors.nth(index).selectOption(gapModes[mode[index]]);
        } else if (controls && update) await selectors.selectOption(gapModes[mode]);
        const appearance = styled ? styles[round] : undefined;
        if (appearance && update) await setStyles(card.locator(':scope > fieldset'), appearance);
        const expected = seriesFor(epoch, count);
        await appendSamples(rpc, items, expected, lengths, types);
        lengths = expected.map(series => series.length);
        const [download] = await Promise.all([
          editor.waitForEvent('download'), card.locator(':scope > .actions button').first().click()
        ]);
        let bytes = await readFile(await download.path());
        if (reference) {
          // Independent native reference. Never use this injection for editor tests.
          const json = JSON.parse(bytes);
          const graph = json.zabbix_export.dashboards[0].pages[0].widgets.find(w => w.type === 'svggraph');
          assert(!graph.fields.some(f => f.name.endsWith('.missingdatafunc')));
          graph.fields.push({ type: 'INTEGER', name: 'ds.0.missingdatafunc', value: String(mode) });
          bytes = Buffer.from(JSON.stringify(json));
        }
        assert(!bytes.includes(source) && bytes.includes(name) && bytes.includes(key));
        assert(hosts.every(host => bytes.includes(host)));
        const d = await importCopy(z, list, fmt, bytes, source, name, update, find, created);
        checkBindings(d, original, items, rename, split);
        assert(await history(rpc, items, expected, types), 'Incomplete history after import');
        await view(d.dashboardid);
        if (reference || controls) {
          const fields = d.pages[0].widgets.find(w => w.type === 'svggraph').fields;
          checkModes(fields, split ? mode : [mode]);
          if (draws) checkDrawTypes(fields, draws);
          if (appearance) checkStyleFields(fields, appearance);
        }
        await verifyDashboardValues(z, items, expected, rename, mode, draws, appearance);
        assert.deepEqual(await find(source), original, 'Source dashboard changed');
        const cards = expected.map(series => {
          const p = series.at(-1);
          return p.unit ? p.card + ' ' + p.unit : p.card ?? p.value;
        });
        const result = { fmt, update, count, cards };
        if (seriesFor === gapSeries || split) result.samples = lengths;
        if (reference || controls) result.mode = mode;
        if (draws) result.draws = draws;
        if (refresh && update) {
          assert.equal(Number(d.auto_start), 0);
          const next = refreshSeries(epoch, count + 1);
          result.refresh = await verifyRefresh(z, items, next, () => appendSamples(rpc, items, next, lengths, types));
          lengths = next.map(series => series.length);
          assert(await history(rpc, items, next, types));
          assert.deepEqual(await find(name), d, 'Dashboard was modified during observation');
          count++;
        }
        results.push(result);
        if (controls) {
          // Re-open the native export to exercise the edit path independently
          // of the catalog form and its local action history.
          await card.locator(':scope > .actions button').last().click();
          const saved = await rpc('configuration.export', { format: fmt, options: { dashboards: [d.dashboardid] } });
          card = await openFile(editor, saved, fmt);
          selectors = await selectGraph(card, split ? mode : [mode], draws);
          if (appearance) await checkControls(card.locator(':scope > fieldset'), appearance);
        }
        if (!reference && !controls) count++;
      }
      await card.locator(':scope > .actions button').last().click();
    }
    return results;
  } finally {
    try {
      const ids = (await read()).filter(d => created.has(d.dashboardid)).map(d => d.dashboardid);
      if (ids.length) await rpc('dashboard.delete', ids);
      assert.equal((await read()).length, 0, 'Unconfirmed test dashboard remains');
    } finally {
      if (hostids.length) {
        await rpc('host.delete', hostids);
        assert.equal((await rpc('host.get', { hostids })).length, 0);
      }
      await rpc('hostgroup.delete', [groupid]);
      assert.equal((await rpc('hostgroup.get', { groupids: [groupid] })).length, 0);
    }
  }
}
