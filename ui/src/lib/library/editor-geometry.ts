import type { CatalogMetric, NewOfflinePage, OfflineDashboard, PageLayout, PageMetricChoice } from './client';
import { validSource } from './offline-roles';
type Widget = NewOfflinePage['widgets'][number];
export type FixedLayout = Extract<PageLayout, { mode: 'fixed' }>;
export type LayoutChange = { index: number; layout: FixedLayout };
export function validGroup(widgets: readonly Widget[], changes: readonly LayoutChange[]): boolean {
  const indices = new Set(changes.map((change) => change.index));
  if (changes.length === 0 || indices.size !== changes.length) return false;
  const untouched = widgets.map((widget, index) => indices.has(index) ? { ...widget, layout: undefined } : widget);
  return changes.every((change, at) => change.index >= 0 && change.index < widgets.length && !repeatLayout(widgets[change.index])
    && validBox(change.layout, untouched, change.index) && !changes.some((other, position) => at !== position && overlaps(change.layout, other.layout)));
}
export function moveSelection(widgets: readonly Widget[], ids: readonly string[], dx: number, dy: number): LayoutChange[] | null {
  const changes: LayoutChange[] = [];
  for (const id of ids) {
    const index = widgets.findIndex((widget) => widget.widget_id === id); const layout = widgets[index]?.layout;
    if (layout?.mode !== 'fixed') return null;
    changes.push({ index, layout: { ...layout, x: layout.x + dx, y: layout.y + dy } });
  }
  return validGroup(widgets, changes) ? changes : null;
}
export function pointerBox(original: FixedLayout, dx: number, dy: number, cellWidth: number, cellHeight: number, resize: boolean): FixedLayout {
  const columns = Math.round(dx / cellWidth); const rows = Math.round(dy / cellHeight);
  return resize ? { ...original, w: original.w + columns, h: original.h + rows }
    : { ...original, x: original.x + columns, y: original.y + rows };
}
export function overlaps(a: FixedLayout, b: FixedLayout): boolean {
  return a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
}
export function validBox(box: FixedLayout, widgets: readonly Widget[], index: number): boolean {
  return [box.x, box.y, box.w, box.h].every(Number.isInteger) && box.x >= 0 && box.y >= 0
    && box.w >= 1 && box.h >= 1 && box.x + box.w <= 72 && box.y + box.h <= 64
    && !widgets.some((widget, at) => at !== index && widget.layout?.mode === 'fixed' && overlaps(box, widget.layout));
}
export function repeatLayout(widget: Widget): boolean { return widget.kind === 'item_value' && widget.expansion === 'widget_per_host'; }
export function resizeAutomaticRepeat(widget: Widget, w: number, h: number): Extract<PageLayout, { mode: 'auto' }> | null {
  if (!repeatLayout(widget) || widget.layout?.mode !== 'auto'
    || !Number.isInteger(w) || !Number.isInteger(h) || w < 1 || w > 72 || h < 1 || h > 64) return null;
  return { mode: 'auto', w, h };
}

export function firstFree(widgets: readonly Widget[], index: number): FixedLayout | null {
  const widget = widgets[index];
  if (repeatLayout(widget)) return null;
  const { w, h } = widget.layout ?? { w: widget.kind === 'graph' ? 36 : 12, h: 5 };
  for (let y = 0; y <= 64 - h; y++) for (let x = 0; x <= 72 - w; x++) {
    const box = { mode: 'fixed' as const, x, y, w, h };
    if (validBox(box, widgets, index)) return box;
  }
  return null;
}

/** Preview only unexpanded, known shapes. */
export function automaticLayoutPreview(widgets: readonly Widget[]): Array<FixedLayout | null> | null {
  if (widgets.some((widget) => repeatLayout(widget) || widget.kind === 'preserved')) return null;
  const layouts = widgets.map((widget): PageLayout => widget.layout ?? { mode: 'auto', w: widget.kind === 'graph' ? 36 : 12, h: 5 });
  return placeAutomaticLayouts(layouts)?.map((box, index) => layouts[index].mode === 'auto' ? box : null) ?? null;
}

