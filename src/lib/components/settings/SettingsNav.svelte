<script lang="ts">
  import { Bot, Cloud, Cpu, Keyboard, Plug, Server, ShieldCheck, SlidersHorizontal } from 'lucide-svelte';
  import { store } from '../../stores/app.svelte';
  import Badge from '../ui/Badge.svelte';
  import { SECTIONS, type SectionId } from './model';
  import type { SettingsSearch } from './search.svelte';

  interface Props {
    search: SettingsSearch;
    onSelect: (id: SectionId) => void;
  }

  let { search, onSelect }: Props = $props();

  let navEl = $state<HTMLDivElement | null>(null);

  function handleKeydown(e: KeyboardEvent, idx: number) {
    let nextIdx = idx;
    if (e.key === 'ArrowDown' || e.key === 'ArrowRight') nextIdx = (idx + 1) % SECTIONS.length;
    else if (e.key === 'ArrowUp' || e.key === 'ArrowLeft') nextIdx = (idx - 1 + SECTIONS.length) % SECTIONS.length;
    else if (e.key === 'Home') nextIdx = 0;
    else if (e.key === 'End') nextIdx = SECTIONS.length - 1;
    else return;

    e.preventDefault();
    onSelect(SECTIONS[nextIdx].id);
    navEl?.querySelectorAll<HTMLButtonElement>('[role="tab"]')[nextIdx]?.focus();
  }
</script>

<div bind:this={navEl} class="nav-list" role="tablist" aria-orientation="vertical" aria-label="Settings sections">
  {#each SECTIONS as section, idx (section.id)}
    {@const selected = !search.searching && store.settingsTab === section.id}
    {@const count = search.matchCountBySection.get(section.id) ?? 0}
    <button
      type="button"
      role="tab"
      id={`settings-tab-${section.id}`}
      aria-selected={selected}
      aria-controls="settings-content"
      tabindex={store.settingsTab === section.id ? 0 : -1}
      class="nav-item"
      class:active={selected}
      class:dim={search.searching && count === 0}
      onclick={() => onSelect(section.id)}
      onkeydown={(e) => handleKeydown(e, idx)}
    >
      <span class="nav-icon" aria-hidden="true">
        {#if section.id === 'general'}<SlidersHorizontal size={14} />
        {:else if section.id === 'shortcuts'}<Keyboard size={14} />
        {:else if section.id === 'approvals'}<ShieldCheck size={14} />
        {:else if section.id === 'agents'}<Bot size={14} />
        {:else if section.id === 'mcp'}<Server size={14} />
        {:else if section.id === 'providers'}<Cpu size={14} />
        {:else if section.id === 'integrations'}<Plug size={14} />
        {:else}<Cloud size={14} />{/if}
      </span>
      <span class="nav-label">{section.label}</span>
      {#if search.searching && count > 0}
        <Badge size="xs" pill variant="outline">{count}<span class="sr-only"> matches</span></Badge>
      {:else if !search.searching && section.id === 'approvals' && store.savedApprovals.length > 0}
        <Badge size="xs" pill variant="outline">
          {store.savedApprovals.length}<span class="sr-only"> saved</span>
        </Badge>
      {:else if !search.searching && section.id === 'mcp' && store.mcpServers.length > 0}
        <Badge size="xs" pill variant="outline">
          {store.mcpServers.filter((s) => s.enabled).length}<span class="sr-only"> enabled</span>
        </Badge>
      {/if}
    </button>
  {/each}
</div>

<style>
  .nav-list {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .nav-item {
    display: flex;
    align-items: center;
    gap: 8px;
    height: var(--row-h, 32px);
    padding: 0 8px;
    border: none;
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--text-secondary);
    font-size: 13px;
    font-weight: 500;
    text-align: left;
    cursor: pointer;
    transition: background-color var(--dur-fast) ease, color var(--dur-fast) ease;
  }

  .nav-item:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .nav-item.active {
    background: var(--bg-surface-active);
    color: var(--text-strong);
  }

  .nav-item.dim {
    opacity: 0.55;
  }

  .nav-item:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .nav-icon {
    display: inline-flex;
    flex: none;
  }

  .nav-label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  @media (max-width: 640px) {
    /* Wrap rather than scroll: a hidden-overflow strip silently cut off the last sections. */
    .nav-list {
      flex-direction: row;
      flex-wrap: wrap;
      gap: 4px;
    }

    .nav-item {
      flex: none;
      white-space: nowrap;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .nav-item {
      transition: none;
    }
  }
</style>
