<script module lang="ts">
  import type { OrchTaskStatus } from '../../types';

  export function isQueuedTrayParked(taskStatus: OrchTaskStatus): boolean {
    return taskStatus !== 'running' && taskStatus !== 'shipping';
  }

  export function formatQueuedTrayHeader(taskStatus: OrchTaskStatus, count: number): string {
    if (taskStatus === 'running') {
      return count > 1
        ? 'Queued · sends together when turn finishes'
        : 'Queued · sends when turn finishes';
    }
    if (taskStatus === 'shipping') {
      return 'Queued · merging';
    }
    if (taskStatus === 'needs_decision' || taskStatus === 'needs_approval') {
      return 'Queued · waiting on decision';
    }
    if (taskStatus === 'paused') {
      return 'Queued · paused';
    }
    if (taskStatus === 'failed') {
      return 'Queued · held after error';
    }
    if (taskStatus === 'cancelled') {
      return 'Queued · held on cancelled thread';
    }
    return 'Queued';
  }

  export function canSaveQueuedEdit(draft: string, hasAttachments: boolean): boolean {
    return draft.trim().length > 0 || hasAttachments;
  }
</script>

<script lang="ts">
  import { Clock, Paperclip, Pencil, Send, X } from 'lucide-svelte';
  import { resolveAttachmentUrl } from '../../api';
  import { store } from '../../stores/app.svelte';
  import type { OrchQueuedMessage } from '../../types';
  import { Button, IconButton, Spinner } from '../ui';

  interface Props {
    messages: OrchQueuedMessage[];
    taskStatus: OrchTaskStatus;
    onEdit: (messageId: string, content: string) => Promise<void>;
    onDelete: (messageId: string) => Promise<void>;
    onSendNow: () => Promise<void>;
  }

  let { messages, taskStatus, onEdit, onDelete, onSendNow }: Props = $props();

  let editingId = $state<string | null>(null);
  let editDraft = $state('');
  let savingId = $state<string | null>(null);
  let deletingId = $state<string | null>(null);
  let sendingNow = $state(false);
  let editInputEl = $state<HTMLTextAreaElement | null>(null);

  const isParked = $derived(isQueuedTrayParked(taskStatus));
  const headerText = $derived(formatQueuedTrayHeader(taskStatus, messages.length));
  const busy = $derived(savingId !== null || deletingId !== null || sendingNow);

  $effect(() => {
    if (editingId && !messages.some((m) => m.id === editingId)) {
      editingId = null;
      editDraft = '';
    }
  });

  $effect(() => {
    if (editingId && editInputEl) {
      editInputEl.focus();
      const end = editInputEl.value.length;
      editInputEl.setSelectionRange(end, end);
    }
  });

  function startEdit(msg: OrchQueuedMessage) {
    if (busy) return;
    editingId = msg.id;
    editDraft = msg.content;
  }

  function cancelEdit() {
    if (savingId !== null) return;
    editingId = null;
    editDraft = '';
  }

  async function handleSaveEdit(msg: OrchQueuedMessage) {
    if (savingId !== null) return;
    const trimmed = editDraft.trim();
    if (!canSaveQueuedEdit(trimmed, msg.attachments.length > 0)) return;
    if (trimmed === msg.content.trim()) {
      cancelEdit();
      return;
    }
    savingId = msg.id;
    try {
      await onEdit(msg.id, trimmed);
      editingId = null;
      editDraft = '';
    } catch {
      requestAnimationFrame(() => editInputEl?.focus());
    } finally {
      savingId = null;
    }
  }

  async function handleDelete(messageId: string) {
    if (busy) return;
    deletingId = messageId;
    try {
      await onDelete(messageId);
      if (editingId === messageId) {
        editingId = null;
        editDraft = '';
      }
    } finally {
      deletingId = null;
    }
  }

  async function handleSendNow() {
    if (busy || messages.length === 0) return;
    sendingNow = true;
    try {
      await onSendNow();
    } finally {
      sendingNow = false;
    }
  }

  function handleEditKeydown(e: KeyboardEvent, msg: OrchQueuedMessage) {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      cancelEdit();
      return;
    }
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      void handleSaveEdit(msg);
    }
  }
</script>

