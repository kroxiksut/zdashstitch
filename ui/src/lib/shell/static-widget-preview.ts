import type { I18n, MessageId } from '../i18n';
import type { DraftWidget, StaticAppearance, StaticColumnTitle } from './drafts';

/** Type-only silhouettes remain available for responses without saved settings. */
export function staticWidgetShape(type: string): 'clock' | 'totals' | 'table' | null {
  if (type === 'clock') return 'clock';
  if (type === 'hostavail' || type === 'problemsbysv') return 'totals';
  if (type === 'problems' || type === 'systeminfo' || type === 'tophosts') return 'table';
  return null;
}

export function staticAppearanceFor(type: string, appearance?: StaticAppearance): StaticAppearance | undefined {
  return appearance?.kind === type && staticWidgetShape(type) !== null ? appearance : undefined;
}

export function previewShowsHeader(widget: DraftWidget): boolean {
  return widget.graph_appearance?.show_header !== false
    && staticAppearanceFor(widget.type, widget.static_appearance)?.show_header !== false;
}

const columnLabels: Record<StaticColumnTitle, MessageId> = {
  host_name: 'draft.preview.static_column_host_name',
  processes: 'draft.preview.static_column_processes',
  utilization: 'draft.preview.static_column_utilization',
};

export function staticColumnLabel(i18n: I18n, code: StaticColumnTitle | null): string {
  return code && Object.hasOwn(columnLabels, code) ? i18n.t(columnLabels[code]) : '';
}

export function staticWidgetSettings(i18n: I18n, config?: StaticAppearance): string[] {
  const labels: string[] = [];
  function add(id: MessageId | undefined) {
    if (id) labels.push(i18n.t(id));
  }
  function addLayout(value: 0 | 1 | null) {
    add(value === 0 ? 'draft.preview.static_horizontal' : value === 1 ? 'draft.preview.static_vertical' : undefined);
  }
  function addFlag(value: boolean | null, on: MessageId, off: MessageId) {
    add(value === true ? on : value === false ? off : undefined);
  }
  switch (config?.kind) {
    case 'clock':
      add(config.clock_type === 0 ? 'draft.preview.static_analog' : config.clock_type === 1 ? 'draft.preview.static_digital' : undefined);
      add(config.time_type === 0 ? 'draft.preview.static_local_time' : config.time_type === 1 ? 'draft.preview.static_server_time' : config.time_type === 2 ? 'draft.preview.static_host_time' : undefined);
      if (config.clock_type === 1) {
        add(config.time_format === 0 ? 'draft.preview.static_24_hour' : config.time_format === 1 ? 'draft.preview.static_12_hour' : undefined);
        addFlag(config.time_seconds, 'draft.preview.static_seconds', 'draft.preview.static_no_seconds');
      }
      break;
    case 'hostavail':
      addLayout(config.layout);
      addFlag(config.only_totals, 'draft.preview.static_totals', 'draft.preview.static_interfaces');
      break;
    case 'problems':
      add(config.show === 1 ? 'draft.preview.static_recent' : config.show === 2 ? 'draft.preview.static_history' : config.show === 3 ? 'draft.preview.static_active' : undefined);
      if (config.show_tags === 0 || config.show_tags === 1 || config.show_tags === 2 || config.show_tags === 3) {
        labels.push(i18n.t('draft.preview.static_tags', { count: config.show_tags }));
      }
      addFlag(config.show_timeline, 'draft.preview.static_timeline', 'draft.preview.static_no_timeline');
      if (validLimit(config.row_limit, 100)) labels.push(i18n.t('draft.preview.static_row_limit', { count: config.row_limit }));
      break;
    case 'problemsbysv':
      add(config.show_type === 0 ? 'draft.preview.static_groups' : config.show_type === 1 ? 'draft.preview.static_totals' : undefined);
      if (config.show_type === 1) addLayout(config.layout);
      break;
    case 'systeminfo':
      add(config.info_type === 0 ? 'draft.preview.static_system_stats' : config.info_type === 1 ? 'draft.preview.static_ha_nodes' : undefined);
      if (config.info_type === 0) addFlag(config.show_update_details, 'draft.preview.static_update_details', 'draft.preview.static_no_update_details');
      break;
    case 'tophosts':
      add(config.order === 2 ? 'draft.preview.static_top' : config.order === 3 ? 'draft.preview.static_bottom' : undefined);
      if (validLimit(config.row_limit, 1000)) labels.push(i18n.t('draft.preview.static_host_limit', { count: config.row_limit }));
      if (config.column_titles_partial === true) add('draft.preview.static_columns_partial');
      break;
  }
  return labels;
}

function validLimit(value: number | null, max: number): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 1 && value <= max;
}
