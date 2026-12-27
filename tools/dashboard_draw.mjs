// SPDX-License-Identifier: MIT OR Apache-2.0
import assert from 'node:assert/strict';

// Normalize only after checking that each horizontal step holds the
// previous level until the next sample's X coordinate.
export function staircase({ d, labels }) {
  const tokens = d.trim().split(/\s+/);
  assert.equal(tokens.length, labels.split(',').length * 2 - 1);
  const corners = tokens.map((token, i) => {
    const m = /^([ML])(-?\d+),(-?\d+)$/.exec(token);
    assert(m && m[1] === (i ? 'L' : 'M'));
    return { x: m[2], y: m[3] };
  });
  for (let i = 1; i < corners.length; i += 2) {
    assert.equal(corners[i].y, corners[i - 1].y, 'Sloping stair tread');
    assert.equal(corners[i].x, corners[i + 1].x, 'Sloping stair riser');
  }
  return { labels, d: tokens.filter((_, i) => i % 2 === 0).join(' ') };
}

export function markers(nodes, expected, draw) {
  assert.equal(nodes.length, expected.length, 'Unexpected number of markers');
  let base;
  return nodes.map((node, i) => {
    assert.equal(node.label, String(expected[i].value), 'Unexpected marker reading');
    if (draw === 1) {
      assert(node.r > 0 && Number.isFinite(node.x) && Number.isFinite(node.y));
      return { x: node.x, y: node.y };
    }
    const coords = node.points.trim().split(/\s+/).map(p => p.split(',').map(Number));
    assert.equal(coords.length, 4);
    const [[left, top], [right, y], [x2, bottom], [x, y2]] = coords;
    assert(left < right && bottom >= top);
    assert.deepEqual([x, y, x2, y2], [left, top, right, bottom]);
    base ??= bottom;
    assert.equal(bottom, base);
    assert.equal(top === bottom, expected[i].value === 0);
    return { x: (left + right) / 2, y: top };
  });
}

export async function readMarkers(group, series, draw) {
  const nodes = group.locator(draw === 1 ? 'circle[label]' : 'polygon[label]');
  const data = await nodes.evaluateAll(nodes => nodes.map(n => ({
    label: n.getAttribute('label'), points: n.getAttribute('points'),
    r: Number(n.getAttribute('r')), x: Number(n.getAttribute('cx')), y: Number(n.getAttribute('cy'))
  })));
  return markers(data, series, draw);
}
