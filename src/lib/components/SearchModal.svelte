<script lang="ts">
  import { tick } from 'svelte';
  import { Clock, Command, Cpu, Folder, GitBranch, Search, SquareKanban, Workflow } from 'lucide-svelte';
  import { formatCompactTaskModelLabel } from '../models';
  import { formatThreadAge } from '../orchestratorThreadsHud';
  import { stripStatusRefs } from '../markdownInline';
  import { threadTicketId } from '../orchestratorAssignments';
  import { RECENT_THREAD_LIMIT, searchThreads } from '../threadSearch';
  import { describeThreadStatus } from '../threadStatus';
  import { store } from '../stores/app.svelte';
  import { orchestratorStore } from '../stores/orchestrator.svelte';
  import type { OrchTask } from '../types';
  import Modal from './Modal.svelte';
  import { isMac } from './shell/platform';
  import { Tabs } from './ui';
  import type { TabItem } from './ui';

  const LISTBOX_ID = 'search-listbox';
  const TABPANEL_ID = 'search-tabpanel';
  const HINT_ID = 'search-keyboard-hint';
  const WIDE_QUERY = '(min-width: 820px)';
  // Must match `.search-listbox` max-height so the height transition never animates through the clip.
  const LISTBOX_MAX_HEIGHT = 360;

  type Filter = 'all' | 'threads' | 'commands';

  const FILTERS: { id: Filter; label: string; placeholder: string }[] = [
    { id: 'all', label: 'All', placeholder: 'Search threads and commands…' },
    { id: 'threads', label: 'Threads', placeholder: 'Search threads…' },
    { id: 'commands', label: 'Commands', placeholder: 'Search commands…' }
  ];

  /** why: handled by App.svelte's `roger:command` listener so shell-owned state stays in one place. */
  type ShellCommand =
    | 'new-chat'
    | 'settings'
    | 'toggle-panel'
    | 'toggle-linear-pane'
    | 'toggle-theme'
    | 'toggle-performance'
    | 'stop-generation';

  interface PaletteCommand {
    id: string;
    title: string;
    description: string;
    shortcut?: string;
    keywords?: string;
    run: () => void;
  }

  interface BaseHit {
    key: string;
    optionId: string;
    title: string;
    subtitle: string;
  }

  type Hit = BaseHit &
    ({ kind: 'thread'; thread: OrchTask } | { kind: 'command'; command: PaletteCommand });

  interface HitGroup {
    id: string;
    label: string;
    hits: Hit[];
  }

  interface Segment {
    text: string;
    match: boolean;
  }

  const nowMs = Date.now();

  let open = $state(true);
  let query = $state('');
  let filter = $state<Filter>('all');
  let activeIdx = $state(0);
  let inputEl = $state<HTMLInputElement | null>(null);
  let listboxEl = $state<HTMLDivElement | null>(null);
  let listInnerEl = $state<HTMLDivElement | null>(null);
  let listHeight = $state<number | null>(null);
  let heightAnimated = $state(false);
  let wide = $state(typeof window !== 'undefined' && !!window.matchMedia?.(WIDE_QUERY).matches);

  function shortcut(key: string): string {
    return isMac ? `⌘${key}` : `Ctrl+${key}`;
  }

  function shell(command: ShellCommand): () => void {
    return () => window.dispatchEvent(new CustomEvent('roger:command', { detail: { command } }));
  }

  const commands = $derived.by((): PaletteCommand[] => {
    const out: PaletteCommand[] = [
      {
        id: 'new-request',
        title: 'New request',
        description: 'Ask Roger for something',
        shortcut: shortcut('N'),
        keywords: 'create start thread launcher ask',
        run: shell('new-chat')
      }
    ];
    for (const p of store.projects) {
      out.push({
        id: `new-request-${p.id}`,
        title: `New request in ${p.name}`,
        description: p.path || 'Ask Roger for something in this project',
        keywords: 'create start thread project repo',
        run: () => {
          orchestratorStore.closeModal();
          store.requestLauncher({ projectId: p.id });
        }
      });
    }
    if (store.isChatStreaming(orchestratorStore.chat?.id)) {
      out.push({
        id: 'stop-generation',
        title: 'Stop Roger’s reply',
        description: 'Interrupt what Roger is answering now; threads keep going',
        shortcut: shortcut('.'),
        keywords: 'cancel abort interrupt generation',
        run: shell('stop-generation')
      });
    }
    out.push(
      {
        id: 'add-project',
        title: 'Add project',
        description: 'Point Roger at another folder',
        keywords: 'create new repo folder workspace',
        run: () => store.openCreateProject()
      },
      {
        id: 'toggle-panel',
        title: 'Toggle threads',
        description: 'Show or hide the threads panel',
        shortcut: shortcut('\\'),
        keywords: 'dock panel hide show background',
        run: shell('toggle-panel')
      },
      {
        id: 'toggle-linear-pane',
        title: 'Toggle Linear issues',
        description: 'Show or hide the Linear panel',
        shortcut: isMac ? '⌘⇧\\' : 'Ctrl+Shift+\\',
        keywords: 'panel hide show',
        run: shell('toggle-linear-pane')
      },
      {
        id: 'toggle-theme',
        title: 'Switch theme',
        description: 'Toggle between light and dark',
        keywords: 'dark light appearance mode',
        run: shell('toggle-theme')
      },
      {
        id: 'toggle-performance',
        title: 'Toggle performance readout',
        description: 'Frame rate, long tasks, CPU and memory. Stays on this computer',
        keywords: 'fps gpu speed slow lag stats debug',
        run: shell('toggle-performance')
      },
      {
        id: 'settings',
        title: 'Open settings',
        description: 'Preferences, agents and providers',
        shortcut: shortcut(','),
        keywords: 'preferences config options',
        run: shell('settings')
      },
      {
        id: 'shortcuts',
        title: 'Keyboard shortcuts',
        description: 'See and change keyboard shortcuts',
        keywords: 'settings keys hotkeys keybindings',
        run: () => store.openSettings('shortcuts')
      },
      {
        id: 'integrations',
        title: 'Manage integrations',
        description: 'Connect Linear, Slack and other tools',
        keywords: 'settings linear slack connect',
        run: () => store.openSettings('integrations')
      }
    );
    return out;
  });

  function projectFor(projectId: string | null | undefined) {
    return projectId ? (store.projects.find((p) => p.id === projectId) ?? null) : null;
  }

  function optionIdFor(key: string): string {
    return `search-opt-${key.replace(/[^\w-]/g, '_')}`;
  }

  function threadHit(thread: OrchTask): Hit {
    const key = `t-${thread.id}`;
    return {
      key,
      optionId: optionIdFor(key),
      kind: 'thread',
      title: thread.title,
      subtitle: [
        describeThreadStatus(thread).label,
        projectFor(thread.project_id)?.name ?? 'No project',
        threadTicketId(thread, store.projectPrefixById),
        formatThreadAge(thread, nowMs)
      ]
        .filter(Boolean)
        .join(' · '),
      thread
    };
  }

  const trimmed = $derived(query.trim());

  const threadHits = $derived(
    (trimmed || filter === 'threads'
      ? searchThreads(orchestratorStore.tasks, trimmed, undefined, store.projectPrefixById)
      : searchThreads(orchestratorStore.tasks, '', RECENT_THREAD_LIMIT, store.projectPrefixById)
    ).map(threadHit)
  );

  const commandHits = $derived.by((): Hit[] => {
    const q = trimmed.toLowerCase();
    return commands
      .filter((c) => !q || `${c.title} ${c.description} ${c.keywords ?? ''}`.toLowerCase().includes(q))
      .map((c): Hit => {
        const key = `cmd-${c.id}`;
        return {
          key,
          optionId: optionIdFor(key),
          kind: 'command',
          title: c.title,
          subtitle: c.description,
          command: c
        };
      });
  });

  const counts = $derived.by((): Record<Filter, number> | null => {
    if (!trimmed) return null;
    const threads = threadHits.length;
    const cmds = commandHits.length;
    return { all: threads + cmds, threads, commands: cmds };
  });

  // Threads come first so Enter on a typed thread title never fires a command by surprise.
  const groups = $derived.by((): HitGroup[] => {
    const out: HitGroup[] = [];
    if (filter !== 'commands' && threadHits.length > 0) {
      const label = trimmed ? 'Threads' : filter === 'threads' ? 'All threads' : 'Recent threads';
      out.push({ id: 'search-group-threads', label, hits: threadHits });
    }
    if (filter !== 'threads' && commandHits.length > 0) {
      out.push({ id: 'search-group-commands', label: 'Commands', hits: commandHits });
    }
    return out;
  });

  const hits = $derived(groups.flatMap((g) => g.hits));
  const activeHit = $derived(hits[Math.min(activeIdx, hits.length - 1)] ?? null);
  const filterMeta = $derived(FILTERS.find((f) => f.id === filter) ?? FILTERS[0]);
  const previewVisible = $derived(wide && activeHit !== null);

  const emptyText = $derived.by(() => {
    if (filter === 'commands') return 'No matching commands';
    if (!trimmed) return 'No threads yet';
    return filter === 'threads' ? 'No matching threads' : 'No matching threads or commands';
  });

  const statusText = $derived.by(() => {
    const scope = filter === 'all' ? '' : `${filterMeta.label}: `;
    if (!trimmed && filter === 'all') return '';
    if (hits.length === 0) return `${scope}${emptyText}`;
    return `${scope}${hits.length} result${hits.length === 1 ? '' : 's'}`;
  });

  function segments(text: string, q: string): Segment[] {
    if (!q || !text) return [{ text, match: false }];
    const haystack = text.toLowerCase();
    const needle = q.toLowerCase();
    const out: Segment[] = [];
    let from = 0;
    let idx = haystack.indexOf(needle, from);
    while (idx !== -1) {
      if (idx > from) out.push({ text: text.slice(from, idx), match: false });
      out.push({ text: text.slice(idx, idx + needle.length), match: true });
      from = idx + needle.length;
      idx = haystack.indexOf(needle, from);
    }
    if (from < text.length) out.push({ text: text.slice(from), match: false });
    return out;
  }

  $effect(() => {
    requestAnimationFrame(() => inputEl?.focus());
  });

  $effect(() => {
    const mq = window.matchMedia?.(WIDE_QUERY);
    if (!mq) return;
    const sync = () => (wide = mq.matches);
    sync();
    mq.addEventListener('change', sync);
    return () => mq.removeEventListener('change', sync);
  });

  $effect(() => {
    void trimmed;
    activeIdx = 0;
  });

  // Observe the unclipped inner list: the listbox itself is height-locked, so its own size never changes.
  $effect(() => {
    const inner = listInnerEl;
    if (!inner || typeof ResizeObserver === 'undefined') return;
    const measure = () => (listHeight = Math.min(inner.offsetHeight, LISTBOX_MAX_HEIGHT));
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(inner);
    // First measurement lands without a transition so the palette doesn't grow from zero on open.
    const raf = requestAnimationFrame(() => (heightAnimated = true));
    return () => {
      ro.disconnect();
      cancelAnimationFrame(raf);
    };
  });

  $effect(() => {
    const id = activeHit?.optionId;
    if (!id || !listboxEl) return;
    void tick().then(() => {
      listboxEl?.querySelector(`#${CSS.escape(id)}`)?.scrollIntoView({ block: 'nearest' });
    });
  });

  function setFilter(next: Filter) {
    if (filter === next) return;
    filter = next;
    activeIdx = 0;
  }

  function cycleFilter(step: 1 | -1) {
    const i = FILTERS.findIndex((f) => f.id === filter);
    setFilter(FILTERS[(i + step + FILTERS.length) % FILTERS.length].id);
  }

  function close() {
    open = false;
  }

  function selectHit(hit: Hit) {
    close();
    if (hit.kind === 'command') hit.command.run();
    else store.openThreadInspector(hit.thread.id);
  }

  function handleInputKeydown(e: KeyboardEvent) {
    const n = hits.length;
    if (e.key === 'Tab' && !e.shiftKey && !e.altKey && !e.ctrlKey && !e.metaKey && !e.isComposing) {
      e.preventDefault();
      cycleFilter(1);
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      if (n) activeIdx = (Math.min(activeIdx, n - 1) + 1) % n;
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      if (n) activeIdx = (Math.min(activeIdx, n - 1) - 1 + n) % n;
    } else if (e.key === 'Home' && n && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      activeIdx = 0;
    } else if (e.key === 'End' && n && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      activeIdx = n - 1;
    } else if (e.key === 'Enter' && !e.isComposing && activeHit) {
      e.preventDefault();
      selectHit(activeHit);
    }
  }

  const filterTabs = $derived<TabItem<Filter>[]>(
    FILTERS.map((f) => ({
      id: f.id,
      label: f.label,
      badge: counts ? counts[f.id] : undefined,
      badgeTone: filter === f.id ? 'accent' : 'neutral'
    }))
  );
