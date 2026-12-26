import { afterAll, beforeEach, describe, expect, spyOn, test, type Mock } from 'bun:test';
import { render } from 'svelte/server';
import type { ChatStreamHandlers, CreateStandaloneChatBody } from '../src/lib/api';
import type {
  Chat,
  ChatMessage,
  OrchStandaloneChat,
  OrchTask,
  ToolCallRecord
} from '../src/lib/types';
import { registerSvelteServer } from './fixtures/svelteServer';

registerSvelteServer();

const { api } = await import('../src/lib/api');
const { store } = await import('../src/lib/stores/app.svelte');
const { orchestratorStore, STANDALONE_CHAT_CARD_KEY } = await import(
  '../src/lib/stores/orchestrator.svelte'
);
const { default: OrchestratorReplyCard } = await import(
  '../src/lib/components/orchestrator/OrchestratorReplyCard.svelte'
);

interface Stream {
  content: string;
  handlers: ChatStreamHandlers;
  end: () => void;
  drop: () => void;
}

const spies: Mock<(...args: never[]) => unknown>[] = [];
let streams: Stream[] = [];
let chatSeq = 0;
let standaloneSeq = 0;
let chatId = '';

function message(id: string, role: ChatMessage['role'], content: string): ChatMessage {
  return {
    id: `${chatId}_${id}`,
    chat_id: chatId,
    role,
    content,
    model: null,
    attachments: [],
    thoughts: [],
    tool_calls: [],
    context_items: [],
    created_at: '2026-12-23T11:47:07Z'
  };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

function confirm(index: number, id: string) {
  streams[index].handlers.onUserMessage?.(message(id, 'user', streams[index].content));
}

async function answer(index: number, id: string, content: string, toolCalls: ToolCallRecord[] = []) {
  const { handlers, end } = streams[index];
  handlers.onDone?.({ ...message(id, 'assistant', content), tool_calls: toolCalls });
  end();
  await settle();
}

const cardReplies = () =>
  orchestratorStore.replyCards.map((card) =>
    card.turns.map((turn) => [turn.promptText, turn.replyContent])
  );

const standaloneChatReplies = () =>
  orchestratorStore.openStandaloneChats.map((chat) => {
    const pairs: [string, string][] = [];
    for (let i = 0; i < chat.messages.length; i += 2) {
      pairs.push([chat.messages[i]?.content ?? '', chat.messages[i + 1]?.content ?? '']);
    }
    return pairs;
  });

function seedLegacyCard(id: string, promptText: string, replyContent: string) {
  const card = {
    id,
    turns: [
      {
        id,
        promptText,
        replyContent,
        model: null,
        createdAt: '2026-12-23T11:47:07Z',
        attachedThreads: []
      }
    ],
    attachedThreads: [],
    latestMessageId: id,
    model: null,
    createdAt: '2026-12-23T11:47:07Z'
  };
  orchestratorStore.replyCards = [card];
  return card;
}

beforeEach(() => {
  chatId = `chat_turns_${++chatSeq}`;
  streams = [];
  for (const spy of spies.splice(0)) spy.mockRestore();
  spies.push(
    spyOn(api, 'streamMessage').mockImplementation((_chat, body, handlers) => {
      return new Promise<void>((resolve, reject) => {
        streams.push({
          content: body.content,
          handlers,
          end: resolve,
          drop: () => reject(new Error('network'))
        });
      });
    }),
    spyOn(api, 'listMessages').mockResolvedValue([]),
    spyOn(api, 'createOrchestratorStandaloneChat').mockImplementation(
      async (body?: CreateStandaloneChatBody) => {
        const id = `oschat_${++standaloneSeq}`;
        const now = '2026-12-23T11:47:07Z';
        const side_chat: OrchStandaloneChat = {
          id,
          scope: 'standalone',
          task_id: null,
          decision_id: null,
          artifact_id: null,
          project_id: body?.project_id ?? null,
          title: body?.title ?? 'New chat',
          status: 'open',
          model_override: body?.model_override ?? null,
          context_items: body?.context_items ?? [],
          position: standaloneSeq,
          created_at: now,
          updated_at: now,
          messages: (body?.seed_messages ?? []).map((m, idx) => ({
            id: `${id}_m${idx + 1}`,
            chat_id: id,
            role: m.role,
            content: m.content,
            attachments: m.attachments,
            artifact_ids: m.artifact_ids,
            created_at: now
          }))
        };
        return { side_chat };
      }
    )
  );
  orchestratorStore.chat = { id: chatId, agent_id: 'mock', model: 'm', is_orchestrator: true } as Chat;
  orchestratorStore.replyCards = [];
  orchestratorStore.standaloneChats = [];
  orchestratorStore.activeStandaloneChatId = null;
  orchestratorStore.standaloneChatOpen = false;
  orchestratorStore.activeCardKey = null;
  orchestratorStore.pendingReplyTurns = [];
  orchestratorStore.lastLaunchEcho = null;
  orchestratorStore.dispatchSubmitting = false;
});

afterAll(() => {
  for (const spy of spies.splice(0)) spy.mockRestore();
  orchestratorStore.chat = null;
  orchestratorStore.replyCards = [];
  orchestratorStore.standaloneChats = [];
  orchestratorStore.activeStandaloneChatId = null;
  orchestratorStore.standaloneChatOpen = false;
  orchestratorStore.activeCardKey = null;
  orchestratorStore.pendingReplyTurns = [];
  orchestratorStore.lastLaunchEcho = null;
});

describe('questions asked while Roger is answering', () => {
  test('each get their own answer', async () => {
    await store.sendFromLauncher('first?');
    await store.sendFromLauncher('second?');
    confirm(0, 'u1');
    await answer(0, 'a1', 'First answer');
    confirm(1, 'u2');
    await answer(1, 'a2', 'Second answer');

    expect(standaloneChatReplies()).toEqual([
      [['first?', 'First answer']],
      [['second?', 'Second answer']]
    ]);
    expect(orchestratorStore.standaloneChatOpen).toBe(true);
    expect(orchestratorStore.activeCardKey).toBe(STANDALONE_CHAT_CARD_KEY);
    expect(orchestratorStore.deckCards[0]?.kind).toBe('chat');
    expect(orchestratorStore.pendingReplyTurns).toEqual([]);
  });

  test('a failed second one never takes the first reply', async () => {
    await store.sendFromLauncher('first?');
    await store.sendFromLauncher('second?');
    confirm(0, 'u1');
    await answer(0, 'a1', 'First answer');
    confirm(1, 'u2');
    streams[1].handlers.onError?.('boom');
    streams[1].end();
    await settle();

    expect(standaloneChatReplies()).toEqual([[['first?', 'First answer']]]);
    expect(orchestratorStore.pendingReplyTurns).toEqual([]);
  });

  test('a second one that never reaches Roger leaves the first waiting', async () => {
    await store.sendFromLauncher('first?');
    await store.sendFromLauncher('second?');
    confirm(0, 'u1');
    streams[0].handlers.onDone?.(message('a1', 'assistant', 'First answer'));
    streams[0].end();
    await settle();
    streams[1].handlers.onError?.('refused');
    streams[1].end();
    await settle();

    expect(standaloneChatReplies()).toEqual([[['first?', 'First answer']]]);
    expect(orchestratorStore.pendingReplyTurns).toEqual([]);
  });

  test('a turn that ends without a reply is removed, and a dropped one is kept', async () => {
    await store.sendFromLauncher('silent?');
    confirm(0, 'u1');
    streams[0].handlers.onDone?.(null);
    streams[0].end();
    await settle();
    expect(orchestratorStore.pendingReplyTurns).toEqual([]);

    await store.sendFromLauncher('dropped?');
    confirm(1, 'u2');
    streams[1].drop();
    await settle();
    expect(orchestratorStore.pendingReplyTurns.map((t) => t.userMessageId)).toEqual([`${chatId}_u2`]);
  });

  test('a reply lost in a restart is given up, but an unsent question still waits', async () => {
    await store.sendFromLauncher('lost?');
    confirm(0, 'u1');
    const queued = orchestratorStore.beginLauncherTurn({ promptText: 'next?', attachedThreads: [] });
    orchestratorStore.finishAskedReplyTurns(store.getChatMessages(chatId));
    expect(orchestratorStore.pendingReplyTurns.map((t) => t.id)).toEqual([queued]);
    streams[0].end();
    await settle();
  });

  test('a follow-up that starts a thread without saying anything clears its card', async () => {
    const card = seedLegacyCard(`${chatId}_a1`, 'what is wrong?', 'The build.');
    const turnId = orchestratorStore.beginLauncherTurn({
      targetReplyCardId: card.id,
      promptText: 'fix it',
      attachedThreads: []
    });
    await store.sendOrchestratorPrompt('fix it', null, [], [], turnId);
    confirm(0, 'u2');
    await answer(0, 'a2', '', [
      { id: 'tc', title: 'MCP Tool task_spawn', kind: 'other', status: 'completed' }
    ]);
    expect(orchestratorStore.replyCards).toEqual([]);
    expect(orchestratorStore.pendingReplyTurns).toEqual([]);
  });

  test('unrelated threads do not hide the answer or clear the card', async () => {
    const thread = { id: 'otask_other', title: 'Other', status: 'running' } as OrchTask;
    await store.sendFromLauncher('what is running?');
    confirm(0, 'u1');
    orchestratorStore.handleEvent({ kind: 'task_created', task: thread });
    orchestratorStore.handleEvent({ kind: 'task_updated', task: thread });
    await answer(0, 'a1', 'One thread.');
    expect(standaloneChatReplies()).toEqual([[['what is running?', 'One thread.']]]);

    const card = seedLegacyCard(`${chatId}_a1`, 'what is running?', 'One thread.');
    const turnId = orchestratorStore.beginLauncherTurn({
      targetReplyCardId: card.id,
      promptText: 'which?',
      attachedThreads: []
    });
    await store.sendOrchestratorPrompt('which?', null, [], [], turnId);
    confirm(1, 'u2');
    orchestratorStore.handleEvent({
      kind: 'task_created',
      task: { ...thread, id: 'otask_third' }
    });
    await answer(1, 'a2', 'The other one.');

    expect(cardReplies()).toEqual([
      [
        ['what is running?', 'One thread.'],
        ['which?', 'The other one.']
      ]
    ]);

    const nextId = orchestratorStore.beginLauncherTurn({
      targetReplyCardId: card.id,
      promptText: 'fix it',
      attachedThreads: []
    });
    await store.sendOrchestratorPrompt('fix it', null, [], [], nextId);
    confirm(2, 'u3');
    await answer(2, 'a3', 'On it.', [
      { id: 'tc', title: 'MCP Tool task_spawn', kind: 'other', status: 'completed' }
    ]);

    expect(orchestratorStore.replyCards).toEqual([]);
  });

  test('a card shows the live answer only for its own question', async () => {
    const card = seedLegacyCard(`${chatId}_a1`, 'first?', 'First answer');
    await store.sendFromLauncher('elsewhere?');
    confirm(0, 'u2');
    const turnId = orchestratorStore.beginLauncherTurn({
      targetReplyCardId: card.id,
      promptText: 'and then?',
      attachedThreads: []
    });
    await store.sendOrchestratorPrompt('and then?', null, [], [], turnId);
    streams[0].handlers.onDelta?.('Streaming for elsewhere');
    await new Promise((resolve) => setTimeout(resolve, 40));

    const { body } = render(OrchestratorReplyCard, { props: { replyCard: card } });
    expect(body).toContain('and then?');
    expect(body).toContain('Roger is thinking');
    expect(body).not.toContain('Streaming for elsewhere');

    streams[0].end();
    await settle();
    streams[1].end();
    await settle();
  });
});

describe('background task updates', () => {
  test('set the pill line when idle and are ignored while a question is pending', () => {
    orchestratorStore.handleEvent({ kind: 'wakeup_status', text: '## Billing fix is ready\nmore' });
    expect(orchestratorStore.lastLaunchEcho).toBe('Billing fix is ready');

    orchestratorStore.beginLauncherTurn({ promptText: 'hi?', attachedThreads: [] });
    orchestratorStore.handleEvent({ kind: 'wakeup_status', text: 'Another update' });
    expect(orchestratorStore.lastLaunchEcho).toBe('Billing fix is ready');

    orchestratorStore.pendingReplyTurns = [];
    orchestratorStore.dispatchSubmitting = true;
    orchestratorStore.handleEvent({ kind: 'wakeup_status', text: 'Another update' });
    expect(orchestratorStore.lastLaunchEcho).toBe('Billing fix is ready');
    orchestratorStore.dispatchSubmitting = false;
  });
});

describe('toggleStandaloneChat', () => {
  test('opens, refocuses when another card is active, and closes when active', async () => {
    orchestratorStore.toggleStandaloneChat();
    await settle();
    expect(orchestratorStore.standaloneChatOpen).toBe(true);
    expect(orchestratorStore.activeCardKey).toBe(STANDALONE_CHAT_CARD_KEY);

    orchestratorStore.activeCardKey = 'review:other';
    orchestratorStore.toggleStandaloneChat();
    expect(orchestratorStore.standaloneChatOpen).toBe(true);
    expect(orchestratorStore.activeCardKey).toBe(STANDALONE_CHAT_CARD_KEY);

    orchestratorStore.toggleStandaloneChat();
    expect(orchestratorStore.standaloneChatOpen).toBe(false);
    expect(orchestratorStore.activeCardKey).toBeNull();
  });
});
