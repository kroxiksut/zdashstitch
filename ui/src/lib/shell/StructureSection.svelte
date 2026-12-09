<script lang="ts">
  import type { I18n } from '../i18n';
  import { Button, TreeList, type DisplayText, type LocalizedText, type UserText } from '../components';
  import ComingLater from './ComingLater.svelte';
  import GraphAppearance from './GraphAppearance.svelte';
  import ItemAppearance from './ItemAppearance.svelte';
  import StaticWidgetAppearance from './StaticWidgetAppearance.svelte';
  import WidgetSources from './WidgetSources.svelte';
  import { previewShowsHeader, staticAppearanceFor, staticColumnLabel, staticWidgetSettings, staticWidgetShape } from './static-widget-preview';
  import WorkcopyStyleAction from '../library/WorkcopyStyleAction.svelte';
  import WorkcopyBlueprintAction from '../library/WorkcopyBlueprintAction.svelte';
  import { widgetCount, type DraftDetail, type DraftWidget } from './drafts';
  import { dashboardPropertiesText, displayName, numberedPageName, periodText, widgetGeometry, widgetTypeName } from './format';
  import {
    DEFAULT_SCREEN_WIDTH,
    previewAspectRatio,
    rowsUsed,
    widgetBox
  } from './preview';

  // «Structure» for viewing (P1-01B §2a, mockup 08-01): tree as in Zabbix and a page preview
  // in grid proportions. Structure operations and the editor arrive later (P4); they stay visible
  // but unavailable (P1-01H §6). Synthetic data is off and unavailable until P1-04I is built.
  // `readonly` (P2-05E, a server dashboard before copying): no structure or editor actions at all,
  // since a server dashboard is never edited in place.
  let { i18n, draft, readonly = false, copyStyle, copyBlueprint, editorPath, clonePath }: {
    i18n: I18n;
    draft: Pick<DraftDetail, 'kind' | 'name' | 'pages' | 'properties' | 'compatibility'>;
    readonly?: boolean;
    copyStyle?: { id: string; serverVersion: string };
    copyBlueprint?: { id: string; serverVersion: string; connected: boolean; onchanged: () => void };
    editorPath?: string;
    clonePath?: string;
  } = $props();

  function previewLabel(widget: DraftWidget): string {
    const name = displayName(widget.name, widgetTypeName(i18n, widget.type));
    if (staticWidgetShape(widget.type)) {
      const config = staticAppearanceFor(widget.type, widget.static_appearance);
      const settings = staticWidgetSettings(i18n, config);
      if (config?.kind === 'tophosts' && Array.isArray(config.column_titles)) {
        settings.push(...config.column_titles.slice(0, 16).map((code, index) =>
          staticColumnLabel(i18n, code) || i18n.t('draft.preview.static_unknown_column', { position: index + 1 })
        ));
      }
      const hint = settings.length ? 'draft.preview.static_settings' : 'draft.preview.schematic';
      return [name, i18n.t(hint), ...settings].join(' · ');
    }
    if (widget.type !== 'item') return name;
    const item = widget.item_appearance;
    const source = item?.host_name || item?.item_name
      ? `${item.host_name ?? i18n.t('server.preview.source_host_unknown')} · ${item.item_name ?? i18n.t('server.preview.source_item_unknown')}` : '';
    return [name, item?.description, source, i18n.t('server.preview.layout_only')].filter(Boolean).join(' · ');
  }

  type NodeRef =
    | { readonly kind: 'dashboard' }
    | { readonly kind: 'page'; readonly page: number }
    | { readonly kind: 'widget'; readonly page: number; readonly widget: number };

  interface TreeItem {
    id: string;
    label: UserText;
    level: number;
    expanded?: boolean;
    detail?: DisplayText;
    note?: LocalizedText;
  }

  const tree = $derived.by(() => {
    const items: TreeItem[] = [];
    const refs = new Map<string, NodeRef>();
    const base = draft.kind === 'dashboard' ? 1 : 0;
    if (draft.kind === 'dashboard') {
      items.push({
        id: 'structure-dashboard',
        label: { value: draft.name, kind: 'user' },
        level: 1,
        expanded: true,
        // Dashboard properties as in Zabbix (P1-01B §2a); the counts when the properties are unknown.
        detail: draft.properties
          ? { value: dashboardPropertiesText(i18n, draft.properties), kind: 'user' }
          : { id: 'dashboards.summary.pages_widgets', params: { pages: draft.pages.length, widgets: widgetCount(draft.pages) } }
      });
      refs.set('structure-dashboard', { kind: 'dashboard' });
    }
    draft.pages.forEach((page, pageIndex) => {
      const pageId = `structure-page-${pageIndex}`;
      items.push({
        id: pageId,
        label: { value: numberedPageName(i18n, page.name, pageIndex + 1), kind: 'user' },
        level: base + 1,
        expanded: true,
        detail: {
          id: 'draft.structure.page_summary',
          params: {
            widgets: i18n.t('object.page.widget_count', { count: page.widgets.length }),
            period: periodText(i18n, page.display_period)
          }
        }
      });
      refs.set(pageId, { kind: 'page', page: pageIndex });
      page.widgets.forEach((widget, widgetIndex) => {
        const widgetId = `structure-widget-${pageIndex}-${widgetIndex}`;
        items.push({
          id: widgetId,
          label: { value: displayName(widget.name, widgetTypeName(i18n, widget.type)), kind: 'user' },
          level: base + 2,
          detail: { value: readonly ? widgetTypeName(i18n, widget.type) : widgetGeometry(i18n, widget), kind: 'user' },
          note: widget.editable || (readonly && widget.type === 'svggraph') ? undefined : { id: 'common.state.edit_unsupported' }
        });
        refs.set(widgetId, { kind: 'widget', page: pageIndex, widget: widgetIndex });
      });
    });
    return { items, refs };
  });

  let selectedNode = $state<string | undefined>(undefined);

  const selectedRef = $derived(selectedNode === undefined ? undefined : tree.refs.get(selectedNode));
  const pageIndex = $derived(selectedRef && selectedRef.kind !== 'dashboard' ? selectedRef.page : 0);
  const page = $derived(draft.pages[pageIndex]);
  const selectedWidget = $derived(
    selectedRef?.kind === 'widget' ? draft.pages[selectedRef.page]?.widgets[selectedRef.widget] : undefined
  );
  const rows = $derived(page ? rowsUsed(page.widgets) : 0);
  const aspectRatio = $derived(previewAspectRatio(DEFAULT_SCREEN_WIDTH, rows));
