<script lang="ts">
  import { untrack } from 'svelte';
  import {
    Archive,
    ArrowUpRight,
    FileText,
    Folder,
    MessageSquare,
    RotateCcw,
    Trash2
  } from 'lucide-svelte';
  import { isEditableElement } from '../../clipboardPaste';
  import { registerEscapeLayer } from '../../escapeStack';
  import { stripStatusRefs } from '../../markdown';
  import { formatTaskModelLabel } from '../../models';
  import { STANDALONE_CHAT_STARTERS } from '../../orchestratorStandaloneChats';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import { extractThreadPreviewFromContextItem } from '../../threadContext';
  import type { Attachment, OrchArtifact, OrchStandaloneChat } from '../../types';
  import { Button, IconButton, Popover } from '../ui';
  import SideChatPane, { type SideChatMessageItem, type SideChatTabItem } from './SideChatPane.svelte';

  interface Props {
    tabs: readonly OrchStandaloneChat[];
    sideChat: OrchStandaloneChat;
    onSelectTab: (chatId: string) => void;
    onNewTab: () => void;
    onClose: () => void;
    onOpenThread?: (taskId: string) => void;
    onStartThread?: (chat: OrchStandaloneChat) => void;
  }

  let {
    tabs,
    sideChat,
    onSelectTab,
    onNewTab,
    onClose,
    onOpenThread,
    onStartThread
  }: Props = $props();

  let hasFollowupExtras = $state(false);
  let followupUploading = $state(false);
  let busy = $state(false);
  let archiving = $state(false);
  let discarding = $state(false);
  let archivedOpen = $state(false);
  let archivedBtnEl = $state<HTMLButtonElement | null>(null);
  let archivedBusyId = $state<string | null>(null);
  let paneRef = $state<ReturnType<typeof SideChatPane> | undefined>();

  const archivedChats = $derived(orchestratorStore.archivedStandaloneChats);

  const streamState = $derived(orchestratorStore.standaloneChatStreams[sideChat.id] ?? null);
  const streaming = $derived(Boolean(streamState?.streaming));
  const streamingContent = $derived(streamState?.content ?? '');
  const streamingThought = $derived(streamState?.thought ?? '');
  const streamingToolCalls = $derived(streamState?.toolCalls ?? []);
  const streamError = $derived(streamState?.error ?? null);
  const draft = $derived(orchestratorStore.standaloneChatDrafts[sideChat.id] ?? '');

  const draftKey = $derived(`orch-standalone-chat:${sideChat.id}`);
  const inputId = $derived(`orch-standalone-chat-input-${sideChat.id}`);
  const isOpen = $derived(sideChat.status === 'open');

  const project = $derived(
    sideChat.project_id
      ? (store.projects.find((item) => item.id === sideChat.project_id) ?? null)
      : null
  );

  const attachedThreadPreviews = $derived.by(() =>
    (sideChat.context_items ?? [])
      .filter((item) => item.kind === 'thread')
      .map((item) =>
        extractThreadPreviewFromContextItem(item, {
          task: orchestratorStore.taskById[item.ref_id] ?? null
        })
      )
  );

  const referencedArtifacts = $derived.by((): OrchArtifact[] => {
    const byId = new Map<string, OrchArtifact>();
    for (const art of orchestratorStore.artifacts) {
      byId.set(art.id, art);
    }
    const seen = new Set<string>();
    const result: OrchArtifact[] = [];
    for (const msg of sideChat.messages) {
      for (const artId of msg.artifact_ids ?? []) {
        if (seen.has(artId)) continue;
        seen.add(artId);
        const found = byId.get(artId);
        if (found) result.push(found);
      }
    }
    return result;
  });

  const hasAnchor = $derived(
    Boolean(project) || attachedThreadPreviews.length > 0 || referencedArtifacts.length > 0
  );

  const taskModelLabel = $derived.by(() => {
    const configured =
      store.settings.orchestration_chat_model || store.settings.orchestration_main_model;
    return configured ? formatTaskModelLabel(configured, store.providerModels) : 'Default';
  });

  const fastModelLabel = $derived(
    store.settings.orchestration_sub_model
      ? formatTaskModelLabel(store.settings.orchestration_sub_model, store.providerModels)
      : 'Fast'
  );

  const tabItems = $derived<SideChatTabItem[]>(
    tabs.map((tab) => ({
      id: tab.id,
      title: tab.title,
      tooltip: tab.title,
      streaming: orchestratorStore.isStandaloneChatStreaming(tab.id),
      dot: null
    }))
  );

  const messageItems = $derived<SideChatMessageItem[]>(
    sideChat.messages.map((msg) => ({
      id: msg.id,
      role: msg.role,
      content: msg.content,
      attachments: msg.attachments,
      edits: []
    }))
  );

  const latestToolLabel = $derived.by(() => {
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
      !busy &&
      !archiving &&
      !discarding
  );

  $effect(() => {
    return registerEscapeLayer('orch-standalone-chat', () => {
      const focused = document.activeElement;
      if (isEditableElement(focused) && focused instanceof HTMLElement) {
        focused.blur();
        return false;
      }
      onClose();
      return true;
    });
  });

  let lastChatId: string | null = null;
  $effect(() => {
    const id = sideChat.id;
    if (id === lastChatId) return;
    lastChatId = id;
    untrack(() => {
      busy = false;
      archiving = false;
      discarding = false;
      requestAnimationFrame(() => {
        if (isOpen) paneRef?.focus();
      });
    });
  });

  function setDraft(next: string) {
    orchestratorStore.standaloneChatDrafts[sideChat.id] = next;
  }

  function handleOpenThread(taskId: string) {
    if (onOpenThread) {
      onOpenThread(taskId);
    } else {
      orchestratorStore.openTaskInspector(taskId, 'activity');
    }
  }

  export function focus() {
    paneRef?.focus();
  }

  export function insertQuote(text: string, sourceLabel?: string | null) {
    paneRef?.insertQuote(text, sourceLabel);
  }

  async function handleModelChange(nextOverride: string | null) {
    if (busy || archiving || discarding || !isOpen) return;
    busy = true;
    try {
      await orchestratorStore.updateStandaloneChatModel(sideChat.id, nextOverride);
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to switch model', {
        autoFix: false
      });
    } finally {
      busy = false;
    }
  }

  async function handleArchive() {
    if (busy || archiving || discarding || streaming || !isOpen) return;
    const chatId = sideChat.id;
    archiving = true;
    try {
      await orchestratorStore.archiveStandaloneChat(chatId);
      store.showToast('Chat archived', {
        actionLabel: 'Undo',
        onAction: () => {
          void orchestratorStore.restoreStandaloneChat(chatId).catch((err: unknown) => {
            store.showErrorToast(err instanceof Error ? err.message : 'Failed to restore chat', {
              autoFix: false
            });
          });
        }
      });
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to archive chat', {
        autoFix: false
      });
    } finally {
      archiving = false;
    }
  }

  async function handleRestoreArchived(chatId: string) {
    if (archivedBusyId) return;
    archivedBusyId = chatId;
    try {
      await orchestratorStore.restoreStandaloneChat(chatId);
      archivedOpen = false;
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to restore chat', {
        autoFix: false
      });
    } finally {
      archivedBusyId = null;
    }
  }

  async function handleDeleteArchived(chatId: string) {
    if (archivedBusyId) return;
    archivedBusyId = chatId;
    try {
      await orchestratorStore.discardStandaloneChat(chatId);
      if (orchestratorStore.archivedStandaloneChats.length === 0) {
        archivedOpen = false;
      }
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to delete archived chat', {
        autoFix: false
      });
    } finally {
      archivedBusyId = null;
    }
  }

  async function handleDiscard() {
    if (busy || archiving || discarding || streaming) return;
    discarding = true;
    try {
      await orchestratorStore.discardStandaloneChat(sideChat.id);
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to close chat tab', {
        autoFix: false
      });
    } finally {
      discarding = false;
    }
  }

  async function sendTurn(text: string, attachments: Attachment[], prevDraft: string | null) {
    const targetChatId = sideChat.id;
    const modelOverride = sideChat.model_override;
    const result = await orchestratorStore.sendStandaloneChatMessage(targetChatId, {
      content: text,
      attachments,
      model_override: modelOverride
    });

    if (
      prevDraft !== null &&
      !result.ok &&
      !result.sawUserEvent &&
      !(orchestratorStore.standaloneChatDrafts[targetChatId] ?? '').trim()
    ) {
      orchestratorStore.standaloneChatDrafts[targetChatId] = prevDraft;
    }
  }

  async function submitPrompt(prompt: string) {
    if (!isOpen || streaming || busy || archiving || discarding) return;
    const text = prompt.trim();
    if (!text) return;
    await sendTurn(text, [], null);
  }

  async function submitMessage() {
    if (!canSend) return;
    const payload = paneRef?.getPayload() ?? {
      text: draft.trim(),
      attachments: [],
      hasExtras: false,
      uploading: false
    };
    const text = payload.text.trim();
    if (!text && payload.attachments.length === 0) return;

    const targetChatId = sideChat.id;
    const prevDraft = draft;
    orchestratorStore.standaloneChatDrafts[targetChatId] = '';
    paneRef?.clearExtras();
    await sendTurn(text, payload.attachments, prevDraft);
  }
