<script lang="ts">
  import { onDestroy } from 'svelte';
  import { issueUrl } from '../linearIssueLinks';
  import { issueToPreviewData } from '../linearMentions';
  import { linearStatusColor } from '../linearStatusColor';
  import { isThreadRef } from '../markdownInline';
  import { store } from '../stores/app.svelte';
  import { orchestratorStore } from '../stores/orchestrator.svelte';
  import { statusRefStore } from '../stores/statusRefs.svelte';
  import { buildThreadContextItem } from '../threadContext';
  import { describeThreadStatus } from '../threadStatus';
  import type { StatusRefTone } from '../types';
  import LinearIssueHoverPreview from './LinearIssueHoverPreview.svelte';
  import ThreadHoverPreview from './orchestrator/ThreadHoverPreview.svelte';

  interface Props {
    refId: string;
    /** The name as written, shown until something better is known. */
    label: string;
    /** False inside radios, buttons and links, where nothing may be nested. */
    interactive?: boolean;
  }

  interface ChipView {
    name: string;
    status: string | null;
    tone: StatusRefTone | undefined;
    gone: boolean;
  }

  interface TriggerProps {
    onmouseenter: () => void;
    onmouseleave: () => void;
    onfocus: () => void;
    onblur: (e: FocusEvent) => void;
  }

  const FLASH_MS = 900;

  let { refId, label, interactive = true }: Props = $props();

  const isThread = $derived(isThreadRef(refId));
  const task = $derived(isThread ? (orchestratorStore.taskById[refId] ?? null) : null);
  const answer = $derived(statusRefStore.items[refId]);

  const view = $derived.by((): ChipView => {
    if (task) {
      const { label: status, tone } = describeThreadStatus(task);
      return { name: task.title, status, tone, gone: false };
    }
    if (!answer || answer.found === 'unavailable') {
      return { name: label, status: null, tone: undefined, gone: false };
    }
    return {
      name: isThread ? (answer.title ?? label) : label,
      status: answer.label,
      tone: answer.tone,
      gone: answer.found !== 'live'
    };
  });
  const linearColor = $derived(
    !isThread && answer?.found === 'live' && answer.issue ? linearStatusColor(answer.issue) : null
  );
  const spoken = $derived(view.status === null ? undefined : `${view.name}, status: ${view.status}`);
  const threadItem = $derived(interactive && task ? buildThreadContextItem(task) : null);
  const url = $derived(
    interactive && !isThread && !view.gone
      ? (answer?.issue?.url ?? issueUrl(refId))
      : undefined
  );
  const issuePreview = $derived(
    view.status !== null && answer?.issue ? issueToPreviewData(answer.issue) : null
  );

  $effect(() => {
    if (!isThreadRef(refId)) return statusRefStore.watch(refId);
  });

  $effect(() => {
    if (isThread && !task && orchestratorStore.loaded) statusRefStore.lookupThread(refId);
  });

  let flashing = $state(false);
  let shownStatus: string | null = null;
  let flashTimer: ReturnType<typeof setTimeout> | null = null;

  function stopFlashTimer() {
    if (flashTimer !== null) clearTimeout(flashTimer);
    flashTimer = null;
  }

  $effect(() => {
    const status = view.status;
    if (status === null) return;
    if (shownStatus !== null && shownStatus !== status) {
      stopFlashTimer();
      flashing = true;
      flashTimer = setTimeout(() => (flashing = false), FLASH_MS);
    }
    shownStatus = status;
  });

  onDestroy(stopFlashTimer);

  function openThread(taskId: string) {
    const open = orchestratorStore.modalTarget;
    const showing =
      open && 'taskId' in open && open.taskId === taskId;
    if (!showing) store.openThreadInspector(taskId);
  }
</script>

