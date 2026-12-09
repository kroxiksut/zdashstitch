import type { GraphAppearance } from '../shell/drafts';
import type { ReusableBlueprint } from './client';

/** Use a readable foreground on an explicit widget background, never on an unknown theme. */
export function readableWidgetColor(background: string | null, preferred?: string | null): string | undefined {
  if (!background || !/^[0-9a-f]{6}$/i.test(background)) return undefined;
  function luminance(color: string): number {
    const channels = [0, 2, 4].map((at) => parseInt(color.slice(at, at + 2), 16) / 255)
      .map((channel) => channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4);
    return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2];
  }
  const bg = luminance(background);
  if (preferred && /^[0-9a-f]{6}$/i.test(preferred)) {
    const fg = luminance(preferred);
    if ((Math.max(bg, fg) + 0.05) / (Math.min(bg, fg) + 0.05) >= 4.5) return `#${preferred}`;
  }
  return bg > 0.179 ? 'var(--widget-preview-text-on-light)' : 'var(--widget-preview-text-on-dark)';
}

/** Display-only projection of explicit, unambiguous blueprint fields; no host IDs or values. */
export function blueprintAppearance(blueprint: ReusableBlueprint, checkedPatterns?: Readonly<Record<string, string>>) {
  const fields = blueprint.fields.length <= 512 ? blueprint.fields : [];
  const unique = (name: string) => {
    const matches = fields.filter((field) => field.name === name);
    return matches.length === 1 ? matches[0] : undefined;
  };
  const text = (name: string, limit = 64) => {
    const field = unique(name);
    const checkedPattern = field && field.field_type === 1 && ['host', 'metric'].includes(field.value.kind)
      && Object.hasOwn(checkedPatterns ?? {}, name) ? checkedPatterns?.[name] : undefined;
    const value = checkedPattern ?? field?.value.value;
    return field?.field_type === 1 && (field.value.kind === 'string' || checkedPattern !== undefined) && typeof value === 'string'
      && value.length > 0 && [...value].length <= limit && !/[\p{Cc}\p{Cf}]/u.test(value) ? value : null;
  };
  const integer = (name: string, max: number) => {
    const field = unique(name);
    const value = field?.value.value;
    return field?.field_type === 0 && field.value.kind === 'integer' && typeof value === 'number'
      && Number.isInteger(value) && value >= 0 && value <= max ? value : null;
  };
  const flag = (name: string) => { const value = integer(name, 1); return value === null ? null : value === 1; };
  const color = (name: string) => { const value = text(name, 6); return value && /^[0-9a-f]{6}$/i.test(value) ? value.toUpperCase() : null; };
  if (blueprint.widget_type === 'item') {
    return { kind: 'item' as const, background: color('bg_color'), valueColor: color('value_color'),
      description: text('description', 255), showHeader: blueprint.attributes?.view_mode !== 1 };
  }
  const indexes = new Set<number>();
  for (const field of fields) {
    const match = /^ds\.(\d+)\./.exec(field.name);
    if (match && Number(match[1]) < 64) indexes.add(Number(match[1]));
  }
  const datasets = [...indexes].sort((a, b) => a - b).map((index) => {
    const prefix = `ds.${index}.`;
    const names = fields.map((field) => field.name).filter((name) => name.startsWith(prefix));
    const colors = names.filter((name) => /^ds\.\d+\.color(?:\.\d+)?$/.test(name))
      .map(color).filter((value): value is string => value !== null);
    const patterns = (kind: 'hosts' | 'items') => names.filter((name) => new RegExp(`^ds\\.${index}\\.${kind}\\.\\d+$`).test(name))
      .map((name) => text(name, 255)).filter((value): value is string => value !== null);
    return { label: text(`${prefix}data_set_label`, 255), colors, host_patterns: patterns('hosts'), item_patterns: patterns('items'),
      draw_type: integer(`${prefix}type`, 3), width: integer(`${prefix}width`, 10), fill: integer(`${prefix}fill`, 10),
      stacked: flag(`${prefix}stacked`), unresolved_items: [...new Set(names)].filter((name) => /^ds\.\d+\.itemids\.\d+$/.test(name) && unique(name)?.field_type === 4).length };
  });
  const overrideItems = text('or.0.items.0', 255);
  const problemHost = text('problemhosts.0', 255);
  const primary = text('ds.0.hosts.0', 255);
  const replica = text('ds.0.hosts.1', 255);
  const overlays = fields.length === 12 && datasets.length === 1 && integer('ds.0.dataset_type', 1) === 1
    && text('time_period._reference') !== null && text('or.0.hosts.0') === '*'
    && overrideItems?.includes('*') && /^[\x20-\x7e]+$/.test(overrideItems) && overrideItems === text('ds.0.items.0', 255)
    && primary && replica && primary !== replica && !primary.includes('*') && !replica.includes('*')
    && problemHost && (problemHost === primary || problemHost === replica)
    && flag('or.0.invert_values') && flag('show_problems') && flag('graph_item_problems')
    ? { inverted_items: overrideItems, problem_host: problemHost } : undefined;
  const appearance: GraphAppearance = {
    show_header: blueprint.attributes?.view_mode !== 1, colors: datasets.flatMap((dataset) => dataset.colors),
    legend: flag('legend'), legend_columns: integer('legend_columns', 4), legend_statistic: flag('legend_statistic'),
    left_axis: flag('lefty'), right_axis: flag('righty'), time_axis: flag('axisx'),
    left_min: text('lefty_min'), left_max: text('lefty_max'), right_min: text('righty_min'), right_max: text('righty_max'),
    left_units: flag('lefty_units') === true ? text('lefty_static_units') : null,
    right_units: flag('righty_units') === true ? text('righty_static_units') : null, datasets,
    ...(overlays ? { overlays } : {})
  };
  return { kind: 'graph' as const, appearance };
}
