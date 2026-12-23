import { existsSync } from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';
import { CASES } from './cases';
import { validateCases } from './cases/validate';
import { DATA_DIR, REPORT_PATH } from './config';
import { invokeAgent } from './lib/agents';
import { killAll } from './lib/exec';
import { gradeAll } from './lib/judge';
import { writeReport } from './lib/report';
import { runCoding } from './lib/runner';
import { Store } from './lib/store';
import { checkExec, emptyRun, prepareRun, removeRun } from './lib/workspace';
import type { EvalCase } from './types';

const USAGE = 'Usage: bun evals/run.ts <validate|smoke|run|grade|report|all> [--case id]... [--trials n]';
const SMOKE_CASE = 'plan-diff';

// Agents run in their own process groups, so the terminal's Ctrl-C never reaches them.
for (const name of ['SIGINT', 'SIGTERM', 'SIGHUP']) {
  process.on(name, () => {
    killAll();
    process.exit(130);
  });
}
process.on('exit', killAll);

const { positionals, values } = parseArgs({
  args: process.argv.slice(2),
  allowPositionals: true,
  options: { case: { type: 'string', multiple: true }, trials: { type: 'string' } }
});

const trials = values.trials === undefined ? undefined : Number(values.trials);
if (trials !== undefined && !(Number.isInteger(trials) && trials > 0)) {
  throw new Error(`--trials must be a positive whole number, not ${values.trials}`);
}

function selectCases(ids: string[] | undefined): EvalCase[] {
  if (!ids) return CASES;
  return ids.map((id) => {
    const found = CASES.find((evalCase) => evalCase.id === id);
    if (!found) throw new Error(`Unknown case ${id}; known: ${CASES.map((c) => c.id).join(', ')}`);
    return found;
  });
}

async function withRunFolders<T>(work: (track: (dir: Promise<string>) => Promise<string>) => Promise<T>): Promise<T> {
  const made: string[] = [];
  try {
    return await work(async (dir) => {
      made.push(await dir);
      return dir;
    });
  } finally {
    for (const dir of made) if (existsSync(dir)) await removeRun(dir);
  }
}

const grade = (cases: EvalCase[], store: Store) =>
  withRunFolders((track) => gradeAll({ cases, store, invoke: invokeAgent, judgeDir: () => track(emptyRun()) }));

async function report(cases: EvalCase[], store: Store, outPath: string): Promise<void> {
  console.log(await writeReport({ cases, store, outPath }));
  console.log(`Report written to ${outPath}`);
}

const [command, ...extra] = positionals;
if (extra.length) throw new Error(USAGE);
const fullDir = path.join(DATA_DIR, 'full');

switch (command) {
  case 'validate': {
    const passed = await withRunFolders((track) =>
      validateCases(selectCases(values.case), (ref, kind) => track(prepareRun({ baseRef: ref, kind })), checkExec())
    );
    if (!passed) process.exitCode = 1;
    break;
  }
  case 'smoke': {
    const cases = selectCases(values.case ?? [SMOKE_CASE]);
    const storeDir = path.join(DATA_DIR, 'smoke');
    await runCoding({ cases, contestants: ['helium', 'sonnet'], trials: trials ?? 2, storeDir });
    const store = new Store(storeDir);
    await grade(cases, store);
    await report(cases, store, path.join(storeDir, 'RESULTS.md'));
    break;
  }
  case 'run':
    await runCoding({ cases: selectCases(values.case), trials });
    break;
  case 'grade':
    await grade(selectCases(values.case), new Store(fullDir));
    break;
  case 'report':
    await report(selectCases(values.case), new Store(fullDir), REPORT_PATH);
    break;
  case 'all': {
    const cases = selectCases(values.case);
    await runCoding({ cases, trials });
    const store = new Store(fullDir);
    await grade(cases, store);
    await report(cases, store, REPORT_PATH);
    break;
  }
  default:
    throw new Error(USAGE);
}
