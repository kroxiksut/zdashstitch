import { expect, it } from 'vitest';

import { CSRF_HEADER, SESSION_ENDPOINT } from '../session';
import { createHttpPublicationClient, type PortableUpdateChange } from './client';

it('carries both Graph reference changes to AppendPage review and confirms a repeat by handle', async () => {
  const changes: PortableUpdateChange[] = [
    { kind: 'add_page', name: 'Metrics', number: 2 },
    { kind: 'field', page: 'Metrics', widget: 'Producer', name: 'reference', before: 'ABCDE', after: 'ZAAAA' },
    { kind: 'field', page: 'Metrics', widget: 'Consumer', name: 'time_period._reference', before: 'ABCDE._timeperiod', after: 'ZAAAA._timeperiod' },
  ];
  const draftId = 'pg-synthetic';
  const draftPath = `/api/drafts/${draftId}`;
  const planPath = `${draftPath}/portable-publication/update-plan`;
  const confirmPath = `${draftPath}/publication/confirm`;
  const request = { connection_id: 'fixture-connection', revision: 2,
    intent: { kind: 'append_page' as const, dashboardid: '10', source_page_id: 'metrics', after_pageid: '20' } };
  const confirm = { handle: 'opaque-plan', plan_id: 'operation', confirmed: true, acknowledge_repeat_append: true } as const;
  const calls: string[] = [];
  const fetcher: typeof fetch = async (input, init) => {
    const path = String(input);
    if (path === SESSION_ENDPOINT) return Response.json({ csrf_token: 'test-token' });
    calls.push(path);
    expect(init?.method).toBe('POST');
    expect(new Headers(init?.headers).get(CSRF_HEADER)).toBe('test-token');
    if (path === planPath) {
      expect(JSON.parse(String(init?.body))).toEqual(request);
      return Response.json({ handle: confirm.handle, plan: { action: 'append_page', plan_id: confirm.plan_id,
        source_name: 'Metrics', target_name: 'Target dashboard', dashboardid: '10', write_requests: 1,
        changes, repeats_append: true, removes_content: false } });
    }
    expect(path).toBe(confirmPath);
    expect(JSON.parse(String(init?.body))).toEqual(confirm);
    return Response.json({ state: 'verified', entry: null, base_advanced: null });
  };
  const client = createHttpPublicationClient(fetcher);
  const planned = await client.planPortableUpdate(draftId, request);
  expect(planned.plan).toMatchObject({ source_name: 'Metrics', target_name: 'Target dashboard', changes, repeats_append: true });
  expect(calls).toEqual([planPath]);
  await expect(client.confirm(draftId, { handle: planned.handle, plan_id: planned.plan.plan_id, confirmed: true,
    acknowledge_repeat_append: planned.plan.repeats_append })).resolves.toMatchObject({ state: 'verified' });
  expect(calls).toEqual([planPath, confirmPath]);
});
