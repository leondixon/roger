import { describe, expect, test } from 'bun:test';
import {
  canSwitchThreadModel,
  clampContextMenuPosition,
  defaultSwitchActiveThread,
  formatFeedbackRelativeTime,
  formatRoutingTierLabel,
  inferTaskRoutingTier,
  pickDefaultExpectedTier,
  resolveConfiguredTierOptions
} from '../src/lib/orchestratorRoutingFeedback';

describe('orchestratorRoutingFeedback helpers', () => {
  test('resolveConfiguredTierOptions reflects settings overrides and defaults', () => {
    const defaults = resolveConfiguredTierOptions({}, null);
    expect(defaults.map((o) => o.tier)).toEqual([
      'sub',
      'main',
      'orchestrator_neon',
      'chat',
      'modeling_3d'
    ]);
    expect(defaults[0].modelId).toBe('sonnet-medium');
    expect(defaults[1].modelId).toBe('opus-high');
    // Orchestrator (Opus) only runs planned builds, so the direct Build tier stays on Sonnet.
    expect(defaults[2].modelId).toBe('sonnet-high');
    expect(defaults[3].modelId).toBe('gemini-4-helium-high');
    expect(defaults[4].modelId).toBe('opus-medium');
    expect(defaults[4].agentId).toBe('claude');

    const opts = resolveConfiguredTierOptions(
      {
        orchestration_sub_agent: 'agy',
        orchestration_sub_model: 'gemini-4-helium-xhigh',
        orchestration_main_agent: 'agy',
        orchestration_main_model: 'gemini-4-neon-high',
        orchestration_build_agent: 'agy',
        orchestration_build_model: 'gemini-pro-orchestrator-neon',
        orchestration_chat_agent: 'claude',
        orchestration_chat_model: 'sonnet-medium',
        orchestration_modeling_3d_agent: 'agy',
        orchestration_modeling_3d_model: 'gemini-4-neon-high'
      },
      null
    );
    expect(opts.map((o) => o.tier)).toEqual([
      'sub',
      'main',
      'orchestrator_neon',
      'chat',
      'modeling_3d'
    ]);
    expect(opts[0].compactModelLabel).toBe('Gemini 4 Helium (Extra High)');
    expect(opts[1].compactModelLabel).toBe('Gemini 4 Neon (High)');
    expect(opts[2].compactModelLabel).toBe('Orchestrator (Neon)');
    expect(opts[3].modelId).toBe('sonnet-medium');
    expect(opts[4].compactModelLabel).toBe('Gemini 4 Neon (High)');
  });

  test('inferTaskRoutingTier prefers stored model_tier and falls back to model matching', () => {
    const settings = {
      orchestration_sub_model: 'gemini-4-helium-xhigh',
      orchestration_main_model: 'gemini-4-neon-high',
      orchestration_build_model: 'sonnet-high'
    };

    expect(inferTaskRoutingTier({ model: 'gemini-4-neon-high', model_tier: 'sub' }, settings)).toBe(
      'sub'
    );
    expect(
      inferTaskRoutingTier({ model: 'gemini-pro-orchestrator-neon', model_tier: null }, settings)
    ).toBe('orchestrator_neon');
    expect(
      inferTaskRoutingTier({ model: 'sonnet-high', model_tier: null }, settings)
    ).toBe('orchestrator_neon');
    expect(
      inferTaskRoutingTier({ model: 'gemini-4-helium-xhigh', model_tier: null }, settings)
    ).toBe('sub');
    expect(
      inferTaskRoutingTier({ model: 'gemini-4-neon-high', model_tier: null }, settings)
    ).toBe('main');
    expect(
      inferTaskRoutingTier({ model: 'gemini-4-carbon-high', model_tier: null }, settings)
    ).toBeNull();

    // Default settings keep all three Claude worker tiers distinct.
    expect(inferTaskRoutingTier({ model: 'sonnet-medium', model_tier: null }, {})).toBe('sub');
    expect(inferTaskRoutingTier({ model: 'sonnet-high', model_tier: null }, {})).toBe(
      'orchestrator_neon'
    );
    expect(inferTaskRoutingTier({ model: 'opus-high', model_tier: null }, {})).toBe('main');
    expect(inferTaskRoutingTier({ model: 'opus-orchestrator-high', model_tier: null }, {})).toBe(
      'orchestrator_neon'
    );
    expect(inferTaskRoutingTier({ model: 'opus-medium', model_tier: null }, {})).toBe(
      'modeling_3d'
    );
    expect(inferTaskRoutingTier({ model: 'opus-high', model_tier: '3d' }, {})).toBe('modeling_3d');
    expect(inferTaskRoutingTier({ model: 'opus-high', model_tier: '3d_modeling' }, {})).toBe(
      'modeling_3d'
    );
    expect(inferTaskRoutingTier({ model: 'opus-high', model_tier: 'three_d' }, {})).toBe(
      'modeling_3d'
    );
  });

  test('pickDefaultExpectedTier suggests an alternative tier', () => {
    expect(pickDefaultExpectedTier('main')).toBe('sub');
    expect(pickDefaultExpectedTier('sub')).toBe('main');
    expect(pickDefaultExpectedTier('orchestrator_neon')).toBe('main');
    expect(pickDefaultExpectedTier('modeling_3d')).toBe('main');
    expect(pickDefaultExpectedTier(null)).toBe('sub');
  });

  test('active thread switching defaults off for running and on for paused/waiting', () => {
    expect(canSwitchThreadModel('running')).toBe(true);
    expect(canSwitchThreadModel('queued')).toBe(true);
    expect(canSwitchThreadModel('needs_decision')).toBe(true);
    expect(canSwitchThreadModel('needs_approval')).toBe(true);
    expect(canSwitchThreadModel('completed')).toBe(false);
    expect(canSwitchThreadModel('failed')).toBe(false);
    expect(canSwitchThreadModel('cancelled')).toBe(false);

    expect(defaultSwitchActiveThread('running')).toBe(false);
    expect(defaultSwitchActiveThread('queued')).toBe(true);
    expect(defaultSwitchActiveThread('needs_decision')).toBe(true);
    expect(defaultSwitchActiveThread('needs_approval')).toBe(true);
  });

  test('clampContextMenuPosition keeps menu inside viewport with padding', () => {
    expect(
      clampContextMenuPosition({
        x: 980,
        y: 760,
        menuWidth: 200,
        menuHeight: 160,
        viewportWidth: 1000,
        viewportHeight: 800,
        pad: 8
      })
    ).toEqual({ left: 792, top: 632 });

    expect(
      clampContextMenuPosition({
        x: -20,
        y: 2,
        menuWidth: 200,
        menuHeight: 160,
        viewportWidth: 1000,
        viewportHeight: 800,
        pad: 8
      })
    ).toEqual({ left: 8, top: 8 });
  });

  test('formatting helpers produce clean labels and relative timestamps', () => {
    expect(formatRoutingTierLabel('sub')).toBe('Fast (sub)');
    expect(formatRoutingTierLabel('main')).toBe('Specs (main)');
    expect(formatRoutingTierLabel('orchestrator_neon')).toBe('Build');
    expect(formatRoutingTierLabel('modeling_3d')).toBe('3D modeling');

    const now = Date.parse('2026-12-21T15:00:00.000Z');
    expect(formatFeedbackRelativeTime('2026-12-21T14:59:40.000Z', now)).toBe('just now');
    expect(formatFeedbackRelativeTime('2026-12-21T14:45:00.000Z', now)).toBe('15m ago');
    expect(formatFeedbackRelativeTime('2026-12-21T12:00:00.000Z', now)).toBe('3h ago');
    expect(formatFeedbackRelativeTime('2026-12-19T15:00:00.000Z', now)).toBe('2d ago');
  });
});
