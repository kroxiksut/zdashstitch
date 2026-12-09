// SPDX-License-Identifier: MIT OR Apache-2.0
import type { I18n } from '../i18n';

export interface GrowthOptionLabel {
  field: { widget: { page_index: number; widget_index: number } };
  widget_name: string; dataset_index: number; position: number;
  source: { host: string; item: string };
}

export function growthOptionLabel(i18n: I18n, row: GrowthOptionLabel, rows: readonly GrowthOptionLabel[]): string {
  const widget = row.widget_name.trim();
  const short = (candidate: GrowthOptionLabel) => i18n.t('clone.growth.simple_option', { page: candidate.field.widget.page_index + 1, widget: candidate.widget_name.trim(), host: candidate.source.host, item: candidate.source.item });
  const ambiguous = rows.filter((other) => short(other) === short(row)).length > 1;
  if (widget && !ambiguous) return short(row);
  const address = i18n.t('clone.growth.option', { page: row.field.widget.page_index + 1, widget: row.field.widget.widget_index + 1,
    dataset: row.dataset_index + 1, row: row.position + 1, host: row.source.host, item: row.source.item });
  return widget ? `${address} · ${widget}` : address;
}

export interface GrowthReviewLabel { sample: { widget: { page_index: number; widget_index: number } }; widget_name: string; dataset_index: number }
export function growthReviewLabel(i18n: I18n, row: GrowthReviewLabel, rows: readonly GrowthReviewLabel[]): string {
  const name = row.widget_name.trim();
  if (name && rows.filter((other) => other.widget_name.trim() === name).length === 1) return name;
  return i18n.t('clone.growth.review_location', { name: name || i18n.t('clone.growth.title'),
    page: row.sample.widget.page_index + 1, widget: row.sample.widget.widget_index + 1, dataset: row.dataset_index + 1 });
}

export function canGrowSeriesPair(choices: readonly (string | undefined)[], allowKeep: boolean): boolean {
  return choices.length === 2 && (choices.every((host) => !!host && host !== 'keep') ||
    (allowKeep && choices.every((host) => host === 'keep')));
}

/** Exclude identities already known to be occupied; the server rechecks the full saved mapping. */
export function unavailableExtensionHost(id: string, sourceIds: readonly string[], optionIds: readonly string[], selectedIds: readonly string[]): boolean {
  return sourceIds.includes(id) || optionIds.includes(id) || selectedIds.includes(id);
}

/** Only apply a search response to the same saved clone and revision. */
export function extensionSearchCurrent(request: { clone_id: string; local_fingerprint: string }, current: { clone_id: string; local_fingerprint: string } | null, responseFingerprint: string): boolean {
  return current?.clone_id === request.clone_id && current.local_fingerprint === request.local_fingerprint && responseFingerprint === request.local_fingerprint;
}
