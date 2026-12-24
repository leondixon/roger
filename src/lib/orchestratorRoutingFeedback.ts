import { agentForModel, parseBuildTeam } from './buildTeam';
import {
  DEFAULT_STAGE2_BUILD_AGENT,
  DEFAULT_STAGE2_BUILD_MODEL,
  formatCompactTaskModelLabel,
  formatTaskModelLabel,
  resolveDirectBuildModel,
  STAGE2_ORCHESTRATOR_NEON_MODEL
} from './models';
import type {
  AppSettings,
  IntegrationsModelsResponse,
  OrchModelTier,
  OrchTask,
  OrchTaskStatus
} from './types';

export interface RoutingTierCardOption {
  tier: OrchModelTier;
  title: string;
  shortTitle: string;
  description: string;
  agentId: string;
  modelId: string;
  compactModelLabel: string;
  fullModelLabel: string;
}

export interface RoutingReasonPreset {
  id: string;
  label: string;
  reason: string;
  suggestedTier?: OrchModelTier;
}

export const ROUTING_REASON_PRESETS: RoutingReasonPreset[] = [
  {
    id: 'lookup',
    label: 'Simple lookup / triage',
    reason: "Simple lookup or triage — doesn't need deep reasoning",
    suggestedTier: 'sub'
  },
  {
    id: 'deep_reasoning',
    label: 'Needs deeper reasoning',
    reason: 'Complex or stateful task — needs deep reasoning on main tier',
    suggestedTier: 'main'
  },
  {
    id: 'overkill',
    label: 'Overkill for small edit',
    reason: 'Small mechanical tweak — fast sub tier is sufficient',
    suggestedTier: 'sub'
  },
  {
    id: 'direct_build',
    label: 'Well-specced build',
    reason: 'Explicit spec — route directly to the Build tier',
    suggestedTier: 'orchestrator_neon'
  }
];

export function normalizeOrchModelTier(raw: string | null | undefined): OrchModelTier | null {
  const cleaned = (raw ?? '').trim().toLowerCase().replace(/-/g, '_');
  if (
    cleaned === 'sub' ||
    cleaned === 'main' ||
    cleaned === 'orchestrator_neon' ||
    cleaned === 'chat'
  ) {
    return cleaned;
  }
  if (cleaned === 'build') {
    return 'orchestrator_neon';
  }
  return null;
}

export function formatRoutingTierLabel(tier: string | null | undefined): string {
  switch (normalizeOrchModelTier(tier)) {
    case 'sub':
      return 'Fast (sub)';
    case 'main':
      return 'Specs (main)';
    case 'orchestrator_neon':
      return 'Build';
    case 'chat':
      return 'Chat';
    default:
      return tier?.trim() || 'Custom';
  }
}

export function resolveConfiguredTierOptions(
  settings: Partial<AppSettings>,
  providerModels: IntegrationsModelsResponse | null
): RoutingTierCardOption[] {
  const subModel = (settings.orchestration_sub_model || '').trim() || 'sonnet-medium';
  const subAgent = (settings.orchestration_sub_agent || '').trim() || 'claude';
  const mainModel = (settings.orchestration_main_model || '').trim() || 'opus-high';
  const mainAgent = (settings.orchestration_main_agent || '').trim() || 'claude';
  const chatModel = (settings.orchestration_chat_model || '').trim() || 'gemini-4-helium-high';
  const chatAgent = (settings.orchestration_chat_agent || '').trim() || 'agy';
  const savedBuildModel =
    (settings.orchestration_build_model || '').trim() || DEFAULT_STAGE2_BUILD_MODEL;
  const buildModel = resolveDirectBuildModel(savedBuildModel);
  const team = parseBuildTeam(savedBuildModel);
  const buildAgent = team
    ? agentForModel(team.writer)
    : (settings.orchestration_build_agent || '').trim() || DEFAULT_STAGE2_BUILD_AGENT;

  const make = (
    tier: OrchModelTier,
    title: string,
    shortTitle: string,
    description: string,
    agentId: string,
    modelId: string
  ): RoutingTierCardOption => {
    const compact = formatCompactTaskModelLabel(modelId, providerModels);
    return {
      tier,
      title,
      shortTitle,
      description,
      agentId,
      modelId,
      compactModelLabel: compact?.label || modelId,
      fullModelLabel: compact?.fullLabel || formatTaskModelLabel(modelId, providerModels) || modelId
    };
  };

  return [
    make('sub', 'Fast (sub)', 'Fast', 'Lookups, triage, audits', subAgent, subModel),
    make('main', 'Specs (main)', 'Specs', 'Plans, complex bugs', mainAgent, mainModel),
    make('orchestrator_neon', 'Build', 'Build', 'Direct implementation', buildAgent, buildModel),
    make('chat', 'Chat', 'Chat', 'Slack questions, writing', chatAgent, chatModel)
  ];
}

