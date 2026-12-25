import type { Component } from 'svelte';
import type { api as apiClient } from '../lib/api';
import type { wsClient } from '../lib/ws';
import type { store as appStore } from '../lib/stores/app.svelte';
import type { orchestratorStore } from '../lib/stores/orchestrator.svelte';
import type { linearPaneStore } from '../lib/stores/linearPane.svelte';
import type { slackThreadsStore } from '../lib/stores/slackThreads.svelte';
import type {
  OrchArtifact,
  OrchDecision,
  OrchTask,
  OrchTaskStatus,
  Project
} from '../lib/types';

export type WorkbenchNeed = 'store' | 'orchestrator' | 'linear' | 'slack';
export type WorkbenchTheme = 'dark' | 'light';
export type WorkbenchAccent = 'Indigo' | 'Blue' | 'Graphite' | 'Amber';

export const WORKBENCH_ACCENTS: readonly WorkbenchAccent[] = [
  'Indigo',
  'Blue',
  'Graphite',
  'Amber'
];

export interface WorkbenchMeta {
  title: string;
  category?: string;
  description?: string;
  variants: readonly string[];
  needs?: readonly WorkbenchNeed[];
  width?: number;
  padding?: number;
}

export interface WorkbenchLogEntry {
  id: number;
  ts: number;
  kind: 'api' | 'ws' | 'action' | 'system';
  summary: string;
  detail?: unknown;
  status?: number | null;
  durationMs?: number;
}

export interface SandboxDecisionMatch {
  decision: OrchDecision;
  task: OrchTask;
  artifacts: OrchArtifact[];
}

export interface SandboxReviewMatch {
  task: OrchTask;
  artifacts: OrchArtifact[];
}

export interface SandboxContext {
  readonly store: typeof appStore;
  readonly orchestrator: typeof orchestratorStore;
  readonly linear: typeof linearPaneStore;
  readonly slack: typeof slackThreadsStore;
  readonly api: typeof apiClient;
  readonly ws: typeof wsClient;
  readonly ready: boolean;
  readonly revision: number;
  project(): Project | undefined;
  tasks(): OrchTask[];
  taskByStatus(status: OrchTaskStatus): OrchTask | undefined;
  taskByTitle(substr: string): OrchTask | undefined;
  decisionByKind(kind: 'plan' | 'decision'): SandboxDecisionMatch | undefined;
  reviewTask(): SandboxReviewMatch | undefined;
  artifactsFor(taskId: string): OrchArtifact[];
  logAction(name: string, detail?: unknown): void;
  reseed(): Promise<void>;
}

export interface WorkbenchStoryProps {
  variant: string;
  sandbox: SandboxContext;
}

export interface WorkbenchStoryModule {
  default: Component<WorkbenchStoryProps>;
  meta: WorkbenchMeta;
}

export interface WorkbenchStoryEntry {
  id: string;
  path: string;
  slug: string;
  category: string;
  name: string;
  load: () => Promise<WorkbenchStoryModule>;
}

export interface WorkbenchUrlState {
  story: string | null;
  variant: string | null;
  isolated: boolean;
  theme: WorkbenchTheme | null;
  accent: WorkbenchAccent | null;
  width: number | null;
}

function parseWidth(raw: string | null): number | null {
  if (!raw) return null;
  if (raw === 'fluid' || raw === 'auto') return null;
  const n = Number(raw);
  if (!Number.isFinite(n) || n < 240 || n > 2400) return null;
  return Math.round(n);
}

function parseTheme(raw: string | null): WorkbenchTheme | null {
  return raw === 'dark' || raw === 'light' ? raw : null;
}

function parseAccent(raw: string | null): WorkbenchAccent | null {
  if (!raw) return null;
  const match = WORKBENCH_ACCENTS.find((a) => a.toLowerCase() === raw.toLowerCase());
  return match ?? null;
}

export function parseWorkbenchUrl(search: string, hash: string): WorkbenchUrlState {
  const qs = new URLSearchParams(search.startsWith('?') ? search.slice(1) : search);
  const hs = new URLSearchParams(hash.startsWith('#') ? hash.slice(1) : hash);
  const pick = (key: string) => qs.get(key) ?? hs.get(key);
  const isolatedRaw = pick('isolated');
  return {
    story: pick('story') || null,
    variant: pick('variant') || null,
    isolated: isolatedRaw === '1' || isolatedRaw === 'true',
    theme: parseTheme(pick('theme')),
    accent: parseAccent(pick('accent')),
    width: parseWidth(pick('width'))
  };
}

export function buildWorkbenchUrl(state: Partial<WorkbenchUrlState>): string {
  const params = new URLSearchParams();
  if (state.isolated) params.set('isolated', '1');
  if (state.story) params.set('story', state.story);
  if (state.variant) params.set('variant', state.variant);
  if (state.theme) params.set('theme', state.theme);
  if (state.accent) params.set('accent', state.accent);
  if (typeof state.width === 'number' && Number.isFinite(state.width)) {
    params.set('width', String(Math.round(state.width)));
  }
  const encoded = params.toString();
  if (state.isolated) {
    return encoded ? `/workbench.html?${encoded}` : '/workbench.html?isolated=1';
  }
  return encoded ? `/workbench.html#${encoded}` : '/workbench.html';
}
