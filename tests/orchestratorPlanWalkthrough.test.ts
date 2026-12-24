import { describe, expect, test } from 'bun:test';
import {
  anchorQuestionsToSections,
  buildPlanWalkthroughSteps,
  extractSectionPreview,
  formatPlanSubmission,
  formatRevisePlanLabel,
  isReadOnlyAuditTask,
  parsePlanMarkdownSections,
  pickPrimaryPlanArtifact,
  needsRevisionComment,
  stripRedundantPlanLeadingH1,
  UNANCHORED_SECTION_ID
} from '../src/lib/orchestratorPlanCard';
import {
  buildPlanChangePayload,
  diffPlanDocuments,
  diffWords,
  findPlanRevisionContext
} from '../src/lib/orchestratorPlanDiff';
import type { OrchArtifact, OrchDecision, OrchDecisionQuestion, OrchTask } from '../src/lib/types';

function makeArtifact(overrides: Partial<OrchArtifact> & { id: string }): OrchArtifact {
  return {
    task_id: 'otask_1',
    decision_id: null,
    kind: 'spec',
    title: 'Plan',
    path: null,
    content: '',
    created_at: '2026-12-20T10:00:00Z',
    ...overrides
  };
}

describe('orchestratorPlanCard — document parsing & section anchoring', () => {
  test('parses markdown headings while ignoring # comments inside code fences', () => {
    const md = [
      '# Implementation Plan',
      '',
      'High-level overview.',
      '',
      '## 1. Unit Normalization',
      'Map aliases cleanly.',
      '```bash',
      '# Not a heading inside fence',
      'echo ok',
      '```',
      '',
      '## 2. Icon Refresh',
      'Align viewBoxes.'
    ].join('\n');

    const sections = parsePlanMarkdownSections(md);
    expect(sections.map((s) => s.heading)).toEqual([
      'Implementation Plan',
      '1. Unit Normalization',
      '2. Icon Refresh'
    ]);
    expect(sections[1].body).toContain('# Not a heading inside fence');
  });

  test('strips redundant leading H1 matching Plan Card header title while keeping subheadings intact', () => {
    const md = [
      '# Plan: Linear Feature Parity in Orchestrator',
      '',
      '## Parity Audit: Chat vs Orchestrator',
      'Inspecting normal Chats against the Orchestrator reveals the exact gap.',
      '',
      '## Launcher Pill UX & Picker Entry Point',
      'Add the Linear picker entry point.'
    ].join('\n');

    const sections = parsePlanMarkdownSections(md, {
      headerTitle: 'Plan: Linear Feature Parity in Orchestrator'
    });
    expect(sections.map((s) => s.heading)).toEqual([
      'Parity Audit: Chat vs Orchestrator',
      'Launcher Pill UX & Picker Entry Point'
    ]);
    expect(sections[0].body).toContain('Inspecting normal Chats');
  });

  test('strips leading H1 across Plan: prefix, casing, whitespace, and punctuation differences', () => {
    const md = [
      '',
      '#   LINEAR Feature Parity in Orchestrator!  ',
      '',
      '---',
      '',
      '## Parity Audit',
      'Audit details.'
    ].join('\n');

    expect(
      stripRedundantPlanLeadingH1(md, 'Plan: Linear Feature Parity in Orchestrator')
    ).toBe('## Parity Audit\nAudit details.');

    const prefixedH1 = [
      '# Plan — Linear Feature Parity in Orchestrator',
      '',
      'Intro summary paragraph.',
      '',
      '## Parity Audit',
      'Audit details.'
    ].join('\n');

    const sections = parsePlanMarkdownSections(prefixedH1, {
      headerTitle: 'Linear Feature Parity in Orchestrator'
    });
    expect(sections.map((s) => s.heading)).toEqual(['Overview', 'Parity Audit']);
    expect(sections[0].body).toBe('Intro summary paragraph.');
  });

  test('strips a single top-level H1 banner even with distinct wording, ignoring # comments in fences', () => {
    const md = [
      '# Linear Parity Architecture Spec',
      '',
      '## 1. Shared Controller',
      '```bash',
      '# bash comment inside fence is not an H1',
      'bun test',
      '```',
      '',
      '## 2. Backend Context Forwarding',
      'Forward attached Linear chips.'
    ].join('\n');

    const sections = parsePlanMarkdownSections(md, {
      headerTitle: 'Plan: Linear Feature Parity in Orchestrator'
    });
    expect(sections.map((s) => s.heading)).toEqual([
      '1. Shared Controller',
      '2. Backend Context Forwarding'
    ]);
    expect(sections[0].body).toContain('# bash comment inside fence is not an H1');
  });

  test('preserves multi-H1 section headings and distinct leading ## subheadings', () => {
    const multiH1 = [
      '# Backend Changes',
      'Update routes.rs.',
      '',
      '# Frontend Changes',
      'Update OrchestratorView.svelte.'
    ].join('\n');

    const multiSections = parsePlanMarkdownSections(multiH1, {
      headerTitle: 'Plan: Full Stack Parity'
    });
    expect(multiSections.map((s) => s.heading)).toEqual([
      'Backend Changes',
      'Frontend Changes'
    ]);

    const leadingH2 = [
      '## Linear Feature Parity in Orchestrator',
      'Already a level-2 subheading.',
      '',
      '## Next Steps',
      'Run tests.'
    ].join('\n');

    const h2Sections = parsePlanMarkdownSections(leadingH2, {
      headerTitle: 'Plan: Linear Feature Parity in Orchestrator'
    });
    expect(h2Sections.map((s) => s.heading)).toEqual([
      'Linear Feature Parity in Orchestrator',
      'Next Steps'
    ]);
  });

  test('anchors questions by exact section_heading, substring, prompt overlap, and fallback', () => {
    const sections = parsePlanMarkdownSections([
      '## 1. Unit-Family Normalization',
      'Map 14 legacy unit aliases into canonical keys.',
      '',
      '## 2. Icon Refresh Scope',
      'Refresh misaligned 16x16 SVG viewBoxes.',
      '',
      '## 3. Rollout Plan',
      'Ship behind feature flag.'
    ].join('\n'));

    const questions: OrchDecisionQuestion[] = [
      {
        id: 'q1',
        prompt: 'Which alias strategy?',
        section_heading: 'Unit-Family Normalization',
        options: []
      },
      {
        id: 'q2',
        prompt: 'Which icons should be refreshed?',
        section_heading: 'Icon Refresh',
        options: []
      },
      {
        id: 'q3',
        prompt: 'Should rollout use a feature flag?',
        options: []
      },
      {
        id: 'q4',
        prompt: 'Pick a favorite color?',
        options: []
      }
    ];

    const map = anchorQuestionsToSections(sections, questions);
    expect(map.q1).toBe(sections[0].id);
    expect(map.q2).toBe(sections[1].id);
    expect(map.q3).toBe(sections[2].id);
    expect(map.q4).toBe(UNANCHORED_SECTION_ID);
  });

  test('formats queued section notes with [Section: <heading>] context', () => {
    const questions: OrchDecisionQuestion[] = [
      {
        id: 'q1',
        prompt: 'Alias strategy?',
        section_heading: '1. Unit-Family Normalization',
        options: [{ id: 'static', label: 'Static map', description: null, recommended: true }]
      }
    ];
    const answers = {
      q1: { optionId: 'static', customText: '', note: 'Preserve display casing for kB/s' }
    };

    const formatted = formatPlanSubmission({
      action: 'revise',
      questions,
      answers,
      discourse: '',
      sectionHeadingsByQuestionId: { q1: '1. Unit-Family Normalization' }
    });
    expect(formatted).toContain('[Section: 1. Unit-Family Normalization]');
    expect(formatted).toContain('Note: Preserve display casing for kB/s');
  });

  test('detects read-only audit tasks and picks primary spec artifact', () => {
    const auditTask: Pick<OrchTask, 'worktree_path' | 'suggested_actions'> = {
      worktree_path: null,
      suggested_actions: []
    };
    const buildTask: Pick<OrchTask, 'worktree_path' | 'suggested_actions'> = {
      worktree_path: '/tmp/wt/foo',
      suggested_actions: []
    };
    const docArt = makeArtifact({ id: 'a1', kind: 'doc', content: '# Audit' });
    const specArt = makeArtifact({ id: 'a2', kind: 'spec', content: '# Plan' });

    expect(isReadOnlyAuditTask(auditTask, [docArt])).toBe(true);
    expect(isReadOnlyAuditTask(buildTask, [docArt])).toBe(false);
    expect(pickPrimaryPlanArtifact([docArt, specArt])?.id).toBe('a2');
  });
});

