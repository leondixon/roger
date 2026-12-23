import type {
  AgentStatusView,
  AppSettings,
  ApprovalScope,
  IntegrationsModelsResponse,
  PermissionOption,
  PermissionOptionTier,
  PermissionRequestEvent,
  ProviderPermissionModeOption,
  SavedApprovalRule
} from './types';

export type PermissionSettingKey =
  | 'antigravity_permission_mode'
  | 'claude_permission_mode'
  | 'acp_permission_mode';

export interface PermissionModeOption {
  id: string;
  name: string;
  shortLabel?: string;
  description: string;
  isBypass?: boolean;
}

export const DEFAULT_ANTIGRAVITY_PERMISSION_MODES: PermissionModeOption[] = [
  {
    id: 'default',
    name: 'Default',
    description: 'Ask before edits and commands, per your permission settings.'
  },
  {
    id: 'accept-edits',
    name: 'Accept edits',
    description: 'Approve file edits in the workspace without asking.'
  },
  {
    id: 'auto',
    name: 'Auto',
    description: 'Approve edits and safe commands; ask before irreversible actions.'
  },
  {
    id: 'plan',
    name: 'Plan',
    description: 'Plan carefully before executing a task.'
  },
  {
    id: 'bypass',
    name: 'Turbo',
    shortLabel: 'Turbo',
    description: 'Auto-approve all edits and commands without asking.',
    isBypass: true
  }
];

export const DEFAULT_CLAUDE_PERMISSION_MODES: PermissionModeOption[] = [
  {
    id: 'default',
    name: 'Default',
    description: 'Ask before edits and commands.'
  },
  {
    id: 'acceptEdits',
    name: 'Accept edits',
    description: 'Auto-approve file edits in the workspace.'
  },
  {
    id: 'auto',
    name: 'Auto',
    description: 'Auto-approve safe actions; ask before risky ones.'
  },
  {
    id: 'plan',
    name: 'Plan',
    description: 'Plan carefully without making edits.'
  },
  {
    id: 'dontAsk',
    name: "Don't ask",
    description: 'Deny tools that would prompt instead of asking.'
  },
  {
    id: 'bypassPermissions',
    name: 'Bypass permissions',
    shortLabel: 'Bypass',
    description: 'Skip all permission prompts.',
    isBypass: true
  }
];

export const DEFAULT_GENERIC_ACP_PERMISSION_MODES: PermissionModeOption[] = [
  {
    id: 'default',
    name: 'Default',
    description: 'Ask before running tool actions.'
  },
  {
    id: 'bypass',
    name: 'Turbo',
    shortLabel: 'Turbo',
    description: 'Auto-approve all tool permission requests without asking.',
    isBypass: true
  }
];

function isClaudeAgent(agentId: string, agents: AgentStatusView[]): boolean {
  const normalized = (agentId || '').trim().toLowerCase();
  if (normalized === 'claude' || normalized === 'claude-cli') return true;
  const match = agents.find((a) => a.id.trim().toLowerCase() === normalized);
  return match?.transport === 'claude_cli';
}

export function getPermissionSettingKeyForAgent(
  agentId: string,
  agents: AgentStatusView[] = []
): PermissionSettingKey {
  const normalized = (agentId || 'agy').trim().toLowerCase();
  if (normalized === 'agy') return 'antigravity_permission_mode';
  if (isClaudeAgent(normalized, agents)) return 'claude_permission_mode';
  return 'acp_permission_mode';
}

function mapAntigravityLiveModes(live: ProviderPermissionModeOption[]): PermissionModeOption[] {
  const seen = new Set<string>();
  const mapped: PermissionModeOption[] = [];

  for (const item of live) {
    const id = (item.id || '').trim();
    if (!id) continue;
    const key = id.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);

    if (key === 'bypass' || key === 'turbo') {
      mapped.push({
        id: 'bypass',
        name: 'Turbo',
        shortLabel: 'Turbo',
        description:
          item.description?.trim() || 'Auto-approve all edits and commands without asking.',
        isBypass: true
      });
    } else {
      const fallback = DEFAULT_ANTIGRAVITY_PERMISSION_MODES.find(
        (m) => m.id.toLowerCase() === key
      );
      mapped.push({
        id,
        name: item.name?.trim() || fallback?.name || id,
        description: item.description?.trim() || fallback?.description || ''
      });
    }
  }

  if (mapped.length === 0) {
    return DEFAULT_ANTIGRAVITY_PERMISSION_MODES.map((m) => ({ ...m }));
  }

  if (!mapped.some((m) => m.id.toLowerCase() === 'bypass')) {
    mapped.push({
      id: 'bypass',
      name: 'Turbo',
      shortLabel: 'Turbo',
      description: 'Auto-approve all edits and commands without asking.',
      isBypass: true
    });
  }

  return mapped;
}

