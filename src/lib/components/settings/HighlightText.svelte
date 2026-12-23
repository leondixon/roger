<script lang="ts">
  import type { SettingsSearch } from './search.svelte';

  interface Props {
    text: string;
    search?: SettingsSearch;
  }

  let { text, search }: Props = $props();

  const parts = $derived(search ? search.highlightParts(text) : [{ text, match: false }]);
</script>

{#each parts as part, i (i)}{#if part.match}<mark class="search-hit">{part.text}</mark>{:else}{part.text}{/if}{/each}

<style>
  .search-hit {
    background: var(--accent-soft);
    color: inherit;
    border-radius: 3px;
    padding: 0 1px;
  }
</style>
