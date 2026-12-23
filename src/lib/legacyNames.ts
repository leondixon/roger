const OLD_STORAGE_PREFIX = 'clankers.';

type LegacyWindow = Window & { clankers?: Window['rogerDesktop'] };

export function adoptLegacyNames(win: Window): void {
  // why: dev mode hot-reloads this renderer inside a running window whose preload still exposes the old bridge name.
  const bridge = (win as LegacyWindow).clankers;
  if (bridge) win.rogerDesktop ??= bridge;
  adoptStorageKeys(win);
}

function adoptStorageKeys(win: Window): void {
  try {
    const storage = win.localStorage;
    const oldKeys = Array.from({ length: storage.length }, (_, index) => storage.key(index) ?? '').filter((key) =>
      key.startsWith(OLD_STORAGE_PREFIX)
    );
    for (const oldKey of oldKeys) adoptStorageKey(storage, oldKey);
  } catch {
    // why: blocked storage must not stop the app from starting.
  }
}

function adoptStorageKey(storage: Storage, oldKey: string): void {
  const newKey = `roger.${oldKey.slice(OLD_STORAGE_PREFIX.length)}`;
  const value = storage.getItem(oldKey);
  try {
    if (value !== null && storage.getItem(newKey) === null) storage.setItem(newKey, value);
    storage.removeItem(oldKey);
  } catch {
    // why: a failed write leaves the old key in place for the next launch to retry.
  }
}

if (typeof window !== 'undefined') adoptLegacyNames(window);
