
export interface SelectionRectLike {
  top: number;
  left: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
}

export interface PopoverSize {
  width: number;
  height: number;
}

export interface PopoverPosition {
  top: number;
  left: number;
  placement: 'above' | 'below';
}

export const INLINE_QUOTE_MAX_CHARS = 60;

/**
 * Format highlighted text as a compact inline quote (`“...”`) truncated on a
 * word boundary so the user can write replies directly next to it.
 */
export function formatInlineQuote(text: string, maxLen = INLINE_QUOTE_MAX_CHARS): string {
  const normalized = text.replace(/[“”]/g, '"').replace(/\s+/g, ' ').trim();
  if (!normalized) return '';
  if (normalized.length <= maxLen) return `“${normalized}”`;

  const budget = Math.max(1, maxLen - 1);
  let cut = normalized.slice(0, budget);
  const lastSpace = cut.lastIndexOf(' ');
  if (lastSpace >= Math.floor(budget * 0.5)) {
    cut = cut.slice(0, lastSpace);
  }
  cut = cut.replace(/[\s,;:\-—–(]+$/, '').trimEnd();
  if (!cut) cut = normalized.slice(0, budget).trimEnd();
  return `“${cut}…”`;
}

export interface InlineQuoteInsertion {
  text: string;
  cursorPos: number;
  inserted: boolean;
}

export interface InlineQuoteDeletion {
  text: string;
  cursorPos: number;
  deleted: boolean;
}

/**
 * Atomically delete an inline quote token (`“...”`) when pressing Backspace
 * right after the closing quote, inside the quote, or immediately after the
 * single trailing space added by `insertInlineQuote`.
 */
export function deleteInlineQuoteOnBackspace(
  draft: string,
  selectionStart: number,
  selectionEnd: number
): InlineQuoteDeletion {
  if (!draft || selectionStart !== selectionEnd || selectionStart <= 0) {
    return { text: draft, cursorPos: selectionStart, deleted: false };
  }

  const caret = Math.min(draft.length, selectionStart);
  const quoteRe = /“[^”\n]+”/g;
  let match: RegExpExecArray | null;

  while ((match = quoteRe.exec(draft)) !== null) {
    const qStart = match.index;
    const qEnd = qStart + match[0].length;
    const insideOrAfterClose = caret > qStart && caret <= qEnd;
    const atTrailingSpace = draft[qEnd] === ' ' && caret === qEnd + 1;

    if (!insideOrAfterClose && !atTrailingSpace) continue;

    const before = draft.slice(0, qStart);
    const consumeTrailingSpace =
      atTrailingSpace ||
      (draft[qEnd] === ' ' &&
        (before.length === 0 ||
          before.endsWith('\n') ||
          before.endsWith(' ') ||
          before.endsWith('\t')));
    const removeEnd = consumeTrailingSpace ? qEnd + 1 : qEnd;
    return {
      text: `${before}${draft.slice(removeEnd)}`,
      cursorPos: qStart,
      deleted: true
    };
  }

  return { text: draft, cursorPos: selectionStart, deleted: false };
}

/**
 * Insert a formatted inline quote into a composer draft at the given selection
 * (or end of draft when omitted), leaving the caret right after a trailing
 * space so the user can immediately type next to the quote.
 */
export function insertInlineQuote(
  draft: string,
  quotedText: string,
  selectionStart?: number | null,
  selectionEnd?: number | null,
  maxLen = INLINE_QUOTE_MAX_CHARS
): InlineQuoteInsertion {
  const fallbackPos = draft.length;
  const rawStart = typeof selectionStart === 'number' ? selectionStart : fallbackPos;
  const rawEnd = typeof selectionEnd === 'number' ? selectionEnd : rawStart;
  const start = Math.max(0, Math.min(draft.length, Math.min(rawStart, rawEnd)));
  const end = Math.max(0, Math.min(draft.length, Math.max(rawStart, rawEnd)));

  const token = formatInlineQuote(quotedText, maxLen);
  if (!token) {
    return { text: draft, cursorPos: end, inserted: false };
  }

  const before = draft.slice(0, start);
  const after = draft.slice(end);
  const leading = before.length > 0 && !/[\s(]$/.test(before) ? ' ' : '';

  if (after.length === 0 || !/^[ \t]/.test(after)) {
    const trailing = ' ';
    const insertedText = `${leading}${token}${trailing}`;
    return {
      text: `${before}${insertedText}${after}`,
      cursorPos: before.length + insertedText.length,
      inserted: true
    };
  }

  const insertedText = `${leading}${token}`;
  return {
    text: `${before}${insertedText}${after}`,
    cursorPos: before.length + insertedText.length + 1,
    inserted: true
  };
}

/**
 * Compute clamped coordinates (relative to the container element) for a floating selection
 * toolbar. Prefers placing the toolbar above the selection and flips below if there is not
 * enough headroom.
 */
export function computeSelectionPopoverPosition(
  selectionRect: SelectionRectLike,
  containerRect: SelectionRectLike,
  popoverSize: PopoverSize,
  gap = 8,
  padding = 8
): PopoverPosition {
  const centerX = selectionRect.left + selectionRect.width / 2 - containerRect.left;
  const maxLeft = Math.max(padding, containerRect.width - popoverSize.width - padding);
  const left = Math.min(maxLeft, Math.max(padding, centerX - popoverSize.width / 2));

  const spaceAbove = selectionRect.top - containerRect.top;
  const neededAbove = popoverSize.height + gap + padding;
  if (spaceAbove >= neededAbove) {
    return {
      top: selectionRect.top - containerRect.top - popoverSize.height - gap,
      left,
      placement: 'above'
    };
  }

  const belowTop = selectionRect.bottom - containerRect.top + gap;
  const maxTop = Math.max(padding, containerRect.height - popoverSize.height - padding);
  return {
    top: Math.min(maxTop, Math.max(padding, belowTop)),
    left,
    placement: 'below'
  };
}
