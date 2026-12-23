<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { Bot, Plus, RefreshCw, Trash2 } from 'lucide-svelte';
  import { store } from '../../stores/app.svelte';
  import type { AgentStatusView, ProviderModelOption } from '../../types';
  import Badge from '../ui/Badge.svelte';
  import Banner from '../ui/Banner.svelte';
  import Button from '../ui/Button.svelte';
  import ConfirmBar from '../ui/ConfirmBar.svelte';
  import IconButton from '../ui/IconButton.svelte';
  import Switch from '../ui/Switch.svelte';
  import FieldGrid from './FieldGrid.svelte';
  import type { SectionId } from './model';
  import type { SettingsSearch } from './search.svelte';
  import SettingsCard from './SettingsCard.svelte';
  import SettingsSection from './SettingsSection.svelte';
  import SettingText from './SettingText.svelte';
  import type { AgentFormState } from './state.svelte';
  import StatusBadge from './StatusBadge.svelte';
  import TextInput from './TextInput.svelte';

  interface Props {
    search: SettingsSearch;
    onOpen: (id: SectionId) => void;
    form: AgentFormState;
  }

  let { search, onOpen, form }: Props = $props();

  const REFRESH_ID = 'settings-agents-refresh';

  let confirmingDeleteId = $state<string | null>(null);

  const listEntry = $derived(search.entry('agents-list'));
  const addEntry = $derived(search.entry('agents-add'));

  function uniqueModels(models: ProviderModelOption[]): ProviderModelOption[] {
    const seen = new Set<string>();
    return models.filter((m) => {
      if (!m.id || seen.has(m.id)) return false;
      seen.add(m.id);
      return true;
    });
  }

  const allModelOptions = $derived(
    uniqueModels([
      ...(store.providerModels?.antigravity?.models ?? []),
      ...(store.providerModels?.claude_code?.models ?? [])
    ])
  );

  onMount(() => {
    void store.refreshAgents();
  });

  async function toggleAgentEnabled(agent: AgentStatusView) {
    try {
      await store.upsertAgent({
        id: agent.id,
        name: agent.name,
        description: agent.description,
        transport: agent.transport,
        command: agent.command,
        args: agent.args,
        env: agent.env,
        default_model: agent.default_model,
        enabled: !agent.enabled
      });
    } catch (e: any) {
      store.showToast(e?.message || 'Failed to update agent', { variant: 'error' });
    }
  }

  async function cancelDelete() {
    const id = confirmingDeleteId;
    confirmingDeleteId = null;
    await tick();
    if (id) document.getElementById(`agent-delete-${id}`)?.focus();
  }

  async function removeAgent(agent: AgentStatusView) {
    if (!(await form.remove(agent))) return;
    confirmingDeleteId = null;
    // The deleted row held focus; keep it inside the modal so focusTrap still applies.
    await tick();
    (document.getElementById(REFRESH_ID) ?? document.getElementById('settings-section-heading-agents'))?.focus();
  }
</script>

