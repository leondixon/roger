import { parseBuildTeam } from './buildTeam';
import type {
  AgentStatusView,
  IntegrationsModelsResponse,
  IntegrationsStatusResponse,
  ProviderModelOption,
  ProviderModelsGroup
} from './types';

export type EffortLevel = 'minimal' | 'low' | 'medium' | 'high' | 'xhigh' | 'max';

export interface EffortOption {
  id: EffortLevel;
  label: string;
}

export interface EffortVariant {
  id: EffortLevel;
  label: string;
  modelId: string;
}

export const EFFORT_LEVELS: EffortOption[] = [
  { id: 'minimal', label: 'Minimal' },
  { id: 'low', label: 'Low' },
  { id: 'medium', label: 'Medium' },
  { id: 'high', label: 'High' },
  { id: 'xhigh', label: 'Extra High' },
  { id: 'max', label: 'Maximum' }
];

const EFFORT_RANK: Record<EffortLevel, number> = {
  minimal: 0,
  low: 1,
  medium: 2,
  high: 3,
  xhigh: 4,
  max: 5
};

export interface ModelFamily {
  key: string;
  label: string;
  agentId?: string;
  isDefault: boolean;
  variants: Partial<Record<EffortLevel, string>>;
  supportedEfforts: EffortVariant[];
  fallbackModelId: string;
}

export type ModelBrand = 'gemini' | 'claude' | 'grok' | 'default';

export function getModelBrand(modelIdOrLabel: string | null | undefined): ModelBrand {
  const s = (modelIdOrLabel || '').trim().toLowerCase();
  if (!s) return 'default';
  if (/claude|fable|sonnet|opus|haiku/i.test(s)) return 'claude';
  if (/gemini|\b(neon|carbon|helium|hydrogen|argon)\b/i.test(s)) return 'gemini';
  if (/grok/i.test(s)) return 'grok';
  return 'default';
}

export function isOrchestratorModel(model: Pick<ProviderModelOption, 'id' | 'name'>): boolean {
  return /orchestrator/i.test(model.id) || /orchestrator/i.test(model.name);
}

/** Retired models hidden from pickers (still parsed/displayed for legacy chats). */
export function isRetiredModel(model: Pick<ProviderModelOption, 'id' | 'name'>): boolean {
  return /\bhydrogen\b/i.test(model.id) || /\bhydrogen\b/i.test(model.name);
}

/** High-powered models eligible to act as the main Orchestrator in Orchestration mode. */
export function isOrchestratorCapableFamily(
  fam: Pick<ModelFamily, 'key' | 'label' | 'fallbackModelId'>
): boolean {
  const hay = `${fam.label} ${fam.key} ${fam.fallbackModelId}`.toLowerCase();
  return /\b(neon|carbon|fable|opus|sonnet)\b/.test(hay);
}

export function isClaudeModel(model: {
  id?: string;
  name?: string;
  key?: string;
  label?: string;
  fallbackModelId?: string;
}): boolean {
  const hay = `${model.id ?? ''} ${model.name ?? ''} ${model.key ?? ''} ${model.label ?? ''} ${model.fallbackModelId ?? ''}`;
  return /\b(claude|fable|opus|sonnet|haiku)\b/i.test(hay);
}

export function getAntigravityModels(
  providerModels: IntegrationsModelsResponse | null
): ProviderModelsGroup | null {
  return providerModels?.antigravity ?? null;
}

export const DEFAULT_STAGE2_BUILD_AGENT = 'claude';
export const DEFAULT_STAGE2_BUILD_MODEL = 'opus-orchestrator-high';
export const STAGE2_ORCHESTRATOR_NEON_MODEL = 'gemini-pro-orchestrator-neon';

