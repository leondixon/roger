export type TicketStatus =
  | 'triage'
  | 'backlog'
  | 'todo'
  | 'in_progress'
  | 'in_review'
  | 'done'
  | 'cancelled';

export const TICKET_STATUS_LABELS: Record<TicketStatus, string> = {
  triage: 'Triage',
  backlog: 'Backlog',
  todo: 'Todo',
  in_progress: 'In progress',
  in_review: 'In review',
  done: 'Done',
  cancelled: 'Cancelled'
};

const LINEAR_TYPES = new Map<string, TicketStatus>([
  ['triage', 'triage'],
  ['backlog', 'backlog'],
  ['unstarted', 'todo'],
  ['started', 'in_progress'],
  ['completed', 'done'],
  ['canceled', 'cancelled'],
  ['duplicate', 'cancelled']
]);

const SPELLINGS = new Map<string, TicketStatus>([
  ['triage', 'triage'],
  ['backlog', 'backlog'],
  ['todo', 'todo'],
  ['inprogress', 'in_progress'],
  ['inreview', 'in_review'],
  ['done', 'done'],
  ['canceled', 'cancelled'],
  ['cancelled', 'cancelled']
]);

const REVIEW_NAME = /review|\bqa\b/i;

function nameKey(name: string): string {
  return name.toLowerCase().replace(/[\s_-]+/g, '');
}

export function linearTicketStatus(state: { type?: string; name: string }): TicketStatus | null {
  const key = nameKey(state.name);
  const status = LINEAR_TYPES.get(state.type ?? '');
  if (status === 'in_progress' && REVIEW_NAME.test(state.name)) return 'in_review';
  return status ?? SPELLINGS.get(key) ?? LINEAR_TYPES.get(key) ?? null;
}

export function ticketStatusLabel(status: TicketStatus | null, name: string): string {
  return status ? TICKET_STATUS_LABELS[status] : name;
}

export function originalStatusName(status: TicketStatus | null, name: string): string | null {
  if (!status || !name.trim() || SPELLINGS.get(nameKey(name)) === status) return null;
  return name.trim();
}
