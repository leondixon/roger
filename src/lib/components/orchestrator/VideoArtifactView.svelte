<script lang="ts">
  import { Film } from 'lucide-svelte';
  import { EmptyState } from '../ui';

  interface Props {
    src: string;
    title: string;
  }

  // The parent keys this component by artifact id, so a playback failure never carries across.
  let { src, title }: Props = $props();

  let failed = $state(false);
</script>

<div class="video-stage">
  {#if failed}
    <div role="alert">
      <EmptyState
        compact
        title="This video can’t be played here"
        description="The file may be missing or use an unsupported format. Use the actions above to save it or open it in another app."
      >
        {#snippet icon()}<Film size={18} />{/snippet}
      </EmptyState>
    </div>
  {:else}
    <!-- svelte-ignore a11y_media_has_caption -->
    <video
      class="video-player"
      controls
      preload="metadata"
      {src}
      aria-label={`Video player for ${title}`}
      onerror={() => (failed = true)}
    ></video>
  {/if}
</div>

<style>
  .video-stage {
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: center;
    min-height: 0;
    min-width: 0;
    width: 100%;
    padding: 16px;
    background: #0c0d10;
  }

  .video-player {
    max-width: 100%;
    max-height: 100%;
    border-radius: var(--radius-sm);
    background: #000;
  }

  .video-player:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }
</style>
