<script lang="ts">
  import type { Snippet } from 'svelte';
  import { tick, untrack } from 'svelte';
  import { ArrowLeft, Crosshair, Plus, Quote, Redo2, Undo2, X } from 'lucide-svelte';
  import { stripStatusRefs } from '../../markdown';
  import { formatQuoteChipLabel } from '../../orchestratorArtifactSideChats';
  import {
    createStickToBottomController,
    type StickToBottomController,
    type StickToBottomParams
  } from '../../stickToBottom';
  import type { Attachment, OrchSideChatQuote } from '../../types';
  import MessageAttachments from '../message/MessageAttachments.svelte';
  import MessageMarkdown from '../message/MessageMarkdown.svelte';
  import UserMessageBubble from '../message/UserMessageBubble.svelte';
  import { Button, IconButton, Spinner } from '../ui';
  import OrchestratorFollowupInput from './OrchestratorFollowupInput.svelte';

  export interface SideChatTabItem {
    id: string;
    title: string;
    tooltip: string;
    streaming?: boolean;
    dot?: 'amber' | 'green' | null;
  }

  export interface SideChatEditItem {
    id: string;
    summary: string;
    undone: boolean;
  }

  export interface SideChatMessageItem {
    id: string;
    role: 'user' | 'assistant';
    content: string;
    attachments?: Attachment[];
    quotes?: OrchSideChatQuote[];
    edits: SideChatEditItem[];
  }

  interface Props {
    ariaLabel: string;
    backLabel: string;
    tablistLabel: string;
    tabs: readonly SideChatTabItem[];
    activeTabId: string;
    onSelectTab: (chatId: string) => void;
    onNewTab?: () => void;
    newTabLabel?: string;
    closeLabel?: string;
    onClose: () => void;
    modelValue: string;
    modelDisabled: boolean;
    taskModelLabel: string;
    fastModelLabel: string;
    onModelChange: (modelOverride: string | null) => void;
    anchor?: Snippet;
    conflictNote?: string | null;
    emptyTitle: string;
    emptyDesc: string;
    starters: readonly string[];
    showStarters: boolean;
    onSelectStarter: (prompt: string) => void;
    messages: readonly SideChatMessageItem[];
    unlinkedEdits: readonly SideChatEditItem[];
    canUndoEdits: boolean;
    busyEditId: string | null;
    undoDisabled: boolean;
    onToggleEditUndo: (editId: string) => void;
    streaming: boolean;
    streamingContent: string;
    latestToolLabel: string;
    onStop: () => void;
    streamError: string | null;
    showComposer: boolean;
    composerAbove?: Snippet;
    draft: string;
    onDraftChange: (next: string) => void;
    inputId: string;
    draftKey: string;
    composerAriaLabel: string;
    composerPlaceholder: string;
    composerDisabled: boolean;
    hasExternalExtras?: boolean;
    onExtrasChange: (info: { hasExtras: boolean; uploading: boolean }) => void;
    onSubmit: () => void;
    footer?: Snippet;
  }

  let {
    ariaLabel,
    backLabel,
    tablistLabel,
    tabs,
    activeTabId,
    onSelectTab,
    onNewTab,
    newTabLabel = 'New side chat tab',
    closeLabel = 'Close side chat',
    onClose,
    modelValue,
    modelDisabled,
    taskModelLabel,
    fastModelLabel,
    onModelChange,
    anchor,
    conflictNote = null,
    emptyTitle,
    emptyDesc,
    starters,
    showStarters,
    onSelectStarter,
    messages,
    unlinkedEdits,
    canUndoEdits,
    busyEditId,
    undoDisabled,
    onToggleEditUndo,
    streaming,
    streamingContent,
    latestToolLabel,
    onStop,
    streamError,
    showComposer,
    composerAbove,
    draft,
    onDraftChange,
    inputId,
    draftKey,
    composerAriaLabel,
    composerPlaceholder,
    composerDisabled,
    hasExternalExtras = false,
    onExtrasChange,
    onSubmit,
    footer
  }: Props = $props();

  let messagesEl = $state<HTMLDivElement | null>(null);
  let messagesInnerEl = $state<HTMLDivElement | null>(null);
  let stick: StickToBottomController | null = null;
  let followupInputRef = $state<ReturnType<typeof OrchestratorFollowupInput> | undefined>();
  let tabsEl = $state<HTMLDivElement | null>(null);

  const modelTitle = $derived(
    `Model: ${
      modelValue === 'fast'
        ? `Fast (${fastModelLabel})`
        : `Task default (${taskModelLabel})`
    }`
  );

  let lastScrollTabId: string | null = null;
  let lastUserMessageId: string | null = null;

  function latestUserMessageId(list: readonly SideChatMessageItem[]): string | null {
    for (let i = list.length - 1; i >= 0; i--) {
      if (list[i].role === 'user') return list[i].id;
    }
    return null;
  }

  function stickParams(): StickToBottomParams {
    return { key: activeTabId, contentEl: messagesInnerEl };
  }

  $effect(() => {
    const el = messagesEl;
    if (!el) return;
    const controller = untrack(() => createStickToBottomController(el, stickParams()));
    stick = controller;
    return () => {
      controller.destroy();
      if (stick === controller) stick = null;
    };
  });

  $effect(() => {
    void messagesInnerEl;
    void activeTabId;
    untrack(() => stick?.update(stickParams()));
  });

  $effect(() => {
    const tabId = activeTabId;
    const msgs = messages;
    const nextUserId = latestUserMessageId(msgs);
    const hasContent = msgs.length > 0 || streaming;
    void streamingContent;
    void unlinkedEdits.length;
    void streaming;

    if (tabId !== lastScrollTabId) {
      lastScrollTabId = tabId;
      lastUserMessageId = nextUserId;
      untrack(() => {
        stick?.update(stickParams());
        void tick().then(() => {
          if (tabId === activeTabId) stick?.restoreOrPin(tabId);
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
          if (tabId === activeTabId) stick?.pin({ smooth: false });
        });
      });
      return;
    }

    if (!hasContent) return;
    untrack(() => {
      void tick().then(() => {
        if (tabId === activeTabId) stick?.notifyContentChanged();
      });
    });
  });

  $effect(() => {
    const id = activeTabId;
    requestAnimationFrame(() => {
      tabsEl
        ?.querySelector<HTMLElement>(`[data-side-chat-tab="${id}"]`)
        ?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    });
  });

  function quoteTooltip(quote: OrchSideChatQuote): string {
    if (quote.kind === 'element') {
      return [quote.selector, quote.html_snippet].filter(Boolean).join(' · ') || quote.label;
    }
    return quote.text ?? quote.label;
  }

  function handleSelectModel(e: Event) {
    const target = e.currentTarget as HTMLSelectElement;
    onModelChange(target.value || null);
  }

  export function focus() {
    followupInputRef?.focus();
  }

  export function insertQuote(quotedText: string, sourceLabel?: string | null) {
    followupInputRef?.insertQuote(quotedText, sourceLabel);
  }

  export function getPayload() {
    return (
      followupInputRef?.getPayload() ?? {
        text: draft.trim(),
        attachments: [],
        hasExtras: false,
        uploading: false
      }
    );
  }

  export function clearExtras() {
    followupInputRef?.clearExtras();
  }