export type PreviewDashboard = Pick<OfflineDashboard['bundle']['project']['root'], 'pages' | 'rotation'>;
export type RepeatedItemPlacement = { slot: string; box: FixedLayout };
export type MixedLayoutPreview = { graph: FixedLayout; cards: RepeatedItemPlacement[] };

function isSingleDefaultPage(dashboard: PreviewDashboard | undefined): boolean {
  return dashboard?.pages.length === 1
    && (!dashboard.rotation || (dashboard.rotation.auto_start && dashboard.rotation.display_period === 30));
}

function catalogMetric(metric: PageMetricChoice, metrics: Record<string, CatalogMetric[]>): CatalogMetric | undefined {
  return metrics[metric.catalog_id]?.find((entry) => entry.id === metric.metric_id);
}

function ordinaryNumeric(metric: PageMetricChoice, metrics: Record<string, CatalogMetric[]>): boolean {
  const entry = catalogMetric(metric, metrics);
  return !!entry && (entry.origin === 'template_item' || entry.origin === 'host_item')
    && isNumeric(entry);
}

function isNumeric(metric: CatalogMetric): boolean {
  return metric.value_type === 'numeric_float' || metric.value_type === 'numeric_unsigned';
}

type ItemWidget = Extract<Widget, { kind: 'item_value' }>;

function repeatedItemSlots(
  widget: ItemWidget, roles: NewOfflinePage['roles']
): string[] | null {
  if (widget.expansion !== 'widget_per_host' || widget.hosts.selection !== 'all'
    || !validSource(widget.hosts, roles)) return null;
  const { cardinality, slots } = roles[widget.hosts.role];
  return cardinality === 'many' && slots
    && new Set(slots).size === slots.length ? slots : null;
}

export function supportsMixedRepeatedCardCount(count: number): boolean {
  return Number.isInteger(count) && count >= 2 && count <= 16;
}

/** Match the draft shape of the Zabbix 8.0.0 repeated-item Create contract. */
export function repeatedItemLayoutPreview(
  dashboard: PreviewDashboard | undefined,
  widgets: readonly Widget[],
  roles: NewOfflinePage['roles'],
  metrics: Record<string, CatalogMetric[]>
): RepeatedItemPlacement[] | null {
  if (!isSingleDefaultPage(dashboard) || widgets.length !== 1) return null;
  const [widget] = widgets;
  if (widget.kind !== 'item_value' || widget.layout?.mode !== 'auto') return null;
  if (!ordinaryNumeric(widget.metric, metrics)) return null;
  const slots = repeatedItemSlots(widget, roles);
  if (!slots || (slots.length !== 2 && slots.length !== 3)) return null;
  const layout = widget.layout;
  return placeAutomaticLayouts(slots.map(() => layout))?.map((box, index) => ({ slot: slots[index], box })) ?? null;
}

