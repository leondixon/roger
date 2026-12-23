import type { OrchArtifact, OrchArtifactKind } from './types';

export const ARTIFACT_PRIORITY: readonly OrchArtifactKind[] = [
  'design',
  'mockup',
  'image',
  'video',
  'mermaid',
  'spec',
  'doc',
  'script',
  'diff',
  'review_guide',
  'url'
];

/** Maximum gap between consecutive artifacts considered part of the same worker turn burst. */
export const DEFAULT_BURST_GAP_MS = 2 * 60 * 1000;

/** Maximum total span from the newest artifact in a turn burst. */
export const DEFAULT_MAX_BURST_SPAN_MS = 5 * 60 * 1000;

/** Maximum curated artifact tabs shown directly on a Card before overflowing to All artifacts. */
export const DEFAULT_MAX_CARD_ARTIFACTS = 4;

export interface CurateCardArtifactsOptions {
  /** All artifacts produced by the thread/task. */
  taskArtifacts: readonly OrchArtifact[];
  /** Artifacts explicitly attached to a decision request, if any. */
  decisionArtifacts?: readonly OrchArtifact[];
  /** Active decision ID when curating for a Decision Card. */
  decisionId?: string | null;
  /** Consecutive gap threshold (ms) for grouping a turn burst. */
  burstGapMs?: number;
  /** Maximum span (ms) from newest artifact for a turn burst. */
  maxBurstSpanMs?: number;
  /** Maximum artifacts shown directly on a Card in fallback curation mode. */
  maxItems?: number;
}

export interface CuratedCardArtifacts {
  /** Curated artifacts to show directly on the Card (newest-first). */
  visible: OrchArtifact[];
  /** Every unique artifact produced by the thread (newest-first). */
  all: OrchArtifact[];
  /** Logical artifacts produced by the thread; revisions of one artifact count once. */
  totalCount: number;
  /** Logical artifacts with no tab on the Card. */
  hiddenCount: number;
  /** Which curation path produced `visible`. */
  source: 'decision' | 'curated' | 'empty';
}

export function parseArtifactTimestampMs(createdAt: string | null | undefined): number {
  if (!createdAt) return Number.NaN;
  const parsed = Date.parse(createdAt);
  return Number.isFinite(parsed) ? parsed : Number.NaN;
}

function compareArtifactsNewestFirst(
  a: OrchArtifact,
  b: OrchArtifact,
  indexA: number,
  indexB: number
): number {
  const msA = parseArtifactTimestampMs(a.created_at);
  const msB = parseArtifactTimestampMs(b.created_at);
  const finiteA = Number.isFinite(msA);
  const finiteB = Number.isFinite(msB);

  if (finiteA && finiteB && msA !== msB) {
    return msB - msA;
  }
  if (finiteA !== finiteB) {
    return finiteA ? -1 : 1;
  }

  // RFC3339 timestamps with microseconds sort identically lexically when in the same ms.
  if (a.created_at !== b.created_at) {
    return b.created_at.localeCompare(a.created_at);
  }

  return indexA - indexB;
}

/** Deduplicate artifacts by ID and sort newest-first deterministically. */
export function sortArtifactsNewestFirst(artifacts: readonly OrchArtifact[]): OrchArtifact[] {
  if (artifacts.length === 0) return [];

  const indexed = artifacts.map((artifact, index) => ({ artifact, index }));
  indexed.sort((a, b) =>
    compareArtifactsNewestFirst(a.artifact, b.artifact, a.index, b.index)
  );

  const seen = new Set<string>();
  const out: OrchArtifact[] = [];
  for (const { artifact } of indexed) {
    if (seen.has(artifact.id)) continue;
    seen.add(artifact.id);
    out.push(artifact);
  }
  return out;
}

export interface ArtifactVersionGroup {
  /** Logical identity shared by every revision. */
  key: string;
  latest: OrchArtifact;
  /** Oldest-first, so index 0 is v1. */
  versions: OrchArtifact[];
}

// Agents often retitle a revision "Plan v2" or "Plan (revised)"; it is still the same artifact.
const REVISION_SUFFIX = /(?:[\s\-–—:·]+v\d+|\s*\((?:v\d+|revised|updated)\))$/;

