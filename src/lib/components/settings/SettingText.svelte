<script lang="ts">
  import type { Snippet } from 'svelte';
  import HighlightText from './HighlightText.svelte';
  import type { SettingsSearch } from './search.svelte';

  interface Props {
    label: string | Snippet;
    description?: string | Snippet;
    labelId?: string;
    /** Defaults to `${labelId}-desc`; controls reference it via aria-describedby. */
    descriptionId?: string;
    /** Renders the label as a `<label for>` instead of a span. */
    forId?: string;
    /** Highlights string label/description with the active search terms. */
    search?: SettingsSearch;
  }

  let { label, description, labelId, descriptionId, forId, search }: Props = $props();

  const descId = $derived(descriptionId ?? (labelId ? `${labelId}-desc` : undefined));
</script>

{#snippet text(value: string | Snippet)}
  {#if typeof value === 'string'}<HighlightText text={value} {search} />{:else}{@render value()}{/if}
{/snippet}

<div class="setting-text">
  {#if forId}
    <label id={labelId} for={forId} class="setting-label">{@render text(label)}</label>
  {:else}
    <span id={labelId} class="setting-label">{@render text(label)}</span>
  {/if}
  {#if description}
    <p id={descId} class="setting-desc">{@render text(description)}</p>
  {/if}
</div>

<style>
  .setting-text {
    flex: 1 1 220px;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .setting-label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
    font-weight: 500;
    color: var(--text-strong);
  }

  .setting-desc {
    margin: 0;
    font-size: 12px;
    line-height: 1.4;
    color: var(--text-secondary);
  }

  .setting-desc :global(code) {
    font-family: var(--font-mono);
    font-size: 11px;
  }
</style>
