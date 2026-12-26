<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { ArrowUpRight, MessageSquare, X } from 'lucide-svelte';
  import { deriveLiveStatusLabel } from '../../chatStreams';
  import { formatTaskModelLabel } from '../../models';
  import {
    createStickToBottomController,
    type StickToBottomController,
    type StickToBottomParams
  } from '../../stickToBottom';
  import {
    buildReplyCardFollowupPrompt,
    extractThreadPreviewFromContextItem,
    type OrchReplyCard,
    type PendingLauncherReplyTurn
  } from '../../threadContext';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import MessageMarkdown from '../message/MessageMarkdown.svelte';
  import UserMessageBubble from '../message/UserMessageBubble.svelte';
  import { Button, CopyButton, IconButton, Spinner } from '../ui';
  import InlineArtifactStage from './InlineArtifactStage.svelte';
  import OrchestratorFollowupInput from './OrchestratorFollowupInput.svelte';
  import RobotSprite from './RobotSprite.svelte';

  interface Props {
    replyCard: OrchReplyCard;
    deckIndex?: number;
    deckTotal?: number;
    modKey?: string;
    onOpenThread?: (taskId: string) => void;
  }

  let {
    replyCard,
    deckIndex = 0,
    deckTotal = 1,
    modKey = '⌘',
    onOpenThread
  }: Props = $props();

  let draft = $state('');
  let hasFollowupExtras = $state(false);
  let followupUploading = $state(false);
  let submitting = $state(false);
  let promoting = $state(false);
  let bodyEl = $state<HTMLDivElement | null>(null);
  let bodyInnerEl = $state<HTMLDivElement | null>(null);
  let stick: StickToBottomController | null = null;
  let followupInputRef = $state<ReturnType<typeof OrchestratorFollowupInput> | undefined>();
  const replyScrollKey = $derived(`orch-reply:${replyCard.id}`);
  let lastScrollCardKey: string | null = null;
  let wasWaitingReply = false;

  const titleId = $derived(`orch-reply-title-${replyCard.id}`);
  const inputId = $derived(`orch-reply-input-${replyCard.id}`);
  const followupDraftKey = $derived(`orch-reply:${replyCard.id}`);

  const orchChatId = $derived(orchestratorStore.chat?.id ?? null);
  const orchStream = $derived(orchChatId ? store.getChatStream(orchChatId) : null);

  const pendingTurnForCard = $derived(
    orchestratorStore.pendingReplyTurns.find((t) => t.targetReplyCardId === replyCard.id) ?? null
  );
  const isWaitingReply = $derived(Boolean(pendingTurnForCard));
  // why: until its question is saved, the stream still belongs to the previous one.
  const isAnsweringThisCard = $derived(
    orchestratorStore.answeringReplyTurn?.targetReplyCardId === replyCard.id &&
      orchestratorStore.answeringReplyTurn.userMessageId !== null
  );
  const liveStreamContent = $derived(
    isAnsweringThisCard && orchStream ? orchStream.content.trim() : ''
  );
  const liveStreamStatus = $derived(
    isAnsweringThisCard && orchStream
      ? deriveLiveStatusLabel(orchStream) || 'Roger is replying…'
      : null
  );

  const latestTurn = $derived(replyCard.turns[replyCard.turns.length - 1] ?? null);
  const effectiveModel = $derived(
    replyCard.model ||
      latestTurn?.model ||
      orchestratorStore.chat?.model ||
      store.settings.orchestration_dispatcher_model ||
      null
  );
  const modelLabel = $derived(
    effectiveModel ? formatTaskModelLabel(effectiveModel, store.providerModels) : null
  );

  const renderedTurns = $derived(
    replyCard.turns.map((turn) => ({
      ...turn,
      artifacts: (turn.artifactIds ?? []).flatMap((id) => orchestratorStore.artifactById[id] ?? [])
    }))
  );

  const hasDraftContent = $derived(draft.trim().length > 0 || hasFollowupExtras);
  const busy = $derived(submitting || isWaitingReply);
  const canSubmit = $derived(hasDraftContent && !busy && !promoting && !followupUploading);

  let lastCardId: string | null = null;
  $effect(() => {
    const id = replyCard.id;
    if (id === lastCardId) return;
    lastCardId = id;
    untrack(() => {
      draft = '';
      hasFollowupExtras = false;
      followupUploading = false;
      submitting = false;
      promoting = false;
    });
  });

  function stickParams(): StickToBottomParams {
    return {
      key: replyScrollKey,
      contentEl: bodyInnerEl
    };
  }

  $effect(() => {
    const el = bodyEl;
    if (!el) return;
    const controller = untrack(() => createStickToBottomController(el, stickParams()));
    stick = controller;
    return () => {
      controller.destroy();
      if (stick === controller) stick = null;
    };
  });

  $effect(() => {
    void bodyInnerEl;
    void replyScrollKey;
    untrack(() => stick?.update(stickParams()));
  });

  $effect(() => {
    const key = replyScrollKey;
    const waiting = isWaitingReply;
    void replyCard.turns.length;
    void liveStreamContent;

    if (key !== lastScrollCardKey) {
      lastScrollCardKey = key;
      wasWaitingReply = waiting;
      untrack(() => {
        stick?.update(stickParams());
        void tick().then(() => {
          if (key === replyScrollKey) stick?.restoreOrPin(key);
        });
      });
      return;
    }

    if (waiting && !wasWaitingReply) {
      wasWaitingReply = waiting;
      untrack(() => {
        void tick().then(() => {
          if (key === replyScrollKey) stick?.pin({ smooth: false });
        });
      });
      return;
    }
    wasWaitingReply = waiting;

    untrack(() => {
      void tick().then(() => {
        if (key === replyScrollKey) stick?.notifyContentChanged();
      });
    });
  });

  export function insertQuote(text: string, sourceLabel?: string | null) {
    followupInputRef?.insertQuote(text, sourceLabel ?? 'Roger');
  }

  export function dismissSecondary() {
    orchestratorStore.dismissReplyCard(replyCard.id);
  }

  async function promoteToStandaloneChat() {
    if (promoting || busy) return;
    promoting = true;
    try {
      const turn: PendingLauncherReplyTurn = {
        id: `promote:${replyCard.id}`,
        userMessageId: null,
        targetReplyCardId: null,
        submittedAtMs: Date.now(),
        promptText: replyCard.turns[0]?.promptText ?? '',
        attachedThreads: replyCard.attachedThreads,
        publishedArtifactIds: replyCard.turns.flatMap((t) => t.artifactIds ?? [])
      };
      const created = await orchestratorStore.seedStandaloneChatFromReply(
        replyCard,
        turn,
        store.launcherProjectId
      );
      if (created) {
        orchestratorStore.dismissReplyCard(replyCard.id);
      } else {
        store.showErrorToast('Could not open standalone chat', { autoFix: false });
      }
    } finally {
      promoting = false;
    }
  }

  function handleOpenThread(taskId: string) {
    if (onOpenThread) {
      onOpenThread(taskId);
    } else {
      orchestratorStore.openTaskInspector(taskId, 'activity');
    }
  }

  function openArtifactById(artifactId: string) {
    const artifact = orchestratorStore.artifactById[artifactId];
    if (artifact) orchestratorStore.openArtifact(artifact);
  }

  async function submitReply() {
    if (!canSubmit) return;
    const payload = followupInputRef?.getPayload() ?? {
      text: draft.trim(),
      attachments: [],
      hasExtras: false,
      uploading: false
    };
    const replyText = payload.text.trim();
    if (!replyText && payload.attachments.length === 0) return;

    submitting = true;
    const promptForRoger = buildReplyCardFollowupPrompt(
      replyCard,
      replyText || 'Please review the attached files in the context of your previous reply.'
    );

    const turnId = orchestratorStore.beginLauncherTurn({
      targetReplyCardId: replyCard.id,
      promptText: replyText || `Sent ${payload.attachments.length} attachment(s)`,
      attachedThreads: replyCard.attachedThreads
    });
    orchestratorStore.lastLaunchEcho = `Replying: ${
      replyText.length > 72 ? `${replyText.slice(0, 71)}…` : replyText || 'Follow-up'
    }`;

    draft = '';
    followupInputRef?.clearExtras();

    try {
      const ok = await store.sendOrchestratorPrompt(
        promptForRoger,
        null,
        payload.attachments,
        replyCard.attachedThreads,
        turnId
      );
      if (!ok) {
        orchestratorStore.cancelPendingReplyTurn(turnId);
        draft = replyText;
        store.showErrorToast('Orchestrator is still initializing — try again', { autoFix: false });
      }
    } catch (e: unknown) {
      orchestratorStore.cancelPendingReplyTurn(turnId);
      draft = replyText;
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to send reply to Roger', {
        autoFix: false
      });
    } finally {
      submitting = false;
    }
  }
