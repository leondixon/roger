<script lang="ts">
  import { untrack } from 'svelte';
  import {
    ChevronDown,
    ChevronRight,
    ChevronUp,
    ListFilter,
    Plus,
    RefreshCw,
    Sparkles
  } from 'lucide-svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import {
    buildLinearFilterOptions,
    filterLinearIssues,
    findLinearThreadLinks,
    formatLinearAge,
    formatLinearPillText,
    groupLinearIssues,
    isLinearGroupExpanded,
    leadingLinearGroup,
    linearPriorityLabel,
    summarizeIssueDependencies,
    toAttachableLinearIssue,
    type LinearThreadLink
  } from '../../linearPane';
  import { linearPaneStore } from '../../stores/linearPane.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import { ticketManagerStore } from '../../stores/ticketManager.svelte';
  import { originalStatusName } from '../../ticketStatus';
  import type { LinearAssignedIssue, LinearIssue, OrchTask } from '../../types';
  import { isMac } from '../shell/platform';
  import TicketStatusIcon from '../TicketStatusIcon.svelte';
  import { Button, IconButton, Spinner } from '../ui';
  import LinearFilterMenu from './LinearFilterMenu.svelte';
  import LinearIssuePopover from './LinearIssuePopover.svelte';

  let {
    open,
    overlay,
    lifted,
    nowMs,
    cardTaskIds,
    onOpenThread,
    onStart,
    onOpenSettings
  }: {
    open: boolean;
    /** True when the window is too narrow for the pane to sit beside the launcher. */
    overlay: boolean;
    lifted: boolean;
    nowMs: number;
    cardTaskIds: Readonly<Record<string, string>>;
    onOpenThread: (task: OrchTask, e: MouseEvent) => void;
    onStart: (issue: LinearIssue) => void;
    onOpenSettings: () => void;
  } = $props();

  const shortcutLabel = isMac ? '⌘⇧\\' : 'Ctrl+Shift+\\';

  let paneEl = $state<HTMLElement | null>(null);
  let selection = $state<{ id: string; anchorEl: HTMLElement } | null>(null);

  let filterButtonEl = $state<HTMLButtonElement | null>(null);
  let filterMenuOpen = $state(false);
  let readyOnly = $state(false);

  const issues = $derived(linearPaneStore.issues);
  const filters = $derived(linearPaneStore.filters);
  const filterCount = $derived(filters.projects.length + filters.initiatives.length);
  const threadLinksMap = $derived(
    new Map(
      issues.map((issue) => [
        issue.id,
        findLinearThreadLinks(orchestratorStore.tasks, issue.identifier, cardTaskIds)
      ])
    )
  );
  const threadLinks = $derived(
    new Map(
      issues.map((issue) => {
        const list = threadLinksMap.get(issue.id) ?? [];
        return [issue.id, list[0] ?? null];
      })
    )
  );
  const depSummaryById = $derived(
    new Map(issues.map((issue) => [issue.id, summarizeIssueDependencies(issue)]))
  );
  const baseVisibleIssues = $derived(filterLinearIssues(issues, filters));
  const visibleIssues = $derived(
    readyOnly
      ? baseVisibleIssues.filter((issue) => {
          const dep = depSummaryById.get(issue.id);
          const links = threadLinksMap.get(issue.id) ?? [];
          return Boolean(dep?.isReady) && links.length === 0;
        })
      : baseVisibleIssues
  );
  const filterOptions = $derived(buildLinearFilterOptions(issues, filters));
  const groups = $derived(groupLinearIssues(visibleIssues));
  const loaded = $derived(linearPaneStore.loadedAt > 0);
  const error = $derived(linearPaneStore.error);
  const errorDetail = $derived(error?.code === 'upstream' ? error.message : null);
  const loading = $derived(linearPaneStore.loading);
  const assignee = $derived(linearPaneStore.assignee);
  const age = $derived(formatLinearAge(linearPaneStore.loadedAt, nowMs));
  const selectedIssue = $derived(
    selection
      ? visibleIssues.find((i) => i.id === selection?.id && !threadLinks.get(i.id))
      : undefined
  );
  const overlayOpen = $derived(open && overlay);
  const showFilterButton = $derived(error?.code !== 'not_configured' && error?.code !== 'auth');

  $effect(() => {
    if (!open) selection = null;
  });

  $effect(() => {
    if (!open || !showFilterButton) filterMenuOpen = false;
  });

  $effect(() => {
    if (!overlayOpen) return;
    return untrack(() => registerEscapeLayer('orch-linear-pane', () => linearPaneStore.close()));
  });

  function refreshNow() {
    void linearPaneStore.refresh({ force: true });
  }

  function handleRowClick(issue: LinearAssignedIssue, link: LinearThreadLink | null, e: MouseEvent) {
    if (link) {
      selection = null;
      onOpenThread(link.task, e);
      return;
    }
    if (!(e.currentTarget instanceof HTMLElement)) return;
    selection = selection?.id === issue.id ? null : { id: issue.id, anchorEl: e.currentTarget };
  }

  function closePopover(restoreFocus: boolean) {
    const anchorEl = selection?.anchorEl;
    selection = null;
    if (restoreFocus && anchorEl?.isConnected) anchorEl.focus();
  }

  function toggleFilterMenu() {
    selection = null;
    filterMenuOpen = !filterMenuOpen;
  }

  function closeFilterMenu(restoreFocus: boolean) {
    filterMenuOpen = false;
    if (restoreFocus) filterButtonEl?.focus();
  }

  function clearFilters() {
    readyOnly = false;
    linearPaneStore.clearFilters();
  }

  function openSuggestWave() {
    selection = null;
    filterMenuOpen = false;
    linearPaneStore.drawerOpen = false;
    ticketManagerStore.openWaveCard(assignee);
  }

  function start(issue: LinearIssue) {
    selection = null;
    onStart(issue);
  }
