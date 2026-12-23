<script lang="ts">
  import { ShieldQuestion } from 'lucide-svelte';
  import { api } from '../api';
  import type { WorkspaceTrust } from '../types';
  import { Banner, Button } from './ui';

  interface Props {
    chatId: string | null;
    projectId: string | null;
  }

  let { chatId, projectId }: Props = $props();

  let trust = $state<WorkspaceTrust | null>(null);
  let saving = $state<boolean | null>(null);
  let error = $state('');

  const workspaceName = $derived(trust?.root.split('/').filter(Boolean).pop() ?? '');
  const visible = $derived(Boolean(trust && trust.trusted === null && trust.servers.length > 0));

  async function load(target: { chatId: string | null; projectId: string | null }, isStale: () => boolean) {
    try {
      const result = await api.checkWorkspaceTrust(target);
      if (!isStale()) trust = result;
    } catch (e) {
      if (!isStale()) error = e instanceof Error ? e.message : String(e);
    }
  }

  $effect(() => {
    let stale = false;
    trust = null;
    error = '';
    void load({ chatId, projectId }, () => stale);
    return () => {
      stale = true;
    };
  });

  async function decide(trusted: boolean) {
    if (!trust || saving !== null) return;
    saving = trusted;
    error = '';
    try {
      await api.setWorkspaceTrust(trust.root, trusted);
      trust = { ...trust, trusted };
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      saving = null;
    }
  }
</script>

{#if visible && trust}
  <div class="workspace-trust">
    <Banner tone="warning" compact title={`Trust ${workspaceName}?`}>
      {#snippet icon()}<ShieldQuestion size={14} />{/snippet}
      <span>
        This workspace declares {trust.servers.length} MCP
        {trust.servers.length === 1 ? 'server' : 'servers'} that agents will run on your machine:
        <span class="selectable">{trust.servers.join(', ')}</span>.
      </span>
      {#if error}
        <span class="workspace-trust-error" role="alert" data-no-autofix>{error}</span>
      {/if}
      {#snippet actions()}
        <Button size="sm" variant="ghost" loading={saving === false} onclick={() => void decide(false)}>
          Don't trust
        </Button>
        <Button size="sm" variant="primary" loading={saving === true} onclick={() => void decide(true)}>
          Trust
        </Button>
      {/snippet}
    </Banner>
  </div>
{/if}

<style>
  .workspace-trust {
    margin-bottom: 8px;
  }

  .workspace-trust-error {
    display: block;
    margin-top: 4px;
    color: var(--danger);
  }
</style>