function mapClaudeLiveModes(live: ProviderPermissionModeOption[]): PermissionModeOption[] {
  const seen = new Set<string>();
  const mapped: PermissionModeOption[] = [];

  for (const item of live) {
    const id = (item.id || '').trim();
    if (!id) continue;
    const key = id.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);

    const fallback = DEFAULT_CLAUDE_PERMISSION_MODES.find((m) => m.id.toLowerCase() === key);
    const isBypass = key === 'bypasspermissions' || key === 'bypass';
    mapped.push({
      id,
      name: item.name?.trim() || fallback?.name || id,
      shortLabel: isBypass ? 'Bypass' : fallback?.shortLabel,
      description: item.description?.trim() || fallback?.description || '',
      isBypass: isBypass || undefined
    });
  }

  return mapped.length > 0 ? mapped : DEFAULT_CLAUDE_PERMISSION_MODES.map((m) => ({ ...m }));
}

export function getPermissionModesForAgent(
  agentId: string,
  providerModels: IntegrationsModelsResponse | null,
  agents: AgentStatusView[] = []
): PermissionModeOption[] {
  const normalized = (agentId || 'agy').trim().toLowerCase();

  if (normalized === 'agy') {
    const live = providerModels?.antigravity?.permission_modes ?? [];
    if (live.length > 0) {
      return mapAntigravityLiveModes(live);
    }
    return DEFAULT_ANTIGRAVITY_PERMISSION_MODES.map((m) => ({ ...m }));
  }

  if (isClaudeAgent(normalized, agents)) {
    const live = providerModels?.claude_code?.permission_modes ?? [];
    if (live.length > 0) {
      return mapClaudeLiveModes(live);
    }
    return DEFAULT_CLAUDE_PERMISSION_MODES.map((m) => ({ ...m }));
  }

  return DEFAULT_GENERIC_ACP_PERMISSION_MODES.map((m) => ({ ...m }));
}

export function resolveActivePermissionMode(
  agentId: string,
  settings: Pick<
    AppSettings,
    'antigravity_permission_mode' | 'claude_permission_mode' | 'acp_permission_mode'
  >,
  providerModels: IntegrationsModelsResponse | null,
  agents: AgentStatusView[] = []
): PermissionModeOption {
  const modes = getPermissionModesForAgent(agentId, providerModels, agents);
  const key = getPermissionSettingKeyForAgent(agentId, agents);
  const raw = (settings[key] || 'default').trim().toLowerCase();

  const exact = modes.find((m) => m.id.toLowerCase() === raw);
  if (exact) return exact;

  if (raw === 'turbo' || raw === 'bypass') {
    const bypassOpt = modes.find((m) => m.isBypass);
    if (bypassOpt) return bypassOpt;
  }

  return modes.find((m) => m.id === 'default') ?? modes[0];
}

// --- #16 Tiered approvals ----------------------------------------------------

export const SAVED_APPROVALS_STORAGE_KEY = 'roger.savedApprovals';

/**
 * ACP option kinds are `allow_once | allow_always | reject_once | reject_always`.
 * An option whose id/name mentions "session" is the session tier even when its kind is allow_always.
 */
export function classifyPermissionOption(option: PermissionOption): PermissionOptionTier {
  const kind = (option.kind || '').trim().toLowerCase();
  const text = `${option.option_id} ${option.name}`.toLowerCase();
  if (kind.startsWith('reject') || kind === 'deny' || kind === 'cancel') return 'deny';
  if (text.includes('session')) return 'session';
  if (kind === 'allow_always') return 'always';
  if (kind.startsWith('allow')) return 'once';
  if (/\b(deny|reject|decline|cancel)\b/.test(text)) return 'deny';
  if (/\balways\b/.test(text)) return 'always';
  return 'once';
}

export interface ClassifiedPermissionOption {
  option: PermissionOption;
  tier: PermissionOptionTier;
}

export function classifyPermissionOptions(options: PermissionOption[]): ClassifiedPermissionOption[] {
  return options.map((option) => ({ option, tier: classifyPermissionOption(option) }));
}

