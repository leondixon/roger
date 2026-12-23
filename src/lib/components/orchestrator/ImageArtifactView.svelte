<script lang="ts">
  import { ImageOff } from 'lucide-svelte';
  import { EmptyState } from '../ui';

  interface Props {
    src: string;
    title: string;
  }

  // The parent keys this component by source, so a load failure never carries across.
  let { src, title }: Props = $props();

  let failed = $state(false);
</script>

<div class="image-stage">
  {#if failed}
    <div role="alert">
      <EmptyState
        compact
        title="This image can’t be shown"
        description="The file may have been removed, for example with a cleaned-up worktree. Ask the thread to capture it again."
      >
        {#snippet icon()}<ImageOff size={18} />{/snippet}
      </EmptyState>
    </div>
  {:else}
    <img class="image" {src} alt={title} onerror={() => (failed = true)} />
  {/if}
</div>

<style>
  .image-stage {
    display: flex;
    flex: 1;
    min-height: 0;
    width: 100%;
    height: 100%;
    align-items: center;
    justify-content: center;
    padding: 16px;
    overflow: auto;
  }

  .image {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
    border-radius: var(--radius-sm);
  }
</style>
