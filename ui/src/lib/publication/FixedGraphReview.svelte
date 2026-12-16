<script lang="ts">
  import { resolveText } from '../components';
  import type { CommandFailure } from '../connections/client';
  import type { I18n } from '../i18n';
  import type { FixedGraphDraft, FixedGraphSelection } from '../workcopy/client';
  import { publicationCodeText } from './messages';

  let { i18n, draft, busy, failure, selected = $bindable<string[]>(), onsave, onreload }: {
    i18n: I18n;
    draft: FixedGraphDraft | null;
    busy: boolean;
    failure: CommandFailure | null;
    selected: string[];
    onsave: (selection: FixedGraphSelection | null) => void;
    onreload: () => void;
  } = $props();
</script>

{#if failure?.code === 'fixed_graph_unavailable'}
  <p role="alert">{resolveText(i18n, publicationCodeText(i18n, failure))}</p>
{:else}
<section class="fixed-graph" aria-labelledby="fixed-graph-title">
  <h2 id="fixed-graph-title">{i18n.t('publication.fixed_graph.title')}</h2>
  {#if busy && !draft}
    <p role="status">{i18n.t('common.state.loading')}</p>
  {/if}
  {#if draft?.review}
    {@const review = draft.review}
    <p>{i18n.t('publication.fixed_graph.help')}</p>
    <p>{i18n.t('publication.fixed_graph.patterns', { host: review.host_pattern, item: review.item_pattern })}</p>
    <fieldset disabled={busy}>
      <legend>{i18n.t('publication.fixed_graph.visible')}</legend>
      {#each review.rows as row (row.item_id)}
        <label>
          <input type="checkbox" value={row.item_id} bind:group={selected} />
          {row.host_name} · {row.name}{row.units ? ` (${row.units})` : ''}
        </label>
      {/each}
    </fieldset>
    <p role="status">{i18n.t('publication.fixed_graph.selected', { count: selected.length })}</p>
    <button type="button" disabled={busy || selected.length === 0}
      onclick={() => onsave({ fingerprint: review.fingerprint, item_ids: selected })}>
      {i18n.t('publication.fixed_graph.save')}
    </button>
  {:else if draft && !failure}
    <p>{i18n.t('publication.fixed_graph.unavailable')}</p>
  {/if}
  {#if draft?.saved_count}
    {#if draft.selected_item_ids.length === draft.saved_count}
      <p role="status">{i18n.t('publication.fixed_graph.saved', { count: draft.saved_count })}</p>
    {:else if draft.review && !failure}
      <p role="status">{i18n.t('publication.fixed_graph.changed')}</p>
    {/if}
    <button type="button" disabled={busy} onclick={() => onsave(null)}>
      {i18n.t('publication.fixed_graph.dynamic')}
    </button>
  {/if}
  {#if failure}<p role="alert">{resolveText(i18n, publicationCodeText(i18n, failure))}</p>{/if}
  {#if failure || (draft && !draft.review)}
    <button type="button" disabled={busy} onclick={onreload}>
      {i18n.t('publication.fixed_graph.reload')}
    </button>
  {/if}
</section>
{/if}

<style>
  .fixed-graph { margin-block: var(--space-4); }
  fieldset { display: grid; gap: var(--space-2); }
  label { display: flex; align-items: baseline; gap: var(--space-2); }
</style>
