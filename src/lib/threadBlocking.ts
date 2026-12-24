import type { OrchBlockerOutcome, OrchTask, OrchTaskBlocker } from './types';

type BlockableTask = Pick<OrchTask, 'blocked_by'>;

/** Failed threads stay pickable for a while because they are often resumed. */
const FAILED_CANDIDATE_WINDOW_MS = 7 * 24 * 60 * 60 * 1000;

export function waitingBlockers(task: BlockableTask | null | undefined): OrchTaskBlocker[] {
  return (task?.blocked_by ?? []).filter((b) => b.outcome === null);
}

export function isThreadBlocked(task: BlockableTask | null | undefined): boolean {
  return waitingBlockers(task).length > 0;
}

/** Every blocker has ended, and the thread has not started a turn since. */
export function isThreadUnblocked(task: BlockableTask | null | undefined): boolean {
  return Boolean(task?.blocked_by?.length) && !isThreadBlocked(task);
}

export function isLinearBlocker(blocker: Pick<OrchTaskBlocker, 'kind' | 'task_id'>): boolean {
  return blocker.kind === 'linear' || !blocker.task_id.startsWith('otask_');
}

export function formatWaitingLabel(task: BlockableTask): string {
  const waiting = waitingBlockers(task);
  const total = (task.blocked_by ?? []).filter((b) => b.outcome !== 'removed').length;
  if (total === 1 && waiting.length === 1) return `Waiting for ${waiting[0].title}`;
  const allLinear = waiting.length > 0 && waiting.every(isLinearBlocker);
  const anyLinear = waiting.some(isLinearBlocker);
  const noun = allLinear ? 'tickets' : anyLinear ? 'blockers' : 'threads';
  if (waiting.length === total) return `Waiting for ${total} ${noun}`;
  return `Waiting for ${waiting.length} of ${total} ${noun}`;
}

export const OUTCOME_LABELS: Record<OrchBlockerOutcome, string> = {
  merged: 'Merged',
  closed: 'Closed',
  cancelled: 'Cancelled',
  discarded: 'Deleted',
  removed: 'Removed',
  completed: 'Completed',
  canceled: 'Canceled'
};

function joinNames(names: string[]): string {
  if (names.length <= 1) return names[0] ?? '';
  return `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`;
}

/** Say how the blockers ended, e.g. "Orbit mock A was merged. 5 threads were deleted." */
export function formatBlockerOutcomes(blockers: readonly OrchTaskBlocker[]): string {
  const sentences: string[] = [];
  for (const outcome of [
    'merged',
    'closed',
    'cancelled',
    'discarded',
    'completed',
    'canceled',
    'removed'
  ] as const) {
    const matched = blockers.filter((b) => b.outcome === outcome);
    if (matched.length === 0) continue;
    const titles = matched.map((b) => `“${b.title}”`);
    const allLinear = matched.every(isLinearBlocker);
    const anyLinear = matched.some(isLinearBlocker);
    const noun = allLinear ? 'tickets' : anyLinear ? 'blockers' : 'threads';
    const subject = titles.length > 2 ? `${titles.length} ${noun}` : joinNames(titles);
    const verb = titles.length === 1 ? 'was' : 'were';
    const ending = outcome === 'removed' ? 'taken off the list' : OUTCOME_LABELS[outcome].toLowerCase();
    sentences.push(`${subject} ${verb} ${ending}.`);
  }
  return sentences.join(' ');
}

/** The backend adds how each blocker ended to the thread's next turn, so this only asks for the update. */
export const UPDATE_PLAN_REQUEST =
  'Update this plan with the results of the threads it waited for.';

/** Follow open waits from `taskId`; true when they lead to `targetId`. */
function waitsFor(
  taskId: string,
  targetId: string,
  byId: ReadonlyMap<string, OrchTask>,
  seen: Set<string>
): boolean {
  if (seen.has(taskId)) return false;
  seen.add(taskId);
  return waitingBlockers(byId.get(taskId)).some(
    (b) => b.task_id === targetId || waitsFor(b.task_id, targetId, byId, seen)
  );
}

