<script lang="ts">
  import { untrack } from 'svelte';
  import { Paperclip, Square } from 'lucide-svelte';
  import {
    createLargePasteFile,
    extractClipboardFiles,
    LARGE_PASTE_CHARS
  } from '../../clipboardPaste';
  import { tokenizeComposerRichText } from '../../linearMentions';
  import {
    addOrchestratorFiles,
    pickOrchestratorFiles,
    retryOrchestratorAttachment
  } from '../../orchestratorAttachments';
  import { deleteInlineQuoteOnBackspace, insertInlineQuote } from '../../inlineQuote';
  import { trackFileDrag } from '../../fileDrag';
  import { store } from '../../stores/app.svelte';
  import type { Attachment } from '../../types';
  import ContextAttachmentStrip from '../composer/ContextAttachmentStrip.svelte';
  import SendButton from '../composer/SendButton.svelte';
  import { isMac } from '../shell/platform';
  import { Spinner } from '../ui';

  interface Props {
    id: string;
    draftKey: string;
    value?: string;
    placeholder?: string;
    ariaLabel: string;
    disabled?: boolean;
    busy?: boolean;
    flat?: boolean;
    variant?: 'default' | 'flat' | 'pill' | 'note';
    sendLabel?: string;
    onSubmit?: () => void;
    /** While set, an empty composer offers Stop in place of Send. */
    onStop?: () => void;
    stopping?: boolean;
    onExtrasChange?: (info: { hasExtras: boolean; uploading: boolean }) => void;
    showSend?: boolean;
    sendDisabled?: boolean;
    submitOn?: 'setting' | 'enter' | 'mod-enter';
    submitWhileUploading?: boolean;
    hasExternalExtras?: boolean;
    onEscape?: () => void;
  }

  let {
    id,
    draftKey,
    value = $bindable(''),
    placeholder = 'Anything to add?',
    ariaLabel,
    disabled = false,
    busy = false,
    flat = false,
    variant = 'default',
    sendLabel = 'Send',
    onSubmit,
    onStop,
    stopping = false,
    onExtrasChange,
    showSend = true,
    sendDisabled = false,
    submitOn = 'setting',
    submitWhileUploading = false,
    hasExternalExtras = false,
    onEscape
  }: Props = $props();

  const EMPTY_LINEAR_MAP = new Map<string, never>();
  const attachShortcutLabel = isMac ? '⌘U' : 'Ctrl+U';
  const attachKeyShortcuts = isMac ? 'Meta+U' : 'Control+U';

  const effectiveVariant = $derived(variant === 'default' && flat ? 'flat' : variant);
  const isFlat = $derived(effectiveVariant === 'flat');
  const isPill = $derived(effectiveVariant === 'pill');
  const isNote = $derived(effectiveVariant === 'note');
  const maxHeight = $derived(isPill ? 180 : 124);

  let textareaEl = $state<HTMLTextAreaElement | null>(null);
  let highlightBackdropEl = $state<HTMLDivElement | null>(null);
  let fileInputEl = $state<HTMLInputElement | null>(null);
  let composerSelection = $state<{ start: number; end: number } | null>(null);
  let picking = $state(false);
  let dragOver = $state(false);

  const pendingItems = $derived(store.getPendingAttachments(draftKey));
  const uploading = $derived(pendingItems.some((item) => item.uploading));
  const readyAttachments = $derived(
    pendingItems
      .map((item) => item.attachment)
      .filter((a): a is Attachment => a !== null)
  );
  const draftSegments = $derived(tokenizeComposerRichText(value, [], EMPTY_LINEAR_MAP));
  const hasQuoteHighlights = $derived(draftSegments.some((seg) => Boolean(seg.quote)));
  const hasTray = $derived(pendingItems.length > 0);
  const hasExtras = $derived(readyAttachments.length > 0);
  const hasContent = $derived(value.trim().length > 0 || hasExtras || hasExternalExtras);
  const canSubmit = $derived(
    hasContent && !disabled && !busy && !uploading && !sendDisabled
  );

  let lastDraftKey: string | null = null;
  $effect(() => {
    const key = draftKey;
    if (key === lastDraftKey) return;
    lastDraftKey = key;
    untrack(() => {
      composerSelection = null;
    });
  });

  $effect(() => {
    onExtrasChange?.({ hasExtras, uploading });
  });

  $effect(() => {
    void value;
    requestAnimationFrame(() => autoResize());
  });

  $effect(() => {
    if (!hasQuoteHighlights || !highlightBackdropEl || !textareaEl) return;
    void value;
    syncHighlightScroll();
    const raf = requestAnimationFrame(syncHighlightScroll);
    return () => cancelAnimationFrame(raf);
  });

  $effect(() => {
    const el = textareaEl;
    if (!el || typeof ResizeObserver === 'undefined') return;
    let lastWidth = el.clientWidth;
    const ro = new ResizeObserver(() => {
      const width = el.clientWidth;
      if (width === lastWidth) return;
      lastWidth = width;
      autoResize();
    });
    ro.observe(el);
    return () => ro.disconnect();
  });

  function syncSelection() {
    if (!textareaEl) return;
    const start = textareaEl.selectionStart ?? value.length;
    const end = textareaEl.selectionEnd ?? start;
    composerSelection = { start, end };
  }

  function syncHighlightScroll() {
    if (!textareaEl || !highlightBackdropEl) return;
    const scrollbarWidth = Math.max(0, textareaEl.offsetWidth - textareaEl.clientWidth);
    highlightBackdropEl.style.right = `${scrollbarWidth}px`;
    highlightBackdropEl.scrollTop = textareaEl.scrollTop;
    highlightBackdropEl.scrollLeft = textareaEl.scrollLeft;
  }

  function autoResize() {
    if (!textareaEl) return;
    // Notes grow via CSS field-sizing: collapsing to `auto` here would resize the plan body above on every keystroke.
    if (isNote) {
      syncHighlightScroll();
      return;
    }
    if (value.length === 0) {
      textareaEl.style.height = '';
      syncHighlightScroll();
      return;
    }
    if (textareaEl.clientWidth === 0) return;
    const prevScrollTop = textareaEl.scrollTop;
    textareaEl.style.height = 'auto';
    textareaEl.style.height = `${Math.min(textareaEl.scrollHeight, maxHeight)}px`;
    if (prevScrollTop > 0) {
      textareaEl.scrollTop = prevScrollTop;
    }
    syncHighlightScroll();
  }

  export function focus() {
    if (!textareaEl) return;
    textareaEl.focus();
    if (composerSelection === null && value.length > 0) {
      const end = value.length;
      textareaEl.setSelectionRange(end, end);
      composerSelection = { start: end, end };
    }
  }

  export async function addFiles(files: FileList | File[]) {
    await addOrchestratorFiles(draftKey, files);
    requestAnimationFrame(() => textareaEl?.focus());
  }

  export function insertQuote(quotedText: string, _sourceLabel?: string | null) {
    const sel = composerSelection;
    const applied = insertInlineQuote(value, quotedText, sel?.start, sel?.end);
    if (!applied.inserted) return;
    value = applied.text;
    composerSelection = { start: applied.cursorPos, end: applied.cursorPos };
    requestAnimationFrame(() => {
      autoResize();
      if (!textareaEl) return;
      textareaEl.focus();
      textareaEl.setSelectionRange(applied.cursorPos, applied.cursorPos);
      syncHighlightScroll();
    });
  }

  export function getPayload(): {
    text: string;
    attachments: Attachment[];
    hasExtras: boolean;
    uploading: boolean;
  } {
    return {
      text: value.trim(),
      attachments: [...readyAttachments],
      hasExtras,
      uploading
    };
  }

  export function clearExtras() {
    const keys = new Set(pendingItems.map((item) => item.key));
    store.clearPendingAttachments(draftKey, keys);
    composerSelection = null;
    if (textareaEl) textareaEl.style.height = '';
  }

  async function handleAttachClick() {
    if (picking || disabled || busy) return;
    picking = true;
    try {
      await pickOrchestratorFiles(draftKey, fileInputEl);
    } finally {
      picking = false;
      requestAnimationFrame(() => textareaEl?.focus());
    }
  }

  function handleFileInputChange(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    if (input.files && input.files.length > 0) {
      void addFiles(input.files);
      input.value = '';
    }
  }

  function handlePaste(e: ClipboardEvent) {
    if (disabled || busy) return;
    const pastedFiles = extractClipboardFiles(e.clipboardData);
    if (pastedFiles.length > 0) {
      e.preventDefault();
      void addFiles(pastedFiles);
      return;
    }
    const text = e.clipboardData?.getData('text/plain') ?? '';
    if (text.length > LARGE_PASTE_CHARS) {
      e.preventDefault();
      const { file, lines } = createLargePasteFile(text);
      void addFiles([file]);
      store.showToast(`Large paste attached as a text file (${lines} lines)`);
      return;
    }
    requestAnimationFrame(() => autoResize());
  }

  function handleDrop(e: DragEvent) {
    e.preventDefault();
    e.stopPropagation();
    if (disabled || busy) return;
    const files = e.dataTransfer?.files;
    if (files && files.length > 0) {
      void addFiles(files);
    }
  }

  function submitFromForm() {
    if (disabled || busy || sendDisabled || (uploading && !submitWhileUploading)) return;
    onSubmit?.();
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && !e.isComposing && onEscape) {
      e.preventDefault();
      e.stopPropagation();
      onEscape();
      return;
    }

    if (
      (isMac ? e.metaKey : e.ctrlKey) &&
      !e.shiftKey &&
      !e.altKey &&
      !e.isComposing &&
      e.key.toLowerCase() === 'u'
    ) {
      e.preventDefault();
      void handleAttachClick();
      return;
    }

    if (
      e.key === 'Backspace' &&
      !e.metaKey &&
      !e.ctrlKey &&
      !e.altKey &&
      !e.shiftKey &&
      !e.isComposing &&
      textareaEl
    ) {
      const res = deleteInlineQuoteOnBackspace(
        value,
        textareaEl.selectionStart ?? value.length,
        textareaEl.selectionEnd ?? value.length
      );
      if (res.deleted) {
        e.preventDefault();
        value = res.text;
        textareaEl.value = res.text;
        textareaEl.setSelectionRange(res.cursorPos, res.cursorPos);
        composerSelection = { start: res.cursorPos, end: res.cursorPos };
        autoResize();
        requestAnimationFrame(() => autoResize());
        return;
      }
    }

    if (e.key !== 'Enter' || e.isComposing) return;
    const needsModifier =
      submitOn === 'mod-enter' || (submitOn === 'setting' && store.settings.send_with_cmd_enter);
    if (needsModifier ? e.metaKey || e.ctrlKey : !e.shiftKey) {
      e.preventDefault();
      submitFromForm();
    }
  }

  function handleBoxPointerDown(e: MouseEvent) {
    const target = e.target as HTMLElement | null;
    if (!target || target.closest('button, a, textarea, input')) return;
    requestAnimationFrame(() => textareaEl?.focus());
  }
