import { encodeBuildTeam, parseBuildTeam } from './buildTeam';
import {
  buildEngineFamilies,
  recommendedModel,
  rememberBuildWriter,
  TIER_IDS,
  tierSettingsPatch,
  type BuildWritersMap,
  type TierCatalog,
  type TierChoices
} from './engineSetup';
import {
  formatCompactTaskModelLabel,
  formatTaskModelLabel,
  resolveModelForEffort,
  STAGE2_ORCHESTRATOR_NEON_MODEL
} from './models';
import type {
  AppSettings,
  IntegrationsModelsResponse,
  ModelPreset,
  SetupEngine,
  TierChoice,
  TierId
} from './types';

export interface ResolvedPreset {
  id: string;
  name: string;
  builtin: boolean;
  choices: TierChoices;
  summary: string;
}

const EFFORT_SUFFIX_RE =
  /\s*\((minimal|low|medium|high|extra\s+high|xhigh|maximum|max)\)\s*$/i;
const PROVIDER_PREFIX_RE = /^(?:claude|gemini(?:\s+\d+(?:\.\d+)*)?)\s+/i;

const FALLBACK_CLAUDE: TierChoices = {
  dispatcher: { agent: 'claude', model: 'sonnet-low' },
  main: { agent: 'claude', model: 'opus-medium' },
  build: { agent: 'claude', model: 'opus-orchestrator-medium' },
  sub: { agent: 'claude', model: 'sonnet-medium' },
  chat: { agent: 'claude', model: 'sonnet-medium' },
  modeling_3d: { agent: 'claude', model: 'opus-medium' }
};

const FALLBACK_GEMINI: TierChoices = {
  dispatcher: { agent: 'agy', model: 'helium-medium' },
  main: { agent: 'agy', model: 'neon-high' },
  build: { agent: 'agy', model: STAGE2_ORCHESTRATOR_NEON_MODEL },
  sub: { agent: 'agy', model: 'helium-high' },
  chat: { agent: 'agy', model: 'helium-high' },
  modeling_3d: { agent: 'agy', model: 'neon-high' }
};

const FALLBACK_HYBRID: TierChoices = {
  dispatcher: { agent: 'agy', model: 'helium-medium' },
  main: { agent: 'claude', model: 'opus-medium' },
  build: { agent: 'agy', model: STAGE2_ORCHESTRATOR_NEON_MODEL },
  sub: { agent: 'agy', model: 'helium-high' },
  chat: { agent: 'agy', model: 'helium-high' },
  modeling_3d: { agent: 'claude', model: 'opus-medium' }
};

function cloneChoice(choice: TierChoice): TierChoice {
  return { agent: choice.agent, model: choice.model };
}

function cloneChoices(choices: TierChoices): TierChoices {
  return {
    dispatcher: cloneChoice(choices.dispatcher),
    main: cloneChoice(choices.main),
    build: cloneChoice(choices.build),
    sub: cloneChoice(choices.sub),
    chat: cloneChoice(choices.chat),
    modeling_3d: cloneChoice(choices.modeling_3d)
  };
}

function claudeOpusMedium(engine: SetupEngine): string | null {
  const opus = buildEngineFamilies([engine]).find((f) =>
    /\bopus\b/i.test(`${f.label} ${f.fallbackModelId}`)
  );
  return opus ? resolveModelForEffort(opus, 'medium') : null;
}

function claudePresetModel(tier: TierId, engine: SetupEngine): string {
  const base = recommendedModel(tier, engine);
  if (tier === 'main' || tier === 'modeling_3d') {
    return claudeOpusMedium(engine) ?? base;
  }
  if (tier === 'build') {
    const opusMedium = claudeOpusMedium(engine);
    const team = parseBuildTeam(base);
    if (opusMedium && team && /\bopus\b/i.test(team.lead)) {
      return encodeBuildTeam(opusMedium, team.writer);
    }
  }
  return base;
}

function choicesForEngine(engine: SetupEngine): TierChoices {
  const pick = (tier: TierId) =>
    engine.id === 'claude' ? claudePresetModel(tier, engine) : recommendedModel(tier, engine);
  return {
    dispatcher: { agent: engine.id, model: pick('dispatcher') },
    main: { agent: engine.id, model: pick('main') },
    build: { agent: engine.id, model: pick('build') },
    sub: { agent: engine.id, model: pick('sub') },
    chat: { agent: engine.id, model: pick('chat') },
    modeling_3d: { agent: engine.id, model: pick('modeling_3d') }
  };
}

