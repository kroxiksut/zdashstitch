import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import { createI18n } from '../i18n';
import { blueprintAppearance, readableWidgetColor } from './blueprint-appearance';
import BlueprintVisual from './BlueprintVisual.svelte';
import type { ReusableBlueprint } from './client';

const graph: ReusableBlueprint = {
  format: 'zdashstitch.widget-blueprint/v1', blueprint_id: 'synthetic', name: 'Graph', version: 1,
  adapter: '8.0', widget_type: 'svggraph', parameters: { roles: [], metrics: [] },
  fields: [
    { name: 'ds.0.color.0', field_type: 1, value: { kind: 'string', value: '00aaFF' } },
    { name: 'ds.0.type', field_type: 0, value: { kind: 'integer', value: 3 } },
    { name: 'ds.0.itemids.0', field_type: 4, value: { kind: 'metric', metric: '$cpu', role: '$host', selection: 'one' } },
    { name: 'lefty', field_type: 0, value: { kind: 'integer', value: 1 } },
    { name: 'lefty_units', field_type: 0, value: { kind: 'integer', value: 1 } },
    { name: 'lefty_static_units', field_type: 1, value: { kind: 'string', value: '%' } }
  ]
};

describe('display-only blueprint appearance', () => {
  it('uses a readable foreground regardless of theme and rejects unsafe colors', () => {
    expect(readableWidgetColor('FFFFFF', 'FFFFFF')).toBe('var(--widget-preview-text-on-light)');
    expect(readableWidgetColor('000000', '000000')).toBe('var(--widget-preview-text-on-dark)');
    expect(readableWidgetColor('FFFFFF', '005500')).toBe('#' + '005500');
    expect(readableWidgetColor(null, 'FFFFFF')).toBeUndefined();
    expect(readableWidgetColor('url(unsafe)')).toBeUndefined();
  });
  it('uses only checked pattern values for the exact parameter fields', () => {
    const masked: ReusableBlueprint = { ...graph, fields: [
      { name: 'ds.0.hosts.0', field_type: 1, value: { kind: 'host', role: '$host' } },
      { name: 'ds.0.items.0', field_type: 1, value: { kind: 'metric', metric: '$metric' } },
      { name: 'ds.0.data_set_label', field_type: 1, value: { kind: 'string', value: 'Original label' } }
    ] };
    const appearance = blueprintAppearance(masked, { 'ds.0.hosts.0': 'db-*', 'ds.0.items.0': 'memory*', 'ds.0.data_set_label': 'Must not override' });
    if (appearance.kind !== 'graph') throw new Error('expected graph');
    expect(appearance.appearance.datasets?.[0]).toMatchObject({ host_patterns: ['db-*'], item_patterns: ['memory*'], label: 'Original label' });
    expect(masked.fields[0].value.kind).toBe('host');
    const unsafe = blueprintAppearance(masked, { 'ds.0.items.0': 'bad\u0000pattern' });
    if (unsafe.kind !== 'graph') throw new Error('expected graph');
    expect(unsafe.appearance.datasets?.[0].item_patterns).toEqual([]);
  });
  it('projects graph styling while leaving metric values unresolved', () => {
    const result = blueprintAppearance(graph);
    expect(result.kind).toBe('graph');
    if (result.kind !== 'graph') throw new Error('expected graph');
    expect(result.appearance.colors).toEqual(['00AAFF']);
    expect(result.appearance.left_axis).toBe(true);
    expect(result.appearance.left_units).toBe('%');
    expect(result.appearance.datasets?.[0]).toMatchObject({ draw_type: 3, unresolved_items: 1 });
    expect(result.appearance.datasets?.[0].sources).toBeUndefined();
    const body = render(BlueprintVisual, { props: { i18n: createI18n('ru'), name: 'Graph', appearance: result } }).body;
    expect(body).toContain('preview-graph-placeholder');
    expect(body).toContain(`#${result.appearance.colors[0]}`);
    expect(body).toContain('Graph');
  });

  it('shows inversion and selected-item problems for the supported graph settings', () => {
    const text = (name: string, value: string) => ({ name, field_type: 1, value: { kind: 'string' as const, value } });
    const enabled = (name: string) => ({ name, field_type: 0, value: { kind: 'integer' as const, value: 1 } });
    const fields = [
      enabled('ds.0.dataset_type'), text('time_period._reference', 'PERIO._timeperiod'),
      text('ds.0.hosts.0', 'Synthetic A'), text('ds.0.hosts.1', 'Synthetic B'),
      text('ds.0.items.0', 'CPU *'), text('ds.0.color', 'AA00FF'),
      text('or.0.hosts.0', '*'), text('or.0.items.0', 'CPU *'),
      enabled('or.0.invert_values'), enabled('show_problems'), enabled('graph_item_problems'),
      text('problemhosts.0', 'Synthetic A'),
    ];
    const result = blueprintAppearance({ ...graph, fields });
    if (result.kind !== 'graph') throw new Error('expected graph');
    expect(result.appearance.overlays).toEqual({ inverted_items: 'CPU *', problem_host: 'Synthetic A' });
    const body = render(BlueprintVisual, { props: { i18n: createI18n('ru'), name: 'Graph', appearance: result } }).body;
    expect(body).toContain('Инверсия значений рядов графика по маске CPU *');
    expect(body).toContain('Проблемы элементов графика на узле Synthetic A');
    fields[11] = text('problemhosts.0', 'Other host');
    const unknown = blueprintAppearance({ ...graph, fields });
    if (unknown.kind !== 'graph') throw new Error('expected graph');
    expect(unknown.appearance.overlays).toBeUndefined();
  });

  it('rejects duplicate or unsafe style values and does not invent an item value', () => {
    const item: ReusableBlueprint = { ...graph, widget_type: 'item', fields: [
      { name: 'bg_color', field_type: 1, value: { kind: 'string', value: 'FFFFFF' } },
      { name: 'value_color', field_type: 1, value: { kind: 'string', value: 'red;url(x)' } },
      { name: 'bg_color', field_type: 1, value: { kind: 'string', value: '000000' } },
      { name: 'description', field_type: 1, value: { kind: 'string', value: 'CPU' } }
    ] };
    const appearance = blueprintAppearance(item);
    expect(appearance).toEqual({ kind: 'item', background: null, valueColor: null, description: 'CPU', showHeader: true });
    const body = render(BlueprintVisual, { props: { i18n: createI18n('ru'), name: 'Card', appearance } }).body;
    expect(body).toContain('CPU');
    expect(body).toContain('item-placeholder');
    expect(body).toContain('—');
  });
});
