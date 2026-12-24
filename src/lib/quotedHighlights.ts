export interface RangeAnchorData {
  exactText: string;
  startOffset: number | null;
  endOffset: number | null;
  prefix: string;
  suffix: string;
}

const CHAT_QUOTED_HIGHLIGHT_NAME = 'chat-quoted-draft';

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
