<script lang="ts">
  import type { I18n } from '../i18n';
  import type { DashboardFileEdit } from './client';
  import { hostUses, replaceHost, validHostTarget } from './file-actions';

  let { edit = $bindable(), index, i18n, disabled }: {
    edit: DashboardFileEdit; index: number; i18n: I18n; disabled: boolean;
  } = $props();
  const dashboard = $derived(edit.dashboards[index]);
  const all = $derived(hostUses(dashboard));
  const options = $derived([...new Set(all.map(u => u.ref.host))]);
  let source = $state('');
  let target = $state('');
  const from = $derived(options.includes(source) ? source : options[0] ?? '');
  const affected = $derived(all.filter(u => u.ref.host === from));
  const blocked = $derived(affected.some(u => !u.ref.supported));
  const changes = $derived(edit.actions.filter(a => a.kind === 'replace_host').filter(a => a.dashboard === index));
  function apply() {
    if (!disabled && replaceHost(edit, index, from, target)) {
      source = target;
      target = '';
    }
  }
</script>

<details class="file-hosts">
  <summary>{i18n.t('dashboard_file.replace')}</summary>
  {#if options.length}
    <p>{i18n.t('dashboard_file.replace_note')}</p>
    <label>{i18n.t('dashboard_file.source')}
      <select value={from} disabled={disabled} onchange={(e) => { source = e.currentTarget.value; target = ''; }}>
        {#each options as host}<option value={host}>{host}</option>{/each}
      </select>
    </label>
    <label>{i18n.t('dashboard_file.target')}
      <input maxlength="128" bind:value={target} disabled={disabled || blocked} />
    </label>
    <p>{i18n.t('dashboard_file.replace_count', { count: affected.length })}</p>
    <ul>
      {#each affected as { p, w, ref }}
        {@const page = dashboard.pages[p]}
        {@const widget = page.widgets[w]}
        <li><bdi>{p + 1} · {page.name}</bdi> / <bdi>{w + 1} · {widget.name || widget.widget_type}</bdi>
          · <code>{ref.field}</code> · <bdi>{from}</bdi> → <bdi>{target}</bdi>
          {#if !ref.supported}<strong>{i18n.t('dashboard_file.blocked')}</strong>{/if}
        </li>
      {/each}
    </ul>
    {#if target && !validHostTarget(from, target)}<p role="alert">{i18n.t('dashboard_file.bad_host')}</p>{/if}
    <button type="button" disabled={disabled || blocked || edit.actions.length >= 64 || !validHostTarget(from, target)}
      onclick={apply}>{i18n.t('dashboard_file.replace_apply')}</button>
  {:else}
    <p>{i18n.t('dashboard_file.no_sources')}</p>
  {/if}
  {#if changes.length}
    <p role="status">{i18n.t('dashboard_file.history')}</p>
    <ol>{#each changes as change}<li><bdi>{change.from}</bdi> → <bdi>{change.to}</bdi></li>{/each}</ol>
  {/if}
</details>

<style>
  summary { cursor: pointer; font-weight: 600; }
  label { display: inline-grid; margin-inline-end: var(--space-3); gap: var(--space-1); max-inline-size: 100%; }
  input, select { min-inline-size: 0; max-inline-size: 100%; }
  ul { max-block-size: 14rem; overflow: auto; }
</style>
