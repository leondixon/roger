import { describe, expect, test } from 'bun:test';
import { findLinearThreadLinks, summarizeIssueDependencies } from '../src/lib/linearPane';
import { selectThreadsHudState } from '../src/lib/orchestratorThreadsHud';
import type { LinearAssignedIssue, OrchTask } from '../src/lib/types';

function makeIssue(overrides: Partial<LinearAssignedIssue> = {}): LinearAssignedIssue {
  return {
    id: 'iss-1',
    identifier: 'AOE-48',
    title: 'Switch Studio modes',
    url: 'https://linear.app/test/issue/AOE-48',
    updated_at: '2026-12-24T09:00:00Z',
    priority: 2,
    priority_label: 'High',
    state: { name: 'Todo', type: 'unstarted', position: 1, color: '#888' },
    team_key: 'AOE',
    assignee: null,
    project: null,
    ...overrides
  };
}

function makeTask(overrides: Partial<OrchTask> = {}): OrchTask {
  return {
    id: 'otask_1',
    title: 'AOE-48: Switch Studio modes',
    goal: 'Implement mode switch',
    status: 'running',
    project_id: 'proj-1',
    branch: null,
    worktree_path: null,
    agent_id: 'claude',
    model: 'opus-high',
    work_key: 'AOE-48',
    latest_summary: '',
    current_activity: null,
    error: null,
    created_at: '2026-12-24T09:00:00Z',
    updated_at: '2026-12-24T09:00:00Z',
    ...overrides
  };
}

describe('Ticket Manager & Compute Queue helpers', () => {
  test('summarizeIssueDependencies extracts blocks, blocked-by, related, and open children', () => {
    const readyIssue = makeIssue({
      relations: [
        {
          id: 'r1',
          relation_type: 'blocks',
          issue_id: 'iss-2',
          issue_identifier: 'AOE-49',
          issue_title: 'Sunlight',
          issue_state_name: 'Todo',
          issue_state_type: 'unstarted',
          inverse: false
        },
        {
          id: 'r2',
          relation_type: 'related',
          issue_id: 'iss-3',
          issue_identifier: 'AOE-50',
          issue_title: 'Screenshots',
          issue_state_name: 'Todo',
          issue_state_type: 'unstarted',
          inverse: false
        }
      ]
    });
    expect(summarizeIssueDependencies(readyIssue)).toEqual({
      blocksCount: 1,
      blockedByKeys: [],
      relatedKeys: ['AOE-50'],
      isReady: true
    });

    const blockedIssue = makeIssue({
      identifier: 'AOE-49',
      relations: [
        {
          id: 'r3',
          relation_type: 'blocks',
          issue_id: 'iss-1',
          issue_identifier: 'AOE-48',
          issue_title: 'Studio modes',
          issue_state_name: 'Todo',
          issue_state_type: 'unstarted',
          inverse: true
        }
      ]
    });
    expect(summarizeIssueDependencies(blockedIssue)).toEqual({
      blocksCount: 0,
      blockedByKeys: ['AOE-48'],
      relatedKeys: [],
      isReady: false
    });
  });

  test('findLinearThreadLinks returns all active threads for a Linear issue', () => {
    const tasks = [
      makeTask({ id: 'otask_1', work_key: 'AOE-45', status: 'running' }),
      makeTask({ id: 'otask_2', work_key: 'AOE-45', status: 'queued', queue_reason: 'RAM 89% >= 85% cap' }),
      makeTask({ id: 'otask_3', work_key: 'AOE-45', status: 'cancelled' })
    ];
    const links = findLinearThreadLinks(tasks, 'AOE-45', {});
    expect(links.map((l) => l.task.id)).toEqual(['otask_1', 'otask_2']);
  });

  test('selectThreadsHudState places compute-queued tasks into the queued group', () => {
    const tasks = [
      makeTask({ id: 'otask_run', status: 'running' }),
      makeTask({
        id: 'otask_q',
        status: 'queued',
        queue_reason: 'RAM 89% >= 85% cap'
      })
    ];
    const hud = selectThreadsHudState(tasks, {
      cardTaskIds: {},
      nowMs: Date.parse('2026-12-24T09:05:00Z')
    });
    expect(hud.visible.working.map((t) => t.id)).toEqual(['otask_run']);
    expect(hud.visible.queued.map((t) => t.id)).toEqual(['otask_q']);
    expect(hud.activeCount).toBe(2);
  });
});
