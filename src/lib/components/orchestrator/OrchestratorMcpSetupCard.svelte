<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { Check } from 'lucide-svelte';
  import { api } from '../../api';
  import {
    connectErrorText,
    connectView,
    hostOf,
    selectedCandidate,
    setupName,
    setupView,
    stepTrail
  } from '../../mcpSetup';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type { McpSetup } from '../../types';
  import { Button, Spinner } from '../ui';
  import McpSetupAccessStep from './mcpSetup/McpSetupAccessStep.svelte';
  import McpSetupAddressStep from './mcpSetup/McpSetupAddressStep.svelte';
  import McpSetupConnectStep from './mcpSetup/McpSetupConnectStep.svelte';
  import McpSetupFrame from './mcpSetup/McpSetupFrame.svelte';
  import McpSetupManageStep from './mcpSetup/McpSetupManageStep.svelte';
  import { McpSetupRunner } from './mcpSetup/runner.svelte';

  interface Props {
    setup: McpSetup;
    deckIndex?: number;
    deckTotal?: number;
  }

  let { setup, deckIndex = 0, deckTotal = 1 }: Props = $props();

  const runner = new McpSetupRunner();

  let addAnyway = $state(false);
  let cardEl = $state<HTMLElement | null>(null);

  const name = $derived(setupName(setup));
  const view = $derived(setupView(setup, addAnyway));
  const trail = $derived(stepTrail(setup, view));
  const screen = $derived(view === 'connect' ? `connect:${connectView(setup)}` : view);

  const status = $derived.by(() => {
    if (view === 'lookup') return `Looking for ${name}…`;
    if (view === 'connect') {
      const stage = connectView(setup);
      if (stage === 'contacting') {
        return `Contacting ${hostOf(selectedCandidate(setup)?.url ?? '') || name}…`;
      }
      if (stage === 'testing') return `Testing ${name}…`;
      if (stage === 'waiting') return 'Waiting for you to finish in the browser';
    }
    if (setup.test?.state === 'running') return `Testing ${name}…`;
    if (setup.test?.state === 'failed') return connectErrorText(setup.test.error.kind).title;
    if (setup.test?.state === 'passed') return `${name} connected`;
    return '';
  });

  let shownScreen: string | null = null;
  $effect(() => {
    const next = screen;
    untrack(() => {
      if (shownScreen !== null && shownScreen !== next) {
        runner.error = null;
        void focusHeading();
      }
      shownScreen = next;
    });
  });

  async function focusHeading() {
    await tick();
    const active = document.activeElement;
    // Slow steps finish on their own, so never pull focus from somewhere else the user went.
    if (active && active !== document.body && !cardEl?.contains(active)) return;
    cardEl?.querySelector<HTMLElement>('[data-step-heading]')?.focus();
  }

  function dismiss() {
    void runner.run('dismiss', async () => {
      await api.dismissMcpSetup(setup.id);
      orchestratorStore.removeMcpSetup(setup.id);
    });
  }
</script>