describe('orchestratorPlanDiff — revision pairing & inline git diff', () => {
  test('pairs v2 against prior reviewed v1 spec and v3 against v2', () => {
    const v1 = makeArtifact({
      id: 'spec_v1',
      decision_id: 'dec_1',
      content: '## Overview\nOld text',
      created_at: '2026-12-20T10:00:00Z'
    });
    const v2 = makeArtifact({
      id: 'spec_v2',
      decision_id: 'dec_2',
      content: '## Overview\nNew text',
      created_at: '2026-12-20T10:05:00Z'
    });
    const v3 = makeArtifact({
      id: 'spec_v3',
      decision_id: 'dec_3',
      content: '## Overview\nFinal text',
      created_at: '2026-12-20T10:10:00Z'
    });
    const decisions: Array<Pick<OrchDecision, 'id' | 'kind' | 'status'>> = [
      { id: 'dec_1', kind: 'plan', status: 'resolved' },
      { id: 'dec_2', kind: 'plan', status: 'resolved' },
      { id: 'dec_3', kind: 'plan', status: 'pending' }
    ];

    const rev1 = findPlanRevisionContext([v1], v1, decisions);
    expect(rev1.version).toBe(1);
    expect(rev1.previous).toBeNull();

    const rev2 = findPlanRevisionContext([v2, v1], v2, decisions);
    expect(rev2.version).toBe(2);
    expect(rev2.previous?.id).toBe('spec_v1');

    const rev3 = findPlanRevisionContext([v3, v2, v1], v3, decisions);
    expect(rev3.version).toBe(3);
    expect(rev3.previous?.id).toBe('spec_v2');
  });

  test('computes section-, block-, and word-level git diff cleanly', () => {
    const v1 = [
      '## Overview',
      'Keep telemetry units consistent.',
      '',
      '## 1. Icons',
      'Replace all 32 icons on a 20x20 grid.',
      '',
      '## 2. Old Section',
      'Legacy cleanup step.'
    ].join('\n');

    const v2 = [
      '## Overview',
      'Keep telemetry units consistent.',
      '',
      '## 1. Icons',
      'Refresh only 9 misaligned icons on a 16x16 grid.',
      '',
      '## 3. Regression Tests',
      '- Add unit tests for 14 legacy aliases.',
      '- Run bun run lint before merging.'
    ].join('\n');

    const diff = diffPlanDocuments(v1, v2);
    expect(diff.hasDiff).toBe(true);
    expect(diff.summary.updatedSections).toBe(1);
    expect(diff.summary.addedSections).toBe(1);
    expect(diff.summary.removedSections).toBe(1);
    expect(diff.summary.changedSections).toBe(3);

    const overview = diff.sections.find((s) => s.heading === 'Overview');
    expect(overview?.status).toBe('unchanged');
    expect(overview?.previousHeading).toBe('Overview');
    expect(overview?.previousRawBody).toBe('Keep telemetry units consistent.');
    expect(overview?.rawBody).toBe('Keep telemetry units consistent.');

    const icons = diff.sections.find((s) => s.heading === '1. Icons');
    expect(icons?.status).toBe('updated');
    expect(icons?.previousHeading).toBe('1. Icons');
    expect(icons?.previousRawBody).toBe('Replace all 32 icons on a 20x20 grid.');
    expect(icons?.rawBody).toBe('Refresh only 9 misaligned icons on a 16x16 grid.');
    expect(icons?.blocks.length).toBe(1);
    expect(icons?.blocks[0].kind).toBe('modified');
    if (icons?.blocks[0].kind === 'modified') {
      const delWords = icons.blocks[0].wordOps
        .filter((o) => o.type === 'del')
        .map((o) => o.text)
        .join('');
      const addWords = icons.blocks[0].wordOps
        .filter((o) => o.type === 'add')
        .map((o) => o.text)
        .join('');
      expect(delWords).toContain('32');
      expect(addWords).toContain('9');
    }

    const added = diff.sections.find((s) => s.heading === '3. Regression Tests');
    expect(added?.status).toBe('added');
    expect(added?.previousHeading).toBeNull();
    expect(added?.previousRawBody).toBeNull();
    expect(added?.rawBody).toContain('Add unit tests');
    expect(added?.blocks.length).toBe(2);

    const removed = diff.sections.find((s) => s.heading === '2. Old Section');
    expect(removed?.status).toBe('removed');
    expect(removed?.previousHeading).toBe('2. Old Section');
    expect(removed?.previousRawBody).toBe('Legacy cleanup step.');
    expect(removed?.rawBody).toBe('');
  });

  test('diffPlanDocuments strips redundant leading H1 across revisions when headerTitle is set', () => {
    const v1 = [
      '# Plan: Linear Feature Parity in Orchestrator',
      '',
      '## Parity Audit',
      'Initial audit notes.'
    ].join('\n');
    const v2 = [
      '# Plan: Linear Feature Parity in Orchestrator',
      '',
      '## Parity Audit',
      'Updated audit notes with Linear Projects scope.'
    ].join('\n');

    const diff = diffPlanDocuments(v1, v2, {
      headerTitle: 'Plan: Linear Feature Parity in Orchestrator'
    });
    expect(diff.sections.map((s) => s.heading)).toEqual(['Parity Audit']);
    expect(diff.hasDiff).toBe(true);
    expect(diff.summary.updatedSections).toBe(1);
    expect(diff.summary.removedSections).toBe(0);
    // Raw markdown strings remain intact for full-screen Artifact view.
    expect(v2.startsWith('# Plan: Linear Feature Parity in Orchestrator')).toBe(true);
  });

  test('ignores whitespace and Markdown formatting noise when flagging changed sections', () => {
    const v1 = [
      '## 1. Scope',
      'Hide the site behind',
      'a **coming-soon** page.',
      '',
      '* First item',
      '* Second item',
      '',
      '1) Ship it',
      '',
      '## Settings',
      '| Key | Value |',
      '|---|---|',
      '| mode | on |'
    ].join('\n');
    const v2 = [
      '## 2. Scope',
      '',
      'Hide the site   behind a coming-soon page.  ',
      '',
      '- First item',
      '',
      '- Second item',
      '',
      '1. Ship it',
      '',
      '## Settings',
      '| Key  | Value |',
      '| :--- | ----- |',
      '| mode | on    |'
    ].join('\n');

    const diff = diffPlanDocuments(v1, v2);
    expect(diff.sections.map((s) => s.status)).toEqual(['unchanged', 'unchanged']);
    expect(diff.hasDiff).toBe(false);
  });

  test('still flags real edits inside lists, tables and code fences', () => {
    const doc = (item: string, cell: string, code: string) =>
      [
        '## List',
        `- ${item}`,
        '## Table',
        '| Key | Value |',
        '|---|---|',
        `| mode | ${cell} |`,
        '## Code',
        '```ts',
        code,
        '```',
        '## Same',
        'Untouched.'
      ].join('\n');

    const diff = diffPlanDocuments(doc('one', 'on', 'a ** b'), doc('two', 'off', 'a * b'));
    expect(diff.sections.map((s) => s.status)).toEqual([
      'updated',
      'updated',
      'updated',
      'unchanged'
    ]);
  });

  test('never pairs unrelated bodyless headings as a rename', () => {
    const diff = diffPlanDocuments(
      '## Cases\n### Login\nSame text.',
      '## Design\n### Login\nSame text.'
    );
    expect(diff.sections.map((s) => [s.heading, s.status])).toEqual([
      ['Design', 'added'],
      ['Login', 'unchanged'],
      ['Cases', 'removed']
    ]);
  });

  test('diffWords coalesces adjacent edits cleanly', () => {
    const ops = diffWords('Use static map for aliases', 'Use frozen static table for aliases');
    expect(ops.some((o) => o.type === 'del' && o.text.includes('map'))).toBe(true);
    expect(ops.some((o) => o.type === 'add' && o.text.includes('table'))).toBe(true);
  });
});

