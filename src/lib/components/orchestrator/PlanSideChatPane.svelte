<script lang="ts">
  import { untrack } from 'svelte';
  import { ArrowUpRight } from 'lucide-svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import { insertInlineQuote } from '../../inlineQuote';
  import { stripStatusRefs } from '../../markdown';
  import { formatTaskModelLabel } from '../../models';
  import {
    activeEditCount,
    groupEditsByMessage,
    hasUnmergedEdits
  } from '../../orchestratorPlanSideChats';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type {
    OrchPlanSideChat,
    OrchPlanSideChatEdit,
    OrchSideChatQuote
  } from '../../types';
  import IssueLinkedText from '../IssueLinkedText.svelte';
  import { Button } from '../ui';
  import SideChatPane, { type SideChatMessageItem, type SideChatTabItem } from './SideChatPane.svelte';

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

  let hasFollowupExtras = $state(false);
  let followupUploading = $state(false);
  let quoteExpanded = $state(false);
  let busyAction = $state<'merge' | 'discard' | 'model' | null>(null);
  let busyEditId = $state<string | null>(null);
  let sideChatRef = $state<ReturnType<typeof SideChatPane> | undefined>();

  const streamState = $derived(orchestratorStore.planSideChatStreams[sideChat.id] ?? null);
  const streaming = $derived(Boolean(streamState?.streaming));
  const streamingContent = $derived(streamState?.content ?? '');
  const streamingThought = $derived(streamState?.thought ?? '');
  const streamingToolCalls = $derived(streamState?.toolCalls ?? []);
  const streamingEdits = $derived(streamState?.edits ?? []);
  const streamError = $derived(streamState?.error ?? null);
  const draft = $derived(orchestratorStore.planSideChatDrafts[sideChat.id] ?? '');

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
  const tabItems = $derived<SideChatTabItem[]>(
    tabs.map((tab) => ({
      id: tab.id,
      title: tab.title,
      tooltip: tab.highlight_text,
      streaming: orchestratorStore.isPlanSideChatStreaming(tab.id),
      dot: hasUnmergedEdits(tab) ? 'amber' : tab.status === 'merged' ? 'green' : null
    }))
  );
  const messageItems = $derived<SideChatMessageItem[]>(
    sideChat.messages.map((msg) => ({
      id: msg.id,
      role: msg.role,
      content: msg.content,
      attachments: msg.attachments,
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

  $effect(() => {
    return registerEscapeLayer(`orch-plan-side-chat-${sideChat.decision_id}`, () => {
      onClose();
    });
  });

  let lastChatId: string | null = null;
  $effect(() => {
    const id = sideChat.id;
    if (id === lastChatId) return;
    lastChatId = id;
    untrack(() => {
      quoteExpanded = false;
      busyAction = null;
      busyEditId = null;
      requestAnimationFrame(() => {
        if (isOpen) sideChatRef?.focus();
      });
    });
  });

  function stopStream() {
    orchestratorStore.stopPlanSideChatStream(sideChat.id);
  }

  function setDraft(next: string) {
    orchestratorStore.planSideChatDrafts[sideChat.id] = next;
  }

  function applyStarter(prompt: string) {
    setDraft(prompt);
    requestAnimationFrame(() => sideChatRef?.focus());
  }

  export function focus() {
    sideChatRef?.focus();
  }

  export function addQuote(quote: OrchSideChatQuote) {
    const quoteText = (
      quote.text ??
      quote.label ??
      quote.element_label ??
      quote.selector ??
      ''
    ).trim();
    if (!quoteText) {
      sideChatRef?.focus();
      return;
    }
    if (sideChatRef) {
      sideChatRef.insertQuote(quoteText, quote.label);
      return;
    }
    const applied = insertInlineQuote(draft, quoteText);
    if (applied.inserted) {
      setDraft(applied.text);
    }
  }

  async function handleModelChange(nextOverride: string | null) {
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

  async function toggleEditUndo(editId: string) {
    const edit = sideChat.edits.find((item) => item.id === editId);
    if (!edit || busyEditId || !isOpen) return;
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
        err instanceof Error
          ? err.message
          : edit.undone
            ? 'Failed to redo edit'
            : 'Failed to undo edit',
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
    const payload = sideChatRef?.getPayload() ?? {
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
    const prevDraft = draft;
    orchestratorStore.planSideChatDrafts[targetChatId] = '';
    sideChatRef?.clearExtras();

    const result = await orchestratorStore.sendPlanSideChatMessage(
      targetDecisionId,
      targetChatId,
      {
        content: text,
        attachments: payload.attachments,
        model_override: modelOverride
      },
      {
        onLiveEdit,
        onError: (msg) => {
          store.showErrorToast(msg, { autoFix: false });
        }
      }
    );

    if (
      !result.ok &&
      !result.sawUserEvent &&
      !(orchestratorStore.planSideChatDrafts[targetChatId] ?? '').trim()
    ) {
      orchestratorStore.planSideChatDrafts[targetChatId] = prevDraft;
    }
  }
</script>

{#snippet planAnchor()}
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
{/snippet}

{#snippet planFooter()}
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
{/snippet}

<SideChatPane
  bind:this={sideChatRef}
  ariaLabel={`Side chat: ${sideChat.title}`}
  backLabel="Back to plan"
  tablistLabel="Plan side chats"
  tabs={tabItems}
  activeTabId={sideChat.id}
  {onSelectTab}
  {onClose}
  modelValue={sideChat.model_override ?? ''}
  modelDisabled={!isOpen || streaming || busyAction === 'model'}
  {taskModelLabel}
  {fastModelLabel}
  onModelChange={(next) => void handleModelChange(next)}
  anchor={planAnchor}
  conflictNote={sideChat.conflict_note}
  emptyTitle="Ask about this passage or refine it live"
  emptyDesc="Edits stay on this side-chat branch until you merge them into the plan."
  starters={STARTER_PROMPTS}
  showStarters={isOpen}
  onSelectStarter={applyStarter}
  messages={messageItems}
  {unlinkedEdits}
  canUndoEdits={isOpen}
  {busyEditId}
  undoDisabled={busyAction !== null}
  onToggleEditUndo={(editId) => void toggleEditUndo(editId)}
  {streaming}
  {streamingContent}
  {latestToolLabel}
  onStop={stopStream}
  {streamError}
  showComposer={isOpen}
  {draft}
  onDraftChange={setDraft}
  {inputId}
  {draftKey}
  composerAriaLabel={`Side chat message for ${stripStatusRefs(sideChat.title)}`}
  composerPlaceholder="Ask a question or edit this section…"
  composerDisabled={busyAction !== null}
  onExtrasChange={({ hasExtras, uploading }) => {
    hasFollowupExtras = hasExtras;
    followupUploading = uploading;
  }}
  onSubmit={() => void submitMessage()}
  footer={showFooter ? planFooter : undefined}
/>

<style>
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

  .view-link:focus-visible,
  .quote-expand-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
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

  .tab-dot {
    width: 6px;
    height: 6px;
    flex: 0 0 auto;
    border-radius: 50%;
  }

  .tab-dot.green {
    background: var(--success);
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
</style>
