<script lang="ts">
  import { untrack } from 'svelte';
  import { failureOf, type CommandFailure } from '../connections/client';
  import type { I18n } from '../i18n';
  import { createHttpWorkcopyClients, type FixedGraphDraft, type FixedGraphSelection } from '../workcopy/client';
  import FixedGraphReview from './FixedGraphReview.svelte';

  let { i18n, localId, connectionId, onchanged }: {
    i18n: I18n;
    localId: string;
    connectionId: string;
    onchanged?: () => void;
  } = $props();

  const client = createHttpWorkcopyClients();
  let draft = $state<FixedGraphDraft | null>(null);
  let selected = $state<string[]>([]);
  let busy = $state(false);
  let failure = $state<CommandFailure | null>(null);
  let reviewRequest = $state(0);

  function show(value: FixedGraphDraft): void {
    draft = value;
    selected = [...value.selected_item_ids];
  }

  function clearReview(): void {
    if (draft) draft = { ...draft, review: null, selected_item_ids: [] };
    selected = [];
  }

  $effect(() => {
    reviewRequest;
    const request = new AbortController();
    busy = true;
    failure = null;
    untrack(clearReview);
    void client.fixedGraph(connectionId, localId, request.signal).then(show).catch((error: unknown) => {
      if (!request.signal.aborted) failure = failureOf(error);
    }).finally(() => {
      if (!request.signal.aborted) busy = false;
    });
    return () => request.abort();
  });

  async function save(selection: FixedGraphSelection | null): Promise<void> {
    if (!draft || busy) return;
    busy = true;
    failure = null;
    try {
      show(await client.saveFixedGraph(connectionId, localId, draft.revision, selection));
      onchanged?.();
    } catch (error) {
      clearReview();
      failure = failureOf(error);
    } finally {
      busy = false;
    }
  }
</script>

<FixedGraphReview {i18n} {draft} {busy} {failure} bind:selected
  onsave={(selection) => void save(selection)} onreload={() => { reviewRequest += 1; }} />
