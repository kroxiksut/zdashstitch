// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from 'vitest';
import { canGrowSeriesPair, extensionSearchCurrent, growthOptionLabel, growthReviewLabel, unavailableExtensionHost } from './clone-growth';
import { createI18n } from '../i18n';
import { render } from 'svelte/server';
import CloneSeriesReview from './CloneSeriesReview.svelte';

describe('Clone series growth', () => {
  it('uses clear labels but keeps full addresses when matching labels are ambiguous', () => {
    const ru = createI18n('ru');
    const row = { field: { widget: { page_index: 0, widget_index: 1 } }, widget_name: 'Память', dataset_index: 0, position: 0, source: { host: 'DB1', item: 'Memory' } };
    expect(growthOptionLabel(ru, row, [row])).toBe('Страница 1 · Память — DB1 · Memory');
    expect(growthOptionLabel(ru, row, [row, { ...row, position: 1 }])).toContain('набор данных 1, ряд 1');
    expect(growthOptionLabel(ru, { ...row, widget_name: '' }, [row])).toContain('виджет 2');
    const first = { ...row, source: { host: 'db · east', item: 'CPU' } };
    const second = { ...row, position: 1, source: { host: 'db', item: 'east · CPU' } };
    expect(growthOptionLabel(ru, first, [first, second])).toContain('набор данных 1, ряд 1');
    const review = { sample: row.field, widget_name: 'Память', dataset_index: 0 };
    expect(growthReviewLabel(ru, review, [review])).toBe('Память');
    expect(growthReviewLabel(ru, review, [review, { ...review, dataset_index: 1 }])).toContain('набор данных 1');
  });

  it('discards host search responses for a changed clone or fingerprint', () => {
    const request = { clone_id: 'clone-a', local_fingerprint: 'v1' };
    expect(extensionSearchCurrent(request, request, 'v1')).toBe(true);
    expect(extensionSearchCurrent(request, { ...request, clone_id: 'clone-b' }, 'v1')).toBe(false);
    expect(extensionSearchCurrent(request, { ...request, local_fingerprint: 'v2' }, 'v1')).toBe(false);
    expect(extensionSearchCurrent(request, request, 'v2')).toBe(false);
    expect(extensionSearchCurrent(request, null, 'v1')).toBe(false);
  });

  it('disables known source and already selected hosts for an extension', () => {
    expect(unavailableExtensionHost('A', ['A', 'B'], ['C', 'D'], ['E'])).toBe(true);
    expect(unavailableExtensionHost('C', ['A', 'B'], ['C', 'D'], ['E'])).toBe(true);
    expect(unavailableExtensionHost('E', ['A', 'B'], ['C', 'D'], ['E'])).toBe(true);
    expect(unavailableExtensionHost('F', ['A', 'B'], ['C', 'D'], ['E'])).toBe(false);
  });

  it('compares server-reviewed source and clone rows without inventing target data', () => {
    const ru = createI18n('ru');
    const before = [{ host: 'DB1', item: 'Memory', key: 'vm.memory[one]' }, { host: 'DB2', item: 'Memory', key: 'vm.memory[two]' }];
    const after = [...before, { host: 'DB3', item: 'Memory', key: 'vm.memory[three]' }];
    const body = render(CloneSeriesReview, { props: { i18n: ru, before, after } }).body;
    expect(body).toContain(ru.t('clone.growth.before'));
    expect(body).toContain(ru.t('clone.growth.after'));
    expect(body).toContain('DB3');
    expect(body.match(/<strong>/g)).toHaveLength(1);
    expect(body).toContain('<details>');
    expect(before).toHaveLength(2);
  });
  it('offers two retained rows only when the server advertises the capability', () => {
    expect(canGrowSeriesPair(['keep', 'keep'], true)).toBe(true);
    expect(canGrowSeriesPair(['keep', 'keep'], false)).toBe(false);
    expect(canGrowSeriesPair(['target-a', 'target-b'], false)).toBe(true);
  });

  it('requires a complete pair with the same type of decision', () => {
    for (const pair of [['keep'], ['keep', undefined], ['target-a', 'keep'], ['', 'target-b']]) {
      expect(canGrowSeriesPair(pair, true)).toBe(false);
    }
  });
});
