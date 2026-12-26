<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { ArrowUpRight } from 'lucide-svelte';
  import { tokenizeComposerRichText } from '../../linearMentions';
  import { handleMarkdownClickEvent, renderMarkdown, stripStatusRefs } from '../../markdown';
  import { statusChips } from '../../statusRefMount';
  import { formatReplyStatusLine, groupPlanQuotes } from '../../orchestratorPlanReplies';
  import {
    createStickToBottomController,
    type StickToBottomController,
    type StickToBottomParams
  } from '../../stickToBottom';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type { OrchPlanReply } from '../../types';
  import IssueLinkedText from '../IssueLinkedText.svelte';
  import MessageAttachments from '../message/MessageAttachments.svelte';
  import { Button, Spinner } from '../ui';
  import OrchestratorFollowupInput from './OrchestratorFollowupInput.svelte';
  import PlanChangePreview from './PlanChangePreview.svelte';
  import { useFileThread } from './fileThread';

  interface Props {
    reply: OrchPlanReply;
    titleId: string;
    planMarkdown: string;
  }

  let { reply, titleId, planMarkdown }: Props = $props();

  const EMPTY_LINEAR_MAP = new Map<string, never>();
  const fileThread = useFileThread();
  const liveRefs = statusChips(fileThread);

  let busyAction = $state<'send' | 'retry' | 'apply' | 'dismiss' | null>(null);
  let bodyEl = $state<HTMLDivElement | null>(null);
  let bodyInnerEl = $state<HTMLDivElement | null>(null);
  let stick: StickToBottomController | null = null;
  let followupInputRef = $state<ReturnType<typeof OrchestratorFollowupInput> | undefined>();
  const replyScrollKey = $derived(`orch-plan-reply:${reply.id}`);
  let lastScrollReplyKey: string | null = null;
  let lastUserMessageId: string | null = null;

  const draftKey = $derived(`orch-plan-reply:${reply.id}`);
  const draft = $derived(orchestratorStore.planReplyDrafts[reply.id] ?? '');
  const queued = $derived(orchestratorStore.planReplyQueue[reply.id] ?? null);
  const queuedSegments = $derived(
    queued ? tokenizeComposerRichText(queued.content, [], EMPTY_LINEAR_MAP) : []
  );
  const progress = $derived(
    reply.working ? (orchestratorStore.planReplyProgress[reply.id] ?? null) : null
  );
  const statusLine = $derived(formatReplyStatusLine(orchestratorStore.planReplies, reply));
  const quoteGroups = $derived(groupPlanQuotes(reply.quotes));
  const change = $derived(reply.proposed_change);
  const messages = $derived(
    reply.messages.map((message) => ({
      message,
      html: message.role === 'assistant' ? renderMarkdown(message.content) : '',
      segments:
        message.role === 'user'
          ? tokenizeComposerRichText(message.content, [], EMPTY_LINEAR_MAP)
          : []
    }))
  );
  const previewHtml = $derived(
    progress?.preview ? renderMarkdown(progress.preview, { cache: false }) : ''
  );

  function latestUserMessageId(list: readonly OrchPlanReply['messages'][number][]): string | null {
    for (let i = list.length - 1; i >= 0; i--) {
      if (list[i].role === 'user') return list[i].id;
    }
    return null;
  }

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
    const msgs = reply.messages;
    const nextUserId = latestUserMessageId(msgs);
    void previewHtml;
    void queued;

    if (key !== lastScrollReplyKey) {
      lastScrollReplyKey = key;
      lastUserMessageId = nextUserId;
      untrack(() => {
        stick?.update(stickParams());
        void tick().then(() => {
          if (key === replyScrollKey) stick?.restoreOrPin(key);
        });
      });
      return;
    }

    if (!nextUserId) {
      lastUserMessageId = null;
    } else if (nextUserId !== lastUserMessageId) {
      lastUserMessageId = nextUserId;
      untrack(() => {
        void tick().then(() => {
          if (key === replyScrollKey) stick?.pin({ smooth: false });
        });
      });
      return;
    }

    untrack(() => {
      void tick().then(() => {
        if (key === replyScrollKey) stick?.notifyContentChanged();
      });
    });
  });

  export function insertQuote(text: string, sourceLabel?: string | null) {
    followupInputRef?.insertQuote(text, sourceLabel ?? reply.title);
  }

  export function focusInput() {
    followupInputRef?.focus();
  }

  function handleMarkdownClick(e: MouseEvent) {
    handleMarkdownClickEvent(e, {
      onOpenUrl: (url) => store.openExternalUrl(url),
      onOpenFile: (filePath, lineStart, lineEnd) => {
        void store.openDocFile(filePath, lineStart, lineEnd, fileThread());
      }
    });
  }

  async function run(
    action: 'send' | 'retry' | 'apply' | 'dismiss',
    failure: string,
    request: () => Promise<void>
  ) {
    if (busyAction) return;
    busyAction = action;
    try {
      await request();
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : failure, { autoFix: false });
    } finally {
      busyAction = null;
    }
  }

  function send() {
    const payload = followupInputRef?.getPayload();
    if (!payload || payload.uploading) return;
    if (!payload.text && payload.attachments.length === 0) return;
    const id = reply.id;
    const attachmentDraftKey = draftKey;
    const keys = new Set(
      store.getPendingAttachments(attachmentDraftKey).map((item) => item.key)
    );
    const body = {
      content: payload.text || 'See the attached files.',
      attachments: payload.attachments
    };
    stick?.pin({ smooth: false });
    if (reply.working || queued) {
      orchestratorStore.queuePlanReplyMessage(id, body);
      store.clearPendingAttachments(attachmentDraftKey, keys);
      return;
    }
    void run('send', 'Failed to send your reply', async () => {
      await orchestratorStore.sendPlanReplyMessage(id, body);
      store.clearPendingAttachments(attachmentDraftKey, keys);
    });
  }

  function retry() {
    const id = reply.id;
    void run('retry', 'Failed to try again', () => orchestratorStore.retryPlanReply(id));
  }

  function finish(action: 'apply' | 'dismiss') {
    const id = reply.id;
    const failure = action === 'apply' ? 'Failed to apply to the plan' : 'Failed to dismiss reply';
    void run(action, failure, async () => {
      const updating =
        action === 'apply'
          ? await orchestratorStore.applyPlanReply(id)
          : await orchestratorStore.dismissPlanReply(id);
      if (updating) store.showToast('Updating the plan with your replies', { variant: 'success' });
    });
  }
