// SPDX-License-Identifier: MIT OR Apache-2.0

import { render } from 'svelte/server';
import { expect, it } from 'vitest';

import cases from '../../../../tests/universal_graph_audit_cases.json';
import baseline from '../../../../crates/zabbix/tests/fixtures/fixed_global_view_raw.json';
import type { ConnectionProfile } from '../connections/client';
import { createI18n } from '../i18n';
import type { OfflineDashboard, PortablePageWidget } from '../library/client';
import { allowsPortableUpdateIntent, fixedGlobalViewGraphRowCount } from './model';
import PortablePublication from './PortablePublication.svelte';

const i18n = createI18n('en');
const profile: ConnectionProfile = {
  local_id: 'audit-connection', mode: 'read_write', context_generation: 1, name: 'Synthetic server',
  endpoint_display: '', api_url_display: '', plain_http: false, auth_method: 'password',
  secret_storage: 'none', username: null, trust: 'system', ca_ref: null, ca_fingerprints: [],
  last_check: { at: null, server_version: '8.0.0', result_code: null }, state: 'connected',
  default_password_warning_hidden: false, secret_in_memory: true
};

function draft(testCase: typeof cases[number], prefix: string): OfflineDashboard {
  const widgets: PortablePageWidget[] = baseline.pages[0].widgets.map(wire => ({
    id: wire.type,
    type: 'zabbix',
    widget_type: wire.type,
    name: wire.name,
    header: Number(wire.view_mode) === 1 ? 'hidden' : undefined,
    registry_state: 'known',
    layout: { mode: 'fixed', x: wire.x, y: wire.y, w: wire.width, h: wire.height },
    fields: wire.fields.filter(field => !field.name.startsWith('ds.')).map(field => ({
      name: field.name,
      field_type: Number(field.type),
      registry_state: 'known',
      value: Number(field.type) === 4 ? {
        kind: 'metric', catalog: 'memory', metric: `metric-${field.value}`,
        hosts: { role: 'servers', selection: 'slot', slot_id: 'source-0' }
      } :
        Number(field.type) === 3 ? { kind: 'host', role: 'servers', selection: 'slot', slot_id: 'source-0' } :
        Number(field.type) === 0 ? { kind: 'integer', value: Number(field.value) } : { kind: 'string', value: field.value }
    }))
  }));
  const [top, item, system, clock, graph] = widgets;
  if (top.type !== 'zabbix' || item.type !== 'zabbix' || system.type !== 'zabbix' ||
      clock.type !== 'zabbix' || graph.type !== 'zabbix' ||
      system.layout.mode !== 'fixed' || clock.layout.mode !== 'fixed') throw new Error('Audit widgets');
  const field = (name: string, field_type: number, value: Record<string, unknown>) =>
    ({ name, field_type, registry_state: 'known', value });
  if (testCase.id === 'ordinary-uneven-datasets') {
    graph.fields = graph.fields.filter(value => typeof value === 'object' && value !== null &&
      'name' in value && (value.name === 'legend' || value.name === 'show_hostnames'));
  }
  let row = 0;
  graph.fields = [...graph.fields, ...testCase.datasets.flatMap((count, dataset) => [
    field(`ds.${dataset}.dataset_type`, 0, { kind: 'integer', value: 0 }),
    ...Array.from({ length: count }, (_, index) => {
      const current = row++;
      return [
        field(`ds.${dataset}.itemids.${index}`, 4, {
          kind: 'metric', catalog: 'memory', metric: `metric-${201 + current}`,
          hosts: { role: 'servers', selection: 'slot', slot_id: `source-${testCase.id === 'same-host' ? 0 : current}` }
        }),
        field(`ds.${dataset}.color.${index}`, 1, { kind: 'string', value: ['ABCDEF', '414243', '00AA77'][current % 3] })
      ];
    }).flat()
  ])];
  const addedClock = {
    id: 'added-clock', type: 'zabbix', widget_type: 'clock', name: 'Clock', registry_state: 'known',
    layout: { mode: 'fixed', x: 0, y: 0, w: 18, h: 4 }, fields: []
  } satisfies PortablePageWidget;
  const pages = [{ id: 'page-0', name: '', display_period: 0, widgets }];
  switch (testCase.id) {
    case 'graph-title': graph.name = 'Renamed graph'; break;
    case 'show-header': delete graph.header; break;
    case 'array-order': widgets.reverse(); break;
    case 'grid-order': [system.layout.y, clock.layout.y] = [clock.layout.y, system.layout.y]; break;
    case 'extra-clock': widgets.push({ ...addedClock, layout: { ...addedClock.layout, x: 24 } }); break;
    case 'clock-page': pages.push({ id: 'page-1', name: 'Clock page', display_period: 0, widgets: [addedClock] }); break;
    case 'unknown-widget': system.widget_type = 'unknown-widget'; system.registry_state = 'unknown'; break;
  }
  const metrics = [91, ...Array.from({ length: row }, (_, index) => 201 + index)].map(id => ({
    id: `metric-${id}`, name: `metric-${id}`, origin: 'template_item', value_type: 'numeric_unsigned',
    units: 'B', selector: { kind: 'key' as const, value: `${prefix}.memory.${id}` }
  }));
  return {
    local_id: 'audit', revision: 1,
    bundle: { catalogs: { memory: { source: { template_name: `${prefix} memory` }, metrics } }, project: {
      kind: 'dashboard', catalogs: [{ id: 'memory', file: 'metrics/memory.yaml' }],
      roles: { servers: { cardinality: 'many', slots: Array.from({ length: row }, (_, index) => `source-${index}`) } },
      root: { id: 'audit', name: baseline.name, pages } } }
  };
}

for (const testCase of cases) {
  it(`universal graph audit: ${testCase.id}`, () => {
    for (const prefix of ['clickhouse', 'synthetic']) {
      const input = draft(testCase, prefix);
      const rows = fixedGlobalViewGraphRowCount(input, '8.0.0');
      const { body } = render(PortablePublication, { props: {
        i18n, draft: input, enabled: true, profile,
        active: { local_id: profile.local_id, mode: 'read_write', context_generation: 1 }
      } });
      const blocked = body.includes(i18n.t('publication.portable.fixed_graph_create_unavailable'));
      const privateCreate = body.includes(i18n.t('publication.access.private_mixed_create'));
      const appendPage = body.includes(i18n.t('publication.portable.choose_target'));
      expect({
        rows,
        create: blocked ? 'blocked' : privateCreate ? 'private' : 'generic',
        update: allowsPortableUpdateIntent(rows, 'update_created'),
        appendPage,
        appendWidgets: allowsPortableUpdateIntent(rows, 'append_widgets')
      }).toEqual({ rows: testCase.uiRows, create: testCase.uiCreate, update: testCase.uiUpdate,
        appendPage: testCase.uiRows === null, appendWidgets: testCase.uiAppendWidgets });
    }
  });
}
