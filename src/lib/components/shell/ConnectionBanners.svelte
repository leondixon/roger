<script lang="ts">
  import { RefreshCw, WifiOff } from 'lucide-svelte';
  import { store } from '../../stores/app.svelte';
  import { Banner, Button } from '../ui';

  /** Grace period before showing the reconnect strip, so brief WS blips don't flash it. */
  const WS_STRIP_DELAY_MS = 1500;

  let wsStripVisible = $state(false);
  $effect(() => {
    if (!store.ready || store.wsConnected || store.initError) {
      wsStripVisible = false;
      return;
    }
    const timer = setTimeout(() => (wsStripVisible = true), WS_STRIP_DELAY_MS);
    return () => clearTimeout(timer);
  });
</script>

{#if store.initError || wsStripVisible}
  <div class="connection-banners">
    {#if store.initError}
      <Banner tone="error" compact>
        <p class="init-error-text">
          <strong>Connection error:</strong>
          <span>{store.initError}</span>
        </p>
        {#snippet actions()}
          <Button variant="danger" size="xs" onclick={() => void store.retryInit()}>Retry</Button>
        {/snippet}
      </Banner>
    {/if}

    {#if wsStripVisible}
      <Banner tone="warning" compact role="status">
        {#snippet icon()}
          <WifiOff size={14} />
        {/snippet}
        Reconnecting to backend…
        {#snippet actions()}
          <Button variant="secondary" size="xs" onclick={() => store.reconnectWs()}>
            <RefreshCw size={12} aria-hidden="true" />
            Retry
          </Button>
        {/snippet}
      </Banner>
    {/if}
  </div>
{/if}

<style>
  .connection-banners {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 0 6px 6px;
  }

  .init-error-text {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
</style>
