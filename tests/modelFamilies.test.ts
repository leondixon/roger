import { describe, expect, test } from 'bun:test';
import {
  buildModelFamiliesForAgent,
  buildOpusOrchestratorFamily,
  buildUnifiedModelFamilies,
  findFamilyForModel,
  formatEffortLabel,
  getModelFamilyDescription,
  isOrchestratorCapableFamily,
  parseModelEffort,
  resolveDirectBuildModel,
  resolveEffortForModel,
  resolveModelForEffort
} from '../src/lib/models';
import type { IntegrationsModelsResponse } from '../src/lib/types';

const liveAgyModels: IntegrationsModelsResponse = {
  antigravity: {
    provider: 'antigravity',
    available: true,
    source: 'acp',
    current_model_id: 'gemini-4-neon-high',
    error: null,
    models: [
      { id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)', provider: 'antigravity', is_default: true },
      { id: 'gemini-4-neon-xhigh', name: 'Gemini 4 Neon (XHigh)', provider: 'antigravity' },
      { id: 'gemini-4-neon-medium', name: 'Gemini 4 Neon (Medium)', provider: 'antigravity' },
      { id: 'gemini-4-neon-low', name: 'Gemini 4 Neon (Low)', provider: 'antigravity' },
      { id: 'gemini-4-carbon-medium', name: 'Gemini 4 Carbon (Medium)', provider: 'antigravity' },
      { id: 'gemini-4-carbon-high', name: 'Gemini 4 Carbon (High)', provider: 'antigravity' },
      { id: 'gemini-4-carbon-low', name: 'Gemini 4 Carbon (Low)', provider: 'antigravity' },
      { id: 'gemini-4-helium-high', name: 'Gemini 4 Helium (High)', provider: 'antigravity' },
      { id: 'gemini-4-helium-xhigh', name: 'Gemini 4 Helium (XHigh)', provider: 'antigravity' },
      { id: 'gemini-4-helium-medium', name: 'Gemini 4 Helium (Medium)', provider: 'antigravity' },
      { id: 'gemini-4-helium-low', name: 'Gemini 4 Helium (Low)', provider: 'antigravity' },
      { id: 'gemini-4-hydrogen-high', name: 'Gemini 4 Hydrogen (High)', provider: 'antigravity' },
      { id: 'gemini-4-hydrogen-xhigh', name: 'Gemini 4 Hydrogen (XHigh)', provider: 'antigravity' },
      { id: 'gemini-4-hydrogen-medium', name: 'Gemini 4 Hydrogen (Medium)', provider: 'antigravity' },
      { id: 'gemini-4-hydrogen-low', name: 'Gemini 4 Hydrogen (Low)', provider: 'antigravity' },
      { id: 'gemini-pro-orchestrator-neon', name: 'Orchestrator (Neon)', provider: 'antigravity' },
      { id: 'gemini-pro-orchestrator', name: 'Orchestrator (Carbon)', provider: 'antigravity' },
      { id: 'gemini-pro-orchestrator-argon', name: 'Orchestrator (Argon)', provider: 'antigravity' },
      { id: 'claude-opus-5-5-low', name: 'Claude Opus 5.5 (Low)', provider: 'antigravity' },
      { id: 'claude-opus-5-5-medium', name: 'Claude Opus 5.5 (Medium)', provider: 'antigravity' },
      { id: 'claude-opus-5-5-high', name: 'Claude Opus 5.5 (High)', provider: 'antigravity' },
      { id: 'claude-sonnet-5-5-low', name: 'Claude Sonnet 5.5 (Low)', provider: 'antigravity' },
      { id: 'claude-sonnet-5-5-medium', name: 'Claude Sonnet 5.5 (Medium)', provider: 'antigravity' },
      { id: 'claude-sonnet-5-5-high', name: 'Claude Sonnet 5.5 (High)', provider: 'antigravity' }
    ]
  },
  claude_code: {
    provider: 'claude_code',
    available: true,
    source: 'static',
    current_model_id: null,
    error: null,
    models: []
  },
  fetched_at: '2026-12-13T00:00:00Z'
};

