import type { ActiveConnection } from '../connections/client';
import type { PageRole } from './client';

/** Old projects may have roles without the logical places needed by the editor. */
export function rolesWithoutSlots(roles: Record<string, PageRole>): string[] {
  return Object.entries(roles).filter(([, role]) => !role.slots?.length).map(([id]) => id).sort();
}

/** Review state belongs to one active connection session, including reconnects. */
export function reviewConnectionKey(active: ActiveConnection | null): string {
  return JSON.stringify(active ? [active.local_id, active.context_generation, active.mode] : null);
}

export function sourceReviewScope(active: ActiveConnection | null, localId: string, revision: number, enabled: boolean): string {
  return JSON.stringify([reviewConnectionKey(active), localId, revision, enabled]);
}

/** Invalidated requests must not update a later review, even if its draft ID repeats. */
export class ReviewLifetime {
  private readonly controller = new AbortController();
  private epoch = 0;
  get signal(): AbortSignal { return this.controller.signal; }
  capture(): number { return this.epoch; }
  invalidate(): void { this.epoch += 1; }
  current(epoch: number): boolean { return !this.signal.aborted && epoch === this.epoch; }
  currentScope(epoch: number, requested: string, active: string): boolean {
    return this.current(epoch) && requested === active;
  }
  dispose(): void { this.controller.abort(); }
}
