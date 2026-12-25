<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { Search } from 'lucide-svelte';
  import Spinner from '../lib/components/ui/Spinner.svelte';
  import { resolveStoryEntry, storyEntries } from './registry';
  import { WorkbenchRuntime, type WorkbenchRuntimeSnapshot } from './runtime';
  import {
    buildWorkbenchUrl,
    parseWorkbenchUrl,
    type WorkbenchAccent,
    type WorkbenchStoryEntry,
    type WorkbenchStoryModule,
    type WorkbenchTheme
  } from './types';
  import WorkbenchInspector from './WorkbenchInspector.svelte';
  import WorkbenchToolbar from './WorkbenchToolbar.svelte';

  const runtime = new WorkbenchRuntime();
  let runtimeSnapshot = $state<WorkbenchRuntimeSnapshot>(runtime.getSnapshot());

  let isolated = $state(false);
  let theme = $state<WorkbenchTheme>('dark');
  let accent = $state<WorkbenchAccent>('Indigo');
  let widthOverride = $state<number | null>(null);
  let requestedStory = $state<string | null>(null);
  let requestedVariant = $state<string | null>(null);

  let activeEntry = $state<WorkbenchStoryEntry | null>(null);
  let loadedStory = $state<WorkbenchStoryModule | null>(null);
  let activeVariant = $state('default');
  let stageReady = $state(false);
  let loadError = $state<string | null>(null);
  let reseedError = $state<string | null>(null);

  let searchQuery = $state('');
  let inspectorOpen = $state(false);
  let variantCounts = $state<Record<string, number>>({});
  let loadSeq = 0;

  let filteredEntries = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return storyEntries;
    return storyEntries.filter(
      (entry) =>
        entry.name.toLowerCase().includes(q) ||
        entry.id.toLowerCase().includes(q) ||
        entry.category.toLowerCase().includes(q)
    );
  });

  let groupedEntries = $derived.by(() => {
    const groups = new Map<string, WorkbenchStoryEntry[]>();
    for (const entry of filteredEntries) {
      const list = groups.get(entry.category) ?? [];
      list.push(entry);
      groups.set(entry.category, list);
    }
    return [...groups.entries()].map(([category, items]) => ({ category, items }));
  });

  let stageWidth = $derived(widthOverride ?? loadedStory?.meta.width ?? null);
  let stagePadding = $derived(loadedStory?.meta.padding ?? 24);
  let isolatedUrl = $derived(
    buildWorkbenchUrl({
      isolated: true,
      story: activeEntry?.id ?? requestedStory,
      variant: activeVariant,
      theme,
      accent,
      width: widthOverride
    })
  );

  function syncDocumentAttributes() {
    document.documentElement.dataset.theme = theme;
    document.documentElement.dataset.accent = accent;
    if (isolated) {
      document.documentElement.dataset.workbenchIsolated = 'true';
    } else {
      delete document.documentElement.dataset.workbenchIsolated;
    }
  }

  $effect(() => {
    syncDocumentAttributes();
  });

  function pushUrlState() {
    const nextUrl = buildWorkbenchUrl({
      isolated,
      story: activeEntry?.id ?? requestedStory,
      variant: activeVariant,
      theme,
      accent,
      width: widthOverride
    });
    window.history.replaceState(null, '', nextUrl);
  }

  async function loadEntry(entry: WorkbenchStoryEntry | null, preferredVariant: string | null) {
    const seq = ++loadSeq;
    stageReady = false;
    loadError = null;
    reseedError = null;
    runtime.resetTransientUiState();

    if (!entry) {
      activeEntry = null;
      loadedStory = null;
      activeVariant = preferredVariant ?? 'default';
      if (requestedStory) {
        loadError = `Story "${requestedStory}" was not found.`;
      } else if (isolated) {
        loadError = 'No story specified or discovered.';
      }
      await tick();
      if (seq === loadSeq) stageReady = true;
      return;
    }

    const previousId = activeEntry?.id;
    activeEntry = entry;
    if (previousId !== entry.id) {
      loadedStory = null;
    }

    try {
      const mod = await entry.load();
      if (seq !== loadSeq) return;

      const variants = mod.meta?.variants ?? [];
      variantCounts = { ...variantCounts, [entry.id]: variants.length };
      const resolvedVariant =
        preferredVariant && variants.includes(preferredVariant)
          ? preferredVariant
          : (variants[0] ?? 'default');

      await runtime.ensureNeeds(mod.meta?.needs ?? []);
      if (seq !== loadSeq) return;

      loadedStory = mod;
      activeVariant = resolvedVariant;
      loadError = null;
      await tick();
      if (seq === loadSeq) stageReady = true;
    } catch (e: unknown) {
      if (seq !== loadSeq) return;
      loadedStory = null;
      loadError = e instanceof Error ? e.message : 'Failed to load story';
      await tick();
      if (seq === loadSeq) stageReady = true;
    }
  }

  function applyUrlFromLocation() {
    const parsed = parseWorkbenchUrl(window.location.search, window.location.hash);
    isolated = parsed.isolated;
    if (parsed.theme) theme = parsed.theme;
    if (parsed.accent) accent = parsed.accent;
    widthOverride = parsed.width;
    requestedStory = parsed.story;
    requestedVariant = parsed.variant;

    const targetEntry = parsed.story
      ? resolveStoryEntry(storyEntries, parsed.story)
      : (storyEntries[0] ?? null);

    void loadEntry(targetEntry, parsed.variant);
  }

  function handleSelectStory(entry: WorkbenchStoryEntry) {
    requestedStory = entry.id;
    requestedVariant = null;
    void loadEntry(entry, null).then(() => {
      pushUrlState();
    });
  }

  function handleSelectVariant(variant: string) {
    activeVariant = variant;
    requestedVariant = variant;
    pushUrlState();
  }

  function handleToggleTheme() {
    theme = theme === 'dark' ? 'light' : 'dark';
    pushUrlState();
  }

  function handleSelectAccent(next: WorkbenchAccent) {
    accent = next;
    pushUrlState();
  }

  function handleSelectWidth(next: number | null) {
    widthOverride = next;
    pushUrlState();
  }

  async function handleReseed() {
    reseedError = null;
    try {
      await runtime.reseed();
      await tick();
      stageReady = true;
    } catch (e: unknown) {
      reseedError = e instanceof Error ? e.message : 'Failed to reseed sandbox';
    }
  }

  onMount(() => {
    const unsub = runtime.onChange((snapshot) => {
      runtimeSnapshot = snapshot;
    });

    const onLocationChange = () => applyUrlFromLocation();
    window.addEventListener('hashchange', onLocationChange);
    window.addEventListener('popstate', onLocationChange);

    applyUrlFromLocation();

    return () => {
      window.removeEventListener('hashchange', onLocationChange);
      window.removeEventListener('popstate', onLocationChange);
      unsub();
      runtime.dispose();
    };
  });