</script>

{#snippet message(title: string, detail: string | null, action: string | null, onAction?: () => void)}
  <div class="lin-msg">
    <strong>{title}</strong>
    {#if detail}
      <span class="lin-detail" title={detail}>{detail}</span>
    {/if}
    {#if action && onAction}
      <div class="lin-msg-action">
        <Button size="xs" variant="secondary" loading={loading} onclick={onAction}>{action}</Button>
      </div>
    {/if}
  </div>
{/snippet}

{#if open}
  <aside
    bind:this={paneEl}
    class="linear-pane"
    class:lifted
    class:overlay
    aria-label={assignee === 'all' ? 'All Linear issues' : 'My Linear issues'}
  >
    <header class="lin-head">
      <div class="lin-head-row">
        <div class="lin-head-title">
          <h2>Linear</h2>
          {#if assignee === 'all'}
            <span class="lin-scope">All</span>
          {/if}
          {#if loaded}
            <span class="lin-count">
              {filterCount > 0 || readyOnly
                ? `${visibleIssues.length} of ${issues.length}`
                : issues.length}
            </span>
          {/if}
        </div>

        <div class="lin-head-actions" class:shown={loading}>
          <IconButton
            size="xs"
            ariaLabel="Refresh Linear issues"
            title="Refresh"
            disabled={loading}
            aria-busy={loading}
            onclick={refreshNow}
          >
            <RefreshCw size={11} class={loading ? 'lin-spin' : ''} />
          </IconButton>
          <IconButton
            size="xs"
            ariaLabel="Collapse Linear pane"
            title={`Collapse Linear (${shortcutLabel})`}
            onclick={() => linearPaneStore.close()}
          >
            <ChevronDown size={13} />
          </IconButton>
        </div>
      </div>

      {#if showFilterButton || age}
        <div class="lin-head-sub">
          {#if showFilterButton}
            <div class="lin-head-filters">
              <button
                type="button"
                class="lin-filter-pill"
                class:active={readyOnly}
                aria-pressed={readyOnly}
                title="Show only unblocked issues with no open thread"
                onclick={() => (readyOnly = !readyOnly)}
              >
                Ready
              </button>
              <button
                bind:this={filterButtonEl}
                type="button"
                class="lin-filter-pill"
                class:active={filterCount > 0 || filterMenuOpen}
                aria-label={filterCount > 0
                  ? `Filter Linear issues, ${filterCount} active`
                  : 'Filter Linear issues'}
                aria-haspopup="menu"
                aria-expanded={filterMenuOpen}
                onclick={toggleFilterMenu}
              >
                <ListFilter size={10} aria-hidden="true" />
                <span>Filter</span>
                {#if filterCount > 0}
                  <span class="lin-filter-count">{filterCount}</span>
                {/if}
              </button>
            </div>
          {/if}
          {#if age}
            <span class="lin-age">{age}</span>
          {/if}
        </div>
      {/if}
    </header>

    {#if loaded && error}
      <p class="lin-notice" role="status">
        {error.code === 'rate_limited'
          ? 'Linear rate limit reached.'
          : 'Couldn’t refresh Linear issues.'}
        Showing issues from {age}.
        {#if errorDetail}
          <span class="lin-detail" title={errorDetail}>{errorDetail}</span>
        {/if}
      </p>
    {/if}

    <div class="lin-body">
      {#if error?.code === 'not_configured'}
        {@render message(
          'Connect Linear',
          'Add an API key to see issues assigned to you.',
          'Settings',
          onOpenSettings
        )}
      {:else if error?.code === 'auth'}
        {@render message('Linear rejected the API key', null, 'Settings', onOpenSettings)}
      {:else if !loaded && error}
        {@render message(
          error.code === 'rate_limited'
            ? 'Linear rate limit reached'
            : 'Couldn’t load Linear issues',
          errorDetail,
          'Retry',
          refreshNow
        )}
      {:else if !loaded}
        <div class="lin-loading">
          <Spinner size={14} label="Loading Linear issues" />
        </div>
      {:else if issues.length === 0}
        {@render message(
          assignee === 'all' ? 'No open issues' : 'No open issues assigned to you',
          null,
          null
        )}
      {:else if visibleIssues.length === 0}
        {@render message(
          readyOnly ? 'No ready unstarted issues' : 'No issues match your filters',
          null,
          readyOnly && filterCount === 0 ? 'Show all' : 'Clear filters',
          clearFilters
        )}
      {:else}
        {#each groups as group (group.key)}
          {@const expanded = isLinearGroupExpanded(group, linearPaneStore.groupOverrides)}
          <section class="lin-group" aria-label={group.label}>
            <h3 class="lin-group-heading">
              <button
                type="button"
                aria-expanded={expanded}
                onclick={() => linearPaneStore.setGroupExpanded(group.key, !expanded)}
              >
                <ChevronRight size={9} class="lin-chevron" aria-hidden="true" />
                <span
                  class="lin-group-status"
                  style:color={group.status ? `var(--ticket-${group.status})` : 'var(--text-secondary)'}
                >
                  <TicketStatusIcon status={group.status} size={11} />
                  <span class="lin-group-label">{group.label}</span>
                </span>
                <span class="lin-group-count">{group.issues.length}</span>
              </button>
            </h3>

            {#if expanded}
              <div class="lin-group-list">
                {#each group.issues as issue (issue.id)}
                  {@const links = threadLinksMap.get(issue.id) ?? []}
                  {@const link = links[0] ?? null}
                  {@const dep = depSummaryById.get(issue.id)}
                  {@const priority = linearPriorityLabel(issue)}
                  {@const originalName = originalStatusName(group.status, issue.state.name)}
                  <div
                    class="lin-row"
                    class:startable={!link}
                    class:has-link={Boolean(link)}
                    class:selected={selectedIssue?.id === issue.id}
                  >
                    <button
                      type="button"
                      class="lin-row-main"
                      title={originalName
                        ? `${issue.title}\nLinear status: ${originalName}`
                        : issue.title}
                      aria-haspopup={link ? undefined : 'dialog'}
                      aria-expanded={link ? undefined : selectedIssue?.id === issue.id}
                      onmousedown={(e) => {
                        if (e.shiftKey) e.preventDefault();
                      }}
                      onclick={(e) => handleRowClick(issue, link, e)}
                    >
                      <span class="lin-icon">
                        <TicketStatusIcon status={group.status} />
                      </span>
                      <span class="lin-text">
                        <span class="lin-title">{issue.title}</span>
                        <span class="lin-meta">
                          <span class="lin-key">{issue.identifier}</span>
                          {#if priority}
                            <span
                              class:urgent={issue.priority === 1}
                              class:high={issue.priority === 2}
                            >
                              {priority}
                            </span>
                          {/if}
                          {#if dep && dep.blockedByKeys.length > 0}
                            <span
                              class="lin-dep-pill blocked"
                              title={`Blocked by ${dep.blockedByKeys.join(', ')}`}
                            >
                              blocked by {dep.blockedByKeys[0]}{dep.blockedByKeys.length > 1 ? ` +${dep.blockedByKeys.length - 1}` : ''}
                            </span>
                          {/if}
                          {#if dep && dep.blocksCount > 0}
                            <span class="lin-dep-pill blocks">
                              blocks {dep.blocksCount}
                            </span>
                          {/if}
                          {#if dep && dep.relatedKeys.length > 0}
                            <span
                              class="lin-dep-pill related"
                              title={`Related: ${dep.relatedKeys.join(', ')}`}
                            >
                              related
                            </span>
                          {/if}
                          {#if assignee === 'all'}
                            <span class="lin-assignee" title={issue.assignee?.name}>
                              {issue.assignee?.name ?? 'Unassigned'}
                            </span>
                          {/if}
                          {#if link}
                            <span class="lin-held" class:needs={link.state === 'attention'}>
                              <span class="lin-dot" aria-hidden="true"></span>
                              {links.length > 1 ? `${links.length} threads` : link.label}
                            </span>
                          {/if}
                        </span>
                      </span>
                    </button>
                    {#if !link}
                      <button
                        type="button"
                        class="lin-start"
                        aria-label={`Start ${issue.identifier}`}
                        title="Attach to the launcher"
                        onclick={() => start(toAttachableLinearIssue(issue))}
                      >
                        Start
                      </button>
                    {:else}
                      <button
                        type="button"
                        class="lin-start lin-start-extra"
                        aria-label={`Start another thread for ${issue.identifier}`}
                        title="Start another thread"
                        onclick={() => start(toAttachableLinearIssue(issue))}
                      >
                        <Plus size={10} aria-hidden="true" />
                      </button>
                    {/if}
                  </div>
                {/each}
              </div>
            {/if}
          </section>
        {/each}
      {/if}
      {#if loaded && linearPaneStore.truncated}
        <p class="lin-truncated">
          Showing the {issues.length} most recently updated issues. Older ones aren’t listed.
        </p>
      {/if}
    </div>

    {#if showFilterButton}
      <footer class="lin-foot">
        <button type="button" class="lin-wave-btn" onclick={openSuggestWave}>
          <Sparkles size={11} aria-hidden="true" />
          <span>Suggest wave</span>
        </button>
      </footer>
    {/if}
  </aside>

  {#if filterMenuOpen && filterButtonEl && paneEl}
    <LinearFilterMenu
      {assignee}
      options={filterOptions}
      activeCount={filterCount}
      anchorEl={filterButtonEl}
      {paneEl}
      onAssignee={(scope) => linearPaneStore.setAssignee(scope)}
      onToggle={(facet, ref) => linearPaneStore.toggleFilter(facet, ref)}
      onClear={clearFilters}
      onClose={closeFilterMenu}
    />
  {/if}

  {#if selection && selectedIssue && paneEl}
    {#key selectedIssue.id}
      <LinearIssuePopover
        issue={selectedIssue}
        anchorEl={selection.anchorEl}
        {paneEl}
        onStart={start}
        onClose={closePopover}
      />
    {/key}
  {/if}
{:else}
  <button
    type="button"
    class="linear-pill"
    class:lifted
    aria-expanded="false"
    title={`Show ${filterCount > 0 ? 'filtered ' : ''}Linear issues (${shortcutLabel})`}
    onclick={() => linearPaneStore.show()}
  >
    <TicketStatusIcon status={leadingLinearGroup(groups)?.status ?? null} />
    <span>{formatLinearPillText(groups, loaded)}</span>
    {#if filterCount > 0}
      <ListFilter size={10} aria-hidden="true" />
    {/if}
    <ChevronUp size={12} class="lin-pill-chevron" aria-hidden="true" />
  </button>
{/if}

<style>
  .linear-pane {
    position: absolute;
    left: 16px;
    bottom: 52px;
    z-index: 20;
    width: 264px;
    max-width: calc(100% - 32px);
    /* Leaves room for the top bar and the board captions in the top-left corner. */
    max-height: min(560px, calc(100% - 178px));
    display: flex;
    flex-direction: column;
    border-radius: var(--radius-lg);
    overflow: hidden;
    transition: bottom var(--dur-base) var(--ease-out);
  }

  .linear-pane.lifted {
    bottom: 122px;
    max-height: min(560px, calc(100% - 248px));
  }

  .linear-pane.overlay {
    z-index: 30;
    max-height: min(560px, calc(100% - 100px));
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    box-shadow: var(--shadow-pop);
  }

  .linear-pane.overlay.lifted {
    max-height: min(560px, calc(100% - 170px));
  }

  .lin-head {
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 4px 4px 4px 7px;
  }

  .linear-pane.overlay .lin-head {
    padding: 8px 8px 6px 11px;
  }

  .lin-head-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    min-height: 22px;
  }

  .lin-head-title {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
  }

  .lin-head h2 {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 500;
    letter-spacing: 0.01em;
    white-space: nowrap;
    transition: color var(--dur-fast) var(--ease-out);
  }

  .linear-pane:hover .lin-head h2,
  .linear-pane:focus-within .lin-head h2,
  .linear-pane.overlay .lin-head h2 {
    color: var(--text-secondary);
  }

  .lin-scope {
    flex: 0 0 auto;
    color: var(--accent-text);
    font-size: var(--text-2xs);
    font-weight: 500;
    white-space: nowrap;
  }

  .lin-count {
    flex: 0 0 auto;
    color: var(--text-muted);
    opacity: 0.68;
    font-size: var(--text-2xs);
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .lin-head-sub {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding-right: 4px;
  }

  .lin-head-filters {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
  }

  .lin-age {
    margin-left: auto;
    flex: 0 0 auto;
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .lin-head-actions {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    gap: 2px;
    opacity: 0;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .linear-pane:hover .lin-head-actions,
  .linear-pane:focus-within .lin-head-actions,
  .linear-pane.overlay .lin-head-actions,
  .lin-head-actions.shown {
    opacity: 1;
  }

  .lin-head-actions :global(.lin-spin) {
    animation: lin-spin var(--dur-spin, 1s) linear infinite;
  }

  @keyframes lin-spin {
    to {
      transform: rotate(360deg);
    }
  }

  .lin-notice {
    flex: 0 0 auto;
    margin: 0 7px 4px;
    color: var(--warning);
    font-size: var(--text-2xs);
  }

  .lin-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 2px 3px 4px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .linear-pane.overlay .lin-body {
    padding: 4px 6px 6px;
  }

  .lin-loading {
    display: flex;
    justify-content: center;
    padding: 12px;
    color: var(--text-muted);
  }

  .lin-msg {
    margin: 4px 4px;
    padding: 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    color: var(--text-secondary);
    font-size: var(--text-xs);
  }

  .lin-msg strong {
    display: block;
    margin-bottom: 3px;
    color: var(--text-primary);
    font-weight: 500;
  }

  .lin-detail {
    display: -webkit-box;
    overflow: hidden;
    overflow-wrap: anywhere;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 5;
    line-clamp: 5;
  }

  .lin-notice .lin-detail {
    margin-top: 2px;
    color: var(--text-muted);
  }

  .lin-msg-action {
    margin-top: 8px;
  }

  .lin-truncated {
    margin: 0 7px;
    color: var(--text-muted);
    font-size: var(--text-2xs);
  }

  .lin-group {
    display: flex;
    flex-direction: column;
    flex: 0 0 auto;
    gap: 2px;
  }

  .lin-group-heading {
    margin: 0;
    font-size: inherit;
  }

  .lin-group-heading button {
    display: flex;
    align-items: center;
    gap: 5px;
    width: 100%;
    padding: 2px 7px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 9.5px;
    font-weight: 600;
    text-align: left;
    cursor: pointer;
  }

  .lin-group-heading button:hover {
    color: var(--text-primary);
  }

  .lin-group-heading :global(.lin-chevron) {
    flex: 0 0 auto;
    transition: transform var(--dur-fast) var(--ease-out);
  }

  .lin-group-heading button[aria-expanded='true'] :global(.lin-chevron) {
    transform: rotate(90deg);
  }

  .lin-group-status {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    font-size: var(--text-xs);
    font-weight: 500;
    line-height: 17px;
    white-space: nowrap;
  }

  .lin-group-label {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .lin-group-count {
    margin-left: auto;
    font-variant-numeric: tabular-nums;
  }

  .lin-group-list {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .lin-row {
    position: relative;
    display: flex;
    align-items: center;
    min-height: 26px;
    border-radius: var(--radius-sm);
    transition: background-color var(--dur-fast) var(--ease-out);
  }

  .lin-row:hover,
  .lin-row:focus-within,
  .lin-row.selected {
    background: var(--sidebar-row-hover);
  }

  .lin-row-main {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: flex-start;
    gap: 7px;
    min-height: 26px;
    padding: 5px 7px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .lin-icon {
    width: 16px;
    height: 16px;
    flex: 0 0 16px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .lin-text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .lin-title {
    color: var(--text-primary);
    font-size: var(--text-xs);
    font-weight: 500;
    line-height: 16px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .lin-meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 3px 5px;
    color: var(--text-muted);
    font-size: 9.5px;
    font-weight: 500;
    line-height: 1.3;
  }

  .lin-key {
    font-family: var(--font-mono);
  }

  .lin-assignee {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .lin-meta .urgent {
    color: var(--danger);
  }

  .lin-meta .high {
    color: var(--warning);
  }

  .lin-held {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--accent-text);
  }

  .lin-held.needs {
    color: var(--warning);
  }

  .lin-dot {
    width: 6px;
    height: 6px;
    flex: 0 0 auto;
    border-radius: 50%;
    background: currentColor;
  }

  .lin-start {
    position: absolute;
    right: 4px;
    top: 50%;
    transform: translateY(-50%);
    height: 18px;
    padding: 0 7px;
    border: 1px solid var(--accent-border);
    border-radius: 999px;
    background: color-mix(in srgb, var(--accent-color) 16%, var(--bg-elevated));
    color: var(--accent-text);
    font: inherit;
    font-size: 9.5px;
    font-weight: 600;
    line-height: 1;
    cursor: pointer;
    opacity: 0;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .lin-row:hover .lin-start,
  .lin-row:focus-within .lin-start {
    opacity: 1;
  }

  @media (hover: none) {
    .lin-head-actions {
      opacity: 0.72;
    }
    .lin-start {
      opacity: 1;
    }
    .lin-row.startable .lin-row-main {
      padding-right: 52px;
    }
  }

  .linear-pill {
    position: absolute;
    left: 16px;
    bottom: 52px;
    z-index: 20;
    display: inline-flex;
    align-items: center;
    gap: 7px;
    height: 28px;
    max-width: calc(100% - 32px);
    padding: 0 9px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out),
      bottom var(--dur-base) var(--ease-out);
  }

  .linear-pill.lifted {
    bottom: 122px;
  }

  .linear-pill:hover {
    background: var(--sidebar-row-hover);
    color: var(--text-primary);
  }

  .linear-pill :global(.lin-pill-chevron) {
    color: var(--text-muted);
    flex: 0 0 auto;
  }

  .lin-filter-pill {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 18px;
    padding: 0 7px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 9.5px;
    font-weight: 500;
    line-height: 1;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .lin-filter-pill:hover {
    color: var(--text-primary);
    border-color: var(--border-medium);
  }

  .lin-filter-pill.active {
    border-color: var(--accent-border);
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .lin-filter-count {
    font-variant-numeric: tabular-nums;
  }

  .lin-dep-pill {
    flex: 0 0 auto;
    padding: 0 4px;
    border-radius: 999px;
    background: var(--bg-surface-active);
    color: var(--text-muted);
    font-size: 9px;
    font-weight: 500;
    line-height: 1.4;
  }

  .lin-dep-pill.blocked {
    background: var(--warning-soft);
    color: var(--warning);
    font-family: var(--font-mono);
  }

  .lin-dep-pill.blocks {
    background: var(--success-soft);
    color: var(--success);
  }

  .lin-dep-pill.related {
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .lin-start-extra {
    width: 18px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .lin-foot {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    padding: 4px 6px 6px;
    border-top: 1px solid var(--border-subtle);
  }

  .lin-wave-btn {
    width: 100%;
    height: 24px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--bg-surface) 78%, transparent);
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .lin-wave-btn:hover {
    background: var(--bg-surface-hover);
    border-color: var(--accent-border);
    color: var(--text-primary);
  }

  .lin-group-heading button:focus-visible,
  .lin-row-main:focus-visible,
  .lin-start:focus-visible,
  .lin-filter-pill:focus-visible,
  .lin-wave-btn:focus-visible,
  .linear-pill:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  @media (prefers-reduced-motion: reduce) {
    .linear-pane,
    .linear-pill,
    .lin-row,
    .lin-start,
    .lin-head-actions,
    .lin-group-heading :global(.lin-chevron) {
      transition: none;
    }
    .lin-head-actions :global(.lin-spin) {
      animation: none;
    }
  }
</style>
