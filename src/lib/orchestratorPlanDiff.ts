import { parseArtifactTimestampMs } from './orchestratorArtifacts';
import {
  normalizePlanHeading,
  parsePlanMarkdownSections,
  type PlanMarkdownParseOptions,
  type PlanMarkdownSection
} from './orchestratorPlanCard';
import type {
  OrchArtifact,
  OrchDecision,
  OrchPlanChangePassage,
  OrchPlanChangeSection
} from './types';

export interface PlanRevisionContext {
  current: OrchArtifact;
  previous: OrchArtifact | null;
  version: number;
  previousVersion: number | null;
  totalVersions: number;
}

export interface WordDiffSegment {
  type: 'eq' | 'del' | 'add';
  text: string;
}

export type PlanDiffBlock =
  | { kind: 'unchanged'; text: string }
  | { kind: 'added'; text: string }
  | { kind: 'removed'; text: string }
  | { kind: 'modified'; oldText: string; newText: string; wordOps: WordDiffSegment[] };

export type PlanDiffSectionStatus = 'unchanged' | 'updated' | 'added' | 'removed';

export interface PlanDiffSection {
  id: string;
  slug: string;
  level: number;
  heading: string;
  previousHeading: string | null;
  status: PlanDiffSectionStatus;
  blocks: PlanDiffBlock[];
  rawBody: string;
  previousRawBody: string | null;
  additions: number;
  deletions: number;
}

export interface PlanDocumentDiff {
  hasDiff: boolean;
  sections: PlanDiffSection[];
  summary: {
    changedSections: number;
    updatedSections: number;
    addedSections: number;
    removedSections: number;
    additions: number;
    deletions: number;
  };
}

function compareArtifactsOldestFirst(a: OrchArtifact, b: OrchArtifact): number {
  const msA = parseArtifactTimestampMs(a.created_at);
  const msB = parseArtifactTimestampMs(b.created_at);
  if (Number.isFinite(msA) && Number.isFinite(msB) && msA !== msB) {
    return msA - msB;
  }
  return a.created_at.localeCompare(b.created_at);
}

/**
 * Pair the current Plan artifact against the immediately preceding reviewed Plan artifact
 * on the same task using the already-persisted artifact history (zero new backend tables).
 */
export function findPlanRevisionContext(
  taskArtifacts: readonly OrchArtifact[],
  current: OrchArtifact,
  decisions: readonly Pick<OrchDecision, 'id' | 'kind' | 'status'>[] = []
): PlanRevisionContext {
  const matchingKind = current.kind === 'doc' ? new Set(['spec', 'doc']) : new Set(['spec']);
  const candidates = taskArtifacts
    .filter(
      (a) =>
        matchingKind.has(a.kind) &&
        typeof a.content === 'string' &&
        a.content.trim().length > 0
    )
    .slice()
    .sort(compareArtifactsOldestFirst);

  const curIdx = candidates.findIndex((a) => a.id === current.id);
  const ordered = curIdx >= 0 ? candidates : [...candidates, current];
  const resolvedIdx = curIdx >= 0 ? curIdx : ordered.length - 1;

  const priorCandidates = ordered
    .slice(0, resolvedIdx)
    .filter((a) => a.id !== current.id && (!current.decision_id || a.decision_id !== current.decision_id));

  const resolvedPlanDecisionIds = new Set(
    decisions
      .filter((d) => d.kind === 'plan' && d.status === 'resolved')
      .map((d) => d.id)
  );

  // Prefer the newest earlier Plan spec attached to a prior resolved Plan decision,
  // falling back to the immediately older spec artifact on this task.
  let previous: OrchArtifact | null = null;
  for (let i = priorCandidates.length - 1; i >= 0; i--) {
    const art = priorCandidates[i];
    if (art.decision_id && resolvedPlanDecisionIds.has(art.decision_id)) {
      previous = art;
      break;
    }
  }
  if (!previous && priorCandidates.length > 0) {
    previous = priorCandidates[priorCandidates.length - 1];
  }

  return {
    current,
    previous,
    version: resolvedIdx + 1,
    previousVersion: previous ? ordered.indexOf(previous) + 1 : null,
    totalVersions: ordered.length
  };
}

