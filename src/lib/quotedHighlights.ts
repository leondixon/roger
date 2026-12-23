export type QuotedHighlightSource = 'transcript' | 'question-card';
export type QuotedHighlightDestination = 'composer' | 'question-card';

export interface RangeAnchorData {
  exactText: string;
  startOffset: number | null;
  endOffset: number | null;
  prefix: string;
  suffix: string;
}

export interface QuotedHighlightAnchor extends RangeAnchorData {
  id: string;
  chatId: string;
  source: QuotedHighlightSource;
  destination: QuotedHighlightDestination;
  messageId: string | null;
  quoteToken: string;
}

export const CHAT_QUOTED_HIGHLIGHT_NAME = 'chat-quoted-draft';
export const QUOTED_HIGHLIGHTS_STORAGE_KEY = 'roger.quotedHighlights';

const ANCHOR_CONTEXT_CHARS = 32;
const MAX_STORED_CHATS = 50;

interface TextMatch {
  start: number;
  end: number;
}

function commonSuffixLength(a: string, b: string): number {
  let count = 0;
  let ia = a.length - 1;
  let ib = b.length - 1;
  while (ia >= 0 && ib >= 0 && a[ia] === b[ib]) {
    count += 1;
    ia -= 1;
    ib -= 1;
  }
  return count;
}

function commonPrefixLength(a: string, b: string): number {
  let count = 0;
  const max = Math.min(a.length, b.length);
  while (count < max && a[count] === b[count]) {
    count += 1;
  }
  return count;
}

function scoreContextMatch(
  fullText: string,
  start: number,
  end: number,
  prefix: string,
  suffix: string
): number {
  const before = prefix
    ? fullText.slice(Math.max(0, start - prefix.length), start)
    : '';
  const after = suffix
    ? fullText.slice(end, Math.min(fullText.length, end + suffix.length))
    : '';
  return commonSuffixLength(before, prefix) + commonPrefixLength(after, suffix);
}

function scoreNormalizedContextMatch(
  fullText: string,
  start: number,
  end: number,
  prefix: string,
  suffix: string
): number {
  const windowPad = 64;
  const normPrefix = prefix.replace(/\s+/g, ' ').trimEnd();
  const normSuffix = suffix.replace(/\s+/g, ' ').trimStart();
  const before = normPrefix
    ? fullText
        .slice(Math.max(0, start - Math.max(windowPad, prefix.length * 2)), start)
        .replace(/\s+/g, ' ')
        .trimEnd()
    : '';
  const after = normSuffix
    ? fullText
        .slice(end, Math.min(fullText.length, end + Math.max(windowPad, suffix.length * 2)))
        .replace(/\s+/g, ' ')
        .trimStart()
    : '';
  return commonSuffixLength(before, normPrefix) + commonPrefixLength(after, normSuffix);
}

function pickBestCandidate(
  candidates: TextMatch[],
  anchor: RangeAnchorData,
  scorer: (start: number, end: number) => number
): TextMatch | null {
  if (candidates.length === 0) return null;
  if (candidates.length === 1) return candidates[0];

  let best = candidates[0];
  let bestScore = scorer(best.start, best.end);
  let bestDist =
    anchor.startOffset != null ? Math.abs(best.start - anchor.startOffset) : Infinity;

  for (let i = 1; i < candidates.length; i++) {
    const cand = candidates[i];
    const score = scorer(cand.start, cand.end);
    const dist =
      anchor.startOffset != null ? Math.abs(cand.start - anchor.startOffset) : Infinity;
    if (score > bestScore || (score === bestScore && dist < bestDist)) {
      best = cand;
      bestScore = score;
      bestDist = dist;
    }
  }
  return best;
}

function buildNormalizedTextMap(fullText: string): {
  text: string;
  origStarts: number[];
  origEnds: number[];
} {
  const chars: string[] = [];
  const origStarts: number[] = [];
  const origEnds: number[] = [];

  let i = 0;
  while (i < fullText.length) {
    if (/\s/.test(fullText[i])) {
      const runStart = i;
      while (i < fullText.length && /\s/.test(fullText[i])) {
        i += 1;
      }
      if (chars.length > 0 && i < fullText.length) {
        chars.push(' ');
        origStarts.push(runStart);
        origEnds.push(i);
      }
    } else {
      chars.push(fullText[i]);
      origStarts.push(i);
      origEnds.push(i + 1);
      i += 1;
    }
  }

  return { text: chars.join(''), origStarts, origEnds };
}

/**
 * Resolve a stored text anchor back to `[start, end)` character offsets within `fullText`.
 * Checks exact offsets first, then context-scored exact substring matches, then a
 * whitespace-normalized fallback so highlights survive streaming-to-final markdown re-renders.
 */