/**
 * The option to answer with when a saved/session rule (or a session/always choice in the UI)
 * approves a request. Prefers allow-once: the backend treats an allow_always answer as a blanket
 * auto-allow for the whole agent session, which is broader than the rule the user saved.
 */
export function pickRuleApprovalOption(options: PermissionOption[]): PermissionOption | null {
  const classified = classifyPermissionOptions(options);
  return (
    classified.find((c) => c.tier === 'once')?.option ??
    classified.find((c) => c.tier === 'session')?.option ??
    classified.find((c) => c.tier === 'always')?.option ??
    null
  );
}

/**
 * Rules match on tool kind + exact title (e.g. "execute:run npm test"), so "always allow"
 * never widens to every command of that kind.
 */
export function buildApprovalToolKey(request: Pick<PermissionRequestEvent, 'kind' | 'title'>): string {
  const kind = (request.kind || 'tool').trim().toLowerCase() || 'tool';
  const title = (request.title || '').trim().replace(/\s+/g, ' ').toLowerCase();
  return `${kind}:${title}`;
}

export function findMatchingApprovalRule(
  request: Pick<PermissionRequestEvent, 'kind' | 'title'>,
  projectId: string | null | undefined,
  rules: SavedApprovalRule[]
): SavedApprovalRule | null {
  const key = buildApprovalToolKey(request);
  const pid = projectId ?? '';
  return rules.find((r) => r.projectId === pid && r.toolKey === key) ?? null;
}

let approvalRuleSeq = 0;

export function createApprovalRule(params: {
  projectId: string | null | undefined;
  projectName: string | null | undefined;
  toolKey: string;
  label: string;
  scope: ApprovalScope;
  now?: Date;
}): SavedApprovalRule {
  approvalRuleSeq += 1;
  const now = params.now ?? new Date();
  return {
    id: `apr-${now.getTime().toString(36)}-${approvalRuleSeq}`,
    projectId: params.projectId ?? '',
    projectName: params.projectName ?? '',
    toolKey: params.toolKey,
    label: params.label,
    scope: params.scope,
    createdAt: now.toISOString()
  };
}

/** Adds `rule`, replacing any existing rule for the same project + toolKey. */
export function upsertApprovalRule(
  rules: SavedApprovalRule[],
  rule: SavedApprovalRule
): SavedApprovalRule[] {
  return [
    ...rules.filter((r) => !(r.projectId === rule.projectId && r.toolKey === rule.toolKey)),
    rule
  ];
}

function isSavedApprovalRule(value: unknown): value is SavedApprovalRule {
  if (!value || typeof value !== 'object') return false;
  const r = value as Record<string, unknown>;
  return (
    typeof r.id === 'string' &&
    typeof r.projectId === 'string' &&
    r.projectId.length > 0 &&
    typeof r.projectName === 'string' &&
    typeof r.toolKey === 'string' &&
    typeof r.label === 'string' &&
    r.scope === 'always' &&
    typeof r.createdAt === 'string'
  );
}

/** Persisted shape: `{ [projectId]: SavedApprovalRule[] }`, 'always' rules only. */
export function loadSavedApprovals(storageKey = SAVED_APPROVALS_STORAGE_KEY): SavedApprovalRule[] {
  try {
    if (typeof localStorage === 'undefined') return [];
    const raw = localStorage.getItem(storageKey);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return [];
    const rules: SavedApprovalRule[] = [];
    for (const [projectId, list] of Object.entries(parsed as Record<string, unknown>)) {
      if (!Array.isArray(list)) continue;
      for (const item of list) {
        if (isSavedApprovalRule(item) && item.projectId === projectId) rules.push(item);
      }
    }
    return rules;
  } catch {
    return [];
  }
}

export function saveSavedApprovals(
  rules: SavedApprovalRule[],
  storageKey = SAVED_APPROVALS_STORAGE_KEY
): void {
  try {
    if (typeof localStorage === 'undefined') return;
    const byProject: Record<string, SavedApprovalRule[]> = {};
    for (const rule of rules) {
      if (rule.scope !== 'always' || !rule.projectId) continue;
      (byProject[rule.projectId] ??= []).push(rule);
    }
    if (Object.keys(byProject).length === 0) {
      localStorage.removeItem(storageKey);
      return;
    }
    localStorage.setItem(storageKey, JSON.stringify(byProject));
  } catch {
    // ignore storage errors
  }
}