describe('model family & supported effort grouping', () => {
  test('deduplicates all effort suffixes including XHigh and populates per-model supportedEfforts', () => {
    const families = buildModelFamiliesForAgent('agy', liveAgyModels, []);
    const labels = families.map((f) => f.label);

    expect(labels).toEqual([
      'Gemini 4 Carbon',
      'Gemini 4 Neon',
      'Gemini 4 Helium',
      'Claude Opus 5.5',
      'Claude Sonnet 5.5'
    ]);

    expect(
      families.some(
        (f) => /orchestrator|hydrogen/i.test(f.label) || /orchestrator|hydrogen/i.test(f.fallbackModelId)
      )
    ).toBe(false);

    const neon = families.find((f) => f.label === 'Gemini 4 Neon')!;
    expect(neon.isDefault).toBe(true);
    expect(neon.supportedEfforts.map((e) => e.id)).toEqual(['low', 'medium', 'high', 'xhigh']);

    const carbon = families.find((f) => f.label === 'Gemini 4 Carbon')!;
    expect(carbon.supportedEfforts.map((e) => e.id)).toEqual(['low', 'medium', 'high']);

    const helium = families.find((f) => f.label === 'Gemini 4 Helium')!;
    expect(helium.supportedEfforts.map((e) => e.id)).toEqual(['low', 'medium', 'high', 'xhigh']);

    const opus = families.find((f) => f.label === 'Claude Opus 5.5')!;
    expect(opus.supportedEfforts.map((e) => e.id)).toEqual(['low', 'medium', 'high']);

    expect(families.filter(isOrchestratorCapableFamily).map((f) => f.label)).toEqual([
      'Gemini 4 Carbon',
      'Gemini 4 Neon',
      'Claude Opus 5.5',
      'Claude Sonnet 5.5'
    ]);
  });

  test('clamps unsupported effort to nearest supported effort when switching models', () => {
    const families = buildModelFamiliesForAgent('agy', liveAgyModels, []);
    const carbon = families.find((f) => f.label === 'Gemini 4 Carbon')!;
    expect(resolveModelForEffort(carbon, 'xhigh')).toBe('gemini-4-carbon-high');
    expect(resolveModelForEffort(carbon, 'low')).toBe('gemini-4-carbon-low');
  });

  test('formats all effort levels in full English and parses full-English effort names', () => {
    expect(formatEffortLabel('minimal')).toBe('Minimal');
    expect(formatEffortLabel('low')).toBe('Low');
    expect(formatEffortLabel('medium')).toBe('Medium');
    expect(formatEffortLabel('high')).toBe('High');
    expect(formatEffortLabel('xhigh')).toBe('Extra High');
    expect(formatEffortLabel('max')).toBe('Maximum');

    const families = buildModelFamiliesForAgent('agy', liveAgyModels, []);
    const neon = families.find((f) => f.label === 'Gemini 4 Neon')!;
    expect(neon.supportedEfforts.map((e) => e.label)).toEqual([
      'Low',
      'Medium',
      'High',
      'Extra High'
    ]);

    const resolved = resolveEffortForModel('gemini-4-neon-xhigh', neon, 'medium');
    expect(resolved?.label).toBe('Extra High');

    expect(parseModelEffort('Gemini 4 Neon (Extra High)')).toEqual({
      baseName: 'Gemini 4 Neon',
      effort: 'xhigh'
    });
    expect(parseModelEffort('Claude Opus 5.5 (Maximum)')).toEqual({
      baseName: 'Claude Opus 5.5',
      effort: 'max'
    });
    expect(parseModelEffort('gemini-4-neon-maximum')).toEqual({
      baseName: 'Gemini 4 Neon',
      effort: 'max'
    });
    expect(parseModelEffort('claude-opus-5-6-high')).toEqual({
      baseName: 'Claude Opus 5.6',
      effort: 'high'
    });
    expect(parseModelEffort('claude-sonnet-5-6')).toEqual({
      baseName: 'Claude Sonnet 5.6',
      effort: null
    });
  });
});