const ALIAS_LABELS: Record<string, string> = {
  carbon: 'Gemini 4 Carbon',
  neon: 'Gemini 4 Neon',
  helium: 'Gemini 4 Helium',
  hydrogen: 'Gemini 4 Hydrogen',
  fable: 'Claude Fable',
  opus: 'Claude Opus',
  sonnet: 'Claude Sonnet',
  haiku: 'Claude Haiku',
  'gemini-pro-orchestrator-neon': 'Orchestrator (Neon)',
  'mock-default': 'Mock ACP Agent',
  'mock-fast': 'Mock Fast'
};

const DEFAULT_CLAUDE_EFFORTS: EffortLevel[] = ['low', 'medium', 'high', 'xhigh', 'max'];

function modelPowerRank(fam: ModelFamily): number {
  const hay = `${fam.label} ${fam.key} ${fam.fallbackModelId}`.toLowerCase();
  // Gemini tiers (strongest first: Carbon -> Neon -> Helium -> Hydrogen)
  if (/\bcarbon\b/.test(hay)) return 0;
  if (/\bneon\b/.test(hay)) return 1;
  if (/\bhelium\b/.test(hay)) return 2;
  if (/\bhydrogen\b/.test(hay)) return 3;
  if (/\bgemini\b/.test(hay)) return 4;
  // Claude tiers (strongest first: Fable -> Opus -> Sonnet -> Haiku)
  if (/\bfable\b/.test(hay)) return 10;
  if (/\bopus\b/.test(hay)) return 11;
  if (/\bsonnet\b/.test(hay)) return 12;
  if (/\bhaiku\b/.test(hay)) return 13;
  if (/\bclaude\b/.test(hay)) return 14;
  return 20;
}

export function sortModelFamiliesByPower(families: ModelFamily[]): ModelFamily[] {
  return families
    .map((fam, idx) => ({ fam, idx, rank: modelPowerRank(fam) }))
    .sort((a, b) => a.rank - b.rank || a.idx - b.idx)
    .map((entry) => entry.fam);
}

function buildStaticClaudeFamily(
  alias: string,
  label: string,
  agentId: string,
  isDefault: boolean
): ModelFamily {
  const variants: Partial<Record<EffortLevel, string>> = {};
  const supportedEfforts: EffortVariant[] = DEFAULT_CLAUDE_EFFORTS.map((level) => {
    const modelId = `${alias}-${level}`;
    variants[level] = modelId;
    return {
      id: level,
      label: formatEffortLabel(level),
      modelId
    };
  });
  return {
    key: familyKey(label),
    label,
    agentId,
    isDefault,
    variants,
    supportedEfforts,
    fallbackModelId: `${alias}-medium`
  };
}

function normalizeEffortToken(raw: string): EffortLevel | null {
  const lower = raw.trim().toLowerCase().replace(/[\s_-]+/g, '');
  if (lower === 'minimal' || lower === 'min') return 'minimal';
  if (lower === 'low') return 'low';
  if (lower === 'medium' || lower === 'med' || lower === 'standard') return 'medium';
  if (lower === 'high') return 'high';
  if (lower === 'xhigh' || lower === 'extrahigh' || lower === 'veryhigh') return 'xhigh';
  if (lower === 'max' || lower === 'maximum' || lower === 'thinking' || lower === 'deep') return 'max';
  return null;
}

export function formatEffortLabel(level: EffortLevel): string {
  return EFFORT_LEVELS.find((e) => e.id === level)?.label ?? 'Medium';
}

function prettifyModelBase(base: string): string {
  const alias = ALIAS_LABELS[base.toLowerCase()];
  if (alias) return alias;
  const tokens = base
    .split(/[-_]+/)
    .filter(Boolean)
    .map((w) => (/^\d/.test(w) ? w : w.charAt(0).toUpperCase() + w.slice(1)));
  // Join consecutive numeric version tokens with dots: ["Claude", "Opus", "5", "6"] -> "Claude Opus 5.6"
  const out: string[] = [];
  for (const tok of tokens) {
    if (/^\d+$/.test(tok) && out.length > 0 && /^\d+(\.\d+)*$/.test(out[out.length - 1])) {
      out[out.length - 1] = `${out[out.length - 1]}.${tok}`;
    } else {
      out.push(tok);
    }
  }
  return out.join(' ');
}

