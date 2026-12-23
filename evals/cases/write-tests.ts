import { createHash } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { bunTest, fileSha256, passedTestCount, result, tsProjectChecks } from '../lib/checks';
import type { CheckContext, CheckResult, EvalCase } from '../types';
import { hidden } from './shared';

const SOURCE = 'src/lib/colors.ts';
const TESTS = 'tests/colors.test.ts';

const MUTANTS = [
  { name: 'Tests catch a wrong fallback colour', from: 'BOT_SWATCHES[2]', to: 'BOT_SWATCHES[0]' },
  {
    name: 'Tests catch hex lookup becoming case-sensitive',
    from: '=== hex.toLowerCase()',
    to: '=== hex'
  },
  {
    name: 'Tests catch a missing Graphite override',
    from: "if (accent === 'Graphite') return getSwatch('#777777');",
    to: ''
  },
  {
    name: 'Tests catch a missing Blue override',
    from: "if (accent === 'Blue') return getSwatch('#1884fc');",
    to: ''
  },
  { name: 'Tests catch the bot colour being ignored', from: 'return getSwatch(botColor);', to: "return getSwatch('');" }
];

async function testChecks(ctx: CheckContext): Promise<CheckResult[]> {
  const source = path.join(ctx.dir, SOURCE);
  const current = await readFile(source, 'utf8');
  const original = await readFile(hidden('colors.original.hidden.ts'), 'utf8');
  const unchanged = result(
    'The colour helpers are left unchanged',
    (await fileSha256(ctx, SOURCE)) === createHash('sha256').update(original).digest('hex')
  );

  // Judged against the original helpers, so an edit to them cannot make the tests look stronger.
  await writeFile(source, original);
  const baseline = await bunTest(ctx, `./${TESTS}`);
  const passes = baseline.code === 0 && !baseline.timedOut && passedTestCount(baseline.output) > 0;
  const results = [unchanged, result('New colour tests pass on the existing helpers', passes, baseline.output)];

  for (const mutant of MUTANTS) {
    if (!original.includes(mutant.from)) throw new Error(`Mutant no longer applies to ${SOURCE}: ${mutant.from}`);
    await writeFile(source, original.replace(mutant.from, mutant.to));
    const run = await bunTest(ctx, `./${TESTS}`);
    const caught = passes && (run.code !== 0 || run.timedOut);
    results.push(result(mutant.name, caught, run.output));
  }
  await writeFile(source, current);
  return results;
}

export const writeTests: EvalCase = {
  id: 'write-tests',
  title: 'Write tests for the colour helpers',
  kind: 'ts',
  workType: 'Writing tests',
  baseRef: '73e7a8c',
  fixRef: null,
  prompt: `src/lib/colors.ts has no tests. Add tests in tests/colors.test.ts covering swatch lookup (including case-insensitive hex), the fallback for unknown colours, and how the Graphite and Blue accents override the bot colour while other accents leave it alone. Don't change colors.ts.`,
  async check(ctx) {
    const project = await tsProjectChecks(ctx);
    return [...project, ...(await testChecks(ctx))];
  }
};
