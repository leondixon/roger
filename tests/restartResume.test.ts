import { describe, expect, test } from 'bun:test';
import { formatRestartResumeToast, isResumedAfterRestart, latestRestartResume } from '../src/lib/restartResume';

const OLD = '2026-12-23T10:00:00.000Z';
const NEW = '2026-12-23T11:00:00.000Z';

describe('restart resume', () => {
  test('labels a thread only while its resumed turn is live', () => {
    expect(isResumedAfterRestart({ status: 'running', auto_resumed_at: NEW })).toBe(true);
    expect(isResumedAfterRestart({ status: 'needs_approval', auto_resumed_at: NEW })).toBe(true);
    expect(isResumedAfterRestart({ status: 'paused', auto_resumed_at: NEW })).toBe(false);
    expect(isResumedAfterRestart({ status: 'running', auto_resumed_at: null })).toBe(false);
    expect(isResumedAfterRestart({ status: 'running' })).toBe(false);
  });

  test('counts only the threads from the latest restart', () => {
    expect(
      latestRestartResume([
        { status: 'running', auto_resumed_at: OLD },
        { status: 'running', auto_resumed_at: NEW },
        { status: 'needs_approval', auto_resumed_at: NEW },
        { status: 'paused', auto_resumed_at: NEW },
        { status: 'running' }
      ])
    ).toEqual({ at: NEW, count: 2 });
    expect(latestRestartResume([{ status: 'running' }])).toBeNull();
  });

  test('words the toast for one or many threads', () => {
    expect(formatRestartResumeToast(1)).toBe('Resumed 1 thread after a restart');
    expect(formatRestartResumeToast(3)).toBe('Resumed 3 threads after a restart');
  });
});
