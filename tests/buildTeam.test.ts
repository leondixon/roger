import { describe, expect, test } from 'bun:test';
import { describeBuild } from '../src/lib/buildCopy';
import { agentForModel, encodeBuildTeam, parseBuildTeam } from '../src/lib/buildTeam';
import {
  buildLeadKey,
  buildTierPicker,
  buildWriterPicker,
  decideSetupLaunch,
  engineCatalog,
  excludeAgentFromCatalog,
  initialSelections,
  missingAgent,
  pickTierEffort,
  pickTierModel,
  pickWriterEffort,
  pickWriterModel,
  providerCatalog,
  rememberBuildWriter,
  type BuildWritersMap,
  type TierChoice,
  type TierChoices
} from '../src/lib/engineSetup';
import {
  buildUnifiedModelFamilies,
  formatCompactTaskModelLabel,
  formatTaskModelLabel
} from '../src/lib/models';
import { canOfferOrchestratorNeonToggle } from '../src/lib/orchestratorPlanCard';
import {
  inferTaskRoutingTier,
  resolveConfiguredTierOptions
} from '../src/lib/orchestratorRoutingFeedback';
import type { SetupEngine } from '../src/lib/types';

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
  default_model: 'sonnet',
  models: models('claude', [
    ['opus', 'Claude Opus 5.6'],
    ['sonnet', 'Claude Sonnet 5.6'],
    ['haiku', 'Claude Haiku 5.5']
  ])
});

const agy = engine('agy', {
  default_model: 'gemini-neon-high',
  orchestrator_model: 'gemini-pro-orchestrator-neon',
  models: models('antigravity', [
    ['gemini-neon-high', 'Gemini 4 Neon (High)'],
    ['gemini-neon-low', 'Gemini 4 Neon (Low)'],
    ['gemini-carbon-high', 'Gemini 4 Carbon (High)'],
    ['gemini-helium-low', 'Gemini 4 Helium (Low)'],
    ['gemini-helium-high', 'Gemini 4 Helium (High)']
  ])
});

const codex = engine('codex', { name: 'Codex', default_model: 'gpt-5-codex' });
const signedOutAgy = engine('agy', { state: 'needs_sign_in' });

const catalog = engineCatalog([claude, agy, codex]);
const neonTeam = 'orchestrator:gemini-neon-high+gemini-helium-high';
const mixedTeam = 'orchestrator:gemini-neon-high+sonnet-high';
const opusPick = { agent: 'claude', model: 'opus-orchestrator-high' };

const build = (agent: string, model: string): TierChoice => ({ agent, model });

function optionId(choice: TierChoice, name: string, role: 'lead' | 'writer' = 'lead'): string {
  const picker =
    role === 'lead'
      ? buildTierPicker('build', choice, catalog)
      : buildWriterPicker(choice, catalog)!;
  return picker.options.find((o) => o.name === name)!.id;
}

const pickLead = (choice: TierChoice, name: string) =>
  pickTierModel('build', choice, optionId(choice, name), catalog)!;

const pickWriter = (choice: TierChoice, name: string) =>
  pickWriterModel(choice, optionId(choice, name, 'writer'), catalog)!;

describe('build team ids', () => {
  test('parses teams, including the Orchestrator (Opus) ids saved before teams', () => {
    expect(parseBuildTeam(' Orchestrator:gemini-neon-high + gemini-helium-high ')).toEqual({
      lead: 'gemini-neon-high',
      writer: 'gemini-helium-high'
    });
    expect(parseBuildTeam('opus-orchestrator')).toEqual({
      lead: 'opus-high',
      writer: 'sonnet-high'
    });
    expect(parseBuildTeam('opus-orchestrator-max')).toEqual({
      lead: 'opus-max',
      writer: 'sonnet-high'
    });
    for (const id of [
      'opus-high',
      'gemini-pro-orchestrator-neon',
      'orchestrator:+sonnet-high',
      'orchestrator:opus-high+',
      'orchestrator:opus-high',
      ''
    ]) {
      expect(parseBuildTeam(id)).toBeNull();
    }
  });

  test('round trips, keeping one id for Opus with a Sonnet High writer', () => {
    expect(encodeBuildTeam('opus-medium', 'sonnet-high')).toBe('opus-orchestrator-medium');
    expect(encodeBuildTeam('opus-high', 'sonnet-low')).toBe('orchestrator:opus-high+sonnet-low');
    expect(encodeBuildTeam('gemini-neon-high', 'gemini-helium-high')).toBe(neonTeam);
    for (const id of ['opus-orchestrator-low', neonTeam, mixedTeam]) {
      const team = parseBuildTeam(id)!;
      expect(encodeBuildTeam(team.lead, team.writer)).toBe(id);
    }
  });

  test('routes every Claude model to Claude Code', () => {
    for (const model of ['opus-high', 'claude-sonnet-5-6', 'haiku', 'fable-max']) {
      expect(agentForModel(model)).toBe('claude');
    }
    expect(agentForModel('gemini-helium-high')).toBe('agy');
  });
});

