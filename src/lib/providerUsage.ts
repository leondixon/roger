import type {
  AntigravityQuotaBucket,
  AntigravityUsageResponse,
  IntegrationCheck,
  IntegrationsStatusResponse
} from './types';

export const USAGE_WARNING_PCT = 25;
export const USAGE_DANGER_PCT = 10;
export const USAGE_FOCUS_THROTTLE_MS = 2 * 60 * 1000;
export const USAGE_POLL_INTERVAL_MS = 5 * 60 * 1000;
export const FIVE_HOUR_WINDOW_MS = 5 * 60 * 60 * 1000;
export const WEEKLY_WINDOW_MS = 7 * 24 * 60 * 60 * 1000;

export type UsageProviderId = 'claude' | 'antigravity';
export type UsageTone = 'ok' | 'warning' | 'danger' | 'muted';
export type UsageWindowKey = '5h' | 'weekly' | 'other';
export type UsagePacingStatus = 'under' | 'on_pace' | 'over';

export interface UsagePacing {
  expectedRemainingPct: number;
  expectedUsedPct: number;
  actualRemainingPct: number;
  actualUsedPct: number;
  deltaPct: number;
  status: UsagePacingStatus;
  summary: string;
  shortLabel: string;
}

export interface UsageWindowSplit {
  key: UsageWindowKey;
  label: string;
  pct: number;
  remainingPct: number;
  tone: UsageTone;
  resetLabel: string | null;
  groupName: string | null;
  pacing: UsagePacing | null;
}

export interface UsageBucketView {
  id: string;
  name: string;
  window: string;
  remainingPct: number;
  usedPct: number;
  tone: UsageTone;
  resetLabel: string | null;
  pacing: UsagePacing | null;
}

export interface UsageGroupView {
  name: string;
  buckets: UsageBucketView[];
}

export interface ProviderUsageSummary {
  id: UsageProviderId;
  label: 'Claude' | 'Antigravity';
  brand: 'claude' | 'gemini';
  visible: boolean;
  state: 'ready' | 'loading' | 'unsynced' | 'error';
  headlinePct: number | null;
  headlineWindowLabel: string | null;
  tone: UsageTone;
  windows: UsageWindowSplit[];
  groups: UsageGroupView[];
  message: string | null;
  fetchedAtLabel: string | null;
  needsSettings: boolean;
}

const PROVIDER_META: Record<
  UsageProviderId,
  { label: 'Claude' | 'Antigravity'; brand: 'claude' | 'gemini'; unsyncedMessage: string }
> = {
  claude: {
    label: 'Claude',
    brand: 'claude',
    unsyncedMessage: 'Send a message with Claude to sync live usage.'
  },
  antigravity: {
    label: 'Antigravity',
    brand: 'gemini',
    unsyncedMessage: 'Usage data not available yet.'
  }
};

export function classifyUsageTone(remainingPct: number | null): UsageTone {
  if (remainingPct === null || !Number.isFinite(remainingPct)) return 'muted';
  if (remainingPct <= USAGE_DANGER_PCT) return 'danger';
  if (remainingPct <= USAGE_WARNING_PCT) return 'warning';
  return 'ok';
}

export function isResetExpired(resetTime: string | null | undefined, nowMs: number): boolean {
  const raw = resetTime?.trim();
  if (!raw) return false;
  const parsed = Date.parse(raw);
  return Number.isFinite(parsed) && parsed <= nowMs;
}

export function formatResetCountdown(
  resetTime: string | null | undefined,
  nowMs: number
): string | null {
  const raw = resetTime?.trim();
  if (!raw) return null;
  const parsed = Date.parse(raw);
  if (!Number.isFinite(parsed) || parsed <= nowMs) return null;
  const totalMinutes = Math.max(1, Math.ceil((parsed - nowMs) / 60_000));
  if (totalMinutes < 60) {
    return `Resets in ${totalMinutes}m`;
  }
  if (totalMinutes < 24 * 60) {
    const hours = Math.floor(totalMinutes / 60);
    const mins = totalMinutes % 60;
    return mins === 0 ? `Resets in ${hours}h` : `Resets in ${hours}h ${mins}m`;
  }
  const days = Math.floor(totalMinutes / (24 * 60));
  const hours = Math.floor((totalMinutes % (24 * 60)) / 60);
  return hours === 0 ? `Resets in ${days}d` : `Resets in ${days}d ${hours}h`;
}

