import type { ResolvedRunTarget, RunTargetSource, TaskTestRun } from './types';

export interface TaskRunEligibilityInput {
  hasRepo: boolean;
  isPushFailedCard: boolean;
  isUntrackedCard: boolean;
  isReadOnlyCard: boolean;
  runTargetCount: number;
}

export interface RunStatusDisplay {
  tone: 'idle' | 'running' | 'success' | 'error';
  label: string;
}

export interface RunStripVisibilityInput {
  confirming: boolean;
  starting: boolean;
  hasActiveRun: boolean;
  hasStartError: boolean;
  hasOtherPills: boolean;
  hasTargets: boolean;
}

export function isTaskRunEligible(input: TaskRunEligibilityInput): boolean {
  return (
    input.hasRepo &&
    !input.isPushFailedCard &&
    !input.isUntrackedCard &&
    (!input.isReadOnlyCard || input.runTargetCount > 0)
  );
}

export function pickPrimaryRunTarget(
  targets: readonly ResolvedRunTarget[]
): ResolvedRunTarget | null {
  return targets[0] ?? null;
}

export function needsRunConfirmation(target: Pick<ResolvedRunTarget, 'trusted'>): boolean {
  return !target.trusted;
}

export function runTargetSourceBadge(source: RunTargetSource): string {
  switch (source) {
    case 'worker':
      return 'Thread';
    case 'project':
      return 'Repo';
    case 'detected':
      return 'Detected';
  }
}

export function runTargetConfirmHeading(source: RunTargetSource): string {
  switch (source) {
    case 'worker':
      return 'Suggested by thread';
    case 'detected':
      return 'Auto-detected from repo';
    case 'project':
      return 'Configured in repo';
  }
}

export function safeRunHttpUrl(rawUrl: string | null | undefined): string | null {
  if (!rawUrl) return null;
  try {
    const parsed = new URL(rawUrl.trim());
    return parsed.protocol === 'http:' || parsed.protocol === 'https:' ? parsed.href : null;
  } catch {
    return null;
  }
}

export function formatRunUrlLabel(rawUrl: string | null | undefined): string | null {
  const safe = safeRunHttpUrl(rawUrl);
  if (!safe) return null;
  try {
    const parsed = new URL(safe);
    return parsed.host || safe;
  } catch {
    return null;
  }
}

export function formatRunStatus(
  run: Pick<TaskTestRun, 'status' | 'exit_code'> | null,
  starting: boolean
): RunStatusDisplay {
  if (starting) return { tone: 'running', label: 'Starting…' };
  if (!run) return { tone: 'idle', label: 'Idle' };
  if (run.status === 'running') return { tone: 'running', label: 'Running' };
  if (run.exit_code === 0) return { tone: 'success', label: 'Exited 0' };
  if (run.exit_code !== null && run.exit_code !== undefined) {
    return { tone: 'error', label: `Exited ${run.exit_code}` };
  }
  return { tone: 'error', label: 'Stopped' };
}

export function formatShortRunCwd(
  cwd: string | null | undefined,
  cwdRel?: string | null
): string {
  const rel = cwdRel?.trim();
  if (rel) return rel;
  if (!cwd) return '';
  const parts = cwd.split(/[\\/]+/).filter(Boolean);
  if (parts.length <= 2) return cwd;
  return parts.slice(-2).join('/');
}

export function buildTaskRunCacheKey(
  task: { id: string; updated_at: string; worktree_path?: string | null },
  projectUpdatedAt?: string | null
): string {
  return `${task.id}|${task.updated_at}|${task.worktree_path ?? ''}|${projectUpdatedAt ?? ''}`;
}

export function shouldShowRunStripBelowBar(input: RunStripVisibilityInput): boolean {
  return (
    input.confirming ||
    input.starting ||
    input.hasActiveRun ||
    input.hasStartError ||
    (!input.hasOtherPills && input.hasTargets)
  );
}
