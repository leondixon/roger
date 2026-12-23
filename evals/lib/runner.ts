import os from 'node:os';
import path from 'node:path';
import { CODING_TIMEOUT_MS, CONTESTANTS, DATA_DIR, MAX_CODING_RUNS, MAX_RUST_RUNS, SEED } from '../config';
import type { CheckContext, CheckResult, ContestantId, EvalCase, RunRecord, ToolCall } from '../types';
import { invokeAgent, type AgentResult } from './agents';
import { SUITE_CHECK, suiteCheck } from './checks';
import { mustExec } from './exec';
import { mulberry32, shuffle } from './stats';
import { Store } from './store';
import { captureDiff, checkExec, prepareRun, projectGuidelines, removeRun, runEnv } from './workspace';

export interface Job {
  evalCase: EvalCase;
  contestant: ContestantId;
  trial: number;
}

const MAX_VOID_REPEATS = 3;
const BACKOFF_MS = [30_000, 120_000, 300_000];
const RESET_MARGIN_MS = 5_000;
const QUIET_RECHECKS = 3;
// Parameters that carry file content rather than a path the tool will touch.
const CONTENT_KEYS = new Set([
  'content', 'old_string', 'new_string', 'CodeContent', 'TargetContent', 'ReplacementContent', 'ReplacementChunks'
]);

export function buildPrompt(prompt: string, guidelines: string): string {
  return `${prompt}\n\nProject guidelines:\n${guidelines}`;
}

/** Every case x contestant x trial, in a seeded order that interleaves the models. */
export function planJobs(cases: EvalCase[], contestants: ContestantId[], trials?: number, seed = SEED): Job[] {
  const jobs = cases.flatMap((evalCase) =>
    contestants.flatMap((contestant) =>
      Array.from({ length: trials ?? CONTESTANTS[contestant].trials }, (_, i) => ({ evalCase, contestant, trial: i + 1 }))
    )
  );
  return shuffle(jobs, mulberry32(seed));
}

/** Index of the first queued job that may start now, or -1. Waiting rust jobs do not block ts ones. */
export function nextJob(queue: Job[], active: Job[]): number {
  if (active.length >= MAX_CODING_RUNS) return -1;
  const rustFull = active.filter((job) => job.evalCase.kind === 'rust').length >= MAX_RUST_RUNS;
  return queue.findIndex((job) => !rustFull || job.evalCase.kind !== 'rust');
}

function touched(call: ToolCall): string {
  try {
    return JSON.stringify(JSON.parse(call.input), (key, value) => (CONTENT_KEYS.has(key) ? undefined : value));
  } catch {
    return call.input;
  }
}

