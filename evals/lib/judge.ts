import { JUDGES, JUDGE_TIMEOUT_MS, SEED } from '../config';
import type {
  EvalCase,
  GradeRecord,
  GuessRecord,
  InvokeAgent,
  InvokeResult,
  JudgeId,
  PairPlan,
  RunRecord,
  SideScores,
  Verdict,
  VoidRecord
} from '../types';
import { planPairs } from './pairs';
import { contextText, findLeaks, scrubDiff } from './scrub';
import { mulberry32, shuffle } from './stats';

type MaybePromise<T> = T | Promise<T>;

export interface GradingStore {
  allRuns(): MaybePromise<RunRecord[]>;
  allVoids(): MaybePromise<VoidRecord[]>;
  savePairs(pairs: PairPlan[]): MaybePromise<unknown>;
  loadPairs(): MaybePromise<PairPlan[] | null>;
  saveGrade(grade: GradeRecord): MaybePromise<unknown>;
  hasGrade(pairId: string, judge: JudgeId): MaybePromise<boolean>;
  allGrades(): MaybePromise<GradeRecord[]>;
  saveGuess(guess: GuessRecord): MaybePromise<unknown>;
  hasGuess(pairId: string, judge: JudgeId): MaybePromise<boolean>;
  allGuesses(): MaybePromise<GuessRecord[]>;
  transcriptPath(name: string): string;
}

const JUDGE_IDS = Object.keys(JUDGES) as JudgeId[];
const MAX_ATTEMPTS = 3;
const RATE_LIMIT_WAITS_MS = [60_000, 3 * 60_000, 5 * 60_000];
const GUESS_PAIRS_PER_CASE = 2;
const SCORE_KEYS = ['correctness', 'edgeCases', 'minimality', 'codebaseFit', 'overall'] as const;

function solution(side: 'X' | 'Y', run: RunRecord): string {
  return [`## Solution ${side}`, '<diff>', scrubDiff(run.diff).trimEnd() || '(no changes were made)', '</diff>'].join('\n');
}

function checkList(run: RunRecord): string {
  const lines = run.checks.map((check) => `- ${check.name}: ${check.pass ? 'pass' : 'fail'}`);
  return ['Checks:', ...(lines.length ? lines : ['- none'])].join('\n');
}

export function buildJudgePrompt(evalCase: EvalCase, runX: RunRecord, runY: RunRecord): string {
  const scores = '{"correctness":<1-5>,"edgeCases":<1-5>,"minimality":<1-5>,"codebaseFit":<1-5>,"overall":<1-5>}';
  return [
    'You are a senior engineer reviewing two independent solutions, X and Y, to the same coding task in an existing codebase.',
    '## Task',
    evalCase.prompt,
    solution('X', runX),
    checkList(runX),
    solution('Y', runY),
    checkList(runY),
    '## Rubric',
    [
      'Score each solution with integers from 1 to 5 on:',
      '- correctness: does what the task asks without breaking existing behaviour',
      '- edgeCases: handles the boundary and failure cases the task implies',
      '- minimality: changes only what the task needs',
      '- codebaseFit: follows the conventions and structure of the surrounding code',
      '- overall: your judgement as the reviewer deciding whether to merge',
      '  5 = merge as is',
      '  4 = merge with nits',
      '  3 = needs changes',
      '  2 = mostly wrong',
      '  1 = does not do the task'
    ].join('\n'),
    [
      '- The diffs show limited context around each change.',
      '- Checks are evidence, but they can miss bugs or be too strict.',
      '- Do not reward length or the number of comments.',
      '- Alternatives to the obvious solution are fine.',
      '- Do not speculate about who wrote either solution.',
      '- Do not use any tools. Answer from this message alone.'
    ].join('\n'),
    'Reply with JSON only, in exactly this shape:',
    `{"x":${scores},"y":${scores},"preferred":"X" | "Y" | "tie","reason":"<one or two sentences>"}`
  ].join('\n\n');
}

function buildGuessPrompt(evalCase: EvalCase, runX: RunRecord, runY: RunRecord): string {
  return [
    "Two AI coding models from different vendors each solved the task below. One is from Google's Gemini family and one is from Anthropic's Claude family.",
    '## Task',
    evalCase.prompt,
    solution('X', runX),
    solution('Y', runY),
    'Which solution did the Gemini model write? Do not use any tools. Answer from this message alone.',
    'Reply with JSON only: {"guess":"X" | "Y" | "unsure"}'
  ].join('\n\n');
}

