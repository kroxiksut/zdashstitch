import type { OfflinePage, PageHostSelection, PageRole, PortablePageWidget } from './client';

const slug = /^[a-z][a-z0-9_-]{1,63}$/;

/** Generate a slot ID without colliding with any existing or in-progress role. */
export function nextSlotId(role: PageRole, roles: Record<string, PageRole>): string | null {
  const slots = role.slots ?? [];
  if (role.cardinality !== 'many') return null;
  const used = new Set([...Object.values(roles).flatMap((entry) => entry.slots ?? []), ...slots]);
  for (let index = 1; index <= used.size + 1; index += 1) {
    const candidate = `node-${index}`;
    if (!used.has(candidate)) return candidate;
  }
  return null;
}

export function appendsThirdSlot(previous: PageRole | undefined, changed: PageRole): boolean {
  const slots = previous?.slots;
  return previous?.cardinality === 'many' && changed.cardinality === 'many'
    && slots?.length === 2 && changed.slots?.length === 3
    && slots.every((slot, index) => changed.slots?.[index] === slot);
}

/** A new named slot must leave every existing source in the dashboard unchanged. */
export function canAppendDashboardRoleSlot(id: string, page: OfflinePage, dashboardPages: readonly OfflinePage['bundle']['project']['root'][]): boolean {
  const { root, roles } = page.bundle.project;
  const role = roles[id];
  const slots = role?.slots;
  if (role?.cardinality !== 'many' || slots?.length !== 2) return false;
  const keepsSource = (source: unknown): boolean => {
    if (!source || typeof source !== 'object' || !('role' in source) || typeof source.role !== 'string'
        || !('selection' in source)) return false;
    if (source.role !== id) return source.selection === 'one' || source.selection === 'all' || source.selection === 'slot';
    return source.selection === 'slot' && 'slot_id' in source && typeof source.slot_id === 'string'
      && slots.includes(source.slot_id);
  };
  const keepsWidgetSources = (widget: PortablePageWidget): boolean => {
    if (widget.type === 'graph') return widget.series.every(({ hosts }) => keepsSource(hosts));
    if (widget.type === 'item_value') return keepsSource(widget.hosts);
    return widget.registry_state === 'known' && widget.fields.every((field) => {
      if (!field || typeof field !== 'object' || !('registry_state' in field) || field.registry_state !== 'known'
          || !('name' in field) || typeof field.name !== 'string' || field.name.endsWith('._reference')
          || !('value' in field) || !field.value || typeof field.value !== 'object' || !('kind' in field.value)) return false;
      const { value } = field;
      if (value.kind === 'host') return keepsSource(value);
      if (value.kind === 'metric') return 'hosts' in value && keepsSource(value.hosts);
      return value.kind === 'integer' || value.kind === 'string';
    });
  };
  return root.widgets.every((widget) => keepsWidgetSources(widget) && (
    widget.type !== 'zabbix' || widget.widget_type !== 'svggraph'
    || (widget.layout.mode === 'fixed' && page.copied_graph_rows?.[widget.id]?.state === 'editable')
  )) && dashboardPages.every((sibling) => sibling.id === root.id || sibling.widgets.every(keepsWidgetSources));
}

export function validNewRole(id: string, role: PageRole, roles: Record<string, PageRole>): boolean {
  const slots = role.slots ?? [];
  const usedSlots = new Set(Object.values(roles).flatMap((item) => item.slots ?? []));
  return slug.test(id) && !Object.hasOwn(roles, id)
    && slots.length > 0 && (role.cardinality !== 'one' || slots.length === 1)
    && new Set(slots).size === slots.length && slots.every((slot) => slug.test(slot) && !usedSlots.has(slot));
}

export function validSource(hosts: PageHostSelection, roles: Record<string, PageRole>): boolean {
  const role = roles[hosts.role];
  if (!role?.slots?.length) return false;
  if (hosts.selection === 'slot') return !!hosts.slot_id && role.slots.includes(hosts.slot_id);
  return hosts.slot_id === undefined && (hosts.selection === 'all' || role.cardinality === 'one');
}

export function singleSource(hosts: PageHostSelection, roles: Record<string, PageRole>): boolean {
  return validSource(hosts, roles) && (hosts.selection === 'slot' || roles[hosts.role].cardinality === 'one');
}

/** Match the server's logical expansion: series order, then declared slot order. */
export function graphSourcePlaces(hosts: PageHostSelection, roles: Record<string, PageRole>): PageHostSelection[] {
  if (hosts.selection !== 'all' || !validSource(hosts, roles)) return [hosts];
  return (roles[hosts.role].slots ?? []).map((slot_id) => ({ role: hosts.role, selection: 'slot', slot_id }));
}
