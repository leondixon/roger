import { describe, expect, test } from 'bun:test';
import {
  buildLinearFilterOptions,
  filterLinearIssues,
  findLinearThreadLink,
  formatLinearAge,
  formatLinearPillText,
  groupLinearIssues,
  isLinearGroupExpanded,
  leadingLinearGroup,
  linearPriorityLabel,
  parseLinearAssigneeScope,
  parseLinearErrorCode,
  parseLinearFilters,
  toAttachableLinearIssue,
  toggleLinearFilter,
  type LinearPaneFilters
} from '../src/lib/linearPane';
import type { LinearAssignedIssue, LinearAssignedState, OrchTask } from '../src/lib/types';

const NOW = Date.parse('2026-12-22T12:00:00.000Z');

function state(type: string, name: string, position = 0): LinearAssignedState {
  return { type, name, position, color: '#f2c94c' };
}

function issue(
  identifier: string,
  issueState: LinearAssignedState,
  overrides: Partial<LinearAssignedIssue> = {}
): LinearAssignedIssue {
  return {
    id: `id-${identifier}`,
    identifier,
    title: `Title ${identifier}`,
    url: `https://linear.app/x/issue/${identifier}`,
    updated_at: '2026-12-20T00:00:00.000Z',
    priority: 0,
    priority_label: 'No priority',
    state: issueState,
    team_key: identifier.split('-')[0],
    assignee: null,
    project: null,
    ...overrides
  };
}

function task(overrides: Partial<OrchTask>): OrchTask {
  return {
    id: 't1',
    orchestrator_chat_id: 'chat',
    title: 'Thread',
    prompt: '',
    status: 'running',
    created_at: '2026-12-22T00:00:00.000Z',
    updated_at: '2026-12-22T00:00:00.000Z',
    work_key: 'ABC-1',
    ...overrides
  } as OrchTask;
}

describe('groupLinearIssues', () => {
  test('merges states that share a canonical status across teams and custom names', () => {
    const groups = groupLinearIssues([
      issue('ABC-1', state('started', 'In Review')),
      issue('ENG-1', state('started', 'Ready for QA')),
      issue('ENG-2', state('started', 'Doing')),
      issue('ABC-2', state('canceled', 'Canceled')),
      issue('ABC-3', state('duplicate', 'Duplicate'))
    ]);
    expect(groups.map((g) => [g.key, g.label, g.status, g.issues.length])).toEqual([
      ['in_progress', 'In progress', 'in_progress', 1],
      ['in_review', 'In review', 'in_review', 2],
      ['cancelled', 'Cancelled', 'cancelled', 2]
    ]);
  });

  test('orders by canonical status, with unknown states last by name', () => {
    const groups = groupLinearIssues([
      issue('ABC-1', state('mystery', 'Zed')),
      issue('ABC-2', state('canceled', 'Canceled')),
      issue('ABC-3', state('completed', 'Done')),
      issue('ABC-4', state('backlog', 'Backlog')),
      issue('ABC-5', state('triage', 'Triage')),
      issue('ABC-6', state('unstarted', 'Todo')),
      issue('ABC-7', state('started', 'In Review')),
      issue('ABC-8', state('started', 'In Progress')),
      issue('ABC-9', state('mystery', 'Odd'))
    ]);
    expect(groups.map((g) => g.label)).toEqual([
      'In progress',
      'In review',
      'Todo',
      'Triage',
      'Backlog',
      'Done',
      'Cancelled',
      'Odd',
      'Zed'
    ]);
  });

  test('groups unknown states by trimmed name, ignoring case', () => {
    const groups = groupLinearIssues([
      issue('ABC-1', state('mystery', ' Parked ')),
      issue('ENG-1', state('other', 'parked'))
    ]);
    expect(groups).toHaveLength(1);
    expect(groups[0]).toMatchObject({ key: 'other:parked', label: 'Parked', status: null });
    expect(groups[0].issues).toHaveLength(2);
  });

  test('orders issues by priority with none last, then newest update', () => {
    const todo = state('unstarted', 'Todo');
    const [group] = groupLinearIssues([
      issue('ABC-1', todo, { priority: 0 }),
      issue('ABC-2', todo, { priority: 4 }),
      issue('ABC-3', todo, { priority: 1, updated_at: '2026-12-01T00:00:00.000Z' }),
      issue('ABC-4', todo, { priority: 1, updated_at: '2026-12-21T00:00:00.000Z' })
    ]);
    expect(group.issues.map((i) => i.identifier)).toEqual(['ABC-4', 'ABC-3', 'ABC-2', 'ABC-1']);
  });
});