<!-- No whitespace inside a chip: its text must be exactly the name, for selecting and quoting. -->
{#snippet content()}<span class="sc-name">{view.name}</span>{/snippet}

{#snippet issueLink(trigger?: TriggerProps)}<a class="status-chip issue-link" class:sc-flash={flashing} class:sc-linear={linearColor !== null} style:--sc-color={linearColor} href={url} target="_blank" rel="noopener noreferrer" data-md-link="true" data-status={view.status} data-tone={view.tone} aria-label={spoken} onmouseenter={trigger?.onmouseenter} onmouseleave={trigger?.onmouseleave} onfocus={trigger?.onfocus} onblur={trigger?.onblur}>{@render content()}</a>{/snippet}

{#if threadItem}<span class="sc-wrap"><ThreadHoverPreview item={threadItem} onOpenThread={openThread}>{#snippet trigger(props)}<button type="button" class="status-chip" class:sc-flash={flashing} data-status={view.status} data-tone={view.tone} aria-label={spoken} onmouseenter={props.onmouseenter} onmouseleave={props.onmouseleave} onfocus={props.onfocus} onblur={props.onblur} onclick={props.onclick}>{@render content()}</button>{/snippet}</ThreadHoverPreview></span>{:else if url && issuePreview}<span class="sc-wrap"><LinearIssueHoverPreview preview={issuePreview}>{#snippet trigger(props)}{@render issueLink(props)}{/snippet}</LinearIssueHoverPreview></span>{:else if url}{@render issueLink()}{:else}<span class="status-chip" class:sc-gone={view.gone} class:sc-flash={flashing} class:sc-linear={linearColor !== null} style:--sc-color={linearColor} data-status={view.status} data-tone={view.tone} aria-label={spoken}>{@render content()}</span>{/if}

<style>
  /* Nothing here may be flex or grid: selected text would gain line breaks around the name. */
  .sc-wrap :global(:is(.thp-anchor, .lip-anchor)) {
    display: inline;
  }

  /*
   * The preview sits beside its trigger, so it would inherit a heading's or cell's typography, and
   * a selection running past the chip would take the preview's text with it.
   */
  .sc-wrap :global(:is(.thp-popover, .lip-popover)) {
    font-size: 13px;
    font-style: normal;
    font-weight: 400;
    letter-spacing: normal;
    line-height: 1.45;
    text-align: left;
    user-select: none;
    white-space: normal;
  }

  .status-chip[data-status] {
    display: inline-block;
    box-sizing: border-box;
    max-width: 100%;
    margin: 0;
    padding: 0 7px;
    border: 1px solid var(--border-medium);
    border-radius: 6px;
    background: var(--bg-surface-hover);
    color: var(--text-primary);
    font-family: inherit;
    font-size: 12.5px;
    font-style: normal;
    font-weight: 500;
    letter-spacing: normal;
    line-height: 19px;
    text-align: left;
    text-decoration: none;
    vertical-align: middle;
    user-select: inherit;
  }

  .status-chip[data-status]::before {
    content: '';
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 5px;
    border-radius: 50%;
    background: var(--sc-tone);
    vertical-align: 1px;
  }

  /* Generated content, so selecting, copying and quoting pick up the name alone. */
  .status-chip[data-status]::after {
    content: attr(data-status);
    margin-left: 5px;
    color: var(--sc-tone);
    font-size: 11.5px;
    white-space: nowrap;
  }

  .status-chip[data-tone='live'],
  .status-chip[data-tone='done'] {
    --sc-tone: var(--success);
  }

  .status-chip[data-tone='warn'] {
    --sc-tone: var(--warning);
  }

  .status-chip[data-tone='fail'] {
    --sc-tone: var(--danger);
  }

  .status-chip[data-tone='muted'] {
    --sc-tone: var(--text-muted);
  }

  .status-chip.sc-linear[data-status] {
    border-color: color-mix(in srgb, var(--sc-color) 30%, var(--border-medium));
    background: color-mix(in srgb, var(--sc-color) 12%, var(--bg-surface-hover));
  }

  .status-chip.sc-linear[data-status]::before {
    background: color-mix(in srgb, var(--sc-color) 68%, var(--text-primary));
  }

  .status-chip.sc-linear[data-status]::after {
    color: color-mix(in srgb, var(--sc-color) 55%, var(--text-primary));
  }

  :global(:root[data-theme='light']) .status-chip.sc-linear[data-status]::before {
    background: color-mix(in srgb, var(--sc-color) 50%, var(--text-primary));
  }

  :global(:root[data-theme='light']) .status-chip.sc-linear[data-status]::after {
    color: color-mix(in srgb, var(--sc-color) 35%, var(--text-primary));
  }

  button.status-chip {
    cursor: pointer;
  }

  button.status-chip:hover,
  a.status-chip[data-status]:hover {
    border-color: var(--text-muted);
  }

  button.status-chip:focus-visible,
  a.status-chip:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .status-chip.sc-gone[data-status] {
    border-style: dashed;
    background: transparent;
    color: var(--text-secondary);
  }

  /* A percentage would be measured against the chip's own shrink-to-fit width. */
  .status-chip[data-status] .sc-name {
    display: inline-block;
    max-width: min(28ch, 40vw);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    vertical-align: bottom;
  }

  .status-chip[data-tone='live']::before {
    animation: sc-pulse 1.8s var(--ease-in-out) infinite;
  }

  .status-chip.sc-flash[data-status] {
    animation: sc-flash 900ms var(--ease-out);
  }

  @keyframes sc-pulse {
    0%,
    100% {
      opacity: 1;
    }
    50% {
      opacity: 0.35;
    }
  }

  @keyframes sc-flash {
    from {
      background: var(--accent-soft);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .status-chip[data-tone='live']::before,
    .status-chip.sc-flash[data-status] {
      animation: none;
    }
  }
</style>
