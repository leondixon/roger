import { copyFile, mkdir } from 'node:fs/promises';
import path from 'node:path';
import { GENERIC_CHECKS } from '../lib/checks';
import type { CheckContext, CheckResult, EvalCase } from '../types';
import { hidden } from './shared';

type Prepare = (ref: string, kind: 'ts' | 'rust') => Promise<string>;

interface Variant {
  label: string;
  ref: string;
  expected: 'pass' | 'fail';
  patch?: string;
  /** Destination in the run folder -> file in hidden/. */
  add?: Record<string, string>;
  /** Files taken from the fix commit, e.g. tests an alternative solution would have updated too. */
  fromFix?: string[];
}

interface Row {
  case: string;
  variant: string;
  expected: string;
  behaviour: string;
  project: string;
  ok: boolean;
  failed: CheckResult[];
}

const TS_CONCURRENCY = 3;

const ALTERNATIVES: Record<string, Pick<Variant, 'patch' | 'fromFix'>> = {
  'markdown-tables': { patch: 'markdown-tables.alternative.patch' },
  'plan-diff': { patch: 'plan-diff.alternative.patch' },
  'model-names': { patch: 'model-names.alternative.patch', fromFix: ['tests/orchestratorPlanCard.test.ts'] },
  'pane-scrollbar': { patch: 'pane-scrollbar.alternative.patch' }
};

function variantsFor({ id, baseRef, fixRef }: EvalCase): Variant[] {
  const untouched: Variant = { label: 'untouched', ref: baseRef, expected: 'fail' };
  if (!fixRef) {
    return [
      untouched,
      { label: 'good tests', ref: baseRef, expected: 'pass', add: { 'tests/colors.test.ts': 'colors.good.hidden.ts' } },
      { label: 'weak tests', ref: baseRef, expected: 'fail', add: { 'tests/colors.test.ts': 'colors.weak.hidden.ts' } }
    ];
  }
  const variants: Variant[] = [untouched, { label: 'real fix', ref: fixRef, expected: 'pass' }];
  if (ALTERNATIVES[id]) variants.push({ label: 'alternative', ref: baseRef, expected: 'pass', ...ALTERNATIVES[id] });
  if (id === 'pane-scrollbar') {
    variants.push({ label: 'wrong fix', ref: baseRef, expected: 'fail', patch: 'pane-scrollbar.wrong.patch' });
  }
  return variants;
}

async function runVariant(
  evalCase: EvalCase,
  variant: Variant,
  prepare: Prepare,
  exec: CheckContext['exec']
): Promise<Row> {
  const dir = await prepare(variant.ref, evalCase.kind);
  const inDir: CheckContext['exec'] = (cmd, options = {}) => exec(cmd, { ...options, cwd: options.cwd ?? dir });

  if (variant.patch) {
    const applied = await inDir(['patch', '-p1', '--no-backup-if-mismatch', '-i', hidden(variant.patch)]);
    if (applied.code !== 0) throw new Error(`${variant.patch} does not apply: ${applied.output}`);
  }
  for (const [destination, file] of Object.entries(variant.add ?? {})) {
    await mkdir(path.dirname(path.join(dir, destination)), { recursive: true });
    await copyFile(hidden(file), path.join(dir, destination));
  }
  if (variant.fromFix) {
    const fixDir = await prepare(evalCase.fixRef!, evalCase.kind);
    for (const file of variant.fromFix) await copyFile(path.join(fixDir, file), path.join(dir, file));
  }

  const checks = await evalCase.check({ dir, exec: inDir });
  const project = checks.filter((c) => GENERIC_CHECKS.has(c.name));
  const behaviour = checks.filter((c) => !GENERIC_CHECKS.has(c.name));
  const projectPasses = project.every((c) => c.pass);
  const behaviourPasses = behaviour.length > 0 && behaviour.every((c) => c.pass);
  const tally = (list: CheckResult[]) => `${list.filter((c) => c.pass).length}/${list.length}`;
  return {
    case: evalCase.id,
    variant: variant.label,
    expected: variant.expected,
    behaviour: tally(behaviour),
    project: tally(project),
    ok: projectPasses && behaviourPasses === (variant.expected === 'pass'),
    failed: checks.filter((c) => !c.pass)
  };
}

async function pool<T>(limit: number, tasks: Array<() => Promise<T>>): Promise<T[]> {
  const results: T[] = [];
  let next = 0;
  const worker = async () => {
    while (next < tasks.length) {
      const index = next++;
      results[index] = await tasks[index]();
    }
  };
  await Promise.all(Array.from({ length: limit }, worker));
  return results;
}

export async function validateCases(
  cases: EvalCase[],
  prepare: Prepare,
  exec: CheckContext['exec']
): Promise<boolean> {
  const tasks = (kind: EvalCase['kind']) =>
    cases
      .filter((c) => c.kind === kind)
      .flatMap((c) => variantsFor(c).map((v) => () => runVariant(c, v, prepare, exec)));
  // Rust runs one at a time because cargo locks its target folder.
  const [ts, rust] = await Promise.all([pool(TS_CONCURRENCY, tasks('ts')), pool(1, tasks('rust'))]);
  const rows = [...ts, ...rust];

  console.table(rows.map(({ failed, ...row }) => row));
  for (const row of rows.filter((r) => r.failed.length > 0)) {
    console.log(`\n${row.case} / ${row.variant}${row.ok ? '' : ' (UNEXPECTED)'}`);
    for (const check of row.failed) {
      console.log(`  failed: ${check.name}`);
      if (!row.ok) console.log(check.detail);
    }
  }
  return rows.every((r) => r.ok);
}
