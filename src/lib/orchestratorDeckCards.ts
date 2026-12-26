import { setupName } from './mcpSetup';
import { secondaryTicketId, threadDisplayTitle, threadLabel, threadTicketId } from './orchestratorAssignments';
import { isPlanDecision } from './orchestratorPlanCard';
import type { OrchDeckCard } from './stores/orchestrator.svelte';
import type { OrchTask } from './types';

export type DeckCardTone = 'reply' | 'plan' | 'warn' | 'danger' | 'accent' | 'muted';

export const DECK_TONE_COLORS: Record<DeckCardTone, string> = {
  reply: 'var(--warning)',
  plan: 'var(--success)',
  warn: 'var(--warning)',
  danger: 'var(--danger)',
  accent: 'var(--accent-text)',
  muted: 'var(--text-muted)'
};

export function deckCardLabel(card: OrchDeckCard): string {
  switch (card.kind) {
    case 'chat':
      return 'Chat';
    case 'reply':
      return 'Reply';
    case 'results':
      return 'Results';
    case 'decision':
      return isPlanDecision(card.decision) ? 'Plan' : 'Decision';
    case 'review':
      return 'Review';
    case 'permission':
      return 'Permission';
    case 'approval':
      return 'Approval';
    case 'mcp_setup':
      return 'MCP setup';
    case 'blocked':
      return 'Blocked';
  }
}

export function deckCardTitle(card: OrchDeckCard): string {
  if (card.kind === 'chat') return card.activeChat?.title || 'Chat';
  if (card.kind === 'reply') return card.reply.turns[0]?.promptText || 'Roger Reply';
  if (card.kind === 'mcp_setup') return `MCP setup: ${setupName(card.setup)}`;
  return card.task?.title ?? deckCardLabel(card);
}

export function deckCardTone(card: OrchDeckCard): DeckCardTone {
  switch (card.kind) {
    case 'reply':
      return 'reply';
    case 'decision':
      return isPlanDecision(card.decision) ? 'plan' : 'warn';
    case 'approval':
    case 'permission':
      return 'danger';
    case 'review':
    case 'results':
    case 'mcp_setup':
    case 'chat':
      return 'accent';
    case 'blocked':
      return 'muted';
  }
}

export function deckCardTaskIds(card: OrchDeckCard): string[] {
  return ('ask' in card && card.ask?.taskIds) || (card.task ? [card.task.id] : []);
}

export function deckCardThread(card: OrchDeckCard): OrchTask | null {
  return ('ask' in card && card.ask?.parent) || card.task;
}

export function deckCardTabText(
  card: OrchDeckCard,
  prefixByProjectId?: ReadonlyMap<string, string>
): string {
  return threadTicketId(deckCardThread(card), prefixByProjectId) ?? deckCardLabel(card);
}

export function deckCardTooltip(
  card: OrchDeckCard,
  prefixByProjectId?: ReadonlyMap<string, string>
): string {
  const thread = deckCardThread(card);
  if (!thread) return deckCardTitle(card);
  const subthread = 'ask' in card && card.ask ? card.task?.title : null;
  return [
    `${threadLabel(thread, prefixByProjectId)} — ${deckCardLabel(card)}`,
    secondaryTicketId(thread, prefixByProjectId),
    subthread ? `from ${subthread}` : null
  ]
    .filter(Boolean)
    .join(' · ');
}

export interface DeckCardPopup {
  title: string;
  meta: string;
}

export function deckCardPopup(
  card: OrchDeckCard,
  prefixByProjectId?: ReadonlyMap<string, string>
): DeckCardPopup {
  const step = deckCardLabel(card);
  const thread = deckCardThread(card);
  if (!thread) {
    if (card.kind === 'chat') {
      return {
        title: card.activeChat?.title || 'Standalone chat',
        meta: card.chats.length > 1 ? `Chat · ${card.chats.length} tabs` : 'Chat'
      };
    }
    return {
      title: card.kind === 'mcp_setup' ? setupName(card.setup) : deckCardTitle(card),
      meta: step
    };
  }
  const subthread = 'ask' in card && card.ask ? card.task?.title : null;
  const meta = [step, secondaryTicketId(thread, prefixByProjectId), subthread ? `from ${subthread}` : null]
    .filter(Boolean)
    .join(' · ');
  return {
    title: threadDisplayTitle(thread, prefixByProjectId),
    meta
  };
}
