import { describe, expect, test } from 'bun:test';
import {
  classifyChangeImpactEdge,
  classifyDiffFileChangeKind,
  computeRepoChangeImpact,
  matchFileToSubmodule,
  resolveAggregateImpactState,
  resolveIndexForTaskDiff,
  selectImpactEligibleTasks
} from '../src/lib/repoChangeImpact';
import type {
  GitDiffResponse,
  OrchTask,
  ProjectRepoIndex,
  RepoDomainNode
} from '../src/lib/types';

function makeDomain(overrides: Partial<RepoDomainNode> & { id: string; label: string }): RepoDomainNode {
  return {
    layer: 'core',
    summary: `Summary for ${overrides.label}`,
    globs: [`${overrides.id}/**`],
    entry_points: [`${overrides.id}/index.ts`],
    submodules: [],
    file_count: 10,
    personal_commits_30d: 0,
    total_commits_30d: 0,
    last_touched_at: null,
    ...overrides
  };
}

function makeTask(overrides: Partial<OrchTask> & { id: string; title: string }): OrchTask {
  return {
    goal: overrides.title,
    status: 'running',
    project_id: 'proj_roger',
    branch: 'roger/feature',
    base_branch: 'main',
    worktree_path: '/Users/dev/.roger/worktrees/roger/feature',
    agent_id: 'agy',
    model: 'gemini-4-neon-high',
    latest_summary: '',
    current_activity: null,
    error: null,
    created_at: '2026-12-20T00:00:00Z',
    updated_at: '2026-12-20T00:00:00Z',
    ...overrides
  };
}

const TEST_INDEX: ProjectRepoIndex = {
  project_id: 'proj_roger',
  repo_name: 'roger',
  repo_path: '/Users/dev/roger',
  structural_hash: 'abc123',
  architecture_summary: 'Roger desktop assistant',
  source: 'inferred',
  total_files: 120,
  indexed_at: '2026-12-21T00:00:00Z',
  is_monorepo: true,
  domains: [
    makeDomain({
      id: 'ui-orch',
      label: 'Orchestrator UI',
      layer: 'ui',
      app_id: 'app_web',
      globs: ['src/lib/components/orchestrator/**'],
      submodules: [
        {
          id: 'sub_orch_root',
          label: 'Orchestrator',
          path: 'src/lib/components/orchestrator',
          file_count: 8
        },
        {
          id: 'sub_orch_graph',
          label: 'Graph',
          path: 'src/lib/components/orchestrator/graph',
          file_count: 3
        }
      ]
    }),
    makeDomain({
      id: 'core-lib',
      label: 'Core Lib',
      layer: 'core',
      app_id: 'app_web',
      globs: ['src/lib/**']
    }),
    makeDomain({
      id: 'backend-api',
      label: 'Backend API',
      layer: 'api',
      app_id: 'app_backend',
      globs: ['backend/src/**'],
      submodules: [
        {
          id: 'sub_http',
          label: 'HTTP',
          path: 'backend/src/http',
          file_count: 5
        }
      ]
    }),
    makeDomain({
      id: 'docs',
      label: 'Docs',
      layer: 'docs',
      app_id: 'app_docs',
      globs: ['docs/**']
    })
  ],
  edges: [
    { from: 'ui-orch', to: 'core-lib', label: 'uses', kind: 'dependency' },
    { from: 'core-lib', to: 'backend-api', label: 'calls', kind: 'data_flow' },
    { from: 'backend-api', to: 'docs', label: 'documents', kind: 'config' }
  ]
};

