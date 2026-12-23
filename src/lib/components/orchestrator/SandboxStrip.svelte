<script lang="ts">
  import { Banner, Button, Spinner } from '../ui';
  import type { SandboxState } from '../../sandboxSession';

  interface Props {
    sandbox: SandboxState;
    onReset: () => void;
    onStop: () => void;
    onRetry: () => void;
    onDismiss: () => void;
  }

  let { sandbox, onReset, onStop, onRetry, onDismiss }: Props = $props();
</script>

{#if sandbox.phase === 'starting'}
  <div class="sbx-strip">
    <span class="sbx-text" role="status">
      <Spinner size={12} />
      {sandbox.connection ? 'Resetting the sandbox…' : 'Starting a sandbox with the pixel fruit shop…'}
    </span>
  </div>
{:else if sandbox.phase === 'ready'}
  <div class="sbx-strip">
    <span class="sbx-text" role="status">
      <strong>Sandbox · pixel fruit shop · made-up data</strong>
      {#if !sandbox.modelAvailable}
        <span class="sbx-warning">New prompts won't get replies: Claude isn't set up here.</span>
      {/if}
    </span>
    <span class="sbx-actions">
      <Button size="xs" variant="ghost" title="Start the shop over" onclick={onReset}>Reset</Button>
      <Button size="xs" variant="ghost" title="Stop the sandbox" onclick={onStop}>Stop</Button>
    </span>
  </div>
{:else if sandbox.phase === 'failed'}
  <div class="sbx-banner">
    <Banner tone="error" role="status" compact noAutoFix {onDismiss}>
      {sandbox.error}
      {#snippet actions()}
        <Button size="xs" variant="secondary" onclick={onRetry}>Try again</Button>
      {/snippet}
    </Banner>
  </div>
{:else if sandbox.notice}
  <div class="sbx-banner">
    <Banner compact {onDismiss}>{sandbox.notice}</Banner>
  </div>
{/if}

<style>
  .sbx-strip {
    flex: 0 0 auto;
    min-height: 32px;
    padding: 4px 12px;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 4px 12px;
    background: var(--bg-elevated);
    border-bottom: 1px solid var(--border-subtle);
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }

  .sbx-text {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
    min-width: 0;
  }

  .sbx-text strong {
    color: var(--text-primary);
    font-weight: 600;
  }

  .sbx-warning {
    color: var(--warning);
  }

  .sbx-actions {
    display: flex;
    gap: 4px;
    margin-left: auto;
  }

  .sbx-banner {
    flex: 0 0 auto;
    padding: 6px 12px;
    border-bottom: 1px solid var(--border-subtle);
  }
</style>
