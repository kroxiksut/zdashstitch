import { describe, expect, it } from 'vitest';
import { firstAvailableWorkcopyPosition, workcopyPlacementPreview } from './workcopy-blueprint-preview';

const graph = { id: 'existing', name: 'Graph', type: 'svggraph', x: 0, y: 0, width: 36, height: 4, editable: true };

describe('workcopy insertion preview', () => {
  it('uses the approved target geometry without moving existing widgets', () => {
    const result = workcopyPlacementPreview([graph], { x: 36, y: 4, width: 18, height: 4 });
    expect(result?.rows).toBe(8);
    expect(result?.existing[0].box).toEqual({ left: 0, width: 50, top: 0, height: 50 });
    expect(result?.target).toEqual({ left: 50, width: 25, top: 50, height: 50 });
    expect(graph).toMatchObject({ x: 0, y: 0, width: 36, height: 4 });
  });
  it('omits the replaced widget and refuses invalid or out-of-grid geometry', () => {
    expect(workcopyPlacementPreview([graph], graph, graph.id)?.existing).toEqual([]);
    expect(workcopyPlacementPreview([graph], { x: 71, y: 0, width: 2, height: 1 })).toBeNull();
    expect(workcopyPlacementPreview([{ ...graph, height: 65 }], graph)).toBeNull();
  });
  it('suggests a free position without changing or overlapping existing widgets', () => {
    expect(firstAvailableWorkcopyPosition([graph], 36, 4)).toEqual({ x: 36, y: 0 });
    expect(firstAvailableWorkcopyPosition([{ ...graph, width: 72, height: 64 }], 1, 1)).toBeNull();
    expect(firstAvailableWorkcopyPosition([{ ...graph, width: 73 }], 1, 1)).toBeNull();
    expect(firstAvailableWorkcopyPosition([], 0, 4)).toBeNull();
    expect(graph.x).toBe(0);
  });
});
