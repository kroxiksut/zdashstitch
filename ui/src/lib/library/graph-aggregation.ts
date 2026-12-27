// SPDX-License-Identifier: MIT OR Apache-2.0
import type { DrawType, GraphStyle } from './client';

const seconds = { '': 1, s: 1, m: 60, h: 3600, d: 86400, w: 604800, M: 2592000, y: 31536000 };

export function validInterval(value: string) {
  if (value.length > 20) return false;
  const match = /^([1-9][0-9]*)(ns|us|ms|[smhdwMy])?$/.exec(value);
  if (!match) return false;
  const [, n, unit = ''] = match;
  const digits = unit === 'ns' ? 9 : unit === 'us' ? 6 : unit === 'ms' ? 3 : 0;
  if (digits) return n.endsWith('0'.repeat(digits)) && Number(n.slice(0, -digits)) <= 788400000;
  return Number(n) * seconds[unit as keyof typeof seconds] <= 788400000;
}

export function reconcileDrawing(style: GraphStyle, draw: DrawType, stacked: boolean) {
  style.stacked = draw !== 'points' && stacked;
  if (style.stacked && draw === 'bar' && style.aggregate_function === 'none') style.aggregate_function = 'avg';
  if ((style.stacked || draw !== 'line') && style.approximation === 'all') style.approximation = 'avg';
}