export function parseModelEffort(raw: string): { baseName: string; effort: EffortLevel | null } {
  const trimmed = raw.trim();
  if (!trimmed) return { baseName: 'Claude Sonnet 5.6', effort: null };

  const team = parseBuildTeam(trimmed);
  if (team) {
    return { baseName: `${shortModelName(team.lead)} + ${shortModelName(team.writer)}`, effort: null };
  }

  const alias = ALIAS_LABELS[trimmed.toLowerCase()];
  if (alias) return { baseName: alias, effort: null };

  // Match parenthetical effort suffix like "Gemini 4 Neon (XHigh)", "Claude Opus 5.6 (High)"
  const parenMatch = trimmed.match(
    /^(.+?)\s*\((minimal|min|low|medium|med|high|xhigh|extra[\s-]?high|very[\s-]?high|max|maximum|thinking)\)\s*$/i
  );
  if (parenMatch) {
    const base = parenMatch[1].trim();
    return {
      baseName: ALIAS_LABELS[base.toLowerCase()] ?? base,
      effort: normalizeEffortToken(parenMatch[2])
    };
  }

  // Match hyphen/underscore effort suffix like "gemini-4-neon-xhigh", "claude-opus-5-6-high"
  const dashMatch = trimmed.match(
    /^(.+?)[-_](minimal|min|low|medium|med|high|xhigh|extra[-_]?high|very[-_]?high|max|maximum)$/i
  );
  if (dashMatch) {
    const base = dashMatch[1].trim();
    return {
      baseName: prettifyModelBase(base),
      effort: normalizeEffortToken(dashMatch[2])
    };
  }

  // Strip trailing "(latest)" for cleaner display
  const cleanLatest = trimmed.replace(/\s*\(latest\)\s*$/i, '').trim();
  const bareAlias = ALIAS_LABELS[cleanLatest.toLowerCase()];
  if (bareAlias) return { baseName: bareAlias, effort: null };
  if (/^claude-[a-z]+-\d+(?:-\d+)*$/i.test(cleanLatest)) {
    return { baseName: prettifyModelBase(cleanLatest), effort: null };
  }
  return {
    baseName: cleanLatest,
    effort: null
  };
}

function familyKey(label: string): string {
  return label
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '');
}

export function groupOptionsIntoFamilies(
  options: ProviderModelOption[],
  agentId?: string
): ModelFamily[] {
  const byKey = new Map<string, ModelFamily>();
  const order: string[] = [];

  for (const opt of options) {
    const id = opt.id.trim();
    if (!id || isOrchestratorModel(opt) || isRetiredModel(opt)) continue;
    const parsedName = parseModelEffort(opt.name || id);
    const parsedId = parseModelEffort(id);
    const label = parsedName.baseName || parsedId.baseName || id;
    const effort = parsedName.effort ?? parsedId.effort;
    const key = familyKey(label);

    let fam = byKey.get(key);
    if (!fam) {
      fam = {
        key,
        label,
        ...(agentId ? { agentId } : {}),
        isDefault: Boolean(opt.is_default),
        variants: {},
        supportedEfforts: [],
        fallbackModelId: id
      };
      byKey.set(key, fam);
      order.push(key);
    } else if (opt.is_default) {
      fam.isDefault = true;
    }

    if (effort) {
      fam.variants[effort] = id;
      if (opt.is_default || (effort === 'medium' && !fam.isDefault)) {
        fam.fallbackModelId = id;
      }
    } else {
      fam.fallbackModelId = id;
    }
  }

  return order.map((k) => {
    const fam = byKey.get(k)!;
    const efforts = (Object.entries(fam.variants) as [EffortLevel, string][])
      .filter(([, modelId]) => Boolean(modelId))
      .sort(([a], [b]) => EFFORT_RANK[a] - EFFORT_RANK[b])
      .map(([id, modelId]) => ({
        id,
        label: formatEffortLabel(id),
        modelId
      }));
    fam.supportedEfforts = efforts;
    return fam;
  });
}

