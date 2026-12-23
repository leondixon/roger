import { describe, expect, test } from 'bun:test';
import {
  groupDecisionChatMessagesByScope,
  parseDecisionChatReply,
  resolveSmartApplyAction,
  ROOT_DECISION_CHAT_SCOPE
} from '../src/lib/orchestratorDecisionChat';
import { PLAN_OTHER_OPTION_ID } from '../src/lib/orchestratorPlanCard';
import type { OrchDecisionChatMessage, OrchDecisionOption } from '../src/lib/types';

const OPTIONS: OrchDecisionOption[] = [
  {
    id: 'keep_alarms',
    label: 'Keep AWS alarms on existing topic',
    description: 'Adds 4 CloudWatch alarms.',
    recommended: true
  },
  {
    id: 'skip_alarms',
    label: 'Skip AWS alarms',
    description: 'Logs only.',
    recommended: false
  }
];

describe('parseDecisionChatReply', () => {
  test('extracts structured option outcome and strips tag from body', () => {
    const raw = [
      'Checked `infra/alerts.ts`: no Slack subscriber is attached yet.',
      '',
      '<decision-outcome>',
      '{"mode":"option","option_id":"keep_alarms","summary":"Keep alarms but drop the 14d warning to reduce noise."}',
      '</decision-outcome>'
    ].join('\n');

    const parsed = parseDecisionChatReply(raw, OPTIONS);
    expect(parsed.bodyMarkdown).toBe(
      'Checked `infra/alerts.ts`: no Slack subscriber is attached yet.'
    );
    expect(parsed.outcome).toEqual({
      mode: 'option',
      optionId: 'keep_alarms',
      optionLabel: 'Keep AWS alarms on existing topic',
      summary: 'Keep alarms but drop the 14d warning to reduce noise.'
    });
  });

  test('supports fenced JSON inside outcome tag and uses last tag when multiple appear', () => {
    const raw = [
      'First thought.',
      '<decision-outcome>{"mode":"option","option_id":"skip_alarms","summary":"Skip it."}</decision-outcome>',
      'Actually, after checking retries:',
      '<decision-outcome>',
      '```json',
      '{"mode":"custom","summary":"Keep only 401 and rotation alarms."}',
      '```',
      '</decision-outcome>'
    ].join('\n');

    const parsed = parseDecisionChatReply(raw, OPTIONS);
    expect(parsed.bodyMarkdown).not.toContain('<decision-outcome>');
    expect(parsed.outcome).toEqual({
      mode: 'custom',
      optionId: null,
      optionLabel: null,
      summary: 'Keep only 401 and rotation alarms.'
    });
  });

  test('hides incomplete streaming outcome tags from live markdown', () => {
    const partial = 'Checking details now.\n\n<decision-outcome>\n{"mode":"opt';
    const parsed = parseDecisionChatReply(partial, OPTIONS);
    expect(parsed.bodyMarkdown).toBe('Checking details now.');
    expect(parsed.outcome).toBeNull();

    const partialOpen = 'Checking details now.\n<decis';
    expect(parseDecisionChatReply(partialOpen, OPTIONS).bodyMarkdown).toBe(
      'Checking details now.'
    );
  });

  test('degrades unmatched option_id to custom and tolerates malformed JSON', () => {
    const unmatched =
      'Try a hybrid approach.\n<decision-outcome>{"mode":"option","option_id":"nonexistent","summary":"Hybrid path"}</decision-outcome>';
    const p1 = parseDecisionChatReply(unmatched, OPTIONS);
    expect(p1.outcome).toEqual({
      mode: 'custom',
      optionId: null,
      optionLabel: null,
      summary: 'Hybrid path'
    });

    const broken =
      'Use logs first.\n<decision-outcome>{not valid json}</decision-outcome>';
    const p2 = parseDecisionChatReply(broken, OPTIONS);
    expect(p2.outcome).toBeNull();
    expect(p2.bodyMarkdown).toBe('Use logs first.');
    expect(p2.fallbackSummary).toBe('Use logs first.');
  });

  test('matches option_id case-insensitively or by option label', () => {
    const raw =
      'Go with skipping.\n<decision-outcome>{"mode":"option","option_id":"Skip AWS alarms","summary":"Skip AWS alarms"}</decision-outcome>';
    const parsed = parseDecisionChatReply(raw, OPTIONS);
    expect(parsed.outcome?.optionId).toBe('skip_alarms');
    expect(parsed.outcome?.mode).toBe('option');
  });
});

