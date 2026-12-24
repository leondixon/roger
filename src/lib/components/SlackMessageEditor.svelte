<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { mountSlackMrkdwn, readSlackMrkdwn } from '../slackMrkdwn';

  interface Props {
    value: string;
    mentions?: unknown;
    disabled?: boolean;
    ariaLabel: string;
    hidden?: boolean;
  }

  let {
    value = $bindable(),
    mentions,
    disabled = false,
    ariaLabel,
    hidden = false
  }: Props = $props();

  const SUPPORTED_FORMATS = ['formatBold', 'formatItalic', 'formatStrikeThrough'];

  let root = $state<HTMLDivElement | null>(null);
  let shownValue: string | null = null;
  let shownMentions: string | null = null;
  let dirty = false;
  let pointerDown = false;
  let draggingOwnText = false;
  let cancelRefresh: (() => void) | null = null;

  const mentionsKey = $derived(JSON.stringify(mentions ?? null));

  $effect(() => {
    const next = value;
    const key = mentionsKey;
    if (!root || (next === shownValue && key === shownMentions)) return;
    untrack(render);
  });

  onDestroy(() => cancelRefresh?.());

  function render() {
    if (!root) return;
    shownValue = value;
    shownMentions = mentionsKey;
    dirty = false;
    mountSlackMrkdwn(root, value, mentions);
  }

  function emit() {
    if (!root) return;
    const next = readSlackMrkdwn(root);
    shownValue = next;
    dirty = true;
    value = next;
  }

  function handleInput(e: Event) {
    if (!(e as InputEvent).isComposing) emit();
  }

  function refreshAfterBlur() {
    if (!dirty || !root || root.contains(document.activeElement)) return;
    render();
  }

  // why: re-rendering between mousedown and mouseup can move Approve from under the pointer and lose the click.
  function handleFocusOut() {
    cancelRefresh?.();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const schedule = () => {
      stopWaiting();
      timer = setTimeout(refreshAfterBlur, 0);
    };
    const stopWaiting = () => {
      window.removeEventListener('pointerup', schedule, true);
      window.removeEventListener('pointercancel', schedule, true);
    };
    cancelRefresh = () => {
      stopWaiting();
      clearTimeout(timer);
    };
    if (!pointerDown) return schedule();
    window.addEventListener('pointerup', schedule, true);
    window.addEventListener('pointercancel', schedule, true);
  }

  function caretCodeBlock() {
    const node = window.getSelection()?.anchorNode;
    const element = node instanceof Element ? node : node?.parentElement;
    const block = element?.closest('pre.smk-code');
    return block && root?.contains(block) ? block : null;
  }

  function leaveEmptyQuote() {
    const selection = window.getSelection();
    const node = selection?.anchorNode;
    const quote = (node instanceof Element ? node : node?.parentElement)?.closest('.smk-quote');
    if (!selection?.isCollapsed || !quote || !root?.contains(quote)) return false;
    if (quote.textContent?.replaceAll('\u200B', '').trim()) return false;
    const line = document.createElement('div');
    line.className = 'smk-line';
    line.append(document.createElement('br'));
    quote.replaceWith(line);
    selection.collapse(line, 0);
    emit();
    return true;
  }

  function insertText(text: string) {
    if (!caretCodeBlock()) {
      document.execCommand('insertText', false, text);
      return;
    }
    text.split(/\r?\n/).forEach((line, index) => {
      if (index > 0) document.execCommand('insertLineBreak');
      if (line) document.execCommand('insertText', false, line);
    });
  }

  function handleBeforeInput(e: InputEvent) {
    if (e.inputType.startsWith('format') && !SUPPORTED_FORMATS.includes(e.inputType)) {
      e.preventDefault();
    } else if (e.inputType === 'insertParagraph' && caretCodeBlock()) {
      e.preventDefault();
      document.execCommand('insertLineBreak');
    } else if (e.inputType === 'insertParagraph' && leaveEmptyQuote()) {
      e.preventDefault();
    }
  }

  function handlePaste(e: ClipboardEvent) {
    e.preventDefault();
    const text = e.clipboardData?.getData('text/plain');
    if (!disabled && text) insertText(text);
  }

  function handleDrop(e: DragEvent) {
    e.preventDefault();
    const text = e.dataTransfer?.getData('text/plain');
    const target = document.caretRangeFromPoint(e.clientX, e.clientY);
    if (disabled || !text || !target || !root?.contains(target.startContainer)) return;
    const selection = window.getSelection();
    if (!selection) return;
    if (draggingOwnText && !e.altKey && selection.rangeCount > 0) {
      if (selection.getRangeAt(0).isPointInRange(target.startContainer, target.startOffset)) return;
      document.execCommand('delete');
    }
    root.focus();
    selection.removeAllRanges();
    selection.addRange(target);
    insertText(text);
  }

  function handleCopy(e: ClipboardEvent) {
    const selected = window.getSelection()?.toString();
    if (!selected || !e.clipboardData) return;
    e.preventDefault();
    e.clipboardData.setData('text/plain', selected.replaceAll('\u200B', ''));
    if (e.type === 'cut' && !disabled) document.execCommand('delete');
  }

  function handleClick(e: MouseEvent) {
    const link = (e.target as Element).closest<HTMLAnchorElement>('a[href]');
    if (!link) return;
    e.preventDefault();
    window.open(link.href, '_blank', 'noopener,noreferrer');
  }
