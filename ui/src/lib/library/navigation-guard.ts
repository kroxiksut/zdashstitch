import { internalLinkPath } from '../shell/router';

export function guardEditorNavigation(pending: () => boolean, message: () => string): () => void {
  const currentPath = location.pathname;
  let bypass = false;
  const beforeUnload = (event: BeforeUnloadEvent): void => {
    if (pending()) { event.preventDefault(); event.returnValue = ''; }
  };
  const clicked = (event: MouseEvent): void => {
    const anchor = event.target instanceof Element ? event.target.closest('a') : null;
    if (!anchor || anchor.hasAttribute('download')) return;
    const path = internalLinkPath(anchor, location.origin, event);
    if (path === null || path === location.pathname || bypass || !pending()) return;
    event.preventDefault(); event.stopImmediatePropagation();
    if (window.confirm(message())) { bypass = true; anchor.click(); }
  };
  const popped = (event: PopStateEvent): void => {
    if (bypass) { bypass = false; return; }
    if (!pending()) return;
    const target = location.pathname;
    history.pushState(null, '', currentPath);
    event.stopImmediatePropagation();
    if (window.confirm(message())) {
      bypass = true; history.replaceState(null, '', target); window.dispatchEvent(new PopStateEvent('popstate'));
    }
  };
  window.addEventListener('beforeunload', beforeUnload);
  window.addEventListener('popstate', popped, true);
  document.addEventListener('click', clicked, true);
  return () => {
    window.removeEventListener('beforeunload', beforeUnload);
    window.removeEventListener('popstate', popped, true);
    document.removeEventListener('click', clicked, true);
  };
}
