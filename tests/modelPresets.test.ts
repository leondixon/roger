import { describe, expect, test } from 'bun:test';
import { engineCatalog, type TierChoices } from '../src/lib/engineSetup';
import {
  builtinModelPresets,
  choicesMatch,
  createCustomPreset,
  customModelPresets,
  deleteCustomPreset,
  findMatchingPreset,
  presetSettingsPatch,
  summarizePresetChoices,
  updateCustomPreset
} from '../src/lib/modelPresets';
import type { IntegrationsModelsResponse, ModelPreset, SetupEngine } from '../src/lib/types';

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

const claude = engine('claude', {
  name: 'Claude Code',
  default_model: 'sonnet',
  models: [
    { id: 'opus', name: 'Claude Opus 5.6', provider: 'claude' },
    { id: 'sonnet', name: 'Claude Sonnet 5.6', provider: 'claude' },
    { id: 'haiku', name: 'Claude Haiku 5.5', provider: 'claude' }
  ]
});

const agy = engine('agy', {
  name: 'Gemini',
  default_model: 'gemini-neon-high',
  orchestrator_model: 'gemini-pro-orchestrator-neon',
  models: [
    { id: 'gemini-neon-high', name: 'Gemini 4 Neon (High)', provider: 'antigravity' },
    { id: 'gemini-neon-low', name: 'Gemini 4 Neon (Low)', provider: 'antigravity' },
    { id: 'gemini-helium-medium', name: 'Gemini 4 Helium (Medium)', provider: 'antigravity' },
    { id: 'gemini-helium-high', name: 'Gemini 4 Helium (High)', provider: 'antigravity' },
    { id: 'claude-sonnet-5-6-high', name: 'Claude Sonnet 5.6 (High)', provider: 'antigravity' },
    { id: 'gemini-pro-orchestrator-neon', name: 'Orchestrator (Neon)', provider: 'antigravity' }
  ]
});

function providerModels(claudeAvailable: boolean, agyAvailable: boolean): IntegrationsModelsResponse {
  return {
    claude_code: {
      provider: 'claude',
      available: claudeAvailable,
      source: 'test',
      current_model_id: null,
      models: claude.models,
      error: null
    },
    antigravity: {
      provider: 'agy',
      available: agyAvailable,
      source: 'test',
      current_model_id: null,
      models: agy.models,
      error: null
    },
    fetched_at: ''
  };
}

const claudeChoices: TierChoices = {
  dispatcher: { agent: 'claude', model: 'sonnet-low' },
  main: { agent: 'claude', model: 'opus-medium' },
  build: { agent: 'claude', model: 'opus-orchestrator-medium' },
  sub: { agent: 'claude', model: 'sonnet-medium' },
  chat: { agent: 'claude', model: 'sonnet-medium' },
  modeling_3d: { agent: 'claude', model: 'opus-medium' }
};

const geminiChoices: TierChoices = {
  dispatcher: { agent: 'agy', model: 'helium-medium' },
  main: { agent: 'agy', model: 'neon-high' },
  build: { agent: 'agy', model: 'gemini-pro-orchestrator-neon' },
  sub: { agent: 'agy', model: 'helium-high' },
  chat: { agent: 'agy', model: 'helium-high' },
  modeling_3d: { agent: 'agy', model: 'neon-high' }
};

const hybridChoices: TierChoices = {
  dispatcher: { agent: 'agy', model: 'helium-medium' },
  main: { agent: 'claude', model: 'opus-medium' },
  build: { agent: 'agy', model: 'gemini-pro-orchestrator-neon' },
  sub: { agent: 'agy', model: 'helium-high' },
  chat: { agent: 'agy', model: 'helium-high' },
  modeling_3d: { agent: 'claude', model: 'opus-medium' }
};

