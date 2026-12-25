import { describe, expect, test } from 'bun:test';
import {
  USAGE_FOCUS_THROTTLE_MS,
  buildVisibleProviderUsage,
  classifyUsageTone,
  computeUsagePacing,
  formatFetchedAge,
  formatResetCountdown,
  isResetExpired,
  providerFromAgentId,
  shouldRefreshUsageOnFocus,
  summarizeProviderUsage
} from '../src/lib/providerUsage';
import type {
  AntigravityUsageResponse,
  IntegrationCheck,
  IntegrationsStatusResponse
} from '../src/lib/types';

const NOW = Date.parse('2026-12-23T19:40:00.000Z');

function isoOffset(msOffset: number): string {
  return new Date(NOW + msOffset).toISOString();
}

function makeIntegration(
  id: string,
  available: boolean,
  detail = available ? 'Connected' : 'Not signed in'
): IntegrationCheck {
  return {
    id,
    name: id === 'claude_code' ? 'Claude Code' : 'Antigravity',
    available,
    active_transport: available ? 'acp' : 'none',
    version: available ? '1.0.0' : null,
    detail,
    binary_path: available ? '/usr/local/bin/cli' : null
  };
}

function makeUsage(
  groups: AntigravityUsageResponse['groups'],
  overrides: Partial<AntigravityUsageResponse> = {}
): AntigravityUsageResponse {
  return {
    available: true,
    description: null,
    groups,
    fetched_at: isoOffset(-30_000),
    error: null,
    ...overrides
  };
}

describe('classifyUsageTone', () => {
  test('applies ok, warning, danger, and muted thresholds', () => {
    expect(classifyUsageTone(null)).toBe('muted');
    expect(classifyUsageTone(Number.NaN)).toBe('muted');
    expect(classifyUsageTone(0)).toBe('danger');
    expect(classifyUsageTone(10)).toBe('danger');
    expect(classifyUsageTone(10.1)).toBe('warning');
    expect(classifyUsageTone(25)).toBe('warning');
    expect(classifyUsageTone(25.1)).toBe('ok');
    expect(classifyUsageTone(100)).toBe('ok');
  });
});

describe('reset and freshness formatting', () => {
  test('detects expired reset times', () => {
    expect(isResetExpired(null, NOW)).toBe(false);
    expect(isResetExpired('', NOW)).toBe(false);
    expect(isResetExpired('not-a-date', NOW)).toBe(false);
    expect(isResetExpired(isoOffset(-1), NOW)).toBe(true);
    expect(isResetExpired(isoOffset(0), NOW)).toBe(true);
    expect(isResetExpired(isoOffset(60_000), NOW)).toBe(false);
  });

  test('formats relative reset countdowns', () => {
    expect(formatResetCountdown(null, NOW)).toBeNull();
    expect(formatResetCountdown(isoOffset(-5_000), NOW)).toBeNull();
    expect(formatResetCountdown(isoOffset(30_000), NOW)).toBe('Resets in 1m');
    expect(formatResetCountdown(isoOffset(42 * 60_000), NOW)).toBe('Resets in 42m');
    expect(formatResetCountdown(isoOffset(3 * 3_600_000), NOW)).toBe('Resets in 3h');
    expect(formatResetCountdown(isoOffset((3 * 60 + 18) * 60_000), NOW)).toBe('Resets in 3h 18m');
    expect(formatResetCountdown(isoOffset(2 * 86_400_000), NOW)).toBe('Resets in 2d');
    expect(formatResetCountdown(isoOffset((4 * 24 + 8) * 3_600_000), NOW)).toBe('Resets in 4d 8h');
  });

  test('formats fetched age', () => {
    expect(formatFetchedAge(null, NOW)).toBeNull();
    expect(formatFetchedAge('bad', NOW)).toBeNull();
    expect(formatFetchedAge(isoOffset(-10_000), NOW)).toBe('Updated just now');
    expect(formatFetchedAge(isoOffset(-4 * 60_000), NOW)).toBe('Updated 4m ago');
    expect(formatFetchedAge(isoOffset(-2 * 3_600_000), NOW)).toBe('Updated 2h ago');
    expect(formatFetchedAge(isoOffset(-3 * 86_400_000), NOW)).toBe('Updated 3d ago');
  });
});

