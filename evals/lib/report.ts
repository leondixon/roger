import { CONTESTANTS, GOOD_ENOUGH, JUDGES, SEED } from '../config';
import type { ContestantId, EvalCase, GradeRecord, JudgeId, PairPlan, RunRecord } from '../types';
import type { GradingStore } from './judge';
import { scrubDiff } from './scrub';
import { binomialTwoSidedP, clusterBootstrap, cohensKappa, mean, median, passRate, percentile, winLossTie } from './stats';

const CONTESTANT_IDS = Object.keys(CONTESTANTS) as ContestantId[];
const JUDGE_IDS = Object.keys(JUDGES) as JudgeId[];
const JUDGE_FAMILY: Record<JudgeId, string> = { neon: 'Gemini', opus: 'Claude' };
const ITERATIONS = 10_000;
const MISSING = 'not enough data';

type Group = PairPlan['group'];
type Interval = { low: number; high: number } | null;

interface Judged {
  pair: PairPlan;
  grade: GradeRecord;
}

interface Data {
  runs: RunRecord[];
  pairs: PairPlan[];
  judged: Judged[];
}

interface HeadToHead {
  wins: number;
  losses: number;
  ties: number;
  graded: number;
  planned: number;
  difference: number | null;
  /** Null below two cases, where resampling cases says nothing about other cases. */
  interval: Interval;
}

const label = (id: ContestantId) => CONTESTANTS[id].label;
const judgeLabel = (id: JudgeId) => `${JUDGES[id].label} judge`;
const groupOf = (id: ContestantId): Group => (id === 'opus' ? 'baseline' : 'main');

const isMatchup = (pair: PairPlan, group: Group, a: ContestantId, b: ContestantId) =>
  pair.group === group && [pair.x.contestant, pair.y.contestant].every((side) => side === a || side === b);

/** +1 when the judge preferred `contestant`, -1 when it preferred the other side. */
function outcome({ pair, grade }: Judged, contestant: ContestantId): number {
  const { preferred } = grade.verdict;
  if (preferred === 'tie') return 0;
  return (preferred === 'X' ? pair.x : pair.y).contestant === contestant ? 1 : -1;
}

function byCase<T>(items: T[], caseIdOf: (item: T) => string): T[][] {
  const groups = new Map<string, T[]>();
  for (const item of items) {
    const caseId = caseIdOf(item);
    groups.set(caseId, [...(groups.get(caseId) ?? []), item]);
  }
  return [...groups.keys()].sort().map((caseId) => groups.get(caseId)!);
}

function intervalOf(clusters: number[][]): Interval {
  if (clusters.length < 2) return null;
  return clusterBootstrap(clusters, (sample) => mean(sample)!, ITERATIONS, SEED);
}

function headToHead(data: Data, judge: JudgeId, group: Group, a: ContestantId, b: ContestantId): HeadToHead {
  const graded = data.judged.filter((item) => item.grade.judge === judge && isMatchup(item.pair, group, a, b));
  const clusters = byCase(graded, (item) => item.pair.caseId).map((items) => items.map((item) => outcome(item, a)));
  const outcomes = clusters.flat();
  return {
    ...winLossTie(outcomes),
    graded: outcomes.length,
    planned: data.pairs.filter((pair) => isMatchup(pair, group, a, b)).length,
    difference: mean(outcomes),
    interval: intervalOf(clusters)
  };
}

const isComplete = (result: HeadToHead) => result.planned > 0 && result.graded === result.planned;

function overallScores(data: Data, judge: JudgeId, contestant: ContestantId, caseId?: string): number[] {
  return data.judged
    .filter((item) => item.grade.judge === judge && item.pair.group === groupOf(contestant))
    .filter((item) => caseId === undefined || item.pair.caseId === caseId)
    .flatMap(({ pair, grade }) =>
      (['x', 'y'] as const)
        .filter((side) => pair[side].contestant === contestant)
        .map((side) => grade.verdict[side].overall)
    );
}

function gradingGaps(data: Data): string[] {
  return JUDGE_IDS.flatMap((judge) => {
    const graded = data.judged.filter((item) => item.grade.judge === judge).length;
    if (data.pairs.length === 0 || graded === data.pairs.length) return [];
    return [`Grading is incomplete: the ${judgeLabel(judge)} has graded ${graded} of ${data.pairs.length} pairs.`];
  });
}

