<script lang="ts">
  import { onMount } from 'svelte';
  import { Plus, X } from 'lucide-svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import type { HoldRequest } from '../../stores/holdRequest.svelte';
  import ThreadPicker from './ThreadPicker.svelte';

  interface Props {
    hold: HoldRequest;
  }

  let { hold }: Props = $props();

  const uid = $props.id();
  let addEl = $state<HTMLButtonElement | null>(null);

  onMount(() => registerEscapeLayer(`hold-bar-${uid}`, () => hold.dismiss()));
</script>

<section class="hold-bar" aria-labelledby={`${uid}-title`}>
  <p id={`${uid}-title`} class="hold-title" aria-live="polite">
    {hold.picks.length > 0
      ? `Hold this card until ${hold.picks.length === 1 ? 'this thread is' : 'these threads are'} done?`
      : 'Hold this card? Pick the threads to wait for.'}
  </p>
  <div class="hold-chips">
    {#each hold.picks as thread (thread.id)}
      <span class="hold-chip" title={thread.title}>
        <span class="hold-chip-title">{thread.title}</span>
        <button
          type="button"
          class="hold-chip-remove"
          aria-label={`Don’t wait for ${thread.title}`}
          disabled={hold.busy}
          onclick={() => hold.toggle(thread.id)}
        >
          <X size={11} aria-hidden="true" />
        </button>
      </span>
    {/each}
    <button
      bind:this={addEl}
      type="button"
      class="hold-add"
      aria-haspopup="dialog"
      aria-expanded={hold.pickerOpen}
      disabled={hold.busy}
      onclick={() => (hold.pickerOpen = !hold.pickerOpen)}
    >
      <Plus size={11} aria-hidden="true" />
      Add thread
    </button>
  </div>
</section>

<ThreadPicker
  open={hold.pickerOpen}
  anchorEl={addEl}
  label="Threads to wait for"
  candidates={hold.candidates}
  selectedIds={hold.picks.map((t) => t.id)}
  onToggle={(id) => hold.toggle(id)}
  onClose={(restoreFocus) => {
    hold.pickerOpen = false;
    if (restoreFocus) addEl?.focus();
  }}
/>

<style>
  .hold-bar {
    flex: 0 0 auto;
    margin: 0 22px 12px;
    padding: 10px 12px 12px;
    border: 1px solid var(--accent-border);
    border-radius: var(--radius-md);
    background: var(--accent-soft);
  }

  .hold-title {
    margin: 0;
    color: var(--text-primary);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .hold-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    max-height: 114px;
    margin-top: 8px;
    overflow-y: auto;
  }

  .hold-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    max-width: 260px;
    height: 24px;
    padding: 0 4px 0 8px;
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: var(--text-xs);
  }

  .hold-chip-title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hold-chip-remove {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 18px;
    height: 18px;
    border-radius: 4px;
    color: var(--text-muted);
  }

  .hold-chip-remove:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .hold-add {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 24px;
    padding: 0 8px;
    border: 1px dashed var(--border-strong);
    border-radius: var(--radius-sm);
    color: var(--text-secondary);
    font-size: var(--text-xs);
  }

  .hold-add:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .hold-chip-remove:focus-visible,
  .hold-add:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }
</style>
