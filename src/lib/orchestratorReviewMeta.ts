import { isTableStart } from './markdown';
import { dunderLength, STATUS_LINK_RE, STATUS_TOKEN_RE, stripStatusRefs } from './markdownInline';
import { isReadOnlyAuditTask } from './orchestratorPlanCard';
import type {
  Attachment,
  GitDiffResponse,
  OrchArtifact,
  OrchSuggestedAction,
  OrchTask
} from './types';

export interface ReadOnlyReviewPrimaryState {
  /** Concrete primary CTA label (never a no-op "Approve & Done"). */
  label: string;
  /** Tooltip explaining the concrete outcome triggered by the primary CTA. */
  tooltip: string;
  /** True when the primary CTA can execute right now. */
  enabled: boolean;
}

export interface ReadOnlyFollowupSpawnPayload {
  title?: string;
  prompt: string;
  action_id?: string;
  sibling_titles?: string[];
  start_in_plan_mode: boolean;
  attachments?: Attachment[];
}

export interface DiffSizeStats {
  files: number;
  additions: number;
  deletions: number;
  truncated?: boolean;
}

export type ReviewCardDiffProbeStatus = 'idle' | 'loading' | 'loaded' | 'error';

export type ReviewCardDiffState =
  | 'not_applicable'
  | 'checking'
  | 'no_changes'
  | 'has_changes'
  | 'unavailable';

export interface NoDiffFollowupButtonState {
  label: string;
  mode: 'focus' | 'send';
  tooltip: string;
}

export interface ReviewGuideThresholds {
  /** Minimum changed files alone that warrant a structured Review Guide. */
  minFiles: number;
  /** Minimum total changed lines (additions + deletions) alone that warrant a Review Guide. */
  minTotalLines: number;
  /** Combined multi-file + medium-size threshold. */
  combinedMinFiles: number;
  combinedMinLines: number;
}

export const REVIEW_GUIDE_THRESHOLDS: ReviewGuideThresholds = {
  minFiles: 5,
  minTotalLines: 200,
  combinedMinFiles: 3,
  combinedMinLines: 120
};

export interface OutcomeTextRun {
  text: string;
  code?: boolean;
  bold?: boolean;
}

export type OutcomeBlock =
  | { kind: 'heading'; runs: OutcomeTextRun[] }
  | { kind: 'paragraph'; runs: OutcomeTextRun[] }
  | { kind: 'list'; items: OutcomeTextRun[][] }
  | { kind: 'table'; markdown: string }
  | { kind: 'callout'; markdown: string }
  | { kind: 'code'; markdown: string };

export interface FormatReviewOutcomeOptions {
  /** Optional cap on rendered bullets. Unlimited by default so full notes render without truncation. */
  maxBullets?: number;
  /** Optional character cap per bullet before trimming at a word boundary. Unlimited by default. */
  maxBulletChars?: number;
  /** Optional character cap for a prose lead paragraph. Unlimited by default. */
  maxLeadChars?: number;
}

export interface FormattedReviewOutcome {
  /** Optional lead paragraph(s) before bullets (or full prose when there are no bullets). */
  lead: string | null;
  /** Structured lead paragraphs split into plain, bold, and inline-code runs. */
  leadParagraphs: OutcomeTextRun[][];
  /** Scannable plain-English outcome bullets (plain text with markdown syntax stripped). */
  bullets: string[];
  /** Structured outcome bullets split into plain, bold, and inline-code runs. */
  bulletRuns: OutcomeTextRun[][];
  /** Optional trailing paragraph(s) appearing after a bullet list. */
  tailParagraphs: OutcomeTextRun[][];
  /** Ordered sequence of headings, paragraphs, and bullet lists for faithful multi-section rendering. */
  blocks: OutcomeBlock[];
  /** True when raw technical clutter (code blocks / bare file lists) was stripped or explicit limits trimmed output. */
  truncated: boolean;
  /** Trimmed original text for optional inspection. */
  raw: string;
}

const FILLER_HEADING_RE =
  /^(?:summary|overview|outcome|outcomes|result|results|changes|what\s+changed|key\s+changes|implementation|details|technical\s+details|notes|verification|tests?|files?\s+(?:changed|modified|updated|touched))[:\s-]*$/i;

const FILLER_INTRO_RE =
  /^(?:here(?:'s| is)\s+(?:a\s+)?(?:summary|overview|recap)|summary|overview|changes\s+made|what\s+changed|completed|done|updates?)[:\s-]*$/i;

const BULLET_PREFIX_RE = /^(?:[-*•–—]\s+|\d+[.)]\s+)/;

const BARE_PATH_RE =
  /^(?:[A-Za-z0-9_.-]+\/)+[A-Za-z0-9_.-]+(?:\.[A-Za-z0-9]+)?(?::\d+(?:-\d+)?)?$/;

const FILE_LIST_SECTION_RE =
  /^(?:files?\s+(?:changed|modified|updated|touched)|modified\s+files?)\s*:/i;

const CALLOUT_HEADER_RE =
  /^>\s*\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\](?:\s+(.*))?$/i;

const MAX_REVIEW_CODE_LINES = 10;
const MAX_REVIEW_CODE_CHARS = 500;

function trimAtWordBoundary(text: string, maxChars: number): { text: string; trimmed: boolean } {
  const clean = text.trim();
  if (!Number.isFinite(maxChars) || clean.length <= maxChars) {
    return { text: clean, trimmed: false };
  }
  const slice = clean.slice(0, Math.max(1, maxChars - 1));
  const lastSpace = slice.lastIndexOf(' ');
  const cut = lastSpace >= Math.floor(maxChars * 0.55) ? slice.slice(0, lastSpace) : slice;
  return {
    text: `${cut.replace(/[,;:\-–—]+$/, '').trimEnd()}…`,
    trimmed: true
  };
}

