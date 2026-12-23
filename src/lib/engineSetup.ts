import {
  buildModelFamiliesForAgent,
  buildOpusOrchestratorFamily,
  DEFAULT_STAGE2_BUILD_AGENT,
  DEFAULT_STAGE2_BUILD_MODEL,
  findFamilyForModel,
  formatTaskModelLabel,
  groupOptionsIntoFamilies,
  isClaudeModel,
  isOpusOrchestratorModel,
  isOrchestratorCapableFamily,
  OPUS_ORCHESTRATOR_BASE,
  parseModelEffort,
  resolveEffortForModel,
  resolveModelForEffort,
  STAGE2_ORCHESTRATOR_NEON_MODEL,
  type EffortLevel,
  type ModelFamily
} from './models';
import type {
  AppSettings,
  SetupEngine,
  SetupStatus,
  TierChoice,
  TierFallbackProfile,
  TierId
} from './types';

export type { TierChoice, TierId };

export type TierChoices = Record<TierId, TierChoice>;

export interface TierSelection extends TierChoice {
  /** Roger replaced the saved choice for this tier. */
  changed: boolean;
}

export type TierSelections = Record<TierId, TierSelection>;

export const TIER_IDS: TierId[] = ['dispatcher', 'main', 'build', 'sub'];

const TIERS = {
  dispatcher: {
    agentKey: 'orchestration_dispatcher_agent',
    modelKey: 'orchestration_dispatcher_model',
    fallbackAgent: 'claude',
    fallbackModel: 'sonnet-low',
    effort: 'low'
  },
  main: {
    agentKey: 'orchestration_main_agent',
    modelKey: 'orchestration_main_model',
    fallbackAgent: 'claude',
    fallbackModel: 'opus-high',
    effort: 'high'
  },
  build: {
    agentKey: 'orchestration_build_agent',
    modelKey: 'orchestration_build_model',
    fallbackAgent: DEFAULT_STAGE2_BUILD_AGENT,
    fallbackModel: DEFAULT_STAGE2_BUILD_MODEL,
    effort: 'high'
  },
  sub: {
    agentKey: 'orchestration_sub_agent',
    modelKey: 'orchestration_sub_model',
    fallbackAgent: 'claude',
    fallbackModel: 'sonnet-medium',
    effort: 'medium'
  }
} as const;

interface Recommendation {
  word: string;
  effort: EffortLevel;
}

const RECOMMENDED: Record<'claude' | 'agy', Record<Exclude<TierId, 'build'>, Recommendation>> = {
  claude: {
    dispatcher: { word: 'sonnet', effort: 'low' },
    main: { word: 'opus', effort: 'high' },
    sub: { word: 'sonnet', effort: 'medium' }
  },
  agy: {
    dispatcher: { word: 'helium', effort: 'medium' },
    main: { word: 'neon', effort: 'high' },
    sub: { word: 'helium', effort: 'high' }
  }
};

const SETUP_ERROR_SUFFIX = 'Open setup to fix it.';

/** Engine failures that the setup window can fix all end with the same sentence. */
export function needsSetup(errorText: string | null | undefined): boolean {
  return Boolean(errorText?.trim().endsWith(SETUP_ERROR_SUFFIX));
}

export function savedTierChoices(settings: AppSettings): TierChoices {
  const read = (tier: TierId): TierChoice => {
    const spec = TIERS[tier];
    return {
      agent: settings[spec.agentKey] || spec.fallbackAgent,
      model: settings[spec.modelKey] || spec.fallbackModel
    };
  };
  return { dispatcher: read('dispatcher'), main: read('main'), build: read('build'), sub: read('sub') };
}

export function tierSettingsPatch(tier: TierId, choice: TierChoice): Partial<AppSettings> {
  const spec = TIERS[tier];
  return { [spec.agentKey]: choice.agent, [spec.modelKey]: choice.model };
}

