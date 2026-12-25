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

  test('finds a thread by its issue key or its R- number', () => {
    const list = [
      thread('linear', { work_key: 'CA-964', ticket_number: 163 }),
      thread('internal', { ticket_number: 16 }),
      thread('titled', { title: 'Follow up r-16', updated_at: '2025-01-01T00:00:00Z' })
    ];
    expect(ids(searchThreads(list, 'R-163'))).toEqual(['linear']);
    expect(ids(searchThreads(list, 'ca-964'))).toEqual(['linear']);
    expect(ids(searchThreads(list, 'r-16'))).toEqual(['internal', 'titled', 'linear']);
    expect(ids(searchThreads(list, 'r-1'))).toEqual(['titled', 'linear', 'internal']);
  });

  test('finds a thread by its project-prefixed internal ticket ID with R- fallback', () => {
    const prefixes = new Map([['p-aoe', 'AOES']]);
    const list = [
      thread('aoe', { ticket_number: 42, project_id: 'p-aoe' }),
      thread('fallback', { ticket_number: 42, project_id: 'p-unknown' }),
      thread('linear', { work_key: 'CA-964', ticket_number: 7, project_id: 'p-aoe' })
    ];
    expect(ids(searchThreads(list, 'AOES-42', undefined, prefixes))).toEqual(['aoe']);
    expect(ids(searchThreads(list, 'aoes-7', undefined, prefixes))).toEqual(['linear']);
    expect(ids(searchThreads(list, 'r-42', undefined, prefixes))).toEqual(['fallback']);
  });
});
