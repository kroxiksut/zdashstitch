<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { ReplaceHostInventory } from '../bindings/model';
  import type { I18n } from '../i18n';
  import { Button, StatusBadge, resolveText } from '../components';
  import ComingLater from './ComingLater.svelte';
  import { isoTime, type DraftDetail, type DraftWidget } from './drafts';
  import { SHORT_DATE_TIME, displayName, localProvenanceText, numberedPageName, pageName, widgetSize, widgetTypeName } from './format';
  import { DRAFT_SECTION_LABEL, overviewSteps, widgetTypeLabel } from './labels';
  import { draftPath } from './router';
  import { DEFAULT_SCREEN_WIDTH, previewAspectRatio, rowsUsed, widgetBox } from './preview';
  import GraphAppearance from './GraphAppearance.svelte';
  import ItemAppearance from './ItemAppearance.svelte';
  import StaticWidgetAppearance from './StaticWidgetAppearance.svelte';
  import { previewShowsHeader, staticWidgetShape } from './static-widget-preview';
  import WidgetSources from './WidgetSources.svelte';

  // «Overview» (P1-01B, mockup 07-01): source, target, composition in grid cells and next steps.
  let { i18n, draft, connected = false, appendPage, inventory = null, inventoryLoading = false, inventoryUnavailable = false, refreshNames, namesBusy = false, namesFailed = false }: {
    i18n: I18n;
    draft: DraftDetail;
    connected?: boolean;
    appendPage?: Snippet;
    inventory?: ReplaceHostInventory | null;
    inventoryLoading?: boolean;
    inventoryUnavailable?: boolean;
    refreshNames?: () => Promise<void>;
    namesBusy?: boolean;
    namesFailed?: boolean;
  } = $props();

  function unsupported(widget: DraftWidget): boolean {
    return !widget.editable || widgetTypeLabel(widget.type) === null;
  }

  const anyUnsupported = $derived(draft.pages.some((page) => page.widgets.some(unsupported)));
  const steps = $derived(overviewSteps(draft.kind));
  let previewPageIndex = $state(0);
  const previewPage = $derived(draft.pages[previewPageIndex] ?? draft.pages[0]);
  const previewRows = $derived(previewPage ? rowsUsed(previewPage.widgets) : 0);
  const missingGraphNames = $derived(draft.pages.some((page) => page.widgets.some((widget) => widget.graph_appearance?.datasets?.some((dataset) => dataset.unresolved_items > 0))));
  function widgetHosts(page: number, widget: number): string[] {
    return inventory?.hosts.filter((host) => host.references.some((ref) => ref.page_index === page && ref.widget_index === widget)).map((host) => host.name) ?? [];
  }
</script>

