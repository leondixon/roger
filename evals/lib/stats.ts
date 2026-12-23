export function mulberry32(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export function shuffle<T>(items: readonly T[], rng: () => number): T[] {
  const out = [...items];
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(rng() * (i + 1));
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
}

export function mean(values: readonly number[]): number | null {
  if (values.length === 0) return null;
  return values.reduce((sum, value) => sum + value, 0) / values.length;
}

/** `fraction` is 0..1; linear interpolation between the two nearest ranks. */
export function percentile(values: readonly number[], fraction: number): number | null {
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const rank = (sorted.length - 1) * fraction;
  const low = Math.floor(rank);
  const high = Math.ceil(rank);
  return sorted[low] + (sorted[high] - sorted[low]) * (rank - low);
}

export function median(values: readonly number[]): number | null {
  return percentile(values, 0.5);
}

/** Outcomes are +1 (win), -1 (loss) or 0 (tie). */
export function winLossTie(outcomes: readonly number[]): { wins: number; losses: number; ties: number } {
  return {
    wins: outcomes.filter((outcome) => outcome > 0).length,
    losses: outcomes.filter((outcome) => outcome < 0).length,
    ties: outcomes.filter((outcome) => outcome === 0).length
  };
}

export function passRate(runs: readonly { passed: boolean }[]): number | null {
  if (runs.length === 0) return null;
  return runs.filter((run) => run.passed).length / runs.length;
}

/** `kappa` is null when both raters only ever used the same single label. */
export function cohensKappa(ratings: readonly (readonly [string, string])[]): { agreement: number; kappa: number | null } | null {
  const n = ratings.length;
  if (n === 0) return null;
  const agreement = ratings.filter(([a, b]) => a === b).length / n;
  let expected = 0;
  for (const label of new Set(ratings.flat())) {
    const first = ratings.filter(([a]) => a === label).length / n;
    const second = ratings.filter(([, b]) => b === label).length / n;
    expected += first * second;
  }
  return { agreement, kappa: expected === 1 ? null : (agreement - expected) / (1 - expected) };
}

/** Exact two-sided binomial test against p = 0.5. */
export function binomialTwoSidedP(successes: number, trials: number): number | null {
  if (trials === 0) return null;
  let probability = 0.5 ** trials;
  let tail = probability;
  for (let k = 1; k <= Math.min(successes, trials - successes); k++) {
    probability *= (trials - k + 1) / k;
    tail += probability;
  }
  return Math.min(1, 2 * tail);
}

/**
 * 95% percentile interval. Runs of one case are not independent, so whole cases are
 * resampled first and then the items inside each chosen case.
 */
export function clusterBootstrap<T>(
  cases: readonly (readonly T[])[],
  statistic: (sample: T[]) => number,
  iterations: number,
  seed: number
): { low: number; high: number } | null {
  const clusters = cases.filter((items) => items.length > 0);
  if (clusters.length === 0) return null;
  const rng = mulberry32(seed);
  const pick = <U>(items: readonly U[]) => items[Math.floor(rng() * items.length)];
  const estimates: number[] = [];
  for (let i = 0; i < iterations; i++) {
    const sample: T[] = [];
    for (let c = 0; c < clusters.length; c++) {
      const items = pick(clusters);
      for (let k = 0; k < items.length; k++) sample.push(pick(items));
    }
    estimates.push(statistic(sample));
  }
  return { low: percentile(estimates, 0.025)!, high: percentile(estimates, 0.975)! };
}