</script>

{#snippet attachButton()}
  <button
    type="button"
    class="steer-attach"
    disabled={disabled || busy}
    aria-label="Attach files or images"
    aria-keyshortcuts={attachKeyShortcuts}
    aria-busy={picking || uploading ? 'true' : undefined}
    title={`Attach files or images (${attachShortcutLabel})`}
    onclick={() => void handleAttachClick()}
  >
    <Paperclip size={isPill ? 14 : 13} aria-hidden="true" />
  </button>
{/snippet}

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<form
  class="steer-box"
  class:flat={isFlat}
  class:pill={isPill}
  class:note={isNote}
  class:has-tray={hasTray}
  class:drag-over={dragOver}
  onmousedown={handleBoxPointerDown}
  use:trackFileDrag={(over) => (dragOver = over)}
  ondragover={(e) => {
    e.preventDefault();
    e.stopPropagation();
  }}
  ondrop={handleDrop}
  onsubmit={(e) => {
    e.preventDefault();
    submitFromForm();
  }}
>
  {#if hasTray}
    <div class="steer-tray">
      <ContextAttachmentStrip
        {draftKey}
        contextItems={[]}
        attachments={pendingItems}
        onRetryAttachment={(key) => retryOrchestratorAttachment(draftKey, key)}
        onRemoveAttachment={(key) => store.removePendingAttachment(draftKey, key)}
      />
    </div>
  {/if}

  <div class="steer-row">
    {#if !isNote}{@render attachButton()}{/if}

    <label class="sr-only" for={id}>{ariaLabel}</label>
    <div class="steer-input-wrap">
      {#if hasQuoteHighlights}
        <div
          bind:this={highlightBackdropEl}
          class="steer-highlight-backdrop"
          aria-hidden="true"
        >{#each draftSegments as seg}{#if seg.quote}<mark class="composer-quote-mark">{seg.text}</mark>{:else}{seg.text}{/if}{/each}{'\u200B'}</div>
      {/if}
      <textarea
        {id}
        bind:this={textareaEl}
        bind:value
        rows={1}
        spellcheck="true"
        class="steer-input"
        class:has-quote-highlight={hasQuoteHighlights}
        {placeholder}
        disabled={disabled || busy}
        aria-keyshortcuts={attachKeyShortcuts}
        oninput={() => {
          syncSelection();
          autoResize();
        }}
        onscroll={syncHighlightScroll}
        onclick={syncSelection}
        onselect={syncSelection}
        onkeyup={(e) => {
          if (
            e.key === 'ArrowLeft' ||
            e.key === 'ArrowRight' ||
            e.key === 'ArrowUp' ||
            e.key === 'ArrowDown' ||
            e.key === 'Home' ||
            e.key === 'End'
          ) {
            syncSelection();
          }
        }}
        onkeydown={handleKeydown}
        onpaste={handlePaste}
      ></textarea>
    </div>

    {#if isNote}{@render attachButton()}{/if}
    {#if onStop && !hasContent && !uploading}
      <button
        type="button"
        class="steer-stop"
        disabled={stopping}
        aria-label="Stop thread"
        aria-busy={stopping ? 'true' : undefined}
        title="Stop thread"
        onclick={onStop}
      >
        {#if stopping}
          <Spinner size={14} />
        {:else}
          <Square size={12} fill="currentColor" aria-hidden="true" />
        {/if}
      </button>
    {:else if showSend}
      <SendButton
        label={sendLabel}
        loading={uploading || (busy && hasContent)}
        disabled={!canSubmit}
        title={store.settings.send_with_cmd_enter
          ? `${sendLabel} (${isMac ? '⌘Enter' : 'Ctrl+Enter'})`
          : `${sendLabel} (Enter)`}
      />
    {/if}
  </div>

  <input
    bind:this={fileInputEl}
    type="file"
    multiple
    class="sr-file-input"
    onchange={handleFileInputChange}
    aria-hidden="true"
    tabindex="-1"
  />
</form>

<style>
  .steer-box {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 6px 9px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-composer);
    transition: border-color var(--dur-fast) var(--ease-out);
  }

  .steer-box:focus-within,
  .steer-box.drag-over {
    border-color: var(--accent-border);
  }

  .steer-box.flat {
    padding: 10px 0 2px;
    border: none;
    border-top: 1px solid var(--border-subtle);
    border-radius: 0;
    background: transparent;
  }

  .steer-box.flat:focus-within,
  .steer-box.flat.drag-over {
    border-top-color: var(--accent-border);
  }

  .steer-box.pill {
    padding: 7px 8px 7px 10px;
    border: 1px solid var(--border-medium);
    border-radius: 24px;
    background: var(--bg-composer);
    box-shadow: 0 14px 38px rgba(0, 0, 0, 0.42);
    transition:
      border-color var(--dur-fast) var(--ease-out),
      box-shadow var(--dur-fast) var(--ease-out),
      border-radius var(--dur-fast) var(--ease-out);
  }

  .steer-box.pill.has-tray {
    border-radius: 18px;
    padding-top: 9px;
  }

  .steer-box.pill:focus-within,
  .steer-box.pill.drag-over {
    border-color: var(--accent-border);
    box-shadow:
      0 14px 38px rgba(0, 0, 0, 0.48),
      0 0 0 3px var(--accent-soft);
  }

  :global(:root[data-theme='light']) .steer-box.pill {
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.12);
  }

  :global(:root[data-theme='light']) .steer-box.pill:focus-within,
  :global(:root[data-theme='light']) .steer-box.pill.drag-over {
    box-shadow:
      0 12px 32px rgba(0, 0, 0, 0.16),
      0 0 0 3px var(--accent-soft);
  }

  .steer-box.pill .steer-tray {
    padding: 0 4px 2px;
    gap: 6px;
  }

  .steer-box.pill .steer-row {
    gap: 6px;
  }

  .steer-box.pill .steer-input-wrap {
    margin: 4px 2px;
  }

  .steer-box.pill .steer-highlight-backdrop,
  .steer-box.pill .steer-input {
    font-size: var(--text-ui);
    line-height: 1.45;
    color: var(--text-strong);
  }

  .steer-box.pill .steer-input.has-quote-highlight {
    color: transparent;
    -webkit-text-fill-color: transparent;
    caret-color: var(--text-strong);
  }

  .steer-box.note {
    flex: 0 0 auto;
    padding: 3px 0;
    border: none;
    border-bottom: 1px solid var(--border-subtle);
    border-radius: 0;
    background: transparent;
  }

  .steer-box.note:focus-within,
  .steer-box.note.drag-over {
    border-bottom-color: var(--accent-border);
  }

  .steer-box.note .steer-input {
    field-sizing: content;
    max-height: min(124px, 22vh);
  }

  .steer-box.note .steer-tray {
    max-height: min(120px, 18vh);
    overflow-y: auto;
  }

  .steer-tray {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .steer-row {
    display: flex;
    align-items: flex-end;
    gap: 7px;
  }

  .steer-attach {
    width: 30px;
    height: 30px;
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: none;
    border-radius: 50%;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .steer-attach:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .steer-attach:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .steer-attach:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .steer-stop {
    width: var(--composer-send-size, 30px);
    height: var(--composer-send-size, 30px);
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: none;
    border-radius: 50%;
    background: var(--danger);
    color: #fff;
    cursor: pointer;
  }

  .steer-stop:hover:not(:disabled) {
    filter: brightness(1.08);
  }

  .steer-stop:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }

  .steer-stop:disabled {
    opacity: 0.7;
    cursor: default;
  }

  .steer-input-wrap {
    position: relative;
    flex: 1;
    min-width: 0;
    margin: 6px 0;
  }

  .steer-highlight-backdrop,
  .steer-input {
    font-family: inherit;
    font-size: var(--text-sm);
    font-weight: 400;
    font-style: normal;
    line-height: 1.42;
    letter-spacing: normal;
    word-spacing: normal;
    font-kerning: auto;
    font-variant-ligatures: normal;
    text-align: left;
    text-indent: 0;
    text-transform: none;
    white-space: pre-wrap;
    word-wrap: break-word;
    overflow-wrap: break-word;
    tab-size: 4;
    margin: 0;
    padding: 0;
    box-sizing: border-box;
    border: none;
  }

  .steer-highlight-backdrop {
    position: absolute;
    inset: 0;
    pointer-events: none;
    overflow: hidden;
    color: var(--text-primary);
  }

  .composer-quote-mark {
    background: var(--bg-surface-hover);
    color: var(--text-secondary);
    border-radius: 3px;
  }

  .steer-input {
    position: relative;
    display: block;
    width: 100%;
    outline: none;
    resize: none;
    overflow-y: auto;
    overflow-x: hidden;
    background: transparent;
    color: var(--text-primary);
  }

  .steer-input.has-quote-highlight {
    color: transparent;
    -webkit-text-fill-color: transparent;
    caret-color: var(--text-primary);
  }

  .steer-input.has-quote-highlight::selection {
    background: rgba(59, 130, 246, 0.32);
  }

  .steer-input::placeholder {
    color: var(--text-muted);
    -webkit-text-fill-color: var(--text-muted);
  }

  .sr-file-input {
    display: none;
  }

  @media (prefers-reduced-motion: reduce) {
    .steer-box.pill {
      transition: none;
    }
  }
</style>
