import type { OrchActivitySummary, OrchTaskStatus } from './types';

export function formatActivityModelLabel(summary: OrchActivitySummary): string {
  switch (summary.source) {
    case 'helium':
      return summary.model ? `Summarized by ${summary.model}` : 'Summarized by Helium';
    case 'gemini_flash':
      return 'Summarized by Gemini Flash';
    case 'claude_haiku':
      return 'Summarized by Claude Haiku';
    default:
      return 'Quick breakdown';
  }
}

export function formatRawLogToggleLabel(
  expanded: boolean,
  toolCallCount: number,
  messageCount: number
): string {
  const verb = expanded ? 'Hide' : 'Show';
  if (toolCallCount > 0) {
    return `${verb} raw tool log (${toolCallCount})`;
  }
  if (messageCount > 0) {
    return `${verb} full dialogue (${messageCount})`;
  }
  return `${verb} raw tool log`;
}

export function isLiveTaskStatus(status: OrchTaskStatus): boolean {
  return status === 'running' || status === 'testing' || status === 'shipping';
}

export function isWaitingTaskStatus(status: OrchTaskStatus): boolean {
  return status === 'needs_decision' || status === 'needs_approval' || status === 'paused';
}
