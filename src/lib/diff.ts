import { detectLanguageFromPath, highlightDiffLine } from './highlight';
import type { GitDiffFile } from './types';

export type DiffLineKind = 'context' | 'add' | 'del' | 'meta';

export interface DiffLine {
  kind: DiffLineKind;
  oldLine: number | null;
  newLine: number | null;
  text: string;
  html: string;
}

export interface DiffHunk {
  header: string;
  oldStart: number;
  oldCount: number;
  newStart: number;
  newCount: number;
  sectionHeading: string;
  lines: DiffLine[];
}

export interface ParsedDiffFile {
  id: string;
  oldPath: string;
  newPath: string;
  displayPath: string;
  status: string;
  additions: number;
  deletions: number;
  isBinary: boolean;
  isNew: boolean;
  isDeleted: boolean;
  isRenamed: boolean;
  language: string | null;
  hunks: DiffHunk[];
  notice?: string;
  truncated?: boolean;
}

export interface ParseUnifiedDiffOptions {
  truncated?: boolean;
}

const TRUNCATED_DIFF_NOTICE = 'Diff truncated (exceeded 200 KB limit)';

function hashPathFnv1a(path: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < path.length; i++) {
    hash ^= path.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return (hash >>> 0).toString(36);
}

function makeStableDiffFileId(path: string, seenIdCounts: Map<string, number>): string {
  const sanitized =
    path
      .replace(/[^A-Za-z0-9._-]+/g, '-')
      .replace(/^-+|-+$/g, '')
      .slice(0, 64) || 'file';
  const baseId = `diff-file-${sanitized}-${hashPathFnv1a(path)}`;
  const count = seenIdCounts.get(baseId) ?? 0;
  seenIdCounts.set(baseId, count + 1);
  return count === 0 ? baseId : `${baseId}-${count + 1}`;
}

interface CharRange {
  start: number;
  end: number;
}

interface RawLine {
  kind: DiffLineKind;
  oldLine: number | null;
  newLine: number | null;
  text: string;
  ranges?: CharRange[];
}

interface RawHunk {
  header: string;
  oldStart: number;
  oldCount: number;
  newStart: number;
  newCount: number;
  sectionHeading: string;
  lines: RawLine[];
}

interface RawFile {
  oldPath: string;
  newPath: string;
  status: string;
  isBinary: boolean;
  isNew: boolean;
  isDeleted: boolean;
  isRenamed: boolean;
  additions: number;
  deletions: number;
  hunks: RawHunk[];
  notice?: string;
}

const MAX_INLINE_DIFF_TOKENS = 260;
const MAX_INLINE_DIFF_LINE_LEN = 600;

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

// Git emits a/ b/ by default, and c/ i/ o/ w/ when `diff.mnemonicPrefix` is set.
const DIFF_PATH_PREFIX = /^[abciow]\//;

function stripDiffPrefix(path: string): string {
  const trimmed = path.trim().replace(/^"|"$/g, '');
  if (trimmed === '/dev/null') return trimmed;
  return trimmed.replace(DIFF_PATH_PREFIX, '');
}

function parseHunkHeader(line: string): {
  oldStart: number;
  oldCount: number;
  newStart: number;
  newCount: number;
  sectionHeading: string;
} | null {
  const match = /^@@\s+-(\d+)(?:,(\d+))?\s+\+(\d+)(?:,(\d+))?\s+@@(.*)$/.exec(line);
  if (!match) return null;
  return {
    oldStart: Number.parseInt(match[1], 10),
    oldCount: match[2] !== undefined ? Number.parseInt(match[2], 10) : 1,
    newStart: Number.parseInt(match[3], 10),
    newCount: match[4] !== undefined ? Number.parseInt(match[4], 10) : 1,
    sectionHeading: match[5]?.trim() ?? ''
  };
}

