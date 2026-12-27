// SPDX-License-Identifier: MIT OR Apache-2.0
import assert from 'node:assert/strict';

export const styles = [
  [
    { color: 'B32649', width: 3, transparency: 2, axis: 'left' },
    { color: '1769AF', width: 5, transparency: 4, axis: 'right' }
  ],
  [
    { color: '087C52', width: 4, transparency: 0, axis: 'left' },
    { color: '803FA5', width: 2, transparency: 7, axis: 'left' }
  ]
];

export async function setStyles(root, pair) {
  for (const [i, style] of pair.entries()) {
    await root.locator('input[type=color]').nth(i).fill('#' + style.color);
    for (const [selector, value] of [['.line-width', style.width], ['.transparency', style.transparency], ['.axis', style.axis]]) {
      await root.locator(selector).nth(i).selectOption(String(value));
    }
  }
}

export async function checkControls(root, pair) {
  for (const [i, style] of pair.entries()) {
    for (const [selector, value] of [['input[type=color]', '#' + style.color.toLowerCase()],
      ['.line-width', style.width], ['.transparency', style.transparency], ['.axis', style.axis]]) {
      assert.equal(await root.locator(selector).nth(i).inputValue(), String(value));
    }
  }
}

export function checkStyleFields(fields, pair) {
  for (const [i, style] of pair.entries()) {
    for (const [key, value] of [['color.0', style.color], ['width', style.width],
      ['transparency', style.transparency], ['axisy', Number(style.axis === 'right')]]) {
      const match = fields.filter(f => f.name === 'ds.' + i + '.' + key);
      if (key === 'axisy' && !value && !match.length) continue;
      assert.equal(match.length, 1);
      assert.equal(String(match[0].value), String(value));
    }
  }
}

export function checkStroke(actual, style) {
  const rgb = style.color.match(/../g).map(s => parseInt(s, 16));
  assert.equal(actual.color, 'rgb(' + rgb.join(', ') + ')');
  assert.equal(actual.width, style.width);
  assert(Math.abs(actual.opacity - (10 - style.transparency) / 10) < 0.001, 'Unexpected stroke opacity');
}
