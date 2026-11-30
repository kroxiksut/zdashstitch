import { expect, it } from 'vitest';
import { filterConnectionProfiles, moveConnection } from './state';

it('filters names and addresses without changing their order', () => {
  const profiles = [
    { name: 'Лаборатория', endpoint_display: 'lab.local' },
    { name: 'Работа', endpoint_display: 'work.local' },
    { name: 'Лаб 2', endpoint_display: 'other.local' }
  ];
  expect(filterConnectionProfiles(profiles, ' ЛАБ ', 'ru').map((p) => p.name)).toEqual(['Лаборатория', 'Лаб 2']);
  expect(filterConnectionProfiles(profiles, 'WORK.LOCAL', 'en').map((p) => p.name)).toEqual(['Работа']);
  expect(filterConnectionProfiles(profiles, 'missing', 'en')).toEqual([]);
  expect(filterConnectionProfiles(profiles, '', 'ru')).toEqual(profiles);
});

it('reorders visible profiles without losing hidden profiles', () => {
  const ids = ['a', 'hidden', 'b', 'c'];
  expect(moveConnection(ids, 'a', 'b', true)).toEqual(['hidden', 'b', 'a', 'c']);
  expect(moveConnection(ids, 'c', 'a', false)).toEqual(['c', 'a', 'hidden', 'b']);
  expect(moveConnection(ids, 'a', 'missing', true)).toEqual(ids);
});