/** Layout of the mixed 8.0.0 Create shape using only declared roles and metrics. */
export function mixedLayoutPreview(
  dashboard: PreviewDashboard | undefined,
  widgets: readonly Widget[],
  roles: NewOfflinePage['roles'],
  metrics: Record<string, CatalogMetric[]>
): MixedLayoutPreview | null {
  if (!isSingleDefaultPage(dashboard) || widgets.length !== 2) return null;
  const [graph, card] = widgets;
  if (graph.kind !== 'graph' || card.kind !== 'item_value') return null;
  const graphLayout = graph.layout;
  const cardLayout = card.layout;
  if (!graphLayout || cardLayout?.mode !== 'auto') return null;
  const slots = repeatedItemSlots(card, roles);
  if (!slots || !supportsMixedRepeatedCardCount(slots.length)) return null;
  const cardMetric = catalogMetric(card.metric, metrics);
  if (cardMetric?.origin === 'lld_prototype') {
    const [row] = graph.metrics;
    if (!isNumeric(cardMetric) || slots.length > 4 || graph.metrics.length !== 1 || !row ||
        row.hosts.selection !== 'all' || row.hosts.role !== card.hosts.role ||
        row.catalog_id !== card.metric.catalog_id || row.metric_id !== card.metric.metric_id) return null;
    return placeMixedLayouts(graphLayout, cardLayout, slots);
  }
  if (!ordinaryNumeric(card.metric, metrics)) return null;

  const graphPlaces = new Set<string>();
  const graphRows: typeof graph.metrics = [];
  let sharedRows = 0;
  for (const source of graph.metrics) {
    const { hosts } = source;
    const places = roles[hosts.role]?.slots;
    if (!places || !validSource(hosts, roles) || !ordinaryNumeric(source, metrics)) return null;
    const sharesMetric = hosts.role === card.hosts.role && source.catalog_id === card.metric.catalog_id
      && source.metric_id === card.metric.metric_id;
    for (const slot of places) {
      if (hosts.selection === 'slot' && slot !== hosts.slot_id) continue;
      const place = `${hosts.role}/${slot}`;
      if (graphPlaces.has(place) || graphPlaces.size === 2) return null;
      if (slots.length > 3 && (hosts.role !== card.hosts.role || slot !== slots[graphPlaces.size])) return null;
      if (sharesMetric) {
        if (slot !== slots[graphPlaces.size]) return null;
        sharedRows++;
      }
      graphPlaces.add(place);
      graphRows.push(source);
    }
  }
  if (graphPlaces.size !== 2 || sharedRows === 1) return null;
  if (slots.length > 3 && sharedRows === 0) {
    const [first, second] = graphRows;
    const [firstKey, secondKey, cardKey] = [first, second, card.metric].map((source) => {
      const selector = catalogMetric(source, metrics)?.selector;
      return selector?.kind === 'key' ? selector.value : undefined;
    });
    if (!firstKey || !secondKey || !cardKey || firstKey === cardKey || secondKey === cardKey ||
        (firstKey === secondKey && (first.catalog_id !== second.catalog_id || first.metric_id !== second.metric_id))) return null;
  }
  return placeMixedLayouts(graphLayout, cardLayout, slots);
}

function placeMixedLayouts(graphLayout: PageLayout, cardLayout: PageLayout, slots: string[]): MixedLayoutPreview | null {
  const boxes = placeAutomaticLayouts([graphLayout, ...slots.map(() => cardLayout)]);
  return boxes ? { graph: boxes[0], cards: slots.map((slot, index) => ({ slot, box: boxes[index + 1] })) } : null;
}

// Mirrors portable_lld_review/graph_8_0/layout.rs: reserve fixed boxes first,
// then search row by row from the top left for each automatic box in order.
function placeAutomaticLayouts(layouts: readonly PageLayout[]): FixedLayout[] | null {
  const result: FixedLayout[] = [];
  const occupied: FixedLayout[] = [];
  const fits = (box: FixedLayout) => [box.x, box.y, box.w, box.h].every(Number.isInteger)
    && box.x >= 0 && box.y >= 0 && box.w >= 1 && box.h >= 1
    && box.x + box.w <= 72 && box.y + box.h <= 64 && occupied.every((other) => !overlaps(box, other));
  for (const layout of layouts) {
    if (layout.mode === 'fixed') {
      if (!fits(layout)) return null;
      occupied.push(layout);
    }
  }
  for (const layout of layouts) {
    if (layout.mode === 'fixed') {
      result.push(layout);
      continue;
    }
    const { w, h } = layout;
    if (![w, h].every(Number.isInteger) || w < 1 || h < 1 || w > 72 || h > 64) return null;
    let found: FixedLayout | null = null;
    for (let y = 0; y <= 64 - h && !found; y++) for (let x = 0; x <= 72 - w; x++) {
      const box: FixedLayout = { mode: 'fixed', x, y, w, h };
      if (fits(box)) { found = box; break; }
    }
    if (!found) return null;
    result.push(found);
    occupied.push(found);
  }
  return result;
}