function tokenizeForInlineDiff(text: string): { token: string; start: number; end: number }[] {
  const tokens: { token: string; start: number; end: number }[] = [];
  const regex = /[A-Za-z0-9_]+|\s+|[^\sA-Za-z0-9_]/g;
  let match: RegExpExecArray | null;
  while ((match = regex.exec(text)) !== null) {
    tokens.push({
      token: match[0],
      start: match.index,
      end: match.index + match[0].length
    });
  }
  return tokens;
}

function mergeRanges(ranges: CharRange[]): CharRange[] {
  if (ranges.length <= 1) return ranges;
  const merged: CharRange[] = [ranges[0]];
  for (let i = 1; i < ranges.length; i++) {
    const prev = merged[merged.length - 1];
    const curr = ranges[i];
    if (curr.start <= prev.end) {
      prev.end = Math.max(prev.end, curr.end);
    } else {
      merged.push({ ...curr });
    }
  }
  return merged;
}

function computeInlineDiffRanges(
  oldText: string,
  newText: string
): { oldRanges: CharRange[]; newRanges: CharRange[] } {
  if (
    !oldText ||
    !newText ||
    oldText === newText ||
    oldText.length > MAX_INLINE_DIFF_LINE_LEN ||
    newText.length > MAX_INLINE_DIFF_LINE_LEN
  ) {
    return { oldRanges: [], newRanges: [] };
  }

  const oldTokens = tokenizeForInlineDiff(oldText);
  const newTokens = tokenizeForInlineDiff(newText);

  // Trim shared prefix and suffix tokens before LCS to keep DP tiny
  let prefix = 0;
  const minLen = Math.min(oldTokens.length, newTokens.length);
  while (prefix < minLen && oldTokens[prefix].token === newTokens[prefix].token) {
    prefix++;
  }

  let suffix = 0;
  while (
    suffix < minLen - prefix &&
    oldTokens[oldTokens.length - 1 - suffix].token ===
      newTokens[newTokens.length - 1 - suffix].token
  ) {
    suffix++;
  }

  const oldMid = oldTokens.slice(prefix, oldTokens.length - suffix);
  const newMid = newTokens.slice(prefix, newTokens.length - suffix);

  if (oldMid.length === 0 && newMid.length === 0) {
    return { oldRanges: [], newRanges: [] };
  }

  // Fallback for very long middle sections: highlight entire middle span
  if (oldMid.length > MAX_INLINE_DIFF_TOKENS || newMid.length > MAX_INLINE_DIFF_TOKENS) {
    const oldRanges: CharRange[] =
      oldMid.length > 0
        ? [{ start: oldMid[0].start, end: oldMid[oldMid.length - 1].end }]
        : [];
    const newRanges: CharRange[] =
      newMid.length > 0
        ? [{ start: newMid[0].start, end: newMid[newMid.length - 1].end }]
        : [];
    return { oldRanges, newRanges };
  }

  const m = oldMid.length;
  const n = newMid.length;
  const dp = new Uint16Array((m + 1) * (n + 1));
  const stride = n + 1;

  for (let i = m - 1; i >= 0; i--) {
    const row = i * stride;
    const nextRow = (i + 1) * stride;
    for (let j = n - 1; j >= 0; j--) {
      if (oldMid[i].token === newMid[j].token) {
        dp[row + j] = dp[nextRow + j + 1] + 1;
      } else {
        const down = dp[nextRow + j];
        const right = dp[row + j + 1];
        dp[row + j] = down >= right ? down : right;
      }
    }
  }

  const oldChanged: CharRange[] = [];
  const newChanged: CharRange[] = [];
  let commonChars = 0;
  for (let i = 0; i < prefix; i++) commonChars += oldTokens[i].token.length;
  for (let i = 0; i < suffix; i++) commonChars += oldTokens[oldTokens.length - 1 - i].token.length;

  let i = 0;
  let j = 0;
  while (i < m && j < n) {
    if (oldMid[i].token === newMid[j].token) {
      commonChars += oldMid[i].token.length;
      i++;
      j++;
    } else if (dp[(i + 1) * stride + j] >= dp[i * stride + j + 1]) {
      oldChanged.push({ start: oldMid[i].start, end: oldMid[i].end });
      i++;
    } else {
      newChanged.push({ start: newMid[j].start, end: newMid[j].end });
      j++;
    }
  }
  while (i < m) {
    oldChanged.push({ start: oldMid[i].start, end: oldMid[i].end });
    i++;
  }
  while (j < n) {
    newChanged.push({ start: newMid[j].start, end: newMid[j].end });
    j++;
  }

  // Avoid noisy full-line highlight when two lines are almost completely unrelated
  const maxChars = Math.max(oldText.trim().length, newText.trim().length);
  if (maxChars > 0 && commonChars / maxChars < 0.18) {
    return { oldRanges: [], newRanges: [] };
  }

  return {
    oldRanges: mergeRanges(oldChanged),
    newRanges: mergeRanges(newChanged)
  };
}

