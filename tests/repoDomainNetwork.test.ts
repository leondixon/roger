import { describe, expect, test } from 'bun:test';
import {
  GRAPH_LOD_DETAIL_THRESHOLD,
  GRAPH_LOD_HYSTERESIS,
  GRAPH_LOD_OVERVIEW_THRESHOLD,
  buildRepoNetworkModel,
  classifyToolCallAction,
  extractPathsFromToolCall,
  isOrbitViewMode,
  knownCanvasMode,
  loadOrbitStyle,
  layoutObsidianGraph,
  layoutRepoGraph,
  layoutUnifiedNetworkCanvas,
  layoutUnifiedObsidianCanvas,
  loadRepoNetworkViewMode,
  matchPathToDomain,
  normalizeRepoRelativePath,
  resolveBoardThreadIsolation,
  resolveGraphZoomLod,
  resolveInitialViewMode,
  resolveLauncherProjectForRepoFilter,
  saveRepoNetworkViewMode,
  viewModeForCanvasSetting
} from '../src/lib/repoDomainNetwork';
import type { OrchTask, ProjectRepoIndex, RepoDomainNode, ToolCallRecord } from '../src/lib/types';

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
    worktree_path: null,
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

const ROGER_INDEX: ProjectRepoIndex = {
  project_id: 'proj_roger',
  repo_name: 'roger',
  repo_path: '/Users/dev/roger',
  structural_hash: 'a1b2c3d4e5f6',
  architecture_summary: 'Roger desktop AI assistant built with Electron, Svelte 5, and Rust',
  source: 'inferred',
  total_files: 180,
  indexed_at: '2026-12-20T12:00:00Z',
  domains: [
    makeDomain({
      id: 'orchestrator-ui',
      label: 'Orchestrator UI',
      layer: 'ui',
      globs: ['src/lib/components/orchestrator/**'],
      personal_commits_30d: 14,
      total_commits_30d: 14,
      file_count: 14
    }),
    makeDomain({
      id: 'stores',
      label: 'State & Stores',
      layer: 'data',
      globs: ['src/lib/stores/**'],
      personal_commits_30d: 6,
      total_commits_30d: 6,
      file_count: 6
    }),
    makeDomain({
      id: 'backend-http',
      label: 'Backend · HTTP API',
      layer: 'api',
      globs: ['backend/src/http/**'],
      personal_commits_30d: 0,
      total_commits_30d: 3,
      file_count: 8
    }),
    makeDomain({
      id: 'agent-skills',
      label: 'Agent Skills',
      layer: 'tools',
      globs: ['.agents/skills/**'],
      personal_commits_30d: 2,
      total_commits_30d: 2,
      file_count: 5
    }),
    makeDomain({
      id: 'electron',
      label: 'Electron Shell',
      layer: 'infra',
      globs: ['electron/**'],
      personal_commits_30d: 0,
      total_commits_30d: 0,
      file_count: 7
    }),
    makeDomain({
      id: 'docs',
      label: 'Documentation',
      layer: 'docs',
      globs: ['docs/**'],
      personal_commits_30d: 0,
      total_commits_30d: 0,
      file_count: 12
    }),
    makeDomain({
      id: 'scripts',
      label: 'Scripts & Tooling',
      layer: 'tools',
      globs: ['scripts/**'],
      personal_commits_30d: 0,
      total_commits_30d: 0,
      file_count: 6
    }),
    makeDomain({
      id: 'public',
      label: 'Static Assets',
      layer: 'infra',
      globs: ['public/**'],
      personal_commits_30d: 0,
      total_commits_30d: 0,
      file_count: 4
    }),
    makeDomain({
      id: 'legacy-build',
      label: 'Build Packaging',
      layer: 'infra',
      globs: ['build/**'],
      personal_commits_30d: 0,
      total_commits_30d: 0,
      file_count: 3
    })
  ],
  edges: [
    { from: 'orchestrator-ui', to: 'stores', label: 'imports', kind: 'dependency' },
    { from: 'stores', to: 'backend-http', label: 'api', kind: 'data_flow' }
  ]
};

const AGENTS_INDEX: ProjectRepoIndex = {
  project_id: 'proj_agents',
  repo_name: 'agents',
  repo_path: '/Users/dev/agents',
  structural_hash: '998877665544',
  architecture_summary: 'Shared agent skills and workflows',
  source: 'inferred',
  total_files: 48,
  indexed_at: '2026-12-20T12:00:00Z',
  domains: [
    makeDomain({
      id: 'skills-pack',
      label: 'Skills Library',
      layer: 'tools',
      globs: ['skills/**'],
      personal_commits_30d: 8,
      file_count: 24
    }),
    makeDomain({
      id: 'prompts',
      label: 'Prompts',
      layer: 'core',
      globs: ['prompts/**'],
      personal_commits_30d: 2,
      file_count: 12
    })
  ],
  edges: [{ from: 'skills-pack', to: 'prompts', label: 'uses', kind: 'dependency' }]
};

describe('repoDomainNetwork path & tool telemetry helpers', () => {
  test('normalizeRepoRelativePath strips repo root, worktree prefix, and line suffixes', () => {
    expect(
      normalizeRepoRelativePath('/Users/dev/roger/src/lib/stores/app.svelte.ts:42:10', '/Users/dev/roger')
    ).toBe('src/lib/stores/app.svelte.ts');

    expect(
      normalizeRepoRelativePath(
        '/Users/dev/Library/Application Support/Clankers/worktrees/roger/feat-net/backend/src/http/projects.rs#L10-L20',
        '/Users/dev/roger'
      )
    ).toBe('backend/src/http/projects.rs');

    expect(normalizeRepoRelativePath('/etc/hosts', '/Users/dev/roger')).toBeNull();
  });

  test('matchPathToDomain selects the most specific glob boundary', () => {
    const domains = [
      makeDomain({ id: 'src-lib', label: 'Lib', globs: ['src/lib/**'] }),
      makeDomain({ id: 'orch', label: 'Orchestrator UI', globs: ['src/lib/components/orchestrator/**'] })
    ];
    expect(matchPathToDomain(domains, 'src/lib/components/orchestrator/RepoDomainNetwork.svelte')).toBe('orch');
    expect(matchPathToDomain(domains, 'src/lib/api.ts')).toBe('src-lib');
  });

  test('extractPathsFromToolCall and classifyToolCallAction parse reads, edits, and diffs', () => {
    const editCall: ToolCallRecord = {
      id: 'tc1',
      title: 'edit_file',
      kind: 'edit_file',
      status: 'completed',
      input: { Path: '/Users/dev/roger/src/lib/components/orchestrator/Card.svelte' },
      diff: '+++ b/src/lib/components/orchestrator/Card.svelte'
    };
    expect(classifyToolCallAction(editCall)).toBe('edit');
    expect(extractPathsFromToolCall(editCall, '/Users/dev/roger')).toContain(
      'src/lib/components/orchestrator/Card.svelte'
    );

    const readCall: ToolCallRecord = {
      id: 'tc2',
      title: 'read_file src/lib/stores/orchestrator.svelte.ts',
      kind: 'read_file',
      status: 'completed'
    };
    expect(classifyToolCallAction(readCall)).toBe('read');
    expect(extractPathsFromToolCall(readCall, '/Users/dev/roger')).toContain(
      'src/lib/stores/orchestrator.svelte.ts'
    );
  });
});

