import { render } from 'svelte/server';
import { describe, expect, it } from 'vitest';
import { createI18n } from '../i18n';
import ItemAppearance from './ItemAppearance.svelte';
import type { DraftWidget } from './drafts';

const widget: DraftWidget = { id: 'item', name: 'Memory', type: 'item', x: 0, y: 0, width: 12, height: 5, editable: false };

describe('saved item appearance', () => {
  it('shows a placeholder without fabricating a reading or source', () => {
    const body = render(ItemAppearance, { props: { i18n: createI18n('ru'), widget } }).body;
    expect(body).toContain('—');
    expect(body).not.toContain('example-host');
  });

  it('shows available read-only source names as escaped text', () => {
    const body = render(ItemAppearance, { props: { i18n: createI18n('ru'), widget: { ...widget, sources: [{ host_name: '<host>', item_name: 'Memory' }] } } }).body;
    expect(body).toContain('&lt;host>');
    expect(body).toContain('Memory');
    expect(body).not.toContain('<host>');
  });

  it('renders the optional safe appearance while keeping values absent', () => {
    const body = render(ItemAppearance, { props: { i18n: createI18n('ru'), widget: { ...widget, item_appearance: {
      background: 'FFFFFF', value_color: '000000', description: '<description>', host_name: 'Node', item_name: 'Memory'
    } } } }).body;
    expect(body).toContain('&lt;description>');
    expect(body).toContain('Node · Memory');
    expect(body).toContain('var(--widget-preview-text-on-light)');
    expect(body).toContain('—');
    expect(body).not.toContain('<description>');
  });

  it('keeps a partial name and readable placeholder on a dark widget background', () => {
    const body = render(ItemAppearance, { props: { i18n: createI18n('ru'), widget: { ...widget, item_appearance: {
      background: '000000', value_color: '000000', description: null, host_name: null, item_name: 'Memory'
    } } } }).body;
    expect(body).toContain('var(--widget-preview-text-on-dark)');
    expect(body).toContain('Memory');
    expect(body).toContain(createI18n('ru').t('server.preview.source_host_unknown'));
  });
});
