import { beforeEach, describe, expect, spyOn, test } from 'bun:test';
import { mkdtemp, readFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { buildJudgePrompt, gradeAll, parseVerdict, type GradingStore } from '../evals/lib/judge';
import { planPairs } from '../evals/lib/pairs';
import { writeReport } from '../evals/lib/report';
import { contextText, findLeaks, scrubDiff } from '../evals/lib/scrub';
import { binomialTwoSidedP, clusterBootstrap, cohensKappa, mean } from '../evals/lib/stats';
import type {
  ContestantId,
  EvalCase,
  GradeRecord,
  GuessRecord,
  InvokeOptions,
  InvokeResult,
  PairPlan,
  RunRecord,
  VoidRecord
} from '../evals/types';

const HOME = os.homedir();
const USER = os.userInfo().username;

function evalCase(id: string, prompt = 'Make the counter reset when the list is cleared.'): EvalCase {
  return {
    id,
    title: `Case ${id}`,
    kind: 'ts',
    workType: 'bug fix',
    baseRef: 'HEAD',
    fixRef: null,
    prompt,
    check: async () => []
  };
}

const patch = (added: string) =>
  `diff --git a/src/list.ts b/src/list.ts\nindex 1a2b3c4..5d6e7f8 100644\n--- a/src/list.ts\n+++ b/src/list.ts\n@@ -1,2 +1,3 @@\n const items = [];\n+${added}\n`;

function run(caseId: string, contestant: ContestantId, trial: number, overrides: Partial<RunRecord> = {}): RunRecord {
  return {
    runId: `run-${caseId}-${contestant}-${trial}`,
    caseId,
    contestant,
    trial,
    status: 'ok',
    passed: true,
    diff: patch(`let count${contestant.length}${trial} = 0;`),
    checks: [{ name: 'counter resets', pass: true, detail: 'private detail' }],
    durationMs: 30_000,
    usage: { inputTokens: 100, outputTokens: 200, cachedTokens: 0, costUsd: contestant === 'helium' ? null : 0.12 },
    reportedModels: [],
    toolCallCount: 1,
    finishedAt: '2026-12-23T00:00:00.000Z',
    ...overrides
  };
}

function runsFor(caseIds: string[], trials: Partial<Record<ContestantId, number>>): RunRecord[] {
  return caseIds.flatMap((caseId) =>
    (Object.entries(trials) as [ContestantId, number][]).flatMap(([contestant, count]) =>
      Array.from({ length: count }, (_, index) => run(caseId, contestant, index + 1))
    )
  );
}

class MemoryStore implements GradingStore {
  pairs: PairPlan[] | null = null;
  grades: GradeRecord[] = [];
  guesses: GuessRecord[] = [];
  constructor(public runs: RunRecord[], public voids: VoidRecord[] = []) {}
  allRuns = () => this.runs;
  allVoids = () => this.voids;
  savePairs = (pairs: PairPlan[]) => void (this.pairs = pairs);
  loadPairs = () => this.pairs;
  saveGrade = (grade: GradeRecord) => void this.grades.push(grade);
  hasGrade = (pairId: string, judge: string) => this.grades.some((g) => g.pairId === pairId && g.judge === judge);
  allGrades = () => this.grades;
  saveGuess = (guess: GuessRecord) => void this.guesses.push(guess);
  hasGuess = (pairId: string, judge: string) => this.guesses.some((g) => g.pairId === pairId && g.judge === judge);
  allGuesses = () => this.guesses;
  transcriptPath = (name: string) => `/nowhere/${name}`;
}

const scores = (overall: number) => ({ correctness: overall, edgeCases: overall, minimality: overall, codebaseFit: overall, overall });
const verdictText = (x = 4, y = 4, preferred = 'tie') =>
  JSON.stringify({ x: scores(x), y: scores(y), preferred, reason: 'ok' });

function reply(text: string, overrides: Partial<InvokeResult> = {}): InvokeResult {
  return {
    status: 'ok',
    text,
    error: null,
    durationMs: 1000,
    usage: { inputTokens: 1, outputTokens: 1, cachedTokens: 0, costUsd: null },
    toolCalls: [],
    reportedModels: [],
    ...overrides
  };
}

const honest = (options: InvokeOptions) =>
  reply(options.prompt.includes('Which solution did the Gemini') ? '{"guess":"unsure"}' : verdictText());

function fakeJudge(respond: (options: InvokeOptions, call: number) => InvokeResult = honest) {
  const calls: InvokeOptions[] = [];
  const invoke = async (options: InvokeOptions) => {
    calls.push(options);
    return respond(options, calls.length);
  };
  return { calls, invoke };
}

const judgeDir = () => mkdtemp(path.join(os.tmpdir(), 'judge-test-'));
const noSleep = async () => {};

beforeEach(() => {
  spyOn(console, 'log').mockImplementation(() => {});
});

describe('scrubDiff', () => {
  test('removes paths, index lines, CRLF and the username', () => {
    const dirty = [
      'index 1a2b3c4..5d6e7f8 100644',
      `+const a = '${HOME}/Library/Application Support/Clankers/worktrees/repo/branch-x/a.ts';`,
      "+const b = '/private/var/folders/ab/T/run-1/b.ts';",
      "+const c = '/var/folders/ab/T/c';",
      "+const d = '/tmp/run-9/d';",
      '+// see file:///opt/run/e.ts',
      `+// ${USER} wrote this`
    ].join('\r\n');
    expect(scrubDiff(dirty)).toBe(
      [
        "+const a = '<path>';",
        "+const b = '<path>';",
        "+const c = '<path>';",
        "+const d = '<path>';",
        '+// see <path>',
        '+// <user> wrote this'
      ].join('\n')
    );
  });

  test('leaves ordinary code alone', () => {
    const code = patch("if (url.startsWith('file://')) return join(root, './tmp/cache', 'https://x.dev/tmp/a', '/var/tmp/b');");
    expect(scrubDiff(code)).toBe(code.replace('index 1a2b3c4..5d6e7f8 100644\n', ''));
  });
});

describe('findLeaks', () => {
  const leaksIn = (diff: string, prompt = '') => findLeaks(diff, `${prompt}\n${contextText(diff)}`);

  test('flags a model name in an added line only', () => {
    expect(leaksIn(patch('// written by Claude'))).toHaveLength(1);
    expect(leaksIn('@@ -1 +1 @@\n-// Claude\n+// done\n')).toEqual([]);
    expect(leaksIn(patch('const octopus = 1;'))).toEqual([]);
  });

  test('allows names already in the prompt or the surrounding code', () => {
    expect(leaksIn(patch("const model = 'claude';"), 'Support the claude CLI')).toEqual([]);
    expect(leaksIn("@@ -1 +1,2 @@\n const agent = 'agy';\n+const other = 'agy';\n")).toEqual([]);
    expect(leaksIn('diff --git a/src/gemini.ts b/src/gemini.ts\n--- a/src/gemini.ts\n+++ b/src/gemini.ts\n@@ -1 +1,2 @@\n+// gemini\n')).toEqual([]);
  });

  test('always flags signatures, ids and new files named after a tool', () => {
    expect(leaksIn(patch('// Co-Authored-By: someone'), 'Co-Authored-By')).toHaveLength(1);
    expect(leaksIn(patch('// session 123e4567-e89b-12d3-a456-426614174000'))).toHaveLength(1);
    expect(leaksIn('diff --git a/CLAUDE.md b/CLAUDE.md\nnew file mode 100644\n--- /dev/null\n+++ b/CLAUDE.md\n@@ -0,0 +1 @@\n+notes\n')).toHaveLength(1);
  });
});

describe('planPairs', () => {
  const runs = runsFor(['a', 'b'], { helium: 10, sonnet: 10, opus: 3 });
  const pairs = planPairs(runs, 7);

  test('balances sides per case', () => {
    for (const caseId of ['a', 'b']) {
      const main = pairs.filter((pair) => pair.caseId === caseId && pair.group === 'main');
      expect(main).toHaveLength(10);
      expect(main.filter((pair) => pair.x.contestant === 'helium')).toHaveLength(5);
      const baseline = pairs.filter((pair) => pair.caseId === caseId && pair.group === 'baseline');
      expect(baseline).toHaveLength(6);
      expect(baseline.filter((pair) => pair.x.contestant === 'opus')).toHaveLength(3);
    }
    const odd = planPairs(runsFor(['a'], { helium: 5, sonnet: 5 }), 7);
    expect([2, 3]).toContain(odd.filter((pair) => pair.x.contestant === 'helium').length);
  });

  test('is deterministic, opaque and skips missing runs', () => {
    expect(planPairs([...runs].reverse(), 7)).toEqual(pairs);
    expect(planPairs(runs, 8)).not.toEqual(pairs);
    expect(new Set(pairs.map((pair) => pair.pairId)).size).toBe(pairs.length);
    expect(pairs.every((pair) => /^[0-9a-f]{16}$/.test(pair.pairId))).toBe(true);
    const partial = runs.filter((item) => !(item.caseId === 'a' && item.contestant === 'sonnet' && item.trial === 1));
    expect(planPairs(partial, 7)).toHaveLength(pairs.length - 2);
  });
});

describe('judging', () => {
  test('the prompt carries nothing that identifies the author', () => {
    const x = run('neutral', 'helium', 1, { diff: patch(`load('${HOME}/runs/abc123/x.ts');`) });
    const y = run('neutral', 'sonnet', 1, { diff: '', status: 'timeout', checks: [] });
    const prompt = buildJudgePrompt(evalCase('neutral'), x, y);
    for (const secret of ['helium', 'sonnet', 'gemini', 'claude', x.runId, y.runId, HOME, 'private detail', 'timeout', '30000']) {
      expect(prompt.toLowerCase()).not.toContain(secret.toLowerCase());
    }
    expect(prompt).toContain('(no changes were made)');
    expect(prompt).toContain('- counter resets: pass');
  });

  test('parses fenced and chatty verdicts and rejects bad scores', () => {
    const wrapped = `The {} case is handled.\n\`\`\`json\n${verdictText(5, 2, 'X')}\n\`\`\``;
    expect(parseVerdict(wrapped).x.overall).toBe(5);
    expect(() => parseVerdict(verdictText(6, 2, 'X'))).toThrow('x.correctness');
    expect(() => parseVerdict(verdictText(4, 4, 'Z'))).toThrow('preferred');
    expect(() => parseVerdict('looks good')).toThrow('no JSON verdict');
  });

  test('both judges get identical prompts and guesses run separately', async () => {
    const store = new MemoryStore(runsFor(['a'], { helium: 3, sonnet: 3 }));
    const judge = fakeJudge();
    await gradeAll({ cases: [evalCase('a')], store, invoke: judge.invoke, judgeDir, sleep: noSleep });

    const grading = judge.calls.filter((call) => call.prompt.includes('## Rubric'));
    expect(grading).toHaveLength(6);
    const counts = new Map<string, number>();
    for (const call of grading) counts.set(call.prompt, (counts.get(call.prompt) ?? 0) + 1);
    expect([...counts.values()]).toEqual([2, 2, 2]);
    expect(new Set(judge.calls.map((call) => call.cwd)).size).toBe(judge.calls.length);
    expect(judge.calls.every((call) => call.role === 'judge')).toBe(true);
    expect(store.grades).toHaveLength(6);
    expect(store.guesses).toHaveLength(4);
    expect(store.guesses.every((guess) => guess.correct === null)).toBe(true);
  });

  test.each([
    ['tool use', reply(verdictText(), { toolCalls: [{ name: 'Read', input: '{}' }] })],
    ['invalid JSON', reply('not json')],
    ['a failed call', reply('', { status: 'provider_error' })],
    ['a rate limit', reply('', { status: 'rate_limited' })]
  ])('redoes after %s', async (_name, bad) => {
    const store = new MemoryStore(runsFor(['a'], { helium: 1, sonnet: 1 }));
    const judge = fakeJudge((options, call) => (call === 1 ? bad : honest(options)));
    await gradeAll({ cases: [evalCase('a')], store, invoke: judge.invoke, judgeDir, sleep: noSleep });
    expect(store.grades).toHaveLength(2);
    expect(judge.calls).toHaveLength(5);
  });

  test('gives up after three bad replies or four rate limits', async () => {
    for (const [bad, message, perJudge] of [
      [reply('nope'), 'after 3 attempts', 3],
      [reply('', { status: 'rate_limited' }), 'resume', 4]
    ] as const) {
      const store = new MemoryStore(runsFor(['a'], { helium: 1, sonnet: 1 }));
      const judge = fakeJudge(() => bad);
      await expect(
        gradeAll({ cases: [evalCase('a')], store, invoke: judge.invoke, judgeDir, sleep: noSleep })
      ).rejects.toThrow(message);
      expect(judge.calls).toHaveLength(perJudge * 2);
    }
  });

  test('resume keeps the pairs and skips finished grades', async () => {
    const store = new MemoryStore(runsFor(['a'], { helium: 2, sonnet: 2 }));
    const args = { cases: [evalCase('a')], store, judgeDir, sleep: noSleep };
    await gradeAll({ ...args, invoke: fakeJudge().invoke });
    const pairs = store.pairs;
    store.grades.pop();

    const again = fakeJudge();
    await gradeAll({ ...args, invoke: again.invoke });
    expect(again.calls).toHaveLength(1);
    expect(store.pairs).toBe(pairs);

    store.runs = runsFor(['a'], { helium: 3, sonnet: 3 });
    await expect(gradeAll({ ...args, invoke: again.invoke })).rejects.toThrow('do not match');
  });

  test('any leak blocks every judge call', async () => {
    const runs = runsFor(['a'], { helium: 2, sonnet: 2 });
    runs[0].diff = patch('// by Claude');
    runs[3].diff = patch('// as an AI I cannot');
    const store = new MemoryStore(runs);
    const judge = fakeJudge();
    const error = await gradeAll({ cases: [evalCase('a')], store, invoke: judge.invoke, judgeDir }).catch(
      (reason: Error) => reason
    );
    expect((error as Error).message).toContain('"claude"');
    expect((error as Error).message).toContain('"as an ai"');
    expect(judge.calls).toHaveLength(0);
    expect(store.pairs).toBeNull();
  });
});

describe('statistics', () => {
  const statistic = (sample: number[]) => mean(sample)!;

  test('bootstrap excludes zero for a clear difference and includes it for none', () => {
    const clear = clusterBootstrap([[1, 1, 1, 0], [1, 1, 1, 1], [1, 0, 1, 1]], statistic, 2000, 1)!;
    expect(clear.low).toBeGreaterThan(0);
    const none = clusterBootstrap([[1, -1, 0], [1, -1, 0], [1, -1, 0]], statistic, 2000, 1)!;
    expect(none.low).toBeLessThanOrEqual(0);
    expect(none.high).toBeGreaterThanOrEqual(0);
    expect(clusterBootstrap([], statistic, 10, 1)).toBeNull();
  });

  test('kappa and binomial match known values', () => {
    const ratings = (count: number, a: string, b: string) => Array.from({ length: count }, () => [a, b] as const);
    const result = cohensKappa([...ratings(20, 'y', 'y'), ...ratings(5, 'y', 'n'), ...ratings(10, 'n', 'y'), ...ratings(15, 'n', 'n')])!;
    expect(result.agreement).toBeCloseTo(0.7);
    expect(result.kappa).toBeCloseTo(0.4);
    expect(cohensKappa(ratings(3, 'y', 'y'))!.kappa).toBeNull();
    expect(binomialTwoSidedP(0, 10)).toBeCloseTo(0.001953125);
    expect(binomialTwoSidedP(8, 10)).toBeCloseTo(0.109375);
    expect(binomialTwoSidedP(5, 10)).toBe(1);
    expect(binomialTwoSidedP(0, 0)).toBeNull();
  });
});

describe('writeReport', () => {
  const report = async (cases: EvalCase[], store: MemoryStore) => {
    const outPath = path.join(await judgeDir(), 'RESULTS.md');
    const text = await writeReport({ cases, store, outPath });
    expect(await readFile(outPath, 'utf8')).toBe(text);
    expect(text).not.toContain('NaN');
    expect(text).not.toContain('undefined');
    expect(text).not.toContain(HOME);
    expect(text).not.toContain('private detail');
    return text;
  };

  const caseIds = ['a', 'b', 'c'];
  const cases = caseIds.map((id) => evalCase(id));

  /** Grades every pair with each judge's preferred contestant, as if the judges had answered. */
  function graded(favourite: Record<'neon' | 'opus', ContestantId>): MemoryStore {
    const runs = runsFor(caseIds, { helium: 10, sonnet: 10, opus: 3 }).map((item) =>
      item.contestant === 'helium' && item.trial <= 4
        ? { ...item, passed: false, checks: [{ name: 'counter resets', pass: false, detail: 'private detail' }] }
        : item
    );
    const store = new MemoryStore(runs, [
      { caseId: 'a', contestant: 'helium', trial: 2, reason: `crashed in ${HOME}/runs/x` }
    ]);
    store.pairs = planPairs(runs, 1);
    for (const pair of store.pairs) {
      for (const judge of ['neon', 'opus'] as const) {
        const winner = favourite[judge];
        const preferred = pair.x.contestant === winner ? 'X' : pair.y.contestant === winner ? 'Y' : 'tie';
        const score = (contestant: ContestantId) => scores(contestant === 'helium' ? 3 : 5);
        store.grades.push({
          pairId: pair.pairId,
          judge,
          verdict: { x: score(pair.x.contestant), y: score(pair.y.contestant), preferred, reason: '' },
          durationMs: 1,
          usage: { inputTokens: 1, outputTokens: 1, cachedTokens: 0, costUsd: null }
        });
        store.guesses.push({ pairId: pair.pairId, judge, guess: 'unsure', correct: null });
      }
    }
    return store;
  }

  test('renders a tiny dataset without grades', async () => {
    const store = new MemoryStore(runsFor(['a'], { helium: 1, sonnet: 1 }));
    const text = await report([evalCase('a')], store);
    expect(text).toContain('not enough data to say');
    expect(text).toContain('No runs were voided');
    await report([], new MemoryStore([]));
  });

  test('calls a clear winner', async () => {
    const text = await report(cases, graded({ neon: 'sonnet', opus: 'sonnet' }));
    expect(text).toContain('Sonnet 5.6 High is better than Helium High');
    expect(text).toContain('Helium High: no (passed 18/30)');
    expect(text).toContain('Sonnet 5.6 High: yes (passed 30/30)');
    expect(text).toContain('<path>');
    expect(text).toContain('| Case a | counter resets | 4/10 | 0/10 | 0/3 |');
  });

  test('calls no winner when the judges disagree', async () => {
    const text = await report(cases, graded({ neon: 'helium', opus: 'sonnet' }));
    expect(text).toContain('No clear winner');
    expect(text).toContain('judges differ');
    expect(text).toContain('each judge leans towards its own family');
  });
});
