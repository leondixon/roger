import { stripAcpActivityMarkers, stripMarkdownForPlainText } from './markdown';
import { PLAN_OTHER_OPTION_ID } from './orchestratorPlanCard';
import type { OrchDecisionChatMessage, OrchDecisionOption } from './types';

export const ROOT_DECISION_CHAT_SCOPE = '';

export type DecisionOutcomeMode = 'option' | 'custom' | 'note';

export interface ParsedDecisionOutcome {
  mode: DecisionOutcomeMode;
  optionId: string | null;
  optionLabel: string | null;
  summary: string;
}

export interface ParsedDecisionChatReply {
  bodyMarkdown: string;
  outcome: ParsedDecisionOutcome | null;
  fallbackSummary: string;
}

export interface AppliedDecisionUpdate {
  optionId: string;
  customText?: string;
  note?: string;
  modeUsed: DecisionOutcomeMode;
  feedbackLabel: string;
}

const OUTCOME_TAG_GLOBAL_RE = /<decision-outcome>\s*([\s\S]*?)\s*<\/decision-outcome>/gi;
const UNCLOSED_OUTCOME_TAG_RE = /<decision-outcome\b[\s\S]*$/i;
const PARTIAL_OUTCOME_OPEN_RE = /<\/?d(?:e(?:c(?:i(?:s(?:i(?:o(?:n(?:-(?:o(?:u(?:t(?:c(?:o(?:m(?:e)?)?)?)?)?)?)?)?)?)?)?)?)?)?)?$/i;

function stripMarkdownForSummary(markdown: string): string {
  const withoutFences = markdown.replace(/```[\s\S]*?```/g, ' ');
  const withoutBlockMarkers = withoutFences
    .replace(/^#{1,6}\s+/gm, '')
    .replace(/^>\s?/gm, '')
    .replace(/^(?:[-*+]|\d+[.)])\s+/gm, '');
  return stripMarkdownForPlainText(withoutBlockMarkers)
    .replace(/\s+/g, ' ')
    .trim();
}

function truncateSummary(text: string, maxChars = 320): string {
  const normalized = text.replace(/\s+/g, ' ').trim();
  if (!normalized) return '';
  if (normalized.length <= maxChars) return normalized;
  const slice = normalized.slice(0, Math.max(1, maxChars - 1)).trimEnd();
  const lastSpace = slice.lastIndexOf(' ');
  const clipped = lastSpace > maxChars * 0.6 ? slice.slice(0, lastSpace) : slice;
  return `${clipped.replace(/[,;:\-·]+$/, '')}…`;
}

function deriveFallbackSummary(bodyMarkdown: string): string {
  const blocks = bodyMarkdown
    .replace(/\r\n/g, '\n')
    .split(/\n{2,}/)
    .map((b) => stripMarkdownForSummary(b))
    .filter(Boolean);
  if (blocks.length === 0) return '';
  if (blocks.length === 1) return truncateSummary(blocks[0]);
  const last = blocks[blocks.length - 1];
  if (last.length >= 24 && last.length <= 360) {
    return truncateSummary(last);
  }
  return truncateSummary(blocks[0]);
}

function matchDecisionOption(
  rawIdOrLabel: string | null | undefined,
  options: readonly OrchDecisionOption[]
): OrchDecisionOption | null {
  const needle = rawIdOrLabel?.trim();
  if (!needle) return null;
  const exact = options.find((opt) => opt.id === needle);
  if (exact) return exact;
  const lower = needle.toLowerCase();
  const byIdCi = options.find((opt) => opt.id.toLowerCase() === lower);
  if (byIdCi) return byIdCi;
  return options.find((opt) => opt.label.trim().toLowerCase() === lower) ?? null;
}

