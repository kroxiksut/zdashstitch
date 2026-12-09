/** Next unchecked source after the current one, wrapping once if necessary. */
export function nextUncheckedSource(total: number, current: number, checked: ReadonlySet<number>): number | null {
  for (let step = 1; step <= total; step += 1) {
    const candidate = (current + step) % total;
    if (!checked.has(candidate)) return candidate;
  }
  return null;
}

/** Do not prepare publication while a new review is in flight or unconfirmed. */
export function reviewNeedsAttention(busy: boolean, hasSelection: boolean, confirmed: boolean): boolean {
  return busy || (hasSelection && !confirmed);
}