describe('buildRepoNetworkModel', () => {
  test('enters calm resting mode with 0 active threads and folds dormant domains under Smart Focus', () => {
    const model = buildRepoNetworkModel({
      indexes: [ROGER_INDEX],
      tasks: [],
      liveActivityByTask: {},
      smartFocus: true
    });

    expect(model.mode).toBe('resting');
    expect(model.totalActiveThreads).toBe(0);
    expect(model.frames.length).toBe(1);

    const frame = model.frames[0];
    // Owned (orchestrator-ui, stores, agent-skills) + 1-hop neighbor (backend-http) should be visible;
    // untouched dormant domains (electron, docs, scripts, public, legacy-build) should fold.
    const visibleIds = frame.visibleDomains.map((d) => d.node.id);
    expect(visibleIds).toContain('orchestrator-ui');
    expect(visibleIds).toContain('stores');
    expect(visibleIds).toContain('backend-http');
    expect(frame.dormantDomains.length).toBeGreaterThan(0);

    // Disabling Smart Focus reveals all domains
    const allModel = buildRepoNetworkModel({
      indexes: [ROGER_INDEX],
      tasks: [],
      liveActivityByTask: {},
      smartFocus: false
    });
    expect(allModel.frames[0].dormantDomains.length).toBe(0);
    expect(allModel.frames[0].visibleDomains.length).toBe(ROGER_INDEX.domains.length);
  });

  test('detects parallel overlap risk when two threads edit/touch the same domain boundary', () => {
    const t1 = makeTask({
      id: 't1',
      title: 'Polish Card Deck transitions',
      project_id: 'proj_roger',
      worktree_path: '/tmp/wt/t1'
    });
    const t2 = makeTask({
      id: 't2',
      title: 'Add keyboard nav to Card Deck',
      project_id: 'proj_roger',
      worktree_path: '/tmp/wt/t2'
    });

    const model = buildRepoNetworkModel({
      indexes: [ROGER_INDEX, AGENTS_INDEX],
      tasks: [t1, t2],
      liveActivityByTask: {
        t1: {
          activity: 'Editing OrchestratorCardDeck.svelte',
          toolCalls: [
            {
              id: 'c1',
              title: 'edit_file',
              kind: 'edit_file',
              status: 'completed',
              input: { Path: '/tmp/wt/t1/src/lib/components/orchestrator/OrchestratorCardDeck.svelte' }
            }
          ],
          modifiedFiles: ['src/lib/components/orchestrator/OrchestratorCardDeck.svelte']
        },
        t2: {
          activity: 'Editing OrchestratorPlanDocument.svelte',
          toolCalls: [
            {
              id: 'c2',
              title: 'edit_file',
              kind: 'edit_file',
              status: 'completed',
              input: { Path: '/tmp/wt/t2/src/lib/components/orchestrator/OrchestratorPlanDocument.svelte' }
            }
          ],
          modifiedFiles: ['src/lib/components/orchestrator/OrchestratorPlanDocument.svelte']
        }
      },
      smartFocus: true
    });

    expect(model.mode).toBe('single');
    expect(model.frames.length).toBe(1);
    expect(model.totalOverlapDomains).toBe(1);

    const orchDomain = model.frames[0].visibleDomains.find((d) => d.node.id === 'orchestrator-ui');
    expect(orchDomain).toBeDefined();
    expect(orchDomain?.activity.overlapRisk).toBe(true);
    expect(orchDomain?.activity.overlapTaskIds.sort()).toEqual(['t1', 't2']);
    expect(orchDomain?.activity.stationedTaskIds.sort()).toEqual(['t1', 't2']);
    expect(orchDomain?.activity.edits).toBeGreaterThanOrEqual(4);
    expect(orchDomain?.activity.heat).toBeGreaterThan(0.5);
  });

  test('switches to joint multi-repo mode and surfaces cross-repo bridges when 2+ repos are active', () => {
    const tRoger = makeTask({
      id: 'tc',
      title: 'Update browser skill',
      project_id: 'proj_roger'
    });
    const tAgents = makeTask({
      id: 'ta',
      title: 'Refactor skills catalog',
      project_id: 'proj_agents'
    });

    const model = buildRepoNetworkModel({
      indexes: [ROGER_INDEX, AGENTS_INDEX],
      tasks: [tRoger, tAgents],
      liveActivityByTask: {
        tc: {
          toolCalls: [
            {
              id: 'k1',
              title: 'edit_file .agents/skills/browser/SKILL.md',
              kind: 'edit_file',
              status: 'completed'
            }
          ]
        },
        ta: {
          toolCalls: [
            {
              id: 'k2',
              title: 'edit_file skills/verify/SKILL.md',
              kind: 'edit_file',
              status: 'completed'
            }
          ]
        }
      }
    });

    expect(model.mode).toBe('multi');
    expect(model.frames.length).toBe(2);
    expect(model.bridges.length).toBe(1);
    expect(model.bridges[0].reason).toBe('shared skills');
  });

  test('layoutRepoGraph positions nodes without overlap and emits valid Bezier edge paths', () => {
    const model = buildRepoNetworkModel({
      indexes: [ROGER_INDEX],
      tasks: [],
      liveActivityByTask: {},
      smartFocus: false
    });
    const frame = model.frames[0];
    const layout = layoutRepoGraph(frame.visibleDomains, frame.visibleEdges);

    expect(layout.nodes.length).toBe(ROGER_INDEX.domains.length);
    expect(layout.edges.length).toBe(ROGER_INDEX.edges.length);

    for (let i = 0; i < layout.nodes.length; i++) {
      for (let j = i + 1; j < layout.nodes.length; j++) {
        const a = layout.nodes[i];
        const b = layout.nodes[j];
        const overlapsX = a.x < b.x + b.width && a.x + a.width > b.x;
        const overlapsY = a.y < b.y + b.height && a.y + a.height > b.y;
        expect(overlapsX && overlapsY).toBe(false);
      }
    }

    for (const edge of layout.edges) {
      expect(edge.path.startsWith('M ')).toBe(true);
      expect(edge.path.includes(' C ')).toBe(true);
    }
  });

  test('surfaces newly added integrations/submodules live under their parent domain without node overlap', () => {
    const integrationsDomain = makeDomain({
      id: 'backend-integrations',
      label: 'Backend · Integrations',
      layer: 'api',
      globs: ['backend/src/integrations/**'],
      entry_points: ['backend/src/integrations/mod.rs'],
      submodules: [{ id: 'slack', label: 'Slack', path: 'backend/src/integrations/slack', file_count: 2 }],
      file_count: 4
    });

    const repoWithIntegrations: ProjectRepoIndex = {
      ...ROGER_INDEX,
      domains: [integrationsDomain, ...ROGER_INDEX.domains.slice(0, 4)]
    };

    const task = makeTask({
      id: 't_int',
      title: 'Add GitHub and Jira integrations',
      project_id: 'proj_roger'
    });

    const model = buildRepoNetworkModel({
      indexes: [repoWithIntegrations],
      tasks: [task],
      liveActivityByTask: {
        t_int: {
          activity: 'Writing backend/src/integrations/jira/client.rs',
          toolCalls: [
            {
              id: 'w1',
              title: 'write_file backend/src/integrations/github.rs',
              kind: 'write_file',
              status: 'completed'
            }
          ],
          modifiedFiles: [
            'backend/src/integrations/github.rs',
            'backend/src/integrations/jira/mod.rs',
            'backend/src/integrations/jira/client.rs'
          ],
          addedFiles: [
            'backend/src/integrations/github.rs',
            'backend/src/integrations/jira/mod.rs',
            'backend/src/integrations/jira/client.rs'
          ]
        }
      },
      smartFocus: true
    });

    const frame = model.frames[0];
    const intView = frame.visibleDomains.find((d) => d.node.id === 'backend-integrations');
    expect(intView).toBeDefined();
    expect(intView?.activity.emergingSubmodules.map((e) => e.label)).toEqual(['Jira', 'GitHub']);
    expect(intView?.activity.emergingSubmodules[0].fileCount).toBe(2);
    expect(intView?.activity.emergingSubmodules[1].fileCount).toBe(1);

    // Emerging files surface inline on the node so coordinates remain 100% invariant (no sibling vertical pushing)
    const restingModel = buildRepoNetworkModel({
      indexes: [repoWithIntegrations],
      tasks: [],
      liveActivityByTask: {},
      smartFocus: false
    });
    const restingLayout = layoutRepoGraph(
      restingModel.frames[0].allDomains,
      restingModel.frames[0].index.edges
    );
    const activeLayout = layoutRepoGraph(
      frame.allDomains,
      frame.index.edges,
      { liveTransitions: frame.liveTransitions }
    );

    const restPos = new Map(restingLayout.nodes.map((n) => [n.view.node.id, { x: n.x, y: n.y }]));
    for (const node of activeLayout.nodes) {
      expect({ x: node.x, y: node.y }).toEqual(restPos.get(node.view.node.id)!);
    }
  });

  test('keeps domain coordinates invariant under live tool calls and illuminates synaptic pathways', () => {
    const resting = buildRepoNetworkModel({
      indexes: [ROGER_INDEX],
      tasks: [],
      liveActivityByTask: {},
      smartFocus: true
    });

    const task = makeTask({
      id: 't_flow',
      title: 'Wire neural canvas sync',
      project_id: 'proj_roger'
    });

    const active = buildRepoNetworkModel({
      indexes: [ROGER_INDEX],
      tasks: [task],
      liveActivityByTask: {
        t_flow: {
          activity: 'Editing store sync',
          toolCalls: [
            {
              id: 'tc_1',
              title: 'read_file src/lib/components/orchestrator/RepoDomainNetwork.svelte',
              kind: 'read_file',
              status: 'completed'
            },
            {
              id: 'tc_2',
              title: 'edit_file src/lib/stores/orchestrator.svelte.ts',
              kind: 'edit_file',
              status: 'completed'
            },
            {
              id: 'tc_3',
              title: 'read_file backend/src/http/projects.rs',
              kind: 'read_file',
              status: 'completed'
            },
            {
              id: 'tc_4',
              title: 'read_file .agents/skills/verify/SKILL.md',
              kind: 'read_file',
              status: 'completed'
            }
          ]
        }
      },
      smartFocus: true
    });

    const restLayout = layoutRepoGraph(resting.frames[0].allDomains, resting.frames[0].index.edges);
    const actFrame = active.frames[0];
    const actLayout = layoutRepoGraph(actFrame.allDomains, actFrame.index.edges, {
      liveTransitions: actFrame.liveTransitions
    });

    // Coordinates must be 100% identical regardless of live activity
    expect(actLayout.width).toBe(restLayout.width);
    expect(actLayout.height).toBe(restLayout.height);
    const restCoords = new Map(restLayout.nodes.map((n) => [n.view.node.id, { x: n.x, y: n.y }]));
    for (const n of actLayout.nodes) {
      expect({ x: n.x, y: n.y }).toEqual(restCoords.get(n.view.node.id)!);
    }

    // Static edge orchestrator-ui -> stores should be firing as an edit pathway
    const editSynapse = actLayout.edges.find(
      (e) =>
        !e.transient &&
        ((e.from === 'orchestrator-ui' && e.to === 'stores') ||
          (e.from === 'stores' && e.to === 'orchestrator-ui'))
    );
    expect(editSynapse?.synapseState).toBe('firing');
    expect(editSynapse?.activityKind).toBe('edit');

    // Static edge stores -> backend-http should be firing as a read pathway
    const readSynapse = actLayout.edges.find(
      (e) =>
        !e.transient &&
        ((e.from === 'stores' && e.to === 'backend-http') ||
          (e.from === 'backend-http' && e.to === 'stores'))
    );
    expect(readSynapse?.synapseState).toBe('firing');
    expect(readSynapse?.activityKind).toBe('read');

    // Cross-layer jump backend-http -> agent-skills (no static edge) emits a transient live synapse
    const transientSynapse = actLayout.edges.find(
      (e) => e.transient && e.from === 'backend-http' && e.to === 'agent-skills'
    );
    expect(transientSynapse).toBeDefined();
    expect(transientSynapse?.synapseState).toBe('firing');
  });

  test('layoutUnifiedNetworkCanvas renders frameless single-repo and bridged multi-repo spatial zones', () => {
    const singleModel = buildRepoNetworkModel({
      indexes: [ROGER_INDEX],
      tasks: [],
      liveActivityByTask: {},
      smartFocus: true
    });
    const singleCanvas = layoutUnifiedNetworkCanvas(singleModel.frames, singleModel.bridges);
    expect(singleCanvas.zones.length).toBe(0);
    expect(singleCanvas.nodes.length).toBe(ROGER_INDEX.domains.length);
    expect(singleCanvas.columnLabels.length).toBeGreaterThan(0);

    const multiModel = buildRepoNetworkModel({
      indexes: [ROGER_INDEX, AGENTS_INDEX],
      tasks: [],
      liveActivityByTask: {},
      repoFilter: 'all',
      smartFocus: true
    });
    const multiCanvas = layoutUnifiedNetworkCanvas(multiModel.frames, multiModel.bridges);
    expect(multiCanvas.zones.length).toBe(2);
    expect(multiCanvas.nodes.length).toBe(
      ROGER_INDEX.domains.length + AGENTS_INDEX.domains.length
    );
    expect(multiCanvas.bridges.length).toBe(1);
    expect(multiCanvas.bridges[0].path.startsWith('M ')).toBe(true);

    // Ensure repo zones do not overlap on the unified spatial canvas
    const [z1, z2] = multiCanvas.zones;
    const overlapX = z1.x < z2.x + z2.width && z1.x + z1.width > z2.x;
    const overlapY = z1.y < z2.y + z2.height && z1.y + z1.height > z2.y;
    expect(overlapX && overlapY).toBe(false);
  });

  test('resolveLauncherProjectForRepoFilter syncs specific repo selections and resets Auto/All', () => {
    const known = ['proj_roger', 'proj_agents', 'proj_monorepo'];
    expect(resolveLauncherProjectForRepoFilter('proj_monorepo', known)).toBe('proj_monorepo');
    expect(resolveLauncherProjectForRepoFilter('proj_roger', known)).toBe('proj_roger');
    expect(resolveLauncherProjectForRepoFilter('auto', known)).toBeNull();
    expect(resolveLauncherProjectForRepoFilter('all', known)).toBeNull();
    expect(resolveLauncherProjectForRepoFilter('proj_unknown', known)).toBeNull();
  });
});