<SettingsSection id="agents" {search} {onOpen}>
  {#snippet actions()}
    <Button id={REFRESH_ID} variant="secondary" size="sm" onclick={() => void store.refreshAgents()}>
      <RefreshCw size={12} aria-hidden="true" />
      <span>Refresh</span>
    </Button>
  {/snippet}

  {#if search.show('agents-list')}
    <div class="setting-block">
      <SettingText labelId="agents-list-label" label={listEntry.label} description={listEntry.description} {search} />
      <ul class="agent-list" role="list" aria-labelledby="agents-list-label">
        {#each store.agents as agent (agent.id)}
          <SettingsCard as="li">
            {#snippet icon()}<Bot size={15} aria-hidden="true" />{/snippet}
            {#snippet heading()}
              <strong>{agent.name}</strong>
              <Badge size="xs" pill mono variant="outline">{agent.id}</Badge>
              {#if agent.available}
                <StatusBadge tone="ok" label="Available" />
              {:else}
                <StatusBadge tone="neutral" label="Not found · Check command" />
              {/if}
            {/snippet}
            {#snippet actions()}
              <span id={`agent-enable-label-${agent.id}`} class="sr-only">Enable {agent.name}</span>
              <span id={`agent-enable-label-${agent.id}-desc`} class="sr-only">
                Disabled agents can’t run threads.
              </span>
              <Switch
                id={`agent-enable-${agent.id}`}
                labelledBy={`agent-enable-label-${agent.id}`}
                describedBy={`agent-enable-label-${agent.id}-desc`}
                checked={agent.enabled}
                onChange={() => void toggleAgentEnabled(agent)}
              />
              {#if !agent.builtin && confirmingDeleteId !== agent.id}
                <IconButton
                  id={`agent-delete-${agent.id}`}
                  variant="danger"
                  ariaLabel={`Delete agent ${agent.name}`}
                  title="Delete custom agent"
                  onclick={() => (confirmingDeleteId = agent.id)}
                >
                  <Trash2 size={13} aria-hidden="true" />
                </IconButton>
              {/if}
            {/snippet}

            {#if confirmingDeleteId === agent.id}
              <ConfirmBar
                compact
                message={`Removes “${agent.name}” from agents.json. Threads can no longer use it.`}
                confirmLabel="Delete agent"
                busy={form.deletingId === agent.id}
                onConfirm={() => void removeAgent(agent)}
                onCancel={() => void cancelDelete()}
              />
            {/if}
            {#if agent.description}
              <p class="card-detail">{agent.description}</p>
            {/if}
            <div class="agent-cmd-line">
              <Badge size="xs" pill mono variant="outline">{agent.transport}</Badge>
              <code class="selectable">
                {agent.resolved_command || agent.command}
                {agent.args.length > 0 ? ` ${agent.args.join(' ')}` : ''}
              </code>
            </div>
          </SettingsCard>
        {/each}
      </ul>
    </div>
  {/if}

  {#if search.show('agents-add')}
    <SettingsCard
      as="form"
      aria-labelledby="agents-add-label"
      onsubmit={(e: SubmitEvent) => {
        e.preventDefault();
        void form.submit();
      }}
    >
      {#snippet icon()}<Plus size={14} aria-hidden="true" />{/snippet}
      {#snippet heading()}
        <SettingText labelId="agents-add-label" label={addEntry.label} description={addEntry.description} {search} />
      {/snippet}

      {#if form.error}
        <Banner tone="error" noAutoFix compact>{form.error}</Banner>
      {/if}

      <FieldGrid>
        <label for="new-agent-id">Agent ID</label>
        <TextInput id="new-agent-id" fluid placeholder="e.g. codex-acp" bind:value={form.id} required />

        <label for="new-agent-name">Display name</label>
        <TextInput id="new-agent-name" fluid placeholder="e.g. Codex ACP" bind:value={form.name} required />

        <span id="new-agent-transport-label">Transport</span>
        <span class="static-value" aria-labelledby="new-agent-transport-label">ACP (JSON-RPC stdio)</span>

        <label for="new-agent-command">Command</label>
        <TextInput
          id="new-agent-command"
          fluid
          placeholder="e.g. npx or /usr/local/bin/my-agent"
          bind:value={form.command}
          required
        />

        <label for="new-agent-args">Arguments</label>
        <TextInput
          id="new-agent-args"
          fluid
          placeholder="Space-separated args (e.g. acp --stdio)"
          bind:value={form.args}
        />

        <label for="new-agent-model">Default model</label>
        <TextInput
          id="new-agent-model"
          fluid
          placeholder="Optional default model"
          list="settings-all-models"
          autocomplete="off"
          bind:value={form.defaultModel}
        />
        <datalist id="settings-all-models">
          {#each allModelOptions as m (m.id)}
            <option value={m.id}>{m.name}</option>
          {/each}
        </datalist>

        <label for="new-agent-desc">Description</label>
        <TextInput id="new-agent-desc" fluid placeholder="Short description" bind:value={form.description} />
      </FieldGrid>

      {#snippet footer()}
        <Button type="submit" variant="primary" loading={form.saving}>
          {#if !form.saving}<Plus size={13} aria-hidden="true" />{/if}
          <span>{form.saving ? 'Saving…' : 'Add Agent'}</span>
        </Button>
      {/snippet}
    </SettingsCard>
  {/if}
</SettingsSection>

<style>
  .setting-block {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .setting-block > :global(.setting-text) {
    flex: none;
  }

  .agent-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .agent-cmd-line {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11.5px;
    color: var(--text-secondary);
    overflow-x: auto;
  }

  .agent-cmd-line code {
    font-family: var(--font-mono);
    font-size: 11.5px;
    color: var(--text-primary);
  }

  .static-value {
    font-size: 12.5px;
    color: var(--text-primary);
  }
</style>
