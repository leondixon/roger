import { describe, expect, test } from 'bun:test';
import { attachChatContextItem } from '../src/lib/composerAttachments';
import { CREW_BOT_PALETTES, type CrewThreadIdentity } from '../src/lib/orchestratorCrew';
import {
  buildReplyCardFollowupPrompt,
  buildThreadContextItem,
  extractThreadPreviewFromContextItem,
  findLatestVisibleTurnReply,
  formatThreadStatusLabel,
  reconcilePendingReplyTurn,
  resolveOrchestratorReplyView,
  resolveThreadAccent,
  resolveThreadStatusTone,
  shouldPromoteReplyToDeckCard,
  type LauncherReplyTurn,
  type OrchReplyCard,
  type PendingLauncherReplyTurn
} from '../src/lib/threadContext';
import type { ChatMessage, OrchTask } from '../src/lib/types';

function makeTask(overrides: Partial<OrchTask> = {}): OrchTask {
  return {
    id: 'otask_demo_1',
    title: 'Fix WebSocket reconnect race',
    goal: 'Eliminate duplicate stream listeners on reconnect',
    status: 'running',
    project_id: 'proj_1',
    branch: 'roger/fix-ws-race',
    base_branch: 'main',
    worktree_path: '/tmp/wt/fix-ws-race',
    agent_id: 'agy',
    model: 'gemini-4-neon-high',
    latest_summary: 'Identified duplicate subscriber registration',
    current_activity: 'Running backend WebSocket tests',
    error: null,
    merge_queued: false,
    created_at: '2026-12-20T22:00:00Z',
    updated_at: '2026-12-20T22:10:00Z',
    ...overrides
  };
}

function makeCrewIdentity(): CrewThreadIdentity {
  return {
    botId: 'envoy',
    botName: 'Envoy',
    palette: CREW_BOT_PALETTES[2], // cyan
    accent: CREW_BOT_PALETTES[2].accent
  };
}

function makeMessage(
  id: string,
  role: 'user' | 'assistant',
  content: string,
  hidden = false
): ChatMessage {
  return {
    id,
    chat_id: 'chat_orch',
    role,
    content,
    model: role === 'assistant' ? 'gemini-4-neon-high' : null,
    attachments: [],
    thoughts: [],
    tool_calls: [],
    context_items: [],
    created_at: '2026-12-20T22:15:00Z',
    hidden
  };
}

