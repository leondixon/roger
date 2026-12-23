import { describe, expect, test } from 'bun:test';
import {
  activeLimitReason,
  activeProfileBanner,
  formatLimitReset,
  limitTransitionToast,
  usesLimitedProvider,
  withStandingInNote
} from '../src/lib/providerLimits';
import type { ProviderLimitState, ProviderLimitsStatus } from '../src/lib/types';

const now = new Date(2026, 11, 23, 12, 0).getTime();
const today = new Date(2026, 11, 23, 16, 0).toISOString();
const tomorrow = new Date(2026, 11, 24, 16, 0).toISOString();

const limit = (overrides: Partial<ProviderLimitState> = {}): ProviderLimitState => ({
  exhausted: false,
  in_credit_usage: false,
  reason: null,
  resets_at: null,
  detected_at: null,
  ...overrides
});

const choice = { agent: 'claude', model: 'sonnet-low' };

function status(overrides: Partial<ProviderLimitsStatus> = {}): ProviderLimitsStatus {
  return {
    auto_switch: true,
    claude: limit(),
    antigravity: limit(),
    active_profile: 'all',
    all_exhausted: false,
    effective: { dispatcher: choice, main: choice, build: choice, sub: choice },
    defaults: { claude_limit: null, antigravity_limit: null },
    ...overrides
  };
}

const claudeOut = (state: Partial<ProviderLimitState> = {}) =>
  status({
    active_profile: 'claude_limit',
    claude: limit({ exhausted: true, in_credit_usage: true, resets_at: today, ...state })
  });

const agyOut = status({
  active_profile: 'antigravity_limit',
  antigravity: limit({ exhausted: true, resets_at: tomorrow })
});

describe('formatLimitReset', () => {
  test('Given a reset today, then only the time shows', () => {
    expect(formatLimitReset(today, now)).toBe('4:00 PM');
  });

  test('Given a reset on another day, then the weekday is included', () => {
    expect(formatLimitReset(tomorrow, now)).toBe('Thu 4:00 PM');
  });

  test('Given no usable reset time, then there is nothing to show', () => {
    expect(formatLimitReset(null, now)).toBeNull();
    expect(formatLimitReset('soon', now)).toBeNull();
    expect(formatLimitReset(new Date(now - 1000).toISOString(), now)).toBeNull();
  });
});

describe('limitTransitionToast', () => {
  test('Given the first status, then nothing is announced', () => {
    expect(limitTransitionToast(null, claudeOut(), now)).toBeNull();
  });

  test('Given Claude goes into credit usage, then the fallback is announced once', () => {
    expect(limitTransitionToast(status(), claudeOut(), now)).toEqual({
      message: 'Claude is on credits. Using your fallback models until 4:00 PM.',
      variant: 'info'
    });
    expect(limitTransitionToast(claudeOut(), claudeOut(), now)).toBeNull();
  });

  test('Given a hard limit with no reset time, then no time is promised', () => {
    const next = claudeOut({ in_credit_usage: false, resets_at: null });
    expect(limitTransitionToast(status(), next, now)?.message).toBe(
      'Claude hit its limit. Using your fallback models.'
    );
  });

  test('Given Antigravity runs out, then it is named', () => {
    expect(limitTransitionToast(status(), agyOut, now)?.message).toBe(
      'Antigravity is out of quota. Using your fallback models until Thu 4:00 PM.'
    );
  });

  test('Given the limit clears, then the reset is announced', () => {
    expect(limitTransitionToast(claudeOut(), status(), now)).toEqual({
      message: 'Claude quota reset. Back to your default models.',
      variant: 'success'
    });
    expect(limitTransitionToast(agyOut, status(), now)?.message).toBe(
      'Antigravity quota reset. Back to your default models.'
    );
  });

  test('Given auto-switch is turned off while limited, then no reset is claimed', () => {
    const off = status({ auto_switch: false, claude: limit({ exhausted: true }) });
    expect(limitTransitionToast(claudeOut(), off, now)).toBeNull();
    const cleared = status({ auto_switch: false });
    expect(limitTransitionToast(claudeOut(), cleared, now)).toBeNull();
  });

  test('Given nothing can take over, then a warning shows once', () => {
    const both = status({
      all_exhausted: true,
      claude: limit({ exhausted: true }),
      antigravity: limit({ exhausted: true })
    });
    expect(limitTransitionToast(claudeOut(), both, now)).toEqual({
      message: 'Claude and Antigravity are both at their limits.',
      variant: 'warning'
    });
    expect(limitTransitionToast(both, both, now)).toBeNull();
    const only = status({ all_exhausted: true, antigravity: limit({ exhausted: true }) });
    expect(limitTransitionToast(status(), only, now)?.message).toBe(
      'Antigravity is at its limit and no other engine is ready.'
    );
  });
});

describe('active profile copy', () => {
  test('Given a fallback is running, then the banner says why and until when', () => {
    expect(activeProfileBanner(claudeOut(), now)).toBe(
      'Active now: using “If Claude runs out” models until 4:00 PM. Claude is on credits.'
    );
    expect(activeLimitReason(agyOut)).toBe('Antigravity is out of quota');
  });

  test('Given the default profile, then there is no banner', () => {
    expect(activeProfileBanner(status(), now)).toBeNull();
    expect(activeLimitReason(status())).toBeNull();
  });

  test('Given a thread on a stand-in model, then the tooltip names the preferred one', () => {
    expect(withStandingInNote('Sonnet', { preferred_model: 'claude-opus-4-1' })).toBe(
      'Sonnet · Standing in for Claude Opus 4.1'
    );
    expect(withStandingInNote('Sonnet', { preferred_model: null })).toBe('Sonnet');
  });
});

describe('usesLimitedProvider', () => {
  const geminiOut = status({ active_profile: 'antigravity_limit' });

  test('Given a mixed team, then its writer counts as well as its lead', () => {
    const team = { agent_id: 'claude', model: 'orchestrator:opus-high+gemini-helium-high' };
    expect(usesLimitedProvider(geminiOut, team)).toBe(true);
    expect(usesLimitedProvider(status({ active_profile: 'claude_limit' }), team)).toBe(true);
  });

  test('Given a thread on the other engine, or no limit, then it is false', () => {
    expect(usesLimitedProvider(geminiOut, { agent_id: 'claude', model: 'opus-high' })).toBe(false);
    expect(usesLimitedProvider(status(), { agent_id: 'agy', model: 'gemini-helium-high' })).toBe(false);
    expect(usesLimitedProvider(null, null)).toBe(false);
  });
});
