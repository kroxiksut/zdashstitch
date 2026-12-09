import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import { createI18n } from '../i18n';
import { previewStructure } from '../workcopy/server';
import type { DraftWidget, StaticAppearance } from './drafts';
import StaticWidgetAppearance from './StaticWidgetAppearance.svelte';
import StructureSection from './StructureSection.svelte';
import { previewShowsHeader, staticWidgetShape } from './static-widget-preview';

const ru = createI18n('ru');
const card = (type: string, appearance: StaticAppearance) =>
  render(StaticWidgetAppearance, { props: { i18n: ru, type, appearance } }).body;

describe('type-only widget preview', () => {
  it('distinguishes known Global view shapes without reporting data or configuration', () => {
    for (const type of ['clock', 'hostavail', 'problemsbysv', 'problems', 'systeminfo', 'tophosts']) {
      expect(staticWidgetShape(type)).not.toBeNull();
      const body = render(StaticWidgetAppearance, { props: { i18n: ru, type } }).body;
      expect(body).toContain(ru.t('draft.preview.schematic'));
      expect(body).not.toContain('0 problems');
    }
    expect(staticWidgetShape('vendor.unknown')).toBeNull();
    expect(render(StaticWidgetAppearance, { props: { i18n: ru, type: 'vendor.unknown' } }).body).not.toContain(ru.t('draft.preview.schematic'));
  });

  it('uses explicit analog, digital, table and totals modes without values', () => {
    const clock = { kind: 'clock', show_header: null, clock_type: 0, time_type: null, time_format: null, time_seconds: null } as const;
    const analog = card('clock', clock);
    expect(analog).toContain('analog-placeholder');
    expect(analog).toContain(ru.t('draft.preview.static_analog'));
    expect(analog).not.toContain('--:--');
    expect(card('clock', { ...clock, clock_type: 1, time_seconds: true })).toContain('--:--:--');
    expect(card('clock', { ...clock, clock_type: 1 })).not.toContain('--:--');
    const unknown = card('clock', { ...clock, clock_type: null });
    expect(unknown).toContain(ru.t('draft.preview.schematic'));
    expect(unknown).not.toContain('analog-placeholder');
    expect(unknown).not.toContain('--:--');

    const severity = { kind: 'problemsbysv', show_header: null, layout: 1, show_type: 0 } as const;
    const groups = card('problemsbysv', severity);
    const totals = card('problemsbysv', { ...severity, show_type: 1 });
    expect(groups).toContain('table-placeholder');
    expect(groups).toContain(ru.t('draft.preview.static_groups'));
    expect(groups).not.toContain(ru.t('draft.preview.static_vertical'));
    expect(totals).toContain('totals-placeholder');
    expect(totals).toContain(ru.t('draft.preview.static_vertical'));
  });

  it('shows neutral settings for the other widgets, preserving a zero tag limit', () => {
    const availability = card('hostavail', { kind: 'hostavail', show_header: null, layout: 0, only_totals: false });
    expect(availability).toContain(ru.t('draft.preview.static_interfaces'));
    const problems = { kind: 'problems', show_header: null, show: 2, show_tags: 0, show_timeline: false, row_limit: 100 } as const;
    const configured = card('problems', problems);
    expect(configured).toContain(ru.t('draft.preview.static_history'));
    expect(configured).toContain(ru.t('draft.preview.static_tags', { count: 0 }));
    expect(configured).toContain(ru.t('draft.preview.static_row_limit', { count: 100 }));
    expect(card('problems', { ...problems, show_tags: null, row_limit: 101 }))
      .not.toContain(ru.t('draft.preview.static_tags', { count: 0 }));
    const system = { kind: 'systeminfo', show_header: null, info_type: 0, show_update_details: true } as const;
    expect(card('systeminfo', system)).toContain('stats-placeholder');
    expect(card('systeminfo', { ...system, info_type: 1 })).not.toContain(ru.t('draft.preview.static_update_details'));
  });

  it('keeps safe headings by position and ignores unexpected text', () => {
    const appearance = {
      kind: 'tophosts', show_header: false, order: 2, row_limit: null, column_titles_partial: true,
      column_titles: ['host_name', null, 'processes']
    } as const;
    const rendered = card('tophosts', appearance);
    expect(rendered).toContain('column-headings');
    expect(rendered).toContain(ru.t('draft.preview.static_columns_partial'));
    expect(rendered).toMatch(/Имя узла сети<\/span><span[^>]*>—<\/span><span[^>]*>Процессы/);
    const invalid = { ...appearance, column_titles: ['example private text', '__proto__'] } as unknown as StaticAppearance;
    expect(card('tophosts', invalid)).not.toContain('example private text');
    expect(card('clock', appearance)).toContain(ru.t('draft.preview.schematic'));

    const widget: DraftWidget = { id: '2', name: 'Synthetic rank', type: 'tophosts',
      editable: false, x: 0, y: 0, width: 20, height: 6, static_appearance: appearance };
    expect(previewShowsHeader(widget)).toBe(false);
    expect(previewShowsHeader({ ...widget, static_appearance: undefined })).toBe(true);
    const draft = previewStructure({
      name: 'Synthetic dashboard',
      pages: [{ dashboard_pageid: '1', name: 'Page', display_period: null, widget_count: 1, editable_widget_count: 0, widgets: [widget] }],
      properties: { display_period: 30, auto_start: true }
    });
    const preview = render(StructureSection, { props: { i18n: ru, draft, readonly: true } }).body;
    expect(preview).toContain('Synthetic rank');
    expect(preview).toContain(ru.t('draft.preview.static_note'));
    expect(preview).toContain(ru.t('draft.preview.static_unknown_column', { position: 2 }));
    expect(preview).not.toContain('class="widget-name">Synthetic rank');
  });
});