function makeResolvedPreset(
  id: string,
  name: string,
  builtin: boolean,
  choices: TierChoices,
  providerModels?: IntegrationsModelsResponse | null
): ResolvedPreset {
  const cloned = cloneChoices(choices);
  return {
    id,
    name,
    builtin,
    choices: cloned,
    summary: summarizePresetChoices(cloned, providerModels)
  };
}

function isTierChoice(value: unknown): value is TierChoice {
  return (
    typeof value === 'object' &&
    value !== null &&
    typeof (value as TierChoice).agent === 'string' &&
    typeof (value as TierChoice).model === 'string'
  );
}

function shortPresetModelLabel(
  modelId: string,
  providerModels?: IntegrationsModelsResponse | null
): string {
  const raw =
    formatCompactTaskModelLabel(modelId, providerModels)?.label ||
    formatTaskModelLabel(modelId, providerModels) ||
    modelId;
  return raw
    .trim()
    .replace(EFFORT_SUFFIX_RE, '')
    .replace(PROVIDER_PREFIX_RE, '')
    .trim();
}

export function summarizePresetChoices(
  choices: TierChoices,
  providerModels?: IntegrationsModelsResponse | null
): string {
  const labels: string[] = [];
  const seen = new Set<string>();

  const push = (modelId: string) => {
    const label = shortPresetModelLabel(modelId, providerModels);
    const key = label.toLowerCase();
    if (!label || seen.has(key)) return;
    seen.add(key);
    labels.push(label);
  };

  for (const tier of ['main', 'build', 'dispatcher', 'sub', 'chat', 'modeling_3d'] as TierId[]) {
    const model = choices[tier].model;
    if (tier === 'build') {
      const team = parseBuildTeam(model);
      if (team) {
        push(team.lead);
        push(team.writer);
        continue;
      }
      if (model.trim().toLowerCase() === STAGE2_ORCHESTRATOR_NEON_MODEL && seen.has('neon')) {
        continue;
      }
    }
    push(model);
  }

  return labels.join(' · ');
}

export function builtinModelPresets(
  engines: SetupEngine[] | null,
  providerModels?: IntegrationsModelsResponse | null
): ResolvedPreset[] {
  const presets: ResolvedPreset[] = [];

  if (engines !== null) {
    const claude = engines.find((e) => e.id === 'claude' && e.state === 'ready');
    const agy = engines.find((e) => e.id === 'agy' && e.state === 'ready');
    if (claude) {
      presets.push(
        makeResolvedPreset(
          'builtin:claude',
          'Claude',
          true,
          choicesForEngine(claude),
          providerModels
        )
      );
    }
    if (agy) {
      presets.push(
        makeResolvedPreset(
          'builtin:gemini',
          'Gemini',
          true,
          choicesForEngine(agy),
          providerModels
        )
      );
    }
    if (claude && agy) {
      presets.push(
        makeResolvedPreset(
          'builtin:hybrid',
          'Hybrid',
          true,
          {
            dispatcher: { agent: 'agy', model: recommendedModel('dispatcher', agy) },
            main: { agent: 'claude', model: claudePresetModel('main', claude) },
            build: { agent: 'agy', model: recommendedModel('build', agy) },
            sub: { agent: 'agy', model: recommendedModel('sub', agy) },
            chat: { agent: 'agy', model: recommendedModel('chat', agy) },
            modeling_3d: { agent: 'claude', model: claudePresetModel('modeling_3d', claude) }
          },
          providerModels
        )
      );
    }
    return presets;
  }

  const hasClaude = providerModels ? Boolean(providerModels.claude_code?.available) : true;
  const hasAgy = providerModels ? Boolean(providerModels.antigravity?.available) : true;

  if (hasClaude) {
    presets.push(
      makeResolvedPreset('builtin:claude', 'Claude', true, FALLBACK_CLAUDE, providerModels)
    );
  }
  if (hasAgy) {
    presets.push(
      makeResolvedPreset('builtin:gemini', 'Gemini', true, FALLBACK_GEMINI, providerModels)
    );
  }
  if (hasClaude && hasAgy) {
    presets.push(
      makeResolvedPreset('builtin:hybrid', 'Hybrid', true, FALLBACK_HYBRID, providerModels)
    );
  }
  return presets;
}

