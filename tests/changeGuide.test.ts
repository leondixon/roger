import { describe, expect, test } from 'bun:test';
import {
  buildReviewLayout,
  filterParsedFilesByTier,
  formatCount,
  isHunkReviewed,
  parseHunkPatch,
  parsedFileKey,
  reviewHunkCount,
  splitPath,
  stepIndex,
  tierLabel,
  toggleReviewedHunk,
  toggleReviewedPath
} from '../src/lib/changeGuide';
import { parseUnifiedDiff } from '../src/lib/diff';
import type { ChangeGuideFile, HunkReview, ReviewHunk } from '../src/lib/types';

function file(path: string, overrides: Partial<ChangeGuideFile> = {}): ChangeGuideFile {
  return {
    path,
    status: 'M',
    tier: 'must_review',
    category: 'implementation',
    risk: 'typical',
    reversibility: 'two_way',
    additions: 10,
    deletions: 2,
    reason: '',
    signals: [],
    default_collapsed: false,
    ...overrides
  };
}

function hunk(key: string, path: string, verdict: ReviewHunk['verdict'] = 'review'): ReviewHunk {
  return {
    key,
    path,
    old_start: 1,
    new_start: 1,
    additions: 1,
    deletions: 0,
    level: 'high',
    verdict,
    area: 'Payments',
    reason: null,
    rule: null,
    off_task: null,
    patch: '@@ -1,1 +1,2 @@\n const a = 1;\n+const b = 2;\n'
  };
}

function review(hunks: ReviewHunk[], storyKeys: string[][] = []): HunkReview {
  return {
    state: 'ranked',
    error: null,
    guide_found: false,
    guide_warnings: [],
    hunks,
    stories: storyKeys.map((keys, i) => ({
      id: `story-${i + 1}`,
      title: `Story ${i + 1}`,
      summary: '',
      level: 'high',
      hunk_keys: keys
    }))
  };
}

const RAW_DIFF = [
  'diff --git a/src/a.ts b/src/a.ts',
  '--- a/src/a.ts',
  '+++ b/src/a.ts',
  '@@ -1,1 +1,2 @@',
  ' const a = 1;',
  '+const b = 2;',
  'diff --git a/old/name.ts b/new/name.ts',
  'similarity index 90%',
  'rename from old/name.ts',
  'rename to new/name.ts',
  '--- a/old/name.ts',
  '+++ b/new/name.ts',
  '@@ -1,1 +1,1 @@',
  '-x',
  '+y',
  'diff --git a/bun.lock b/bun.lock',
  '--- a/bun.lock',
  '+++ b/bun.lock',
  '@@ -1,1 +1,1 @@',
  '-old',
  '+new',
  ''
].join('\n');

describe('formatting helpers', () => {
  test('formatCount adds thousands separators and clamps negatives', () => {
    expect(formatCount(1240)).toBe('1,240');
    expect(formatCount(7)).toBe('7');
    expect(formatCount(-5)).toBe('0');
  });

  test('tier labels are human copy', () => {
    expect(tierLabel('must_review')).toBe('Must Review');
    expect(tierLabel('low_priority')).toBe('Low Priority');
  });

  test('splitPath separates directory and filename', () => {
    expect(splitPath('src/lib/a.ts')).toEqual({ dir: 'src/lib/', name: 'a.ts' });
    expect(splitPath('README.md')).toEqual({ dir: '', name: 'README.md' });
  });
});

describe('guide indexing', () => {
  test('parsedFileKey prefers the new path', () => {
    expect(parsedFileKey({ newPath: 'b.ts', displayPath: 'a.ts → b.ts' })).toBe('b.ts');
    expect(parsedFileKey({ newPath: '', displayPath: 'a.ts' })).toBe('a.ts');
  });
});

