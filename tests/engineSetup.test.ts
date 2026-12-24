import { describe, expect, test } from 'bun:test';
import {
  buildEngineFamilies,
  buildTierPicker,
  decideSetupLaunch,
  defaultModelForEngine,
  engineCatalog,
  excludeAgentFromCatalog,
  fallbackTierChoices,
  initialSelections,
  needsSetup,
  pickTierEffort,
  pickTierModel,
  recommendedSelections,
  tierOptions,
  type TierChoices,
  type TierSelections
} from '../src/lib/engineSetup';
import type { SetupEngine, SetupStatus } from '../src/lib/types';

function engine(id: string, overrides: Partial<SetupEngine> = {}): SetupEngine {
  return {
    id,
    name: id,
    builtin: id === 'claude' || id === 'agy',
    state: 'ready',
    detail: '',
    version: null,
    action_tool_id: null,
    install: null,
    can_sign_in: false,
    installing: false,
    last_error: null,
    models: [],
    default_model: '',
    orchestrator_model: null,
    ...overrides
  };
}

function models(provider: string, ids: [string, string][]) {
  return ids.map(([id, name]) => ({ id, name, provider }));
}

const claude = engine('claude', {
  name: 'Claude Code',
  default_model: 'sonnet',
  models: models('claude', [
    ['opus', 'Claude Opus 5.6'],
    ['sonnet', 'Claude Sonnet 5.6'],
    ['haiku', 'Claude Haiku 5.5']
  ])
});

const agy = engine('agy', {
  name: 'Gemini',
  default_model: 'gemini-neon-high',
  orchestrator_model: 'gemini-pro-orchestrator-neon',
  models: models('antigravity', [
    ['gemini-neon-high', 'Gemini 4 Neon (High)'],
    ['gemini-neon-low', 'Gemini 4 Neon (Low)'],
    ['gemini-helium-medium', 'Gemini 4 Helium (Medium)'],
    ['gemini-helium-high', 'Gemini 4 Helium (High)'],
    ['claude-sonnet-5-6-high', 'Claude Sonnet 5.6 (High)'],
    ['gemini-pro-orchestrator-neon', 'Orchestrator (Neon)']
  ])
});

const codex = engine('codex', { name: 'Codex', default_model: 'gpt-5-codex' });

const claudeDefaults: TierChoices = {
  dispatcher: { agent: 'claude', model: 'sonnet-low' },
  main: { agent: 'claude', model: 'opus-high' },
  build: { agent: 'claude', model: 'opus-orchestrator-high' },
  sub: { agent: 'claude', model: 'sonnet-medium' },
  chat: { agent: 'claude', model: 'sonnet-medium' },
  modeling_3d: { agent: 'claude', model: 'opus-medium' }
};

function summary(selections: TierSelections | null) {
  if (!selections) return null;
  return Object.fromEntries(
    Object.entries(selections).map(([tier, s]) => [tier, `${s.agent}:${s.model}`])
  );
}

function changedTiers(selections: TierSelections | null): string[] {
  return Object.entries(selections ?? {})
    .filter(([, s]) => s.changed)
    .map(([tier]) => tier);
}

const labels = (engines: SetupEngine[]) => buildEngineFamilies(engines).map((f) => f.label);