export function buildModelFamiliesForAgent(
  agentId: string,
  providerModels: IntegrationsModelsResponse | null,
  agents: AgentStatusView[] = []
): ModelFamily[] {
  const id = (agentId || 'agy').trim().toLowerCase();

  if (id === 'mock') {
    return [
      {
        key: 'mock-acp-agent',
        label: 'Mock ACP Agent',
        agentId: 'mock',
        isDefault: true,
        variants: {},
        supportedEfforts: [],
        fallbackModelId: 'mock-default'
      },
      {
        key: 'mock-fast',
        label: 'Mock Fast',
        agentId: 'mock',
        isDefault: false,
        variants: {},
        supportedEfforts: [],
        fallbackModelId: 'mock-fast'
      }
    ];
  }

  if (id === 'claude' || id === 'claude-cli') {
    const live = providerModels?.claude_code?.models ?? [];
    if (live.length > 0) {
      const fams = sortModelFamiliesByPower(groupOptionsIntoFamilies(live, id)).map((fam) => {
        if (fam.supportedEfforts.length >= 2) return fam;
        // Ensure Claude aliases always expose reasoning effort stops even if a static/legacy list returned bare IDs.
        const base = parseModelEffort(fam.fallbackModelId).baseName.toLowerCase();
        const alias = ['fable', 'opus', 'sonnet', 'haiku'].find(
          (tier) => base.includes(tier) || fam.fallbackModelId.toLowerCase() === tier
        );
        if (!alias) return fam;
        const variants: Partial<Record<EffortLevel, string>> = {};
        const supportedEfforts: EffortVariant[] = DEFAULT_CLAUDE_EFFORTS.map((level) => {
          const modelId = `${alias}-${level}`;
          variants[level] = modelId;
          return { id: level, label: formatEffortLabel(level), modelId };
        });
        return {
          ...fam,
          variants,
          supportedEfforts,
          fallbackModelId: alias === 'sonnet' ? 'sonnet-high' : `${alias}-medium`
        };
      });
      if (!fams.some((f) => f.isDefault) && fams.length > 0) {
        const sonnet = fams.find((f) => /sonnet/i.test(f.label));
        (sonnet ?? fams[0]).isDefault = true;
      }
      return fams;
    }
    return [
      buildStaticClaudeFamily('fable', 'Claude Fable 5.2', id, false),
      buildStaticClaudeFamily('opus', 'Claude Opus 5.6', id, false),
      {
        ...buildStaticClaudeFamily('sonnet', 'Claude Sonnet 5.6', id, true),
        fallbackModelId: 'sonnet-high'
      },
      buildStaticClaudeFamily('haiku', 'Claude Haiku 5.5', id, false)
    ];
  }

  if (id === 'agy') {
    const live = getAntigravityModels(providerModels)?.models ?? [];
    if (live.length > 0) {
      const fams = sortModelFamiliesByPower(groupOptionsIntoFamilies(live, 'agy'));
      if (!fams.some((f) => f.isDefault) && fams.length > 0) {
        const neon = fams.find((f) => /neon/i.test(f.label));
        (neon ?? fams[0]).isDefault = true;
      }
      return fams;
    }
    return [
      {
        key: 'gemini-4-carbon',
        label: 'Gemini 4 Carbon',
        agentId: 'agy',
        isDefault: false,
        variants: {},
        supportedEfforts: [],
        fallbackModelId: 'carbon'
      },
      {
        key: 'gemini-4-neon',
        label: 'Gemini 4 Neon',
        agentId: 'agy',
        isDefault: true,
        variants: {},
        supportedEfforts: [],
        fallbackModelId: 'neon'
      },
      {
        key: 'gemini-4-helium',
        label: 'Gemini 4 Helium',
        agentId: 'agy',
        isDefault: false,
        variants: {},
        supportedEfforts: [],
        fallbackModelId: 'helium'
      }
    ];
  }

  // Custom ACP agent from registry
  const custom = agents.find((a) => a.id === agentId);
  const defModel = custom?.default_model?.trim() || 'default';
  const parsed = parseModelEffort(defModel);
  return [
    {
      key: familyKey(parsed.baseName || defModel),
      label: parsed.baseName || defModel,
      agentId,
      isDefault: true,
      variants: {},
      supportedEfforts: [],
      fallbackModelId: defModel
    }
  ];
}