describe('review layout', () => {
  const hunks = [
    hunk('a1', 'pay.ts'),
    hunk('a2', 'pay.ts', 'skim'),
    hunk('a3', 'pay.ts'),
    hunk('b1', 'report.ts'),
    hunk('u1', 'logic.ts', 'unranked'),
    hunk('m1', 'readme.md', 'mechanical')
  ];
  const data = review(hunks, [['a1', 'a2', 'a3', 'b1']]);

  test('stories show only the hunks to review, grouped by file', () => {
    const [story] = buildReviewLayout(data).stories;
    expect(story.files.map((f) => [f.path, f.hunks.map((h) => h.key)])).toEqual([
      ['pay.ts', ['a1', 'a3']],
      ['report.ts', ['b1']]
    ]);
    expect(story.rest.map((h) => h.key)).toEqual(['a2']);
    expect([story.reviewCount, story.total]).toEqual([3, 4]);
  });

  test('every hunk appears exactly once', () => {
    const layout = buildReviewLayout(data);
    const shown = [
      ...layout.toReview,
      ...layout.stories.flatMap((s) => s.rest),
      ...layout.unranked,
      ...layout.more
    ].map((h) => h.key);
    expect(shown.sort()).toEqual(hunks.map((h) => h.key).sort());
    expect(layout.unranked.map((h) => h.key)).toEqual(['u1']);
    expect(layout.more.map((h) => h.key)).toEqual(['m1']);
    expect(layout.total).toBe(6);
    expect(reviewHunkCount(data)).toBe(3);
  });

  test('a hunk patch renders on its own', () => {
    const parsed = parseHunkPatch('src/a.ts', hunks[0].patch);
    expect(parsed?.newPath).toBe('src/a.ts');
    expect(parsed?.additions).toBe(1);
    expect(parseHunkPatch('src/a.ts', '')).toBeNull();
  });
});

describe('reviewed ticks', () => {
  const hunks = [hunk('a1', 'pay.ts'), hunk('a2', 'pay.ts'), hunk('b1', 'report.ts')];

  test('toggleReviewedPath adds and removes without mutating input', () => {
    const start = ['a'];
    const added = toggleReviewedPath(start, 'b');
    expect(added).toEqual(['a', 'b']);
    expect(start).toEqual(['a']);
    expect(toggleReviewedPath(added, 'a')).toEqual(['b']);
  });

  test('ticking one hunk leaves the rest of its file unreviewed', () => {
    const next = new Set(toggleReviewedHunk([], hunks[0], hunks));
    expect(hunks.map((h) => isHunkReviewed(next, h))).toEqual([true, false, false]);
  });

  test('unticking a hunk of a file ticked in Diff keeps its siblings reviewed', () => {
    const next = new Set(toggleReviewedHunk(['pay.ts'], hunks[0], hunks));
    expect(hunks.map((h) => isHunkReviewed(next, h))).toEqual([false, true, false]);
  });
});

describe('diff tier filter', () => {
  const parsed = parseUnifiedDiff(RAW_DIFF);
  const meta = {
    'src/a.ts': file('src/a.ts'),
    'old/name.ts': file('old/name.ts', { tier: 'skim' }),
    'bun.lock': file('bun.lock', { tier: 'low_priority' })
  };
  const paths = (files: typeof parsed) => files.map(parsedFileKey);

  test('all keeps every file', () => {
    expect(paths(filterParsedFilesByTier(parsed, meta, 'all', new Set()))).toEqual([
      'src/a.ts',
      'new/name.ts',
      'bun.lock'
    ]);
  });

  test('hide low priority drops low-priority files and falls back to old path metadata', () => {
    expect(paths(filterParsedFilesByTier(parsed, meta, 'hide_low_priority', new Set()))).toEqual([
      'src/a.ts',
      'new/name.ts'
    ]);
  });

  test('worth review additionally drops reviewed files', () => {
    expect(paths(filterParsedFilesByTier(parsed, meta, 'worth_review', new Set(['src/a.ts'])))).toEqual([
      'new/name.ts'
    ]);
  });

  test('files missing from the guide stay visible', () => {
    expect(paths(filterParsedFilesByTier(parsed, {}, 'worth_review', new Set()))).toHaveLength(3);
  });
});

describe('keyboard stepping', () => {
  test('stepIndex starts at the edges and clamps', () => {
    expect(stepIndex(-1, 1, 3)).toBe(0);
    expect(stepIndex(-1, -1, 3)).toBe(2);
    expect(stepIndex(0, -1, 3)).toBe(0);
    expect(stepIndex(2, 1, 3)).toBe(2);
    expect(stepIndex(1, 1, 3)).toBe(2);
    expect(stepIndex(0, 1, 0)).toBe(-1);
  });
});
