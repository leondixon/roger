import type { AgentComponentUpdate, AgentUpdateInfo, AgentUpdateOutcome } from './types';

export type UpdateBrand = 'claude' | 'gemini';

export interface AgentUpdateDisplay {
  outdated: AgentUpdateInfo[];
  brands: UpdateBrand[];
  label: string;
  tooltip: string;
  ariaLabel: string;
}

const BRAND_ORDER: Record<UpdateBrand, number> = {
  claude: 0,
  gemini: 1
};

function toBrand(raw: string): UpdateBrand | null {
  if (raw === 'claude') return 'claude';
  if (raw === 'gemini') return 'gemini';
  return null;
}

function componentDisplayName(agent: AgentUpdateInfo, comp: AgentComponentUpdate): string {
  if (comp.name === 'claude-agent-acp') return 'Claude ACP';
  if (comp.name === 'claude') return 'Claude Code';
  if (comp.name === 'agy') return 'Antigravity';
  return agent.name;
}

function formatVersionTransition(installed: string | null, latest: string | null): string {
  if (installed && latest) return `${installed} → ${latest}`;
  if (latest) return `→ ${latest}`;
  return 'update available';
}

export function formatAgentUpdateLine(agent: AgentUpdateInfo): string {
  const outdatedComponents = agent.components.filter((c) => c.update_available);
  if (outdatedComponents.length > 0) {
    return outdatedComponents
      .map(
        (c) =>
          `${componentDisplayName(agent, c)} ${formatVersionTransition(c.installed_version, c.latest_version)}`
      )
      .join(', ');
  }
  return `${agent.name} ${formatVersionTransition(agent.installed_version, agent.latest_version)}`;
}

export function deriveAgentUpdateDisplay(
  agents: AgentUpdateInfo[] | null | undefined,
  updating: boolean
): AgentUpdateDisplay | null {
  const outdated = (agents ?? [])
    .filter((a) => a.attached && a.update_available)
    .sort((a, b) => {
      const ba = toBrand(a.brand);
      const bb = toBrand(b.brand);
      const oa = ba ? BRAND_ORDER[ba] : 99;
      const ob = bb ? BRAND_ORDER[bb] : 99;
      return oa - ob;
    });

  if (outdated.length === 0) {
    return null;
  }

  const brands: UpdateBrand[] = [];
  for (const agent of outdated) {
    const brand = toBrand(agent.brand);
    if (brand && !brands.includes(brand)) {
      brands.push(brand);
    }
  }

  const names = outdated.map((a) => a.name).join(' and ');
  const details = outdated.map(formatAgentUpdateLine).join(' · ');

  if (updating) {
    return {
      outdated,
      brands,
      label: 'Updating…',
      tooltip: `Updating ${names}…`,
      ariaLabel: `Updating ${names}`
    };
  }

  return {
    outdated,
    brands,
    label: 'Update available',
    tooltip: `${details} — Click to update`,
    ariaLabel: `Update available for ${names}. ${details}`
  };
}

export function summarizeUpdateOutcomes(outcomes: AgentUpdateOutcome[]): {
  variant: 'success' | 'error' | 'info';
  message: string;
} {
  if (outcomes.length === 0) {
    return { variant: 'info', message: 'All attached ACP agents are up to date' };
  }

  const succeeded = outcomes.filter((o) => o.success);
  const failed = outcomes.filter((o) => !o.success);

  if (failed.length === 0) {
    const summary = succeeded
      .map((o) => (o.new_version ? `${o.name} (${o.new_version})` : o.name))
      .join(' & ');
    return { variant: 'success', message: `Updated ${summary}` };
  }

  if (succeeded.length === 0) {
    const errors = failed.map((o) => `${o.name}: ${o.detail}`).join(' · ');
    return { variant: 'error', message: `Update failed — ${errors}` };
  }

  const okPart = succeeded.map((o) => o.name).join(' & ');
  const failPart = failed.map((o) => `${o.name}: ${o.detail}`).join(' · ');
  return { variant: 'error', message: `Updated ${okPart}, but failed: ${failPart}` };
}
