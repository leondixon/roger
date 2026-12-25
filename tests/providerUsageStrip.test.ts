import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, beforeEach, describe, expect, test } from 'bun:test';
import type { AntigravityUsageResponse, IntegrationsStatusResponse, OrchTask } from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'provider-usage-strip-'));
let app: typeof import('./fixtures/orchestratorView');

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/orchestratorView.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  globalThis.fetch = (async () => Response.json({ error: 'offline' }, { status: 503 })) as any;
  app = await import(join(outdir, 'orchestratorView.js'));
}, 60_000);

afterAll(async () => {
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    app.flushSync();
  }
}

function futureIso(msFromNow: number): string {
  return new Date(Date.now() + msFromNow).toISOString();
}

function makeRunningTask(): OrchTask {
  const now = new Date().toISOString();
  return {
    id: 'task-1',
    title: 'Active thread',
    goal: 'Check usage strip',
    status: 'running',
    project_id: null,
    branch: null,
    worktree_path: null,
    agent_id: 'claude',
    model: 'claude-sonnet',
    latest_summary: '',
    current_activity: 'Working',
    error: null,
    created_at: now,
    updated_at: now
  };
}

function makeIntegrations(claudeAvailable: boolean, agyAvailable: boolean): IntegrationsStatusResponse {
  return {
    claude_code: {
      id: 'claude_code',
      name: 'Claude Code',
      available: claudeAvailable,
      active_transport: claudeAvailable ? 'acp' : 'none',
      version: claudeAvailable ? '1.0.0' : null,
      detail: claudeAvailable ? 'Connected' : 'Not signed in',
      binary_path: claudeAvailable ? '/usr/local/bin/claude' : null
    },
    antigravity: {
      id: 'antigravity',
      name: 'Antigravity',
      available: agyAvailable,
      active_transport: agyAvailable ? 'acp' : 'none',
      version: agyAvailable ? '1.0.0' : null,
      detail: agyAvailable ? 'Connected' : 'Not signed in',
      binary_path: agyAvailable ? '/usr/local/bin/agy' : null
    }
  };
}

function makeClaudeUsage(): AntigravityUsageResponse {
  return {
    available: true,
    description: 'Claude Code subscription limits',
    fetched_at: new Date().toISOString(),
    error: null,
    groups: [
      {
        name: 'Claude',
        description: null,
        buckets: [
          {
            id: 'claude-5h',
            name: '5-hour limit',
            window: '5h',
            remaining_fraction: 0.18,
            remaining_pct: 18,
            used_pct: 82,
            reset_time: futureIso(2 * 3_600_000),
            description: null
          },
          {
            id: 'claude-weekly',
            name: 'Weekly limit',
            window: 'weekly',
            remaining_fraction: 0.74,
            remaining_pct: 74,
            used_pct: 26,
            reset_time: futureIso(4 * 86_400_000),
            description: null
          }
        ]
      }
    ]
  };
}

function makeAgyUsage(): AntigravityUsageResponse {
  return {
    available: true,
    description: null,
    fetched_at: new Date().toISOString(),
    error: null,
    groups: [
      {
        name: 'Gemini Models',
        description: null,
        buckets: [
          {
            id: 'gemini-5h',
            name: '5-hour limit',
            window: '5h',
            remaining_fraction: 0.94,
            remaining_pct: 94,
            used_pct: 6,
            reset_time: futureIso(3 * 3_600_000),
            description: null
          }
        ]
      },
      {
        name: 'Claude and GPT models',
        description: null,
        buckets: [
          {
            id: '3p-weekly',
            name: 'Weekly limit',
            window: 'weekly',
            remaining_fraction: 0.65,
            remaining_pct: 65,
            used_pct: 35,
            reset_time: futureIso(3 * 86_400_000),
            description: null
          }
        ]
      }
    ]
  };
}

