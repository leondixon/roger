import { describe, expect, test } from 'bun:test';
import {
  assignedIssueKey,
  assignmentKey,
  findAssignmentHolder,
  holdsAssignment,
  internalTicketId,
  isAutoFixTask,
  secondaryTicketId,
  threadDisplayTitle,
  threadLabel,
  threadTicketId
} from '../src/lib/orchestratorAssignments';
import type { OrchTask } from '../src/lib/types';

const thread = (over: Partial<OrchTask> = {}) => ({
  work_key: 'ABC-983',
  status: 'running' as OrchTask['status'],
  merged_at: null,
  acknowledged_at: null,
  ...over
});

describe('orchestrator assignments', () => {
  test('auto-fix threads are marked by their key and hold no issue', () => {
    const fix = thread({ work_key: 'autofix/3f9a' });
    expect(isAutoFixTask(fix)).toBe(true);
    expect(assignedIssueKey(fix)).toBeNull();
    expect(isAutoFixTask(thread())).toBe(false);
    expect(isAutoFixTask(thread({ work_key: 'otask_1/autofix' }))).toBe(false);
    expect(isAutoFixTask(null)).toBe(false);
  });

  test('an item is held until its thread closes', () => {
    expect(holdsAssignment(thread())).toBe(true);
    expect(holdsAssignment(thread({ status: 'completed' }))).toBe(true);
    expect(holdsAssignment(thread({ status: 'failed' }))).toBe(true);
    expect(holdsAssignment(thread({ status: 'cancelled' }))).toBe(false);
    expect(holdsAssignment(thread({ merged_at: '2026-01-01' }))).toBe(false);
    expect(holdsAssignment(thread({ acknowledged_at: '2026-01-01' }))).toBe(false);
    expect(holdsAssignment(thread({ work_key: null }))).toBe(false);
  });

  test('finds the open thread holding an issue, skipping closed ones', () => {
    const closed = thread({ status: 'cancelled' });
    const open = thread();
    expect(findAssignmentHolder([closed, open], 'ABC-983')).toBe(open);
    expect(findAssignmentHolder([closed], 'ABC-983')).toBeNull();
    expect(findAssignmentHolder([open], 'ABC-1')).toBeNull();
  });

  test('items without an issue are keyed to their source thread and never shown as an issue', () => {
    const action = { id: 'a', label: 'Tidy docs', prompt: 'Tidy' };
    expect(assignmentKey('otask_1', action)).toBe('otask_1/a');
    expect(assignmentKey('otask_1', { ...action, work_key: 'ABC-983' })).toBe('ABC-983');
    expect(assignedIssueKey({ work_key: 'otask_1/a' })).toBeNull();
    expect(assignedIssueKey({ work_key: 'ABC-983' })).toBe('ABC-983');
  });
});

describe('ticket IDs', () => {
  const titled = (title: string, over: Partial<OrchTask> = {}) => ({
    title,
    work_key: 'CA-964',
    ticket_number: 158,
    ...over
  });

  test('the issue key wins over the internal number, which covers everything else', () => {
    expect(threadTicketId(titled('A'))).toBe('CA-964');
    expect(threadTicketId(titled('A', { work_key: null }))).toBe('R-158');
    expect(threadTicketId(titled('A', { work_key: 'otask_1/a' }))).toBe('R-158');
    expect(threadTicketId(titled('A', { work_key: 'autofix/3f9a' }))).toBe('R-158');
    expect(threadTicketId(titled('A', { work_key: null, ticket_number: undefined }))).toBeNull();
    expect(threadTicketId(null)).toBeNull();
    expect(internalTicketId(titled('A'))).toBe('R-158');
    expect(secondaryTicketId(titled('A'))).toBe('R-158');
    expect(secondaryTicketId(titled('A', { work_key: null }))).toBeNull();
  });

  test('a leading copy of the shown ID is dropped from the title', () => {
    for (const title of [
      'Plan CA-964: Tighten TLS',
      'CA-964: Tighten TLS',
      'CA-964 - Tighten TLS',
      'CA-964 – Tighten TLS',
      'CA-964—Tighten TLS',
      'CA-964 Tighten TLS'
    ]) {
      expect(threadDisplayTitle(titled(title))).toBe('Tighten TLS');
    }
    expect(threadDisplayTitle(titled('R-158: Tidy', { work_key: null }))).toBe('Tidy');
  });

  test('other keys and words stay, and the title is never emptied', () => {
    for (const title of [
      'CA-9641: Tighten TLS',
      'CA-12: Tighten TLS',
      'Plan UAT rename',
      'Fix CA-964: again',
      'CA-964',
      'CA-964:',
      'Plan CA-964'
    ]) {
      expect(threadDisplayTitle(titled(title))).toBe(title);
    }
    expect(threadDisplayTitle(titled('R-158: Tidy'))).toBe('R-158: Tidy');
  });

  test('the combined label is the ID and title, or the title alone', () => {
    const task = titled('Plan CA-964: Tighten TLS');
    expect(threadLabel(task)).toBe('CA-964: Tighten TLS');
    expect(task.title).toBe('Plan CA-964: Tighten TLS');
    expect(threadLabel(titled('Tidy', { work_key: null, ticket_number: undefined }))).toBe('Tidy');
  });

  test('uses project ticket prefixes with R- fallback and updates dynamically', () => {
    const prefixes = new Map([
      ['proj-aoe', 'AOES'],
      ['proj-roger', 'ROGER']
    ]);
    const internal = titled('AOES-42: Fix leaderboard', {
      work_key: null,
      ticket_number: 42,
      project_id: 'proj-aoe'
    });
    expect(internalTicketId(internal, prefixes)).toBe('AOES-42');
    expect(threadTicketId(internal, prefixes)).toBe('AOES-42');
    expect(secondaryTicketId(internal, prefixes)).toBeNull();
    expect(threadDisplayTitle(internal, prefixes)).toBe('Fix leaderboard');
    expect(threadLabel(internal, prefixes)).toBe('AOES-42: Fix leaderboard');

    const withLinear = titled('Plan CA-964: Tighten TLS', {
      work_key: 'CA-964',
      ticket_number: 7,
      project_id: 'proj-roger'
    });
    expect(threadTicketId(withLinear, prefixes)).toBe('CA-964');
    expect(secondaryTicketId(withLinear, prefixes)).toBe('ROGER-7');

    const renamed = new Map([['proj-aoe', 'STATS']]);
    expect(internalTicketId(internal, renamed)).toBe('STATS-42');

    expect(
      internalTicketId({ ticket_number: 9, project_id: 'unknown' }, prefixes)
    ).toBe('R-9');
    expect(internalTicketId({ ticket_number: 9, project_id: null }, prefixes)).toBe('R-9');
  });
});
