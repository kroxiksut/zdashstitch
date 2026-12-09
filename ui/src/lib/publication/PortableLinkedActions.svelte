<script lang="ts">
  import { Button } from '../components';
  import type { I18n } from '../i18n';
  import type { DeploymentSlotStatus } from './model';

  let { i18n, slotStatus, url, canUpdate, canCheckGraphTitle = false, canCheckRoleGrowth = false, canEditAccess, disabled, onupdate, oneditaccess }: {
    i18n: I18n;
    slotStatus: DeploymentSlotStatus;
    url: string | null;
    canUpdate: boolean;
    canCheckGraphTitle?: boolean;
    canCheckRoleGrowth?: boolean;
    canEditAccess: boolean;
    disabled: boolean;
    onupdate: () => void;
    oneditaccess: () => void;
  } = $props();
</script>

{#if slotStatus === 'repeated'}
  {#if canCheckRoleGrowth}
    <p>{i18n.t('publication.portable.repeated_growth_conditions')}</p>
    <Button {i18n} label={{id:'publication.portable.check_repeated_growth'}} disabled={disabled || !canUpdate} onclick={onupdate} />
  {:else if canCheckGraphTitle}
    <p>{i18n.t('publication.blocker.graph_title_next')}</p>
    <details>
      <summary>{i18n.t('publication.blocker.details')}</summary>
      <p>{i18n.t('publication.portable.repeated_graph_title_conditions')}</p>
    </details>
    <Button {i18n} label={{id:'publication.portable.check_repeated_graph_title'}} disabled={disabled || !canUpdate} onclick={onupdate} />
  {:else}
    <p>{i18n.t('publication.portable.repeated_link_read_only')}</p>
  {/if}
  {#if url}
    <a class="button-link" href={url} target="_blank" rel="noopener noreferrer">{i18n.t('publication.action.open_in_zabbix')}</a>
  {:else}
    <p>{i18n.t('publication.portable.repeated_link_address_unavailable')} <a href="/connections">{i18n.t('nav.connections')}</a></p>
  {/if}
{:else}
  {#if slotStatus === 'unknown'}<p>{i18n.t('publication.portable.link_mapping_unavailable')}</p>{/if}
  {#if canUpdate}
    <Button {i18n} label={{id:'publication.portable.update_created'}} {disabled} onclick={onupdate} />
    {#if canEditAccess}
      <Button {i18n} label={{id:'publication.access.edit'}} {disabled} onclick={oneditaccess} />
    {/if}
  {/if}
{/if}
