import type { SettingsTab } from '../../types';

export type SectionId = SettingsTab;

export const IS_MAC =
  typeof window !== 'undefined' &&
  (window.rogerDesktop?.platform === 'darwin' ||
    (typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform)));

export interface SectionMeta {
  id: SectionId;
  label: string;
  description: string;
}

export const SECTIONS: SectionMeta[] = [
  { id: 'general', label: 'General', description: 'Appearance, input, and how threads recover.' },
  {
    id: 'shortcuts',
    label: 'Shortcuts',
    description: 'Give app actions your own keyboard shortcuts.'
  },
  {
    id: 'approvals',
    label: 'Approvals',
    description: 'Rules that let agents run trusted tools without asking each time.'
  },
  { id: 'agents', label: 'Agents', description: 'ACP and CLI coding agents configured in agents.json.' },
  {
    id: 'mcp',
    label: 'MCP Servers',
    description: 'Configure MCP servers once and pass them to Claude, Antigravity, and custom ACP agents.'
  },
  {
    id: 'providers',
    label: 'Models & Providers',
    description: 'Models are discovered from your local Antigravity and Claude CLIs.'
  },
  {
    id: 'workers',
    label: 'Workers',
    description: 'Distributed Tailscale worker nodes & config sync'
  },
  {
    id: 'integrations',
    label: 'Integrations',
    description: 'External tools available to agents via the Roger CLI and approval gate.'
  }
];

export function sectionMeta(id: SectionId): SectionMeta {
  const meta = SECTIONS.find((s) => s.id === id);
  if (!meta) throw new Error(`Unknown settings section: ${id}`);
  return meta;
}

export type StatusTone = 'ok' | 'neutral' | 'warn' | 'error';

export interface SettingEntry {
  id: string;
  section: SectionId;
  label: string;
  description: string;
  keywords?: string;
}

