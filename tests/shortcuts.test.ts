import { describe, expect, test } from 'bun:test';
import {
  SHORTCUTS_STORAGE_KEY,
  eventToAccelerator,
  findShortcutConflict,
  formatAccelerator,
  loadShortcuts,
  matchesAccelerator,
  sanitizeShortcuts,
  saveShortcuts,
  type ShortcutBinding
} from '../src/lib/shortcuts';

const THEME: ShortcutBinding = {
  id: 'theme-toggle',
  keys: 'CommandOrControl+Shift+L',
  action: { type: 'command', command: 'toggle-theme' },
  enabled: true
};

function makeKeyEvent(
  overrides: Partial<Pick<KeyboardEvent, 'code' | 'key' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey'>>
) {
  return {
    code: '',
    key: '',
    metaKey: false,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    ...overrides
  };
}

describe('shortcuts', () => {
  test('matchesAccelerator respects Mac metaKey vs non-Mac ctrlKey', () => {
    const macCmd1 = makeKeyEvent({ code: 'Digit1', key: '1', metaKey: true });
    const winCtrl1 = makeKeyEvent({ code: 'Digit1', key: '1', ctrlKey: true });
    const bare1 = makeKeyEvent({ code: 'Digit1', key: '1' });

    expect(matchesAccelerator(macCmd1, 'CommandOrControl+1', true)).toBe(true);
    expect(matchesAccelerator(winCtrl1, 'CommandOrControl+1', true)).toBe(false);
    expect(matchesAccelerator(winCtrl1, 'CommandOrControl+1', false)).toBe(true);
    expect(matchesAccelerator(macCmd1, 'CommandOrControl+1', false)).toBe(false);
    expect(matchesAccelerator(bare1, 'CommandOrControl+1', true)).toBe(false);
  });

  test('eventToAccelerator validates modifiers and canonicalizes combos', () => {
    expect(eventToAccelerator(makeKeyEvent({ code: 'MetaLeft', key: 'Meta', metaKey: true }), true)).toEqual({
      accelerator: null,
      error: null
    });

    const bare = eventToAccelerator(makeKeyEvent({ code: 'KeyA', key: 'a' }), true);
    expect(bare.accelerator).toBeNull();
    expect(bare.error).toBeTruthy();

    const valid = eventToAccelerator(
      makeKeyEvent({ code: 'Digit5', key: '5', metaKey: true, shiftKey: true }),
      true
    );
    expect(valid).toEqual({ accelerator: 'CommandOrControl+Shift+5', error: null });
  });

  test('formatAccelerator renders Mac symbols and Windows/Linux labels', () => {
    expect(formatAccelerator('CommandOrControl+1', true)).toBe('⌘1');
    expect(formatAccelerator('CommandOrControl+Shift+T', true)).toBe('⌘⇧T');
    expect(formatAccelerator('CommandOrControl+1', false)).toBe('Ctrl+1');
    expect(formatAccelerator('CommandOrControl+Shift+T', false)).toBe('Ctrl+Shift+T');
  });

  test('findShortcutConflict detects custom and built-in collisions', () => {
    expect(findShortcutConflict('CommandOrControl+Shift+L', [THEME])?.kind).toBe('custom');
    expect(findShortcutConflict('CommandOrControl+Shift+L', [THEME], THEME.id)).toBeNull();
    expect(findShortcutConflict('CommandOrControl+Shift+L', [{ ...THEME, enabled: false }])).toBeNull();
    expect(findShortcutConflict('CommandOrControl+K', [THEME])?.kind).toBe('builtin');
  });

  test('shortcuts round-trip through storage', () => {
    const map = new Map<string, string>();
    const storage = {
      getItem: (k: string) => map.get(k) ?? null,
      setItem: (k: string, v: string) => {
        map.set(k, v);
      }
    };
    expect(loadShortcuts(storage)).toEqual([]);
    saveShortcuts(storage, [THEME]);
    expect(map.has(SHORTCUTS_STORAGE_KEY)).toBe(true);
    expect(loadShortcuts(storage)).toEqual([THEME]);
  });

  test('saved shortcuts for actions that are gone are dropped, the rest are kept', () => {
    const saved = [
      { id: 'model-neon', keys: 'CommandOrControl+1', scope: 'chat', action: { type: 'select-model', model: 'neon' }, enabled: true },
      { id: 'sidebar', keys: 'CommandOrControl+Shift+B', scope: 'global', action: { type: 'command', command: 'toggle-sidebar' }, enabled: true },
      { id: 'bogus', keys: 'CommandOrControl+9', scope: 'global', action: { type: 'bogus' }, enabled: true },
      { ...THEME, keys: 'Mod+Shift+L', scope: 'global' }
    ];
    expect(sanitizeShortcuts(saved)).toEqual([THEME]);
  });
});
