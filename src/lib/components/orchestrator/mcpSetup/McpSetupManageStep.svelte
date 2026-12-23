<script lang="ts">
  import { tick } from 'svelte';
  import { api } from '../../../api';
  import {
    accessPayload,
    accessReady,
    agentChoices,
    connectErrorText,
    initialAccess,
    repoChoices,
    selectedCandidate,
    type McpAccessSelection
  } from '../../../mcpSetup';
  import { store } from '../../../stores/app.svelte';
  import { orchestratorStore } from '../../../stores/orchestrator.svelte';
  import type { McpSavedServer, McpSetup } from '../../../types';
  import { Banner, Button, ConfirmBar, Spinner } from '../../ui';
  import McpSetupAccessFields from './McpSetupAccessFields.svelte';
  import McpSetupFrame from './McpSetupFrame.svelte';
  import type { McpSetupRunner } from './runner.svelte';

  interface Props {
    setup: McpSetup;
    server: McpSavedServer;
    name: string;
    runner: McpSetupRunner;
    onDismiss: () => void;
  }

  let { setup, server, name, runner, onDismiss }: Props = $props();

  let editing = $state<'repos' | 'agents' | null>(null);
  let draft = $state<McpAccessSelection | null>(null);
  let removeAsked = $state(false);
  let removeCancelled = $state(false);
  let removeEl = $state<HTMLButtonElement | null>(null);
  let reposEl = $state<HTMLButtonElement | null>(null);
  let agentsEl = $state<HTMLButtonElement | null>(null);

  const confirmingRemove = $derived(removeAsked || (setup.confirm_remove && !removeCancelled));
  const isCommand = $derived(server.transport === 'stdio');
  const repos = $derived(repoChoices(setup, store.projects));
  const agents = $derived(agentChoices(setup, store.agents));
  const agentIds = $derived(agents.map((a) => a.id));
  const saved = $derived(initialAccess(setup, repos.map((r) => r.path), agentIds));
  const selection = $derived(draft ?? saved);
  const locked = $derived(runner.busy !== null);

  const repoSummary = $derived(
    saved.allRepos
      ? 'All repos'
      : saved.repos.map((path) => repos.find((r) => r.path === path)?.label ?? path).join(', ')
  );
  const agentSummary = $derived(
    saved.agents.map((id) => agents.find((a) => a.id === id)?.label ?? id).join(', ') ||
      'All agents'
  );

  const credential = $derived.by(() => {
    if (server.auth === 'oauth') {
      return { label: 'Sign-in', value: 'Signed in with your browser', action: 'Sign out' };
    }
    if (server.auth === 'key') {
      return { label: 'API key', value: 'Saved securely', action: 'Replace key' };
    }
    if (setup.auth === 'none' && !selectedCandidate(setup)?.inputs.length) {
      return { label: 'Sign-in', value: 'Not needed', action: null };
    }
    const wantsKey = setup.auth === 'key' || isCommand;
    return wantsKey
      ? { label: 'API key', value: 'None saved', action: 'Add key' }
      : { label: 'Sign-in', value: 'Not signed in', action: 'Sign in' };
  });

  const added = $derived.by(() => {
    const date = server.added_at ? new Date(server.added_at) : null;
    if (!date || Number.isNaN(date.getTime())) return null;
    return `Added ${date.toLocaleDateString('en-GB', { day: 'numeric', month: 'long' })}`;
  });

  function back(step: 'address' | 'connect', action: string) {
    void runner.run(action, () =>
      orchestratorStore.mcpAction(setup.id, () => api.backMcpSetup(setup.id, step))
    );
  }

  function credentialAction() {
    if (server.auth !== 'oauth') {
      back('connect', 'credential');
      return;
    }
    void runner.run('credential', () =>
      orchestratorStore.mcpAction(setup.id, () => api.signOutMcpSetup(setup.id))
    );
  }

  function test() {
    void runner.run('test', () =>
      orchestratorStore.mcpAction(setup.id, () => api.testMcpSetup(setup.id))
    );
  }

  async function stopEditing() {
    const opener = editing === 'repos' ? reposEl : agentsEl;
    editing = null;
    draft = null;
    await tick();
    opener?.focus();
  }

  function save() {
    if (!accessReady(selection, agentIds)) return;
    void runner.run('access', async () => {
      await orchestratorStore.mcpAction(setup.id, () =>
        api.setMcpSetupAccess(setup.id, accessPayload(selection, agentIds))
      );
      void store.refreshMcpServers();
      await stopEditing();
    });
  }

  function remove() {
    void runner.run('remove', async () => {
      await api.removeMcpSetup(setup.id);
      orchestratorStore.removeMcpSetup(setup.id);
      store.showToast(`Removed ${name}`, { variant: 'success' });
      void store.refreshMcpServers();
    });
  }

  async function cancelRemove() {
    removeAsked = false;
    removeCancelled = true;
    await tick();
    removeEl?.focus();
  }