describe('Obsidian-style Graph View layout & view mode persistence', () => {
  const DENSE_ROGER_INDEX: ProjectRepoIndex = {
    ...ROGER_INDEX,
    domains: ROGER_INDEX.domains.map((d, idx) => ({
      ...d,
      submodules:
        idx < 5
          ? Array.from({ length: idx === 0 ? 7 : idx === 1 ? 4 : 3 }, (_, s) => ({
              id: `${d.id}-sub-${s}`,
              label: `Sub ${s + 1}`,
              path: `${d.id}/sub-${s}`,
              file_count: 3 + s * 2
            }))
          : []
    })),
    edges: [
      ...ROGER_INDEX.edges,
      { from: 'orchestrator-ui', to: 'backend-http', label: 'ws', kind: 'data_flow' },
      { from: 'backend-http', to: 'agent-skills', label: 'loads', kind: 'dependency' },
      { from: 'electron', to: 'orchestrator-ui', label: 'hosts', kind: 'dependency' },
      { from: 'scripts', to: 'legacy-build', label: 'packs', kind: 'dependency' }
    ]
  };

  test('the canvas setting picks the matching view and keeps board or graph for the network', () => {
    expect(viewModeForCanvasSetting('orbit25', 'graph')).toBe('orbit25');
    expect(viewModeForCanvasSetting('orbit', 'orbit25')).toBe('orbit');
    expect(viewModeForCanvasSetting('network', 'orbit25')).toBe('board');
    expect(viewModeForCanvasSetting('network', 'graph')).toBe('graph');
    expect(knownCanvasMode('orbit25')).toBe('orbit25');
    expect(knownCanvasMode('something-else')).toBe('network');
    expect(knownCanvasMode('orbit25light')).toBe('orbit25light');
    expect(viewModeForCanvasSetting('network', 'orbit25light')).toBe('board');
    expect(isOrbitViewMode('orbit25')).toBe(true);
    expect(isOrbitViewMode('graph')).toBe(false);
  });

  test('loadRepoNetworkViewMode defaults to board and persists board/graph/orbit selections', () => {
    const store = new Map<string, string>();
    const prevStorage = globalThis.localStorage;
    Object.defineProperty(globalThis, 'localStorage', {
      configurable: true,
      value: {
        getItem: (k: string) => store.get(k) ?? null,
        setItem: (k: string, v: string) => {
          store.set(k, v);
        },
        removeItem: (k: string) => {
          store.delete(k);
        }
      }
    });

    try {
      const key = 'test.repoNetworkViewMode';
      expect(loadRepoNetworkViewMode(key)).toBe('board');

      saveRepoNetworkViewMode('graph', key);
      expect(loadRepoNetworkViewMode(key)).toBe('graph');

      saveRepoNetworkViewMode('orbit', key);
      expect(loadRepoNetworkViewMode(key)).toBe('orbit');

      saveRepoNetworkViewMode('orbit25', key);
      expect(loadRepoNetworkViewMode(key)).toBe('orbit25');
      expect(resolveInitialViewMode('network', key)).toBe('orbit25');

      expect(loadOrbitStyle('never-saved')).toBe('orbit');
      saveRepoNetworkViewMode('orbit25light', 'test.orbitStyle');
      expect(loadOrbitStyle('test.orbitStyle')).toBe('orbit25light');
      expect(resolveInitialViewMode('orbit25', 'never-saved')).toBe('orbit25');
      expect(resolveInitialViewMode('network', 'never-saved')).toBe('board');

      saveRepoNetworkViewMode('board', key);
      expect(loadRepoNetworkViewMode(key)).toBe('board');

      store.set(key, 'unexpected-value');
      expect(loadRepoNetworkViewMode(key)).toBe('board');
    } finally {
      Object.defineProperty(globalThis, 'localStorage', {
        configurable: true,
        value: prevStorage
      });
    }
  });

  test('layoutObsidianGraph places large domain hubs and orbital satellites without cluster overlap', () => {
    const model = buildRepoNetworkModel({
      indexes: [DENSE_ROGER_INDEX],
      tasks: [],
      liveActivityByTask: {},
      smartFocus: false
    });
    const frame = model.frames[0];
    const layout = layoutObsidianGraph(frame.allDomains, frame.index.edges);

    expect(layout.hubs.length).toBe(DENSE_ROGER_INDEX.domains.length);
    expect(layout.edges.length).toBe(DENSE_ROGER_INDEX.edges.length);

    // Every pair of domain clusters must remain strictly non-overlapping
    for (let i = 0; i < layout.hubs.length; i++) {
      for (let j = i + 1; j < layout.hubs.length; j++) {
        const a = layout.hubs[i];
        const b = layout.hubs[j];
        const dist = Math.hypot(b.cx - a.cx, b.cy - a.cy);
        expect(dist).toBeGreaterThanOrEqual(a.clusterRadius + b.clusterRadius);
      }
    }

    // Satellites must be smaller than parent hubs, stay outside bottom label window, and have valid spokes
    for (const hub of layout.hubs) {
      expect(hub.hubRadius).toBeGreaterThanOrEqual(25);
      for (const sat of hub.satellites) {
        expect(sat.radius).toBeLessThan(hub.hubRadius * 0.4);
        expect(sat.spokePath.startsWith('M ')).toBe(true);
        expect(sat.spokePath.includes(' L ')).toBe(true);
        // Normalize angle to [0, 360) and confirm it stays strictly outside the bottom label window [32°, 148°]
        const deg = (((sat.angle * 180) / Math.PI) % 360 + 360) % 360;
        expect(deg < 32 || deg > 148).toBe(true);
      }
    }

    // Cross-domain edges must be curved quadratic arcs with finite midpoints
    for (const edge of layout.edges) {
      expect(edge.path.startsWith('M ')).toBe(true);
      expect(edge.path.includes(' Q ')).toBe(true);
      expect(Number.isFinite(edge.labelX)).toBe(true);
      expect(Number.isFinite(edge.labelY)).toBe(true);
    }
  });

  test('layoutObsidianGraph keeps static hub and satellite coordinates invariant under live activity and emerging submodules', () => {
    const restingModel = buildRepoNetworkModel({
      indexes: [DENSE_ROGER_INDEX],
      tasks: [],
      liveActivityByTask: {},
      smartFocus: true
    });

    const task = makeTask({
      id: 't_graph_live',
      title: 'Add Graph View canvas',
      project_id: 'proj_roger'
    });

    const activeModel = buildRepoNetworkModel({
      indexes: [DENSE_ROGER_INDEX],
      tasks: [task],
      liveActivityByTask: {
        t_graph_live: {
          activity: 'Editing Graph View',
          toolCalls: [
            {
              id: 'g1',
              title: 'read_file src/lib/components/orchestrator/RepoDomainNetwork.svelte',
              kind: 'read_file',
              status: 'completed'
            },
            {
              id: 'g2',
              title: 'edit_file src/lib/stores/orchestrator.svelte.ts',
              kind: 'edit_file',
              status: 'completed'
            }
          ],
          addedFiles: ['src/lib/components/orchestrator/GraphLegend.svelte']
        }
      },
      smartFocus: true
    });

    const restLayout = layoutObsidianGraph(
      restingModel.frames[0].allDomains,
      restingModel.frames[0].index.edges
    );
    const actFrame = activeModel.frames[0];
    const actLayout = layoutObsidianGraph(actFrame.allDomains, actFrame.index.edges, {
      liveTransitions: actFrame.liveTransitions
    });

    // Dimensions and static coordinates must remain identical during live activity
    expect(actLayout.width).toBe(restLayout.width);
    expect(actLayout.height).toBe(restLayout.height);

    const restMap = new Map(restLayout.hubs.map((h) => [h.view.node.id, h]));
    for (const hub of actLayout.hubs) {
      const restHub = restMap.get(hub.view.node.id)!;
      expect(hub.cx).toBe(restHub.cx);
      expect(hub.cy).toBe(restHub.cy);
      expect(hub.hubRadius).toBe(restHub.hubRadius);

      const staticActiveSats = hub.satellites.filter((s) => !s.emerging);
      expect(staticActiveSats.length).toBe(restHub.satellites.length);
      for (let i = 0; i < staticActiveSats.length; i++) {
        expect(staticActiveSats[i].cx).toBe(restHub.satellites[i].cx);
        expect(staticActiveSats[i].cy).toBe(restHub.satellites[i].cy);
      }
    }

    // Emerging file surfaces as an emerging satellite on orchestrator-ui
    const orchHub = actLayout.hubs.find((h) => h.view.node.id === 'orchestrator-ui');
    expect(orchHub?.satellites.some((s) => s.emerging && s.label === 'Graph Legend')).toBe(true);

    // Firing edit arc illuminates between orchestrator-ui and stores
    const firingArc = actLayout.edges.find(
      (e) =>
        !e.transient &&
        ((e.from === 'orchestrator-ui' && e.to === 'stores') ||
          (e.from === 'stores' && e.to === 'orchestrator-ui'))
    );
    expect(firingArc?.synapseState).toBe('firing');
    expect(firingArc?.activityKind).toBe('edit');
  });

  test('layoutUnifiedObsidianCanvas supports frameless single-repo and non-overlapping multi-repo zones with curved bridges', () => {
    const singleModel = buildRepoNetworkModel({
      indexes: [DENSE_ROGER_INDEX],
      tasks: [],
      liveActivityByTask: {},
      smartFocus: true
    });
    const singleCanvas = layoutUnifiedObsidianCanvas(singleModel.frames, singleModel.bridges);
    expect(singleCanvas.zones.length).toBe(0);
    expect(singleCanvas.hubs.length).toBe(DENSE_ROGER_INDEX.domains.length);

    const multiModel = buildRepoNetworkModel({
      indexes: [DENSE_ROGER_INDEX, AGENTS_INDEX],
      tasks: [],
      liveActivityByTask: {},
      repoFilter: 'all',
      smartFocus: true
    });
    const multiCanvas = layoutUnifiedObsidianCanvas(multiModel.frames, multiModel.bridges);
    expect(multiCanvas.zones.length).toBe(2);
    expect(multiCanvas.hubs.length).toBe(
      DENSE_ROGER_INDEX.domains.length + AGENTS_INDEX.domains.length
    );
    expect(multiCanvas.bridges.length).toBe(1);
    expect(multiCanvas.bridges[0].path.includes(' Q ')).toBe(true);

    const [z1, z2] = multiCanvas.zones;
    const overlapX = z1.x < z2.x + z2.width && z1.x + z1.width > z2.x;
    const overlapY = z1.y < z2.y + z2.height && z1.y + z1.height > z2.y;
    expect(overlapX && overlapY).toBe(false);
  });

  test('renders monorepo Spatial App Zones with cross-app bridges and supports full-bleed app drill-in', () => {
    const MONOREPO_INDEX: ProjectRepoIndex = {
      project_id: 'proj_mono',
      repo_name: 'monorepo',
      repo_path: '/Users/dev/monorepo',
      structural_hash: 'cafe1234beef',
      architecture_summary: 'Shop modular monorepo',
      source: 'inferred',
      total_files: 1200,
      indexed_at: '2026-12-21T12:00:00Z',
      indexer_version: 2,
      is_monorepo: true,
      apps: [
        {
          id: 'app-backend',
          label: 'Backend',
          root_path: 'apps/backend',
          kind: 'app',
          summary: 'Modular monolith API',
          runtime: 'Hono',
          file_count: 700,
          primary: true
        },
        {
          id: 'app-frontend',
          label: 'Frontend',
          root_path: 'apps/frontend',
          kind: 'app',
          summary: 'Customer web app',
          runtime: 'Next.js',
          file_count: 420,
          primary: true
        },
        {
          id: 'app-packages',
          label: 'Shared Packages',
          root_path: 'packages',
          kind: 'package_group',
          summary: 'Internal libraries',
          runtime: null,
          file_count: 80,
          primary: false
        }
      ],
      app_edges: [
        { from: 'app-frontend', to: 'app-backend', label: 'uses backend', kind: 'dependency' },
        { from: 'app-backend', to: 'app-packages', label: 'uses @repo/shared-types', kind: 'dependency' }
      ],
      domains: [
        makeDomain({
          id: 'be-catalog',
          label: 'Catalog',
          layer: 'core',
          app_id: 'app-backend',
          globs: ['apps/backend/src/catalog/**'],
          file_count: 170
        }),
        makeDomain({
          id: 'be-flows',
          label: 'Flows',
          layer: 'core',
          app_id: 'app-backend',
          globs: ['apps/backend/src/flows/**'],
          file_count: 30
        }),
        makeDomain({
          id: 'fe-catalog',
          label: 'Catalog',
          layer: 'ui',
          app_id: 'app-frontend',
          globs: [
            'apps/frontend/components/catalog/**',
            'apps/frontend/lib/catalog/**'
          ],
          file_count: 90
        }),
        makeDomain({
          id: 'pkg-shared-types',
          label: 'Shared Types',
          layer: 'data',
          app_id: 'app-packages',
          globs: ['packages/shared-types/**'],
          file_count: 44
        })
      ],
      edges: [{ from: 'be-flows', to: 'be-catalog', label: 'imports', kind: 'dependency' }]
    };

    const liveTask = makeTask({
      id: 'task_mono',
      title: 'Fix supplier import retries',
      project_id: 'proj_mono'
    });

    // 1. All Apps mode -> 3 non-overlapping Spatial App Zones + 2 cross-app bridges
    const allAppsModel = buildRepoNetworkModel({
      indexes: [MONOREPO_INDEX],
      tasks: [liveTask],
      liveActivityByTask: {
        task_mono: {
          toolCalls: [
            {
              id: 'tc_tu',
              title: 'edit_file',
              kind: 'edit_file',
              status: 'completed',
              input: {
                Path: '/Users/dev/monorepo/apps/backend/src/catalog/suppliers/import.ts'
              },
              diff: '+++ b/apps/backend/src/catalog/suppliers/import.ts'
            }
          ]
        }
      },
      repoFilter: 'proj_mono',
      appFilter: 'all',
      smartFocus: true
    });

    expect(allAppsModel.frames.length).toBe(1);
    const frame = allAppsModel.frames[0];
    expect(frame.selectedAppId).toBeNull();
    const crView = frame.allDomains.find((d) => d.node.id === 'be-catalog')!;
    expect(crView.appId).toBe('app-backend');
    expect(crView.appLabel).toBe('Backend');
    expect(crView.activity.stationedTaskIds).toContain('task_mono');
    expect(crView.activity.edits).toBe(1);

    const graphCanvas = layoutUnifiedObsidianCanvas(allAppsModel.frames, allAppsModel.bridges);
    expect(graphCanvas.zones.length).toBe(3);
    expect(graphCanvas.zones.every((z) => z.zoneKind === 'app')).toBe(true);
    expect(graphCanvas.zones.find((z) => z.appId === 'app-backend')?.isActive).toBe(true);
    expect(graphCanvas.bridges.length).toBe(2);
    expect(graphCanvas.hubs.length).toBe(4);

    const boardCanvas = layoutUnifiedNetworkCanvas(allAppsModel.frames, allAppsModel.bridges);
    expect(boardCanvas.zones.length).toBe(3);
    expect(boardCanvas.bridges.length).toBe(2);
    expect(boardCanvas.nodes.length).toBe(4);

    // 2. App drill-in mode -> frameless full-bleed showing ONLY Backend's domains
    const backendOnlyModel = buildRepoNetworkModel({
      indexes: [MONOREPO_INDEX],
      tasks: [liveTask],
      liveActivityByTask: {},
      repoFilter: 'proj_mono',
      appFilter: 'app-backend',
      smartFocus: true
    });
    expect(backendOnlyModel.frames[0].selectedAppId).toBe('app-backend');
    expect(backendOnlyModel.frames[0].allDomains.map((d) => d.node.id).sort()).toEqual([
      'be-catalog',
      'be-flows'
    ]);
    const drilledGraph = layoutUnifiedObsidianCanvas(
      backendOnlyModel.frames,
      backendOnlyModel.bridges
    );
    expect(drilledGraph.zones.length).toBe(0);
    expect(drilledGraph.hubs.length).toBe(2);
    expect(drilledGraph.edges.length).toBe(1);
  });

  test('resolveGraphZoomLod maps overview/mid/detail tiers and applies hysteresis across boundaries', () => {
    // Direct classification without previous tier
    expect(resolveGraphZoomLod(0.2)).toBe('overview');
    expect(resolveGraphZoomLod(GRAPH_LOD_OVERVIEW_THRESHOLD - 0.01)).toBe('overview');
    expect(resolveGraphZoomLod(GRAPH_LOD_OVERVIEW_THRESHOLD)).toBe('mid');
    expect(resolveGraphZoomLod(0.85)).toBe('mid');
    expect(resolveGraphZoomLod(GRAPH_LOD_DETAIL_THRESHOLD - 0.01)).toBe('mid');
    expect(resolveGraphZoomLod(GRAPH_LOD_DETAIL_THRESHOLD)).toBe('detail');
    expect(resolveGraphZoomLod(1.6)).toBe('detail');

    // Hysteresis leaving overview (stays overview until >= 0.58)
    expect(resolveGraphZoomLod(GRAPH_LOD_OVERVIEW_THRESHOLD + 0.01, 'overview')).toBe('overview');
    expect(resolveGraphZoomLod(GRAPH_LOD_OVERVIEW_THRESHOLD + GRAPH_LOD_HYSTERESIS - 0.001, 'overview')).toBe('overview');
    expect(resolveGraphZoomLod(GRAPH_LOD_OVERVIEW_THRESHOLD + GRAPH_LOD_HYSTERESIS, 'overview')).toBe('mid');
    expect(resolveGraphZoomLod(1.5, 'overview')).toBe('detail');

    // Hysteresis leaving detail (stays detail until < 1.12)
    expect(resolveGraphZoomLod(GRAPH_LOD_DETAIL_THRESHOLD - 0.01, 'detail')).toBe('detail');
    expect(resolveGraphZoomLod(GRAPH_LOD_DETAIL_THRESHOLD - GRAPH_LOD_HYSTERESIS, 'detail')).toBe('detail');
    expect(resolveGraphZoomLod(GRAPH_LOD_DETAIL_THRESHOLD - GRAPH_LOD_HYSTERESIS - 0.001, 'detail')).toBe('mid');
    expect(resolveGraphZoomLod(0.3, 'detail')).toBe('overview');

    // Mid uses exact thresholds
    expect(resolveGraphZoomLod(GRAPH_LOD_OVERVIEW_THRESHOLD - 0.001, 'mid')).toBe('overview');
    expect(resolveGraphZoomLod(GRAPH_LOD_DETAIL_THRESHOLD, 'mid')).toBe('detail');
  });
});