describe('ProviderUsageStrip inside OrchestratorView', () => {
  let view: Record<string, any> | null = null;

  beforeEach(async () => {
    if (view) {
      await app.unmount(view);
      view = null;
    }
    const { store, orchestratorStore, api } = app;
    document.body.innerHTML = '';
    api.listProjectRepoIndexes = async () => ({ indexes: [] });
    api.getClaudeUsage = async () => makeClaudeUsage();
    api.getAntigravityUsage = async () => makeAgyUsage();
    store.projects = [];
    store.ready = true;
    store.integrations = makeIntegrations(true, true);
    store.claudeUsage = makeClaudeUsage();
    store.claudeUsageLoading = false;
    store.claudeUsageError = null;
    store.antigravityUsage = makeAgyUsage();
    store.antigravityUsageLoading = false;
    store.usageError = null;
    orchestratorStore.tasks = [makeRunningTask()];
    orchestratorStore.loaded = false;
    orchestratorStore.loading = false;
    orchestratorStore.threadsDockCollapsed = false;
    orchestratorStore.threadsDockView = 'recent';
  });

  afterAll(async () => {
    if (view) await app.unmount(view);
  });

  test('renders Usage section directly above dock-head with 5h and weekly splits on both chips', async () => {
    view = app.mount(app.OrchestratorView, {
      target: document.body,
      props: { anchorToasts: false } as any
    });
    await settle();

    const dock = document.body.querySelector('aside.threads-dock');
    expect(dock).not.toBeNull();
    const usageSection = dock?.querySelector('section.dock-usage-section');
    const perfSection = dock?.querySelector('section.dock-perf-section');
    const dockHead = dock?.querySelector('header.dock-head');
    expect(usageSection).not.toBeNull();
    expect(perfSection).not.toBeNull();
    expect(dockHead).not.toBeNull();
    expect(usageSection?.nextElementSibling).toBe(perfSection);
    expect(perfSection?.nextElementSibling).toBe(dockHead);

    const chips = [...(usageSection?.querySelectorAll('button.usage-chip') ?? [])];
    expect(chips).toHaveLength(2);
    expect(chips[0].getAttribute('aria-label')).toBe('Claude usage: 5h 18% left, weekly 74% left');
    expect(chips[1].getAttribute('aria-label')).toBe('Antigravity usage: 5h 94% left, weekly 65% left');

    const claudeSplits = [...chips[0].querySelectorAll('.usage-split')];
    expect(claudeSplits.map((s) => s.getAttribute('data-window'))).toEqual(['5h', 'weekly']);
    expect(claudeSplits[0].textContent).toContain('5h');
    expect(claudeSplits[0].textContent).toContain('18%');
    expect(claudeSplits[0].querySelector('.usage-chip-val')?.classList.contains('warning')).toBe(true);
    expect(claudeSplits[0].querySelector<HTMLElement>('.usage-fill')?.classList.contains('warning')).toBe(true);
    expect(claudeSplits[0].querySelector<HTMLElement>('.usage-fill')?.style.width).toBe('18%');
    expect(claudeSplits[1].textContent).toContain('weekly');
    expect(claudeSplits[1].textContent).toContain('74%');
    expect(claudeSplits[1].querySelector('.usage-chip-val')?.classList.contains('ok')).toBe(true);
    expect(claudeSplits[1].querySelector<HTMLElement>('.usage-fill')?.style.width).toBe('74%');
    expect(claudeSplits[0].querySelector<HTMLElement>('.usage-pace-marker')).not.toBeNull();
    expect(claudeSplits[0].querySelector<HTMLElement>('.usage-pace-marker')?.classList.contains('over')).toBe(true);
    expect(claudeSplits[0].querySelector<HTMLElement>('.usage-pace-gap')).not.toBeNull();
    expect(claudeSplits[0].getAttribute('title')).toContain('over pace');
    expect(claudeSplits[1].querySelector<HTMLElement>('.usage-pace-marker')).not.toBeNull();
    expect(claudeSplits[1].querySelector<HTMLElement>('.usage-pace-marker')?.classList.contains('over')).toBe(false);
    expect(claudeSplits[1].querySelector<HTMLElement>('.usage-pace-gap')).toBeNull();
    expect(claudeSplits[1].getAttribute('title')).toContain('under pace');

    const agySplits = [...chips[1].querySelectorAll('.usage-split')];
    expect(agySplits.map((s) => s.getAttribute('data-window'))).toEqual(['5h', 'weekly']);
    expect(agySplits[0].textContent).toContain('94%');
    expect(agySplits[0].querySelector<HTMLElement>('.usage-fill')?.style.width).toBe('94%');
    expect(agySplits[0].querySelector<HTMLElement>('.usage-pace-marker')).not.toBeNull();
    expect(agySplits[1].textContent).toContain('65%');
    expect(agySplits[1].querySelector<HTMLElement>('.usage-fill')?.style.width).toBe('65%');
    expect(agySplits[1].querySelector<HTMLElement>('.usage-pace-marker')).not.toBeNull();
  });

  test('applies warning and danger tones independently per split on the same chip', async () => {
    app.store.claudeUsage = {
      available: true,
      description: 'Claude Code subscription limits',
      fetched_at: new Date().toISOString(),
      error: null,
      groups: [
        {
          name: 'Claude',
          description: null,
          buckets: [
            {
              id: 'claude-5h',
              name: '5-hour limit',
              window: '5h',
              remaining_fraction: 0.08,
              remaining_pct: 8,
              used_pct: 92,
              reset_time: futureIso(30 * 60_000),
              description: null
            },
            {
              id: 'claude-weekly',
              name: 'Weekly limit',
              window: 'weekly',
              remaining_fraction: 0.22,
              remaining_pct: 22,
              used_pct: 78,
              reset_time: futureIso(3 * 86_400_000),
              description: null
            }
          ]
        }
      ]
    };

    view = app.mount(app.OrchestratorView, {
      target: document.body,
      props: { anchorToasts: false } as any
    });
    await settle();

    const claudeChip = document.body.querySelector('section.dock-usage-section button.usage-chip');
    const splits = [...(claudeChip?.querySelectorAll('.usage-split') ?? [])];
    expect(splits).toHaveLength(2);
    expect(splits[0].querySelector('.usage-chip-val')?.classList.contains('danger')).toBe(true);
    expect(splits[0].querySelector('.usage-fill')?.classList.contains('danger')).toBe(true);
    expect(splits[1].querySelector('.usage-chip-val')?.classList.contains('warning')).toBe(true);
    expect(splits[1].querySelector('.usage-fill')?.classList.contains('warning')).toBe(true);
  });

  test('shows 100% 5h row when weekly is present without an active 5h bucket', async () => {
    app.store.claudeUsage = {
      available: true,
      description: 'Claude Code subscription limits',
      fetched_at: new Date().toISOString(),
      error: null,
      groups: [
        {
          name: 'Claude',
          description: null,
          buckets: [
            {
              id: 'claude-5h',
              name: '5-hour limit',
              window: '5h',
              remaining_fraction: 0.12,
              remaining_pct: 12,
              used_pct: 88,
              reset_time: futureIso(-60_000),
              description: null
            },
            {
              id: 'claude-weekly',
              name: 'Weekly limit',
              window: 'weekly',
              remaining_fraction: 0.52,
              remaining_pct: 52,
              used_pct: 48,
              reset_time: futureIso(4 * 86_400_000),
              description: null
            }
          ]
        }
      ]
    };
    app.store.antigravityUsage = {
      available: true,
      description: null,
      fetched_at: new Date().toISOString(),
      error: null,
      groups: [
        {
          name: 'Claude and GPT models',
          description: null,
          buckets: [
            {
              id: '3p-weekly',
              name: 'Weekly limit',
              window: 'weekly',
              remaining_fraction: 0.65,
              remaining_pct: 65,
              used_pct: 35,
              reset_time: futureIso(3 * 86_400_000),
              description: null
            }
          ]
        }
      ]
    };

    view = app.mount(app.OrchestratorView, {
      target: document.body,
      props: { anchorToasts: false } as any
    });
    await settle();

    const chips = [...document.body.querySelectorAll('section.dock-usage-section button.usage-chip')];
    expect(chips).toHaveLength(2);
    const claudeSplits = [...chips[0].querySelectorAll('.usage-split')];
    expect(claudeSplits.map((s) => s.getAttribute('data-window'))).toEqual(['5h', 'weekly']);
    expect(claudeSplits[0].textContent).toContain('100%');
    expect(claudeSplits[0].querySelector('.usage-chip-val')?.classList.contains('ok')).toBe(true);
    expect(claudeSplits[0].querySelector<HTMLElement>('.usage-fill')?.style.width).toBe('100%');
    expect(claudeSplits[0].querySelector<HTMLElement>('.usage-pace-marker')).toBeNull();
    expect(claudeSplits[0].querySelector<HTMLElement>('.usage-pace-gap')).toBeNull();
    expect(claudeSplits[1].querySelector<HTMLElement>('.usage-pace-marker')).not.toBeNull();
    expect(chips[0].getAttribute('aria-label')).toBe('Claude usage: 5h 100% left, weekly 52% left');

    const agySplits = [...chips[1].querySelectorAll('.usage-split')];
    expect(agySplits.map((s) => s.getAttribute('data-window'))).toEqual(['5h', 'weekly']);
    expect(agySplits[0].textContent).toContain('100%');
    expect(agySplits[0].querySelector('.usage-chip-val')?.classList.contains('ok')).toBe(true);
    expect(agySplits[0].querySelector<HTMLElement>('.usage-fill')?.style.width).toBe('100%');
    expect(agySplits[0].querySelector<HTMLElement>('.usage-pace-marker')).toBeNull();
    expect(agySplits[1].querySelector<HTMLElement>('.usage-pace-marker')).not.toBeNull();
    expect(chips[1].getAttribute('aria-label')).toBe('Antigravity usage: 5h 100% left, weekly 65% left');
  });

  test('renders only 5h when a provider has live 5h data without weekly', async () => {
    app.store.claudeUsage = {
      available: true,
      description: 'Claude Code subscription limits',
      fetched_at: new Date().toISOString(),
      error: null,
      groups: [
        {
          name: 'Claude',
          description: null,
          buckets: [
            {
              id: 'claude-5h',
              name: '5-hour limit',
              window: '5h',
              remaining_fraction: 0.77,
              remaining_pct: 77,
              used_pct: 23,
              reset_time: futureIso(2 * 3_600_000),
              description: null
            }
          ]
        }
      ]
    };
    app.store.antigravityUsage = null;
    app.store.integrations = makeIntegrations(true, false);

    view = app.mount(app.OrchestratorView, {
      target: document.body,
      props: { anchorToasts: false } as any
    });
    await settle();

    const chips = [...document.body.querySelectorAll('section.dock-usage-section button.usage-chip')];
    expect(chips).toHaveLength(1);
    const claudeSplits = [...chips[0].querySelectorAll('.usage-split')];
    expect(claudeSplits.map((s) => s.getAttribute('data-window'))).toEqual(['5h']);
    expect(chips[0].getAttribute('aria-label')).toBe('Claude usage: 5h 77% left');
  });

  test('hides unconfigured provider and shows muted dash for connected unsynced provider', async () => {
    app.store.integrations = makeIntegrations(true, false);
    app.store.claudeUsage = {
      available: false,
      description: 'Send a message with Claude to sync live usage.',
      groups: [],
      fetched_at: new Date().toISOString(),
      error: null
    };
    app.store.antigravityUsage = null;

    view = app.mount(app.OrchestratorView, {
      target: document.body,
      props: { anchorToasts: false } as any
    });
    await settle();

    const chips = [...document.body.querySelectorAll('section.dock-usage-section button.usage-chip')];
    expect(chips).toHaveLength(1);
    expect(chips[0].textContent).toContain('Claude');
    expect(chips[0].textContent).toContain('—');
  });

  test('opens popover with all buckets and refreshes with aria-disabled preserving focus', async () => {
    const refreshCalls: boolean[] = [];
    const deferred = Promise.withResolvers<AntigravityUsageResponse>();
    app.api.getClaudeUsage = (refresh = false) => {
      refreshCalls.push(refresh);
      return deferred.promise;
    };

    view = app.mount(app.OrchestratorView, {
      target: document.body,
      props: { anchorToasts: false } as any
    });
    await settle();

    const claudeChip = document.body.querySelector<HTMLButtonElement>(
      'section.dock-usage-section button.usage-chip'
    );
    expect(claudeChip).not.toBeNull();
    claudeChip?.click();
    await settle();

    const popover = document.body.querySelector<HTMLDivElement>('[role="dialog"][aria-label="Claude usage"]');
    expect(popover).not.toBeNull();
    expect(popover?.textContent).toContain('5-hour limit');
    expect(popover?.textContent).toContain('Weekly limit');
    expect(popover?.textContent).toContain('18% left');
    expect(popover?.textContent).toContain('74% left');
    expect(popover?.textContent).toContain('Resets in');
    expect(popover?.textContent).toContain('Expected');
    expect(popover?.querySelectorAll('.usage-pace-marker')).toHaveLength(2);

    const refreshBtn = popover?.querySelector<HTMLButtonElement>('button.usage-pop-refresh');
    expect(refreshBtn).not.toBeNull();
    refreshBtn?.focus();
    refreshBtn?.click();
    await settle();

    expect(refreshCalls).toEqual([true]);
    expect(refreshBtn?.hasAttribute('disabled')).toBe(false);
    expect(refreshBtn?.getAttribute('aria-disabled')).toBe('true');

    deferred.resolve(makeClaudeUsage());
    await settle();
    expect(refreshBtn?.getAttribute('aria-disabled')).toBeNull();
  });

  test('does not render any usage strip when the Threads dock is collapsed', async () => {
    app.orchestratorStore.threadsDockCollapsed = true;
    view = app.mount(app.OrchestratorView, {
      target: document.body,
      props: { anchorToasts: false } as any
    });
    await settle();

    expect(document.body.querySelector('aside.threads-dock')).toBeNull();
    expect(document.body.querySelector('button.threads-pill')).not.toBeNull();
    expect(document.body.querySelector('section.dock-usage-section')).toBeNull();
  });
});
