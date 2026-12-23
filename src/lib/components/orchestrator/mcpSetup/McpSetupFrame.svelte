<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { McpSetup } from '../../../types';
  import { Banner } from '../../ui';
  import type { McpSetupRunner } from './runner.svelte';

  interface Props {
    setup: McpSetup;
    runner: McpSetupRunner;
    children: Snippet;
    footer: Snippet;
  }

  let { setup, runner, children, footer }: Props = $props();
</script>

<div class="card-body">
  {#if setup.request_text}
    <p class="asked">You asked: “{setup.request_text}”</p>
  {/if}
  {@render children()}
  {#if runner.error}
    <Banner tone="error" noAutoFix compact>{runner.error}</Banner>
  {/if}
</div>
<footer class="card-foot">
  {@render footer()}
</footer>

<style>
  .card-body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 20px 22px;
  }

  .card-body > :global(*) {
    flex: 0 0 auto;
  }

  .asked {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .card-foot {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
    padding: 11px 22px;
    border-top: 1px solid var(--border-subtle);
  }

  .card-foot > :global(.foot-space) {
    flex: 1;
  }
</style>