function annotateInlineDiffs(lines: RawLine[]): void {
  let idx = 0;
  while (idx < lines.length) {
    if (lines[idx].kind !== 'del') {
      idx++;
      continue;
    }

    const delStart = idx;
    while (idx < lines.length && lines[idx].kind === 'del') {
      idx++;
    }
    const delEnd = idx;

    const addStart = idx;
    while (idx < lines.length && lines[idx].kind === 'add') {
      idx++;
    }
    const addEnd = idx;

    const delCount = delEnd - delStart;
    const addCount = addEnd - addStart;
    if (addCount === 0) continue;

    const pairCount = Math.min(delCount, addCount);
    for (let k = 0; k < pairCount; k++) {
      const delLine = lines[delStart + k];
      const addLine = lines[addStart + k];
      const { oldRanges, newRanges } = computeInlineDiffRanges(delLine.text, addLine.text);
      if (oldRanges.length > 0) delLine.ranges = oldRanges;
      if (newRanges.length > 0) addLine.ranges = newRanges;
    }
  }
}

/**
 * Overlays character ranges from the original unescaped text onto syntax-highlighted HTML
 * without breaking any nested `<span>` tags.
 */
function applyInlineMarkRanges(
  highlightedHtml: string,
  ranges: CharRange[] | undefined,
  markClass: string
): string {
  if (!ranges || ranges.length === 0 || !highlightedHtml) {
    return highlightedHtml;
  }

  let out = '';
  let charIdx = 0;
  let rangeIdx = 0;
  let markOpen = false;
  let pos = 0;
  const len = highlightedHtml.length;

  const isInRange = (index: number): boolean => {
    while (rangeIdx < ranges.length && ranges[rangeIdx].end <= index) {
      rangeIdx++;
    }
    return (
      rangeIdx < ranges.length &&
      index >= ranges[rangeIdx].start &&
      index < ranges[rangeIdx].end
    );
  };

  while (pos < len) {
    const ch = highlightedHtml[pos];
    if (ch === '<') {
      const tagEnd = highlightedHtml.indexOf('>', pos);
      if (tagEnd === -1) {
        out += highlightedHtml.slice(pos);
        break;
      }
      if (markOpen) {
        out += '</mark>';
        markOpen = false;
      }
      out += highlightedHtml.slice(pos, tagEnd + 1);
      pos = tagEnd + 1;
      continue;
    }

    // Consume either one HTML entity or one plain character (= 1 char in source text)
    let token: string;
    if (ch === '&') {
      const semi = highlightedHtml.indexOf(';', pos);
      if (semi !== -1 && semi - pos <= 10) {
        token = highlightedHtml.slice(pos, semi + 1);
        pos = semi + 1;
      } else {
        token = ch;
        pos++;
      }
    } else {
      token = ch;
      pos++;
    }

    const shouldMark = isInRange(charIdx);
    if (shouldMark && !markOpen) {
      out += `<mark class="${markClass}">`;
      markOpen = true;
    } else if (!shouldMark && markOpen) {
      out += '</mark>';
      markOpen = false;
    }

    out += token;
    charIdx++;
  }

  if (markOpen) {
    out += '</mark>';
  }

  return out;
}

