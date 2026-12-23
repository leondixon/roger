import { describe, expect, test } from 'bun:test';
import { resolveNotificationTarget } from '../src/lib/notificationTarget';

const review = { key: 'review:t1', kind: 'review' as const, task: { id: 't1' } };
const permission = {
  key: 'permission:p1',
  kind: 'permission' as const,
  task: { id: 't1' },
  permission: { chat_id: 'otask_t1' }
};
const launcherApproval = {
  key: 'approval:a1',
  kind: 'approval' as const,
  task: null,
  approval: { chat_id: 'launcher' }
};
const decision = {
  key: 'decision:odec_1',
  kind: 'decision' as const,
  task: { id: 't2' },
  decision: { id: 'odec_1' }
};
const cards = [review, permission, launcherApproval, decision];

describe('resolveNotificationTarget', () => {
  test('prefers the request that raised the notification over other Cards of the thread', () => {
    expect(resolveNotificationTarget('otask_t1', cards, 't1')).toEqual({
      kind: 'card',
      cardKey: 'permission:p1'
    });
  });

  test('finds requests made outside a thread', () => {
    expect(resolveNotificationTarget('launcher', cards, null)).toEqual({
      kind: 'card',
      cardKey: 'approval:a1'
    });
  });

  test('a question chat leads back to its question', () => {
    expect(resolveNotificationTarget('dchat_odec_1__root', cards, null)).toEqual({
      kind: 'card',
      cardKey: 'decision:odec_1'
    });
  });

  test('opens the thread when it has no Card', () => {
    expect(resolveNotificationTarget('otask_t9', cards, 't9')).toEqual({
      kind: 'thread',
      taskId: 't9'
    });
  });

  test('a stuck sub-thread without its own Card leads to the one it shares', () => {
    const shared = { ...decision, key: 'decision:odec_2', ask: { taskIds: ['t2', 't3'] } };
    expect(resolveNotificationTarget('otask_t3', [shared], 't3')).toEqual({
      kind: 'card',
      cardKey: 'decision:odec_2'
    });
  });

  test('is null when nothing is left to open', () => {
    expect(resolveNotificationTarget('dchat_gone__root', cards, null)).toBeNull();
  });
});
