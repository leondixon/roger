<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { Download, ExternalLink, KeyRound, Pencil, Plus, RefreshCw, Server, Trash2, Upload } from 'lucide-svelte';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import { joinNames } from '../../mcpSetup';
  import { api } from '../../api';
  import type { McpServerConfig, McpSignInServer, McpSignInSnapshot, McpTransport, WorkspaceTrust } from '../../types';
  import Badge from '../ui/Badge.svelte';
  import Banner from '../ui/Banner.svelte';
  import Button from '../ui/Button.svelte';
  import ConfirmBar from '../ui/ConfirmBar.svelte';
  import EmptyState from '../ui/EmptyState.svelte';
  import IconButton from '../ui/IconButton.svelte';
  import SegmentedControl from '../ui/SegmentedControl.svelte';
  import Switch from '../ui/Switch.svelte';
  import FieldGrid from './FieldGrid.svelte';
  import type { SectionId } from './model';
  import type { SettingsSearch } from './search.svelte';
  import SettingsCard from './SettingsCard.svelte';
  import SettingsSection from './SettingsSection.svelte';
  import SettingText from './SettingText.svelte';
  import type { McpFormState } from './state.svelte';
  import StatusBadge from './StatusBadge.svelte';
  import TextInput from './TextInput.svelte';

  interface Props {
    search: SettingsSearch;
    onOpen: (id: SectionId) => void;
    form: McpFormState;
  }

  let { search, onOpen, form }: Props = $props();

  const REFRESH_ID = 'settings-mcp-refresh';

  let confirmingDeleteId = $state<string | null>(null);

  const listEntry = $derived(search.entry('mcp-list'));
  const addEntry = $derived(search.entry('mcp-add'));
  const discoverEntry = $derived(search.entry('mcp-discover'));
  const trustEntry = $derived(search.entry('mcp-trust'));
  const signInEntry = $derived(search.entry('mcp-sign-in'));

  const SIGN_IN_POLL_MS = 2000;
  const SIGN_IN_BADGE: Record<McpSignInServer['status'], { tone: 'ok' | 'warn' | 'neutral'; label: string }> = {
    needs_sign_in: { tone: 'warn', label: 'Needs sign-in' },
    signing_in: { tone: 'neutral', label: 'Waiting for browser' },
    signed_in: { tone: 'ok', label: 'Signed in' },
    expired: { tone: 'warn', label: 'Link expired' }
  };

  let signIns = $state<McpSignInSnapshot | null>(null);
  let checkingSignIns = $state(false);
  let startingSignIn = $state<string | null>(null);
  let signInError = $state('');
  const checkRunning = $derived(Boolean(signIns?.workspace_dir));
  const signInWorkspace = $derived(signIns?.workspace_dir?.split('/').filter(Boolean).pop() ?? '');

  async function checkSignIns() {
    checkingSignIns = true;
    signInError = '';
    try {
      signIns = await api.checkMcpSignIns({
        chat_id: orchestratorStore.chat?.id ?? null,
        project_id: store.launcherProjectId
      });
    } catch (e) {
      signInError = e instanceof Error ? e.message : String(e);
    } finally {
      checkingSignIns = false;
    }
  }

  async function signIn(server: string) {
    startingSignIn = server;
    signInError = '';
    try {
      const { url } = await api.startMcpSignIn(server);
      if (window.rogerDesktop?.openExternal) {
        void window.rogerDesktop.openExternal(url);
      } else {
        window.open(url, '_blank', 'noopener,noreferrer');
      }
      signIns = await api.getMcpSignIns();
    } catch (e) {
      signInError = e instanceof Error ? e.message : String(e);
    } finally {
      startingSignIn = null;
    }
  }

  async function skipSignIn(server: string) {
    signInError = '';
    try {
      signIns = await api.skipMcpSignIn(server);
    } catch (e) {
      signInError = e instanceof Error ? e.message : String(e);
    }
  }

  // The adapter asks for one server at a time, so the next appears while the check runs.
  $effect(() => {
    if (!checkRunning) return;
    const timer = setInterval(() => {
      void api.getMcpSignIns().then((snapshot) => {
        if (snapshot.workspace_dir) signIns = snapshot;
      });
    }, SIGN_IN_POLL_MS);
    return () => clearInterval(timer);
  });

  let trustedWorkspaces = $state<WorkspaceTrust[]>([]);
  let forgettingRoot = $state<string | null>(null);
  let trustError = $state('');

  async function loadTrustedWorkspaces() {
    try {
      trustedWorkspaces = await api.listWorkspaceTrust();
    } catch (e) {
      trustError = e instanceof Error ? e.message : String(e);
    }
  }

  async function forgetWorkspace(root: string) {
    forgettingRoot = root;
    trustError = '';
    try {
      trustedWorkspaces = await api.setWorkspaceTrust(root, null);
    } catch (e) {
      trustError = e instanceof Error ? e.message : String(e);
    } finally {
      forgettingRoot = null;
    }
  }

  const modeOptions: { value: 'form' | 'json'; label: string }[] = [
    { value: 'form', label: 'Form' },
    { value: 'json', label: 'Paste JSON' }
  ];

  const transportOptions: { value: McpTransport; label: string }[] = [
    { value: 'stdio', label: 'stdio' },
    { value: 'http', label: 'HTTP' },
    { value: 'sse', label: 'SSE' }
  ];

  onMount(() => {
    void store.refreshMcpServers();
    void store.discoverMcpServers();
    void loadTrustedWorkspaces();
    void api.getMcpSignIns().then((snapshot) => (signIns = snapshot.workspace_dir ? snapshot : null));
  });

  let cardName = $state('');
  let openingCard = $state(false);
  let cardError = $state('');

  async function setUpWithCard() {
    const query = cardName.trim();
    if (!query) {
      cardError = 'Enter the name of the service first.';
      return;
    }
    openingCard = true;
    cardError = '';
    try {
      await orchestratorStore.openMcpSetup(query);
      cardName = '';
      store.settingsOpen = false;
    } catch (e) {
      cardError = e instanceof Error ? e.message : String(e);
    } finally {
      openingCard = false;
    }
  }

  function keyNames(plain: Record<string, string> | undefined, secret: string[] | undefined) {
    const saved = new Set(secret ?? []);
    return [...new Set([...Object.keys(plain ?? {}), ...saved])]
      .sort()
      .map((name) => (saved.has(name) ? `${name} (Saved securely)` : name))
      .join(', ');
  }

  function accessSummary(server: McpServerConfig): string {
    const agents = (server.agents ?? []).map(
      (id) => store.agents.find((a) => a.id === id)?.name ?? id
    );
    const repos = (server.repos ?? []).map(
      (path) => store.projects.find((p) => p.path === path)?.name ?? path
    );
    return [
      agents.length ? `Only for ${joinNames(agents)}` : '',
      repos.length ? `Only in ${joinNames(repos)}` : ''
    ]
      .filter(Boolean)
      .join(' · ');
  }

  async function toggleEnabled(server: McpServerConfig) {
    try {
      await store.upsertMcpServer({
        id: server.id,
        name: server.name,
        description: server.description,
        transport: server.transport,
        command: server.command,
        args: server.args,
        env: server.env,
        url: server.url,
        headers: server.headers,
        enabled: !server.enabled,
        agents: server.agents,
        repos: server.repos,
        oauth: server.oauth
      });
    } catch (e: any) {
      store.showToast(e?.message || 'Failed to update MCP server', { variant: 'error' });
    }
  }

  async function editServer(server: McpServerConfig) {
    form.startEdit(server);
    await tick();
    document.getElementById('mcp-form-name')?.focus();
  }

  async function cancelDelete() {
    const id = confirmingDeleteId;
    confirmingDeleteId = null;
    await tick();
    if (id) document.getElementById(`mcp-delete-${id}`)?.focus();
  }

  async function removeServer(server: McpServerConfig) {
    if (!(await form.remove(server))) return;
    confirmingDeleteId = null;
    await tick();
    (document.getElementById(REFRESH_ID) ?? document.getElementById('settings-section-heading-mcp'))?.focus();
  }

  function serverEndpointSummary(server: McpServerConfig): string {
    if (server.transport === 'stdio') {
      return `${server.command}${server.args.length > 0 ? ` ${server.args.join(' ')}` : ''}`;
    }
    return server.url;
  }
