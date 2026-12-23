import { describe, expect, test } from 'bun:test';
import { extractSectionPreview, shortStepLabel } from '../src/lib/orchestratorPlanCard';
import {
  buildReplyCardFollowupPrompt,
  buildThreadContextItem,
  extractThreadPreviewFromContextItem,
  type OrchReplyCard
} from '../src/lib/threadContext';
import type { OrchTask } from '../src/lib/types';

const link = '[Orbit mock](status:otask_orbit)';

function task(overrides: Partial<OrchTask> = {}): OrchTask {
  return {
    id: 'otask_1',
    title: 'Ship orbit',
    goal: '',
    status: 'completed',
    created_at: '2026-12-23T10:00:00Z',
    updated_at: '2026-12-23T11:00:00Z',
    ...overrides
  } as OrchTask;
}

function preview(live: OrchTask, pendingDecisions = 0) {
  return extractThreadPreviewFromContextItem(buildThreadContextItem(live), {
    task: live,
    pendingDecisions
  });
}

describe('hover preview status', () => {
  test('a merged thread reads as merged in the attached item and its preview', () => {
    const merged = task({ merged_at: '2026-12-23T11:00:00Z', merge_push_error: 'rejected' });

    expect(buildThreadContextItem(merged).subtitle).toBe('Merged, not pushed');
    expect(preview(merged)).toMatchObject({ statusLabel: 'Merged, not pushed', statusTone: 'warn' });
  });

  test('pending decisions turn the preview warn, except on a blocked thread', () => {
    const running = task({ status: 'running' });
    const blocked = task({
      status: 'needs_decision',
      blocked_by: [
        {
          task_id: 'otask_a',
          title: 'Orbit mock A',
          outcome: null,
          created_at: '2026-12-23T10:00:00Z',
          resolved_at: null
        }
      ]
    });

    expect(preview(running, 1)).toMatchObject({ statusLabel: 'Building', statusTone: 'warn' });
    expect(preview(blocked, 1)).toMatchObject({ statusLabel: 'Blocked', statusTone: 'muted' });
  });
});

describe('plain text surfaces', () => {
  test('a status link is reduced to its name before the text is cut', () => {
    const long = `${'a'.repeat(260)} ${link} is done`;
    const item = buildThreadContextItem(task({ latest_summary: long }));

    expect(item.snippet).toContain('Orbit mock is done');
    expect(item.snippet).not.toContain('status:');
  });

  test('plan step labels and section previews show only the name', () => {
    expect(shortStepLabel(`Should ${link} ship?`, 0)).toBe('Orbit mock ship');
    expect(extractSectionPreview(`Waits for ${link} first.`)).toBe('Waits for Orbit mock first.');
  });

  test('a follow-up sent back to the agent keeps the link', () => {
    const card = {
      turns: [{ promptText: `Where is ${link}?`, replyContent: 'Building.' }]
    } as OrchReplyCard;

    expect(buildReplyCardFollowupPrompt(card, 'thanks')).toContain(link);
  });
});
