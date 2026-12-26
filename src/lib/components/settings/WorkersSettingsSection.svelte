<script lang="ts">
  import { onMount, tick } from 'svelte';
  import {
    Activity,
    Cloud,
    Pause,
    Play,
    Plus,
    RefreshCw,
    Server,
    Terminal,
    Trash2
  } from 'lucide-svelte';
  import { store } from '../../stores/app.svelte';
  import type { WorkerNodeStatus, WorkerNodeView } from '../../types';
  import Badge from '../ui/Badge.svelte';
  import Banner from '../ui/Banner.svelte';
  import Button from '../ui/Button.svelte';
  import ConfirmBar from '../ui/ConfirmBar.svelte';
  import CopyButton from '../ui/CopyButton.svelte';
  import EmptyState from '../ui/EmptyState.svelte';
  import IconButton from '../ui/IconButton.svelte';
  import Switch from '../ui/Switch.svelte';
  import FieldGrid from './FieldGrid.svelte';
  import type { SectionId, StatusTone } from './model';
  import type { SettingsSearch } from './search.svelte';
  import SecretInput from './SecretInput.svelte';
  import SettingRow from './SettingRow.svelte';
  import SettingsCard from './SettingsCard.svelte';
  import SettingsSection from './SettingsSection.svelte';
  import SettingText from './SettingText.svelte';
  import StatusBadge from './StatusBadge.svelte';
  import TextInput from './TextInput.svelte';

  interface Props {
    search: SettingsSearch;
    onOpen: (id: SectionId) => void;
  }

  let { search, onOpen }: Props = $props();

  const REFRESH_ID = 'settings-workers-refresh';
  const INSTALL_SNIPPET =
    'curl -fsSL https://github.com/leondixon/roger/releases/latest/download/install-worker.sh | sh\nroger-backend worker init --name "Mac Mini"';

  const STATUS_META: Record<WorkerNodeStatus, { tone: StatusTone; label: string }> = {
    online: { tone: 'ok', label: 'Online' },
    degraded: { tone: 'warn', label: 'Degraded' },
    draining: { tone: 'warn', label: 'Draining' },
    offline: { tone: 'error', label: 'Offline' }
  };

  let pairName = $state('');
  let pairUrl = $state('');
  let pairToken = $state('');
  let pairAutoSync = $state(true);
  let pairing = $state(false);
  let pairError = $state<string | null>(null);

  let refreshing = $state(false);
  let syncingAll = $state(false);
  let syncingId = $state<string | null>(null);
  let testingId = $state<string | null>(null);
  let drainingId = $state<string | null>(null);
  let togglingId = $state<string | null>(null);
  let deletingId = $state<string | null>(null);
  let confirmingDeleteId = $state<string | null>(null);

  const listEntry = $derived(search.entry('workers-list'));
  const pairEntry = $derived(search.entry('workers-pair'));
  const installEntry = $derived(search.entry('workers-install'));

  onMount(() => {
    void store.refreshWorkers();
  });

  function formatPct(value: number | null | undefined): string {
    if (value === null || value === undefined || !Number.isFinite(value)) return '—';
    return `${Math.max(0, Math.min(100, Math.round(value)))}%`;
  }

  function formatRam(worker: WorkerNodeView): string {
    const total = worker.telemetry.ram_total_gb;
    const pct = formatPct(worker.telemetry.ram_pct);
    if (!Number.isFinite(total) || total <= 0) return pct;
    const totalLabel = total >= 10 ? `${Math.round(total)}` : total.toFixed(1);
    return `${pct} (${totalLabel} GB)`;
  }

  async function handleRefresh() {
    refreshing = true;
    try {
      await store.refreshWorkers();
    } finally {
      refreshing = false;
    }
  }

  async function handlePair(e: SubmitEvent) {
    e.preventDefault();
    const name = pairName.trim();
    const tailscaleUrl = pairUrl.trim();
    const pairingToken = pairToken.trim();
    if (!name || !tailscaleUrl || !pairingToken) {
      pairError = 'Name, Tailscale URL, and pairing token are required.';
      return;
    }
    pairing = true;
    pairError = null;
    try {
      const node = await store.pairWorker({
        name,
        tailscale_url: tailscaleUrl,
        pairing_token: pairingToken,
        auto_sync_configs: pairAutoSync
      });
      pairName = '';
      pairUrl = '';
      pairToken = '';
      pairAutoSync = true;
      store.showToast(`Paired worker "${node.name}"`, { variant: 'success' });
    } catch (err: unknown) {
      pairError = err instanceof Error ? err.message : 'Failed to pair worker node';
    } finally {
      pairing = false;
    }
  }

  async function handleTest(worker: WorkerNodeView) {
    testingId = worker.id;
    try {
      const updated = await store.testWorker(worker.id);
      const ok = updated.status === 'online' || updated.status === 'degraded';
      store.showToast(`${updated.name}: ${STATUS_META[updated.status].label}`, {
        variant: ok ? 'success' : 'warning'
      });
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : `Failed to test ${worker.name}`, {
        autoFix: false
      });
    } finally {
      testingId = null;
    }
  }

  async function handleSync(worker: WorkerNodeView) {
    syncingId = worker.id;
    try {
      const res = await store.syncWorkerConfig(worker.id, true);
      store.showToast(
        `Synced ${res.node.name} (${res.result.mcp_server_count} MCP, ${res.result.agent_count} agents)`,
        { variant: 'success' }
      );
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : `Failed to sync ${worker.name}`, {
        autoFix: false
      });
    } finally {
      syncingId = null;
    }
  }

  async function handleSyncAll() {
    syncingAll = true;
    try {
      const res = await store.syncAllWorkersConfig(true);
      const okCount = res.results.filter((r) => r.ok).length;
      const failCount = res.results.length - okCount;
      if (failCount === 0) {
        store.showToast(`Synced ${okCount} ${okCount === 1 ? 'worker' : 'workers'}`, {
          variant: 'success'
        });
      } else {
        store.showToast(`Synced ${okCount} of ${res.results.length} workers (${failCount} failed)`, {
          variant: 'warning'
        });
      }
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to sync workers', {
        autoFix: false
      });
    } finally {
      syncingAll = false;
    }
  }

  async function handleDrainToggle(worker: WorkerNodeView) {
    drainingId = worker.id;
    try {
      if (worker.status === 'draining' || !worker.enabled) {
        const updated = await store.updateWorker(worker.id, { enabled: true });
        store.showToast(`Resumed ${updated.name}`, { variant: 'success' });
      } else {
        const updated = await store.drainWorker(worker.id);
        store.showToast(`Draining ${updated.name}`, { variant: 'info' });
      }
    } catch (err: unknown) {
      store.showErrorToast(
        err instanceof Error ? err.message : `Failed to update ${worker.name}`,
        { autoFix: false }
      );
    } finally {
      drainingId = null;
    }
  }

  async function handleAutoSyncToggle(worker: WorkerNodeView) {
    togglingId = worker.id;
    try {
      await store.updateWorker(worker.id, { auto_sync_configs: !worker.auto_sync_configs });
    } catch (err: unknown) {
      store.showErrorToast(
        err instanceof Error ? err.message : `Failed to update auto-sync for ${worker.name}`,
        { autoFix: false }
      );
    } finally {
      togglingId = null;
    }
  }

  async function cancelDelete() {
    const id = confirmingDeleteId;
    confirmingDeleteId = null;
    await tick();
    if (id) document.getElementById(`worker-delete-${id}`)?.focus();
  }

  async function removeWorker(worker: WorkerNodeView) {
    deletingId = worker.id;
    try {
      await store.deleteWorker(worker.id);
      confirmingDeleteId = null;
      store.showToast(`Removed worker "${worker.name}"`);
      await tick();
      (
        document.getElementById(REFRESH_ID) ??
        document.getElementById('settings-section-heading-workers')
      )?.focus();
    } catch (err: unknown) {
      store.showErrorToast(
        err instanceof Error ? err.message : `Failed to remove ${worker.name}`,
        { autoFix: false }
      );
    } finally {
      deletingId = null;
    }
  }