</script>

{#snippet editReceipt(edit: SideChatEditItem)}
  <div class="edit-receipt" class:undone={edit.undone}>
    <span class="edit-dot" class:undone={edit.undone} aria-hidden="true"></span>
    <span class="edit-summary selectable">{edit.summary}</span>
    {#if canUndoEdits}
      <Button
        size="xs"
        variant="ghost"
        disabled={busyEditId === edit.id || undoDisabled}
        onclick={() => onToggleEditUndo(edit.id)}
        aria-label={`${edit.undone ? 'Redo' : 'Undo'} edit: ${edit.summary}`}
      >
        {#if edit.undone}
          <Redo2 size={11} aria-hidden="true" />
          <span>Redo</span>
        {:else}
          <Undo2 size={11} aria-hidden="true" />
          <span>Undo</span>
        {/if}
      </Button>
    {/if}
  </div>
{/snippet}

<section class="side-chat-pane" aria-label={ariaLabel}>
  <header class="sc-topbar">
    <IconButton
      class="sc-back-btn"
      size="sm"
      variant="ghost"
      ariaLabel={backLabel}
      title={backLabel}
      onclick={onClose}
    >
      <ArrowLeft size={14} aria-hidden="true" />
    </IconButton>

    <div bind:this={tabsEl} class="sc-tabs" role="tablist" aria-label={tablistLabel}>
      {#each tabs as tab (tab.id)}
        {@const active = tab.id === activeTabId}
        <button
          type="button"
          role="tab"
          aria-selected={active}
          data-side-chat-tab={tab.id}
          class="sc-tab"
          class:active
          title={stripStatusRefs(tab.tooltip)}
          onclick={() => onSelectTab(tab.id)}
        >
          {#if tab.streaming}
            <Spinner size={9} />
          {:else if tab.dot === 'amber'}
            <span class="tab-dot amber" aria-hidden="true"></span>
          {:else if tab.dot === 'green'}
            <span class="tab-dot green" aria-hidden="true"></span>
          {/if}
          <span class="tab-title">{stripStatusRefs(tab.title)}</span>
        </button>
      {/each}

      {#if onNewTab}
        <IconButton
          class="sc-new-tab-btn"
          size="xs"
          variant="ghost"
          ariaLabel={newTabLabel}
          title={newTabLabel}
          onclick={onNewTab}
        >
          <Plus size={13} aria-hidden="true" />
        </IconButton>
      {/if}
    </div>

    <div class="sc-controls">
      <select
        class="sc-model-select"
        aria-label="Side chat model"
        title={modelTitle}
        value={modelValue}
        disabled={modelDisabled}
        onchange={handleSelectModel}
      >
        <option value="">Default</option>
        <option value="fast">Fast</option>
      </select>

      <IconButton
        size="sm"
        variant="ghost"
        ariaLabel={closeLabel}
        title={`${closeLabel} (Esc)`}
        onclick={onClose}
      >
        <X size={14} aria-hidden="true" />
      </IconButton>
    </div>
  </header>

  {#if anchor}
    {@render anchor()}
  {/if}

  {#if conflictNote}
    <div class="conflict-strip" role="alert">
      <span class="selectable">{conflictNote}</span>
    </div>
  {/if}

  <div bind:this={messagesEl} class="sc-messages">
    <div bind:this={messagesInnerEl} class="sc-messages-inner">
      {#if messages.length === 0 && !streaming}
        <div class="sc-empty">
          <p class="sc-empty-title">{emptyTitle}</p>
          <p class="sc-empty-desc">{emptyDesc}</p>
          {#if showStarters && starters.length > 0}
            <div class="sc-starters">
              {#each starters as prompt (prompt)}
                <button
                  type="button"
                  class="sc-starter-chip"
                  onclick={() => onSelectStarter(prompt)}
                >
                  {prompt}
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {:else}
        {#each messages as msg (msg.id)}
          {#if msg.role === 'user'}
            <article class="msg-user" aria-label="Your message">
              {#if msg.quotes && msg.quotes.length > 0}
                <div class="msg-quotes">
                  {#each msg.quotes as quote (quote.id)}
                    <span class="msg-quote-chip" title={quoteTooltip(quote)}>
                      {#if quote.kind === 'element'}
                        <Crosshair size={10} aria-hidden="true" />
                      {:else}
                        <Quote size={10} aria-hidden="true" />
                      {/if}
                      <span class="msg-quote-label">{formatQuoteChipLabel(quote)}</span>
                    </span>
                  {/each}
                </div>
              {/if}
              {#if msg.attachments && msg.attachments.length > 0}
                <MessageAttachments attachments={msg.attachments} />
              {/if}
              {#if msg.content}
                <UserMessageBubble content={msg.content} />
              {/if}
            </article>
          {:else if msg.content.trim() || msg.edits.length > 0}
            <article class="msg-assistant" aria-label="Side chat reply">
              {#if msg.content}
                <MessageMarkdown content={msg.content} messageId={msg.id} />
              {/if}
              {#if msg.edits.length > 0}
                <div class="edit-list">
                  {#each msg.edits as edit (edit.id)}
                    {@render editReceipt(edit)}
                  {/each}
                </div>
              {/if}
            </article>
          {/if}
        {/each}

        {#if streaming && streamingContent}
          <article class="msg-assistant" aria-label="Streaming reply">
            <MessageMarkdown content={streamingContent} streaming messageId={`${activeTabId}:live`} />
          </article>
        {/if}

        {#if unlinkedEdits.length > 0}
          <div class="edit-list">
            {#each unlinkedEdits as edit (edit.id)}
              {@render editReceipt(edit)}
            {/each}
          </div>
        {/if}

        <div aria-live="polite">
          {#if streaming}
            <div class="working-row">
              <Spinner size={12} />
              <span class="working-label">{latestToolLabel}</span>
            </div>
          {/if}
        </div>
      {/if}

      {#if streamError}
        <div class="error-row" role="alert" data-no-autofix>
          <span class="selectable">{streamError}</span>
        </div>
      {/if}
    </div>
  </div>

  {#if showComposer}
    <div class="sc-composer">
      {#if composerAbove}
        {@render composerAbove()}
      {/if}
      <OrchestratorFollowupInput
        bind:this={followupInputRef}
        id={inputId}
        {draftKey}
        bind:value={() => draft, onDraftChange}
        ariaLabel={composerAriaLabel}
        placeholder={composerPlaceholder}
        disabled={composerDisabled}
        busy={false}
        sendDisabled={streaming}
        {hasExternalExtras}
        sendLabel="Send"
        onStop={streaming ? onStop : undefined}
        {onExtrasChange}
        {onSubmit}
      />
    </div>
  {/if}

  {#if footer}
    <footer class="sc-footer">
      {@render footer()}
    </footer>
  {/if}
</section>

<style>
  .side-chat-pane {
    display: flex;
    flex-direction: column;
    flex: 1 1 auto;
    min-width: 0;
    min-height: 0;
    background: var(--bg-surface);
  }

  .sc-topbar {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    min-height: 40px;
    padding: 0 12px 0 18px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .sc-topbar :global(.sc-back-btn) {
    display: none;
    margin-left: -6px;
  }

  .sc-tabs {
    flex: 1 1 auto;
    min-width: 0;
    align-self: stretch;
    display: flex;
    align-items: stretch;
    gap: 10px;
    margin-bottom: -1px;
    overflow-x: auto;
    scrollbar-width: none;
  }

  .sc-tabs::-webkit-scrollbar {
    display: none;
  }

  .sc-tabs :global(.sc-new-tab-btn) {
    align-self: center;
    flex: 0 0 auto;
  }

  .sc-tab {
    flex: 0 0 auto;
    max-width: 156px;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 9px 2px;
    border: none;
    border-bottom: 1.5px solid transparent;
    border-radius: 0;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .sc-tab:hover {
    color: var(--text-primary);
  }

  .sc-tab.active {
    color: var(--text-strong);
    font-weight: 600;
    border-bottom-color: var(--accent-color);
  }

  .tab-title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tab-dot {
    width: 6px;
    height: 6px;
    flex: 0 0 auto;
    border-radius: 50%;
  }

  .tab-dot.amber {
    background: var(--roger-amber);
  }

  .tab-dot.green {
    background: var(--success);
  }

  .sc-controls {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .sc-model-select {
    height: 26px;
    padding: 0 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .sc-model-select:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .sc-model-select:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .sc-tab:focus-visible,
  .sc-model-select:focus-visible,
  .sc-starter-chip:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .conflict-strip {
    flex: 0 0 auto;
    padding: 9px 18px;
    background: var(--warning-soft);
    border-bottom: 1px solid var(--warning-border);
    color: var(--text-primary);
    font-size: var(--text-xs);
    line-height: 1.45;
  }

  .sc-messages {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding: 14px 18px;
  }

  .sc-messages-inner {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 100%;
  }

  .sc-messages-inner:has(.sc-empty) {
    justify-content: safe center;
  }

  .sc-empty {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 0;
  }

  .sc-empty-title {
    margin: 0;
    color: var(--text-strong);
    font-size: var(--text-base);
    font-weight: 600;
    letter-spacing: -0.012em;
  }

  .sc-empty-desc {
    margin: 0;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    line-height: 1.45;
  }

  .sc-starters {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 5px;
    margin-top: 2px;
  }

  .sc-starter-chip {
    padding: 5px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--text-primary) 3%, transparent);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    text-align: left;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .sc-starter-chip:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .msg-user {
    align-self: flex-end;
    max-width: 85%;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 6px;
  }

  .msg-quotes {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 4px;
    max-width: 100%;
  }

  .msg-quote-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    max-width: 240px;
    padding: 2px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    color: var(--text-secondary);
    font-size: 11px;
    line-height: 1.3;
  }

  .msg-quote-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .msg-user :global(.user-bubble) {
    border: 1px solid var(--border-subtle);
    font-size: var(--text-ui);
    line-height: 1.48;
  }

  .msg-assistant {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .msg-assistant :global(.assistant-content) {
    font-size: var(--text-ui);
    line-height: 1.58;
  }

  .edit-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .edit-receipt {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--text-primary) 2.5%, transparent);
    font-size: var(--text-xs);
    color: var(--text-primary);
  }

  .edit-receipt.undone {
    color: var(--text-muted);
  }

  .edit-receipt.undone .edit-summary {
    text-decoration: line-through;
  }

  .edit-dot {
    width: 6px;
    height: 6px;
    flex: 0 0 auto;
    border-radius: 50%;
    background: var(--success);
  }

  .edit-dot.undone {
    background: var(--border-medium);
  }

  .edit-summary {
    flex: 1 1 auto;
    min-width: 0;
    line-height: 1.4;
  }

  .working-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 0;
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }

  .working-label {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .error-row {
    padding: 8px 12px;
    border: 1px solid var(--danger-border);
    border-radius: var(--radius-md);
    background: var(--danger-soft);
    color: var(--text-primary);
    font-size: var(--text-xs);
    line-height: 1.45;
  }

  .sc-composer {
    flex: 0 0 auto;
    padding: 10px 18px 12px;
    border-top: 1px solid var(--border-subtle);
  }

  .sc-footer {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 11px 18px;
    border-top: 1px solid var(--border-subtle);
  }

  @container (max-width: 780px) {
    .sc-topbar :global(.sc-back-btn) {
      display: inline-flex;
    }
  }
</style>
