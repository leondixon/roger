<script lang="ts">
  import {
    Check,
    MapPin,
    MessageSquare,
    MessageSquareText,
    Pencil,
    RotateCcw,
    Send,
    Trash2,
    X
  } from 'lucide-svelte';
  import { toComposerAttachment } from '../../composerAttachments';
  import { formatArtifactTimestamp } from '../../orchestratorArtifacts';
  import { store } from '../../stores/app.svelte';
  import type {
    Attachment,
    OrchArtifact,
    OrchArtifactAnnotation,
    UpdateOrchAnnotationInput
  } from '../../types';
  import MessageAttachments from '../message/MessageAttachments.svelte';
  import OrchestratorFollowupInput from './OrchestratorFollowupInput.svelte';

  type FilterMode = 'open' | 'all' | 'sent' | 'resolved';

  interface Props {
    artifact: OrchArtifact;
    annotations: OrchArtifactAnnotation[];
    selectedAnnotationId?: string | null;
    sending?: boolean;
    hint?: string | null;
    onSelect?: (annotation: OrchArtifactAnnotation) => void;
    onCreateNote?: (body: string, attachments: Attachment[]) => Promise<boolean>;
    onUpdate?: (id: string, patch: UpdateOrchAnnotationInput) => Promise<boolean>;
    onDelete?: (id: string) => Promise<void> | void;
    onSendToThread?: (openAnnotations: OrchArtifactAnnotation[]) => Promise<void> | void;
    onDiscussInSideChat?: (annotation: OrchArtifactAnnotation) => void;
    onClose?: () => void;
  }

  let {
    artifact,
    annotations = [],
    selectedAnnotationId = null,
    sending = false,
    hint = null,
    onSelect,
    onCreateNote,
    onUpdate,
    onDelete,
    onSendToThread,
    onDiscussInSideChat,
    onClose
  }: Props = $props();

  let filter = $state<FilterMode>('open');
  let noteDraft = $state('');
  let addingNote = $state(false);
  let editingId = $state<string | null>(null);
  let editDraft = $state('');
  let savingEdit = $state(false);
  let noteInput = $state<ReturnType<typeof OrchestratorFollowupInput> | null>(null);
  let editInput = $state<ReturnType<typeof OrchestratorFollowupInput> | null>(null);
  let noteExtras = $state({ hasExtras: false, uploading: false });
  let editExtras = $state({ hasExtras: false, uploading: false });

  const noteKey = $derived(`ann-note:${artifact.id}`);
  const editKey = (id: string) => `ann-edit:${id}`;

  const openAnnotations = $derived(annotations.filter((a) => a.status === 'open'));
  const sentCount = $derived(annotations.filter((a) => a.status === 'sent').length);
  const resolvedCount = $derived(annotations.filter((a) => a.status === 'resolved').length);

  const filtered = $derived(
    filter === 'all' ? annotations : annotations.filter((a) => a.status === filter)
  );

  // Number pins consistently in creation order across open/sent items.
  const pinNumberById = $derived.by(() => {
    const map: Record<string, number> = {};
    let idx = 1;
    for (const ann of annotations) {
      if (ann.status !== 'resolved') {
        map[ann.id] = idx++;
      }
    }
    return map;
  });

  async function submitGeneralNote() {
    if (!noteInput || !onCreateNote || addingNote) return;
    const { text, attachments, uploading } = noteInput.getPayload();
    if (uploading || (!text && attachments.length === 0)) return;
    const key = noteKey;
    const sentKeys = new Set(store.getPendingAttachments(key).map((item) => item.key));
    addingNote = true;
    try {
      if (!(await onCreateNote(text, attachments))) return;
      noteDraft = '';
      store.clearPendingAttachments(key, sentKeys);
      if (filter === 'resolved' || filter === 'sent') filter = 'open';
    } finally {
      addingNote = false;
    }
  }

  function closeEdit() {
    if (editingId) store.clearPendingAttachments(editKey(editingId));
    editingId = null;
    editDraft = '';
  }

  function startEdit(ann: OrchArtifactAnnotation) {
    closeEdit();
    store.clearPendingAttachments(editKey(ann.id));
    store.addPendingAttachments(editKey(ann.id), ann.attachments.map(toComposerAttachment));
    editExtras = { hasExtras: ann.attachments.length > 0, uploading: false };
    editingId = ann.id;
    editDraft = ann.body;
    requestAnimationFrame(() => editInput?.focus());
  }

  async function saveEdit(id: string) {
    if (!editInput || !onUpdate || savingEdit) return;
    const { text, attachments, uploading } = editInput.getPayload();
    if (uploading || (!text && attachments.length === 0)) return;
    savingEdit = true;
    try {
      if ((await onUpdate(id, { body: text, attachments })) && editingId === id) closeEdit();
    } finally {
      savingEdit = false;
    }
  }

  function formatTargetMeta(ann: OrchArtifactAnnotation): string {
    if (ann.kind === 'pin') {
      const parts: string[] = [];
      if (ann.variant_id && ann.variant_id !== 'default') parts.push(ann.variant_id);
      if (ann.element_label) parts.push(ann.element_label);
      else if (ann.selector) parts.push(ann.selector);
      else parts.push('Canvas pin');
      return parts.join(' · ');
    }
    const parts: string[] = [];
    if (ann.heading) parts.push(`§ ${ann.heading}`);
    if (ann.line_start !== null) {
      parts.push(
        ann.line_end && ann.line_end !== ann.line_start
          ? `L${ann.line_start}-${ann.line_end}`
          : `L${ann.line_start}`
      );
    }
    return parts.join(' · ') || 'Document note';
  }
