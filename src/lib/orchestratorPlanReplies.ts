import { parseArtifactTimestampMs } from './orchestratorArtifacts';
import {
  buildInitialPlanAnswers,
  DEFAULT_USE_ORCHESTRATOR_NEON,
  getPlanQuestions,
  getSettledAnswerLabel,
  isPlanDecision,
  normalizePlanHeading,
  PLAN_OTHER_OPTION_ID,
  type PlanQuestionAnswerState
} from './orchestratorPlanCard';
import {
  formatFilesLine,
  planNoteDraftKey,
  planQuestionDraftKey
} from './composerAttachments';
import { formatInlineQuote } from './inlineQuote';
import type {
  Attachment,
  OrchDecision,
  OrchDecisionOption,
  OrchDecisionQuestion,
  OrchPlanQuote,
  OrchPlanReply
} from './types';

export interface PlanDraft {
  note: string;
  quotes: OrchPlanQuote[];
  answers: Record<string, PlanQuestionAnswerState>;
  /** Decision-note text already sent to the thread, by question id, so it is not sent twice. */
  sentNotes: Record<string, string>;
  sentFiles: Record<string, string[]>;
  selectedOptionId: string;
  stepIndex: number;
  visitedMaxStep: number;
  useOrchestratorNeon: boolean;
}

export function createPlanDraft(
  decision: Pick<OrchDecision, 'kind' | 'questions' | 'options'>
): PlanDraft {
  const recommended = decision.options.find((o) => o.recommended) ?? decision.options[0];
  return {
    note: '',
    quotes: [],
    answers: buildInitialPlanAnswers(getPlanQuestions(decision)),
    sentNotes: {},
    sentFiles: {},
    selectedOptionId: recommended ? recommended.id : PLAN_OTHER_OPTION_ID,
    stepIndex: 0,
    visitedMaxStep: 0,
    useOrchestratorNeon: DEFAULT_USE_ORCHESTRATOR_NEON
  };
}

// --- Quotes ------------------------------------------------------------------

export function trackPlanQuote(
  quotes: readonly OrchPlanQuote[],
  quotedText: string,
  sectionHeading: string | null = null
): OrchPlanQuote[] {
  const text = quotedText.trim();
  const label = formatInlineQuote(text);
  if (!label) return [...quotes];
  return [...quotes, { label, text, section_heading: sectionHeading }];
}

/**
 * Quotes whose label is still in the note, one per occurrence. Two passages can share a truncated
 * label, so the most recently quoted ones win.
 */
export function activePlanQuotes(note: string, quotes: readonly OrchPlanQuote[]): OrchPlanQuote[] {
  const remaining = new Map<string, number>();
  const kept: OrchPlanQuote[] = [];
  for (let i = quotes.length - 1; i >= 0; i--) {
    const quote = quotes[i];
    const left = remaining.get(quote.label) ?? note.split(quote.label).length - 1;
    if (left <= 0) continue;
    remaining.set(quote.label, left - 1);
    kept.unshift(quote);
  }
  return kept;
}

export function hasNoteCommentary(note: string): boolean {
  return note.replace(/“[^”\n]+”/g, '').trim().length > 0;
}

export type PlanSendRoute = 'replies' | 'needs-note' | 'held-note' | 'nothing' | 'default';

export function routePlanSend(params: {
  note: string;
  activeQuoteCount: number;
  openReplyCount: number;
  attachmentCount: number;
  unsentDecisionNoteCount: number;
}): PlanSendRoute {
  if (params.activeQuoteCount > 0) {
    return hasNoteCommentary(params.note) ? 'replies' : 'needs-note';
  }
  if (params.openReplyCount === 0) return 'default';
  const hasSomething =
    params.note.trim().length > 0 ||
    params.attachmentCount > 0 ||
    params.unsentDecisionNoteCount > 0;
  return hasSomething ? 'held-note' : 'nothing';
}

// --- Decision notes ------------------------------------------------------------

function decisionNoteText(entry: PlanQuestionAnswerState | undefined): string {
  if (!entry) return '';
  return (entry.optionId === PLAN_OTHER_OPTION_ID ? entry.customText : entry.note).trim();
}

export function unsentDecisionNotes(
  questions: readonly OrchDecisionQuestion[],
  draft: Pick<PlanDraft, 'answers' | 'sentNotes' | 'sentFiles'>,
  filesByQuestionId: Record<string, Attachment[]> = {}
): OrchDecisionQuestion[] {
  return questions.filter((q) => {
    const text = decisionNoteText(draft.answers[q.id]);
    if (text.length > 0 && draft.sentNotes[q.id] !== text) return true;
    return (filesByQuestionId[q.id] ?? []).some((a) => !draft.sentFiles[q.id]?.includes(a.id));
  });
}

