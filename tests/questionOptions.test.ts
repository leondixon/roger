import { describe, expect, test } from 'bun:test';
import {
  extractQuestionOptions,
  extractQuestionOptionsWithRemainder,
  formatQuestionAnswers,
  parseFormattedQuestionAnswers,
  type QuestionAnswer
} from '../src/lib/questionOptions';

describe('extractQuestionOptions', () => {
  test('extracts a single question with numbered options and detects Recommended', () => {
    const md = [
      'Ready to lock in the AOE-1 Spec and start building?',
      '',
      '1. **(Recommended)** Approve AOE-1 Spec + accept all 4 recommended Initiative defaults',
      '2. Approve AOE-1 Spec, but let me customize the 4 technical defaults below first',
      '3. Other (write your answer)'
    ].join('\n');

    const questions = extractQuestionOptions(md);
    expect(questions).toHaveLength(1);
    expect(questions[0].question).toBe('Ready to lock in the AOE-1 Spec and start building?');
    expect(questions[0].options).toHaveLength(2);
    expect(questions[0].options[0].recommended).toBe(true);
    expect(questions[0].options[0].label).toContain('Approve AOE-1 Spec');
    expect(questions[0].options[1].recommended).toBe(false);
  });

  test('extracts multiple questions from numbered questions with nested sub-options', () => {
    const md = [
      'Before we start, a few quick decisions:',
      '',
      '1. **Single-user vs. Multiplayer?**',
      '   - Single-user + AI personas (Recommended)',
      '   - Full multiplayer with auth',
      '',
      '2. **Where should execution run?**',
      '   - Cloud VM only',
      '   - Hybrid Cloud Brain + Local Mac',
      '',
      '3. **Notification style?**',
      '   - Concise proposals with action buttons',
      '   - Full chat updates'
    ].join('\n');

    const questions = extractQuestionOptions(md);
    expect(questions).toHaveLength(3);
    expect(questions[0].question).toBe('Single-user vs. Multiplayer?');
    expect(questions[0].options.map((o) => o.label)).toEqual([
      'Single-user + AI personas (Recommended)',
      'Full multiplayer with auth'
    ]);
    expect(questions[0].options[0].recommended).toBe(true);
    expect(questions[1].question).toBe('Where should execution run?');
    expect(questions[2].question).toBe('Notification style?');
  });

  test('extracts multiple questions from headings followed by bullet options', () => {
    const md = [
      '### 1. Which database should we use?',
      '- SQLite (Recommended)',
      '- PostgreSQL',
      '',
      '### 2. Include dark mode?',
      '- Yes, dark + light',
      '- Dark only'
    ].join('\n');

    const questions = extractQuestionOptions(md);
    expect(questions).toHaveLength(2);
    expect(questions[0].question).toBe('Which database should we use?');
    expect(questions[1].question).toBe('Include dark mode?');
  });

  test('extracts trailing question immediately after a numbered or lettered list', () => {
    const md = [
      'A. Keep the existing API shape',
      'B. Migrate to the new v2 endpoint',
      '',
      'Which approach do you prefer?'
    ].join('\n');

    const questions = extractQuestionOptions(md);
    expect(questions).toHaveLength(1);
    expect(questions[0].question).toBe('Which approach do you prefer?');
    expect(questions[0].options.map((o) => o.label)).toEqual([
      'Keep the existing API shape',
      'Migrate to the new v2 endpoint'
    ]);
  });

  test('does not trigger on regular summary lists or fenced code blocks', () => {
    const summary = [
      'I made the following changes:',
      '1. Fixed ordered list numbering in markdown.ts',
      '2. Added unit tests',
      '3. Verified all tests pass'
    ].join('\n');
    expect(extractQuestionOptions(summary)).toEqual([]);

    const codeOnly = [
      '```markdown',
      'Which option do you prefer?',
      '1. Option A',
      '2. Option B',
      '```'
    ].join('\n');
    expect(extractQuestionOptions(codeOnly)).toEqual([]);

    const summaryMentioningOption = [
      'Replaced the single-line `<input>` for the "Other" option in QuestionOptionsCard.svelte with an auto-resizing `<textarea>` so longer replies wrap and grow vertically instead of overflowing horizontally:',
      '- **Auto-resizing `<textarea>`**: Starts at 1 row and grows up to 160px.',
      '- **Top-aligned badge & wrapping styles**: Keeps the number badge aligned with the first line.',
      '- **Multi-line keyboard navigation**: Enter submits, Shift+Enter inserts a newline.'
    ].join('\n');
    expect(extractQuestionOptions(summaryMentioningOption)).toEqual([]);

    const summaryMentioningSelectAndDirection = [
      'Updated the select dropdown and scroll direction handling:',
      '- Fixed focus outline on the select trigger',
      '- Preserved scroll direction during resize'
    ].join('\n');
    expect(extractQuestionOptions(summaryMentioningSelectAndDirection)).toEqual([]);
  });

  test('still extracts explicit choice prompts without a trailing question mark', () => {
    const md = [
      'Would you like me to implement this? Specifically',
      '1. Deterministic unique robot avatar + color per agent',
      '2. Avatars in the Clank UI'
    ].join('\n');
    const qs = extractQuestionOptions(md);
    expect(qs).toHaveLength(1);
    expect(qs[0].options).toHaveLength(2);

    const optionsHeader = ['Here are your options:', '- Keep current behavior', '- Switch to new layout'].join('\n');
    expect(extractQuestionOptions(optionsHeader)).toHaveLength(1);
  });

  test('strips redundant [1], (1), [A] prefixes from bulleted and standalone option labels', () => {
    const md = [
      'When you say "my team around me can start chatting with me", who do you mean?',
      '- [1] (Recommended) Just my AI personas (PM, engineer, QA, etc.)',
      '- [2] Both my AI personas and real human coworkers',
      '- [3] Primarily real human coworkers',
      '- [4] Other (write your answer)',
      '',
      'Where should git repos, worktrees, and coding sessions actually run?',
      '- [1] (Recommended) Hybrid: VM runs personas & synced state, coding sessions can still run locally on Mac',
      '- [2] Everything on the VM (git repos, worktrees, and coding agents all live in the cloud)',
      '- [3] Flexible per-project (some repos on VM, some on Mac)'
    ].join('\n');

    const { questions, remainingMarkdown } = extractQuestionOptionsWithRemainder(md);
    expect(questions).toHaveLength(2);
    expect(questions[0].options.map((o) => o.label)).toEqual([
      '(Recommended) Just my AI personas (PM, engineer, QA, etc.)',
      'Both my AI personas and real human coworkers',
      'Primarily real human coworkers'
    ]);
    expect(questions[0].options[0].recommended).toBe(true);
    expect(questions[1].options.map((o) => o.label)).toEqual([
      '(Recommended) Hybrid: VM runs personas & synced state, coding sessions can still run locally on Mac',
      'Everything on the VM (git repos, worktrees, and coding agents all live in the cloud)',
      'Flexible per-project (some repos on VM, some on Mac)'
    ]);
    expect(remainingMarkdown).toBe('');
  });

  test('supports standalone bracketed [1] option lists and preserves non-question prose', () => {
    const md = [
      'I checked the cache layer and found two options.',
      '',
      '```ts',
      'const mode = "fast";',
      '```',
      '',
      'Which approach do you prefer?',
      '[1] In-memory LRU cache (Recommended)',
      '[2] SQLite-backed cache'
    ].join('\n');

    const { questions, remainingMarkdown } = extractQuestionOptionsWithRemainder(md);
    expect(questions).toHaveLength(1);
    expect(questions[0].question).toBe('Which approach do you prefer?');
    expect(questions[0].options.map((o) => o.label)).toEqual([
      'In-memory LRU cache (Recommended)',
      'SQLite-backed cache'
    ]);
    expect(remainingMarkdown).toBe(
      [
        'I checked the cache layer and found two options.',
        '',
        '```ts',
        'const mode = "fast";',
        '```'
      ].join('\n')
    );
  });

  test('strips extracted question blocks for nested and trailing-question forms while keeping intro prose', () => {
    const nested = [
      'Before we start, a quick check:',
      '',
      '1. **Single-user vs. Multiplayer?**',
      '   - (1) Single-user (Recommended)',
      '   - (2) Multiplayer'
    ].join('\n');

    const nestedRes = extractQuestionOptionsWithRemainder(nested);
    expect(nestedRes.questions).toHaveLength(1);
    expect(nestedRes.questions[0].options.map((o) => o.label)).toEqual([
      'Single-user (Recommended)',
      'Multiplayer'
    ]);
    expect(nestedRes.remainingMarkdown).toBe('Before we start, a quick check:');

    const trailing = [
      'A. Keep existing API',
      'B. Migrate to v2',
      '',
      'Which approach do you prefer?'
    ].join('\n');

    const trailingRes = extractQuestionOptionsWithRemainder(trailing);
    expect(trailingRes.questions).toHaveLength(1);
    expect(trailingRes.remainingMarkdown).toBe('');

    const indexedBullets = [
      '- [1] (Recommended) Thick colored left accent border on rounded cards',
      '- [2] Colored / tinted full borders on cards',
      '',
      'Which border style did you mean?'
    ].join('\n');

    const indexedRes = extractQuestionOptionsWithRemainder(indexedBullets);
    expect(indexedRes.questions).toHaveLength(1);
    expect(indexedRes.questions[0].question).toBe('Which border style did you mean?');
    expect(indexedRes.questions[0].options).toHaveLength(2);
    expect(indexedRes.remainingMarkdown).toBe('');
  });

  test('extracts numbered Open questions with inline context/recommendations and strips the heading', () => {
    const md = [
      '- The search index loads in the `(app)` layout, which covers all signed-in pages.',
      "- The index doesn't load for a read-only guest.",
      '',
      '**Open questions**',
      '',
      "1. **Which ID identifies a note in the search index?** I recommend `Note.id`, the database UUID that's already the note's identity.",
      '2. **Does the search indexer wait for cloud sync?** Thumbnails wait for the sync engine "complete" event (`lib/sync/status.tsx`). **I recommend waiting for sync the same way thumbnails do.**',
      '3. **Is the RFC 0007 queue and worker part of this issue or a separate one?** I recommend a separate issue that blocks the first search ticket.',
      "4. **Should `notes.delete` be wired into index cleanup now?** I recommend yes, because it's small.",
      '5. **Should the backend send note metadata (title, tags) when someone saves a note?** The indexer needs a title to rank results. I recommend yes.',
      '',
      "Answer what you can and I'll update the spec, save it as ABC-176's Spec in Linear, and record the answers in Decisions."
    ].join('\n');

    const { questions, remainingMarkdown } = extractQuestionOptionsWithRemainder(md);
    expect(questions).toHaveLength(5);
    expect(questions[0]).toEqual({
      id: 'q-1',
      question: 'Which ID identifies a note in the search index?',
      description: "I recommend `Note.id`, the database UUID that's already the note's identity.",
      options: []
    });
    expect(questions[1].question).toBe('Does the search indexer wait for cloud sync?');
    expect(questions[1].description).toContain('**I recommend waiting for sync the same way thumbnails do.**');
    expect(questions[3].question).toBe('Should notes.delete be wired into index cleanup now?');
    expect(questions[4].question).toBe(
      'Should the backend send note metadata (title, tags) when someone saves a note?'
    );
    expect(remainingMarkdown).toBe(
      [
        '- The search index loads in the `(app)` layout, which covers all signed-in pages.',
        "- The index doesn't load for a read-only guest.",
        '',
        "Answer what you can and I'll update the spec, save it as ABC-176's Spec in Linear, and record the answers in Decisions."
      ].join('\n')
    );

    const formatted = formatQuestionAnswers(questions, {
      [questions[0].id]: { kind: 'other', text: 'Use Note.id' },
      [questions[2].id]: { kind: 'other', text: 'Separate issue' }
    });
    expect(formatted).toBe(
      [
        '1. Which ID identifies a note in the search index?',
        '   Use Note.id',
        '',
        '2. Is the RFC 0007 queue and worker part of this issue or a separate one?',
        '   Separate issue'
      ].join('\n')
    );
  });

  test('extracts bulleted and mixed Open questions under a markdown heading', () => {
    const md = [
      '## Open questions',
      '',
      '1. **Which database should we use?**',
      '   - SQLite (Recommended)',
      '   - PostgreSQL',
      '2. **What is the retention policy for audit logs?** We default to 90 days unless compliance requires longer.'
    ].join('\n');

    const { questions, remainingMarkdown } = extractQuestionOptionsWithRemainder(md);
    expect(questions).toHaveLength(2);
    expect(questions[0].question).toBe('Which database should we use?');
    expect(questions[0].options).toHaveLength(2);
    expect(questions[1].question).toBe('What is the retention policy for audit logs?');
    expect(questions[1].description).toBe(
      'We default to 90 days unless compliance requires longer.'
    );
    expect(questions[1].options).toEqual([]);
    expect(remainingMarkdown).toBe('');

    const singleBullet = [
      '### Open questions',
      '- **Should we backfill historical records?** I recommend skipping backfill for v1.'
    ].join('\n');
    const singleRes = extractQuestionOptionsWithRemainder(singleBullet);
    expect(singleRes.questions).toHaveLength(1);
    expect(singleRes.questions[0].question).toBe('Should we backfill historical records?');
    expect(singleRes.questions[0].description).toBe('I recommend skipping backfill for v1.');
    expect(singleRes.remainingMarkdown).toBe('');
  });

  test('extracts an ordered list of 2+ open questions even without an Open questions heading', () => {
    const md = [
      'Before I start implementing:',
      '',
      '1. **Which region should host the worker?** I recommend `eu-west-1`.',
      '2. **Should retries use exponential backoff?** I recommend yes.'
    ].join('\n');

    const { questions, remainingMarkdown } = extractQuestionOptionsWithRemainder(md);
    expect(questions).toHaveLength(2);
    expect(questions[0].question).toBe('Which region should host the worker?');
    expect(questions[1].question).toBe('Should retries use exponential backoff?');
    expect(remainingMarkdown).toBe('Before I start implementing:');
  });

  test('gives each Open Question its own card with its recommendation even when followed by a "Reply with your answers" line', () => {
    const md = [
      '## Open Questions',
      '',
      "1. **Orchestration runtime:** Should Orchestration mode run your chosen Main Agent (e.g. Claude Opus or Gemini Neon) and instruct it to spawn your chosen Sub-agent (e.g. Gemini Helium) via `roger clank` (supports cross-provider pairs like Opus → Helium), or did you mean Antigravity's built-in Orchestrator model? (Recommendation: Roger-native Main → Sub via `roger clank` so any provider/model pair works.)",
      '2. **Default Main & Sub-agent pair:** What defaults do you want out of the box? (Recommendation: Main = Claude Opus (High) with fallback to Gemini 4 Neon (High), Sub-agent = Gemini 4 Helium (High).)',
      '3. **Where to edit Main & Sub-agent:** Should you be able to change Main and Sub-agent inline in the Model Picker (when Orchestration is selected) as well as in Settings, or only in Settings? (Recommendation: Both — Settings for defaults, inline in the picker for quick switching.)',
      '',
      "Reply with your answers (or tweaks to the spec) and I'll start implementing."
    ].join('\n');

    const { questions, remainingMarkdown } = extractQuestionOptionsWithRemainder(md);
    expect(questions).toHaveLength(3);
    expect(questions[0]).toEqual({
      id: 'q-1',
      question:
        "Orchestration runtime: Should Orchestration mode run your chosen Main Agent (e.g. Claude Opus or Gemini Neon) and instruct it to spawn your chosen Sub-agent (e.g. Gemini Helium) via roger clank (supports cross-provider pairs like Opus → Helium), or did you mean Antigravity's built-in Orchestrator model?",
      description:
        '(Recommendation: Roger-native Main → Sub via `roger clank` so any provider/model pair works.)',
      options: []
    });
    expect(questions[1]).toEqual({
      id: 'q-2',
      question: 'Default Main & Sub-agent pair: What defaults do you want out of the box?',
      description:
        '(Recommendation: Main = Claude Opus (High) with fallback to Gemini 4 Neon (High), Sub-agent = Gemini 4 Helium (High).)',
      options: []
    });
    expect(questions[2]).toEqual({
      id: 'q-3',
      question:
        'Where to edit Main & Sub-agent: Should you be able to change Main and Sub-agent inline in the Model Picker (when Orchestration is selected) as well as in Settings, or only in Settings?',
      description:
        '(Recommendation: Both — Settings for defaults, inline in the picker for quick switching.)',
      options: []
    });
    expect(remainingMarkdown).toBe(
      "Reply with your answers (or tweaks to the spec) and I'll start implementing."
    );
  });

  test('folds a single indented recommendation sub-bullet into the open question card description', () => {
    const md = [
      '## Open Questions',
      '',
      '1. **Orchestration runtime:** Should Orchestration mode run your chosen Main Agent?',
      '   - Recommendation: Roger-native Main → Sub via `roger clank`.',
      '2. **Default pair:** What defaults do you want?',
      '   - Recommendation: Main = Claude Opus (High), Sub-agent = Gemini 4 Helium (High).'
    ].join('\n');

    const { questions, remainingMarkdown } = extractQuestionOptionsWithRemainder(md);
    expect(questions).toHaveLength(2);
    expect(questions[0].question).toBe(
      'Orchestration runtime: Should Orchestration mode run your chosen Main Agent?'
    );
    expect(questions[0].description).toBe(
      'Recommendation: Roger-native Main → Sub via `roger clank`.'
    );
    expect(questions[0].options).toEqual([]);
    expect(questions[1].question).toBe('Default pair: What defaults do you want?');
    expect(questions[1].description).toBe(
      'Recommendation: Main = Claude Opus (High), Sub-agent = Gemini 4 Helium (High).'
    );
    expect(remainingMarkdown).toBe('');
  });

  test('does not hijack descriptive report/discrepancy lists with a trailing yes/no or action-offer question', () => {
    const items = [
      "1. **Everything is still in Backlog:** None of the rigging/mask/prop work already built in the repo (the 25-bone HumanoidRig with 2-joint hinged fingers/thumbs, idle/run/gather clips, humanoid-v1 base body, per-LOD team-color masks) is reflected in issue status or comments on AOE-43.",
      "2. **Rigging approach mismatch:** Linear's Decisions (D-003) and Spec call for Blender Rigify + offline CC0 mocap retargeting (explicitly no Mixamo), whereas the uncommitted code in pipeline/blender/ currently has a custom 25-bone procedural rig + procedural animations (stages/animations.py) plus Mixamo/AccuRIG export/import helpers (export_for_rigging.py, import_animated_glb.py).",
      "3. **Socket bone name mismatch:** Linear's Decisions & Spec refer to Hand_R / Spine_Upper, while manifest.json actually defines right_hand_tool (bone hand_l) and back_pack (bone chest)."
    ];
    const closing =
      'Want me to update Linear (Decisions / Spec / AOE-43) to sync those details, or leave it as the target spec for the upcoming native Bevy + Rigify/CC0 workflow?';

    const withMarkdownHeading = ['### Gaps / Discrepancies to Note', '', ...items, '', closing].join(
      '\n'
    );
    expect(extractQuestionOptionsWithRemainder(withMarkdownHeading)).toEqual({
      questions: [],
      remainingMarkdown: withMarkdownHeading
    });

    const withBoldHeading = ['**Gaps / Discrepancies to Note**', '', ...items, '', closing].join(
      '\n'
    );
    expect(extractQuestionOptionsWithRemainder(withBoldHeading)).toEqual({
      questions: [],
      remainingMarkdown: withBoldHeading
    });

    const withBoldColonHeading = [
      '**Gaps / Discrepancies to Note:**',
      '',
      ...items,
      '',
      closing
    ].join('\n');
    expect(extractQuestionOptionsWithRemainder(withBoldColonHeading)).toEqual({
      questions: [],
      remainingMarkdown: withBoldColonHeading
    });

    const withoutHeading = [...items, '', closing].join('\n');
    expect(extractQuestionOptionsWithRemainder(withoutHeading)).toEqual({
      questions: [],
      remainingMarkdown: withoutHeading
    });
  });

  test('does not hijack findings lists for non-selection follow-ups or when owned by a non-choice heading or colon intro', () => {
    const findings = [
      '1. **Missing timeout:** HTTP client waits indefinitely on stalled sockets.',
      '2. **Leaked listener:** Unsubscribe callback is never invoked on unmount.',
      '3. **Stale cache:** Invalidation skips nested keys.'
    ];

    const nonSelectionClosings = [
      'Want me to fix these?',
      'Should I commit and push?',
      'Would you like me to open a PR?',
      'Does this look right?',
      'Ready to proceed?',
      'Want me to check which file broke?',
      'Should we update the config, which is currently outdated?',
      'Reply with a summary once you review these.',
      'Select **Settings → Advanced** to try it.',
      'Which means the next deploy will cold-start.',
      'Done. Which reminds me, want me to tag a release?',
      'How would you like to proceed?'
    ];

    for (const closing of nonSelectionClosings) {
      const md = [...findings, '', closing].join('\n');
      expect(extractQuestionOptionsWithRemainder(md)).toEqual({
        questions: [],
        remainingMarkdown: md
      });
    }

    const headingOwners = [
      '### Gaps / Discrepancies to Note',
      '**Issues Found**',
      '__Issues Found__',
      'Here is what changed:'
    ];

    for (const owner of headingOwners) {
      const md = [owner, '', ...findings, '', 'Which one should I fix first?'].join('\n');
      expect(extractQuestionOptionsWithRemainder(md)).toEqual({
        questions: [],
        remainingMarkdown: md
      });
    }

    const choiceIntros: Array<{
      intro: string;
      items: string[];
      closing: string;
      options: string[];
    }> = [
      {
        intro: 'There are two ways to do this:',
        items: ['1. Alpha', '2. Beta'],
        closing: 'Which do you prefer?',
        options: ['Alpha', 'Beta']
      },
      {
        intro: '### Approaches',
        items: ['1. Alpha', '2. Beta'],
        closing: 'Which approach do you prefer?',
        options: ['Alpha', 'Beta']
      },
      {
        intro: '**Option A vs B**',
        items: ['A. Alpha', 'B. Beta'],
        closing: 'Which do you prefer?',
        options: ['Alpha', 'Beta']
      },
      {
        intro: 'Possible fixes:',
        items: ['1. Timeout retry', '2. Circuit breaker'],
        closing: 'Which fix do you prefer?',
        options: ['Timeout retry', 'Circuit breaker']
      },
      {
        intro: 'There are two ways to fix this bug:',
        items: ['1. Patch the parser', '2. Rewrite the tokenizer'],
        closing: 'Which do you prefer?',
        options: ['Patch the parser', 'Rewrite the tokenizer']
      },
      {
        intro: 'Two ways to resolve the issue:',
        items: ['1. Patch the parser', '2. Rewrite the tokenizer'],
        closing: 'Which approach should I take?',
        options: ['Patch the parser', 'Rewrite the tokenizer']
      },
      {
        intro: '### Options for handling errors',
        items: ['1. Fail fast', '2. Retry with backoff'],
        closing: 'Which do you prefer?',
        options: ['Fail fast', 'Retry with backoff']
      },
      {
        intro: '### Status bar placement',
        items: ['A. Top', 'B. Bottom'],
        closing: 'Which one?',
        options: ['Top', 'Bottom']
      },
      {
        intro: 'For the release notes, I can go two ways:',
        items: ['1. Concise', '2. Detailed'],
        closing: 'Which do you prefer?',
        options: ['Concise', 'Detailed']
      },
      {
        intro: 'For the progress indicator:',
        items: ['1. Spinner', '2. Bar'],
        closing: 'Which do you prefer?',
        options: ['Spinner', 'Bar']
      },
      {
        intro: 'Low-risk options:',
        items: ['1. Keep flag off', '2. Roll out to 5%'],
        closing: 'Which should we go with?',
        options: ['Keep flag off', 'Roll out to 5%']
      }
    ];

    for (const c of choiceIntros) {
      const md = [c.intro, '', ...c.items, '', c.closing].join('\n');
      const res = extractQuestionOptionsWithRemainder(md);
      expect(res.questions).toHaveLength(1);
      expect(res.questions[0].question).toBe(c.closing);
      expect(res.questions[0].options.map((o) => o.label)).toEqual(c.options);
      expect(res.remainingMarkdown).toBe(c.intro);
    }
  });

  test('still extracts genuine trailing selection prompts after option lists', () => {
    const cases: Array<{ md: string; question: string; options: string[] }> = [
      {
        md: [
          'A. Keep the existing API shape',
          'B. Migrate to the new v2 endpoint',
          '',
          'Which approach do you prefer?'
        ].join('\n'),
        question: 'Which approach do you prefer?',
        options: ['Keep the existing API shape', 'Migrate to the new v2 endpoint']
      },
      {
        md: ['1. Keep local storage', '2. Move state to SQLite', '', 'Which option do you prefer?'].join(
          '\n'
        ),
        question: 'Which option do you prefer?',
        options: ['Keep local storage', 'Move state to SQLite']
      },
      {
        md: ['1. Fast mode', '2. Thorough mode', '', 'Do you prefer 1 or 2?'].join('\n'),
        question: 'Do you prefer 1 or 2?',
        options: ['Fast mode', 'Thorough mode']
      },
      {
        md: ['1. Fast mode', '2. Balanced mode', '3. Thorough mode', '', 'Do you prefer 1, 2, or 3?'].join(
          '\n'
        ),
        question: 'Do you prefer 1, 2, or 3?',
        options: ['Fast mode', 'Balanced mode', 'Thorough mode']
      },
      {
        md: [
          '- [1] Left accent border',
          '- [2] Full tinted border',
          '',
          'Which border style did you mean?'
        ].join('\n'),
        question: 'Which border style did you mean?',
        options: ['Left accent border', 'Full tinted border']
      },
      {
        md: ['1. Keep as-is', '2. Rewrite cleanly', '', 'Reply with a number.'].join('\n'),
        question: 'Reply with a number.',
        options: ['Keep as-is', 'Rewrite cleanly']
      },
      {
        md: ['A. Minimal diff', 'B. Full refactor', '', 'Reply with A or B.'].join('\n'),
        question: 'Reply with A or B.',
        options: ['Minimal diff', 'Full refactor']
      },
      {
        md: ['1. Option alpha', '2. Option beta', '', 'Option 1 or option 2?'].join('\n'),
        question: 'Option 1 or option 2?',
        options: ['Option alpha', 'Option beta']
      },
      {
        md: ['1. Alpha', '2. Beta', '', '1 or 2?'].join('\n'),
        question: '1 or 2?',
        options: ['Alpha', 'Beta']
      },
      {
        md: ['1. Alpha', '2. Beta', '', 'Please pick one.'].join('\n'),
        question: 'Please pick one.',
        options: ['Alpha', 'Beta']
      },
      {
        md: ['A. Alpha', 'B. Beta', '', 'Let me know which you prefer.'].join('\n'),
        question: 'Let me know which you prefer.',
        options: ['Alpha', 'Beta']
      },
      {
        md: ['1. Alpha', '2. Beta', '', 'What approach should we take?'].join('\n'),
        question: 'What approach should we take?',
        options: ['Alpha', 'Beta']
      },
      {
        md: ['A. Keep v1', 'B. Ship v2', '', 'Should we do A or B?'].join('\n'),
        question: 'Should we do A or B?',
        options: ['Keep v1', 'Ship v2']
      },
      {
        md: ['1. Fast path', '2. Safe path', '', 'Should I go with 1 or 2?'].join('\n'),
        question: 'Should I go with 1 or 2?',
        options: ['Fast path', 'Safe path']
      },
      {
        md: ['1. Fast path', '2. Safe path', '', 'Want me to go with option 1 or option 2?'].join(
          '\n'
        ),
        question: 'Want me to go with option 1 or option 2?',
        options: ['Fast path', 'Safe path']
      },
      {
        md: ['1. Alpha', '2. Beta', '', 'Which border style did you mean? Let me know.'].join('\n'),
        question: 'Which border style did you mean? Let me know.',
        options: ['Alpha', 'Beta']
      },
      {
        md: ['1. Node 18.2', '2. Node 20.1', '', 'Which of 18.2 vs 20.1?'].join('\n'),
        question: 'Which of 18.2 vs 20.1?',
        options: ['Node 18.2', 'Node 20.1']
      },
      {
        md: ['1. Alpha', '2. Beta', '', 'Choose your favourite.'].join('\n'),
        question: 'Choose your favourite.',
        options: ['Alpha', 'Beta']
      }
    ];

    for (const c of cases) {
      const res = extractQuestionOptionsWithRemainder(c.md);
      expect(res.questions).toHaveLength(1);
      expect(res.questions[0].question).toBe(c.question);
      expect(res.questions[0].options.map((o) => o.label)).toEqual(c.options);
      expect(res.remainingMarkdown).toBe('');
    }
  });

  test('extracts distinct ordered and bulleted open questions preceded by a question prompt instead of squashing them into one card', () => {
    const ordered = [
      'Before I start, can you clarify a few things?',
      '',
      '1. **Which database should we use?** I recommend SQLite.',
      '2. **Should we wait for consent?** I recommend yes.'
    ].join('\n');

    const orderedRes = extractQuestionOptionsWithRemainder(ordered);
    expect(orderedRes.questions).toEqual([
      {
        id: 'q-1',
        question: 'Which database should we use?',
        description: 'I recommend SQLite.',
        options: []
      },
      {
        id: 'q-2',
        question: 'Should we wait for consent?',
        description: 'I recommend yes.',
        options: []
      }
    ]);
    expect(orderedRes.remainingMarkdown).toBe('Before I start, can you clarify a few things?');

    const bulleted = [
      'Before I start, can you clarify a few things?',
      '',
      '- **Which database should we use?** I recommend SQLite.',
      '- **Should we wait for consent?** I recommend yes.'
    ].join('\n');

    const bulletedRes = extractQuestionOptionsWithRemainder(bulleted);
    expect(bulletedRes.questions).toEqual([
      {
        id: 'q-1',
        question: 'Which database should we use?',
        description: 'I recommend SQLite.',
        options: []
      },
      {
        id: 'q-2',
        question: 'Should we wait for consent?',
        description: 'I recommend yes.',
        options: []
      }
    ]);
    expect(bulletedRes.remainingMarkdown).toBe('Before I start, can you clarify a few things?');

    const selectionPromptsWithQuestionOptions: Array<{
      prompt: string;
      expectedQuestion?: string;
      items: string[];
      options: string[];
    }> = [
      {
        prompt: 'Which question should we tackle first?',
        items: ['1. Which database should we use?', '2. Should we wait for consent?'],
        options: ['Which database should we use?', 'Should we wait for consent?']
      },
      {
        prompt: 'Which should I tackle first?',
        items: ['1. Should we add auth?', '2. Should we add caching?'],
        options: ['Should we add auth?', 'Should we add caching?']
      },
      {
        prompt: 'Which of these should I do first?',
        items: ['1. Should we add auth?', '2. Should we add caching?'],
        options: ['Should we add auth?', 'Should we add caching?']
      },
      {
        prompt: 'Which questions should I prioritise?',
        items: ['1. Should we add auth?', '2. Should we add caching?'],
        options: ['Should we add auth?', 'Should we add caching?']
      },
      {
        prompt: 'Which database should we use?',
        items: ['- Postgres?', '- SQLite?'],
        options: ['Postgres?', 'SQLite?']
      },
      {
        prompt: 'Which do you prefer?',
        items: ['- Is it fine to use Postgres? It scales.', '- Or should we use SQLite? Simpler.'],
        options: ['Is it fine to use Postgres? It scales.', 'Or should we use SQLite? Simpler.']
      },
      {
        prompt: 'Would you like me to:',
        expectedQuestion: 'Would you like me to',
        items: ['1. Add auth?', '2. Add caching?'],
        options: ['Add auth?', 'Add caching?']
      },
      {
        prompt: 'Would you like me to:',
        expectedQuestion: 'Would you like me to',
        items: ['- Add auth?', '- Add caching?'],
        options: ['Add auth?', 'Add caching?']
      },
      {
        prompt: 'Want me to do one of these?',
        items: ['1. Bump the version?', '2. Tag a release?'],
        options: ['Bump the version?', 'Tag a release?']
      },
      {
        prompt: 'How would you like to proceed?',
        items: ['1. Should I refactor first?', '2. Should I ship as-is?'],
        options: ['Should I refactor first?', 'Should I ship as-is?']
      }
    ];

    for (const c of selectionPromptsWithQuestionOptions) {
      const md = [c.prompt, '', ...c.items].join('\n');
      const res = extractQuestionOptionsWithRemainder(md);
      expect(res.questions).toHaveLength(1);
      expect(res.questions[0].question).toBe(c.expectedQuestion ?? c.prompt);
      expect(res.questions[0].options.map((o) => o.label)).toEqual(c.options);
      expect(res.remainingMarkdown).toBe('');
    }
  });
});