<article class="deck-card mcp-setup" bind:this={cardEl} aria-label="MCP setup card">
  <header class="card-head">
    <div class="card-head-left">
      <span class="kind-label">
        <span class="kind-dot" aria-hidden="true"></span>
        MCP setup
      </span>
      <span class="meta-sep" aria-hidden="true">·</span>
      <span class="card-name" title={name}>{name}</span>
    </div>
    <div class="card-head-right">
      <ol class="trail" aria-label="Steps">
        {#each trail as step (step.label)}
          <li class={step.state} aria-current={step.state === 'current' ? 'step' : undefined}>
            {#if step.state === 'done'}
              <Check size={11} aria-hidden="true" />
              <span class="sr-only">Done:</span>
            {/if}
            {step.label}
          </li>
        {/each}
      </ol>
      <span class="deck-pos">{deckIndex + 1} / {deckTotal}</span>
    </div>
  </header>

  <p class="sr-only" role="status">{status}</p>

  {#if view === 'address'}
    <McpSetupAddressStep {setup} {name} {runner} onDismiss={dismiss} />
  {:else if view === 'connect'}
    <McpSetupConnectStep
      {setup}
      {name}
      {runner}
      onDismiss={dismiss}
      onAddAnyway={() => (addAnyway = true)}
    />
  {:else if view === 'access'}
    <McpSetupAccessStep
      {setup}
      {name}
      {runner}
      onBackFromFailure={addAnyway && setup.step === 'connect' ? () => (addAnyway = false) : null}
    />
  {:else if view === 'manage' && setup.server}
    <McpSetupManageStep {setup} server={setup.server} {name} {runner} onDismiss={dismiss} />
  {:else}
    <McpSetupFrame {setup} {runner}>
      <h2 class="working" tabindex="-1" data-step-heading>
        <Spinner /> Looking for {name}…
      </h2>
      {#snippet footer()}
        <Button variant="ghost" loading={runner.busy === 'dismiss'} onclick={dismiss}>Not now</Button>
      {/snippet}
    </McpSetupFrame>
  {/if}
</article>

<style>
  .deck-card {
    container-type: inline-size;
    display: flex;
    flex-direction: column;
    width: 100%;
    max-height: calc(100vh - 230px);
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-lg);
    background: var(--bg-surface);
    box-shadow: 0 2px 14px rgba(0, 0, 0, 0.16);
    overflow: hidden;
  }

  .card-head {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 11px 22px;
    border-bottom: 1px solid var(--border-subtle);
    font-size: var(--text-xs);
  }

  .card-head-left,
  .card-head-right {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .card-head-right {
    flex: none;
    gap: 14px;
  }

  .kind-label {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 6px;
    color: var(--accent-text);
    font-weight: 600;
    letter-spacing: 0.02em;
  }

  .kind-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: currentColor;
  }

  .meta-sep {
    color: var(--border-medium);
    user-select: none;
  }

  .card-name {
    color: var(--text-primary);
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .trail {
    display: flex;
    gap: 12px;
    margin: 0;
    padding: 0;
    list-style: none;
    color: var(--text-muted);
  }

  .trail li {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    white-space: nowrap;
  }

  .trail li.current {
    color: var(--text-primary);
    font-weight: 600;
  }

  .trail li.done {
    color: var(--success);
  }

  @container (max-width: 520px) {
    .trail li:not(.current):not(:only-child) {
      position: absolute;
      width: 1px;
      height: 1px;
      overflow: hidden;
      clip-path: inset(50%);
    }
  }

  .deck-pos {
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
  }

  /* Shared by the step components, so every step reads the same. */
  .mcp-setup :global(h2) {
    margin: 0;
    color: var(--text-strong);
    font-size: 16px;
    font-weight: 600;
    line-height: 1.35;
    overflow-wrap: anywhere;
  }

  .mcp-setup :global(h2:focus) {
    outline: none;
  }

  .mcp-setup :global(h2:focus-visible) {
    outline: 2px solid var(--focus-ring);
    outline-offset: 3px;
    border-radius: 2px;
  }

  .mcp-setup :global(:is(p, ul, ol, fieldset)) {
    margin: 0;
    padding: 0;
  }

  .mcp-setup :global(ul) {
    list-style: none;
  }

  .mcp-setup :global(fieldset) {
    border: none;
    min-width: 0;
  }

  .mcp-setup :global(legend) {
    padding: 0;
  }

  .mcp-setup :global(.lead) {
    margin-top: 4px;
    color: var(--text-secondary);
  }

  .mcp-setup :global(.lbl) {
    display: block;
    margin: 0 0 6px;
    color: var(--text-primary);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .mcp-setup :global(.stack) {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .mcp-setup :global(.hint) {
    color: var(--text-muted);
    font-size: var(--text-sm);
  }

  .mcp-setup :global(.rows + .hint),
  .mcp-setup :global(.field + .hint) {
    margin-top: 6px;
  }

  .mcp-setup :global(.note) {
    padding: 10px 12px;
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    background: var(--bg-surface-hover);
    color: var(--text-secondary);
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .mcp-setup :global(.note.warn) {
    border-color: var(--warning-border);
    background: var(--warning-soft);
    color: var(--text-primary);
  }

  .mcp-setup :global(.note.ok) {
    background: var(--success-soft);
    color: var(--text-primary);
  }

  .mcp-setup :global(.note b) {
    font-weight: 600;
  }

  .mcp-setup :global(.link) {
    padding: 0;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    text-decoration: underline;
    cursor: pointer;
  }

  .mcp-setup :global(.working) {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text-secondary);
  }

  .mcp-setup :global(.addr) {
    padding: 14px 16px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-md);
    background: var(--bg-chat);
  }

  .mcp-setup :global(.addr code) {
    display: block;
    color: var(--text-secondary);
    font-family: var(--font-mono);
    font-size: 14px;
    line-height: 1.5;
    overflow-wrap: anywhere;
  }

  .mcp-setup :global(.addr code.command) {
    white-space: pre-wrap;
  }

  .mcp-setup :global(.addr code strong) {
    color: var(--text-strong);
    font-weight: 600;
  }

  .mcp-setup :global(.addr p) {
    margin-top: 6px;
    color: var(--text-secondary);
    font-size: var(--text-sm);
  }

  .mcp-setup :global(.field) {
    width: 100%;
    box-sizing: border-box;
    height: 32px;
    padding: 0 10px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-md);
    background: var(--bg-chat);
    color: var(--text-primary);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }

  .mcp-setup :global(.field:focus) {
    outline: none;
    border-color: var(--focus-ring);
  }

  .mcp-setup :global(.match) {
    display: flex;
    flex-direction: column;
    width: 100%;
    padding: 10px 12px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    text-align: left;
    overflow-wrap: anywhere;
    cursor: pointer;
  }

  .mcp-setup :global(.match:hover) {
    background: var(--bg-surface-hover);
  }

  .mcp-setup :global(.match strong) {
    font-weight: 500;
  }

  .mcp-setup :global(.match span) {
    color: var(--text-muted);
    font-size: var(--text-sm);
  }

  .mcp-setup :global(.match .match-warn) {
    color: var(--warning);
  }

  .mcp-setup :global(.rows) {
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-md);
  }

  .mcp-setup :global(.row) {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 12px;
  }

  .mcp-setup :global(.row + .row) {
    border-top: 1px solid var(--border-subtle);
  }

  .mcp-setup :global(.row-label) {
    flex: none;
    width: 92px;
    color: var(--text-muted);
    font-size: var(--text-sm);
  }

  .mcp-setup :global(.row-value) {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .mcp-setup :global(.row-detail) {
    color: var(--text-muted);
    font-size: var(--text-sm);
  }

  .mcp-setup :global(code) {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }

  @container (max-width: 420px) {
    .mcp-setup :global(.row) {
      gap: 8px;
    }

    .mcp-setup :global(.row-label) {
      width: 60px;
    }
  }

  .mcp-setup :global(.mcp-remove) {
    color: var(--danger);
  }
</style>