function artifactVersionKey(artifact: OrchArtifact): string {
  const title = artifact.title
    .trim()
    .toLowerCase()
    .replace(/\s+/g, ' ')
    .replace(REVISION_SUFFIX, '');
  return JSON.stringify([artifact.task_id, artifact.kind, title]);
}

/** Group revisions of the same artifact, ordered by each group's newest revision. */
export function groupArtifactVersions(
  artifacts: readonly OrchArtifact[]
): ArtifactVersionGroup[] {
  const groups = new Map<string, ArtifactVersionGroup>();
  for (const artifact of sortArtifactsNewestFirst(artifacts)) {
    const key = artifactVersionKey(artifact);
    const group = groups.get(key);
    if (group) group.versions.unshift(artifact);
    else groups.set(key, { key, latest: artifact, versions: [artifact] });
  }
  return [...groups.values()];
}

export function listThreadFiles(artifacts: readonly OrchArtifact[]): OrchArtifact[] {
  const rank = (a: OrchArtifact) => ARTIFACT_PRIORITY.indexOf(a.kind);
  return groupArtifactVersions(artifacts)
    .map((group) => group.latest)
    .sort((a, b) => rank(a) - rank(b) || a.created_at.localeCompare(b.created_at));
}

export function pickPreferredArtifact(artifacts: readonly OrchArtifact[]): OrchArtifact | null {
  if (artifacts.length === 0) return null;
  for (const kind of ARTIFACT_PRIORITY) {
    const found = artifacts.find((a) => a.kind === kind);
    if (found) return found;
  }
  return artifacts[0];
}

/**
 * Curate which artifacts appear directly on an Orchestrator Card:
 * 1. If the Card is a Decision Card with explicitly linked artifacts, show all of those linked
 *    artifacts (newest-first) so e.g. side-by-side Option A / Option B mockups stay intact.
 * 2. Otherwise (Review Cards, or Decision Cards without explicit attachments), take the newest
 *    turn burst and keep the latest artifact per kind so superseded v1 drafts don't clutter tabs.
 */
export function curateCardArtifacts(options: CurateCardArtifactsOptions): CuratedCardArtifacts {
  const {
    taskArtifacts,
    decisionArtifacts = [],
    decisionId = null,
    burstGapMs = DEFAULT_BURST_GAP_MS,
    maxBurstSpanMs = DEFAULT_MAX_BURST_SPAN_MS,
    maxItems = DEFAULT_MAX_CARD_ARTIFACTS
  } = options;

  const all = sortArtifactsNewestFirst([...decisionArtifacts, ...taskArtifacts]);
  if (all.length === 0) {
    return {
      visible: [],
      all: [],
      totalCount: 0,
      hiddenCount: 0,
      source: 'empty'
    };
  }

  const totalCount = groupArtifactVersions(all).length;

  // 1. Explicit decision-linked artifacts take precedence when present.
  const linkedPool: OrchArtifact[] = [...decisionArtifacts];
  if (decisionId) {
    for (const art of all) {
      if (art.decision_id === decisionId) {
        linkedPool.push(art);
      }
    }
  }
  const linked = groupArtifactVersions(linkedPool).map((group) => group.latest);
  if (linked.length > 0) {
    return {
      visible: linked,
      all,
      totalCount,
      hiddenCount: Math.max(0, totalCount - linked.length),
      source: 'decision'
    };
  }

  // 2. Fallback: newest turn burst + latest per kind.
  const newest = all[0];
  const newestMs = parseArtifactTimestampMs(newest.created_at);
  let prevMs = newestMs;
  const burst: OrchArtifact[] = [newest];

  for (let i = 1; i < all.length; i++) {
    const art = all[i];

    // If the newest artifact is unlinked (e.g. final completion turn), do not pull in
    // artifacts that were explicitly attached to an earlier decision turn.
    if (newest.decision_id === null && art.decision_id !== null) {
      continue;
    }
    if (
      newest.decision_id !== null &&
      art.decision_id !== null &&
      art.decision_id !== newest.decision_id
    ) {
      continue;
    }

    const artMs = parseArtifactTimestampMs(art.created_at);
    if (Number.isFinite(newestMs) && Number.isFinite(prevMs) && Number.isFinite(artMs)) {
      const gap = prevMs - artMs;
      const span = newestMs - artMs;
      if (gap > burstGapMs || span > maxBurstSpanMs) {
        break;
      }
      prevMs = artMs;
    }

    burst.push(art);
  }

  // Keep only the latest artifact per kind within the burst so superseded v1 drafts drop off.
  const seenKinds = new Set<OrchArtifactKind>();
  const latestPerKind: OrchArtifact[] = [];
  for (const art of burst) {
    if (seenKinds.has(art.kind)) continue;
    seenKinds.add(art.kind);
    latestPerKind.push(art);
  }

  const cap = Math.max(1, maxItems);
  let visible = latestPerKind.slice(0, cap);
  if (latestPerKind.length > cap) {
    const preferred = pickPreferredArtifact(latestPerKind);
    if (preferred && !visible.some((a) => a.id === preferred.id)) {
      visible = [...visible.slice(0, cap - 1), preferred];
    }
  }

  return {
    visible,
    all,
    totalCount,
    hiddenCount: Math.max(0, totalCount - visible.length),
    source: 'curated'
  };
}

