import type { ContestantId, PairPlan, PairSide, RunRecord } from '../types';
import { mulberry32, shuffle } from './stats';

type Matchup = [PairSide, PairSide];

export function planPairs(runs: RunRecord[], seed: number): PairPlan[] {
  const rng = mulberry32(seed);
  const bySlot = new Map(runs.map((run) => [`${run.caseId}/${run.contestant}/${run.trial}`, run]));
  const caseIds = [...new Set(runs.map((run) => run.caseId))].sort();
  const pairs: PairPlan[] = [];

  const hex = () => Math.floor(rng() * 4294967296).toString(16).padStart(8, '0');

  for (const caseId of caseIds) {
    const trialsOf = (contestant: ContestantId) =>
      runs
        .filter((run) => run.caseId === caseId && run.contestant === contestant)
        .map((run) => run.trial)
        .sort((a, b) => a - b);
    const matchup = (first: ContestantId, second: ContestantId, trial: number): Matchup[] => {
      const a = bySlot.get(`${caseId}/${first}/${trial}`);
      const b = bySlot.get(`${caseId}/${second}/${trial}`);
      if (!a || !b) return [];
      return [[{ runId: a.runId, contestant: first }, { runId: b.runId, contestant: second }]];
    };

    const main = trialsOf('helium').flatMap((trial) => matchup('helium', 'sonnet', trial));
    const baseline = trialsOf('opus').flatMap((trial) => [
      ...matchup('opus', 'helium', trial),
      ...matchup('opus', 'sonnet', trial)
    ]);

    for (const [group, matchups] of [['main', main], ['baseline', baseline]] as const) {
      const firstIsX = balancedFlags(matchups.length, rng);
      matchups.forEach(([first, second], index) => {
        const [x, y] = firstIsX[index] ? [first, second] : [second, first];
        pairs.push({ pairId: hex() + hex(), caseId, group, x, y });
      });
    }
  }

  return shuffle(pairs, rng);
}

function balancedFlags(count: number, rng: () => number): boolean[] {
  const trues = Math.floor(count / 2) + (count % 2 === 1 && rng() < 0.5 ? 1 : 0);
  return shuffle(Array.from({ length: count }, (_, index) => index < trues), rng);
}
