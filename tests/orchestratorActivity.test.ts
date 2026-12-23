import { describe, expect, test } from 'bun:test';
import {
  formatActivityModelLabel,
  formatRawLogToggleLabel,
  isLiveTaskStatus,
  isWaitingTaskStatus,
  taskStatusBadgeTone
} from '../src/lib/orchestratorActivity';
import type { OrchActivitySummary } from '../src/lib/types';

function makeSummary(overrides: Partial<OrchActivitySummary> = {}): OrchActivitySummary {
  return {
    task_id: 'otask_1',
    headline: 'Implemented Activity-first thread summaries.',
    current_focus: null,
    steps: [{ phase: 'Built', summary: 'Added Helium activity breakdown.', status: 'done' }],
    source: 'helium',
    model: 'Gemini 4 Helium',
    cached: false,
    fingerprint: 'abc123',
    message_count: 2,
    tool_call_count: 5,
    updated_at: '2026-12-20T17:00:00Z',
    ...overrides
  };
}

describe('orchestratorActivity helpers', () => {
  test('formats model attribution labels cleanly per summarizer source', () => {
    expect(formatActivityModelLabel(makeSummary())).toBe('Summarized by Gemini 4 Helium');
    expect(formatActivityModelLabel(makeSummary({ source: 'helium', model: null }))).toBe(
      'Summarized by Helium'
    );
    expect(formatActivityModelLabel(makeSummary({ source: 'gemini_flash' }))).toBe(
      'Summarized by Gemini Flash'
    );
    expect(formatActivityModelLabel(makeSummary({ source: 'claude_haiku' }))).toBe(
      'Summarized by Claude Haiku'
    );
    expect(formatActivityModelLabel(makeSummary({ source: 'deterministic', model: null }))).toBe(
      'Quick breakdown'
    );
  });

  test('formats raw tool log toggle label with counts and expanded state', () => {
    expect(formatRawLogToggleLabel(false, 12, 3)).toBe('Show raw tool log (12)');
    expect(formatRawLogToggleLabel(true, 12, 3)).toBe('Hide raw tool log (12)');
    expect(formatRawLogToggleLabel(false, 0, 4)).toBe('Show full dialogue (4)');
    expect(formatRawLogToggleLabel(true, 0, 4)).toBe('Hide full dialogue (4)');
    expect(formatRawLogToggleLabel(false, 0, 0)).toBe('Show raw tool log');
  });

  test('classifies live, waiting, and badge tones by task status', () => {
    expect(isLiveTaskStatus('running')).toBe(true);
    expect(isLiveTaskStatus('testing')).toBe(true);
    expect(isLiveTaskStatus('shipping')).toBe(true);
    expect(isLiveTaskStatus('ready_to_ship')).toBe(false);
    expect(isLiveTaskStatus('queued')).toBe(false);
    expect(isLiveTaskStatus('paused')).toBe(false);
    expect(isLiveTaskStatus('completed')).toBe(false);

    expect(isWaitingTaskStatus('needs_decision')).toBe(true);
    expect(isWaitingTaskStatus('needs_approval')).toBe(true);
    expect(isWaitingTaskStatus('paused')).toBe(true);
    expect(isWaitingTaskStatus('running')).toBe(false);

    expect(taskStatusBadgeTone('running')).toBe('accent');
    expect(taskStatusBadgeTone('testing')).toBe('accent');
    expect(taskStatusBadgeTone('shipping')).toBe('accent');
    expect(taskStatusBadgeTone('ready_to_ship')).toBe('warning');
    expect(taskStatusBadgeTone('completed')).toBe('success');
    expect(taskStatusBadgeTone('needs_decision')).toBe('warning');
    expect(taskStatusBadgeTone('paused')).toBe('warning');
    expect(taskStatusBadgeTone('queued')).toBe('neutral');
    expect(taskStatusBadgeTone('failed')).toBe('danger');
    expect(taskStatusBadgeTone('cancelled')).toBe('neutral');
  });
});