// Single source for row labels/descriptions so search and the rendered rows can't drift apart.
export const BASE_ENTRIES: SettingEntry[] = [
  {
    id: 'theme',
    section: 'general',
    label: 'Theme',
    description: 'Follow your system appearance, or pin light or dark.',
    keywords: 'appearance dark light mode colour color scheme system'
  },
  {
    id: 'accent',
    section: 'general',
    label: 'Accent color',
    description: 'Used for primary buttons, focus rings, and selection.',
    keywords: 'appearance colour indigo blue graphite highlight'
  },
  {
    id: 'orchestrator-canvas',
    section: 'general',
    label: 'Orchestrator canvas',
    description: 'Show the live Repo Domain Network, Roger’s classic orbiting crew, or your repos as planets in 2.5D, full or light.',
    keywords: 'orchestrator canvas repo domain network classic orbit 2.5d light quiet calm planets solar system ambient map visualization'
  },
  {
    id: 'auto-resume-threads',
    section: 'general',
    label: 'Resume threads after a restart',
    description: 'Threads that were working when Roger closed or restarted carry on by themselves.',
    keywords: 'orchestrator automatic continue crash quit reopen paused interrupted backend'
  },
  {
    id: 'auto-plan-explainer-video',
    section: 'general',
    label: 'Auto-generate plan explainer videos',
    description: 'Automatically render a short narrated infographic video in the background whenever an initial Plan Card is returned.',
    keywords: 'explainer video plan infographic helium narration'
  },
  {
    id: 'setup-updates',
    section: 'general',
    label: 'Setup & updates',
    description: 'Check the tools Roger needs on this computer, and look for a new version of Roger.',
    keywords: 'install prerequisites dependencies git node claude antigravity gh version upgrade release'
  },
  {
    id: 'send-shortcut',
    section: 'general',
    label: `Send with ${IS_MAC ? '⌘' : 'Ctrl'} + Enter`,
    description: 'When on, Enter adds a new line and the shortcut sends.',
    keywords: 'composer keyboard enter return submit message cmd ctrl newline'
  },
  {
    id: 'auto-fix-errors',
    section: 'general',
    label: 'Automatically fix errors',
    description: 'Start a fix thread when Roger hits an error. Nothing merges without you.',
    keywords: 'dev mode developer errors crash bugs self healing autofix fix threads'
  },
  {
    id: 'quick-entry',
    section: 'general',
    label: 'Quick-entry window',
    description: 'A floating prompt you can summon from any app with a global shortcut.',
    keywords: 'global shortcut hotkey floating spotlight popup open now keyboard'
  },
  {
    id: 'shortcuts-custom',
    section: 'shortcuts',
    label: 'Custom shortcuts',
    description: 'Trigger app actions from the keyboard.',
    keywords: 'keyboard shortcuts hotkeys keybindings actions rebind'
  },
  {
    id: 'shortcuts-builtin',
    section: 'shortcuts',
    label: 'Built-in shortcuts',
    description: 'Shortcuts that come with Roger.',
    keywords: 'keyboard shortcuts built-in default cmd+n cmd+k launcher search threads linear settings'
  },
  {
    id: 'saved-approvals',
    section: 'approvals',
    label: 'Saved approvals',
    description: '“Always allow” rules, kept per project. Revoke one to be asked again.',
    keywords: 'permissions always allow revoke rules trust tools project'
  },
  {
    id: 'session-approvals',
    section: 'approvals',
    label: 'This session',
    description: '“Allow for this session” rules. They clear when Roger restarts.',
    keywords: 'permissions session allow revoke rules temporary'
  },
  {
    id: 'agents-list',
    section: 'agents',
    label: 'Coding agents',
    description: 'Enable, disable, or remove agents. Built-in agents can only be disabled.',
    keywords: 'acp cli enable disable delete remove agents.json'
  },
  {
    id: 'agents-add',
    section: 'agents',
    label: 'Add custom ACP agent',
    description: 'Register any ACP-compatible agent by command and arguments.',
    keywords: 'new create acp agent command arguments transport default model'
  },
  {
    id: 'mcp-sign-in',
    section: 'mcp',
    label: 'Sign in to MCP servers',
    description:
      'For MCP servers declared in the chosen project’s repo or in Claude’s own config: find the ones that need a sign-in, and sign in from your browser. Agents pick it up on their next message.',
    keywords: 'mcp sign in login oauth authenticate auth reconnect needs authentication linear vercel'
  },
  {
    id: 'mcp-list',
    section: 'mcp',
    label: 'Configured MCP servers',
    description: 'Enabled servers are passed to Roger and every thread.',
    keywords: 'mcp model context protocol tools servers stdio http sse enable disable toggle'
  },
  {
    id: 'mcp-add',
    section: 'mcp',
    label: 'Add MCP server',
    description: 'Add a stdio, HTTP, or SSE server—or paste a standard mcpServers JSON block.',
    keywords: 'mcp add create import json command url headers env stdio http sse'
  },
  {
    id: 'mcp-discover',
    section: 'mcp',
    label: 'Import from local configs',
    description: 'Bring in MCP servers already set up in Claude Code, Claude Desktop, Claude plugins, Antigravity, and Antigravity plugins.',
    keywords: 'mcp discover import claude desktop plugin antigravity local config scan'
  },
  {
    id: 'mcp-trust',
    section: 'mcp',
    label: 'Trusted workspaces',
    description:
      'Workspaces whose own MCP servers (.mcp.json, .agents/plugins) agents may run. Forget one to be asked again next time you open it.',
    keywords: 'mcp trust trusted workspace project repo mcp.json agents plugins security forget'
  },
  {
    id: 'provider-antigravity',
    section: 'providers',
    label: 'Antigravity',
    description: 'CLI path, default model, effort, and permission mode for agy.',
    keywords: 'agy gemini acp cli path default model effort reasoning permission mode turbo quota usage install'
  },
  {
    id: 'provider-claude',
    section: 'providers',
    label: 'Claude Code',
    description: 'CLI path, default model, effort, and permission mode for claude.',
    keywords: 'claude cli path default model effort reasoning permission mode bypass sonnet opus install login'
  },
  {
    id: 'provider-orchestration',
    section: 'providers',
    label: 'Orchestration',
    description: 'Model routing tiers and learned routing refinements for Roger dispatcher, complex specs/plans, fast queries/scouting, and chat writing.',
    keywords: 'orchestrator orchestration build builder opus sonnet dispatcher roger model routing classification tier helium neon sub-agent fast flag wrong model feedback refinements rules auto switch auto-switch fallback credit credits limit quota runs out overage backup preset presets hybrid chat slack writing messages gemini'
  },
  {
    id: 'provider-compute',
    section: 'providers',
    label: 'Compute Caps & Ticket Manager',
    description: 'Hardware ceilings, auto-pause, queue throttling, performance strip style, and Linear ticket auto-pilot controls.',
    keywords: 'compute caps cpu gpu ram memory builds tests heavy commands sleep idle agents concurrent threads queue pause auto-pause auto pause throttle performance strip compact chips ticket manager autopilot auto-pilot linear started in progress wave'
  },
  {
    id: 'workers-list',
    section: 'workers',
    label: 'Paired worker nodes',
    description: 'Monitor remote Tailscale workers, sync MCP servers and configs, drain, test, or remove nodes.',
    keywords: 'workers remote tailscale distributed nodes mac mini slots sync config mcp drain resume test remove'
  },
  {
    id: 'workers-pair',
    section: 'workers',
    label: 'Pair a worker node',
    description: 'Connect another Mac running roger-backend over Tailscale using its pairing token.',
    keywords: 'workers pair add connect tailscale url token pairing remote node auto sync'
  },
  {
    id: 'workers-install',
    section: 'workers',
    label: 'Quick install on macOS (Tailscale)',
    description: 'Install roger-backend on a remote Apple Silicon Mac with one command and initialize it as a worker.',
    keywords: 'workers install curl script macos apple silicon arm64 tailscale init'
  },
  {
    id: 'linear-key',
    section: 'integrations',
    label: 'Linear API key',
    description: 'Lets agents search, comment on, and update issues (approval gated).',
    keywords: 'linear api key token credentials secret'
  },
  {
    id: 'slack-token',
    section: 'integrations',
    label: 'Slack user token',
    description: 'Lets agents read your channels and DMs, and post as you (approval gated).',
    keywords: 'slack user bot token xoxp xoxb credentials secret'
  },
  {
    id: 'integration-status',
    section: 'integrations',
    label: 'Integration status',
    description: 'Whether Linear, Slack, and the browser tool are ready to use.',
    keywords: 'linear slack browser playwright configured connected screenshot'
  }
];
