import { parseUnifiedDiff, type ParsedDiffFile } from './diff';
import type {
  ChangeGuideFile,
  ChangeGuideResponse,
  HunkReview,
  ReviewHunk,
  ReviewLevel,
  ReviewStory,
  ReviewTier
} from './types';
export type DiffTierFilter = 'all' | 'worth_review' | 'hide_low_priority';

export interface GuideDisplayOptions {
  hideReviewed: boolean;
}

export const DEFAULT_GUIDE_DISPLAY_OPTIONS: GuideDisplayOptions = {
  hideReviewed: false
};

export const GUIDE_DISPLAY_OPTIONS_STORAGE_KEY = 'roger.changeGuide.displayOptions';

export const DIFF_TIER_FILTERS: { id: DiffTierFilter; label: string; hint: string }[] = [
  { id: 'all', label: 'All', hint: 'Every changed file' },
  { id: 'worth_review', label: 'Worth Review', hint: 'Unreviewed Must Review and Skim files' },
  { id: 'hide_low_priority', label: 'Hide Low Priority', hint: 'Hide lockfiles, generated files, docs and formatting' }
];

export const REVIEW_LEVEL_LABELS: Record<ReviewLevel, string> = {
  critical: 'Critical',
  high: 'High',
  medium: 'Medium',
  low: 'Low'
};

const TIER_LABELS: Record<ReviewTier, string> = {
  must_review: 'Must Review',
  skim: 'Skim',
  low_priority: 'Low Priority'
};

export function tierLabel(tier: ReviewTier): string {
  return TIER_LABELS[tier] ?? tier;
}

export function formatCount(n: number): string {
  return Math.max(0, Math.trunc(n)).toLocaleString('en-US');
}

export function splitPath(path: string): { dir: string; name: string } {
  const idx = path.lastIndexOf('/');
  if (idx === -1) return { dir: '', name: path };
  return { dir: path.slice(0, idx + 1), name: path.slice(idx + 1) };
}

export function guideFiles(guide: ChangeGuideResponse | null | undefined): ChangeGuideFile[] {
  if (!guide) return [];
  return [...guide.chapters.flatMap((chapter) => chapter.files), ...guide.low_priority.files];
}

/** Path used to key a parsed diff file against guide metadata and reviewed state. */
export function parsedFileKey(file: Pick<ParsedDiffFile, 'newPath' | 'displayPath'>): string {
  return file.newPath || file.displayPath;
}

export function toggleReviewedPath(reviewed: readonly string[], path: string): string[] {
  return reviewed.includes(path)
    ? reviewed.filter((p) => p !== path)
    : [...reviewed, path];
}

export function filterParsedFilesByTier(
  files: ParsedDiffFile[],
  meta: Record<string, ChangeGuideFile>,
  filter: DiffTierFilter,
  reviewed: ReadonlySet<string>
): ParsedDiffFile[] {
  if (filter === 'all') return files;
  return files.filter((file) => {
    const key = parsedFileKey(file);
    const tier = meta[key]?.tier ?? meta[file.oldPath]?.tier;
    // Unclassified files stay visible: hiding something the guide never saw would lose truth.
    if (!tier) return true;
    if (tier === 'low_priority') return false;
    if (filter === 'worth_review') return !reviewed.has(key);
    return true;
  });
}

export interface ReviewFileGroup {
  path: string;
  hunks: ReviewHunk[];
}

export interface ReviewStoryView {
  story: ReviewStory;
  /** Only the hunks to review, riskiest file first. */
  files: ReviewFileGroup[];
  /** Related hunks that stay collapsed with the story. */
  rest: ReviewHunk[];
  reviewCount: number;
  total: number;
}

export interface ReviewLayout {
  stories: ReviewStoryView[];
  unranked: ReviewHunk[];
  more: ReviewHunk[];
  /** Every hunk to review, in the order shown. */
  toReview: ReviewHunk[];
  total: number;
}

export function buildReviewLayout(review: HunkReview): ReviewLayout {
  const byKey = new Map(review.hunks.map((hunk) => [hunk.key, hunk]));
  const placed = new Set<string>();
  const stories = review.stories.map((story) => {
    const hunks = story.hunk_keys.flatMap((key) => byKey.get(key) ?? []);
    const files: ReviewFileGroup[] = [];
    const rest: ReviewHunk[] = [];
    for (const hunk of hunks) {
      placed.add(hunk.key);
      if (hunk.verdict !== 'review') {
        rest.push(hunk);
        continue;
      }
      const last = files.at(-1);
      if (last?.path === hunk.path) last.hunks.push(hunk);
      else files.push({ path: hunk.path, hunks: [hunk] });
    }
    return { story, files, rest, reviewCount: hunks.length - rest.length, total: hunks.length };
  });
  const loose = review.hunks.filter((hunk) => !placed.has(hunk.key));
  return {
    stories,
    unranked: loose.filter((hunk) => hunk.verdict === 'unranked'),
    more: loose.filter((hunk) => hunk.verdict !== 'unranked'),
    toReview: stories.flatMap((story) => story.files.flatMap((file) => file.hunks)),
    total: review.hunks.length
  };
}

export function reviewHunkCount(review: HunkReview): number {
  return review.hunks.filter((hunk) => hunk.verdict === 'review').length;
}

/** Ticking a whole file in the Diff tab counts for each of its hunks. */
export function isHunkReviewed(reviewed: ReadonlySet<string>, hunk: ReviewHunk): boolean {
  return reviewed.has(hunk.key) || reviewed.has(hunk.path);
}

export function toggleReviewedHunk(
  reviewed: readonly string[],
  hunk: ReviewHunk,
  hunks: readonly ReviewHunk[]
): string[] {
  if (!reviewed.includes(hunk.path)) return toggleReviewedPath(reviewed, hunk.key);
  const siblings = hunks
    .filter((other) => other.path === hunk.path && other.key !== hunk.key)
    .map((other) => other.key);
  const kept = reviewed.filter((entry) => entry !== hunk.path && entry !== hunk.key);
  return [...new Set([...kept, ...siblings])];
}

export function parseHunkPatch(path: string, patch: string): ParsedDiffFile | null {
  if (!patch) return null;
  const header = `diff --git a/${path} b/${path}\n--- a/${path}\n+++ b/${path}\n`;
  return parseUnifiedDiff(header + patch)[0] ?? null;
}

export function stepIndex(current: number, delta: number, length: number): number {
  if (length <= 0) return -1;
  if (current < 0) return delta >= 0 ? 0 : length - 1;
  return Math.min(length - 1, Math.max(0, current + delta));
}

export function parseDisplayOptions(raw: unknown): GuideDisplayOptions {
  if (!raw || typeof raw !== 'object') return { ...DEFAULT_GUIDE_DISPLAY_OPTIONS };
  const value = raw as Record<string, unknown>;
  return {
    hideReviewed:
      typeof value.hideReviewed === 'boolean'
        ? value.hideReviewed
        : DEFAULT_GUIDE_DISPLAY_OPTIONS.hideReviewed
  };
}
