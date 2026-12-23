import { describe, expect, test } from 'bun:test';
import {
  assignedIssueKey,
  assignmentKey,
  findAssignmentHolder,
  holdsAssignment,
  isAutoFixTask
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
