<script lang="ts">
  import { untrack } from 'svelte';
  import {
    Code,
    Columns2,
    Copy,
    Eye,
    MessageSquare,
    MessageSquarePlus,
    MessageSquareText,
    Save,
    Undo2
  } from 'lucide-svelte';
  import { api } from '../../api';
  import {
    collectAnnotationFiles,
    detectScriptLanguage,
    formatAnnotationsForThreadPrompt
  } from '../../designCanvas';
  import { highlightDiffLine } from '../../highlight';
  import { isMarkdownDocument } from '../../mermaid';
  import { collectSuppressedArtifactIds } from '../../orchestratorArtifacts';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type {
    Attachment,
    OrchArtifact,
    OrchArtifactAnnotation,
    OrchArtifactRevision,
    OrchSideChatQuote,
    UpdateOrchAnnotationInput
  } from '../../types';
  import MermaidCanvas from '../MermaidCanvas.svelte';
  import MessageMarkdown from '../message/MessageMarkdown.svelte';
  import ArtifactAnnotationsRail from './ArtifactAnnotationsRail.svelte';
  import OrchestratorFollowupInput from './OrchestratorFollowupInput.svelte';
  import OrchestratorPlanDocument from './OrchestratorPlanDocument.svelte';

  type DocMode = 'read' | 'split' | 'source';

  interface Props {
    artifact: OrchArtifact;
    rawContent: string;
    draftContent?: string | null;
    revisions?: OrchArtifactRevision[];
    annotations?: OrchArtifactAnnotation[];
    compareVersion?: number | null;
    sideChatOpen?: boolean;
    onClearCompare?: () => void;
    onSaved?: (artifact: OrchArtifact) => void;
    onAnnotationsChange?: (annotations: OrchArtifactAnnotation[]) => void;
    onAnnotationsOpenChange?: (open: boolean) => void;
    onQuoteInSideChat?: (quote: Omit<OrchSideChatQuote, 'id'>) => void;
  }

  let {
    artifact,
    rawContent,
    draftContent = null,
    revisions = [],
    annotations = [],
    compareVersion = null,
    sideChatOpen = false,
    onClearCompare,
    onSaved,
    onAnnotationsChange,
    onAnnotationsOpenChange,
    onQuoteInSideChat
  }: Props = $props();

  const artifactKey = $derived(`${artifact.id}\0${artifact.version ?? 1}`);
  let mode = $state<DocMode>('read');
  const suppressedArtifactIds = $derived(
    collectSuppressedArtifactIds(artifact, orchestratorStore.artifactsByTask[artifact.task_id] ?? [])
  );
  let draft = $derived.by(() => {
    void artifactKey;
    return rawContent;
  });
  let saving = $state(false);
  let sending = $state(false);
  let annotationsOpen = $state(false);
  let selectedAnnotationId = $state<string | null>(null);
  let selectedQuote = $state<string | null>(null);
  let selectedHeading = $state<string | null>(null);
  let quoteNoteDraft = $state('');
  let quoteComposerOpen = $state(false);
  let quoteInput = $state<ReturnType<typeof OrchestratorFollowupInput> | null>(null);
  let quoteExtras = $state({ hasExtras: false, uploading: false });
  let addingQuote = $state(false);
  let docScrollEl = $state<HTMLDivElement | null>(null);

  let lastArtifactId = '';
  let prevSideChatOpen = false;

  const isDirty = $derived(draft !== rawContent);
  const displayContent = $derived(
    draftContent !== null && draftContent !== undefined && mode === 'read' && !isDirty
      ? draftContent
      : draft
  );
  const isMermaid = $derived(artifact.kind === 'mermaid' && !isMarkdownDocument(displayContent));
  const isMarkdown = $derived(
    artifact.kind === 'spec' || artifact.kind === 'doc' || (artifact.kind === 'mermaid' && !isMermaid)
  );
  const isScript = $derived(artifact.kind === 'script');
  const scriptLang = $derived(isScript ? detectScriptLanguage(artifact) : null);
  const openCount = $derived(annotations.filter((a) => a.status === 'open').length);
  const quoteKey = $derived(`ann-quote:${artifact.id}`);

  const compareRevision = $derived(
    compareVersion !== null
      ? (revisions.find((r) => r.version === compareVersion) ?? null)
      : null
  );

  const highlightedLines = $derived.by(() => {
    if (!isScript) return [];
    const lines = displayContent.replace(/\r\n/g, '\n').split('\n');
    const lang = lines.length <= 4000 ? scriptLang : null;
    return lines.map((line) => highlightDiffLine(line, lang));
  });

  function setAnnotationsOpen(next: boolean) {
    annotationsOpen = next;
    onAnnotationsOpenChange?.(next);
  }

  $effect(() => {
    const open = sideChatOpen;
    if (open && !prevSideChatOpen) {
      untrack(() => {
        annotationsOpen = false;
        quoteComposerOpen = false;
      });
    }
    prevSideChatOpen = open;
  });

  $effect(() => {
    const id = artifact.id;
    if (id === lastArtifactId) return;
    lastArtifactId = id;
    untrack(() => {
      mode = 'read';
      selectedQuote = null;
      selectedHeading = null;
      quoteComposerOpen = false;
      quoteNoteDraft = '';
      store.clearPendingAttachments(`ann-quote:${id}`);
      selectedAnnotationId = null;
      annotationsOpen = !sideChatOpen && annotations.some((a) => a.status === 'open');
    });
  });

  async function saveDocument() {
    if (saving || !isDirty) return;
    saving = true;
    try {
      const res = await orchestratorStore.updateArtifact(artifact.id, {
        content: draft,
        summary: `Edited ${artifact.kind}`
      });
      onSaved?.(res.artifact);
      const syncMsg = res.file_synced
        ? `Saved v${res.artifact.version ?? 1} & synced to file`
        : `Saved v${res.artifact.version ?? 1}`;
      store.showToast(syncMsg, { variant: 'success' });
      if (res.file_sync_error) {
        store.showErrorToast(`File sync skipped: ${res.file_sync_error}`);
      }
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to save artifact');
    } finally {
      saving = false;
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
      if (isDirty) {
        e.preventDefault();
        void saveDocument();
      }
    }
  }

  function findNearestHeading(node: Node | null, root: HTMLElement | null): string | null {
    if (!node || !root) return null;
    const headings = Array.from(root.querySelectorAll<HTMLElement>('h1, h2, h3, h4, h5, h6'));
    let best: string | null = null;
    for (const h of headings) {
      const pos = h.compareDocumentPosition(node);
      if (pos & Node.DOCUMENT_POSITION_FOLLOWING || h.contains(node)) {
        const txt = h.textContent?.trim();
        if (txt) best = txt;
      }
    }
    return best;
  }

  export function scrollToQuote(text: string, heading?: string | null) {
    if (mode !== 'read') mode = 'read';
    requestAnimationFrame(() => {
      const root = docScrollEl;
      if (!root) return;
      const needle = text.trim().toLowerCase();
      const headNeedle = heading?.trim().toLowerCase() ?? '';
      let target: HTMLElement | null = null;
      if (needle) {
        const candidates = root.querySelectorAll<HTMLElement>(
          'p, li, blockquote, pre, td, th, h1, h2, h3, h4, h5, h6'
        );
        for (const el of candidates) {
          if ((el.textContent ?? '').toLowerCase().includes(needle)) {
            target = el;
            break;
          }
        }
      }
      if (!target && headNeedle) {
        const headings = root.querySelectorAll<HTMLElement>('h1, h2, h3, h4, h5, h6');
        for (const h of headings) {
          if ((h.textContent ?? '').trim().toLowerCase().includes(headNeedle)) {
            target = h;
            break;
          }
        }
      }
      target?.scrollIntoView({ behavior: 'smooth', block: 'center' });
    });
  }

  function handleSelectionChange() {
    if (!isMarkdown || mode !== 'read') {
      selectedQuote = null;
      selectedHeading = null;
      return;
    }
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed) {
      if (!quoteComposerOpen) {
        selectedQuote = null;
        selectedHeading = null;
      }
      return;
    }
    const text = sel.toString().trim();
    if (text.length < 3) return;
    if (docScrollEl && sel.anchorNode && docScrollEl.contains(sel.anchorNode)) {
      selectedQuote = text.slice(0, 600);
      selectedHeading = findNearestHeading(sel.anchorNode, docScrollEl);
    }
  }

  function quoteSelectionInSideChat() {
    if (!selectedQuote || !onQuoteInSideChat) return;
    onQuoteInSideChat({
      kind: 'text',
      label: selectedHeading || artifact.title,
      text: selectedQuote,
      section_heading: selectedHeading
    });
    selectedQuote = null;
    selectedHeading = null;
    window.getSelection()?.removeAllRanges();
  }

  async function submitQuoteAnnotation() {
    if (!quoteInput || !selectedQuote || addingQuote) return;
    const { text, attachments, uploading } = quoteInput.getPayload();
    if (uploading || (!text && attachments.length === 0)) return;
    const key = quoteKey;
    addingQuote = true;
    try {
      const created = await api.createOrchestratorArtifactAnnotation(artifact.id, {
        kind: 'text',
        body: text,
        attachments,
        quote: selectedQuote,
        heading: selectedHeading
      });
      store.clearPendingAttachments(key);
      onAnnotationsChange?.([...annotations, created]);
      selectedAnnotationId = created.id;
      setAnnotationsOpen(true);
      quoteComposerOpen = false;
      quoteNoteDraft = '';
      selectedQuote = null;
      selectedHeading = null;
      store.showToast('Added inline comment');
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to add comment');
    } finally {
      addingQuote = false;
    }
  }

  function cancelQuoteAnnotation() {
    quoteComposerOpen = false;
    quoteNoteDraft = '';
    store.clearPendingAttachments(quoteKey);
  }

  async function createGeneralNote(body: string, attachments: Attachment[]) {
    try {
      const created = await api.createOrchestratorArtifactAnnotation(artifact.id, {
        kind: 'text',
        body,
        attachments
      });
      onAnnotationsChange?.([...annotations, created]);
      selectedAnnotationId = created.id;
      return true;
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to add note');
      return false;
    }
  }

  async function updateAnnotation(id: string, patch: UpdateOrchAnnotationInput) {
    try {
      const updated = await api.updateOrchestratorAnnotation(id, patch);
      onAnnotationsChange?.(annotations.map((a) => (a.id === id ? updated : a)));
      return true;
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to update annotation');
      return false;
    }
  }

  async function deleteAnnotation(id: string) {
    try {
      await api.deleteOrchestratorAnnotation(id);
      onAnnotationsChange?.(annotations.filter((a) => a.id !== id));
      if (selectedAnnotationId === id) selectedAnnotationId = null;
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to delete annotation');
    }
  }

  async function sendAnnotationsToThread(openAnns: OrchArtifactAnnotation[]) {
    if (sending || openAnns.length === 0) return;
    sending = true;
    try {
      const prompt = formatAnnotationsForThreadPrompt({
        artifact,
        annotations: openAnns,
        includeUserEdits: Boolean(artifact.edited_by_user)
      });
      await orchestratorStore.sendTaskFollowup(
        artifact.task_id,
        prompt,
        collectAnnotationFiles(openAnns)
      );
      const refreshed = await api.markOrchestratorArtifactAnnotationsSent(
        artifact.id,
        openAnns.map((a) => a.id)
      );
      onAnnotationsChange?.(refreshed);
      store.showToast(
        `Sent ${openAnns.length} ${openAnns.length === 1 ? 'comment' : 'comments'} to thread`,
        { variant: 'success' }
      );
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to send comments', {
        autoFix: false
      });
    } finally {
      sending = false;
    }
  }

  async function copyContent() {
    try {
      await navigator.clipboard.writeText(draft);
      store.showToast('Copied');
    } catch {
      store.showErrorToast('Copy failed');
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="ed-root" onkeydown={handleKeydown}>
  <div class="ed-subbar" role="toolbar" aria-label="Document controls">
    <div class="ed-group">
      <div class="ed-seg" role="tablist" aria-label="View mode">
        <button
          type="button"
          role="tab"
          aria-selected={mode === 'read'}
          class="ed-seg-btn"
          class:active={mode === 'read'}
          onclick={() => (mode = 'read')}
        >
          <Eye size={12} aria-hidden="true" />
          <span>{isMermaid ? 'Diagram' : isScript ? 'Formatted' : 'Read'}</span>
        </button>
        {#if !isScript}
          <button
            type="button"
            role="tab"
            aria-selected={mode === 'split'}
            class="ed-seg-btn"
            class:active={mode === 'split'}
            onclick={() => (mode = 'split')}
          >
            <Columns2 size={12} aria-hidden="true" />
            <span>Split Edit</span>
          </button>
        {/if}
        <button
          type="button"
          role="tab"
          aria-selected={mode === 'source'}
          class="ed-seg-btn"
          class:active={mode === 'source'}
          onclick={() => (mode = 'source')}
        >
          <Code size={12} aria-hidden="true" />
          <span>{isScript ? 'Edit' : 'Source'}</span>
        </button>
      </div>

      {#if scriptLang}
        <span class="ed-lang">{scriptLang}</span>
      {/if}
      {#if artifact.path}
        <span class="ed-path" title={artifact.path}>{artifact.path}</span>
      {/if}
    </div>

    <div class="ed-group">
      {#if selectedQuote && isMarkdown && mode === 'read' && !quoteComposerOpen}
        {#if onQuoteInSideChat}
          <button
            type="button"
            class="ed-btn"
            onclick={quoteSelectionInSideChat}
          >
            <MessageSquare size={12} aria-hidden="true" />
            <span>Quote in side chat</span>
          </button>
        {/if}
        <button
          type="button"
          class="ed-btn amber"
          onclick={() => (quoteComposerOpen = true)}
        >
          <MessageSquarePlus size={12} aria-hidden="true" />
          <span>Annotate selection</span>
        </button>
      {/if}

      {#if isDirty}
        <button
          type="button"
          class="ed-btn"
          onclick={() => (draft = rawContent)}
        >
          <Undo2 size={12} aria-hidden="true" />
          <span>Discard</span>
        </button>
      {/if}

      <button
        type="button"
        class="ed-btn primary"
        disabled={!isDirty || saving}
        title="Save as new revision (⌘S)"
        onclick={() => void saveDocument()}
      >
        <Save size={12} aria-hidden="true" />
        <span>{saving ? 'Saving…' : isDirty ? 'Save*' : 'Saved'}</span>
      </button>

      <button
        type="button"
        class="ed-btn"
        aria-label="Copy content"
        title="Copy"
        onclick={() => void copyContent()}
      >
        <Copy size={12} aria-hidden="true" />
      </button>

      <button
        type="button"
        class="ed-btn"
        class:active={annotationsOpen}
        aria-pressed={annotationsOpen}
        onclick={() => setAnnotationsOpen(!annotationsOpen)}
      >
        <MessageSquareText size={12} aria-hidden="true" />
        <span>{openCount > 0 ? `Comments (${openCount})` : 'Comments'}</span>
      </button>
    </div>
  </div>

  {#if compareRevision}
    <div class="ed-compare-bar" role="status">
      <span>
        Comparing <strong>v{compareRevision.version}</strong> ({compareRevision.author === 'user' ? 'You' : 'Agent'}) → <strong>v{artifact.version ?? 1}</strong>
      </span>
      <button type="button" class="ed-compare-close" onclick={() => onClearCompare?.()}>
        Close compare
      </button>
    </div>
  {/if}

  <div class="ed-workspace">
    <div class="ed-main">
      {#if compareRevision}
        <div class="ed-compare-scroll">
          {#if isMarkdown}
            <OrchestratorPlanDocument
              decisionId={`cmp-${artifact.id}-${compareRevision.version}`}
              headerTitle={artifact.title}
              currentMarkdown={draft}
              previousMarkdown={compareRevision.content ?? ''}
              revisionVersion={artifact.version ?? 1}
              previousVersionNumber={compareRevision.version}
              artifactId={artifact.id}
              initialComparing={true}
              suppressArtifactIds={suppressedArtifactIds}
            />
          {:else}
            <div class="ed-diff-grid">
              <div class="ed-diff-col">
                <div class="ed-pane-head">v{compareRevision.version} · Previous</div>
                <pre class="ed-diff-pre selectable">{compareRevision.content ?? ''}</pre>
              </div>
              <div class="ed-diff-col">
                <div class="ed-pane-head">v{artifact.version ?? 1} · Current</div>
                <pre class="ed-diff-pre selectable">{draft}</pre>
              </div>
            </div>
          {/if}
        </div>
      {:else if mode === 'split'}
        <div class="ed-split">
          <div class="ed-editor-pane">
            <div class="ed-pane-head">
              <span>{isMermaid ? 'Mermaid Source' : 'Markdown Source'}</span>
              <span class="ed-mono">{isDirty ? 'Unsaved' : `v${artifact.version ?? 1}`}</span>
            </div>
            <textarea
              class="ed-textarea"
              bind:value={draft}
              spellcheck="false"
              aria-label={`Edit ${artifact.title}`}
            ></textarea>
          </div>
          <div class="ed-preview-pane">
            {#if isMermaid}
              <MermaidCanvas source={draft} title={artifact.title} fillHeight />
            {:else}
              <div class="ed-md-wrap">
                <MessageMarkdown
                  messageId={`orch-edit-${artifact.id}`}
                  content={draft}
                  suppressArtifactIds={suppressedArtifactIds}
                />
              </div>
            {/if}
          </div>
        </div>
      {:else if mode === 'source'}
        <textarea
          class="ed-textarea ed-full-textarea"
          bind:value={draft}
          spellcheck="false"
          aria-label={`Edit ${artifact.title} source`}
        ></textarea>
      {:else if isMermaid}
        <div class="ed-mermaid-wrap">
          <MermaidCanvas source={displayContent} title={artifact.title} fillHeight />
        </div>
      {:else if isScript}
        <div class="ed-script-wrap selectable">
          <div class="ed-script-table" role="region" aria-label={`${artifact.title} formatted script`}>
            {#each highlightedLines as htmlLine, idx (idx)}
              <div class="ed-script-row">
                <span class="ed-ln">{idx + 1}</span>
                <!-- eslint-disable-next-line svelte/no-at-html-tags -->
                <span class="ed-code-line">{@html htmlLine || '&nbsp;'}</span>
              </div>
            {/each}
          </div>
        </div>
      {:else}
        <div
          class="ed-read-scroll"
          bind:this={docScrollEl}
          onmouseup={handleSelectionChange}
        >
          <div class="ed-md-wrap selectable">
            <MessageMarkdown
              messageId={`orch-art-${artifact.id}`}
              content={displayContent}
              suppressArtifactIds={suppressedArtifactIds}
            />
          </div>
        </div>
      {/if}

      {#if quoteComposerOpen && selectedQuote}
        <div class="ed-quote-pop" role="dialog" aria-label="Annotate selected text">
          <blockquote class="ed-quote-preview">{selectedQuote}</blockquote>
          <OrchestratorFollowupInput
            bind:this={quoteInput}
            id={`ann-quote-${artifact.id}`}
            draftKey={quoteKey}
            bind:value={quoteNoteDraft}
            variant="note"
            ariaLabel="Write your comment on this passage…"
            placeholder="Write your comment on this passage…"
            showSend={false}
            submitOn="mod-enter"
            onSubmit={() => void submitQuoteAnnotation()}
            onEscape={() => (quoteComposerOpen = false)}
            onExtrasChange={(info) => (quoteExtras = info)}
          />
          <div class="ed-quote-acts">
            <button type="button" class="ed-btn" onclick={cancelQuoteAnnotation}>
              Cancel
            </button>
            <button
              type="button"
              class="ed-btn amber"
              disabled={addingQuote ||
                quoteExtras.uploading ||
                (!quoteNoteDraft.trim() && !quoteExtras.hasExtras)}
              onclick={() => void submitQuoteAnnotation()}
            >
              Add comment
            </button>
          </div>
        </div>
      {/if}
    </div>

    {#if annotationsOpen}
      <ArtifactAnnotationsRail
        {artifact}
        {annotations}
        {selectedAnnotationId}
        {sending}
        hint={isMarkdown && mode === 'read'
          ? 'Select any passage in Read mode to attach an inline comment.'
          : null}
        onSelect={(ann) => (selectedAnnotationId = ann.id)}
        onCreateNote={createGeneralNote}
        onUpdate={updateAnnotation}
        onDelete={deleteAnnotation}
        onSendToThread={sendAnnotationsToThread}
        onDiscussInSideChat={onQuoteInSideChat
          ? (ann) => {
              onQuoteInSideChat({
                kind: 'text',
                label: ann.heading || artifact.title,
                text: ann.quote || ann.body,
                section_heading: ann.heading
              });
            }
          : undefined}
        onClose={() => setAnnotationsOpen(false)}
      />
    {/if}
  </div>
</div>

<style>
  .ed-root {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-chat);
    overflow: hidden;
  }

  .ed-subbar {
    flex: 0 0 auto;
    min-height: 40px;
    padding: 5px 12px;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    background: var(--bg-surface);
    border-bottom: 1px solid var(--border-subtle);
  }

  .ed-group {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    min-width: 0;
  }

  .ed-seg {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    background: var(--bg-chat);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
  }

  .ed-seg-btn {
    height: 24px;
    padding: 0 9px;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    cursor: pointer;
    white-space: nowrap;
  }

  .ed-seg-btn:hover {
    color: var(--text-primary);
  }

  .ed-seg-btn.active {
    background: var(--bg-surface-active);
    color: var(--text-strong);
  }

  .ed-lang {
    padding: 2px 7px;
    border-radius: 4px;
    background: var(--success-soft);
    color: var(--success);
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 600;
    text-transform: uppercase;
  }

  .ed-path {
    max-width: 240px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-muted);
  }

  .ed-btn {
    height: 28px;
    padding: 0 9px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-chat);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    cursor: pointer;
    white-space: nowrap;
  }

  .ed-btn:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
  }

  .ed-btn.active {
    background: var(--accent-soft);
    border-color: var(--accent-border);
    color: var(--accent-text);
  }

  .ed-btn.primary {
    background: var(--accent-color);
    border-color: transparent;
    color: var(--text-on-accent);
  }

  .ed-btn.amber {
    background: var(--roger-amber);
    border-color: transparent;
    color: #141210;
    font-weight: 600;
  }

  .ed-btn:disabled {
    opacity: 0.48;
    cursor: default;
  }

  .ed-compare-bar {
    flex: 0 0 auto;
    padding: 6px 14px;
    background: var(--bg-elevated);
    border-bottom: 1px solid var(--border-subtle);
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }

  .ed-compare-close {
    padding: 3px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: 11px;
    cursor: pointer;
  }

  .ed-workspace {
    flex: 1 1 0;
    min-height: 0;
    display: flex;
    overflow: hidden;
  }

  .ed-main {
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    position: relative;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .ed-split {
    flex: 1 1 0;
    min-height: 0;
    display: grid;
    grid-template-columns: 1fr 1fr;
    overflow: hidden;
  }

  .ed-editor-pane {
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    border-right: 1px solid var(--border-subtle);
  }

  .ed-pane-head {
    flex: 0 0 auto;
    height: 30px;
    padding: 0 12px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    background: var(--bg-sidebar);
    border-bottom: 1px solid var(--border-subtle);
    color: var(--text-muted);
    font-size: 11px;
    font-weight: 600;
  }

  .ed-mono {
    font-family: var(--font-mono);
    font-weight: 500;
  }

  .ed-textarea {
    flex: 1 1 0;
    width: 100%;
    min-height: 0;
    border: none;
    resize: none;
    padding: 18px 20px;
    background: var(--bg-chat);
    color: var(--text-primary);
    font-family: var(--font-mono);
    font-size: 12.5px;
    line-height: 1.65;
    outline: none;
  }

  .ed-full-textarea {
    padding: 20px 26px;
  }

  .ed-preview-pane,
  .ed-read-scroll,
  .ed-compare-scroll {
    flex: 1 1 0;
    min-height: 0;
    overflow-y: auto;
    padding: 22px 28px;
  }

  .ed-md-wrap {
    max-width: 780px;
    margin: 0 auto;
  }

  .ed-mermaid-wrap {
    flex: 1 1 0;
    min-height: 0;
    display: flex;
  }

  .ed-script-wrap {
    flex: 1 1 0;
    min-height: 0;
    overflow: auto;
    background: var(--bg-chat);
    padding: 14px 0;
  }

  .ed-script-table {
    display: flex;
    flex-direction: column;
    font-family: var(--font-mono);
    font-size: 12.5px;
    line-height: 1.6;
  }

  .ed-script-row {
    display: flex;
    align-items: flex-start;
    padding: 0 18px 0 0;
  }

  .ed-script-row:hover {
    background: rgba(255, 255, 255, 0.025);
  }

  .ed-ln {
    flex: 0 0 48px;
    padding-right: 14px;
    text-align: right;
    color: var(--text-muted);
    user-select: none;
    font-size: 11px;
  }

  .ed-code-line {
    white-space: pre;
    color: var(--text-primary);
  }

  .ed-diff-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
    height: 100%;
  }

  .ed-diff-col {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    overflow: hidden;
  }

  .ed-diff-pre {
    flex: 1 1 0;
    margin: 0;
    padding: 14px;
    overflow: auto;
    font-family: var(--font-mono);
    font-size: 11.5px;
    line-height: 1.55;
    color: var(--text-primary);
    white-space: pre-wrap;
    word-break: break-word;
  }

  .ed-quote-pop {
    position: absolute;
    bottom: 20px;
    left: 50%;
    transform: translateX(-50%);
    width: min(420px, calc(100% - 32px));
    padding: 12px;
    background: var(--bg-elevated);
    border: 1px solid var(--roger-amber);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-modal);
    display: flex;
    flex-direction: column;
    gap: 8px;
    z-index: var(--z-popover);
  }

  .ed-quote-preview {
    margin: 0;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-chat);
    color: var(--text-secondary);
    font-size: 11px;
    max-height: 64px;
    overflow: auto;
  }

  .ed-quote-acts {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
  }
</style>
