<script lang="ts">
  import { untrack } from 'svelte';
  import { Button, Dialog, Pagination, resolveText } from '../components';
  import type { ActiveConnection, ConnectionProfile } from '../connections/client';
  import type { I18n } from '../i18n';
  import type { OfflineDashboard, OfflinePage, PortablePageWidget } from '../library/client';
  import { dashboardPropertiesText } from '../shell/format';
  import { createHttpWorkcopyClients } from '../workcopy/client';
  import { workcopyCodeText } from '../workcopy/messages';
  import { MAX_SEARCH_CHARS, searchProblem } from '../workcopy/server';
  import { createHttpPublicationClient, publicationFailure, type AccessChoices, type AccessSelection, type AccessState, type PortablePublicationClient, type PortableUpdateIntent } from './client';
  import DashboardAccessEditor from './DashboardAccessEditor.svelte';
  import DashboardAccessSummary from './DashboardAccessSummary.svelte';
  import PortableLinkedActions from './PortableLinkedActions.svelte';
  import PortableLinkedStatus from './PortableLinkedStatus.svelte';
  import PublicationBlocker from './PublicationBlocker.svelte';
  import { EVIDENCE_CODES, evidenceText, intentText, publicationCodeText, REMOTE_CHANGE_LABEL, resultBody, stateLabel } from './messages';
  import { allowsPortableUpdateIntent, canCheckPublishedRoleGrowth, canCheckRepeatedGraphTitle, canPrepareWithHistory, deploymentSlotStatus, fixedGlobalViewGraphRowCount, NEEDS_RECONCILIATION, portableAppendWidget, supportsPortableAppendSelection, unsupportedMixedRepeatedCardCount, usesPrivateCopiedGraphPairCreate, usesPrivateMixedCreate, zabbixDashboardUrl, type Outcome, type PublicationFailure } from './model';
  import type { RecoveryStore } from './store.svelte';
  import { TargetPicker } from './target-picker.svelte';

  let { i18n, draft, enabled, active, profile, recovery, onpreviewlinked, reviewPending = false, reviewVersion = 0 }: {
    i18n: I18n;
    draft: OfflineDashboard | OfflinePage;
    enabled: boolean;
    active: ActiveConnection | null;
    profile: ConnectionProfile | null;
    recovery?: RecoveryStore;
    onpreviewlinked?: (connectionId: string, dashboardid: string) => void;
    reviewPending?: boolean;
    reviewVersion?: number;
  } = $props();

  const client = createHttpPublicationClient();
  const maxPageWidgets = 256;
  const { server } = createHttpWorkcopyClients();
  const targets = new TargetPicker(server);
  type Links = Awaited<ReturnType<PortablePublicationClient['deployments']>>;
  type Plan = Awaited<ReturnType<PortablePublicationClient['planPortable'] | PortablePublicationClient['planPortableUpdate']>>;
  let links = $state<Links | null>(null);
  let historyLoading = $state(false);
  let linksLoading = $state(false);
  let linksFailed = $state(false);
  let plan = $state<Plan | null>(null);
  let plannedReviewVersion = $state(0);
  let acknowledgeDeletions = $state(false);
  let acknowledgeRepeatAppend = $state(false);
  let acknowledgePublicAccess = $state(false);
  let accessChoices = $state<AccessChoices | null>(null);
  let createAccess = $state<AccessSelection>({});
  let updateAccess = $state<AccessSelection>({});
  let accessTarget = $state<{ deploymentId: string; current: AccessState } | null>(null);
  const removesContent = $derived(plan?.plan.action !== 'create_dashboard' && plan?.plan.removes_content === true);
  const repeatsAppend = $derived(plan?.plan.action !== 'create_dashboard' && plan?.plan.repeats_append === true);
  const publicAccess = $derived(plan?.plan.action === 'create_dashboard' ? !plan.plan.private :
    plan?.plan.access_change?.before.private === true && plan.plan.access_change.after.private === false);
  const confirmationPending = $derived((removesContent && !acknowledgeDeletions) ||
    (repeatsAppend && !acknowledgeRepeatAppend) || (publicAccess && !acknowledgePublicAccess));
  let outcome = $state<Outcome | null>(null);
  let failure = $state<PublicationFailure | null>(null);
  let busy = $state(false);
  let name = $state('');
  let createAnother = $state(false);
  let choosing = $state(false);
  let invalidTargetSearch = $state(false);
  const dashboardid = $derived(targets.selectedId);
  const destination = $derived(targets.preview);
  let pageid = $state('');
  let afterPage = $state('');
  let statuses = $state<Record<string, Awaited<ReturnType<PortablePublicationClient['checkDeployment']>>>>({});
  let sourcePageId = $state('');
  let placements = $state<Record<string, { x: number | undefined; y: number | undefined }>>({});
  const context = $derived(`${draft.local_id}:${draft.revision}:${active?.local_id ?? ''}:${active?.context_generation ?? ''}:${active?.mode ?? ''}`);
  const connectedReady = $derived(active?.mode === 'read_write' && profile?.last_check?.server_version === '8.0.0');
  const ready = $derived(enabled && connectedReady);
  const canPlan = $derived(!reviewPending && canPrepareWithHistory(ready, links !== null, linksLoading, linksFailed));
  const existing = $derived(links?.deployments.some((link) => link.connection_id === active?.local_id) ?? false);
  const recoverable = $derived(links?.recovery.filter((entry) => entry.connection_local_id === active?.local_id) ?? []);
  const localRecovery = $derived(recoverable.filter((entry) => !recovery?.list?.unfinished.some((pending) => pending.operation_id === entry.operation_id)));
  const localPage = $derived(draft.local_id.startsWith('pg-'));
  const fixedGlobalViewRows = $derived(fixedGlobalViewGraphRowCount(draft, profile?.last_check?.server_version));
  const fixedGlobalView = $derived(fixedGlobalViewRows !== null);
  const privateCreate = $derived(usesPrivateMixedCreate(draft) || usesPrivateCopiedGraphPairCreate(draft) || fixedGlobalViewRows === 2);
  const canPlanUpdate = $derived(canPlan && !fixedGlobalView);
  const allowsLinkedUpdate = $derived(allowsPortableUpdateIntent(fixedGlobalViewRows, 'update_created'));
  const unsupportedCardCount = $derived(unsupportedMixedRepeatedCardCount(draft));
  const project = $derived(draft.bundle.project);
  const sourcePages = $derived(project.kind === 'page' ? [project.root] : project.root.pages);
  const sourcePage = $derived(sourcePages.find((page) => page.id === sourcePageId) ?? (sourcePages.length === 1 ? sourcePages[0] : undefined));
  const appendWidgets = $derived(sourcePage?.widgets.filter(portableAppendWidget) ?? []);
  const selected = $derived(appendWidgets.filter((widget) => placements[widget.id] !== undefined));
  const validWidgetSelection = $derived(supportsPortableAppendSelection(selected));
  const targetPage = $derived(destination?.pages.find((page) => page.dashboard_pageid === pageid));

  let lastReconciliation = untrack(() => recovery?.reconciled);
  let lastClosure = untrack(() => recovery?.lastClosed);
  let linksRequest = 0;

  $effect(() => {
    const reconciled = recovery?.reconciled;
    const closed = recovery?.lastClosed;
    const result = reconciled !== lastReconciliation ? reconciled : undefined;
    const entry = result?.entry ?? (closed !== lastClosure ? closed : undefined);
    lastReconciliation = reconciled;
    lastClosure = closed;
    untrack(() => {
      const id = draft.local_id;
      if (entry?.source?.local_id !== id) return;
      if (result && entry.connection_local_id === active?.local_id) outcome = result;
      else if (entry.operation_id === outcome?.operation_id) outcome = null;
      void refresh(id, context);
    });
  });

  $effect(() => {
    const key = context;
    const id = draft.local_id;
    name = draft.bundle.project.root.name;
    createAnother = false;
    links = null;
    linksFailed = false;
    linksLoading = false;
    plan = null;
    acknowledgeDeletions = false;
    acknowledgeRepeatAppend = false;
    acknowledgePublicAccess = false;
    accessChoices = null;
    createAccess = {};
    updateAccess = {};
    accessTarget = null;
    outcome = null;
    failure = null;
    choosing = false;
    invalidTargetSearch = false;
    pageid = '';
    afterPage = '';
    statuses = {};
    sourcePageId = '';
    placements = {};
    void refresh(id, key);
    if (ready) void refreshAccessChoices(key);
    return () => targets.reset();
  });

  $effect(() => {
    if (plan && plannedReviewVersion !== reviewVersion) untrack(discard);
  });

  async function refreshAccessChoices(key: string) {
    try {
      const result = await client.accessChoices();
      if (key === context) accessChoices = result;
    } catch {
      if (key === context) accessChoices = null;
    }
  }

  function hasRepeatedDeploymentSlots(deploymentId: string): boolean {
    return links?.deployments.some((link) => link.deployment_id === deploymentId && deploymentSlotStatus(link.dashboard) === 'repeated') ?? false;
  }

  async function editAccess(deploymentId: string) {
    if (!canPlanUpdate || busy || !accessChoices || hasRepeatedDeploymentSlots(deploymentId)) return;
    const key = context;
    busy = true;
    failure = null;
    accessTarget = null;
    try {
      const current = await client.deploymentAccess(draft.local_id, deploymentId);
      if (key === context && !hasRepeatedDeploymentSlots(deploymentId)) {
        updateAccess = {};
        accessTarget = {deploymentId, current};
      }
    } catch (error) {
      if (key === context) failure = publicationFailure(error);
    } finally {
      busy = false;
    }
  }

  function hasAccessSelection(selection: AccessSelection) {
    return Object.values(selection).some((value) => value !== undefined);
  }

  async function refresh(id = draft.local_id, key = context) {
    if (key !== context) return;
    const request = ++linksRequest;
    linksLoading = true;
    linksFailed = false;
    try {
      const result = await client.deployments(id);
      if (request === linksRequest && key === context) links = result;
    } catch {
      if (request === linksRequest && key === context) linksFailed = true;
    } finally {
      if (request === linksRequest && key === context) linksLoading = false;
    }
  }

  async function moreHistory() {
    const cursor = links?.history?.next_cursor;
    if (!cursor || historyLoading || linksLoading) return;
    const key = context;
    const request = ++linksRequest;
    historyLoading = true;
    try {
      const result = await client.deployments(draft.local_id, cursor);
      if (request === linksRequest && key === context && links?.history && result.history) {
        links = { ...links, history: { ...result.history, items: [...links.history.items, ...result.history.items] } };
      }
    } catch (error) {
      if (request === linksRequest && key === context) failure = publicationFailure(error);
    } finally { historyLoading = false; }
  }

  function resetDestinationPage() {
    failure = null;
    pageid = '';
    afterPage = '';
    placements = {};
  }

  function chooseTargets(page?: number) {
    if (!active || !canPlanUpdate || busy) return;
    choosing = true;
    resetDestinationPage();
    void targets.load(active.local_id, page);
  }

  function searchTargets(event: SubmitEvent) {
    event.preventDefault();
    if (!active || !ready || busy) return;
    invalidTargetSearch = searchProblem(targets.searchInput) !== null;
    if (invalidTargetSearch) return;
    resetDestinationPage();
    void targets.applySearch(active.local_id);
  }

  function selectDashboard(id: string) {
    if (!active || !ready || busy) return;
    resetDestinationPage();
    void targets.select(active.local_id, id);
  }

  function chooseWidget(widget: PortablePageWidget, checked: boolean) {
    if (!checked) {
      delete placements[widget.id];
      return;
    }
    const page = targetPage;
    if (!page) return;
    const occupied = page.widgets.map(({ x, y, width, height }) => ({ x, y, width, height }));
    for (const other of selected) {
      const location = placements[other.id];
      if (location.x !== undefined && location.y !== undefined) {
        occupied.push({ x: location.x, y: location.y, width: other.layout.w, height: other.layout.h });
      }
    }
    const { w, h } = widget.layout;
    for (let y = 0; y <= 64 - h; y += 1) {
      for (let x = 0; x <= 72 - w; x += 1) {
        if (occupied.every((cell) => x >= cell.x + cell.width || x + w <= cell.x ||
          y >= cell.y + cell.height || y + h <= cell.y)) {
          placements[widget.id] = { x, y };
          return;
        }
      }
    }
    placements[widget.id] = { x: undefined, y: undefined };
  }

  function prepareSelected(autoPlace = false) {
    if (!sourcePage || !validWidgetSelection) return;
    if (autoPlace) {
      void prepareUpdate({ kind: 'append_widgets', dashboardid, pageid, source_page_id: sourcePage.id,
        auto_place: true, widgets: selected.map((widget) => ({ widget_id: widget.id })) });
      return;
    }
    const widgets = [];
    for (const widget of selected) {
      const { x, y } = placements[widget.id];
      if (x === undefined || y === undefined) return;
      widgets.push({ widget_id: widget.id, x, y });
    }
    void prepareUpdate({ kind: 'append_widgets', dashboardid, pageid, source_page_id: sourcePage.id, widgets });
  }

  async function readDeploymentStatus(id: string, deploymentId: string, key: string) {
    const result = await client.checkDeployment(id, deploymentId);
    if (key === context) statuses[deploymentId] = result;
  }

  async function checkDeployment(deploymentId: string) {
    if (!active || busy) return;
    const key = context;
    busy = true;
    failure = null;
    try {
      await readDeploymentStatus(draft.local_id, deploymentId, key);
    } catch (error) {
      if (key === context) failure = publicationFailure(error);
    } finally {
      busy = false;
    }
  }

  async function prepareUpdate(intent: PortableUpdateIntent) {
    if (!canPlan || !allowsPortableUpdateIntent(fixedGlobalViewRows, intent.kind) || !active || busy || plan) return;
    let graphTitleCheck = false;
    if ((intent.kind === 'update_created' || intent.kind === 'change_access') && hasRepeatedDeploymentSlots(intent.deployment_id)) {
      const link = links?.deployments.find((entry) => entry.deployment_id === intent.deployment_id && entry.connection_id === active?.local_id);
      const status = statuses[intent.deployment_id]?.state;
      if (intent.kind !== 'update_created' || !link ||
          (!canCheckRepeatedGraphTitle(draft, link) && !canCheckPublishedRoleGrowth(draft, link)) ||
          (status && status !== 'current')) return;
      graphTitleCheck = canCheckRepeatedGraphTitle(draft, link);
    }
    const id = draft.local_id;
    const key = context;
    const connectionId = active.local_id;
    const bindingVersion = reviewVersion;
    busy = true;
    failure = null;
    outcome = null;
    try {
      const result = await client.planPortableUpdate(id, {connection_id: connectionId, revision: draft.revision, intent});
      if (key === context && bindingVersion === reviewVersion && result.plan.write_requests === 1) {
        plannedReviewVersion = bindingVersion;
        plan = result;
      } else await client.discard(id, result.handle);
    } catch (error) {
      if (key === context && bindingVersion === reviewVersion) {
        const rejection = publicationFailure(error);
        const targetChanged = rejection.code === 'plan_invalidated' && rejection.params.reason === 'target_changed';
        const titleUnverified = graphTitleCheck && (targetChanged || rejection.code === 'portable_materialization_unsupported');
        failure = titleUnverified ? {...rejection, code:'repeated_graph_title_unverified', params:{}} : rejection;
        if (targetChanged) {
          if (intent.kind === 'update_created' || intent.kind === 'change_access') {
            await readDeploymentStatus(id, intent.deployment_id, key).catch(() => {});
          } else {
            resetDestinationPage();
            failure = rejection;
            await targets.load(connectionId);
          }
        }
      }
    } finally {
      busy = false;
    }
  }

  async function prepare() {
    if (!canPlan || !active || busy || plan || !name.trim() || !links || (existing && !createAnother) ||
        unsupportedCardCount !== null || fixedGlobalViewRows === 3) return;
    const id = draft.local_id;
    const key = context;
    const bindingVersion = reviewVersion;
    busy = true;
    failure = null;
    outcome = null;
    try {
      const result = await client.planPortable(id, {
        connection_id: active.local_id, revision: draft.revision, name: name.trim(), create_another: createAnother,
        ...(!privateCreate && hasAccessSelection(createAccess) ? {access: createAccess} : {})
      });
      if (key === context && bindingVersion === reviewVersion && result.plan.write_requests === 1) {
        plannedReviewVersion = bindingVersion;
        plan = result;
      } else await client.discard(id, result.handle);
    } catch (error) {
      if (key === context && bindingVersion === reviewVersion) failure = publicationFailure(error);
    } finally {
      busy = false;
    }
  }

  function discard() {
    const current = plan;
    plan = null;
    acknowledgeDeletions = false;
    acknowledgeRepeatAppend = false;
    acknowledgePublicAccess = false;
    if (current) void client.discard(draft.local_id, current.handle).catch(() => {});
  }

  async function confirm() {
    const current = plan;
    if (!current || !ready || reviewPending || plannedReviewVersion !== reviewVersion || busy || confirmationPending) return;
    const acknowledged = removesContent && acknowledgeDeletions;
    const repeatAcknowledged = repeatsAppend && acknowledgeRepeatAppend;
    const publicAcknowledged = publicAccess && acknowledgePublicAccess;
    const id = draft.local_id;
    const key = context;
    const connectionId = active?.local_id;
    const dashboardid = current.plan.action === 'update_created' ? current.plan.dashboardid : null;
    const deployment = dashboardid === null ? undefined : links?.deployments.find((link) =>
      link.dashboard.dashboardid === dashboardid && link.connection_id === active?.local_id);
    plan = null;
    acknowledgeDeletions = false;
    acknowledgeRepeatAppend = false;
    acknowledgePublicAccess = false;
    busy = true;
    try {
      const result = await client.confirm(id, {
        handle: current.handle, plan_id: current.plan.plan_id, confirmed: true,
        ...(current.plan.action === 'create_dashboard' ? {name: current.plan.target_name} : {}),
        ...(acknowledged ? {acknowledge_deletions: true} : {}),
        ...(repeatAcknowledged ? {acknowledge_repeat_append: true} : {}),
        ...(publicAcknowledged ? {acknowledge_public_access: true} : {})
      });
      if (key === context) {
        statuses = {};
        outcome = result;
        accessTarget = null;
        if (result.state === 'conflict' && deployment) {
          await readDeploymentStatus(id, deployment.deployment_id, key).catch(() => {});
        } else if (result.state === 'conflict' && connectionId &&
                   (current.plan.action === 'append_page' || current.plan.action === 'append_widgets')) {
          resetDestinationPage();
          await targets.load(connectionId);
        }
      }
    } catch (error) {
      if (key === context) failure = publicationFailure(error);
    } finally {
      await Promise.all([refresh(id, key), recovery?.load()]);
      busy = false;
    }
  }

  async function reconcile(operationId: string) {
    if (busy) return;
    const id = draft.local_id;
    const key = context;
    busy = true;
    failure = null;
    try {
      const result = await client.reconcile(operationId);
      if (key === context) outcome = result;
    } catch (error) {
      if (key === context) failure = publicationFailure(error);
    } finally {
      await Promise.all([refresh(id, key), recovery?.load()]);
      busy = false;
    }
  }
