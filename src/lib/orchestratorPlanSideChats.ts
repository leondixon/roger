import type {
  OrchDecisionQuestion,
  OrchPlanQuote,
  OrchPlanSideChat,
  OrchPlanSideChatEdit
} from './types';

function compareSideChats(a: OrchPlanSideChat, b: OrchPlanSideChat): number {
  if (a.position !== b.position) return a.position - b.position;
  return a.created_at.localeCompare(b.created_at);
}

export function sideChatsForDecision(
  list: readonly OrchPlanSideChat[],
  decisionId: string
): OrchPlanSideChat[] {
  return list
    .filter((chat) => chat.decision_id === decisionId && chat.status !== 'discarded')
    .sort(compareSideChats);
}

export function upsertPlanSideChat(
  list: readonly OrchPlanSideChat[],
  incoming: OrchPlanSideChat
): OrchPlanSideChat[] {
  const idx = list.findIndex((chat) => chat.id === incoming.id);
  const next = list.slice();
  if (idx >= 0) {
    next[idx] = incoming;
  } else {
    next.push(incoming);
  }
  return next.sort(compareSideChats);
}

export function activeSideChatEdits(
  sideChat: OrchPlanSideChat | null | undefined
): OrchPlanSideChatEdit[] {
  if (!sideChat) return [];
  return sideChat.edits.filter((edit) => !edit.undone);
}

export function activeEditCount(sideChat: OrchPlanSideChat | null | undefined): number {
  return activeSideChatEdits(sideChat).length;
}

export function hasUnmergedEdits(sideChat: OrchPlanSideChat | null | undefined): boolean {
  return Boolean(sideChat && sideChat.status === 'open' && activeEditCount(sideChat) > 0);
}

export function unmergedSideChatsForDecision(
  list: readonly OrchPlanSideChat[],
  decisionId: string
): OrchPlanSideChat[] {
  return sideChatsForDecision(list, decisionId).filter(hasUnmergedEdits);
}

export function resolveEffectivePlanState(params: {
  canonicalMarkdown: string;
  canonicalQuestions: readonly OrchDecisionQuestion[];
  sideChatOpen: boolean;
  activeSideChat: OrchPlanSideChat | null;
  viewingBasePlan: boolean;
}): {
  markdown: string;
  questions: OrchDecisionQuestion[];
  isBranchPreview: boolean;
  activeEditCount: number;
} {
  const { canonicalMarkdown, canonicalQuestions, sideChatOpen, activeSideChat, viewingBasePlan } =
    params;
  const count = activeEditCount(activeSideChat);
  const useBranch = Boolean(
    sideChatOpen && activeSideChat && !viewingBasePlan && activeSideChat.status === 'open'
  );
  if (!useBranch || !activeSideChat) {
    return {
      markdown: canonicalMarkdown,
      questions: canonicalQuestions.slice(),
      isBranchPreview: false,
      activeEditCount: count
    };
  }
  const hasDraftMarkdown = activeSideChat.draft_spec_markdown !== null;
  const hasDraftQuestions = activeSideChat.draft_questions !== null;
  return {
    markdown: hasDraftMarkdown ? activeSideChat.draft_spec_markdown! : canonicalMarkdown,
    questions: hasDraftQuestions ? activeSideChat.draft_questions! : canonicalQuestions.slice(),
    isBranchPreview: count > 0 || hasDraftMarkdown || hasDraftQuestions,
    activeEditCount: count
  };
}

export function deriveSideChatTabTitle(text: string, maxLen = 28): string {
  const normalized = text.replace(/\s+/g, ' ').trim();
  if (!normalized) return 'Side chat';
  if (normalized.length <= maxLen) return normalized;
  return `${normalized.slice(0, Math.max(1, maxLen - 1)).trimEnd()}…`;
}

export function nextSideChatAfterDiscard(
  list: readonly OrchPlanSideChat[],
  decisionId: string,
  discardedId: string
): string | null {
  const remaining = sideChatsForDecision(list, decisionId).filter(
    (chat) => chat.id !== discardedId
  );
  return remaining[remaining.length - 1]?.id ?? null;
}

export function groupEditsByMessage(sideChat: OrchPlanSideChat | null | undefined): {
  byMessageId: Record<string, OrchPlanSideChatEdit[]>;
  unlinked: OrchPlanSideChatEdit[];
} {
  const byMessageId: Record<string, OrchPlanSideChatEdit[]> = {};
  const unlinked: OrchPlanSideChatEdit[] = [];
  if (!sideChat) return { byMessageId, unlinked };
  const messageIds = new Set(sideChat.messages.map((msg) => msg.id));
  for (const edit of sideChat.edits) {
    if (edit.message_id && messageIds.has(edit.message_id)) {
      if (!byMessageId[edit.message_id]) byMessageId[edit.message_id] = [];
      byMessageId[edit.message_id].push(edit);
    } else {
      unlinked.push(edit);
    }
  }
  return { byMessageId, unlinked };
}

export function sideChatHighlightQuote(
  sideChat: OrchPlanSideChat | null | undefined
): OrchPlanQuote | null {
  if (!sideChat || !sideChat.highlight_text.trim()) return null;
  return {
    label: deriveSideChatTabTitle(sideChat.highlight_text),
    text: sideChat.highlight_text,
    section_heading: sideChat.section_heading
  };
}

export function firstEditSectionHeading(
  edit: OrchPlanSideChatEdit,
  sideChat: OrchPlanSideChat | null
): string | null {
  for (const specEdit of edit.spec_edits) {
    if (specEdit.section_heading?.trim()) return specEdit.section_heading.trim();
  }
  return sideChat?.section_heading ?? null;
}