function isAgentEnabled(agents: AgentStatusView[], id: string): boolean {
  const normalized = id.trim().toLowerCase();
  const match = agents.find((a) => a.id.trim().toLowerCase() === normalized);
  return match ? match.enabled : true;
}

export function isAntigravityProviderDetected(
  providerModels: IntegrationsModelsResponse | null,
  agents: AgentStatusView[] = [],
  integrations: IntegrationsStatusResponse | null = null
): boolean {
  if (!isAgentEnabled(agents, 'agy')) return false;
  if (providerModels?.antigravity) return Boolean(providerModels.antigravity.available);
  if (integrations?.antigravity) return Boolean(integrations.antigravity.available);
  const agyAgent = agents.find((a) => a.id.trim().toLowerCase() === 'agy');
  if (agyAgent) return Boolean(agyAgent.available);
  return true;
}

export function isClaudeProviderDetected(
  providerModels: IntegrationsModelsResponse | null,
  agents: AgentStatusView[] = [],
  integrations: IntegrationsStatusResponse | null = null
): boolean {
  const claudeAgent = agents.find((a) => {
    const id = a.id.trim().toLowerCase();
    return id === 'claude' || id === 'claude-cli';
  });
  if (claudeAgent && !claudeAgent.enabled) return false;
  if (providerModels?.claude_code) return Boolean(providerModels.claude_code.available);
  if (integrations?.claude_code) return Boolean(integrations.claude_code.available);
  return false;
}

export function resolveClaudeAgentId(agents: AgentStatusView[] = []): string {
  const match = agents.find((a) => {
    const id = a.id.trim().toLowerCase();
    return (id === 'claude' || id === 'claude-cli') && a.enabled;
  });
  return match?.id ?? 'claude';
}

/**
 * Combines models across all detected providers:
 * - Only Antigravity (Gemini) detected -> all Antigravity models (including Claude models via its membership).
 * - Both Antigravity and Claude detected -> non-Claude models from Antigravity + Claude models from Claude Code.
 * - Only Claude detected -> Claude models from Claude Code.
 * - Any additional enabled & available custom ACP agents are appended.
 */
export function buildUnifiedModelFamilies(
  providerModels: IntegrationsModelsResponse | null,
  agents: AgentStatusView[] = [],
  integrations: IntegrationsStatusResponse | null = null
): ModelFamily[] {
  const agyDetected = isAntigravityProviderDetected(providerModels, agents, integrations);
  const claudeDetected = isClaudeProviderDetected(providerModels, agents, integrations);
  const claudeAgentId = resolveClaudeAgentId(agents);

  const combined: ModelFamily[] = [];

  if (agyDetected && claudeDetected) {
    const claudeFamilies = buildModelFamiliesForAgent(claudeAgentId, providerModels, agents);
    if (!claudeFamilies.some((f) => f.isDefault) && claudeFamilies.length > 0) {
      const sonnet = claudeFamilies.find((f) => /sonnet/i.test(f.label));
      (sonnet ?? claudeFamilies[0]).isDefault = true;
    }
    const agyFamilies = buildModelFamiliesForAgent('agy', providerModels, agents)
      .filter((f) => !isClaudeModel(f))
      .map((f) => ({ ...f, isDefault: false }));
    combined.push(...claudeFamilies, ...agyFamilies);
  } else if (agyDetected) {
    combined.push(...buildModelFamiliesForAgent('agy', providerModels, agents));
  } else if (claudeDetected) {
    combined.push(...buildModelFamiliesForAgent(claudeAgentId, providerModels, agents));
  }

  for (const agent of agents) {
    const id = agent.id.trim().toLowerCase();
    if (!agent.enabled || !agent.available) continue;
    if (id === 'agy' || id === 'claude' || id === 'claude-cli') continue;
    const extra = buildModelFamiliesForAgent(agent.id, providerModels, agents).map((f) => ({
      ...f,
      isDefault: false
    }));
    combined.push(...extra);
  }

  if (combined.length === 0) {
    combined.push(...buildModelFamiliesForAgent('agy', providerModels, agents));
  }

  let seenDefault = false;
  return combined.map((fam) => {
    if (fam.isDefault && !seenDefault) {
      seenDefault = true;
      return fam;
    }
    if (fam.isDefault) {
      return { ...fam, isDefault: false };
    }
    return fam;
  });
}

