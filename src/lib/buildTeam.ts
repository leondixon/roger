export interface BuildTeam {
  lead: string;
  writer: string;
}

const PREFIX = 'orchestrator:';
const LEGACY = /^opus-orchestrator(?:-(minimal|low|medium|high|xhigh|max))?$/i;
const LEGACY_WRITER = 'sonnet-high';

export function parseBuildTeam(model: string | null | undefined): BuildTeam | null {
  const id = (model ?? '').trim();
  const legacy = LEGACY.exec(id);
  if (legacy) {
    return { lead: `opus-${legacy[1]?.toLowerCase() ?? 'high'}`, writer: LEGACY_WRITER };
  }
  if (!id.toLowerCase().startsWith(PREFIX)) return null;
  const [lead, writer, ...rest] = id
    .slice(PREFIX.length)
    .split('+')
    .map((half) => half.trim());
  return lead && writer && rest.length === 0 ? { lead, writer } : null;
}

export function encodeBuildTeam(lead: string, writer: string): string {
  const opus = /^opus-(minimal|low|medium|high|xhigh|max)$/i.exec(lead.trim());
  // why: Saved settings and "Changed" badges predate teams, so this pair keeps its original id.
  if (opus && writer.trim().toLowerCase() === LEGACY_WRITER) {
    return `opus-orchestrator-${opus[1].toLowerCase()}`;
  }
  return `${PREFIX}${lead.trim()}+${writer.trim()}`;
}

/** why: Antigravity lists Claude models too, but every Claude model is run by Claude Code. */
export function agentForModel(model: string): 'claude' | 'agy' {
  return /\b(claude|fable|opus|sonnet|haiku)\b/i.test(model) ? 'claude' : 'agy';
}

export function teamAgents(agent: string, model: string): string[] {
  const writer = parseBuildTeam(model)?.writer;
  return writer ? [agent, agentForModel(writer)] : [agent];
}
