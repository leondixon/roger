<script lang="ts">
  import { Check } from 'lucide-svelte';
  import { describeThreadStatus } from '../../threadStatus';
  import type { OrchTask } from '../../types';
  import { Button, Popover, SearchInput } from '../ui';

  interface Props {
    open: boolean;
    anchorEl: HTMLElement | null;
    label: string;
    candidates: readonly OrchTask[];
    selectedIds: readonly string[];
    onToggle: (id: string) => void;
    onClose: (restoreFocus?: boolean) => void;
    /** Shows a button to act on the selection. Leave out when each toggle takes effect at once. */
    confirmLabel?: string;
    onConfirm?: () => void;
    busy?: boolean;
  }

  let {
    open,
    anchorEl,
    label,
    candidates,
    selectedIds,
    onToggle,
    onClose,
    confirmLabel,
    onConfirm,
    busy = false
  }: Props = $props();

  let query = $state('');
  let listEl = $state<HTMLDivElement | null>(null);

  const visible = $derived.by(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    return candidates.filter((t) => words.every((word) => t.title.toLowerCase().includes(word)));
  });

  $effect(() => {
    if (!open) query = '';
  });

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Enter' && (e.metaKey || e.ctrlKey) && onConfirm && selectedIds.length > 0) {
      e.preventDefault();
      onConfirm();
      return;
    }
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    const rows = [...(listEl?.querySelectorAll<HTMLButtonElement>('[role="checkbox"]') ?? [])];
    if (rows.length === 0) return;
    e.preventDefault();
    const index = rows.indexOf(document.activeElement as HTMLButtonElement);
    const step = e.key === 'ArrowDown' ? 1 : -1;
    const next = index === -1 && step === -1 ? rows.length - 1 : index + step;
    rows[(next + rows.length) % rows.length].focus();
  }
</script>

<Popover
  {open}
  {anchorEl}
  {onClose}
  ariaLabel={label}
  autofocus={false}
  minWidth="300px"
  onkeydown={handleKeydown}
>
  <div class="picker">
    <SearchInput bind:value={query} ariaLabel="Search threads" placeholder="Search threads" size="sm" autofocus />
    <div bind:this={listEl} class="picker-list" role="group" aria-label={label}>
      {#each visible as thread (thread.id)}
        {@const selected = selectedIds.includes(thread.id)}
        <button
          type="button"
          role="checkbox"
          aria-checked={selected}
          class="picker-row"
          title={thread.title}
          onclick={() => onToggle(thread.id)}
        >
          <span class="picker-box" class:selected aria-hidden="true">
            {#if selected}<Check size={10} strokeWidth={3} />{/if}
          </span>
          <span class="picker-title">{thread.title}</span>
          <span class="picker-status">
            {describeThreadStatus(thread).label}
          </span>
        </button>
      {:else}
        <p class="picker-empty">
          {candidates.length === 0 ? 'No other open threads.' : 'No threads match.'}
        </p>
      {/each}
    </div>
    {#if onConfirm && confirmLabel}
      <div class="picker-foot">
        <Button
          size="sm"
          variant="primary"
          loading={busy}
          disabled={busy || selectedIds.length === 0}
          onclick={onConfirm}
        >
          {confirmLabel}
        </Button>
      </div>
    {/if}
  </div>
</Popover>

<style>
  .picker {
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: min(340px, calc(100vw - 32px));
    padding: 8px;
  }

  .picker-list {
    display: flex;
    flex-direction: column;
    max-height: 260px;
    overflow-y: auto;
  }

  .picker-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 28px;
    padding: 4px 6px;
    border-radius: var(--radius-sm);
    color: var(--text-primary);
    font-size: var(--text-sm);
    text-align: left;
  }

  .picker-row:hover {
    background: var(--bg-surface-hover);
  }

  .picker-row:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .picker-box {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 14px;
    height: 14px;
    border: 1px solid var(--border-strong);
    border-radius: 4px;
    color: var(--text-on-accent);
  }

  .picker-box.selected {
    border-color: var(--accent-color);
    background: var(--accent-color);
  }

  .picker-title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .picker-status {
    flex: none;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .picker-empty {
    margin: 0;
    padding: 8px 6px;
    color: var(--text-muted);
    font-size: var(--text-sm);
  }

  .picker-foot {
    display: flex;
    justify-content: flex-end;
  }
</style>
