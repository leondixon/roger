<script lang="ts">
  import { ChevronRight, ExternalLink } from 'lucide-svelte';
  import { api } from '../../api';
  import { issueStateText } from '../../linearMentions';
  import { handleMarkdownClickEvent, renderMarkdown } from '../../markdown';
  import { store } from '../../stores/app.svelte';
  import { linearPaneStore } from '../../stores/linearPane.svelte';
  import { linearTicketStatus } from '../../ticketStatus';
  import type { LinearIssue } from '../../types';
  import TicketStatusPill from '../TicketStatusPill.svelte';
  import { useFileThread } from './fileThread';

  interface Props {
    issueKey: string;
    collapsedByDefault?: boolean;
    resetKey?: string;
  }

  let { issueKey, collapsedByDefault = false, resetKey = '' }: Props = $props();

  const fileThread = useFileThread();

  let expanded = $state(false);
  let loading = $state(false);
  let fetchedIssue = $state<LinearIssue | null>(null);
  let fetchSeq = 0;
  let attemptedKey = '';

  const normalizedKey = $derived(issueKey.trim().toLowerCase());

  const cachedDetail = $derived.by(() => {
    if (!normalizedKey) return null;
    if (fetchedIssue && (fetchedIssue.identifier || fetchedIssue.id).toLowerCase() === normalizedKey) {
      return fetchedIssue;
    }
    return (
      store.linearIssues.find(
        (issue) => (issue.identifier || issue.id || '').toLowerCase() === normalizedKey
      ) ?? null
    );
  });

  const cachedSummary = $derived.by(() => {
    if (!normalizedKey) return null;
    return (
      linearPaneStore.issues.find(
        (issue) => issue.identifier.toLowerCase() === normalizedKey
      ) ?? null
    );
  });

  const resolvedTitle = $derived((cachedDetail?.title || cachedSummary?.title || '').trim());
  const resolvedStateName = $derived(
    (cachedDetail ? issueStateText(cachedDetail) : '') || cachedSummary?.state?.name || ''
  );
  const resolvedStateType = $derived(
    cachedDetail?.status_type || cachedSummary?.state?.type || undefined
  );
  const resolvedStatus = $derived(
    resolvedStateName
      ? linearTicketStatus({ type: resolvedStateType, name: resolvedStateName })
      : null
  );
  const resolvedUrl = $derived(cachedDetail?.url || cachedSummary?.url || null);
  const resolvedDescription = $derived((cachedDetail?.description ?? '').trim());
  const descriptionHtml = $derived(
    resolvedDescription ? renderMarkdown(resolvedDescription) : ''
  );

  $effect(() => {
    void issueKey;
    void resetKey;
    expanded = !collapsedByDefault;
  });

  $effect(() => {
    const key = issueKey.trim();
    const keyLower = key.toLowerCase();
    if (!key) return;
    const hasLoadedDescription = typeof cachedDetail?.description === 'string';
    if (hasLoadedDescription || attemptedKey === keyLower) return;
    if (store.externalStatus && !store.externalStatus.linear.configured) return;

    attemptedKey = keyLower;
    const seq = ++fetchSeq;
    let cancelled = false;
    loading = true;
    api
      .getLinearIssue(key)
      .then((res) => {
        if (cancelled || seq !== fetchSeq || !res?.issue) return;
        fetchedIssue = res.issue;
        store.cacheLinearIssue(res.issue);
      })
      .catch(() => {})
      .finally(() => {
        if (!cancelled && seq === fetchSeq) loading = false;
      });

    return () => {
      cancelled = true;
    };
  });

  function handleDescClick(e: MouseEvent) {
    handleMarkdownClickEvent(e, {
      onOpenUrl: (url) => {
        store.openExternalUrl(url);
      },
      onOpenFile: (filePath, lineStart, lineEnd) => {
        void store.openDocFile(filePath, lineStart, lineEnd, fileThread());
      }
    });
  }
</script>

