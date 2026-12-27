import type { I18n } from '../i18n';

/** Use only known codes; never present source values from an untrusted file. */
export function templateImportError(i18n: I18n, code: string): string {
  switch (code) {
    case 'duplicate_metric': return i18n.t('template_import.duplicate_metric');
    case 'template_export_value_type': return i18n.t('template_import.invalid_value_type');
    case 'template_export_version': return i18n.t('template_import.invalid_version');
    case 'template_export_empty': return i18n.t('template_import.no_templates');
    case 'template_export_size': return i18n.t('template_import.too_large');
    default: return i18n.t('template_import.rejected', { code });
  }
}
