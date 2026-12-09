import type { DraftWidget } from '../shell/drafts';
import { GRID_COLUMNS, GRID_ROWS, rowsUsed, widgetBox } from '../shell/preview';

type Geometry = Pick<DraftWidget, 'x' | 'y' | 'width' | 'height'>;

function validGeometry(widget: Geometry): boolean {
  return [widget.x, widget.y, widget.width, widget.height].every(Number.isInteger)
    && widget.x >= 0 && widget.y >= 0 && widget.width > 0 && widget.height > 0
    && widget.x + widget.width <= GRID_COLUMNS && widget.y + widget.height <= GRID_ROWS;
}

/** Propose space in the opened snapshot; the server still checks the current revision. */
export function firstAvailableWorkcopyPosition(widgets: readonly DraftWidget[], width: number, height: number) {
  if (!validGeometry({ x: 0, y: 0, width, height }) || !widgets.every(validGeometry)) return null;
  for (let y = 0; y <= GRID_ROWS - height; y += 1) {
    for (let x = 0; x <= GRID_COLUMNS - width; x += 1) {
      const intersects = widgets.some((widget) => x < widget.x + widget.width && x + width > widget.x
        && y < widget.y + widget.height && y + height > widget.y);
      if (!intersects) return { x, y };
    }
  }
  return null;
}

/** Read-only visualization of the server-approved placement, not an insertion proof. */
export function workcopyPlacementPreview(widgets: readonly DraftWidget[], target: Geometry, replacedId?: string) {
  const existing = widgets.filter((widget) => widget.id !== replacedId);
  if (!validGeometry(target) || !existing.every(validGeometry)) return null;
  const rows = rowsUsed([...existing, target]);
  return {
    rows,
    existing: existing.map((widget) => ({ widget, box: widgetBox(widget, rows) })),
    target: widgetBox(target, rows)
  };
}