export function markDecisionNotesSent(
  questions: readonly OrchDecisionQuestion[],
  draft: Pick<PlanDraft, 'answers' | 'sentNotes'>
): Record<string, string> {
  const sent = { ...draft.sentNotes };
  for (const q of questions) {
    const text = decisionNoteText(draft.answers[q.id]);
    if (text) sent[q.id] = text;
  }
  return sent;
}

export function markDecisionFilesSent(
  questions: readonly OrchDecisionQuestion[],
  draft: Pick<PlanDraft, 'sentFiles'>,
  filesByQuestionId: Record<string, Attachment[]>
): Record<string, string[]> {
  const sent = { ...draft.sentFiles };
  for (const q of questions) {
    const ids = (filesByQuestionId[q.id] ?? []).map((a) => a.id);
    if (ids.length > 0) sent[q.id] = [...new Set([...(sent[q.id] ?? []), ...ids])];
  }
  return sent;
}

/** Body of a note held for the combined update: only the decisions the user wrote something on. */
export function formatHeldPlanNote(params: {
  questions: readonly OrchDecisionQuestion[];
  draft: Pick<PlanDraft, 'answers' | 'sentNotes' | 'sentFiles'>;
  discourse: string;
  sectionHeadingsByQuestionId?: Record<string, string>;
  filesByQuestionId?: Record<string, Attachment[]>;
}): string {
  const {
    questions,
    draft,
    discourse,
    sectionHeadingsByQuestionId = {},
    filesByQuestionId = {}
  } = params;
  const noted = new Set(
    unsentDecisionNotes(questions, draft, filesByQuestionId).map((q) => q.id)
  );
  const lines: string[] = [];
  questions.forEach((q, idx) => {
    if (!noted.has(q.id)) return;
    if (lines.length === 0) lines.push('Decision notes:');
    const entry = draft.answers[q.id];
    const heading = sectionHeadingsByQuestionId[q.id] || q.section_heading?.trim() || '';
    lines.push(`${idx + 1}. ${q.prompt}${heading ? ` [Section: ${heading}]` : ''}`);
    const files = filesByQuestionId[q.id] ?? [];
    lines.push(`   Answer: ${getSettledAnswerLabel(q, entry, files)}`);
    const note = entry.optionId === PLAN_OTHER_OPTION_ID ? '' : entry.note.trim();
    if (note) lines.push(`   Note: ${note}`);
    if (files.length > 0) lines.push(`   ${formatFilesLine(files)}`);
  });
  const trimmed = discourse.trim();
  if (trimmed) {
    if (lines.length > 0) lines.push('');
    lines.push(trimmed);
  }
  return lines.join('\n');
}

// --- Draft carry-over ------------------------------------------------------------

function sameOptions(a: readonly OrchDecisionOption[], b: readonly OrchDecisionOption[]): boolean {
  return (
    a.length === b.length &&
    a.every(
      (opt, i) =>
        opt.label === b[i].label && (opt.description ?? '') === (b[i].description ?? '')
    )
  );
}

/** Option ids may be regenerated between versions, so unchanged options are matched by position. */
function mapOptionId(
  optionId: string,
  from: readonly OrchDecisionOption[],
  to: readonly OrchDecisionOption[]
): string | null {
  if (optionId === PLAN_OTHER_OPTION_ID) return optionId;
  return to[from.findIndex((o) => o.id === optionId)]?.id ?? null;
}

function matchPreviousQuestion(
  question: OrchDecisionQuestion,
  previousQuestions: readonly OrchDecisionQuestion[]
): OrchDecisionQuestion | undefined {
  return previousQuestions.find(
    (p) => p.prompt === question.prompt && sameOptions(p.options, question.options)
  );
}

export interface PlanFileMove {
  from: string;
  to: string;
}

export function planFileMoves(
  previous: Pick<OrchDecision, 'id' | 'kind' | 'questions'>,
  next: Pick<OrchDecision, 'id' | 'kind' | 'questions'>
): PlanFileMove[] {
  const previousQuestions = getPlanQuestions(previous);
  const moves = [{ from: planNoteDraftKey(previous.id), to: planNoteDraftKey(next.id) }];
  for (const question of getPlanQuestions(next)) {
    const match = matchPreviousQuestion(question, previousQuestions);
    if (!match) continue;
    moves.push({
      from: planQuestionDraftKey(previous.id, match.id),
      to: planQuestionDraftKey(next.id, question.id)
    });
  }
  return moves;
}

