<script lang="ts">
  import { resolveText } from '../components';
  import type { I18n, MessageId } from '../i18n';
  import { publicationCodeText, publicationRecovery, type PublicationRecovery } from './messages';
  import type { PublicationFailure } from './model';

  let { i18n, failure, bindingsPath, editorPath }: {
    i18n: I18n;
    failure: Pick<PublicationFailure, 'code' | 'params'>;
    bindingsPath?: string;
    editorPath?: string;
  } = $props();

  const headings = {
    connection: 'publication.blocker.connection',
    bindings: 'publication.blocker.bindings',
    refresh: 'publication.blocker.refresh',
    composition: 'publication.blocker.composition'
  } as const satisfies Record<PublicationRecovery, MessageId>;
  const action = $derived(publicationRecovery(failure));
  const heading = $derived(action ? headings[action] : null);
  const detail = $derived(publicationCodeText(i18n, failure));
  const link = $derived(action === 'connection' ? '/connections'
    : action === 'bindings' ? bindingsPath : action === 'composition' ? editorPath : undefined);
  const linkTitle = $derived(action === 'connection' ? 'nav.connections'
    : action === 'bindings' ? 'draft.nav.bindings' : 'draft.nav.structure');
</script>

<div class="publication-blocker">
  {#if heading}
    <p role="alert"><strong>{i18n.t(heading)}</strong></p>
    {#if link}<a class="button-link" href={link}>{i18n.t(linkTitle)}</a>{/if}
    <details>
      <summary>{i18n.t('publication.blocker.details')}</summary>
      <p>{resolveText(i18n, detail)}</p>
    </details>
  {:else}
    <p role="alert">{resolveText(i18n, detail)}</p>
  {/if}
</div>

<style>
  .publication-blocker { display: grid; gap: var(--space-2); justify-items: start; }
  p { margin-block: 0; }
</style>
