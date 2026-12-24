/**
 * Inline Markdown tokenizer: literal spans, links and emphasis.
 *
 * Anything that must survive later passes untouched (code, escapes, built links) is swapped for a
 * slot marker delimited by Unicode noncharacters, which never occur in valid text, so message
 * content cannot forge one.
 */

const SLOT_OPEN = '\uFDD0';
const SLOT_CLOSE = '\uFDD1';
const SLOT_RE = /\uFDD0[A-Z](\d+)\uFDD1/g;

/** B: fenced block, C: inline code, E: escaped or entity character, L: link/image, R: mention or context pill. */
export type SlotKind = 'B' | 'C' | 'E' | 'L' | 'R';

export interface InlineSlot {
  html: string;
  /** Plain text this slot stands for, unescaped. */
  text: string;
}

export function escapeHtml(str: string): string {
  return str
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

const THREAD_REF_RE = /^otask_[A-Za-z0-9_-]+$/;
// The backend rejects a whole batch over one number it cannot parse.
const LINEAR_REF_RE = /^[A-Z][A-Z0-9]{1,9}-\d{1,9}$/;

export function isThreadRef(ref: string): boolean {
  return THREAD_REF_RE.test(ref);
}

export function isStatusRef(ref: string): boolean {
  return isThreadRef(ref) || LINEAR_REF_RE.test(ref);
}

const ARTIFACT_TARGET_RE = /^(?:oart_[A-Za-z0-9_-]+|[a-z0-9][a-z0-9-]{0,39})$/;

export function isArtifactTarget(target: string): boolean {
  return ARTIFACT_TARGET_RE.test(target);
}

export const STATUS_LINK_RE =
  /\[(?<name>(?:\\.|[^\[\]\\\n]|\[[^\[\]\n]*\])*)\]\(\s*(?<scheme>status|artifact):(?<target>[^()\n]*)\)/g;

/** A full thread id in prose, not one that is part of a path, URL, file name or code. */
export const BARE_THREAD_ID_RE =
  /(?<![\p{L}\p{N}_#\\.=\/:@`-])otask_[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}(?![\p{L}\p{N}_=\/`]|-[\p{L}\p{N}]|\.[\p{L}\p{N}])/gu;

export const STATUS_TOKEN_RE = new RegExp(`${STATUS_LINK_RE.source}|${BARE_THREAD_ID_RE.source}`, 'gu');

/** `status_get` escapes these in the links it hands out, because titles may contain brackets. */
export function unescapeLinkName(name: string): string {
  return name.replace(/\\([\\[\]])/g, '$1');
}

export function stripStatusRefs(text: string): string {
  return text.replace(STATUS_LINK_RE, (_, name: string) => unescapeLinkName(name));
}

export function stripSlotMarkers(input: string): string {
  return input.replace(/[\uFDD0\uFDD1]/g, '');
}

export function holdSlot(slots: InlineSlot[], kind: SlotKind, html: string, text: string): string {
  slots.push({ html, text });
  return `${SLOT_OPEN}${kind}${slots.length - 1}${SLOT_CLOSE}`;
}

export function restoreSlotHtml(text: string, slots: InlineSlot[]): string {
  return text.replace(SLOT_RE, (_m, idx: string) => restoreSlotHtml(slots[Number(idx)].html, slots));
}

export function restoreSlotText(text: string, slots: InlineSlot[]): string {
  return text.replace(SLOT_RE, (_m, idx: string) => slots[Number(idx)].text);
}

const ESCAPABLE_RE = /[!-/:-@[-`{-~]/;
const ENTITY_RE = /&(?:#(\d{1,7})|#[xX]([0-9a-fA-F]{1,6})|([a-zA-Z]{2,8}));/y;
const NAMED_ENTITIES: Record<string, string> = {
  amp: '&',
  lt: '<',
  gt: '>',
  quot: '"',
  apos: "'",
  nbsp: '\u00a0',
  ndash: '–',
  mdash: '—',
  hellip: '…',
  bull: '•',
  middot: '·',
  times: '×',
  larr: '←',
  rarr: '→',
  uarr: '↑',
  darr: '↓',
  harr: '↔',
  le: '≤',
  ge: '≥',
  ne: '≠',
  lsquo: '‘',
  rsquo: '’',
  ldquo: '“',
  rdquo: '”',
  copy: '©',
  reg: '®',
  trade: '™',
  deg: '°',
  check: '✓'
};

function decodeEntity(match: RegExpExecArray): string | null {
  if (match[3]) return Object.hasOwn(NAMED_ENTITIES, match[3]) ? NAMED_ENTITIES[match[3]] : null;
  const code = match[1] ? Number.parseInt(match[1], 10) : Number.parseInt(match[2], 16);
  if (code < 32 || code > 0x10ffff || (code >= 0xd800 && code <= 0xdfff)) return null;
  return String.fromCodePoint(code);
}

// A code span may wrap onto the next line, but never past a blank line or into another block.
const SPAN_CROSSES_BLOCK_RE =
  /\n[ \t]*(?:\n|$|[-*+][ \t]|\d{1,9}[.)][ \t]|>|#{1,6}[ \t]|\||\uFDD0B)/;

// Headings and table rows end with their line.
const SINGLE_LINE_BLOCK_RE = /^[ \t]*(?:#{1,6}[ \t]|\|)/;

interface BacktickRun {
  index: number;
  len: number;
}

function hasOddBackslashesBefore(input: string, pos: number): boolean {
  let count = 0;
  let k = pos - 1;
  while (k >= 0 && input[k] === '\\') {
    count += 1;
    k -= 1;
  }
  return (count & 1) === 1;
}

function isLikelyOpenerBacktick(input: string, pos: number): boolean {
  const before = input[pos - 1] ?? '';
  const after = input[pos + 1] ?? '';
  return (!before || /[\s([{"']/.test(before)) && Boolean(after && !/[\s)\]}"'.,;:!?]/.test(after));
}

function isLikelyCloserBacktick(input: string, pos: number): boolean {
  const before = input[pos - 1] ?? '';
  const after = input[pos + 1] ?? '';
  return (
    Boolean(before && !/[\s([{"']/.test(before)) &&
    (!after || /[\s)\]}"'.,;:!?*_~]/.test(after))
  );
}

function stripEscapedBackticks(
  input: string,
  start: number,
  end: number,
  escapedPositions: number[]
): string {
  let out = '';
  let cursor = start;
  for (const pos of escapedPositions) {
    out += input.slice(cursor, pos - 1);
    cursor = pos;
  }
  return out + input.slice(cursor, end);
}

function hasUnmatchedSingleBacktick(
  input: string,
  allRuns: BacktickRun[],
  fromRunIdx: number,
  singleLine: boolean,
  memo: Map<number, boolean>
): boolean {
  let inSpan = false;
  let prevEnd = fromRunIdx > 0 ? allRuns[fromRunIdx - 1].index + allRuns[fromRunIdx - 1].len : 0;
  const visited: number[] = [];

  for (let k = fromRunIdx; k < allRuns.length; k++) {
    const run = allRuns[k];
    const gap = input.slice(prevEnd, run.index);
    if (gap.includes('\n') && (singleLine || SPAN_CROSSES_BLOCK_RE.test(gap))) break;

    if (!inSpan) {
      const cached = memo.get(k);
      if (cached !== undefined) {
        for (const v of visited) memo.set(v, cached);
        return cached;
      }
      visited.push(k);
      const effectiveLen = hasOddBackslashesBefore(input, run.index) ? run.len - 1 : run.len;
      if (effectiveLen === 1) {
        inSpan = true;
      } else if (effectiveLen >= 2) {
        let closeIdx = -1;
        let scanPrev = run.index + run.len;
        for (let m = k + 1; m < allRuns.length; m++) {
          const cand = allRuns[m];
          const innerGap = input.slice(scanPrev, cand.index);
          if (innerGap.includes('\n') && (singleLine || SPAN_CROSSES_BLOCK_RE.test(innerGap))) {
            break;
          }
          if (cand.len === effectiveLen) {
            closeIdx = m;
            break;
          }
          scanPrev = cand.index + cand.len;
        }
        if (closeIdx !== -1) {
          k = closeIdx;
          prevEnd = allRuns[closeIdx].index + allRuns[closeIdx].len;
          continue;
        }
      }
    } else if (run.len === 1) {
      inSpan = false;
    }

    prevEnd = run.index + run.len;
  }

  for (const v of visited) memo.set(v, inSpan);
  return inSpan;
}

// why: models often escape inner backticks inside single-backtick code spans (e.g. `'Authorization': \`Bearer ${tok}\``), which would otherwise close early and invert every later code span in the paragraph.
function resolveEscapedSingleBacktickSpan(
  input: string,
  openIndex: number,
  allRuns: BacktickRun[],
  startRunIdx: number,
  unmatchedMemo: Map<number, boolean>
): { body: string; nextIndex: number } | null {
  const start = openIndex + 1;
  const lineStart = input.slice(input.lastIndexOf('\n', openIndex - 1) + 1, openIndex);
  const singleLine = SINGLE_LINE_BLOCK_RE.test(lineStart);
  const escapedPositions: number[] = [];
  let firstEscapedRunIdx = -1;

  for (let k = startRunIdx; k < allRuns.length; k++) {
    const run = allRuns[k];
    const slice = input.slice(start, run.index);
    if (slice.includes('\n') && (singleLine || SPAN_CROSSES_BLOCK_RE.test(slice))) break;

    const oddBs = hasOddBackslashesBefore(input, run.index);
    if (run.len === 2 && oddBs) {
      escapedPositions.push(run.index);
      return {
        body: stripEscapedBackticks(input, start, run.index + 1, escapedPositions),
        nextIndex: run.index + 2
      };
    }

    if (run.len === 1 && oddBs) {
      if (firstEscapedRunIdx === -1) firstEscapedRunIdx = k;
      escapedPositions.push(run.index);
      continue;
    }

    if (run.len === 1 && !oddBs) {
      if (escapedPositions.length === 0) return null;
      if (isLikelyOpenerBacktick(input, run.index)) return null;
      const breaksCommonMark = hasUnmatchedSingleBacktick(
        input,
        allRuns,
        firstEscapedRunIdx + 1,
        singleLine,
        unmatchedMemo
      );
      if (
        breaksCommonMark ||
        (escapedPositions.length >= 2 && isLikelyCloserBacktick(input, run.index))
      ) {
        return {
          body: stripEscapedBackticks(input, start, run.index, escapedPositions),
          nextIndex: run.index + 1
        };
      }
      return null;
    }
  }

  return null;
}

/** Replaces code spans, backslash escapes and HTML entities in raw (not yet HTML-escaped) text with slots. */
export function protectLiterals(input: string, slots: InlineSlot[]): string {
  const runsByLength = new Map<number, number[]>();
  const allRuns: BacktickRun[] = [];
  for (const run of input.matchAll(/`+/g)) {
    const len = run[0].length;
    allRuns.push({ index: run.index, len });
    const positions = runsByLength.get(len);
    if (positions) positions.push(run.index);
    else runsByLength.set(len, [run.index]);
  }
  const nextRun = new Map<number, number>();
  const unmatchedMemo = new Map<number, boolean>();
  let allRunsCursor = 0;

  let out = '';
  let i = 0;
  while (i < input.length) {
    const ch = input[i];

    if (ch === '\\') {
      const next = input[i + 1] ?? '';
      if (next && ESCAPABLE_RE.test(next)) {
        out += holdSlot(slots, 'E', escapeHtml(next), next);
        i += 2;
        continue;
      }
    } else if (ch === '&') {
      ENTITY_RE.lastIndex = i;
      const match = ENTITY_RE.exec(input);
      const decoded = match ? decodeEntity(match) : null;
      if (match && decoded !== null) {
        out += holdSlot(slots, 'E', escapeHtml(decoded), decoded);
        i += match[0].length;
        continue;
      }
    } else if (ch === '`') {
      let len = 1;
      while (input[i + len] === '`') len += 1;
      const start = i + len;
      if (len === 1) {
        while (allRunsCursor < allRuns.length && allRuns[allRunsCursor].index < start) {
          allRunsCursor += 1;
        }
        const escaped = resolveEscapedSingleBacktickSpan(
          input,
          i,
          allRuns,
          allRunsCursor,
          unmatchedMemo
        );
        if (escaped) {
          const flat = escaped.body.replace(/\n[ \t]*/g, ' ');
          const code =
            flat.startsWith(' ') && flat.endsWith(' ') && flat.trim() ? flat.slice(1, -1) : flat;
          out += holdSlot(slots, 'C', `<code>${escapeHtml(code)}</code>`, code);
          i = escaped.nextIndex;
          continue;
        }
      }
      const positions = runsByLength.get(len) ?? [];
      let cursor = nextRun.get(len) ?? 0;
      while (cursor < positions.length && positions[cursor] < start) cursor += 1;
      nextRun.set(len, cursor);
      const end = positions[cursor];
      const body = end === undefined ? '' : input.slice(start, end);
      const lineStart = input.slice(input.lastIndexOf('\n', i - 1) + 1, i);
      const crossesBlock =
        body.includes('\n') &&
        (SINGLE_LINE_BLOCK_RE.test(lineStart) || SPAN_CROSSES_BLOCK_RE.test(body));
      if (body && !crossesBlock) {
        const flat = body.replace(/\n[ \t]*/g, ' ');
        const code =
          flat.startsWith(' ') && flat.endsWith(' ') && flat.trim() ? flat.slice(1, -1) : flat;
        out += holdSlot(slots, 'C', `<code>${escapeHtml(code)}</code>`, code);
        i = end + len;
        continue;
      }
      out += input.slice(i, start);
      i = start;
      continue;
    }

    out += ch;
    i += 1;
  }
  return out;
}

export interface InlineLink {
  label: string;
  dest: string;
}

const TITLE_SUFFIX_RE = /^([^\n]*?\S)\s+(?:&quot;[^\n]*&quot;|'[^\n]*')$/;
const ANGLE_DEST_RE = /[ \t]*&lt;((?:(?!&lt;|&gt;)[^\n])+)&gt;(?:\s+(?:&quot;[^\n]*?&quot;|'[^\n]*?'))?\s*\)/y;

/** Start index of each bracket mapped to its balanced partner. */
function matchPairs(text: string, open: string, close: string, singleLine: boolean): Map<number, number> {
  const pairs = new Map<number, number>();
  let stack: number[] = [];
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (ch === open) stack.push(i);
    else if (ch === close) {
      const start = stack.pop();
      if (start !== undefined) pairs.set(start, i);
    } else if (singleLine && ch === '\n') stack = [];
  }
  return pairs;
}

/**
 * Replaces `[label](dest "title")` (or `![alt](src)` when `images`) in HTML-escaped text.
 * `render` returns `null` to leave a rejected link as literal text.
 */
export function replaceInlineLinks(
  text: string,
  images: boolean,
  render: (link: InlineLink) => string | null
): string {
  if (!text.includes('](')) return text;
  const brackets = matchPairs(text, '[', ']', false);
  const parens = matchPairs(text, '(', ')', true);
  const opener = images ? '![' : '[';

  let out = '';
  let cursor = 0;
  let at = text.indexOf(opener);
  while (at !== -1) {
    const labelStart = at + opener.length;
    const labelEnd = brackets.get(labelStart - 1);
    let replaced: string | null = null;
    let end = labelStart;

    if (labelEnd !== undefined && text[labelEnd + 1] === '(') {
      const label = text.slice(labelStart, labelEnd);
      ANGLE_DEST_RE.lastIndex = labelEnd + 2;
      const angle = ANGLE_DEST_RE.exec(text);
      const parenEnd = parens.get(labelEnd + 1);
      let dest = '';
      if (angle) {
        dest = angle[1].trim();
        end = ANGLE_DEST_RE.lastIndex;
      } else if (parenEnd !== undefined) {
        const inner = text.slice(labelEnd + 2, parenEnd).trim();
        dest = inner.match(TITLE_SUFFIX_RE)?.[1] ?? inner;
        end = parenEnd + 1;
      }
      // Links cannot nest, so an outer bracket pair around another link stays literal.
      if (dest && (images || (label.trim() && !label.includes('](')))) {
        replaced = render({ label, dest });
      }
    }

    if (replaced === null) {
      out += text.slice(cursor, labelStart);
      cursor = labelStart;
    } else {
      out += text.slice(cursor, at) + replaced;
      cursor = end;
    }
    at = text.indexOf(opener, cursor);
  }
  return out + text.slice(cursor);
}

interface Delimiter {
  ch: string;
  length: number;
  count: number;
  canOpen: boolean;
  canClose: boolean;
  spaceBefore: boolean;
  spaceAfter: boolean;
  closeTags: string;
  openTags: string;
}

const DELIMITER_RE = /\*+|_+|~+/g;
const WORD_CHAR_RE = /[\p{L}\p{N}]/u;
// `__init__.py`, `obj.__class__`, `src/__tests__/a.ts` are identifiers, not bold.
const DUNDER_RE = /__[A-Za-z][A-Za-z0-9]*(?:_[A-Za-z0-9]+)*__/y;
const KNOWN_DUNDER_RE =
  /^__(?:init|main|name|file|dirname|filename|tests|mocks|fixtures|snapshots|proto|typename|dict|all|call|str|repr|len|eq|hash|iter|next|enter|exit|new|del|doc|class|version|pycache|getattr|setattr|getitem|setitem)__$/;
const GLOBSTAR_PATH_RE = /^\/(?:[^\s*]*\/)?\*/;

/** Length of a `__name__` identifier starting at `at`, or 0 when it reads as bold. */
export function dunderLength(text: string, at: number): number {
  DUNDER_RE.lastIndex = at;
  const match = DUNDER_RE.exec(text);
  if (!match) return 0;
  const after = text.slice(at + match[0].length, at + match[0].length + 2);
  const inPath = /[./]/.test(text[at - 1] ?? '') || /^(?:\.\w|\(|\/)/.test(after);
  return inPath || KNOWN_DUNDER_RE.test(match[0]) ? match[0].length : 0;
}

/** Asterisks that belong to globs, wildcards and arithmetic rather than emphasis. */
function isLiteralAsterisk(text: string, at: number, length: number): boolean {
  const before = text[at - 1] ?? ' ';
  const rest = text.slice(at + length, at + length + 256);
  const after = rest[0] ?? ' ';
  if (/\d/.test(before) && /\d/.test(after)) return true;
  if (before === '/' && /[./{]/.test(after)) return true;
  if (length === 2 && GLOBSTAR_PATH_RE.test(rest)) return true;
  if (length !== 1) return false;
  if (before === '/' && /[-_]/.test(after)) return true;
  if (!/\s/.test(before) && /^\.\w/.test(rest)) return true;
  if (/[([{|]/.test(before) && /[)\]}|]/.test(after)) return true;
  return (
    (before === "'" && after === "'") ||
    (text.slice(Math.max(0, at - 6), at) === '&quot;' && rest.startsWith('&quot;'))
  );
}

function readDelimiter(text: string, at: number, run: string): Delimiter | null {
  const ch = run[0];
  const before = text[at - 1] ?? ' ';
  const after = text[at + run.length] ?? ' ';
  const spaceBefore = /\s/.test(before);
  const spaceAfter = /\s/.test(after);
  let canOpen = !spaceAfter;
  let canClose = !spaceBefore;

  if (ch === '~') {
    if (run.length !== 2) return null;
  } else if (ch === '_') {
    canOpen &&= !WORD_CHAR_RE.test(before);
    canClose &&= !WORD_CHAR_RE.test(after);
  } else if (isLiteralAsterisk(text, at, run.length)) {
    return null;
  } else if (run.length === 1) {
    // Looser than CommonMark for `**` (`**Note:**text` is common in replies), stricter for `*` (`a*b*c`).
    canOpen &&= !/\w/.test(before) && !/[,;:!?)\]}|]/.test(after);
    canClose &&= !/\w/.test(after) && !/[([{]/.test(before);
  }
  return {
    ch,
    length: run.length,
    count: run.length,
    canOpen,
    canClose,
    spaceBefore,
    spaceAfter,
    closeTags: '',
    openTags: ''
  };
}

function canPair(opener: Delimiter, closer: Delimiter): boolean {
  if (opener.ch !== closer.ch) return false;
  if (opener.ch === '~') return true;
  // CommonMark's "multiple of 3" rule, which keeps `**a*b**` style runs from pairing wrongly.
  const ambiguous = opener.canClose || closer.canOpen;
  const sum = opener.length + closer.length;
  return !(ambiguous && sum % 3 === 0 && (opener.length % 3 !== 0 || closer.length % 3 !== 0));
}

const MAX_LOOSE_BOLD = 64;

/**
 * Pairs leftover `**` with a stray inner space (`**Note: **text`), which strict parsing leaves
 * literal, as long as doing so cannot overlap emphasis that is already paired.
 */
function pairLooseBold(tokens: Array<string | Delimiter>, spans: Array<[number, number]>) {
  const loose: number[] = [];
  tokens.forEach((token, idx) => {
    if (typeof token !== 'string' && token.ch === '*' && token.length === 2 && token.count === 2) {
      loose.push(idx);
    }
  });
  if (loose.length > MAX_LOOSE_BOLD) return;

  for (let k = 0; k + 1 < loose.length; k++) {
    const [from, to] = [loose[k], loose[k + 1]];
    const opener = tokens[from] as Delimiter;
    const closer = tokens[to] as Delimiter;
    if (opener.spaceAfter === closer.spaceBefore) continue;
    if (opener.spaceAfter ? !opener.spaceBefore : closer.spaceAfter) continue;
    if (tokens.slice(from + 1, to).some((t) => typeof t === 'string' && t.includes('\n'))) continue;
    if (spans.some(([s, e]) => (s < from && e > from && e < to) || (s > from && s < to && e > to))) {
      continue;
    }
    opener.count = 0;
    closer.count = 0;
    opener.openTags = `<strong>${opener.openTags}`;
    closer.closeTags += '</strong>';
    k += 1;
  }
}

/** Resolves `*`, `_` and `~~` runs with CommonMark's delimiter-stack algorithm. `plain` drops the tags. */
export function renderEmphasis(text: string, plain = false): string {
  const tokens: Array<string | Delimiter> = [];
  let cursor = 0;
  DELIMITER_RE.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = DELIMITER_RE.exec(text)) !== null) {
    const at = match.index;
    const skip = match[0] === '__' ? dunderLength(text, at) : 0;
    if (skip > 0) {
      DELIMITER_RE.lastIndex = at + skip;
      continue;
    }
    const delimiter = readDelimiter(text, at, match[0]);
    if (!delimiter) continue;
    if (at > cursor) tokens.push(text.slice(cursor, at));
    tokens.push(delimiter);
    cursor = at + match[0].length;
  }
  if (tokens.length === 0) return text;
  tokens.push(text.slice(cursor));

  const openers: number[] = [];
  const spans: Array<[number, number]> = [];
  // Position below which a given closer shape is known to have no opener; keeps this linear.
  const searchFloor = new Map<string, number>();

  tokens.forEach((closer, idx) => {
    if (typeof closer === 'string') return;
    if (closer.canClose) {
      const shape = `${closer.ch}${closer.canOpen}${closer.length % 3}`;
      while (closer.count > 0) {
        const floor = searchFloor.get(shape) ?? -1;
        let k = openers.length - 1;
        while (k >= 0 && openers[k] > floor && !canPair(tokens[openers[k]] as Delimiter, closer)) k -= 1;
        if (k < 0 || openers[k] <= floor) {
          searchFloor.set(shape, idx - 1);
          break;
        }
        const opener = tokens[openers[k]] as Delimiter;
        const size = opener.count >= 2 && closer.count >= 2 ? 2 : 1;
        const tag = closer.ch === '~' ? 'del' : size === 2 ? 'strong' : 'em';
        opener.count -= size;
        closer.count -= size;
        opener.openTags = `<${tag}>${opener.openTags}`;
        closer.closeTags += `</${tag}>`;
        spans.push([openers[k], idx]);
        openers.length = opener.count > 0 ? k + 1 : k;
      }
    }
    if (closer.count > 0 && closer.canOpen) openers.push(idx);
  });
  pairLooseBold(tokens, spans);

  return tokens
    .map((token) => {
      if (typeof token === 'string') return token;
      const literal = token.ch.repeat(token.count);
      return plain ? literal : `${token.closeTags}${literal}${token.openTags}`;
    })
    .join('');
}
