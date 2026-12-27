import { describe, expect, it } from 'vitest';
import { createI18n } from '../i18n';
import { templateImportError } from './template-import-errors';

describe('template import diagnostics', () => {
  it('explains known errors in both supported languages and preserves unknown diagnostic codes', () => {
    const ru = createI18n('ru'); const en = createI18n('en');
    expect(templateImportError(ru, 'template_export_value_type')).toContain('тип данных');
    expect(templateImportError(en, 'template_export_value_type')).toContain('value type');
    expect(templateImportError(ru, 'template_export_version')).toContain('7.4 или 8.0');
    expect(templateImportError(en, 'template_export_empty')).toContain('no templates');
    expect(templateImportError(en, 'template_export_size')).toContain('larger');
    expect(templateImportError(ru, 'duplicate_metric')).toContain('повторяется');
    expect(templateImportError(en, 'duplicate_metric')).toContain('duplicate');
    expect(templateImportError(en, 'other_error')).toContain('other_error');
  });
});
