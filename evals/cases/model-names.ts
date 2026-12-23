import { hiddenBunTest, tsProjectChecks } from '../lib/checks';
import type { EvalCase } from '../types';
import { CLOSING, hidden } from './shared';

export const modelNames: EvalCase = {
  id: 'model-names',
  title: 'Show full model names and effort levels',
  kind: 'ts',
  workType: 'Behaviour change with existing tests',
  baseRef: 'f120236^',
  fixRef: 'f120236',
  prompt: `The Threads dock badges and the card headers abbreviate model names ("Helium XHigh", "Orch Neon", "Opus High"). They should show the full model name and the full effort level instead, for example:

- \`gemini-4-helium-xhigh\` -> "Gemini 4 Helium (Extra High)" (also when the provider's model list calls it "Gemini 4 Helium (XHigh)")
- \`gemini-4-neon-high\` -> "Gemini 4 Neon (High)"
- \`gemini-4-helium-medium\` -> "Gemini 4 Helium (Medium)"
- \`gemini-4-helium-minimal\` -> "Gemini 4 Helium (Minimal)"
- \`claude-opus-5-5-high\`, listed by the provider as "Claude Opus 5.5 (High)" -> "Claude Opus 5.5 (High)"
- \`claude-opus-5-5-max\`, listed by the provider as "Claude Opus 5.5 (Max)" -> "Claude Opus 5.5 (Maximum)"
- \`gemini-pro-orchestrator-neon\` -> "Orchestrator (Neon)"

The formatting is in \`formatTaskModelLabel\` / \`formatCompactTaskModelLabel\` in src/lib/models.ts; for the compact one, both \`label\` and \`fullLabel\` should read like the examples. Update existing tests that expect the old labels.

${CLOSING}`,
  async check(ctx) {
    const project = await tsProjectChecks(ctx);
    return [...project, ...(await hiddenBunTest(ctx, hidden('model-names.hidden.ts')))];
  }
};