describe('builtinModelPresets', () => {
  test('returns only Claude when only Claude is ready', () => {
    const presets = builtinModelPresets([claude, engine('agy', { state: 'not_installed' })]);
    expect(presets.map((p) => p.id)).toEqual(['builtin:claude']);
    expect(presets[0].name).toBe('Claude');
    expect(presets[0].builtin).toBe(true);
    expect(presets[0].choices).toEqual(claudeChoices);
    expect(presets[0].summary).toBe('Opus · Sonnet');
  });

  test('returns only Gemini when only Gemini is ready', () => {
    const presets = builtinModelPresets([engine('claude', { state: 'needs_sign_in' }), agy]);
    expect(presets.map((p) => p.id)).toEqual(['builtin:gemini']);
    expect(presets[0].name).toBe('Gemini');
    expect(presets[0].choices).toEqual({
      dispatcher: { agent: 'agy', model: 'gemini-helium-medium' },
      main: { agent: 'agy', model: 'gemini-neon-high' },
      build: { agent: 'agy', model: 'gemini-pro-orchestrator-neon' },
      sub: { agent: 'agy', model: 'gemini-helium-high' },
      chat: { agent: 'agy', model: 'gemini-helium-high' },
      modeling_3d: { agent: 'agy', model: 'gemini-neon-high' }
    });
    expect(presets[0].summary).toBe('Neon · Helium');
  });

  test('returns Claude, Gemini, and Hybrid when both are ready', () => {
    const presets = builtinModelPresets([claude, agy]);
    expect(presets.map((p) => p.id)).toEqual(['builtin:claude', 'builtin:gemini', 'builtin:hybrid']);
    expect(presets[2].name).toBe('Hybrid');
    expect(presets[2].choices).toEqual({
      dispatcher: { agent: 'agy', model: 'gemini-helium-medium' },
      main: { agent: 'claude', model: 'opus-medium' },
      build: { agent: 'agy', model: 'gemini-pro-orchestrator-neon' },
      sub: { agent: 'agy', model: 'gemini-helium-high' },
      chat: { agent: 'agy', model: 'gemini-helium-high' },
      modeling_3d: { agent: 'claude', model: 'opus-medium' }
    });
    expect(presets[2].summary).toBe('Opus · Orchestrator (Neon) · Helium');
  });

  test('returns empty list when no builtin engine is ready', () => {
    const presets = builtinModelPresets([
      engine('claude', { state: 'not_installed' }),
      engine('agy', { state: 'needs_sign_in' })
    ]);
    expect(presets).toEqual([]);
  });

  test('falls back to default choices when engines is null', () => {
    const all = builtinModelPresets(null);
    expect(all.map((p) => p.id)).toEqual(['builtin:claude', 'builtin:gemini', 'builtin:hybrid']);
    expect(all[0].choices).toEqual(claudeChoices);
    expect(all[1].choices).toEqual(geminiChoices);
    expect(all[2].choices).toEqual(hybridChoices);

    expect(builtinModelPresets(null, providerModels(true, false)).map((p) => p.id)).toEqual([
      'builtin:claude'
    ]);
    expect(builtinModelPresets(null, providerModels(false, true)).map((p) => p.id)).toEqual([
      'builtin:gemini'
    ]);
    expect(builtinModelPresets(null, providerModels(false, false))).toEqual([]);
  });
});