const runsOf = (data: Data, contestant: ContestantId, caseId?: string) =>
  data.runs.filter((run) => run.contestant === contestant && (caseId === undefined || run.caseId === caseId));

/** Null when the numbers cannot decide either way. */
function goodEnough(data: Data, contestant: ContestantId): boolean | null {
  const rate = passRate(runsOf(data, contestant));
  if (rate === null) return null;
  if (rate < GOOD_ENOUGH.passRate) return false;
  const medians = JUDGE_IDS.map((judge) => {
    const complete = data.pairs
      .filter((pair) => pair.group === groupOf(contestant))
      .filter((pair) => pair.x.contestant === contestant || pair.y.contestant === contestant)
      .every((pair) => data.judged.some((item) => item.grade.judge === judge && item.pair.pairId === pair.pairId));
    return complete ? median(overallScores(data, judge, contestant)) : null;
  });
  if (medians.some((value) => value !== null && value < GOOD_ENOUGH.medianScore)) return false;
  return medians.every((value) => value !== null) ? true : null;
}

const percent = (value: number) => `${Math.round(value * 100)}%`;
const signed = (value: number) => `${Math.round(value * 100) > 0 ? '+' : ''}${percent(value)}`;
const decimal = (value: number | null, digits = 1) => (value === null ? MISSING : value.toFixed(digits));
const passCount = (runs: RunRecord[]) => (runs.length ? `${runs.filter((run) => run.passed).length}/${runs.length}` : MISSING);

function differenceText(difference: number | null, interval: Interval): string {
  if (difference === null) return MISSING;
  const range = interval ? `${signed(interval.low)} to ${signed(interval.high)}` : `interval: ${MISSING}`;
  return `${signed(difference)} (${range})`;
}

function table(header: string[], rows: string[][]): string {
  const line = (cells: string[]) => `| ${cells.map((cell) => cell.replace(/\|/g, '\\|')).join(' | ')} |`;
  return [line(header), line(header.map(() => '---')), ...rows.map(line)].join('\n');
}

interface Blinding {
  judge: JudgeId;
  correct: number;
  total: number;
  unsure: number;
  p: number | null;
  reading: string;
}

async function blinding(store: GradingStore): Promise<Blinding[]> {
  const guesses = await store.allGuesses();
  return JUDGE_IDS.map((judge) => {
    const own = guesses.filter((guess) => guess.judge === judge);
    const sided = own.filter((guess) => guess.correct !== null);
    const correct = sided.filter((guess) => guess.correct).length;
    const p = binomialTwoSidedP(correct, sided.length);
    let reading = 'no better than chance';
    // Below six guesses even a perfect score cannot reach p < 0.05.
    if (sided.length < 6) reading = MISSING;
    else if (sided.length === 0) reading = 'could not tell';
    else if (p !== null && p < 0.05) {
      reading = correct * 2 > sided.length ? 'did better than chance' : 'did worse than chance';
    }
    return { judge, correct, total: sided.length, unsure: own.length - sided.length, p, reading };
  });
}

function winnerSentence(data: Data): string {
  const names = `${label('helium')} and ${label('sonnet')}`;
  const results = JUDGE_IDS.map((judge) => ({ judge, ...headToHead(data, judge, 'main', 'helium', 'sonnet') }));
  if (!results.every((result) => isComplete(result) && result.interval)) {
    return `There is not enough data to say which of ${names} is better.`;
  }
  const winner = results.every((result) => result.interval!.low > 0)
    ? 'helium'
    : results.every((result) => result.interval!.high < 0)
      ? 'sonnet'
      : null;
  const counts = results
    .map((result) => `${judgeLabel(result.judge)} ${result.wins} vs ${result.losses}, ${result.ties} tied`)
    .join('; ');
  if (!winner) {
    return `No clear winner between ${names}: the judges' preferences do not separate them beyond chance for both judges (Helium vs Sonnet wins: ${counts}).`;
  }
  const loser = winner === 'helium' ? 'sonnet' : 'helium';
  return `${label(winner)} is better than ${label(loser)}: both judges preferred it beyond chance (Helium vs Sonnet wins: ${counts}).`;
}