describe('orchestratorPlanCard — stepped Plan → Decisions → Approve flow', () => {
  const qs: OrchDecisionQuestion[] = [
    {
      id: 'q1',
      prompt: 'Choose outer surface framing',
      section_heading: 'Design Rules',
      options: [{ id: 'sheet', label: 'Single crisp hairline sheet', recommended: true }]
    },
    {
      id: 'q2',
      prompt: 'Choose decision context style',
      section_heading: 'Anchored Context',
      options: [{ id: 'excerpt', label: 'Compact collapsible excerpt', recommended: true }]
    }
  ];

  test('builds Plan → Decision 1 → Decision 2 → Approve when a Plan document is present', () => {
    const steps = buildPlanWalkthroughSteps({ hasPlanDocument: true, questions: qs });
    expect(steps.map((s) => ({ kind: s.kind, index: s.index, label: s.label }))).toEqual([
      { kind: 'plan', index: 0, label: 'Plan' },
      { kind: 'decision', index: 1, label: 'Decision 1' },
      { kind: 'decision', index: 2, label: 'Decision 2' },
      { kind: 'approve', index: 3, label: 'Approve' }
    ]);
    if (steps[1].kind === 'decision') {
      expect(steps[1].questionIndex).toBe(0);
      expect(steps[1].question.id).toBe('q1');
    }
  });

  test('builds Decision 1 → Decision 2 → Approve when no Plan document exists', () => {
    const steps = buildPlanWalkthroughSteps({ hasPlanDocument: false, questions: qs });
    expect(steps.map((s) => ({ kind: s.kind, index: s.index, label: s.label }))).toEqual([
      { kind: 'decision', index: 0, label: 'Decision 1' },
      { kind: 'decision', index: 1, label: 'Decision 2' },
      { kind: 'approve', index: 2, label: 'Approve' }
    ]);
  });

  test('returns empty stepper list when there are 0 open questions', () => {
    expect(buildPlanWalkthroughSteps({ hasPlanDocument: true, questions: [] })).toEqual([]);
    expect(buildPlanWalkthroughSteps({ hasPlanDocument: false, questions: [] })).toEqual([]);
  });

  test('extractSectionPreview strips markdown syntax and code fences cleanly', () => {
    const body = [
      'Replace **nested bordered boxes** with `1px` horizontal hairlines.',
      '',
      '- Flat hover-tinted rows for [radio choices](https://example.com)',
      '- Generous breathing room',
      '',
      '```css',
      '.deck-card { border: 1px solid var(--border-subtle); }',
      '```'
    ].join('\n');

    const preview = extractSectionPreview(body, 180);
    expect(preview).toBe(
      'Replace nested bordered boxes with 1px horizontal hairlines. · Flat hover-tinted rows for radio choices · Generous breathing room'
    );
    expect(preview).not.toContain('**');
    expect(preview).not.toContain('`');
    expect(preview).not.toContain('.deck-card');

    const clipped = extractSectionPreview(body, 65);
    expect(clipped.endsWith('…')).toBe(true);
    expect(clipped.length).toBeLessThanOrEqual(66);
  });

  test('formats Revise Plan button label with queued note counts', () => {
    expect(formatRevisePlanLabel(0)).toBe('Revise Plan');
    expect(formatRevisePlanLabel(1)).toBe('Revise Plan (1 note)');
    expect(formatRevisePlanLabel(3)).toBe('Revise Plan (3 notes)');
  });

  test('asks for a note when revising from Plan or Decision steps without feedback', () => {
    expect(
      needsRevisionComment({
        hasStepper: true,
        isApproveStep: false,
        noteDraft: '',
        readyAttachmentsCount: 0,
        queuedSectionNotesCount: 0
      })
    ).toBe(true);

    // Approve step falls through to its own empty-note check
    expect(
      needsRevisionComment({
        hasStepper: true,
        isApproveStep: true,
        noteDraft: '',
        readyAttachmentsCount: 0,
        queuedSectionNotesCount: 0
      })
    ).toBe(false);

    // Has queued section notes or overall draft or attachment: submit immediately from any step
    expect(
      needsRevisionComment({
        hasStepper: true,
        isApproveStep: false,
        noteDraft: '',
        readyAttachmentsCount: 0,
        queuedSectionNotesCount: 2
      })
    ).toBe(false);
    expect(
      needsRevisionComment({
        hasStepper: true,
        isApproveStep: false,
        noteDraft: 'Split phase 2',
        readyAttachmentsCount: 0,
        queuedSectionNotesCount: 0
      })
    ).toBe(false);
    expect(
      needsRevisionComment({
        hasStepper: true,
        isApproveStep: false,
        noteDraft: '',
        readyAttachmentsCount: 1,
        queuedSectionNotesCount: 0
      })
    ).toBe(false);

    // Quote-only drafts on Plan/Decision steps ask for commentary before sending
    expect(
      needsRevisionComment({
        hasStepper: true,
        isApproveStep: false,
        noteDraft: '“Harness constraint…” ',
        readyAttachmentsCount: 0,
        queuedSectionNotesCount: 0
      })
    ).toBe(true);
    expect(
      needsRevisionComment({
        hasStepper: true,
        isApproveStep: false,
        noteDraft: '“First” “Second” ',
        readyAttachmentsCount: 0,
        queuedSectionNotesCount: 0
      })
    ).toBe(true);

    // Quote + commentary submits immediately from any step
    expect(
      needsRevisionComment({
        hasStepper: true,
        isApproveStep: false,
        noteDraft: '“Harness constraint…” Remove this',
        readyAttachmentsCount: 0,
        queuedSectionNotesCount: 0
      })
    ).toBe(false);

    // Quote-only draft already on Approve step allows explicit submission
    expect(
      needsRevisionComment({
        hasStepper: true,
        isApproveStep: true,
        noteDraft: '“Harness constraint…” ',
        readyAttachmentsCount: 0,
        queuedSectionNotesCount: 0
      })
    ).toBe(false);
  });
});

