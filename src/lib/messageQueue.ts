import type { AttachedContextItem, Attachment } from './types';

export interface QueuedMessage {
  id: string;
  chatId: string;
  content: string;
  draft: string;
  attachments: Attachment[];
  contextItems: AttachedContextItem[];
  turnId: string | null;
}

export type MessageQueueMap = Record<string, QueuedMessage[]>;

export function getChatQueue(
  queues: MessageQueueMap,
  chatId: string | null | undefined
): QueuedMessage[] {
  if (!chatId) return [];
  return queues[chatId] ?? [];
}

export function enqueueChatMessage(
  queues: MessageQueueMap,
  message: QueuedMessage
): MessageQueueMap {
  const existing = queues[message.chatId] ?? [];
  return {
    ...queues,
    [message.chatId]: [...existing, message]
  };
}

export function dequeueChatMessage(
  queues: MessageQueueMap,
  chatId: string
): { next: QueuedMessage | null; queues: MessageQueueMap } {
  const existing = queues[chatId];
  if (!existing || existing.length === 0) {
    return { next: null, queues };
  }
  const [next, ...rest] = existing;
  if (rest.length === 0) {
    const nextQueues = { ...queues };
    delete nextQueues[chatId];
    return { next, queues: nextQueues };
  }
  return {
    next,
    queues: {
      ...queues,
      [chatId]: rest
    }
  };
}

export function clearChatQueue(queues: MessageQueueMap, chatId: string): MessageQueueMap {
  if (!(chatId in queues)) return queues;
  const next = { ...queues };
  delete next[chatId];
  return next;
}