function answer(data: Data, checks: Blinding[]): string {
  const verdicts = CONTESTANT_IDS.map((id) => {
    const verdict = goodEnough(data, id);
    const word = verdict === null ? MISSING : verdict ? 'yes' : 'no';
    const passed = runsOf(data, id).length ? ` (passed ${passCount(runsOf(data, id))})` : '';
    return `${label(id)}: ${word}${passed}`;
  });
  const sentences = [
    winnerSentence(data),
    `Good enough for everyday work, by the bar of at least ${percent(GOOD_ENOUGH.passRate)} of runs passing and a median score of at least ${GOOD_ENOUGH.medianScore} from both judges: ${verdicts.join('; ')}.`
  ];
  const unblinded = checks.filter((check) => check.reading === 'did better than chance');
  if (unblinded.length) {
    sentences.push(
      `Treat preferences with care: the ${unblinded.map((check) => judgeLabel(check.judge)).join(' and the ')} could tell which model wrote what better than chance.`
    );
  }
  return sentences.join(' ');
}

function summary(data: Data): string {
  const rows = CONTESTANT_IDS.map((id) => {
    const runs = runsOf(data, id);
    const rate = passRate(runs);
    const seconds = runs.map((run) => run.durationMs / 1000);
    const costs = runs.flatMap((run) => (run.usage.costUsd === null ? [] : [run.usage.costUsd]));
    const time = (value: number | null) => (value === null ? MISSING : `${Math.round(value)}s`);
    const tokens = median(runs.map((run) => run.usage.outputTokens));
    const cost = median(costs);
    return [
      label(id),
      String(runs.length),
      rate === null ? MISSING : `${percent(rate)} (${passCount(runs)})`,
      ...JUDGE_IDS.map((judge) => decimal(median(overallScores(data, judge, id)))),
      time(median(seconds)),
      time(percentile(seconds, 0.9)),
      tokens === null ? MISSING : Math.round(tokens).toLocaleString('en-US'),
      cost === null ? (runs.length ? 'not reported' : MISSING) : `$${cost.toFixed(3)}`
    ];
  });
  const header = [
    'Model',
    'Runs',
    'Pass rate',
    ...JUDGE_IDS.map((judge) => `Median score, ${judgeLabel(judge)}`),
    'Median time',
    'p90 time',
    'Median output tokens',
    'Median list price'
  ];
  const rechecked = CONTESTANT_IDS.flatMap((id) => {
    const count = runsOf(data, id).filter((run) => run.passedOnRecheck).length;
    return count ? [`${count} for ${label(id)}`] : [];
  });
  const recheckNote = rechecked.length
    ? [`The pass rate includes runs whose test suite failed at first, while other runs were using the machine, and then passed three times in a row on its own: ${rechecked.join(', ')}. Tests that depend on timing can fail on a busy machine.`]
    : [];
  return [table(header, rows), ...recheckNote, ...gradingGaps(data)].join('\n\n');
}

function headToHeadTable(data: Data, group: Group, matchups: [ContestantId, ContestantId][]): string {
  const rows = matchups.flatMap(([a, b]) =>
    JUDGE_IDS.map((judge) => {
      const result = headToHead(data, judge, group, a, b);
      const count = (value: number) => (result.graded ? String(value) : MISSING);
      return [
        `${label(a)} vs ${label(b)}`,
        judgeLabel(judge),
        count(result.wins),
        count(result.losses),
        count(result.ties),
        differenceText(result.difference, result.interval)
      ];
    })
  );
  return table(['Matchup (first vs second)', 'Judge', 'First wins', 'Second wins', 'Ties', 'Difference (95% interval)'], rows);
}

function agreement(data: Data): string {
  const preferenceOf = (item: Judged) => {
    const value = outcome(item, 'helium');
    return value > 0 ? 'helium' : value < 0 ? 'sonnet' : 'tie';
  };
  const ratings = data.pairs
    .filter((pair) => pair.group === 'main')
    .flatMap((pair) => {
      const [first, second] = JUDGE_IDS.map((judge) =>
        data.judged.find((item) => item.pair.pairId === pair.pairId && item.grade.judge === judge)
      );
      return first && second ? [[preferenceOf(first), preferenceOf(second)] as const] : [];
    });
  const result = cohensKappa(ratings);
  if (!result) return `Judge agreement: ${MISSING}.`;
  return `The judges reached the same preference on ${percent(result.agreement)} of ${ratings.length} pairs (Cohen's kappa ${decimal(result.kappa, 2)}; 0 is chance, 1 is perfect).`;
}

