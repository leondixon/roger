import { describe, expect, test } from 'bun:test';
import {
  buildReadOnlyFollowupSpawnPayloads,
  classifyReviewCardDiffState,
  computeDiffSizeStats,
  formatReviewOutcome,
  hasPendingMergePushError,
  isNoDiffReviewCard,
  hasUntrackedCodeChanges,
  isReadOnlyReviewCard,
  suggestedActionKindLabel,
  isTaskClosedOrMerging,
  parseOutcomeInlineRuns,
  resolveNoDiffFollowupButton,
  resolveReadOnlyPrimaryAction,
  reviewGuideRecommendationTooltip,
  shouldRecommendReviewGuide,
  shouldShowCompletedTaskInReviewDeck,
  shouldShowReviewDiffPills
} from '../src/lib/orchestratorReviewMeta';
import { renderMarkdown } from '../src/lib/markdown';
import { isReadOnlyAuditTask } from '../src/lib/orchestratorPlanCard';
import type {
  Attachment,
  GitDiffResponse,
  OrchArtifact,
  OrchSuggestedAction,
  OrchTask,
  OrchTaskStatus
} from '../src/lib/types';

describe('formatReviewOutcome', () => {
  test('returns empty outcome when summary and fallback goal are blank', () => {
    expect(formatReviewOutcome('', '')).toEqual({
      lead: null,
      leadParagraphs: [],
      bullets: [],
      bulletRuns: [],
      tailParagraphs: [],
      blocks: [],
      truncated: false,
      raw: ''
    });
    expect(formatReviewOutcome('   ', null)).toEqual({
      lead: null,
      leadParagraphs: [],
      bullets: [],
      bulletRuns: [],
      tailParagraphs: [],
      blocks: [],
      truncated: false,
      raw: ''
    });
  });

  test('keeps a concise 1–2 sentence plain-English summary intact as lead', () => {
    const out = formatReviewOutcome(
      'Added keyboard navigation for cards. Verified with unit tests and web build.'
    );
    expect(out.lead).toBe(
      'Added keyboard navigation for cards. Verified with unit tests and web build.'
    );
    expect(out.bullets).toEqual([]);
    expect(out.truncated).toBe(false);
  });

  test('renders markdown bullets cleanly without raw syntax and preserves inline code runs', () => {
    const out = formatReviewOutcome(
      [
        '## Summary',
        '- Review cards now show **scannable outcome notes** instead of jargon.',
        '- Large diffs highlight the `Review guide` tab with a subtle outline.',
        '- Verified with unit tests and [build log](file:///tmp/build.log).'
      ].join('\n')
    );
    expect(out.lead).toBeNull();
    expect(out.bullets).toEqual([
      'Review cards now show scannable outcome notes instead of jargon.',
      'Large diffs highlight the Review guide tab with a subtle outline.',
      'Verified with unit tests and build log.'
    ]);
    expect(out.bulletRuns[1]).toEqual([
      { text: 'Large diffs highlight the ' },
      { text: 'Review guide', code: true },
      { text: ' tab with a subtle outline.' }
    ]);
    expect(out.truncated).toBe(false);
  });

  test('shows full long outcome bullets without mid-sentence ellipsis truncation by default', () => {
    const longBullets = [
      '- Submitting a prompt in the Orchestrator launcher now immediately engages a continuous forging animation above Roger (pneumatic press, glowing blueprint, and spark effects) while the new thread spins up.',
      '- Once the new thread(s) actually spawn, the same gantry seamlessly stamps and deploys each color-themed crew robot out onto orbit in quick succession—or gracefully retracts if launch fails.',
      '- Verified with unit tests for all forge lifecycle transitions (548 tests passing), clean UI lint + Svelte check (0 errors, 0 warnings), and a clean web production build.'
    ].join('\n');

    const out = formatReviewOutcome(longBullets);
    expect(out.lead).toBeNull();
    expect(out.bullets).toEqual([
      'Submitting a prompt in the Orchestrator launcher now immediately engages a continuous forging animation above Roger (pneumatic press, glowing blueprint, and spark effects) while the new thread spins up.',
      'Once the new thread(s) actually spawn, the same gantry seamlessly stamps and deploys each color-themed crew robot out onto orbit in quick succession—or gracefully retracts if launch fails.',
      'Verified with unit tests for all forge lifecycle transitions (548 tests passing), clean UI lint + Svelte check (0 errors, 0 warnings), and a clean web production build.'
    ]);
    expect(out.bullets.every((b) => !b.endsWith('…') && !b.endsWith('...'))).toBe(true);
    expect(out.truncated).toBe(false);
  });

  test('keeps all outcome bullets by default while still stripping fenced code and bare file-list sections', () => {
    const verbose = [
      '### Summary',
      'Here is a summary:',
      '- Updated worker completion prompts for plain-English summaries.',
      '- Added outcome formatting helper with unit tests.',
      '- Highlighted Review guide tab on large diffs.',
      '- Extra fourth bullet stays visible by default.',
      '- Extra fifth bullet stays visible by default.',
      '',
      '### Files Changed',
      '- backend/src/coordination/orchestrator/runner.rs',
      '- src/lib/orchestratorReviewMeta.ts',
      '',
      '```bash',
      'cargo test --manifest-path backend/Cargo.toml',
      '```'
    ].join('\n');

    const out = formatReviewOutcome(verbose);
    expect(out.lead).toBeNull();
    expect(out.bullets).toEqual([
      'Updated worker completion prompts for plain-English summaries.',
      'Added outcome formatting helper with unit tests.',
      'Highlighted Review guide tab on large diffs.',
      'Extra fourth bullet stays visible by default.',
      'Extra fifth bullet stays visible by default.'
    ]);
    // Truncated is true only because raw file-list/code-block clutter was stripped.
    expect(out.truncated).toBe(true);
    expect(out.raw).toBe(verbose);
  });

  test('honors explicit maxBullets and maxBulletChars caps when callers opt in', () => {
    const note = [
      '- First bullet with plenty of words so we can verify word-boundary trimming when explicitly requested.',
      '- Second bullet stays intact.',
      '- Third bullet gets capped when maxBullets is 2.'
    ].join('\n');

    const out = formatReviewOutcome(note, null, { maxBullets: 2, maxBulletChars: 55 });
    expect(out.bullets).toHaveLength(2);
    expect(out.bullets[0].endsWith('…')).toBe(true);
    expect(out.bullets[0].length).toBeLessThanOrEqual(55);
    expect(out.truncated).toBe(true);
  });

  test('converts a long multi-sentence paragraph wall into full untruncated scannable bullets', () => {
    const wall =
      'Implemented the new review summary formatter for orchestrator cards. ' +
      'Added a size heuristic that recommends the review guide when diffs span multiple files. ' +
      'Updated the worker system prompt to ask for concise user-facing notes. ' +
      'Ran cargo test, bun test, and the production web build to confirm everything passes cleanly.';
    const out = formatReviewOutcome(wall);
    expect(out.lead).toBeNull();
    expect(out.bullets).toEqual([
      'Implemented the new review summary formatter for orchestrator cards.',
      'Added a size heuristic that recommends the review guide when diffs span multiple files.',
      'Updated the worker system prompt to ask for concise user-facing notes.',
      'Ran cargo test, bun test, and the production web build to confirm everything passes cleanly.'
    ]);
    expect(out.truncated).toBe(false);
  });

  test('preserves multi-paragraph notes and trailing verification notes after bullets', () => {
    const structured = [
      'Raised Orchestrator card contrast across Review and Decision cards.',
      '- Switched outcome copy to `--text-primary` at comfortable reading size.',
      '- Removed default ellipsis truncation from outcome bullets.',
      '',
      'Verified cleanly with `bun run lint`, `bun test`, and `bun run build:web`.'
    ].join('\n');

    const out = formatReviewOutcome(structured);
    expect(out.lead).toBe('Raised Orchestrator card contrast across Review and Decision cards.');
    expect(out.bullets).toEqual([
      'Switched outcome copy to --text-primary at comfortable reading size.',
      'Removed default ellipsis truncation from outcome bullets.'
    ]);
    expect(out.tailParagraphs).toEqual([
      [
        { text: 'Verified cleanly with ' },
        { text: 'bun run lint', code: true },
        { text: ', ' },
        { text: 'bun test', code: true },
        { text: ', and ' },
        { text: 'bun run build:web', code: true },
        { text: '.' }
      ]
    ]);
    expect(out.truncated).toBe(false);
  });

  test('falls back to task goal when summary is empty', () => {
    const out = formatReviewOutcome('', 'Make Review Cards easier to scan at a glance.');
    expect(out.lead).toBe('Make Review Cards easier to scan at a glance.');
    expect(out.bullets).toEqual([]);
    expect(out.truncated).toBe(false);
  });

  test('does not split sentences on version numbers or abbreviations', () => {
    const out = formatReviewOutcome(
      'Upgraded parser to v2.1 (e.g. stricter quoting) without breaking existing cards.'
    );
    expect(out.lead).toBe(
      'Upgraded parser to v2.1 (e.g. stricter quoting) without breaking existing cards.'
    );
    expect(out.bullets).toEqual([]);
    expect(out.truncated).toBe(false);
  });

  test('parseOutcomeInlineRuns strips bold/links while keeping inline code tokens intact', () => {
    expect(
      parseOutcomeInlineRuns('Updated **`--text-primary`** in [`OrchestratorReviewCard.svelte`](file:///card.svelte).')
    ).toEqual([
      { text: 'Updated ' },
      { text: '--text-primary', code: true },
      { text: ' in ' },
      { text: 'OrchestratorReviewCard.svelte', code: true },
      { text: '.' }
    ]);
  });

  test('parseOutcomeInlineRuns renders bold spans cleanly across inline code and strips stray unclosed ** markers', () => {
    expect(parseOutcomeInlineRuns('**In `runner.rs`:** Raised the fallback limit cleanly.')).toEqual([
      { text: 'In ', bold: true },
      { text: 'runner.rs', code: true },
      { text: ':', bold: true },
      { text: ' Raised the fallback limit cleanly.' }
    ]);

    // Legacy or malformed unclosed `**` never leaks literal asterisks onto Review Cards.
    expect(parseOutcomeInlineRuns('**I…')).toEqual([{ text: 'I…' }]);
    expect(parseOutcomeInlineRuns('Keeps **balanced** bold and drops **dangling')).toEqual([
      { text: 'Keeps ' },
      { text: 'balanced', bold: true },
      { text: ' bold and drops dangling' }
    ]);
    // Snake_case identifiers with double underscores remain intact.
    expect(parseOutcomeInlineRuns('Preserves foo__bar_baz identifiers.')).toEqual([
      { text: 'Preserves foo__bar_baz identifiers.' }
    ]);
  });

  test('preserves multi-section headings, paragraphs, and long follow-up bullet lists in reading order', () => {
    const reply = [
      '### Why replies truncated',
      '- **Old 480-char cutoff:** `compact_outcome_fallback` sliced replies mid-bullet.',
      '- **Store cap:** `MAX_SUMMARY_CHARS` capped summaries at 2,000 characters.',
      '',
      '### Fix applied',
      '- **Generous cap:** Raised fallback and store limits so full multi-bullet answers render intact.',
      '- **Clean boundaries:** Extreme replies stop cleanly on paragraph, bullet, or sentence boundaries.',
      '',
      'Verified across backend and frontend test suites.'
    ].join('\n');

    const out = formatReviewOutcome(reply);
    expect(out.truncated).toBe(false);
    expect(out.blocks.map((b) => b.kind)).toEqual([
      'heading',
      'list',
      'heading',
      'list',
      'paragraph'
    ]);
    expect(out.blocks[0]).toEqual({
      kind: 'heading',
      runs: [{ text: 'Why replies truncated' }]
    });
    expect(out.blocks[2]).toEqual({
      kind: 'heading',
      runs: [{ text: 'Fix applied' }]
    });
    expect(out.bullets).toHaveLength(4);
    expect(out.bullets.every((b) => !b.includes('**'))).toBe(true);
  });

  const table = [
    '| Address | Still to do |',
    '|---|---|',
    '| uat.app (customer app) | Add **DNS** |',
    '| uat.api | Update `CORS` |'
  ].join('\n');

  test('keeps a table as its own block between paragraphs, with every row intact', () => {
    const out = formatReviewOutcome(`Two addresses left.\n${table}\n\nEverything else is live.`);
    expect(out.blocks).toEqual([
      { kind: 'paragraph', runs: [{ text: 'Two addresses left.' }] },
      { kind: 'table', markdown: table },
      { kind: 'paragraph', runs: [{ text: 'Everything else is live.' }] }
    ]);

    const html = renderMarkdown(table);
    expect(html).toContain('<th scope="col">Still to do</th>');
    expect(html).toContain('<td>uat.app (customer app)</td><td>Add <strong>DNS</strong></td>');
    expect(html).toContain('<td>uat.api</td><td>Update <code>CORS</code></td>');
  });

  test('keeps a table that directly follows bullets or is the whole summary', () => {
    const afterBullets = formatReviewOutcome(`- One\n- Two\n${table}\n- Three`);
    expect(afterBullets.blocks.map((b) => b.kind)).toEqual(['list', 'table', 'list']);
    expect(afterBullets.bullets).toEqual(['One', 'Two', 'Three']);

    expect(formatReviewOutcome(table).blocks).toEqual([{ kind: 'table', markdown: table }]);
  });

  test('leaves prose containing a pipe as a paragraph', () => {
    const out = formatReviewOutcome('Accepts a | b as input\nand nothing else.');
    expect(out.blocks).toEqual([
      { kind: 'paragraph', runs: [{ text: 'Accepts a | b as input and nothing else.' }] }
    ]);
  });

  test('preserves short contract fenced code blocks as code blocks', () => {
    const contractBlock = [
      '```ts',
      'export interface DomainNode {',
      '  id: string;',
      '  contracts?: string[];',
      '}',
      '```'
    ].join('\n');

    const out = formatReviewOutcome(`Added the domain contract field.\n\n${contractBlock}`);
    expect(out.truncated).toBe(false);
    expect(out.blocks).toEqual([
      { kind: 'paragraph', runs: [{ text: 'Added the domain contract field.' }] },
      { kind: 'code', markdown: contractBlock }
    ]);
  });

  test('strips long fenced code blocks and marks truncated true', () => {
    const lines = Array.from({ length: 11 }, (_, idx) => `const line${idx + 1} = ${idx + 1};`);
    const longBlock = ['```ts', ...lines, '```'].join('\n');

    const out = formatReviewOutcome(`Updated the handler.\n\n${longBlock}`);
    expect(out.truncated).toBe(true);
    expect(out.blocks.map((b) => b.kind)).toEqual(['paragraph']);
  });

  test('strips pure file-path fenced blocks and marks truncated true', () => {
    const pathBlock = [
      '```text',
      'src/lib/orchestratorReviewMeta.ts',
      'src/lib/components/orchestrator/OrchestratorReviewCard.svelte',
      '```'
    ].join('\n');

    const out = formatReviewOutcome(`Refactored review metadata.\n\n${pathBlock}`);
    expect(out.truncated).toBe(true);
    expect(out.blocks.map((b) => b.kind)).toEqual(['paragraph']);
  });

  test('preserves GFM callouts in both bullet-mode and prose-mode summaries in order', () => {
    const tipCallout = [
      '> [!TIP] Why this boundary',
      '> Keeps review formatting pure and easy to test.'
    ].join('\n');
    const noteCallout = ['> [!NOTE]', '> Remember to reindex existing projects.'].join('\n');

    const bulletSummary = [
      '- Added callout parsing to review metadata.',
      tipCallout,
      '- Kept file list stripping intact.',
      noteCallout
    ].join('\n');

    const bulletOut = formatReviewOutcome(bulletSummary);
    expect(bulletOut.truncated).toBe(false);
    expect(bulletOut.blocks.map((b) => b.kind)).toEqual(['list', 'callout', 'list', 'callout']);
    const firstCallout = bulletOut.blocks[1];
    const secondCallout = bulletOut.blocks[3];
    expect(firstCallout.kind).toBe('callout');
    expect(secondCallout.kind).toBe('callout');
    if (firstCallout.kind === 'callout') {
      expect(renderMarkdown(firstCallout.markdown)).toContain('md-alert-tip');
      expect(renderMarkdown(firstCallout.markdown)).toContain('Why this boundary');
    }
    if (secondCallout.kind === 'callout') {
      expect(renderMarkdown(secondCallout.markdown)).toContain('md-alert-note');
      expect(renderMarkdown(secondCallout.markdown)).toContain('Remember to reindex existing projects.');
    }

    const proseSummary = ['Updated the review card layout.', tipCallout, 'Verified end to end.'].join(
      '\n\n'
    );
    const proseOut = formatReviewOutcome(proseSummary);
    expect(proseOut.truncated).toBe(false);
    expect(proseOut.blocks.map((b) => b.kind)).toEqual(['paragraph', 'callout', 'paragraph']);
  });

  test('still strips Files changed sections and marks truncated true', () => {
    const summary = [
      'Added domain impact pills to the review card.',
      '',
      'Files changed:',
      '- src/lib/components/orchestrator/OrchestratorReviewCard.svelte',
      '- src/lib/orchestratorReviewMeta.ts'
    ].join('\n');

    const out = formatReviewOutcome(summary);
    expect(out.truncated).toBe(true);
    expect(out.blocks).toEqual([
      { kind: 'paragraph', runs: [{ text: 'Added domain impact pills to the review card.' }] }
    ]);
  });
});

