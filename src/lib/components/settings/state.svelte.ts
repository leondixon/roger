import { tick } from 'svelte';
import { store } from '../../stores/app.svelte';
import type { AgentStatusView, McpServerConfig, McpTransport } from '../../types';

// Draft state lives in the modal (not the section components) so it survives switching sections
// and feeds the modal's discard confirmation.

export class AgentFormState {
  id = $state('');
  name = $state('');
  description = $state('');
  command = $state('');
  args = $state('');
  defaultModel = $state('');
  saving = $state(false);
  error = $state<string | null>(null);
  deletingId = $state<string | null>(null);

  dirty = $derived(
    Boolean(
      this.id.trim() ||
        this.name.trim() ||
        this.description.trim() ||
        this.command.trim() ||
        this.args.trim() ||
        this.defaultModel.trim()
    )
  );

  async submit() {
    if (this.saving) return;
    this.error = null;
    const id = this.id.trim();
    const name = this.name.trim();
    const command = this.command.trim();
    if (!id || !name || !command) {
      this.error = 'ID, Name, and Command are required.';
      return;
    }
    this.saving = true;
    try {
      await store.upsertAgent({
        id,
        name,
        description: this.description.trim(),
        transport: 'acp',
        command,
        args: this.args.trim().split(/\s+/).filter(Boolean),
        env: {},
        default_model: this.defaultModel.trim(),
        enabled: true
      });
      store.showToast(`Added agent ${name}`, { variant: 'success' });
      this.id = '';
      this.name = '';
      this.description = '';
      this.command = '';
      this.args = '';
      this.defaultModel = '';
    } catch (err: any) {
      this.error = err?.message || 'Failed to save agent';
    } finally {
      this.saving = false;
    }
  }

  /** Resolves true when the agent was deleted. */
  async remove(agent: AgentStatusView): Promise<boolean> {
    if (this.deletingId) return false;
    this.deletingId = agent.id;
    try {
      await store.deleteAgent(agent.id);
      store.showToast(`Deleted agent ${agent.name}`, { variant: 'success' });
      return true;
    } catch (e: any) {
      store.showToast(e?.message || 'Failed to delete agent', { variant: 'error' });
      return false;
    } finally {
      this.deletingId = null;
    }
  }
}

export class CredentialsState {
  linear = $state(store.settings.linear_api_key ?? '');
  slack = $state(store.settings.slack_user_token ?? '');
  saving = $state(false);

  dirty = $derived(
    this.linear !== (store.settings.linear_api_key ?? '') || this.slack !== (store.settings.slack_user_token ?? '')
  );

  constructor() {
    $effect(() => {
      this.linear = store.settings.linear_api_key ?? '';
      this.slack = store.settings.slack_user_token ?? '';
    });
  }

  async save() {
    this.saving = true;
    try {
      const linearKey = this.linear.trim();
      const slackToken = this.slack.trim();
      // One patch per changed field: a refused Slack token must not block or resend the Linear key.
      const linearSaved =
        linearKey === (store.settings.linear_api_key ?? '') ||
        (await store.patchSettings({ linear_api_key: linearKey }));
      const slackSaved =
        slackToken === (store.settings.slack_user_token ?? '') ||
        (await store.patchSettings({ slack_user_token: slackToken }));
      // A successful patch re-syncs both fields from settings, so restore what failed to save.
      await tick();
      this.linear = linearKey;
      this.slack = slackToken;
      if (linearSaved && slackSaved) {
        store.showToast('API credentials saved', { variant: 'success' });
      }
    } finally {
      this.saving = false;
    }
  }
}

function parseKeyValueLines(raw: string, separator: '=' | ':'): Record<string, string> {
  const out: Record<string, string> = {};
  for (const line of raw.split('\n')) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;
    const idx = trimmed.indexOf(separator);
    if (idx <= 0) continue;
    const key = trimmed.slice(0, idx).trim();
    const val = trimmed.slice(idx + 1).trim();
    if (key) out[key] = val;
  }
  return out;
}

function formatKeyValueLines(map: Record<string, string>, separator: '=' | ': '): string {
  return Object.entries(map)
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([k, v]) => `${k}${separator}${v}`)
    .join('\n');
}

export class McpFormState {
  mode = $state<'form' | 'json'>('form');
  editingId = $state<string | null>(null);
  id = $state('');
  name = $state('');
  description = $state('');
  transport = $state<McpTransport>('stdio');
  command = $state('');
  args = $state('');
  envText = $state('');
  url = $state('');
  headersText = $state('');
  jsonText = $state('');
  saving = $state(false);
  importingId = $state<string | null>(null);
  deletingId = $state<string | null>(null);
  error = $state<string | null>(null);