describe('threadContext helpers', () => {
  test('buildThreadContextItem captures thread metadata and deduplicates by task id', () => {
    const task = makeTask();
    const crew = makeCrewIdentity();
    const item = buildThreadContextItem(task, {
      projectName: 'roger',
      crewIdentity: crew,
      pendingDecisions: 0,
      artifactCount: 2,
      liveActivity: 'Running cargo test'
    });

    expect(item.id).toBe('thread:otask_demo_1');
    expect(item.kind).toBe('thread');
    expect(item.ref_id).toBe('otask_demo_1');
    expect(item.title).toBe('Fix WebSocket reconnect race');
    expect(item.subtitle).toContain('Building');
    expect(item.subtitle).toContain('roger');
    expect(item.subtitle).toContain('roger/fix-ws-race');
    expect(item.snippet).toContain('Running cargo test');

    const first = attachChatContextItem({}, '__orch_launcher__', item);
    expect(first.status).toBe('added');
    const second = attachChatContextItem(first.byChat, '__orch_launcher__', item);
    expect(second.status).toBe('duplicate');
    expect(second.byChat['__orch_launcher__'].length).toBe(1);
  });

  test('extractThreadPreviewFromContextItem prefers live task state and falls back to stored metadata', () => {
    const task = makeTask();
    const crew = makeCrewIdentity();
    const item = buildThreadContextItem(task, {
      projectName: 'roger',
      crewIdentity: crew,
      pendingDecisions: 0,
      artifactCount: 1,
      liveActivity: 'Editing ws.rs'
    });

    // Fallback when task is no longer in store (deleted / not yet loaded)
    const fallback = extractThreadPreviewFromContextItem(item);
    expect(fallback.existsLive).toBe(false);
    expect(fallback.title).toBe('Fix WebSocket reconnect race');
    expect(fallback.botId).toBe('envoy');
    expect(fallback.botName).toBe('Envoy');
    expect(fallback.accent).toBe(crew.accent);
    expect(fallback.projectName).toBe('roger');
    expect(fallback.branch).toBe('roger/fix-ws-race');
    expect(fallback.liveActivity).toBe('Editing ws.rs');

    // Live override when thread transitions to needs_decision
    const updatedTask = makeTask({
      status: 'needs_decision',
      current_activity: null,
      latest_summary: 'Ready for plan review'
    });
    const live = extractThreadPreviewFromContextItem(item, {
      task: updatedTask,
      projectName: 'roger',
      pendingDecisions: 1,
      artifactCount: 3,
      liveActivity: null
    });
    expect(live.existsLive).toBe(true);
    expect(live.status).toBe('needs_decision');
    expect(live.statusTone).toBe('warn');
    expect(live.statusLabel).toBe('Needs decision');
    expect(live.pendingDecisions).toBe(1);
    expect(live.artifactCount).toBe(3);
    expect(live.latestSummary).toBe('Ready for plan review');
    // Non-running thread uses warning accent and hides active orbiting bot badge
    expect(live.botId).toBeNull();
    expect(live.accent).toBe('#f59e0b');
  });

  test('labels a running thread by the stage it is in, through each flow', () => {
    const labels = (...stages: OrchTask['work_stage'][]) =>
      stages.map((stage) => formatThreadStatusLabel('running', false, stage));

    expect(labels('building')).toEqual(['Building']);
    expect(labels('planning', 'planning', 'building')).toEqual([
      'Planning',
      'Planning',
      'Building'
    ]);
    expect(labels('research')).toEqual(['Research']);
    expect(labels(undefined)).toEqual(['Building']);
  });

  test('labels every status after hand-over, and only calls a running thread merge queued', () => {
    expect(formatThreadStatusLabel('testing')).toBe('Testing');
    expect(formatThreadStatusLabel('testing', true)).toBe('Testing');
    expect(formatThreadStatusLabel('ready_to_ship')).toBe('Ready to ship');
    expect(formatThreadStatusLabel('shipping')).toBe('Shipping');
    expect(formatThreadStatusLabel('shipping', true)).toBe('Shipping');
    expect(formatThreadStatusLabel('completed')).toBe('Completed');
    expect(formatThreadStatusLabel('running', true, 'building')).toBe('Merge queued');
    expect(formatThreadStatusLabel('running', false, 'building', true)).toBe('Resolving conflicts');
    expect(formatThreadStatusLabel('needs_decision', false, 'building', true)).toBe('Needs decision');
    expect(formatThreadStatusLabel('needs_decision')).toBe('Needs decision');
    expect(formatThreadStatusLabel('needs_approval')).toBe('Needs approval');
    expect(formatThreadStatusLabel('failed')).toBe('Failed');
    expect(formatThreadStatusLabel('cancelled')).toBe('Cancelled');
    expect(resolveThreadStatusTone('testing')).toBe('live');
    expect(resolveThreadStatusTone('shipping')).toBe('live');
    expect(resolveThreadStatusTone('ready_to_ship')).toBe('warn');
    expect(resolveThreadStatusTone('completed')).toBe('done');
  });

  test('keeps the work stage and new statuses on an attached thread chip', () => {
    const planning = buildThreadContextItem(makeTask({ work_stage: 'planning' }));
    expect(extractThreadPreviewFromContextItem(planning).statusLabel).toBe('Planning');

    const ready = buildThreadContextItem(makeTask({ status: 'ready_to_ship' }));
    expect(extractThreadPreviewFromContextItem(ready).statusLabel).toBe('Ready to ship');
  });

  test('status labels, tones, and accents cover merge_queued, paused, queued, and terminal states', () => {
    expect(formatThreadStatusLabel('completed', true)).toBe('Merge queued');
    expect(formatThreadStatusLabel('paused')).toBe('Paused');
    expect(formatThreadStatusLabel('queued')).toBe('Queued');
    expect(resolveThreadStatusTone('completed', 0, true)).toBe('live');
    expect(resolveThreadStatusTone('paused')).toBe('warn');
    expect(resolveThreadStatusTone('queued')).toBe('muted');
    expect(resolveThreadAccent('completed', null, 0, true)).toBe('#8c95ee');
    expect(resolveThreadAccent('paused')).toBe('#f59e0b');
    expect(resolveThreadStatusTone('failed')).toBe('fail');
    expect(resolveThreadStatusTone('cancelled')).toBe('muted');
  });
});