describe('formatQuestionAnswers', () => {
  test('formats single-question preset and custom Other replies as structured Q&A for the chat', () => {
    const qs = extractQuestionOptions('Pick a mode:\n1. Fast\n2. Thorough');
    const presetReply = formatQuestionAnswers(qs, {
      [qs[0].id]: { kind: 'preset', optionIndex: 0, text: 'Fast' }
    });
    expect(presetReply).toBe('1. Pick a mode\n   Fast');
    expect(parseFormattedQuestionAnswers(presetReply)).toEqual([
      { index: 1, question: 'Pick a mode', answer: 'Fast' }
    ]);

    const otherReply = formatQuestionAnswers(qs, {
      [qs[0].id]: { kind: 'other', text: 'Balanced mode please' }
    });
    expect(otherReply).toBe('1. Pick a mode\n   Balanced mode please');
    expect(parseFormattedQuestionAnswers(otherReply)).toEqual([
      { index: 1, question: 'Pick a mode', answer: 'Balanced mode please' }
    ]);

    const multiLineReply = formatQuestionAnswers(qs, {
      [qs[0].id]: { kind: 'other', text: 'First line\nSecond line' }
    });
    expect(multiLineReply).toBe('1. Pick a mode\n   First line\n   Second line');
    expect(parseFormattedQuestionAnswers(multiLineReply)).toEqual([
      { index: 1, question: 'Pick a mode', answer: 'First line\nSecond line' }
    ]);
  });

  test('formats multi-question answers and omits skipped questions', () => {
    const qs = extractQuestionOptions(
      '### 1. First question?\n- Alpha\n- Beta\n\n### 2. Second question?\n- One\n- Two\n\n### 3. Third question?\n- X\n- Y'
    );
    const answers: Record<string, QuestionAnswer> = {
      [qs[0].id]: { kind: 'preset', optionIndex: 0, text: 'Alpha' },
      [qs[2].id]: { kind: 'other', text: 'Custom Z' }
    };
    expect(formatQuestionAnswers(qs, answers)).toBe(
      '1. First question?\n   Alpha\n\n2. Third question?\n   Custom Z'
    );
  });

  test('strips (Recommended) and [1] prefixes from formatted answers and parses Q&A replies cleanly', () => {
    const legacyReply = [
      '1. When you say "my team around me can start chatting with me", who do you mean?',
      '   [1] (Recommended) Just my AI personas (PM, engineer, QA, etc.)',
      '',
      '2. Where should git repos, worktrees, and coding sessions actually run?',
      '   [1] (Recommended) Hybrid: VM runs personas & synced state, coding sessions can still run locally on Mac'
    ].join('\n');

    expect(parseFormattedQuestionAnswers(legacyReply)).toEqual([
      {
        index: 1,
        question: 'When you say "my team around me can start chatting with me", who do you mean?',
        answer: 'Just my AI personas (PM, engineer, QA, etc.)'
      },
      {
        index: 2,
        question: 'Where should git repos, worktrees, and coding sessions actually run?',
        answer:
          'Hybrid: VM runs personas & synced state, coding sessions can still run locally on Mac'
      }
    ]);

    expect(parseFormattedQuestionAnswers('Just a normal user message')).toBeNull();
    expect(parseFormattedQuestionAnswers('1. First item\n2. Second item')).toBeNull();

    const qs = extractQuestionOptions(
      'Pick a mode:\n- (Recommended) Fast\n- Thorough'
    );
    expect(
      formatQuestionAnswers(qs, {
        [qs[0].id]: { kind: 'preset', optionIndex: 0, text: '(Recommended) Fast' }
      })
    ).toBe('1. Pick a mode\n   Fast');
  });
});
