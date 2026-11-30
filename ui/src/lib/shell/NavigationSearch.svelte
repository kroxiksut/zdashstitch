<script lang="ts">
  import { tick } from 'svelte';
  import { Icon, resolveText, type LocalizedText } from '../components';
  import type { I18n } from '../i18n';
  import { nextSearchSelection, searchNavigation } from './navigation-search';
  import type { Route } from './router';

  let { i18n, route, canClone = false }: { i18n: I18n; route: Route; canClone?: boolean } = $props();
  let query = $state('');
  let open = $state(false);
  let selected = $state(0);
  let input: HTMLInputElement;
  const results = $derived(searchNavigation(i18n, route, query, canClone));

  function shortcut(event: KeyboardEvent) {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
      event.preventDefault(); open = true; void tick().then(() => input?.focus());
    }
  }
  function keydown(event: KeyboardEvent) {
    if (event.key === 'Escape') { open = false; return; }
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      selected = nextSearchSelection(selected, results.length, event.key === 'ArrowDown' ? 1 : -1);
    } else if (event.key === 'Enter' && results[selected]?.available) {
      event.preventDefault(); document.getElementById(`navigation-search-result-${selected}`)?.click();
    }
  }
</script>

<svelte:window onkeydown={shortcut} />
<div class="navigation-search" onfocusout={(event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) open = false; }}>
  <div class="navigation-search-input"><Icon name="search" size={18} />
    <input bind:this={input} type="search" bind:value={query} maxlength="128"
      aria-label={i18n.t('search.placeholder')} placeholder={i18n.t('search.placeholder')}
      aria-controls="navigation-search-results"
      onfocus={() => { open = true; }} oninput={() => { open = true; selected = 0; }} onkeydown={keydown} />
    <kbd>{i18n.t('search.shortcut')}</kbd>
  </div>
  {#if open && query.trim() !== ''}
    <div class="navigation-search-results" id="navigation-search-results" aria-live="polite">
      {#if results.length === 0}<p>{i18n.t('search.empty')}</p>{:else}
        <ul>{#each results as result, index (result.id)}
          <li class:search-selected={index === selected}>
            {#if result.available}
              <a id={`navigation-search-result-${index}`} href={result.path} data-search-target={result.target}
                onclick={() => { open = false; }}>
                <span>{resolveText(i18n, { id: result.label } as LocalizedText)}</span>
                <small>{resolveText(i18n, { id: result.category } as LocalizedText)}</small>
              </a>
            {:else}
              <span class="search-unavailable">{resolveText(i18n, { id: result.label } as LocalizedText)}
                <small>{i18n.t('search.unavailable')}</small></span>
            {/if}
          </li>
        {/each}</ul>
      {/if}
    </div>
  {/if}
</div>