export function formatFetchedAge(
  fetchedAt: string | null | undefined,
  nowMs: number
): string | null {
  const raw = fetchedAt?.trim();
  if (!raw) return null;
  const parsed = Date.parse(raw);
  if (!Number.isFinite(parsed)) return null;
  const diffSec = Math.max(0, Math.floor((nowMs - parsed) / 1000));
  if (diffSec < 45) return 'Updated just now';
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `Updated ${diffMin}m ago`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `Updated ${diffHr}h ago`;
  const diffDays = Math.floor(diffHr / 24);
  return `Updated ${diffDays}d ago`;
}

function clampPct(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.min(100, Math.max(0, value));
}

function classifyWindowString(window: string): '5h' | 'weekly' | 'model_weekly' | 'other' {
  const win = window.trim().toLowerCase();
  if (win === '5h' || win === 'pt5h' || win === 'five_hour' || win === '5-hour') return '5h';
  if (win === 'weekly' || win === 'p7d' || win === 'seven_day' || win === '7d') return 'weekly';
  if (win === 'model_weekly') return 'model_weekly';
  return 'other';
}

function classifyBucketWindow(
  bucket: AntigravityQuotaBucket
): '5h' | 'weekly' | 'model_weekly' | 'other' {
  return classifyWindowString(bucket.window);
}

function windowDurationMs(winKind: '5h' | 'weekly' | 'model_weekly' | 'other'): number | null {
  if (winKind === '5h') return FIVE_HOUR_WINDOW_MS;
  if (winKind === 'weekly' || winKind === 'model_weekly') return WEEKLY_WINDOW_MS;
  return null;
}

const PACING_SKEW_TOLERANCE_MS = 5 * 60 * 1000;

export function computeUsagePacing(params: {
  window: string;
  resetTime: string | null | undefined;
  remainingPct: number;
  usedPct?: number;
  nowMs: number;
}): UsagePacing | null {
  const { window, resetTime, remainingPct, nowMs } = params;
  const winKind = classifyWindowString(window);
  const durationMs = windowDurationMs(winKind);
  if (durationMs === null) return null;

  const rawReset = resetTime?.trim();
  if (!rawReset) return null;
  const resetMs = Date.parse(rawReset);
  if (!Number.isFinite(resetMs) || resetMs <= nowMs) return null;

  const remainingMs = resetMs - nowMs;
  if (remainingMs > durationMs + PACING_SKEW_TOLERANCE_MS) return null;

  const actualRemainingPct = clampPct(remainingPct);
  const actualUsedPct =
    params.usedPct !== undefined && Number.isFinite(params.usedPct)
      ? clampPct(params.usedPct)
      : clampPct(100 - actualRemainingPct);

  if (winKind === '5h' && (actualUsedPct <= 0 || actualRemainingPct >= 100)) {
    return null;
  }

  const remainingFraction = Math.min(1, Math.max(0, remainingMs / durationMs));
  const expectedRemainingPct = clampPct(remainingFraction * 100);
  const expectedUsedPct = clampPct(100 - expectedRemainingPct);
  const deltaPct = Math.round(actualUsedPct - expectedUsedPct);
  const status: UsagePacingStatus =
    Math.abs(deltaPct) <= 1 ? 'on_pace' : deltaPct > 0 ? 'over' : 'under';
  const expectedRounded = Math.round(expectedRemainingPct);
  const actualRounded = Math.round(actualRemainingPct);
  const summary =
    status === 'on_pace'
      ? `${actualRounded}% left vs ${expectedRounded}% expected (on pace)`
      : `${actualRounded}% left vs ${expectedRounded}% expected (${Math.abs(deltaPct)}% ${status} pace)`;

  return {
    expectedRemainingPct,
    expectedUsedPct,
    actualRemainingPct,
    actualUsedPct,
    deltaPct,
    status,
    summary,
    shortLabel: `Expected ${expectedRounded}% left`
  };
}

function formatFallbackSplitLabel(bucket: AntigravityQuotaBucket): string {
  return bucket.window.trim().toLowerCase() || bucket.name.trim() || bucket.id.trim() || 'limit';
}

function formatBucketWindowLabel(bucket: AntigravityQuotaBucket): string {
  const win = bucket.window.trim().toLowerCase();
  if (win === '5h') return '5h limit';
  if (win === 'weekly') return 'Weekly limit';
  return bucket.name.trim() || bucket.window.trim() || bucket.id.trim();
}