  dirty = $derived(
    this.mode === 'json'
      ? Boolean(this.jsonText.trim())
      : Boolean(
          this.editingId ||
            this.id.trim() ||
            this.name.trim() ||
            this.description.trim() ||
            this.command.trim() ||
            this.args.trim() ||
            this.envText.trim() ||
            this.url.trim() ||
            this.headersText.trim()
        )
  );

  reset() {
    this.editingId = null;
    this.id = '';
    this.name = '';
    this.description = '';
    this.transport = 'stdio';
    this.command = '';
    this.args = '';
    this.envText = '';
    this.url = '';
    this.headersText = '';
    this.jsonText = '';
    this.error = null;
  }

  startEdit(server: McpServerConfig) {
    this.mode = 'form';
    this.editingId = server.id;
    this.id = server.id;
    this.name = server.name;
    this.description = server.description;
    this.transport = server.transport;
    this.command = server.command;
    this.args = server.args.join(' ');
    this.envText = formatKeyValueLines(server.env ?? {}, '=');
    this.url = server.url;
    this.headersText = formatKeyValueLines(server.headers ?? {}, ': ');
    this.error = null;
  }

  async submit() {
    if (this.saving) return;
    this.error = null;

    if (this.mode === 'json') {
      const raw = this.jsonText.trim();
      if (!raw) {
        this.error = 'Paste an mcpServers JSON object first.';
        return;
      }
      let parsed: unknown;
      try {
        parsed = JSON.parse(raw);
      } catch (e: any) {
        this.error = `Invalid JSON: ${e?.message || 'parse error'}`;
        return;
      }
      this.saving = true;
      try {
        const res = await store.importMcpServers(parsed);
        store.showToast(
          `Imported ${res.count} MCP ${res.count === 1 ? 'server' : 'servers'}`,
          { variant: 'success' }
        );
        this.jsonText = '';
      } catch (err: any) {
        this.error = err?.message || 'Failed to import MCP JSON';
      } finally {
        this.saving = false;
      }
      return;
    }

    const id = this.id.trim();
    if (!id) {
      this.error = 'Server ID is required.';
      return;
    }
    if (this.transport === 'stdio' && !this.command.trim()) {
      this.error = 'Command is required for stdio MCP servers.';
      return;
    }
    if ((this.transport === 'http' || this.transport === 'sse') && !this.url.trim()) {
      this.error = 'URL is required for HTTP/SSE MCP servers.';
      return;
    }

    const existing = this.editingId ? store.mcpServers.find((s) => s.id === this.editingId) : null;
    this.saving = true;
    try {
      const saved = await store.upsertMcpServer({
        id,
        name: this.name.trim() || id,
        description: this.description.trim(),
        transport: this.transport,
        command: this.transport === 'stdio' ? this.command.trim() : '',
        args:
          this.transport === 'stdio'
            ? this.args.trim().split(/\s+/).filter(Boolean)
            : [],
        env: this.transport === 'stdio' ? parseKeyValueLines(this.envText, '=') : {},
        url: this.transport === 'stdio' ? '' : this.url.trim(),
        headers: this.transport === 'stdio' ? {} : parseKeyValueLines(this.headersText, ':'),
        enabled: existing ? existing.enabled : true,
        agents: existing?.agents,
        repos: existing?.repos,
        // A sign-in belongs to the address it was given for.
        oauth: existing?.oauth && existing.url === this.url.trim()
      });
      store.showToast(
        this.editingId ? `Updated MCP server ${saved.name}` : `Added MCP server ${saved.name}`,
        { variant: 'success' }
      );
      this.reset();
    } catch (err: any) {
      this.error = err?.message || 'Failed to save MCP server';
    } finally {
      this.saving = false;
    }
  }

  async importDiscovered(server: McpServerConfig): Promise<boolean> {
    if (this.importingId) return false;
    this.importingId = server.id;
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
        enabled: true
      });
      store.showToast(`Imported MCP server ${server.name}`, { variant: 'success' });
      return true;
    } catch (e: any) {
      store.showToast(e?.message || 'Failed to import MCP server', { variant: 'error' });
      return false;
    } finally {
      this.importingId = null;
    }
  }

  async remove(server: McpServerConfig): Promise<boolean> {
    if (this.deletingId) return false;
    this.deletingId = server.id;
    try {
      await store.deleteMcpServer(server.id);
      if (this.editingId === server.id) {
        this.reset();
      }
      store.showToast(`Removed MCP server ${server.name}`, { variant: 'success' });
      return true;
    } catch (e: any) {
      store.showToast(e?.message || 'Failed to delete MCP server', { variant: 'error' });
      return false;
    } finally {
      this.deletingId = null;
    }
  }
}