describe('resolveBoardThreadIsolation', () => {
  test('returns inactive when hoveredTaskId or layout is null', () => {
    const model = buildRepoNetworkModel({
      indexes: [ROGER_INDEX],
      tasks: [makeTask({ id: 't1', title: 'Edit stores' })],
      liveActivityByTask: {
        t1: { modifiedFiles: ['src/lib/stores/app.svelte.ts'] }
      },
      repoFilter: 'proj_roger'
    });
    const layout = layoutUnifiedNetworkCanvas(model.frames, model.bridges);

    const noTask = resolveBoardThreadIsolation(layout, null);
    expect(noTask.active).toBe(false);
    expect(noTask.mode).toBe('none');
    expect(noTask.visibleDomainKeys.size).toBe(0);

    const noLayout = resolveBoardThreadIsolation(null, 't1');
    expect(noLayout.active).toBe(false);
    expect(noLayout.mode).toBe('none');
  });

  test('prefers edited domains over read-only domains for the hovered thread', () => {
    const model = buildRepoNetworkModel({
      indexes: [ROGER_INDEX],
      tasks: [makeTask({ id: 't_edit', title: 'Update store logic' })],
      liveActivityByTask: {
        t_edit: {
          toolCalls: [
            {
              id: 'tc_r1',
              title: 'read_file',
              kind: 'read_file',
              status: 'completed',
              input: { Path: '/Users/dev/roger/src/lib/components/orchestrator/RepoDomainNetwork.svelte' }
            },
            {
              id: 'tc_r2',
              title: 'read_file',
              kind: 'read_file',
              status: 'completed',
              input: { Path: '/Users/dev/roger/backend/src/http/projects.rs' }
            },
            {
              id: 'tc_e1',
              title: 'edit_file',
              kind: 'edit_file',
              status: 'completed',
              input: { Path: '/Users/dev/roger/src/lib/stores/app.svelte.ts' },
              diff: '+++ b/src/lib/stores/app.svelte.ts'
            }
          ]
        }
      },
      repoFilter: 'proj_roger'
    });
    const layout = layoutUnifiedNetworkCanvas(model.frames, model.bridges);
    const iso = resolveBoardThreadIsolation(layout, 't_edit');

    expect(iso.active).toBe(true);
    expect(iso.mode).toBe('edited');
    expect(Array.from(iso.visibleDomainKeys)).toEqual(['proj_roger::stores']);
    expect(Array.from(iso.editedDomainKeys)).toEqual(['proj_roger::stores']);
    expect(iso.visibleNodes.length).toBe(1);
    expect(iso.visibleEdgeIds.size).toBe(0);
    // Only the column containing `stores` remains visible
    const visibleCols = layout.columnLabels.filter((c) => iso.visibleColumnLabelIds.has(c.id));
    expect(visibleCols.length).toBe(1);
    expect(visibleCols[0].domainIds).toContain('proj_roger::stores');
  });

  test('falls back to read/active domains when a thread has no edits yet', () => {
    const model = buildRepoNetworkModel({
      indexes: [ROGER_INDEX],
      tasks: [makeTask({ id: 't_read', title: 'Inspect orchestrator and API' })],
      liveActivityByTask: {
        t_read: {
          toolCalls: [
            {
              id: 'tc_r1',
              title: 'read_file',
              kind: 'read_file',
              status: 'completed',
              input: { Path: '/Users/dev/roger/src/lib/components/orchestrator/RepoDomainNetwork.svelte' }
            },
            {
              id: 'tc_r2',
              title: 'read_file',
              kind: 'read_file',
              status: 'completed',
              input: { Path: '/Users/dev/roger/src/lib/stores/app.svelte.ts' }
            }
          ]
        }
      },
      repoFilter: 'proj_roger'
    });
    const layout = layoutUnifiedNetworkCanvas(model.frames, model.bridges);
    const iso = resolveBoardThreadIsolation(layout, 't_read');

    expect(iso.active).toBe(true);
    expect(iso.mode).toBe('touched_fallback');
    expect(iso.editedDomainKeys.size).toBe(0);
    expect(Array.from(iso.visibleDomainKeys).sort()).toEqual([
      'proj_roger::orchestrator-ui',
      'proj_roger::stores'
    ]);
    // Connecting edge between orchestrator-ui and stores stays visible
    expect(iso.visibleEdgeIds.size).toBeGreaterThanOrEqual(1);
  });

  test('returns inactive with zero matches so the board never blanks out', () => {
    const model = buildRepoNetworkModel({
      indexes: [ROGER_INDEX],
      tasks: [makeTask({ id: 't_other', title: 'Completed or filtered task', status: 'completed' })],
      liveActivityByTask: {},
      repoFilter: 'proj_roger'
    });
    const layout = layoutUnifiedNetworkCanvas(model.frames, model.bridges);
    const iso = resolveBoardThreadIsolation(layout, 't_other');

    expect(iso.active).toBe(false);
    expect(iso.mode).toBe('none');
    expect(iso.visibleNodes.length).toBe(0);
    expect(iso.visibleZoneKeys.size).toBe(0);
  });

  test('filters monorepo app zones, column labels, edges, and cross-app bridges', () => {
    const MONOREPO_INDEX: ProjectRepoIndex = {
      project_id: 'proj_mono',
      repo_name: 'monorepo',
      repo_path: '/Users/dev/monorepo',
      structural_hash: 'mono1234',
      architecture_summary: 'Multi-app monorepo',
      source: 'inferred',
      total_files: 600,
      indexed_at: '2026-12-21T12:00:00Z',
      indexer_version: 2,
      is_monorepo: true,
      apps: [
        {
          id: 'app-backend',
          label: 'Backend',
          root_path: 'apps/backend',
          kind: 'app',
          summary: 'API',
          runtime: 'Hono',
          file_count: 300,
          primary: true
        },
        {
          id: 'app-frontend',
          label: 'Frontend',
          root_path: 'apps/frontend',
          kind: 'app',
          summary: 'Web app',
          runtime: 'Next.js',
          file_count: 220,
          primary: true
        },
        {
          id: 'app-packages',
          label: 'Packages',
          root_path: 'packages',
          kind: 'package_group',
          summary: 'Shared',
          runtime: null,
          file_count: 80,
          primary: false
        }
      ],
      app_edges: [
        { from: 'app-frontend', to: 'app-backend', label: 'uses api', kind: 'dependency' },
        { from: 'app-backend', to: 'app-packages', label: 'uses shared', kind: 'dependency' }
      ],
      domains: [
        makeDomain({
          id: 'be-catalog',
          label: 'Catalog',
          layer: 'core',
          app_id: 'app-backend',
          globs: ['apps/backend/src/catalog/**'],
          file_count: 170
        }),
        makeDomain({
          id: 'be-flows',
          label: 'Flows',
          layer: 'core',
          app_id: 'app-backend',
          globs: ['apps/backend/src/flows/**'],
          file_count: 30
        }),
        makeDomain({
          id: 'fe-ui',
          label: 'UI',
          layer: 'ui',
          app_id: 'app-frontend',
          globs: ['apps/frontend/components/**'],
          file_count: 90
        }),
        makeDomain({
          id: 'pkg-events',
          label: 'Events',
          layer: 'data',
          app_id: 'app-packages',
          globs: ['packages/events/**'],
          file_count: 44
        })
      ],
      edges: [{ from: 'be-flows', to: 'be-catalog', label: 'imports', kind: 'dependency' }]
    };

    const model = buildRepoNetworkModel({
      indexes: [MONOREPO_INDEX],
      tasks: [makeTask({ id: 'task_mono', title: 'Fix retries', project_id: 'proj_mono' })],
      liveActivityByTask: {
        task_mono: {
          modifiedFiles: ['apps/backend/src/catalog/pull.ts']
        }
      },
      repoFilter: 'proj_mono',
      appFilter: 'all'
    });

    const layout = layoutUnifiedNetworkCanvas(model.frames, model.bridges);
    const iso = resolveBoardThreadIsolation(layout, 'task_mono');

    expect(iso.active).toBe(true);
    expect(iso.mode).toBe('edited');
    expect(Array.from(iso.visibleDomainKeys)).toEqual(['proj_mono::be-catalog']);
    expect(Array.from(iso.visibleZoneKeys)).toEqual(['proj_mono::app-backend']);
    expect(iso.visibleCountByZoneKey['proj_mono::app-backend']).toBe(1);
    expect(iso.visibleCountByZoneKey['proj_mono::app-frontend']).toBeUndefined();
    expect(iso.visibleCountByZoneKey['proj_mono::app-packages']).toBeUndefined();
    expect(iso.visibleEdgeIds.size).toBe(0);
    expect(iso.visibleBridgeIds.size).toBe(0);
    expect(
      layout.columnLabels.filter((c) => iso.visibleColumnLabelIds.has(c.id)).every((c) =>
        c.domainIds?.includes('proj_mono::be-catalog')
      )
    ).toBe(true);
  });

  test('keeps edges between visible domains and hides transient edges owned by other threads', () => {
    const model = buildRepoNetworkModel({
      indexes: [ROGER_INDEX],
      tasks: [
        makeTask({ id: 't_main', title: 'Edit UI and stores' }),
        makeTask({ id: 't_other', title: 'Other flow' })
      ],
      liveActivityByTask: {
        t_main: {
          modifiedFiles: [
            'src/lib/components/orchestrator/RepoDomainNetwork.svelte',
            'src/lib/stores/app.svelte.ts'
          ]
        },
        t_other: {
          toolCalls: [
            {
              id: 'tc_o1',
              title: 'read_file',
              kind: 'read_file',
              status: 'completed',
              input: { Path: '/Users/dev/roger/src/lib/components/orchestrator/RepoDomainNetwork.svelte' }
            },
            {
              id: 'tc_o2',
              title: 'read_file',
              kind: 'read_file',
              status: 'completed',
              input: { Path: '/Users/dev/roger/src/lib/stores/app.svelte.ts' }
            }
          ]
        }
      },
      repoFilter: 'proj_roger'
    });

    const layout = layoutUnifiedNetworkCanvas(model.frames, model.bridges);
    // Inject a synthetic transient edge belonging strictly to `t_other` between the two visible nodes
    const foreignTransientId = 'proj_roger:live:foreign';
    layout.edges.push({
      id: foreignTransientId,
      from: 'orchestrator-ui',
      to: 'stores',
      repoId: 'proj_roger',
      label: 'live read flow',
      kind: 'live_flow',
      path: 'M 0 0 L 10 10',
      active: true,
      synapseState: 'firing',
      activityKind: 'read',
      overlapRisk: false,
      taskIds: ['t_other'],
      transient: true
    });

    const iso = resolveBoardThreadIsolation(layout, 't_main');
    expect(iso.active).toBe(true);
    expect(Array.from(iso.visibleDomainKeys).sort()).toEqual([
      'proj_roger::orchestrator-ui',
      'proj_roger::stores'
    ]);
    // Static edge between orchestrator-ui and stores stays visible
    const staticEdge = layout.edges.find(
      (e) => !e.transient && e.from === 'orchestrator-ui' && e.to === 'stores'
    );
    expect(staticEdge).toBeDefined();
    expect(iso.visibleEdgeIds.has(staticEdge!.id)).toBe(true);
    // Edge to hidden `backend-http` is excluded
    const toHidden = layout.edges.find((e) => e.from === 'stores' && e.to === 'backend-http');
    expect(toHidden).toBeDefined();
    expect(iso.visibleEdgeIds.has(toHidden!.id)).toBe(false);
    // Foreign transient edge between visible nodes is excluded
    expect(iso.visibleEdgeIds.has(foreignTransientId)).toBe(false);
  });

  test('isolates a single repo and hides other repo zones and cross-repo bridges in multi-repo mode', () => {
    const model = buildRepoNetworkModel({
      indexes: [ROGER_INDEX, AGENTS_INDEX],
      tasks: [
        makeTask({ id: 't_roger', title: 'Edit skills in roger', project_id: 'proj_roger' }),
        makeTask({ id: 't_agents', title: 'Edit agents skills', project_id: 'proj_agents' })
      ],
      liveActivityByTask: {
        t_roger: { modifiedFiles: ['.agents/skills/verify/SKILL.md'] },
        t_agents: { modifiedFiles: ['skills/foo/SKILL.md'] }
      },
      repoFilter: 'all'
    });

    const layout = layoutUnifiedNetworkCanvas(model.frames, model.bridges);
    expect(layout.zones.length).toBe(2);
    expect(layout.bridges.length).toBeGreaterThanOrEqual(1);

    const iso = resolveBoardThreadIsolation(layout, 't_roger');
    expect(iso.active).toBe(true);
    expect(iso.mode).toBe('edited');
    expect(Array.from(iso.visibleDomainKeys)).toEqual(['proj_roger::agent-skills']);
    expect(Array.from(iso.visibleZoneKeys)).toEqual(['proj_roger::repo']);
    expect(iso.visibleBridgeIds.size).toBe(0);
    expect(
      layout.columnLabels
        .filter((c) => iso.visibleColumnLabelIds.has(c.id))
        .every((c) => c.repoId === 'proj_roger')
    ).toBe(true);
  });
});
