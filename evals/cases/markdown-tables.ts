import { hiddenBunTest, tsProjectChecks } from '../lib/checks';
import type { EvalCase } from '../types';
import { CLOSING, hidden } from './shared';

export const markdownTables: EvalCase = {
  id: 'markdown-tables',
  title: 'Render tables with short separator rows',
  kind: 'ts',
  workType: 'Small bug fix',
  baseRef: '4d8ed85^',
  fixRef: '4d8ed85',
  prompt: `Markdown tables don't render when the separator row under the header uses only one or two hyphens, e.g. \`| - | - |\` or \`| -- | -- |\`, including with alignment colons such as \`:-\`, \`-:\` or \`:-:\`. We just get the raw pipes as text. Make those render as tables, like the three-hyphen ones already do. Ordinary text that happens to contain a dash or a pipe should still be a normal paragraph.

${CLOSING}`,
  async check(ctx) {
    const project = await tsProjectChecks(ctx);
    return [...project, ...(await hiddenBunTest(ctx, hidden('markdown-tables.hidden.ts')))];
  }
};