describe('build pickers', () => {
  test('shows the lead and the writer of a saved Opus orchestrator', () => {
    expect(buildTierPicker('build', opusPick, catalog)).toMatchObject({
      value: 'claude:claude-opus-5-6',
      effort: 'high',
      ready: true
    });
    const writer = buildWriterPicker(opusPick, catalog)!;
    expect(writer).toMatchObject({ value: 'claude:claude-sonnet-5-6', effort: 'high' });
    expect(writer.options.map((o) => [o.name, o.description])).toEqual([
      ['Claude Opus 5.6', undefined],
      ['Claude Sonnet 5.6', undefined],
      ['Claude Haiku 5.5', undefined],
      ['Gemini 4 Carbon', 'Runs in its own thread'],
      ['Gemini 4 Neon', 'Runs in its own thread'],
      ['Gemini 4 Helium', 'Runs in its own thread'],
      ['None, lead writes it', undefined]
    ]);
  });

  test("lists a Gemini lead's own models first", () => {
    const writer = buildWriterPicker(build('agy', neonTeam), catalog)!;
    expect(writer.options[0].name).toBe('Gemini 4 Carbon');
    expect(writer.options[3]).toMatchObject({
      name: 'Claude Opus 5.6',
      description: 'Runs in its own thread'
    });
    expect(writer.value).toBe('agy:gemini-4-helium');
  });

  test('offers neither Orchestrator (Opus) nor added agents as a writer', () => {
    const lead = buildTierPicker('build', opusPick, catalog).options.map((o) => o.name);
    expect(lead).not.toContain('Orchestrator (Opus)');
    expect(lead).toContain('Orchestrator (Neon)');
    const writers = buildWriterPicker(opusPick, catalog)!.options.map((o) => o.name);
    expect(writers).not.toContain('gpt-5-codex');
    expect(writers).not.toContain('Orchestrator (Neon)');
  });

  test("changes the lead's effort and keeps the writer", () => {
    expect(pickTierEffort('build', opusPick, 'medium', catalog)).toEqual(
      build('claude', 'opus-orchestrator-medium')
    );
    expect(pickTierEffort('build', build('agy', mixedTeam), 'low', catalog)).toEqual(
      build('agy', 'orchestrator:gemini-neon-low+sonnet-high')
    );
  });

  test('changes the writer and its effort, or drops it', () => {
    const haiku = pickWriter(opusPick, 'Claude Haiku 5.5');
    expect(haiku).toEqual(build('claude', 'orchestrator:opus-high+haiku-high'));
    expect(pickWriterEffort(haiku, 'low', catalog)).toEqual(
      build('claude', 'orchestrator:opus-high+haiku-low')
    );
    expect(pickWriter(opusPick, 'Gemini 4 Helium')).toEqual(
      build('claude', 'orchestrator:opus-high+gemini-helium-high')
    );
    const solo = pickWriter(opusPick, 'None, lead writes it');
    expect(solo).toEqual(build('claude', 'opus-high'));
    expect(buildWriterPicker(solo, catalog)).toMatchObject({ value: 'none', effortOptions: [] });
    expect(pickWriter(solo, 'Claude Sonnet 5.6')).toEqual(opusPick);
  });

  test('suggests a writer when the engine changes or there was none', () => {
    expect(pickLead(opusPick, 'Gemini 4 Neon')).toEqual(build('agy', neonTeam));
    expect(pickLead(opusPick, 'Gemini 4 Carbon').model).toBe(
      'orchestrator:gemini-carbon-high+gemini-helium-high'
    );
    expect(pickLead(build('agy', neonTeam), 'Claude Opus 5.6')).toEqual(opusPick);
    expect(pickLead(build('claude', 'sonnet-high'), 'Claude Opus 5.6')).toEqual(opusPick);
    expect(pickLead(opusPick, 'Gemini 4 Helium')).toEqual(build('agy', 'gemini-helium-high'));
    expect(pickLead(build('agy', neonTeam), 'Claude Haiku 5.5')).toEqual(
      build('claude', 'haiku-high')
    );
  });

  test('keeps the writer while the lead stays on the same engine', () => {
    expect(pickLead(opusPick, 'Claude Haiku 5.5').model).toBe(
      'orchestrator:haiku-high+sonnet-high'
    );
    expect(pickLead(build('agy', mixedTeam), 'Gemini 4 Carbon').model).toBe(
      'orchestrator:gemini-carbon-high+sonnet-high'
    );
    expect(pickLead(build('claude', 'opus-high'), 'Claude Opus 5.6')).toEqual(
      build('claude', 'opus-high')
    );
  });

  test('suggests nothing when the suggested writer is missing', () => {
    const noHelium = engineCatalog([
      claude,
      engine('agy', {
        models: models('antigravity', [['gemini-neon-high', 'Gemini 4 Neon (High)']])
      })
    ]);
    expect(pickTierModel('build', opusPick, 'agy:gemini-4-neon', noHelium)).toEqual(
      build('agy', 'gemini-neon-high')
    );
  });

  test('lets Orchestrator (Neon) pick another writer via Roger and return to built-in Helium', () => {
    const builtin = build('agy', 'gemini-pro-orchestrator-neon');
    const picker = buildWriterPicker(builtin, catalog)!;
    expect(picker.value).toBe('built-in');
    expect(picker.disabled).toBeUndefined();
    expect(picker.effortOptions).toEqual([]);
    expect(picker.options.map((o) => o.name)).toContain('Helium (built in)');
    expect(picker.options.map((o) => o.name)).toContain('Claude Sonnet 5.6');
    expect(picker.options.map((o) => o.name)).toContain('Gemini 4 Carbon');

    const neonSonnet = pickWriter(builtin, 'Claude Sonnet 5.6');
    expect(neonSonnet).toEqual(build('agy', mixedTeam));
    expect(pickWriter(builtin, 'Gemini 4 Carbon')).toEqual(
      build('agy', 'orchestrator:gemini-neon-high+gemini-carbon-high')
    );
    expect(pickWriter(builtin, 'None, lead writes it')).toEqual(build('agy', 'gemini-neon-high'));
    expect(pickWriter(neonSonnet, 'Helium (built in)')).toEqual(builtin);
    expect(pickLead(opusPick, 'Orchestrator (Neon)')).toEqual(builtin);
    expect(pickLead(builtin, 'Gemini 4 Neon')).toEqual(build('agy', neonTeam));
  });

  test('remembers a separate writer for each orchestrator and falls back if unavailable', () => {
    const builtin = build('agy', 'gemini-pro-orchestrator-neon');
    const opusHaiku = build('claude', 'orchestrator:opus-high+haiku-low');
    const neonSonnet = build('agy', mixedTeam);

    expect(buildLeadKey(opusHaiku)).toBe('claude:opus');
    expect(buildLeadKey(builtin)).toBe('agy:neon');
    expect(buildLeadKey(neonSonnet)).toBe('agy:neon');

    let remembered: BuildWritersMap = rememberBuildWriter(opusHaiku, {}, catalog);
    remembered = rememberBuildWriter(neonSonnet, remembered, catalog);
    expect(remembered).toEqual({
      'claude:opus': 'haiku-low',
      'agy:neon': 'sonnet-high'
    });

    expect(
      pickTierModel('build', neonSonnet, optionId(neonSonnet, 'Claude Opus 5.6'), catalog, remembered)
    ).toEqual(opusHaiku);
    expect(
      pickTierModel('build', opusHaiku, optionId(opusHaiku, 'Orchestrator (Neon)'), catalog, remembered)
    ).toEqual(neonSonnet);
    expect(
      pickTierModel('build', opusHaiku, optionId(opusHaiku, 'Gemini 4 Neon'), catalog, remembered)
    ).toEqual(neonSonnet);
    expect(
      pickTierModel('build', neonSonnet, optionId(neonSonnet, 'Orchestrator (Neon)'), catalog, remembered)
    ).toEqual(builtin);

    const noClaude = excludeAgentFromCatalog(catalog, 'claude');
    expect(
      pickTierModel('build', opusHaiku, 'agy:orchestrator-neon', noClaude, remembered)
    ).toEqual(builtin);

    const soloOpus = rememberBuildWriter(build('claude', 'opus-high'), remembered, catalog);
    expect(soloOpus['claude:opus']).toBe('none');
    expect(
      pickTierModel('build', neonSonnet, optionId(neonSonnet, 'Claude Opus 5.6'), catalog, soloOpus)
    ).toEqual(build('claude', 'opus-high'));
  });

  test('gives an added agent no writer', () => {
    const added = build('codex', 'gpt-5-codex');
    expect(buildWriterPicker(added, catalog)).toBeNull();
    expect(pickLead(opusPick, 'gpt-5-codex')).toEqual(added);
  });

  test('keeps a saved writer that is not listed', () => {
    const choice = build('claude', 'orchestrator:opus-high+claude-opus-4-1');
    const writer = buildWriterPicker(choice, catalog)!;
    expect(writer.value).toBe('saved:claude:claude-opus-4-1');
    expect(writer.options[0].id).toBe(writer.value);
  });

  test('drops a writer engine that the catalog leaves out', () => {
    const claudeOnly = engineCatalog([claude]);
    expect(
      buildWriterPicker(opusPick, claudeOnly)!.options.map((o) => o.name)
    ).not.toContain('Gemini 4 Helium');
  });

  test('works from provider models before engine status loads', () => {
    const provider = providerCatalog(buildUnifiedModelFamilies(null));
    const choice = build('agy', 'orchestrator:neon+helium');
    expect(buildTierPicker('build', choice, provider).value).toBe('agy:gemini-4-neon');
    expect(buildWriterPicker(choice, provider)!.value).toBe('agy:gemini-4-helium');
  });
});