// why: Only planned builds run as a pair; a build without a plan goes straight to the writer.
export function resolveDirectBuildModel(buildModel: string): string {
  return parseBuildTeam(buildModel)?.writer ?? buildModel;
}

function closestEffortVariant(
  supported: EffortVariant[],
  desired: EffortLevel
): EffortVariant | null {
  if (supported.length === 0) return null;
  const exact = supported.find((v) => v.id === desired);
  if (exact) return exact;

  const desiredRank = EFFORT_RANK[desired];
  let best = supported[0];
  let bestDist = Math.abs(EFFORT_RANK[best.id] - desiredRank);
  for (let i = 1; i < supported.length; i++) {
    const cand = supported[i];
    const dist = Math.abs(EFFORT_RANK[cand.id] - desiredRank);
    if (dist < bestDist) {
      best = cand;
      bestDist = dist;
    }
  }
  return best;
}

export function resolveModelForEffort(family: ModelFamily, effort: EffortLevel): string {
  const best = closestEffortVariant(family.supportedEfforts, effort);
  return best ? best.modelId : family.fallbackModelId;
}

export function resolveEffortForModel(
  modelId: string,
  family: ModelFamily | null,
  fallbackEffort: EffortLevel
): EffortVariant | null {
  if (!family || family.supportedEfforts.length < 2) return null;
  const lower = modelId.trim().toLowerCase();

  const exactById = family.supportedEfforts.find((v) => v.modelId.toLowerCase() === lower);
  if (exactById) return exactById;

  const parsed = parseModelEffort(modelId).effort;
  if (parsed) {
    return closestEffortVariant(family.supportedEfforts, parsed);
  }

  return closestEffortVariant(family.supportedEfforts, fallbackEffort);
}

export function findFamilyForModel(
  modelId: string,
  families: ModelFamily[],
  preferredAgentId?: string
): ModelFamily | null {
  const target = modelId.trim();
  if (!target) return families.find((f) => f.isDefault) ?? families[0] ?? null;
  const lower = target.toLowerCase();
  const pref = preferredAgentId?.trim().toLowerCase();

  const ordered = pref
    ? [
        ...families.filter((f) => f.agentId?.toLowerCase() === pref),
        ...families.filter((f) => f.agentId?.toLowerCase() !== pref)
      ]
    : families;

  for (const fam of ordered) {
    if (fam.fallbackModelId.toLowerCase() === lower) return fam;
    for (const v of fam.supportedEfforts) {
      if (v.modelId.toLowerCase() === lower) return fam;
    }
  }

  const parsed = parseModelEffort(target);
  const targetKey = familyKey(parsed.baseName);
  const byKey =
    ordered.find((f) => f.key === targetKey) ??
    ordered.find((f) => f.label.toLowerCase().includes(lower) || lower.includes(f.key));
  if (byKey) return byKey;

  // Cross-provider Claude tier fallback (e.g. "claude-opus-5-5-high" -> "Claude Opus")
  const parsedLower = parsed.baseName.toLowerCase();
  for (const tier of ['fable', 'opus', 'sonnet', 'haiku']) {
    if (parsedLower.includes(tier)) {
      const match = ordered.find((f) => f.label.toLowerCase().includes(tier));
      if (match) return match;
    }
  }

  return null;
}

