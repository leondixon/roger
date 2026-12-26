import { isThreadBlocked } from './threadBlocking';
import type { OrchArtifact, OrchTask } from './types';

export type SubthreadState = 'ready' | 'updating' | 'asking' | 'stopped' | 'failed';

/** why: Paused only because its sub-threads are still going, so it reads as Working. On hold wins. */
export function isWaitingOnSubthreads(
  task: Pick<OrchTask, 'status' | 'unfinished_subthreads' | 'waits_held' | 'blocked_by'>
): boolean {
  return (
    task.status === 'paused' &&
    (task.unfinished_subthreads ?? 0) > 0 &&
    !task.waits_held &&
    !isThreadBlocked(task)
  );
}

export function parentOf(
  task: Pick<OrchTask, 'parent_task_id'> | null | undefined,
  taskById: Readonly<Record<string, OrchTask>>
): OrchTask | null {
  return task?.parent_task_id ? (taskById[task.parent_task_id] ?? null) : null;
}

// why: A mixed team's lead merges its writers' work and carries on without being asked.
export function isWriterThread(task: Pick<OrchTask, 'task_class'>): boolean {
  return task.task_class === 'writer';
}

export function openSubthreads(subs: readonly OrchTask[]): OrchTask[] {
  return subs.filter((t) => !t.acknowledged_at && t.status !== 'cancelled');
}

export function groupSubthreads(tasks: readonly OrchTask[]): {
  topLevel: OrchTask[];
  byParent: Record<string, OrchTask[]>;
} {
  const ids = new Set(tasks.map((t) => t.id));
  const topLevel: OrchTask[] = [];
  const byParent: Record<string, OrchTask[]> = {};
  for (const task of tasks) {
    const parentId = task.parent_task_id;
    if (parentId && ids.has(parentId)) (byParent[parentId] ??= []).push(task);
    else topLevel.push(task);
  }
  for (const subs of Object.values(byParent)) {
    subs.sort(
      (a, b) =>
        Date.parse(a.created_at) - Date.parse(b.created_at) ||
        a.title.localeCompare(b.title, undefined, { numeric: true })
    );
  }
  return { topLevel, byParent };
}

export function subthreadState(task: Pick<OrchTask, 'status'>): SubthreadState {
  switch (task.status) {
    case 'completed':
    case 'ready_to_ship':
      return 'ready';
    case 'needs_decision':
    case 'needs_approval':
      return 'asking';
    case 'paused':
      return 'stopped';
    case 'failed':
    case 'cancelled':
      return 'failed';
    default:
      return 'updating';
  }
}

export function subthreadStateLabel(
  task: Pick<OrchTask, 'status' | 'acknowledged_at'>,
  hasCard = false
): string {
  if (task.status === 'cancelled') return 'Cancelled';
  if (task.status === 'failed') return 'Failed';
  if (task.acknowledged_at) return 'Closed';
  if (task.status === 'needs_approval') return 'Needs approval';
  if (task.status === 'needs_decision') return 'Has a question';
  if (hasCard) return 'Needs approval';
  switch (task.status) {
    case 'completed':
    case 'ready_to_ship':
      return 'Ready';
    case 'paused':
      return 'Stopped';
    case 'queued':
      return 'Queued';
    case 'testing':
      return 'Testing';
    default:
      return 'Building';
  }
}

export function describeGroupProgress(parent: OrchTask, openSubs: readonly OrchTask[]): string {
  const states = openSubs.map(subthreadState);
  const ready = states.filter((s) => s === 'ready').length;
  if (parent.status === 'running' && !states.some((s) => s === 'updating' || s === 'asking')) {
    return openSubs.some(isWriterThread) ? 'Checking the work' : 'Comparing results';
  }
  return `${ready} of ${openSubs.length} ready`;
}

export function describeResultCounts(subs: readonly OrchTask[]): string {
  const words: [SubthreadState, string][] = [
    ['ready', 'ready'],
    ['updating', 'updating'],
    ['asking', 'waiting for you'],
    ['stopped', 'stopped'],
    ['failed', 'failed']
  ];
  const states = subs.map(subthreadState);
  return words
    .map(([state, word]) => [states.filter((s) => s === state).length, word] as const)
    .filter(([count]) => count > 0)
    .map(([count, word]) => `${count} ${word}`)
    .join(', ');
}

export function shortSubthreadNames(subs: readonly OrchTask[]): Record<string, string> {
  const titles = subs.map((t) => t.title.trim());
  let shared = 0;
  if (titles.length > 1) {
    const first = titles[0];
    while (shared < first.length && titles.every((t) => t[shared] === first[shared])) shared++;
    shared = first.lastIndexOf(' ', shared - 1) + 1;
    if (titles.some((t) => t.length <= shared)) shared = 0;
  }
  return Object.fromEntries(subs.map((t, i) => [t.id, titles[i].slice(shared)]));
}

export function buttonName(name: string): string {
  const letter = /^([A-Z]|\d{1,2})[.:)]\s/.exec(name);
  if (letter) return letter[1];
  return name.length > 28 ? `${name.slice(0, 27).trimEnd()}…` : name;
}

export function continueLabel(names: readonly string[]): string {
  if (names.length === 0) return 'Pick one to continue';
  if (names.length === 1) return `Continue with ${buttonName(names[0])}`;
  if (names.length === 2) return `Continue with ${names.map(buttonName).join(' and ')}`;
  return `Continue with ${names.length} picked`;
}

export function planLabel(names: readonly string[]): string {
  if (names.length === 0) return 'Draft plan';
  if (names.length === 1) return `Plan with ${buttonName(names[0])}`;
  if (names.length === 2) return `Plan with ${names.map(buttonName).join(' and ')}`;
  return `Plan with ${names.length} picked`;
}

export function pickResultArtifact(newestFirst: readonly OrchArtifact[]): OrchArtifact | null {
  return newestFirst.find((a) => isPage(a) || isPicture(a)) ?? newestFirst[0] ?? null;
}

export function isPage(artifact: Pick<OrchArtifact, 'kind'>): boolean {
  return artifact.kind === 'mockup' || artifact.kind === 'design';
}

export function isPicture(artifact: Pick<OrchArtifact, 'kind'>): boolean {
  return artifact.kind === 'image';
}

export function summaryLine(summary: string): string {
  const line = summary.split('\n').find((l) => l.trim().length > 0) ?? '';
  return line
    .replace(/^[\s#>*-]+/, '')
    .replace(/\*\*|__|`/g, '')
    .trim();
}
