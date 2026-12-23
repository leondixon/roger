import { describe, expect, test } from 'bun:test';
import {
  getPermissionModesForAgent,
  getPermissionSettingKeyForAgent,
  resolveActivePermissionMode
} from '../src/lib/permissions';
import type { AgentStatusView, IntegrationsModelsResponse } from '../src/lib/types';

const liveModels: IntegrationsModelsResponse = {
  antigravity: {
    provider: 'antigravity',
    available: true,
    source: 'acp',
    current_model_id: 'gemini-4-neon-high',
    models: [],
    permission_modes: [
      { id: 'default', name: 'Default', description: 'Ask before edits and commands.' },
      { id: 'accept-edits', name: 'Accept edits', description: 'Auto-approve file edits.' },
      { id: 'auto', name: 'Auto', description: 'Approve safe actions automatically.' },
      { id: 'plan', name: 'Plan', description: 'Plan carefully first.' }
    ],
    error: null
  },
  claude_code: {
    provider: 'claude_code',
    available: true,
    source: 'static',
    current_model_id: 'sonnet',
    models: [],
    permission_modes: [
      { id: 'default', name: 'Default', description: 'Ask before edits and commands.' },
      { id: 'acceptEdits', name: 'Accept edits', description: 'Auto-approve edits.' },
      { id: 'auto', name: 'Auto', description: 'Auto-approve safe actions.' },
      { id: 'plan', name: 'Plan', description: 'Plan mode.' },
      { id: 'dontAsk', name: "Don't ask", description: 'Deny unapproved tools.' },
      { id: 'bypassPermissions', name: 'Bypass permissions', description: 'Skip all prompts.' }
    ],
    error: null
  },
  fetched_at: '2026-12-13T00:00:00Z'
};

const customAgents: AgentStatusView[] = [
  {
    id: 'my-claude-cli',
    name: 'Custom Claude CLI',
    description: '',
    transport: 'claude_cli',
    command: 'claude',
    args: [],
    env: {},
    default_model: 'sonnet',
    enabled: true,
    builtin: false,
    available: true,
    resolved_command: '/usr/local/bin/claude'
  },
  {
    id: 'my-acp',
    name: 'Custom ACP',
    description: '',
    transport: 'acp',
    command: 'my-acp',
    args: [],
    env: {},
    default_model: 'default',
    enabled: true,
    builtin: false,
    available: true,
    resolved_command: '/usr/local/bin/my-acp'
  }
];

describe('subscription-aware permission modes', () => {
  test('Antigravity uses live ACP modes and always appends Turbo (bypass)', () => {
    const modes = getPermissionModesForAgent('agy', liveModels, []);
    expect(modes.map((m) => m.id)).toEqual(['default', 'accept-edits', 'auto', 'plan', 'bypass']);
    const turbo = modes.find((m) => m.id === 'bypass')!;
    expect(turbo.name).toBe('Turbo');
    expect(turbo.shortLabel).toBe('Turbo');
    expect(turbo.isBypass).toBe(true);
  });

  test('Antigravity falls back cleanly when live providerModels is null', () => {
    const modes = getPermissionModesForAgent('agy', null, []);
    expect(modes.map((m) => m.id)).toEqual(['default', 'accept-edits', 'auto', 'plan', 'bypass']);
    expect(modes.find((m) => m.id === 'bypass')?.name).toBe('Turbo');
  });

  test('Claude ACP, Claude CLI, and custom claude_cli agents return Claude modes', () => {
    for (const agentId of ['claude', 'claude-cli', 'my-claude-cli']) {
      const modes = getPermissionModesForAgent(agentId, liveModels, customAgents);
      expect(modes.map((m) => m.id)).toEqual([
        'default',
        'acceptEdits',
        'auto',
        'plan',
        'dontAsk',
        'bypassPermissions'
      ]);
      const bypass = modes.find((m) => m.id === 'bypassPermissions')!;
      expect(bypass.isBypass).toBe(true);
      expect(bypass.shortLabel).toBe('Bypass');
    }
  });

  test('Mock and custom ACP agents expose Default and Turbo only', () => {
    for (const agentId of ['mock', 'my-acp']) {
      const modes = getPermissionModesForAgent(agentId, liveModels, customAgents);
      expect(modes.map((m) => m.id)).toEqual(['default', 'bypass']);
      expect(modes[1].name).toBe('Turbo');
      expect(modes[1].isBypass).toBe(true);
    }
  });

  test('maps each subscription to its corresponding settings key', () => {
    expect(getPermissionSettingKeyForAgent('agy', customAgents)).toBe(
      'antigravity_permission_mode'
    );
    expect(getPermissionSettingKeyForAgent('claude', customAgents)).toBe('claude_permission_mode');
    expect(getPermissionSettingKeyForAgent('claude-cli', customAgents)).toBe(
      'claude_permission_mode'
    );
    expect(getPermissionSettingKeyForAgent('my-claude-cli', customAgents)).toBe(
      'claude_permission_mode'
    );
    expect(getPermissionSettingKeyForAgent('mock', customAgents)).toBe('acp_permission_mode');
    expect(getPermissionSettingKeyForAgent('my-acp', customAgents)).toBe('acp_permission_mode');
  });

  test('resolves active permission mode per subscription and falls back safely on invalid values', () => {
    const settings = {
      antigravity_permission_mode: 'bypass',
      claude_permission_mode: 'dontAsk',
      acp_permission_mode: 'unknown-mode'
    };

    expect(resolveActivePermissionMode('agy', settings, liveModels, customAgents).name).toBe(
      'Turbo'
    );
    expect(resolveActivePermissionMode('claude-cli', settings, liveModels, customAgents).id).toBe(
      'dontAsk'
    );
    expect(resolveActivePermissionMode('mock', settings, liveModels, customAgents).id).toBe(
      'default'
    );

    const turboAliasSettings = {
      antigravity_permission_mode: 'turbo',
      claude_permission_mode: 'turbo',
      acp_permission_mode: 'turbo'
    };
    expect(resolveActivePermissionMode('agy', turboAliasSettings, liveModels).id).toBe('bypass');
    expect(resolveActivePermissionMode('claude', turboAliasSettings, liveModels).id).toBe(
      'bypassPermissions'
    );
    expect(resolveActivePermissionMode('mock', turboAliasSettings, liveModels).id).toBe('bypass');
  });
});
