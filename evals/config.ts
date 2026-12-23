import path from 'node:path';
import type { AgentSpec, ContestantId, JudgeId } from './types';

export const REPO_ROOT = path.resolve(import.meta.dir, '..');
export const DATA_DIR = path.join(import.meta.dir, '.data');
export const REPORT_PATH = path.join(import.meta.dir, 'RESULTS.md');

export const CONTESTANTS: Record<ContestantId, { label: string; spec: AgentSpec; trials: number }> = {
  helium: { label: 'Helium High', spec: { cli: 'agy', model: 'gemini-helium-high' }, trials: 10 },
  sonnet: { label: 'Sonnet 5.6 High', spec: { cli: 'claude', model: 'claude-sonnet-5-6', effort: 'high' }, trials: 10 },
  opus: { label: 'Opus 5.6 High', spec: { cli: 'claude', model: 'claude-opus-5-6', effort: 'high' }, trials: 3 }
};

export const JUDGES: Record<JudgeId, { label: string; spec: AgentSpec; concurrency: number }> = {
  neon: { label: 'Neon High', spec: { cli: 'agy', model: 'gemini-4-neon-high' }, concurrency: 6 },
  opus: { label: 'Opus 5.6 High', spec: { cli: 'claude', model: 'claude-opus-5-6', effort: 'high' }, concurrency: 4 }
};

export const MAX_CODING_RUNS = 6;
export const MAX_RUST_RUNS = 2;
export const CODING_TIMEOUT_MS = 25 * 60_000;
export const JUDGE_TIMEOUT_MS = 6 * 60_000;
export const SEED = 20261223;
export const GOOD_ENOUGH = { passRate: 0.9, medianScore: 4 };