function preferredInCase(data: Data, caseId: string): string {
  const leans = JUDGE_IDS.map((judge) => {
    const outcomes = data.judged
      .filter((item) => item.grade.judge === judge && item.pair.caseId === caseId && item.pair.group === 'main')
      .map((item) => outcome(item, 'helium'));
    return outcomes.length ? Math.sign(outcomes.reduce((sum, value) => sum + value, 0)) : null;
  });
  if (leans.includes(null)) return MISSING;
  if (leans.some((lean) => lean !== leans[0])) return 'judges differ';
  return leans[0] === 0 ? 'tie' : label(leans[0]! > 0 ? 'helium' : 'sonnet');
}

function perCase(data: Data, cases: EvalCase[]): string {
  const order = CONTESTANT_IDS.map(label).join(' / ');
  const caseIds = [...new Set(data.runs.map((run) => run.caseId))].sort();
  if (!caseIds.length) return `Per case: ${MISSING}.`;
  const rows = caseIds.map((caseId) => {
    const evalCase = cases.find((item) => item.id === caseId);
    return [
      evalCase?.title ?? caseId,
      evalCase?.workType ?? MISSING,
      CONTESTANT_IDS.map((id) => passCount(runsOf(data, id, caseId))).join(' / '),
      ...JUDGE_IDS.map((judge) =>
        CONTESTANT_IDS.map((id) => decimal(mean(overallScores(data, judge, id, caseId)))).join(' / ')
      ),
      preferredInCase(data, caseId)
    ];
  });
  const header = [
    'Case',
    'Work type',
    'Passed',
    ...JUDGE_IDS.map((judge) => `Mean score, ${judgeLabel(judge)}`),
    'Both judges prefer'
  ];
  return [`Where a cell has three values they are ${order}.`, table(header, rows)].join('\n\n');
}

function failedChecks(data: Data, cases: EvalCase[]): string {
  if (!data.runs.length) return `Failed checks: ${MISSING}.`;
  const rows = byCase(data.runs, (run) => run.caseId).flatMap((runs) => {
    const caseId = runs[0].caseId;
    const names = [...new Set(runs.flatMap((run) => run.checks.map((check) => check.name)))];
    return names.map((name) => {
      const tallies = CONTESTANT_IDS.map((id) => {
        const results = runs
          .filter((run) => run.contestant === id)
          .flatMap((run) => run.checks.filter((check) => check.name === name));
        return { failed: results.filter((check) => !check.pass).length, total: results.length };
      });
      return {
        failed: tallies.reduce((sum, tally) => sum + tally.failed, 0),
        cells: [
          cases.find((item) => item.id === caseId)?.title ?? caseId,
          name,
          ...tallies.map((tally) => (tally.total ? `${tally.failed}/${tally.total}` : MISSING))
        ]
      };
    });
  });
  const failures = rows.filter((row) => row.failed > 0).sort((a, b) => b.failed - a.failed);
  const body = failures.length
    ? table(['Case', 'Check', ...CONTESTANT_IDS.map((id) => `${label(id)} failed`)], failures.map((row) => row.cells))
    : 'No checks failed.';
  const unfinished = CONTESTANT_IDS.flatMap((id) => {
    const runs = runsOf(data, id);
    const stopped = runs.filter((run) => run.status !== 'ok').length;
    const empty = runs.filter((run) => run.status === 'ok' && !run.diff.trim()).length;
    return stopped || empty ? [`${label(id)}: ${stopped} did not finish, ${empty} changed nothing`] : [];
  });
  return unfinished.length ? `${body}\n\n${unfinished.join('. ')}.` : body;
}