</script>

{#snippet highlighted(text: string)}
  {#each segments(text, trimmed) as seg, i (i)}
    {#if seg.match}<mark>{seg.text}</mark>{:else}{seg.text}{/if}
  {/each}
{/snippet}

{#snippet preview(hit: Hit)}
  {#if hit.kind === 'command'}
    <div class="preview-head">
      <Command size={15} class="preview-ico" aria-hidden="true" />
      <h3 class="preview-title">{hit.command.title}</h3>
    </div>
    <p class="preview-desc">{hit.command.description}</p>
    {#if hit.command.shortcut}
      <dl class="preview-meta text-terms">
        <dt>Shortcut</dt>
        <dd><kbd>{hit.command.shortcut}</kbd></dd>
      </dl>
    {/if}
    <p class="preview-foot">Press <kbd>↵</kbd> to run</p>
  {:else}
    {@const thread = hit.thread}
    {@const project = projectFor(thread.project_id)}
    {@const model = formatCompactTaskModelLabel(thread.model, store.providerModels)}
    {@const ticketId = threadTicketId(thread, store.projectPrefixById)}
    <div class="preview-head">
      <Workflow size={15} class="preview-ico" aria-hidden="true" />
      <h3 class="preview-title">{thread.title}</h3>
    </div>
    <dl class="preview-meta">
      <dt><Folder size={12} aria-hidden="true" /><span class="sr-only">Project</span></dt>
      <dd>
        {#if project}
          <span class="preview-dot" style:background={project.color} aria-hidden="true"></span>
          {project.name}
        {:else}
          No project
        {/if}
      </dd>
      {#if ticketId}
        <dt><SquareKanban size={12} aria-hidden="true" /><span class="sr-only">Ticket</span></dt>
        <dd>{ticketId}</dd>
      {/if}
      {#if thread.branch}
        <dt><GitBranch size={12} aria-hidden="true" /><span class="sr-only">Branch</span></dt>
        <dd>{thread.branch}</dd>
      {/if}
      {#if model}
        <dt><Cpu size={12} aria-hidden="true" /><span class="sr-only">Model</span></dt>
        <dd>{model.fullLabel}</dd>
      {/if}
      <dt><Clock size={12} aria-hidden="true" /><span class="sr-only">Status and age</span></dt>
      <dd>{[describeThreadStatus(thread).label, formatThreadAge(thread, nowMs)].filter(Boolean).join(' · ')}</dd>
    </dl>
    <div class="preview-snippet">
      <span class="preview-label">{thread.latest_summary ? 'Latest' : 'Goal'}</span>
      <p>{@render highlighted(stripStatusRefs(thread.latest_summary || thread.goal))}</p>
    </div>
  {/if}
{/snippet}

<Modal
  {open}
  onClose={close}
  onClosed={() => (store.searchOpen = false)}
  title="Search"
  maxWidth={previewVisible ? '740px' : '560px'}
  topAnchored={true}
>
  <div class="search-input-row">
    <Search size={16} class="search-ico" aria-hidden="true" />
    <input
      bind:this={inputEl}
      type="text"
      bind:value={query}
      placeholder={filterMeta.placeholder}
      aria-label={filterMeta.placeholder.replace('…', '')}
      aria-describedby={HINT_ID}
      role="combobox"
      aria-autocomplete="list"
      aria-expanded={hits.length > 0}
      aria-controls={LISTBOX_ID}
      aria-activedescendant={activeHit?.optionId}
      autocomplete="off"
      spellcheck="false"
      onkeydown={handleInputKeydown}
    />
  </div>

  <div class="search-tabs">
    <Tabs
      tabs={filterTabs}
      active={filter}
      onSelect={setFilter}
      ariaLabel="Filter results"
      idPrefix="search"
      controlsId={TABPANEL_ID}
      preserveFocus
      variant="segmented"
      size="sm"
    />
  </div>

  <div
    id={TABPANEL_ID}
    class="search-body"
    class:with-preview={previewVisible}
    role="tabpanel"
    aria-labelledby="search-tab-{filter}"
  >
    <div class="search-results">
      <div
        id={LISTBOX_ID}
        class="search-listbox"
        class:animated={heightAnimated}
        role="listbox"
        aria-label="Search results"
        bind:this={listboxEl}
        style:height={listHeight === null ? undefined : `${listHeight}px`}
      >
        <div class="search-listbox-inner" role="presentation" bind:this={listInnerEl}>
          {#each groups as group (group.id)}
            <div class="hit-group" role="group" aria-labelledby={group.id}>
              <div id={group.id} class="hit-group-label" role="presentation">{group.label}</div>
              {#each group.hits as hit (hit.key)}
                {@const idx = hits.indexOf(hit)}
                <!-- svelte-ignore a11y_click_events_have_key_events -->
                <div
                  id={hit.optionId}
                  class="hit-row"
                  class:active={hit === activeHit}
                  role="option"
                  aria-selected={hit === activeHit}
                  tabindex="-1"
                  onmousemove={() => (activeIdx = idx)}
                  onmousedown={(e) => e.preventDefault()}
                  onclick={() => selectHit(hit)}
                >
                  {#if hit.kind === 'command'}
                    <Command size={14} class="hit-ico" aria-hidden="true" />
                  {:else}
                    <Workflow size={14} class="hit-ico" aria-hidden="true" />
                  {/if}
                  <div class="hit-text">
                    <div class="hit-title">{@render highlighted(hit.title)}</div>
                    <div class="hit-sub">{@render highlighted(hit.subtitle)}</div>
                  </div>
                  {#if hit.kind === 'command' && hit.command.shortcut}
                    <kbd class="hit-kbd" aria-label="Shortcut {hit.command.shortcut}">{hit.command.shortcut}</kbd>
                  {/if}
                </div>
              {/each}
            </div>
          {/each}
        </div>
      </div>

      {#if hits.length === 0}
        <div class="search-empty">{emptyText}</div>
      {/if}
    </div>

    {#if previewVisible && activeHit}
      <aside class="search-preview" aria-label="Preview">
        <div class="search-preview-inner">
          {@render preview(activeHit)}
        </div>
      </aside>
    {/if}
  </div>

  <p class="sr-only" aria-live="polite" aria-atomic="true">{statusText}</p>
  <p id={HINT_ID} class="sr-only">
    Use up and down arrows to move through results, Enter to open, Tab to change the filter, and
    Escape to close.
  </p>

  {#snippet footer()}
    <p class="search-hint" aria-hidden="true">
      <span><kbd>↑</kbd><kbd>↓</kbd> Navigate</span>
      <span class="sep">·</span>
      <span><kbd>↵</kbd> Open</span>
      <span class="sep">·</span>
      <span><kbd>Tab</kbd> Filter</span>
      <span class="sep">·</span>
      <span><kbd>Esc</kbd> Close</span>
    </p>
  {/snippet}
</Modal>

<style>
  .search-input-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 10px;
    margin-bottom: 8px;
    border: none;
    border-radius: var(--radius-md);
    background: var(--bg-surface);
  }

  .search-input-row:focus-within {
    background: var(--bg-surface-hover);
  }

  .search-input-row :global(.search-ico) {
    color: var(--text-muted);
    flex-shrink: 0;
  }

  .search-input-row input {
    flex: 1;
    min-width: 0;
    border: none;
    outline: none;
    background: transparent;
    color: var(--text-strong);
    font-size: 14.5px;
  }

  .search-tabs {
    margin-bottom: 10px;
  }

  .search-body {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
  }

  .search-body.with-preview {
    grid-template-columns: minmax(0, 1fr) 248px;
    gap: 12px;
    min-height: 196px;
  }

  .search-results {
    position: relative;
    min-width: 0;
  }

  .search-listbox {
    max-height: 360px;
    overflow-y: auto;
  }

  .search-listbox.animated {
    transition: height var(--dur-base, 180ms) var(--ease-out, cubic-bezier(0.2, 0.8, 0.2, 1));
  }

  .hit-group + .hit-group {
    margin-top: 6px;
  }

  .hit-group-label {
    padding: 6px 10px 4px;
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-muted);
  }

  .search-empty {
    padding: 24px 12px;
    text-align: center;
    font-size: 13px;
    color: var(--text-muted);
  }

  .hit-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 10px;
    border-radius: var(--radius-md);
    color: var(--text-primary);
    cursor: pointer;
    /* Highlight follows the cursor/keys instantly, like Claude's palette. */
    transition: none;
  }

  .hit-row.active {
    background: var(--bg-surface-hover);
  }

  .hit-row :global(.hit-ico) {
    color: var(--text-muted);
    flex-shrink: 0;
  }

  .hit-text {
    min-width: 0;
    flex: 1;
  }

  .hit-title {
    font-size: 13px;
    font-weight: 500;
    color: var(--text-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hit-sub {
    font-size: 12px;
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hit-row mark,
  .preview-snippet mark {
    background: var(--accent-soft);
    color: var(--accent-text);
    border-radius: 2px;
    padding: 0 1px;
  }

  kbd {
    display: inline-block;
    min-width: 16px;
    padding: 0 4px;
    border-radius: 4px;
    background: var(--bg-surface-active);
    font-family: var(--font-sans);
    font-size: 10.5px;
    line-height: 16px;
    text-align: center;
    color: var(--text-secondary);
  }

  .hit-kbd {
    flex-shrink: 0;
    color: var(--text-muted);
  }

  .search-preview {
    position: relative;
    min-width: 0;
    border-left: 1px solid var(--border-subtle);
  }

  /* Absolutely positioned so preview length never changes the palette height while arrowing. */
  .search-preview-inner {
    position: absolute;
    inset: 0;
    overflow-y: auto;
    padding: 2px 2px 2px 14px;
    font-size: 12.5px;
    color: var(--text-secondary);
  }

  .preview-head {
    display: flex;
    align-items: flex-start;
    gap: 8px;
  }

  .preview-head :global(.preview-ico) {
    flex-shrink: 0;
    margin-top: 2px;
    color: var(--text-muted);
  }

  .preview-title {
    margin: 0;
    font-size: 13.5px;
    font-weight: 600;
    line-height: 1.35;
    color: var(--text-strong);
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .preview-desc {
    margin: 8px 0 0;
    line-height: 1.45;
  }

  .preview-meta {
    display: grid;
    grid-template-columns: 14px minmax(0, 1fr);
    gap: 5px 8px;
    align-items: center;
    margin: 10px 0 0;
  }

  .preview-meta.text-terms {
    grid-template-columns: auto minmax(0, 1fr);
  }

  .preview-meta dt {
    display: flex;
    color: var(--text-muted);
  }

  .preview-meta dd {
    margin: 0;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .preview-dot {
    display: inline-block;
    width: 7px;
    height: 7px;
    margin-right: 4px;
    border-radius: 50%;
    vertical-align: 1px;
  }

  .preview-snippet {
    margin-top: 12px;
    padding-top: 10px;
    border-top: 1px solid var(--border-subtle);
  }

  .preview-label {
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-muted);
  }

  .preview-snippet p {
    margin: 4px 0 0;
    line-height: 1.5;
    color: var(--text-primary);
    overflow-wrap: anywhere;
    white-space: pre-wrap;
    display: -webkit-box;
    -webkit-line-clamp: 7;
    line-clamp: 7;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .preview-foot {
    margin: 12px 0 0;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .search-hint {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin: 0 auto 0 0;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .search-hint kbd {
    margin-right: 2px;
  }

  .search-hint .sep {
    opacity: 0.6;
  }

  @media (prefers-reduced-motion: reduce) {
    .search-listbox.animated {
      transition: none;
    }
  }
</style>