</script>

<section class="workspace-section" aria-labelledby="structure-title">
  <h2 id="structure-title">{i18n.t('draft.nav.structure')}</h2>
  {#if !readonly}<p class="muted">{i18n.t('draft.structure.grid_help')}</p>{/if}

  <div class="structure-layout">
    <div class="structure-tree">
      <TreeList {i18n} label={{ id: 'draft.nav.structure' }} items={tree.items} bind:selected={selectedNode} />
      {#if !readonly}
        <ComingLater {i18n} id="structure-page-actions">
          {#if draft.kind === 'dashboard'}
            <Button {i18n} label={{ id: 'draft.structure.dashboard_properties' }} disabled />
          {/if}
          <Button {i18n} label={{ id: 'draft.structure.action.add_page' }} disabled />
          <Button {i18n} label={{ id: 'common.action.copy' }} disabled />
          <Button {i18n} label={{ id: 'draft.structure.action.paste_page' }} disabled />
        </ComingLater>
      {/if}
      {#if selectedWidget}
        <section class="selected-widget" aria-labelledby="structure-selected-title">
          <h3 id="structure-selected-title">{displayName(selectedWidget.name, widgetTypeName(i18n, selectedWidget.type))}</h3>
          <p class="muted">{widgetGeometry(i18n, selectedWidget)}</p>
          {#if selectedWidget.type === 'svggraph' || selectedWidget.type === 'item'}
            <h4>{i18n.t('draft.preview.widget_sources')}</h4>
            <WidgetSources {i18n} widget={selectedWidget} />
          {/if}
          {#if !readonly}
            {#if clonePath && selectedWidget.type === 'svggraph'}
              <a class="button-link" href={clonePath}>{i18n.t('draft.preview.open_clone_bindings')}</a>
            {/if}
            {#if editorPath && (selectedWidget.type === 'svggraph' || selectedWidget.type === 'item')}
              <a class="button-link" href={editorPath}>{i18n.t('drafts.editor.prepare_title')}</a>
            {:else}
              <ComingLater {i18n} id="structure-widget-edit" hint={{ id: 'editor.unavailable_yet' }}>
                <Button {i18n} label={{ id: 'draft.structure.action.edit_widget' }} disabled />
              </ComingLater>
            {/if}
            <ComingLater {i18n} id="structure-widget-move">
              <Button {i18n} label={{ id: 'draft.structure.action.move_widget' }} disabled />
            </ComingLater>
          {/if}
        </section>
      {/if}
      {#if !readonly && copyStyle && page && (selectedRef?.kind !== 'widget' || !page.widgets[selectedRef.widget]?.id.startsWith('local-widget-'))}
        {#key `${copyStyle.id}/${pageIndex}/${selectedRef?.kind === 'widget' ? selectedRef.widget : 'page'}`}
          <WorkcopyStyleAction {i18n} id={copyStyle.id} serverVersion={copyStyle.serverVersion} page={pageIndex} widget={selectedRef?.kind === 'widget' ? selectedRef.widget : undefined} widgetNames={page.widgets.map((widget) => displayName(widget.name, widgetTypeName(i18n, widget.type)))} />
        {/key}
      {/if}
      {#if !readonly && copyBlueprint && page}
        {@const selected = selectedRef?.kind === 'widget' ? page.widgets[selectedRef.widget] : undefined}
        {#key `${copyBlueprint.id}/${page.id}/${selected?.blueprint_id ? selected.id : ''}`}
          <p class="muted">{i18n.t('drafts.editor.add_from_library_help')}</p>
          <WorkcopyBlueprintAction {i18n} id={copyBlueprint.id} serverVersion={copyBlueprint.serverVersion} pageId={page.id}
            {page} connected={copyBlueprint.connected} rebind={selected?.blueprint_id ? selected : undefined} onchanged={copyBlueprint.onchanged} />
        {/key}
      {/if}
    </div>

    <section class="preview-panel" aria-labelledby="preview-title">
      <h3 id="preview-title">{i18n.t('draft.preview.title')}</h3>
      <p class="muted">{i18n.t('server.preview.layout_only')}</p>
      {#if page?.widgets.some((widget) => staticWidgetShape(widget.type))}
        <p class="muted">{i18n.t('draft.preview.static_note')}</p>
      {/if}
      {#if page}
        <div class="preview-canvas" style:aspect-ratio={aspectRatio}>
          {#each page.widgets as widget, widgetIndex (widget.id)}
            {@const box = widgetBox(widget, rows)}
            {@const nodeId = `structure-widget-${pageIndex}-${widgetIndex}`}
            <button
              type="button"
              class="preview-widget"
              class:graph-preview={widget.type === 'svggraph'}
              aria-label={previewLabel(widget)}
              aria-pressed={selectedNode === nodeId}
              style:left={`${box.left}%`}
              style:width={`${box.width}%`}
              style:top={`${box.top}%`}
              style:height={`${box.height}%`}
              onclick={() => {
                selectedNode = nodeId;
              }}
            >
              {#if previewShowsHeader(widget)}<span class="widget-name">{displayName(widget.name, widgetTypeName(i18n, widget.type))}</span>{/if}
              {#if widget.type === 'svggraph'}<GraphAppearance {i18n} appearance={widget.graph_appearance} />
              {:else if widget.type === 'item'}<ItemAppearance {i18n} {widget} />
              {:else if staticWidgetShape(widget.type)}<StaticWidgetAppearance {i18n} type={widget.type} appearance={widget.static_appearance} />
              {:else}<span class="muted">{widgetTypeName(i18n, widget.type)}</span>{/if}
            </button>
          {/each}
        </div>
        {#if readonly}
          {#each page.widgets.filter((widget) => widget.type === 'svggraph' || widget.type === 'item') as widget (widget.id)}
            {@const label = i18n.t('server.preview.source_title', { name: displayName(widget.name, widgetTypeName(i18n, widget.type)) })}
            <section class="preview-sources" aria-label={label}>
              <h4>{label}</h4>
              <WidgetSources {i18n} {widget} />
            </section>
          {/each}
        {/if}
      {/if}
      {#if draft.compatibility}
        <p class="muted">{i18n.t('draft.compat.label', { min_version: draft.compatibility.min_version })}</p>
      {/if}
    </section>
  </div>
</section>
