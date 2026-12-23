import type { PerfProcessUsage, PerfSample } from './types';

const FRAME_WINDOW_MS = 5_000;
const LONG_TASK_WINDOW_MS = 60_000;
const CAPACITY = 1_024;
const LATE_FACTOR = 1.5;
const PAUSE_GAP_MS = 1_000;

export interface FrameSummary {
  displayHz: number;
  lateFrames: number;
  drawsPerSecond: number;
  drawAvgMs: number;
  drawP95Ms: number;
  drawMaxMs: number;
}

export interface ProcessSummary {
  cpuPercent: number | null;
  memoryMb: number;
}

export interface LongTaskSummary {
  count: number;
  longestMs: number;
}

export type DesktopSampleResult =
  | { status: 'ok'; sample: PerfSample }
  | { status: 'unavailable' }
  | { status: 'restart-required' };

export function isMissingIpcHandler(err: unknown, channel: string): boolean {
  const message = err instanceof Error ? err.message : String(err ?? '');
  return message.includes(`No handler registered for '${channel}'`);
}

export function createDesktopSampler(
  fetchSample?: () => Promise<PerfSample>
): () => Promise<DesktopSampleResult> {
  if (!fetchSample) return async () => ({ status: 'unavailable' });
  let missingHandler = false;
  return async () => {
    if (missingHandler) return { status: 'restart-required' };
    try {
      return { status: 'ok', sample: await fetchSample() };
    } catch (err) {
      if (isMissingIpcHandler(err, 'perf:sample')) {
        missingHandler = true;
        return { status: 'restart-required' };
      }
      throw err;
    }
  };
}

class Ring {
  private readonly values = new Float64Array(CAPACITY);
  private next = 0;
  private size = 0;

  push(value: number): void {
    this.values[this.next] = value;
    this.next = (this.next + 1) % CAPACITY;
    this.size = Math.min(CAPACITY, this.size + 1);
  }

  clear(): void {
    this.size = 0;
  }

  toArray(): number[] {
    const start = this.next - this.size + CAPACITY;
    return Array.from({ length: this.size }, (_, i) => this.values[(start + i) % CAPACITY]);
  }
}

function percentile(values: readonly number[], share: number): number {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * share))];
}

export class FrameRecorder {
  private readonly ticks = new Ring();
  private readonly drawnAt = new Ring();
  private readonly drawMs = new Ring();
  private lastTickMs = 0;

  tick(nowMs: number): void {
    // why: a hidden window gets no frames, and that pause must not count as a slow frame.
    if (nowMs - this.lastTickMs > PAUSE_GAP_MS) this.clear();
    this.lastTickMs = nowMs;
    this.ticks.push(nowMs);
  }

  draw(nowMs: number, costMs: number): void {
    this.drawnAt.push(nowMs);
    this.drawMs.push(costMs);
  }

  clear(): void {
    this.ticks.clear();
    this.drawnAt.clear();
    this.drawMs.clear();
  }

  summary(nowMs: number): FrameSummary | null {
    const since = nowMs - FRAME_WINDOW_MS;
    const ticks = this.ticks.toArray().filter((at) => at >= since);
    const drawnAt = this.drawnAt.toArray();
    const costs = this.drawMs.toArray().filter((_, i) => drawnAt[i] >= since);
    if (ticks.length < 3 || costs.length === 0) return null;
    const gaps = ticks.slice(1).map((at, i) => at - ticks[i]);
    const usualGap = percentile(gaps, 0.5);
    const spanSeconds = (ticks[ticks.length - 1] - ticks[0]) / 1_000;
    return {
      displayHz: 1_000 / usualGap,
      lateFrames: gaps.filter((gap) => gap > usualGap * LATE_FACTOR).length,
      drawsPerSecond: costs.length / spanSeconds,
      drawAvgMs: costs.reduce((sum, ms) => sum + ms, 0) / costs.length,
      drawP95Ms: percentile(costs, 0.95),
      drawMaxMs: Math.max(...costs)
    };
  }
}

export function processUsage(
  previous: PerfSample | null,
  current: PerfSample,
  pick: (sample: PerfSample) => PerfProcessUsage | null
): ProcessSummary | null {
  const now = pick(current);
  if (!now) return null;
  const before = previous && pick(previous);
  const elapsedMs = previous ? current.atMs - previous.atMs : 0;
  const isComparable = before?.pid === now.pid && elapsedMs > 0;
  return {
    cpuPercent: isComparable
      ? Math.max(0, ((now.cpuSeconds - before.cpuSeconds) / (elapsedMs / 1_000)) * 100)
      : null,
    memoryMb: now.memoryMb
  };
}

export function watchLongTasks(): { summary: (nowMs: number) => LongTaskSummary; stop: () => void } {
  let tasks: { at: number; ms: number }[] = [];
  const observer = new PerformanceObserver((list) => {
    for (const entry of list.getEntries()) tasks.push({ at: entry.startTime, ms: entry.duration });
  });
  observer.observe({ type: 'longtask' });
  return {
    summary(nowMs) {
      tasks = tasks.filter((task) => task.at >= nowMs - LONG_TASK_WINDOW_MS);
      return { count: tasks.length, longestMs: Math.max(0, ...tasks.map((task) => task.ms)) };
    },
    stop: () => observer.disconnect()
  };
}