describe('resolveOrchestratorReplyView', () => {
  test('shows live streaming popover immediately when a thread chip was attached', () => {
    const threadItem = buildThreadContextItem(makeTask(), { projectName: 'roger' });
    const turn: LauncherReplyTurn = {
      submittedAtMs: Date.now(),
      promptText: 'give me a status update',
      attachedThreads: [threadItem],
      baselineAssistantMessageId: 'm0',
      baselineTaskIds: ['otask_demo_1'],
      dismissed: false
    };

    const view = resolveOrchestratorReplyView({
      turn,
      messages: [makeMessage('m0', 'assistant', 'Earlier reply')],
      currentTaskIds: ['otask_demo_1'],
      streaming: true,
      streamContent: 'Currently running backend WebSocket tests…',
      liveStatus: 'Reading thread state…'
    });

    expect(view.visible).toBe(true);
    expect(view.streaming).toBe(true);
    expect(view.content).toBe('Currently running backend WebSocket tests…');
    expect(view.attachedThreads).toHaveLength(1);
  });

  test('shows finished answer for attached thread and ignores hidden wakeup messages', () => {
    const threadItem = buildThreadContextItem(makeTask(), { projectName: 'roger' });
    const turn: LauncherReplyTurn = {
      submittedAtMs: Date.now(),
      promptText: 'status update?',
      attachedThreads: [threadItem],
      baselineAssistantMessageId: 'm1',
      baselineTaskIds: ['otask_demo_1'],
      dismissed: false
    };

    const messages: ChatMessage[] = [
      makeMessage('m0', 'user', 'Initial prompt'),
      makeMessage('m1', 'assistant', 'Started thread.'),
      makeMessage('m2', 'user', '[ORCHESTRATOR_EVENT_WAKEUP] task progress', true),
      makeMessage('m3', 'assistant', 'Noted background wakeup.'),
      makeMessage('m4', 'user', 'status update?'),
      makeMessage('m5', 'assistant', '- Status: Running\n- Currently running WebSocket tests')
    ];

    expect(findLatestVisibleTurnReply(messages, 'm1')?.id).toBe('m5');

    const view = resolveOrchestratorReplyView({
      turn,
      messages,
      currentTaskIds: ['otask_demo_1'],
      streaming: false,
      streamContent: '',
      liveStatus: null
    });

    expect(view.visible).toBe(true);
    expect(view.streaming).toBe(false);
    expect(view.messageId).toBe('m5');
    expect(view.content).toContain('Currently running WebSocket tests');
  });

  test('does not pop up reply popover for routine task launches without attached threads', () => {
    const turn: LauncherReplyTurn = {
      submittedAtMs: Date.now(),
      promptText: 'Build a dark mode toggle',
      attachedThreads: [],
      baselineAssistantMessageId: 'm0',
      baselineTaskIds: ['otask_demo_1'],
      dismissed: false
    };

    const view = resolveOrchestratorReplyView({
      turn,
      messages: [
        makeMessage('m0', 'assistant', 'Old'),
        makeMessage('m1', 'user', 'Build a dark mode toggle'),
        makeMessage('m2', 'assistant', 'Started background thread: Dark mode toggle.')
      ],
      currentTaskIds: ['otask_demo_1', 'otask_new_2'],
      streaming: false,
      streamContent: '',
      liveStatus: null
    });

    expect(view.visible).toBe(false);
  });

  test('hides reply popover when dismissed', () => {
    const threadItem = buildThreadContextItem(makeTask());
    const turn: LauncherReplyTurn = {
      submittedAtMs: Date.now(),
      promptText: 'status?',
      attachedThreads: [threadItem],
      baselineAssistantMessageId: null,
      baselineTaskIds: ['otask_demo_1'],
      dismissed: true
    };

    const view = resolveOrchestratorReplyView({
      turn,
      messages: [makeMessage('m1', 'assistant', 'All tests passing.')],
      currentTaskIds: ['otask_demo_1'],
      streaming: false,
      streamContent: '',
      liveStatus: null
    });

    expect(view.visible).toBe(false);
  });
});