</script>

{#if isolated}
  <main
    id="workbench-stage"
    class="wb-isolated-stage"
    data-workbench-ready={stageReady ? 'true' : 'false'}
    data-workbench-story={activeEntry?.id ?? ''}
    data-workbench-variant={activeVariant}
    data-workbench-error={loadError ?? undefined}
    style:padding="{stagePadding}px"
  >
    <div
      class="wb-stage-inner"
      style:width={stageWidth ? `${stageWidth}px` : '100%'}
      style:max-width="100%"
    >
      {#if loadError}
        <div class="wb-error-card" role="alert">
          <p class="wb-error-title">Workbench error</p>
          <p class="wb-error-msg">{loadError}</p>
        </div>
      {:else if loadedStory}
        {@const StoryComponent = loadedStory.default}
        {#key `${activeEntry?.id ?? ''}:${activeVariant}:${runtimeSnapshot.revision}`}
          <StoryComponent variant={activeVariant} sandbox={runtime.sandbox} />
        {/key}
      {:else}
        <div class="wb-loading">
          <Spinner size={18} label="Loading story" />
        </div>
      {/if}
    </div>
  </main>
{:else}
  <div class="wb-shell">
    <aside class="wb-sidebar" aria-label="Story browser">
      <div class="wb-brand">
        <span class="wb-brand-mark" aria-hidden="true"></span>
        <span class="wb-brand-title">Roger Workbench</span>
        <span class="wb-brand-count">{storyEntries.length}</span>
      </div>

      <div class="wb-search-wrap">
        <Search size={13} aria-hidden="true" />
        <input
          type="search"
          class="wb-search-input"
          placeholder="Filter stories..."
          aria-label="Filter stories"
          bind:value={searchQuery}
        />
      </div>

      <nav class="wb-story-nav" aria-label="Component stories">
        {#if storyEntries.length === 0}
          <div class="wb-sidebar-empty">
            No stories discovered yet. Add a <code>*.workbench.svelte</code> file under
            <code>src/lib/components/</code>.
          </div>
        {:else if groupedEntries.length === 0}
          <div class="wb-sidebar-empty">No stories match "{searchQuery}".</div>
        {:else}
          {#each groupedEntries as group (group.category)}
            <div class="wb-cat-group">
              <div class="wb-cat-label">{group.category}</div>
              {#each group.items as entry (entry.id)}
                {@const isActive = activeEntry?.id === entry.id}
                {@const count = variantCounts[entry.id]}
                <button
                  type="button"
                  class="wb-story-btn"
                  class:active={isActive}
                  aria-current={isActive ? 'page' : undefined}
                  onclick={() => handleSelectStory(entry)}
                >
                  <span class="wb-story-name">{entry.name}</span>
                  {#if typeof count === 'number'}
                    <span class="wb-story-count">{count}</span>
                  {/if}
                </button>
              {/each}
            </div>
          {/each}
        {/if}
      </nav>
    </aside>

    <div class="wb-main">
      <WorkbenchToolbar
        storyName={loadedStory?.meta.title || activeEntry?.name || ''}
        category={loadedStory?.meta.category || activeEntry?.category || ''}
        variants={loadedStory?.meta.variants ?? []}
        {activeVariant}
        {theme}
        {accent}
        width={widthOverride}
        wsConnected={runtimeSnapshot.wsConnected}
        reseeding={runtimeSnapshot.reseeding}
        {inspectorOpen}
        logCount={runtimeSnapshot.logs.length}
        {isolatedUrl}
        onSelectVariant={handleSelectVariant}
        onToggleTheme={handleToggleTheme}
        onSelectAccent={handleSelectAccent}
        onSelectWidth={handleSelectWidth}
        onReseed={handleReseed}
        onToggleInspector={() => (inspectorOpen = !inspectorOpen)}
      />

      {#if reseedError}
        <div class="wb-reseed-banner" role="alert">
          <span>Reseed failed: {reseedError}</span>
          <button type="button" class="wb-banner-close" onclick={() => (reseedError = null)}>
            Dismiss
          </button>
        </div>
      {/if}

      <div class="wb-canvas-scroll">
        <main
          id="workbench-stage"
          class="wb-stage"
          data-workbench-ready={stageReady ? 'true' : 'false'}
          data-workbench-story={activeEntry?.id ?? ''}
          data-workbench-variant={activeVariant}
          data-workbench-error={loadError ?? undefined}
          style:padding="{stagePadding}px"
        >
          <div
            class="wb-stage-inner"
            style:width={stageWidth ? `${stageWidth}px` : '100%'}
            style:max-width="100%"
          >
            {#if loadError}
              <div class="wb-error-card" role="alert">
                <p class="wb-error-title">Unable to render story</p>
                <p class="wb-error-msg">{loadError}</p>
              </div>
            {:else if !activeEntry}
              <div class="wb-empty-stage">
                <p class="wb-empty-title">No component stories found</p>
                <p class="wb-empty-msg">
                  Create a co-located <code>*.workbench.svelte</code> file anywhere in
                  <code>src/lib/components/</code> to mount it here with the real sandbox backend.
                </p>
              </div>
            {:else if loadedStory}
              {@const StoryComponent = loadedStory.default}
              {#if loadedStory.meta.description}
                <p class="wb-story-desc">{loadedStory.meta.description}</p>
              {/if}
              {#key `${activeEntry.id}:${activeVariant}:${runtimeSnapshot.revision}`}
                <StoryComponent variant={activeVariant} sandbox={runtime.sandbox} />
              {/key}
            {:else}
              <div class="wb-loading">
                <Spinner size={18} label="Loading story" />
                <span>Loading {activeEntry.name}...</span>
              </div>
            {/if}
          </div>
        </main>
      </div>

      {#if inspectorOpen}
        <WorkbenchInspector
          entries={runtimeSnapshot.logs}
          onClear={() => runtime.clearLogs()}
          onClose={() => (inspectorOpen = false)}
        />
      {/if}
    </div>
  </div>
{/if}

<style>
  :global(html),
  :global(body),
  :global(#workbench) {
    height: 100%;
    margin: 0;
    background: var(--bg-chat);
    color: var(--text-primary);
    font-family: var(--font-sans);
  }

  .wb-shell {
    display: flex;
    height: 100%;
    width: 100%;
    overflow: hidden;
  }

  .wb-sidebar {
    width: 240px;
    min-width: 240px;
    display: flex;
    flex-direction: column;
    background: var(--bg-sidebar);
    border-right: 1px solid var(--border-subtle);
    overflow: hidden;
  }

  .wb-brand {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 13px 14px 10px;
  }

  .wb-brand-mark {
    width: 10px;
    height: 10px;
    border-radius: 3px;
    background: var(--accent-color);
    flex-shrink: 0;
  }

  .wb-brand-title {
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--text-strong);
    flex: 1;
  }

  .wb-brand-count {
    font-size: var(--text-2xs);
    color: var(--text-muted);
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    padding: 1px 6px;
    font-variant-numeric: tabular-nums;
  }

  .wb-search-wrap {
    display: flex;
    align-items: center;
    gap: 7px;
    margin: 0 12px 10px;
    padding: 0 9px;
    height: 30px;
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    color: var(--text-muted);
  }

  .wb-search-wrap:focus-within {
    border-color: var(--accent-border);
  }

  .wb-search-input {
    flex: 1;
    min-width: 0;
    border: none;
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-sm);
    outline: none;
  }

  .wb-search-input::placeholder {
    color: var(--text-muted);
  }

  .wb-story-nav {
    flex: 1;
    overflow-y: auto;
    padding: 0 8px 16px;
  }

  .wb-cat-group {
    margin-bottom: 12px;
  }

  .wb-cat-label {
    padding: 4px 8px;
    font-size: var(--text-2xs);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--text-muted);
  }

  .wb-story-btn {
    width: 100%;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 8px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-sm);
    text-align: left;
    cursor: pointer;
    transition: background var(--dur-fast) var(--ease-out), color var(--dur-fast) var(--ease-out);
  }

  .wb-story-btn:hover {
    background: var(--sidebar-row-hover);
    color: var(--text-primary);
  }

  .wb-story-btn.active {
    background: var(--accent-soft);
    color: var(--text-strong);
    font-weight: 500;
  }

  .wb-story-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wb-story-count {
    font-size: var(--text-2xs);
    color: var(--text-muted);
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    padding: 0 5px;
    min-width: 16px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }

  .wb-sidebar-empty {
    padding: 12px 10px;
    color: var(--text-muted);
    font-size: var(--text-sm);
    line-height: 1.45;
  }

  .wb-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--bg-chat);
  }

  .wb-reseed-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 14px;
    background: var(--danger-soft);
    border-bottom: 1px solid var(--danger-border);
    color: var(--danger);
    font-size: var(--text-sm);
  }

  .wb-banner-close {
    border: 1px solid var(--danger-border);
    background: transparent;
    color: var(--danger);
    border-radius: var(--radius-sm);
    padding: 2px 8px;
    font: inherit;
    font-size: var(--text-xs);
    cursor: pointer;
  }

  .wb-canvas-scroll {
    flex: 1;
    position: relative;
    transform: translateZ(0);
    overflow: auto;
    display: flex;
    flex-direction: column;
  }

  .wb-stage,
  .wb-isolated-stage {
    flex: 1;
    display: flex;
    justify-content: center;
    align-items: flex-start;
    box-sizing: border-box;
    min-height: 100%;
    background: var(--bg-chat);
  }

  .wb-stage-inner {
    margin: 0 auto;
    box-sizing: border-box;
    min-width: 0;
  }

  .wb-story-desc {
    margin: 0 0 14px;
    font-size: var(--text-sm);
    color: var(--text-secondary);
  }

  .wb-loading {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 10px;
    padding: 48px 16px;
    color: var(--text-secondary);
    font-size: var(--text-sm);
  }

  .wb-error-card,
  .wb-empty-stage {
    max-width: 520px;
    margin: 32px auto;
    padding: 18px 20px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
  }

  .wb-error-card {
    border-color: var(--danger-border);
    background: var(--danger-soft);
  }

  .wb-error-title,
  .wb-empty-title {
    margin: 0 0 6px;
    font-size: var(--text-md);
    font-weight: 600;
    color: var(--text-strong);
  }

  .wb-error-title {
    color: var(--danger);
  }

  .wb-error-msg,
  .wb-empty-msg {
    margin: 0;
    font-size: var(--text-sm);
    color: var(--text-secondary);
    line-height: 1.5;
  }

  .wb-story-btn:focus-visible,
  .wb-banner-close:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }
</style>