</script>

<SettingsSection id="workers" {search} {onOpen}>
  {#snippet actions()}
    {#if store.workers.length > 1}
      <Button
        variant="secondary"
        size="sm"
        loading={syncingAll}
        onclick={() => void handleSyncAll()}
      >
        {#if !syncingAll}<RefreshCw size={12} aria-hidden="true" />{/if}
        <span>{syncingAll ? 'Syncing…' : 'Sync All'}</span>
      </Button>
    {/if}
    <Button
      id={REFRESH_ID}
      variant="secondary"
      size="sm"
      loading={refreshing}
      onclick={() => void handleRefresh()}
    >
      {#if !refreshing}<RefreshCw size={12} aria-hidden="true" />{/if}
      <span>Refresh</span>
    </Button>
  {/snippet}

  {#if search.show('workers-pair')}
    <SettingsCard as="form" aria-labelledby="workers-pair-label" onsubmit={handlePair}>
      {#snippet icon()}<Plus size={14} aria-hidden="true" />{/snippet}
      {#snippet heading()}
        <SettingText
          labelId="workers-pair-label"
          label={pairEntry.label}
          description={pairEntry.description}
          {search}
        />
      {/snippet}

      {#if pairError}
        <Banner tone="error" noAutoFix compact>{pairError}</Banner>
      {/if}

      <FieldGrid>
        <label for="worker-pair-name">Name</label>
        <TextInput
          id="worker-pair-name"
          fluid
          placeholder="Mac Mini"
          bind:value={pairName}
          required
        />

        <label for="worker-pair-url">Tailscale URL</label>
        <TextInput
          id="worker-pair-url"
          fluid
          placeholder="http://100.x.y.z:47822"
          bind:value={pairUrl}
          required
        />

        <label for="worker-pair-token">Pairing token</label>
        <SecretInput
          id="worker-pair-token"
          name="worker pairing token"
          placeholder="Paste token from worker init"
          fluid
          bind:value={pairToken}
        />
      </FieldGrid>

      <label class="checkbox-row" for="worker-pair-autosync">
        <input id="worker-pair-autosync" type="checkbox" bind:checked={pairAutoSync} />
        <span>Auto-sync MCP servers &amp; configs after pairing</span>
      </label>

      {#snippet footer()}
        <Button type="submit" variant="primary" loading={pairing}>
          {#if !pairing}<Plus size={13} aria-hidden="true" />{/if}
          <span>{pairing ? 'Pairing…' : 'Pair worker'}</span>
        </Button>
      {/snippet}
    </SettingsCard>
  {/if}

  {#if search.show('workers-install')}
    <SettingsCard as="section" aria-labelledby="workers-install-label">
      {#snippet icon()}<Terminal size={14} aria-hidden="true" />{/snippet}
      {#snippet heading()}
        <SettingText
          labelId="workers-install-label"
          label={installEntry.label}
          description={installEntry.description}
          {search}
        />
      {/snippet}
      {#snippet actions()}
        <CopyButton
          text={INSTALL_SNIPPET}
          ariaLabel="Copy macOS worker install commands"
          label="Copy commands"
        />
      {/snippet}

      <pre class="install-code selectable"><code>{INSTALL_SNIPPET}</code></pre>
    </SettingsCard>
  {/if}

  {#if search.show('workers-list')}
    <div class="setting-block">
      <SettingText
        labelId="workers-list-label"
        label={listEntry.label}
        description={listEntry.description}
        {search}
      />

      {#if store.workers.length === 0}
        <EmptyState
          compact
          title="No worker nodes paired yet"
          description="Install roger-backend on another Mac over Tailscale, run worker init, and pair it above to offload threads."
        >
          {#snippet icon()}<Cloud size={16} />{/snippet}
        </EmptyState>
      {:else}
        <ul class="worker-list" role="list" aria-labelledby="workers-list-label">
          {#each store.workers as worker (worker.id)}
            {@const statusMeta = STATUS_META[worker.status] ?? STATUS_META.offline}
            {@const isDraining = worker.status === 'draining' || !worker.enabled}
            <SettingsCard as="li">
              {#snippet icon()}<Server size={15} aria-hidden="true" />{/snippet}
              {#snippet heading()}
                <strong>{worker.name}</strong>
                <StatusBadge tone={statusMeta.tone} label={statusMeta.label} />
                <StatusBadge
                  tone={worker.config_in_sync ? 'ok' : 'warn'}
                  label={worker.config_in_sync ? 'In sync' : 'Out of date'}
                />
              {/snippet}
              {#snippet actions()}
                <Button
                  size="sm"
                  variant="secondary"
                  loading={syncingId === worker.id}
                  onclick={() => void handleSync(worker)}
                >
                  {#if syncingId !== worker.id}<RefreshCw size={12} aria-hidden="true" />{/if}
                  <span>Sync MCP &amp; Configs</span>
                </Button>
                <Button
                  size="sm"
                  variant="secondary"
                  loading={testingId === worker.id}
                  onclick={() => void handleTest(worker)}
                >
                  {#if testingId !== worker.id}<Activity size={12} aria-hidden="true" />{/if}
                  <span>Test</span>
                </Button>
                <Button
                  size="sm"
                  variant="secondary"
                  loading={drainingId === worker.id}
                  onclick={() => void handleDrainToggle(worker)}
                >
                  {#if drainingId !== worker.id}
                    {#if isDraining}
                      <Play size={12} aria-hidden="true" />
                    {:else}
                      <Pause size={12} aria-hidden="true" />
                    {/if}
                  {/if}
                  <span>{isDraining ? 'Resume' : 'Drain'}</span>
                </Button>
                {#if confirmingDeleteId !== worker.id}
                  <IconButton
                    id={`worker-delete-${worker.id}`}
                    variant="danger"
                    ariaLabel={`Remove worker ${worker.name}`}
                    title="Remove worker"
                    onclick={() => (confirmingDeleteId = worker.id)}
                  >
                    <Trash2 size={13} aria-hidden="true" />
                  </IconButton>
                {/if}
              {/snippet}

              {#if confirmingDeleteId === worker.id}
                <ConfirmBar
                  compact
                  message={`Removes “${worker.name}” from Roger. Active remote tasks will need to be re-run if interrupted.`}
                  confirmLabel="Remove"
                  busy={deletingId === worker.id}
                  onConfirm={() => void removeWorker(worker)}
                  onCancel={() => void cancelDelete()}
                />
              {/if}

              {#if worker.last_error}
                <Banner tone="error" noAutoFix compact>{worker.last_error}</Banner>
              {/if}

              <div class="worker-url-line">
                <code class="selectable">{worker.tailscale_url}</code>
                {#if worker.capabilities.hostname}
                  <span class="worker-meta-text">{worker.capabilities.hostname}</span>
                {/if}
              </div>

              <div class="worker-metrics">
                <span class="metric-chip">
                  <span class="metric-label">Slots</span>
                  <span class="metric-value">
                    {worker.telemetry.active_slots}/{worker.telemetry.max_slots}
                  </span>
                </span>
                <span class="metric-chip">
                  <span class="metric-label">CPU</span>
                  <span class="metric-value">{formatPct(worker.telemetry.cpu_pct)}</span>
                </span>
                {#if worker.telemetry.gpu_pct !== null && worker.telemetry.gpu_pct !== undefined}
                  <span class="metric-chip">
                    <span class="metric-label">GPU</span>
                    <span class="metric-value">{formatPct(worker.telemetry.gpu_pct)}</span>
                  </span>
                {/if}
                <span class="metric-chip">
                  <span class="metric-label">RAM</span>
                  <span class="metric-value">{formatRam(worker)}</span>
                </span>
              </div>

              {#if worker.capabilities.agents.length > 0}
                <div class="agent-pills" aria-label={`Installed agents on ${worker.name}`}>
                  {#each worker.capabilities.agents as agent (agent.id)}
                    <Badge
                      size="xs"
                      pill
                      dot
                      tone={agent.available && agent.logged_in
                        ? 'success'
                        : agent.available
                          ? 'warning'
                          : 'muted'}
                      title={agent.available
                        ? agent.logged_in
                          ? `${agent.id} ready${agent.version ? ` (${agent.version})` : ''}`
                          : `${agent.id} installed, sign-in required`
                        : `${agent.id} unavailable`}
                    >
                      {agent.id}
                      {#if agent.available && !agent.logged_in}
                        · sign in
                      {/if}
                    </Badge>
                  {/each}
                </div>
              {/if}

              <div class="setting-rows">
                <SettingRow
                  label="Auto-sync MCP &amp; configs"
                  labelId={`worker-autosync-label-${worker.id}`}
                  description="Push updated MCP servers and agent config automatically when hub settings change."
                >
                  <Switch
                    id={`worker-autosync-${worker.id}`}
                    size="sm"
                    labelledBy={`worker-autosync-label-${worker.id}`}
                    checked={worker.auto_sync_configs}
                    disabled={togglingId === worker.id}
                    onChange={() => void handleAutoSyncToggle(worker)}
                  />
                </SettingRow>
              </div>
            </SettingsCard>
          {/each}
        </ul>
      {/if}
    </div>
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

  .worker-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .checkbox-row {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
    color: var(--text-secondary);
    cursor: pointer;
    width: fit-content;
  }

  .checkbox-row input {
    accent-color: var(--accent-color);
  }

  .install-code {
    margin: 0;
    padding: 10px 12px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.55;
    overflow-x: auto;
  }

  .worker-url-line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .worker-url-line code {
    font-family: var(--font-mono);
    font-size: 11.5px;
    color: var(--text-secondary);
  }

  .worker-meta-text {
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .worker-metrics {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .metric-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 3px 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-elevated);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }

  .metric-label {
    color: var(--text-muted);
    font-weight: 500;
  }

  .metric-value {
    color: var(--text-primary);
    font-weight: 600;
  }

  .agent-pills {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .setting-rows {
    display: flex;
    flex-direction: column;
  }
</style>