describe('build readiness', () => {
  const engines = [claude, signedOutAgy];
  const mixed = build('claude', 'orchestrator:opus-high+gemini-helium-high');
  const saved: TierChoices = {
    dispatcher: build('claude', 'sonnet-low'),
    main: build('claude', 'opus-high'),
    build: mixed,
    sub: build('claude', 'sonnet-medium'),
    chat: build('claude', 'sonnet-medium'),
    modeling_3d: build('claude', 'opus-medium')
  };

  test('needs the writer engine as well as the lead engine', () => {
    expect(missingAgent('build', mixed, engines)).toBe('agy');
    expect(missingAgent('build', mixed, [claude, agy])).toBeNull();
    expect(buildTierPicker('build', mixed, engineCatalog(engines)).ready).toBe(false);
    expect(buildWriterPicker(mixed, engineCatalog(engines))).toMatchObject({
      value: 'saved:agy:gemini-helium-high',
      ready: false
    });
    expect(initialSelections(saved, engines)?.build).toEqual({ ...opusPick, changed: true });
    const launch = {
      completedAt: '',
      seenFlag: true,
      hasHistory: false,
      saved,
      status: { ready: true, homebrew: true, tools: [], engines }
    };
    expect(decideSetupLaunch(launch)).toBe('open');
    expect(
      decideSetupLaunch({ ...launch, status: { ...launch.status, engines: [claude, agy] } })
    ).toBe('complete');
  });
});