describe('summarizeProviderUsage', () => {
  test('picks the lowest remaining pct across multiple groups and buckets', () => {
    const usage = makeUsage([
      {
        name: 'Gemini Models',
        description: null,
        buckets: [
          {
            id: 'gemini-5h',
            name: '5-hour limit',
            window: '5h',
            remaining_fraction: 0.94,
            remaining_pct: 94,
            used_pct: 6,
            reset_time: isoOffset(3 * 3_600_000),
            description: null
          },
          {
            id: 'gemini-weekly',
            name: 'Weekly limit',
            window: 'weekly',
            remaining_fraction: 0.624,
            remaining_pct: 62.4,
            used_pct: 37.6,
            reset_time: isoOffset(4 * 86_400_000),
            description: null
          }
        ]
      },
      {
        name: 'Claude and GPT models',
        description: null,
        buckets: [
          {
            id: '3p-weekly',
            name: 'Weekly limit',
            window: 'weekly',
            remaining_fraction: 0.22,
            remaining_pct: 22,
            used_pct: 78,
            reset_time: isoOffset(2 * 86_400_000),
            description: null
          }
        ]
      }
    ]);

    const summary = summarizeProviderUsage({
      id: 'antigravity',
      integration: makeIntegration('antigravity', true),
      usage,
      loading: false,
      nowMs: NOW
    });

    expect(summary.visible).toBe(true);
    expect(summary.state).toBe('ready');
    expect(summary.headlinePct).toBe(22);
    expect(summary.tone).toBe('warning');
    expect(summary.headlineWindowLabel).toBe('Claude and GPT models · Weekly limit');
    expect(summary.windows).toEqual([
      {
        key: '5h',
        label: '5h',
        pct: 94,
        remainingPct: 94,
        tone: 'ok',
        resetLabel: 'Resets in 3h',
        groupName: 'Gemini Models',
        pacing: {
          expectedRemainingPct: 60,
          expectedUsedPct: 40,
          actualRemainingPct: 94,
          actualUsedPct: 6,
          deltaPct: -34,
          status: 'under',
          summary: '94% left vs 60% expected (34% under pace)',
          shortLabel: 'Expected 60% left'
        }
      },
      {
        key: 'weekly',
        label: 'weekly',
        pct: 22,
        remainingPct: 22,
        tone: 'warning',
        resetLabel: 'Resets in 2d',
        groupName: 'Claude and GPT models',
        pacing: {
          expectedRemainingPct: (2 / 7) * 100,
          expectedUsedPct: 100 - (2 / 7) * 100,
          actualRemainingPct: 22,
          actualUsedPct: 78,
          deltaPct: 7,
          status: 'over',
          summary: '22% left vs 29% expected (7% over pace)',
          shortLabel: 'Expected 29% left'
        }
      }
    ]);
    expect(summary.groups).toHaveLength(2);
    expect(summary.fetchedAtLabel).toBe('Updated just now');
    expect(summary.needsSettings).toBe(false);
  });

  test('orders 5h before weekly even when raw buckets arrive weekly first and assigns independent tones', () => {
    const usage = makeUsage([
      {
        name: 'Claude',
        description: null,
        buckets: [
          {
            id: 'claude-weekly',
            name: 'Weekly limit',
            window: 'P7D',
            remaining_fraction: 0.84,
            remaining_pct: 84,
            used_pct: 16,
            reset_time: isoOffset(5 * 86_400_000),
            description: null
          },
          {
            id: 'claude-5h',
            name: '5-hour limit',
            window: 'PT5H',
            remaining_fraction: 0.08,
            remaining_pct: 8,
            used_pct: 92,
            reset_time: isoOffset(45 * 60_000),
            description: null
          }
        ]
      }
    ]);

    const summary = summarizeProviderUsage({
      id: 'claude',
      integration: makeIntegration('claude_code', true),
      usage,
      loading: false,
      nowMs: NOW
    });

    expect(summary.windows).toEqual([
      {
        key: '5h',
        label: '5h',
        pct: 8,
        remainingPct: 8,
        tone: 'danger',
        resetLabel: 'Resets in 45m',
        groupName: null,
        pacing: {
          expectedRemainingPct: 15,
          expectedUsedPct: 85,
          actualRemainingPct: 8,
          actualUsedPct: 92,
          deltaPct: 7,
          status: 'over',
          summary: '8% left vs 15% expected (7% over pace)',
          shortLabel: 'Expected 15% left'
        }
      },
      {
        key: 'weekly',
        label: 'weekly',
        pct: 84,
        remainingPct: 84,
        tone: 'ok',
        resetLabel: 'Resets in 5d',
        groupName: null,
        pacing: {
          expectedRemainingPct: (5 / 7) * 100,
          expectedUsedPct: 100 - (5 / 7) * 100,
          actualRemainingPct: 84,
          actualUsedPct: 16,
          deltaPct: -13,
          status: 'under',
          summary: '84% left vs 71% expected (13% under pace)',
          shortLabel: 'Expected 71% left'
        }
      }
    ]);
  });

  test('handles single-window, expired-window, model_weekly fallback, and non-standard window splits', () => {
    const only5h = summarizeProviderUsage({
      id: 'claude',
      integration: makeIntegration('claude_code', true),
      usage: makeUsage([
        {
          name: 'Claude',
          description: null,
          buckets: [
            {
              id: 'claude-5h',
              name: '5-hour limit',
              window: '5h',
              remaining_fraction: 0.77,
              remaining_pct: 77,
              used_pct: 23,
              reset_time: isoOffset(2 * 3_600_000),
              description: null
            }
          ]
        }
      ]),
      loading: false,
      nowMs: NOW
    });
    expect(only5h.windows.map((w) => [w.key, w.label, w.pct])).toEqual([['5h', '5h', 77]]);

    const onlyWeekly = summarizeProviderUsage({
      id: 'antigravity',
      integration: makeIntegration('antigravity', true),
      usage: makeUsage([
        {
          name: 'Claude and GPT models',
          description: null,
          buckets: [
            {
              id: '3p-weekly',
              name: 'Weekly limit',
              window: 'weekly',
              remaining_fraction: 0.65,
              remaining_pct: 65,
              used_pct: 35,
              reset_time: isoOffset(3 * 86_400_000),
              description: null
            }
          ]
        }
      ]),
      loading: false,
      nowMs: NOW
    });
    expect(onlyWeekly.windows).toEqual([
      {
        key: '5h',
        label: '5h',
        pct: 100,
        remainingPct: 100,
        tone: 'ok',
        resetLabel: null,
        groupName: null,
        pacing: null
      },
      {
        key: 'weekly',
        label: 'weekly',
        pct: 65,
        remainingPct: 65,
        tone: 'ok',
        resetLabel: 'Resets in 3d',
        groupName: null,
        pacing: {
          expectedRemainingPct: (3 / 7) * 100,
          expectedUsedPct: 100 - (3 / 7) * 100,
          actualRemainingPct: 65,
          actualUsedPct: 35,
          deltaPct: -22,
          status: 'under',
          summary: '65% left vs 43% expected (22% under pace)',
          shortLabel: 'Expected 43% left'
        }
      }
    ]);

    const expired5hLeavesWeekly = summarizeProviderUsage({
      id: 'claude',
      integration: makeIntegration('claude_code', true),
      usage: makeUsage([
        {
          name: 'Claude',
          description: null,
          buckets: [
            {
              id: 'claude-5h',
              name: '5-hour limit',
              window: '5h',
              remaining_fraction: 0.1,
              remaining_pct: 10,
              used_pct: 90,
              reset_time: isoOffset(-1_000),
              description: null
            },
            {
              id: 'claude-weekly',
              name: 'Weekly limit',
              window: 'weekly',
              remaining_fraction: 0.52,
              remaining_pct: 52,
              used_pct: 48,
              reset_time: isoOffset(4 * 86_400_000),
              description: null
            }
          ]
        }
      ]),
      loading: false,
      nowMs: NOW
    });
    expect(expired5hLeavesWeekly.windows.map((w) => [w.key, w.label, w.pct, w.tone])).toEqual([
      ['5h', '5h', 100, 'ok'],
      ['weekly', 'weekly', 52, 'ok']
    ]);

    const primaryWeeklyPreferred = summarizeProviderUsage({
      id: 'claude',
      integration: makeIntegration('claude_code', true),
      usage: makeUsage([
        {
          name: 'Claude',
          description: null,
          buckets: [
            {
              id: 'claude-weekly',
              name: 'Weekly limit',
              window: 'weekly',
              remaining_fraction: 0.72,
              remaining_pct: 72,
              used_pct: 28,
              reset_time: isoOffset(4 * 86_400_000),
              description: null
            },
            {
              id: 'claude-model-seven_day_opus',
              name: 'Opus weekly',
              window: 'model_weekly',
              remaining_fraction: 0.15,
              remaining_pct: 15,
              used_pct: 85,
              reset_time: isoOffset(4 * 86_400_000),
              description: null
            }
          ]
        }
      ]),
      loading: false,
      nowMs: NOW
    });
    expect(primaryWeeklyPreferred.windows.map((w) => [w.key, w.label, w.pct, w.tone])).toEqual([
      ['5h', '5h', 100, 'ok'],
      ['weekly', 'weekly', 72, 'ok']
    ]);

    const modelWeeklyFallback = summarizeProviderUsage({
      id: 'claude',
      integration: makeIntegration('claude_code', true),
      usage: makeUsage([
        {
          name: 'Claude',
          description: null,
          buckets: [
            {
              id: 'claude-model-seven_day_opus',
              name: 'Opus weekly',
              window: 'model_weekly',
              remaining_fraction: 0.24,
              remaining_pct: 24,
              used_pct: 76,
              reset_time: isoOffset(4 * 86_400_000),
              description: null
            }
          ]
        }
      ]),
      loading: false,
      nowMs: NOW
    });
    expect(modelWeeklyFallback.windows.map((w) => [w.key, w.label, w.pct, w.tone])).toEqual([
      ['5h', '5h', 100, 'ok'],
      ['weekly', 'weekly', 24, 'warning']
    ]);

    const monthlyFallback = summarizeProviderUsage({
      id: 'claude',
      integration: makeIntegration('claude_code', true),
      usage: makeUsage([
        {
          name: 'Claude',
          description: null,
          buckets: [
            {
              id: 'claude-extra-usage',
              name: 'Extra usage',
              window: 'monthly',
              remaining_fraction: 0.4,
              remaining_pct: 40,
              used_pct: 60,
              reset_time: isoOffset(12 * 86_400_000),
              description: null
            }
          ]
        }
      ]),
      loading: false,
      nowMs: NOW
    });
    expect(monthlyFallback.windows.map((w) => [w.key, w.label, w.pct, w.tone])).toEqual([
      ['other', 'monthly', 40, 'ok']
    ]);
  });

  test('drops expired buckets and falls back to unsynced when all expire', () => {
    const expiredUsage = makeUsage([
      {
        name: 'Claude',
        description: null,
        buckets: [
          {
            id: 'claude-5h',
            name: '5-hour limit',
            window: '5h',
            remaining_fraction: 0.05,
            remaining_pct: 5,
            used_pct: 95,
            reset_time: isoOffset(-60_000),
            description: null
          }
        ]
      }
    ]);

    const summary = summarizeProviderUsage({
      id: 'claude',
      integration: makeIntegration('claude_code', true),
      usage: expiredUsage,
      loading: false,
      nowMs: NOW
    });

    expect(summary.visible).toBe(true);
    expect(summary.state).toBe('unsynced');
    expect(summary.headlinePct).toBeNull();
    expect(summary.tone).toBe('muted');
    expect(summary.windows).toEqual([]);
    expect(summary.message).toBe('Send a message with Claude to sync live usage.');
  });

  test('handles visibility, loading, unsynced, and error states', () => {
    const disconnected = summarizeProviderUsage({
      id: 'claude',
      integration: makeIntegration('claude_code', false),
      usage: null,
      loading: false,
      nowMs: NOW
    });
    expect(disconnected.visible).toBe(false);

    const loading = summarizeProviderUsage({
      id: 'antigravity',
      integration: makeIntegration('antigravity', true),
      usage: null,
      loading: true,
      nowMs: NOW
    });
    expect(loading.visible).toBe(true);
    expect(loading.state).toBe('loading');
    expect(loading.headlinePct).toBeNull();
    expect(loading.windows).toEqual([]);

    const errored = summarizeProviderUsage({
      id: 'antigravity',
      integration: makeIntegration('antigravity', true),
      usage: makeUsage([], { available: false, error: 'Timed out after 10s' }),
      loading: false,
      error: 'Timed out after 10s',
      nowMs: NOW
    });
    expect(errored.visible).toBe(true);
    expect(errored.state).toBe('error');
    expect(errored.windows).toEqual([]);
    expect(errored.message).toBe('Timed out after 10s');
    expect(errored.needsSettings).toBe(false);

    const integrations: IntegrationsStatusResponse = {
      claude_code: makeIntegration('claude_code', true),
      antigravity: makeIntegration('antigravity', false)
    };
    const visible = buildVisibleProviderUsage({
      integrations,
      claudeUsage: makeUsage([], {
        available: false,
        description: 'Send a message with Claude to sync live usage.'
      }),
      claudeLoading: false,
      claudeError: null,
      antigravityUsage: null,
      antigravityLoading: false,
      antigravityError: null,
      nowMs: NOW
    });
    expect(visible).toHaveLength(1);
    expect(visible[0].id).toBe('claude');
    expect(visible[0].state).toBe('unsynced');
  });

  test('hides both providers when neither is connected or cached', () => {
    const visible = buildVisibleProviderUsage({
      integrations: {
        claude_code: makeIntegration('claude_code', false),
        antigravity: makeIntegration('antigravity', false)
      },
      claudeUsage: null,
      claudeLoading: false,
      claudeError: null,
      antigravityUsage: null,
      antigravityLoading: false,
      antigravityError: null,
      nowMs: NOW
    });
    expect(visible).toEqual([]);
  });
});

