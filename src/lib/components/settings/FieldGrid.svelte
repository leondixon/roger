<script lang="ts">
  import type { Snippet } from 'svelte';

  let { children }: { children: Snippet } = $props();
</script>

<div class="field-grid">{@render children()}</div>

<style>
  .field-grid {
    display: grid;
    grid-template-columns: 140px 1fr;
    align-items: center;
    gap: 8px 12px;
    font-size: 12.5px;
    color: var(--text-secondary);
  }

  @media (max-width: 640px) {
    .field-grid {
      grid-template-columns: 1fr;
    }
  }
</style>