describe('choicesMatch and findMatchingPreset', () => {
  test('treats opus-orchestrator-medium and orchestrator:opus-medium+sonnet-high as equal', () => {
    const encoded: TierChoices = {
      ...claudeChoices,
      build: { agent: 'claude', model: 'orchestrator:opus-medium+sonnet-high' }
    };
    expect(choicesMatch(claudeChoices, encoded)).toBe(true);
    expect(choicesMatch(encoded, claudeChoices)).toBe(true);
  });

  test('normalizes claude-cli and casing', () => {
    const normalized: TierChoices = {
      dispatcher: { agent: 'claude-cli', model: 'SONNET-LOW' },
      main: { agent: 'CLAUDE-CLI', model: 'Opus-Medium' },
      build: { agent: 'claude-cli', model: 'ORCHESTRATOR:Opus-Medium+Sonnet-High' },
      sub: { agent: 'claude-cli', model: 'sonnet-medium' },
      chat: { agent: 'claude-cli', model: 'Sonnet-Medium' },
      modeling_3d: { agent: 'CLAUDE-CLI', model: 'Opus-Medium' }
    };
    expect(choicesMatch(claudeChoices, normalized)).toBe(true);
  });

  test('detects mismatch when any tier differs', () => {
    const different: TierChoices = {
      ...claudeChoices,
      sub: { agent: 'claude', model: 'haiku-low' }
    };
    expect(choicesMatch(claudeChoices, different)).toBe(false);
  });

  test('respects preferredId when multiple presets share identical choices', () => {
    const builtins = builtinModelPresets([claude, agy]);
    const duplicate = customModelPresets(
      [
        {
          id: 'preset_dup12345',
          name: 'My Claude Copy',
          ...claudeChoices
        }
      ],
      claudeChoices.chat,
      claudeChoices.modeling_3d
    );
    const all = [...builtins, ...duplicate];

    expect(findMatchingPreset(claudeChoices, all)?.id).toBe('builtin:claude');
    expect(findMatchingPreset(claudeChoices, all, 'preset_dup12345')?.id).toBe('preset_dup12345');
    expect(findMatchingPreset(claudeChoices, all, 'missing-id')?.id).toBe('builtin:claude');
    expect(findMatchingPreset(builtins[1].choices, all, 'preset_dup12345')?.id).toBe('builtin:gemini');

    const unmatched: TierChoices = {
      ...claudeChoices,
      dispatcher: { agent: 'claude', model: 'haiku-low' }
    };
    expect(findMatchingPreset(unmatched, all)).toBeNull();
  });
});

describe('summarizePresetChoices', () => {
  test('formats built-in and custom combinations crisply without effort suffixes or provider prefixes', () => {
    expect(summarizePresetChoices(claudeChoices)).toBe('Opus · Sonnet');
    expect(summarizePresetChoices(geminiChoices)).toBe('Neon · Helium');
    expect(summarizePresetChoices(hybridChoices)).toBe('Opus · Orchestrator (Neon) · Helium');

    const custom: TierChoices = {
      dispatcher: { agent: 'claude', model: 'haiku-low' },
      main: { agent: 'claude', model: 'opus-xhigh' },
      build: { agent: 'claude', model: 'orchestrator:opus-high+helium-high' },
      sub: { agent: 'agy', model: 'gemini-4-neon-max' },
      chat: { agent: 'claude', model: 'haiku-low' },
      modeling_3d: { agent: 'claude', model: 'opus-medium' }
    };
    expect(summarizePresetChoices(custom, providerModels(true, true))).toBe(
      'Opus · Helium · Haiku · Neon'
    );
  });

  test('ignores invalid saved preset entries in customModelPresets', () => {
    const valid: ModelPreset = { id: 'preset_valid123', name: 'Valid', ...hybridChoices };
    const invalid = { id: '', name: 'Broken', ...hybridChoices } as ModelPreset;
    const missingTier = { id: 'preset_bad', name: 'Bad', main: hybridChoices.main } as ModelPreset;
    const resolved = customModelPresets(
      [valid, invalid, missingTier],
      claudeChoices.chat,
      claudeChoices.modeling_3d
    );
    expect(resolved).toHaveLength(1);
    expect(resolved[0]).toMatchObject({
      id: 'preset_valid123',
      name: 'Valid',
      builtin: false,
      summary: 'Opus · Orchestrator (Neon) · Helium'
    });
  });
});

describe('presets saved before the Chat tier', () => {
  test('use the current Chat model', () => {
    const { chat: _chat, ...older } = hybridChoices;
    const [resolved] = customModelPresets(
      [{ id: 'preset_older123', name: 'Older', ...older }],
      claudeChoices.chat,
      geminiChoices.modeling_3d
    );
    expect(resolved.choices).toEqual({ ...hybridChoices, chat: claudeChoices.chat });
  });
});