describe('isLinearGroupExpanded', () => {
  test('expands active and todo groups by default and respects overrides', () => {
    for (const status of ['in_progress', 'in_review', 'todo'] as const) {
      expect(isLinearGroupExpanded({ key: status, status }, {})).toBe(true);
    }
    for (const status of ['triage', 'backlog', 'done', 'cancelled', null] as const) {
      expect(isLinearGroupExpanded({ key: 'x', status }, {})).toBe(false);
    }
    expect(isLinearGroupExpanded({ key: 'triage', status: 'triage' }, { triage: true })).toBe(true);
    expect(isLinearGroupExpanded({ key: 'todo', status: 'todo' }, { todo: false })).toBe(false);
    expect(
      isLinearGroupExpanded({ key: 'todo', status: 'todo' }, { 'unstarted:todo': false })
    ).toBe(true);
  });
});

describe('findLinearThreadLink', () => {
  test('labels the holding thread by its HUD group', () => {
    expect(findLinearThreadLink([task({})], 'ABC-1')?.label).toBe('Thread working');
    expect(findLinearThreadLink([task({})], 'ABC-1', { t1: 'card' })?.label).toBe('Needs card');
    expect(findLinearThreadLink([task({ status: 'paused' })], 'ABC-1')?.label).toBe('Thread paused');
    expect(findLinearThreadLink([task({ status: 'completed' })], 'ABC-1')?.label).toBe(
      'Thread done'
    );
    expect(findLinearThreadLink([task({ status: 'failed' })], 'ABC-1')?.label).toBe('Thread failed');
  });

  test('ignores threads that no longer hold the issue', () => {
    expect(findLinearThreadLink([task({ status: 'cancelled' })], 'ABC-1')).toBeNull();
    expect(findLinearThreadLink([task({})], 'ABC-2')).toBeNull();
  });
});

describe('formatLinearPillText', () => {
  test('leads with the first active group and totals every issue', () => {
    const groups = groupLinearIssues([
      issue('ABC-1', state('started', 'In Progress')),
      issue('ABC-2', state('unstarted', 'Todo'))
    ]);
    expect(formatLinearPillText(groups, true)).toBe('1 in progress · 2 Linear');
    expect(formatLinearPillText(groups.slice(1), true)).toBe('1 Linear');
    expect(formatLinearPillText([], false)).toBe('Linear');
  });

  test('leads with In review when nothing is in progress', () => {
    const groups = groupLinearIssues([
      issue('ABC-1', state('unstarted', 'Todo')),
      issue('ABC-2', state('started', 'Ready for QA'))
    ]);
    expect(leadingLinearGroup(groups)?.status).toBe('in_review');
    expect(formatLinearPillText(groups, true)).toBe('1 in review · 2 Linear');
    expect(leadingLinearGroup(groups.slice(1))).toBeUndefined();
  });
});

describe('formatLinearAge', () => {
  test('reads as just now when fresh and relative afterwards', () => {
    expect(formatLinearAge(NOW - 5_000, NOW)).toBe('just now');
    expect(formatLinearAge(NOW - 120_000, NOW)).toBe('2m ago');
    expect(formatLinearAge(0, NOW)).toBe('');
  });
});

describe('toAttachableLinearIssue', () => {
  test('maps the assigned issue onto the launcher issue shape', () => {
    const attachable = toAttachableLinearIssue(
      issue('ABC-1', state('started', 'In Progress'), { priority: 2, priority_label: 'High' })
    );
    expect(attachable).toMatchObject({
      identifier: 'ABC-1',
      status: 'In Progress',
      status_type: 'started',
      priority_label: 'High',
      team: 'ABC'
    });
    expect(attachable.description).toBeUndefined();
  });

  test('drops the priority label when there is no priority', () => {
    expect(linearPriorityLabel({ priority: 0, priority_label: 'No priority' })).toBe('');
  });
});

describe('parseLinearErrorCode', () => {
  test('keeps known codes and treats everything else as upstream', () => {
    expect(parseLinearErrorCode({ code: 'auth' })).toBe('auth');
    expect(parseLinearErrorCode({ code: 'rate_limited' })).toBe('rate_limited');
    expect(parseLinearErrorCode({ code: 'not_configured' })).toBe('not_configured');
    expect(parseLinearErrorCode({ code: 'weird' })).toBe('upstream');
    expect(parseLinearErrorCode(null)).toBe('upstream');
  });
});

const growth = { id: 'i-growth', name: 'Growth' };
const infra = { id: 'i-infra', name: 'Infra' };
const apollo = { id: 'p-apollo', name: 'Apollo' };
const zephyr = { id: 'p-zephyr', name: 'Zephyr' };
const loose = { id: 'p-loose', name: 'Loose' };
const noProject = { id: 'none', name: 'No project' };
const noInitiative = { id: 'none', name: 'No initiative' };

