import { isTableSeparator, splitTableRow } from './markdown';
import { normalizePlanHeading } from './orchestratorPlanCard';
import type { OrchPlanChange } from './types';

export interface PlanChangeCell {
  text: string;
  changed: boolean;
}

export interface PlanChangeRow {
  type: 'add' | 'del';
  header: boolean;
  cells: PlanChangeCell[];
}

export interface PlanChangeLine {
  type: 'eq' | 'add' | 'del' | 'gap';
  text: string;
}

export type PlanChangePart =
  | { kind: 'prose'; before: string; after: string }
  | { kind: 'table'; header: string[] | null; rows: PlanChangeRow[] }
  | { kind: 'code'; lang: string; lines: PlanChangeLine[] };

export interface PlanChangeSection {
  heading: string | null;
  parts: PlanChangePart[];
}

type Edit = OrchPlanChange['edits'][number];

interface Block {
  kind: 'heading' | 'list' | 'paragraph' | 'table' | 'code';
  start: number;
  end: number;
  text: string;
}

interface Chunk {
  kind: 'prose' | 'table' | 'code';
  text: string;
}

interface LocatedEdit {
  edit: Edit;
  at: number;
}

interface Region {
  start: number;
  end: number;
  items: LocatedEdit[];
}

type Op<T> = { type: 'eq'; old: T; item: T } | { type: 'del' | 'add'; item: T };