/** Ready engines, preferred first: Claude, then Gemini, then added agents as listed. */
export function readyEngines(engines: SetupEngine[]): SetupEngine[] {
  const rank = (engine: SetupEngine) => (engine.id === 'claude' ? 0 : engine.id === 'agy' ? 1 : 2);
  return engines.filter((e) => e.state === 'ready').sort((a, b) => rank(a) - rank(b));
}

function isReadyAgent(agent: string, engines: SetupEngine[]): boolean {
  return engines.some((e) => e.id === agent && e.state === 'ready');
}

function engineFamilies(engine: SetupEngine): ModelFamily[] {
  if (engine.id === 'claude' || engine.id === 'agy') {
    const group = {
      provider: engine.id,
      available: true,
      source: 'setup',
      current_model_id: engine.default_model || null,
      models: engine.models,
      error: null
    };
    const families = buildModelFamiliesForAgent(engine.id, {
      antigravity: group,
      claude_code: group,
      fetched_at: ''
    });
    // Model switching sends every Claude model to Claude Code, so Gemini's copies can't be picked.
    return engine.id === 'agy' ? families.filter((f) => !isClaudeModel(f)) : families;
  }
  const live = groupOptionsIntoFamilies(engine.models, engine.id);
  if (live.length > 0) return live;
  return groupOptionsIntoFamilies(
    [
      {
        id: engine.default_model || 'default',
        name: engine.default_model || `${engine.name} default model`,
        provider: engine.id
      }
    ],
    engine.id
  );
}

export function buildEngineFamilies(engines: SetupEngine[]): ModelFamily[] {
  return readyEngines(engines).flatMap(engineFamilies);
}

function neonOrchestratorFamily(modelId: string): ModelFamily {
  return {
    key: 'orchestrator-neon',
    label: 'Orchestrator (Neon)',
    agentId: 'agy',
    isDefault: false,
    variants: {},
    supportedEfforts: [],
    fallbackModelId: modelId
  };
}

export function tierOptions(engines: SetupEngine[]): Record<TierId, ModelFamily[]> {
  const ready = readyEngines(engines);
  const all = ready.flatMap(engineFamilies);
  const added = new Set(ready.filter((e) => !e.builtin).map((e) => e.id));
  const opus = ready.some((e) => e.id === 'claude') ? buildOpusOrchestratorFamily(all) : null;
  const neonModel = ready.find((e) => e.id === 'agy')?.orchestrator_model;
  return {
    dispatcher: all,
    main: all.filter((f) => isOrchestratorCapableFamily(f) || added.has(f.agentId ?? '')),
    build: [
      ...(opus ? [opus] : []),
      ...(neonModel ? [neonOrchestratorFamily(neonModel)] : []),
      ...all
    ],
    sub: all
  };
}

/** The model a ready engine starts with on its own, at the wanted effort where it has effort levels. */
export function defaultModelForEngine(engine: SetupEngine, effort: EffortLevel): string {
  if (!engine.builtin && engine.default_model) return engine.default_model;
  const families = engineFamilies(engine);
  const family =
    (engine.default_model ? findFamilyForModel(engine.default_model, families) : null) ??
    families.find((f) => f.isDefault) ??
    families[0];
  return family ? resolveModelForEffort(family, effort) : engine.default_model;
}

function recommendedModel(tier: TierId, engine: SetupEngine): string {
  const fallbackEffort = TIERS[tier].effort;
  if (engine.id !== 'claude' && engine.id !== 'agy') {
    return defaultModelForEngine(engine, fallbackEffort);
  }
  if (tier === 'build') {
    if (engine.id === 'agy') {
      return engine.orchestrator_model || defaultModelForEngine(engine, fallbackEffort);
    }
    const opus = buildOpusOrchestratorFamily(engineFamilies(engine));
    return opus
      ? resolveModelForEffort(opus, fallbackEffort)
      : defaultModelForEngine(engine, fallbackEffort);
  }
  const { word, effort } = RECOMMENDED[engine.id][tier];
  const pattern = new RegExp(`\\b${word}\\b`, 'i');
  const family = engineFamilies(engine).find((f) => pattern.test(`${f.label} ${f.fallbackModelId}`));
  return family ? resolveModelForEffort(family, effort) : defaultModelForEngine(engine, effort);
}