<section class="workspace-section" aria-labelledby="overview-title">
  <h2 id="overview-title">{i18n.t('draft.nav.overview')}</h2>

  <div class="overview-layout">
    <div class="overview-main">
      {#if previewPage}
        <section class="card" aria-labelledby="overview-preview-title">
          <h3 id="overview-preview-title">{i18n.t('draft.preview.title')}</h3>
          <p class="muted">{i18n.t('server.preview.layout_only')}</p>
          {#if previewPage.widgets.some((widget) => staticWidgetShape(widget.type))}
            <p class="muted">{i18n.t('draft.preview.static_note')}</p>
          {/if}
          {#if missingGraphNames && refreshNames}
            <Button {i18n} label={{ id: 'draft.preview.refresh_names' }} busy={namesBusy} disabled={namesBusy} onclick={() => void refreshNames()} />
            {#if namesFailed}<p role="alert">{i18n.t('draft.preview.refresh_names_failed')}</p>{/if}
          {/if}
          {#if draft.pages.length > 1}
            <label for="overview-preview-page">{i18n.t('draft.overview.preview_page')}</label>
            <select id="overview-preview-page" bind:value={previewPageIndex}>
              {#each draft.pages as page, index (page.id)}<option value={index}>{numberedPageName(i18n, page.name, index + 1)}</option>{/each}
            </select>
          {/if}
          <div class="preview-canvas" style:aspect-ratio={previewAspectRatio(DEFAULT_SCREEN_WIDTH, previewRows)}>
            {#each previewPage.widgets as widget (widget.id)}
              {@const box = widgetBox(widget, previewRows)}
              <div class="preview-widget" class:graph-preview={widget.type === 'svggraph'} style:left={`${box.left}%`} style:width={`${box.width}%`} style:top={`${box.top}%`} style:height={`${box.height}%`}>
                <span class={previewShowsHeader(widget) ? 'widget-name' : 'visually-hidden'}>{displayName(widget.name, widgetTypeName(i18n, widget.type))}</span>
                {#if widget.type === 'svggraph'}<GraphAppearance {i18n} appearance={widget.graph_appearance} />
                {:else if widget.type === 'item'}<ItemAppearance {i18n} {widget} />
                {:else if staticWidgetShape(widget.type)}<StaticWidgetAppearance {i18n} type={widget.type} appearance={widget.static_appearance} />
                {:else}<span class="muted">{widgetTypeName(i18n, widget.type)}</span>{/if}
              </div>
            {/each}
          </div>
          <p><a href={draftPath(draft.local_id, 'structure')}>{i18n.t('draft.overview.open_structure')}</a></p>
        </section>
      {/if}
      <div class="overview-cards">
        <section class="card" aria-labelledby="overview-source-title">
          <h3 id="overview-source-title" class="eyebrow">{i18n.t('draft.overview.source')}</h3>
          {#if draft.origin === 'server_copy' && draft.source}
            <dl class="details-list">
              <div>
                <dt>{i18n.t('object.kind.dashboard')}</dt>
                <dd>{draft.source.dashboard_name}</dd>
              </div>
              {#if draft.source.page_name !== undefined}
                <div>
                  <dt>{i18n.t('object.kind.page')}</dt>
                  <dd>{pageName(i18n, draft.source.page_name, draft.source.page_number)}</dd>
                </div>
              {/if}
              <div>
                <dt>{i18n.t('draft.overview.snapshot')}</dt>
                <dd><time datetime={isoTime(draft.source.snapshot_at)}>{i18n.date(draft.source.snapshot_at, SHORT_DATE_TIME)}</time></dd>
              </div>
            </dl>
            <ComingLater
              {i18n}
              id="overview-source-actions"
              hint={connected ? { id: 'common.state.coming_later' } : { id: 'draft.overview.needs_connection' }}
            >
              <Button {i18n} label={{ id: 'draft.action.check_source' }} disabled />
            </ComingLater>
          {:else if draft.provenance}
            <p>{localProvenanceText(i18n, draft.provenance, true)}</p>
          {:else}
            <p>{resolveText(i18n, { id: 'object.origin.local' })}</p>
          {/if}
        </section>

        <section class="card" aria-labelledby="overview-target-title">
          <h3 id="overview-target-title" class="eyebrow">{i18n.t('draft.overview.target')}</h3>
          <p>{draft.target ? draft.target.dashboard_name : i18n.t('draft.overview.target.none')}</p>
          <p class="muted">{i18n.t('draft.overview.target.independent')}</p>
          {#if appendPage}
            {@render appendPage()}
          {:else}
            <ComingLater {i18n} id="overview-target-actions">
              <Button {i18n} label={{ id: 'startup.action.choose_dashboard' }} disabled />
            </ComingLater>
          {/if}
        </section>
      </div>

      <section class="composition" aria-labelledby="overview-composition-title">
        {#if draft.kind === 'dashboard' && draft.origin === 'server_copy'}
          <a class="button-link primary" href={draftPath(draft.local_id, 'bindings')}>{i18n.t('server.preview.clone_action')}</a>
          <p class="muted">{i18n.t('server.preview.clone_in_bindings')}</p>
        {/if}
        <h3 id="overview-composition-title" class="eyebrow">
          {i18n.t(draft.kind === 'page' ? 'draft.overview.composition.page' : 'draft.overview.composition.dashboard')}
        </h3>
        <p class="muted">{i18n.t('draft.overview.composition.help')}</p>
        {#if inventoryLoading}<p class="muted">{i18n.t('server.preview.sources_loading')}</p>{/if}
        {#if inventoryUnavailable}<p role="status">{i18n.t('server.preview.sources_unavailable')}</p>{/if}
        {#each draft.pages as page, pageIndex (page.id)}
          {#if draft.kind === 'dashboard'}
            <h4 id={`overview-page-${pageIndex}`}>
              {numberedPageName(i18n, page.name, pageIndex + 1)}
              <span class="muted">{i18n.t('object.page.widget_count', { count: page.widgets.length })}</span>
            </h4>
          {/if}
          <ul class="widget-cards" aria-labelledby={draft.kind === 'dashboard' ? `overview-page-${pageIndex}` : 'overview-composition-title'}>
            {#each page.widgets as widget, widgetIndex (widget.id)}
              <li class="widget-card">
                <span class="widget-name">{displayName(widget.name, widgetTypeName(i18n, widget.type))}</span>
                <span class="muted" class:technical={!widgetTypeLabel(widget.type)}>{widgetSize(i18n, widget)}</span>
                {#if widget.host_name}<span class="muted">{i18n.t('draft.overview.widget_host', { host: widget.host_name })}</span>{/if}
                {#if widgetHosts(pageIndex, widgetIndex).length}
                  <span class="muted">{i18n.t('server.preview.widget_hosts', { hosts: widgetHosts(pageIndex, widgetIndex).join(', ') })}</span>
                {/if}
                {#if inventory?.unattributed.some((ref) => ref.page_index === pageIndex && ref.widget_index === widgetIndex)}
                  <span class="muted">{i18n.t('server.preview.sources_partial')}</span>
                {/if}
                {#if widget.type === 'svggraph' || widget.type === 'item'}
                  <details>
                    <summary>{i18n.t('draft.preview.widget_sources')}</summary>
                    <WidgetSources {i18n} {widget} />
                  </details>
                {/if}
                {#if unsupported(widget)}<StatusBadge {i18n} label={{ id: 'common.state.edit_unsupported' }} tone="warning" />{/if}
              </li>
            {/each}
          </ul>
        {/each}
        {#if anyUnsupported}<p class="muted">{i18n.t(draft.source?.server_version === '8.0.0' ? 'server.preview.edit_scope_8' : 'draft.overview.edit_unsupported_note')}</p>{/if}
      </section>
    </div>

    <section class="card overview-steps" aria-labelledby="overview-steps-title">
      <h3 id="overview-steps-title" class="eyebrow">{i18n.t('draft.overview.next_steps')}</h3>
      <ol class="steps">
        {#each steps as step, index (step.label.id)}
          {@const title = i18n.t('draft.overview.step.numbered', { number: index + 1, step: resolveText(i18n, step.label) })}
          <li>
            <span class="step-title">{title}</span>
            <span class="muted">{resolveText(i18n, step.help)}</span>
            <!-- P2-08A: a step with its own section opens it directly. -->
            {#if step.section}
              <a class="button-link step-link" href={draftPath(draft.local_id, step.section)}>
                {i18n.t('draft.overview.step.open_section', { section: resolveText(i18n, DRAFT_SECTION_LABEL[step.section]) })}
              </a>
            {/if}
          </li>
        {/each}
      </ol>
      {#if draft.kind === 'page' && !appendPage}
        <ComingLater {i18n} id="overview-append-actions">
          <Button {i18n} variant="primary" label={{ id: 'intent.append_page' }} disabled />
        </ComingLater>
      {/if}
    </section>
  </div>
</section>