function parseOutcomePayload(
  rawInner: string,
  options: readonly OrchDecisionOption[]
): ParsedDecisionOutcome | null {
  let trimmed = rawInner.trim();
  if (!trimmed) return null;
  const fenceMatch = trimmed.match(/^```(?:json)?\s*([\s\S]*?)\s*```$/i);
  if (fenceMatch) {
    trimmed = fenceMatch[1].trim();
  }
  const start = trimmed.indexOf('{');
  const end = trimmed.lastIndexOf('}');
  if (start === -1 || end <= start) return null;
  try {
    const parsed = JSON.parse(trimmed.slice(start, end + 1)) as {
      mode?: unknown;
      option_id?: unknown;
      optionId?: unknown;
      summary?: unknown;
    };
    const rawMode = typeof parsed.mode === 'string' ? parsed.mode.trim().toLowerCase() : '';
    const rawOptId =
      typeof parsed.option_id === 'string'
        ? parsed.option_id
        : typeof parsed.optionId === 'string'
          ? parsed.optionId
          : null;
    const rawSummary = typeof parsed.summary === 'string' ? parsed.summary.trim() : '';
    const matchedOpt = matchDecisionOption(rawOptId, options);

    let mode: DecisionOutcomeMode;
    if (rawMode === 'option' || rawMode === 'custom' || rawMode === 'note') {
      mode = rawMode;
    } else if (matchedOpt) {
      mode = 'option';
    } else {
      mode = 'custom';
    }

    if (mode === 'option' && !matchedOpt) {
      mode = 'custom';
    }

    const summary = truncateSummary(rawSummary || (matchedOpt ? matchedOpt.label : ''), 400);
    if (!summary && !matchedOpt) return null;

    return {
      mode,
      optionId: mode === 'option' && matchedOpt ? matchedOpt.id : null,
      optionLabel: mode === 'option' && matchedOpt ? matchedOpt.label : null,
      summary
    };
  } catch {
    return null;
  }
}

export function parseDecisionChatReply(
  rawContent: string,
  options: readonly OrchDecisionOption[]
): ParsedDecisionChatReply {
  const cleaned = stripAcpActivityMarkers(rawContent ?? '');
  let lastOutcomeInner: string | null = null;
  const matches = [...cleaned.matchAll(OUTCOME_TAG_GLOBAL_RE)];
  if (matches.length > 0) {
    lastOutcomeInner = matches[matches.length - 1][1] ?? null;
  }

  let bodyMarkdown = cleaned
    .replace(OUTCOME_TAG_GLOBAL_RE, '')
    .replace(UNCLOSED_OUTCOME_TAG_RE, '')
    .replace(PARTIAL_OUTCOME_OPEN_RE, '')
    .trim();

  // Remove any leftover trailing blank lines created by stripping the tag.
  bodyMarkdown = bodyMarkdown.replace(/\n{3,}/g, '\n\n').trim();

  const outcome = lastOutcomeInner ? parseOutcomePayload(lastOutcomeInner, options) : null;
  const fallbackSummary = outcome?.summary || deriveFallbackSummary(bodyMarkdown);

  return {
    bodyMarkdown,
    outcome,
    fallbackSummary
  };
}

function appendNoteCleanly(existing: string | null | undefined, incoming: string): string {
  const base = existing?.trim() ?? '';
  const next = incoming.trim();
  if (!next) return base;
  if (!base) return next;
  if (base.toLowerCase().includes(next.toLowerCase())) return base;
  return `${base}\n${next}`;
}