/** Recommended choices from the preferred ready engine, or null when none is ready. */
export function recommendedSelections(
  saved: TierChoices,
  engines: SetupEngine[]
): TierSelections | null {
  const engine = readyEngines(engines)[0];
  if (!engine) return null;
  const pick = (tier: TierId): TierSelection => {
    const model = recommendedModel(tier, engine);
    return {
      agent: engine.id,
      model,
      changed: saved[tier].agent !== engine.id || saved[tier].model !== model
    };
  };
  return { dispatcher: pick('dispatcher'), main: pick('main'), build: pick('build'), sub: pick('sub') };
}

/**
 * What the model step shows: a draft row while its engine stays ready, otherwise the saved choice if
 * it can run, otherwise the recommendation.
 */
export function initialSelections(
  saved: TierChoices,
  engines: SetupEngine[],
  draft: TierSelections | null = null
): TierSelections | null {
  const recommended = recommendedSelections(saved, engines);
  if (!recommended) return null;
  const pick = (tier: TierId): TierSelection => {
    if (draft && isReadyAgent(draft[tier].agent, engines)) return draft[tier];
    if (isReadyAgent(saved[tier].agent, engines)) return { ...saved[tier], changed: false };
    return recommended[tier];
  };
  return { dispatcher: pick('dispatcher'), main: pick('main'), build: pick('build'), sub: pick('sub') };
}

export type SetupLaunchAction = 'none' | 'complete' | 'open';

export function decideSetupLaunch(input: {
  completedAt: string;
  seenFlag: boolean;
  hasHistory: boolean;
  status: SetupStatus | null;
  saved: TierChoices;
}): SetupLaunchAction {
  if (input.completedAt) return 'none';
  const { status, saved } = input;
  const existingUser = input.seenFlag || input.hasHistory;
  if (!existingUser || !status?.ready) return 'open';
  const runnable = TIER_IDS.every((tier) => isReadyAgent(saved[tier].agent, status.engines));
  return runnable ? 'complete' : 'open';
}

export interface TierCatalog {
  options: Record<TierId, ModelFamily[]>;
  /**
   * Null until engine status has loaded: every agent counts as ready and an unmatched model shows the
   * first option.
   */
  engines: SetupEngine[] | null;
}

export function engineCatalog(engines: SetupEngine[]): TierCatalog {
  return { options: tierOptions(engines), engines };
}

export function providerCatalog(families: ModelFamily[]): TierCatalog {
  const opus = buildOpusOrchestratorFamily(families);
  return {
    options: {
      dispatcher: families,
      main: families.filter(isOrchestratorCapableFamily),
      build: [
        ...(opus ? [opus] : []),
        ...families,
        neonOrchestratorFamily(STAGE2_ORCHESTRATOR_NEON_MODEL)
      ],
      sub: families
    },
    engines: null
  };
}

export interface PickerOption {
  id: string;
  name: string;
  description?: string;
}

export interface TierPicker {
  options: PickerOption[];
  value: string;
  effortOptions: PickerOption[];
  effort: string;
  /** False when the saved engine can't run right now. */
  ready: boolean;
}

function familyId(family: ModelFamily): string {
  return `${family.agentId ?? 'agy'}:${family.key}`;
}

/** Stricter than findFamilyForModel, which would show a different version under a newer label. */
function findExactFamily(model: string, families: ModelFamily[]): ModelFamily | null {
  const family = findFamilyForModel(model, families);
  if (!family) return null;
  if (isOpusOrchestratorModel(model) !== (family.key === OPUS_ORCHESTRATOR_BASE)) return null;
  const listed =
    family.fallbackModelId === model || family.supportedEfforts.some((v) => v.modelId === model);
  const name = parseModelEffort(model).baseName;
  return listed || !/\d/.test(name) || name === family.label ? family : null;
}