</script>

{#snippet accessRow(
  kind: 'repos' | 'agents',
  label: string,
  summary: string
)}
  <li class="row" class:editing={editing === kind}>
    <span class="row-label">{label}</span>
    {#if editing === kind}
      <div class="row-value">
        <McpSetupAccessFields
          {selection}
          {repos}
          {agents}
          show={kind}
          {locked}
          onChange={(next) => (draft = next)}
        />
        <div class="row-actions">
          <Button size="sm" variant="ghost" disabled={locked} onclick={() => void stopEditing()}>
            Cancel
          </Button>
          <Button
            size="sm"
            variant="primary"
            loading={runner.busy === 'access'}
            disabled={!accessReady(selection, agentIds)}
            onclick={save}
          >
            Save
          </Button>
        </div>
      </div>
    {:else}
      <div class="row-value">{summary}</div>
    {/if}
  </li>
{/snippet}

<McpSetupFrame {setup} {runner}>
  <div>
    <h2 tabindex="-1" data-step-heading>{name}</h2>
    {#if added}<p class="lead">{added}</p>{/if}
  </div>

  <ul class="rows">
    <li class="row">
      <span class="row-label">{isCommand ? 'Command' : 'Address'}</span>
      <div class="row-value"><code class="selectable">{server.target}</code></div>
      <Button
        size="sm"
        variant="ghost"
        aria-label={`Change ${isCommand ? 'command' : 'address'}`}
        loading={runner.busy === 'address'}
        onclick={() => back('address', 'address')}
      >
        Change
      </Button>
    </li>
    <li class="row">
      <span class="row-label">{credential.label}</span>
      <div class="row-value">{credential.value}</div>
      {#if credential.action}
        <Button
          size="sm"
          variant="ghost"
          loading={runner.busy === 'credential'}
          onclick={credentialAction}
        >
          {credential.action}
        </Button>
      {/if}
    </li>
    {#if editing === 'repos'}
      {@render accessRow('repos', 'Repos', repoSummary)}
    {:else}
      <li class="row">
        <span class="row-label">Repos</span>
        <div class="row-value">{repoSummary}</div>
        <Button
          bind:el={reposEl}
          size="sm"
          variant="ghost"
          aria-label="Change repos"
          onclick={() => {
            draft = null;
            editing = 'repos';
          }}
        >
          Change
        </Button>
      </li>
    {/if}
    {#if editing === 'agents'}
      {@render accessRow('agents', 'Agents', agentSummary)}
    {:else}
      <li class="row">
        <span class="row-label">Agents</span>
        <div class="row-value">{agentSummary}</div>
        <Button
          bind:el={agentsEl}
          size="sm"
          variant="ghost"
          aria-label="Change agents"
          onclick={() => {
            draft = null;
            editing = 'agents';
          }}
        >
          Change
        </Button>
      </li>
    {/if}
  </ul>

  {#if setup.test?.state === 'running'}
    <p class="working"><Spinner /> Testing the connection…</p>
  {:else if setup.test?.state === 'passed'}
    {@const count = setup.test.tools.length}
    <p class="note ok">
      <b>Connected.</b>
      {name} offers {count === 1 ? '1 tool' : `${count} tools`}.
    </p>
  {:else if setup.test?.state === 'failed'}
    {@const text = connectErrorText(setup.test.error.kind)}
    <Banner tone="error" noAutoFix title={text.title}>{text.fix}</Banner>
  {/if}

  <p class="hint">
    If you change the {isCommand ? 'command' : 'address'}, you’ll allow the new one and sign in again.
  </p>

  {#snippet footer()}
    {#if confirmingRemove}
      <div class="confirm">
        <ConfirmBar
          message={`Remove ${name}?`}
          description="Agents lose it on their next turn. Its saved keys and sign-in are deleted."
          confirmLabel="Remove"
          busy={runner.busy === 'remove'}
          onConfirm={remove}
          onCancel={() => void cancelRemove()}
        />
      </div>
    {:else}
      <Button
        bind:el={removeEl}
        variant="ghost"
        class="mcp-remove"
        onclick={() => (removeAsked = true)}
      >
        Remove {name}
      </Button>
      <span class="foot-space"></span>
      <Button
        variant="secondary"
        loading={runner.busy === 'test' || setup.test?.state === 'running'}
        onclick={test}
      >
        Test connection
      </Button>
      <Button variant="primary" loading={runner.busy === 'dismiss'} onclick={onDismiss}>Done</Button>
    {/if}
  {/snippet}
</McpSetupFrame>

<style>
  .confirm {
    flex: 1;
    min-width: 0;
  }

  .row.editing {
    align-items: flex-start;
  }

  .row-actions {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
    margin-top: 8px;
  }
</style>
