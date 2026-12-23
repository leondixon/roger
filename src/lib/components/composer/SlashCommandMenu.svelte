<script lang="ts">
  import { Sparkles } from 'lucide-svelte';
  import { Badge, Popover } from '../ui';
  import type { SkillInfo } from '../../types';

  interface Props {
    open: boolean;
    anchorEl: HTMLElement | null;
    /** Matches the composer shell so the list spans the full input width. */
    width: number;
    id: string;
    popoverKey: string;
    skills: SkillInfo[];
    query: string;
    loading: boolean;
    selectedIndex: number;
    optionId: (idx: number) => string;
    onSelect: (skill: SkillInfo) => void;
    onHighlight: (idx: number) => void;
    onDismiss: () => void;
  }

  let {
    open,
    anchorEl,
    width,
    id,
    popoverKey,
    skills,
    query,
    loading,
    selectedIndex,
    optionId,
    onSelect,
    onHighlight,
    onDismiss
  }: Props = $props();

  let panelEl = $state<HTMLDivElement | null>(null);

  $effect(() => {
    if (!open || !panelEl) return;
    panelEl.querySelector<HTMLElement>(`#${optionId(selectedIndex)}`)?.scrollIntoView({ block: 'nearest' });
  });
</script>

<Popover
  {open}
  {anchorEl}
  {id}
  {popoverKey}
  onClose={onDismiss}
  placement="top"
  offset={8}
  role="listbox"
  ariaLabel="Loaded skills"
  autofocus={false}
  minWidth={`${width}px`}
  maxWidth={`${width}px`}
  bind:panelEl
>
  <!-- Keyboard stays in the textarea (combobox); swallowing mousedown keeps focus there on click. -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="slash-menu" onmousedown={(e) => e.preventDefault()}>
    <div class="slash-menu-header">
      <span class="slash-menu-title">
        <Sparkles size={12} aria-hidden="true" />
        <span>Skills</span>
      </span>
      <span class="slash-menu-count">
        {#if loading}
          Loading…
        {:else}
          {skills.length} {skills.length === 1 ? 'skill' : 'skills'}
        {/if}
      </span>
    </div>

    {#if skills.length === 0}
      <div class="slash-menu-empty" role="status">
        {#if loading}
          Loading skills…
        {:else if query}
          No matching skills for "/{query}"
        {:else}
          No skills loaded
        {/if}
      </div>
    {:else}
      <div class="slash-menu-list">
        {#each skills as skill, idx (skill.name)}
          <button
            type="button"
            id={optionId(idx)}
            class="slash-item"
            class:selected={idx === selectedIndex}
            role="option"
            tabindex="-1"
            aria-selected={idx === selectedIndex}
            onmouseenter={() => onHighlight(idx)}
            onclick={() => onSelect(skill)}
          >
            <div class="slash-item-top">
              <span class="slash-item-name">/{skill.name}</span>
              {#if skill.argument_hint}
                <span class="slash-item-hint">{skill.argument_hint}</span>
              {/if}
              {#if skill.source === 'project'}
                <Badge tone="accent" size="xs" pill class="slash-item-badge">project</Badge>
              {:else if skill.source === 'builtin'}
                <Badge tone="accent" size="xs" pill class="slash-item-badge">roger</Badge>
              {/if}
            </div>
            {#if skill.description}
              <span class="slash-item-desc">{skill.description}</span>
            {/if}
          </button>
        {/each}
      </div>
    {/if}
  </div>
</Popover>

<style>
  .slash-menu {
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .slash-menu-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 4px 8px 6px;
    border-bottom: 1px solid var(--border-subtle);
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .slash-menu-title {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-weight: 500;
    color: var(--text-secondary);
  }

  .slash-menu-count {
    font-size: 11px;
    color: var(--text-muted);
  }

  .slash-menu-list {
    max-height: 280px;
    overflow-y: auto;
    padding: 4px 2px 2px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .slash-menu-empty {
    padding: 12px 8px;
    font-size: 12.5px;
    color: var(--text-muted);
    text-align: center;
  }

  .slash-item {
    width: 100%;
    border: none;
    background: transparent;
    color: var(--text-primary);
    text-align: left;
    padding: 7px 10px;
    border-radius: 9px;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 2px;
    transition: background var(--motion-fast, 120ms) var(--ease-out, cubic-bezier(0.2, 0.8, 0.2, 1));
  }

  .slash-item:hover,
  .slash-item.selected {
    background: var(--bg-surface-hover);
  }

  .slash-item-top {
    display: flex;
    align-items: baseline;
    gap: 7px;
    min-width: 0;
  }

  .slash-item-name {
    font-size: 13px;
    font-weight: 550;
    color: var(--skill-blue);
    white-space: nowrap;
    flex-shrink: 0;
  }

  .slash-item-hint {
    font-size: 11.5px;
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
    flex: 1;
  }

  .slash-item-top :global(.slash-item-badge) {
    margin-left: auto;
  }

  .slash-item-desc {
    font-size: 12px;
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
