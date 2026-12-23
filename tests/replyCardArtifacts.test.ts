import { readFileSync } from 'node:fs';
import { plugin } from 'bun';
import { describe, expect, test } from 'bun:test';
import { compile, compileModule } from 'svelte/compiler';
import { render } from 'svelte/server';
import type { ChatMessage, OrchArtifact, OrchTask } from '../src/lib/types';

plugin({
  name: 'svelte-ssr',
  setup(build) {
    build.onLoad({ filter: /\.svelte$/ }, ({ path }) => ({
      contents: compile(readFileSync(path, 'utf8'), { filename: path, generate: 'server' }).js.code,
      loader: 'js'
    }));
    build.onLoad({ filter: /\.svelte\.ts$/ }, ({ path }) => {
      const js = new Bun.Transpiler({ loader: 'ts' }).transformSync(readFileSync(path, 'utf8'));
      return {
        contents: compileModule(js, { filename: path, generate: 'server' }).js.code,
        loader: 'js'
      };
    });
  }
});

const { orchestratorStore } = await import('../src/lib/stores/orchestrator.svelte');
const { default: OrchestratorReplyCard } = await import(
  '../src/lib/components/orchestrator/OrchestratorReplyCard.svelte'
);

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
  orchestratorStore.beginLauncherTurn({
    targetReplyCardId,
    promptText: 'draw it',
    attachedThreads: [],
    baselineAssistantMessageId: null
  });
  publishNow();
  return orchestratorStore.reconcilePendingReply({ messages: [message], streaming: false });
}

describe('Reply Card artifacts', () => {
  test('shows chips for what Roger published in each turn, and nothing a worker published', () => {
    const outcome = finishTurn(null, reply('m1', 'Published.'), () => {
      publish(diagram('oart_roger', 'Billing flow'), true);
      publish(diagram('oart_worker', 'Worker notes'), false);
    });
    expect(outcome).toBe('created');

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
  });
});

describe('pending reply', () => {
  test('a fix thread that starts while Roger is replying is not something Roger dispatched', () => {
    orchestratorStore.beginLauncherTurn({
      targetReplyCardId: null,
      promptText: 'what broke?',
      attachedThreads: [],
      baselineAssistantMessageId: null
    });
    const echo = orchestratorStore.lastLaunchEcho;
    const task = { id: 'otask_fix', title: 'Fix: boom', work_key: 'autofix/3f9a', status: 'running' } as OrchTask;
    orchestratorStore.handleEvent({ kind: 'task_created', task });
    orchestratorStore.handleEvent({ kind: 'task_updated', task });

    expect(orchestratorStore.pendingReplyTurn?.dispatchedTaskIds).toEqual([]);
    expect(orchestratorStore.lastLaunchEcho).toBe(echo);
  });
});
