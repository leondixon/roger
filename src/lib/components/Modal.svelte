<script lang="ts">
  import type { Snippet } from 'svelte';
  import { tick, untrack } from 'svelte';
  import { X } from 'lucide-svelte';
  import { focusTrap } from '../focusTrap';
  import { registerEscapeLayer } from '../escapeStack';
  import { prefersReducedMotion } from '../stickToBottom';

  interface Props {
    open: boolean;
    onClose: () => void;
    title?: string;
    subtitle?: string;
    /** Any CSS length; the card never exceeds the viewport. */
    maxWidth?: string;
    /** When true, Escape / backdrop / close button ask before discarding. */
    dirty?: boolean;
    /** When true, every close path is blocked. */
    submitting?: boolean;
    /** Use when the consumer renders its own heading instead of `title`. */
    ariaLabelledBy?: string;
    ariaLabel?: string;
    /** Anchor the card ~18% from the top (command/search palettes) so it doesn't jump as content changes. */
    topAnchored?: boolean;
    /** Fires once the exit animation finishes and the dialog has unmounted. */
    onClosed?: () => void;
    children: Snippet;
    footer?: Snippet;
  }

  let {
    open,
    onClose,
    title,
    subtitle,
    maxWidth = '520px',
    dirty = false,
    submitting = false,
    ariaLabelledBy,
    ariaLabel,
    topAnchored = false,
    onClosed,
    children,
    footer
  }: Props = $props();

  const uid = $props.id();
  const titleId = `modal-title-${uid}`;
  const subtitleId = `modal-subtitle-${uid}`;
  const discardId = `modal-discard-${uid}`;

  let confirmingDiscard = $state(false);
  let cardEl = $state<HTMLDivElement | null>(null);
  let keepEditingBtn = $state<HTMLButtonElement | null>(null);
  let focusBeforeDiscard: HTMLElement | null = null;
  let pointerDownOnBackdrop = false;

  const labelledBy = $derived(ariaLabelledBy ?? (title ? titleId : undefined));

  // Fallback only: the card's `animationend` normally finishes the exit sooner.
  const EXIT_FALLBACK_MS = 160;

  let rendered = $state(untrack(() => open));
  let closing = $state(false);
  let exitTimer: ReturnType<typeof setTimeout> | null = null;

  function clearExitTimer() {
    if (exitTimer) clearTimeout(exitTimer);
    exitTimer = null;
  }

  function finishClose() {
    clearExitTimer();
    if (!closing && !rendered) return;
    closing = false;
    rendered = false;
    onClosed?.();
  }

  // Stay mounted through the exit animation however `open` flipped (internal close or parent).
  $effect(() => {
    const isOpen = open;
    untrack(() => {
      if (isOpen) {
        clearExitTimer();
        closing = false;
        rendered = true;
        return;
      }
      if (!rendered || closing) return;
      if (prefersReducedMotion()) {
        finishClose();
        return;
      }
      closing = true;
      exitTimer = setTimeout(finishClose, EXIT_FALLBACK_MS);
    });
  });

  $effect(() => clearExitTimer);

  // Release the trap the moment closing starts: during the exit another dialog or the composer
  // may take focus, and a lingering trap would pull focus back when it unmounts.
  function modalFocusTrap(node: HTMLElement, active: boolean) {
    let trap = active ? focusTrap(node) : null;
    return {
      update(next: boolean) {
        if (next && !trap) trap = focusTrap(node);
        else if (!next && trap) {
          trap.destroy();
          trap = null;
        }
      },
      destroy() {
        trap?.destroy();
      }
    };
  }

  function handleCardAnimationEnd(e: AnimationEvent) {
    if (closing && e.target === e.currentTarget && e.animationName.endsWith('modal-card-out')) {
      finishClose();
    }
  }

  $effect(() => {
    if (!open) pointerDownOnBackdrop = false;
  });

  $effect(() => {
    if (confirmingDiscard && (!open || !dirty || submitting)) void hideDiscardBar();
  });

  // Escape goes through the shared LIFO stack so popovers opened inside the modal close first.
  $effect(() => {
    if (!open) return;
    return untrack(() => registerEscapeLayer(`modal-${uid}`, handleEscape));
  });

  function handleEscape(): boolean {
    if (submitting) return false;
    if (confirmingDiscard) {
      void hideDiscardBar();
      return false;
    }
    if (dirty) {
      void showDiscardBar();
      return false;
    }
    onClose();
    return true;
  }

  /** Close through the dirty/submitting guard; use from footer Cancel buttons via `bind:this`. */
  export function requestClose(): void {
    if (submitting) return;
    if (dirty) {
      void showDiscardBar();
      return;
    }
    onClose();
  }

  async function showDiscardBar() {
    if (!confirmingDiscard) {
      const active = document.activeElement;
      focusBeforeDiscard = active instanceof HTMLElement && cardEl?.contains(active) ? active : null;
    }
    confirmingDiscard = true;
    await tick();
    keepEditingBtn?.focus();
  }

  // The bar's buttons unmount with it, so put focus back inside the card or focusTrap loses it.
  async function hideDiscardBar() {
    confirmingDiscard = false;
    await tick();
    const target = focusBeforeDiscard;
    focusBeforeDiscard = null;
    if (!cardEl?.isConnected || cardEl.contains(document.activeElement)) return;
    if (target?.isConnected && cardEl.contains(target)) target.focus();
    if (!cardEl.contains(document.activeElement)) cardEl.focus();
  }

  function discard() {
    if (submitting) return;
    confirmingDiscard = false;
    focusBeforeDiscard = null;
    onClose();
  }

  // A drag that starts inside the card and ends on the backdrop must not close the modal.
  function handleBackdropPointerDown(e: PointerEvent) {
    pointerDownOnBackdrop = e.button === 0 && e.target === e.currentTarget;
    // Keeps focus inside the card instead of letting it fall to <body>.
    if (e.target === e.currentTarget) e.preventDefault();
  }

  function handleBackdropPointerUp(e: PointerEvent) {
    const shouldClose = pointerDownOnBackdrop && e.button === 0 && e.target === e.currentTarget;
    pointerDownOnBackdrop = false;
    if (shouldClose) requestClose();
  }