export function parseUnifiedDiff(
  rawDiff: string,
  filesMeta: GitDiffFile[] = [],
  options?: ParseUnifiedDiffOptions
): ParsedDiffFile[] {
  const rawFiles: RawFile[] = [];
  let currentFile: RawFile | null = null;
  let currentHunk: RawHunk | null = null;
  let oldLineNum = 0;
  let newLineNum = 0;
  let sawTruncationFooter = false;
  let truncatedRawFile: RawFile | null = null;

  const ensureFile = (fallbackPath = 'diff'): RawFile => {
    if (!currentFile) {
      currentFile = {
        oldPath: fallbackPath,
        newPath: fallbackPath,
        status: 'M',
        isBinary: false,
        isNew: false,
        isDeleted: false,
        isRenamed: false,
        additions: 0,
        deletions: 0,
        hunks: []
      };
      rawFiles.push(currentFile);
    }
    return currentFile;
  };

  const lines = rawDiff ? rawDiff.replace(/\r\n/g, '\n').split('\n') : [];

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];

    // Skip backend truncation footer if present, while recording that the diff was truncated
    if (line.startsWith('... [diff truncated at ')) {
      sawTruncationFooter = true;
      truncatedRawFile = currentFile;
      continue;
    }

    if (line.startsWith('diff --git ')) {
      const match = /^diff --git [abciow]\/(.+?) [abciow]\/(.+)$/.exec(line);
      const oldPath = match ? match[1] : line.slice('diff --git '.length).trim();
      const newPath = match ? match[2] : oldPath;
      currentFile = {
        oldPath,
        newPath,
        status: 'M',
        isBinary: false,
        isNew: false,
        isDeleted: false,
        isRenamed: false,
        additions: 0,
        deletions: 0,
        hunks: []
      };
      rawFiles.push(currentFile);
      currentHunk = null;
      continue;
    }

    if (line.startsWith('new file mode ')) {
      const file = ensureFile();
      file.isNew = true;
      file.status = 'A';
      continue;
    }

    if (line.startsWith('deleted file mode ')) {
      const file = ensureFile();
      file.isDeleted = true;
      file.status = 'D';
      continue;
    }

    if (line.startsWith('rename from ')) {
      const file = ensureFile();
      file.isRenamed = true;
      file.status = 'R';
      file.oldPath = line.slice('rename from '.length).trim();
      continue;
    }

    if (line.startsWith('rename to ')) {
      const file = ensureFile();
      file.isRenamed = true;
      file.status = 'R';
      file.newPath = line.slice('rename to '.length).trim();
      continue;
    }

    if (
      line.startsWith('Binary files ') ||
      line === 'GIT binary patch'
    ) {
      const file = ensureFile();
      file.isBinary = true;
      file.notice = 'Binary file changed';
      continue;
    }

    if (
      line.startsWith('index ') ||
      line.startsWith('old mode ') ||
      line.startsWith('new mode ') ||
      line.startsWith('similarity index ') ||
      line.startsWith('dissimilarity index ') ||
      line.startsWith('copy from ') ||
      line.startsWith('copy to ')
    ) {
      continue;
    }

    if (line.startsWith('--- ') && !currentHunk) {
      const parsedOld = stripDiffPrefix(line.slice(4));
      const file = ensureFile(parsedOld === '/dev/null' ? 'new-file' : parsedOld);
      if (parsedOld === '/dev/null') {
        file.isNew = true;
        file.status = 'A';
      } else {
        file.oldPath = parsedOld;
      }
      continue;
    }

    if (line.startsWith('+++ ') && !currentHunk) {
      const parsedNew = stripDiffPrefix(line.slice(4));
      const file = ensureFile(parsedNew === '/dev/null' ? 'deleted-file' : parsedNew);
      if (parsedNew === '/dev/null') {
        file.isDeleted = true;
        file.status = 'D';
      } else {
        file.newPath = parsedNew;
      }
      continue;
    }

    if (line.startsWith('@@')) {
      const parsed = parseHunkHeader(line);
      if (parsed) {
        const file = ensureFile();
        currentHunk = {
          header: line,
          oldStart: parsed.oldStart,
          oldCount: parsed.oldCount,
          newStart: parsed.newStart,
          newCount: parsed.newCount,
          sectionHeading: parsed.sectionHeading,
          lines: []
        };
        file.hunks.push(currentHunk);
        oldLineNum = parsed.oldStart;
        newLineNum = parsed.newStart;
        continue;
      }
    }

    if (currentHunk) {
      if (line.startsWith('+')) {
        currentHunk.lines.push({
          kind: 'add',
          oldLine: null,
          newLine: newLineNum++,
          text: line.slice(1)
        });
        if (currentFile) currentFile.additions++;
      } else if (line.startsWith('-')) {
        currentHunk.lines.push({
          kind: 'del',
          oldLine: oldLineNum++,
          newLine: null,
          text: line.slice(1)
        });
        if (currentFile) currentFile.deletions++;
      } else if (line.startsWith(' ')) {
        currentHunk.lines.push({
          kind: 'context',
          oldLine: oldLineNum++,
          newLine: newLineNum++,
          text: line.slice(1)
        });
      } else if (line.startsWith('\\')) {
        currentHunk.lines.push({
          kind: 'meta',
          oldLine: null,
          newLine: null,
          text: line
        });
      } else if (line === '' && i === lines.length - 1) {
        // Ignore trailing empty line from final newline
        continue;
      } else if (line === '') {
        // Empty context line (some diff producers omit leading space on blank lines)
        currentHunk.lines.push({
          kind: 'context',
          oldLine: oldLineNum++,
          newLine: newLineNum++,
          text: ''
        });
      }
    }
  }

  const isDiffTruncated = Boolean(options?.truncated || sawTruncationFooter);

  // Merge metadata from `git status` / `numstat` (e.g. untracked files not in `git diff HEAD`)
  const metaByPath = new Map<string, GitDiffFile>();
  for (const meta of filesMeta) {
    metaByPath.set(meta.path, meta);
  }

  const seenPaths = new Set<string>();
  const seenIdCounts = new Map<string, number>();
  const result: ParsedDiffFile[] = rawFiles.map((file) => {
    const displayPath = file.isDeleted
      ? file.oldPath
      : file.isRenamed && file.oldPath !== file.newPath
        ? `${file.oldPath} → ${file.newPath}`
        : file.newPath;

    const lookupPath = file.isDeleted ? file.oldPath : file.newPath;
    seenPaths.add(lookupPath);
    const meta = metaByPath.get(lookupPath);

    const language = detectLanguageFromPath(lookupPath);

    const hunks: DiffHunk[] = file.hunks.map((hunk) => {
      annotateInlineDiffs(hunk.lines);
      const renderedLines: DiffLine[] = hunk.lines.map((raw) => {
        if (raw.kind === 'meta') {
          return {
            kind: 'meta',
            oldLine: null,
            newLine: null,
            text: raw.text,
            html: escapeHtml(raw.text)
          };
        }
        const baseHtml = highlightDiffLine(raw.text, language);
        const markClass =
          raw.kind === 'add'
            ? 'diff-word-add'
            : raw.kind === 'del'
              ? 'diff-word-del'
              : '';
        const html = markClass
          ? applyInlineMarkRanges(baseHtml, raw.ranges, markClass)
          : baseHtml;
        return {
          kind: raw.kind,
          oldLine: raw.oldLine,
          newLine: raw.newLine,
          text: raw.text,
          html
        };
      });

      return {
        header: hunk.header,
        oldStart: hunk.oldStart,
        oldCount: hunk.oldCount,
        newStart: hunk.newStart,
        newCount: hunk.newCount,
        sectionHeading: hunk.sectionHeading,
        lines: renderedLines
      };
    });

    const fileTruncated = Boolean(meta?.truncated || file === truncatedRawFile);
    const notice =
      file.notice ?? (fileTruncated && hunks.length === 0 ? TRUNCATED_DIFF_NOTICE : undefined);

    return {
      id: makeStableDiffFileId(lookupPath, seenIdCounts),
      oldPath: file.oldPath,
      newPath: file.newPath,
      displayPath,
      status: meta?.status || file.status,
      additions: file.additions || meta?.additions || 0,
      deletions: file.deletions || meta?.deletions || 0,
      isBinary: file.isBinary,
      isNew: file.isNew || meta?.status === 'A' || meta?.status === '??',
      isDeleted: file.isDeleted || meta?.status === 'D',
      isRenamed: file.isRenamed || meta?.status === 'R',
      language,
      hunks,
      notice,
      ...(fileTruncated ? { truncated: true } : {})
    };
  });

  // Append any files from filesMeta that weren't present in rawDiff (e.g. untracked or truncated files)
  for (const meta of filesMeta) {
    if (seenPaths.has(meta.path)) continue;
    const isUntracked = meta.status === '??' || meta.status === '?';
    const fileTruncated = !isUntracked && Boolean(isDiffTruncated || meta.truncated);
    result.push({
      id: makeStableDiffFileId(meta.path, seenIdCounts),
      oldPath: meta.path,
      newPath: meta.path,
      displayPath: meta.path,
      status: meta.status,
      additions: meta.additions,
      deletions: meta.deletions,
      isBinary: false,
      isNew: isUntracked || meta.status === 'A',
      isDeleted: meta.status === 'D',
      isRenamed: meta.status === 'R',
      language: detectLanguageFromPath(meta.path),
      hunks: [],
      notice: isUntracked
        ? 'Untracked file (not yet staged)'
        : fileTruncated
          ? TRUNCATED_DIFF_NOTICE
          : 'No text diff available',
      ...(fileTruncated ? { truncated: true } : {})
    });
  }

  return result;
}