const todo = state('unstarted', 'Todo');
const filterable = [
  issue('ABC-1', todo, { project: { ...zephyr, initiatives: [growth] } }),
  issue('ABC-2', todo, { project: { ...zephyr, initiatives: [growth] } }),
  issue('ABC-3', todo, { project: { ...apollo, initiatives: [infra, growth] } }),
  issue('ABC-4', todo, { project: { ...loose, initiatives: [] } }),
  issue('ABC-5', todo)
];

function filters(overrides: Partial<LinearPaneFilters> = {}): LinearPaneFilters {
  return { projects: [], initiatives: [], ...overrides };
}

function matching(overrides: Partial<LinearPaneFilters>): string[] {
  return filterLinearIssues(filterable, filters(overrides)).map((i) => i.identifier);
}

describe('filterLinearIssues', () => {
  test('keeps everything when nothing is selected', () => {
    expect(matching({})).toEqual(['ABC-1', 'ABC-2', 'ABC-3', 'ABC-4', 'ABC-5']);
  });

  test('ORs within a facet and ANDs across facets', () => {
    expect(matching({ projects: [apollo, loose] })).toEqual(['ABC-3', 'ABC-4']);
    expect(matching({ initiatives: [infra] })).toEqual(['ABC-3']);
    expect(matching({ initiatives: [infra, growth] })).toEqual(['ABC-1', 'ABC-2', 'ABC-3']);
    expect(matching({ projects: [zephyr, loose], initiatives: [growth] })).toEqual([
      'ABC-1',
      'ABC-2'
    ]);
    expect(matching({ projects: [zephyr], initiatives: [infra] })).toEqual([]);
  });

  test('selects issues without a project or initiative through none', () => {
    expect(matching({ projects: [noProject] })).toEqual(['ABC-5']);
    expect(matching({ initiatives: [noInitiative] })).toEqual(['ABC-4', 'ABC-5']);
  });
});

describe('buildLinearFilterOptions', () => {
  test('sorts by name with none last and counts every issue', () => {
    const options = buildLinearFilterOptions(filterable, filters());
    expect(options.projects.map((o) => [o.name, o.count])).toEqual([
      ['Apollo', 1],
      ['Loose', 1],
      ['Zephyr', 2],
      ['No project', 1]
    ]);
    expect(options.initiatives.map((o) => [o.name, o.count])).toEqual([
      ['Growth', 3],
      ['Infra', 1],
      ['No initiative', 2]
    ]);
  });

  test('counts each facet against the other selection only, without reordering', () => {
    const options = buildLinearFilterOptions(filterable, filters({ initiatives: [infra] }));
    expect(options.projects.map((o) => [o.name, o.count])).toEqual([
      ['Apollo', 1],
      ['Loose', 0],
      ['Zephyr', 0],
      ['No project', 0]
    ]);
    expect(options.initiatives.map((o) => [o.name, o.count, o.selected])).toEqual([
      ['Growth', 3, false],
      ['Infra', 1, true],
      ['No initiative', 2, false]
    ]);
  });

  test('retains selections that no loaded issue has any more', () => {
    const gone = { id: 'p-gone', name: 'Gone' };
    const options = buildLinearFilterOptions(
      [filterable[0]],
      filters({ projects: [gone, noProject] })
    );
    expect(options.projects).toEqual([
      { ...gone, count: 0, selected: true },
      { ...zephyr, count: 1, selected: false },
      { ...noProject, count: 0, selected: true }
    ]);
  });

  test('offers none only when an issue needs it', () => {
    const options = buildLinearFilterOptions([filterable[0]], filters());
    expect(options.projects.map((o) => o.id)).toEqual(['p-zephyr']);
    expect(options.initiatives.map((o) => o.id)).toEqual(['i-growth']);
  });
});

describe('toggleLinearFilter', () => {
  test('adds and removes a selection, storing only id and name', () => {
    const added = toggleLinearFilter(filters(), 'projects', {
      ...apollo,
      count: 1,
      selected: false
    } as typeof apollo);
    expect(added).toEqual(filters({ projects: [apollo] }));
    expect(toggleLinearFilter(added, 'projects', apollo)).toEqual(filters());
  });
});

describe('parseLinearFilters', () => {
  test('tolerates missing and malformed preferences', () => {
    expect(parseLinearFilters(undefined)).toEqual(filters());
    expect(parseLinearFilters('nope')).toEqual(filters());
    expect(
      parseLinearFilters({
        projects: [apollo, null, 'x', { id: 1, name: 'Bad' }, { id: 'p-nameless' }],
        initiatives: { id: 'not-a-list' }
      })
    ).toEqual(filters({ projects: [apollo] }));
  });
});

describe('parseLinearAssigneeScope', () => {
  test('keeps a stored "all" and falls back to "me" otherwise', () => {
    expect(parseLinearAssigneeScope('all')).toBe('all');
    for (const stored of ['me', 'everyone', undefined, null, 1]) {
      expect(parseLinearAssigneeScope(stored)).toBe('me');
    }
  });
});
