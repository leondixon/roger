<script lang="ts">
  import { onDestroy } from 'svelte';
  import {
    AlertCircle,
    FileText,
    GitBranch,
    Hash,
    MessageSquareText,
    MessagesSquare,
    Paperclip,
    Quote,
    RotateCcw,
    Ticket,
    X
  } from 'lucide-svelte';
  import LinearIssueHoverPreview from '../LinearIssueHoverPreview.svelte';
  import ThreadHoverPreview from '../orchestrator/ThreadHoverPreview.svelte';
  import { Spinner } from '../ui';
  import { resolveAttachmentUrl } from '../../api';
  import { extractLinearPreviewFromContextItem } from '../../linearMentions';
  import { CREW_BOT_DEFS } from '../../orchestratorCrew';
  import { extractThreadPreviewFromContextItem } from '../../threadContext';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type { AttachedContextItem } from '../../types';
  import type { ComposerAttachment } from './types';

  interface Props {
    /** The input these belong to. */
    draftKey: string;
    contextItems: AttachedContextItem[];
    attachments: ComposerAttachment[];
    onRemoveContextItem?: (id: string) => void;
    onOpenThread?: (taskId: string) => void;
    onRetryAttachment: (key: string) => void;
    onRemoveAttachment: (key: string) => void;
  }

  let {
    draftKey,
    contextItems,
    attachments,
    onRemoveContextItem,
    onOpenThread,
    onRetryAttachment,
    onRemoveAttachment
  }: Props = $props();

  function handleRemoveContextItem(id: string) {
    onRemoveContextItem?.(id);
  }

  function handleLinearPillClick(
    e: MouseEvent,
    url: string | null | undefined,
    fallback: (e: MouseEvent) => void
  ) {
    if ((e.metaKey || e.ctrlKey) && url) {
      e.preventDefault();
      e.stopPropagation();
      store.openExternalUrl(url);
      return;
    }
    fallback(e);
  }

  const imageGallery = $derived(
    attachments.flatMap((item) => (item.isImage && item.attachment ? [item.attachment] : []))
  );

  let flashIds = $state<Record<string, boolean>>({});
  let knownIds: Set<string> | null = null;
  let lastDraftKey: string | undefined;
  const flashTimers = new Set<ReturnType<typeof setTimeout>>();

  // Flash context pills added from elsewhere (e.g. a thread card) so the user sees where they went.
  $effect(() => {
    const ids = contextItems.map((item) => item.id);
    if (lastDraftKey !== draftKey) {
      lastDraftKey = draftKey;
      knownIds = new Set(ids);
      flashIds = {};
      return;
    }
    if (knownIds) {
      const added = ids.filter((id) => !knownIds!.has(id));
      if (added.length > 0) {
        flashIds = { ...flashIds, ...Object.fromEntries(added.map((id) => [id, true])) };
        const timer = setTimeout(() => {
          flashTimers.delete(timer);
          const next = { ...flashIds };
          for (const id of added) delete next[id];
          flashIds = next;
        }, 1000);
        flashTimers.add(timer);
      }
    }
    knownIds = new Set(ids);
  });

  onDestroy(() => {
    for (const timer of flashTimers) clearTimeout(timer);
    flashTimers.clear();
  });
</script>