describe('build copy', () => {
  test('describes a team', () => {
    expect(describeBuild(opusPick)).toEqual({
      window: 'Opus leads approved plans and Sonnet writes the code.',
      settings:
        'Opus leads approved plans and Sonnet writes the code. Builds without a plan go straight to Sonnet.',
      name: 'Opus + Sonnet',
      cardTitle: 'Build with Opus + Sonnet',
      cardDescription:
        'Opus splits the plan, Sonnet writes the code, and Opus audits it before review.'
    });
  });

  test('describes one model leading and writing', () => {
    expect(
      describeBuild({ model: 'orchestrator:gemini-neon-high+gemini-neon-low' })
    ).toMatchObject({
      window: 'One Neon leads approved plans and other Neon agents write the code.',
      cardTitle: 'Build with Neon + Neon',
      cardDescription:
        'One Neon splits the plan, other Neon agents write the code, and the lead audits it before review.'
    });
  });

  test('describes a mixed team', () => {
    expect(describeBuild({ model: mixedTeam })).toMatchObject({
      window:
        'Neon leads approved plans and Sonnet writes the code. Sonnet runs in its own threads and Roger merges the work back.',
      cardDescription:
        'Neon splits the plan, Sonnet writes the code, and Neon audits it before review. Each writer runs in its own thread.'
    });
  });

  test('describes Orchestrator (Neon)', () => {
    const neon =
      "Neon leads and Helium writes the code, using Antigravity's own orchestrator.";
    expect(describeBuild({ model: 'gemini-pro-orchestrator-neon' })).toEqual({
      window: neon,
      settings: neon,
      name: 'Neon + Helium',
      cardTitle: 'Build with Neon + Helium',
      cardDescription:
        'Neon plans the work and Helium writes the code, in one Antigravity session.'
    });
  });

  test('describes a lead that writes the code itself', () => {
    expect(describeBuild({ model: 'opus-high' })).toMatchObject({
      window: 'Opus writes the code itself, with or without a plan.',
      settings: 'Opus writes the code itself, with or without a plan.',
      cardTitle: 'Build with Claude Opus (High)',
      cardDescription: 'Opus writes the code itself in this thread.'
    });
  });
});