</script>

{#if rendered}
  <div
    class="modal-backdrop"
    class:top-anchored={topAnchored}
    class:closing
    inert={closing}
    role="presentation"
    onpointerdown={handleBackdropPointerDown}
    onpointerup={handleBackdropPointerUp}
    onpointercancel={() => (pointerDownOnBackdrop = false)}
  >
    <div
      class="modal-card"
      role="dialog"
      aria-modal={closing ? undefined : true}
      aria-labelledby={labelledBy}
      aria-label={labelledBy ? undefined : ariaLabel}
      aria-describedby={subtitle ? subtitleId : undefined}
      aria-busy={submitting}
      tabindex="-1"
      bind:this={cardEl}
      style:max-width={maxWidth}
      use:modalFocusTrap={!closing}
      onanimationend={handleCardAnimationEnd}
    >
      <header class="modal-header">
        <div class="modal-titles">
          {#if title}
            <h2 id={titleId} class="modal-title">{title}</h2>
          {/if}
          {#if subtitle}
            <p id={subtitleId} class="modal-subtitle">{subtitle}</p>
          {/if}
        </div>
        <button
          type="button"
          class="btn btn-ghost modal-close"
          aria-label="Close"
          disabled={submitting}
          onclick={() => requestClose()}
        >
          <X size={16} aria-hidden="true" />
        </button>
      </header>

      <div class="modal-body">
        {@render children()}
      </div>

      {#if confirmingDiscard}
        <div class="modal-discard" role="group" aria-labelledby={discardId}>
          <p id={discardId} class="modal-discard-text" role="alert" data-no-autofix>Discard unsaved changes?</p>
          <div class="modal-discard-actions">
            <button
              type="button"
              class="btn btn-secondary"
              bind:this={keepEditingBtn}
              onclick={() => void hideDiscardBar()}
            >
              Keep editing
            </button>
            <button type="button" class="btn btn-danger" disabled={submitting} onclick={discard}>
              Discard
            </button>
          </div>
        </div>
      {:else if footer}
        <footer class="modal-footer">
          {@render footer()}
        </footer>
      {/if}
    </div>
  </div>
{/if}

<style>
  .modal-backdrop {
    position: fixed;
    inset: 0;
    z-index: var(--z-modal);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
    background: rgba(0, 0, 0, 0.5);
    animation: modal-backdrop-in var(--dur-base, 180ms) var(--ease-out, cubic-bezier(0.2, 0.8, 0.2, 1));
  }

  .modal-backdrop.closing {
    pointer-events: none;
    animation: modal-backdrop-out var(--dur-fast, 100ms) ease-in forwards;
  }

  .modal-backdrop.closing .modal-card {
    animation: modal-card-out var(--dur-fast, 100ms) ease-in forwards;
  }

  .modal-backdrop.top-anchored {
    align-items: flex-start;
    padding-top: 18vh;
  }

  .modal-backdrop.top-anchored .modal-card {
    max-height: min(72vh, 100%);
  }

  .modal-card {
    display: flex;
    flex-direction: column;
    width: 100%;
    max-height: min(85vh, 100%);
    overflow: hidden;
    background: var(--bg-elevated);
    border: none;
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-modal);
    color: var(--text-primary);
    animation: modal-card-in var(--dur-base, 180ms) var(--ease-out, cubic-bezier(0.2, 0.8, 0.2, 1));
    transition: max-width var(--dur-base, 180ms) var(--ease-out, cubic-bezier(0.2, 0.8, 0.2, 1));
  }

  .modal-card:focus {
    outline: none;
  }

  .modal-header {
    flex: none;
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 18px 18px 12px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .modal-titles {
    flex: 1;
    min-width: 0;
  }

  .modal-title {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
    line-height: 1.3;
    color: var(--text-strong);
  }

  .modal-subtitle {
    margin: 4px 0 0;
    font-size: 12.5px;
    color: var(--text-secondary);
  }

  .modal-close {
    flex: none;
    height: 28px;
    width: 28px;
    padding: 0;
    margin: -4px -6px 0 0;
  }

  .modal-body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding: 18px;
  }

  .modal-footer,
  .modal-discard {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px 18px;
    border-top: 1px solid var(--border-subtle);
    background: var(--bg-elevated);
  }

  .modal-discard {
    justify-content: space-between;
    background: var(--danger-soft);
    border-top-color: var(--danger-border);
  }

  .modal-discard-text {
    margin: 0;
    font-weight: 500;
    color: var(--text-primary);
  }

  .modal-discard-actions {
    display: flex;
    gap: 8px;
  }

  @keyframes modal-backdrop-in {
    from { opacity: 0; }
    to { opacity: 1; }
  }

  @keyframes modal-card-in {
    from { opacity: 0; transform: scale(0.95); }
    to { opacity: 1; transform: scale(1); }
  }

  @keyframes modal-backdrop-out {
    to { opacity: 0; }
  }

  @keyframes modal-card-out {
    to { opacity: 0; transform: scale(0.97); }
  }

  @media (prefers-reduced-motion: reduce) {
    .modal-backdrop,
    .modal-card,
    .modal-backdrop.closing,
    .modal-backdrop.closing .modal-card {
      animation: none;
      transition: none;
    }
  }
</style>