export function resolveSmartApplyAction(params: {
  kind: 'smart' | 'custom' | 'note';
  parsed: ParsedDecisionChatReply;
  editedText?: string | null;
  options: readonly OrchDecisionOption[];
  currentOptionId: string | null;
  existingNote?: string | null;
  allowCustom: boolean;
}): AppliedDecisionUpdate {
  const { kind, parsed, editedText, options, currentOptionId, existingNote, allowCustom } = params;
  const text = (editedText?.trim() || parsed.outcome?.summary || parsed.fallbackSummary || '').trim();
  const currentValidPreset =
    currentOptionId && currentOptionId !== PLAN_OTHER_OPTION_ID
      ? (options.find((o) => o.id === currentOptionId) ?? null)
      : null;
  const fallbackPreset =
    currentValidPreset ?? options.find((o) => o.recommended) ?? options[0] ?? null;

  if (kind === 'custom') {
    if (allowCustom) {
      return {
        optionId: PLAN_OTHER_OPTION_ID,
        customText: text,
        modeUsed: 'custom',
        feedbackLabel: 'Applied as custom direction'
      };
    }
    const targetId = fallbackPreset?.id ?? PLAN_OTHER_OPTION_ID;
    return {
      optionId: targetId,
      note: appendNoteCleanly(existingNote, text),
      modeUsed: 'note',
      feedbackLabel: 'Applied to decision note'
    };
  }

  if (kind === 'note') {
    if (currentOptionId === PLAN_OTHER_OPTION_ID && allowCustom) {
      return {
        optionId: PLAN_OTHER_OPTION_ID,
        customText: appendNoteCleanly(existingNote, text),
        modeUsed: 'custom',
        feedbackLabel: 'Updated custom direction'
      };
    }
    const targetId = fallbackPreset?.id ?? PLAN_OTHER_OPTION_ID;
    return {
      optionId: targetId,
      note: appendNoteCleanly(existingNote, text),
      modeUsed: 'note',
      feedbackLabel: 'Applied to decision note'
    };
  }

  // kind === 'smart'
  const outcome = parsed.outcome;
  if (outcome) {
    if (outcome.mode === 'option' && outcome.optionId) {
      const matched = options.find((o) => o.id === outcome.optionId);
      if (matched) {
        const isRedundant =
          !text || text.toLowerCase() === matched.label.trim().toLowerCase();
        const note = isRedundant ? undefined : text;
        return {
          optionId: matched.id,
          note,
          modeUsed: 'option',
          feedbackLabel: note
            ? `Selected “${matched.label}” with note`
            : `Selected “${matched.label}”`
        };
      }
    }
    if (outcome.mode === 'custom' && allowCustom) {
      return {
        optionId: PLAN_OTHER_OPTION_ID,
        customText: text,
        modeUsed: 'custom',
        feedbackLabel: 'Applied as custom direction'
      };
    }
    if (outcome.mode === 'note') {
      if (currentOptionId === PLAN_OTHER_OPTION_ID && allowCustom) {
        return {
          optionId: PLAN_OTHER_OPTION_ID,
          customText: appendNoteCleanly(existingNote, text),
          modeUsed: 'custom',
          feedbackLabel: 'Updated custom direction'
        };
      }
      const targetId = fallbackPreset?.id ?? PLAN_OTHER_OPTION_ID;
      return {
        optionId: targetId,
        note: appendNoteCleanly(existingNote, text),
        modeUsed: 'note',
        feedbackLabel: 'Applied to decision note'
      };
    }
  }

  // Fallback when no structured outcome tag is present (or option didn't match).
  if (currentValidPreset) {
    return {
      optionId: currentValidPreset.id,
      note: appendNoteCleanly(existingNote, text),
      modeUsed: 'note',
      feedbackLabel: 'Applied to decision note'
    };
  }
  if (allowCustom) {
    return {
      optionId: PLAN_OTHER_OPTION_ID,
      customText: text,
      modeUsed: 'custom',
      feedbackLabel: 'Applied as custom direction'
    };
  }
  return {
    optionId: fallbackPreset?.id ?? PLAN_OTHER_OPTION_ID,
    note: appendNoteCleanly(existingNote, text),
    modeUsed: 'note',
    feedbackLabel: 'Applied to decision note'
  };
}

export function groupDecisionChatMessagesByScope(
  messages: readonly OrchDecisionChatMessage[]
): Record<string, OrchDecisionChatMessage[]> {
  const grouped: Record<string, OrchDecisionChatMessage[]> = {};
  for (const msg of messages) {
    const scope = (msg.question_id ?? '').trim() || ROOT_DECISION_CHAT_SCOPE;
    if (!grouped[scope]) grouped[scope] = [];
    grouped[scope].push(msg);
  }
  return grouped;
}
