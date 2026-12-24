<script lang="ts">
  import { ExternalLink, Tag, Ticket, User } from 'lucide-svelte';
  import { Badge } from './ui';
  import {
    truncateMarkdownPreview,
    truncatePreviewText,
    type LinearIssuePreviewData
  } from '../linearMentions';
  import { handleMarkdownClickEvent, renderMarkdown } from '../markdown';
  import { store } from '../stores/app.svelte';
  import { linearTicketStatus, originalStatusName } from '../ticketStatus';
  import { useFileThread } from './orchestrator/fileThread';
  import TicketStatusPill from './TicketStatusPill.svelte';

  interface Props {
    preview: LinearIssuePreviewData;
    maxTitleChars?: number;
    maxDescriptionChars?: number;
    showOpenLink?: boolean;
    compact?: boolean;
    /** Show the whole title and description; the parent's max-height decides when the description scrolls. */
    full?: boolean;
  }

  let {
    preview,
    maxTitleChars = 140,
    maxDescriptionChars = 2400,
    showOpenLink = false,
    compact = false,
    full = false
  }: Props = $props();

  const fileThread = useFileThread();

  const truncatedTitle = $derived(truncatePreviewText(preview.title, full ? Infinity : maxTitleChars));
  const truncatedDesc = $derived(
    truncateMarkdownPreview(preview.description, full ? Infinity : maxDescriptionChars)
  );
  const renderedDescHtml = $derived(
    truncatedDesc.text ? renderMarkdown(truncatedDesc.text) : ''
  );
  const ticketStatus = $derived(
    linearTicketStatus({ type: preview.statusType, name: preview.status })
  );
  const originalStatus = $derived(originalStatusName(ticketStatus, preview.status));
  const visibleLabels = $derived(preview.labels.slice(0, 3));
  const extraLabelCount = $derived(Math.max(0, preview.labels.length - visibleLabels.length));
  const hasFooter = $derived(
    Boolean(preview.assignee) ||
      visibleLabels.length > 0 ||
      Boolean(showOpenLink && preview.url)
  );

  function handleDescClick(e: MouseEvent) {
    handleMarkdownClickEvent(e, {
      onOpenUrl: (url) => {
        store.openExternalUrl(url);
      },
      onOpenFile: (filePath, lineStart, lineEnd) => {
        void store.openDocFile(filePath, lineStart, lineEnd, fileThread());
      },
      onOpenImage: (imgEl) => {
        const src = imgEl.getAttribute('src') || imgEl.currentSrc || imgEl.src;
        if (!src) return;
        const label = imgEl.alt?.trim() || 'Image';
        const item = {
          id: `linear-img:${preview.code}:${src}`,
          filename: label,
          original_name: label,
          mime: 'image/png',
          size: 0,
          url: src,
          is_image: true,
          created_at: new Date().toISOString()
        };
        store.openLightbox(item, [item]);
      }
    });
  }
</script>

