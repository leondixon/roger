import type { OrchDeckCard } from './stores/orchestrator.svelte';

export type NotificationTarget =
  | { kind: 'card'; cardKey: string }
  | { kind: 'thread'; taskId: string };

type NotificationCard = Pick<OrchDeckCard, 'key' | 'kind'> & {
  task: { id: string } | null;
  /** why: Several stuck sub-threads share one card, so it stands for all of them. */
  ask?: { taskIds: string[] };
  decision?: { id: string };
  permission?: { chat_id: string };
  approval?: { chat_id?: string | null };
};

/**
 * What a clicked notification should show: the request that raised it, then the thread's Card, then
 * the thread itself. Null means there is nothing left to open.
 */
export function resolveNotificationTarget(
  chatId: string,
  cards: readonly NotificationCard[],
  taskId: string | null
): NotificationTarget | null {
  const card =
    cards.find((c) => c.permission?.chat_id === chatId || c.approval?.chat_id === chatId) ??
    cards.find((c) => c.decision && chatId.startsWith(`dchat_${c.decision.id}__`)) ??
    (taskId ? cards.find((c) => c.task?.id === taskId || c.ask?.taskIds.includes(taskId)) : undefined);
  if (card) return { kind: 'card', cardKey: card.key };
  return taskId ? { kind: 'thread', taskId } : null;
}