/** Start the draft for a new plan version from what the user had on the previous one. */
export function carryOverPlanDraft(
  previous: Pick<OrchDecision, 'kind' | 'questions' | 'options'>,
  draft: PlanDraft,
  next: Pick<OrchDecision, 'kind' | 'questions' | 'options'>
): PlanDraft {
  const out = createPlanDraft(next);
  out.note = draft.note;
  out.quotes = [...draft.quotes];
  out.useOrchestratorNeon = draft.useOrchestratorNeon;
  if (sameOptions(previous.options, next.options)) {
    out.selectedOptionId =
      mapOptionId(draft.selectedOptionId, previous.options, next.options) ?? out.selectedOptionId;
  }

  const previousQuestions = getPlanQuestions(previous);
  for (const question of getPlanQuestions(next)) {
    const match = matchPreviousQuestion(question, previousQuestions);
    const entry = match ? draft.answers[match.id] : undefined;
    if (!match || !entry) continue;
    const optionId = mapOptionId(entry.optionId, match.options, question.options);
    if (!optionId) continue;
    const wasSent = draft.sentNotes[match.id] === decisionNoteText(entry);
    out.answers[question.id] = {
      optionId,
      customText: entry.customText,
      note: wasSent && optionId !== PLAN_OTHER_OPTION_ID ? '' : entry.note
    };
    if (wasSent && optionId === PLAN_OTHER_OPTION_ID) {
      out.sentNotes[question.id] = entry.customText.trim();
    }
    const sentFiles = draft.sentFiles[match.id];
    if (sentFiles && optionId === PLAN_OTHER_OPTION_ID) {
      out.sentFiles[question.id] = [...sentFiles];
    }
  }
  return out;
}

// --- Plan history ------------------------------------------------------------------

function timeOf(value: string): number {
  const ms = parseArtifactTimestampMs(value);
  return Number.isFinite(ms) ? ms : 0;
}

/** The plan decision immediately before `current` on the same task. */
export function findPreviousPlanDecision<
  T extends Pick<OrchDecision, 'id' | 'task_id' | 'kind' | 'created_at'>
>(decisions: readonly T[], current: T): T | null {
  const currentTime = timeOf(current.created_at);
  let previous: T | null = null;
  for (const d of decisions) {
    if (d.id === current.id || d.task_id !== current.task_id || !isPlanDecision(d)) continue;
    const time = timeOf(d.created_at);
    if (time > currentTime) continue;
    if (!previous || time > timeOf(previous.created_at)) previous = d;
  }
  return previous;
}

export function findPreviousPlanReplies(
  decisions: readonly OrchDecision[],
  replies: readonly OrchPlanReply[],
  current: OrchDecision
): OrchPlanReply[] {
  const previous = findPreviousPlanDecision(decisions, current);
  if (!previous) return [];
  return repliesForDecision(replies, previous.id).filter((r) => r.status !== 'open');
}

// --- Replies ---------------------------------------------------------------------

export function repliesForDecision(
  replies: readonly OrchPlanReply[],
  decisionId: string
): OrchPlanReply[] {
  return replies
    .filter((r) => r.decision_id === decisionId)
    .sort((a, b) => a.position - b.position);
}

export function openPlanReplies(
  replies: readonly OrchPlanReply[],
  decisionId: string
): OrchPlanReply[] {
  return repliesForDecision(replies, decisionId).filter(
    (r) => r.kind === 'reply' && r.status === 'open'
  );
}

function isOlder(candidate: string, existing: string): boolean {
  const delta = timeOf(candidate) - timeOf(existing);
  // `Date` stops at milliseconds, so ties fall back to the raw strings.
  return delta !== 0 ? delta < 0 : candidate.length === existing.length && candidate < existing;
}

/** Upsert keeping the newer `updated_at`; returns the same array when `incoming` is stale. */
export function mergePlanReply(list: OrchPlanReply[], incoming: OrchPlanReply): OrchPlanReply[] {
  const index = list.findIndex((r) => r.id === incoming.id);
  if (index < 0) return [...list, incoming];
  if (isOlder(incoming.updated_at, list[index].updated_at)) return list;
  const next = list.slice();
  next[index] = incoming;
  return next;
}

