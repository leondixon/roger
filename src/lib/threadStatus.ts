import { hasPendingMergePushError } from './orchestratorReviewMeta';
import { isWaitingOnSubthreads } from './orchestratorSubthreads';
import { isThreadBlocked } from './threadBlocking';
import { formatThreadStatusLabel, resolveThreadStatusTone } from './threadContext';
import type { OrchTask, StatusRefTone } from './types';

/**
 * The one answer to "what is this thread doing". The backend applies the same rule in
 * `status_refs.rs`; `tests/fixtures/threadStatus.json` tests both.
 */
export function describeThreadStatus(task: OrchTask): { label: string; tone: StatusRefTone } {
  if (isThreadBlocked(task)) return { label: 'Blocked', tone: 'muted' };
  if (isWaitingOnSubthreads(task)) return { label: 'Waiting for sub-threads', tone: 'live' };
  // A merged or closed thread that is working again reports that work instead.
  if (task.status === 'completed' && task.merged_at) {
    return hasPendingMergePushError(task)
      ? { label: 'Merged, not pushed', tone: 'warn' }
      : { label: 'Merged', tone: 'done' };
  }
  if (task.status === 'completed' && task.acknowledged_at) {
    return { label: 'Closed', tone: 'muted' };
  }
  return {
    label: formatThreadStatusLabel(
      task.status,
      Boolean(task.merge_queued),
      task.work_stage,
      Boolean(task.conflict_resolution)
    ),
    tone: resolveThreadStatusTone(task.status, 0, Boolean(task.merge_queued))
  };
}