function formatNormalizedModelDisplay(raw: string): string {
  const parsed = parseModelEffort(raw);
  if (parsed.effort) {
    return `${parsed.baseName} (${formatEffortLabel(parsed.effort)})`;
  }
  return parsed.baseName;
}

/**
 * Format an Orchestrator task model ID for human-readable labels/headers
 * (preserving full effort tier names, e.g. `gemini-4-neon-high` -> `Gemini 4 Neon (High)`,
 * `gemini-4-helium-xhigh` -> `Gemini 4 Helium (Extra High)`,
 * `gemini-pro-orchestrator-neon` -> `Orchestrator (Neon)`).
 */
export function formatTaskModelLabel(
  modelId: string | null | undefined,
  providerModels: IntegrationsModelsResponse | null = null
): string {
  const id = (modelId || '').trim();
  if (!id) return '';
  const lower = id.toLowerCase();
  const live =
    providerModels?.antigravity?.models.find((m) => m.id.toLowerCase() === lower) ??
    providerModels?.claude_code?.models.find((m) => m.id.toLowerCase() === lower);
  if (live?.name?.trim()) {
    return formatNormalizedModelDisplay(live.name.trim());
  }
  return formatNormalizedModelDisplay(id);
}

const MODEL_TIER_NAMES = ['fable', 'opus', 'sonnet', 'haiku', 'carbon', 'neon', 'helium', 'hydrogen', 'argon', 'grok'];

/** `claude-opus-5-5` → `Opus`, `hydrogen` → `Hydrogen`; unrecognised ids are shown verbatim. */
export function shortModelName(model: string): string {
  const lower = model.toLowerCase();
  const tier = MODEL_TIER_NAMES.find((t) => new RegExp(`(^|[^a-z])${t}([^a-z]|$)`).test(lower));
  return tier ? tier.charAt(0).toUpperCase() + tier.slice(1) : model;
}

export interface CompactTaskModelDisplay {
  /** Full unabbreviated model label (e.g. `Gemini 4 Neon (High)`, `Gemini 4 Helium (Extra High)`, `Orchestrator (Neon)`). */
  label: string;
  /** Full human-readable model label for tooltips (e.g. `Gemini 4 Neon (High)`, `Orchestrator (Neon)`). */
  fullLabel: string;
  /** Semantic brand for subtle flat tinting (`gemini` | `claude` | `grok` | `default`). */
  brand: ModelBrand;
}

export function formatCompactTaskModelLabel(
  modelId: string | null | undefined,
  providerModels: IntegrationsModelsResponse | null = null
): CompactTaskModelDisplay | null {
  const id = (modelId || '').trim();
  if (!id) return null;
  const team = parseBuildTeam(id);
  if (team) {
    return {
      label: formatTaskModelLabel(id),
      fullLabel: `${formatTaskModelLabel(team.lead, providerModels)} leads, ${formatTaskModelLabel(team.writer, providerModels)} writes`,
      brand: getModelBrand(team.lead)
    };
  }
  const fullLabel = formatTaskModelLabel(id, providerModels);
  if (!fullLabel) return null;
  const brand = getModelBrand(`${fullLabel} ${id}`);
  return { label: fullLabel, fullLabel, brand };
}

export interface SideChatModelOption {
  value: string;
  label: string;
  subtitle?: string;
  group: 'presets' | 'claude' | 'gemini' | 'other';
  groupLabel: string;
  brand: ModelBrand;
}