describe('repoChangeImpact', () => {
  test('classifyDiffFileChangeKind maps git status codes cleanly', () => {
    expect(classifyDiffFileChangeKind('A')).toBe('added');
    expect(classifyDiffFileChangeKind('?')).toBe('added');
    expect(classifyDiffFileChangeKind('??')).toBe('added');
    expect(classifyDiffFileChangeKind('added')).toBe('added');
    expect(classifyDiffFileChangeKind('untracked')).toBe('added');
    expect(classifyDiffFileChangeKind('D')).toBe('deleted');
    expect(classifyDiffFileChangeKind('deleted')).toBe('deleted');
    expect(classifyDiffFileChangeKind('M')).toBe('modified');
    expect(classifyDiffFileChangeKind('R100')).toBe('modified');
    expect(classifyDiffFileChangeKind('')).toBe('modified');
  });

  test('resolveAggregateImpactState resolves pure vs mixed states', () => {
    expect(resolveAggregateImpactState(3, 0, 0)).toBe('added');
    expect(resolveAggregateImpactState(0, 0, 2)).toBe('deleted');
    expect(resolveAggregateImpactState(1, 0, 1)).toBe('modified');
    expect(resolveAggregateImpactState(2, 1, 0)).toBe('modified');
    expect(resolveAggregateImpactState(0, 4, 0)).toBe('modified');
  });

  test('matchFileToSubmodule chooses the longest matching prefix', () => {
    const domain = TEST_INDEX.domains[0];
    expect(
      matchFileToSubmodule(domain, 'src/lib/components/orchestrator/graph/Canvas.svelte')?.id
    ).toBe('sub_orch_graph');
    expect(
      matchFileToSubmodule(domain, 'src/lib/components/orchestrator/RepoDomainNetwork.svelte')?.id
    ).toBe('sub_orch_root');
    expect(matchFileToSubmodule(domain, 'other/file.ts')).toBeNull();
  });

  test('computeRepoChangeImpact maps domains, submodules, emerging additions, apps, and unmapped files', () => {
    const diff: GitDiffResponse = {
      available: true,
      repo_root: '/Users/dev/roger',
      branch: 'roger/impact',
      raw_diff: '',
      truncated: false,
      summary: '6 files changed',
      error: null,
      files: [
        {
          path: 'src/lib/components/orchestrator/graph/Node.svelte',
          status: 'M',
          additions: 12,
          deletions: 4
        },
        {
          path: 'src/lib/components/orchestrator/RepoDomainNetwork.svelte',
          status: 'M',
          additions: 80,
          deletions: 15
        },
        {
          path: 'src/lib/newFeature/engine.ts',
          status: 'A',
          additions: 65,
          deletions: 0
        },
        {
          path: 'backend/src/http/old.rs',
          status: 'D',
          additions: 0,
          deletions: 30
        },
        {
          path: 'README.md',
          status: 'M',
          additions: 3,
          deletions: 1
        }
      ]
    };

    const model = computeRepoChangeImpact({
      index: TEST_INDEX,
      diff,
      taskId: 'otask_1',
      title: 'Impact visualizer',
      branch: 'roger/impact'
    });

    expect(model.repoId).toBe('proj_roger');
    expect(model.totalFiles).toBe(5);
    expect(model.totalAdditions).toBe(160);
    expect(model.totalDeletions).toBe(50);
    expect(model.totalDomains).toBe(4);
    expect(model.touchedDomainIds.sort()).toEqual(['backend-api', 'core-lib', 'ui-orch']);
    expect(model.touchedAppIds.sort()).toEqual(['app_backend', 'app_web']);
    expect(model.unmappedFiles.map((f) => f.path)).toEqual(['README.md']);

    // ui-orch sorted by churn desc (80+15 before 12+4)
    const ui = model.byDomain['ui-orch'];
    expect(ui.state).toBe('modified');
    expect(ui.fileCount).toBe(2);
    expect(ui.additions).toBe(92);
    expect(ui.deletions).toBe(19);
    expect(ui.files.map((f) => f.path)).toEqual([
      'src/lib/components/orchestrator/RepoDomainNetwork.svelte',
      'src/lib/components/orchestrator/graph/Node.svelte'
    ]);
    expect(ui.submodules['sub_orch_graph'].fileCount).toBe(1);
    expect(ui.submodules['sub_orch_root'].fileCount).toBe(1);

    // core-lib has pure added file in a brand-new subfolder -> emerging submodule
    const core = model.byDomain['core-lib'];
    expect(core.state).toBe('added');
    expect(core.emergingSubmodules).toHaveLength(1);
    expect(core.emergingSubmodules[0].emerging).toBe(true);
    expect(core.emergingSubmodules[0].label).toBe('New Feature');
    expect(core.emergingSubmodules[0].path).toBe('src/lib/newFeature');
    expect(core.submodules[core.emergingSubmodules[0].submoduleId]).toBeDefined();

    // backend-api has pure deleted file
    const backend = model.byDomain['backend-api'];
    expect(backend.state).toBe('deleted');
    expect(backend.deletedCount).toBe(1);
    expect(backend.submodules['sub_http'].state).toBe('deleted');
  });

  test('classifyChangeImpactEdge distinguishes co_changed, one_hop, untouched, and cross-repo', () => {
    const impact = computeRepoChangeImpact({
      index: TEST_INDEX,
      diff: {
        available: true,
        repo_root: '/Users/dev/roger',
        branch: 'feat',
        raw_diff: '',
        truncated: false,
        summary: '',
        error: null,
        files: [
          { path: 'src/lib/components/orchestrator/A.svelte', status: 'M', additions: 5, deletions: 2 },
          { path: 'src/lib/util.ts', status: 'M', additions: 3, deletions: 1 }
        ]
      }
    });

    expect(classifyChangeImpactEdge({ from: 'ui-orch', to: 'core-lib', repoId: 'proj_roger' }, impact)).toBe(
      'co_changed'
    );
    expect(classifyChangeImpactEdge({ from: 'core-lib', to: 'backend-api', repoId: 'proj_roger' }, impact)).toBe(
      'one_hop'
    );
    expect(classifyChangeImpactEdge({ from: 'backend-api', to: 'docs', repoId: 'proj_roger' }, impact)).toBe(
      'untouched'
    );
    expect(classifyChangeImpactEdge({ from: 'ui-orch', to: 'core-lib', repoId: 'other_repo' }, impact)).toBe(
      'untouched'
    );
    expect(classifyChangeImpactEdge({ from: 'ui-orch', to: 'core-lib' }, null)).toBe('untouched');
  });

  test('resolveIndexForTaskDiff matches by project_id, worktree path, and repo_root fallback', () => {
    const other: ProjectRepoIndex = {
      ...TEST_INDEX,
      project_id: 'proj_agents',
      repo_name: 'agents',
      repo_path: '/Users/dev/agents'
    };
    const indexes = [TEST_INDEX, other];

    // By project_id
    expect(
      resolveIndexForTaskDiff(makeTask({ id: 't1', title: 'A', project_id: 'proj_agents' }), null, indexes)?.project_id
    ).toBe('proj_agents');

    // By worktree path when project_id is null
    expect(
      resolveIndexForTaskDiff(
        makeTask({
          id: 't2',
          title: 'B',
          project_id: null,
          worktree_path: '/Users/dev/Library/worktrees/roger/branch'
        }),
        null,
        indexes
      )?.project_id
    ).toBe('proj_roger');

    // By diff.repo_root fallback
    const diff: GitDiffResponse = {
      available: true,
      repo_root: '/Users/dev/agents',
      branch: 'main',
      files: [],
      raw_diff: '',
      truncated: false,
      summary: '',
      error: null
    };
    expect(resolveIndexForTaskDiff(null, diff, indexes)?.project_id).toBe('proj_agents');
  });

  test('selectImpactEligibleTasks ranks handed-over threads for review and shipping as live', () => {
    const at = '2026-12-20T07:00:00Z';
    const ordered = selectImpactEligibleTasks(
      [
        makeTask({ id: 'paused', title: 'Paused', status: 'paused', updated_at: at }),
        makeTask({ id: 'shipping', title: 'Shipping', status: 'shipping', updated_at: at }),
        makeTask({ id: 'testing', title: 'Testing', status: 'testing', updated_at: at }),
        makeTask({ id: 'ready', title: 'Ready', status: 'ready_to_ship', updated_at: at })
      ],
      [TEST_INDEX]
    ).map((t) => t.id);

    expect(ordered.slice(0, 2).sort()).toEqual(['ready', 'testing']);
    expect(ordered.slice(2)).toEqual(['shipping', 'paused']);
  });

  test('selectImpactEligibleTasks filters out merged/failed/cancelled and orders review first', () => {
    const tasks: OrchTask[] = [
      makeTask({ id: 'failed', title: 'Failed', status: 'failed' }),
      makeTask({ id: 'cancelled', title: 'Cancelled', status: 'cancelled' }),
      makeTask({ id: 'merged', title: 'Merged', status: 'completed', merged_at: '2026-12-20T05:00:00Z' }),
      makeTask({ id: 'nowt', title: 'No branch', worktree_path: null, branch: null }),
      makeTask({ id: 'otherrepo', title: 'Unindexed', project_id: 'proj_unknown', worktree_path: null }),
      makeTask({ id: 'paused', title: 'Paused', status: 'paused', updated_at: '2026-12-20T09:00:00Z' }),
      makeTask({ id: 'waiting', title: 'Waiting', status: 'needs_decision', updated_at: '2026-12-20T08:00:00Z' }),
      makeTask({ id: 'running', title: 'Running', status: 'running', updated_at: '2026-12-20T07:00:00Z' }),
      makeTask({ id: 'review', title: 'Review ready', status: 'completed', updated_at: '2026-12-20T06:00:00Z' }),
      makeTask({
        id: 'acked',
        title: 'Acked completed',
        status: 'completed',
        acknowledged_at: '2026-12-20T06:30:00Z',
        updated_at: '2026-12-20T10:00:00Z'
      })
    ];

    const eligible = selectImpactEligibleTasks(tasks, [TEST_INDEX]);
    expect(eligible.map((t) => t.id)).toEqual(['review', 'running', 'waiting', 'acked', 'paused']);
  });
});