export function resolveTextOffsetInText(
  fullText: string,
  anchor: RangeAnchorData
): TextMatch | null {
  if (!fullText || !anchor.exactText) return null;

  if (
    anchor.startOffset != null &&
    anchor.endOffset != null &&
    anchor.startOffset >= 0 &&
    anchor.endOffset > anchor.startOffset &&
    anchor.endOffset <= fullText.length &&
    fullText.slice(anchor.startOffset, anchor.endOffset) === anchor.exactText
  ) {
    return { start: anchor.startOffset, end: anchor.endOffset };
  }

  const exactCandidates: TextMatch[] = [];
  let searchFrom = 0;
  while (searchFrom <= fullText.length - anchor.exactText.length) {
    const idx = fullText.indexOf(anchor.exactText, searchFrom);
    if (idx === -1) break;
    exactCandidates.push({ start: idx, end: idx + anchor.exactText.length });
    searchFrom = idx + 1;
  }
  if (exactCandidates.length > 0) {
    return pickBestCandidate(exactCandidates, anchor, (start, end) =>
      scoreContextMatch(fullText, start, end, anchor.prefix, anchor.suffix)
    );
  }

  const normalizedTarget = anchor.exactText.replace(/\s+/g, ' ').trim();
  if (!normalizedTarget) return null;

  const mapped = buildNormalizedTextMap(fullText);
  if (!mapped.text) return null;

  const normCandidates: TextMatch[] = [];
  let normFrom = 0;
  while (normFrom <= mapped.text.length - normalizedTarget.length) {
    const idx = mapped.text.indexOf(normalizedTarget, normFrom);
    if (idx === -1) break;
    normCandidates.push({
      start: mapped.origStarts[idx],
      end: mapped.origEnds[idx + normalizedTarget.length - 1]
    });
    normFrom = idx + 1;
  }
  if (normCandidates.length === 0) return null;

  return pickBestCandidate(normCandidates, anchor, (start, end) =>
    scoreNormalizedContextMatch(fullText, start, end, anchor.prefix, anchor.suffix)
  );
}

function countNonOverlappingOccurrences(haystack: string, needle: string): number {
  if (!haystack || !needle) return 0;
  let count = 0;
  let idx = 0;
  while (idx <= haystack.length - needle.length) {
    const found = haystack.indexOf(needle, idx);
    if (found === -1) break;
    count += 1;
    idx = found + needle.length;
  }
  return count;
}

/**
 * Reconcile persisted anchors for a single destination against the current draft text.
 * Anchors for other destinations are left untouched. Returns the original array reference
 * when nothing is removed so reactive effects do not needlessly re-run.
 */
export function reconcileQuotedAnchorsWithDraft(
  anchors: QuotedHighlightAnchor[],
  draftText: string,
  destination: QuotedHighlightDestination
): QuotedHighlightAnchor[] {
  if (anchors.length === 0) return anchors;

  const remainingByToken = new Map<string, number>();
  for (const anchor of anchors) {
    if (anchor.destination !== destination) continue;
    if (!remainingByToken.has(anchor.quoteToken)) {
      remainingByToken.set(
        anchor.quoteToken,
        draftText ? countNonOverlappingOccurrences(draftText, anchor.quoteToken) : 0
      );
    }
  }

  let changed = false;
  const next: QuotedHighlightAnchor[] = [];
  for (const anchor of anchors) {
    if (anchor.destination !== destination) {
      next.push(anchor);
      continue;
    }
    const remaining = remainingByToken.get(anchor.quoteToken) ?? 0;
    if (remaining > 0) {
      remainingByToken.set(anchor.quoteToken, remaining - 1);
      next.push(anchor);
    } else {
      changed = true;
    }
  }

  return changed ? next : anchors;
}

function collectContainerText(container: Element): { nodes: Text[]; fullText: string } {
  const doc = container.ownerDocument;
  const walker = doc.createTreeWalker(container, NodeFilter.SHOW_TEXT);
  const nodes: Text[] = [];
  let fullText = '';
  let current = walker.nextNode();
  while (current) {
    const textNode = current as Text;
    nodes.push(textNode);
    fullText += textNode.data;
    current = walker.nextNode();
  }
  return { nodes, fullText };
}