const FENCE_OPEN_RE = /^\s*(`{3,}(?=[^`]*$)|~{3,})(.*)$/;
const FENCE_CLOSE_RE = /^\s*(`{3,}|~{3,})\s*$/;
const HEADING_RE = /^\s*(#{1,6})\s+\S/;
const TABLE_LINE_RE = /^\s*\|/;
const LIST_ITEM_RE = /^\s*(?:[-*+]|\d+[.)])\s+/;
const CONFIG_LINE_RE = /^\s*(?:(?:-\s+)?[^\s:]+:(?:\s.*)?|-\s.*|#.*)$/;
const CONFIG_KEY_RE = /^\s*(?:-\s+)?[^\s:]+:(?:\s|$)/;
const CONTEXT_LINES = 2;
const REWRITE_RATIO = 0.6;

function normalizeNewlines(text: string): string {
  return text.replace(/\r\n/g, '\n');
}

function trimLineEnds(lines: string[]): string {
  return lines.map((line) => line.trimEnd()).join('\n');
}

function indentOf(line: string): number {
  return line.length - line.trimStart().length;
}

function startsBlock(line: string): boolean {
  return (
    FENCE_OPEN_RE.test(line) ||
    HEADING_RE.test(line) ||
    TABLE_LINE_RE.test(line) ||
    LIST_ITEM_RE.test(line)
  );
}

function closesFence(line: string, fence: string): boolean {
  const run = line.match(FENCE_CLOSE_RE)?.[1];
  return run !== undefined && run[0] === fence[0] && run.length >= fence.length;
}

function scanBlocks(lines: string[]): Block[] {
  const blocks: Block[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) {
      i++;
      continue;
    }
    const start = i++;
    const fence = line.match(FENCE_OPEN_RE)?.[1];
    let kind: Block['kind'] = 'paragraph';
    if (fence) {
      kind = 'code';
      while (i < lines.length && !closesFence(lines[i], fence)) i++;
      if (i < lines.length) i++;
    } else if (HEADING_RE.test(line)) {
      kind = 'heading';
    } else if (TABLE_LINE_RE.test(line)) {
      kind = 'table';
      while (i < lines.length && TABLE_LINE_RE.test(lines[i])) i++;
    } else {
      const isList = LIST_ITEM_RE.test(line);
      if (isList) kind = 'list';
      while (
        i < lines.length &&
        lines[i].trim() &&
        !startsBlock(lines[i]) &&
        (!isList || indentOf(lines[i]) > indentOf(line))
      ) {
        i++;
      }
    }
    blocks.push({ kind, start, end: i - 1, text: trimLineEnds(lines.slice(start, i)) });
  }
  return blocks;
}

function lcs<T>(a: T[], b: T[], key: (item: T) => string): Op<T>[] {
  const aKeys = a.map(key);
  const bKeys = b.map(key);
  const dp = Array.from({ length: a.length + 1 }, () => new Uint32Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      dp[i][j] =
        aKeys[i] === bKeys[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
    }
  }

  const ops: Op<T>[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    if (aKeys[i] === bKeys[j]) ops.push({ type: 'eq', old: a[i++], item: b[j++] });
    else if (dp[i + 1][j] >= dp[i][j + 1]) ops.push({ type: 'del', item: a[i++] });
    else ops.push({ type: 'add', item: b[j++] });
  }
  while (i < a.length) ops.push({ type: 'del', item: a[i++] });
  while (j < b.length) ops.push({ type: 'add', item: b[j++] });
  return ops;
}

function changedRuns<T>(ops: Op<T>[]): { dels: T[]; adds: T[] }[] {
  const runs: { dels: T[]; adds: T[] }[] = [];
  let open = false;
  for (const op of ops) {
    if (op.type === 'eq') {
      open = false;
      continue;
    }
    if (!open) runs.push({ dels: [], adds: [] });
    open = true;
    const run = runs[runs.length - 1];
    (op.type === 'del' ? run.dels : run.adds).push(op.item);
  }
  return runs;
}

function toChunks(blocks: Block[]): Chunk[] {
  const chunks: Chunk[] = [];
  blocks.forEach((block, i) => {
    const kind = block.kind === 'table' || block.kind === 'code' ? block.kind : 'prose';
    const previous = chunks[chunks.length - 1];
    if (kind === 'prose' && previous?.kind === 'prose') {
      const joiner = block.kind === 'list' && blocks[i - 1].kind === 'list' ? '\n' : '\n\n';
      previous.text += joiner + block.text;
    } else {
      chunks.push({ kind, text: block.text });
    }
  });
  return chunks;
}

function parseTable(text: string): { header: string[] | null; body: string[][] } {
  const lines = text ? text.split('\n') : [];
  const headed = lines.length > 1 && isTableSeparator(lines[1]);
  const rows = lines.filter((_, i) => !(headed && i === 1)).map(splitTableRow);
  return headed ? { header: rows[0], body: rows.slice(1) } : { header: null, body: rows };
}

function tableParts(before: string, after: string): PlanChangePart[] {
  const a = parseTable(before);
  const b = parseTable(after);
  if (a.header && b.header && a.header.length !== b.header.length) {
    return [{ kind: 'prose', before, after }];
  }
  const sameHeader =
    a.header !== null && b.header !== null && JSON.stringify(a.header) === JSON.stringify(b.header);
  const toRows = (table: ReturnType<typeof parseTable>) => [
    ...(table.header && !sameHeader ? [{ header: true, cells: table.header }] : []),
    ...table.body.map((cells) => ({ header: false, cells }))
  ];

  const ops = lcs(toRows(a), toRows(b), (row) => JSON.stringify([row.header, row.cells]));
  const rows = changedRuns(ops).flatMap(({ dels, adds }) => {
    const out: PlanChangeRow[] = [];
    for (let i = 0; i < Math.max(dels.length, adds.length); i++) {
      const del = dels[i];
      const add = adds[i];
      const replaced =
        del !== undefined &&
        add !== undefined &&
        del.header === add.header &&
        del.cells.length === add.cells.length;
      const cells = (row: typeof del, other: typeof del) =>
        row.cells.map((text, c) => ({ text, changed: replaced && text !== other.cells[c] }));
      if (del) out.push({ type: 'del', header: del.header, cells: cells(del, add) });
      if (add) out.push({ type: 'add', header: add.header, cells: cells(add, del) });
    }
    return out;
  });
  if (rows.length === 0) return [];
  return [{ kind: 'table', header: sameHeader ? b.header : null, rows }];
}

function parseCode(text: string): {
  lang: string;
  opening: string | null;
  body: string[];
  all: string[];
} {
  const all = text ? text.split('\n') : [];
  const open = all[0]?.match(FENCE_OPEN_RE);
  if (!open) return { lang: '', opening: null, body: all, all };
  const closed = all.length > 1 && closesFence(all[all.length - 1], open[1]);
  return {
    lang: open[2].trim().split(/\s+/)[0],
    opening: all[0],
    body: all.slice(1, closed ? -1 : undefined),
    all
  };
}

function withContext(ops: Op<string>[]): PlanChangeLine[] {
  const lines: PlanChangeLine[] = [];
  ops.forEach((op, i) => {
    const nearChange = ops
      .slice(Math.max(0, i - CONTEXT_LINES), i + CONTEXT_LINES + 1)
      .some((other) => other.type !== 'eq');
    if (nearChange) lines.push({ type: op.type, text: op.item });
    else if (lines[lines.length - 1]?.type !== 'gap') lines.push({ type: 'gap', text: '' });
  });

  const indents = lines
    .filter((line) => line.type !== 'gap' && line.text.trim())
    .map((line) => indentOf(line.text));
  const shared = indents.length > 0 ? Math.min(...indents) : 0;
  return lines.map((line) => ({ type: line.type, text: line.text.slice(shared) }));
}

function codeParts(before: string, after: string): PlanChangePart[] {
  const a = parseCode(before);
  const b = parseCode(after);
  // Fence lines are noise unless they are what changed, such as the language.
  const reopened = a.opening !== null && b.opening !== null && a.opening !== b.opening;
  let ops = lcs(reopened ? a.all : a.body, reopened ? b.all : b.body, (line) => line);
  if (ops.every((op) => op.type === 'eq')) ops = lcs(a.all, b.all, (line) => line);
  if (ops.every((op) => op.type === 'eq')) return [];
  return [{ kind: 'code', lang: b.lang || a.lang, lines: withContext(ops) }];
}

function chunkParts(before: Chunk | null, after: Chunk | null): PlanChangePart[] {
  const kind = (before ?? after)?.kind;
  const oldText = before?.text ?? '';
  const newText = after?.text ?? '';
  if (kind === 'table') return tableParts(oldText, newText);
  if (kind === 'code') return codeParts(oldText, newText);
  return [{ kind: 'prose', before: oldText, after: newText }];
}

function diffBlocks(oldBlocks: Block[], newBlocks: Block[]): PlanChangePart[] {
  return changedRuns(lcs(oldBlocks, newBlocks, (block) => block.text)).flatMap(({ dels, adds }) =>
    lcs(toChunks(dels), toChunks(adds), (chunk) => chunk.kind).flatMap((op) => {
      if (op.type === 'eq') return chunkParts(op.old, op.item);
      return op.type === 'del' ? chunkParts(op.item, null) : chunkParts(null, op.item);
    })
  );
}

function nonBlankLines(text: string): string[] {
  return text.split('\n').filter((line) => line.trim());
}

/** A loose edit has no surrounding fence to say it is code, so YAML-shaped text is inferred. */
function looseBlocks(edit: Edit): Block[][] {
  const sides = [edit.before, edit.after];
  const isConfig = (text: string) => nonBlankLines(text).every((line) => CONFIG_LINE_RE.test(line));
  const config = sides.some((text) => {
    const lines = nonBlankLines(text);
    return lines.length >= 2 && isConfig(text) && lines.some((line) => CONFIG_KEY_RE.test(line));
  });
  return sides.map((text) => {
    if (!config || !text.trim() || !isConfig(text)) return scanBlocks(text.split('\n'));
    const lines = text.replace(/^\n+|\n+$/g, '').split('\n');
    return [{ kind: 'code', start: 0, end: lines.length - 1, text: trimLineEnds(lines) }];
  });
}

function headingLevel(text: string): number {
  return text.match(HEADING_RE)?.[1].length ?? 0;
}

function locate(plan: string, blocks: Block[], offsets: number[], edit: Edit): number {
  const wanted = normalizePlanHeading(edit.section_heading?.trim() ?? '');
  if (wanted) {
    const headings = blocks.filter((block) => block.kind === 'heading');
    for (const [i, heading] of headings.entries()) {
      if (normalizePlanHeading(heading.text.trim()) !== wanted) continue;
      const level = headingLevel(heading.text);
      const next = headings.slice(i + 1).find((other) => headingLevel(other.text) <= level);
      const limit = next ? offsets[next.start] : plan.length;
      const at = plan.indexOf(edit.before, offsets[heading.start]);
      if (at >= 0 && at + edit.before.length <= limit) return at;
    }
  }
  return plan.indexOf(edit.before);
}

function applyEdits(text: string, base: number, items: LocatedEdit[]): string {
  let out = text;
  for (const { edit, at } of [...items].reverse()) {
    let from = at - base;
    let to = from + edit.before.length;
    // Removing whole lines must not leave a blank one behind: it would split a table or list in two.
    if (!edit.after && (from === 0 || out[from - 1] === '\n')) {
      if (out[to] === '\n') to++;
      else if (to === out.length && from > 0) from--;
    }
    out = out.slice(0, from) + edit.after + out.slice(to);
  }
  return out;
}

function cleanHeading(raw: string): string {
  return raw
    .trim()
    .replace(/^#+\s*/, '')
    .replace(/\s+#+$/, '')
    .replace(/\*\*|`/g, '')
    .trim();
}

