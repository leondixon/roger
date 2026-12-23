import { describe, expect, test } from 'bun:test';
import { searchThreads } from '../src/lib/threadSearch';

function thread(id: string, over: Partial<Parameters<typeof searchThreads>[0][number]> = {}) {
  return {
    id,
    title: id,
    goal: '',
    branch: null,
    work_key: null,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    ...over
  };
}

const ids = (list: { id: string }[]) => list.map((t) => t.id);

describe('searchThreads', () => {
  test('an empty query lists the newest threads up to the limit', () => {
    const list = [
      thread('old', { updated_at: '2026-01-01T00:00:00Z' }),
      thread('new', { updated_at: '2026-03-01T00:00:00Z' }),
      thread('mid', { updated_at: '2026-02-01T00:00:00Z' })
    ];
    expect(ids(searchThreads(list, '  ', 2))).toEqual(['new', 'mid']);
  });

  test('matches title, issue key, branch and goal, best match first', () => {
    const list = [
      thread('goal', { title: 'A', goal: 'Speed up abc-12 import', updated_at: '2026-05-01T00:00:00Z' }),
      thread('branch', { title: 'B', branch: 'feature/abc-12-import' }),
      thread('title', { title: 'Fix ABC-12' }),
      thread('key', { title: 'C', work_key: 'ABC-12' }),
      thread('none', { title: 'Unrelated' })
    ];
    expect(ids(searchThreads(list, 'abc-12'))).toEqual(['key', 'title', 'branch', 'goal']);
  });

  test('words may match in different fields, and newer threads win a tie', () => {
    const list = [
      thread('older', { title: 'Sidebar tidy', goal: 'remove icons' }),
      thread('newer', { title: 'Sidebar work', goal: 'icons', updated_at: '2026-04-01T00:00:00Z' }),
      thread('half', { title: 'Sidebar only' })
    ];
    expect(ids(searchThreads(list, 'sidebar icons'))).toEqual(['newer', 'older']);
  });
});