describe('presets saved before the 3D modeling tier', () => {
  test('keep the current 3D modeling choice', () => {
    const { modeling_3d: _modeling3d, ...older } = hybridChoices;
    const [resolved] = customModelPresets(
      [{ id: 'preset_legacy3d', name: 'Legacy', ...older }],
      claudeChoices.chat,
      geminiChoices.modeling_3d
    );
    expect(resolved.choices).toEqual({
      ...hybridChoices,
      modeling_3d: geminiChoices.modeling_3d
    });
  });
});

describe('custom preset CRUD and settings patch', () => {
  test('createCustomPreset trims names, rejects empty names, generates unique IDs, and clones choices', () => {
    expect(createCustomPreset([], '   ', claudeChoices)).toBeNull();

    const first = createCustomPreset([], '  Daily Driver  ', claudeChoices);
    expect(first).not.toBeNull();
    expect(first!.preset.id).toMatch(/^preset_[a-z0-9]{8}$/);
    expect(first!.preset.name).toBe('Daily Driver');
    expect(first!.next).toEqual([first!.preset]);

    const mutable: TierChoices = {
      ...geminiChoices,
      main: { ...geminiChoices.main }
    };
    const second = createCustomPreset(first!.next, 'Fast Gemini', mutable);
    expect(second).not.toBeNull();
    expect(second!.preset.id).not.toBe(first!.preset.id);
    expect(second!.next).toHaveLength(2);

    mutable.main.model = 'changed-later';
    expect(second!.preset.main.model).toBe('neon-high');
  });

  test('updateCustomPreset preserves id and name and replaces cloned choices', () => {
    const initial: ModelPreset[] = [
      { id: 'preset_11111111', name: 'One', ...claudeChoices },
      { id: 'preset_22222222', name: 'Two', ...geminiChoices }
    ];
    const updated = updateCustomPreset(initial, 'preset_11111111', hybridChoices);
    expect(updated[0]).toEqual({ id: 'preset_11111111', name: 'One', ...hybridChoices });
    expect(updated[1]).toEqual(initial[1]);
    expect(initial[0].build.model).toBe('opus-orchestrator-medium');
  });

  test('deleteCustomPreset removes only the matching preset', () => {
    const initial: ModelPreset[] = [
      { id: 'preset_11111111', name: 'One', ...claudeChoices },
      { id: 'preset_22222222', name: 'Two', ...geminiChoices }
    ];
    expect(deleteCustomPreset(initial, 'preset_11111111')).toEqual([initial[1]]);
    expect(deleteCustomPreset(initial, 'preset_missing')).toEqual(initial);
  });

  test('presetSettingsPatch sets all six tiers and updates orchestration_build_writers', () => {
    const catalog = engineCatalog([claude, agy]);
    const patch = presetSettingsPatch(
      {
        ...claudeChoices,
        build: { agent: 'claude', model: 'orchestrator:opus-high+helium-high' }
      },
      { 'agy:neon': 'built-in' },
      catalog
    );
    expect(patch).toEqual({
      orchestration_dispatcher_agent: 'claude',
      orchestration_dispatcher_model: 'sonnet-low',
      orchestration_main_agent: 'claude',
      orchestration_main_model: 'opus-medium',
      orchestration_build_agent: 'claude',
      orchestration_build_model: 'orchestrator:opus-high+helium-high',
      orchestration_sub_agent: 'claude',
      orchestration_sub_model: 'sonnet-medium',
      orchestration_chat_agent: 'claude',
      orchestration_chat_model: 'sonnet-medium',
      orchestration_modeling_3d_agent: 'claude',
      orchestration_modeling_3d_model: 'opus-medium',
      orchestration_build_writers: {
        'agy:neon': 'built-in',
        'claude:opus': 'helium-high'
      }
    });
  });
});