/**
 * Returns true if the string looks like a unified diff (has `@@` hunks or `diff --git`).
 */
export function isUnifiedDiff(text: string): boolean {
  if (!text) return false;
  return /^diff --git /m.test(text) || /^@@ -\d+(?:,\d+)? \+\d+(?:,\d+)? @@/m.test(text);
}

/**
 * Computes GitHub-style 5-block diffstat visualization (added green, deleted red, neutral gray).
 */
export function computeDiffStatBlocks(
  additions: number,
  deletions: number,
  totalBlocks = 5
): ('add' | 'del' | 'neutral')[] {
  const total = additions + deletions;
  if (total === 0) {
    return Array.from({ length: totalBlocks }, () => 'neutral');
  }

  let addBlocks = Math.round((additions / total) * totalBlocks);
  let delBlocks = Math.round((deletions / total) * totalBlocks);

  if (additions > 0 && addBlocks === 0) addBlocks = 1;
  if (deletions > 0 && delBlocks === 0) delBlocks = 1;

  while (addBlocks + delBlocks > totalBlocks) {
    if (addBlocks >= delBlocks && addBlocks > 1) {
      addBlocks--;
    } else if (delBlocks > 1) {
      delBlocks--;
    } else {
      break;
    }
  }

  const neutralBlocks = Math.max(0, totalBlocks - addBlocks - delBlocks);
  return [
    ...Array.from({ length: addBlocks }, () => 'add' as const),
    ...Array.from({ length: delBlocks }, () => 'del' as const),
    ...Array.from({ length: neutralBlocks }, () => 'neutral' as const)
  ];
}