/** The snapshot decides which replies exist; a newer copy already received from an event wins. */
export function mergePlanReplySnapshot(
  current: readonly OrchPlanReply[],
  snapshot: readonly OrchPlanReply[]
): OrchPlanReply[] {
  const byId = new Map(current.map((r) => [r.id, r]));
  return snapshot.map((incoming) => {
    const existing = byId.get(incoming.id);
    return existing && isOlder(incoming.updated_at, existing.updated_at) ? existing : incoming;
  });
}

export type PlanReplyState = 'working' | 'failed' | 'ready' | 'answered' | 'waiting';

export function planReplyState(reply: OrchPlanReply): PlanReplyState {
  if (reply.working) return 'working';
  if (reply.error) return 'failed';
  if (reply.proposed_change) return 'ready';
  return reply.messages.some((m) => m.role === 'assistant') ? 'answered' : 'waiting';
}

/** After finishing a reply: the next open reply of the same plan, wrapping. */
export function nextReplyAfter(
  replies: readonly OrchPlanReply[],
  finished: Pick<OrchPlanReply, 'id' | 'decision_id' | 'position'>
): string | null {
  const open = openPlanReplies(replies, finished.decision_id).filter((r) => r.id !== finished.id);
  const next = open.find((r) => r.position > finished.position) ?? open[0];
  return next?.id ?? null;
}

export interface QueuedPlanFeedback {
  content: string;
  attachments: Attachment[];
  /** Why the last attempt to send it failed. */
  error?: string;
}

/** Feedback sent while a reply is working goes out as one message, one entry per line. */
export function appendQueuedFeedback(
  queued: QueuedPlanFeedback | undefined,
  next: QueuedPlanFeedback
): QueuedPlanFeedback {
  if (!queued) return next;
  return {
    content: [queued.content, next.content].filter(Boolean).join('\n'),
    attachments: [...queued.attachments, ...next.attachments]
  };
}

export function planReplyPosition(
  replies: readonly OrchPlanReply[],
  reply: OrchPlanReply
): { index: number; total: number } {
  const all = repliesForDecision(replies, reply.decision_id).filter((r) => r.kind === 'reply');
  return { index: all.findIndex((r) => r.id === reply.id) + 1, total: all.length };
}

export function groupPlanQuotes(
  quotes: readonly OrchPlanQuote[]
): { heading: string | null; quotes: OrchPlanQuote[] }[] {
  const groups: { heading: string | null; quotes: OrchPlanQuote[] }[] = [];
  for (const quote of quotes) {
    const heading = quote.section_heading || null;
    const group = groups.find((g) => g.heading === heading);
    if (group) group.quotes.push(quote);
    else groups.push({ heading, quotes: [quote] });
  }
  return groups;
}

export function findPlanSectionId(
  sections: readonly { id: string; heading: string }[],
  heading: string | null
): string | null {
  if (!heading) return null;
  const exact = sections.find((s) => s.heading === heading);
  if (exact) return exact.id;
  const target = normalizePlanHeading(heading);
  return sections.find((s) => normalizePlanHeading(s.heading) === target)?.id ?? null;
}

// --- Copy ------------------------------------------------------------------------

function plural(count: number, one: string, many: string): string {
  return `${count} ${count === 1 ? one : many}`;
}

/** Applied changes held until the last reply is finished; empty when there are none. */
export function formatChangesWaiting(
  replies: readonly OrchPlanReply[],
  decisionId: string
): string {
  const waiting = repliesForDecision(replies, decisionId).filter(
    (r) => r.status === 'applied'
  ).length;
  return waiting ? `${plural(waiting, 'change', 'changes')} waiting` : '';
}

/** Footer line of a reply: what has to happen before the plan changes. */
export function formatReplyStatusLine(
  replies: readonly OrchPlanReply[],
  reply: OrchPlanReply
): string {
  const open = openPlanReplies(replies, reply.decision_id).length;
  const waiting = formatChangesWaiting(replies, reply.decision_id);
  const prefix = waiting ? `${waiting}. ` : '';
  if (open <= 1) {
    if (waiting) return `${prefix}Finishing this updates the plan.`;
    return reply.proposed_change
      ? 'Applying this updates the plan.'
      : 'Dismissing this leaves the plan as it is.';
  }
  const scope = open === planReplyPosition(replies, reply).total ? 'all' : 'the last';
  return `${prefix}The plan updates once ${scope} ${open} replies are finished.`;
}

// --- Deck ------------------------------------------------------------------------

export function decisionCardKey(decisionId: string): string {
  return `decision:${decisionId}`;
}