function resolveBoundaryTextOffset(
  container: Element,
  nodes: Text[],
  fullTextLength: number,
  boundaryNode: Node,
  boundaryOffset: number
): number | null {
  if (!container.contains(boundaryNode)) {
    const rel = container.compareDocumentPosition(boundaryNode);
    if (rel & Node.DOCUMENT_POSITION_PRECEDING) return 0;
    if (rel & Node.DOCUMENT_POSITION_FOLLOWING) return fullTextLength;
    return null;
  }

  if (boundaryNode.nodeType === Node.TEXT_NODE) {
    let pos = 0;
    for (const textNode of nodes) {
      if (textNode === boundaryNode) {
        return pos + Math.max(0, Math.min(boundaryOffset, textNode.data.length));
      }
      pos += textNode.data.length;
    }
    return null;
  }

  const doc = container.ownerDocument;
  const boundaryRange = doc.createRange();
  try {
    boundaryRange.setStart(boundaryNode, boundaryOffset);
    boundaryRange.collapse(true);
  } catch {
    return null;
  }

  let pos = 0;
  for (const textNode of nodes) {
    if (boundaryRange.comparePoint(textNode, 0) >= 0) {
      return pos;
    }
    pos += textNode.data.length;
  }
  return fullTextLength;
}

/**
 * Extract a trimmed text-offset anchor (with surrounding context) for a DOM `Range`
 * inside `container`. Handles both text and element range endpoints.
 */
export function extractRangeAnchor(range: Range, container: Element): RangeAnchorData | null {
  if (typeof document === 'undefined') return null;

  const { nodes, fullText } = collectContainerText(container);
  if (!fullText) return null;

  const rawStart = resolveBoundaryTextOffset(
    container,
    nodes,
    fullText.length,
    range.startContainer,
    range.startOffset
  );
  const rawEnd = resolveBoundaryTextOffset(
    container,
    nodes,
    fullText.length,
    range.endContainer,
    range.endOffset
  );
  if (rawStart == null || rawEnd == null || rawEnd <= rawStart) return null;

  const rawSlice = fullText.slice(rawStart, rawEnd);
  const leadingWs = rawSlice.length - rawSlice.trimStart().length;
  const trailingWs = rawSlice.length - rawSlice.trimEnd().length;
  const startOffset = rawStart + leadingWs;
  const endOffset = rawEnd - trailingWs;
  if (endOffset <= startOffset) return null;

  return {
    exactText: fullText.slice(startOffset, endOffset),
    startOffset,
    endOffset,
    prefix: fullText.slice(Math.max(0, startOffset - ANCHOR_CONTEXT_CHARS), startOffset),
    suffix: fullText.slice(endOffset, Math.min(fullText.length, endOffset + ANCHOR_CONTEXT_CHARS))
  };
}

/** Map concatenated text offsets `[startOffset, endOffset)` inside `container` back to a DOM `Range`. */
export function createRangeFromOffsets(
  container: Element,
  startOffset: number,
  endOffset: number
): Range | null {
  if (typeof document === 'undefined') return null;
  if (startOffset < 0 || endOffset <= startOffset) return null;

  const doc = container.ownerDocument;
  const walker = doc.createTreeWalker(container, NodeFilter.SHOW_TEXT);
  let pos = 0;
  let startNode: Text | null = null;
  let startNodeOffset = 0;
  let endNode: Text | null = null;
  let endNodeOffset = 0;

  let current = walker.nextNode();
  while (current) {
    const textNode = current as Text;
    const len = textNode.data.length;
    const nodeEnd = pos + len;

    if (!startNode && len > 0 && startOffset >= pos && startOffset < nodeEnd) {
      startNode = textNode;
      startNodeOffset = startOffset - pos;
    }
    if (startNode && !endNode && endOffset > pos && endOffset <= nodeEnd) {
      endNode = textNode;
      endNodeOffset = endOffset - pos;
      break;
    }

    pos = nodeEnd;
    current = walker.nextNode();
  }

  if (!startNode || !endNode) return null;

  const range = doc.createRange();
  range.setStart(startNode, startNodeOffset);
  range.setEnd(endNode, endNodeOffset);
  return range;
}

function resolveAnchorInContainer(container: Element | null, anchor: RangeAnchorData): Range | null {
  if (!container) return null;
  const { fullText } = collectContainerText(container);
  const match = resolveTextOffsetInText(fullText, anchor);
  if (!match) return null;
  return createRangeFromOffsets(container, match.start, match.end);
}

/** Resolve a quoted highlight anchor against the active transcript and question card roots. */
export function resolveAnchorToRange(
  anchor: QuotedHighlightAnchor,
  roots: { messagesInnerEl: HTMLElement | null; questionCardWrapEl: HTMLElement | null }
): Range | null {
  if (anchor.source === 'question-card') {
    return resolveAnchorInContainer(roots.questionCardWrapEl, anchor);
  }

  if (anchor.messageId && roots.messagesInnerEl) {
    const msgEl = roots.messagesInnerEl.querySelector(
      `[data-message-id="${CSS.escape(anchor.messageId)}"]`
    );
    const range = resolveAnchorInContainer(msgEl, anchor);
    if (range) return range;
  }

  return resolveAnchorInContainer(roots.messagesInnerEl, anchor);
}