</script>

{#snippet journalAction(operationId: string)}
  {#if recovery}
    <Button {i18n} label={{id:'publication.action.open_journal'}} onclick={() => void recovery.show(operationId)} />
    {#if recovery.commandFailure?.operationId === operationId}
      <p role="alert">{resolveText(i18n, publicationCodeText(i18n, recovery.commandFailure.failure))}</p>
    {/if}
  {/if}
{/snippet}

<section aria-labelledby="portable-publication-title">
  <h3 id="portable-publication-title">{i18n.t('publication.title')}</h3>
  {#if linksLoading}<p role="status">{i18n.t('publication.history.loading')}</p>{/if}
  {#if linksFailed}
    <div role="alert"><p>{i18n.t('publication.history.load_failed')}</p><Button {i18n} label={{id:'publication.history.retry'}} disabled={linksLoading} onclick={() => void refresh()} /></div>
  {/if}
  {#if links?.history}
    <h4>{i18n.t('publication.history.title')}</h4>
    <p>{i18n.t('publication.history.retention')}</p>
    {#if links.history.damaged}<p role="alert">{i18n.t('publication.history.damaged')}</p>{/if}
    {#if links.history.items.length}
      <ul>
        {#each links.history.items as entry (entry.operation_id)}
          <li>{entry.confirmed_at ?? '—'} · {resolveText(i18n, intentText(entry.intent))} · {entry.target.name ?? '—'} · {resolveText(i18n, stateLabel(entry.state))}
            {@render journalAction(entry.operation_id)}
          </li>
        {/each}
      </ul>
    {:else}<p>{i18n.t('publication.history.empty')}</p>{/if}
    {#if links.history.next_cursor}<Button {i18n} label={{id:'publication.history.more'}} disabled={historyLoading || linksLoading} onclick={() => void moreHistory()} />{/if}
  {/if}
  {#if links?.deployments.length}
    <h4>{i18n.t('publication.portable.created')}</h4>
    <ul>
      {#each links.deployments as link (link.deployment_id)}
        {@const url = profile && link.connection_id === profile.local_id ? zabbixDashboardUrl(profile.endpoint_display, link.dashboard.dashboardid) : null}
        {@const slotStatus = deploymentSlotStatus(link.dashboard)}
        {@const checked = statuses[link.deployment_id]}
        {@const status = checked?.state}
        <li>
          {#if url && slotStatus !== 'repeated'}<a href={url} target="_blank" rel="noreferrer">{link.dashboard_name}</a>{:else}{link.dashboard_name}{/if}
          {@render journalAction(link.last_operation_id)}
          {#if active}
            <Button {i18n} label={{id:'publication.portable.check_link'}} disabled={busy} onclick={() => void checkDeployment(link.deployment_id)} />
          {/if}
          <PortableLinkedStatus {i18n} {status} {link} draftId={draft.local_id} rootId={draft.bundle.project.root.id} revision={draft.revision} />
          {#if status === 'changed' && link.connection_id === active?.local_id && onpreviewlinked}
            <Button {i18n} label={{id:'server.action.preview'}} disabled={!enabled || busy}
              onclick={() => onpreviewlinked?.(link.connection_id, link.dashboard.dashboardid)} />
          {/if}
          {#if checked?.remote?.changes.length}
            <ul>
              {#each checked.remote.changes as change}
                <li>
                  {resolveText(i18n, REMOTE_CHANGE_LABEL[change.kind])}
                  {#if change.page_name}<span>{change.page_name}</span>{/if}
                  {#if change.widget_name}<span>{change.widget_name}</span>{/if}
                </li>
              {/each}
            </ul>
          {/if}
          {#if allowsLinkedUpdate}
            <PortableLinkedActions {i18n} {slotStatus} url={status === 'other_server' ? null : url}
              canUpdate={canPlan && link.connection_id === active?.local_id && (!status || status === 'current')}
              canCheckGraphTitle={canCheckRepeatedGraphTitle(draft, link)}
              canCheckRoleGrowth={canCheckPublishedRoleGrowth(draft, link)}
              canEditAccess={!fixedGlobalView && accessChoices !== null && link.source_revision === draft.revision}
              disabled={busy || recoverable.length > 0}
              onupdate={() => void prepareUpdate({kind:'update_created', deployment_id:link.deployment_id})}
              oneditaccess={() => void editAccess(link.deployment_id)} />
          {/if}
          {#if !fixedGlobalView && slotStatus !== 'repeated' && accessChoices && accessTarget?.deploymentId === link.deployment_id}
            <DashboardAccessEditor {i18n} choices={accessChoices} current={accessTarget.current}
              bind:selection={updateAccess} disabled={busy} />
            <Button {i18n} label={{id:'publication.action.confirm_dialog'}} disabled={busy || !hasAccessSelection(updateAccess)}
              onclick={() => void prepareUpdate({kind:'change_access', deployment_id:link.deployment_id, access:updateAccess})} />
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
  {#each localRecovery as entry (entry.operation_id)}
    <p>{entry.target.name} · {resolveText(i18n, stateLabel(entry.state))}</p>
    <Button {i18n} label={{id:'publication.action.reconcile'}} disabled={busy || entry.progress === 'running'} onclick={() => void reconcile(entry.operation_id)} />
    {@render journalAction(entry.operation_id)}
  {/each}
  {#if !enabled}
    <p>{i18n.t('publication.portable.finish_edit')}</p>
  {:else if !connectedReady}
    <p>{i18n.t(!active ? 'publication.portable.require_connection'
      : profile?.last_check?.server_version !== '8.0.0' ? 'publication.portable.require_version'
      : 'publication.portable.enable_writes')}</p>
    <a class="button-link" href="/connections">{i18n.t('nav.connections')}</a>
  {:else}
    <p>{profile?.name}</p>
    {#if reviewPending}
      <p role="status">{i18n.t('publication.portable.finish_review')}</p>
      <a class="button-link" href="#portable-source-bindings">{i18n.t('draft.nav.bindings')}</a>
    {/if}
    {#if fixedGlobalViewRows === 3}
      <p role="status">{i18n.t('publication.portable.fixed_graph_create_unavailable')}</p>
    {:else if !localPage}
    <label>
      {i18n.t('publication.target.name')}
      <input type="text" bind:value={name} maxlength="255" disabled={busy} />
    </label>
    {#if existing || failure?.code === 'portable_already_deployed'}
      <label><input type="checkbox" bind:checked={createAnother} disabled={busy} />{i18n.t('publication.portable.create_another')}</label>
    {/if}
    {#if unsupportedCardCount !== null}
      <p role="status">{i18n.t('publication.portable.mixed_repeat_count_unavailable', { count: unsupportedCardCount })}</p>
    {:else if privateCreate}
      <p>{i18n.t('publication.access.private_mixed_create')}</p>
    {:else if accessChoices}
      <DashboardAccessEditor {i18n} choices={accessChoices} bind:selection={createAccess} disabled={busy} />
    {/if}
    <Button {i18n} label={{id:'publication.action.confirm_dialog'}} disabled={busy || !canPlan || !name.trim() || (existing && !createAnother) || recoverable.length > 0 || unsupportedCardCount !== null} onclick={() => void prepare()} />
    {/if}
    {#if !fixedGlobalView}
      <Button {i18n} label={{id:'publication.portable.choose_target'}} disabled={busy || !canPlanUpdate || recoverable.length > 0} onclick={() => chooseTargets()} />
    {/if}
    {#if !fixedGlobalView && choosing}
      <form role="search" aria-label={i18n.t('server.search.placeholder')} onsubmit={searchTargets}>
        <label>{i18n.t('server.search.placeholder')}
          <input type="search" autocomplete="off" bind:value={targets.searchInput} disabled={busy}
            aria-invalid={invalidTargetSearch ? 'true' : undefined} oninput={() => { invalidTargetSearch = false; }} />
        </label>
        <Button {i18n} type="submit" label={{id:'server.search.action'}} disabled={busy} />
        {#if invalidTargetSearch}
          <p role="alert">{i18n.t('errors.workcopy.search_invalid', {max: MAX_SEARCH_CHARS})}</p>
        {/if}
      </form>
      {#if targets.pages > 1}
        <Pagination {i18n} label={{id:'server.pagination.label'}} previousLabel={{id:'server.pagination.previous'}}
          nextLabel={{id:'server.pagination.next'}} page={targets.page} pages={targets.pages} onchange={chooseTargets} />
      {/if}
      {#if targets.list?.truncated}
        <p>{i18n.t('server.list.truncated', {count: targets.list.counts.all})}</p>
      {/if}
      {#if targets.loading}
        <p role="status">{i18n.t('common.state.loading')}</p>
      {:else if targets.failure}
        <p role="alert">{resolveText(i18n, workcopyCodeText(targets.failure.code, targets.failure.params))}</p>
      {:else if targets.list && targets.rows.length === 0}
        <p role="status">{i18n.t('dashboards.permission.not_visible_or_denied')}</p>
      {/if}
      <label>{i18n.t('publication.portable.choose_target')}
        <select value={dashboardid} onchange={(event) => selectDashboard(event.currentTarget.value)}
          disabled={busy || targets.rows.length === 0}>
          <option value="">{i18n.t('publication.portable.select')}</option>
          {#each targets.rows as target (target.dashboardid)}<option value={target.dashboardid}>{target.name}</option>{/each}
        </select>
      </label>
      {#if destination}
        {#if sourcePages.length > 1}
          <label>{i18n.t('publication.portable.source_page')}
            <select bind:value={sourcePageId} onchange={() => { placements = {}; }} disabled={busy}>
              <option value="">{i18n.t('publication.portable.select')}</option>
              {#each sourcePages as page (page.id)}<option value={page.id}>{page.name}</option>{/each}
            </select>
          </label>
        {/if}
        {#if sourcePage}
          <label>{i18n.t('publication.portable.page_position')}
            <select bind:value={afterPage} disabled={busy}>
              <option value="">{i18n.t('publication.portable.position_end')}</option>
              {#each destination.pages as page (page.dashboard_pageid)}<option value={page.dashboard_pageid}>
                {i18n.t('publication.portable.position_after', {name: page.name})}
              </option>{/each}
            </select>
          </label>
          <Button {i18n} label={{id:'publication.portable.append_page'}} disabled={busy}
            onclick={() => void prepareUpdate({kind:'append_page', dashboardid, source_page_id:sourcePage.id, ...(afterPage ? {after_pageid: afterPage} : {})})} />
        {/if}
        <label>{i18n.t('publication.portable.target_page')}
          <select bind:value={pageid} onchange={() => { placements = {}; }} disabled={busy}>
            <option value="">{i18n.t('publication.portable.select')}</option>
            {#each destination.pages as page (page.dashboard_pageid)}<option value={page.dashboard_pageid}>{page.name}</option>{/each}
          </select>
        </label>
        {#if targetPage && sourcePage}
          <fieldset>
            <legend>{i18n.t('publication.portable.source_widgets')}</legend>
            {#each appendWidgets as widget (widget.id)}
              <label><input type="checkbox" checked={placements[widget.id] !== undefined}
                disabled={busy || (selected.length >= maxPageWidgets && !placements[widget.id])}
                onchange={(event) => chooseWidget(widget,event.currentTarget.checked)} />
                {widget.type === 'zabbix' ? widget.name : widget.title}</label>
              {#if placements[widget.id]}
                <label>{i18n.t('publication.portable.location_x')}<input type="number" min="0" max={72-widget.layout.w} bind:value={placements[widget.id].x} disabled={busy} /></label>
                <label>{i18n.t('publication.portable.location_y')}<input type="number" min="0" max={64-widget.layout.h} bind:value={placements[widget.id].y} disabled={busy} /></label>
              {/if}
            {/each}
          </fieldset>
          <div class="placement-preview" aria-hidden="true">
            {#each targetPage.widgets as widget (widget.id)}
              <div class="occupied" style:grid-column={`${widget.x + 1} / span ${widget.width}`}
                style:grid-row={`${widget.y + 1} / span ${widget.height}`}>
                {widget.name}
              </div>
            {/each}
            {#each selected as widget (widget.id)}
              {@const location = placements[widget.id]}
              {#if location.x !== undefined && location.y !== undefined && location.x >= 0 && location.y >= 0 &&
                   location.x + widget.layout.w <= 72 && location.y + widget.layout.h <= 64}
                <div class="addition" style:grid-column={`${location.x + 1} / span ${widget.layout.w}`}
                  style:grid-row={`${location.y + 1} / span ${widget.layout.h}`}>
                  {widget.type === 'zabbix' ? widget.name : widget.title}
                </div>
              {/if}
            {/each}
          </div>
          <Button {i18n} label={{id:'publication.portable.append_selected'}} disabled={busy || !validWidgetSelection ||
            selected.some((widget) => !Number.isInteger(placements[widget.id].x) || !Number.isInteger(placements[widget.id].y))}
            onclick={() => prepareSelected()} />
          <Button {i18n} label={{id:'publication.portable.append_auto'}} disabled={busy || !validWidgetSelection}
            onclick={() => prepareSelected(true)} />
        {/if}
      {/if}
    {/if}
  {/if}
  {#if failure}
    <PublicationBlocker {i18n} {failure} bindingsPath="#portable-source-bindings"
      editorPath={localPage ? '#offline-page-name' : '#offline-dashboard-name'} />
    {#if failure.code === 'target_blocked' && failure.params.operation_id}
      {@render journalAction(failure.params.operation_id)}
    {/if}
  {/if}
  {#if outcome}
    <p role="status">{resolveText(i18n, stateLabel(outcome.state))}</p>
    {#if outcome.state === 'failed_before_send' || NEEDS_RECONCILIATION.has(outcome.state)}
      <p>{resolveText(i18n, resultBody(i18n, outcome.state, outcome.kind, outcome.evidence, outcome.invalidated))}</p>
      {#if outcome.evidence && EVIDENCE_CODES.includes(outcome.evidence)}
        <p>{resolveText(i18n, evidenceText(outcome.evidence))}</p>
      {/if}
    {/if}
    {#if outcome.journal_error}<p role="alert">{i18n.t('publication.result.journal_error', { code: outcome.journal_error.code })}</p>{/if}
    {#if outcome.record_error}<p role="alert">{i18n.t('publication.portable.link_pending')}</p>{/if}
    {#if outcome.entry && !recoverable.some((entry) => entry.operation_id === outcome?.entry?.operation_id) &&
        !links?.deployments.some((link) => link.last_operation_id === outcome?.entry?.operation_id)}
      {@render journalAction(outcome.entry.operation_id)}
    {/if}
  {/if}
</section>

{#if plan}
  <Dialog {i18n} id="portable-publication-confirm" open title={{id:'publication.confirm.title'}}
    description={{id:plan.plan.action === 'create_dashboard' ? 'publication.confirm.question_create' : 'publication.portable.question_update',params:{name:plan.plan.target_name}}}
    onclose={discard}>
    {#if plan.plan.action === 'create_dashboard'}
      <p>{i18n.t('publication.portable.summary', { profile: profile?.name ?? '', pages: plan.plan.page_count, widgets: plan.plan.widget_count })}</p>
      {#if plan.plan.rotation}<p>{dashboardPropertiesText(i18n, plan.plan.rotation)}</p>{/if}
      {#if plan.plan.access}
        <DashboardAccessSummary {i18n} access={plan.plan.access} choices={accessChoices} label={i18n.t('publication.access.title')} />
      {:else}
        <p>{i18n.t('publication.access.private')}</p>
      {/if}
    {:else}
      <p>{i18n.t('publication.portable.preview_source', {name: plan.plan.source_name})}</p>
      {#if plan.plan.access_change}
        <h4>{i18n.t('publication.access.title')}</h4>
        {#if accessChoices?.can_choose_owner === false}
          <p>{i18n.t('publication.access.visible_part')}</p>
        {/if}
        <DashboardAccessSummary {i18n} access={plan.plan.access_change.before} choices={accessChoices} label={i18n.t('publication.access.before')} />
        <DashboardAccessSummary {i18n} access={plan.plan.access_change.after} choices={accessChoices} label={i18n.t('publication.access.after')} />
      {/if}
      <ul>
        {#each plan.plan.changes as change}
          <li>
            {#if change.kind === 'add_page'}
              {i18n.t('publication.portable.diff_page', {name:change.name, number:change.number})}
            {:else if change.kind === 'add_widget'}
              {i18n.t('publication.portable.diff_widget', change)}
            {:else if change.kind === 'unchanged_widget'}
              {i18n.t('publication.portable.diff_unchanged_widget', change)}
            {:else if change.kind === 'remove_page'}
              {i18n.t('publication.portable.diff_remove_page', change)}
            {:else if change.kind === 'remove_widget'}
              {i18n.t('publication.portable.diff_remove_widget', change)}
            {:else if change.kind === 'move_page'}
              {i18n.t('publication.portable.diff_move_page', change)}
            {:else if change.kind === 'geometry'}
              {i18n.t('publication.portable.diff_geometry', { page: change.page, widget: change.widget,
                old_x: change.before[0], old_y: change.before[1], old_w: change.before[2], old_h: change.before[3],
                new_x: change.after[0], new_y: change.after[1], new_w: change.after[2], new_h: change.after[3] })}
            {:else if change.kind === 'name'}
              {i18n.t(change.object === 'dashboard' ? 'publication.portable.diff_dashboard_name'
                : change.object === 'page' ? 'publication.portable.diff_page_name' : 'publication.portable.diff_widget_name', change)}
            {:else if change.before === null}
              {i18n.t('publication.portable.diff_add_field', change)}
            {:else}
              {i18n.t('publication.portable.diff_field', {page:change.page, widget:change.widget, name:change.name, before:change.before, after:change.after})}
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
    {#if removesContent}
      <label><input type="checkbox" bind:checked={acknowledgeDeletions} /> {i18n.t('publication.portable.acknowledge_deletions')}</label>
    {/if}
    {#if repeatsAppend}
      <p>{i18n.t('publication.portable.equivalent_page_exists')}</p>
      <label><input type="checkbox" bind:checked={acknowledgeRepeatAppend} /> {i18n.t('publication.portable.append_again')}</label>
    {/if}
    {#if publicAccess}
      <label><input type="checkbox" bind:checked={acknowledgePublicAccess} /> {i18n.t('publication.access.public_warning')}</label>
    {/if}
    <Button {i18n} label={{id:'common.action.cancel'}} onclick={discard} />
    <Button {i18n} label={{id:'publication.action.confirm_write'}} disabled={busy || !ready || reviewPending || confirmationPending} onclick={() => void confirm()} />
  </Dialog>
{/if}

<style>
  .placement-preview {
    display: grid;
    grid-template-columns: repeat(72, minmax(0, 1fr));
    grid-template-rows: repeat(64, minmax(0, 1fr));
    aspect-ratio: 72 / 64;
    max-width: 32rem;
    border: 1px solid var(--grid-bounds);
    background: var(--surface-canvas);
  }
  .occupied, .addition {
    min-width: 0;
    min-height: 0;
    padding-inline: .2rem;
    overflow: hidden;
    font-size: .75rem;
    background: var(--surface-raised);
  }
  .occupied { border: 1px solid var(--grid-bounds); }
  .addition { border: 1px dashed var(--focus-ring); background: var(--surface-selected); z-index: 1; }
</style>