describe('shouldRecommendReviewGuide & computeDiffSizeStats', () => {
  test('returns false for empty, unavailable, or small diffs', () => {
    expect(shouldRecommendReviewGuide(null)).toBe(false);
    expect(shouldRecommendReviewGuide({ files: 0, additions: 0, deletions: 0 })).toBe(false);
    expect(shouldRecommendReviewGuide({ files: 1, additions: 25, deletions: 10 })).toBe(false);
    expect(shouldRecommendReviewGuide({ files: 2, additions: 90, deletions: 40 })).toBe(false);
    expect(shouldRecommendReviewGuide({ files: 3, additions: 60, deletions: 30 })).toBe(false);
    expect(shouldRecommendReviewGuide({ files: 4, additions: 70, deletions: 49 })).toBe(false);
  });

  test('recommends Review guide when file count reaches threshold (>= 5 files)', () => {
    expect(shouldRecommendReviewGuide({ files: 5, additions: 15, deletions: 10 })).toBe(true);
    expect(reviewGuideRecommendationTooltip({ files: 5, additions: 15, deletions: 10 })).toBe(
      'Recommended for larger changes (5 files, 25 lines)'
    );
  });

  test('recommends Review guide when total changed lines reaches threshold (>= 200 lines)', () => {
    expect(shouldRecommendReviewGuide({ files: 1, additions: 160, deletions: 40 })).toBe(true);
    expect(shouldRecommendReviewGuide({ files: 2, additions: 199, deletions: 0 })).toBe(false);
    expect(shouldRecommendReviewGuide({ files: 2, additions: 200, deletions: 0 })).toBe(true);
  });

  test('recommends Review guide for medium-large multi-file changes (>= 3 files & >= 120 lines)', () => {
    expect(shouldRecommendReviewGuide({ files: 3, additions: 80, deletions: 40 })).toBe(true);
    expect(shouldRecommendReviewGuide({ files: 4, additions: 100, deletions: 25 })).toBe(true);
  });

  test('always recommends Review guide when diff is truncated', () => {
    expect(
      shouldRecommendReviewGuide({ files: 2, additions: 10, deletions: 5, truncated: true })
    ).toBe(true);
  });

  test('computes diff size stats safely from GitDiffResponse', () => {
    const unavailable: GitDiffResponse = {
      available: false,
      repo_root: null,
      branch: null,
      files: [],
      raw_diff: '',
      truncated: false,
      summary: '',
      error: 'Not a git repo'
    };
    expect(computeDiffSizeStats(unavailable)).toBeNull();

    const populated: GitDiffResponse = {
      available: true,
      repo_root: '/repo',
      branch: 'main',
      files: [
        { path: 'a.ts', status: 'M', additions: 42, deletions: 8 },
        { path: 'b.ts', status: 'A', additions: 110, deletions: 0 },
        { path: 'c.ts', status: 'M', additions: 12, deletions: 4 }
      ],
      raw_diff: '...',
      truncated: false,
      summary: '3 files changed',
      error: null
    };
    const stats = computeDiffSizeStats(populated);
    expect(stats).toEqual({
      files: 3,
      additions: 164,
      deletions: 12,
      truncated: false
    });
    expect(shouldRecommendReviewGuide(stats)).toBe(true);
  });
});

