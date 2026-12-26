<script lang="ts">
  import { onDestroy, tick, untrack } from 'svelte';
  import {
    ArrowLeft,
    ChevronDown,
    ChevronRight,
    CornerDownLeft,
    FileSearch,
    Pencil,
    Square,
    Trash2
  } from 'lucide-svelte';
  import { api } from '../../api';
  import { registerEscapeLayer } from '../../escapeStack';
  import { handleMarkdownClickEvent, renderMarkdown, stripStatusRefs } from '../../markdown';
  import { statusChips } from '../../statusRefMount';
  import {
    parseDecisionChatReply,
    type ParsedDecisionChatReply
  } from '../../orchestratorDecisionChat';
  import {
    createStickToBottomController,
    type StickToBottomController,
    type StickToBottomParams
  } from '../../stickToBottom';
  import { store } from '../../stores/app.svelte';
  import type {
    OrchDecisionChatMessage,
    OrchDecisionOption,
    ToolCallRecord
  } from '../../types';
  import IssueLinkedText from '../IssueLinkedText.svelte';
  import MessageAttachments from '../message/MessageAttachments.svelte';
  import { Button, Spinner } from '../ui';
  import OrchestratorFollowupInput from './OrchestratorFollowupInput.svelte';
  import { useFileThread } from './fileThread';

  interface Props {
    decisionId: string;
    questionId: string;
    scopeLabel: string;
    questionPrompt: string;
    options: readonly OrchDecisionOption[];
    allowCustom: boolean;
    currentOptionId: string | null;
    currentNote: string;
    anchoredSectionHeading?: string | null;
    anchoredSectionBody?: string | null;
    messages: OrchDecisionChatMessage[];
    loading?: boolean;
    onMessagesChange: (next: OrchDecisionChatMessage[]) => void;
    onApplyOutcome: (
      kind: 'smart' | 'custom' | 'note',
      parsed: ParsedDecisionChatReply,
      editedText?: string | null
    ) => void;
    onBack: () => void;
  }

  let {
    decisionId,
    questionId,
    scopeLabel,
    questionPrompt,
    options,
    allowCustom,
    currentOptionId,
    currentNote,
    anchoredSectionHeading = null,
    anchoredSectionBody = null,
    messages,
    loading = false,
    onMessagesChange,
    onApplyOutcome,
    onBack
  }: Props = $props();

  const fileThread = useFileThread();
  const liveRefs = statusChips(fileThread);
  const STARTER_PROMPTS = [
    'Compare the main trade-offs between these options',
    'Verify the relevant details in the codebase read-only',
    'Are there any edge cases I should watch out for?'
  ];

  let draft = $state('');
  let hasFollowupExtras = $state(false);
  let followupUploading = $state(false);
  let contextExpanded = $state(false);
  let confirmClear = $state(false);
  let clearing = $state(false);
  let confirmClearTimer: ReturnType<typeof setTimeout> | null = null;
  let clearConfirmGroupEl = $state<HTMLDivElement | null>(null);

  let streaming = $state(false);
  let streamingContent = $state('');
  let streamingThought = $state('');
  let streamingToolCalls = $state<ToolCallRecord[]>([]);
  let streamError = $state<string | null>(null);
  let activeAbort: AbortController | null = null;

  let editingMsgId = $state<string | null>(null);
  let editDraft = $state('');
  let editTextareaEl = $state<HTMLTextAreaElement | null>(null);

  let messagesEl = $state<HTMLDivElement | null>(null);
  let messagesInnerEl = $state<HTMLDivElement | null>(null);
  let stick: StickToBottomController | null = null;
  let followupInputRef = $state<ReturnType<typeof OrchestratorFollowupInput> | undefined>();

  const draftKey = $derived(`orch-dchat:${decisionId}:${questionId || 'root'}`);
  const inputId = $derived(`orch-dchat-input-${decisionId}-${questionId || 'root'}`);
  const renderedMessages = $derived(
    messages.map((msg) => {
      if (msg.role === 'user') {
        return { msg, parsed: null, html: '' };
      }
      const parsed = parseDecisionChatReply(msg.content, options);
      return {
        msg,
        parsed,
        html: parsed.bodyMarkdown ? renderMarkdown(parsed.bodyMarkdown) : ''
      };
    })
  );
  const streamingParsed = $derived(
    streaming && streamingContent ? parseDecisionChatReply(streamingContent, options) : null
  );
  const streamingHtml = $derived(
    streamingParsed?.bodyMarkdown
      ? renderMarkdown(streamingParsed.bodyMarkdown, { cache: false })
      : ''
  );
  const latestToolLabel = $derived.by(() => {
    const last = streamingToolCalls[streamingToolCalls.length - 1];
    if (last?.title?.trim()) return last.title.trim();
    if (streamingThought.trim()) return streamingThought.trim().slice(0, 120);
    return 'Thinking…';
  });

  const canClear = $derived(messages.length > 0 && !streaming && !clearing);
  const canSend = $derived(
    (draft.trim().length > 0 || hasFollowupExtras) && !streaming && !followupUploading
  );

  const scopeKey = $derived(`orch-dchat:${decisionId}::${questionId}`);
  let lastScrollScopeKey: string | null = null;
  let lastUserMessageId: string | null = null;

  function latestUserMessageId(list: readonly OrchDecisionChatMessage[]): string | null {
    for (let i = list.length - 1; i >= 0; i--) {
      if (list[i].role === 'user') return list[i].id;
    }
    return null;
  }

  function stickParams(): StickToBottomParams {
    return {
      key: scopeKey,
      contentEl: messagesInnerEl
    };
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
    void scopeKey;
    untrack(() => stick?.update(stickParams()));
  });

  $effect(() => {
    const key = scopeKey;
    const msgs = messages;
    const nextUserId = latestUserMessageId(msgs);
    void streamingContent;
    void streaming;

    if (key !== lastScrollScopeKey) {
      lastScrollScopeKey = key;
      lastUserMessageId = nextUserId;
      untrack(() => {
        stick?.update(stickParams());
        void tick().then(() => {
          if (key === scopeKey) stick?.restoreOrPin(key);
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
          if (key === scopeKey) stick?.pin({ smooth: false });
        });
      });
      return;
    }

    untrack(() => {
      void tick().then(() => {
        if (key === scopeKey) stick?.notifyContentChanged();
      });
    });
  });

  // Register LIFO Escape handler: close edit / clear-confirm first, else return to decision view.
  $effect(() => {
    return registerEscapeLayer('orch-decision-chat', () => {
      if (editingMsgId) {
        editingMsgId = null;
        editDraft = '';
        return false;
      }
      if (confirmClear) {
        disarmClearConfirm();
        return false;
      }
      onBack();
    });
  });

  // Reset transient state & abort any in-flight stream when decision or question scope changes.
  let lastScopeToken: string | null = null;
  $effect(() => {
    const token = `${decisionId}::${questionId}`;
    if (token === lastScopeToken) return;
    lastScopeToken = token;
    untrack(() => {
      abortStream();
      editingMsgId = null;
      editDraft = '';
      streamError = null;
      confirmClear = false;
      contextExpanded = false;
      requestAnimationFrame(() => followupInputRef?.focus());
    });
  });

  onDestroy(() => {
    abortStream();
    if (confirmClearTimer) clearTimeout(confirmClearTimer);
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
  }

  function disarmClearConfirm() {
    if (confirmClearTimer) {
      clearTimeout(confirmClearTimer);
      confirmClearTimer = null;
    }
    confirmClear = false;
  }

  function scheduleClearConfirmExpiry() {
    if (confirmClearTimer) clearTimeout(confirmClearTimer);
    confirmClearTimer = setTimeout(() => {
      const focusedInside =
        document.activeElement instanceof Node &&
        clearConfirmGroupEl?.contains(document.activeElement);
      if (focusedInside) {
        scheduleClearConfirmExpiry();
      } else {
        disarmClearConfirm();
      }
    }, 4000);
  }

  function armClearConfirm() {
    confirmClear = true;
    scheduleClearConfirmExpiry();
  }

  function handleClearConfirmFocusOut(e: FocusEvent) {
    const next = e.relatedTarget;
    if (next instanceof Node && clearConfirmGroupEl?.contains(next)) return;
    disarmClearConfirm();
  }

  async function confirmClearHistory() {
    if (clearing || streaming) return;
    clearing = true;
    disarmClearConfirm();
    try {
      await api.clearOrchestratorDecisionChat(decisionId, questionId);
      onMessagesChange([]);
      streamError = null;
      store.showToast('Decision chat cleared');
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to clear decision chat');
    } finally {
      clearing = false;
    }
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

  function toolCallsSummary(toolCalls: readonly ToolCallRecord[]): string {
    const count = toolCalls.length;
    if (count === 0) return '';
    return count === 1 ? 'Checked 1 repo lookup' : `Checked ${count} repo lookups`;
  }

  function targetOutcomeHint(parsed: ParsedDecisionChatReply): string | null {
    if (!parsed.outcome) return null;
    if (parsed.outcome.mode === 'option' && parsed.outcome.optionLabel) {
      return `Maps to: ${stripStatusRefs(parsed.outcome.optionLabel)}`;
    }
    if (parsed.outcome.mode === 'custom') {
      return allowCustom ? 'Maps to: Something else' : 'Maps to: Decision note';
    }
    return 'Maps to: Decision note';
  }

  function openEditOutcome(msgId: string, parsed: ParsedDecisionChatReply) {
    editingMsgId = msgId;
    editDraft = (parsed.outcome?.summary || parsed.fallbackSummary || '').trim();
    requestAnimationFrame(() => {
      editTextareaEl?.focus();
      editTextareaEl?.select();
    });
  }

  function cancelEditOutcome() {
    editingMsgId = null;
    editDraft = '';
  }

  function handleMarkdownClick(e: MouseEvent) {
    handleMarkdownClickEvent(e, {
      onOpenUrl: (url) => store.openExternalUrl(url),
      onOpenFile: (filePath, lineStart, lineEnd) => {
        void store.openDocFile(filePath, lineStart, lineEnd, fileThread());
      },
      onCopyCode: async (code) => {
        try {
          if (window.rogerDesktop?.copyText) {
            await window.rogerDesktop.copyText(code);
          } else {
            await navigator.clipboard.writeText(code);
          }
          store.showToast('Code copied', { variant: 'success' });
          return true;
        } catch {
          store.showErrorToast('Failed to copy code');
          return false;
        }
      }
    });
  }

  function applyStarter(prompt: string) {
    draft = prompt;
    requestAnimationFrame(() => followupInputRef?.focus());
  }

  export function focus() {
    followupInputRef?.focus();
  }

  export function insertQuote(quotedText: string, sourceLabel?: string | null) {
    followupInputRef?.insertQuote(quotedText, sourceLabel ?? scopeLabel);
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

    abortStream();
    const controller = new AbortController();
    activeAbort = controller;
    streaming = true;
    streamingContent = '';
    streamingThought = '';
    streamingToolCalls = [];
    streamError = null;
    disarmClearConfirm();

    const prevDraft = draft;
    draft = '';
    followupInputRef?.clearExtras();

    let nextMessages = [...messages];
    let sawUserEvent = false;
    let sawDoneOrError = false;

    try {
      await api.streamOrchestratorDecisionChat(
        decisionId,
        {
          question_id: questionId,
          content: text,
          attachments: payload.attachments,
          current_option_id: currentOptionId,
          current_note: currentNote.trim() || null,
          anchored_section_heading: anchoredSectionHeading ?? null,
          anchored_section_body: anchoredSectionBody ?? null
        },
        {
          onUserMessage: (userMsg) => {
            sawUserEvent = true;
            if (!nextMessages.some((m) => m.id === userMsg.id)) {
              nextMessages = [...nextMessages, userMsg];
              onMessagesChange(nextMessages);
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
          onDone: (assistantMsg) => {
            sawDoneOrError = true;
            if (assistantMsg && !nextMessages.some((m) => m.id === assistantMsg.id)) {
              nextMessages = [...nextMessages, assistantMsg];
              onMessagesChange(nextMessages);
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
        // Reload persisted list if the stream ended abruptly without emitting `done`.
        const res = await api
          .listOrchestratorDecisionChat(decisionId, questionId)
          .catch(() => null);
        if (res?.messages) onMessagesChange(res.messages);
      }
    } catch (e: unknown) {
      if (e instanceof Error && e.name === 'AbortError') {
        return;
      }
      const msg = e instanceof Error ? e.message : 'Decision chat request failed';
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
      }
    }
  }
</script>

<section class="dchat-pane" aria-label={`Decision chat for ${scopeLabel}`}>
  <div class="dchat-topbar">
    <div class="dchat-topbar-left">
      <button type="button" class="dchat-back-btn" onclick={onBack}>
        <ArrowLeft size={13} aria-hidden="true" />
        <span>Back to decision</span>
      </button>
      <div class="dchat-heading-group">
        <span class="dchat-title">Decision Chat</span>
        <span class="dchat-scope-pill">{scopeLabel} · Read-only</span>
      </div>
    </div>

    <div class="dchat-topbar-right">
      {#if streaming}
        <button
          type="button"
          class="dchat-action-btn"
          onclick={abortStream}
          title="Stop generating"
        >
          <Square size={11} aria-hidden="true" />
          <span>Stop</span>
        </button>
      {:else if confirmClear}
        <div
          bind:this={clearConfirmGroupEl}
          class="dchat-confirm"
          role="group"
          aria-label="Confirm clear decision chat"
          onfocusout={handleClearConfirmFocusOut}
        >
          <button
            type="button"
            class="dchat-confirm-danger"
            disabled={clearing}
            onclick={() => void confirmClearHistory()}
          >
            {clearing ? 'Clearing…' : 'Clear history'}
          </button>
          <button type="button" class="dchat-action-btn" onclick={disarmClearConfirm}>
            Cancel
          </button>
        </div>
      {:else if canClear}
        <button
          type="button"
          class="dchat-clear-btn"
          onclick={armClearConfirm}
          title="Clear this decision chat and reset its context"
        >
          <Trash2 size={12} aria-hidden="true" />
          <span>Clear chat</span>
        </button>
      {/if}
    </div>
  </div>

  <div class="dchat-context">
    <button
      type="button"
      class="dchat-context-toggle"
      aria-expanded={contextExpanded}
      onclick={() => (contextExpanded = !contextExpanded)}
    >
      <span class="dchat-context-left">
        {#if contextExpanded}
          <ChevronDown size={13} class="dchat-chevron" aria-hidden="true" />
        {:else}
          <ChevronRight size={13} class="dchat-chevron" aria-hidden="true" />
        {/if}
        <span class="dchat-context-kicker">Question:</span>
        <span class="dchat-context-prompt"><IssueLinkedText text={questionPrompt} status interactive={false} /></span>
      </span>
      <span class="dchat-context-action">
        {contextExpanded ? 'Hide options' : 'Show options'}
      </span>
    </button>

    {#if contextExpanded}
      <div class="dchat-context-options">
        {#each options as opt, idx (opt.id)}
          {@const selected = currentOptionId === opt.id}
          <div class="dchat-context-opt" class:selected>
            <span class="dchat-opt-idx">{idx + 1}.</span>
            <span class="dchat-opt-label"><IssueLinkedText text={opt.label} status interactive={false} /></span>
            {#if opt.recommended}
              <span class="dchat-opt-tag">Recommended</span>
            {/if}
            {#if selected}
              <span class="dchat-opt-tag current">Selected</span>
            {/if}
          </div>
        {/each}
        {#if allowCustom}
          <div class="dchat-context-opt" class:selected={currentOptionId === '__other__'}>
            <span class="dchat-opt-idx">{options.length + 1}.</span>
            <span class="dchat-opt-label">Something else</span>
            <span class="dchat-opt-desc">(custom direction)</span>
            {#if currentOptionId === '__other__'}
              <span class="dchat-opt-tag current">Selected</span>
            {/if}
          </div>
        {/if}
      </div>
    {/if}
  </div>

  <div bind:this={messagesEl} class="dchat-messages">
    <div bind:this={messagesInnerEl} class="dchat-messages-inner">
      {#if loading && messages.length === 0}
        <div class="dchat-empty" role="status">
          <Spinner size={15} />
          <span class="dchat-empty-desc">Loading decision chat…</span>
        </div>
      {:else if messages.length === 0 && !streaming}
        <div class="dchat-empty">
          <p class="dchat-empty-title">Discuss {scopeLabel} without leaving this card</p>
          <p class="dchat-empty-desc">
            Ask trade-off questions or verify repository details read-only. This never edits files or resolves the decision until you apply an outcome.
          </p>
          <div class="dchat-starters">
            {#each STARTER_PROMPTS as prompt (prompt)}
              <button
                type="button"
                class="dchat-starter-chip"
                onclick={() => applyStarter(prompt)}
              >
                {prompt}
              </button>
            {/each}
          </div>
        </div>
      {:else}
        {#each renderedMessages as entry (entry.msg.id)}
          {@const msg = entry.msg}
          {#if msg.role === 'user'}
            <article class="dchat-msg-user" aria-label="Your question">
              {#if msg.attachments && msg.attachments.length > 0}
                <div class="dchat-user-attachments">
                  <MessageAttachments attachments={msg.attachments} />
                </div>
              {/if}
              {#if msg.content}
                <div class="dchat-user-bubble selectable">{msg.content}</div>
              {/if}
            </article>
          {:else if entry.parsed}
            {@const parsed = entry.parsed}
            {@const hasApplyText = Boolean(parsed.outcome?.summary || parsed.fallbackSummary)}
            {@const isEditing = editingMsgId === msg.id}
            <article class="dchat-msg-assistant" aria-label="Assistant response">
              {#if msg.tool_calls && msg.tool_calls.length > 0}
                <div class="dchat-tools-pill">
                  <FileSearch size={11} aria-hidden="true" />
                  <span>{toolCallsSummary(msg.tool_calls)}</span>
                </div>
              {/if}

              {#if entry.html}
                <!-- svelte-ignore a11y_click_events_have_key_events -->
                <!-- svelte-ignore a11y_no_static_element_interactions -->
                <div class="md-content dchat-md selectable" onclick={handleMarkdownClick} {@attach liveRefs}>
                  {@html entry.html}
                </div>
              {/if}

              {#if hasApplyText}
                {#if parsed.outcome}
                  {@const hint = targetOutcomeHint(parsed)}
                  <div class="dchat-outcome-card">
                    <div class="dchat-outcome-head">
                      <span class="dchat-outcome-title">Suggested outcome</span>
                      {#if hint}
                        <span class="dchat-outcome-hint">{hint}</span>
                      {/if}
                    </div>
                    {#if parsed.outcome.summary}
                      <p class="dchat-outcome-summary selectable"><IssueLinkedText text={parsed.outcome.summary} status /></p>
                    {/if}

                    {#if isEditing}
                      <div class="dchat-edit-box">
                        <label class="sr-only" for={`dchat-edit-${msg.id}`}>
                          Edit outcome before applying
                        </label>
                        <textarea
                          id={`dchat-edit-${msg.id}`}
                          bind:this={editTextareaEl}
                          bind:value={editDraft}
                          rows="3"
                          class="dchat-edit-textarea"
                        ></textarea>
                        <div class="dchat-outcome-actions">
                          <Button
                            size="xs"
                            variant="primary"
                            disabled={!editDraft.trim()}
                            onclick={() => {
                              onApplyOutcome('smart', parsed, editDraft);
                              cancelEditOutcome();
                            }}
                          >
                            <CornerDownLeft size={11} aria-hidden="true" />
                            Apply edited
                          </Button>
                          {#if allowCustom}
                            <Button
                              size="xs"
                              variant="secondary"
                              disabled={!editDraft.trim()}
                              onclick={() => {
                                onApplyOutcome('custom', parsed, editDraft);
                                cancelEditOutcome();
                              }}
                            >
                              Use as custom
                            </Button>
                          {/if}
                          <Button
                            size="xs"
                            variant="secondary"
                            disabled={!editDraft.trim()}
                            onclick={() => {
                              onApplyOutcome('note', parsed, editDraft);
                              cancelEditOutcome();
                            }}
                          >
                            Add to note
                          </Button>
                          <Button size="xs" variant="ghost" onclick={cancelEditOutcome}>
                            Cancel
                          </Button>
                        </div>
                      </div>
                    {:else}
                      <div class="dchat-outcome-actions">
                        <Button
                          size="xs"
                          variant="primary"
                          onclick={() => onApplyOutcome('smart', parsed)}
                        >
                          <CornerDownLeft size={11} aria-hidden="true" />
                          Apply to decision
                        </Button>
                        {#if allowCustom}
                          <Button
                            size="xs"
                            variant="secondary"
                            onclick={() => onApplyOutcome('custom', parsed)}
                          >
                            Use as custom
                          </Button>
                        {/if}
                        <Button
                          size="xs"
                          variant="secondary"
                          onclick={() => onApplyOutcome('note', parsed)}
                        >
                          Add to note
                        </Button>
                        <Button
                          size="xs"
                          variant="ghost"
                          onclick={() => openEditOutcome(msg.id, parsed)}
                        >
                          <Pencil size={11} aria-hidden="true" />
                          Edit…
                        </Button>
                      </div>
                    {/if}
                  </div>
                {:else if isEditing}
                  <div class="dchat-edit-box standalone">
                    <label class="sr-only" for={`dchat-edit-${msg.id}`}>
                      Edit outcome before applying
                    </label>
                    <textarea
                      id={`dchat-edit-${msg.id}`}
                      bind:this={editTextareaEl}
                      bind:value={editDraft}
                      rows="3"
                      class="dchat-edit-textarea"
                    ></textarea>
                    <div class="dchat-outcome-actions">
                      <Button
                        size="xs"
                        variant="primary"
                        disabled={!editDraft.trim()}
                        onclick={() => {
                          onApplyOutcome('smart', parsed, editDraft);
                          cancelEditOutcome();
                        }}
                      >
                        <CornerDownLeft size={11} aria-hidden="true" />
                        Apply edited
                      </Button>
                      {#if allowCustom}
                        <Button
                          size="xs"
                          variant="secondary"
                          disabled={!editDraft.trim()}
                          onclick={() => {
                            onApplyOutcome('custom', parsed, editDraft);
                            cancelEditOutcome();
                          }}
                        >
                          Use as custom
                        </Button>
                      {/if}
                      <Button
                        size="xs"
                        variant="secondary"
                        disabled={!editDraft.trim()}
                        onclick={() => {
                          onApplyOutcome('note', parsed, editDraft);
                          cancelEditOutcome();
                        }}
                      >
                        Add to note
                      </Button>
                      <Button size="xs" variant="ghost" onclick={cancelEditOutcome}>
                        Cancel
                      </Button>
                    </div>
                  </div>
                {:else}
                  <div class="dchat-outcome-actions">
                    <Button
                      size="xs"
                      variant="secondary"
                      onclick={() => onApplyOutcome('smart', parsed)}
                    >
                      <CornerDownLeft size={11} aria-hidden="true" />
                      Apply to decision
                    </Button>
                    {#if allowCustom}
                      <Button
                        size="xs"
                        variant="ghost"
                        onclick={() => onApplyOutcome('custom', parsed)}
                      >
                        Use as custom
                      </Button>
                    {/if}
                    <Button
                      size="xs"
                      variant="ghost"
                      onclick={() => onApplyOutcome('note', parsed)}
                    >
                      Add to note
                    </Button>
                    <Button
                      size="xs"
                      variant="ghost"
                      onclick={() => openEditOutcome(msg.id, parsed)}
                    >
                      <Pencil size={11} aria-hidden="true" />
                      Edit…
                    </Button>
                  </div>
                {/if}
              {/if}
            </article>
          {/if}
        {/each}

        {#if streaming}
          <article class="dchat-msg-assistant" aria-live="polite" aria-busy="true">
            {#if streamingToolCalls.length > 0}
              <div class="dchat-tools-pill">
                <FileSearch size={11} aria-hidden="true" />
                <span>{toolCallsSummary(streamingToolCalls)}</span>
              </div>
            {/if}
            {#if streamingHtml}
              <!-- svelte-ignore a11y_click_events_have_key_events -->
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <div class="md-content dchat-md selectable" onclick={handleMarkdownClick} {@attach liveRefs}>
                {@html streamingHtml}
              </div>
            {:else}
              <div class="dchat-live-status">
                <Spinner size={12} />
                <span>{latestToolLabel}</span>
              </div>
            {/if}
          </article>
        {/if}

        {#if streamError && !streaming}
          <div class="dchat-error" role="alert" data-no-autofix>
            <span>{streamError}</span>
          </div>
        {/if}
      {/if}
    </div>
  </div>

  <footer class="dchat-composer">
    <OrchestratorFollowupInput
      bind:this={followupInputRef}
      id={inputId}
      {draftKey}
      bind:value={draft}
      ariaLabel={`Ask about ${scopeLabel}`}
      placeholder={`Ask about ${scopeLabel} or verify repo details read-only…`}
      disabled={streaming}
      busy={streaming}
      sendLabel="Ask"
      onSubmit={() => void submitMessage()}
      onExtrasChange={(info) => {
        hasFollowupExtras = info.hasExtras;
        followupUploading = info.uploading;
      }}
    />
  </footer>
</section>

<style>
  .dchat-pane {
    flex: 1 1 auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-surface);
  }

  .dchat-topbar {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 10px 22px;
    border-bottom: 1px solid var(--border-subtle);
    background: var(--bg-chat);
  }

  .dchat-topbar-left {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    flex-wrap: wrap;
  }

  .dchat-topbar-right {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 0 0 auto;
  }

  .dchat-back-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 4px 9px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .dchat-back-btn:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .dchat-heading-group {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .dchat-title {
    color: var(--text-strong);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .dchat-scope-pill {
    padding: 1px 7px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-selected);
    color: var(--text-muted);
    font-size: 10.5px;
    white-space: nowrap;
  }

  .dchat-clear-btn,
  .dchat-action-btn,
  .dchat-confirm-danger {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 4px 9px;
    border-radius: var(--radius-sm);
    border: 1px solid transparent;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .dchat-clear-btn:hover {
    background: var(--danger-soft);
    border-color: var(--danger-border);
    color: var(--danger);
  }

  .dchat-action-btn {
    border-color: var(--border-subtle);
    color: var(--text-secondary);
  }

  .dchat-action-btn:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .dchat-confirm {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .dchat-confirm-danger {
    border-color: var(--danger-border);
    background: var(--danger-soft);
    color: var(--danger);
  }

  .dchat-confirm-danger:hover:not(:disabled) {
    background: var(--danger-fill);
    color: var(--text-on-danger);
  }

  .dchat-context {
    flex: 0 0 auto;
    border-bottom: 1px solid var(--border-subtle);
    background: var(--glass-card-bg);
    padding: 9px 22px;
  }

  .dchat-context-toggle {
    width: 100%;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    text-align: left;
    padding: 0;
    cursor: pointer;
  }

  .dchat-context-left {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    flex: 1;
  }

  .dchat-context-left :global(.dchat-chevron) {
    flex: 0 0 auto;
    color: var(--text-muted);
  }

  .dchat-context-kicker {
    flex: 0 0 auto;
    color: var(--text-muted);
    font-weight: 500;
  }

  .dchat-context-prompt {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-primary);
    font-weight: 500;
  }

  .dchat-context-action {
    flex: 0 0 auto;
    color: var(--text-muted);
    font-size: 11px;
  }

  .dchat-context-toggle:hover .dchat-context-action {
    color: var(--text-primary);
  }

  .dchat-context-options {
    margin-top: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--border-subtle);
    display: flex;
    flex-direction: column;
    gap: 5px;
    font-size: var(--text-xs);
  }

  .dchat-context-opt {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 6px;
    color: var(--text-secondary);
  }

  .dchat-context-opt.selected .dchat-opt-label {
    color: var(--text-strong);
    font-weight: 600;
  }

  .dchat-opt-idx {
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-muted);
  }

  .dchat-opt-desc {
    color: var(--text-muted);
  }

  .dchat-opt-tag {
    padding: 0 6px;
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent-text);
    font-size: 10px;
    font-weight: 600;
  }

  .dchat-opt-tag.current {
    background: var(--success-soft);
    color: var(--success);
  }

  .dchat-messages {
    flex: 1 1 auto;
    min-height: 220px;
    overflow-y: auto;
    padding: 18px 22px;
  }

  .dchat-messages-inner {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-height: 100%;
  }

  .dchat-empty {
    margin: auto 0;
    padding: 24px 12px;
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    gap: 9px;
  }

  .dchat-empty-title {
    margin: 0;
    color: var(--text-strong);
    font-size: var(--text-base);
    font-weight: 600;
  }

  .dchat-empty-desc {
    margin: 0;
    max-width: 460px;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    line-height: 1.5;
  }

  .dchat-starters {
    margin-top: 4px;
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 6px;
  }

  .dchat-starter-chip {
    padding: 5px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: var(--bg-composer);
    color: var(--text-secondary);
    font: inherit;
    font-size: 11.5px;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .dchat-starter-chip:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .dchat-msg-user {
    align-self: flex-end;
    max-width: 80%;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 6px;
  }

  .dchat-user-attachments {
    width: 100%;
  }

  .dchat-user-bubble {
    padding: 9px 13px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--user-bubble-bg);
    color: var(--text-strong);
    font-size: var(--text-sm);
    line-height: 1.48;
    white-space: pre-wrap;
    word-break: break-word;
  }

  .dchat-msg-assistant {
    display: flex;
    flex-direction: column;
    gap: 9px;
  }

  .dchat-tools-pill {
    align-self: flex-start;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: var(--glass-card-bg);
    color: var(--text-muted);
    font-size: 11px;
  }

  .dchat-md {
    font-size: var(--text-sm);
    line-height: 1.56;
    color: var(--text-primary);
  }

  .dchat-md :global(p:first-child),
  .dchat-md :global(ul:first-child),
  .dchat-md :global(ol:first-child) {
    margin-top: 0;
  }

  .dchat-md :global(p:last-child),
  .dchat-md :global(ul:last-child),
  .dchat-md :global(ol:last-child) {
    margin-bottom: 0;
  }

  .dchat-outcome-card {
    padding: 11px 13px;
    border: 1px solid var(--accent-border);
    border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--accent-soft) 50%, transparent);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .dchat-outcome-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
  }

  .dchat-outcome-title {
    color: var(--accent-text);
    font-size: 11.5px;
    font-weight: 600;
  }

  .dchat-outcome-hint {
    color: var(--text-muted);
    font-size: 11px;
  }

  .dchat-outcome-summary {
    margin: 0;
    color: var(--text-primary);
    font-size: var(--text-xs);
    line-height: 1.5;
  }

  .dchat-outcome-actions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .dchat-edit-box {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 2px;
  }

  .dchat-edit-box.standalone {
    padding: 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-chat);
  }

  .dchat-edit-textarea {
    width: 100%;
    min-height: 60px;
    padding: 8px 10px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-sm);
    background: var(--bg-composer);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-xs);
    line-height: 1.48;
    resize: vertical;
  }

  .dchat-edit-textarea:focus {
    outline: none;
    border-color: var(--accent-border);
  }

  .dchat-live-status {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    padding: 4px 0;
  }

  .dchat-error {
    padding: 9px 12px;
    border: 1px solid var(--danger-border);
    border-radius: var(--radius-sm);
    background: var(--danger-soft);
    color: var(--danger);
    font-size: var(--text-xs);
  }

  .dchat-composer {
    flex: 0 0 auto;
    padding: 12px 22px 14px;
    border-top: 1px solid var(--border-subtle);
    background: var(--bg-chat);
  }

  .dchat-back-btn:focus-visible,
  .dchat-clear-btn:focus-visible,
  .dchat-action-btn:focus-visible,
  .dchat-confirm-danger:focus-visible,
  .dchat-context-toggle:focus-visible,
  .dchat-starter-chip:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }
</style>