function isAsciiAlnum(ch: string | undefined): boolean {
  return Boolean(ch && /[A-Za-z0-9]/.test(ch));
}

function cleanPlainSegment(text: string): string {
  // Strip italic markers and backslash escapes, and collapse internal whitespace runs.
  return text
    .replace(/(^|[\s(])\*([^*\n]+)\*(?=$|[\s).,;:!?])/g, '$1$2')
    .replace(/(^|[\s(])_([^_\s](?:[^_\n]*[^_\s])?)_(?=$|[\s).,;:!?])/g, '$1$2')
    .replace(/\\([!-/:-@[-`{-~])/g, '$1')
    .replace(/\s+/g, ' ');
}

function findEmphasisMarkers(text: string, marker: '**' | '__'): number[] {
  const positions: number[] = [];
  let i = 0;
  while (i + 1 < text.length) {
    if (text[i] === marker[0] && text[i + 1] === marker[1]) {
      const identifier = marker === '__' ? dunderLength(text, i) : 0;
      if (identifier > 0) {
        i += identifier;
        continue;
      }
      if (marker === '__' && isAsciiAlnum(text[i - 1]) && isAsciiAlnum(text[i + 2])) {
        i += 2;
        continue;
      }
      positions.push(i);
      i += 2;
      continue;
    }
    i += 1;
  }
  return positions;
}

function splitPiecesByBoldMarker(
  pieces: OutcomeTextRun[],
  marker: '**' | '__'
): OutcomeTextRun[] {
  let totalMarkers = 0;
  const perPiece: number[][] = pieces.map((p) => {
    if (p.code) return [];
    const pos = findEmphasisMarkers(p.text, marker);
    totalMarkers += pos.length;
    return pos;
  });

  if (totalMarkers === 0) return pieces;

  // Pair up balanced markers across inline code spans and drop any final stray unmatched marker.
  const pairedLimit = Math.floor(totalMarkers / 2) * 2;
  let seen = 0;
  let inBold = false;
  const out: OutcomeTextRun[] = [];

  for (let pIdx = 0; pIdx < pieces.length; pIdx++) {
    const piece = pieces[pIdx];
    if (piece.code) {
      out.push(piece);
      continue;
    }
    const positions = perPiece[pIdx];
    if (positions.length === 0) {
      out.push(inBold ? { ...piece, bold: true } : piece);
      continue;
    }
    let cursor = 0;
    for (const pos of positions) {
      if (pos > cursor) {
        const seg = piece.text.slice(cursor, pos);
        if (seg) {
          const isBold = Boolean(piece.bold) || inBold;
          out.push(isBold ? { text: seg, bold: true } : { text: seg });
        }
      }
      if (seen < pairedLimit) {
        inBold = !inBold;
      }
      seen += 1;
      cursor = pos + 2;
    }
    if (cursor < piece.text.length) {
      const tail = piece.text.slice(cursor);
      if (tail) {
        const isBold = Boolean(piece.bold) || inBold;
        out.push(isBold ? { text: tail, bold: true } : { text: tail });
      }
    }
  }

  return out;
}

/**
 * Parse a single markdown line into clean plain, bold, and inline-code runs,
 * stripping markdown links, blockquote prefixes, and any stray unclosed bold markers
 * while preserving bold emphasis (even across inline code) and backtick-wrapped inline code spans.
 * Status links stay whole in the run text, for the card to show as live chips.
 */
export function parseOutcomeInlineRuns(text: string): OutcomeTextRun[] {
  const mentions: string[] = [];
  // Convert markdown links [label](url) to label, strip leading blockquote prefix,
  // and unwrap emphasis around standalone inline code tokens.
  let prepared = text.replace(/^\s*>\s*/, '');
  // Held aside: a ref is not prose, and unwrapping its link would lose what it points at.
  prepared = prepared.replace(STATUS_TOKEN_RE, (mention) => `\uFDD0${mentions.push(mention) - 1}\uFDD1`);
  prepared = prepared.replace(/\[([^\]]+)\]\((?:[^()\s]+|\([^)]*\))+\)/g, '$1');
  prepared = prepared.replace(/\*\*(`[^`]+`)\*\*/g, '$1');
  prepared = prepared.replace(/__(`[^`]+`)__/g, '$1');

  const codeSplit: OutcomeTextRun[] = [];
  const codeRe = /`([^`]+)`/g;
  let lastIdx = 0;
  let match: RegExpExecArray | null;

  while ((match = codeRe.exec(prepared)) !== null) {
    if (match.index > lastIdx) {
      const segment = prepared.slice(lastIdx, match.index);
      if (segment) codeSplit.push({ text: segment });
    }
    const codeText = match[1].trim();
    if (codeText) {
      codeSplit.push({ text: codeText, code: true });
    }
    lastIdx = match.index + match[0].length;
  }

  if (lastIdx < prepared.length) {
    const tail = prepared.slice(lastIdx);
    if (tail) codeSplit.push({ text: tail });
  }

  const withStarBold = splitPiecesByBoldMarker(codeSplit, '**');
  const withAllBold = splitPiecesByBoldMarker(withStarBold, '__');

  // Clean italic markers & whitespace, then merge adjacent non-code runs with identical bold state.
  const rawRuns: OutcomeTextRun[] = [];
  for (const run of withAllBold) {
    if (run.code) {
      rawRuns.push({ text: run.text, code: true });
      continue;
    }
    const cleaned = cleanPlainSegment(run.text);
    if (!cleaned) continue;
    const prev = rawRuns[rawRuns.length - 1];
    if (prev && !prev.code && Boolean(prev.bold) === Boolean(run.bold)) {
      const merged = `${prev.text}${cleaned}`.replace(/\s+/g, ' ');
      rawRuns[rawRuns.length - 1] = prev.bold ? { text: merged, bold: true } : { text: merged };
    } else {
      rawRuns.push(run.bold ? { text: cleaned, bold: true } : { text: cleaned });
    }
  }

  // Trim outer whitespace on leading/trailing plain runs and drop empty plain runs.
  while (rawRuns.length > 0 && !rawRuns[0].code) {
    const trimmed = rawRuns[0].text.replace(/^\s+/, '');
    if (!trimmed) {
      rawRuns.shift();
    } else {
      rawRuns[0] = rawRuns[0].bold ? { text: trimmed, bold: true } : { text: trimmed };
      break;
    }
  }
  while (rawRuns.length > 0 && !rawRuns[rawRuns.length - 1].code) {
    const trimmed = rawRuns[rawRuns.length - 1].text.replace(/\s+$/, '');
    if (!trimmed) {
      rawRuns.pop();
    } else {
      rawRuns[rawRuns.length - 1] = rawRuns[rawRuns.length - 1].bold
        ? { text: trimmed, bold: true }
        : { text: trimmed };
      break;
    }
  }

  return rawRuns.map((run) => ({
    ...run,
    text: run.text.replace(/\uFDD0(\d+)\uFDD1/g, (_, i) => mentions[Number(i)])
  }));
}

function runsToPlainText(runs: OutcomeTextRun[]): string {
  return stripStatusRefs(runs.map((r) => r.text).join('')).trim();
}

/** The first `maxChars` visible characters; a mention is kept whole or not at all. */
function sliceVisible(text: string, maxChars: number): { text: string; used: number } {
  let out = '';
  let used = 0;
  let cursor = 0;
  for (const match of text.matchAll(STATUS_TOKEN_RE)) {
    const plain = text.slice(cursor, match.index).slice(0, maxChars - used);
    out += plain;
    used += plain.length;
    if (used >= maxChars) return { text: out, used };
    const visible = stripStatusRefs(match[0]).length;
    if (used + visible > maxChars) return { text: out, used: maxChars };
    out += match[0];
    used += visible;
    cursor = match.index + match[0].length;
  }
  const tail = text.slice(cursor).slice(0, maxChars - used);
  return { text: out + tail, used: used + tail.length };
}

function trimRunsAtWordBoundary(
  runs: OutcomeTextRun[],
  maxChars: number
): { runs: OutcomeTextRun[]; text: string; trimmed: boolean } {
  const plain = runsToPlainText(runs);
  if (!Number.isFinite(maxChars) || plain.length <= maxChars) {
    return { runs, text: plain, trimmed: false };
  }
  const { text: trimmedText } = trimAtWordBoundary(plain, maxChars);
  const keepChars = Math.max(0, trimmedText.length - 1);
  const out: OutcomeTextRun[] = [];
  let remaining = keepChars;
  for (const run of runs) {
    if (remaining <= 0) break;
    const sliced = sliceVisible(run.text, remaining);
    out.push({ ...run, text: sliced.text });
    remaining -= sliced.used;
  }
  if (out.length > 0 && !out[out.length - 1].code) {
    const last = out[out.length - 1];
    out[out.length - 1] = last.bold ? { text: `${last.text}…`, bold: true } : { text: `${last.text}…` };
  } else {
    out.push({ text: '…' });
  }
  return { runs: out, text: trimmedText, trimmed: true };
}

function stripInlineMarkdown(text: string): string {
  return runsToPlainText(parseOutcomeInlineRuns(text));
}

function isPurePathLine(text: string): boolean {
  const cleaned = text.replace(/^[-*•–—]\s+/, '').replace(/`/g, '').trim();
  if (!cleaned) return false;
  if (BARE_PATH_RE.test(cleaned)) return true;
  // E.g. "src/a.ts, src/b.ts"
  const parts = cleaned.split(/\s*,\s*/).filter(Boolean);
  return parts.length > 1 && parts.every((p) => BARE_PATH_RE.test(p));
}

function splitSentences(text: string): string[] {
  // Split on sentence-ending punctuation followed by whitespace and an uppercase/digit/quote/code start,
  // avoiding splits inside inline code spans, file paths (runner.rs), versions (v1.2), or common abbreviations.
  const sentences: string[] = [];
  let start = 0;
  let inCode = false;
  const links = [...text.matchAll(STATUS_LINK_RE)];
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (ch === '`') {
      inCode = !inCode;
      continue;
    }
    if (inCode) continue;
    if (ch !== '.' && ch !== '!' && ch !== '?') continue;
    if (links.some((link) => i > link.index && i < link.index + link[0].length)) continue;
    const next = text[i + 1];
    if (next !== ' ' && next !== '\t') continue;
    const afterSpace = text.slice(i + 1).trimStart();
    if (!afterSpace) continue;

    if (ch === '.') {
      const before = text.slice(start, i);
      if (/(?:^|\s)(?:e\.g|i\.e|etc|vs|dr|mr|ms|fig|no|v\d+)$/i.test(before)) continue;
      // Avoid splitting immediately after a single-letter token or decimal digit.
      if (/\d$/.test(before) && /^\d/.test(afterSpace)) continue;
    }

    if (!/^[A-Z0-9"'“`(•]/.test(stripStatusRefs(afterSpace))) continue;
    const piece = text.slice(start, i + 1).trim();
    if (piece) sentences.push(piece);
    start = i + 1;
  }
  const tail = text.slice(start).trim();
  if (tail) sentences.push(tail);
  return sentences;
}

/**
 * Format a task summary (or fallback goal) into readable, full-length Review Card notes.
 * Shows every bullet and paragraph in full by default (no mid-sentence ellipsis truncation),
 * while stripping markdown noise, fenced code blocks, and bare file-list clutter.
 */
export function formatReviewOutcome(
  summary: string | null | undefined,
  fallbackGoal?: string | null,
  options: FormatReviewOutcomeOptions = {}
): FormattedReviewOutcome {
  const maxBullets =
    options.maxBullets != null && Number.isFinite(options.maxBullets)
      ? Math.max(1, options.maxBullets)
      : Number.POSITIVE_INFINITY;
  const maxBulletChars =
    options.maxBulletChars != null && Number.isFinite(options.maxBulletChars)
      ? Math.max(40, options.maxBulletChars)
      : Number.POSITIVE_INFINITY;
  const maxLeadChars =
    options.maxLeadChars != null && Number.isFinite(options.maxLeadChars)
      ? Math.max(60, options.maxLeadChars)
      : Number.POSITIVE_INFINITY;

  const primary = (summary ?? '').trim();
  const fallback = (fallbackGoal ?? '').trim();
  const raw = primary || fallback;

  if (!raw) {
    return {
      lead: null,
      leadParagraphs: [],
      bullets: [],
      bulletRuns: [],
      tailParagraphs: [],
      blocks: [],
      truncated: false,
      raw: ''
    };
  }

  let truncated = false;

  const working = raw;

  type RawBlock =
    | { kind: 'heading'; raw: string }
    | { kind: 'paragraph'; raw: string }
    | { kind: 'list'; items: string[] }
    | { kind: 'table'; markdown: string }
    | { kind: 'callout'; markdown: string }
    | { kind: 'code'; markdown: string };

  const rawLines = working.split(/\r?\n/);
  const rawBlocks: RawBlock[] = [];
  const bulletRawItems: string[] = [];
  const introParagraphRaw: string[] = [];
  const tailParagraphRaw: string[] = [];
  let activeParagraphLines: string[] = [];
  let inFileListSection = false;

  const pushBullet = (itemRaw: string) => {
    bulletRawItems.push(itemRaw);
    const last = rawBlocks[rawBlocks.length - 1];
    if (last && last.kind === 'list') {
      last.items.push(itemRaw);
    } else {
      rawBlocks.push({ kind: 'list', items: [itemRaw] });
    }
  };

  const flushParagraph = () => {
    if (activeParagraphLines.length === 0) return;
    const joined = activeParagraphLines.join(' ').trim();
    activeParagraphLines = [];
    if (!joined) return;
    rawBlocks.push({ kind: 'paragraph', raw: joined });
    if (bulletRawItems.length === 0) {
      introParagraphRaw.push(joined);
    } else {
      tailParagraphRaw.push(joined);
    }
  };

  for (let i = 0; i < rawLines.length; i++) {
    const rawLine = rawLines[i];
    const trimmed = rawLine.trim();
    if (!trimmed) {
      flushParagraph();
      if (inFileListSection) inFileListSection = false;
      continue;
    }

    const fenceMatch = trimmed.match(/^(`{3,})(.*)$/);
    if (fenceMatch) {
      flushParagraph();
      const fence = fenceMatch[1];
      const openLine = rawLine;
      const contentLines: string[] = [];
      let closeLine: string | null = null;
      while (i + 1 < rawLines.length) {
        i += 1;
        const nextRaw = rawLines[i];
        if (nextRaw.trim().startsWith(fence) && nextRaw.trim().slice(fence.length).trim() === '') {
          closeLine = nextRaw;
          break;
        }
        contentLines.push(nextRaw);
      }
      const nonEmptyContentLines = contentLines.filter((l) => l.trim().length > 0);
      const contentCharLen = contentLines.join('\n').length;
      const isPurePaths =
        nonEmptyContentLines.length > 0 &&
        nonEmptyContentLines.every((l) => isPurePathLine(l.trim()));
      const shouldKeep =
        closeLine !== null &&
        !inFileListSection &&
        nonEmptyContentLines.length > 0 &&
        nonEmptyContentLines.length <= MAX_REVIEW_CODE_LINES &&
        contentCharLen <= MAX_REVIEW_CODE_CHARS &&
        !isPurePaths;
      if (shouldKeep) {
        rawBlocks.push({
          kind: 'code',
          markdown: [openLine, ...contentLines, closeLine].join('\n')
        });
      } else {
        truncated = true;
      }
      continue;
    }

    // Markdown headings
    const headingMatch = trimmed.match(/^#{1,6}\s+(.+)$/);
    if (headingMatch) {
      flushParagraph();
      const headingRaw = headingMatch[1].trim();
      const headingText = stripInlineMarkdown(headingRaw);
      if (
        FILE_LIST_SECTION_RE.test(`${headingText}:`) ||
        /^files?\s+(?:changed|modified|updated|touched)$/i.test(headingText)
      ) {
        inFileListSection = true;
        truncated = true;
        continue;
      }
      inFileListSection = false;
      if (FILLER_HEADING_RE.test(headingText)) {
        continue;
      }
      if (headingText) {
        rawBlocks.push({ kind: 'heading', raw: headingRaw });
        if (bulletRawItems.length === 0) {
          introParagraphRaw.push(headingRaw);
        } else {
          tailParagraphRaw.push(headingRaw);
        }
      }
      continue;
    }

    if (FILE_LIST_SECTION_RE.test(trimmed)) {
      flushParagraph();
      inFileListSection = true;
      truncated = true;
      continue;
    }

    if (inFileListSection) {
      if (BULLET_PREFIX_RE.test(trimmed) || isPurePathLine(trimmed)) {
        truncated = true;
        continue;
      }
      inFileListSection = false;
    }

    const calloutMatch = trimmed.match(CALLOUT_HEADER_RE);
    if (calloutMatch) {
      flushParagraph();
      const kindToken = calloutMatch[1].toUpperCase();
      const inlineTitle = (calloutMatch[2] ?? '').trim();
      const bodyLines: string[] = [];
      while (i + 1 < rawLines.length && /^\s*>/.test(rawLines[i + 1])) {
        i += 1;
        bodyLines.push(rawLines[i].trimStart());
      }
      if (bodyLines.length > 0 || inlineTitle) {
        const linesOut = [`> [!${kindToken}]`];
        if (inlineTitle) {
          const formattedTitle =
            bodyLines.length > 0 && !(inlineTitle.startsWith('**') && inlineTitle.endsWith('**'))
              ? `**${inlineTitle}**`
              : inlineTitle;
          linesOut.push(`> ${formattedTitle}`);
        }
        linesOut.push(...bodyLines);
        rawBlocks.push({ kind: 'callout', markdown: linesOut.join('\n') });
      }
      continue;
    }

    if (BULLET_PREFIX_RE.test(trimmed)) {
      flushParagraph();
      const bodyRaw = trimmed.replace(BULLET_PREFIX_RE, '').trim();
      const bodyPlain = stripInlineMarkdown(bodyRaw);
      if (!bodyPlain) continue;
      if (isPurePathLine(bodyPlain)) {
        truncated = true;
        continue;
      }
      pushBullet(bodyRaw);
      continue;
    }

    if (isTableStart(rawLines, i)) {
      flushParagraph();
      const tableLines = [trimmed, rawLines[i + 1].trim()];
      i += 1;
      while (rawLines[i + 1]?.includes('|')) {
        i += 1;
        tableLines.push(rawLines[i].trim());
      }
      rawBlocks.push({ kind: 'table', markdown: tableLines.join('\n') });
      continue;
    }

    const cleanedLine = stripInlineMarkdown(trimmed);
    if (!cleanedLine) continue;
    if (FILLER_HEADING_RE.test(cleanedLine) || FILLER_INTRO_RE.test(cleanedLine)) {
      flushParagraph();
      continue;
    }
    if (isPurePathLine(cleanedLine)) {
      truncated = true;
      continue;
    }

    // Continuation of an active bullet if indented in the raw text.
    const lastBlock = rawBlocks[rawBlocks.length - 1];
    if (
      bulletRawItems.length > 0 &&
      activeParagraphLines.length === 0 &&
      lastBlock?.kind === 'list' &&
      /^\s{2,}/.test(rawLine)
    ) {
      const merged = `${bulletRawItems[bulletRawItems.length - 1]} ${trimmed}`;
      bulletRawItems[bulletRawItems.length - 1] = merged;
      lastBlock.items[lastBlock.items.length - 1] = merged;
      continue;
    }

    activeParagraphLines.push(trimmed);
  }
  flushParagraph();

  // 3. Bullet mode: explicit bullets found in the summary.
  if (bulletRawItems.length > 0) {
    if (bulletRawItems.length > maxBullets) {
      truncated = true;
    }
    const bulletRuns: OutcomeTextRun[][] = [];
    const bullets: string[] = [];
    const leadParagraphs: OutcomeTextRun[][] = [];
    const leadPlainParts: string[] = [];
    const tailParagraphs: OutcomeTextRun[][] = [];
    const blocks: OutcomeBlock[] = [];
    let bulletsEmitted = 0;
    let seenAnyBullet = false;

    for (const blk of rawBlocks) {
      if (blk.kind === 'list') {
        seenAnyBullet = true;
        const listItems: OutcomeTextRun[][] = [];
        for (const itemRaw of blk.items) {
          if (bulletsEmitted >= maxBullets) break;
          const runs = parseOutcomeInlineRuns(itemRaw);
          const res = trimRunsAtWordBoundary(runs, maxBulletChars);
          if (res.trimmed) truncated = true;
          if (res.text) {
            listItems.push(res.runs);
            bulletRuns.push(res.runs);
            bullets.push(res.text);
            bulletsEmitted += 1;
          }
        }
        if (listItems.length > 0) {
          blocks.push({ kind: 'list', items: listItems });
        }
      } else if (blk.kind === 'table' || blk.kind === 'callout' || blk.kind === 'code') {
        blocks.push(blk);
      } else {
        const runs = parseOutcomeInlineRuns(blk.raw);
        const res = trimRunsAtWordBoundary(runs, maxLeadChars);
        if (res.trimmed) truncated = true;
        if (res.text) {
          blocks.push({ kind: blk.kind, runs: res.runs });
          if (!seenAnyBullet) {
            leadParagraphs.push(res.runs);
            leadPlainParts.push(res.text);
          } else {
            tailParagraphs.push(res.runs);
          }
        }
      }
    }

    return {
      lead: leadPlainParts.length > 0 ? leadPlainParts.join('\n\n') : null,
      leadParagraphs,
      bullets,
      bulletRuns,
      tailParagraphs,
      blocks,
      truncated,
      raw
    };
  }

  // 4. Prose mode: no explicit bullets.
  if (rawBlocks.length === 0) {
    // Everything was stripped (e.g. only paths/code); fall back to a cleaned snippet.
    const runs = parseOutcomeInlineRuns(raw);
    const res = trimRunsAtWordBoundary(runs, maxLeadChars);
    return {
      lead: res.text || null,
      leadParagraphs: res.text ? [res.runs] : [],
      bullets: [],
      bulletRuns: [],
      tailParagraphs: [],
      blocks: res.text ? [{ kind: 'paragraph', runs: res.runs }] : [],
      truncated: truncated || res.trimmed,
      raw
    };
  }

  // Multi-block prose (multiple paragraphs or heading + paragraph) -> preserve every block cleanly in order.
  if (rawBlocks.length >= 2 || rawBlocks[0].kind !== 'paragraph') {
    const leadParagraphs: OutcomeTextRun[][] = [];
    const leadPlainParts: string[] = [];
    const blocks: OutcomeBlock[] = [];
    for (const blk of rawBlocks) {
      if (blk.kind === 'list') continue;
      if (blk.kind === 'table' || blk.kind === 'callout' || blk.kind === 'code') {
        blocks.push(blk);
        continue;
      }
      const runs = parseOutcomeInlineRuns(blk.raw);
      const res = trimRunsAtWordBoundary(runs, maxLeadChars);
      if (res.trimmed) truncated = true;
      if (res.text) {
        blocks.push({ kind: blk.kind, runs: res.runs });
        leadParagraphs.push(res.runs);
        leadPlainParts.push(res.text);
      }
    }
    return {
      lead: leadPlainParts.length > 0 ? leadPlainParts.join('\n\n') : null,
      leadParagraphs,
      bullets: [],
      bulletRuns: [],
      tailParagraphs: [],
      blocks,
      truncated,
      raw
    };
  }

  // Single paragraph prose.
  const singleRaw = introParagraphRaw[0];
  const sentences = splitSentences(singleRaw);
  const singleRuns = parseOutcomeInlineRuns(singleRaw);
  const singlePlain = runsToPlainText(singleRuns);

  // 1–2 sentences: render cleanly as a lead paragraph (full text unless an explicit cap was passed).
  if (sentences.length <= 2 && singlePlain.length <= maxLeadChars) {
    return {
      lead: singlePlain,
      leadParagraphs: [singleRuns],
      bullets: [],
      bulletRuns: [],
      tailParagraphs: [],
      blocks: [{ kind: 'paragraph', runs: singleRuns }],
      truncated,
      raw
    };
  }

  // 3+ sentence wall of text (or 2+ sentences exceeding an explicit maxLeadChars):
  // promote every sentence into a scannable bullet without cutting sentences off.
  if (sentences.length >= 2) {
    if (sentences.length > maxBullets) {
      truncated = true;
    }
    const bulletRuns: OutcomeTextRun[][] = [];
    const bullets: string[] = [];
    for (const s of sentences.slice(0, maxBullets)) {
      const runs = parseOutcomeInlineRuns(s);
      const res = trimRunsAtWordBoundary(runs, maxBulletChars);
      if (res.trimmed) truncated = true;
      if (res.text) {
        bulletRuns.push(res.runs);
        bullets.push(res.text);
      }
    }
    return {
      lead: null,
      leadParagraphs: [],
      bullets,
      bulletRuns,
      tailParagraphs: [],
      blocks: bulletRuns.length > 0 ? [{ kind: 'list', items: bulletRuns }] : [],
      truncated,
      raw
    };
  }

  // Single long sentence -> honor explicit maxLeadChars if provided, otherwise full text.
  const res = trimRunsAtWordBoundary(singleRuns, maxLeadChars);
  return {
    lead: res.text || null,
    leadParagraphs: res.text ? [res.runs] : [],
    bullets: [],
    bulletRuns: [],
    tailParagraphs: [],
    blocks: res.text ? [{ kind: 'paragraph', runs: res.runs }] : [],
    truncated: truncated || res.trimmed,
    raw
  };
}

/** Extract file and line counts from a GitDiffResponse (or null when unavailable/empty). */
export function computeDiffSizeStats(
  diff: GitDiffResponse | null | undefined
): DiffSizeStats | null {
  if (!diff || !diff.available || !Array.isArray(diff.files) || diff.files.length === 0) {
    return null;
  }
  let additions = 0;
  let deletions = 0;
  for (const f of diff.files) {
    additions += Math.max(0, f.additions ?? 0);
    deletions += Math.max(0, f.deletions ?? 0);
  }
  return {
    files: diff.files.length,
    additions,
    deletions,
    truncated: Boolean(diff.truncated)
  };
}

/**
 * Returns true when a diff is large enough that a structured human Review Guide
 * is recommended over skimming raw unified diff hunks.
 */
export function shouldRecommendReviewGuide(
  stats: DiffSizeStats | null | undefined,
  thresholds: ReviewGuideThresholds = REVIEW_GUIDE_THRESHOLDS
): boolean {
  if (!stats || stats.files <= 0) return false;
  if (stats.truncated) return true;
  const totalLines = Math.max(0, stats.additions) + Math.max(0, stats.deletions);
  if (stats.files >= thresholds.minFiles) return true;
  if (totalLines >= thresholds.minTotalLines) return true;
  if (stats.files >= thresholds.combinedMinFiles && totalLines >= thresholds.combinedMinLines) {
    return true;
  }
  return false;
}

/** Short hover tooltip explaining why the Review Guide is recommended. */
export function reviewGuideRecommendationTooltip(
  stats: DiffSizeStats | null | undefined
): string | null {
  if (!shouldRecommendReviewGuide(stats) || !stats) return null;
  const totalLines = Math.max(0, stats.additions) + Math.max(0, stats.deletions);
  const fileLabel = stats.files === 1 ? '1 file' : `${stats.files} files`;
  if (totalLines > 0) {
    return `Recommended for larger changes (${fileLabel}, ${totalLines} lines)`;
  }
  return `Recommended for larger changes (${fileLabel})`;
}

/**
 * Classify a completed Review Card's repository diff state from its live diff probe.
 * A repo/worktree task is considered `'no_changes'` only when git diff succeeded with
 * zero changed/untracked files AND zero commits ahead of the base branch.
 */
export function classifyReviewCardDiffState(params: {
  shouldProbe: boolean;
  status: ReviewCardDiffProbeStatus;
  diff: GitDiffResponse | null | undefined;
}): ReviewCardDiffState {
  if (!params.shouldProbe) return 'not_applicable';
  if (params.status === 'idle' || params.status === 'loading') return 'checking';
  if (params.status === 'error' || !params.diff || !params.diff.available) {
    return 'unavailable';
  }
  const hasFiles = Array.isArray(params.diff.files) && params.diff.files.length > 0;
  const hasCommitsAhead = Math.max(0, params.diff.commits_ahead ?? 0) > 0;
  return hasFiles || hasCommitsAhead ? 'has_changes' : 'no_changes';
}

export function isNoDiffReviewCard(diffState: ReviewCardDiffState): boolean {
  return diffState === 'no_changes';
}

/**
 * Diff and Review guide pills show while the change check runs, so neither waits on it.
 * They go away once a task is confirmed to have no changes.
 */
export function shouldShowReviewDiffPills(params: {
  hasRepo: boolean;
  isReadOnlyCard: boolean;
  diffState: ReviewCardDiffState;
}): boolean {
  if (!params.hasRepo || params.isReadOnlyCard) return false;
  return params.diffState !== 'no_changes';
}

/**
 * Compute label, behavior mode, and tooltip for the secondary Follow up button on
 * no-diff Review Cards: focuses the inline composer when empty, or sends immediately when typed.
 */
export function resolveNoDiffFollowupButton(params: {
  hasInputContent: boolean;
  busyAction?: string | null;
}): NoDiffFollowupButtonState {
  if (params.busyAction === 'followup') {
    return {
      label: 'Sending…',
      mode: 'send',
      tooltip: 'Sending follow-up to resume this thread'
    };
  }
  if (params.hasInputContent) {
    return {
      label: 'Send follow-up',
      mode: 'send',
      tooltip: 'Send your follow-up to resume this thread in the background'
    };
  }
  return {
    label: 'Follow up',
    mode: 'focus',
    tooltip: 'Run another test or ask a follow-up in this thread'
  };
}

/**
 * True when a task merged locally into its base branch, pushing to origin failed,
 * and the user has not yet retried successfully or dismissed the warning.
 */
export function hasPendingMergePushError(
  task: Pick<OrchTask, 'merge_push_error' | 'acknowledged_at'> | null | undefined
): boolean {
  return Boolean(task?.merge_push_error?.trim() && !task?.acknowledged_at?.trim());
}

/**
 * True when a completed Review Card represents a read-only Audit, Research, or Analysis
 * task (no code changes and no isolated git worktree) that should use outcome-driven
 * actions instead of code-branch merge controls or a no-op "Approve & Done" button.
 */
export function isReadOnlyReviewCard(
  task:
    | Pick<
        OrchTask,
        | 'worktree_path'
        | 'project_id'
        | 'suggested_actions'
        | 'merge_push_error'
        | 'acknowledged_at'
        | 'changed_code'
      >
    | null
    | undefined,
  artifacts: readonly OrchArtifact[],
  projectDefaultUseWorktree = true
): boolean {
  if (!task || task.changed_code) return false;
  if (hasPendingMergePushError(task)) return false;
  if (task.worktree_path && task.worktree_path.trim().length > 0) return false;
  if (isReadOnlyAuditTask(task, artifacts)) return true;
  if (!task.project_id) return true;
  return projectDefaultUseWorktree !== false;
}

/**
 * True when a thread changed code but Roger recorded no worktree for it, so there is nothing to
 * diff or merge. The primary checkout may hold someone else's edits, so it must not stand in.
 */
export function hasUntrackedCodeChanges(
  task:
    | Pick<
        OrchTask,
        'worktree_path' | 'changed_code' | 'merged_at' | 'merge_push_error'
      >
    | null
    | undefined,
  projectDefaultUseWorktree = true
): boolean {
  if (!task?.changed_code || !projectDefaultUseWorktree) return false;
  if (task.merged_at || task.merge_push_error?.trim()) return false;
  return !task.worktree_path?.trim();
}

export function suggestedActionKindLabel(
  action: Pick<OrchSuggestedAction, 'kind'>
): 'Plan' | 'Research' | 'Run' {
  if (action.kind === 'research') return 'Research';
  return action.kind === 'run' ? 'Run' : 'Plan';
}

/**
 * Compute the outcome-driven primary CTA state (`⌘1`) for a read-only Audit/Research
 * Review Card: one thread per ticked next step, one from the typed direction, or one from the
 * card's own findings when it offers no next steps to tick.
 */
export function resolveReadOnlyPrimaryAction(params: {
  selectedActions: readonly OrchSuggestedAction[];
  hasSuggestedActions: boolean;
  hasInputContent: boolean;
  hasFindings: boolean;
  busyAction?: string | null;
  uploading?: boolean;
  modKey?: string;
}): ReadOnlyReviewPrimaryState {
  const {
    selectedActions,
    hasSuggestedActions,
    hasInputContent,
    hasFindings,
    busyAction = null,
    uploading = false,
    modKey = '⌘'
  } = params;
  const idle = !busyAction && !uploading;
  const labelOr = (label: string) => (busyAction === 'spawn' ? 'Starting…' : label);

  if (selectedActions.length > 1) {
    const count = selectedActions.length;
    const kinds = new Set(selectedActions.map(suggestedActionKindLabel));
    const [kind] = kinds;
    const label =
      kinds.size > 1
        ? `Start ${count} threads`
        : kind === 'Run'
          ? `Run ${count} now`
          : `Start ${count} ${kind} Threads`;
    return {
      label: labelOr(label),
      tooltip: `Start a separate thread for each of the ${selectedActions.length} selected items and clear this card to History`,
      enabled: idle
    };
  }

  if (selectedActions.length === 1) {
    const kind = suggestedActionKindLabel(selectedActions[0]);
    if (kind === 'Run') {
      return {
        label: labelOr('Run now'),
        tooltip: `Run “${selectedActions[0].label}” in its own thread without a plan, and clear this card to History`,
        enabled: idle
      };
    }
    return {
      label: labelOr(`Start ${kind} Thread`),
      tooltip: `Start ${kind} thread: “${selectedActions[0].label}” and clear this card to History`,
      enabled: idle
    };
  }

  if (hasInputContent) {
    return {
      label: labelOr('Start Plan Thread'),
      tooltip: 'Start a new Plan thread with your direction above and clear this card to History',
      enabled: idle
    };
  }

  if (hasFindings && !hasSuggestedActions) {
    return {
      label: labelOr('Start Plan Thread'),
      tooltip: 'Start a new Plan thread from these findings and clear this card to History',
      enabled: idle
    };
  }

  return {
    label: labelOr(hasSuggestedActions ? 'Start thread' : 'Start Plan Thread'),
    tooltip: hasSuggestedActions
      ? `Select items or describe a next step above, or press Done (${modKey}2) to close this card`
      : `Describe a next step above to start a Plan thread, or press Done (${modKey}2) to close this card`,
    enabled: false
  };
}

function compactFollowupTitle(raw: string, maxChars = 84): string {
  const singleLine = raw.replace(/\s+/g, ' ').trim();
  if (!singleLine) return '';
  if (singleLine.length <= maxChars) return singleLine;
  const slice = singleLine.slice(0, Math.max(1, maxChars - 1));
  const lastSpace = slice.lastIndexOf(' ');
  const cut = lastSpace >= Math.floor(maxChars * 0.55) ? slice.slice(0, lastSpace) : slice;
  return `${cut.replace(/[,;:\-–—]+$/, '').trimEnd()}…`;
}

/**
 * Build one `spawn-followup` payload per ticked next step (each with the shared extra
 * direction and attachments), or a single payload from custom direction when none is ticked.
 * With neither, `findingsTitle` (the source card's title) starts one from the findings the backend
 * adds to every follow-up. Returns an empty list when there is nothing to start.
 */
export function buildReadOnlyFollowupSpawnPayloads(params: {
  selectedActions: readonly OrchSuggestedAction[];
  inputText: string;
  rawDraftText?: string;
  attachments?: Attachment[];
  findingsTitle?: string | null;
}): ReadOnlyFollowupSpawnPayload[] {
  const { selectedActions, inputText, rawDraftText, attachments, findingsTitle } = params;
  const trimmedInput = inputText.trim();
  const readyAttachments = attachments && attachments.length > 0 ? attachments : undefined;

  if (selectedActions.length > 0) {
    return selectedActions.map((action) => {
      const basePrompt = action.prompt.trim();
      const siblings = selectedActions.filter((a) => a.id !== action.id).map((a) => a.label);
      return {
        title: action.label,
        prompt: trimmedInput
          ? `${basePrompt}\n\nAdditional direction:\n${trimmedInput}`
          : basePrompt,
        action_id: action.id,
        ...(siblings.length > 0 ? { sibling_titles: siblings } : {}),
        start_in_plan_mode: suggestedActionKindLabel(action) === 'Plan',
        ...(readyAttachments ? { attachments: readyAttachments } : {})
      };
    });
  }

  if (!trimmedInput && !readyAttachments) {
    if (!findingsTitle) return [];
    const subject = findingsTitle.replace(/^\s*(?:plan|audit|research)\s*:\s*/i, '');
    return [
      {
        title: compactFollowupTitle(`Plan: ${subject}`),
        prompt:
          'Create a Stage-1 Plan that acts on the findings below. Use the summary and artifacts from the source thread as the brief.',
        start_in_plan_mode: true
      }
    ];
  }

  const prompt =
    trimmedInput ||
    'Review the attached files in the context of this audit and create a Stage-1 Plan.';
  const rawTitle = rawDraftText?.trim() ? compactFollowupTitle(rawDraftText) : '';
  const useExplicitTitle = Boolean(rawTitle && rawTitle !== compactFollowupTitle(trimmedInput));

  return [
    {
      ...(useExplicitTitle ? { title: rawTitle } : {}),
      prompt,
      start_in_plan_mode: true,
      ...(readyAttachments ? { attachments: readyAttachments } : {})
    }
  ];
}

/**
 * True when server-persisted task state marks the thread as already merged, accepted,
 * queued for auto-merge, or actively merging — meaning its Review Card must remain
 * closed even if the renderer reloads before updating `localStorage`.
 */
export function isTaskClosedOrMerging(
  task: Pick<
    OrchTask,
    | 'merge_queued'
    | 'merge_in_progress'
    | 'merged_at'
    | 'acknowledged_at'
    | 'merge_push_error'
    | 'conflict_resolution'
  >
): boolean {
  if (
    task.merge_queued ||
    task.merge_in_progress ||
    task.conflict_resolution?.mode === 'merge' ||
    task.acknowledged_at?.trim()
  ) {
    return true;
  }
  if (task.merge_push_error?.trim()) {
    return false;
  }
  return Boolean(task.merged_at?.trim());
}

/** The worker has handed over: its changes can be reviewed, though checks may still be running. */
export function isReviewableTaskStatus(status: OrchTask['status']): boolean {
  return status === 'testing' || status === 'ready_to_ship' || status === 'completed';
}

/**
 * Determine whether a task should appear as an open Review Card in the Card Deck.
 */
export function shouldShowCompletedTaskInReviewDeck(
  task: Pick<
    OrchTask,
    | 'id'
    | 'status'
    | 'merge_queued'
    | 'merge_in_progress'
    | 'merged_at'
    | 'acknowledged_at'
    | 'merge_push_error'
    | 'conflict_resolution'
  >,
  acknowledgedIds: ReadonlySet<string>,
  blockedIds: ReadonlySet<string>
): boolean {
  return (
    isReviewableTaskStatus(task.status) &&
    !isTaskClosedOrMerging(task) &&
    !acknowledgedIds.has(task.id) &&
    !blockedIds.has(task.id)
  );
}