describe('read-only Audit/Research Review Card helpers', () => {
  const sampleActions: OrchSuggestedAction[] = [
    {
      id: 'act_contrast',
      label: 'Raise Orchestrator contrast tokens',
      description: 'Tighten muted copy and card borders',
      prompt: 'Create a plan to improve Orchestrator text contrast and focus rings.',
      kind: 'plan'
    },
    {
      id: 'act_mobile',
      label: 'Audit narrow viewport layout',
      description: 'Inspect deck spacing under 900px',
      prompt: 'Audit how the Orchestrator deck behaves on narrow viewports.',
      kind: 'research'
    }
  ];

  const docArtifact: OrchArtifact = {
    id: 'art_1',
    task_id: 'otask_1',
    decision_id: null,
    kind: 'doc',
    title: 'Accessibility Audit',
    path: null,
    content: '# Findings',
    created_at: '2026-12-20T00:00:00Z'
  };

  const sampleAttachment: Attachment = {
    id: 'att_1',
    filename: 'screenshot.png',
    original_name: 'screenshot.png',
    mime: 'image/png',
    url: '/api/attachments/screenshot.png',
    size: 1024,
    is_image: true,
    created_at: '2026-12-20T00:00:00Z'
  };

  test('isReadOnlyReviewCard separates read-only audit/research cards from code-branch cards', () => {
    // Worktree code-branch card is NEVER read-only.
    expect(
      isReadOnlyReviewCard(
        { worktree_path: '/tmp/wt/fix', project_id: 'proj_1', suggested_actions: sampleActions },
        [docArtifact],
        true
      )
    ).toBe(false);

    // Audit card with suggested_actions or doc/spec/mermaid artifact is read-only.
    expect(
      isReadOnlyReviewCard(
        { worktree_path: null, project_id: 'proj_1', suggested_actions: sampleActions },
        [],
        false
      )
    ).toBe(true);
    expect(
      isReadOnlyReviewCard(
        { worktree_path: null, project_id: 'proj_1', suggested_actions: [] },
        [docArtifact],
        false
      )
    ).toBe(true);

    // Actionless read-only research/analysis card (no artifacts) on worktree-enabled repo or no repo.
    expect(
      isReadOnlyReviewCard(
        { worktree_path: null, project_id: 'proj_1', suggested_actions: [] },
        [],
        true
      )
    ).toBe(true);
    expect(
      isReadOnlyReviewCard(
        { worktree_path: null, project_id: null, suggested_actions: [] },
        [],
        false
      )
    ).toBe(true);

    // In-place repo task with default_use_worktree=false and no audit signals stays standard review.
    expect(
      isReadOnlyReviewCard(
        { worktree_path: null, project_id: 'proj_1', suggested_actions: [] },
        [],
        false
      )
    ).toBe(false);
  });

  test('a thread that changed code is never read-only, even without a worktree', () => {
    const built = {
      worktree_path: null,
      project_id: 'proj_1',
      suggested_actions: sampleActions,
      changed_code: true
    };
    expect(isReadOnlyAuditTask(built, [docArtifact])).toBe(false);
    expect(isReadOnlyReviewCard(built, [docArtifact], true)).toBe(false);
    expect(isReadOnlyReviewCard({ ...built, changed_code: false }, [docArtifact], true)).toBe(true);
  });

  test('code changes are untracked only when a worktree project has no worktree to merge', () => {
    const built = { worktree_path: null, changed_code: true };
    expect(hasUntrackedCodeChanges(built, true)).toBe(true);
    expect(hasUntrackedCodeChanges({ ...built, worktree_path: '/tmp/wt/fix' }, true)).toBe(false);
    expect(hasUntrackedCodeChanges({ ...built, changed_code: false }, true)).toBe(false);
    expect(hasUntrackedCodeChanges({ ...built, merged_at: '2026-12-20T00:00:00Z' }, true)).toBe(
      false
    );
    expect(hasUntrackedCodeChanges(built, false)).toBe(false);
  });

  test('primary action label follows how many items are ticked', () => {
    const primary = (over: Partial<Parameters<typeof resolveReadOnlyPrimaryAction>[0]>) =>
      resolveReadOnlyPrimaryAction({
        selectedActions: [],
        hasSuggestedActions: true,
        hasInputContent: false,
        hasFindings: true,
        ...over
      });

    expect(primary({})).toMatchObject({ label: 'Start thread', enabled: false });
    expect(primary({}).tooltip).toContain('press Done (⌘2)');
    expect(primary({ hasInputContent: true })).toMatchObject({
      label: 'Start Plan Thread',
      enabled: true
    });
    expect(primary({ selectedActions: [sampleActions[0]] })).toMatchObject({
      label: 'Start Plan Thread',
      enabled: true
    });
    expect(primary({ selectedActions: [sampleActions[1]] }).label).toBe('Start Research Thread');
    expect(primary({ selectedActions: sampleActions })).toMatchObject({
      label: `Start ${sampleActions.length} threads`,
      enabled: true
    });
    expect(primary({ selectedActions: sampleActions, busyAction: 'spawn' })).toMatchObject({
      label: 'Starting…',
      enabled: false
    });
    expect(primary({ selectedActions: sampleActions, uploading: true }).enabled).toBe(false);

    expect(primary({ hasSuggestedActions: false })).toMatchObject({
      label: 'Start Plan Thread',
      enabled: true
    });
    expect(primary({ hasSuggestedActions: false, busyAction: 'spawn' }).enabled).toBe(false);
    expect(primary({ hasSuggestedActions: false, uploading: true }).enabled).toBe(false);
    expect(primary({ hasSuggestedActions: false, hasFindings: false })).toMatchObject({
      label: 'Start Plan Thread',
      enabled: false
    });
  });

  test('an empty input starts one Plan thread from the card findings', () => {
    const fromFindings = (inputText: string) =>
      buildReadOnlyFollowupSpawnPayloads({
        selectedActions: [],
        inputText,
        rawDraftText: inputText,
        findingsTitle: 'Audit: Footer contrast'
      });

    const [payload, ...rest] = fromFindings('  ');
    expect(rest).toEqual([]);
    expect(payload).toMatchObject({ title: 'Plan: Footer contrast', start_in_plan_mode: true });
    expect(payload.prompt).toContain('findings');

    expect(fromFindings('Only fix the buttons')).toEqual([
      { prompt: 'Only fix the buttons', start_in_plan_mode: true }
    ]);
  });

  test('several ticked items each get their own prompt, the shared direction, and sibling titles', () => {
    const payloads = buildReadOnlyFollowupSpawnPayloads({
      selectedActions: sampleActions.slice(0, 2),
      inputText: 'Keep it small.',
      attachments: [sampleAttachment]
    });
    expect(payloads.map((p) => p.action_id)).toEqual(['act_contrast', 'act_mobile']);
    expect(payloads.map((p) => p.start_in_plan_mode)).toEqual([true, false]);
    expect(payloads[0].sibling_titles).toEqual([sampleActions[1].label]);
    expect(payloads[1].sibling_titles).toEqual([sampleActions[0].label]);
    for (const [i, payload] of payloads.entries()) {
      expect(payload.prompt).toBe(
        `${sampleActions[i].prompt}\n\nAdditional direction:\nKeep it small.`
      );
      expect(payload.attachments).toEqual([sampleAttachment]);
    }
  });

  test('badge, button and started thread follow the kind of the ticked items', () => {
    const push: OrchSuggestedAction = {
      id: 'act_push',
      label: 'Push main to GitHub now',
      prompt: 'Push local main to origin/main.',
      kind: 'run'
    };
    const [plan, research] = sampleActions;
    const label = (...selectedActions: OrchSuggestedAction[]) =>
      resolveReadOnlyPrimaryAction({
        selectedActions,
        hasSuggestedActions: true,
        hasInputContent: false,
        hasFindings: true
      }).label;

    expect([plan, research, push].map(suggestedActionKindLabel)).toEqual([
      'Plan',
      'Research',
      'Run'
    ]);
    expect(suggestedActionKindLabel({})).toBe('Plan');

    expect(label(push)).toBe('Run now');
    expect(label(push, { ...push, id: 'act_push_2' })).toBe('Run 2 now');
    expect(label(plan, { ...plan, id: 'act_plan_2' })).toBe('Start 2 Plan Threads');
    expect(label(push, plan)).toBe('Start 2 threads');

    const [payload] = buildReadOnlyFollowupSpawnPayloads({ selectedActions: [push], inputText: '' });
    expect(payload).toMatchObject({ action_id: 'act_push', start_in_plan_mode: false });
  });

  test('buildReadOnlyFollowupSpawnPayloads handles selected actions, extra nuance, custom direction, quotes, and attachments', () => {
    // 1. Selected Plan action without extra direction
    expect(
      buildReadOnlyFollowupSpawnPayloads({
        selectedActions: [sampleActions[0]],
        inputText: ''
      })
    ).toEqual([{
      title: 'Raise Orchestrator contrast tokens',
      prompt: 'Create a plan to improve Orchestrator text contrast and focus rings.',
      action_id: 'act_contrast',
      start_in_plan_mode: true
    }]);

    // 2. Selected Research action with extra direction + attachment
    expect(
      buildReadOnlyFollowupSpawnPayloads({
        selectedActions: [sampleActions[1]],
        inputText: 'Pay special attention to the footer buttons.',
        attachments: [sampleAttachment]
      })
    ).toEqual([{
      title: 'Audit narrow viewport layout',
      prompt:
        'Audit how the Orchestrator deck behaves on narrow viewports.\n\nAdditional direction:\nPay special attention to the footer buttons.',
      action_id: 'act_mobile',
      start_in_plan_mode: false,
      attachments: [sampleAttachment]
    }]);

    // 3. Empty custom direction returns nothing
    expect(
      buildReadOnlyFollowupSpawnPayloads({
        selectedActions: [],
        inputText: '   '
      })
    ).toEqual([]);

    // 4. Custom direction with quoted text uses clean rawDraftText as title
    expect(
      buildReadOnlyFollowupSpawnPayloads({
        selectedActions: [],
        inputText: 'Regarding Accessibility Audit:\n> Contrast is low\n\nFix footer contrast',
        rawDraftText: 'Fix footer contrast'
      })
    ).toEqual([{
      title: 'Fix footer contrast',
      prompt: 'Regarding Accessibility Audit:\n> Contrast is low\n\nFix footer contrast',
      start_in_plan_mode: true
    }]);

    // 5. Attachment-only custom direction spawns cleanly with fallback prompt
    const [attachOnly] = buildReadOnlyFollowupSpawnPayloads({
      selectedActions: [],
      inputText: '',
      attachments: [sampleAttachment]
    });
    expect(attachOnly).toBeDefined();
    expect(attachOnly?.start_in_plan_mode).toBe(true);
    expect(attachOnly?.attachments).toEqual([sampleAttachment]);
    expect(attachOnly?.prompt).toContain('attached files');
  });
});

