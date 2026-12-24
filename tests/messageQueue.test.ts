import { describe, expect, test } from 'bun:test';
import {
  clearChatQueue,
  dequeueChatMessage,
  enqueueChatMessage,
  getChatQueue,
  type MessageQueueMap,
  type QueuedMessage
} from '../src/lib/messageQueue';

function makeQueued(overrides: Partial<QueuedMessage> = {}): QueuedMessage {
  return {
    id: overrides.id ?? 'q-1',
    chatId: overrides.chatId ?? 'chat-a',
    content: overrides.content ?? 'Follow up message',
    draft: overrides.draft ?? 'Follow up message',
    attachments: overrides.attachments ?? [],
    contextItems: overrides.contextItems ?? [],
    turnId: overrides.turnId ?? null
  };
}

describe('messageQueue', () => {
  test('enqueues and dequeues messages in FIFO order per chat', () => {
    let queues: MessageQueueMap = {};
    const m1 = makeQueued({ id: 'q-1', chatId: 'chat-a', content: 'First' });
    const m2 = makeQueued({ id: 'q-2', chatId: 'chat-a', content: 'Second' });
    const mOther = makeQueued({ id: 'q-3', chatId: 'chat-b', content: 'Other chat' });

    queues = enqueueChatMessage(queues, m1);
    queues = enqueueChatMessage(queues, m2);
    queues = enqueueChatMessage(queues, mOther);

    expect(getChatQueue(queues, 'chat-a').map((m) => m.id)).toEqual(['q-1', 'q-2']);
    expect(getChatQueue(queues, 'chat-b').map((m) => m.id)).toEqual(['q-3']);
    expect(getChatQueue(queues, null)).toEqual([]);

    const first = dequeueChatMessage(queues, 'chat-a');
    expect(first.next?.id).toBe('q-1');
    expect(getChatQueue(first.queues, 'chat-a').map((m) => m.id)).toEqual(['q-2']);
    expect(getChatQueue(first.queues, 'chat-b').map((m) => m.id)).toEqual(['q-3']);

    const second = dequeueChatMessage(first.queues, 'chat-a');
    expect(second.next?.id).toBe('q-2');
    expect('chat-a' in second.queues).toBe(false);

    const empty = dequeueChatMessage(second.queues, 'chat-a');
    expect(empty.next).toBeNull();
    expect(empty.queues).toBe(second.queues);
  });

  test('clears all queued messages for a single chat only', () => {
    let queues: MessageQueueMap = {};
    queues = enqueueChatMessage(queues, makeQueued({ id: 'q-1', chatId: 'chat-a' }));
    queues = enqueueChatMessage(queues, makeQueued({ id: 'q-2', chatId: 'chat-b' }));

    const cleared = clearChatQueue(queues, 'chat-a');
    expect(getChatQueue(cleared, 'chat-a')).toEqual([]);
    expect(getChatQueue(cleared, 'chat-b').map((m) => m.id)).toEqual(['q-2']);
    expect(clearChatQueue(cleared, 'chat-a')).toBe(cleared);
  });
});