describe('engine setup recommendations', () => {
  test('Given Claude only, then its six tiers are recommended', () => {
    const engines = [claude, engine('agy', { state: 'not_installed' })];
    expect(summary(recommendedSelections(claudeDefaults, engines))).toEqual({
      dispatcher: 'claude:sonnet-low',
      main: 'claude:opus-high',
      build: 'claude:opus-orchestrator-high',
      sub: 'claude:sonnet-medium',
      chat: 'claude:sonnet-medium',
      modeling_3d: 'claude:opus-medium'
    });
    expect(labels(engines)).toEqual(['Claude Opus 5.6', 'Claude Sonnet 5.6', 'Claude Haiku 5.5']);
  });

  test('Given Gemini only, then live Gemini ids are used and its Claude models are left out', () => {
    const engines = [engine('claude', { state: 'needs_sign_in' }), agy];
    expect(summary(recommendedSelections(claudeDefaults, engines))).toEqual({
      dispatcher: 'agy:gemini-helium-medium',
      main: 'agy:gemini-neon-high',
      build: 'agy:gemini-pro-orchestrator-neon',
      sub: 'agy:gemini-helium-high',
      chat: 'agy:gemini-helium-high',
      modeling_3d: 'agy:gemini-neon-high'
    });
    expect(labels(engines)).toEqual(['Gemini 4 Neon', 'Gemini 4 Helium']);
    expect(tierOptions(engines).build[0].label).toBe('Orchestrator (Neon)');
  });

  test('Given both, then Claude leads, Gemini takes Chat and Build offers every model plus Orchestrator (Neon)', () => {
    const engines = [agy, claude];
    expect(recommendedSelections(claudeDefaults, engines)?.main.agent).toBe('claude');
    expect(recommendedSelections(claudeDefaults, engines)?.chat.agent).toBe('agy');
    expect(
      tierOptions(engines)
        .build.slice(0, 2)
        .map((f) => f.label)
    ).toEqual(['Orchestrator (Neon)', 'Claude Opus 5.6']);
  });

  test('Given neither, then there is nothing to select', () => {
    const engines = [engine('claude', { state: 'not_installed' })];
    expect(recommendedSelections(claudeDefaults, engines)).toBeNull();
    expect(initialSelections(claudeDefaults, engines)).toBeNull();
    expect(buildEngineFamilies(engines)).toEqual([]);
  });

  test('Given only an added agent, then its default model fills every tier', () => {
    const engines = [engine('claude', { state: 'not_installed' }), codex];
    expect(summary(recommendedSelections(claudeDefaults, engines))).toEqual({
      dispatcher: 'codex:gpt-5-codex',
      main: 'codex:gpt-5-codex',
      build: 'codex:gpt-5-codex',
      sub: 'codex:gpt-5-codex',
      chat: 'codex:gpt-5-codex',
      modeling_3d: 'codex:gpt-5-codex'
    });
    expect(tierOptions(engines).main).toHaveLength(1);
  });

  test('Given an added agent with live models, then all of them can lead planning', () => {
    const live = engine('codex', {
      models: models('codex', [
        ['gpt-mini', 'GPT Mini'],
        ['gpt-max', 'GPT Max']
      ])
    });
    expect(tierOptions([live]).main.map((f) => f.label)).toEqual(['GPT Mini', 'GPT Max']);
  });

  test('Given a missing effort level, then the nearest one is used', () => {
    const lowOnly = engine('agy', {
      models: models('antigravity', [
        ['gemini-helium-low', 'Gemini 4 Helium (Low)'],
        ['gemini-neon-medium', 'Gemini 4 Neon (Medium)']
      ])
    });
    expect(summary(recommendedSelections(claudeDefaults, [lowOnly]))).toMatchObject({
      dispatcher: 'agy:gemini-helium-low',
      main: 'agy:gemini-neon-medium'
    });
  });

  test("Given a missing model, then the engine's default is used", () => {
    const noOpus = engine('claude', {
      default_model: 'haiku',
      models: models('claude', [['haiku', 'Claude Haiku 5.5']])
    });
    expect(recommendedSelections(claudeDefaults, [noOpus])?.main.model).toBe('haiku-high');
    expect(recommendedSelections(claudeDefaults, [noOpus])?.build.model).toBe('haiku-high');
    expect(defaultModelForEngine(codex, 'high')).toBe('gpt-5-codex');
  });
});

describe('engine setup initial selection', () => {
  test('Given runnable saved choices, then they are kept exactly, listed or not', () => {
    const saved: TierChoices = {
      ...claudeDefaults,
      main: { agent: 'claude', model: 'claude-opus-4-1' }
    };
    const selections = initialSelections(saved, [claude, agy]);
    expect(selections?.main).toEqual({ agent: 'claude', model: 'claude-opus-4-1', changed: false });
    expect(changedTiers(selections)).toEqual([]);
  });

  test('Given some saved engines cannot run, then only those rows change', () => {
    const saved: TierChoices = {
      ...claudeDefaults,
      sub: { agent: 'codex', model: 'gpt-5-codex' }
    };
    const selections = initialSelections(saved, [engine('claude', { state: 'error' }), agy, codex]);
    expect(changedTiers(selections)).toEqual(['dispatcher', 'main', 'build', 'chat', 'modeling_3d']);
    expect(selections?.sub).toEqual({ agent: 'codex', model: 'gpt-5-codex', changed: false });
  });

  test('Given a draft, then rows survive until their engine stops being ready', () => {
    const draft = recommendedSelections(claudeDefaults, [agy]);
    expect(summary(initialSelections(claudeDefaults, [claude, agy], draft))).toEqual(summary(draft));
    const dropped = initialSelections(
      claudeDefaults,
      [claude, engine('agy', { state: 'needs_sign_in' })],
      draft
    );
    expect(dropped?.main).toEqual({ agent: 'claude', model: 'opus-high', changed: false });
  });
});

describe('engine setup launch', () => {
  const status = (ready: boolean, engines = [claude]): SetupStatus => ({
    ready,
    homebrew: true,
    tools: [],
    engines
  });
  const base = {
    completedAt: '',
    seenFlag: false,
    hasHistory: false,
    status: status(true),
    saved: claudeDefaults
  };

  test('Given setup was completed, then nothing happens', () => {
    expect(
      decideSetupLaunch({ ...base, completedAt: '2026-01-01T00:00:00Z', status: null })
    ).toBe('none');
  });

  test('Given a new user, then setup opens even when everything runs', () => {
    expect(decideSetupLaunch(base)).toBe('open');
  });

  test('Given an existing user whose tiers can run, then setup is marked complete', () => {
    expect(decideSetupLaunch({ ...base, seenFlag: true })).toBe('complete');
    expect(decideSetupLaunch({ ...base, hasHistory: true })).toBe('complete');
  });

  test('Given an existing user who cannot run a tier, then setup opens', () => {
    const existing = { ...base, hasHistory: true };
    expect(decideSetupLaunch({ ...existing, status: status(false) })).toBe('open');
    expect(decideSetupLaunch({ ...existing, status: status(true, [agy]) })).toBe('open');
    expect(decideSetupLaunch({ ...existing, status: null })).toBe('open');
  });
});