{#if resolvedTitle}
  <section class="plan-ticket-context" aria-label={`Linear issue ${issueKey}`}>
    <div class="ticket-header">
      <button
        type="button"
        class="ticket-toggle-btn"
        aria-expanded={expanded}
        onclick={() => {
          expanded = !expanded;
        }}
      >
        <span class="ticket-chevron" class:open={expanded} aria-hidden="true">
          <ChevronRight size={13} />
        </span>
        <span class="ticket-key">{issueKey}</span>
        {#if resolvedStateName}
          <TicketStatusPill status={resolvedStatus} name={resolvedStateName} />
        {/if}
        <span class="ticket-title" title={resolvedTitle}>{resolvedTitle}</span>
        {#if !expanded}
          <span class="ticket-hint">Details</span>
        {/if}
      </button>
      {#if resolvedUrl}
        <button
          type="button"
          class="ticket-ext-btn"
          aria-label={`Open ${issueKey} in Linear`}
          title={`Open ${issueKey} in Linear`}
          onclick={() => {
            if (resolvedUrl) store.openExternalUrl(resolvedUrl);
          }}
        >
          <ExternalLink size={12} aria-hidden="true" />
        </button>
      {/if}
    </div>

    {#if expanded && descriptionHtml}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="ticket-desc md-content" onclick={handleDescClick}>
        {@html descriptionHtml}
      </div>
    {:else if expanded && !loading && cachedDetail}
      <p class="ticket-empty">No description</p>
    {/if}
  </section>
{/if}

<style>
  .plan-ticket-context {
    display: flex;
    flex-direction: column;
    min-width: 0;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--text-primary) 2%, transparent);
    overflow: hidden;
  }

  .ticket-header {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
  }

  .ticket-toggle-btn {
    flex: 1 1 auto;
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    padding: 7px 10px;
    border: none;
    background: transparent;
    color: var(--text-primary);
    font-family: inherit;
    font-size: 12px;
    line-height: 1.3;
    text-align: left;
    cursor: pointer;
    transition: background var(--dur-fast) var(--ease-out);
  }

  .ticket-toggle-btn:hover {
    background: color-mix(in srgb, var(--text-primary) 3.5%, transparent);
  }

  .ticket-toggle-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
    border-radius: var(--radius-md);
  }

  .ticket-chevron {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    color: var(--text-muted);
    transition: transform var(--dur-fast) var(--ease-out);
  }

  .ticket-chevron.open {
    transform: rotate(90deg);
  }

  .ticket-key {
    flex-shrink: 0;
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 600;
    color: var(--accent-text);
    white-space: nowrap;
  }

  .ticket-title {
    flex: 1 1 auto;
    min-width: 0;
    font-size: 12.5px;
    font-weight: 500;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ticket-hint {
    flex-shrink: 0;
    font-size: 11px;
    color: var(--text-muted);
    white-space: nowrap;
  }

  .ticket-ext-btn {
    flex-shrink: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    margin-right: 4px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    transition:
      background var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .ticket-ext-btn:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .ticket-ext-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -1px;
  }

  .ticket-desc {
    max-height: 110px;
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 0 10px 8px 30px;
    font-size: 12px;
    line-height: 1.45;
    color: var(--text-secondary);
    word-break: break-word;
  }

  .ticket-desc :global(:is(h1, h2, h3, h4, h5, h6)) {
    margin: 6px 0 3px;
    font-weight: 600;
    line-height: 1.3;
    color: var(--text-primary);
    font-size: 12px;
  }

  .ticket-desc :global(> :first-child) {
    margin-top: 0;
  }

  .ticket-desc :global(> :last-child) {
    margin-bottom: 0;
  }

  .ticket-desc :global(p) {
    margin: 0 0 4px;
  }

  .ticket-desc :global(:is(ul, ol)) {
    margin: 2px 0 4px;
    padding-left: 16px;
  }

  .ticket-desc :global(li + li) {
    margin-top: 2px;
  }

  .ticket-desc :global(code) {
    font-size: 11px;
    padding: 0.5px 4px;
    border-radius: 4px;
  }

  .ticket-desc :global(.code-header) {
    display: none;
  }

  .ticket-desc :global(pre) {
    margin: 4px 0;
    padding: 6px 8px;
    border-radius: 6px;
  }

  .ticket-desc :global(pre code) {
    font-size: 11px;
    line-height: 1.4;
    padding: 0;
  }

  .ticket-empty {
    margin: 0;
    padding: 0 10px 8px 30px;
    font-size: 12px;
    color: var(--text-muted);
    font-style: italic;
  }
</style>
