import type { OrchSuggestedAction, OrchTask } from './types';

type AssignmentFields = Pick<OrchTask, 'work_key' | 'status' | 'merged_at' | 'acknowledged_at'>;

/** Threads Roger started to fix its own errors, marked only by their work key. */
export function isAutoFixTask(task: Pick<OrchTask, 'work_key'> | null | undefined): boolean {
  return Boolean(task?.work_key?.startsWith('autofix/'));
}

/** Mirrors the backend rule: an item is held until its thread is merged, accepted, or cancelled. */
export function holdsAssignment(task: AssignmentFields): boolean {
  return Boolean(
    task.work_key && task.status !== 'cancelled' && !task.merged_at && !task.acknowledged_at
  );
}

/** Next steps without a Linear issue are keyed by their source thread and action. */
export function assignmentKey(sourceTaskId: string, action: OrchSuggestedAction): string {
  return action.work_key ?? `${sourceTaskId}/${action.id}`;
}

export function findAssignmentHolder<T extends AssignmentFields>(
  tasks: readonly T[],
  key: string
): T | null {
  return tasks.find((t) => t.work_key === key && holdsAssignment(t)) ?? null;
}

/** Issue key to show on a thread's cards, or null when it holds a next step with no issue. */
export function assignedIssueKey(task: Pick<OrchTask, 'work_key'> | null | undefined): string | null {
  const key = task?.work_key;
  return key && !key.includes('/') ? key : null;
}

type TicketFields = Pick<OrchTask, 'work_key' | 'ticket_number'> & { project_id?: string | null };
type TitledTicketFields = TicketFields & Pick<OrchTask, 'title'>;

export function internalTicketId(
  task: (Pick<OrchTask, 'ticket_number'> & { project_id?: string | null }) | null | undefined,
  prefixByProjectId?: ReadonlyMap<string, string>
): string | null {
  if (!task?.ticket_number) return null;
  const prefix = (task.project_id && prefixByProjectId?.get(task.project_id)) || 'R';
  return `${prefix}-${task.ticket_number}`;
}

export function threadTicketId(
  task: TicketFields | null | undefined,
  prefixByProjectId?: ReadonlyMap<string, string>
): string | null {
  return assignedIssueKey(task) ?? internalTicketId(task, prefixByProjectId);
}

export function secondaryTicketId(
  task: TicketFields,
  prefixByProjectId?: ReadonlyMap<string, string>
): string | null {
  return assignedIssueKey(task) ? internalTicketId(task, prefixByProjectId) : null;
}

export function threadDisplayTitle(
  task: TitledTicketFields,
  prefixByProjectId?: ReadonlyMap<string, string>
): string {
  const id = threadTicketId(task, prefixByProjectId);
  if (!id) return task.title;
  const escaped = id.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const prefix = new RegExp(`^(?:Plan\\s+)?${escaped}(?:\\s*[:\\-–—]\\s*|\\s+)`);
  return task.title.replace(prefix, '').trim() || task.title;
}

export function threadLabel(
  task: TitledTicketFields,
  prefixByProjectId?: ReadonlyMap<string, string>
): string {
  const id = threadTicketId(task, prefixByProjectId);
  return id ? `${id}: ${threadDisplayTitle(task, prefixByProjectId)}` : task.title;
}