describe('computeUsagePacing', () => {
  test('computes linear under, on_pace, and over states for 5h and weekly windows', () => {
    expect(
      computeUsagePacing({
        window: '5h',
        resetTime: isoOffset(3 * 3_600_000),
        remainingPct: 84,
        usedPct: 16,
        nowMs: NOW
      })
    ).toEqual({
      expectedRemainingPct: 60,
      expectedUsedPct: 40,
      actualRemainingPct: 84,
      actualUsedPct: 16,
      deltaPct: -24,
      status: 'under',
      summary: '84% left vs 60% expected (24% under pace)',
      shortLabel: 'Expected 60% left'
    });

    expect(
      computeUsagePacing({
        window: 'PT5H',
        resetTime: isoOffset(2.5 * 3_600_000),
        remainingPct: 49,
        usedPct: 51,
        nowMs: NOW
      })?.status
    ).toBe('on_pace');

    expect(
      computeUsagePacing({
        window: 'weekly',
        resetTime: isoOffset(3.5 * 86_400_000),
        remainingPct: 20,
        usedPct: 80,
        nowMs: NOW
      })
    ).toEqual({
      expectedRemainingPct: 50,
      expectedUsedPct: 50,
      actualRemainingPct: 20,
      actualUsedPct: 80,
      deltaPct: 30,
      status: 'over',
      summary: '20% left vs 50% expected (30% over pace)',
      shortLabel: 'Expected 50% left'
    });

    expect(
      computeUsagePacing({
        window: 'model_weekly',
        resetTime: isoOffset(3.5 * 86_400_000),
        remainingPct: 50,
        usedPct: 50,
        nowMs: NOW
      })?.status
    ).toBe('on_pace');
  });

  test('returns null when window is missing, unknown, expired, beyond duration, or unstarted 5h', () => {
    expect(
      computeUsagePacing({
        window: 'monthly',
        resetTime: isoOffset(10 * 86_400_000),
        remainingPct: 40,
        usedPct: 60,
        nowMs: NOW
      })
    ).toBeNull();

    expect(
      computeUsagePacing({
        window: '5h',
        resetTime: null,
        remainingPct: 80,
        usedPct: 20,
        nowMs: NOW
      })
    ).toBeNull();

    expect(
      computeUsagePacing({
        window: '5h',
        resetTime: 'invalid',
        remainingPct: 80,
        usedPct: 20,
        nowMs: NOW
      })
    ).toBeNull();

    expect(
      computeUsagePacing({
        window: '5h',
        resetTime: isoOffset(-1_000),
        remainingPct: 80,
        usedPct: 20,
        nowMs: NOW
      })
    ).toBeNull();

    expect(
      computeUsagePacing({
        window: '5h',
        resetTime: isoOffset(6 * 3_600_000),
        remainingPct: 80,
        usedPct: 20,
        nowMs: NOW
      })
    ).toBeNull();

    expect(
      computeUsagePacing({
        window: '5h',
        resetTime: isoOffset(3 * 3_600_000),
        remainingPct: 100,
        usedPct: 0,
        nowMs: NOW
      })
    ).toBeNull();
  });

  test('still computes pacing on an active weekly window with 0% used', () => {
    const pacing = computeUsagePacing({
      window: 'weekly',
      resetTime: isoOffset(3.5 * 86_400_000),
      remainingPct: 100,
      usedPct: 0,
      nowMs: NOW
    });
    expect(pacing).not.toBeNull();
    expect(pacing?.expectedRemainingPct).toBe(50);
    expect(pacing?.status).toBe('under');
  });
});

describe('refresh throttle and agent mapping', () => {
  test('throttles focus refreshes to 2 minutes', () => {
    expect(shouldRefreshUsageOnFocus(NOW - USAGE_FOCUS_THROTTLE_MS + 1, NOW)).toBe(false);
    expect(shouldRefreshUsageOnFocus(NOW - USAGE_FOCUS_THROTTLE_MS, NOW)).toBe(true);
  });

  test('maps agent IDs to usage providers', () => {
    expect(providerFromAgentId('agy')).toBe('antigravity');
    expect(providerFromAgentId('antigravity')).toBe('antigravity');
    expect(providerFromAgentId('claude')).toBe('claude');
    expect(providerFromAgentId('claude-cli')).toBe('claude');
    expect(providerFromAgentId('claude_code')).toBe('claude');
    expect(providerFromAgentId('orchestration')).toBe('both');
    expect(providerFromAgentId('unknown')).toBeNull();
    expect(providerFromAgentId('')).toBeNull();
  });
});
