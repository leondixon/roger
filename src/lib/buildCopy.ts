import { agentForModel, parseBuildTeam } from './buildTeam';
import { formatTaskModelLabel, shortModelName, STAGE2_ORCHESTRATOR_NEON_MODEL } from './models';
import type { IntegrationsModelsResponse } from './types';

export interface BuildDescription {
  window: string;
  settings: string;
  name: string;
  cardTitle: string;
  cardDescription: string;
}

function describe(
  name: string,
  window: string,
  cardDescription: string,
  settings = window
): BuildDescription {
  return { window, settings, name, cardTitle: `Build with ${name}`, cardDescription };
}

export function describeBuild(
  choice: { model: string },
  providerModels: IntegrationsModelsResponse | null = null
): BuildDescription {
  const model = choice.model.trim();
  if (model.toLowerCase() === STAGE2_ORCHESTRATOR_NEON_MODEL) {
    return describe(
      'Neon + Helium',
      "Neon leads and Helium writes the code, using Antigravity's own orchestrator.",
      'Neon plans the work and Helium writes the code, in one Antigravity session.'
    );
  }

  const team = parseBuildTeam(model);
  if (!team) {
    const short = shortModelName(model);
    const solo = short === model ? 'This model' : short;
    return describe(
      formatTaskModelLabel(model, providerModels),
      `${solo} writes the code itself, with or without a plan.`,
      `${solo} writes the code itself in this thread.`
    );
  }

  const lead = shortModelName(team.lead);
  const writer = shortModelName(team.writer);
  const mixed = agentForModel(team.lead) !== agentForModel(team.writer);
  const same = lead === writer;
  let window = same
    ? `One ${lead} leads approved plans and other ${lead} agents write the code.`
    : `${lead} leads approved plans and ${writer} writes the code.`;
  let card = same
    ? `One ${lead} splits the plan, other ${lead} agents write the code, and the lead audits it before review.`
    : `${lead} splits the plan, ${writer} writes the code, and ${lead} audits it before review.`;
  if (mixed) {
    window += ` ${writer} runs in its own threads and Roger merges the work back.`;
    card += ' Each writer runs in its own thread.';
  }
  return describe(
    `${lead} + ${writer}`,
    window,
    card,
    `${window} Builds without a plan go straight to ${writer}.`
  );
}