export function customModelPresets(
  saved: ModelPreset[] | undefined,
  currentChat: TierChoice,
  currentModeling3d: TierChoice,
  providerModels?: IntegrationsModelsResponse | null
): ResolvedPreset[] {
  if (!Array.isArray(saved)) return [];
  const resolved: ResolvedPreset[] = [];
  for (const preset of saved) {
    if (
      !preset ||
      typeof preset.id !== 'string' ||
      !preset.id.trim() ||
      typeof preset.name !== 'string' ||
      !preset.name.trim() ||
      !isTierChoice(preset.dispatcher) ||
      !isTierChoice(preset.main) ||
      !isTierChoice(preset.build) ||
      !isTierChoice(preset.sub)
    ) {
      continue;
    }
    resolved.push(
      makeResolvedPreset(
        preset.id,
        preset.name,
        false,
        {
          dispatcher: preset.dispatcher,
          main: preset.main,
          build: preset.build,
          sub: preset.sub,
          chat: isTierChoice(preset.chat) ? preset.chat : currentChat,
          modeling_3d: isTierChoice(preset.modeling_3d) ? preset.modeling_3d : currentModeling3d
        },
        providerModels
      )
    );
  }
  return resolved;
}

function normalizeAgent(agent: string): string {
  const lower = agent.trim().toLowerCase();
  return lower === 'claude-cli' ? 'claude' : lower;
}

function normalizeModel(tier: TierId, model: string): string {
  const lower = model.trim().toLowerCase();
  if (tier === 'build') {
    const team = parseBuildTeam(lower);
    if (team) return encodeBuildTeam(team.lead, team.writer);
  }
  return lower;
}

export function choicesMatch(a: TierChoices, b: TierChoices): boolean {
  return TIER_IDS.every(
    (tier) =>
      normalizeAgent(a[tier].agent) === normalizeAgent(b[tier].agent) &&
      normalizeModel(tier, a[tier].model) === normalizeModel(tier, b[tier].model)
  );
}

export function findMatchingPreset(
  choices: TierChoices,
  presets: ResolvedPreset[],
  preferredId?: string | null
): ResolvedPreset | null {
  if (preferredId) {
    const preferred = presets.find((p) => p.id === preferredId);
    if (preferred && choicesMatch(choices, preferred.choices)) return preferred;
  }
  return presets.find((p) => choicesMatch(choices, p.choices)) ?? null;
}

export function presetSettingsPatch(
  choices: TierChoices,
  rememberedWriters: BuildWritersMap,
  catalog?: TierCatalog
): Partial<AppSettings> {
  return Object.assign(
    {},
    ...TIER_IDS.map((tier) => tierSettingsPatch(tier, choices[tier])),
    { orchestration_build_writers: rememberBuildWriter(choices.build, rememberedWriters, catalog) }
  );
}

function generatePresetId(existing: ModelPreset[]): string {
  const taken = new Set(existing.map((p) => p.id));
  for (let i = 0; i < 64; i++) {
    const raw =
      typeof globalThis.crypto?.randomUUID === 'function'
        ? globalThis.crypto.randomUUID().replace(/-/g, '').slice(0, 8)
        : Math.random().toString(36).slice(2, 10).padEnd(8, '0');
    const id = `preset_${raw}`;
    if (!taken.has(id)) return id;
  }
  return `preset_${Date.now().toString(36).slice(-8).padStart(8, '0')}`;
}

export function createCustomPreset(
  existing: ModelPreset[],
  name: string,
  choices: TierChoices
): { preset: ModelPreset; next: ModelPreset[] } | null {
  const trimmed = name.trim();
  if (!trimmed) return null;
  const preset: ModelPreset = {
    id: generatePresetId(existing),
    name: trimmed,
    ...cloneChoices(choices)
  };
  return { preset, next: [...existing, preset] };
}

export function updateCustomPreset(
  existing: ModelPreset[],
  id: string,
  choices: TierChoices
): ModelPreset[] {
  return existing.map((preset) =>
    preset.id === id ? { id: preset.id, name: preset.name, ...cloneChoices(choices) } : preset
  );
}

export function deleteCustomPreset(existing: ModelPreset[], id: string): ModelPreset[] {
  return existing.filter((preset) => preset.id !== id);
}
