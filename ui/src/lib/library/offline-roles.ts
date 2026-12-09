import type { PageHostSelection, PageRole } from './client';

const slug = /^[a-z][a-z0-9_-]{1,63}$/;

/** Generate a slot ID without colliding with any existing or in-progress role. */
export function nextSlotId(role: PageRole, roles: Record<string, PageRole>): string | null {
  const slots = role.slots ?? [];
  if (role.cardinality !== 'many' || slots.length >= 256) return null;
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

export function validNewRole(id: string, role: PageRole, roles: Record<string, PageRole>): boolean {
  const slots = role.slots ?? [];
  const usedSlots = new Set(Object.values(roles).flatMap((item) => item.slots ?? []));
  return slug.test(id) && !Object.hasOwn(roles, id) && Object.keys(roles).length < 64
    && slots.length > 0 && slots.length <= 256 && (role.cardinality !== 'one' || slots.length === 1)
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
