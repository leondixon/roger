import { agentForModel, encodeBuildTeam, parseBuildTeam } from './buildTeam';
import {
  buildModelFamiliesForAgent,
  DEFAULT_STAGE2_BUILD_AGENT,
  DEFAULT_STAGE2_BUILD_MODEL,
  findFamilyForModel,
  formatTaskModelLabel,
  groupOptionsIntoFamilies,
  isClaudeModel,
  isOrchestratorCapableFamily,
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
export type BuildWritersMap = Record<string, string>;

export interface TierSelection extends TierChoice {
  /** Roger replaced the saved choice for this tier. */
  changed: boolean;
}

export type TierSelections = Record<TierId, TierSelection>;

export const TIER_IDS: TierId[] = ['dispatcher', 'main', 'build', 'sub', 'chat', 'modeling_3d'];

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
  },
  chat: {
    agentKey: 'orchestration_chat_agent',
    modelKey: 'orchestration_chat_model',
    fallbackAgent: 'agy',
    fallbackModel: 'gemini-4-helium-high',
    effort: 'high'
  },
  modeling_3d: {
    agentKey: 'orchestration_modeling_3d_agent',
    modelKey: 'orchestration_modeling_3d_model',
    fallbackAgent: 'claude',
    fallbackModel: 'opus-medium',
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
    sub: { word: 'sonnet', effort: 'medium' },
    chat: { word: 'sonnet', effort: 'medium' },
    modeling_3d: { word: 'opus', effort: 'medium' }
  },
  agy: {
    dispatcher: { word: 'helium', effort: 'medium' },
    main: { word: 'neon', effort: 'high' },
    sub: { word: 'helium', effort: 'high' },
    chat: { word: 'helium', effort: 'high' },
    modeling_3d: { word: 'neon', effort: 'high' }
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
  return {
    dispatcher: read('dispatcher'),
    main: read('main'),
    build: read('build'),
    sub: read('sub'),
    chat: read('chat'),
    modeling_3d: read('modeling_3d')
  };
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

export function missingAgent(
  tier: TierId,
  choice: TierChoice,
  engines: SetupEngine[]
): string | null {
  const writer = tier === 'build' ? parseBuildTeam(choice.model)?.writer : undefined;
  const needed = [choice.agent, ...(writer ? [agentForModel(writer)] : [])];
  return needed.find((agent) => !isReadyAgent(agent, engines)) ?? null;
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

const NEON_FAMILY_KEY = 'orchestrator-neon';

function neonOrchestratorFamily(modelId: string): ModelFamily {
  return {
    key: NEON_FAMILY_KEY,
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
  const neonModel = ready.find((e) => e.id === 'agy')?.orchestrator_model;
  return {
    dispatcher: all,
    main: all.filter((f) => isOrchestratorCapableFamily(f) || added.has(f.agentId ?? '')),
    build: [...(neonModel ? [neonOrchestratorFamily(neonModel)] : []), ...all],
    sub: all,
    chat: all,
    modeling_3d: all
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

export function recommendedModel(tier: TierId, engine: SetupEngine): string {
  const fallbackEffort = TIERS[tier].effort;
  if (engine.id !== 'claude' && engine.id !== 'agy') {
    return defaultModelForEngine(engine, fallbackEffort);
  }
  if (tier === 'build') {
    if (engine.id === 'agy') {
      return engine.orchestrator_model || defaultModelForEngine(engine, fallbackEffort);
    }
    const opus = engineFamilies(engine).find((f) => /\bopus\b/i.test(f.label));
    if (!opus) return defaultModelForEngine(engine, fallbackEffort);
    const effort = parseModelEffort(resolveModelForEffort(opus, fallbackEffort)).effort;
    return encodeBuildTeam(`opus-${effort ?? fallbackEffort}`, 'sonnet-high');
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
  const ready = readyEngines(engines);
  const preferred = ready[0];
  if (!preferred) return null;
  const writingEngine = ready.find((e) => e.id === 'agy') ?? preferred;
  const pick = (tier: TierId): TierSelection => {
    const engine = tier === 'chat' ? writingEngine : preferred;
    const model = recommendedModel(tier, engine);
    return {
      agent: engine.id,
      model,
      changed: saved[tier].agent !== engine.id || saved[tier].model !== model
    };
  };
  return {
    dispatcher: pick('dispatcher'),
    main: pick('main'),
    build: pick('build'),
    sub: pick('sub'),
    chat: pick('chat'),
    modeling_3d: pick('modeling_3d')
  };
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
    if (draft && !missingAgent(tier, draft[tier], engines)) return draft[tier];
    if (!missingAgent(tier, saved[tier], engines)) return { ...saved[tier], changed: false };
    return recommended[tier];
  };
  return {
    dispatcher: pick('dispatcher'),
    main: pick('main'),
    build: pick('build'),
    sub: pick('sub'),
    chat: pick('chat'),
    modeling_3d: pick('modeling_3d')
  };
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
  const runnable = TIER_IDS.every((tier) => !missingAgent(tier, saved[tier], status.engines));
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
  return {
    options: {
      dispatcher: families,
      main: families.filter(isOrchestratorCapableFamily),
      build: [...families, neonOrchestratorFamily(STAGE2_ORCHESTRATOR_NEON_MODEL)],
      sub: families,
      chat: families,
      modeling_3d: families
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
  disabled?: boolean;
}

function familyId(family: ModelFamily): string {
  return `${family.agentId ?? 'agy'}:${family.key}`;
}

/** Stricter than findFamilyForModel, which would show a different version under a newer label. */
function findExactFamily(model: string, families: ModelFamily[]): ModelFamily | null {
  const family = findFamilyForModel(model, families);
  if (!family) return null;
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

function leadChoice(tier: TierId, choice: TierChoice): TierChoice {
  const team = tier === 'build' ? parseBuildTeam(choice.model) : null;
  return team ? { agent: choice.agent, model: team.lead } : choice;
}

function withWriter(lead: TierChoice, writer: string | undefined): TierChoice {
  return writer ? { agent: lead.agent, model: encodeBuildTeam(lead.model, writer) } : lead;
}

export function buildTierPicker(tier: TierId, choice: TierChoice, catalog: TierCatalog): TierPicker {
  const { engines } = catalog;
  const ready = !engines || !missingAgent(tier, choice, engines);
  const lead = leadChoice(tier, choice);
  const family = choiceFamily(tier, lead, catalog);
  const options: PickerOption[] = catalog.options[tier].map((f) => {
    const engine = engines?.find((e) => e.id === f.agentId);
    return {
      id: familyId(f),
      name: f.label,
      ...(engine && !engine.builtin ? { description: engine.name } : {})
    };
  });
  // Prefixed so an unmatched model can never collide with a listed family's id.
  const value = family ? familyId(family) : `saved:${lead.agent}:${lead.model}`;
  if (!family) {
    options.unshift({ id: value, name: formatTaskModelLabel(lead.model) || lead.model });
  }
  const effort = resolveEffortForModel(lead.model, family, TIERS[tier].effort);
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
  catalog: TierCatalog,
  remembered?: BuildWritersMap
): TierChoice | null {
  const family = catalog.options[tier].find((f) => familyId(f) === optionId);
  if (!family) return null;
  const lead = leadChoice(tier, choice);
  const previous = choiceFamily(tier, lead, catalog);
  const current = resolveEffortForModel(lead.model, previous, TIERS[tier].effort);
  const effort = current?.id ?? parseModelEffort(lead.model).effort ?? TIERS[tier].effort;
  const next = { agent: family.agentId ?? 'agy', model: resolveModelForEffort(family, effort) };
  if (tier !== 'build' || !builtinEngine(next.agent)) return next;

  const nextKey = buildLeadKey(next);
  const sameLead = buildLeadKey(choice) === nextKey;
  if (family.key === NEON_FAMILY_KEY) {
    const saved = !sameLead && nextKey ? remembered?.[nextKey] : undefined;
    if (saved === NO_WRITER) return { agent: 'agy', model: neonLeadModel(catalog) };
    if (saved && saved !== BUILTIN_WRITER && isWriterUsable(saved, catalog)) {
      return withWriter({ agent: 'agy', model: neonLeadModel(catalog) }, saved);
    }
    return next;
  }

  const writer = parseBuildTeam(choice.model)?.writer;
  const sameFamily = previous !== null && familyId(previous) === familyId(family);
  if (sameFamily) return withWriter(next, writer);

  const saved = !sameLead && nextKey ? remembered?.[nextKey] : undefined;
  if (saved === NO_WRITER) return next;
  if (saved && saved !== BUILTIN_WRITER && isWriterUsable(saved, catalog)) {
    return withWriter(next, saved);
  }
  const sameEngine = builtinEngine(choice.agent) === builtinEngine(next.agent);
  return withWriter(
    next,
    writer && sameEngine ? writer : suggestedWriter(family, catalog)
  );
}

export function pickTierEffort(
  tier: TierId,
  choice: TierChoice,
  effortId: string,
  catalog: TierCatalog
): TierChoice | null {
  const family = choiceFamily(tier, leadChoice(tier, choice), catalog);
  const variant = family?.supportedEfforts.find((v) => v.id === effortId);
  if (!family || !variant) return null;
  return withWriter(
    { agent: family.agentId ?? 'agy', model: variant.modelId },
    tier === 'build' ? parseBuildTeam(choice.model)?.writer : undefined
  );
}

const NO_WRITER = 'none';
const BUILTIN_WRITER = 'built-in';
const WRITER_EFFORT: EffortLevel = 'high';
const LEAD_TIERS = ['fable', 'opus', 'sonnet', 'haiku', 'carbon', 'neon', 'helium', 'hydrogen'] as const;

// why: Added agents can neither lead a team nor write for one.
function builtinEngine(agent: string | undefined): 'claude' | 'agy' | null {
  if (agent === 'claude' || agent === 'claude-cli') return 'claude';
  return agent === undefined || agent === 'agy' ? 'agy' : null;
}

function isBuiltinNeonChoice(choice: TierChoice, catalog?: TierCatalog): boolean {
  return (
    choice.model.trim().toLowerCase() === STAGE2_ORCHESTRATOR_NEON_MODEL ||
    (catalog ? choiceFamily('build', choice, catalog)?.key === NEON_FAMILY_KEY : false)
  );
}

function neonOrchestratorModel(catalog: TierCatalog): string | null {
  return catalog.options.build.find((f) => f.key === NEON_FAMILY_KEY)?.fallbackModelId ?? null;
}

function neonLeadModel(catalog: TierCatalog): string {
  const family = writerFamilies(catalog).find(
    (f) => builtinEngine(f.agentId) === 'agy' && /\bneon\b/i.test(`${f.label} ${f.fallbackModelId}`)
  );
  return family ? resolveModelForEffort(family, TIERS.build.effort) : 'neon';
}

export function buildLeadKey(choice: TierChoice): string | null {
  const engine = builtinEngine(choice.agent);
  if (!engine) return null;
  if (isBuiltinNeonChoice(choice)) return 'agy:neon';
  const lead = leadChoice('build', choice).model;
  const lower = lead.toLowerCase();
  const tier = LEAD_TIERS.find((t) => new RegExp(`(^|[^a-z])${t}([^a-z]|$)`).test(lower));
  if (tier) return `${engine}:${tier}`;
  const slug = parseModelEffort(lead)
    .baseName.toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '');
  return `${engine}:${slug || lower}`;
}

export function rememberBuildWriter(
  choice: TierChoice,
  remembered: BuildWritersMap = {},
  catalog?: TierCatalog
): BuildWritersMap {
  const key = buildLeadKey(choice);
  if (!key) return remembered;
  const value = isBuiltinNeonChoice(choice, catalog)
    ? BUILTIN_WRITER
    : (parseBuildTeam(choice.model)?.writer ?? NO_WRITER);
  if (remembered[key] === value) return remembered;
  return { ...remembered, [key]: value };
}

function isWriterUsable(writer: string, catalog: TierCatalog): boolean {
  const agent = agentForModel(writer);
  const listed = writerFamilies(catalog).some((f) => builtinEngine(f.agentId) === agent);
  return listed && (!catalog.engines || isReadyAgent(agent, catalog.engines));
}

function writerFamilies(catalog: TierCatalog): ModelFamily[] {
  return catalog.options.build.filter(
    (f) => builtinEngine(f.agentId) && f.key !== NEON_FAMILY_KEY
  );
}

function writerFamily(writer: string, catalog: TierCatalog): ModelFamily | null {
  const families = writerFamilies(catalog).filter(
    (f) => builtinEngine(f.agentId) === agentForModel(writer)
  );
  return catalog.engines
    ? findExactFamily(writer, families)
    : findFamilyForModel(writer, families);
}

function suggestedWriter(lead: ModelFamily, catalog: TierCatalog): string | undefined {
  const named = (family: ModelFamily, words: string) =>
    new RegExp(`\\b(${words})\\b`, 'i').test(`${family.label} ${family.fallbackModelId}`);
  const word = named(lead, 'opus|fable') ? 'sonnet' : named(lead, 'neon|carbon') ? 'helium' : null;
  if (!word) return undefined;
  const match = writerFamilies(catalog).find(
    (f) => builtinEngine(f.agentId) === builtinEngine(lead.agentId) && named(f, word)
  );
  return match && resolveModelForEffort(match, WRITER_EFFORT);
}

export function buildWriterPicker(choice: TierChoice, catalog: TierCatalog): TierPicker | null {
  const leadEngine = builtinEngine(choice.agent);
  if (!leadEngine) return null;
  const { engines } = catalog;
  const builtinPair = isBuiltinNeonChoice(choice, catalog);
  const families = writerFamilies(catalog);
  const hasBuiltinNeon =
    builtinPair || (buildLeadKey(choice) === 'agy:neon' && Boolean(neonOrchestratorModel(catalog)));
  const options: PickerOption[] = [
    ...families
      .filter((f) => builtinEngine(f.agentId) === leadEngine)
      .map((f) => ({ id: familyId(f), name: f.label })),
    ...families
      .filter((f) => builtinEngine(f.agentId) !== leadEngine)
      .map((f) => ({ id: familyId(f), name: f.label, description: 'Runs in its own thread' })),
    ...(hasBuiltinNeon
      ? [
          {
            id: BUILTIN_WRITER,
            name: 'Helium (built in)',
            description: "Antigravity's built-in orchestrator"
          }
        ]
      : []),
    { id: NO_WRITER, name: 'None, lead writes it' }
  ];
  if (builtinPair) {
    return {
      options,
      value: BUILTIN_WRITER,
      effortOptions: [],
      effort: '',
      ready: !engines || isReadyAgent('agy', engines)
    };
  }
  const writer = parseBuildTeam(choice.model)?.writer;
  if (!writer) return { options, value: NO_WRITER, effortOptions: [], effort: '', ready: true };

  const family = writerFamily(writer, catalog);
  const value = family ? familyId(family) : `saved:${agentForModel(writer)}:${writer}`;
  if (!family) options.unshift({ id: value, name: formatTaskModelLabel(writer) || writer });
  const effort = resolveEffortForModel(writer, family, WRITER_EFFORT);
  return {
    options,
    value,
    effortOptions:
      family && effort ? family.supportedEfforts.map((v) => ({ id: v.id, name: v.label })) : [],
    effort: effort?.id ?? '',
    ready: !engines || isReadyAgent(agentForModel(writer), engines)
  };
}

export function pickWriterModel(
  choice: TierChoice,
  optionId: string,
  catalog: TierCatalog
): TierChoice | null {
  if (optionId === BUILTIN_WRITER) {
    const builtinModel =
      neonOrchestratorModel(catalog) ??
      (isBuiltinNeonChoice(choice, catalog) ? choice.model : null);
    return builtinModel ? { agent: 'agy', model: builtinModel } : null;
  }
  const lead = isBuiltinNeonChoice(choice, catalog)
    ? { agent: 'agy', model: neonLeadModel(catalog) }
    : leadChoice('build', choice);
  if (optionId === NO_WRITER) return lead;
  const family = writerFamilies(catalog).find((f) => familyId(f) === optionId);
  if (!family) return null;
  const writer = parseBuildTeam(choice.model)?.writer;
  const effort =
    writer &&
    (resolveEffortForModel(writer, writerFamily(writer, catalog), WRITER_EFFORT)?.id ??
      parseModelEffort(writer).effort);
  return withWriter(lead, resolveModelForEffort(family, effort || WRITER_EFFORT));
}

export function pickWriterEffort(
  choice: TierChoice,
  effortId: string,
  catalog: TierCatalog
): TierChoice | null {
  const writer = parseBuildTeam(choice.model)?.writer;
  const family = writer ? writerFamily(writer, catalog) : null;
  const variant = family?.supportedEfforts.find((v) => v.id === effortId);
  return variant ? withWriter(leadChoice('build', choice), variant.modelId) : null;
}

export function excludeAgentFromCatalog(catalog: TierCatalog, agentId: string): TierCatalog {
  const keep = (tier: TierId) => catalog.options[tier].filter((f) => (f.agentId ?? 'agy') !== agentId);
  return {
    options: {
      dispatcher: keep('dispatcher'),
      main: keep('main'),
      build: keep('build'),
      sub: keep('sub'),
      chat: keep('chat'),
      modeling_3d: keep('modeling_3d')
    },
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
    if (!override || (engines && missingAgent(tier, override, engines))) return defaults[tier];
    return override;
  };
  return {
    dispatcher: pick('dispatcher'),
    main: pick('main'),
    build: pick('build'),
    sub: pick('sub'),
    chat: pick('chat'),
    modeling_3d: pick('modeling_3d')
  };
}
