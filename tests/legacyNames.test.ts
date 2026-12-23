import { describe, expect, test } from 'bun:test';
import { adoptLegacyNames } from '../src/lib/legacyNames';

function fakeStorage(entries: Record<string, string>, failWrites = false): Storage {
  const data = new Map(Object.entries(entries));
  return {
    get length() {
      return data.size;
    },
    key: (index: number) => [...data.keys()][index] ?? null,
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => {
      if (failWrites) throw new Error('quota exceeded');
      data.set(key, value);
    },
    removeItem: (key: string) => void data.delete(key),
    clear: () => data.clear()
  };
}

function fakeWindow(parts: Record<string, unknown>): Window {
  return { localStorage: fakeStorage({}), ...parts } as unknown as Window;
}

function snapshot(storage: Storage): Record<string, string | null> {
  const keys = Array.from({ length: storage.length }, (_, index) => storage.key(index)!);
  return Object.fromEntries(keys.map((key) => [key, storage.getItem(key)]));
}

describe('adoptLegacyNames', () => {
  test('moves every saved preference to its new key and leaves unrelated keys alone', () => {
    const localStorage = fakeStorage({
      'clankers.linearPane': 'a',
      'clankers.orchestrator.replyCards.v1': 'b',
      'roger.setup.seen': '1',
      theme: 'dark',
      clankersish: 'c'
    });
    adoptLegacyNames(fakeWindow({ localStorage }));
    expect(snapshot(localStorage)).toEqual({
      'roger.linearPane': 'a',
      'roger.orchestrator.replyCards.v1': 'b',
      'roger.setup.seen': '1',
      theme: 'dark',
      clankersish: 'c'
    });
  });

  test('does not overwrite a value already saved under the new key', () => {
    const localStorage = fakeStorage({ 'clankers.orbitStyle': 'old', 'roger.orbitStyle': 'new' });
    adoptLegacyNames(fakeWindow({ localStorage }));
    expect(snapshot(localStorage)).toEqual({ 'roger.orbitStyle': 'new' });
  });

  test('keeps the old key when the new one cannot be written', () => {
    const localStorage = fakeStorage({ 'clankers.savedApprovals': 'a', 'clankers.slackPanel': 'b' }, true);
    adoptLegacyNames(fakeWindow({ localStorage }));
    expect(snapshot(localStorage)).toEqual({ 'clankers.savedApprovals': 'a', 'clankers.slackPanel': 'b' });
  });

  test('does nothing to storage when it is blocked', () => {
    const win = {
      get localStorage(): Storage {
        throw new Error('blocked');
      }
    } as unknown as Window;
    expect(() => adoptLegacyNames(win)).not.toThrow();
  });

  test('adopts the old bridge when the new one is missing', () => {
    const clankers = { isElectron: true };
    const win = fakeWindow({ clankers });
    adoptLegacyNames(win);
    expect(win.rogerDesktop as unknown).toBe(clankers);
  });

  test('keeps the new bridge when both exist', () => {
    const rogerDesktop = { isElectron: true };
    const win = fakeWindow({ rogerDesktop, clankers: { isElectron: true } });
    adoptLegacyNames(win);
    expect(win.rogerDesktop as unknown).toBe(rogerDesktop);
  });

  test('leaves the bridge unset in a plain browser', () => {
    const win = fakeWindow({});
    adoptLegacyNames(win);
    expect(win.rogerDesktop).toBeUndefined();
  });
});