</script>

<svelte:window
  onpointerdowncapture={() => (pointerDown = true)}
  onpointerupcapture={() => (pointerDown = false)}
  onpointercancelcapture={() => (pointerDown = false)}
/>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<div
  bind:this={root}
  class="smk-editor"
  role="textbox"
  tabindex="0"
  aria-multiline="true"
  aria-label={ariaLabel}
  aria-disabled={disabled}
  contenteditable={disabled ? 'false' : 'true'}
  spellcheck="true"
  {hidden}
  oninput={handleInput}
  oncompositionend={emit}
  onbeforeinput={handleBeforeInput}
  onfocusout={handleFocusOut}
  onpaste={handlePaste}
  ondrop={handleDrop}
  ondragstart={() => (draggingOwnText = true)}
  ondragend={() => (draggingOwnText = false)}
  oncopy={handleCopy}
  oncut={handleCopy}
  onclick={handleClick}
></div>

<style>
  .smk-editor {
    display: block;
    width: 100%;
    padding: 12px 14px;
    color: var(--text-primary);
    font-size: var(--text-md);
    line-height: 1.55;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    overflow-y: auto;
    cursor: text;
    user-select: text;
  }

  .smk-editor:focus-visible {
    outline-offset: -2px;
  }

  .smk-editor[hidden] {
    display: none;
  }

  .smk-editor :global(.smk-quote) {
    position: relative;
    padding-left: 12px;
  }

  .smk-editor :global(.smk-quote::before) {
    content: '';
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    width: 3px;
    border-radius: 999px;
    background: var(--border-medium);
  }

  .smk-editor :global(.smk-list) {
    padding-left: 1.1em;
    text-indent: -1.1em;
  }

  .smk-editor :global(a) {
    color: var(--accent-text);
    cursor: pointer;
  }

  .smk-editor :global(.smk-mention) {
    padding: 0 3px;
    border-radius: 4px;
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .smk-editor :global(code),
  .smk-editor :global(pre.smk-code) {
    background: var(--bg-surface-hover);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }

  .smk-editor :global(code) {
    padding: 0 3px;
    border-radius: 4px;
  }

  .smk-editor :global(pre.smk-code) {
    margin: 4px 0;
    padding: 8px 10px;
    border-radius: 8px;
    white-space: pre-wrap;
  }
</style>