describe('resolveSmartApplyAction', () => {
  test('selects matching option and sets nuance note', () => {
    const parsed = parseDecisionChatReply(
      'Keep them.\n<decision-outcome>{"mode":"option","option_id":"keep_alarms","summary":"Only 3 alarms (skip 14d)."}</decision-outcome>',
      OPTIONS
    );
    const res = resolveSmartApplyAction({
      kind: 'smart',
      parsed,
      options: OPTIONS,
      currentOptionId: 'skip_alarms',
      allowCustom: true
    });
    expect(res).toEqual({
      optionId: 'keep_alarms',
      note: 'Only 3 alarms (skip 14d).',
      modeUsed: 'option',
      feedbackLabel: 'Selected “Keep AWS alarms on existing topic” with note'
    });
  });

  test('omits redundant note when outcome summary equals option label', () => {
    const parsed = parseDecisionChatReply(
      'Keep them.\n<decision-outcome>{"mode":"option","option_id":"keep_alarms","summary":"Keep AWS alarms on existing topic"}</decision-outcome>',
      OPTIONS
    );
    const res = resolveSmartApplyAction({
      kind: 'smart',
      parsed,
      options: OPTIONS,
      currentOptionId: 'skip_alarms',
      allowCustom: true
    });
    expect(res.optionId).toBe('keep_alarms');
    expect(res.note).toBeUndefined();
    expect(res.feedbackLabel).toBe('Selected “Keep AWS alarms on existing topic”');
  });

  test('switches to custom direction on explicit custom or custom outcome mode', () => {
    const parsed = parseDecisionChatReply(
      'Hybrid.\n<decision-outcome>{"mode":"option","option_id":"keep_alarms","summary":"Use a custom threshold."}</decision-outcome>',
      OPTIONS
    );
    const res = resolveSmartApplyAction({
      kind: 'custom',
      parsed,
      options: OPTIONS,
      currentOptionId: 'keep_alarms',
      allowCustom: true
    });
    expect(res).toEqual({
      optionId: PLAN_OTHER_OPTION_ID,
      customText: 'Use a custom threshold.',
      modeUsed: 'custom',
      feedbackLabel: 'Applied as custom direction'
    });
  });

  test('falls back to note when custom answers are disabled', () => {
    const parsed = parseDecisionChatReply('Custom note text.', OPTIONS);
    const res = resolveSmartApplyAction({
      kind: 'custom',
      parsed,
      options: OPTIONS,
      currentOptionId: 'keep_alarms',
      existingNote: 'Existing context.',
      allowCustom: false
    });
    expect(res).toEqual({
      optionId: 'keep_alarms',
      note: 'Existing context.\nCustom note text.',
      modeUsed: 'note',
      feedbackLabel: 'Applied to decision note'
    });
  });

  test('appends to note without duplicating identical text and respects editedText', () => {
    const parsed = parseDecisionChatReply('Initial takeaway.', OPTIONS);
    const first = resolveSmartApplyAction({
      kind: 'note',
      parsed,
      editedText: 'Edited nuance.',
      options: OPTIONS,
      currentOptionId: 'skip_alarms',
      existingNote: 'Keep logs structured.',
      allowCustom: true
    });
    expect(first.optionId).toBe('skip_alarms');
    expect(first.note).toBe('Keep logs structured.\nEdited nuance.');

    const dup = resolveSmartApplyAction({
      kind: 'note',
      parsed,
      editedText: 'edited nuance.',
      options: OPTIONS,
      currentOptionId: 'skip_alarms',
      existingNote: first.note,
      allowCustom: true
    });
    expect(dup.note).toBe('Keep logs structured.\nEdited nuance.');
  });
});

describe('groupDecisionChatMessagesByScope', () => {
  test('groups messages by question_id and maps empty to root scope', () => {
    const base: Omit<OrchDecisionChatMessage, 'id' | 'question_id'> = {
      decision_id: 'odec_1',
      role: 'user',
      content: 'Question?',
      thoughts: [],
      tool_calls: [],
      created_at: '2026-12-21T00:00:00Z'
    };
    const grouped = groupDecisionChatMessagesByScope([
      { ...base, id: 'm1', question_id: '' },
      { ...base, id: 'm2', question_id: 'q1' },
      { ...base, id: 'm3', question_id: 'q1' },
      { ...base, id: 'm4', question_id: '  ' }
    ]);
    expect(grouped[ROOT_DECISION_CHAT_SCOPE].map((m) => m.id)).toEqual(['m1', 'm4']);
    expect(grouped.q1.map((m) => m.id)).toEqual(['m2', 'm3']);
  });
});