function messageNeedsSettings(message: string | null): boolean {
  if (!message) return false;
  return /not found|not signed in|sign(ed)? in|log ?in|authenticat/i.test(message);
}

export function summarizeProviderUsage(params: {
  id: UsageProviderId;
  integration?: IntegrationCheck | null;
  usage?: AntigravityUsageResponse | null;
  loading: boolean;
  error?: string | null;
  nowMs: number;
}): ProviderUsageSummary {
  const { id, integration, usage, loading, error, nowMs } = params;
  const meta = PROVIDER_META[id];
  const activeGroups: UsageGroupView[] = [];
  let minBucket: { bucket: AntigravityQuotaBucket; groupName: string } | null = null;
  let minFiveHour: { view: UsageBucketView; groupName: string } | null = null;
  let minWeekly: { view: UsageBucketView; groupName: string } | null = null;
  let minModelWeekly: { view: UsageBucketView; groupName: string } | null = null;

  if (usage?.available && Array.isArray(usage.groups)) {
    for (const group of usage.groups) {
      const buckets: UsageBucketView[] = [];
      for (const bucket of group.buckets ?? []) {
        if (isResetExpired(bucket.reset_time, nowMs)) continue;
        const remainingPct = clampPct(bucket.remaining_pct);
        const usedPct = clampPct(bucket.used_pct);
        const pacing = computeUsagePacing({
          window: bucket.window,
          resetTime: bucket.reset_time,
          remainingPct,
          usedPct,
          nowMs
        });
        const view: UsageBucketView = {
          id: bucket.id,
          name: bucket.name,
          window: bucket.window,
          remainingPct,
          usedPct,
          tone: classifyUsageTone(remainingPct),
          resetLabel: formatResetCountdown(bucket.reset_time, nowMs),
          pacing
        };
        buckets.push(view);
        if (!minBucket || remainingPct < clampPct(minBucket.bucket.remaining_pct)) {
          minBucket = { bucket, groupName: group.name };
        }
        const winKind = classifyBucketWindow(bucket);
        if (winKind === '5h') {
          if (!minFiveHour || remainingPct < minFiveHour.view.remainingPct) {
            minFiveHour = { view, groupName: group.name };
          }
        } else if (winKind === 'weekly') {
          if (!minWeekly || remainingPct < minWeekly.view.remainingPct) {
            minWeekly = { view, groupName: group.name };
          }
        } else if (winKind === 'model_weekly') {
          if (!minModelWeekly || remainingPct < minModelWeekly.view.remainingPct) {
            minModelWeekly = { view, groupName: group.name };
          }
        }
      }
      if (buckets.length > 0) {
        activeGroups.push({ name: group.name, buckets });
      }
    }
  }

  const hasLiveData = Boolean(usage?.available && activeGroups.length > 0 && minBucket);
  const connected = integration?.available === true;
  const visible = connected || hasLiveData;
  const fetchedAtLabel = formatFetchedAge(usage?.fetched_at, nowMs);

  if (hasLiveData && minBucket) {
    const remainingPct = clampPct(minBucket.bucket.remaining_pct);
    const windowText = formatBucketWindowLabel(minBucket.bucket);
    const headlineWindowLabel =
      activeGroups.length > 1 && minBucket.groupName
        ? `${minBucket.groupName} · ${windowText}`
        : windowText;
    const effectiveWeekly = minWeekly ?? minModelWeekly;
    const windows: UsageWindowSplit[] = [];
    if (minFiveHour) {
      windows.push({
        key: '5h',
        label: '5h',
        pct: Math.round(minFiveHour.view.remainingPct),
        remainingPct: minFiveHour.view.remainingPct,
        tone: minFiveHour.view.tone,
        resetLabel: minFiveHour.view.resetLabel,
        groupName: activeGroups.length > 1 ? minFiveHour.groupName : null,
        pacing: minFiveHour.view.pacing
      });
    } else if (effectiveWeekly) {
      windows.push({
        key: '5h',
        label: '5h',
        pct: 100,
        remainingPct: 100,
        tone: 'ok',
        resetLabel: null,
        groupName: null,
        pacing: null
      });
    }
    if (effectiveWeekly) {
      windows.push({
        key: 'weekly',
        label: 'weekly',
        pct: Math.round(effectiveWeekly.view.remainingPct),
        remainingPct: effectiveWeekly.view.remainingPct,
        tone: effectiveWeekly.view.tone,
        resetLabel: effectiveWeekly.view.resetLabel,
        groupName: activeGroups.length > 1 ? effectiveWeekly.groupName : null,
        pacing: effectiveWeekly.view.pacing
      });
    }
    if (windows.length === 0) {
      windows.push({
        key: 'other',
        label: formatFallbackSplitLabel(minBucket.bucket),
        pct: Math.round(remainingPct),
        remainingPct,
        tone: classifyUsageTone(remainingPct),
        resetLabel: formatResetCountdown(minBucket.bucket.reset_time, nowMs),
        groupName: activeGroups.length > 1 ? minBucket.groupName : null,
        pacing: computeUsagePacing({
          window: minBucket.bucket.window,
          resetTime: minBucket.bucket.reset_time,
          remainingPct,
          usedPct: clampPct(minBucket.bucket.used_pct),
          nowMs
        })
      });
    }
    return {
      id,
      label: meta.label,
      brand: meta.brand,
      visible,
      state: 'ready',
      headlinePct: Math.round(remainingPct),
      headlineWindowLabel: headlineWindowLabel || null,
      tone: classifyUsageTone(remainingPct),
      windows,
      groups: activeGroups,
      message: null,
      fetchedAtLabel,
      needsSettings: false
    };
  }

  if (loading && !usage) {
    return {
      id,
      label: meta.label,
      brand: meta.brand,
      visible,
      state: 'loading',
      headlinePct: null,
      headlineWindowLabel: null,
      tone: 'muted',
      windows: [],
      groups: [],
      message: 'Checking usage…',
      fetchedAtLabel: null,
      needsSettings: !connected
    };
  }

  const errorMessage = error?.trim() || usage?.error?.trim() || null;
  if (errorMessage) {
    return {
      id,
      label: meta.label,
      brand: meta.brand,
      visible,
      state: 'error',
      headlinePct: null,
      headlineWindowLabel: null,
      tone: 'muted',
      windows: [],
      groups: [],
      message: errorMessage,
      fetchedAtLabel,
      needsSettings: !connected || messageNeedsSettings(errorMessage)
    };
  }

  const unsyncedMessage = usage?.description?.trim() || meta.unsyncedMessage;
  return {
    id,
    label: meta.label,
    brand: meta.brand,
    visible,
    state: 'unsynced',
    headlinePct: null,
    headlineWindowLabel: null,
    tone: 'muted',
    windows: [],
    groups: [],
    message: unsyncedMessage,
    fetchedAtLabel,
    needsSettings: !connected
  };
}

