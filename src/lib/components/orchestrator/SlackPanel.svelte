<script lang="ts">
  import { tick, untrack } from 'svelte';
  import {
    ArrowLeft,
    ArrowUp,
    ChevronDown,
    ChevronUp,
    ExternalLink,
    EyeOff,
    MessageSquare,
    Plus
  } from 'lucide-svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import { formatThreadAge } from '../../orchestratorThreadsHud';
  import {
    decideSlackAddTarget,
    findNewSlackMessages,
    formatSlackDay,
    formatSlackTime,
    isSlackThreadForTask,
    slackAuthorName,
    slackMessagesToAdd,
    slackThreadKindLabel,
    slackThreadName,
    sortSlackThreads,
    totalSlackUnread
  } from '../../slackThreads';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import { slackThreadsStore } from '../../stores/slackThreads.svelte';
  import type { SlackThread } from '../../types';
  import { Button, IconButton, Spinner } from '../ui';

  let {
    overlay,
    bottom,
    nowMs,
    onOpenSettings
  }: {
    /** True when the panel floats over the board instead of sitting beside the card. */
    overlay: boolean;
    /** Distance from the canvas bottom, just above the Threads dock. */
    bottom: number;
    nowMs: number;
    onOpenSettings: () => void;
  } = $props();

  const uid = $props.id();
  const STICK_DISTANCE_PX = 40;

  let panelEl = $state<HTMLElement | null>(null);
  let pillEl = $state<HTMLButtonElement | null>(null);
  let messagesEl = $state<HTMLDivElement | null>(null);
  let replyEl = $state<HTMLTextAreaElement | null>(null);
  let watchEl = $state<HTMLInputElement | null>(null);
  let watchOpen = $state(false);
  let watchLink = $state('');
  let atBottom = $state(true);

  const threads = $derived(slackThreadsStore.threads);
  const open = $derived(slackThreadsStore.isOpen);
  const overlayOpen = $derived(open && overlay);
  const activeCard = $derived(
    orchestratorStore.deckCards.find((c) => c.key === orchestratorStore.activeCardKey) ??
      orchestratorStore.deckCards[0] ??
      null
  );
  const activeTask = $derived(activeCard?.task ?? null);
  const sorted = $derived(sortSlackThreads(threads, activeTask));
  const unread = $derived(totalSlackUnread(threads));
  const thread = $derived(threads.find((t) => t.id === slackThreadsStore.openId) ?? null);
  const threadId = $derived(thread?.id ?? null);
  const conversation = $derived(threadId ? slackThreadsStore.conversations[threadId] : undefined);
  const messages = $derived(conversation?.messages ?? []);
  const fresh = $derived(findNewSlackMessages(messages, slackThreadsStore.dividerTs));
  const ticked = $derived(threadId ? (slackThreadsStore.ticked[threadId] ?? []) : []);
  const toAdd = $derived(
    thread ? slackMessagesToAdd(messages, thread.last_added_ts, ticked) : []
  );
  const addTarget = $derived(
    thread
      ? decideSlackAddTarget({
          thread,
          tasks: orchestratorStore.tasks,
          activeTask,
          activeDecisionId: activeCard?.kind === 'decision' ? activeCard.decision.id : null,
          pendingDecisions: orchestratorStore.pendingDecisions,
          drafts: orchestratorStore.planDrafts,
          planReplies: orchestratorStore.planReplies,
          planReplyView: orchestratorStore.planReplyView,
          artifactsByTask: orchestratorStore.artifactsByTask,
          artifactsByDecision: orchestratorStore.artifactsByDecision,
          loadedPlanText: orchestratorStore.loadedPlanText
        })
      : null
  );
  const draft = $derived(threadId ? (slackThreadsStore.drafts[threadId] ?? '') : '');
  const sending = $derived(Boolean(threadId && slackThreadsStore.sending[threadId]));
  const adding = $derived(Boolean(threadId && slackThreadsStore.adding[threadId]));
  const addedText = $derived(threadId ? slackThreadsStore.added[threadId] : undefined);
  const addError = $derived(threadId ? slackThreadsStore.addErrors[threadId] : undefined);
  const sendError = $derived(threadId ? slackThreadsStore.sendErrors[threadId] : undefined);
  const latestArrival = $derived(messages.findLast((m) => !m.is_self) ?? null);

  let announcedId: string | null = null;
  let announcedTs: string | null = null;
  let announcement = $state('');

  // Only replies that arrive while the conversation is open are read out, not its history.
  $effect(() => {
    const id = threadId;
    const latest = latestArrival;
    if (!conversation?.loaded) return;
    untrack(() => {
      if (id === announcedId && latest && latest.ts !== announcedTs && thread) {
        announcement = `${slackAuthorName(latest, thread)}: ${latest.text || 'Has a file'}`;
      } else if (id !== announcedId) {
        announcement = '';
      }
      announcedId = id;
      announcedTs = latest?.ts ?? null;
    });
  });

  $effect(() => {
    void threadId;
    atBottom = true;
  });

  $effect(() => {
    void messages.length;
    void threadId;
    const el = messagesEl;
    if (!el || !untrack(() => atBottom)) return;
    el.scrollTop = el.scrollHeight;
  });

  $effect(() => {
    const el = messagesEl;
    if (!el) return;
    const observer = new ResizeObserver(() => {
      if (atBottom) el.scrollTop = el.scrollHeight;
    });
    observer.observe(el);
    return () => observer.disconnect();
  });

  $effect(() => {
    void draft;
    const el = replyEl;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 120)}px`;
  });

  $effect(() => {
    if (!overlayOpen) return;
    return untrack(() => registerEscapeLayer('orch-slack-panel', () => void closePanel()));
  });

  function trackScroll() {
    const el = messagesEl;
    if (el) atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < STICK_DISTANCE_PX;
  }

  async function openPanel() {
    slackThreadsStore.show();
    await tick();
    if (replyEl) replyEl.focus();
    else panelEl?.querySelector<HTMLElement>('button')?.focus();
  }

  async function closePanel() {
    slackThreadsStore.close();
    await tick();
    pillEl?.focus();
  }

  async function openThread(id: string) {
    slackThreadsStore.open(id);
    await tick();
    replyEl?.focus();
  }

  async function backToList() {
    const id = threadId;
    slackThreadsStore.back();
    await tick();
    focusRow(id);
  }

  function focusRow(id: string | null) {
    const rows = [...(panelEl?.querySelectorAll<HTMLElement>('[data-slack-row]') ?? [])];
    (rows.find((r) => r.dataset.slackRow === id) ?? rows[0])?.focus();
  }

  async function stopWatching(id: string) {
    await slackThreadsStore.stopWatching(id);
    if (slackThreadsStore.openId === id) return;
    await tick();
    focusRow(null);
  }

  async function toggleWatch() {
    watchOpen = !watchOpen;
    slackThreadsStore.watchError = null;
    if (!watchOpen) return;
    await tick();
    watchEl?.focus();
  }

  async function submitWatch(e: SubmitEvent) {
    e.preventDefault();
    if (!(await slackThreadsStore.watch(watchLink))) return;
    watchLink = '';
    watchOpen = false;
    await tick();
    replyEl?.focus();
  }

  async function send() {
    if (!threadId) return;
    atBottom = true;
    await slackThreadsStore.send(threadId);
  }

  function handleReplyKeydown(e: KeyboardEvent) {
    if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return;
    e.preventDefault();
    void send();
  }

  function rowState(t: SlackThread): string {
    if (t.unread_count > 0) return `${t.unread_count} new`;
    return t.last_reply_at ? '' : 'No reply';
  }

  function age(t: SlackThread): string {
    return formatThreadAge(
      { updated_at: t.last_reply_at ?? t.updated_at, created_at: t.created_at },
      nowMs
    );
  }
</script>

{#snippet collapseButton()}
  <IconButton size="sm" ariaLabel="Collapse Slack" onclick={() => void closePanel()}>
    <ChevronDown size={14} />
  </IconButton>
{/snippet}

{#snippet notice(title: string, action: string, onAction: () => void, loading = false)}
  <div class="slk-msg" role="alert">
    <span>{title}</span>
    <Button size="xs" variant="secondary" {loading} onclick={onAction}>{action}</Button>
  </div>
{/snippet}

{#snippet loadError(error: string, onRetry: () => void, loading = false)}
  {#if store.externalStatus?.slack.error}
    {@render notice(error, 'Settings', onOpenSettings)}
  {:else}
    {@render notice(error, 'Retry', onRetry, loading)}
  {/if}
{/snippet}

{#if open}
  <section
    bind:this={panelEl}
    class="slack-panel"
    class:overlay
    style:bottom={`${bottom}px`}
    aria-label="Slack"
  >
    {#if thread}
      {@const name = slackThreadName(thread)}
      <header class="slk-head">
        <IconButton size="sm" ariaLabel="All Slack threads" onclick={() => void backToList()}>
          <ArrowLeft size={14} />
        </IconButton>
        <div class="slk-who">
          <h2 title={name}>{name}</h2>
          <span class="slk-meta">
            {slackThreadKindLabel(thread.channel_kind)}
            {#if thread.work_key}
              · <span class="slk-key">{thread.work_key}</span>
            {/if}
          </span>
        </div>
        {#if thread.permalink}
          {@const permalink = thread.permalink}
          <IconButton
            size="sm"
            ariaLabel="Open in Slack"
            onclick={() => store.openExternalUrl(permalink)}
          >
            <ExternalLink size={13} />
          </IconButton>
        {/if}
        <IconButton
          size="sm"
          ariaLabel="Stop watching"
          onclick={() => void stopWatching(thread.id)}
        >
          <EyeOff size={13} />
        </IconButton>
        {@render collapseButton()}
      </header>

      {#if slackThreadsStore.stopError}
        <p class="slk-error" role="alert">{slackThreadsStore.stopError}</p>
      {/if}

      <div bind:this={messagesEl} class="slk-messages" onscroll={trackScroll}>
        {#if conversation?.error}
          {@render loadError(conversation.error, () => slackThreadsStore.retry(thread.id))}
        {/if}
        {#if !conversation?.loaded && !conversation?.error}
          <div class="slk-loading"><Spinner size={14} label="Loading messages" /></div>
        {:else if conversation?.loaded && messages.length === 0}
          <p class="slk-empty">No messages</p>
        {/if}
        <ol class="slk-list" class:picking={ticked.length > 0}>
          {#each messages as message, i (message.ts)}
            {@const day = formatSlackDay(message.ts)}
            {@const author = slackAuthorName(message, thread)}
            {@const time = formatSlackTime(message.ts)}
            {#if i === 0 ? day !== formatSlackDay(String(nowMs / 1000)) : day !== formatSlackDay(messages[i - 1].ts)}
              <li class="slk-day">{day}</li>
            {/if}
            {#if message.ts === fresh.firstTs}
              <li class="slk-new">{fresh.count} new</li>
            {/if}
            <li class="slk-message">
              <div class="slk-message-head">
                <b>{author}</b>
                <time>{time}</time>
                <input
                  type="checkbox"
                  class="slk-tick"
                  aria-label={`Select message from ${author} at ${time}`}
                  checked={ticked.includes(message.ts)}
                  onchange={() => slackThreadsStore.toggleTick(thread.id, message.ts)}
                />
              </div>
              {#if message.text}
                <p>{message.text}</p>
              {/if}
              {#if message.has_files}
                <p class="slk-file">Has a file. Open in Slack</p>
              {/if}
            </li>
          {/each}
        </ol>
      </div>
      <div class="slk-sr" aria-live="polite">{announcement}</div>

      <footer class="slk-foot">
        {#if addError}
          <p class="slk-error" role="alert">{addError}</p>
        {/if}
        {#if addTarget && toAdd.length > 0}
          <Button
            size="sm"
            variant="secondary"
            class="slk-add"
            loading={adding}
            disabled={!('done' in addTarget)}
            title={addTarget.kind === 'unavailable' ? addTarget.reason : undefined}
            onclick={() => void slackThreadsStore.add(thread.id, addTarget)}
          >
            {addTarget.label}
          </Button>
          {#if addTarget.kind === 'unavailable'}
            <p class="slk-reason">{addTarget.reason}</p>
          {/if}
        {:else if addedText}
          <p class="slk-added" role="status">
            <span class="slk-added-dot" aria-hidden="true"></span>
            {addedText}
          </p>
        {/if}
        {#if sendError}
          <p class="slk-error" role="alert">{sendError}</p>
        {/if}
        <div class="slk-composer">
          <textarea
            bind:this={replyEl}
            rows="1"
            aria-label={`Reply to ${name}`}
            placeholder={`Reply to ${name}…`}
            readonly={sending}
            bind:value={
              () => draft,
              (value) => {
                slackThreadsStore.drafts[thread.id] = value;
                delete slackThreadsStore.sendErrors[thread.id];
              }
            }
            onkeydown={handleReplyKeydown}
          ></textarea>
          <IconButton
            size="sm"
            variant="surface"
            class="slk-send"
            ariaLabel="Send reply"
            disabled={sending || !draft.trim()}
            aria-busy={sending}
            onclick={() => void send()}
          >
            {#if sending}
              <Spinner size={11} />
            {:else}
              <ArrowUp size={13} />
            {/if}
          </IconButton>
        </div>
      </footer>
    {:else}
      <header class="slk-head slk-head-list">
        <h2>Slack</h2>
        {#if threads.length > 0}
          <span class="slk-count">{threads.length}</span>
        {/if}
        <span class="slk-spacer"></span>
        <IconButton
          size="sm"
          ariaLabel="Watch a Slack thread"
          active={watchOpen}
          aria-expanded={watchOpen}
          onclick={() => void toggleWatch()}
        >
          <Plus size={14} />
        </IconButton>
        {@render collapseButton()}
      </header>

      {#if watchOpen}
        <form class="slk-watch" onsubmit={submitWatch}>
          <input
            bind:this={watchEl}
            bind:value={watchLink}
            type="text"
            aria-label="Slack link"
            placeholder="Paste a Slack link"
            autocomplete="off"
            spellcheck="false"
            aria-invalid={Boolean(slackThreadsStore.watchError)}
            aria-describedby={slackThreadsStore.watchError ? `${uid}-watch-error` : undefined}
          />
          <Button
            type="submit"
            size="sm"
            variant="secondary"
            loading={slackThreadsStore.watching}
            disabled={!watchLink.trim()}
          >
            Watch
          </Button>
        </form>
        {#if slackThreadsStore.watchError}
          <p id={`${uid}-watch-error`} class="slk-error" role="alert">
            {slackThreadsStore.watchError}
          </p>
        {/if}
      {/if}

      <div class="slk-body">
        {#if slackThreadsStore.listError}
          {@render loadError(
            slackThreadsStore.listError,
            () => void slackThreadsStore.load(),
            slackThreadsStore.loading
          )}
        {/if}
        {#if !slackThreadsStore.loaded && !slackThreadsStore.listError}
          <div class="slk-loading"><Spinner size={14} label="Loading Slack threads" /></div>
        {:else if slackThreadsStore.loaded && threads.length === 0}
          <p class="slk-empty">No Slack threads yet</p>
        {/if}
        {#each sorted as t (t.id)}
          {@const status = rowState(t)}
          {@const cardOpen = isSlackThreadForTask(t, activeTask)}
          <button
            type="button"
            class="slk-row"
            class:unread={t.unread_count > 0}
            class:current={cardOpen}
            data-slack-row={t.id}
            onclick={() => void openThread(t.id)}
          >
            <span class="slk-dot" aria-hidden="true"></span>
            <span class="slk-row-text">
              <span class="slk-row-name">{slackThreadName(t)}</span>
              <span class="slk-row-subject">{t.subject}</span>
              {#if t.work_key || cardOpen}
                <span class="slk-meta">
                  {#if t.work_key}<span class="slk-key">{t.work_key}</span>{/if}
                  {#if t.work_key && cardOpen}·{/if}
                  {#if cardOpen}Card open{/if}
                </span>
              {/if}
            </span>
            <span class="slk-row-end">
              {#if status}<span>{status}</span>{/if}
              <span>{age(t)}</span>
            </span>
          </button>
        {/each}
      </div>
    {/if}
  </section>
{:else}
  <button
    bind:this={pillEl}
    type="button"
    class="slack-pill"
    style:bottom={`${bottom}px`}
    aria-expanded="false"
    title="Show Slack"
    onclick={() => void openPanel()}
  >
    <MessageSquare size={11} aria-hidden="true" />
    <span>Slack</span>
    {#if unread > 0}
      <span class="slk-pill-new">{unread} new</span>
    {/if}
    <ChevronUp size={12} aria-hidden="true" />
  </button>
{/if}

<style>
  .slack-panel {
    position: absolute;
    top: 52px;
    right: 16px;
    z-index: 20;
    width: 320px;
    max-width: calc(100% - 32px);
    display: flex;
    flex-direction: column;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-lg);
    background: var(--bg-surface);
    color: var(--text-primary);
    font-size: var(--text-sm);
    overflow: hidden;
    transition: bottom var(--dur-base) var(--ease-out);
  }

  .slack-panel.overlay {
    z-index: 30;
    box-shadow: var(--shadow-pop);
  }

  .slk-head {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    gap: 2px;
    min-height: 44px;
    padding: 6px 8px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .slk-head-list {
    padding-left: 12px;
  }

  .slk-head h2 {
    margin: 0;
    overflow: hidden;
    font-size: var(--text-sm);
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .slk-who {
    flex: 1;
    min-width: 0;
    padding: 0 4px;
  }

  .slk-count {
    margin-left: 5px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
  }

  .slk-spacer {
    flex: 1;
  }

  .slk-meta {
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .slk-key {
    color: var(--accent-text);
  }

  .slk-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 5px;
  }

  .slk-row {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    width: 100%;
    padding: 8px;
    border: none;
    border-radius: var(--radius-md);
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-out);
  }

  .slk-row:hover,
  .slk-row.current {
    background: var(--sidebar-row-hover);
  }

  .slk-dot {
    flex: 0 0 6px;
    height: 6px;
    margin-top: 6px;
    border-radius: 50%;
  }

  .slk-row.unread .slk-dot {
    background: var(--unread-dot);
  }

  .slk-row-text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .slk-row-name,
  .slk-row-subject {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .slk-row-name {
    font-weight: 500;
  }

  .slk-row.unread .slk-row-name {
    font-weight: 600;
  }

  .slk-row-subject {
    color: var(--text-secondary);
    font-size: var(--text-xs);
  }

  .slk-row-end {
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
  }

  .slk-watch {
    flex: 0 0 auto;
    display: flex;
    gap: 6px;
    padding: 8px 10px;
  }

  .slk-watch input {
    flex: 1;
    min-width: 0;
    height: 28px;
    padding: 0 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    color: var(--text-primary);
    font: inherit;
  }

  .slk-messages {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 10px 12px;
  }

  .slk-list {
    display: flex;
    flex-direction: column;
    gap: 11px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .slk-message-head {
    display: flex;
    align-items: baseline;
    gap: 6px;
  }

  .slk-message-head b {
    font-weight: 600;
  }

  .slk-message-head time {
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
  }

  .slk-message p {
    margin: 1px 0 0;
    color: var(--text-primary);
    line-height: 1.45;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
  }

  .slk-message .slk-file {
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .slk-tick {
    align-self: center;
    width: 13px;
    height: 13px;
    margin: 0 0 0 auto;
    accent-color: var(--accent-color);
    cursor: pointer;
    opacity: 0;
  }

  .slk-message:hover .slk-tick,
  .slk-tick:focus-visible,
  .slk-list.picking .slk-tick {
    opacity: 1;
  }

  .slk-day,
  .slk-new {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .slk-day {
    justify-content: center;
  }

  .slk-new {
    color: var(--accent-text);
  }

  .slk-new::before,
  .slk-new::after {
    content: '';
    flex: 1;
    height: 1px;
    background: var(--accent-border);
  }

  .slk-foot {
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 8px 10px 10px;
    border-top: 1px solid var(--border-subtle);
  }

  .slk-foot :global(.slk-add) {
    width: 100%;
    justify-content: center;
  }

  .slk-added {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0 2px;
    color: var(--text-secondary);
  }

  .slk-added-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--success);
  }

  .slk-reason {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
    text-align: center;
  }

  .slk-composer {
    display: flex;
    align-items: flex-end;
    gap: 6px;
    padding: 5px 5px 5px 11px;
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
  }

  .slk-composer:focus-within {
    border-color: var(--border-strong);
  }

  .slk-composer textarea {
    flex: 1;
    min-width: 0;
    max-height: 120px;
    padding: 4px 0;
    border: none;
    outline: none;
    resize: none;
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    line-height: 1.4;
  }

  .slk-watch input::placeholder,
  .slk-composer textarea::placeholder {
    color: var(--text-muted);
    opacity: 1;
  }

  .slk-foot :global(.slk-send) {
    border-radius: 50%;
  }

  .slk-error {
    margin: 0;
    color: var(--danger);
    font-size: var(--text-xs);
    overflow-wrap: anywhere;
  }

  .slack-panel > .slk-error {
    padding: 6px 12px;
  }

  .slk-msg {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 8px;
    padding: 8px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    color: var(--text-secondary);
    font-size: var(--text-xs);
  }

  .slk-loading {
    display: flex;
    justify-content: center;
    padding: 12px;
    color: var(--text-muted);
  }

  .slk-empty {
    margin: 0;
    padding: 12px;
    color: var(--text-muted);
    text-align: center;
  }

  .slk-sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  .slack-pill {
    position: absolute;
    right: 16px;
    z-index: 20;
    display: inline-flex;
    align-items: center;
    gap: 7px;
    height: 28px;
    padding: 0 9px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out),
      bottom var(--dur-base) var(--ease-out);
  }

  .slack-pill:hover {
    background: var(--sidebar-row-hover);
    color: var(--text-primary);
  }

  .slk-pill-new {
    color: var(--accent-text);
  }

  .slk-row:focus-visible,
  .slk-tick:focus-visible,
  .slk-watch input:focus-visible,
  .slack-pill:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  @media (hover: none) {
    .slk-tick {
      opacity: 1;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .slack-panel,
    .slack-pill,
    .slk-row {
      transition: none;
    }
  }
</style>
