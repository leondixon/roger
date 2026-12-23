import { hiddenBunTest, tsProjectChecks } from '../lib/checks';
import type { EvalCase } from '../types';
import { CLOSING, hidden } from './shared';

export const planDiff: EvalCase = {
  id: 'plan-diff',
  title: 'Ignore formatting noise in plan diffs',
  kind: 'ts',
  workType: 'Logic bug fix',
  baseRef: '8c64522^',
  fixRef: '8c64522',
  prompt: `Revised plan cards highlight sections that did not really change. When a plan is re-saved with only Markdown formatting differences (table divider widths or cell padding, \`*\` vs \`-\` bullets, \`1)\` vs \`1.\` numbering, bold added or removed), the plan diff should treat the section as unchanged. Real wording changes, and any change inside a fenced code block, must still show as changes. The logic is in src/lib/orchestratorPlanDiff.ts.

${CLOSING}`,
  async check(ctx) {
    const project = await tsProjectChecks(ctx);
    return [...project, ...(await hiddenBunTest(ctx, hidden('plan-diff.hidden.ts')))];
  }
};