/** Judges wrap JSON in fences or prose, and the prose can itself contain braces. */
function jsonObjects(text: string): Record<string, unknown>[] {
  const found: Record<string, unknown>[] = [];
  for (let start = text.indexOf('{'); start !== -1; start = text.indexOf('{', start + 1)) {
    for (let end = text.lastIndexOf('}'); end > start; end = text.lastIndexOf('}', end - 1)) {
      let value: unknown;
      try {
        value = JSON.parse(text.slice(start, end + 1));
      } catch {
        continue;
      }
      found.push(value as Record<string, unknown>);
      start = end;
      break;
    }
  }
  return found;
}

function parseScores(value: unknown, side: string): SideScores {
  const source = (value ?? {}) as Record<string, unknown>;
  const scores = {} as SideScores;
  for (const key of SCORE_KEYS) {
    const score = source[key];
    if (typeof score !== 'number' || !Number.isInteger(score) || score < 1 || score > 5) {
      throw new Error(`${side}.${key} must be an integer from 1 to 5, got ${JSON.stringify(score)}`);
    }
    scores[key] = score;
  }
  return scores;
}

export function parseVerdict(text: string): Verdict {
  const reply = jsonObjects(text).findLast((object) => 'preferred' in object);
  if (!reply) throw new Error('reply has no JSON verdict');
  const { preferred, reason } = reply;
  if (preferred !== 'X' && preferred !== 'Y' && preferred !== 'tie') {
    throw new Error(`preferred must be X, Y or tie, got ${JSON.stringify(preferred)}`);
  }
  return {
    x: parseScores(reply.x, 'x'),
    y: parseScores(reply.y, 'y'),
    preferred,
    reason: typeof reason === 'string' ? reason : ''
  };
}

function parseGuess(text: string): GuessRecord['guess'] {
  const guess = jsonObjects(text).findLast((object) => 'guess' in object)?.guess;
  if (guess !== 'X' && guess !== 'Y' && guess !== 'unsure') {
    throw new Error(`guess must be X, Y or unsure, got ${JSON.stringify(guess)}`);
  }
  return guess;
}

interface Judging {
  invoke: InvokeAgent;
  store: GradingStore;
  judgeDir: () => Promise<string>;
  sleep: (ms: number) => Promise<unknown>;
}

async function ask<T>(
  { invoke, store, judgeDir, sleep }: Judging,
  judge: JudgeId,
  prompt: string,
  name: string,
  parse: (text: string) => T
): Promise<{ value: T; result: InvokeResult }> {
  let attempts = 0;
  let waits = 0;
  while (true) {
    const result = await invoke({
      spec: JUDGES[judge].spec,
      prompt,
      cwd: await judgeDir(),
      role: 'judge',
      timeoutMs: JUDGE_TIMEOUT_MS,
      transcriptPath: store.transcriptPath(`${name}-${attempts + waits + 1}.log`)
    });

    if (result.status === 'rate_limited') {
      if (waits === RATE_LIMIT_WAITS_MS.length) {
        throw new Error(`${JUDGES[judge].label} is still rate limited. Finished grades are saved; run grading again later to resume.`);
      }
      await sleep(RATE_LIMIT_WAITS_MS[waits++]);
      continue;
    }

    let problem: string;
    if (result.status !== 'ok') {
      problem = `${result.status}: ${result.error ?? 'no error message'}`;
    } else if (result.toolCalls.length > 0) {
      // A judge that used a tool may have looked at something that identifies the author.
      problem = `used tools (${result.toolCalls.map((call) => call.name).join(', ')})`;
    } else {
      try {
        return { value: parse(result.text), result };
      } catch (error) {
        problem = (error as Error).message;
      }
    }

    if (++attempts === MAX_ATTEMPTS) {
      throw new Error(`${JUDGES[judge].label} gave no usable reply for ${name} after ${MAX_ATTEMPTS} attempts: ${problem}`);
    }
  }
}

function throwFirstFailure(results: PromiseSettledResult<unknown>[]): void {
  const failure = results.find((result) => result.status === 'rejected');
  if (failure) throw failure.reason;
}

/** Lets calls already in flight finish and be saved before an error surfaces. */
async function pool<T>(items: T[], concurrency: number, work: (item: T) => Promise<void>): Promise<void> {
  let next = 0;
  let failed = false;
  const lanes = Array.from({ length: Math.min(concurrency, items.length) }, async () => {
    while (!failed && next < items.length) {
      try {
        await work(items[next++]);
      } catch (error) {
        failed = true;
        throw error;
      }
    }
  });
  throwFirstFailure(await Promise.allSettled(lanes));
}

interface Material {
  pair: PairPlan;
  evalCase: EvalCase;
  runX: RunRecord;
  runY: RunRecord;
}

const matchupKey = (pair: PairPlan) => `${pair.group}:${[pair.x.runId, pair.y.runId].sort().join('+')}`;

function findLeaksInPairs(materials: Material[]): string[] {
  return materials.flatMap(({ pair, evalCase, runX, runY }) =>
    [runX, runY].flatMap((run) => {
      const diff = scrubDiff(run.diff);
      return findLeaks(diff, `${evalCase.prompt}\n${contextText(diff)}`).map((leak) => `pair ${pair.pairId}: ${leak}`);
    })
  );
}