</script>

<aside class="ann-rail" aria-label={`Annotations for ${artifact.title}`}>
  <header class="ann-head">
    <div class="ann-head-left">
      <MessageSquareText size={13} aria-hidden="true" />
      <span class="ann-title">Annotations</span>
      <span class="ann-count">{openAnnotations.length}</span>
    </div>
    {#if onClose}
      <button
        type="button"
        class="ann-close"
        aria-label="Close annotations rail"
        title="Close annotations"
        onclick={onClose}
      >
        <X size={13} aria-hidden="true" />
      </button>
    {/if}
  </header>

  <div class="ann-filters" role="tablist" aria-label="Filter annotations">
    <button
      type="button"
      role="tab"
      aria-selected={filter === 'open'}
      class="ann-filter"
      class:active={filter === 'open'}
      onclick={() => (filter = 'open')}
    >
      Open ({openAnnotations.length})
    </button>
    <button
      type="button"
      role="tab"
      aria-selected={filter === 'sent'}
      class="ann-filter"
      class:active={filter === 'sent'}
      onclick={() => (filter = 'sent')}
    >
      Sent ({sentCount})
    </button>
    <button
      type="button"
      role="tab"
      aria-selected={filter === 'resolved'}
      class="ann-filter"
      class:active={filter === 'resolved'}
      onclick={() => (filter = 'resolved')}
    >
      Done ({resolvedCount})
    </button>
    <button
      type="button"
      role="tab"
      aria-selected={filter === 'all'}
      class="ann-filter"
      class:active={filter === 'all'}
      onclick={() => (filter = 'all')}
    >
      All
    </button>
  </div>

  {#if hint}
    <p class="ann-hint">{hint}</p>
  {/if}

  <div class="ann-list">
    {#if filtered.length === 0}
      <div class="ann-empty">
        {#if filter === 'open'}
          No open annotations yet.
        {:else if filter === 'sent'}
          No annotations sent to the thread yet.
        {:else if filter === 'resolved'}
          No resolved annotations.
        {:else}
          No annotations on this artifact yet.
        {/if}
      </div>
    {:else}
      {#each filtered as ann (ann.id)}
        {@const isSelected = selectedAnnotationId === ann.id}
        {@const num = pinNumberById[ann.id]}
        <div
          class="ann-card"
          class:selected={isSelected}
          class:resolved={ann.status === 'resolved'}
          role="button"
          tabindex="0"
          onclick={() => onSelect?.(ann)}
          onkeydown={(e) => {
            if (e.key === 'Enter' || e.key === ' ') {
              e.preventDefault();
              onSelect?.(ann);
            }
          }}
        >
          <div class="ann-card-head">
            {#if ann.kind === 'pin' && num}
              <span class="ann-pin-num" class:sent={ann.status === 'sent'}>{num}</span>
            {:else if ann.kind === 'pin'}
              <MapPin size={12} class="ann-pin-icon" aria-hidden="true" />
            {/if}
            <span class="ann-target" title={ann.selector ?? formatTargetMeta(ann)}>
              {formatTargetMeta(ann)}
            </span>
            <span class="ann-time">{formatArtifactTimestamp(ann.created_at)}</span>
          </div>

          {#if ann.quote}
            <blockquote class="ann-quote">{ann.quote}</blockquote>
          {/if}

          {#if editingId === ann.id}
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <div class="ann-edit-box" onclick={(e) => e.stopPropagation()} onkeydown={(e) => e.stopPropagation()}>
              <OrchestratorFollowupInput
                bind:this={editInput}
                id={`ann-edit-${ann.id}`}
                draftKey={editKey(ann.id)}
                bind:value={editDraft}
                variant="note"
                ariaLabel="Edit annotation"
                placeholder=""
                showSend={false}
                submitOn="mod-enter"
                onSubmit={() => void saveEdit(ann.id)}
                onEscape={closeEdit}
                onExtrasChange={(info) => (editExtras = info)}
              />
              <div class="ann-edit-actions">
                <button type="button" class="ann-mini-btn" onclick={closeEdit}>
                  Cancel
                </button>
                <button
                  type="button"
                  class="ann-mini-btn primary"
                  disabled={savingEdit ||
                    editExtras.uploading ||
                    (!editDraft.trim() && !editExtras.hasExtras)}
                  onclick={() => void saveEdit(ann.id)}
                >
                  Save
                </button>
              </div>
            </div>
          {:else}
            {#if ann.body}
              <p class="ann-body selectable">{ann.body}</p>
            {/if}
            {#if ann.attachments.length > 0}
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <div onclick={(e) => e.stopPropagation()} onkeydown={(e) => e.stopPropagation()}>
                <MessageAttachments attachments={ann.attachments} />
              </div>
            {/if}
          {/if}

          <div class="ann-card-foot">
            <span class="ann-status" class:sent={ann.status === 'sent'} class:resolved={ann.status === 'resolved'}>
              {ann.status === 'open' ? 'Open' : ann.status === 'sent' ? 'Sent' : 'Resolved'}
            </span>
            <div class="ann-card-acts">
              {#if onDiscussInSideChat}
                <button
                  type="button"
                  class="ann-ico-btn"
                  aria-label="Quote in side chat"
                  title="Quote in side chat"
                  onclick={(e) => {
                    e.stopPropagation();
                    onDiscussInSideChat?.(ann);
                  }}
                >
                  <MessageSquare size={11} aria-hidden="true" />
                </button>
              {/if}
              {#if onUpdate && editingId !== ann.id}
                <button
                  type="button"
                  class="ann-ico-btn"
                  aria-label="Edit annotation"
                  title="Edit"
                  onclick={(e) => {
                    e.stopPropagation();
                    startEdit(ann);
                  }}
                >
                  <Pencil size={11} aria-hidden="true" />
                </button>
                {#if ann.status === 'resolved'}
                  <button
                    type="button"
                    class="ann-ico-btn"
                    aria-label="Reopen annotation"
                    title="Reopen"
                    onclick={(e) => {
                      e.stopPropagation();
                      void onUpdate?.(ann.id, { status: 'open' });
                    }}
                  >
                    <RotateCcw size={11} aria-hidden="true" />
                  </button>
                {:else}
                  <button
                    type="button"
                    class="ann-ico-btn"
                    aria-label="Mark annotation resolved"
                    title="Resolve"
                    onclick={(e) => {
                      e.stopPropagation();
                      void onUpdate?.(ann.id, { status: 'resolved' });
                    }}
                  >
                    <Check size={11} aria-hidden="true" />
                  </button>
                {/if}
              {/if}
              {#if onDelete}
                <button
                  type="button"
                  class="ann-ico-btn danger"
                  aria-label="Delete annotation"
                  title="Delete"
                  onclick={(e) => {
                    e.stopPropagation();
                    void onDelete?.(ann.id);
                  }}
                >
                  <Trash2 size={11} aria-hidden="true" />
                </button>
              {/if}
            </div>
          </div>
        </div>
      {/each}
    {/if}
  </div>

  <footer class="ann-foot">
    {#if onCreateNote}
      <div class="ann-composer">
        <OrchestratorFollowupInput
          bind:this={noteInput}
          id={`ann-note-${artifact.id}`}
          draftKey={noteKey}
          bind:value={noteDraft}
          variant="note"
          ariaLabel="New annotation note"
          placeholder="Add a note for this artifact…"
          showSend={false}
          submitOn="mod-enter"
          onSubmit={() => void submitGeneralNote()}
          onExtrasChange={(info) => (noteExtras = info)}
        />
        <button
          type="button"
          class="ann-add-btn"
          disabled={addingNote ||
            noteExtras.uploading ||
            (!noteDraft.trim() && !noteExtras.hasExtras)}
          onclick={() => void submitGeneralNote()}
        >
          {addingNote ? 'Adding…' : 'Add note'}
        </button>
      </div>
    {/if}

    {#if onSendToThread}
      <button
        type="button"
        class="ann-send-btn"
        disabled={sending || openAnnotations.length === 0}
        onclick={() => void onSendToThread?.(openAnnotations)}
      >
        <Send size={12} aria-hidden="true" />
        <span>
          {#if sending}
            Sending…
          {:else if openAnnotations.length === 0}
            No open annotations to send
          {:else}
            Send {openAnnotations.length} {openAnnotations.length === 1 ? 'annotation' : 'annotations'} to thread
          {/if}
        </span>
      </button>
    {/if}
  </footer>
</aside>

<style>
  .ann-rail {
    flex: 0 0 296px;
    width: 296px;
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--bg-sidebar);
    border-left: 1px solid var(--border-subtle);
  }

  .ann-head {
    flex: 0 0 auto;
    height: 40px;
    padding: 0 10px 0 12px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    border-bottom: 1px solid var(--border-subtle);
  }

  .ann-head-left {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--text-strong);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .ann-title {
    letter-spacing: -0.01em;
  }

  .ann-count {
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 999px;
    background: var(--bg-surface-active);
    color: var(--text-secondary);
    font-family: var(--font-mono);
    font-size: 10px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .ann-close {
    width: 24px;
    height: 24px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
  }

  .ann-close:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .ann-filters {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 6px 8px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .ann-filter {
    flex: 1 1 auto;
    padding: 4px 4px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 11px;
    font-weight: 500;
    cursor: pointer;
    white-space: nowrap;
  }

  .ann-filter:hover {
    color: var(--text-primary);
    background: var(--bg-surface-hover);
  }

  .ann-filter.active {
    background: var(--bg-surface-active);
    color: var(--text-strong);
  }

  .ann-hint {
    margin: 0;
    padding: 7px 12px;
    background: color-mix(in srgb, var(--roger-amber) 10%, transparent);
    border-bottom: 1px solid var(--border-subtle);
    color: var(--roger-amber);
    font-size: 11px;
    line-height: 1.4;
  }

  .ann-list {
    flex: 1 1 0;
    min-height: 0;
    overflow-y: auto;
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .ann-empty {
    padding: 20px 10px;
    text-align: center;
    color: var(--text-muted);
    font-size: var(--text-xs);
    line-height: 1.5;
  }

  .ann-card {
    padding: 9px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    display: flex;
    flex-direction: column;
    gap: 6px;
    cursor: pointer;
    transition:
      border-color var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out);
  }

  .ann-card:hover {
    border-color: var(--border-medium);
    background: var(--bg-surface-hover);
  }

  .ann-card.selected {
    border-color: var(--roger-amber);
    background: color-mix(in srgb, var(--roger-amber) 8%, var(--bg-surface));
  }

  .ann-card.resolved {
    opacity: 0.65;
  }

  .ann-card:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .ann-card-head {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .ann-pin-num {
    flex: 0 0 auto;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: var(--roger-amber);
    color: #141210;
    font-size: 10px;
    font-weight: 700;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .ann-pin-num.sent {
    background: var(--accent-color);
    color: var(--text-on-accent);
  }

  .ann-card-head :global(.ann-pin-icon) {
    flex: 0 0 auto;
    color: var(--text-muted);
  }

  .ann-target {
    flex: 1 1 0;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--text-secondary);
  }

  .ann-time {
    flex: 0 0 auto;
    color: var(--text-muted);
    font-size: 10px;
  }

  .ann-quote {
    margin: 0;
    padding: 5px 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-chat);
    color: var(--text-secondary);
    font-size: 11px;
    line-height: 1.4;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .ann-body {
    margin: 0;
    color: var(--text-primary);
    font-size: var(--text-xs);
    line-height: 1.45;
    white-space: pre-wrap;
    word-break: break-word;
  }

  .ann-edit-box {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .ann-edit-actions {
    display: flex;
    justify-content: flex-end;
    gap: 5px;
  }

  .ann-mini-btn {
    padding: 3px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: 11px;
    cursor: pointer;
  }

  .ann-mini-btn.primary {
    background: var(--accent-color);
    border-color: transparent;
    color: var(--text-on-accent);
  }

  .ann-card-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .ann-status {
    font-size: 10px;
    font-weight: 500;
    color: var(--roger-amber);
  }

  .ann-status.sent {
    color: var(--accent-text);
  }

  .ann-status.resolved {
    color: var(--success);
  }

  .ann-card-acts {
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .ann-ico-btn {
    width: 22px;
    height: 22px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
  }

  .ann-ico-btn:hover {
    background: var(--bg-surface-active);
    color: var(--text-primary);
  }

  .ann-ico-btn.danger:hover {
    color: var(--danger);
  }

  .ann-foot {
    flex: 0 0 auto;
    padding: 10px;
    border-top: 1px solid var(--border-subtle);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .ann-composer {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .ann-add-btn {
    align-self: flex-end;
    padding: 4px 10px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: 11px;
    font-weight: 500;
    cursor: pointer;
  }

  .ann-add-btn:hover:not(:disabled) {
    background: var(--bg-surface-hover);
  }

  .ann-add-btn:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .ann-send-btn {
    width: 100%;
    height: 32px;
    padding: 0 10px;
    border: none;
    border-radius: var(--radius-sm);
    background: var(--roger-amber);
    color: #141210;
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    cursor: pointer;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .ann-send-btn:hover:not(:disabled) {
    opacity: 0.92;
  }

  .ann-send-btn:disabled {
    opacity: 0.42;
    cursor: default;
  }
</style>
