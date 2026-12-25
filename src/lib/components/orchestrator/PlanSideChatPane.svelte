<script lang="ts">
  import { onDestroy, tick, untrack } from 'svelte';
  import { ArrowLeft, ArrowUpRight, Redo2, Undo2, X } from 'lucide-svelte';
  import { api } from '../../api';
  import { registerEscapeLayer } from '../../escapeStack';
  import { stripStatusRefs } from '../../markdown';
  import { formatTaskModelLabel } from '../../models';
  import {
    activeEditCount,
    groupEditsByMessage,
    hasUnmergedEdits
  } from '../../orchestratorPlanSideChats';
  import {
    createStickToBottomController,
    type StickToBottomController,
    type StickToBottomParams
  } from '../../stickToBottom';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type {
    OrchPlanSideChat,
    OrchPlanSideChatEdit,
    ToolCallRecord
  } from '../../types';
  import IssueLinkedText from '../IssueLinkedText.svelte';
  import MessageAttachments from '../message/MessageAttachments.svelte';
  import MessageMarkdown from '../message/MessageMarkdown.svelte';
  import UserMessageBubble from '../message/UserMessageBubble.svelte';
  import { Button, IconButton, Spinner } from '../ui';
  import OrchestratorFollowupInput from './OrchestratorFollowupInput.svelte';

  interface Props {
    tabs: readonly OrchPlanSideChat[];
    sideChat: OrchPlanSideChat;
    taskModel?: string | null;
    onSelectTab: (chatId: string) => void;
    onClose: () => void;
    onJumpToHighlight: () => void;
    onLiveEdit?: (edit: OrchPlanSideChatEdit, sideChat: OrchPlanSideChat) => void;
    onMerged?: (sideChat: OrchPlanSideChat) => void;
  }

  let {
    tabs,
    sideChat,
    taskModel = null,
    onSelectTab,
    onClose,
    onJumpToHighlight,
    onLiveEdit,
    onMerged
  }: Props = $props();

  const STARTER_PROMPTS = [
    'Explain the trade-offs of this part',
    'Refine this section in the plan'
  ];

  let draft = $state('');
  let hasFollowupExtras = $state(false);
  let followupUploading = $state(false);
  let quoteExpanded = $state(false);
  let busyAction = $state<'merge' | 'discard' | 'model' | null>(null);
  let busyEditId = $state<string | null>(null);

  let streaming = $state(false);
  let streamingContent = $state('');
  let streamingThought = $state('');
  let streamingToolCalls = $state<ToolCallRecord[]>([]);
  let streamingEdits = $state<OrchPlanSideChatEdit[]>([]);
  let streamError = $state<string | null>(null);
  let activeAbort: AbortController | null = null;

  let messagesEl = $state<HTMLDivElement | null>(null);
  let messagesInnerEl = $state<HTMLDivElement | null>(null);
  let stick: StickToBottomController | null = null;
  let followupInputRef = $state<ReturnType<typeof OrchestratorFollowupInput> | undefined>();
  let tabsEl = $state<HTMLDivElement | null>(null);

  const draftKey = $derived(`orch-plan-side-chat:${sideChat.id}`);
  const inputId = $derived(`orch-plan-side-chat-input-${sideChat.id}`);
  const isOpen = $derived(sideChat.status === 'open');
  const isMerged = $derived(sideChat.status === 'merged');
  const openActiveEdits = $derived(activeEditCount(sideChat));
  const groupedEdits = $derived(groupEditsByMessage(sideChat));
  const isLongQuote = $derived(
    sideChat.highlight_text.length > 180 || sideChat.highlight_text.includes('\n')
  );
  const taskModelLabel = $derived(
    taskModel ? formatTaskModelLabel(taskModel, store.providerModels) : 'Default'
  );
  const fastModelLabel = $derived(
    store.settings.orchestration_sub_model
      ? formatTaskModelLabel(store.settings.orchestration_sub_model, store.providerModels)
      : 'Sub model'
  );
  const renderedMessages = $derived(
    sideChat.messages.map((msg) => ({
      msg,
      edits: groupedEdits.byMessageId[msg.id] ?? []
    }))
  );
  const unlinkedEdits = $derived.by(() => {
    const base = groupedEdits.unlinked;
    if (streamingEdits.length === 0) return base;
    const seen = new Set(base.map((edit) => edit.id));
    return [...base, ...streamingEdits.filter((edit) => !seen.has(edit.id))];
  });
  const latestToolLabel = $derived.by(() => {
    if (streamingEdits.length > 0 && !streamingContent.trim()) {
      return 'Live editing plan…';
    }
    const last = streamingToolCalls[streamingToolCalls.length - 1];
    if (last?.title?.trim()) return last.title.trim();
    if (streamingThought.trim()) return streamingThought.trim().slice(0, 100);
    return 'Thinking…';
  });
  const canSend = $derived(
    isOpen &&
      (draft.trim().length > 0 || hasFollowupExtras) &&
      !streaming &&
      !followupUploading &&
      busyAction === null
  );
  const showFooter = $derived(isMerged || (isOpen && openActiveEdits > 0));

  function stickParams(): StickToBottomParams {
    return { contentEl: messagesInnerEl };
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
    untrack(() => stick?.update(stickParams()));
  });

  $effect(() => {
    const hasContent = sideChat.messages.length > 0 || streaming;
    void sideChat.messages.length;
    void streamingContent;
    void streamingEdits.length;
    void streaming;
    if (!hasContent) return;
    void tick().then(() => stick?.pin());
  });

  $effect(() => {
    const activeId = sideChat.id;
    requestAnimationFrame(() => {
      tabsEl
        ?.querySelector<HTMLElement>(`[data-side-chat-tab="${activeId}"]`)
        ?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    });
  });

  $effect(() => {
    return registerEscapeLayer(`orch-plan-side-chat-${sideChat.decision_id}`, () => {
      if (streaming) {
        abortStream();
        return false;
      }
      onClose();
    });
  });

  let lastChatId: string | null = null;
  $effect(() => {
    const id = sideChat.id;
    if (id === lastChatId) return;
    lastChatId = id;
    untrack(() => {
      abortStream();
      streamError = null;
      quoteExpanded = false;
      busyAction = null;
      busyEditId = null;
      requestAnimationFrame(() => {
        if (isOpen) followupInputRef?.focus();
      });
    });
  });

  onDestroy(() => {
    abortStream();
  });

  function abortStream() {
    if (activeAbort) {
      activeAbort.abort();
      activeAbort = null;
    }
    streaming = false;
    streamingContent = '';
    streamingThought = '';
    streamingToolCalls = [];
    streamingEdits = [];
  }

  function upsertToolCall(list: ToolCallRecord[], incoming: ToolCallRecord): ToolCallRecord[] {
    const idx = list.findIndex((tc) => tc.id === incoming.id);
    if (idx >= 0) {
      const next = list.slice();
      next[idx] = { ...next[idx], ...incoming };
      return next;
    }
    return [...list, incoming];
  }

  function applyStarter(prompt: string) {
    draft = prompt;
    requestAnimationFrame(() => followupInputRef?.focus());
  }

  export function focus() {
    followupInputRef?.focus();
  }

  async function handleModelChange(e: Event) {
    const target = e.currentTarget as HTMLSelectElement;
    const nextOverride = target.value || null;
    if (busyAction || !isOpen) return;
    busyAction = 'model';
    try {
      await orchestratorStore.updatePlanSideChatModel(
        sideChat.decision_id,
        sideChat.id,
        nextOverride
      );
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to switch model', {
        autoFix: false
      });
    } finally {
      busyAction = null;
    }
  }

  async function toggleEditUndo(edit: OrchPlanSideChatEdit) {
    if (busyEditId || !isOpen) return;
    busyEditId = edit.id;
    try {
      await orchestratorStore.undoPlanSideChatEdit(
        sideChat.decision_id,
        sideChat.id,
        edit.id,
        !edit.undone
      );
    } catch (err: unknown) {
      store.showErrorToast(
        err instanceof Error ? err.message : edit.undone ? 'Failed to redo edit' : 'Failed to undo edit',
        { autoFix: false }
      );
    } finally {
      busyEditId = null;
    }
  }

  async function mergeTab() {
    if (busyAction || !isOpen) return;
    busyAction = 'merge';
    try {
      const merged = await orchestratorStore.mergePlanSideChat(sideChat.decision_id, sideChat.id);
      store.showToast('Merged side-chat edits into plan', { variant: 'success' });
      onMerged?.(merged);
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to merge edits', {
        autoFix: false
      });
    } finally {
      busyAction = null;
    }
  }

  async function discardTab() {
    if (busyAction || !isOpen) return;
    busyAction = 'discard';
    try {
      await orchestratorStore.discardPlanSideChat(sideChat.decision_id, sideChat.id);
      store.showToast('Side chat discarded');
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to discard side chat', {
        autoFix: false
      });
    } finally {
      busyAction = null;
    }
  }

  async function submitMessage() {
    if (!canSend) return;
    const payload = followupInputRef?.getPayload() ?? {
      text: draft.trim(),
      attachments: [],
      hasExtras: false,
      uploading: false
    };
    const text = payload.text.trim();
    if (!text && payload.attachments.length === 0) return;

    const targetDecisionId = sideChat.decision_id;
    const targetChatId = sideChat.id;
    const modelOverride = sideChat.model_override;
    const currentSnapshot = sideChat;

    abortStream();
    const controller = new AbortController();
    activeAbort = controller;
    streaming = true;
    streamingContent = '';
    streamingThought = '';
    streamingToolCalls = [];
    streamingEdits = [];
    streamError = null;

    const prevDraft = draft;
    draft = '';
    followupInputRef?.clearExtras();

    let sawUserEvent = false;
    let sawDoneOrError = false;

    try {
      await api.streamOrchestratorPlanSideChat(
        targetDecisionId,
        targetChatId,
        {
          content: text,
          attachments: payload.attachments,
          model_override: modelOverride
        },
        {
          onUserMessage: (userMsg) => {
            sawUserEvent = true;
            const existing =
              orchestratorStore.planSideChats.find((c) => c.id === targetChatId) ?? currentSnapshot;
            if (!existing.messages.some((m) => m.id === userMsg.id)) {
              orchestratorStore.upsertPlanSideChat({
                ...existing,
                messages: [...existing.messages, userMsg]
              });
            }
          },
          onDelta: (chunk) => {
            streamingContent += chunk;
          },
          onThought: (thought) => {
            streamingThought = thought;
          },
          onToolCall: (tc) => {
            streamingToolCalls = upsertToolCall(streamingToolCalls, tc);
          },
          onLiveEdit: (edit, updatedSideChat) => {
            orchestratorStore.upsertPlanSideChat(updatedSideChat);
            if (!streamingEdits.some((e) => e.id === edit.id)) {
              streamingEdits = [...streamingEdits, edit];
            }
            onLiveEdit?.(edit, updatedSideChat);
          },
          onDone: (assistantMsg, updatedSideChat) => {
            sawDoneOrError = true;
            if (updatedSideChat) {
              orchestratorStore.upsertPlanSideChat(updatedSideChat);
            } else if (assistantMsg) {
              const existing =
                orchestratorStore.planSideChats.find((c) => c.id === targetChatId) ??
                currentSnapshot;
              if (!existing.messages.some((m) => m.id === assistantMsg.id)) {
                orchestratorStore.upsertPlanSideChat({
                  ...existing,
                  messages: [...existing.messages, assistantMsg]
                });
              }
            }
          },
          onError: (err) => {
            sawDoneOrError = true;
            streamError = err;
          }
        },
        controller.signal
      );

      if (!sawDoneOrError && !controller.signal.aborted && streamingContent.trim()) {
        await orchestratorStore.loadPlanSideChats(targetDecisionId).catch(() => null);
      }
    } catch (e: unknown) {
      if (e instanceof Error && e.name === 'AbortError') {
        return;
      }
      const msg = e instanceof Error ? e.message : 'Side chat request failed';
      streamError = msg;
      if (!sawUserEvent) {
        draft = prevDraft;
      }
      store.showErrorToast(msg, { autoFix: false });
    } finally {
      if (activeAbort === controller) {
        activeAbort = null;
        streaming = false;
        streamingContent = '';
        streamingThought = '';
        streamingToolCalls = [];
        streamingEdits = [];
      }
    }
  }