describe('Roger Reply Card promotion & reconciliation', () => {
  test('promotes substantive non-dispatch answers to Deck Cards and keeps 1-line echoes above pill', () => {
    // Bulleted multi-line answer -> Deck Card
    expect(
      shouldPromoteReplyToDeckCard({
        promptText: 'what models are configured',
        replyContent:
          'Here is what the Orchestrator is using:\n- Dispatcher: Helium (Medium)\n- Specs: Neon (High)',
        attachedThreads: [],
        spawnedOrMessagedTask: false
      })
    ).toBe(true);

    // Direct question answer -> Deck Card
    expect(
      shouldPromoteReplyToDeckCard({
        promptText: 'What model is Roger using?',
        replyContent: 'Gemini 4 Helium (Medium).',
        attachedThreads: [],
        spawnedOrMessagedTask: false
      })
    ).toBe(true);

    // Attached-thread answer -> Deck Card
    const threadItem = buildThreadContextItem(makeTask());
    expect(
      shouldPromoteReplyToDeckCard({
        promptText: 'status',
        replyContent: 'Running tests now.',
        attachedThreads: [threadItem],
        spawnedOrMessagedTask: false
      })
    ).toBe(true);

    // Short 1-line non-question acknowledgment -> stays 1-line echo
    expect(
      shouldPromoteReplyToDeckCard({
        promptText: 'thanks',
        replyContent: 'Anytime!',
        attachedThreads: [],
        spawnedOrMessagedTask: false
      })
    ).toBe(false);

    // Routine dispatch confirmation -> stays 1-line echo even if multi-line or question
    expect(
      shouldPromoteReplyToDeckCard({
        promptText: 'Can you pull the next Linear issue?',
        replyContent: 'Started thread: Pull next Linear issue (Helium High).',
        attachedThreads: [],
        spawnedOrMessagedTask: true
      })
    ).toBe(false);
  });

  test('reconcilePendingReplyTurn creates card, appends follow-up in-card, and auto-clears on dispatch', () => {
    const baseTurn: PendingLauncherReplyTurn = {
      targetReplyCardId: null,
      submittedAtMs: Date.now(),
      promptText: 'What models are configured?',
      attachedThreads: [],
      baselineAssistantMessageId: 'm0',
      baselineTaskIds: ['otask_1'],
      baselineRunningTaskIds: ['otask_1'],
      dispatchedTaskIds: [],
      publishedArtifactIds: []
    };

    const msgs: ChatMessage[] = [
      makeMessage('m0', 'assistant', 'Old echo'),
      makeMessage('m1', 'user', 'What models are configured?'),
      {
        ...makeMessage(
          'm2',
          'assistant',
          'Currently using:\n- Dispatcher: Gemini 4 Helium (Medium)\n- Specs: Gemini 4 Neon (High)'
        ),
        model: 'gemini-4-helium-medium'
      }
    ];

    const created = reconcilePendingReplyTurn({
      pendingTurn: baseTurn,
      messages: msgs,
      currentTaskIds: ['otask_1'],
      streaming: false
    });
    expect(created.kind).toBe('create_card');
    if (created.kind !== 'create_card') return;
    expect(created.card.id).toBe('m2');
    expect(created.card.model).toBe('gemini-4-helium-medium');
    expect(created.card.turns).toHaveLength(1);

    // Replying inside the card with another Q&A appends in-place
    const followupTurn: PendingLauncherReplyTurn = {
      targetReplyCardId: created.card.id,
      submittedAtMs: Date.now(),
      promptText: 'What about sub-agent?',
      attachedThreads: [],
      baselineAssistantMessageId: 'm2',
      baselineTaskIds: ['otask_1'],
      baselineRunningTaskIds: ['otask_1'],
      dispatchedTaskIds: [],
      publishedArtifactIds: []
    };
    const appended = reconcilePendingReplyTurn({
      pendingTurn: followupTurn,
      messages: [
        ...msgs,
        makeMessage('m3', 'user', 'What about sub-agent?'),
        makeMessage('m4', 'assistant', 'Sub-agent uses Gemini 4 Helium (High).')
      ],
      currentTaskIds: ['otask_1'],
      streaming: false
    });
    expect(appended.kind).toBe('append_turn');
    if (appended.kind === 'append_turn') {
      expect(appended.cardId).toBe('m2');
      expect(appended.entry.id).toBe('m4');
    }

    // Replying inside the card and Roger spawns a new thread -> auto-clears the card
    const actionTurn: PendingLauncherReplyTurn = {
      targetReplyCardId: created.card.id,
      submittedAtMs: Date.now(),
      promptText: 'Go ahead and pull the next Linear issue',
      attachedThreads: [],
      baselineAssistantMessageId: 'm4',
      baselineTaskIds: ['otask_1'],
      baselineRunningTaskIds: ['otask_1'],
      dispatchedTaskIds: ['otask_new']
    };
    const cleared = reconcilePendingReplyTurn({
      pendingTurn: actionTurn,
      messages: [
        ...msgs,
        makeMessage('m5', 'user', 'Go ahead and pull the next Linear issue'),
        makeMessage('m6', 'assistant', 'Started thread: Pull next Linear issue.')
      ],
      currentTaskIds: ['otask_1', 'otask_new'],
      streaming: false
    });
    expect(cleared).toEqual({
      kind: 'auto_clear_card',
      cardId: 'm2',
      replyMessageId: 'm6'
    });
  });

  test('reconcilePendingReplyTurn detects task_send via tool_calls to auto-clear Reply Card', () => {
    const turn: PendingLauncherReplyTurn = {
      targetReplyCardId: 'm2',
      submittedAtMs: Date.now(),
      promptText: 'Tell that thread to add unit tests too',
      attachedThreads: [],
      baselineAssistantMessageId: 'm2',
      baselineTaskIds: ['otask_1'],
      baselineRunningTaskIds: ['otask_1'],
      dispatchedTaskIds: [],
      publishedArtifactIds: []
    };

    const replyWithTaskSend: ChatMessage = {
      ...makeMessage('m3', 'assistant', 'Sent follow-up to Fix WS race.'),
      tool_calls: [{ id: 'tc1', title: 'task_send', kind: 'mcp', status: 'completed' }]
    };

    const outcome = reconcilePendingReplyTurn({
      pendingTurn: turn,
      messages: [makeMessage('m2', 'assistant', 'Previous'), replyWithTaskSend],
      currentTaskIds: ['otask_1'],
      streaming: false
    });
    expect(outcome.kind).toBe('auto_clear_card');
  });

  test('buildReplyCardFollowupPrompt includes prior Q&A context and routing instruction', () => {
    const card: OrchReplyCard = {
      id: 'm2',
      turns: [
        {
          id: 'm2',
          promptText: 'What models are configured?',
          replyContent: 'Dispatcher uses Helium (Medium).',
          model: 'gemini-4-helium-medium',
          createdAt: '2026-12-21T13:00:00Z',
          attachedThreads: []
        }
      ],
      attachedThreads: [],
      latestMessageId: 'm2',
      model: 'gemini-4-helium-medium',
      createdAt: '2026-12-21T13:00:00Z'
    };

    const prompt = buildReplyCardFollowupPrompt(card, 'Spawn a thread to audit billing');
    expect(prompt).toContain('[Replying to your Roger Reply Card]');
    expect(prompt).toContain('What models are configured?');
    expect(prompt).toContain('Dispatcher uses Helium (Medium).');
    expect(prompt).toContain('Spawn a thread to audit billing');
    expect(prompt).toContain('task_class');
  });
});
