import type {
  OrchArtifactKind,
  OrchArtifactSideChat,
  OrchArtifactSideChatEdit,
  OrchSideChatQuote
} from './types';

function compareArtifactSideChats(a: OrchArtifactSideChat, b: OrchArtifactSideChat): number {
  if (a.position !== b.position) return a.position - b.position;
  return a.created_at.localeCompare(b.created_at);
}

function truncateText(text: string, maxLen: number): string {
  const normalized = text.replace(/\s+/g, ' ').trim();
  if (!normalized) return '';
  if (normalized.length <= maxLen) return normalized;
  return `${normalized.slice(0, Math.max(1, maxLen - 1)).trimEnd()}…`;
}

export function sideChatsForArtifact(
  list: readonly OrchArtifactSideChat[],
  artifactId: string
): OrchArtifactSideChat[] {
  return list
    .filter((chat) => chat.artifact_id === artifactId && chat.status !== 'discarded')
    .sort(compareArtifactSideChats);
}

export function upsertArtifactSideChat(
  list: readonly OrchArtifactSideChat[],
  incoming: OrchArtifactSideChat
): OrchArtifactSideChat[] {
  const idx = list.findIndex((chat) => chat.id === incoming.id);
  const next = list.slice();
  if (idx >= 0) {
    next[idx] = incoming;
  } else {
    next.push(incoming);
  }
  return next.sort(compareArtifactSideChats);
}

export function activeArtifactSideChatEdits(
  sideChat: OrchArtifactSideChat | null | undefined
): OrchArtifactSideChatEdit[] {
  if (!sideChat) return [];
  return sideChat.edits.filter((edit) => !edit.undone);
}

export function activeArtifactEditCount(sideChat: OrchArtifactSideChat | null | undefined): number {
  return activeArtifactSideChatEdits(sideChat).length;
}

export function hasUnappliedArtifactEdits(
  sideChat: OrchArtifactSideChat | null | undefined
): boolean {
  return Boolean(sideChat && sideChat.status === 'open' && activeArtifactEditCount(sideChat) > 0);
}

export function groupArtifactEditsByMessage(sideChat: OrchArtifactSideChat | null | undefined): {
  byMessageId: Record<string, OrchArtifactSideChatEdit[]>;
  unlinked: OrchArtifactSideChatEdit[];
} {
  const byMessageId: Record<string, OrchArtifactSideChatEdit[]> = {};
  const unlinked: OrchArtifactSideChatEdit[] = [];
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

export function nextArtifactSideChatAfterDiscard(
  list: readonly OrchArtifactSideChat[],
  artifactId: string,
  discardedId: string
): string | null {
  const remaining = sideChatsForArtifact(list, artifactId).filter(
    (chat) => chat.id !== discardedId
  );
  return remaining[remaining.length - 1]?.id ?? null;
}

export function deriveArtifactSideChatTitle(
  anchor: OrchSideChatQuote | null | undefined,
  artifactTitle?: string | null,
  maxLen = 28
): string {
  const candidate =
    anchor?.kind === 'element'
      ? anchor.element_label || anchor.label || anchor.selector || artifactTitle
      : anchor?.kind === 'text'
        ? anchor.text || anchor.label || artifactTitle
        : artifactTitle;
  const truncated = truncateText(candidate ?? '', maxLen);
  return truncated || 'Side chat';
}

export function formatQuoteChipLabel(quote: OrchSideChatQuote, maxLen = 36): string {
  if (quote.kind === 'element') {
    const raw =
      quote.element_label?.trim() || quote.label?.trim() || quote.selector?.trim() || 'Element';
    const prefix = 'Inspect · ';
    const stripped = raw.startsWith(prefix) ? raw.slice(prefix.length) : raw;
    const budget = Math.max(8, maxLen - prefix.length);
    return `${prefix}${truncateText(stripped, budget)}`;
  }
  const raw = quote.text ?? quote.label ?? '';
  const truncated = truncateText(raw, Math.max(6, maxLen - 2));
  return truncated ? `“${truncated}”` : 'Quote';
}

function quoteDedupeKey(quote: OrchSideChatQuote): string {
  const selector = (quote.selector ?? '').trim();
  const text = (quote.text ?? '').replace(/\s+/g, ' ').trim();
  if (!selector && !text) {
    return `${quote.kind}\0\0\0${(quote.label ?? '').replace(/\s+/g, ' ').trim()}`;
  }
  return `${quote.kind}\0${selector}\0${text}`;
}

export function dedupeSideChatQuotes(
  existing: readonly OrchSideChatQuote[],
  incoming: OrchSideChatQuote | readonly OrchSideChatQuote[]
): OrchSideChatQuote[] {
  const seen = new Set<string>();
  const result: OrchSideChatQuote[] = [];
  const additions = Array.isArray(incoming) ? incoming : [incoming];
  for (const quote of [...existing, ...additions]) {
    const key = quoteDedupeKey(quote);
    if (seen.has(key)) continue;
    seen.add(key);
    result.push(quote);
  }
  return result;
}

export function starterPromptsForArtifactKind(kind: OrchArtifactKind): string[] {
  switch (kind) {
    case 'design':
    case 'mockup':
      return ['Critique the layout & hierarchy', 'Refine this element live'];
    case 'image':
      return ['Spot visual or alignment issues', 'Suggest what to improve'];
    case 'video':
      return ['Summarize what to verify here', 'Suggest next steps for the thread'];
    case 'spec':
    case 'doc':
    case 'mermaid':
    case 'script':
      return ['Explain the trade-offs here', 'Refine this section live'];
    default:
      return ['Explain this artifact', 'Suggest what to improve'];
  }
}
