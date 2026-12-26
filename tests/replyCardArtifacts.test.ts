import { afterEach, describe, expect, spyOn, test } from 'bun:test';
import { render } from 'svelte/server';
import type { CreateStandaloneChatBody } from '../src/lib/api';
import type { ChatMessage, OrchArtifact, OrchStandaloneChat, OrchTask } from '../src/lib/types';
import { registerSvelteServer } from './fixtures/svelteServer';

registerSvelteServer();

const { api } = await import('../src/lib/api');
const { orchestratorStore } = await import('../src/lib/stores/orchestrator.svelte');
const { default: OrchestratorReplyCard } = await import(
  '../src/lib/components/orchestrator/OrchestratorReplyCard.svelte'
);
const { default: StandaloneChatPane } = await import(
  '../src/lib/components/orchestrator/StandaloneChatPane.svelte'
);

afterEach(() => {
  orchestratorStore.replyCards = [];
  orchestratorStore.standaloneChats = [];
  orchestratorStore.activeStandaloneChatId = null;
  orchestratorStore.standaloneChatOpen = false;
  orchestratorStore.pendingReplyTurns = [];
});

function diagram(id: string, title: string): OrchArtifact {
  return {
    id,
    task_id: 'otask_1',
    decision_id: null,
    kind: 'mermaid',
    title,
    path: null,
    content: 'flowchart TD; A-->B',
    created_at: '2026-12-23T11:47:05Z'
  };
}

function reply(id: string, content: string): ChatMessage {
  return {
    id,
    chat_id: 'chat_roger',
    role: 'assistant',
    content,
    model: null,
    attachments: [],
    thoughts: [],
    tool_calls: [],
    context_items: [],
    created_at: '2026-12-23T11:47:07Z'
  };
}

function publish(artifact: OrchArtifact, byRoger: boolean) {
  orchestratorStore.handleEvent({
    kind: 'artifact_published',
    artifact,
    task_title: 'Document sync flow',
    by_roger: byRoger
  });
}

function finishTurn(targetReplyCardId: string | null, message: ChatMessage, publishNow: () => void) {
  const turnId = orchestratorStore.beginLauncherTurn({
    targetReplyCardId,
    promptText: 'draw it',
    attachedThreads: []
  });
  const question: ChatMessage = { ...reply(`q_${message.id}`, 'draw it'), role: 'user' };
  orchestratorStore.bindReplyTurn(turnId, question.id);
  publishNow();
  return orchestratorStore.reconcilePendingReply(turnId, [question, message]);
}

describe('Reply Card artifacts', () => {
  test('routes Roger-published artifacts into Standalone Chat and ignores worker artifacts', async () => {
    const spy = spyOn(api, 'createOrchestratorStandaloneChat').mockImplementation(
      async (body?: CreateStandaloneChatBody) => {
        const now = '2026-12-23T11:47:07Z';
        const side_chat: OrchStandaloneChat = {
          id: 'oschat_art',
          scope: 'standalone',
          task_id: null,
          decision_id: null,
          artifact_id: null,
          project_id: body?.project_id ?? null,
          title: body?.title ?? 'draw it',
          status: 'open',
          model_override: null,
          context_items: body?.context_items ?? [],
          position: 1,
          created_at: now,
          updated_at: now,
          messages: (body?.seed_messages ?? []).map((m, idx) => ({
            id: `oschat_art_m${idx + 1}`,
            chat_id: 'oschat_art',
            role: m.role,
            content: m.content,
            artifact_ids: m.artifact_ids,
            created_at: now
          }))
        };
        return { side_chat };
      }
    );

    try {
      const outcome = finishTurn(null, reply('m1', 'Published.'), () => {
        publish(diagram('oart_roger', 'Billing flow'), true);
        publish(diagram('oart_worker', 'Worker notes'), false);
      });
      expect(outcome).toBe('created');
      await new Promise((resolve) => setTimeout(resolve, 0));

      const chat = orchestratorStore.activeStandaloneChat;
      expect(chat).not.toBeNull();
      expect(chat!.messages[1]?.artifact_ids).toEqual(['oart_roger']);

      const { body } = render(StandaloneChatPane, {
        props: {
          tabs: [chat!],
          sideChat: chat!,
          onSelectTab: () => {},
          onNewTab: () => {},
          onClose: () => {}
        }
      });
      expect(body).toContain('Billing flow');
      expect(body).not.toContain('Worker notes');
    } finally {
      spy.mockRestore();
    }
  });

  test('shows chips for what Roger published in each turn on legacy Reply Cards', () => {
    publish(diagram('oart_roger', 'Billing flow'), true);
    publish(diagram('oart_worker', 'Worker notes'), false);
    orchestratorStore.replyCards = [
      {
        id: 'm1',
        turns: [
          {
            id: 'm1',
            promptText: 'draw it',
            replyContent: 'Published.',
            model: null,
            createdAt: '2026-12-23T11:47:07Z',
            attachedThreads: [],
            artifactIds: ['oart_roger']
          }
        ],
        attachedThreads: [],
        latestMessageId: 'm1',
        model: null,
        createdAt: '2026-12-23T11:47:07Z'
      }
    ];

    finishTurn('m1', reply('m2', 'Added the second bill.'), () =>
      publish(diagram('oart_followup', 'Second bill flow'), true)
    );

    const [card] = orchestratorStore.replyCards;
    expect(card.turns.map((turn) => turn.artifactIds)).toEqual([['oart_roger'], ['oart_followup']]);

    const { body } = render(OrchestratorReplyCard, { props: { replyCard: card } });
    const chips = body.match(/<button[^>]*artifact-pill[\s\S]*?<\/button>/g) ?? [];
    expect(chips).toHaveLength(2);
    expect(chips[0]).toContain('Billing flow');
    expect(chips[1]).toContain('Second bill flow');
    expect(body).not.toContain('Worker notes');
    expect(body.match(/class="user-bubble[^>]*>(<!--.*?-->)*draw it/g)).toHaveLength(2);
    expect(body).toContain('Continue in Chat');
  });
});

describe('launcher echo', () => {
  test('a fix thread that starts while Roger is replying does not replace it', () => {
    orchestratorStore.lastLaunchEcho = 'Dispatching: what broke?';
    const task = { id: 'otask_fix', title: 'Fix: boom', work_key: 'autofix/3f9a', status: 'running' } as OrchTask;
    orchestratorStore.handleEvent({ kind: 'task_created', task });

    expect(orchestratorStore.lastLaunchEcho).toBe('Dispatching: what broke?');
  });
});