</script>

{#snippet editReceipt(edit: OrchPlanSideChatEdit)}
  <div class="edit-receipt" class:undone={edit.undone}>
    <span class="edit-dot" class:undone={edit.undone} aria-hidden="true"></span>
    <span class="edit-summary selectable">{edit.summary}</span>
    {#if isOpen}
      <Button
        size="xs"
        variant="ghost"
        disabled={busyEditId === edit.id || busyAction !== null}
        onclick={() => void toggleEditUndo(edit)}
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

<section class="side-chat-pane" aria-label={`Side chat: ${sideChat.title}`}>
  <header class="sc-topbar">
    <IconButton
      class="sc-back-btn"
      size="sm"
      variant="ghost"
      ariaLabel="Back to plan"
      title="Back to plan"
      onclick={onClose}
    >
      <ArrowLeft size={14} aria-hidden="true" />
    </IconButton>

    <div bind:this={tabsEl} class="sc-tabs" role="tablist" aria-label="Plan side chats">
      {#each tabs as tab (tab.id)}
        {@const active = tab.id === sideChat.id}
        {@const dirty = hasUnmergedEdits(tab)}
        <button
          type="button"
          role="tab"
          aria-selected={active}
          data-side-chat-tab={tab.id}
          class="sc-tab"
          class:active
          title={stripStatusRefs(tab.highlight_text)}
          onclick={() => onSelectTab(tab.id)}
        >
          {#if dirty}
            <span class="tab-dot amber" aria-hidden="true"></span>
          {:else if tab.status === 'merged'}
            <span class="tab-dot green" aria-hidden="true"></span>
          {/if}
          <span class="tab-title">{stripStatusRefs(tab.title)}</span>
        </button>
      {/each}
    </div>

    <div class="sc-controls">
      <select
        class="sc-model-select"
        aria-label="Side chat model"
        title={`Model: ${
          sideChat.model_override === 'fast'
            ? `Fast (${fastModelLabel})`
            : `Task default (${taskModelLabel})`
        }`}
        value={sideChat.model_override ?? ''}
        disabled={!isOpen || streaming || busyAction === 'model'}
        onchange={handleModelChange}
      >
        <option value="">Default</option>
        <option value="fast">Fast</option>
      </select>

      <IconButton
        size="sm"
        variant="ghost"
        ariaLabel="Close side chat"
        title="Close side chat (Esc)"
        onclick={onClose}
      >
        <X size={14} aria-hidden="true" />
      </IconButton>
    </div>
  </header>

  <div class="quote-block">
    <div class="quote-source">
      <span class="quote-heading">
        <IssueLinkedText text={sideChat.section_heading ?? 'Plan'} />
      </span>
      <button
        type="button"
        class="view-link"
        aria-label={`View ${stripStatusRefs(sideChat.section_heading ?? 'highlighted passage')} in plan`}
        onclick={onJumpToHighlight}
      >
        <span>View in plan</span>
        <ArrowUpRight size={11} aria-hidden="true" />
      </button>
    </div>
    <div class="quote-text-wrap" class:clamped={isLongQuote && !quoteExpanded}>
      <span class="quote-mark selectable">“{sideChat.highlight_text}”</span>
    </div>
    {#if isLongQuote}
      <button
        type="button"
        class="quote-expand-btn"
        onclick={() => (quoteExpanded = !quoteExpanded)}
      >
        {quoteExpanded ? 'Show less' : 'Show more'}
      </button>
    {/if}
  </div>

  {#if sideChat.conflict_note}
    <div class="conflict-strip" role="alert">
      <span class="selectable">{sideChat.conflict_note}</span>
    </div>
  {/if}

  <div bind:this={messagesEl} class="sc-messages">
    <div bind:this={messagesInnerEl} class="sc-messages-inner">
      {#if sideChat.messages.length === 0 && !streaming}
        <div class="sc-empty">
          <p class="sc-empty-title">Ask about this passage or refine it live</p>
          <p class="sc-empty-desc">
            Edits stay on this side-chat branch until you merge them into the plan.
          </p>
          {#if isOpen}
            <div class="sc-starters">
              {#each STARTER_PROMPTS as prompt (prompt)}
                <button
                  type="button"
                  class="sc-starter-chip"
                  onclick={() => applyStarter(prompt)}
                >
                  {prompt}
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {:else}
        {#each renderedMessages as entry (entry.msg.id)}
          {#if entry.msg.role === 'user'}
            <article class="msg-user" aria-label="Your message">
              {#if entry.msg.attachments && entry.msg.attachments.length > 0}
                <MessageAttachments attachments={entry.msg.attachments} />
              {/if}
              {#if entry.msg.content}
                <UserMessageBubble content={entry.msg.content} />
              {/if}
            </article>
          {:else}
            <article class="msg-assistant" aria-label="Side chat reply">
              {#if entry.msg.content}
                <MessageMarkdown content={entry.msg.content} messageId={entry.msg.id} />
              {/if}
              {#if entry.edits.length > 0}
                <div class="edit-list">
                  {#each entry.edits as edit (edit.id)}
                    {@render editReceipt(edit)}
                  {/each}
                </div>
              {/if}
            </article>
          {/if}
        {/each}

        {#if streaming && streamingContent}
          <article class="msg-assistant" aria-label="Streaming reply">
            <MessageMarkdown content={streamingContent} streaming messageId={`${sideChat.id}:live`} />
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

  {#if isOpen}
    <div class="sc-composer">
      <OrchestratorFollowupInput
        bind:this={followupInputRef}
        id={inputId}
        {draftKey}
        bind:value={draft}
        ariaLabel={`Side chat message for ${stripStatusRefs(sideChat.title)}`}
        placeholder="Ask a question or edit this section…"
        disabled={busyAction !== null}
        busy={false}
        sendDisabled={streaming}
        sendLabel="Send"
        onStop={streaming ? abortStream : undefined}
        onExtrasChange={({ hasExtras, uploading }) => {
          hasFollowupExtras = hasExtras;
          followupUploading = uploading;
        }}
        onSubmit={() => void submitMessage()}
      />
    </div>
  {/if}

  {#if showFooter}
    <footer class="sc-footer">
      {#if isMerged}
        <span class="sc-merged-label">
          <span class="tab-dot green" aria-hidden="true"></span>
          Merged into plan
        </span>
        <Button size="sm" variant="secondary" onclick={onClose}>Close tab</Button>
      {:else}
        <span class="sc-branch-label">
          {openActiveEdits} live {openActiveEdits === 1 ? 'edit' : 'edits'} on this tab
        </span>
        <div class="sc-footer-actions">
          <Button
            size="sm"
            variant="ghost"
            loading={busyAction === 'discard'}
            disabled={streaming || busyAction !== null}
            onclick={() => void discardTab()}
          >
            Discard
          </Button>
          <Button
            size="sm"
            variant="primary"
            loading={busyAction === 'merge'}
            disabled={streaming || busyAction !== null}
            onclick={() => void mergeTab()}
          >
            Merge into plan
          </Button>
        </div>
      {/if}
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
  .view-link:focus-visible,
  .quote-expand-btn:focus-visible,
  .sc-starter-chip:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .quote-block {
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 18px;
    background: color-mix(in srgb, var(--text-primary) 2%, transparent);
    border-bottom: 1px solid var(--border-subtle);
    color: var(--text-primary);
  }

  .quote-source {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
    font-size: var(--text-xs);
    color: var(--text-muted);
  }

  .quote-heading {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-secondary);
    font-weight: 500;
  }

  .view-link {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 6px;
    margin: -3px -6px -3px 0;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .view-link:hover {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .quote-text-wrap {
    font-size: var(--text-sm);
    line-height: 1.5;
  }

  .quote-text-wrap.clamped {
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .quote-mark {
    background: var(--quoted-highlight-bg);
    border-radius: 2px;
    text-decoration: underline 1.5px var(--quoted-highlight-underline);
    white-space: pre-wrap;
    word-break: break-word;
  }

  .quote-expand-btn {
    align-self: flex-start;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition: color var(--dur-fast) var(--ease-out);
  }

  .quote-expand-btn:hover {
    color: var(--text-strong);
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

  .sc-branch-label,
  .sc-merged-label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }

  .sc-footer-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  @container (max-width: 780px) {
    .sc-topbar :global(.sc-back-btn) {
      display: inline-flex;
    }
  }
</style>
