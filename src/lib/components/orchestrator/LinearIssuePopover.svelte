<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { api } from '../../api';
  import { registerEscapeLayer } from '../../escapeStack';
  import { toAttachableLinearIssue } from '../../linearPane';
  import { issueToPreviewData } from '../../linearMentions';
  import { listenOutsideClick } from '../../outsideClick';
  import { store } from '../../stores/app.svelte';
  import type { LinearAssignedIssue, LinearIssue } from '../../types';
  import LinearIssuePreviewCard from '../LinearIssuePreviewCard.svelte';
  import { Button, Spinner } from '../ui';

  /** The parent keys this component by issue, so a late response can't fill another row's popover. */
  let {
    issue,
    anchorEl,
    paneEl,
    onStart,
    onClose
  }: {
    issue: LinearAssignedIssue;
    anchorEl: HTMLElement;
    paneEl: HTMLElement;
    onStart: (issue: LinearIssue) => void;
    onClose: (restoreFocus: boolean) => void;
  } = $props();

  const VIEWPORT_PADDING = 8;
  const uid = $props.id();
  // The parent clears its selection before this unmounts, so a focusout while closing can't read the prop.
  const rowEl = untrack(() => anchorEl);

  let panelEl = $state<HTMLDivElement | null>(null);
  let detail = $state<LinearIssue | null>(null);
  let failed = $state(false);
  let left = $state(0);
  let top = $state(0);

  const attachable = $derived({ ...toAttachableLinearIssue(issue), ...detail });

  onMount(() => {
    panelEl?.focus({ preventScroll: true });
    void loadDetail();
  });

  async function loadDetail() {
    try {
      detail = (await api.getLinearIssue(issue.identifier)).issue;
    } catch {
      failed = true;
    }
  }

  function updatePosition() {
    if (!panelEl || !rowEl.isConnected) return;
    const paneRect = paneEl.getBoundingClientRect();
    const rowRect = rowEl.getBoundingClientRect();
    const maxLeft = window.innerWidth - panelEl.offsetWidth - VIEWPORT_PADDING;
    const maxTop = window.innerHeight - panelEl.offsetHeight - VIEWPORT_PADDING;
    left = Math.max(VIEWPORT_PADDING, Math.min(paneRect.right + VIEWPORT_PADDING, maxLeft));
    top = Math.max(VIEWPORT_PADDING, Math.min(rowRect.top - VIEWPORT_PADDING, maxTop));
  }

  function handleFocusOut(e: FocusEvent) {
    const next = e.relatedTarget;
    if (!(next instanceof Node) || panelEl?.contains(next) || rowEl.contains(next)) return;
    onClose(false);
  }

  $effect(() => registerEscapeLayer(`orch-linear-popover-${uid}`, () => onClose(true)));

  $effect(() =>
    listenOutsideClick(
      () => [panelEl, rowEl],
      () => onClose(false)
    )
  );

  $effect(() => {
    const panel = panelEl;
    if (!panel) return;
    updatePosition();
    window.addEventListener('resize', updatePosition);
    window.addEventListener('scroll', updatePosition, true);
    const observer = new ResizeObserver(updatePosition);
    observer.observe(panel);
    return () => {
      window.removeEventListener('resize', updatePosition);
      window.removeEventListener('scroll', updatePosition, true);
      observer.disconnect();
    };
  });
</script>

<div
  bind:this={panelEl}
  class="linear-popover"
  role="dialog"
  aria-label={`Linear issue ${issue.identifier} preview`}
  tabindex="-1"
  style:left="{left}px"
  style:top="{top}px"
  onfocusout={handleFocusOut}
>
  {#if detail}
    <LinearIssuePreviewCard preview={issueToPreviewData(attachable)} showOpenLink full />
  {:else}
    <span class="pop-key">{issue.identifier}</span>
    <h4>{issue.title}</h4>
    {#if failed}
      <p role="status">Couldn’t load the description.</p>
    {:else}
      <p class="pop-loading">
        <Spinner size={10} label="Loading description" />
        <span aria-hidden="true">Loading description…</span>
      </p>
    {/if}
  {/if}

  <div class="pop-actions">
    {#if !detail && issue.url}
      <Button size="xs" variant="secondary" onclick={() => store.openExternalUrl(issue.url)}>
        Open
      </Button>
    {/if}
    <Button size="xs" variant="primary" onclick={() => onStart(attachable)}>Start</Button>
  </div>
</div>

<style>
  .linear-popover {
    position: fixed;
    z-index: var(--z-popover);
    display: flex;
    flex-direction: column;
    width: 320px;
    max-width: calc(100vw - 16px);
    max-height: min(480px, calc(100vh - 16px));
    padding: 12px 14px;
    overflow-y: auto;
    overscroll-behavior: contain;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-lg);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-pop);
    color: var(--text-primary);
    outline: none;
    animation: linear-pop-in var(--dur-fast) var(--ease-out);
  }

  .linear-popover:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .pop-key {
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  h4 {
    margin: 4px 0 6px;
    font-size: var(--text-base);
    font-weight: 600;
  }

  p {
    margin: 0;
    color: var(--text-secondary);
    font-size: var(--text-sm);
  }

  .pop-loading {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .pop-actions {
    display: flex;
    flex-shrink: 0;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 12px;
  }

  @keyframes linear-pop-in {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .linear-popover {
      animation: none;
    }
  }
</style>