function familyBias(data: Data): string {
  const matchups: { group: Group; claude: ContestantId }[] = [
    { group: 'main', claude: 'sonnet' },
    { group: 'baseline', claude: 'opus' }
  ];
  const rows = matchups.map(({ group, claude }) => {
    const both = data.pairs
      .filter((pair) => isMatchup(pair, group, 'helium', claude))
      .flatMap((pair) => {
        const [neon, opus] = (['neon', 'opus'] as const).map((judge) =>
          data.judged.find((item) => item.pair.pairId === pair.pairId && item.grade.judge === judge)
        );
        return neon && opus ? [{ caseId: pair.caseId, gap: outcome(neon, 'helium') - outcome(opus, 'helium') }] : [];
      });
    const gap = mean(both.map((item) => item.gap));
    const interval = intervalOf(byCase(both, (item) => item.caseId).map((items) => items.map((item) => item.gap)));
    let reading = MISSING;
    if (interval) {
      if (interval.low > 0) reading = 'each judge leans towards its own family';
      else if (interval.high < 0) reading = 'each judge leans towards the other family';
      else reading = 'no clear family bias';
    }
    return [
      `${label('helium')} vs ${label(claude)}`,
      ...JUDGE_IDS.map((judge) => {
        const { difference } = headToHead(data, judge, group, 'helium', claude);
        return difference === null ? MISSING : signed(difference);
      }),
      differenceText(gap, interval),
      reading
    ];
  });
  const header = [
    'Matchup',
    ...JUDGE_IDS.map((judge) => `${judgeLabel(judge)} (${JUDGE_FAMILY[judge]})`),
    'Gap (95% interval)',
    'Reading'
  ];
  return [
    `Family bias: each judge's preference for ${label('helium')} (Gemini) over the Claude model. A positive gap means the ${judgeLabel('neon')} is kinder to Gemini than the ${judgeLabel('opus')} is.`,
    table(header, rows)
  ].join('\n\n');
}

function blindingSection(data: Data, checks: Blinding[]): string {
  const rows = checks.map((check) => [
    judgeLabel(check.judge),
    check.total ? `${check.correct}/${check.total}` : MISSING,
    String(check.unsure),
    check.p !== null && check.p < 0.001 ? '<0.001' : decimal(check.p, 3),
    check.reading
  ]);
  return [
    'After grading, each judge was asked separately which side the Gemini model wrote.',
    table(['Judge', 'Correct guesses', 'Unsure', 'p-value', 'Reading'], rows),
    familyBias(data)
  ].join('\n\n');
}

async function limits(data: Data, store: GradingStore): Promise<string> {
  const voids = await store.allVoids();
  const caseCount = new Set(data.runs.map((run) => run.caseId)).size;
  const voided = CONTESTANT_IDS.flatMap((id) => {
    const counts = new Map<string, number>();
    for (const item of voids.filter((entry) => entry.contestant === id)) {
      // Scrubbed before truncating so a cut can never leave part of a path behind.
      const reason = scrubDiff(item.reason).split('\n')[0].slice(0, 120);
      counts.set(reason, (counts.get(reason) ?? 0) + 1);
    }
    return [...counts].map(([reason, count]) => `  - ${label(id)}: ${count} x ${reason}`);
  });
  return [
    `- ${caseCount} case${caseCount === 1 ? '' : 's'} from one repository, so results may not carry over to other code.`,
    '- Costs are list prices as reported by each tool; in practice the runs came out of subscriptions.',
    '- Both judges share a family with a contestant, and the Opus judge is the same model as the Opus baseline.',
    `- The Opus baseline has only ${CONTESTANTS.opus.trials} trials per case, so its numbers are rough.`,
    voided.length ? `- Voided runs (not counted anywhere above):\n${voided.join('\n')}` : '- No runs were voided.'
  ].join('\n');
}

export async function writeReport({
  cases,
  store,
  outPath
}: {
  cases: EvalCase[];
  store: GradingStore;
  outPath: string;
}): Promise<string> {
  const pairs = (await store.loadPairs()) ?? [];
  const pairsById = new Map(pairs.map((pair) => [pair.pairId, pair]));
  const data: Data = {
    runs: await store.allRuns(),
    pairs,
    judged: (await store.allGrades()).flatMap((grade) => {
      const pair = pairsById.get(grade.pairId);
      return pair ? [{ pair, grade }] : [];
    })
  };
  const checks = await blinding(store);

  const sections = [
    `# ${label('helium')} vs ${label('sonnet')}: blind coding eval`,
    '## Answer',
    answer(data, checks),
    '## Summary',
    summary(data),
    '## Head to head',
    'Difference is wins minus losses as a share of pairs. Positive favours the first model; an interval that includes 0% could be chance.',
    headToHeadTable(data, 'main', [['helium', 'sonnet']]),
    agreement(data),
    `Baseline, ${label('opus')} against each:`,
    headToHeadTable(data, 'baseline', [['opus', 'helium'], ['opus', 'sonnet']]),
    '## Per case',
    perCase(data, cases),
    '## Checks that failed',
    failedChecks(data, cases),
    '## Was the grading blind?',
    blindingSection(data, checks),
    '## Limits',
    await limits(data, store)
  ];
  const report = scrubDiff(`${sections.join('\n\n')}\n`);
  await Bun.write(outPath, report);
  return report;
}