describe('unified multi-provider model routing', () => {
  test('only Gemini/Antigravity detected routes Claude models through Antigravity membership', () => {
    const agyOnly: IntegrationsModelsResponse = {
      ...liveAgyModels,
      claude_code: {
        ...liveAgyModels.claude_code,
        available: false,
        models: []
      }
    };

    const families = buildUnifiedModelFamilies(agyOnly, []);
    expect(families.map((f) => ({ label: f.label, agentId: f.agentId }))).toEqual([
      { label: 'Gemini 4 Carbon', agentId: 'agy' },
      { label: 'Gemini 4 Neon', agentId: 'agy' },
      { label: 'Gemini 4 Helium', agentId: 'agy' },
      { label: 'Claude Opus 5.5', agentId: 'agy' },
      { label: 'Claude Sonnet 5.5', agentId: 'agy' }
    ]);
    expect(families.filter((f) => f.isDefault).map((f) => f.label)).toEqual(['Gemini 4 Neon']);
  });

  test('both Gemini/Antigravity and Claude detected puts Claude subscription first with Sonnet default and Gemini second in power order', () => {
    const bothDetected: IntegrationsModelsResponse = {
      ...liveAgyModels,
      claude_code: {
        provider: 'claude_code',
        available: true,
        source: 'acp',
        current_model_id: 'sonnet-high',
        error: null,
        models: [
          { id: 'sonnet-medium', name: 'Claude Sonnet 5.6 (Medium)', provider: 'claude_code' },
          { id: 'sonnet-high', name: 'Claude Sonnet 5.6 (High)', provider: 'claude_code', is_default: true },
          { id: 'opus-low', name: 'Claude Opus 5.6 (Low)', provider: 'claude_code' },
          { id: 'opus-medium', name: 'Claude Opus 5.6 (Medium)', provider: 'claude_code' },
          { id: 'opus-high', name: 'Claude Opus 5.6 (High)', provider: 'claude_code' },
          { id: 'opus-xhigh', name: 'Claude Opus 5.6 (Extra High)', provider: 'claude_code' },
          { id: 'opus-max', name: 'Claude Opus 5.6 (Maximum)', provider: 'claude_code' },
          { id: 'fable-low', name: 'Claude Fable 5.2 (Low)', provider: 'claude_code' },
          { id: 'fable-high', name: 'Claude Fable 5.2 (High)', provider: 'claude_code' },
          { id: 'haiku-low', name: 'Claude Haiku 5.5 (Low)', provider: 'claude_code' },
          { id: 'haiku-high', name: 'Claude Haiku 5.5 (High)', provider: 'claude_code' }
        ]
      }
    };

    const families = buildUnifiedModelFamilies(bothDetected, []);
    expect(families.map((f) => ({ label: f.label, agentId: f.agentId }))).toEqual([
      { label: 'Claude Fable 5.2', agentId: 'claude' },
      { label: 'Claude Opus 5.6', agentId: 'claude' },
      { label: 'Claude Sonnet 5.6', agentId: 'claude' },
      { label: 'Claude Haiku 5.5', agentId: 'claude' },
      { label: 'Gemini 4 Carbon', agentId: 'agy' },
      { label: 'Gemini 4 Neon', agentId: 'agy' },
      { label: 'Gemini 4 Helium', agentId: 'agy' }
    ]);
    // Only a single Default badge across the unified list
    expect(families.filter((f) => f.isDefault).map((f) => f.label)).toEqual(['Claude Sonnet 5.6']);

    // Every Claude model exposes effort levels
    const opus = families.find((f) => f.label === 'Claude Opus 5.6')!;
    expect(opus.supportedEfforts.map((e) => e.id)).toEqual(['low', 'medium', 'high', 'xhigh', 'max']);
    expect(resolveModelForEffort(opus, 'xhigh')).toBe('opus-xhigh');

    // Cross-provider fallback matches an older Antigravity Claude ID to the Claude Opus family
    const matched = findFamilyForModel('claude-opus-5-5-high', families, 'claude');
    expect(matched?.label).toBe('Claude Opus 5.6');
    expect(matched?.agentId).toBe('claude');

    expect(getModelFamilyDescription(opus)).toBe('Flagship coding, specs & complex work');
    const sonnet = families.find((f) => f.label === 'Claude Sonnet 5.6')!;
    expect(getModelFamilyDescription(sonnet)).toBe('Everyday coding, builds & audits');
  });

  test('only Claude detected exposes Fable, Opus, Sonnet, Haiku in power order with effort stops even for bare static aliases', () => {
    const claudeOnly: IntegrationsModelsResponse = {
      antigravity: {
        ...liveAgyModels.antigravity,
        available: false,
        models: []
      },
      claude_code: {
        provider: 'claude_code',
        available: true,
        source: 'static',
        current_model_id: 'sonnet',
        error: null,
        models: [
          { id: 'sonnet', name: 'Claude Sonnet (latest)', provider: 'claude_code', is_default: true },
          { id: 'opus', name: 'Claude Opus (latest)', provider: 'claude_code' },
          { id: 'fable', name: 'Claude Fable (latest)', provider: 'claude_code' },
          { id: 'haiku', name: 'Claude Haiku (latest)', provider: 'claude_code' }
        ]
      },
      fetched_at: '2026-12-13T00:00:00Z'
    };

    const families = buildUnifiedModelFamilies(claudeOnly, []);
    expect(families.map((f) => ({ label: f.label, agentId: f.agentId }))).toEqual([
      { label: 'Claude Fable', agentId: 'claude' },
      { label: 'Claude Opus', agentId: 'claude' },
      { label: 'Claude Sonnet', agentId: 'claude' },
      { label: 'Claude Haiku', agentId: 'claude' }
    ]);
    expect(families.filter((f) => f.isDefault).map((f) => f.label)).toEqual(['Claude Sonnet']);
    for (const fam of families) {
      expect(fam.supportedEfforts.map((e) => e.id)).toEqual(['low', 'medium', 'high', 'xhigh', 'max']);
    }
  });

  test('provides official Antigravity Gemini 4 descriptions for Helium, Neon, and Carbon', () => {
    const families = buildModelFamiliesForAgent('agy', liveAgyModels, []);
    const carbon = families.find((f) => f.label === 'Gemini 4 Carbon')!;
    const neon = families.find((f) => f.label === 'Gemini 4 Neon')!;
    const helium = families.find((f) => f.label === 'Gemini 4 Helium')!;

    expect(getModelFamilyDescription(helium)).toBe('Fast everyday agentic & chat');
    expect(getModelFamilyDescription(neon)).toBe('Coding & complex work');
    expect(getModelFamilyDescription(carbon)).toBe('Deepest long-horizon debugging');
  });

  test('Orchestrator (Opus) mirrors the Opus effort levels and is matched before plain Opus', () => {
    const claude = buildModelFamiliesForAgent('claude', null);
    const fam = buildOpusOrchestratorFamily(claude)!;
    expect(resolveModelForEffort(fam, 'medium')).toBe('opus-orchestrator-medium');
    expect(findFamilyForModel('opus-orchestrator-high', [...claude, fam], 'claude')).toBe(fam);
    expect(findFamilyForModel('opus-high', [fam, ...claude], 'claude')?.label).toContain('Claude Opus');
    expect(resolveDirectBuildModel('opus-orchestrator-max')).toBe('sonnet-high');
    expect(resolveDirectBuildModel('opus-high')).toBe('opus-high');
    expect(buildOpusOrchestratorFamily([])).toBeNull();
  });
});