function headingKey(heading: string | null): string {
  return heading === null ? '' : normalizePlanHeading(heading) || heading;
}

/**
 * Turn a drafted change into whole-block differences. Each edit quotes as little of the Plan as
 * possible, so the Plan itself supplies the surrounding paragraph, table or code fence.
 */
export function buildPlanChangePreview(
  planMarkdown: string,
  edits: OrchPlanChange['edits']
): PlanChangeSection[] {
  const plan = normalizeNewlines(planMarkdown);
  const lines = plan.split('\n');
  const blocks = scanBlocks(lines);
  const offsets: number[] = [];
  lines.reduce((offset, line) => {
    offsets.push(offset);
    return offset + line.length + 1;
  }, 0);
  const lineAt = (offset: number) => offsets.findLastIndex((start) => start <= offset);

  const located: LocatedEdit[] = [];
  const loose: Edit[] = [];
  for (const raw of edits) {
    const edit = {
      ...raw,
      before: normalizeNewlines(raw.before),
      after: normalizeNewlines(raw.after)
    };
    const at = edit.before ? locate(plan, blocks, offsets, edit) : -1;
    const overlaps = located.some(
      (other) => at < other.at + other.edit.before.length && other.at < at + edit.before.length
    );
    if (at < 0 || overlaps) loose.push(edit);
    else located.push({ edit, at });
  }

  const regions: Region[] = [];
  for (const item of located.sort((a, b) => a.at - b.at)) {
    let start = lineAt(item.at);
    let end = lineAt(item.at + item.edit.before.length - 1);
    for (const block of blocks) {
      if (block.start > end || block.end < start) continue;
      start = Math.min(start, block.start);
      end = Math.max(end, block.end);
    }
    const previous = regions[regions.length - 1];
    if (previous && start <= previous.end) {
      previous.end = Math.max(previous.end, end);
      previous.items.push(item);
    } else {
      regions.push({ start, end, items: [item] });
    }
  }

  const sections: PlanChangeSection[] = [];
  const addToSection = (rawHeading: string | null, parts: PlanChangePart[]) => {
    const heading = (rawHeading && cleanHeading(rawHeading)) || null;
    const existing = sections.find((s) => headingKey(s.heading) === headingKey(heading));
    if (existing) existing.parts.push(...parts);
    else sections.push({ heading, parts });
  };

  for (const region of regions) {
    const oldText = lines.slice(region.start, region.end + 1).join('\n');
    const newText = applyEdits(oldText, offsets[region.start], region.items);
    const named = region.items.find((item) => item.edit.section_heading)?.edit.section_heading;
    const above = blocks.findLast(
      (block) => block.kind === 'heading' && block.start <= region.start
    );
    addToSection(
      named ?? above?.text ?? null,
      diffBlocks(scanBlocks(oldText.split('\n')), scanBlocks(newText.split('\n')))
    );
  }
  for (const edit of loose) {
    const [before, after] = looseBlocks(edit);
    addToSection(edit.section_heading, diffBlocks(before, after));
  }
  return sections;
}