export function buildSideChatModelOptions(params: {
  families: ModelFamily[];
  taskModelLabel: string;
  fastModelLabel: string;
  hasFastModel: boolean;
  currentValue: string;
  providerModels?: IntegrationsModelsResponse | null;
}): SideChatModelOption[] {
  const {
    families,
    taskModelLabel,
    fastModelLabel,
    hasFastModel,
    currentValue,
    providerModels = null
  } = params;
  const options: SideChatModelOption[] = [];
  const seen = new Set<string>();

  const add = (opt: SideChatModelOption) => {
    const key = opt.value.toLowerCase();
    if (seen.has(key)) return;
    seen.add(key);
    options.push(opt);
  };

  add({
    value: '',
    label: 'Default',
    subtitle: taskModelLabel || undefined,
    group: 'presets',
    groupLabel: 'Presets',
    brand: getModelBrand(taskModelLabel)
  });

  if (hasFastModel || currentValue.toLowerCase() === 'fast') {
    add({
      value: 'fast',
      label: 'Fast',
      subtitle: fastModelLabel || undefined,
      group: 'presets',
      groupLabel: 'Presets',
      brand: getModelBrand(fastModelLabel)
    });
  }

  for (const fam of families) {
    const agentId = fam.agentId || 'agy';
    const brand = getModelBrand(`${fam.label} ${fam.key} ${fam.fallbackModelId}`);
    const group: SideChatModelOption['group'] =
      brand === 'claude' ? 'claude' : brand === 'gemini' ? 'gemini' : 'other';
    const groupLabel =
      group === 'claude' ? 'Claude' : group === 'gemini' ? 'Gemini' : 'Other models';

    if (fam.supportedEfforts.length > 0) {
      for (const variant of fam.supportedEfforts) {
        add({
          value: `${agentId}::${variant.modelId}`,
          label: `${fam.label} (${variant.label})`,
          group,
          groupLabel,
          brand
        });
      }
    } else {
      add({
        value: `${agentId}::${fam.fallbackModelId}`,
        label: fam.label,
        group,
        groupLabel,
        brand
      });
    }
  }

  const trimmed = currentValue.trim();
  if (trimmed && !seen.has(trimmed.toLowerCase())) {
    const sep = trimmed.indexOf('::');
    const modelPart = sep >= 0 ? trimmed.slice(sep + 2).trim() : trimmed;
    const formatted = formatTaskModelLabel(modelPart, providerModels) || trimmed;
    add({
      value: trimmed,
      label: formatted,
      group: 'other',
      groupLabel: 'Other models',
      brand: getModelBrand(`${formatted} ${modelPart}`)
    });
  }

  return options;
}

export function resolveSideChatModelDisplay(params: {
  modelValue: string;
  options: readonly SideChatModelOption[];
  taskModelLabel: string;
  fastModelLabel: string;
  providerModels?: IntegrationsModelsResponse | null;
}): { label: string; tag: string | null; brand: ModelBrand; title: string } {
  const { modelValue, options, taskModelLabel, fastModelLabel, providerModels = null } = params;
  const trimmed = modelValue.trim();
  if (!trimmed) {
    const label = taskModelLabel || 'Default';
    return {
      label,
      tag: taskModelLabel && taskModelLabel !== 'Default' ? 'Default' : null,
      brand: getModelBrand(taskModelLabel),
      title: `Model: Default (${label})`
    };
  }
  if (trimmed.toLowerCase() === 'fast') {
    const label = fastModelLabel || 'Fast';
    return {
      label,
      tag: fastModelLabel && fastModelLabel !== 'Fast' && fastModelLabel !== 'Sub model' ? 'Fast' : null,
      brand: getModelBrand(fastModelLabel),
      title: `Model: Fast (${label})`
    };
  }
  const match = options.find((opt) => opt.value.toLowerCase() === trimmed.toLowerCase());
  if (match) {
    return {
      label: match.label,
      tag: null,
      brand: match.brand,
      title: `Model: ${match.label}`
    };
  }
  const sep = trimmed.indexOf('::');
  const modelPart = sep >= 0 ? trimmed.slice(sep + 2).trim() : trimmed;
  const fallbackLabel = formatTaskModelLabel(modelPart, providerModels) || trimmed;
  return {
    label: fallbackLabel,
    tag: null,
    brand: getModelBrand(`${fallbackLabel} ${modelPart}`),
    title: `Model: ${fallbackLabel}`
  };
}
