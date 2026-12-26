import { stripStatusRefs } from './markdownInline';
import type { OrchStandaloneChat } from './types';

export const STANDALONE_CHAT_STARTERS = [
  "What's currently running or needs my review?",
  'Explain how this codebase is organized',
  'Help me think through a design before starting a thread',
  'Summarize recent decisions and open blockers'
] as const;

const MAX_HANDOFF_LENGTH = 2400;
const MAX_HANDOFF_TURN_LENGTH = 500;

function compareStandaloneChats(a: OrchStandaloneChat, b: OrchStandaloneChat): number {
  if (a.position !== b.position) return a.position - b.position;
  return a.created_at.localeCompare(b.created_at);
}

function truncateText(text: string, maxLen: number): string {
  if (text.length <= maxLen) return text;
  return `${text.slice(0, Math.max(1, maxLen - 1)).trimEnd()}…`;
}

export function openStandaloneChats(
  chats: readonly OrchStandaloneChat[]
): OrchStandaloneChat[] {
  return chats.filter((chat) => chat.status === 'open').sort(compareStandaloneChats);
}

export function archivedStandaloneChats(
  chats: readonly OrchStandaloneChat[]
): OrchStandaloneChat[] {
  return chats
    .filter((chat) => chat.status === 'archived')
    .sort((a, b) => {
      const byUpdated = b.updated_at.localeCompare(a.updated_at);
      if (byUpdated !== 0) return byUpdated;
      return b.created_at.localeCompare(a.created_at);
    });
}

export function upsertStandaloneChat(
  chats: readonly OrchStandaloneChat[],
  incoming: OrchStandaloneChat
): OrchStandaloneChat[] {
  const idx = chats.findIndex((chat) => chat.id === incoming.id);
  const next = chats.slice();
  if (idx >= 0) {
    next[idx] = incoming;
  } else {
    next.push(incoming);
  }
  return next.sort(compareStandaloneChats);
}

export function nextStandaloneChatAfterDiscard(
  chats: readonly OrchStandaloneChat[],
  discardedId: string
): string | null {
  const remaining = openStandaloneChats(chats).filter((chat) => chat.id !== discardedId);
  return remaining[remaining.length - 1]?.id ?? null;
}

export function deriveStandaloneChatTitle(
  seedText: string | null | undefined,
  maxLen = 40
): string {
  if (!seedText) return 'New chat';
  const normalized = stripStatusRefs(seedText).replace(/\s+/g, ' ').trim();
  if (!normalized) return 'New chat';
  return truncateText(normalized, maxLen);
}

export function buildStandaloneChatHandoffPrompt(chat: OrchStandaloneChat): string {
  const turns = chat.messages
    .map((msg) => ({
      role: msg.role === 'user' ? 'User' : 'Roger',
      content: stripStatusRefs(msg.content).replace(/\s+/g, ' ').trim()
    }))
    .filter((entry) => entry.content.length > 0);

  if (turns.length === 0) return '';

  const header = `Continue from chat "${deriveStandaloneChatTitle(chat.title)}":`;
  const lines = turns.map(
    (entry) => `- ${entry.role}: ${truncateText(entry.content, MAX_HANDOFF_TURN_LENGTH)}`
  );

  const selected: string[] = [];
  let length = header.length;
  for (let i = lines.length - 1; i >= 0; i--) {
    const line = lines[i];
    const added = line.length + 1;
    if (selected.length > 0 && length + added > MAX_HANDOFF_LENGTH) break;
    selected.unshift(line);
    length += added;
  }

  const omitted = lines.length - selected.length;
  const parts = [header];
  if (omitted > 0) {
    parts.push(`- (${omitted} earlier ${omitted === 1 ? 'message' : 'messages'} omitted)`);
  }
  parts.push(...selected);
  return truncateText(parts.join('\n'), MAX_HANDOFF_LENGTH);
}
