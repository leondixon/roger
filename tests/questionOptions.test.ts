import { describe, expect, test } from 'bun:test';
import { parseFormattedQuestionAnswers } from '../src/lib/questionOptions';

describe('parseFormattedQuestionAnswers', () => {
  test('parses single-question preset, custom, and multi-line replies', () => {
    expect(parseFormattedQuestionAnswers('1. Pick a mode\n   Fast')).toEqual([
      { index: 1, question: 'Pick a mode', answer: 'Fast' }
    ]);

    expect(parseFormattedQuestionAnswers('1. Pick a mode\n   Balanced mode please')).toEqual([
      { index: 1, question: 'Pick a mode', answer: 'Balanced mode please' }
    ]);

    expect(parseFormattedQuestionAnswers('1. Pick a mode\n   First line\n   Second line')).toEqual([
      { index: 1, question: 'Pick a mode', answer: 'First line\nSecond line' }
    ]);
  });

  test('strips (Recommended) and [1] prefixes from multi-question legacy replies', () => {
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
  });

  test('returns null for non-Q&A messages and numbered lists without indented answers', () => {
    expect(parseFormattedQuestionAnswers('Just a normal user message')).toBeNull();
    expect(parseFormattedQuestionAnswers('1. First item\n2. Second item')).toBeNull();
  });
});