function tokenizeHtml(html: string): string[] {
  return html.match(/<[^>]+>|\s+|[^<\s]+/g) ?? [];
}

function isWord(token: string): boolean {
  return !token.startsWith('<') && token.trim().length > 0;
}

function markWords(tokens: string[], from: number, to: number): string {
  if (from >= to) return tokens.join('');
  const positions = tokens.flatMap((token, i) => (isWord(token) ? [i] : []));
  const first = positions[from];
  const last = positions[to - 1];
  let out = '';
  let run = '';
  const flush = () => {
    out += run.replace(/\S(?:[\s\S]*\S)?/, (core) => `<mark class="chg">${core}</mark>`);
    run = '';
  };
  tokens.forEach((token, i) => {
    if (i >= first && i <= last && !token.startsWith('<')) {
      run += token;
    } else {
      flush();
      out += token;
    }
  });
  flush();
  return out;
}

/** Highlight at most one changed stretch per side of two rendered Markdown fragments. */
export function markChangedText(
  beforeHtml: string,
  afterHtml: string
): { before: string; after: string } {
  const unmarked = { before: beforeHtml, after: afterHtml };
  const a = tokenizeHtml(beforeHtml);
  const b = tokenizeHtml(afterHtml);
  const aWords = a.filter(isWord);
  const bWords = b.filter(isWord);
  if (aWords.length === 0 || bWords.length === 0) return unmarked;

  const shortest = Math.min(aWords.length, bWords.length);
  let prefix = 0;
  while (prefix < shortest && aWords[prefix] === bWords[prefix]) prefix++;
  let suffix = 0;
  while (
    suffix < shortest - prefix &&
    aWords[aWords.length - 1 - suffix] === bWords[bWords.length - 1 - suffix]
  ) {
    suffix++;
  }

  const longest = Math.max(aWords.length, bWords.length);
  if (longest - prefix - suffix > longest * REWRITE_RATIO) return unmarked;
  return {
    before: markWords(a, prefix, aWords.length - suffix),
    after: markWords(b, prefix, bWords.length - suffix)
  };
}