function choiceFamily(tier: TierId, choice: TierChoice, catalog: TierCatalog): ModelFamily | null {
  const options = catalog.options[tier];
  if (!catalog.engines) {
    return findFamilyForModel(choice.model, options, choice.agent) ?? options[0] ?? null;
  }
  if (!isReadyAgent(choice.agent, catalog.engines)) return null;
  return findExactFamily(
    choice.model,
    options.filter((f) => f.agentId === choice.agent)
  );
}

export function buildTierPicker(tier: TierId, choice: TierChoice, catalog: TierCatalog): TierPicker {
  const { engines } = catalog;
  const ready = !engines || isReadyAgent(choice.agent, engines);
  const family = choiceFamily(tier, choice, catalog);
  const options: PickerOption[] = catalog.options[tier].map((f) => {
    const engine = engines?.find((e) => e.id === f.agentId);
    return {
      id: familyId(f),
      name: f.label,
      ...(engine && !engine.builtin ? { description: engine.name } : {})
    };
  });
  // Prefixed so an unmatched model can never collide with a listed family's id.
  const value = family ? familyId(family) : `saved:${choice.agent}:${choice.model}`;
  if (!family) {
    options.unshift({ id: value, name: formatTaskModelLabel(choice.model) || choice.model });
  }
  const effort = resolveEffortForModel(choice.model, family, TIERS[tier].effort);
  return {
    options,
    value,
    effortOptions:
      family && effort && family.supportedEfforts.length >= 2
        ? family.supportedEfforts.map((v) => ({ id: v.id, name: v.label }))
        : [],
    effort: effort?.id ?? '',
    ready
  };
}

/** The choice after picking a model, keeping the current effort. Null if the option isn't selectable. */
export function pickTierModel(
  tier: TierId,
  choice: TierChoice,
  optionId: string,
  catalog: TierCatalog
): TierChoice | null {
  const family = catalog.options[tier].find((f) => familyId(f) === optionId);
  if (!family) return null;
  const current = resolveEffortForModel(
    choice.model,
    choiceFamily(tier, choice, catalog),
    TIERS[tier].effort
  );
  const effort = current?.id ?? parseModelEffort(choice.model).effort ?? TIERS[tier].effort;
  return { agent: family.agentId ?? 'agy', model: resolveModelForEffort(family, effort) };
}

export function pickTierEffort(
  tier: TierId,
  choice: TierChoice,
  effortId: string,
  catalog: TierCatalog
): TierChoice | null {
  const family = choiceFamily(tier, choice, catalog);
  const variant = family?.supportedEfforts.find((v) => v.id === effortId);
  return family && variant ? { agent: family.agentId ?? 'agy', model: variant.modelId } : null;
}

export function excludeAgentFromCatalog(catalog: TierCatalog, agentId: string): TierCatalog {
  const keep = (tier: TierId) => catalog.options[tier].filter((f) => (f.agentId ?? 'agy') !== agentId);
  return {
    options: { dispatcher: keep('dispatcher'), main: keep('main'), build: keep('build'), sub: keep('sub') },
    engines: catalog.engines?.filter((engine) => engine.id !== agentId) ?? null
  };
}

export function fallbackTierChoices(
  profile: TierFallbackProfile | undefined,
  defaults: TierChoices | null,
  engines: SetupEngine[] | null = null
): TierChoices | null {
  if (!defaults) return null;
  const pick = (tier: TierId): TierChoice => {
    const override = profile?.[tier];
    if (!override || (engines && !isReadyAgent(override.agent, engines))) return defaults[tier];
    return override;
  };
  return { dispatcher: pick('dispatcher'), main: pick('main'), build: pick('build'), sub: pick('sub') };
}
