import { writeFile } from 'node:fs/promises';
import { env } from 'node:process';
import { expect, it } from 'vitest';
import { ApiFailure } from '../src/lib/api';
import { createHttpPublicationClient, type PortableUpdateIntent } from '../src/lib/publication/client';
import type { ConfirmRequest } from '../src/lib/publication/model';
import { createCatalogClient } from '../src/lib/library/client';
import {
  bindingDecision, bindingRequest, bindingSlots, bindingTargetKey, DashboardBindingClient,
  dashboardBindingGroups, reviewBindingRows, type BindingReview
} from '../src/lib/library/portable-binding-review';
import { ReviewSourceList } from '../src/lib/library/review-source-list';

type PlanInput = { connection_id: string; revision: number };
type Action =
  | { kind: 'review'; provider: string[]; items: string[]; targets: string[];
      create?: PlanInput & { name: string }; otherConnection?: string;
      addedHost?: { id: string; name: string } }
  | { kind: 'reject_foreign'; binding: BindingReview; itemid: string }
  | { kind: 'create'; input: PlanInput & { name: string; create_another: boolean } }
  | { kind: 'update'; input: PlanInput & { intent: PortableUpdateIntent } }
  | { kind: 'confirm'; input: ConfirmRequest };

// The ignored Rust lab test provisions the draft, routes and independent write observer.
// Only the browser's relative URL, cookie and Origin are supplied by the test transport.
it.skipIf(!env.ZDS_GROUPED_CLIENT)('runs the grouped UI clients against the local Axum routes', async () => {
  const { address, cookie, id, resultPath, action } = JSON.parse(env.ZDS_GROUPED_CLIENT!) as {
    address: string; cookie: string; id: string; resultPath: string; action: Action;
  };
  const fetcher: typeof fetch = (path, init) => {
    const url = new URL(String(path), address);
    expect(url.origin).toBe(address);
    const headers = new Headers(init?.headers);
    headers.set('origin', address);
    headers.set('cookie', cookie);
    return fetch(url, { ...init, headers, redirect: 'error' });
  };
  const publication = createHttpPublicationClient(fetcher);
  const client = new DashboardBindingClient(id, new AbortController().signal, fetcher);
  if (action.kind === 'reject_foreign') {
    await expect(client.confirm(action.binding, action.itemid)).rejects.toMatchObject({ status: 409 });
    await writeFile(resultPath, 'null');
    return;
  }
  if (action.kind !== 'review') {
    const result = await (action.kind === 'confirm' ? publication.confirm(id, action.input)
      : action.kind === 'create' ? publication.planPortable(id, action.input)
      : publication.planPortableUpdate(id, action.input)).catch((error: unknown) => {
      if (error instanceof ApiFailure) throw new Error(`${action.kind}: HTTP ${error.status} ${error.response?.code}`);
      throw error;
    });
    await writeFile(resultPath, JSON.stringify(result));
    return;
  }

  const draft = await createCatalogClient(fetcher).dashboard(id);
  const result = await new ReviewSourceList().load(id, draft.revision, fetcher);
  if (result.status !== 'ready') throw new Error('source address list unavailable');
  const groups = dashboardBindingGroups(draft, result.entries);
  expect(groups.map(page => page.widgets.length)).toEqual([2]);
  const [provider, consumer] = groups[0].widgets;
  expect(provider.rows).toHaveLength(action.items.length);
  expect(provider.rows.some(row => row.kind === 'lld')).toBe(true);
  expect(consumer.rows.every(row => row.kind === 'mask')).toBe(true);
  const selections: Record<string, string> = {};
  provider.rows.forEach((row, index) => {
    if (row.kind === 'mask') throw new Error('unexpected provider mask');
    selections[bindingTargetKey(row.role, row.slot)] = action.provider[index];
  });
  for (const role of new Set(consumer.rows.map(row => row.role))) {
    bindingSlots(draft.bundle.project.roles[role], action.targets.length).forEach((slot, index) => {
      selections[bindingTargetKey(role, slot)] = action.targets[index];
    });
  }
  const plan = action.create && (() => publication.planPortable(id, { ...action.create!, create_another: false }));
  if (plan) await expect(plan()).rejects.toMatchObject({ status: 409 });
  const rows = [...provider.rows, ...consumer.rows];
  const reviewed: BindingReview[] = [];
  await reviewBindingRows(rows, () => true, row => {
    const slots = bindingSlots(draft.bundle.project.roles[row.role], action.targets.length);
    const request = bindingRequest(row, draft.revision, slots, selections);
    if (!request) throw new Error('missing target');
    return client.review(request);
  }, (_row, outcome) => {
    if ('error' in outcome) throw outcome.error;
    reviewed.push(outcome.result);
  });
  expect(new Set(reviewed.map(binding => binding.review.fingerprint)).size).toBe(rows.length);
  if (action.addedHost) {
    const added = action.addedHost;
    const addedRows = rows.map((row, index) => ({ row, proof: reviewed[index] }));
    const selector = addedRows.find(({ row }) => row.kind === 'mask' && row.field === 'ds.0.hosts.2');
    expect(selector?.proof).toMatchObject({ kind: 'mask', review: { visible_matches: [{
      hostid: added.id, host_name: added.name, itemid: null, selected: true
    }] } });
    const itemMask = addedRows.find(({ row }) => row.kind === 'mask' && row.field === 'ds.0.items.0');
    expect(itemMask?.proof).toMatchObject({ kind: 'mask', review: { visible_matches: expect.arrayContaining([
      expect.objectContaining({ hostid: added.id, itemid: expect.any(String), selected: true })
    ]) } });
  }

  const lldIndex = provider.rows.findIndex(row => row.kind === 'lld');
  const lld = reviewed[lldIndex];
  if (lld.kind !== 'source') throw new Error('expected LLD');
  expect(bindingDecision(lld)).toBe('choice');
  await expect(client.confirm(lld)).rejects.toThrow();
  await expect(client.confirm({
    ...lld, request: { ...lld.request, hostid: action.provider[(lldIndex + 1) % action.provider.length] }
  }, action.items[lldIndex])).rejects.toMatchObject({ status: 409 });
  await expect(client.confirm({
    ...lld, request: { ...lld.request, revision: draft.revision + 1 }
  }, action.items[lldIndex])).rejects.toMatchObject({ status: 409 });

  const ready = reviewed.filter(binding => bindingDecision(binding) === 'ready');
  expect(ready.length).toBeGreaterThan(2);
  const failed = ready[1];
  const successes = new Set<BindingReview>();
  const failures: unknown[] = [];
  await reviewBindingRows(ready, () => true, binding => client.confirm(binding === failed
    ? { ...binding, review: { ...binding.review, fingerprint: '0'.repeat(64) } } as BindingReview
    : binding), (binding, outcome) => {
    if ('result' in outcome) successes.add(binding);
    else failures.push(outcome.error);
  });
  expect(failures).toMatchObject([{ status: 409 }]);
  expect(successes.size).toBe(ready.length - 1);
  if (plan) await expect(plan()).rejects.toMatchObject({ status: 409 });
  for (const [index, binding] of reviewed.entries()) {
    if (!successes.has(binding)) {
      await client.confirm(binding, action.items[index], bindingDecision(binding) === 'outside');
    }
    const reopened = await client.reopen(rows[index], draft.revision);
    expect(reopened.review.fingerprint).toBe(binding.review.fingerprint);
  }
  if (action.create && action.otherConnection) {
    await expect(publication.planPortable(id, {
      ...action.create, create_another: false, connection_id: action.otherConnection
    })).rejects.toMatchObject({ status: 409 });
  }
  await writeFile(resultPath, JSON.stringify({ binding: lld, itemid: action.items[lldIndex] }));
}, 180_000);