const rangesByPane = new Map<string, Range[]>();

function syncGlobalHighlight(): void {
  if (typeof CSS === 'undefined' || !('highlights' in CSS) || typeof Highlight === 'undefined') {
    return;
  }
  const allRanges: Range[] = [];
  for (const ranges of rangesByPane.values()) {
    for (const range of ranges) {
      allRanges.push(range);
    }
  }
  if (allRanges.length === 0) {
    CSS.highlights.delete(CHAT_QUOTED_HIGHLIGHT_NAME);
  } else {
    CSS.highlights.set(CHAT_QUOTED_HIGHLIGHT_NAME, new Highlight(...allRanges));
  }
}

export function setPaneQuotedHighlightRanges(paneKey: string, ranges: Range[]): void {
  if (ranges.length === 0) {
    if (!rangesByPane.has(paneKey)) return;
    rangesByPane.delete(paneKey);
  } else {
    rangesByPane.set(paneKey, ranges);
  }
  syncGlobalHighlight();
}

export function clearPaneQuotedHighlightRanges(paneKey: string): void {
  if (!rangesByPane.has(paneKey)) return;
  rangesByPane.delete(paneKey);
  syncGlobalHighlight();
}

function isQuotedHighlightSource(value: unknown): value is QuotedHighlightSource {
  return value === 'transcript' || value === 'question-card';
}

function isQuotedHighlightDestination(value: unknown): value is QuotedHighlightDestination {
  return value === 'composer' || value === 'question-card';
}

function normalizeAnchor(value: unknown): QuotedHighlightAnchor | null {
  if (!value || typeof value !== 'object') return null;
  const obj = value as Record<string, unknown>;
  if (
    typeof obj.id !== 'string' ||
    !obj.id.trim() ||
    typeof obj.chatId !== 'string' ||
    !obj.chatId.trim() ||
    !isQuotedHighlightSource(obj.source) ||
    !isQuotedHighlightDestination(obj.destination) ||
    typeof obj.exactText !== 'string' ||
    !obj.exactText ||
    typeof obj.quoteToken !== 'string' ||
    !obj.quoteToken
  ) {
    return null;
  }
  const startOffset =
    typeof obj.startOffset === 'number' && Number.isFinite(obj.startOffset) && obj.startOffset >= 0
      ? obj.startOffset
      : null;
  const endOffset =
    typeof obj.endOffset === 'number' && Number.isFinite(obj.endOffset) && obj.endOffset >= 0
      ? obj.endOffset
      : null;
  return {
    id: obj.id,
    chatId: obj.chatId,
    source: obj.source,
    destination: obj.destination,
    messageId: typeof obj.messageId === 'string' && obj.messageId.trim() ? obj.messageId : null,
    quoteToken: obj.quoteToken,
    exactText: obj.exactText,
    startOffset,
    endOffset,
    prefix: typeof obj.prefix === 'string' ? obj.prefix : '',
    suffix: typeof obj.suffix === 'string' ? obj.suffix : ''
  };
}

export function loadQuotedHighlightsMap(
  storageKey = QUOTED_HIGHLIGHTS_STORAGE_KEY
): Record<string, QuotedHighlightAnchor[]> {
  try {
    if (typeof localStorage === 'undefined') return {};
    const raw = localStorage.getItem(storageKey);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object') return {};
    const result: Record<string, QuotedHighlightAnchor[]> = {};
    for (const [chatId, list] of Object.entries(parsed as Record<string, unknown>)) {
      if (!Array.isArray(list) || !chatId.trim()) continue;
      const valid = list
        .map((item) => normalizeAnchor(item))
        .filter((item): item is QuotedHighlightAnchor => item !== null);
      if (valid.length > 0) {
        result[chatId] = valid;
      }
    }
    return result;
  } catch {
    return {};
  }
}

export function saveQuotedHighlightsMap(
  map: Record<string, QuotedHighlightAnchor[]>,
  storageKey = QUOTED_HIGHLIGHTS_STORAGE_KEY
): void {
  try {
    if (typeof localStorage === 'undefined') return;
    const entries = Object.entries(map).filter(
      ([chatId, anchors]) => Boolean(chatId.trim()) && Array.isArray(anchors) && anchors.length > 0
    );
    if (entries.length === 0) {
      localStorage.removeItem(storageKey);
      return;
    }
    const trimmed =
      entries.length > MAX_STORED_CHATS
        ? Object.fromEntries(entries.slice(entries.length - MAX_STORED_CHATS))
        : Object.fromEntries(entries);
    localStorage.setItem(storageKey, JSON.stringify(trimmed));
  } catch {
    // ignore storage errors
  }
}
