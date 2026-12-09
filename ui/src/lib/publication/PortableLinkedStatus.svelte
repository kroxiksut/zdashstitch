<script lang="ts">
  import type { I18n, MessageId } from '../i18n';
  import type { PortableDeploymentLink, PortableLinkStatus } from './client';

  let { i18n, status, draftId, rootId, revision, link }: {
    i18n: I18n;
    status?: PortableLinkStatus;
    draftId: string;
    rootId: string;
    revision: number;
    link: Partial<Pick<PortableDeploymentLink, 'project_id' | 'root_id' | 'source_revision'>>;
  } = $props();

  const statusText = {
    current: 'publication.portable.current',
    changed: 'publication.portable.changed',
    other_server: 'publication.portable.other_server',
    missing_or_denied: 'publication.portable.missing'
  } as const satisfies Record<PortableLinkStatus, MessageId>;

  const earlierPublishedRevision = $derived.by(() => {
    const published = link.source_revision;
    return draftId && rootId && link.project_id === draftId && link.root_id === rootId &&
      typeof published === 'number' && Number.isSafeInteger(published) && published > 0 &&
      Number.isSafeInteger(revision) && revision > published ? published : null;
  });
</script>

{#if status}
  <span role="status">{i18n.t(statusText[status])}</span>
{/if}
{#if earlierPublishedRevision !== null}
  <details>
    <summary>{i18n.t('publication.blocker.newer_draft')}</summary>
    <p>{i18n.t('publication.portable.later_local_revision', { local: revision, published: earlierPublishedRevision })}</p>
  </details>
{/if}