describe('no-diff Review Card detection and actions', () => {
  const cleanDiff: GitDiffResponse = {
    available: true,
    repo_root: '/tmp/repo',
    branch: 'roger/test-email-123',
    files: [],
    raw_diff: '',
    truncated: false,
    summary: 'Working tree clean',
    error: null,
    commits_ahead: 0
  };

  const editedDiff: GitDiffResponse = {
    ...cleanDiff,
    files: [{ path: 'src/app.ts', status: 'M', additions: 4, deletions: 1, truncated: false }],
    summary: '1 file changed (+4 / -1)'
  };

  const emptyCommitDiff: GitDiffResponse = {
    ...cleanDiff,
    commits_ahead: 1
  };

  const unavailableDiff: GitDiffResponse = {
    ...cleanDiff,
    available: false,
    error: 'Worktree directory does not exist'
  };

  test('classifyReviewCardDiffState distinguishes checking, no_changes, has_changes, and unavailable', () => {
    expect(
      classifyReviewCardDiffState({ shouldProbe: false, status: 'idle', diff: null })
    ).toBe('not_applicable');

    expect(
      classifyReviewCardDiffState({ shouldProbe: true, status: 'idle', diff: null })
    ).toBe('checking');
    expect(
      classifyReviewCardDiffState({ shouldProbe: true, status: 'loading', diff: null })
    ).toBe('checking');

    expect(
      classifyReviewCardDiffState({ shouldProbe: true, status: 'loaded', diff: cleanDiff })
    ).toBe('no_changes');
    expect(isNoDiffReviewCard('no_changes')).toBe(true);
    expect(isNoDiffReviewCard('has_changes')).toBe(false);

    expect(
      classifyReviewCardDiffState({ shouldProbe: true, status: 'loaded', diff: editedDiff })
    ).toBe('has_changes');
    expect(
      classifyReviewCardDiffState({ shouldProbe: true, status: 'loaded', diff: emptyCommitDiff })
    ).toBe('has_changes');

    expect(
      classifyReviewCardDiffState({ shouldProbe: true, status: 'error', diff: null })
    ).toBe('unavailable');
    expect(
      classifyReviewCardDiffState({ shouldProbe: true, status: 'loaded', diff: unavailableDiff })
    ).toBe('unavailable');
  });

  test('shouldShowReviewDiffPills offers Diff & Review guide without waiting on the change check', () => {
    expect(
      shouldShowReviewDiffPills({ hasRepo: true, isReadOnlyCard: false, diffState: 'checking' })
    ).toBe(true);
    expect(
      shouldShowReviewDiffPills({ hasRepo: true, isReadOnlyCard: false, diffState: 'no_changes' })
    ).toBe(false);
    expect(
      shouldShowReviewDiffPills({ hasRepo: true, isReadOnlyCard: true, diffState: 'has_changes' })
    ).toBe(false);
    expect(
      shouldShowReviewDiffPills({ hasRepo: false, isReadOnlyCard: false, diffState: 'has_changes' })
    ).toBe(false);

    expect(
      shouldShowReviewDiffPills({ hasRepo: true, isReadOnlyCard: false, diffState: 'has_changes' })
    ).toBe(true);
    expect(
      shouldShowReviewDiffPills({ hasRepo: true, isReadOnlyCard: false, diffState: 'unavailable' })
    ).toBe(true);
  });

  test('resolveNoDiffFollowupButton focuses when empty and sends when content is present', () => {
    expect(resolveNoDiffFollowupButton({ hasInputContent: false })).toEqual({
      label: 'Follow up',
      mode: 'focus',
      tooltip: 'Run another test or ask a follow-up in this thread'
    });

    expect(resolveNoDiffFollowupButton({ hasInputContent: true })).toEqual({
      label: 'Send follow-up',
      mode: 'send',
      tooltip: 'Send your follow-up to resume this thread in the background'
    });

    expect(resolveNoDiffFollowupButton({ hasInputContent: true, busyAction: 'followup' })).toEqual({
      label: 'Sending…',
      mode: 'send',
      tooltip: 'Sending follow-up to resume this thread'
    });
  });

  test('server-persisted merge/acknowledgement fields keep completed cards closed across reloads', () => {
    const emptyAck = new Set<string>();
    const emptyBlocked = new Set<string>();

    expect(
      isTaskClosedOrMerging({
        merge_queued: false,
        merge_in_progress: false,
        merged_at: null,
        acknowledged_at: null
      })
    ).toBe(false);
    expect(isTaskClosedOrMerging({ merge_in_progress: true })).toBe(true);
    expect(isTaskClosedOrMerging({ merged_at: '2026-12-21T14:00:00Z' })).toBe(true);
    expect(isTaskClosedOrMerging({ acknowledged_at: '2026-12-21T14:00:00Z' })).toBe(true);
    expect(isTaskClosedOrMerging({ merge_queued: true })).toBe(true);

    const resolving = (mode: 'merge' | 'review') => ({
      conflict_resolution: {
        mode,
        base_branch: 'main',
        files: [],
        attempts: 1,
        handed_over: false,
        original_summary: ''
      }
    });
    expect(isTaskClosedOrMerging(resolving('merge'))).toBe(true);
    expect(isTaskClosedOrMerging(resolving('review'))).toBe(false);

    // Unmerged, unacknowledged completed task shows in deck.
    expect(
      shouldShowCompletedTaskInReviewDeck(
        { id: 't1', status: 'completed', merge_in_progress: false, merged_at: null, acknowledged_at: null },
        emptyAck,
        emptyBlocked
      )
    ).toBe(true);

    // Even with an empty localStorage ack set (e.g. after mid-merge Vite reload),
    // server-side merge_in_progress / merged_at / acknowledged_at keeps the card closed.
    expect(
      shouldShowCompletedTaskInReviewDeck(
        { id: 't2', status: 'completed', merge_in_progress: true },
        emptyAck,
        emptyBlocked
      )
    ).toBe(false);
    expect(
      shouldShowCompletedTaskInReviewDeck(
        { id: 't3', status: 'completed', merged_at: '2026-12-21T14:00:00Z' },
        emptyAck,
        emptyBlocked
      )
    ).toBe(false);
    expect(
      shouldShowCompletedTaskInReviewDeck(
        { id: 't4', status: 'completed', acknowledged_at: '2026-12-21T14:00:00Z' },
        emptyAck,
        emptyBlocked
      )
    ).toBe(false);
  });

  test('shows review cards from hand-over until the thread starts shipping', () => {
    const none = new Set<string>();
    const visible = (status: OrchTaskStatus, extra: Partial<OrchTask> = {}) =>
      shouldShowCompletedTaskInReviewDeck({ id: 't', status, ...extra }, none, none);

    for (const status of ['testing', 'ready_to_ship', 'completed'] as const) {
      expect(visible(status)).toBe(true);
      expect(visible(status, { merge_queued: true })).toBe(false);
      expect(visible(status, { merge_in_progress: true })).toBe(false);
      expect(visible(status, { acknowledged_at: '2026-12-21T14:00:00Z' })).toBe(false);
    }
    for (const status of [
      'queued',
      'running',
      'paused',
      'needs_decision',
      'needs_approval',
      'shipping',
      'failed',
      'cancelled'
    ] as const) {
      expect(visible(status)).toBe(false);
      expect(visible(status, { merge_queued: true })).toBe(false);
    }
  });

  test('push-failed local merges stay open in the deck and never collapse to read-only cards', () => {
    const emptyAck = new Set<string>();
    const emptyBlocked = new Set<string>();

    expect(
      hasPendingMergePushError({
        merge_push_error: 'branch protected',
        acknowledged_at: null
      })
    ).toBe(true);
    expect(
      hasPendingMergePushError({
        merge_push_error: 'branch protected',
        acknowledged_at: '2026-12-21T14:05:00Z'
      })
    ).toBe(false);
    expect(
      hasPendingMergePushError({
        merge_push_error: null,
        acknowledged_at: null
      })
    ).toBe(false);

    expect(
      isTaskClosedOrMerging({
        merged_at: '2026-12-21T14:00:00Z',
        merge_push_error: 'branch protected',
        acknowledged_at: null
      })
    ).toBe(false);
    expect(
      isTaskClosedOrMerging({
        merged_at: '2026-12-21T14:00:00Z',
        merge_push_error: 'branch protected',
        acknowledged_at: '2026-12-21T14:05:00Z'
      })
    ).toBe(true);
    expect(
      isTaskClosedOrMerging({
        merged_at: '2026-12-21T14:00:00Z',
        merge_push_error: null,
        acknowledged_at: null
      })
    ).toBe(true);

    expect(
      shouldShowCompletedTaskInReviewDeck(
        {
          id: 't-push-err',
          status: 'completed',
          merged_at: '2026-12-21T14:00:00Z',
          merge_push_error: 'branch protected',
          acknowledged_at: null
        },
        emptyAck,
        emptyBlocked
      )
    ).toBe(true);

    expect(
      isReadOnlyReviewCard(
        {
          worktree_path: null,
          project_id: 'proj-1',
          suggested_actions: [],
          merge_push_error: 'branch protected',
          acknowledged_at: null
        },
        [],
        true
      )
    ).toBe(false);
  });
});
