import { describe, expect, test } from 'bun:test';
import {
  appendChatStreamDelta,
  appendChatStreamThought,
  clearStreamsBySource,
  deriveLiveStatusLabel,
  endChatStream,
  extractStatusHeadline,
  hydrateChatStreamSnapshot,
  mergeLoadedMessages,
  reconcileOptimisticUserMessage,
  setChatStreamPlan,
  startChatStream,
  summarizeToolCall,
  upsertChatStreamToolCall,
  type ChatStreamMap
} from '../src/lib/chatStreams';
import type { ChatMessage } from '../src/lib/types';

function makeMessage(id: string, chatId: string, content: string): ChatMessage {
  return {
    id,
    chat_id: chatId,
    role: 'assistant',
    content,
    model: 'neon',
    attachments: [],
    thoughts: [],
    tool_calls: [],
    context_items: [],
    created_at: '2026-12-13T00:00:00Z'
  };
}

describe('chatStreams per-chat state helpers', () => {
  test('tracks concurrent streams for multiple chats independently', () => {
    let streams: ChatStreamMap = {};
    streams = startChatStream(streams, 'chat-1', 'sse');
    streams = appendChatStreamDelta(streams, 'chat-1', 'Hello ');
    streams = appendChatStreamThought(streams, 'chat-1', 'Thinking A');

    streams = startChatStream(streams, 'chat-2', 'sse');
    streams = appendChatStreamDelta(streams, 'chat-2', 'World');
    streams = appendChatStreamDelta(streams, 'chat-1', 'there');
    streams = appendChatStreamThought(streams, 'chat-2', 'Thinking B');

    expect(streams['chat-1']?.content).toBe('Hello there');
    expect(streams['chat-1']?.thoughts).toEqual(['Thinking A']);
    expect(streams['chat-2']?.content).toBe('World');
    expect(streams['chat-2']?.thoughts).toEqual(['Thinking B']);
  });

  test('upserts and merges partial tool call updates per chat', () => {
    let streams: ChatStreamMap = startChatStream({}, 'chat-1', 'sse');
    streams = startChatStream(streams, 'chat-2', 'sse');

    streams = upsertChatStreamToolCall(streams, 'chat-1', {
      id: 'tc-1',
      title: 'Read file',
      kind: 'fs',
      status: 'running',
      input: { path: 'a.ts' }
    });
    streams = upsertChatStreamToolCall(streams, 'chat-1', {
      id: 'tc-1',
      title: '',
      kind: '',
      status: 'completed',
      output: 'ok'
    });

    expect(streams['chat-1']?.toolCalls).toHaveLength(1);
    expect(streams['chat-1']?.toolCalls[0]).toEqual({
      id: 'tc-1',
      title: 'Read file',
      kind: 'fs',
      status: 'completed',
      input: { path: 'a.ts' },
      output: 'ok',
      diff: undefined
    });
    expect(streams['chat-2']?.toolCalls).toEqual([]);
  });

  test('endChatStream removes only the finished chat', () => {
    let streams: ChatStreamMap = startChatStream({}, 'chat-1', 'sse');
    streams = startChatStream(streams, 'chat-2', 'sse');
    streams = appendChatStreamDelta(streams, 'chat-2', 'Still streaming');

    streams = endChatStream(streams, 'chat-1');

    expect(streams['chat-1']).toBeUndefined();
    expect(streams['chat-2']?.content).toBe('Still streaming');
    expect(endChatStream(streams, 'missing-chat')).toBe(streams);
  });

  test('clearStreamsBySource clears orphaned WS streams without touching SSE streams', () => {
    let streams: ChatStreamMap = startChatStream({}, 'chat-sse', 'sse');
    streams = appendChatStreamDelta(streams, 'chat-ws', 'remote delta', 'ws');

    const cleaned = clearStreamsBySource(streams, 'ws');

    expect(cleaned['chat-ws']).toBeUndefined();
    expect(cleaned['chat-sse']?.source).toBe('sse');
    expect(clearStreamsBySource(cleaned, 'ws')).toBe(cleaned);
  });

  test('mergeLoadedMessages preserves mid-fetch messages for the same chat without duplicates', () => {
    const m1 = makeMessage('m1', 'chat-1', 'First');
    const m2 = makeMessage('m2', 'chat-1', 'Second');
    const m3 = makeMessage('m3', 'chat-1', 'Arrived mid-fetch');
    const otherChat = makeMessage('m4', 'chat-2', 'Wrong chat');

    const merged = mergeLoadedMessages([m1, m2], [m2, m3, otherChat], 'chat-1');

    expect(merged.map((m) => m.id)).toEqual(['m1', 'm2', 'm3']);
  });

  test('setChatStreamPlan tracks and replaces ACP task breakdowns per chat', () => {
    let streams: ChatStreamMap = startChatStream({}, 'chat-1', 'sse');
    streams = setChatStreamPlan(streams, 'chat-1', [
      { content: 'Inspect repo', status: 'in_progress', priority: 'high' },
      { content: 'Run tests', status: 'pending' }
    ]);

    expect(streams['chat-1']?.plan).toHaveLength(2);
    expect(streams['chat-1']?.plan[0].status).toBe('in_progress');

    streams = setChatStreamPlan(streams, 'chat-1', [
      { content: 'Inspect repo', status: 'completed', priority: 'high' },
      { content: 'Run tests', status: 'completed' }
    ]);

    expect(streams['chat-1']?.plan.every((p) => p.status === 'completed')).toBe(true);

    // WS-originated plan creates stream entry when createSource is provided
    streams = setChatStreamPlan(
      streams,
      'chat-2',
      [{ content: 'Remote step', status: 'in_progress' }],
      'ws'
    );
    expect(streams['chat-2']?.plan).toEqual([{ content: 'Remote step', status: 'in_progress' }]);
  });

  test('extractStatusHeadline strips markdown formatting and truncates long lines', () => {
    expect(extractStatusHeadline('\n## **Auditing** `step_sheet` and interface\nMore details')).toBe(
      'Auditing step_sheet and interface'
    );
    expect(extractStatusHeadline('   \n  ')).toBeNull();
    const long = extractStatusHeadline('a'.repeat(120), 20);
    expect(long).toBe(`${'a'.repeat(19)}…`);
  });

  test('deriveLiveStatusLabel prioritizes active tool, active plan, thought, last tool, then fallback', () => {
    expect(
      deriveLiveStatusLabel({ toolCalls: [], plan: [], thoughts: [], content: '' })
    ).toBe('Thinking');

    expect(
      deriveLiveStatusLabel({ toolCalls: [], plan: [], thoughts: [], content: 'Hello' })
    ).toBe('Responding');

    expect(
      deriveLiveStatusLabel({
        toolCalls: [{ id: 't1', title: 'Read package.json', kind: 'read', status: 'completed' }],
        plan: [],
        thoughts: ['**Auditing** villager-v2 Step 3'],
        content: ''
      })
    ).toBe('Auditing villager-v2 Step 3');

    expect(
      deriveLiveStatusLabel({
        toolCalls: [{ id: 't1', title: 'Read package.json', kind: 'read', status: 'completed' }],
        plan: [{ content: 'Verify build output', status: 'in_progress' }],
        thoughts: ['Earlier thought'],
        content: ''
      })
    ).toBe('Verify build output');

    expect(
      deriveLiveStatusLabel({
        toolCalls: [
          { id: 't1', title: 'Read package.json', kind: 'read', status: 'completed' },
          { id: 't2', title: 'Running bun test', kind: 'execute', status: 'in_progress' }
        ],
        plan: [{ content: 'Verify build output', status: 'in_progress' }],
        thoughts: ['Earlier thought'],
        content: ''
      })
    ).toBe('Running bun test');
  });

  test('summarizeToolCall turns raw shell commands and file paths into concise summaries', () => {
    expect(
      summarizeToolCall({
        id: 't1',
        title:
          'git commit -m "feat(ui): remove repos list from sidebar and add edit action to repo dropdown" && export PATH="$HOME/.bun/bin:/opt/homebrew/bin:/usr/local/bin:$PATH" && bun run check',
        kind: 'execute',
        status: 'completed'
      })
    ).toBe('Committing changes & running checks');

    expect(
      summarizeToolCall({
        id: 't2',
        title: 'cd /repo && export NODE_ENV=test && bun test tests/chatStreams.test.ts',
        kind: 'execute',
        status: 'in_progress'
      })
    ).toBe('Running tests');

    expect(
      summarizeToolCall({
        id: 't3',
        title: 'Read /Users/dev/Documents/coding/roger/src/lib/components/ChatView.svelte',
        kind: 'read',
        status: 'in_progress'
      })
    ).toBe('Reading ChatView.svelte');

    expect(
      summarizeToolCall({
        id: 't4',
        title: 'Edit src/lib/chatStreams.ts',
        kind: 'edit',
        status: 'in_progress'
      })
    ).toBe('Editing chatStreams.ts');

    expect(
      summarizeToolCall({
        id: 't5',
        title: 'rg -n "TypingDots" src/',
        kind: 'execute',
        status: 'in_progress'
      })
    ).toBe('Searching codebase');

    expect(
      summarizeToolCall({
        id: 't6',
        title: 'export PATH="/usr/local/bin:$PATH"',
        kind: 'execute',
        status: 'in_progress'
      })
    ).toBe('Running command');
  });

  test('deriveLiveStatusLabel summarizes raw shell tool calls when active or completed', () => {
    expect(
      deriveLiveStatusLabel({
        toolCalls: [
          {
            id: 't1',
            title:
              'git commit -m "feat(ui): remove repos list from sidebar" && export PATH="$HOME/.bun/bin:$PATH" && bun run check',
            kind: 'execute',
            status: 'completed'
          }
        ],
        plan: [],
        thoughts: [],
        content: ''
      })
    ).toBe('Committing changes & running checks');
  });

  test('records startedAt timestamp when stream begins', () => {
    const streams = startChatStream({}, 'chat-1', 'sse', 123456);
    expect(streams['chat-1']?.startedAt).toBe(123456);
  });

  test('hydrateChatStreamSnapshot restores an in-progress session and continues with live WS deltas', () => {
    let streams: ChatStreamMap = {};
    streams = hydrateChatStreamSnapshot(streams, {
      chat_id: 'chat-1',
      content: 'Partial answer ',
      thoughts: ['Checking files'],
      tool_calls: [
        {
          id: 'tc-1',
          title: 'Read src/app.ts',
          kind: 'read',
          status: 'in_progress'
        }
      ],
      plan: [{ content: 'Inspect code', status: 'in_progress' }],
      started_at_ms: 1700000000000
    });

    expect(streams['chat-1']).toEqual({
      chatId: 'chat-1',
      content: 'Partial answer ',
      thoughts: ['Checking files'],
      toolCalls: [
        {
          id: 'tc-1',
          title: 'Read src/app.ts',
          kind: 'read',
          status: 'in_progress'
        }
      ],
      plan: [{ content: 'Inspect code', status: 'in_progress' }],
      source: 'ws',
      startedAt: 1700000000000
    });

    streams = appendChatStreamDelta(streams, 'chat-1', 'continued.', 'ws');
    streams = upsertChatStreamToolCall(
      streams,
      'chat-1',
      { id: 'tc-1', title: '', kind: '', status: 'completed', output: 'ok' },
      'ws'
    );

    expect(streams['chat-1']?.content).toBe('Partial answer continued.');
    expect(streams['chat-1']?.toolCalls[0]?.status).toBe('completed');
    expect(streams['chat-1']?.startedAt).toBe(1700000000000);
  });

  test('reconciles optimistic pending user messages in-place and drops stale pending entries on reload', () => {
    const existing = makeMessage('msg-1', 'chat-1', 'Earlier');
    const pending: ChatMessage = {
      ...makeMessage('pending-1', 'chat-1', 'Hello!'),
      role: 'user',
      pending: true
    };
    const confirmed: ChatMessage = {
      ...makeMessage('msg-2', 'chat-1', 'Hello!'),
      role: 'user'
    };

    const reconciled = reconcileOptimisticUserMessage([existing, pending], 'pending-1', confirmed);
    expect(reconciled.map((m) => m.id)).toEqual(['msg-1', 'msg-2']);
    expect(reconciled[1].pending).toBeUndefined();

    // Deduplicates if confirmed message was already present
    const deduped = reconcileOptimisticUserMessage([existing, pending, confirmed], 'pending-1', confirmed);
    expect(deduped.map((m) => m.id)).toEqual(['msg-1', 'msg-2']);

    // mergeLoadedMessages ignores client-side pending placeholders when DB messages arrive
    const merged = mergeLoadedMessages([existing, confirmed], [existing, pending], 'chat-1');
    expect(merged.map((m) => m.id)).toEqual(['msg-1', 'msg-2']);
  });
});
