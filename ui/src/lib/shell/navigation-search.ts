import type { I18n, MessageId } from '../i18n';
import { resolveText, type LocalizedText } from '../components';
import { SETTINGS_ENTRIES, TOP_NAV } from './labels';
import { draftPath, serverCopyPath, settingsPath, type Route } from './router';

export interface NavigationResult {
  id: string;
  label: MessageId;
  path: string;
  target?: string;
  category: MessageId;
  available: boolean;
  aliases?: MessageId;
}

export function nextSearchSelection(current: number, count: number, direction: 1 | -1): number {
  return count > 0 ? ((Math.min(current, count - 1) + direction + count) % count) : 0;
}

/** Curated local navigation targets. This catalogue contains no server data or commands. */
export function navigationResults(route: Route, canClone = false): NavigationResult[] {
  const main: NavigationResult[] = TOP_NAV.map((entry) => ({
    id: `nav-${entry.section}`, label: entry.label.id as MessageId, path: entry.href,
    category: 'search.category.navigation', available: true
  }));
  const settings: NavigationResult[] = SETTINGS_ENTRIES.map((entry) => ({
    id: `settings-${entry.section}`, label: entry.label.id as MessageId, path: settingsPath(entry.section),
    category: 'settings.title', available: entry.available
  }));
  const controls: NavigationResult[] = [
    { id:'language', label:'settings.language.title', path:settingsPath('appearance'), target:'appearance-locale-title', category:'settings.appearance.title', available:true, aliases:'search.alias.language' },
    { id:'theme', label:'settings.theme.title', path:settingsPath('appearance'), target:'appearance-theme-title', category:'settings.appearance.title', available:true, aliases:'search.alias.theme' },
    { id:'motion', label:'settings.motion.title', path:settingsPath('appearance'), target:'appearance-motion-title', category:'settings.appearance.title', available:true },
    { id:'formats', label:'settings.formats.title', path:settingsPath('appearance'), target:'appearance-formats-title', category:'settings.appearance.title', available:true },
    { id:'autosave', label:'settings.autosave.title', path:settingsPath('editor'), target:'editor-autosave-title', category:'settings.editor.title', available:true, aliases:'search.alias.autosave' },
    { id:'canvas', label:'offline_editor.canvas', path:settingsPath('editor'), target:'editor-canvas-settings-title', category:'settings.editor.title', available:true }
  ];
  if (route.name === 'server_preview') controls.push({ id:'clone-preview', label:'server.preview.clone', path:serverCopyPath(route.connectionLocalId), category:'nav.server', available:canClone, aliases:'search.alias.clone' });
  if (route.name === 'draft') controls.push({ id:'clone-draft', label:'clone.title', path:draftPath(route.localId, 'bindings'), target:'clone-title', category:'draft.nav.bindings', available:canClone, aliases:'search.alias.clone' });
  return [...main, ...settings, ...controls];
}

export function searchNavigation(i18n: I18n, route: Route, query: string, canClone = false): NavigationResult[] {
  const words = query.trim().toLocaleLowerCase(i18n.locale).split(/\s+/).filter(Boolean);
  if (!words.length) return [];
  return navigationResults(route, canClone).map((result) => {
    const plain = (id: MessageId) => resolveText(i18n, { id } as LocalizedText);
    const name = plain(result.label).toLocaleLowerCase(i18n.locale);
    const terms = `${name} ${plain(result.category)} ${result.aliases ? plain(result.aliases) : ''}`.toLocaleLowerCase(i18n.locale);
    return { result, name, terms };
  }).filter(({ terms }) => words.every((word) => terms.includes(word)))
    .sort((a, b) => Number(b.name.startsWith(words[0])) - Number(a.name.startsWith(words[0])) || a.name.localeCompare(b.name, i18n.locale))
    .map(({ result }) => result);
}