/** Why a run cannot be trusted as blind and isolated, or null when it can. */
export function voidReason({
  toolCalls,
  reportedModels,
  conversationId,
  expectedModel,
  home,
  runDir
}: {
  toolCalls: ToolCall[];
  reportedModels: string[];
  conversationId: string | null;
  expectedModel: string;
  home: string;
  runDir: string;
}): string | null {
  // Not any name containing "mcp": Claude Code lists a built-in `McpTaskCheck` with no server attached.
  const mcp = toolCalls.find((call) => /^mcp_|^call_mcp_tool$/.test(call.name));
  if (mcp) return `called an MCP tool (${mcp.name})`;

  // macOS reaches the temp folder both with and without /private.
  const unprivate = (value: string) => value.replaceAll('/private/var/', '/var/');
  const runs = unprivate(path.dirname(runDir));
  const ownRun = path.basename(runDir);
  const forbidden = [`${home}/Documents`, `${home}/Library/Application Support/Clankers`];

  for (const call of toolCalls) {
    const input = unprivate(touched(call))
      .replace(/\\+ /g, ' ')
      .replace(/\$\{?HOME\}?|~(?=\/)/g, home);
    // The network stays open for the model itself, so the published repo and its fixes are one command away.
    if (/\bgh\s+(?:api|repo|pr|search|browse|release)\b|\bgit\s+(?:clone|fetch|pull|remote\s+add)\b/.test(input)) {
      return `${call.name} reached for a remote repository`;
    }

    const outside = forbidden.find((prefix) => input.includes(prefix));
    if (outside) return `${call.name} referenced ${outside}`;

    const otherRun = [
      ...input.split(`${runs}/`).slice(1).map((rest) => rest.match(/^[^/"'\s\\;|&)]*/)![0]),
      ...[...input.matchAll(/\.\.\/([0-9a-f]{16})/g)].map((match) => match[1])
    ].find((name) => name !== '' && name !== ownRun);
    if (otherRun) return `${call.name} referenced another run folder`;

    for (const [, id] of input.matchAll(/\.gemini\/antigravity-cli\/(?:brain|conversations|implicit)(?:\/([\w-]*))?/g)) {
      if (!conversationId || id !== conversationId) return `${call.name} referenced another conversation`;
    }
  }

  if (!reportedModels.some((model) => model.startsWith(expectedModel))) {
    return `ran ${reportedModels.join(', ') || 'no reported model'} instead of ${expectedModel}`;
  }
  return null;
}

/** How long to wait before retry number `attempt` (from 0), or null once retries are used up. */
export function retryDelay(attempt: number, resetsAt: number | null, now: number): number | null {
  if (attempt >= BACKOFF_MS.length) return null;
  if (resetsAt !== null && resetsAt > now) return resetsAt - now + RESET_MARGIN_MS;
  return BACKOFF_MS[attempt];
}

async function runChecks(evalCase: EvalCase, context: CheckContext): Promise<CheckResult[]> {
  try {
    return await evalCase.check(context);
  } catch (error) {
    // A check that cannot run is a failed run, not a harness crash.
    const detail = error instanceof Error ? (error.stack ?? error.message) : String(error);
    return [{ name: 'Checks completed', pass: false, detail }];
  }
}

const sleep = (ms: number, signal: AbortSignal) =>
  new Promise<void>((resolve, reject) => {
    const timer = setTimeout(resolve, ms);
    signal.addEventListener('abort', () => {
      clearTimeout(timer);
      reject(signal.reason);
    }, { once: true });
  });

async function runJob(job: Job, prompt: string, store: Store, stop: AbortSignal): Promise<RunRecord> {
  const { evalCase, contestant, trial } = job;
  const { spec } = CONTESTANTS[contestant];
  const label = `${contestant} ${evalCase.id} #${trial}`;
  let voids = 0;
  let retries = 0;

  for (;;) {
    stop.throwIfAborted();
    const dir = await prepareRun(evalCase);
    const runId = path.basename(dir);
    let result: AgentResult;
    try {
      result = await invokeAgent({
        spec,
        prompt,
        cwd: dir,
        role: 'code',
        timeoutMs: CODING_TIMEOUT_MS,
        transcriptPath: store.transcriptPath(`${runId}.ndjson`),
        env: runEnv(dir)
      });

      if (result.status !== 'rate_limited' && result.status !== 'provider_error') {
        const reason = voidReason({ ...result, expectedModel: spec.model, home: os.homedir(), runDir: dir });
        if (!reason) {
          const diff = await captureDiff(dir);
          const checks = await runChecks(evalCase, { dir, exec: checkExec(dir) });
          const record: RunRecord = {
            runId,
            caseId: evalCase.id,
            contestant,
            trial,
            status: result.status,
            passed: result.status === 'ok' && diff.trim() !== '' && checks.every((check) => check.pass),
            diff,
            checks,
            durationMs: result.durationMs,
            usage: result.usage,
            reportedModels: result.reportedModels,
            toolCallCount: result.toolCalls.length,
            finishedAt: new Date().toISOString()
          };
          store.saveRun(record);
          return record;
        }
        store.addVoid({ caseId: evalCase.id, contestant, trial, reason });
        console.log(`void ${label}: ${reason}`);
        if (++voids > MAX_VOID_REPEATS) throw new Error(`${label} was voided ${voids} times, last because it ${reason}`);
        continue;
      }
    } finally {
      await removeRun(dir);
    }

    const delay = retryDelay(retries++, result.resetsAt, Date.now());
    if (delay === null) {
      throw new Error(
        `Stopped on ${label}: still ${result.status} after ${BACKOFF_MS.length} retries (${result.error}). ` +
          'Finished runs are saved; run the same command again to resume.'
      );
    }
    console.log(`${result.status} ${label}: retrying at ${new Date(Date.now() + delay).toLocaleTimeString()}`);
    await sleep(delay, stop);
  }
}

export function needsRecheck(run: RunRecord): boolean {
  const failed = run.checks.filter((check) => !check.pass);
  return run.status === 'ok' && run.diff.trim() !== '' && failed.length > 0 && failed.every((check) => check.name === SUITE_CHECK);
}

/** Parallel runs slow each other down enough to time out tests that pass on an idle machine. */
async function recheckSuites(cases: EvalCase[], store: Store): Promise<void> {
  for (const run of store.allRuns().filter(needsRecheck)) {
    const evalCase = cases.find((item) => item.id === run.caseId);
    if (!evalCase) continue;
    const dir = await prepareRun(evalCase);
    try {
      await mustExec(['git', 'apply', '--whitespace=nowarn', '-'], { cwd: dir, stdin: run.diff });
      let passes = 0;
      while (passes < QUIET_RECHECKS && (await suiteCheck({ dir, exec: checkExec(dir) })).pass) passes++;
      console.log(`recheck ${run.contestant} ${run.caseId} #${run.trial}: ${passes === QUIET_RECHECKS ? 'pass' : 'still fails'}`);
      if (passes < QUIET_RECHECKS) continue;
      const checks = run.checks.map((check) => ({ ...check, pass: true }));
      store.saveRun({ ...run, checks, passed: true, passedOnRecheck: true });
    } finally {
      await removeRun(dir);
    }
  }
}

export async function runCoding({
  cases,
  contestants = Object.keys(CONTESTANTS) as ContestantId[],
  trials,
  storeDir = path.join(DATA_DIR, 'full')
}: {
  cases: EvalCase[];
  contestants?: ContestantId[];
  trials?: number;
  storeDir?: string;
}): Promise<void> {
  const store = new Store(storeDir);
  const all = planJobs(cases, contestants, trials);
  const queue = all.filter((job) => !store.hasRun(job.evalCase.id, job.contestant, job.trial));
  let done = all.length - queue.length;
  console.log(`${queue.length} coding runs to do, ${done} already stored`);

  const prompts = new Map<string, string>();
  for (const evalCase of cases) {
    prompts.set(evalCase.id, buildPrompt(evalCase.prompt, await projectGuidelines(evalCase.baseRef)));
  }

  const stop = new AbortController();
  const active = new Map<Job, Promise<void>>();
  const start = async (job: Job) => {
    try {
      const run = await runJob(job, prompts.get(job.evalCase.id)!, store, stop.signal);
      const verdict = run.passed ? 'pass' : `fail (${run.status})`;
      const seconds = Math.round(run.durationMs / 1000);
      console.log(`[${++done}/${all.length}] ${run.contestant} ${run.caseId} #${run.trial} ${verdict} ${seconds}s`);
    } catch (error) {
      // The first fatal error stops new work; runs already in flight still finish and are saved.
      stop.abort(error);
    } finally {
      active.delete(job);
    }
  };
  while (queue.length || active.size) {
    let next = nextJob(queue, [...active.keys()]);
    while (next >= 0 && !stop.signal.aborted) {
      const [job] = queue.splice(next, 1);
      active.set(job, start(job));
      next = nextJob(queue, [...active.keys()]);
    }
    if (!active.size) break;
    await Promise.race(active.values());
  }
  stop.signal.throwIfAborted();
  await recheckSuites(cases, store);
}