</script>

{#snippet anchorStrip()}
  <div class="standalone-context-strip" aria-label="Chat context">
    {#if project}
      <span class="ctx-pill project-pill" title={`Project: ${project.name}`}>
        {#if project.color}
          <span class="ctx-dot" style:background={project.color} aria-hidden="true"></span>
        {:else}
          <Folder size={10} aria-hidden="true" />
        {/if}
        <span class="ctx-label">{project.name}</span>
      </span>
    {/if}

    {#each attachedThreadPreviews as tp (tp.taskId)}
      <button
        type="button"
        class="ctx-pill ctx-chip"
        title={`Open thread: ${stripStatusRefs(tp.title)}`}
        onclick={() => handleOpenThread(tp.taskId)}
      >
        <MessageSquare size={10} aria-hidden="true" />
        <span class="ctx-label">{stripStatusRefs(tp.title)}</span>
      </button>
    {/each}

    {#each referencedArtifacts as art (art.id)}
      <button
        type="button"
        class="ctx-pill ctx-chip"
        title={`Open artifact: ${stripStatusRefs(art.title)}`}
        onclick={() => orchestratorStore.openArtifact(art)}
      >
        <FileText size={10} aria-hidden="true" />
        <span class="ctx-label">{stripStatusRefs(art.title)}</span>
      </button>
    {/each}
  </div>
{/snippet}

{#snippet topbarActions()}
  {#if archivedChats.length > 0}
    <button
      bind:this={archivedBtnEl}
      type="button"
      class="archived-trigger"
      aria-label={`Archived chats (${archivedChats.length})`}
      aria-haspopup="dialog"
      aria-expanded={archivedOpen}
      title="View archived chats"
      onclick={() => (archivedOpen = !archivedOpen)}
    >
      <Archive size={12} aria-hidden="true" />
      <span class="archived-count">{archivedChats.length}</span>
    </button>

    <Popover
      open={archivedOpen}
      anchorEl={archivedBtnEl}
      onClose={(restore) => {
        archivedOpen = false;
        if (restore) archivedBtnEl?.focus();
      }}
      popoverKey="standalone-chat-archived"
      placement="bottom"
      align="end"
      role="dialog"
      ariaLabel="Archived chats"
      minWidth="260px"
      maxWidth="340px"
    >
      <div class="archived-popover">
        <div class="archived-header">Archived chats</div>
        <div class="archived-list">
          {#each archivedChats as chat (chat.id)}
            {@const rowBusy = archivedBusyId === chat.id}
            <div class="archived-row">
              <div class="archived-row-meta">
                <span class="archived-row-title" title={stripStatusRefs(chat.title)}>
                  {stripStatusRefs(chat.title)}
                </span>
                <span class="archived-row-sub">
                  {chat.messages.length} {chat.messages.length === 1 ? 'message' : 'messages'}
                </span>
              </div>
              <div class="archived-row-actions">
                <IconButton
                  size="xs"
                  variant="ghost"
                  ariaLabel={`Restore ${stripStatusRefs(chat.title)}`}
                  title="Restore chat"
                  disabled={Boolean(archivedBusyId)}
                  onclick={() => void handleRestoreArchived(chat.id)}
                >
                  <RotateCcw size={12} aria-hidden="true" />
                </IconButton>
                <IconButton
                  size="xs"
                  variant="ghost"
                  ariaLabel={`Delete ${stripStatusRefs(chat.title)}`}
                  title="Delete archived chat"
                  disabled={rowBusy || Boolean(archivedBusyId)}
                  onclick={() => void handleDeleteArchived(chat.id)}
                >
                  <Trash2 size={12} aria-hidden="true" />
                </IconButton>
              </div>
            </div>
          {/each}
        </div>
      </div>
    </Popover>
  {/if}

  {#if isOpen}
    <IconButton
      size="sm"
      variant="ghost"
      ariaLabel="Archive chat"
      title="Archive chat"
      disabled={streaming || busy || archiving || discarding}
      onclick={() => void handleArchive()}
    >
      <Archive size={13} aria-hidden="true" />
    </IconButton>
  {/if}
{/snippet}

{#snippet standaloneFooter()}
  <Button
    size="xs"
    variant="ghost"
    loading={discarding}
    disabled={streaming || busy || archiving || discarding}
    onclick={() => void handleDiscard()}
  >
    Close tab
  </Button>

  {#if sideChat.messages.length > 0 && onStartThread}
    <Button
      size="xs"
      variant="secondary"
      disabled={streaming || busy || archiving || discarding}
      onclick={() => onStartThread?.(sideChat)}
    >
      <ArrowUpRight size={12} aria-hidden="true" />
      <span>Start thread</span>
    </Button>
  {/if}
{/snippet}

<SideChatPane
  bind:this={paneRef}
  ariaLabel="Standalone chat"
  backLabel="Close chat"
  tablistLabel="Standalone chats"
  tabs={tabItems}
  activeTabId={sideChat.id}
  {onSelectTab}
  {onNewTab}
  newTabLabel="New chat tab"
  closeLabel="Close chat"
  {onClose}
  {topbarActions}
  modelValue={sideChat.model_override ?? ''}
  modelDisabled={!isOpen || streaming || busy || archiving || discarding}
  {taskModelLabel}
  {fastModelLabel}
  onModelChange={(next) => void handleModelChange(next)}
  anchor={hasAnchor ? anchorStrip : undefined}
  emptyTitle="Ask Roger anything"
  emptyDesc="Read-only chat for quick questions, repo exploration, and thinking through ideas before starting a thread."
  starters={STANDALONE_CHAT_STARTERS}
  showStarters={sideChat.messages.length === 0 && !streaming}
  onSelectStarter={(prompt) => void submitPrompt(prompt)}
  messages={messageItems}
  unlinkedEdits={[]}
  canUndoEdits={false}
  busyEditId={null}
  undoDisabled={true}
  onToggleEditUndo={() => {}}
  {streaming}
  {streamingContent}
  {latestToolLabel}
  onStop={() => orchestratorStore.stopStandaloneChatStream(sideChat.id)}
  {streamError}
  showComposer={isOpen}
  {draft}
  onDraftChange={setDraft}
  {inputId}
  {draftKey}
  composerAriaLabel="Ask Roger a question"
  composerPlaceholder="Ask a question… (Enter to send)"
  composerDisabled={busy || archiving || discarding}
  onExtrasChange={({ hasExtras, uploading }) => {
    hasFollowupExtras = hasExtras;
    followupUploading = uploading;
  }}
  onSubmit={() => void submitMessage()}
  footer={standaloneFooter}
/>

<style>
  .standalone-context-strip {
    flex: 0 0 auto;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    padding: 8px 18px;
    background: color-mix(in srgb, var(--text-primary) 2%, transparent);
    border-bottom: 1px solid var(--border-subtle);
  }

  .ctx-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 220px;
    height: 22px;
    padding: 0 8px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: var(--bg-elevated);
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    line-height: 1;
  }

  .ctx-dot {
    width: 6px;
    height: 6px;
    flex: 0 0 auto;
    border-radius: 50%;
  }

  .ctx-label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ctx-chip {
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .ctx-chip:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .ctx-chip:focus-visible,
  .archived-trigger:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .archived-trigger {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 24px;
    padding: 0 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 11px;
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .archived-trigger:hover,
  .archived-trigger[aria-expanded='true'] {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .archived-count {
    font-variant-numeric: tabular-nums;
  }

  .archived-popover {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 2px;
  }

  .archived-header {
    padding: 4px 8px 6px;
    color: var(--text-muted);
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.03em;
    text-transform: uppercase;
  }

  .archived-list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: 260px;
    overflow-y: auto;
  }

  .archived-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    transition: background-color var(--dur-fast) var(--ease-out);
  }

  .archived-row:hover {
    background: var(--bg-surface-hover);
  }

  .archived-row-meta {
    display: flex;
    flex-direction: column;
    min-width: 0;
    flex: 1 1 auto;
  }

  .archived-row-title {
    color: var(--text-primary);
    font-size: var(--text-xs);
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .archived-row-sub {
    color: var(--text-muted);
    font-size: 10.5px;
  }

  .archived-row-actions {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    gap: 2px;
  }
</style>
