import { setupName } from './mcpSetup';
import { isPlanDecision } from './orchestratorPlanCard';
import type { OrchDeckCard } from './stores/orchestrator.svelte';

export type DeckCardTone = 'reply' | 'plan' | 'warn' | 'danger' | 'accent' | 'muted';

export function deckCardLabel(card: OrchDeckCard): string {
  switch (card.kind) {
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
      return 'warn';
    case 'permission':
      return 'danger';
    case 'review':
    case 'results':
    case 'mcp_setup':
      return 'accent';
    case 'blocked':
      return 'muted';
  }
}
