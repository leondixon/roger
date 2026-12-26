import { describe, expect, test } from 'bun:test';
import {
  STANDALONE_CHAT_STARTERS,
  buildStandaloneChatHandoffPrompt,
  deriveStandaloneChatTitle,
  nextStandaloneChatAfterDiscard,
  openStandaloneChats,
  upsertStandaloneChat
} from '../src/lib/orchestratorStandaloneChats';
import type { OrchStandaloneChat, OrchStandaloneChatMessage } from '../src/lib/types';

function makeMessage(
  overrides: Partial<OrchStandaloneChatMessage> = {}
): OrchStandaloneChatMessage {
  return {
    id: overrides.id ?? 'msg_1',
    chat_id: overrides.chat_id ?? 'sc_1',
    role: overrides.role ?? 'user',
    content: overrides.content ?? 'Hello',
    created_at: overrides.created_at ?? '2026-01-01T00:00:00Z',
    ...overrides
  };
}

function makeChat(overrides: Partial<OrchStandaloneChat> = {}): OrchStandaloneChat {
  return {
    id: overrides.id ?? 'sc_1',
    scope: 'standalone',
    task_id: null,
    decision_id: null,
    artifact_id: null,
    project_id: overrides.project_id ?? null,
    title: overrides.title ?? 'New chat',
    status: overrides.status ?? 'open',
    model_override: overrides.model_override ?? null,
    context_items: overrides.context_items ?? [],
    position: overrides.position ?? 0,
    created_at: overrides.created_at ?? '2026-01-01T00:00:00Z',
    updated_at: overrides.updated_at ?? '2026-01-01T00:00:00Z',
    messages: overrides.messages ?? []
  };
}

describe('STANDALONE_CHAT_STARTERS', () => {
  test('provides concise unscoped starter prompts', () => {
    expect(STANDALONE_CHAT_STARTERS.length).toBeGreaterThanOrEqual(3);
    expect(STANDALONE_CHAT_STARTERS.every((s) => s.trim().length > 0)).toBe(true);
  });
});

describe('openStandaloneChats', () => {
  test('filters discarded chats and sorts by position then created_at', () => {
    const a = makeChat({ id: 'a', position: 2, created_at: '2026-01-01T00:00:01Z' });
    const b = makeChat({ id: 'b', position: 1, created_at: '2026-01-01T00:00:05Z' });
    const c = makeChat({ id: 'c', position: 1, created_at: '2026-01-01T00:00:02Z' });
    const d = makeChat({ id: 'd', position: 0, status: 'discarded' });

    expect(openStandaloneChats([a, b, c, d]).map((x) => x.id)).toEqual(['c', 'b', 'a']);
  });
});

describe('upsertStandaloneChat', () => {
  test('appends new chat in sorted order and replaces existing by id', () => {
    const c1 = makeChat({ id: 'c1', position: 0, title: 'First' });
    const c2 = makeChat({ id: 'c2', position: 2, title: 'Second' });
    const appended = upsertStandaloneChat([c2, c1], makeChat({ id: 'c3', position: 1, title: 'Mid' }));
    expect(appended.map((x) => x.id)).toEqual(['c1', 'c3', 'c2']);

    const updated = upsertStandaloneChat(appended, makeChat({ id: 'c1', position: 0, title: 'Updated' }));
    expect(updated).toHaveLength(3);
    expect(updated[0].title).toBe('Updated');

    const discarded = upsertStandaloneChat(updated, makeChat({ id: 'c3', position: 1, status: 'discarded' }));
    expect(discarded.find((x) => x.id === 'c3')?.status).toBe('discarded');
    expect(openStandaloneChats(discarded).map((x) => x.id)).toEqual(['c1', 'c2']);
  });
});

describe('nextStandaloneChatAfterDiscard', () => {
  test('returns last remaining open chat id or null when none remain', () => {
    const c1 = makeChat({ id: 'c1', position: 0 });
    const c2 = makeChat({ id: 'c2', position: 1 });
    const c3 = makeChat({ id: 'c3', position: 2, status: 'discarded' });

    expect(nextStandaloneChatAfterDiscard([c1, c2, c3], 'c2')).toBe('c1');
    expect(nextStandaloneChatAfterDiscard([c1, c2, c3], 'c1')).toBe('c2');
    expect(nextStandaloneChatAfterDiscard([c1, c3], 'c1')).toBeNull();
  });
});

describe('deriveStandaloneChatTitle', () => {
  test('falls back to New chat for empty or whitespace input', () => {
    expect(deriveStandaloneChatTitle(null)).toBe('New chat');
    expect(deriveStandaloneChatTitle(undefined)).toBe('New chat');
    expect(deriveStandaloneChatTitle('   \n\t  ')).toBe('New chat');
  });

  test('collapses whitespace, strips status refs, and truncates cleanly', () => {
    expect(deriveStandaloneChatTitle('  Check\n  the   auth flow  ')).toBe('Check the auth flow');
    expect(deriveStandaloneChatTitle('Check [Auth flow](status:otask_1) now')).toBe(
      'Check Auth flow now'
    );

    const long = 'a'.repeat(50);
    const derived = deriveStandaloneChatTitle(long, 40);
    expect(derived.length).toBeLessThanOrEqual(40);
    expect(derived.endsWith('…')).toBe(true);
  });
});

describe('buildStandaloneChatHandoffPrompt', () => {
  test('returns empty string when chat has no non-empty messages', () => {
    expect(buildStandaloneChatHandoffPrompt(makeChat({ messages: [] }))).toBe('');
    expect(
      buildStandaloneChatHandoffPrompt(
        makeChat({ messages: [makeMessage({ content: '   ' })] })
      )
    ).toBe('');
  });

  test('formats user and assistant turns concisely with title header', () => {
    const chat = makeChat({
      title: 'Auth refactor',
      messages: [
        makeMessage({ id: 'm1', role: 'user', content: 'How should we split sessions?' }),
        makeMessage({
          id: 'm2',
          role: 'assistant',
          content: 'Keep token refresh separate from cookie storage.'
        })
      ]
    });
    const prompt = buildStandaloneChatHandoffPrompt(chat);
    expect(prompt).toContain('Continue from chat "Auth refactor":');
    expect(prompt).toContain('- User: How should we split sessions?');
    expect(prompt).toContain('- Roger: Keep token refresh separate from cookie storage.');
  });

  test('caps total handoff prompt length while preserving recent turns', () => {
    const messages = Array.from({ length: 12 }, (_, i) =>
      makeMessage({
        id: `m${i}`,
        role: i % 2 === 0 ? 'user' : 'assistant',
        content: `Turn ${i} ` + 'x'.repeat(420)
      })
    );
    const prompt = buildStandaloneChatHandoffPrompt(makeChat({ title: 'Long chat', messages }));
    expect(prompt.length).toBeLessThanOrEqual(2400);
    expect(prompt).toContain('Turn 11');
    expect(prompt).toContain('omitted');
  });
});
