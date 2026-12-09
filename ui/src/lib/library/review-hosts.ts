import { SvelteMap, SvelteSet } from 'svelte/reactivity';
import type { PageRole } from './client';

export interface ReviewHost { hostid: string; name: string }

export interface ReviewSourceAddress {
  page_index: number;
  widget_index: number;
  field_index: number;
  role: string;
  slot: string | null;
}

function sourceKey(source: ReviewSourceAddress): string {
  return JSON.stringify([source.page_index, source.widget_index, source.field_index]);
}

function roleSlotKey(roles: Record<string, PageRole>, source: ReviewSourceAddress): string | null {
  const slots = Object.hasOwn(roles, source.role) ? roles[source.role].slots : undefined;
  if (!source.slot || !slots || slots.filter((slot) => slot === source.slot).length !== 1) return null;
  return JSON.stringify([source.role, source.slot]);
}

/** Host-only suggestions derived from explicit confirmations in one review context. */
export class ReviewHostHints {
  private readonly confirmedHosts = new SvelteMap<string, ReviewHost | null>();
  private readonly editedSources = new SvelteSet<string>();

  constructor(private readonly scope: string) {}

  edit(source: ReviewSourceAddress): void {
    this.editedSources.add(sourceKey(source));
  }

  remember(roles: Record<string, PageRole>, source: ReviewSourceAddress, host: ReviewHost): void {
    this.edit(source);
    const key = roleSlotKey(roles, source);
    if (key === null) return;
    const previous = this.confirmedHosts.get(key);
    if (previous === null) return;
    this.confirmedHosts.set(key, previous && previous.hostid !== host.hostid ? null : { hostid: host.hostid, name: host.name });
  }

  forSource(scope: string, roles: Record<string, PageRole>, source: ReviewSourceAddress): ReviewHost | null {
    if (scope !== this.scope) return null;
    const key = roleSlotKey(roles, source);
    if (key === null || this.editedSources.has(sourceKey(source))) return null;
    return this.confirmedHosts.get(key) ?? null;
  }
}

/** A duplicate visible name needs a stable identifier in the selection list. */
export function duplicateHostNames(hosts: readonly ReviewHost[]): ReadonlySet<string> {
  const seen = new Set<string>();
  const duplicates = new Set<string>();
  for (const host of hosts) {
    if (seen.has(host.name)) duplicates.add(host.name);
    else seen.add(host.name);
  }
  return duplicates;
}