</script>

<SettingsSection id="mcp" {search} {onOpen}>
  {#snippet actions()}
    <Button
      id={REFRESH_ID}
      variant="secondary"
      size="sm"
      onclick={() => {
        void store.refreshMcpServers();
        void store.discoverMcpServers();
      }}
    >
      <RefreshCw size={12} aria-hidden="true" />
      <span>Refresh</span>
    </Button>
  {/snippet}

  {#if search.show('mcp-sign-in')}
    <div class="setting-block">
      <SettingText
        labelId="mcp-sign-in-label"
        label={signInEntry.label}
        description={signInEntry.description}
        {search}
      />
      {#if signInError}
        <Banner tone="error" noAutoFix compact>{signInError}</Banner>
      {/if}
      <div>
        <Button size="sm" variant="secondary" loading={checkingSignIns} onclick={() => void checkSignIns()}>
          <KeyRound size={12} aria-hidden="true" />
          <span>{signIns ? 'Check again' : 'Check sign-ins'}</span>
        </Button>
      </div>
      {#if signIns && signIns.servers.length === 0}
        <p class="card-meta">No MCP server for {signInWorkspace} has asked for a sign-in.</p>
      {:else if signIns}
        <p class="card-meta">
          Servers in {signInWorkspace} ask one at a time: the next appears once you sign in to or skip this
          one.
        </p>
        <ul class="mcp-list" role="list" aria-labelledby="mcp-sign-in-label">
          {#each signIns.servers as entry (entry.server)}
            <SettingsCard as="li">
              {#snippet icon()}<KeyRound size={14} aria-hidden="true" />{/snippet}
              {#snippet heading()}
                <strong>{entry.server}</strong>
                <StatusBadge tone={SIGN_IN_BADGE[entry.status].tone} label={SIGN_IN_BADGE[entry.status].label} />
              {/snippet}
              {#snippet actions()}
                {#if entry.status === 'needs_sign_in' || entry.status === 'signing_in'}
                  <Button
                    size="sm"
                    variant={entry.status === 'needs_sign_in' ? 'primary' : 'ghost'}
                    loading={startingSignIn === entry.server}
                    onclick={() => void signIn(entry.server)}
                  >
                    <ExternalLink size={12} aria-hidden="true" />
                    <span>{entry.status === 'needs_sign_in' ? 'Sign in' : 'Open again'}</span>
                  </Button>
                {/if}
                {#if entry.status === 'needs_sign_in'}
                  <Button size="sm" variant="ghost" onclick={() => void skipSignIn(entry.server)}>Skip</Button>
                {/if}
              {/snippet}
              {#if entry.status === 'expired'}
                <p class="card-meta">Check again for a fresh sign-in link.</p>
              {/if}
            </SettingsCard>
          {/each}
        </ul>
      {/if}
    </div>
  {/if}

  {#if search.show('mcp-list')}
    <div class="setting-block">
      <SettingText labelId="mcp-list-label" label={listEntry.label} description={listEntry.description} {search} />
      {#if store.mcpServers.length === 0}
        <EmptyState
          compact
          title="No MCP servers configured yet"
          description="Add a server below or import one from your local Claude or Antigravity config. Enabled servers are passed to Roger and every thread."
        >
          {#snippet icon()}<Server size={16} />{/snippet}
        </EmptyState>
      {:else}
        <ul class="mcp-list" role="list" aria-labelledby="mcp-list-label">
          {#each store.mcpServers as server (server.id)}
            <SettingsCard as="li">
              {#snippet icon()}<Server size={15} aria-hidden="true" />{/snippet}
              {#snippet heading()}
                <strong>{server.name}</strong>
                <Badge size="xs" pill mono variant="outline">{server.id}</Badge>
                {#if server.enabled}
                  <StatusBadge tone="ok" label="Enabled" />
                {:else}
                  <StatusBadge tone="neutral" label="Disabled" />
                {/if}
                {#if server.transport === 'sse'}
                  <StatusBadge tone="warn" label="Claude ACP only" />
                {/if}
              {/snippet}
              {#snippet actions()}
                <span id={`mcp-enable-label-${server.id}`} class="sr-only">Enable {server.name}</span>
                <span id={`mcp-enable-label-${server.id}-desc`} class="sr-only">
                  Enabled MCP servers are passed to ACP sessions on startup or reload.
                </span>
                <Switch
                  id={`mcp-enable-${server.id}`}
                  labelledBy={`mcp-enable-label-${server.id}`}
                  describedBy={`mcp-enable-label-${server.id}-desc`}
                  checked={server.enabled}
                  onChange={() => void toggleEnabled(server)}
                />
                <IconButton
                  id={`mcp-edit-${server.id}`}
                  variant="ghost"
                  ariaLabel={`Edit MCP server ${server.name}`}
                  title="Edit MCP server"
                  onclick={() => void editServer(server)}
                >
                  <Pencil size={13} aria-hidden="true" />
                </IconButton>
                {#if confirmingDeleteId !== server.id}
                  <IconButton
                    id={`mcp-delete-${server.id}`}
                    variant="danger"
                    ariaLabel={`Delete MCP server ${server.name}`}
                    title="Delete MCP server"
                    onclick={() => (confirmingDeleteId = server.id)}
                  >
                    <Trash2 size={13} aria-hidden="true" />
                  </IconButton>
                {/if}
              {/snippet}

              {#if confirmingDeleteId === server.id}
                <ConfirmBar
                  compact
                  message={`Removes “${server.name}” from Roger MCP servers. Active ACP sessions reload on the next turn.`}
                  confirmLabel="Delete server"
                  busy={form.deletingId === server.id}
                  onConfirm={() => void removeServer(server)}
                  onCancel={() => void cancelDelete()}
                />
              {/if}
              {#if server.description}
                <p class="card-detail">{server.description}</p>
              {/if}
              <div class="mcp-cmd-line">
                <Badge size="xs" pill mono variant="outline">{server.transport}</Badge>
                <code class="selectable">{serverEndpointSummary(server)}</code>
              </div>
              {@const env = server.transport === 'stdio' ? keyNames(server.env, server.secret_env) : ''}
              {@const headers =
                server.transport === 'stdio' ? '' : keyNames(server.headers, server.secret_headers)}
              {#if env}
                <p class="card-meta">Env: {env}</p>
              {:else if headers}
                <p class="card-meta">Headers: {headers}</p>
              {/if}
              {#if server.oauth}
                <p class="card-meta">Signed in through Roger</p>
              {/if}
              {#if accessSummary(server)}
                <p class="card-meta">{accessSummary(server)}</p>
              {/if}
            </SettingsCard>
          {/each}
        </ul>
      {/if}
    </div>
  {/if}

  {#if search.show('mcp-add')}
    <div class="setting-block">
      <label class="json-label" for="mcp-card-name">Name of a service, such as Linear</label>
      <div class="card-setup">
        <TextInput
          id="mcp-card-name"
          fluid
          placeholder="Linear"
          bind:value={cardName}
          onkeydown={(e: KeyboardEvent) => {
            if (e.key !== 'Enter' || e.isComposing) return;
            e.preventDefault();
            void setUpWithCard();
          }}
        />
        <Button variant="secondary" loading={openingCard} onclick={() => void setUpWithCard()}>
          Set up with a card
        </Button>
      </div>
      {#if cardError}
        <Banner tone="error" noAutoFix compact>{cardError}</Banner>
      {/if}
    </div>

    <SettingsCard
      as="form"
      aria-labelledby="mcp-add-label"
      onsubmit={(e: SubmitEvent) => {
        e.preventDefault();
        void form.submit();
      }}
    >
      {#snippet icon()}<Plus size={14} aria-hidden="true" />{/snippet}
      {#snippet heading()}
        <SettingText
          labelId="mcp-add-label"
          label={form.editingId ? `Edit MCP server (${form.editingId})` : addEntry.label}
          description={addEntry.description}
          {search}
        />
      {/snippet}
      {#snippet actions()}
        {#if !form.editingId}
          <SegmentedControl
            size="xs"
            ariaLabel="MCP input mode"
            options={modeOptions}
            value={form.mode}
            onChange={(val) => {
              form.mode = val;
              form.error = null;
            }}
          />
        {/if}
      {/snippet}

      {#if form.error}
        <Banner tone="error" noAutoFix compact>{form.error}</Banner>
      {/if}

      {#if form.mode === 'json' && !form.editingId}
        <div class="json-block">
          <label for="mcp-json-input" class="json-label">mcpServers JSON</label>
          <textarea
            id="mcp-json-input"
            class="mcp-textarea"
            rows="7"
            spellcheck="false"
            placeholder={'{\n  "mcpServers": {\n    "playwright": { "command": "npx", "args": ["@playwright/mcp@latest"] },\n    "remote": { "type": "http", "url": "https://example.com/mcp" }\n  }\n}'}
            bind:value={form.jsonText}
          ></textarea>
          <p class="field-hint">
            Supports <code>{'${ENV_VAR}'}</code> placeholders expanded from your shell environment at session start.
          </p>
        </div>
      {:else}
        <FieldGrid>
          <label for="mcp-form-id">Server ID</label>
          <TextInput
            id="mcp-form-id"
            fluid
            placeholder="e.g. playwright"
            bind:value={form.id}
            disabled={form.editingId !== null}
            required
          />

          <label for="mcp-form-name">Display name</label>
          <TextInput id="mcp-form-name" fluid placeholder="e.g. Playwright MCP" bind:value={form.name} />

          <span id="mcp-form-transport-label">Transport</span>
          <div class="transport-cell">
            <SegmentedControl
              size="xs"
              ariaLabelledBy="mcp-form-transport-label"
              options={transportOptions}
              value={form.transport}
              onChange={(val) => (form.transport = val)}
            />
            {#if form.transport === 'sse'}
              <span class="transport-note">Supported by Claude ACP (skipped on Antigravity ACP)</span>
            {/if}
          </div>

          {#if form.transport === 'stdio'}
            <label for="mcp-form-command">Command</label>
            <TextInput
              id="mcp-form-command"
              fluid
              placeholder="e.g. npx or /usr/local/bin/mcp-server"
              bind:value={form.command}
              required
            />

            <label for="mcp-form-args">Arguments</label>
            <TextInput
              id="mcp-form-args"
              fluid
              placeholder="Space-separated args (e.g. -y @playwright/mcp@latest)"
              bind:value={form.args}
            />

            <label for="mcp-form-env">Environment</label>
            <textarea
              id="mcp-form-env"
              class="mcp-textarea compact"
              rows="3"
              spellcheck="false"
              placeholder={'One KEY=value per line\nGITHUB_TOKEN=${GITHUB_TOKEN}'}
              bind:value={form.envText}
            ></textarea>
          {:else}
            <label for="mcp-form-url">Endpoint URL</label>
            <TextInput
              id="mcp-form-url"
              fluid
              placeholder="https://example.com/mcp"
              bind:value={form.url}
              required
            />

            <label for="mcp-form-headers">HTTP headers</label>
            <textarea
              id="mcp-form-headers"
              class="mcp-textarea compact"
              rows="3"
              spellcheck="false"
              placeholder={'One Header: value per line\nAuthorization: Bearer ${API_TOKEN}'}
              bind:value={form.headersText}
            ></textarea>
          {/if}

          <label for="mcp-form-desc">Description</label>
          <TextInput id="mcp-form-desc" fluid placeholder="Optional note" bind:value={form.description} />
        </FieldGrid>
      {/if}

      {#snippet footer()}
        {#if form.editingId}
          <Button type="button" variant="secondary" onclick={() => form.reset()}>
            Cancel
          </Button>
        {/if}
        <Button type="submit" variant="primary" loading={form.saving}>
          {#if !form.saving}
            {#if form.mode === 'json' && !form.editingId}
              <Upload size={13} aria-hidden="true" />
            {:else}
              <Plus size={13} aria-hidden="true" />
            {/if}
          {/if}
          <span>
            {#if form.saving}
              Saving…
            {:else if form.mode === 'json' && !form.editingId}
              Import JSON
            {:else if form.editingId}
              Save changes
            {:else}
              Add MCP Server
            {/if}
          </span>
        </Button>
      {/snippet}
    </SettingsCard>
  {/if}

  {#if search.show('mcp-discover')}
    <div class="setting-block">
      <SettingText
        labelId="mcp-discover-label"
        label={discoverEntry.label}
        description={discoverEntry.description}
        {search}
      />
      {#if store.mcpDiscoverLoading}
        <p class="card-meta">Scanning local harness configs…</p>
      {:else if store.discoveredMcpServers.length === 0}
        <p class="card-meta">
          No MCP servers found in Claude Code, Claude Desktop, Claude plugins, Antigravity, or Antigravity plugins.
        </p>
      {:else}
        <ul class="mcp-list" role="list" aria-labelledby="mcp-discover-label">
          {#each store.discoveredMcpServers as item (`${item.source}:${item.config.id}`)}
            <SettingsCard as="li">
              {#snippet icon()}<Download size={14} aria-hidden="true" />{/snippet}
              {#snippet heading()}
                <strong>{item.config.name}</strong>
                <Badge size="xs" pill mono variant="outline">{item.config.transport}</Badge>
                <Badge size="xs" pill variant="outline">{item.source_label}</Badge>
              {/snippet}
              {#snippet actions()}
                {#if item.already_configured}
                  <StatusBadge tone="ok" label="In Roger" />
                {:else}
                  <Button
                    size="sm"
                    variant="secondary"
                    loading={form.importingId === item.config.id}
                    onclick={() => void form.importDiscovered(item.config)}
                  >
                    <Download size={12} aria-hidden="true" />
                    <span>Import</span>
                  </Button>
                {/if}
              {/snippet}
              <div class="mcp-cmd-line">
                <code class="selectable">{serverEndpointSummary(item.config)}</code>
              </div>
            </SettingsCard>
          {/each}
        </ul>
      {/if}
    </div>
  {/if}

  {#if search.show('mcp-trust')}
    <div class="setting-block">
      <SettingText
        labelId="mcp-trust-label"
        label={trustEntry.label}
        description={trustEntry.description}
        {search}
      />
      {#if trustError}
        <Banner tone="error" noAutoFix compact>{trustError}</Banner>
      {/if}
      {#if trustedWorkspaces.length === 0}
        <p class="card-meta">No decisions yet. You'll be asked when you open a workspace that declares MCP servers.</p>
      {:else}
        <ul class="mcp-list" role="list" aria-labelledby="mcp-trust-label">
          {#each trustedWorkspaces as ws (ws.root)}
            <SettingsCard as="li">
              {#snippet icon()}<Server size={14} aria-hidden="true" />{/snippet}
              {#snippet heading()}
                <strong>{ws.root.split('/').filter(Boolean).pop()}</strong>
                <StatusBadge tone={ws.trusted ? 'ok' : 'warn'} label={ws.trusted ? 'Trusted' : 'Not trusted'} />
              {/snippet}
              {#snippet actions()}
                <Button
                  size="sm"
                  variant="ghost"
                  loading={forgettingRoot === ws.root}
                  onclick={() => void forgetWorkspace(ws.root)}
                >
                  Forget
                </Button>
              {/snippet}
              <div class="mcp-cmd-line">
                <code class="selectable">{ws.root}</code>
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

  .card-setup {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .mcp-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .card-detail {
    margin: 0;
    font-size: 12.5px;
    color: var(--text-secondary);
    line-height: 1.45;
  }

  .card-meta {
    margin: 0;
    font-size: 11.5px;
    color: var(--text-muted);
    line-height: 1.4;
  }

  .mcp-cmd-line {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .mcp-cmd-line code {
    font-family: var(--font-mono);
    font-size: 11.5px;
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .transport-cell {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .transport-note {
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .json-block {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .json-label {
    font-size: 12px;
    font-weight: 500;
    color: var(--text-secondary);
  }

  .mcp-textarea {
    width: 100%;
    box-sizing: border-box;
    padding: 8px 10px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-primary);
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.45;
    resize: vertical;
  }

  .mcp-textarea:focus {
    outline: none;
    border-color: var(--focus-ring);
  }

  .field-hint {
    margin: 0;
    font-size: 11.5px;
    color: var(--text-muted);
  }
</style>
