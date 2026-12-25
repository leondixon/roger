<script lang="ts">
  import { untrack } from 'svelte';
  import { ArrowUpRight, Crosshair, Quote, X } from 'lucide-svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import { stripStatusRefs } from '../../markdown';
  import { formatTaskModelLabel } from '../../models';
  import {
    activeArtifactEditCount,
    dedupeSideChatQuotes,
    formatQuoteChipLabel,
    groupArtifactEditsByMessage,
    hasUnappliedArtifactEdits,
    starterPromptsForArtifactKind
  } from '../../orchestratorArtifactSideChats';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type {
    OrchArtifact,
    OrchArtifactSideChat,
    OrchArtifactSideChatEdit,
    OrchSideChatQuote
  } from '../../types';
  import IssueLinkedText from '../IssueLinkedText.svelte';
  import { Button } from '../ui';
  import SideChatPane, { type SideChatMessageItem, type SideChatTabItem } from './SideChatPane.svelte';

  interface Props {
    artifact: OrchArtifact;
    tabs: readonly OrchArtifactSideChat[];
    sideChat: OrchArtifactSideChat;
    taskModel?: string | null;
    editable?: boolean;
    onSelectTab: (chatId: string) => void;
    onNewTab: () => void;
    onClose: () => void;
    onJumpToAnchor?: (anchor: OrchSideChatQuote) => void;
    onLiveEdit?: (edit: OrchArtifactSideChatEdit, sideChat: OrchArtifactSideChat) => void;
    onApplied?: (artifact: OrchArtifact, sideChat: OrchArtifactSideChat) => void;
    onSentToThread?: (sideChat: OrchArtifactSideChat) => void;
  }

  let {
    artifact,
    tabs,
    sideChat,
    taskModel = null,
    editable = false,
    onSelectTab,
    onNewTab,
    onClose,
    onJumpToAnchor,
    onLiveEdit,
    onApplied,
    onSentToThread
  }: Props = $props();

  let pendingQuotes = $state<OrchSideChatQuote[]>([]);
  let hasFollowupExtras = $state(false);
  let followupUploading = $state(false);
  let quoteExpanded = $state(false);
  let busyAction = $state<'apply' | 'send' | 'discard' | 'model' | null>(null);
  let busyEditId = $state<string | null>(null);
  let sideChatRef = $state<ReturnType<typeof SideChatPane> | undefined>();

  const streamState = $derived(orchestratorStore.artifactSideChatStreams[sideChat.id] ?? null);
  const streaming = $derived(Boolean(streamState?.streaming));
  const streamingContent = $derived(streamState?.content ?? '');
  const streamingThought = $derived(streamState?.thought ?? '');
  const streamingToolCalls = $derived(streamState?.toolCalls ?? []);
  const streamingEdits = $derived(streamState?.edits ?? []);
  const streamError = $derived(streamState?.error ?? null);
  const draft = $derived(orchestratorStore.artifactSideChatDrafts[sideChat.id] ?? '');

  const draftKey = $derived(`orch-artifact-side-chat:${sideChat.id}`);
  const inputId = $derived(`orch-artifact-side-chat-input-${sideChat.id}`);
  const isOpen = $derived(sideChat.status === 'open');
  const isApplied = $derived(sideChat.status === 'applied');
  const isSent = $derived(sideChat.status === 'sent');
  const openActiveEdits = $derived(activeArtifactEditCount(sideChat));
  const groupedEdits = $derived(groupArtifactEditsByMessage(sideChat));
  const starters = $derived(starterPromptsForArtifactKind(artifact.kind));
  const anchorText = $derived(sideChat.anchor?.text ?? '');
  const isLongQuote = $derived(anchorText.length > 180 || anchorText.includes('\n'));
  const hasMessages = $derived(sideChat.messages.length > 0);
  const canApply = $derived(editable && openActiveEdits > 0);
  const showDiscard = $derived(isOpen && (openActiveEdits > 0 || hasMessages));
  const showSendToThread = $derived(hasMessages && (isOpen || isApplied));
  const showFooter = $derived(
    isApplied || isSent || (isOpen && (openActiveEdits > 0 || hasMessages || Boolean(sideChat.sent_to_thread_at)))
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
      tooltip:
        tab.anchor?.kind === 'element'
          ? tab.anchor.element_label || tab.anchor.selector || tab.title
          : tab.anchor?.text || tab.title,
      streaming: orchestratorStore.isArtifactSideChatStreaming(tab.id),
      dot: hasUnappliedArtifactEdits(tab)
        ? 'amber'
        : tab.status === 'applied' || tab.status === 'sent' || tab.sent_to_thread_at
          ? 'green'
          : null
    }))
  );
  const messageItems = $derived<SideChatMessageItem[]>(
    sideChat.messages.map((msg) => ({
      id: msg.id,
      role: msg.role,
      content: msg.content,
      attachments: msg.attachments,
      quotes: msg.quotes,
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
      return 'Live editing artifact…';
    }
    const last = streamingToolCalls[streamingToolCalls.length - 1];
    if (last?.title?.trim()) return last.title.trim();
    if (streamingThought.trim()) return streamingThought.trim().slice(0, 100);
    return 'Thinking…';
  });
  const canSend = $derived(
    isOpen &&
      (draft.trim().length > 0 || hasFollowupExtras || pendingQuotes.length > 0) &&
      !streaming &&
      !followupUploading &&
      busyAction === null
  );
  const emptyTitle = $derived(
    sideChat.anchor?.kind === 'element'
      ? 'Inspect or refine this element'
      : sideChat.anchor?.kind === 'text'
        ? 'Ask about this passage or refine it live'
        : 'Ask about this artifact'
  );
  const emptyDesc = $derived(
    editable
      ? 'Edits stay on this side-chat branch until you apply them to the artifact.'
      : 'Discuss findings here and send takeaways back to the thread when ready.'
  );

  $effect(() => {
    return registerEscapeLayer(`orch-artifact-side-chat-${sideChat.artifact_id}`, () => {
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
      pendingQuotes = [];
      busyAction = null;
      busyEditId = null;
      requestAnimationFrame(() => {
        if (isOpen) sideChatRef?.focus();
      });
    });
  });

  function stopStream() {
    orchestratorStore.stopArtifactSideChatStream(sideChat.id);
  }

  function setDraft(next: string) {
    orchestratorStore.artifactSideChatDrafts[sideChat.id] = next;
  }

  function quoteTooltip(quote: OrchSideChatQuote): string {
    if (quote.kind === 'element') {
      return [quote.selector, quote.html_snippet].filter(Boolean).join(' · ') || quote.label;
    }
    return quote.text ?? quote.label;
  }

  function applyStarter(prompt: string) {
    setDraft(prompt);
    requestAnimationFrame(() => sideChatRef?.focus());
  }

  function removePendingQuote(quoteId: string) {
    pendingQuotes = pendingQuotes.filter((q) => q.id !== quoteId);
  }

  export function focus() {
    sideChatRef?.focus();
  }

  export function addQuote(quote: OrchSideChatQuote) {
    pendingQuotes = dedupeSideChatQuotes(pendingQuotes, quote);
    requestAnimationFrame(() => sideChatRef?.focus());
  }

  async function handleModelChange(nextOverride: string | null) {
    if (busyAction || !isOpen) return;
    busyAction = 'model';
    try {
      await orchestratorStore.updateArtifactSideChatModel(
        sideChat.artifact_id,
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
      await orchestratorStore.undoArtifactSideChatEdit(
        sideChat.artifact_id,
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

  async function applyTab() {
    if (busyAction || !isOpen || !canApply) return;
    busyAction = 'apply';
    try {
      const res = await orchestratorStore.applyArtifactSideChat(sideChat.artifact_id, sideChat.id);
      if (res.file_sync_error) {
        store.showErrorToast(`Applied, but file sync failed: ${res.file_sync_error}`, {
          autoFix: false
        });
      } else {
        store.showToast('Applied side-chat edits to artifact', { variant: 'success' });
      }
      onApplied?.(res.artifact, res.side_chat);
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to apply edits', {
        autoFix: false
      });
    } finally {
      busyAction = null;
    }
  }

  async function sendToThread() {
    if (busyAction || !hasMessages) return;
    busyAction = 'send';
    try {
      const updated = await orchestratorStore.sendArtifactSideChatToThread(
        sideChat.artifact_id,
        sideChat.id
      );
      store.showToast('Sent side chat summary to thread', { variant: 'success' });
      onSentToThread?.(updated);
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to send to thread', {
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
      await orchestratorStore.discardArtifactSideChat(sideChat.artifact_id, sideChat.id);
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
    const sentQuotes = pendingQuotes;
    if (!text && payload.attachments.length === 0 && sentQuotes.length === 0) return;

    const targetArtifactId = sideChat.artifact_id;
    const targetChatId = sideChat.id;
    const modelOverride = sideChat.model_override;
    const prevDraft = draft;
    orchestratorStore.artifactSideChatDrafts[targetChatId] = '';
    pendingQuotes = [];
    sideChatRef?.clearExtras();

    const result = await orchestratorStore.sendArtifactSideChatMessage(
      targetArtifactId,
      targetChatId,
      {
        content: text,
        attachments: payload.attachments,
        quotes: sentQuotes,
        model_override: modelOverride
      },
      {
        onLiveEdit,
        onError: (msg) => {
          store.showErrorToast(msg, { autoFix: false });
        }
      }
    );

    if (!result.ok && !result.sawUserEvent) {
      if (!(orchestratorStore.artifactSideChatDrafts[targetChatId] ?? '').trim()) {
        orchestratorStore.artifactSideChatDrafts[targetChatId] = prevDraft;
      }
      if (pendingQuotes.length === 0 && sentQuotes.length > 0) {
        pendingQuotes = sentQuotes;
      }
    }
  }
</script>

{#snippet artifactAnchor()}
  {#if sideChat.anchor}
    {@const anchor = sideChat.anchor}
    <div class="quote-block">
      <div class="quote-source">
        <span class="quote-heading">
          {#if anchor.kind === 'element'}
            <Crosshair size={11} aria-hidden="true" />
            <span class="quote-heading-text">
              Inspect · {anchor.element_label || anchor.label}
            </span>
          {:else}
            <IssueLinkedText text={anchor.section_heading ?? 'Passage'} />
          {/if}
        </span>
        {#if onJumpToAnchor}
          <button
            type="button"
            class="view-link"
            aria-label={`View ${stripStatusRefs(anchor.element_label || anchor.section_heading || 'anchor')} in artifact`}
            onclick={() => onJumpToAnchor(anchor)}
          >
            <span>View in artifact</span>
            <ArrowUpRight size={11} aria-hidden="true" />
          </button>
        {/if}
      </div>

      {#if anchor.kind === 'element'}
        {#if anchor.selector || anchor.variant_id}
          <div class="anchor-meta">
            {#if anchor.selector}
              <code class="anchor-selector" title={anchor.selector}>{anchor.selector}</code>
            {/if}
            {#if anchor.variant_id && anchor.variant_id !== 'default'}
              <span class="anchor-badge">{anchor.variant_id}</span>
            {/if}
            {#if anchor.viewport}
              <span class="anchor-badge">{anchor.viewport}</span>
            {/if}
          </div>
        {/if}
        {#if anchorText}
          <div class="quote-text-wrap" class:clamped={isLongQuote && !quoteExpanded}>
            <span class="quote-mark selectable">“{anchorText}”</span>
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
        {/if}
      {:else if anchorText}
        <div class="quote-text-wrap" class:clamped={isLongQuote && !quoteExpanded}>
          <span class="quote-mark selectable">“{anchorText}”</span>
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
      {/if}
    </div>
  {:else}
    <div class="general-context-strip">
      <span class="general-title" title={artifact.title}>{artifact.title}</span>
      <span class="general-kind-badge">{artifact.kind}</span>
    </div>
  {/if}
{/snippet}

{#snippet pendingQuoteChips()}
  {#if pendingQuotes.length > 0}
    <div class="pending-quotes" aria-label="Attached quotes">
      {#each pendingQuotes as quote (quote.id)}
        <span class="pending-quote-chip" title={quoteTooltip(quote)}>
          {#if quote.kind === 'element'}
            <Crosshair size={11} aria-hidden="true" />
          {:else}
            <Quote size={11} aria-hidden="true" />
          {/if}
          <span class="pending-quote-label">{formatQuoteChipLabel(quote)}</span>
          <button
            type="button"
            class="pending-quote-remove"
            aria-label={`Remove quote ${formatQuoteChipLabel(quote)}`}
            onclick={() => removePendingQuote(quote.id)}
          >
            <X size={10} aria-hidden="true" />
          </button>
        </span>
      {/each}
    </div>
  {/if}
{/snippet}

{#snippet artifactFooter()}
  {#if isApplied}
    <span class="sc-status-label">
      <span class="tab-dot green" aria-hidden="true"></span>
      Applied to artifact
    </span>
    <div class="sc-footer-actions">
      {#if showSendToThread}
        <Button
          size="sm"
          variant="secondary"
          loading={busyAction === 'send'}
          disabled={streaming || busyAction !== null}
          onclick={() => void sendToThread()}
        >
          Send to thread
        </Button>
      {/if}
      <Button size="sm" variant="secondary" onclick={onClose}>Close tab</Button>
    </div>
  {:else if isSent}
    <span class="sc-status-label">
      <span class="tab-dot green" aria-hidden="true"></span>
      Sent to thread
    </span>
    <Button size="sm" variant="secondary" onclick={onClose}>Close tab</Button>
  {:else}
    <span class="sc-status-label">
      {#if openActiveEdits > 0}
        {openActiveEdits} live {openActiveEdits === 1 ? 'edit' : 'edits'}
      {:else if sideChat.sent_to_thread_at}
        <span class="tab-dot green" aria-hidden="true"></span>
        Sent to thread
      {:else}
        {sideChat.messages.length} {sideChat.messages.length === 1 ? 'message' : 'messages'}
      {/if}
    </span>
    <div class="sc-footer-actions">
      {#if showDiscard}
        <Button
          size="sm"
          variant="ghost"
          loading={busyAction === 'discard'}
          disabled={streaming || busyAction !== null}
          onclick={() => void discardTab()}
        >
          Discard
        </Button>
      {/if}
      {#if showSendToThread}
        <Button
          size="sm"
          variant={canApply ? 'secondary' : 'primary'}
          loading={busyAction === 'send'}
          disabled={streaming || busyAction !== null}
          onclick={() => void sendToThread()}
        >
          Send to thread
        </Button>
      {/if}
      {#if canApply}
        <Button
          size="sm"
          variant="primary"
          loading={busyAction === 'apply'}
          disabled={streaming || busyAction !== null}
          onclick={() => void applyTab()}
        >
          Apply to artifact
        </Button>
      {/if}
    </div>
  {/if}
{/snippet}

<SideChatPane
  bind:this={sideChatRef}
  ariaLabel={`Artifact side chat: ${sideChat.title}`}
  backLabel="Back to artifact"
  tablistLabel="Artifact side chats"
  tabs={tabItems}
  activeTabId={sideChat.id}
  {onSelectTab}
  {onNewTab}
  newTabLabel="New side chat tab"
  {onClose}
  modelValue={sideChat.model_override ?? ''}
  modelDisabled={!isOpen || streaming || busyAction === 'model'}
  {taskModelLabel}
  {fastModelLabel}
  onModelChange={(next) => void handleModelChange(next)}
  anchor={artifactAnchor}
  conflictNote={sideChat.conflict_note}
  {emptyTitle}
  {emptyDesc}
  {starters}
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
  composerAbove={pendingQuotes.length > 0 ? pendingQuoteChips : undefined}
  {draft}
  onDraftChange={setDraft}
  {inputId}
  {draftKey}
  composerAriaLabel={`Side chat message for ${stripStatusRefs(sideChat.title)}`}
  composerPlaceholder={editable
    ? 'Ask a question or refine this artifact…'
    : 'Ask a question about this artifact…'}
  composerDisabled={busyAction !== null}
  hasExternalExtras={pendingQuotes.length > 0}
  onExtrasChange={({ hasExtras, uploading }) => {
    hasFollowupExtras = hasExtras;
    followupUploading = uploading;
  }}
  onSubmit={() => void submitMessage()}
  footer={showFooter ? artifactFooter : undefined}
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
    display: inline-flex;
    align-items: center;
    gap: 5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-secondary);
    font-weight: 500;
  }

  .quote-heading-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .anchor-meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 5px;
    min-width: 0;
  }

  .anchor-selector {
    max-width: 100%;
    padding: 1px 6px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    color: var(--text-secondary);
    font-family: var(--font-mono);
    font-size: 10.5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .anchor-badge {
    flex: 0 0 auto;
    padding: 1px 6px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    font-size: 10.5px;
    font-weight: 500;
  }

  .general-context-strip {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 8px 18px;
    background: color-mix(in srgb, var(--text-primary) 2%, transparent);
    border-bottom: 1px solid var(--border-subtle);
  }

  .general-title {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    font-weight: 500;
  }

  .general-kind-badge {
    flex: 0 0 auto;
    padding: 1px 6px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    color: var(--text-muted);
    font-size: 10.5px;
    font-weight: 500;
    text-transform: lowercase;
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
  .quote-expand-btn:focus-visible,
  .pending-quote-remove:focus-visible {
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

  .pending-quotes {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    margin-bottom: 6px;
  }

  .pending-quote-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 100%;
    padding: 3px 5px 3px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: 11px;
    line-height: 1.3;
  }

  .pending-quote-label {
    min-width: 0;
    max-width: 210px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pending-quote-remove {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 16px;
    height: 16px;
    padding: 0;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
  }

  .pending-quote-remove:hover {
    background: var(--bg-surface-hover);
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

  .sc-status-label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }

  .sc-footer-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 6px;
  }
</style>