/** Concise relative timestamp for artifact rows ("just now", "4m ago", "2h ago", "Dec 19"). */
export function formatArtifactTimestamp(
  iso: string | null | undefined,
  nowMs: number = Date.now()
): string {
  const ms = parseArtifactTimestampMs(iso);
  if (!Number.isFinite(ms)) return '';
  const diffSec = Math.max(0, Math.floor((nowMs - ms) / 1000));
  if (diffSec < 45) return 'just now';
  if (diffSec < 3600) return `${Math.max(1, Math.floor(diffSec / 60))}m ago`;
  if (diffSec < 86_400) return `${Math.floor(diffSec / 3600)}h ago`;
  if (diffSec < 7 * 86_400) return `${Math.floor(diffSec / 86_400)}d ago`;
  try {
    return new Date(ms).toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
  } catch {
    return '';
  }
}

/** Full localized date/time string for hover tooltips on artifact timestamps. */
export function formatFullTimestamp(iso: string | null | undefined): string {
  const ms = parseArtifactTimestampMs(iso);
  if (!Number.isFinite(ms)) return iso ?? '';
  try {
    return new Date(ms).toLocaleString(undefined, {
      month: 'short',
      day: 'numeric',
      hour: 'numeric',
      minute: '2-digit'
    });
  } catch {
    return iso ?? '';
  }
}

export type InlineStageChoice =
  | { kind: 'artifact'; artifactId: string }
  | { kind: 'diff' }
  | { kind: 'guide' };

export function isSameStageChoice(
  a: InlineStageChoice | null,
  b: InlineStageChoice | null
): boolean {
  if (a === b) return true;
  if (!a || !b || a.kind !== b.kind) return false;
  if (a.kind === 'artifact' && b.kind === 'artifact') {
    return a.artifactId === b.artifactId;
  }
  return true;
}

/** Toggle a stage pill: clicking the currently open pill collapses to `null`. */
export function toggleStageChoice(
  current: InlineStageChoice | null,
  clicked: InlineStageChoice
): InlineStageChoice | null {
  return isSameStageChoice(current, clicked) ? null : clicked;
}

/**
 * Validate the current stage choice against available artifacts and repo capabilities.
 * Returns `null` when collapsed or when the previously selected item is no longer available.
 */
export function resolveStageChoice(
  choice: InlineStageChoice | null,
  artifacts: readonly Pick<OrchArtifact, 'id'>[],
  canShowDiffAndGuide: boolean
): InlineStageChoice | null {
  if (!choice) return null;
  if (choice.kind === 'artifact') {
    return artifacts.some((a) => a.id === choice.artifactId) ? choice : null;
  }
  return canShowDiffAndGuide ? choice : null;
}

/** Returns true when the expanded inline stage benefits from wide-card width. */
export function shouldStageUseWideCard(params: {
  expanded: boolean;
  mode: 'artifact' | 'diff' | 'guide' | 'empty';
  artifactKind?: OrchArtifactKind | null;
  showSource?: boolean;
}): boolean {
  const { expanded, mode, artifactKind = null, showSource = false } = params;
  if (!expanded || mode === 'empty') return false;
  if (mode === 'diff') return true;
  if (mode !== 'artifact') return false;
  if (artifactKind === 'image') return true;
  if ((artifactKind === 'mermaid' || artifactKind === 'mockup' || artifactKind === 'design') && !showSource) return true;
  return false;
}
