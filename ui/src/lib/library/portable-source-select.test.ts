import { render } from 'svelte/server';
import { describe, expect, it, vi } from 'vitest';
import { createI18n } from '../i18n';
import type { OfflineDashboard } from './client';
import PortableSourceSelect, { portableSourceLabel, type PortableSourceEntry } from './PortableSourceSelect.svelte';

const draft: OfflineDashboard = {
  local_id: 'db-synthetic', revision: 1,
  bundle: {
    catalogs: {},
    project: {
      kind: 'dashboard', roles: {}, catalogs: [],
      root: {
        id: 'memory', name: 'Memory', pages: [{
          id: 'metrics', name: 'Metrics', widgets: [
            { type: 'graph', id: 'graph', title: 'Memory', layout: { mode: 'auto', w: 36, h: 5 }, expansion: 'series_per_host', series: [] },
            { type: 'item_value', id: 'card', title: 'Memory', layout: { mode: 'auto', w: 12, h: 5 }, expansion: 'widget_per_host',
              metric: { catalog: 'example', metric: 'memory' }, hosts: { role: 'nodes', selection: 'all' } }
          ]
        }]
      }
    }
  }
};

const entries: PortableSourceEntry[] = [0, 1].map((widget_index) => ({
  page_index: 0, widget_index, field_index: 0, page_name: 'Metrics', widget_name: 'Memory',
  field_name: null, role: 'nodes', slot: 'first', metric_name: 'Memory used', source_key: null
}));

describe('portable source select', () => {
  it.each(['en', 'ru'] as const)('distinguishes identical titles and sources by widget type in %s', (locale) => {
    const i18n = createI18n(locale);
    const { body } = render(PortableSourceSelect, { props: {
      i18n, draft, entries, selected: 1, disabled: true, onchange: () => false
    } });
    expect(body).toContain(i18n.t('portable_lld.field'));
    expect(body).toMatch(/<select[^>]*\bdisabled\b/);
    const graph = portableSourceLabel(i18n, draft, entries[0]);
    const card = portableSourceLabel(i18n, draft, entries[1]);
    expect(graph).toContain(i18n.t('widget.type.svggraph'));
    expect(card).toContain(i18n.t('widget.type.item'));
    expect(body).toContain(graph);
    expect(body).toContain(card);
    expect(body).toMatch(/<option value="0">/);
    expect(body).toMatch(/<option value="1" selected=""/);
  });

  it('uses the widget at the source address in the newly loaded revision', () => {
    const i18n = createI18n('en');
    const revised = structuredClone(draft);
    revised.revision++;
    revised.bundle.project.root.pages[0].widgets.reverse();
    expect(portableSourceLabel(i18n, revised, entries[0])).toContain(i18n.t('widget.type.item'));
    expect(portableSourceLabel(i18n, revised, entries[1])).toContain(i18n.t('widget.type.svggraph'));
    const missing = portableSourceLabel(i18n, revised, { ...entries[0], widget_index: 9 });
    expect(missing).toContain('Memory');
    expect(missing).not.toContain(i18n.t('widget.type.item'));
    expect(missing).not.toContain(i18n.t('widget.type.svggraph'));
  });

  it('distinguishes indexed graph rows and marks only the checked address', () => {
    const i18n = createI18n('en');
    const rows = [
      { ...entries[0], field_index: 2, field_name: 'ds.0.itemids.1' },
      { ...entries[0], field_index: 5, field_name: 'ds.1.itemids.0' },
    ];
    const { body } = render(PortableSourceSelect, { props: {
      i18n, draft, entries: rows, selected: 0, disabled: false, onchange: () => true,
      checkedSources: new Set([1])
    } });
    expect(body).toContain('Page 1, widget 1, field 3 / Data set 1, row 2');
    expect(body).toContain('Page 1, widget 1, field 6 / Data set 2, row 1');
    expect(body.match(/· Checked/g)).toHaveLength(1);
    expect(body).toContain(i18n.t('portable_lld.source_checked', { source: portableSourceLabel(i18n, draft, rows[1]) }));
  });

  it.each(['en', 'ru'] as const)('renders a separate explicit host choice in %s without applying it', (locale) => {
    const i18n = createI18n(locale);
    const onusehost = vi.fn();
    const onchange = vi.fn(() => true);
    const fetch = vi.fn();
    vi.stubGlobal('fetch', fetch);
    try {
      const { body } = render(PortableSourceSelect, { props: {
        i18n, draft, entries, selected: 1, disabled: false, onchange, suggestedHostName: 'DB', onusehost
      } });
      expect(body).toContain(`<button type="button">${i18n.t('portable_lld.reuse_host', { name: 'DB' })}</button>`);
      expect(body).not.toContain(i18n.t('portable_lld.confirm'));
      expect(onusehost).not.toHaveBeenCalled();
      expect(onchange).not.toHaveBeenCalled();
      expect(fetch).not.toHaveBeenCalled();
    } finally { vi.unstubAllGlobals(); }
  });
});
