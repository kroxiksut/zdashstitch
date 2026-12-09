/** Keep an explicit choice while asynchronous source lists arrive in either order. */
export function choosePageSource(current: string, arrivedIds: readonly string[]): string {
  return current || arrivedIds[0] || '';
}

/** Reconcile only after both source lists have been read successfully. */
export function reconcilePageSource(current: string, draftIds: readonly string[], libraryIds: readonly string[]): string {
  const available = [...draftIds, ...libraryIds];
  return available.includes(current) ? current : (available[0] ?? '');
}

export function missingPageSources(pending: readonly string[], available: readonly string[]): string[] {
  return pending.filter((id) => !available.includes(id));
}

/** Ignore responses from a request superseded by a newer page list or unmount. */
export function loadPageSources<T>(load: () => Promise<T>, apply: (value: T) => void, fail: () => void): () => void {
  let current = true;
  void load().then((value) => { if (current) apply(value); }).catch(() => { if (current) fail(); });
  return () => { current = false; };
}