<div class="lip-card" class:compact class:full>
  <div class="lip-meta">
    <span class="lip-code">
      <Ticket size={11} aria-hidden="true" />
      <span>{preview.code}</span>
    </span>
    {#if preview.status}
      <TicketStatusPill status={ticketStatus} name={preview.status} />
      {#if originalStatus}
        <span class="lip-original">{originalStatus}</span>
      {/if}
    {/if}
    {#if preview.priority}
      <Badge
        size="xs"
        variant="outline"
        tone={/urgent|high/i.test(preview.priority) ? 'warning' : 'neutral'}
      >
        {preview.priority}
      </Badge>
    {/if}
  </div>

  <div class="lip-title" title={full ? undefined : preview.title}>{truncatedTitle.text}</div>

  {#if renderedDescHtml}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="lip-desc md-content" onclick={handleDescClick}>
      {@html renderedDescHtml}
    </div>
  {:else}
    <p class="lip-desc lip-empty">No description</p>
  {/if}

  {#if hasFooter}
    <div class="lip-footer">
      {#if preview.assignee}
        <span class="lip-meta-chip" title={`Assignee: ${preview.assignee}`}>
          <User size={10} aria-hidden="true" />
          <span>{preview.assignee}</span>
        </span>
      {/if}
      {#each visibleLabels as label (label)}
        <span class="lip-meta-chip">
          <Tag size={10} aria-hidden="true" />
          <span>{label}</span>
        </span>
      {/each}
      {#if extraLabelCount > 0}
        <span class="lip-meta-chip">+{extraLabelCount}</span>
      {/if}
      {#if showOpenLink && preview.url}
        <button
          type="button"
          class="lip-ext-btn"
          onclick={() => {
            if (preview.url) store.openExternalUrl(preview.url);
          }}
        >
          <ExternalLink size={10} aria-hidden="true" />
          <span>Open</span>
        </button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .lip-card {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }

  .lip-card.compact {
    gap: 4px;
  }

  .lip-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px;
    min-width: 0;
  }

  .lip-original {
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .lip-code {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 600;
    color: var(--accent-text);
    white-space: nowrap;
  }

  .lip-title {
    font-size: 13px;
    font-weight: 600;
    color: var(--text-strong);
    line-height: 1.35;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    word-break: break-word;
  }

  .lip-card.compact .lip-title {
    font-size: 12.5px;
    -webkit-line-clamp: 1;
    line-clamp: 1;
  }

  .lip-desc {
    margin: 0;
    font-size: 12px;
    line-height: 1.45;
    color: var(--text-secondary);
    word-break: break-word;
    max-height: 132px;
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  .lip-card.compact .lip-desc {
    max-height: 68px;
  }

  .lip-card.full {
    flex: 0 1 auto;
    min-height: 0;
  }

  .lip-card.full > * {
    flex-shrink: 0;
  }

  .lip-card.full .lip-title {
    display: block;
    -webkit-line-clamp: none;
    line-clamp: none;
    overflow: visible;
  }

  .lip-card.full .lip-desc {
    flex-shrink: 1;
    min-height: 0;
    max-height: none;
    margin-right: -8px;
    padding-right: 8px;
  }

  .lip-desc :global(:is(h1, h2, h3, h4, h5, h6)) {
    margin: 7px 0 3px;
    font-weight: 600;
    line-height: 1.3;
    color: var(--text-primary);
  }

  .lip-desc :global(h1) {
    font-size: 12.5px;
  }

  .lip-desc :global(h2) {
    font-size: 12px;
  }

  .lip-desc :global(:is(h3, h4, h5, h6)) {
    font-size: 11.5px;
  }

  .lip-desc :global(> :first-child) {
    margin-top: 0;
  }

  .lip-desc :global(> :last-child) {
    margin-bottom: 0;
  }

  .lip-desc :global(p) {
    margin: 0 0 5px;
  }

  .lip-desc :global(p:last-child) {
    margin-bottom: 0;
  }

  .lip-desc :global(:is(ul, ol)) {
    margin: 3px 0 5px;
    padding-left: 16px;
  }

  .lip-desc :global(li + li) {
    margin-top: 2px;
  }

  .lip-desc :global(.task-list) {
    padding-left: 2px;
  }

  .lip-desc :global(.task-list-item) {
    gap: 5px;
  }

  .lip-desc :global(code) {
    font-size: 11px;
    padding: 0.5px 4px;
    border-radius: 4px;
  }

  .lip-desc :global(.code-block) {
    margin: 4px 0;
    border-radius: 6px;
  }

  .lip-desc :global(.code-header) {
    display: none;
  }

  .lip-desc :global(pre) {
    margin: 4px 0;
    padding: 6px 8px;
    border-radius: 6px;
  }

  .lip-desc :global(pre code) {
    font-size: 11px;
    line-height: 1.4;
    padding: 0;
  }

  .lip-desc :global(blockquote) {
    margin: 4px 0;
    padding: 3px 8px;
  }

  .lip-desc :global(.md-alert) {
    margin: 4px 0;
    padding: 6px 8px;
    gap: 3px;
  }

  .lip-desc :global(.md-alert-title) {
    font-size: 11px;
  }

  .lip-desc :global(.md-alert-body) {
    font-size: 11.5px;
    line-height: 1.4;
  }

  .lip-desc :global(hr) {
    margin: 6px 0;
  }

  .lip-desc :global(table) {
    font-size: 11px;
    margin: 4px 0;
  }

  .lip-desc :global(:is(th, td)) {
    padding: 3px 6px;
  }

  .lip-desc :global(img.md-img) {
    max-height: 110px;
    object-fit: contain;
    margin: 4px 0;
  }

  .lip-desc.lip-empty {
    color: var(--text-muted);
    font-style: italic;
    overflow: visible;
  }

  .lip-footer {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    padding-top: 4px;
    border-top: 1px solid var(--border-subtle);
  }

  .lip-meta-chip {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-size: 11px;
    color: var(--text-muted);
    max-width: 130px;
    min-width: 0;
  }

  .lip-meta-chip span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .lip-ext-btn {
    margin-left: auto;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 2px 6px;
    border-radius: 6px;
    border: none;
    background: var(--bg-surface);
    color: var(--accent-text);
    font-size: 11px;
    font-weight: 500;
    font-family: inherit;
    cursor: pointer;
    transition: background var(--dur-fast) var(--ease-out);
  }

  .lip-ext-btn:hover {
    background: var(--bg-surface-hover);
  }

  .lip-ext-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }
</style>