{#if messages.length > 0}
  <section class="queued-tray" aria-label="Queued follow-up messages">
    <header class="queued-tray-head">
      <div class="queued-tray-status">
        <Clock size={12} aria-hidden="true" />
        <span>{headerText}</span>
        {#if messages.length > 1}
          <span class="queued-tray-count">{messages.length}</span>
        {/if}
      </div>
      {#if isParked}
        <Button
          size="xs"
          variant="secondary"
          loading={sendingNow}
          disabled={busy}
          onclick={() => void handleSendNow()}
        >
          <Send size={11} aria-hidden="true" />
          <span>Send now</span>
        </Button>
      {/if}
    </header>

    <ul class="queued-list">
      {#each messages as msg (msg.id)}
        <li class="queued-card" class:editing={editingId === msg.id}>
          {#if editingId === msg.id}
            <div class="queued-edit-wrap">
              <label class="sr-only" for={`queued-edit-${msg.id}`}>Edit queued message</label>
              <textarea
                id={`queued-edit-${msg.id}`}
                bind:this={editInputEl}
                bind:value={editDraft}
                class="queued-edit-input"
                rows={2}
                disabled={savingId === msg.id}
                onkeydown={(e) => handleEditKeydown(e, msg)}
              ></textarea>

              {#if msg.attachments.length > 0}
                <div class="queued-atts">
                  {#each msg.attachments as att (att.id)}
                    {#if att.is_image}
                      <button
                        type="button"
                        class="queued-att-chip queued-att-btn"
                        aria-label={`Preview ${att.original_name}`}
                        onclick={() => (store.lightboxAttachment = att)}
                      >
                        <img
                          class="queued-att-thumb"
                          src={resolveAttachmentUrl(att.url)}
                          alt={att.original_name}
                        />
                        <span>{att.original_name}</span>
                      </button>
                    {:else}
                      <span class="queued-att-chip">
                        <Paperclip size={11} aria-hidden="true" />
                        <span>{att.original_name}</span>
                      </span>
                    {/if}
                  {/each}
                </div>
              {/if}

              <div class="queued-edit-actions">
                <span class="queued-edit-hint">Enter to save · Shift+Enter for newline · Esc to cancel</span>
                <div class="queued-edit-btns">
                  <Button
                    size="xs"
                    variant="ghost"
                    disabled={savingId === msg.id}
                    onclick={cancelEdit}
                  >
                    Cancel
                  </Button>
                  <Button
                    size="xs"
                    variant="primary"
                    loading={savingId === msg.id}
                    disabled={savingId === msg.id || !canSaveQueuedEdit(editDraft, msg.attachments.length > 0)}
                    onclick={() => void handleSaveEdit(msg)}
                  >
                    Save
                  </Button>
                </div>
              </div>
            </div>
          {:else}
            <div class="queued-row">
              <div class="queued-body">
                <div class="queued-meta">
                  <span class="queued-badge">
                    <Clock size={10} aria-hidden="true" />
                    <span>Queued</span>
                  </span>
                </div>
                {#if msg.content.trim()}
                  <p class="queued-text selectable">{msg.content}</p>
                {/if}
                {#if msg.attachments.length > 0}
                  <div class="queued-atts">
                    {#each msg.attachments as att (att.id)}
                      {#if att.is_image}
                        <button
                          type="button"
                          class="queued-att-chip queued-att-btn"
                          aria-label={`Preview ${att.original_name}`}
                          onclick={() => (store.lightboxAttachment = att)}
                        >
                          <img
                            class="queued-att-thumb"
                            src={resolveAttachmentUrl(att.url)}
                            alt={att.original_name}
                          />
                          <span>{att.original_name}</span>
                        </button>
                      {:else}
                        <span class="queued-att-chip">
                          <Paperclip size={11} aria-hidden="true" />
                          <span>{att.original_name}</span>
                        </span>
                      {/if}
                    {/each}
                  </div>
                {/if}
              </div>
              <div class="queued-actions">
                <IconButton
                  ariaLabel="Edit queued message"
                  size="xs"
                  variant="ghost"
                  disabled={busy}
                  onclick={() => startEdit(msg)}
                >
                  <Pencil size={12} aria-hidden="true" />
                </IconButton>
                <IconButton
                  ariaLabel="Cancel queued message"
                  size="xs"
                  variant="danger"
                  disabled={busy}
                  aria-busy={deletingId === msg.id ? 'true' : undefined}
                  onclick={() => void handleDelete(msg.id)}
                >
                  {#if deletingId === msg.id}
                    <Spinner size={11} />
                  {:else}
                    <X size={12} aria-hidden="true" />
                  {/if}
                </IconButton>
              </div>
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  .queued-tray {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-surface);
  }

  .queued-tray-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    min-height: 22px;
  }

  .queued-tray-status {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 500;
  }

  .queued-tray-status span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .queued-tray-count {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 16px;
    height: 16px;
    padding: 0 4px;
    border-radius: 999px;
    background: var(--bg-elevated);
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    font-weight: 600;
  }

  .queued-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-height: 184px;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  .queued-card {
    padding: 7px 9px;
    border: 1px dashed var(--border-medium);
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    transition: border-color var(--dur-fast) var(--ease-out);
  }

  .queued-card.editing {
    border-style: solid;
    border-color: var(--accent-border);
  }

  .queued-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
  }

  .queued-body {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 5px;
    min-width: 0;
  }

  .queued-meta {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .queued-badge {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 600;
    letter-spacing: 0.02em;
  }

  .queued-text {
    display: -webkit-box;
    -webkit-line-clamp: 4;
    line-clamp: 4;
    -webkit-box-orient: vertical;
    margin: 0;
    overflow: hidden;
    color: var(--text-secondary);
    font-size: var(--text-sm);
    line-height: 1.42;
    white-space: pre-wrap;
    word-break: break-word;
  }

  .queued-actions {
    display: flex;
    flex: 0 0 auto;
    align-items: center;
    gap: 2px;
  }

  .queued-atts {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }

  .queued-att-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 220px;
    padding: 3px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-2xs);
  }

  .queued-att-chip span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .queued-att-btn {
    cursor: pointer;
  }

  .queued-att-btn:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .queued-att-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .queued-att-thumb {
    width: 16px;
    height: 16px;
    flex: 0 0 auto;
    border-radius: 3px;
    object-fit: cover;
  }

  .queued-edit-wrap {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .queued-edit-input {
    width: 100%;
    min-height: 46px;
    max-height: 120px;
    padding: 6px 8px;
    box-sizing: border-box;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-sm);
    background: var(--bg-composer);
    color: var(--text-primary);
    font-family: inherit;
    font-size: var(--text-sm);
    line-height: 1.42;
    resize: vertical;
    outline: none;
  }

  .queued-edit-input:focus-visible {
    border-color: var(--accent-border);
    box-shadow: 0 0 0 2px var(--accent-soft);
  }

  .queued-edit-input:disabled {
    opacity: 0.6;
  }

  .queued-edit-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .queued-edit-hint {
    color: var(--text-muted);
    font-size: var(--text-2xs);
  }

  .queued-edit-btns {
    display: flex;
    align-items: center;
    gap: 5px;
    margin-left: auto;
  }

  @media (prefers-reduced-motion: reduce) {
    .queued-card {
      transition: none;
    }
  }
</style>