/** Split a Markdown section body into logical diffable blocks (paragraphs, list items, code fences). */
export function splitMarkdownBlocks(body: string): string[] {
  const trimmed = body.replace(/\r\n/g, '\n').trim();
  if (!trimmed) return [];

  const lines = trimmed.split('\n');
  const blocks: string[] = [];
  let buf: string[] = [];
  let inFence = false;
  let fenceChar = '';

  const flush = () => {
    const text = buf.join('\n').trim();
    if (text) blocks.push(text);
    buf = [];
  };

  for (const line of lines) {
    const t = line.trim();
    const fenceMatch = t.match(/^(`{3,}|~{3,})/);
    if (fenceMatch) {
      if (!inFence) {
        flush();
        inFence = true;
        fenceChar = fenceMatch[1][0];
        buf.push(line);
      } else if (t.startsWith(fenceChar.repeat(3))) {
        buf.push(line);
        flush();
        inFence = false;
        fenceChar = '';
      } else {
        buf.push(line);
      }
      continue;
    }

    if (inFence) {
      buf.push(line);
      continue;
    }

    if (!t) {
      flush();
      continue;
    }

    // Separate top-level list items into individual diffable blocks so editing one bullet
    // yields a crisp single-bullet -/+ diff instead of rewriting the whole list.
    const isListItem = /^\s*(?:[-*+]|\d+[.)])\s+/.test(line);
    if (isListItem) {
      flush();
      buf.push(line);
      continue;
    }

    // If previous buffer started as a list item and this line is indented continuation, keep it attached.
    if (buf.length > 0 && /^\s*(?:[-*+]|\d+[.)])\s+/.test(buf[0]) && /^\s{2,}/.test(line)) {
      buf.push(line);
      continue;
    }

    // Horizontal rule stands alone
    if (/^(?:---+|\*\*\*+|___+)$/.test(t)) {
      flush();
      continue;
    }

    // If previous buffer was a list item and this is non-indented prose, flush the list item first.
    if (buf.length > 0 && /^\s*(?:[-*+]|\d+[.)])\s+/.test(buf[0])) {
      flush();
    }

    buf.push(line);
  }

  flush();
  return blocks;
}

const TABLE_DIVIDER_ROW = /^\s*\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*)+\|?\s*$/;

/** Reduce a block to its content so re-wrapping or restyling Markdown never reads as a change. */
function normalizeForCompare(text: string): string {
  const isCodeFence = /^\s*(?:`{3,}|~{3,})/.test(text);
  const content = isCodeFence
    ? text
    : text
        .split('\n')
        .map((line) => {
          if (TABLE_DIVIDER_ROW.test(line)) return '|-|';
          const unstyled = line
            .replace(/^(\s*)[*+](?=\s)/, '$1-')
            .replace(/^(\s*\d+)\)(?=\s)/, '$1.')
            .replace(/\*\*(\S(?:.*?\S)?)\*\*/g, '$1');
          return /^\s*\|/.test(unstyled) ? unstyled.replace(/\s*\|\s*/g, '|') : unstyled;
        })
        .join('\n');
  return content.replace(/\s+/g, ' ').trim();
}

function wordSet(text: string): Set<string> {
  const words = text
    .toLowerCase()
    .replace(/[^a-z0-9_/`-]+/g, ' ')
    .split(/\s+/)
    .filter((w) => w.length >= 2);
  return new Set(words);
}

function diceSimilarity(a: string, b: string): number {
  const setA = wordSet(a);
  const setB = wordSet(b);
  if (setA.size === 0 && setB.size === 0) return 1;
  if (setA.size === 0 || setB.size === 0) return 0;
  let overlap = 0;
  for (const w of setA) {
    if (setB.has(w)) overlap++;
  }
  return (2 * overlap) / (setA.size + setB.size);
}

function tokenizeWords(text: string): string[] {
  return text.match(/`[^`]+`|\S+|\s+/g) ?? [];
}

/** Word-level LCS diff with adjacent-segment coalescing for clean inline highlights. */
export function diffWords(oldText: string, newText: string): WordDiffSegment[] {
  const a = tokenizeWords(oldText);
  const b = tokenizeWords(newText);

  // Guard against quadratic blowup on massive blocks (> 500 tokens each).
  if (a.length * b.length > 160_000) {
    const out: WordDiffSegment[] = [];
    if (oldText) out.push({ type: 'del', text: oldText });
    if (newText) out.push({ type: 'add', text: newText });
    return out;
  }

  const m = a.length;
  const n = b.length;
  const dp: Uint16Array[] = Array.from({ length: m + 1 }, () => new Uint16Array(n + 1));

  for (let i = m - 1; i >= 0; i--) {
    for (let j = n - 1; j >= 0; j--) {
      dp[i][j] =
        a[i] === b[j]
          ? dp[i + 1][j + 1] + 1
          : dp[i + 1][j] >= dp[i][j + 1]
            ? dp[i + 1][j]
            : dp[i][j + 1];
    }
  }

  const raw: WordDiffSegment[] = [];
  let i = 0;
  let j = 0;
  while (i < m && j < n) {
    if (a[i] === b[j]) {
      raw.push({ type: 'eq', text: a[i] });
      i++;
      j++;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      raw.push({ type: 'del', text: a[i++] });
    } else {
      raw.push({ type: 'add', text: b[j++] });
    }
  }
  while (i < m) raw.push({ type: 'del', text: a[i++] });
  while (j < n) raw.push({ type: 'add', text: b[j++] });

  const merged: WordDiffSegment[] = [];
  for (const seg of raw) {
    const prev = merged[merged.length - 1];
    if (prev && prev.type === seg.type) {
      prev.text += seg.text;
    } else {
      merged.push({ ...seg });
    }
  }
  return merged;
}

function diffSectionBlocks(oldBlocks: string[], newBlocks: string[]): PlanDiffBlock[] {
  const oldNorm = oldBlocks.map(normalizeForCompare);
  const newNorm = newBlocks.map(normalizeForCompare);
  const m = oldBlocks.length;
  const n = newBlocks.length;

  const dp: Uint16Array[] = Array.from({ length: m + 1 }, () => new Uint16Array(n + 1));
  for (let i = m - 1; i >= 0; i--) {
    for (let j = n - 1; j >= 0; j--) {
      dp[i][j] =
        oldNorm[i] === newNorm[j]
          ? dp[i + 1][j + 1] + 1
          : dp[i + 1][j] >= dp[i][j + 1]
            ? dp[i + 1][j]
            : dp[i][j + 1];
    }
  }

  type RawOp =
    | { kind: 'eq'; text: string }
    | { kind: 'del'; text: string }
    | { kind: 'add'; text: string };

  const ops: RawOp[] = [];
  let i = 0;
  let j = 0;
  while (i < m && j < n) {
    if (oldNorm[i] === newNorm[j]) {
      ops.push({ kind: 'eq', text: newBlocks[j] });
      i++;
      j++;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      ops.push({ kind: 'del', text: oldBlocks[i++] });
    } else {
      ops.push({ kind: 'add', text: newBlocks[j++] });
    }
  }
  while (i < m) ops.push({ kind: 'del', text: oldBlocks[i++] });
  while (j < n) ops.push({ kind: 'add', text: newBlocks[j++] });

  // Pair contiguous runs of del + add blocks into `modified` when similar enough (>= 0.35 Dice),
  // or 1-to-1 when a single paragraph was replaced cleanly.
  const out: PlanDiffBlock[] = [];
  let k = 0;
  while (k < ops.length) {
    if (ops[k].kind === 'eq') {
      out.push({ kind: 'unchanged', text: ops[k].text });
      k++;
      continue;
    }

    const dels: string[] = [];
    const adds: string[] = [];
    while (k < ops.length && ops[k].kind !== 'eq') {
      if (ops[k].kind === 'del') dels.push(ops[k].text);
      else adds.push(ops[k].text);
      k++;
    }

    const usedAdds = new Set<number>();
    const pairedDel = new Map<number, number>();

    for (let dIdx = 0; dIdx < dels.length; dIdx++) {
      let bestAdd = -1;
      let bestSim = 0;
      for (let aIdx = 0; aIdx < adds.length; aIdx++) {
        if (usedAdds.has(aIdx)) continue;
        const sim = diceSimilarity(dels[dIdx], adds[aIdx]);
        if (sim > bestSim) {
          bestSim = sim;
          bestAdd = aIdx;
        }
      }
      // Pair if strong lexical overlap, OR if it's a direct 1-for-1 block replacement.
      if (bestAdd >= 0 && (bestSim >= 0.32 || (dels.length === 1 && adds.length === 1))) {
        pairedDel.set(dIdx, bestAdd);
        usedAdds.add(bestAdd);
      }
    }

    for (let dIdx = 0; dIdx < dels.length; dIdx++) {
      const aIdx = pairedDel.get(dIdx);
      if (aIdx !== undefined) {
        out.push({
          kind: 'modified',
          oldText: dels[dIdx],
          newText: adds[aIdx],
          wordOps: diffWords(dels[dIdx], adds[aIdx])
        });
      } else {
        out.push({ kind: 'removed', text: dels[dIdx] });
      }
    }
    for (let aIdx = 0; aIdx < adds.length; aIdx++) {
      if (!usedAdds.has(aIdx)) {
        out.push({ kind: 'added', text: adds[aIdx] });
      }
    }
  }

  return out;
}

function sectionKey(sec: PlanMarkdownSection): string {
  return normalizePlanHeading(sec.heading) || sec.slug;
}

/**
 * Compute a deterministic section-, block-, and word-level diff between two Plan markdown
 * revisions (`previousMarkdown` → `currentMarkdown`).
 */
export function diffPlanDocuments(
  previousMarkdown: string | null | undefined,
  currentMarkdown: string,
  options?: PlanMarkdownParseOptions
): PlanDocumentDiff {
  const curSections = parsePlanMarkdownSections(currentMarkdown, options);

  if (!previousMarkdown || !previousMarkdown.trim()) {
    const sections: PlanDiffSection[] = curSections.map((sec) => ({
      id: sec.id,
      slug: sec.slug,
      level: sec.level,
      heading: sec.heading,
      previousHeading: null,
      status: 'unchanged',
      blocks: splitMarkdownBlocks(sec.body).map((text) => ({ kind: 'unchanged', text })),
      rawBody: sec.body,
      previousRawBody: null,
      additions: 0,
      deletions: 0
    }));
    return {
      hasDiff: false,
      sections,
      summary: {
        changedSections: 0,
        updatedSections: 0,
        addedSections: 0,
        removedSections: 0,
        additions: 0,
        deletions: 0
      }
    };
  }

  const prevSections = parsePlanMarkdownSections(previousMarkdown, options);
  const prevByKey = new Map<string, PlanMarkdownSection[]>();
  for (const ps of prevSections) {
    const key = sectionKey(ps);
    const list = prevByKey.get(key) ?? [];
    list.push(ps);
    prevByKey.set(key, list);
  }

  const matchedPrevIds = new Set<string>();
  const outSections: PlanDiffSection[] = [];
  let updatedSections = 0;
  let addedSections = 0;
  let removedSections = 0;
  let totalAdditions = 0;
  let totalDeletions = 0;

  for (const cur of curSections) {
    const key = sectionKey(cur);
    const prevPool = prevByKey.get(key);
    let prevMatch: PlanMarkdownSection | null = null;
    if (prevPool && prevPool.length > 0) {
      prevMatch = prevPool.find((p) => !matchedPrevIds.has(p.id)) ?? null;
    }

    // Fallback: match renamed heading with strong body overlap (>= 0.58 Dice).
    // Bodyless headings carry no evidence of a rename, and two empty bodies score as identical.
    if (!prevMatch && cur.body) {
      let bestPrev: PlanMarkdownSection | null = null;
      let bestSim = 0;
      for (const candidate of prevSections) {
        if (matchedPrevIds.has(candidate.id)) continue;
        const sim = diceSimilarity(candidate.body, cur.body);
        if (sim > bestSim) {
          bestSim = sim;
          bestPrev = candidate;
        }
      }
      if (bestPrev && bestSim >= 0.58) {
        prevMatch = bestPrev;
      }
    }

    const curBlocks = splitMarkdownBlocks(cur.body);

    if (!prevMatch) {
      const blocks: PlanDiffBlock[] = curBlocks.map((text) => ({ kind: 'added', text }));
      const additions = Math.max(1, blocks.length);
      addedSections++;
      totalAdditions += additions;
      outSections.push({
        id: cur.id,
        slug: cur.slug,
        level: cur.level,
        heading: cur.heading,
        previousHeading: null,
        status: 'added',
        blocks,
        rawBody: cur.body,
        previousRawBody: null,
        additions,
        deletions: 0
      });
      continue;
    }

    matchedPrevIds.add(prevMatch.id);
    const prevBlocks = splitMarkdownBlocks(prevMatch.body);
    const diffBlocks = diffSectionBlocks(prevBlocks, curBlocks);

    let secAdd = 0;
    let secDel = 0;
    for (const blk of diffBlocks) {
      if (blk.kind === 'added') secAdd++;
      else if (blk.kind === 'removed') secDel++;
      else if (blk.kind === 'modified') {
        secAdd++;
        secDel++;
      }
    }

    const headingChanged = normalizePlanHeading(prevMatch.heading) !== normalizePlanHeading(cur.heading);
    const isUpdated = secAdd > 0 || secDel > 0 || headingChanged;
    if (isUpdated) updatedSections++;
    totalAdditions += secAdd;
    totalDeletions += secDel;

    outSections.push({
      id: cur.id,
      slug: cur.slug,
      level: cur.level,
      heading: cur.heading,
      previousHeading: prevMatch.heading,
      status: isUpdated ? 'updated' : 'unchanged',
      blocks: diffBlocks,
      rawBody: cur.body,
      previousRawBody: prevMatch.body,
      additions: secAdd,
      deletions: secDel
    });
  }

  // Append any removed sections so the reviewer never misses a deleted section.
  for (const prev of prevSections) {
    if (matchedPrevIds.has(prev.id)) continue;
    const prevBlocks = splitMarkdownBlocks(prev.body);
    const blocks: PlanDiffBlock[] = prevBlocks.map((text) => ({ kind: 'removed', text }));
    const deletions = Math.max(1, blocks.length);
    removedSections++;
    totalDeletions += deletions;
    outSections.push({
      id: `removed-${prev.id}`,
      slug: prev.slug,
      level: prev.level,
      heading: prev.heading,
      previousHeading: prev.heading,
      status: 'removed',
      blocks,
      rawBody: '',
      previousRawBody: prev.body,
      additions: 0,
      deletions
    });
  }

  const changedSections = updatedSections + addedSections + removedSections;
  return {
    hasDiff: changedSections > 0,
    sections: outSections,
    summary: {
      changedSections,
      updatedSections,
      addedSections,
      removedSections,
      additions: totalAdditions,
      deletions: totalDeletions
    }
  };
}

function changePassage(block: PlanDiffBlock): OrchPlanChangePassage[] {
  switch (block.kind) {
    case 'unchanged':
      return [];
    case 'added':
      return [{ kind: 'added', before: null, after: block.text }];
    case 'removed':
      return [{ kind: 'removed', before: block.text, after: null }];
    case 'modified':
      return [{ kind: 'changed', before: block.oldText, after: block.newText }];
  }
}

export function buildPlanChangePayload(diff: PlanDocumentDiff): OrchPlanChangeSection[] {
  return diff.sections.flatMap((sec) => {
    if (sec.status === 'unchanged') return [];
    const renamed =
      sec.previousHeading !== null &&
      normalizePlanHeading(sec.previousHeading) !== normalizePlanHeading(sec.heading);
    return [
      {
        section: sec.heading,
        previous_section: renamed ? sec.previousHeading : null,
        status: sec.status,
        passages: sec.blocks.flatMap(changePassage)
      }
    ];
  });
}
