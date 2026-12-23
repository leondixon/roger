import type { OrchTask } from './types';

export const RESUME_TOAST_SETTLE_MS = 1500;
export const RESUME_ANNOUNCED_STORAGE_KEY = 'roger.orchestrator.lastAnnouncedResume';

type ResumableTask = Pick<OrchTask, 'status' | 'auto_resumed_at'>;

export function isResumedAfterRestart(task: ResumableTask): boolean {
  return Boolean(task.auto_resumed_at) && (task.status === 'running' || task.status === 'needs_approval');
}

/** Every thread resumed by the same restart shares one timestamp. */
export function latestRestartResume(tasks: ResumableTask[]): { at: string; count: number } | null {
  const times = tasks.filter(isResumedAfterRestart).map((t) => t.auto_resumed_at as string);
  if (times.length === 0) return null;
  const at = times.reduce((a, b) => (Date.parse(b) > Date.parse(a) ? b : a));
  return { at, count: times.filter((t) => t === at).length };
}

export function formatRestartResumeToast(count: number): string {
  return `Resumed ${count} ${count === 1 ? 'thread' : 'threads'} after a restart`;
}
