import { stripMarkdownForPlainText } from './markdown';
import { stripStatusRefs } from './markdownInline';
import { curateCardArtifacts } from './orchestratorArtifacts';
import {
  DEFAULT_STAGE2_BUILD_AGENT,
  DEFAULT_STAGE2_BUILD_MODEL
} from './models';
import type {
  OrchArtifact,
  OrchDecision,
  OrchDecisionAction,
  OrchDecisionQuestion,
  OrchTask
} from './types';

export const PLAN_OTHER_OPTION_ID = '__other__';
export const UNANCHORED_SECTION_ID = '__unanchored__';

export interface PlanQuestionAnswerState {
  optionId: string;
  customText: string;
  note: string;
}

export interface PlanMarkdownSection {
  id: string;
  slug: string;
  level: number;
  heading: string;
  body: string;
}

export type PlanWalkthroughStep =
  | { kind: 'plan'; index: number; label: string }
  | {
      kind: 'decision';
      index: number;
      questionIndex: number;
      question: OrchDecisionQuestion;
      label: string;
    }
  | { kind: 'approve'; index: number; label: string };

export interface PlanMarkdownParseOptions {
  /**
   * Title already shown in the Plan Card header. When provided, a redundant leading
   * top-level `#` heading (matching this title or serving as the document's single
   * top-level `#` banner) is stripped before splitting into walkthrough sections.
   */
  headerTitle?: string | null;
}

export function isPlanDecision(
  decision: Pick<OrchDecision, 'kind'> | null | undefined
): boolean {
  return decision?.kind === 'plan';
}

export function getPlanQuestions(
  decision: Pick<OrchDecision, 'kind' | 'questions'> | null | undefined
): OrchDecisionQuestion[] {
  if (!decision || decision.kind !== 'plan' || !Array.isArray(decision.questions)) {
    return [];
  }
  return decision.questions.filter((q) => Boolean(q && q.prompt?.trim()));
}

/** Pick the primary Markdown Plan document (`spec` preferred, `doc` fallback). */
export function pickPrimaryPlanArtifact(
  artifacts: readonly OrchArtifact[]
): OrchArtifact | null {
  const hasPayload = (art: OrchArtifact) =>
    Boolean((art.content && art.content.trim().length > 0) || (art.path && art.path.trim().length > 0));
  const spec = artifacts.find((a) => a.kind === 'spec' && hasPayload(a));
  if (spec) return spec;
  const doc = artifacts.find((a) => a.kind === 'doc' && hasPayload(a));
  return doc ?? null;
}

/** Inline content, or the workspace file loaded for an artifact that only has a path. */
export function planDocumentText(
  artifact: OrchArtifact | null,
  loadedText: Readonly<Record<string, string>>
): string {
  if (!artifact) return '';
  if (artifact.content && artifact.content.trim().length > 0) return artifact.content;
  return loadedText[artifact.id] ?? '';
}

/**
 * True when a completed thread is a read-only Audit/Research task (no code changes)
 * that produced document/spec/diagram artifacts suitable for launching follow-up Plan threads.
 */
export function isReadOnlyAuditTask(
  task: Pick<OrchTask, 'worktree_path' | 'suggested_actions' | 'changed_code'> | null | undefined,
  artifacts: readonly OrchArtifact[]
): boolean {
  if (!task || task.changed_code) return false;
  const hasWorktree = Boolean(task.worktree_path && task.worktree_path.trim().length > 0);
  if (hasWorktree) return false;
  if (Array.isArray(task.suggested_actions) && task.suggested_actions.length > 0) return true;
  return artifacts.some(
    (a) => a.kind === 'doc' || a.kind === 'spec' || a.kind === 'mermaid'
  );
}

export function normalizePlanHeading(raw: string): string {
  return raw
    .toLowerCase()
    .replace(/^#+\s*/, '')
    .replace(/^\d+(?:\.\d+)*[\).:\-]\s*/, '')
    .replace(/[*_`~]/g, '')
    .replace(/[^a-z0-9\s]+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

export function slugifyPlanHeading(raw: string, fallbackIndex: number): string {
  const norm = normalizePlanHeading(raw);
  if (!norm) return `section-${fallbackIndex + 1}`;
  return norm.replace(/\s+/g, '-').slice(0, 64);
}

function normalizePlanTitleForCompare(raw: string): string {
  return raw
    .trim()
    .replace(/^#+\s*/, '')
    .replace(/[*_`~]/g, '')
    .replace(/^plan\s*[:\-–—]\s*/i, '')
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s]+/gu, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