/** Threads that `selfId` could wait for, newest first. */
export function blockCandidates(
  tasks: readonly OrchTask[],
  selfId: string,
  acknowledgedIds: readonly string[],
  nowMs: number
): OrchTask[] {
  const byId = new Map(tasks.map((t) => [t.id, t]));
  if (byId.get(selfId)?.parent_task_id) return [];
  const acknowledged = new Set(acknowledgedIds);
  const alreadyWaiting = new Set(waitingBlockers(byId.get(selfId)).map((b) => b.task_id));
  return tasks
    .filter((t) => {
      if (t.parent_task_id) return false;
      if (t.id === selfId || alreadyWaiting.has(t.id) || t.status === 'cancelled') return false;
      if (t.status === 'completed' && (t.merged_at || t.acknowledged_at || acknowledged.has(t.id))) {
        return false;
      }
      if (t.status === 'shipping' || t.merge_in_progress) return false;
      if (
        t.status === 'failed' &&
        nowMs - Date.parse(t.updated_at) > FAILED_CANDIDATE_WINDOW_MS
      ) {
        return false;
      }
      return !waitsFor(t.id, selfId, byId, new Set());
    })
    .sort((a, b) => b.created_at.localeCompare(a.created_at));
}

const SELF = '(?:this|it|that|we|i|you|plan|card|thread|task|work)';
const NEGATION =
  /\b(?:not|never|no longer|no need(?: to)?|without|cannot|stop|stopped|instead of|rather than|\w+n['’]t|dont|doesnt|didnt|isnt|wont|cant|shouldnt)\b[^,;:]{0,24}$/i;
/** "add a wait for" is about something in the work, not about this card. */
const NOUN_USE = /\b(?:a|an|the|adds?|adding|no)\s+$/i;
const ENDED =
  '(?:done|merged?|merges|finish(?:es|ed)?|complete[sd]?|land(?:s|ed)?|settled|closed?|ready|through|over)';

interface BlockPhrase {
  pattern: RegExp;
  /** Reject a match whose preceding words make it about something other than this card. */
  before?: RegExp;
}

const BLOCK_PHRASES: readonly BlockPhrase[] = [
  {
    pattern: /\b(?:depends?|depending|dependent|dependant|relies|rely) (?:up)?on\s+/gi,
    before: new RegExp(`(?:^|[,;:]\\s*|\\b(?:and|but|so|because|since|as) |\\b${SELF}(?: \\w+)?)\\s*$`, 'i')
  },
  {
    pattern: /\bblocked (?:by|on|until|behind)\s+/gi,
    before: new RegExp(
      `(?:^|[,;:]\\s*|\\b(?:and|but|so|because|since|as|mark|keep|is|be|are|get) |\\b${SELF}(?: \\w+)?)\\s*$`,
      'i'
    )
  },
  { pattern: /\bwait(?:ing|s)? (?:for|on|until|till)\s+/gi },
  { pattern: /\b(?:on hold|(?:hold|holding|park|pause)\b[^.!?\n]{0,40}?) (?:until|till)\s+/gi },
  { pattern: /\bon hold for\s+/gi },
  {
    pattern: new RegExp(`\\b(?:after|once)\\s+(?=[^.!?\\n]{1,120}?\\b${ENDED}\\b)`, 'gi')
  }
];

const OBJECT_END =
  /[.!?;\n]|,?\s+\b(?:before|then|because|so that|so|since|and then|and i|and we|which|while|but|if)\b|,\s*(?=(?:please|i|we|do|write|start|update|run|make)\b)/i;
const PRONOUN_OBJECT =
  /^(?:them|those|these|they|it|that|both|all|everything)(?: (?:all|both|to|are|is|have|of|be|been|get|finish|finished|finishes|done|first|merged?|complete|completed|land|landed|threads?|cards?|tasks?|ones?))*$/i;
const THREAD_WORD = /\b(?:threads?|cards?|tasks?)\b/i;
const TASK_ID = /\botask_[a-z0-9-]+/gi;

export interface BlockRequest {
  /** The words that name what to wait for. */
  subject: string;
  /** The subject came from earlier words because the phrase only said "them". */
  fromContext: boolean;
}

/** Find a request to hold this card for other threads, such as "wait for the orbit mocks". */
export function findBlockRequest(text: string): BlockRequest | null {
  // Quoted plan text can hold these phrases too, but only the user's own words are a request.
  const own = text.replace(/“[^”\n]*”/g, (quote) => '\u0001'.repeat(quote.length));
  for (const { pattern, before } of BLOCK_PHRASES) {
    for (const match of own.matchAll(pattern)) {
      const sentence = own.slice(0, match.index).split(/[.!?\n]/).pop() ?? '';
      if (NEGATION.test(sentence) || NOUN_USE.test(sentence)) continue;
      if (before && !before.test(sentence)) continue;
      const start = match.index + match[0].length;
      const rest = own.slice(start);
      const end = OBJECT_END.exec(rest)?.index ?? rest.length;
      const subject = text.slice(start, start + end).replace(/[\s,]+$/, '');
      if (!subject) continue;
      if (PRONOUN_OBJECT.test(subject)) {
        return { subject: text.slice(0, match.index), fromContext: true };
      }
      return { subject, fromContext: false };
    }
  }
  return null;
}

const STOP_WORDS = new Set(
  `a an the this that these those them they it its i ive im id we weve you your my our me us of to for on in at by
  with from into be been being is are was were am do does did done has have had having get gets getting got go goes
  going will would can could should may might must want wants need needs like let lets just now then so also too still
  currently already first please all any both each every other others some more one ones few couple of and or but plus
  as if when once after before until till while because since about up out over off there here what which who how
  thread threads card cards task tasks plan plans agent agents work working running run runs open finish finished
  finishes complete completed completes merged merges landed lands settled closed closes ready through wait waiting
  hold holding new two three four five six seven eight nine ten`.split(/\s+/)
);

function tokenize(text: string): string[] {
  return text
    .replace(/['’]/g, '')
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean)
    .filter((word, index) => {
      // "mock A" names a letter, while "a mock" is only an article.
      if (word === 'A') return index > 0;
      return !STOP_WORDS.has(word.toLowerCase());
    })
    .map((word) => word.toLowerCase())
    .map((word) => (word.length > 3 && /[^s]s$/.test(word) ? word.slice(0, -1) : word));
}

function titleTokens(title: string): Set<string> {
  return new Set(tokenize(title.replace(/^\s*(?:plan|fix|build|research|audit)\s*:\s*/i, '')));
}

interface TitledThread {
  id: string;
  title: string;
}

function bestMatches<T extends TitledThread>(
  tokens: readonly string[],
  titles: readonly { thread: T; words: Set<string> }[],
  fromContext: boolean
): T[] {
  if (tokens.length === 0) return [];
  const scored = titles.map(({ thread, words }) => ({
    thread,
    score: tokens.filter((token) => words.has(token)).length
  }));
  const best = Math.max(0, ...scored.map((s) => s.score));
  const enough = best > 0 && (best * 2 >= tokens.length || (fromContext && best >= 2));
  return enough ? scored.filter((s) => s.score === best).map((s) => s.thread) : [];
}

/** Threads whose titles the request names, in candidate order. */
export function matchThreads<T extends TitledThread>(
  request: BlockRequest,
  candidates: readonly T[]
): T[] {
  const ids = new Set(request.subject.match(TASK_ID) ?? []);
  if (ids.size > 0) return candidates.filter((c) => ids.has(c.id));

  const titles = candidates.map((thread) => ({ thread, words: titleTokens(thread.title) }));
  const known = new Set(titles.flatMap(({ words }) => [...words]));
  const wordsOf = (text: string) =>
    [...new Set(tokenize(text))].filter((token) => !/^\d+$/.test(token) || known.has(token));

  const whole = wordsOf(request.subject);
  const names = request.subject.split(/,|&|\+|\band\b|\bplus\b/i).map(wordsOf);
  if (request.fromContext || names.length === 1) {
    return bestMatches(whole, titles, request.fromContext);
  }
  const full = titles.filter(({ words }) => whole.length > 0 && whole.every((w) => words.has(w)));
  if (full.length > 0) return full.map(({ thread }) => thread);

  // "orbit mocks A and B": a lone letter or number belongs to the name before it.
  let lead: string[] = [];
  const found = new Set<string>();
  for (const name of names) {
    const isLabel = (token: string) => /^(?:\p{L}|\d+)$/u.test(token);
    const tokens = name.length > 0 && name.every(isLabel) ? [...lead, ...name] : name;
    if (tokens !== name || name.some(isLabel)) lead = tokens.filter((t) => !isLabel(t));
    else if (name.length > 0) lead = name;
    for (const thread of bestMatches(tokens, titles, false)) found.add(thread.id);
  }
  return candidates.filter((c) => found.has(c.id));
}

export interface BlockSuggestion<T> {
  subject: string;
  matches: T[];
}

/**
 * Threads to offer when a card note asks to wait. Null when the note asks for nothing, or names
 * something that is neither an open thread nor called one, like "depends on the theme".
 */
export function suggestBlock<T extends TitledThread>(
  text: string,
  candidates: readonly T[]
): BlockSuggestion<T> | null {
  const request = findBlockRequest(text);
  if (!request) return null;
  const matches = matchThreads(request, candidates);
  if (matches.length === 0 && !THREAD_WORD.test(request.subject)) return null;
  return { subject: request.subject, matches };
}