export function buildVisibleProviderUsage(params: {
  integrations: IntegrationsStatusResponse | null;
  claudeUsage: AntigravityUsageResponse | null;
  claudeLoading: boolean;
  claudeError: string | null;
  antigravityUsage: AntigravityUsageResponse | null;
  antigravityLoading: boolean;
  antigravityError: string | null;
  nowMs: number;
}): ProviderUsageSummary[] {
  const summaries: ProviderUsageSummary[] = [
    summarizeProviderUsage({
      id: 'claude',
      integration: params.integrations?.claude_code ?? null,
      usage: params.claudeUsage,
      loading: params.claudeLoading,
      error: params.claudeError,
      nowMs: params.nowMs
    }),
    summarizeProviderUsage({
      id: 'antigravity',
      integration: params.integrations?.antigravity ?? null,
      usage: params.antigravityUsage,
      loading: params.antigravityLoading,
      error: params.antigravityError,
      nowMs: params.nowMs
    })
  ];
  return summaries.filter((item) => item.visible);
}

export function shouldRefreshUsageOnFocus(lastAttemptMs: number, nowMs: number): boolean {
  return nowMs - lastAttemptMs >= USAGE_FOCUS_THROTTLE_MS;
}

export function providerFromAgentId(
  agentId: string | null | undefined
): UsageProviderId | 'both' | null {
  const normalized = agentId?.trim().toLowerCase() ?? '';
  if (!normalized) return null;
  if (normalized === 'orchestration') return 'both';
  if (normalized === 'agy' || normalized === 'antigravity') return 'antigravity';
  if (normalized === 'claude' || normalized === 'claude-cli' || normalized === 'claude_code') {
    return 'claude';
  }
  return null;
}
