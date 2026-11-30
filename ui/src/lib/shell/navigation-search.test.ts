import { describe, expect, it } from 'vitest';
import { createI18n } from '../i18n';
import { nextSearchSelection, searchNavigation } from './navigation-search';

describe('application navigation search', () => {
  it('wraps keyboard selection and handles a changed result count', () => {
    expect(nextSearchSelection(0, 3, -1)).toBe(2);
    expect(nextSearchSelection(2, 3, 1)).toBe(0);
    expect(nextSearchSelection(8, 2, 1)).toBe(0);
    expect(nextSearchSelection(0, 0, 1)).toBe(0);
  });
  it('finds localized settings using synonyms and ranks the name first', () => {
    const ru = createI18n('ru');
    const route = { name: 'start' } as const;
    expect(searchNavigation(ru, route, 'язык')[0]).toMatchObject({ id: 'language', target: 'appearance-locale-title' });
    expect(searchNavigation(ru, route, 'автосохранение')[0]).toMatchObject({ id: 'autosave', path: '/settings/editor' });
    expect(searchNavigation(createI18n('en'), route, 'dark').some((entry) => entry.id === 'theme')).toBe(true);
    expect(searchNavigation(ru, route, 'нет такого результата')).toEqual([]);
  });

  it('points cloning to the current preview or an eligible server-copy draft', () => {
    const ru = createI18n('ru');
    const preview = searchNavigation(ru, { name: 'server_preview', connectionLocalId: 'c1' }, 'клон', true);
    expect(preview.find((entry) => entry.id === 'clone-preview')).toMatchObject({ path: '/server/c1/copy', available: true });
    const draft = { name: 'draft', localId: 'd1', section: 'overview' } as const;
    expect(searchNavigation(ru, draft, 'клон', true).find((entry) => entry.id === 'clone-draft')).toMatchObject({ path: '/draft/d1/bindings', target: 'clone-title', available: true });
    expect(searchNavigation(ru, draft, 'клон', false).find((entry) => entry.id === 'clone-draft')?.available).toBe(false);
  });
});