</script>

<div class="reply-pane">
  <div bind:this={bodyEl} class="card-body">
    <div bind:this={bodyInnerEl} class="card-body-inner">
    <h2 id={titleId} class="card-title selectable"><IssueLinkedText text={reply.title} /></h2>

    {#if quoteGroups.length > 0}
      <div class="quote-block">
        {#each quoteGroups as group (group.heading)}
          <div class="quote-group">
            <div class="quote-source">
              <span class="quote-heading"><IssueLinkedText text={group.heading ?? 'Plan'} /></span>
              <button
                type="button"
                class="view-link"
                aria-label={`View ${stripStatusRefs(group.heading ?? 'the quote')} in plan`}
                onclick={() => orchestratorStore.viewInPlan(reply.decision_id, group.heading)}
              >
                <span>View in plan</span>
                <ArrowUpRight size={11} aria-hidden="true" />
              </button>
            </div>
            {#each group.quotes as quote, i (i)}
              <div class="selectable"><span class="quote-mark">“{quote.text}”</span></div>
            {/each}
          </div>
        {/each}
      </div>
    {/if}

    <div class="conversation">
      {#each messages as entry (entry.message.id)}
        {#if entry.message.role === 'user'}
          <article class="msg-user" aria-label="Your message">
            {#if entry.message.attachments && entry.message.attachments.length > 0}
              <MessageAttachments attachments={entry.message.attachments} />
            {/if}
            {#if entry.message.content}
              <div class="user-bubble selectable">{#each entry.segments as seg}{#if seg.quote}<span class="bubble-quote">{seg.text}</span>{:else}{seg.text}{/if}{/each}</div>
            {/if}
          </article>
        {:else}
          <article aria-label="Assistant reply">
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <div class="md-content reply-md selectable" onclick={handleMarkdownClick} {@attach liveRefs}>
              {@html entry.html}
            </div>
          </article>
        {/if}
      {/each}

      {#if previewHtml}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div class="md-content reply-md selectable" onclick={handleMarkdownClick} {@attach liveRefs}>
          {@html previewHtml}
        </div>
      {/if}
    </div>

    <div aria-live="polite">
      {#if reply.working}
        <div class="working-row">
          <Spinner size={11} />
          <span>{progress?.activity || (previewHtml ? 'Writing…' : 'Thinking…')}</span>
        </div>
      {/if}
    </div>

    {#if queued}
      <article class="msg-user queued" aria-label="Your queued message">
        {#if queued.attachments.length > 0}
          <MessageAttachments attachments={queued.attachments} />
        {/if}
        <div class="user-bubble selectable">{#each queuedSegments as seg}{#if seg.quote}<span class="bubble-quote">{seg.text}</span>{:else}{seg.text}{/if}{/each}</div>
        {#if queued.error && !reply.working}
          <div class="error-row" role="alert" data-no-autofix>
            <span class="selectable">{queued.error}</span>
            <Button
              size="xs"
              variant="secondary"
              onclick={() => void orchestratorStore.sendQueuedPlanReply(reply.id)}
            >
              Send now
            </Button>
          </div>
        {:else}
          <span class="queued-label">Queued</span>
        {/if}
      </article>
    {/if}

    {#if reply.error && !reply.working}
      <div class="error-row" role="alert" data-no-autofix>
        <span class="selectable">{reply.error}</span>
        <Button size="xs" variant="secondary" loading={busyAction === 'retry'} onclick={retry}>
          Try again
        </Button>
      </div>
    {/if}

    {#if change}
      <PlanChangePreview {planMarkdown} {change} onMarkdownClick={handleMarkdownClick} />
    {/if}
    </div>
  </div>

  <div class="composer-dock">
    <OrchestratorFollowupInput
      bind:this={followupInputRef}
      id={`orch-plan-reply-input-${reply.id}`}
      {draftKey}
      bind:value={
        () => draft, (value) => (orchestratorStore.planReplyDrafts[reply.id] = value)
      }
      variant="note"
      ariaLabel={`Reply about ${stripStatusRefs(reply.title)}`}
      placeholder={change ? 'Reply to adjust this change…' : 'Reply…'}
      disabled={busyAction === 'send'}
      busy={busyAction === 'send'}
      sendLabel={reply.working ? 'Queue reply' : 'Reply'}
      onSubmit={send}
    />
  </div>

  <footer class="card-foot">
    <span class="status-line">{statusLine}</span>
    <div class="foot-buttons">
      <Button
        size="sm"
        variant={change ? 'ghost' : 'secondary'}
        loading={busyAction === 'dismiss'}
        disabled={busyAction !== null && busyAction !== 'dismiss'}
        onclick={() => finish('dismiss')}
      >
        Dismiss
      </Button>
      {#if change}
        <Button
          size="sm"
          variant="primary"
          loading={busyAction === 'apply'}
          disabled={reply.working || queued !== null || (busyAction !== null && busyAction !== 'apply')}
          onclick={() => finish('apply')}
        >
          Apply to plan
        </Button>
      {/if}
    </div>
  </footer>
</div>

<style>
  .reply-pane {
    display: flex;
    flex-direction: column;
    flex: 0 1 auto;
    min-height: 0;
  }

  .card-body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding: 20px 22px 16px;
  }

  .card-title {
    margin: 0 0 12px;
    color: var(--text-strong);
    font-size: var(--text-lg);
    font-weight: 600;
    letter-spacing: -0.018em;
    line-height: 1.32;
  }

  .quote-block {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 9px 0;
    border-top: 1px solid var(--border-subtle);
    border-bottom: 1px solid var(--border-subtle);
    font-size: var(--text-sm);
    color: var(--text-primary);
  }

  .quote-group {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .quote-source {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 10px;
    font-size: var(--text-xs);
    color: var(--text-muted);
  }

  .quote-heading {
    min-width: 0;
  }

  .view-link {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 2px 4px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-weight: 500;
    cursor: pointer;
  }

  .view-link:hover {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .view-link:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .quote-mark {
    background: var(--quoted-highlight-bg);
    border-radius: 2px;
    text-decoration: underline 1.5px var(--quoted-highlight-underline);
    white-space: pre-wrap;
    word-break: break-word;
  }

  .conversation {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding-top: 16px;
  }

  .msg-user {
    align-self: flex-end;
    max-width: 80%;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 6px;
  }

  .msg-user.queued {
    margin: 12px 0 0 auto;
    width: fit-content;
  }

  .msg-user.queued .user-bubble {
    border-style: dashed;
    color: var(--text-secondary);
  }

  .queued-label {
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .user-bubble {
    padding: 8px 12px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--user-bubble-bg);
    color: var(--text-strong);
    font-size: var(--text-sm);
    line-height: 1.48;
    white-space: pre-wrap;
    word-break: break-word;
  }

  .bubble-quote {
    background: var(--quoted-highlight-bg);
    border-radius: 2px;
  }

  .reply-md {
    font-size: var(--text-sm);
    line-height: 1.56;
    color: var(--text-primary);
  }

  .reply-md :global(p:first-child),
  .reply-md :global(ul:first-child),
  .reply-md :global(ol:first-child) {
    margin-top: 0;
  }

  .reply-md :global(p:last-child),
  .reply-md :global(ul:last-child),
  .reply-md :global(ol:last-child) {
    margin-bottom: 0;
  }

  .working-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding-top: 12px;
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }

  .error-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-top: 12px;
    padding: 8px 12px;
    border: 1px solid var(--danger-border);
    border-radius: var(--radius-md);
    background: var(--danger-soft);
    color: var(--text-primary);
    font-size: var(--text-xs);
  }

  .composer-dock {
    flex: 0 0 auto;
    padding: 8px 22px 12px;
    border-top: 1px solid var(--border-subtle);
  }

  .card-foot {
    flex: 0 0 auto;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 10px 22px;
    border-top: 1px solid var(--border-subtle);
  }

  .status-line {
    flex: 1 1 220px;
    min-width: 0;
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }

  .foot-buttons {
    display: flex;
    gap: 6px;
    margin-left: auto;
  }
</style>