async function preparePairs(cases: EvalCase[], store: GradingStore): Promise<Material[]> {
  const runs = await store.allRuns();
  const planned = planPairs(runs, SEED);
  const stored = await store.loadPairs();
  const pairs = stored ?? planned;

  // Grading a partial set and resuming after more runs would otherwise skip the new ones silently.
  if (stored) {
    const storedKeys = new Set(stored.map(matchupKey));
    if (stored.length !== planned.length || planned.some((pair) => !storedKeys.has(matchupKey(pair)))) {
      throw new Error(
        `Stored pairs (${stored.length}) do not match the current runs (${planned.length} pairs). Delete the stored pairs, grades and guesses to plan again.`
      );
    }
  }

  const runsById = new Map(runs.map((run) => [run.runId, run]));
  const casesById = new Map(cases.map((evalCase) => [evalCase.id, evalCase]));
  const materials = pairs.map((pair) => {
    const evalCase = casesById.get(pair.caseId);
    if (!evalCase) throw new Error(`No eval case "${pair.caseId}" for pair ${pair.pairId}`);
    return { pair, evalCase, runX: runsById.get(pair.x.runId)!, runY: runsById.get(pair.y.runId)! };
  });

  const leaks = findLeaksInPairs(materials);
  if (leaks.length > 0) {
    throw new Error(`Grading stopped: ${leaks.length} identity leak(s) in diffs.\n${leaks.join('\n')}`);
  }

  if (!stored) await store.savePairs(pairs);
  return materials;
}

function guessSample(materials: Material[]): Material[] {
  const rng = mulberry32(SEED);
  const main = materials.filter((material) => material.pair.group === 'main');
  const caseIds = [...new Set(main.map((material) => material.pair.caseId))].sort();
  return caseIds.flatMap((caseId) =>
    shuffle(main.filter((material) => material.pair.caseId === caseId), rng).slice(0, GUESS_PAIRS_PER_CASE)
  );
}

/** One pool per judge, both running at once. Only counts are printed so progress never unblinds. */
async function forEachJudge(
  materials: Material[],
  done: (pairId: string, judge: JudgeId) => MaybePromise<boolean>,
  label: string,
  work: (material: Material, judge: JudgeId) => Promise<void>
): Promise<void> {
  const queues = await Promise.all(
    JUDGE_IDS.map(async (judge) => {
      const finished = await Promise.all(materials.map((material) => done(material.pair.pairId, judge)));
      return { judge, queue: materials.filter((_, index) => !finished[index]) };
    })
  );

  const total = materials.length * JUDGE_IDS.length;
  let finished = total - queues.reduce((sum, { queue }) => sum + queue.length, 0);
  throwFirstFailure(
    await Promise.allSettled(
      queues.map(({ judge, queue }) =>
        pool(queue, JUDGES[judge].concurrency, async (material) => {
          await work(material, judge);
          console.log(`${label} ${++finished}/${total}`);
        })
      )
    )
  );
}

export async function gradeAll({
  cases,
  store,
  invoke,
  judgeDir,
  sleep = Bun.sleep
}: {
  cases: EvalCase[];
  store: GradingStore;
  invoke: InvokeAgent;
  judgeDir: () => Promise<string>;
  sleep?: (ms: number) => Promise<unknown>;
}): Promise<void> {
  const judging: Judging = { invoke, store, judgeDir, sleep };
  const materials = await preparePairs(cases, store);

  await forEachJudge(
    materials,
    (pairId, judge) => store.hasGrade(pairId, judge),
    'graded',
    async ({ pair, evalCase, runX, runY }, judge) => {
      const prompt = buildJudgePrompt(evalCase, runX, runY);
      const { value, result } = await ask(judging, judge, prompt, `judge-${judge}-${pair.pairId}`, parseVerdict);
      await store.saveGrade({
        pairId: pair.pairId,
        judge,
        verdict: value,
        durationMs: result.durationMs,
        usage: result.usage
      });
    }
  );

  await forEachJudge(
    guessSample(materials),
    (pairId, judge) => store.hasGuess(pairId, judge),
    'blinding checks',
    async ({ pair, evalCase, runX, runY }, judge) => {
      const prompt = buildGuessPrompt(evalCase, runX, runY);
      const { value } = await ask(judging, judge, prompt, `guess-${judge}-${pair.pairId}`, parseGuess);
      const gemini = pair.x.contestant === 'helium' ? 'X' : 'Y';
      await store.saveGuess({
        pairId: pair.pairId,
        judge,
        guess: value,
        correct: value === 'unsure' ? null : value === gemini
      });
    }
  );
}
