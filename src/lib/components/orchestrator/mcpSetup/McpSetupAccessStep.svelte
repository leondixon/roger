<script lang="ts">
  import { api } from '../../../api';
  import {
    accessPayload,
    accessReady,
    agentChoices,
    initialAccess,
    joinNames,
    primaryAction,
    repoChoices,
    type McpAccessSelection
  } from '../../../mcpSetup';
  import { store } from '../../../stores/app.svelte';
  import { orchestratorStore } from '../../../stores/orchestrator.svelte';
  import type { McpSetup } from '../../../types';
  import { Button } from '../../ui';
  import McpSetupAccessFields from './McpSetupAccessFields.svelte';
  import McpSetupFrame from './McpSetupFrame.svelte';
  import type { McpSetupRunner } from './runner.svelte';

  interface Props {
    setup: McpSetup;
    name: string;
    runner: McpSetupRunner;
    /** Set after "Add anyway": returns to the failed test. */
    onBackFromFailure?: (() => void) | null;
  }

  let { setup, name, runner, onBackFromFailure = null }: Props = $props();

  const uid = $props.id();
  const toolsId = `mcp-tools-${uid}`;

  let draft = $state<McpAccessSelection | null>(null);
  let allTools = $state(false);

  const repos = $derived(repoChoices(setup, store.projects));
  const agents = $derived(agentChoices(setup, store.agents));
  const agentIds = $derived(agents.map((a) => a.id));
  const selection = $derived(
    draft ?? initialAccess(setup, repos.map((r) => r.path), agentIds)
  );
  const tools = $derived(setup.test?.state === 'passed' ? setup.test.tools : null);
  const primary = $derived(
    primaryAction(setup, {
      access: selection,
      agentIds,
      addAnyway: onBackFromFailure !== null
    })
  );
  const locked = $derived(runner.busy !== null);

  const toolSummary = $derived.by(() => {
    if (!tools) return '';
    if (tools.length === 0) return `${name} offers no tools.`;
    const first = tools.slice(0, 3).map((t) => t.name);
    if (tools.length === 1) return `${name} offers 1 tool, ${first[0]}.`;
    return `${name} offers ${tools.length} tools, including ${joinNames(first)}.`;
  });

  function add() {
    if (!accessReady(selection, agentIds)) return;
    const allowFailed = onBackFromFailure !== null;
    void runner.run('finish', async () => {
      await api.finishMcpSetup(setup.id, {
        ...accessPayload(selection, agentIds),
        ...(allowFailed ? { allow_failed: true } : {})
      });
      orchestratorStore.removeMcpSetup(setup.id);
      store.showToast(`Added ${name}`, { variant: 'success' });
      void store.refreshMcpServers();
    });
  }

  function back() {
    if (onBackFromFailure) {
      onBackFromFailure();
      return;
    }
    void runner.run('back', () =>
      orchestratorStore.mcpAction(setup.id, () => api.backMcpSetup(setup.id, 'connect'))
    );
  }
</script>

<McpSetupFrame {setup} {runner}>
  <h2 tabindex="-1" data-step-heading>Who should be able to use {name}?</h2>

  {#if tools}
    <div class="note ok">
      <b>Connected.</b>
      {toolSummary}
      {#if tools.length > 0}
        <button
          type="button"
          class="link"
          aria-expanded={allTools}
          aria-controls={toolsId}
          onclick={() => (allTools = !allTools)}
        >
          {allTools ? 'Hide' : 'See all'}
        </button>
      {/if}
      <ul id={toolsId} class="tools" hidden={!allTools}>
        {#each tools as tool (tool.name)}
          <li><code>{tool.name}</code></li>
        {/each}
      </ul>
    </div>
  {:else if onBackFromFailure}
    <p class="note warn">
      <b>Not checked.</b>
      The connection test failed, so {name} may not work.
    </p>
  {/if}

  <McpSetupAccessFields
    {selection}
    {repos}
    {agents}
    {locked}
    onChange={(next) => (draft = next)}
  />

  <p class="hint">
    {#if primary?.disabled}Choose at least one repo and one agent.{/if}
    Running threads pick it up on their next turn.
  </p>

  {#snippet footer()}
    <Button variant="ghost" loading={runner.busy === 'back'} onclick={back}>Back</Button>
    <span class="foot-space"></span>
    {#if primary}
      <Button
        variant="primary"
        loading={runner.busy === 'finish'}
        disabled={primary.disabled || (locked && runner.busy !== 'finish')}
        onclick={add}
      >
        {primary.label}
      </Button>
    {/if}
  {/snippet}
</McpSetupFrame>

<style>
  .tools {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    max-height: 140px;
    overflow-y: auto;
    margin-top: 8px;
  }

  .tools[hidden] {
    display: none;
  }
</style>