</script>

<article class="deck-card reply-card" aria-labelledby={titleId}>
  <header class="card-head">
    <div class="card-head-left">
      <span class="roger-avatar" aria-hidden="true">
        <RobotSprite botId="roger" staticFrame />
      </span>
      <span id={titleId} class="kind-label reply">Roger Reply</span>
      {#if modelLabel}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item model-pill">{modelLabel}</span>
      {/if}
      {#if replyCard.attachedThreads.length > 0}
        <span class="meta-sep" aria-hidden="true">·</span>
        <div class="thread-chips">
          {#each replyCard.attachedThreads as threadItem (threadItem.id)}
            {@const tp = extractThreadPreviewFromContextItem(threadItem, {
              task: orchestratorStore.taskById[threadItem.ref_id] ?? null
            })}
            <button
              type="button"
              class="thread-chip"
              style:--thread-accent={tp.accent}
              title={`Inspect ${tp.title}`}
              onclick={() => handleOpenThread(tp.taskId)}
            >
              <span class="thread-chip-dot" aria-hidden="true"></span>
              <span class="thread-chip-name">{tp.title}</span>
              <ArrowUpRight size={10} aria-hidden="true" />
            </button>
          {/each}
        </div>
      {/if}
    </div>

    <div class="card-head-right">
      {#if latestTurn?.replyContent?.trim()}
        <CopyButton text={latestTurn.replyContent.trim()} ariaLabel="Copy reply" />
      {/if}
      <span class="deck-pos">{deckIndex + 1} / {deckTotal}</span>
    </div>
  </header>

  <div bind:this={bodyEl} class="card-body">
    <div bind:this={bodyInnerEl} class="card-body-inner">
    {#each renderedTurns as turn (turn.id)}
      {@const soleArtifact = turn.artifacts.length === 1 ? turn.artifacts[0] : null}
      <section
        class="reply-turn"
        data-autofix-task={soleArtifact?.task_id}
        data-autofix-artifact={soleArtifact?.id}
        data-autofix-artifact-kind={soleArtifact?.kind}
        data-autofix-artifact-path={soleArtifact?.path}
      >
        {#if turn.promptText.trim()}
          <article class="turn-user" aria-label="Your message">
            <UserMessageBubble content={turn.promptText} />
          </article>
        {/if}
        <MessageMarkdown content={turn.replyContent} messageId={turn.id} />
        <InlineArtifactStage
          task={null}
          artifacts={turn.artifacts}
          onExpand={(target) => {
            if (target?.kind === 'artifact') openArtifactById(target.artifactId);
          }}
        />
      </section>
    {/each}

    {#if isWaitingReply && pendingTurnForCard}
      <section class="reply-turn" aria-live="polite">
        {#if pendingTurnForCard.promptText.trim()}
          <article class="turn-user" aria-label="Your message">
            <UserMessageBubble content={pendingTurnForCard.promptText} />
          </article>
        {/if}
        {#if liveStreamContent}
          <MessageMarkdown content={liveStreamContent} streaming messageId={`${replyCard.id}:live`} />
        {:else}
          <div class="live-status">
            <Spinner size={12} />
            <span>{liveStreamStatus || 'Roger is thinking…'}</span>
          </div>
        {/if}
      </section>
    {/if}
    </div>
  </div>

  <footer class="card-foot">
    <OrchestratorFollowupInput
      bind:this={followupInputRef}
      id={inputId}
      draftKey={followupDraftKey}
      bind:value={draft}
      ariaLabel="Reply to Roger"
      placeholder="Reply to Roger or turn this into action…"
      disabled={busy}
      {busy}
      sendLabel="Reply"
      onSubmit={() => void submitReply()}
      onExtrasChange={(info) => {
        hasFollowupExtras = info.hasExtras;
        followupUploading = info.uploading;
      }}
    />

    <div class="card-actions">
      <span class="foot-hint">Select text to Quote · Reply in-card or spin up a thread</span>
      <div class="foot-buttons">
        <Button
          size="sm"
          variant="ghost"
          loading={promoting}
          disabled={busy}
          onclick={() => void promoteToStandaloneChat()}
        >
          <MessageSquare size={12} aria-hidden="true" />
          Continue in Chat
        </Button>
        <Button
          size="sm"
          variant="ghost"
          disabled={submitting || promoting}
          onclick={dismissSecondary}
        >
          <X size={12} aria-hidden="true" />
          Dismiss
          <kbd class="card-kbd">{modKey}2</kbd>
        </Button>
        <Button
          size="sm"
          variant="primary"
          loading={busy}
          disabled={!canSubmit}
          onclick={() => void submitReply()}
        >
          Reply
        </Button>
      </div>
    </div>
  </footer>
</article>

<style>
  .deck-card {
    position: relative;
    z-index: 2;
    display: flex;
    flex-direction: column;
    flex: 0 1 auto;
    width: 100%;
    min-height: 0;
    max-height: 100%;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-lg);
    background: var(--bg-surface);
    box-shadow: 0 2px 14px rgba(0, 0, 0, 0.16);
    overflow: hidden;
  }

  .card-head {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 11px 22px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .card-head-left {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 7px;
    min-width: 0;
    font-size: var(--text-xs);
  }

  .card-head-right {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 0 0 auto;
  }

  .roger-avatar {
    width: 16px;
    height: 16px;
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .roger-avatar :global(svg) {
    width: 16px;
    height: 16px;
    display: block;
  }

  .kind-label.reply {
    color: var(--warning);
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.02em;
  }

  .meta-sep {
    color: var(--border-medium);
    user-select: none;
  }

  .meta-item {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    white-space: nowrap;
  }

  .model-pill {
    padding: 1px 7px;
    border-radius: var(--radius-full);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface-hover);
    color: var(--text-secondary);
    font-size: 11px;
  }

  .thread-chips {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px;
    min-width: 0;
  }

  .thread-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 220px;
    padding: 2px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-full);
    background: var(--bg-base);
    color: var(--text-secondary);
    font: inherit;
    font-size: 11px;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .thread-chip:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .thread-chip:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .thread-chip-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    flex: 0 0 auto;
    background: var(--thread-accent, var(--accent-color));
  }

  .thread-chip-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .deck-pos {
    flex: 0 0 auto;
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
  }

  .card-body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding: 16px 22px 18px;
  }

  .card-body-inner {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .reply-turn {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .turn-user {
    align-self: flex-end;
    max-width: min(620px, 85%);
  }

  .live-status {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    padding: 4px 0;
  }

  .card-foot {
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px 22px 14px;
    border-top: 1px solid var(--border-subtle);
    background: var(--bg-base);
  }

  .card-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }

  .foot-hint {
    color: var(--text-muted);
    font-size: 11px;
  }

  .foot-buttons {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
  }

  .card-kbd {
    margin-left: 4px;
    font-family: var(--font-mono);
    font-size: 10px;
    opacity: 0.7;
  }
</style>