export function inferTaskRoutingTier(
  task: Pick<OrchTask, 'model' | 'model_tier'>,
  settings: Partial<AppSettings>
): OrchModelTier | null {
  const explicit = normalizeOrchModelTier(task.model_tier);
  if (explicit) return explicit;

  const model = (task.model || '').trim().toLowerCase();
  if (!model) return null;
  if (model === STAGE2_ORCHESTRATOR_NEON_MODEL || model.includes('orchestrator')) {
    return 'orchestrator_neon';
  }
  const subModel = (settings.orchestration_sub_model || 'sonnet-medium').trim().toLowerCase();
  const mainModel = (settings.orchestration_main_model || 'opus-high').trim().toLowerCase();
  const buildModel = resolveDirectBuildModel(
    (settings.orchestration_build_model || DEFAULT_STAGE2_BUILD_MODEL).trim().toLowerCase()
  );
  if (model === buildModel && buildModel !== mainModel && buildModel !== subModel) {
    return 'orchestrator_neon';
  }
  if (model === subModel) return 'sub';
  if (model === mainModel) return 'main';
  if (model.includes('helium') || model.includes('haiku')) return 'sub';
  return null;
}

export function pickDefaultExpectedTier(actualTier: OrchModelTier | null): OrchModelTier {
  if (actualTier === 'sub') return 'main';
  if (actualTier === 'main') return 'sub';
  if (actualTier === 'orchestrator_neon') return 'main';
  return 'sub';
}

export function canSwitchThreadModel(status: OrchTaskStatus): boolean {
  return (
    status === 'queued' ||
    status === 'running' ||
    status === 'needs_decision' ||
    status === 'needs_approval'
  );
}

/** Off by default for actively running turns (never interrupt accidentally); on by default when paused/waiting. */
export function defaultSwitchActiveThread(status: OrchTaskStatus): boolean {
  return status === 'queued' || status === 'needs_decision' || status === 'needs_approval';
}

export function clampContextMenuPosition(params: {
  x: number;
  y: number;
  menuWidth: number;
  menuHeight: number;
  viewportWidth: number;
  viewportHeight: number;
  pad?: number;
}): { left: number; top: number } {
  const pad = params.pad ?? 8;
  const maxLeft = Math.max(pad, params.viewportWidth - params.menuWidth - pad);
  const maxTop = Math.max(pad, params.viewportHeight - params.menuHeight - pad);
  return {
    left: Math.max(pad, Math.min(params.x, maxLeft)),
    top: Math.max(pad, Math.min(params.y, maxTop))
  };
}

export function formatFeedbackRelativeTime(iso: string, nowMs = Date.now()): string {
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return '';
  const diffSec = Math.max(0, Math.floor((nowMs - ts) / 1000));
  if (diffSec < 45) return 'just now';
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  if (days < 7) return `${days}d ago`;
  return new Date(ts).toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
}