/**
 * Strip a redundant leading top-level H1 (`# ...`) from Plan markdown when rendering
 * inside a Plan Card whose header already displays `headerTitle`.
 *
 * Strips the leading `# ...` heading when:
 * - it matches `headerTitle` (case-insensitively, ignoring whitespace/punctuation and
 *   `Plan:` prefix differences), OR
 * - it is the document's only top-level `#` heading (outside fenced code blocks) while a
 *   Plan Card `headerTitle` is present.
 *
 * Distinct subheadings (`## ...`, `### ...`) and multi-H1 section documents are preserved.
 */
export function stripRedundantPlanLeadingH1(
  markdown: string,
  headerTitle?: string | null
): string {
  const normalizedHeader = headerTitle?.trim() ? normalizePlanTitleForCompare(headerTitle) : '';
  if (!normalizedHeader) return markdown;

  const lines = markdown.replace(/\r\n/g, '\n').split('\n');
  let firstNonEmptyIdx = -1;
  for (let i = 0; i < lines.length; i++) {
    if (lines[i].trim().length > 0) {
      firstNonEmptyIdx = i;
      break;
    }
  }
  if (firstNonEmptyIdx < 0) return markdown;

  const leadingH1Match = lines[firstNonEmptyIdx].match(/^#\s+(.+?)\s*#*\s*$/);
  if (!leadingH1Match) return markdown;

  const normalizedH1 = normalizePlanTitleForCompare(leadingH1Match[1]);
  const matchesHeader = Boolean(normalizedH1 && normalizedH1 === normalizedHeader);

  let isSingleTopLevelH1 = false;
  if (!matchesHeader) {
    let h1Count = 1;
    let inFence = false;
    let fenceChar = '';
    for (let i = firstNonEmptyIdx + 1; i < lines.length; i++) {
      const trimmed = lines[i].trim();
      const fenceMatch = trimmed.match(/^(`{3,}|~{3,})/);
      if (fenceMatch) {
        if (!inFence) {
          inFence = true;
          fenceChar = fenceMatch[1][0];
        } else if (trimmed.startsWith(fenceChar.repeat(3))) {
          inFence = false;
          fenceChar = '';
        }
        continue;
      }
      if (!inFence && /^#\s+.+/.test(lines[i])) {
        h1Count++;
        break;
      }
    }
    isSingleTopLevelH1 = h1Count === 1;
  }

  if (!matchesHeader && !isSingleTopLevelH1) {
    return markdown;
  }

  let nextIdx = firstNonEmptyIdx + 1;
  while (nextIdx < lines.length && lines[nextIdx].trim() === '') {
    nextIdx++;
  }
  if (nextIdx < lines.length && /^(?:---+|\*\*\*+|___+)$/.test(lines[nextIdx].trim())) {
    nextIdx++;
    while (nextIdx < lines.length && lines[nextIdx].trim() === '') {
      nextIdx++;
    }
  }

  return lines.slice(nextIdx).join('\n');
}

/**
 * Split a Markdown Plan document into heading-scoped sections (`#` / `##` / `###`),
 * respecting fenced code blocks so `# comments` inside code fences never create sections.
 */
export function parsePlanMarkdownSections(
  markdown: string,
  options?: PlanMarkdownParseOptions
): PlanMarkdownSection[] {
  const effectiveMarkdown = options?.headerTitle
    ? stripRedundantPlanLeadingH1(markdown, options.headerTitle)
    : markdown;
  const lines = effectiveMarkdown.replace(/\r\n/g, '\n').split('\n');
  const rawSections: Array<{ level: number; heading: string; lines: string[] }> = [];
  let current: { level: number; heading: string; lines: string[] } | null = null;
  let inFence = false;
  let fenceChar = '';

  for (const line of lines) {
    const trimmed = line.trim();
    const fenceMatch = trimmed.match(/^(`{3,}|~{3,})/);
    if (fenceMatch) {
      if (!inFence) {
        inFence = true;
        fenceChar = fenceMatch[1][0];
      } else if (trimmed.startsWith(fenceChar.repeat(3))) {
        inFence = false;
        fenceChar = '';
      }
      if (!current) current = { level: 0, heading: '', lines: [] };
      current.lines.push(line);
      continue;
    }

    if (!inFence) {
      const headingMatch = line.match(/^(#{1,3})\s+(.+?)\s*#*\s*$/);
      if (headingMatch) {
        const level = headingMatch[1].length;
        const heading = headingMatch[2].trim();
        // Keep a single top-level H1 banner attached to intro if it has no body yet,
        // otherwise start a new section.
        if (
          level === 1 &&
          rawSections.length === 0 &&
          (!current || current.lines.every((l) => !l.trim()))
        ) {
          current = { level: 1, heading, lines: [] };
          continue;
        }
        if (current) {
          rawSections.push(current);
        }
        current = { level, heading, lines: [] };
        continue;
      }
    }

    if (!current) {
      current = { level: 0, heading: '', lines: [] };
    }
    current.lines.push(line);
  }

  if (current) {
    rawSections.push(current);
  }

  const seenSlugs = new Map<string, number>();
  const out: PlanMarkdownSection[] = [];
  for (let i = 0; i < rawSections.length; i++) {
    const sec = rawSections[i];
    const body = sec.lines.join('\n').trim();
    if (!sec.heading && !body) continue;
    const baseSlug = sec.heading ? slugifyPlanHeading(sec.heading, i) : 'overview';
    const count = seenSlugs.get(baseSlug) ?? 0;
    seenSlugs.set(baseSlug, count + 1);
    const slug = count === 0 ? baseSlug : `${baseSlug}-${count + 1}`;
    out.push({
      id: `plan-sec-${slug}`,
      slug,
      level: sec.level || 2,
      heading: sec.heading || 'Overview',
      body
    });
  }

  return out;
}

const STOP_WORDS = new Set([
  'the',
  'and',
  'for',
  'with',
  'that',
  'this',
  'from',
  'should',
  'would',
  'could',
  'into',
  'when',
  'where',
  'what',
  'which',
  'how',
  'your',
  'have',
  'will',
  'plan',
  'section',
  'option'
]);

function significantTokens(raw: string): Set<string> {
  const norm = normalizePlanHeading(raw);
  const tokens = norm.split(' ').filter((w) => w.length >= 3 && !STOP_WORDS.has(w));
  return new Set(tokens);
}

/**
 * Resolve each Plan open question to the best matching Plan section ID, or
 * `UNANCHORED_SECTION_ID` if no heading matches cleanly.
 */
export function anchorQuestionsToSections(
  sections: readonly Pick<PlanMarkdownSection, 'id' | 'heading' | 'body'>[],
  questions: readonly OrchDecisionQuestion[]
): Record<string, string> {
  const result: Record<string, string> = {};
  if (sections.length === 0) {
    for (const q of questions) result[q.id] = UNANCHORED_SECTION_ID;
    return result;
  }

  const normalizedHeadings = sections.map((s) => ({
    id: s.id,
    norm: normalizePlanHeading(s.heading),
    headingTokens: significantTokens(s.heading),
    bodyTokens: significantTokens(`${s.heading} ${s.body.slice(0, 600)}`)
  }));

  for (const q of questions) {
    const rawTarget = q.section_heading?.trim();
    if (rawTarget) {
      const targetNorm = normalizePlanHeading(rawTarget);
      // 1. Exact normalized heading match
      const exact = normalizedHeadings.find((s) => s.norm && s.norm === targetNorm);
      if (exact) {
        result[q.id] = exact.id;
        continue;
      }
      // 2. Prefix / substring match
      const sub = normalizedHeadings.find(
        (s) => s.norm && targetNorm && (s.norm.includes(targetNorm) || targetNorm.includes(s.norm))
      );
      if (sub) {
        result[q.id] = sub.id;
        continue;
      }
    }

    // 3. Token overlap fallback against explicit section_heading or question prompt
    const queryTokens = significantTokens(rawTarget || q.prompt);
    let bestId: string | null = null;
    let bestScore = 0;
    if (queryTokens.size > 0) {
      for (const sec of normalizedHeadings) {
        let headingHits = 0;
        let bodyHits = 0;
        for (const tok of queryTokens) {
          if (sec.headingTokens.has(tok)) headingHits++;
          else if (sec.bodyTokens.has(tok)) bodyHits++;
        }
        const score = headingHits * 2 + bodyHits * 0.75;
        if (score > bestScore) {
          bestScore = score;
          bestId = sec.id;
        }
      }
    }

    result[q.id] = bestId && bestScore >= 2 ? bestId : UNANCHORED_SECTION_ID;
  }

  return result;
}

export function buildInitialPlanAnswers(
  questions: readonly OrchDecisionQuestion[]
): Record<string, PlanQuestionAnswerState> {
  const out: Record<string, PlanQuestionAnswerState> = {};
  for (const q of questions) {
    const rec = q.options.find((o) => o.recommended) ?? q.options[0] ?? null;
    out[q.id] = {
      optionId: rec ? rec.id : PLAN_OTHER_OPTION_ID,
      customText: '',
      note: ''
    };
  }
  return out;
}

export function getSettledAnswerLabel(
  question: OrchDecisionQuestion,
  entry: PlanQuestionAnswerState | undefined
): string {
  if (!entry) {
    const rec = question.options.find((o) => o.recommended) ?? question.options[0];
    return rec ? rec.label : 'Custom answer';
  }
  if (entry.optionId === PLAN_OTHER_OPTION_ID) {
    return entry.customText.trim() || 'Custom direction';
  }
  const opt = question.options.find((o) => o.id === entry.optionId);
  return opt ? opt.label : entry.customText.trim() || 'Custom direction';
}

export function isQuestionStepValid(
  question: OrchDecisionQuestion,
  entry: PlanQuestionAnswerState | undefined
): boolean {
  if (!entry) return question.options.length > 0;
  if (entry.optionId !== PLAN_OTHER_OPTION_ID) {
    return question.options.some((o) => o.id === entry.optionId);
  }
  return entry.customText.trim().length > 0;
}

export function countQueuedSectionNotes(
  questions: readonly OrchDecisionQuestion[],
  answers: Record<string, PlanQuestionAnswerState>
): number {
  let count = 0;
  for (const q of questions) {
    const entry = answers[q.id];
    if (!entry) continue;
    const text =
      entry.optionId === PLAN_OTHER_OPTION_ID ? entry.customText.trim() : entry.note.trim();
    if (text.length > 0) count++;
  }
  return count;
}

export function formatRevisePlanLabel(queuedSectionNotesCount: number): string {
  if (queuedSectionNotesCount <= 0) return 'Revise Plan';
  return `Revise Plan (${queuedSectionNotesCount} ${queuedSectionNotesCount === 1 ? 'note' : 'notes'})`;
}

/**
 * Whether a revision sent from the Plan or a Decision step still lacks anything to act on
 * (empty, or quotes with no commentary), so the composer should ask for a note first.
 */
export function needsRevisionComment(params: {
  hasStepper: boolean;
  isApproveStep: boolean;
  noteDraft: string;
  readyAttachmentsCount: number;
  queuedSectionNotesCount: number;
}): boolean {
  if (!params.hasStepper || params.isApproveStep) return false;
  const commentary = params.noteDraft.replace(/“[^”\n]+”/g, '').trim();
  return (
    commentary.length === 0 &&
    params.readyAttachmentsCount === 0 &&
    params.queuedSectionNotesCount === 0
  );
}

/**
 * Number of subtle stacked-card edges rendered below the active sub-step:
 * 2 when >= 2 sub-steps remain, 1 when 1 remains, 0 on Confirm Plan.
 */
export function planStackGhostDepth(totalQuestions: number, currentStep: number): 0 | 1 | 2 {
  const remaining = Math.max(0, totalQuestions - currentStep);
  if (remaining >= 2) return 2;
  if (remaining === 1) return 1;
  return 0;
}

/**
 * Build the ordered stepped walkthrough for a Plan Card:
 * - Document-first plan with questions: `Plan → Decision 1 → ... → Decision N → Approve`
 * - Non-document plan with questions: `Decision 1 → ... → Decision N → Approve`
 * - Plans with 0 questions: empty list (single-step view; no stepper needed)
 */
export function buildPlanWalkthroughSteps(params: {
  hasPlanDocument: boolean;
  questions: readonly OrchDecisionQuestion[];
}): PlanWalkthroughStep[] {
  const { hasPlanDocument, questions } = params;
  if (questions.length === 0) return [];

  const steps: PlanWalkthroughStep[] = [];
  if (hasPlanDocument) {
    steps.push({ kind: 'plan', index: 0, label: 'Plan' });
  }
  questions.forEach((question, questionIndex) => {
    steps.push({
      kind: 'decision',
      index: steps.length,
      questionIndex,
      question,
      label: `Decision ${questionIndex + 1}`
    });
  });
  steps.push({ kind: 'approve', index: steps.length, label: 'Approve' });
  return steps;
}

/**
 * Extract a concise plain-text preview (1–2 lines) from a Markdown Plan section body
 * for the collapsed anchored context bar on Decision steps.
 */
export function extractSectionPreview(markdownBody: string, maxChars = 180): string {
  const normalized = stripStatusRefs(markdownBody).replace(/\r\n/g, '\n').trim();
  if (!normalized) return '';

  const lines = normalized.split('\n');
  const proseParts: string[] = [];
  let inFence = false;
  let fenceChar = '';

  for (const rawLine of lines) {
    const trimmed = rawLine.trim();
    const fenceMatch = trimmed.match(/^(`{3,}|~{3,})/);
    if (fenceMatch) {
      if (!inFence) {
        inFence = true;
        fenceChar = fenceMatch[1][0];
      } else if (trimmed.startsWith(fenceChar.repeat(3))) {
        inFence = false;
        fenceChar = '';
      }
      continue;
    }
    if (inFence || !trimmed || /^(?:---+|\*\*\*+|___+)$/.test(trimmed)) continue;

    const withoutBlockMarker = trimmed
      .replace(/^#{1,6}\s+/, '')
      .replace(/^>\s*/, '')
      .replace(/^(?:[-*+]|\d+[.)])\s+/, '');
    const cleaned = stripMarkdownForPlainText(withoutBlockMarker)
      .replace(/\s+/g, ' ')
      .trim();

    if (cleaned) proseParts.push(cleaned);
    if (proseParts.join(' · ').length >= maxChars + 40) break;
  }

  const joined = proseParts.join(' · ').trim();
  if (!joined) return '';
  if (joined.length <= maxChars) return joined;

  const slice = joined.slice(0, maxChars).trimEnd();
  const lastSpace = slice.lastIndexOf(' ');
  const clipped = lastSpace > maxChars * 0.6 ? slice.slice(0, lastSpace) : slice;
  return `${clipped.replace(/[.,;:\-·]+$/, '')}…`;
}

/** Short scannable label for the sub-decision stepper chip. */
export function shortStepLabel(prompt: string, index: number): string {
  const clean = stripStatusRefs(prompt)
    .replace(/\?+$/, '')
    .replace(/^(?:should|how\s+should|when\s+should|which|what|where\s+should|do\s+you\s+want\s+to)\s+/i, '')
    .trim();
  if (!clean) return `Decision ${index + 1}`;
  const words = clean.split(/\s+/).slice(0, 3).join(' ');
  const capped = words.length > 22 ? `${words.slice(0, 21).trimEnd()}…` : words;
  return capped.charAt(0).toUpperCase() + capped.slice(1);
}

export function formatPlanSubmission(params: {
  action: OrchDecisionAction;
  questions: readonly OrchDecisionQuestion[];
  answers: Record<string, PlanQuestionAnswerState>;
  discourse: string;
  selectedOptionLabel?: string | null;
  sectionHeadingsByQuestionId?: Record<string, string>;
}): string {
  const {
    action,
    questions,
    answers,
    discourse,
    selectedOptionLabel = null,
    sectionHeadingsByQuestionId = {}
  } = params;
  const lines: string[] = [];

  if (questions.length > 0) {
    lines.push('Settled decisions:');
    questions.forEach((q, idx) => {
      const entry = answers[q.id];
      const label = getSettledAnswerLabel(q, entry);
      const secHeading = sectionHeadingsByQuestionId[q.id] || q.section_heading?.trim() || '';
      const headingTag = secHeading ? ` [Section: ${secHeading}]` : '';
      lines.push(`${idx + 1}. ${q.prompt}${headingTag}`);
      lines.push(`   Answer: ${label}`);
      const note = entry?.note?.trim();
      if (note && entry?.optionId !== PLAN_OTHER_OPTION_ID) {
        lines.push(`   Note: ${note}`);
      }
    });
  } else if (selectedOptionLabel) {
    lines.push(selectedOptionLabel);
  }

  const trimmedDiscourse = discourse.trim();
  if (trimmedDiscourse) {
    if (lines.length > 0) lines.push('');
    lines.push(action === 'revise' ? 'Requested plan revisions:' : 'Additional guidance:');
    lines.push(trimmedDiscourse);
  }

  if (lines.length === 0) {
    return action === 'revise' ? 'Please revise the plan.' : 'Approved plan — proceed to build.';
  }

  return lines.join('\n');
}

/**
 * Default state for the Stage-2 "Build with Orchestrator (Neon)" toggle on eligible Plan Cards.
 */
export const DEFAULT_USE_ORCHESTRATOR_NEON = true;
export const DEFAULT_USE_STAGE2_BUILD_MODEL = true;

/**
 * Whether a Plan Card can offer the Stage-2 toggle to switch
 * build execution onto the configured Build tier model (default Orchestrator (Opus)).
 */
export function canOfferOrchestratorNeonToggle(params: {
  isPlan: boolean;
  currentTaskModel?: string | null;
  currentTaskAgentId?: string | null;
  antigravityAvailable: boolean;
  targetBuildModel?: string | null;
  targetBuildAgentId?: string | null;
  claudeAvailable?: boolean;
}): boolean {
  if (!params.isPlan) return false;
  const targetModel = (params.targetBuildModel ?? DEFAULT_STAGE2_BUILD_MODEL).trim();
  if (!targetModel) return false;
  const curModel = (params.currentTaskModel || '').trim().toLowerCase();
  if (curModel === targetModel.toLowerCase()) return false;
  const targetAgent = (params.targetBuildAgentId ?? DEFAULT_STAGE2_BUILD_AGENT).trim().toLowerCase();
  const curAgent = (params.currentTaskAgentId || '').trim().toLowerCase();
  if (targetAgent === 'agy') {
    return params.antigravityAvailable || curAgent === 'agy';
  }
  if (targetAgent === 'claude') {
    return (params.claudeAvailable ?? true) || curAgent === 'claude';
  }
  return true;
}

/**
 * Resolve the optional Stage-2 build model override to submit with Plan resolution.
 * - Default (toggle on when eligible): `targetBuildModel` (default `'opus-orchestrator-high'`) unless already on it.
 * - Toggled off (or ineligible): `undefined` (keeps Stage-1 model).
 * - Plan revisions (`action === 'revise'`): always `undefined` (never switches mid-planning).
 */
export function resolvePlanApprovalBuildModel(params: {
  isPlan: boolean;
  action: OrchDecisionAction;
  useOrchestratorNeon: boolean;
  currentTaskModel?: string | null;
  targetBuildModel?: string | null;
}): string | undefined {
  if (!params.isPlan || params.action !== 'approve' || !params.useOrchestratorNeon) {
    return undefined;
  }
  const targetModel = (params.targetBuildModel ?? DEFAULT_STAGE2_BUILD_MODEL).trim();
  if (!targetModel) return undefined;
  const curModel = (params.currentTaskModel || '').trim().toLowerCase();
  if (curModel === targetModel.toLowerCase()) {
    return undefined;
  }
  return targetModel;
}

/** The steps a Plan Card shows, for code outside the card that reads its current step. */
export function buildPlanCardSteps(params: {
  decision: OrchDecision;
  taskArtifacts: readonly OrchArtifact[];
  decisionArtifacts: readonly OrchArtifact[];
  loadedText: Readonly<Record<string, string>>;
}): PlanWalkthroughStep[] {
  const { decision, taskArtifacts, decisionArtifacts, loadedText } = params;
  const artifact = pickPrimaryPlanArtifact(
    curateCardArtifacts({
      taskArtifacts: [...taskArtifacts],
      decisionArtifacts: [...decisionArtifacts],
      decisionId: decision.id
    }).visible
  );
  // A file that has not been read yet counts as a document: the card shows it once it opens.
  const unread = Boolean(artifact?.path && loadedText[artifact.id] === undefined);
  return buildPlanWalkthroughSteps({
    hasPlanDocument: unread || planDocumentText(artifact, loadedText).trim().length > 0,
    questions: getPlanQuestions(decision)
  });
}