describe('engine setup pickers', () => {
  test('Given a saved engine that cannot run, then the saved model stays selected', () => {
    const catalog = engineCatalog([claude, engine('agy', { state: 'needs_sign_in' })]);
    const picker = buildTierPicker('sub', { agent: 'agy', model: 'gemini-helium-high' }, catalog);
    expect(picker.ready).toBe(false);
    expect(picker.value).toBe('saved:agy:gemini-helium-high');
    expect(picker.options[0]).toEqual({ id: picker.value, name: 'Gemini Helium (High)' });
    expect(picker.effortOptions).toEqual([]);
  });

  test('Given a model that is not listed, then it is its own option', () => {
    const picker = buildTierPicker(
      'main',
      { agent: 'claude', model: 'claude-opus-4-1' },
      engineCatalog([claude])
    );
    expect(picker.ready).toBe(true);
    expect(picker.value).toBe('saved:claude:claude-opus-4-1');
  });

  test('Given an unmatched model that reads like a family id, then option ids stay unique', () => {
    const picker = buildTierPicker(
      'main',
      { agent: 'agy', model: 'gemini-4-neon' },
      engineCatalog([agy])
    );
    const ids = picker.options.map((o) => o.id);
    expect(new Set(ids).size).toBe(ids.length);
  });

  test('Given a new model or effort, then the agent and model follow', () => {
    const catalog = engineCatalog([claude, agy]);
    const choice = { agent: 'claude', model: 'sonnet-low' };
    expect(buildTierPicker('dispatcher', choice, catalog).effort).toBe('low');
    expect(pickTierModel('dispatcher', choice, 'agy:gemini-4-neon', catalog)).toEqual({
      agent: 'agy',
      model: 'gemini-neon-low'
    });
    expect(pickTierEffort('dispatcher', choice, 'high', catalog)).toEqual({
      agent: 'claude',
      model: 'sonnet-high'
    });
  });
});

describe('engine setup fallback profiles', () => {
  const defaults: TierChoices = {
    dispatcher: { agent: 'agy', model: 'gemini-helium-medium' },
    main: { agent: 'agy', model: 'gemini-neon-high' },
    build: { agent: 'agy', model: 'gemini-pro-orchestrator-neon' },
    sub: { agent: 'agy', model: 'gemini-helium-high' },
    chat: { agent: 'agy', model: 'gemini-helium-high' },
    modeling_3d: { agent: 'agy', model: 'gemini-neon-high' }
  };

  test("Given a limited agent, then none of its models or engine remain", () => {
    const catalog = excludeAgentFromCatalog(engineCatalog([claude, agy]), 'claude');
    expect(catalog.engines?.map((e) => e.id)).toEqual(['agy']);
    for (const options of Object.values(catalog.options)) {
      expect(options.length).toBeGreaterThan(0);
      expect(options.every((f) => f.agentId === 'agy')).toBe(true);
    }
  });

  test('Given no overrides, then every tier follows the smart default', () => {
    expect(fallbackTierChoices({}, defaults)).toEqual(defaults);
  });

  test('Given an override, then only that tier differs', () => {
    const main = { agent: 'codex', model: 'gpt-5-codex' };
    expect(fallbackTierChoices({ main, sub: null }, defaults, [agy, codex])).toEqual({
      ...defaults,
      main
    });
  });

  test('Given an override whose engine is not ready, then the default runs', () => {
    const profile = { main: { agent: 'codex', model: 'gpt-5-codex' } };
    const engines = [agy, engine('codex', { state: 'needs_sign_in' })];
    expect(fallbackTierChoices(profile, defaults, engines)).toEqual(defaults);
  });

  test('Given an override team whose writer is not ready, then the default runs', () => {
    const profile = {
      build: { agent: 'agy', model: 'orchestrator:gemini-4-neon-high+haiku-low' }
    };
    expect(fallbackTierChoices(profile, defaults, [agy])).toEqual(defaults);
  });

  test('Given no other engine is ready, then there are no choices', () => {
    expect(fallbackTierChoices({}, null)).toBeNull();
  });
});

describe('needsSetup', () => {
  test('Given an engine failure, then only setup errors match', () => {
    expect(needsSetup('Gemini is signed out. Open setup to fix it.')).toBe(true);
    expect(needsSetup('The model is overloaded.')).toBe(false);
    expect(needsSetup(null)).toBe(false);
  });
});