describe('orchestratorPlanDiff — change summary payload', () => {
  const v1 = [
    '## Overview',
    'Untouched overview.',
    '',
    '## Icons',
    '- Keep the toolbar glyphs.',
    '- Replace all 32 icons on a 20x20 grid.',
    '- Drop the legacy sprite sheet entirely.',
    '',
    '## Links',
    'Download links point at the release bucket for every platform build.',
    '',
    '## Old Section',
    'Legacy cleanup step.'
  ].join('\n');
  const v2 = [
    '## Overview',
    'Untouched overview.',
    '',
    '## Icons',
    '- Keep the toolbar glyphs.',
    '- Replace only 9 icons on a 16x16 grid.',
    '',
    '## Download links',
    'Download links point at the release bucket for every platform build.',
    '',
    '## Rollout',
    'Ship behind a flag.'
  ].join('\n');

  test('maps added, removed, modified and renamed sections', () => {
    expect(buildPlanChangePayload(diffPlanDocuments(v1, v2))).toEqual([
      {
        section: 'Icons',
        previous_section: null,
        status: 'updated',
        passages: [
          {
            kind: 'changed',
            before: '- Replace all 32 icons on a 20x20 grid.',
            after: '- Replace only 9 icons on a 16x16 grid.'
          },
          { kind: 'removed', before: '- Drop the legacy sprite sheet entirely.', after: null }
        ]
      },
      { section: 'Download links', previous_section: 'Links', status: 'updated', passages: [] },
      {
        section: 'Rollout',
        previous_section: null,
        status: 'added',
        passages: [{ kind: 'added', before: null, after: 'Ship behind a flag.' }]
      },
      {
        section: 'Old Section',
        previous_section: null,
        status: 'removed',
        passages: [{ kind: 'removed', before: 'Legacy cleanup step.', after: null }]
      }
    ]);
  });

  test('never includes unchanged text', () => {
    const payload = JSON.stringify(buildPlanChangePayload(diffPlanDocuments(v1, v2)));
    expect(payload).not.toContain('Untouched overview');
    expect(payload).not.toContain('Keep the toolbar glyphs');
    expect(payload).not.toContain('release bucket');
  });

  test('is empty for identical documents', () => {
    expect(buildPlanChangePayload(diffPlanDocuments(v1, v1))).toEqual([]);
  });

  test('reports the real previous version when an unanswered draft is skipped', () => {
    const drafts = [1, 2, 3].map((n) =>
      makeArtifact({
        id: `spec_v${n}`,
        decision_id: `dec_${n}`,
        content: `## Overview\nDraft ${n}`,
        created_at: `2026-12-20T10:0${n}:00Z`
      })
    );
    const decisions: Array<Pick<OrchDecision, 'id' | 'kind' | 'status'>> = [
      { id: 'dec_1', kind: 'plan', status: 'resolved' },
      { id: 'dec_2', kind: 'plan', status: 'pending' },
      { id: 'dec_3', kind: 'plan', status: 'pending' }
    ];

    const revision = findPlanRevisionContext(drafts, drafts[2], decisions);
    expect(revision.version).toBe(3);
    expect(revision.previous?.id).toBe('spec_v1');
    expect(revision.previousVersion).toBe(1);
    expect(findPlanRevisionContext([drafts[0]], drafts[0], decisions).previousVersion).toBeNull();
  });
});
