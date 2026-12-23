import { teamAgents } from './buildTeam';
import { formatTaskModelLabel } from './models';
import type { IntegrationsModelsResponse, OrchTask, ProviderLimitsStatus } from './types';

export interface LimitToast {
  message: string;
  variant: 'info' | 'success' | 'warning';
}

type LimitedProvider = 'claude' | 'antigravity';

const PROVIDER_NAMES: Record<LimitedProvider, string> = { claude: 'Claude', antigravity: 'Antigravity' };

const PROFILE_LABELS: Record<LimitedProvider, string> = {
  claude: 'If Claude runs out',
  antigravity: 'If Antigravity runs out'
};

function limitedProvider(status: ProviderLimitsStatus): LimitedProvider | null {
  if (status.active_profile === 'claude_limit') return 'claude';
  if (status.active_profile === 'antigravity_limit') return 'antigravity';
  return null;
}

function limitPhrase(status: ProviderLimitsStatus, provider: LimitedProvider): string {
  if (provider === 'antigravity') return 'Antigravity is out of quota';
  return status.claude.in_credit_usage ? 'Claude is on credits' : 'Claude hit its limit';
}

export function activeLimitReason(status: ProviderLimitsStatus): string | null {
  const provider = limitedProvider(status);
  return provider ? limitPhrase(status, provider) : null;
}

export function formatLimitReset(resetsAt: string | null, nowMs: number): string | null {
  const parsed = resetsAt ? Date.parse(resetsAt) : NaN;
  if (!Number.isFinite(parsed) || parsed <= nowMs) return null;
  const reset = new Date(parsed);
  const time = reset
    .toLocaleTimeString('en-US', { hour: 'numeric', minute: '2-digit' })
    .replace('\u202f', ' ');
  if (reset.toDateString() === new Date(nowMs).toDateString()) return time;
  return `${reset.toLocaleDateString('en-US', { weekday: 'short' })} ${time}`;
}

function untilReset(status: ProviderLimitsStatus, provider: LimitedProvider, nowMs: number): string {
  const reset = formatLimitReset(status[provider].resets_at, nowMs);
  return reset ? ` until ${reset}` : '';
}

function allExhaustedMessage(status: ProviderLimitsStatus): string {
  if (status.claude.exhausted && status.antigravity.exhausted) {
    return 'Claude and Antigravity are both at their limits.';
  }
  const provider = status.antigravity.exhausted ? 'antigravity' : 'claude';
  return `${PROVIDER_NAMES[provider]} is at its limit and no other engine is ready.`;
}

export function limitTransitionToast(
  prev: ProviderLimitsStatus | null,
  next: ProviderLimitsStatus,
  nowMs = Date.now()
): LimitToast | null {
  if (!prev) return null;
  if (next.all_exhausted) {
    return prev.all_exhausted ? null : { message: allExhaustedMessage(next), variant: 'warning' };
  }
  if (next.active_profile === prev.active_profile) return null;
  const provider = limitedProvider(next);
  if (provider) {
    const until = untilReset(next, provider, nowMs);
    return {
      message: `${limitPhrase(next, provider)}. Using your fallback models${until}.`,
      variant: 'info'
    };
  }
  const previous = limitedProvider(prev);
  if (!previous || !next.auto_switch || next[previous].exhausted) return null;
  return {
    message: `${PROVIDER_NAMES[previous]} quota reset. Back to your default models.`,
    variant: 'success'
  };
}

export function activeProfileBanner(status: ProviderLimitsStatus, nowMs: number): string | null {
  if (status.all_exhausted) return allExhaustedMessage(status);
  const provider = limitedProvider(status);
  if (!provider) return null;
  const until = untilReset(status, provider, nowMs);
  return `Active now: using “${PROFILE_LABELS[provider]}” models${until}. ${limitPhrase(status, provider)}.`;
}

export function withStandingInNote(
  title: string,
  task: Pick<OrchTask, 'preferred_model'> | null | undefined,
  providerModels: IntegrationsModelsResponse | null = null
): string {
  const preferred = task?.preferred_model?.trim();
  if (!preferred) return title;
  return `${title} · Standing in for ${formatTaskModelLabel(preferred, providerModels) || preferred}`;
}

export function usesLimitedProvider(
  status: ProviderLimitsStatus | null,
  task: Pick<OrchTask, 'agent_id' | 'model'> | null | undefined
): boolean {
  const provider = status ? limitedProvider(status) : null;
  if (!provider || !task) return false;
  return teamAgents(task.agent_id, task.model).includes(provider === 'claude' ? 'claude' : 'agy');
}