{#if contextItems.length > 0}
  <div class="ctx-strip" role="group" aria-label="Attached context items">
    {#each contextItems as item (item.id)}
      {#if item.kind === 'thread'}
        {@const liveTask = orchestratorStore.taskById[item.ref_id] ?? null}
        {@const threadPreview = extractThreadPreviewFromContextItem(item, {
          task: liveTask,
          pendingDecisions: liveTask
            ? orchestratorStore.pendingDecisions.filter((d) => d.task_id === liveTask.id).length
            : undefined
        })}
        <div
          class="ctx-card ctx-thread"
          class:ctx-flash={flashIds[item.id]}
          style:--thread-accent={threadPreview.accent}
        >
          <ThreadHoverPreview {item} {onOpenThread}>
            {#snippet trigger(props)}
              <button
                type="button"
                class="ctx-thread-main"
                aria-label={`Inspect thread ${props.preview.title}`}
                aria-expanded={props.open}
                onmouseenter={props.onmouseenter}
                onmouseleave={props.onmouseleave}
                onfocus={props.onfocus}
                onblur={props.onblur}
                onclick={props.onclick}
              >
                <span class="ctx-thread-indicator" aria-hidden="true">
                  {#if props.preview.botId && props.preview.palette}
                    {@const def = CREW_BOT_DEFS[props.preview.botId]}
                    <span class="ctx-thread-bot-badge">
                      <svg viewBox="0 0 16 16" shape-rendering="crispEdges">
                        {#each def.rects as rect, i (i)}
                          <rect
                            x={rect.x}
                            y={rect.y}
                            width={rect.width}
                            height={rect.height}
                            fill={props.preview.palette[rect.ink]}
                          />
                        {/each}
                      </svg>
                    </span>
                  {:else}
                    <span
                      class="ctx-thread-dot"
                      class:live={props.preview.statusTone === 'live'}
                    ></span>
                  {/if}
                </span>
                <span class="ctx-thread-title">{props.preview.title}</span>
              </button>
            {/snippet}
          </ThreadHoverPreview>
          <button
            type="button"
            class="chip-remove ctx-thread-remove"
            onclick={(e) => {
              e.stopPropagation();
              handleRemoveContextItem(item.id);
            }}
            aria-label={`Remove thread context ${item.title}`}
          >
            <X size={12} />
          </button>
        </div>
      {:else}
        <div
          class="ctx-card"
          class:ctx-wide={item.kind === 'quote' || item.kind === 'side_chat' || item.kind === 'doc_comments'}
          class:ctx-flash={flashIds[item.id]}
          title={item.kind === 'linear' ? undefined : item.snippet}
        >
          <span class="ctx-icon" aria-hidden="true">
            {#if item.kind === 'linear'}
              <Ticket size={12} />
            {:else if item.kind === 'slack'}
              <Hash size={12} />
            {:else if item.kind === 'diff'}
              <GitBranch size={12} />
            {:else if item.kind === 'quote'}
              <Quote size={12} />
            {:else if item.kind === 'side_chat'}
              <MessagesSquare size={12} />
            {:else if item.kind === 'doc_comments'}
              <MessageSquareText size={12} />
            {:else}
              <FileText size={12} />
            {/if}
          </span>
          {#if item.kind === 'linear'}
            <LinearIssueHoverPreview preview={extractLinearPreviewFromContextItem(item)}>
              {#snippet trigger(props)}
                <button
                  type="button"
                  class="ctx-info ctx-open"
                  aria-label={`Preview Linear issue ${item.title}`}
                  aria-expanded={props.open}
                  onmouseenter={props.onmouseenter}
                  onmouseleave={props.onmouseleave}
                  onfocus={props.onfocus}
                  onblur={props.onblur}
                  onclick={(e) => handleLinearPillClick(e, item.url, props.onclick)}
                >
                  <span class="ctx-title">{item.title}</span>
                  {#if item.subtitle}
                    <span class="ctx-sub">{item.subtitle}</span>
                  {/if}
                </button>
              {/snippet}
            </LinearIssueHoverPreview>
          {:else if item.kind === 'doc_comments' && item.ref_id}
            <button
              type="button"
              class="ctx-info ctx-open"
              aria-label={`Open ${item.title} in document viewer`}
              title={item.snippet}
              onclick={() => void store.openDocFile(item.ref_id)}
            >
              <span class="ctx-title">{item.title}</span>
              {#if item.subtitle}
                <span class="ctx-sub">{item.subtitle}</span>
              {/if}
            </button>
          {:else}
            <span class="ctx-info">
              <span class="ctx-title">{item.title}</span>
              {#if item.subtitle}
                <span class="ctx-sub">{item.subtitle}</span>
              {/if}
            </span>
          {/if}
          <button
            type="button"
            class="chip-remove"
            onclick={() => handleRemoveContextItem(item.id)}
            aria-label={`Remove context ${item.title}`}
          >
            <X size={12} />
          </button>
        </div>
      {/if}
    {/each}
  </div>
{/if}

{#if attachments.length > 0}
  <div class="att-strip" role="group" aria-label="Pending attachments">
    {#each attachments as item (item.key)}
      {@const thumbSrc =
        item.previewUrl ?? (item.attachment ? resolveAttachmentUrl(item.attachment.url) : null)}
      <div
        class="att-chip"
        class:uploading={item.uploading}
        class:failed={Boolean(item.error)}
        aria-busy={item.uploading ? 'true' : undefined}
        title={item.error ? `Upload failed: ${item.error}` : undefined}
      >
        {#if item.isImage && item.attachment && !item.error}
          {@const image = item.attachment}
          <button
            type="button"
            class="att-open"
            onclick={() => store.openLightbox(image, imageGallery)}
            aria-label={`Open ${item.name}`}
          >
            <img src={thumbSrc} alt="" class="att-thumb" />
            <span class="att-name">{item.name}</span>
          </button>
        {:else}
          {#if item.error}
            <AlertCircle size={12} class="att-fail-ico" aria-hidden="true" />
          {:else if item.isImage && thumbSrc}
            <img src={thumbSrc} alt={item.name} class="att-thumb" />
          {:else if item.uploading}
            <Spinner size={12} />
          {:else}
            <Paperclip size={12} />
          {/if}
          <span class="att-name">{item.name}</span>
        {/if}
        {#if item.error}
          <span class="sr-only">upload failed</span>
          {#if item.upload}
            <button
              type="button"
              class="att-retry"
              onclick={() => onRetryAttachment(item.key)}
              aria-label={`Retry uploading ${item.name}`}
              title="Retry upload"
            >
              <RotateCcw size={11} aria-hidden="true" />
              <span>Retry</span>
            </button>
          {/if}
        {/if}
        <button
          type="button"
          class="chip-remove"
          onclick={() => onRemoveAttachment(item.key)}
          aria-label={`Remove ${item.name}`}
        >
          <X size={12} />
        </button>
      </div>
    {/each}
  </div>
{/if}

<style>
  .ctx-strip,
  .att-strip {
    position: relative;
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .ctx-card {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 8px;
    border-radius: 9px;
    background: var(--accent-soft);
    font-size: 12px;
    color: var(--text-primary);
    max-width: 260px;
  }

  .ctx-card.ctx-wide {
    max-width: 340px;
  }

  /* Hover-matched industrial thread chip mirroring the Threads dock hover styling */
  .ctx-card.ctx-thread {
    position: relative;
    padding: 3px 6px 3px 6px;
    border-radius: var(--radius-sm);
    max-width: 280px;
    background:
      repeating-linear-gradient(
        -45deg,
        color-mix(in srgb, var(--thread-accent) 16%, transparent) 0 4px,
        color-mix(in srgb, var(--thread-accent) 4%, transparent) 4px 8px
      ),
      color-mix(in srgb, var(--thread-accent) 8%, var(--bg-chat));
    box-shadow:
      inset 0 0 0 1px color-mix(in srgb, var(--thread-accent) 58%, transparent),
      0 0 10px color-mix(in srgb, var(--thread-accent) 18%, transparent);
    color: var(--text-strong);
    transition:
      box-shadow var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out);
  }

  .ctx-card.ctx-thread:hover,
  .ctx-card.ctx-thread:focus-within {
    box-shadow:
      inset 0 0 0 1px color-mix(in srgb, var(--thread-accent) 82%, transparent),
      0 0 14px color-mix(in srgb, var(--thread-accent) 28%, transparent);
  }

  .ctx-card.ctx-thread::before,
  .ctx-card.ctx-thread::after {
    content: '';
    position: absolute;
    width: 5px;
    height: 5px;
    border-radius: 0;
    pointer-events: none;
  }

  .ctx-card.ctx-thread::before {
    top: 0;
    left: 0;
    border-top: 1.5px solid var(--thread-accent);
    border-left: 1.5px solid var(--thread-accent);
  }

  .ctx-card.ctx-thread::after {
    right: 0;
    bottom: 0;
    border-right: 1.5px solid var(--thread-accent);
    border-bottom: 1.5px solid var(--thread-accent);
  }

  .ctx-thread-main {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    max-width: 230px;
    padding: 0;
    border: none;
    border-radius: 3px;
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .ctx-thread-main:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }

  .ctx-thread-indicator {
    width: 15px;
    height: 15px;
    flex: 0 0 15px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .ctx-thread-bot-badge {
    width: 22px;
    height: 22px;
    border-radius: 50%;
    background: #151619;
    border: 1px solid color-mix(in srgb, var(--thread-accent) 75%, transparent);
    box-shadow: 0 0 6px color-mix(in srgb, var(--thread-accent) 42%, transparent);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .ctx-thread-bot-badge svg {
    width: 16px;
    height: 16px;
    display: block;
  }

  .ctx-thread-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--thread-accent);
    box-shadow: 0 0 6px color-mix(in srgb, var(--thread-accent) 65%, transparent);
  }

  .ctx-thread-dot.live {
    animation: ctx-thread-pulse 1.8s var(--ease-in-out) infinite;
  }

  .ctx-thread-title {
    font-size: var(--text-xs);
    font-weight: 500;
    color: var(--text-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ctx-thread-remove {
    color: var(--text-secondary);
  }

  .ctx-thread-remove:hover {
    color: var(--text-strong);
  }

  @keyframes ctx-thread-pulse {
    0%,
    100% {
      opacity: 1;
    }
    50% {
      opacity: 0.35;
    }
  }

  .ctx-open {
    padding: 0;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
    border-radius: 4px;
  }

  .ctx-open:hover .ctx-title {
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .ctx-open:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }

  .ctx-icon {
    color: var(--accent-text);
    display: inline-flex;
    flex-shrink: 0;
  }

  .ctx-info {
    display: inline-flex;
    align-items: baseline;
    gap: 5px;
    min-width: 0;
  }

  .ctx-title {
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ctx-sub {
    font-size: 11px;
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ctx-card.ctx-flash {
    animation: ctx-flash 1s ease-out;
  }

  @keyframes ctx-flash {
    0%,
    40% {
      box-shadow: 0 0 0 2px var(--accent-color);
    }
    100% {
      box-shadow: 0 0 0 0 transparent;
    }
  }

  .att-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 8px;
    border-radius: 8px;
    background: var(--bg-surface-hover);
    font-size: 12px;
    color: var(--text-primary);
    transition: opacity var(--motion-fast, 120ms) var(--ease-out, cubic-bezier(0.2, 0.8, 0.2, 1));
  }

  .att-chip.uploading {
    opacity: 0.72;
  }

  .att-chip.failed {
    background: color-mix(in srgb, var(--danger) 10%, transparent);
    color: var(--danger);
  }

  .att-chip :global(.att-fail-ico) {
    color: var(--danger);
    flex-shrink: 0;
  }

  .att-open {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 0;
    border: none;
    border-radius: 4px;
    background: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  .att-open:hover .att-name {
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .att-open:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }

  .att-thumb {
    width: 22px;
    height: 22px;
    border-radius: 4px;
    object-fit: cover;
  }

  .att-name {
    max-width: 140px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .att-retry {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 1px 6px;
    border-radius: 6px;
    border: none;
    background: var(--danger-soft);
    color: var(--danger);
    font-size: 11px;
    font-weight: 600;
    cursor: pointer;
  }

  .att-retry:hover {
    background: color-mix(in srgb, var(--danger) 16%, transparent);
  }

  .chip-remove {
    border: none;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    padding: 0;
    display: inline-flex;
  }

  .chip-remove:hover {
    color: var(--text-primary);
  }

  @media (prefers-reduced-motion: reduce) {
    .ctx-card.ctx-flash {
      animation: none;
      outline: 2px solid var(--focus-ring);
    }
    .ctx-thread-dot.live {
      animation: none;
    }
  }
</style>