describe('build team elsewhere', () => {
  test('offers the Plan Card toggle only while both engines are available', () => {
    const offer = (currentTaskModel: string, claudeAvailable: boolean, antigravity: boolean) =>
      canOfferOrchestratorNeonToggle({
        isPlan: true,
        currentTaskModel,
        currentTaskAgentId: 'claude',
        antigravityAvailable: antigravity,
        claudeAvailable,
        targetBuildModel: 'orchestrator:opus-high+gemini-helium-high',
        targetBuildAgentId: 'claude'
      });
    expect(offer('opus-high', true, true)).toBe(true);
    expect(offer('opus-high', true, false)).toBe(false);
    expect(offer('orchestrator:opus-high+gemini-helium-high', true, true)).toBe(false);
    expect(
      canOfferOrchestratorNeonToggle({
        isPlan: true,
        currentTaskModel: 'opus-high',
        currentTaskAgentId: 'claude',
        antigravityAvailable: false
      })
    ).toBe(true);
  });

  test('labels teams by their pair, tinted by the lead', () => {
    expect(formatTaskModelLabel(neonTeam)).toBe('Neon + Helium');
    expect(formatTaskModelLabel('opus-orchestrator-max')).toBe('Opus + Sonnet');
    expect(formatTaskModelLabel('gemini-pro-orchestrator-neon')).toBe('Orchestrator (Neon)');
    expect(formatCompactTaskModelLabel(mixedTeam)).toEqual({
      label: 'Neon + Sonnet',
      fullLabel: 'Gemini Neon (High) leads, Claude Sonnet (High) writes',
      brand: 'gemini'
    });
  });

  test("builds without a plan on the writer's agent", () => {
    const settings = { orchestration_build_agent: 'agy', orchestration_build_model: mixedTeam };
    const option = resolveConfiguredTierOptions(settings, null)[2];
    expect([option.agentId, option.modelId]).toEqual(['claude', 'sonnet-high']);
    expect(inferTaskRoutingTier({ model: mixedTeam, model_tier: null }, settings)).toBe(
      'orchestrator_neon'
    );
  });
});
