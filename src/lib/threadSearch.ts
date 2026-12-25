import { internalTicketId } from './orchestratorAssignments';
import type { OrchTask } from './types';

export const RECENT_THREAD_LIMIT = 12;
export const THREAD_RESULT_LIMIT = 50;

type SearchableThread = Pick<
  OrchTask,
  'title' | 'goal' | 'branch' | 'work_key' | 'ticket_number' | 'updated_at' | 'created_at'
> & { project_id?: string | null };

function matchRank(
  thread: SearchableThread,
  phrase: string,
  terms: string[],
  prefixByProjectId?: ReadonlyMap<string, string>
): number | null {
  const title = thread.title.toLowerCase();
  const key = (thread.work_key ?? '').toLowerCase();
  const ticket = (internalTicketId(thread, prefixByProjectId) ?? '').toLowerCase();
  const branch = (thread.branch ?? '').toLowerCase();
  const goal = thread.goal.toLowerCase();
  if ((key && key === phrase) || (ticket && ticket === phrase)) return 0;
  if (title.startsWith(phrase)) return 1;
  if (title.includes(phrase)) return 2;
  if (key.includes(phrase) || ticket.includes(phrase)) return 3;
  if (branch.includes(phrase)) return 4;
  if (goal.includes(phrase)) return 5;
  const fields = [title, key, ticket, branch, goal];
  return terms.every((term) => fields.some((field) => field.includes(term))) ? 6 : null;
}

function updatedMs(thread: SearchableThread): number {
  return Date.parse(thread.updated_at || thread.created_at) || 0;
}

/** Newest threads for an empty query; otherwise best match first, newest first within a match level. */
export function searchThreads<T extends SearchableThread>(
  threads: readonly T[],
  query: string,
  limit = THREAD_RESULT_LIMIT,
  prefixByProjectId?: ReadonlyMap<string, string>
): T[] {
  const phrase = query.trim().toLowerCase();
  const newestFirst = [...threads].sort((a, b) => updatedMs(b) - updatedMs(a));
  if (!phrase) return newestFirst.slice(0, limit);
  const terms = phrase.split(/\s+/);
  return newestFirst
    .map((thread) => ({ thread, rank: matchRank(thread, phrase, terms, prefixByProjectId) }))
    .filter((m): m is { thread: T; rank: number } => m.rank !== null)
    .sort((a, b) => a.rank - b.rank)
    .slice(0, limit)
    .map((m) => m.thread);
}
