import {
  loadShortcuts,
  matchesAccelerator,
  normalizeAccelerator,
  saveShortcuts,
  type ShortcutAction,
  type ShortcutBinding
} from '../shortcuts';

function getStorage(): Storage | null {
  try {
    return typeof window !== 'undefined' ? window.localStorage : null;
  } catch {
    return null;
  }
}

class ShortcutsStore {
  bindings = $state<ShortcutBinding[]>(loadShortcuts(getStorage()));

  private persist() {
    saveShortcuts(getStorage(), this.bindings);
  }

  add(input: { keys: string; action: ShortcutAction }): ShortcutBinding {
    const binding: ShortcutBinding = {
      id: `custom-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
      keys: normalizeAccelerator(input.keys),
      action: input.action,
      enabled: true
    };
    this.bindings = [...this.bindings, binding];
    this.persist();
    return binding;
  }

  update(id: string, patch: Partial<Pick<ShortcutBinding, 'keys' | 'action' | 'enabled'>>): void {
    this.bindings = this.bindings.map((b) =>
      b.id === id
        ? {
            ...b,
            ...patch,
            keys: patch.keys !== undefined ? normalizeAccelerator(patch.keys) : b.keys
          }
        : b
    );
    this.persist();
  }

  remove(id: string): void {
    this.bindings = this.bindings.filter((b) => b.id !== id);
    this.persist();
  }

  findMatch(e: KeyboardEvent, isMac: boolean): ShortcutBinding | null {
    return this.bindings.find((b) => b.enabled && matchesAccelerator(e, b.keys, isMac)) ?? null;
  }
}

export const shortcutsStore = new ShortcutsStore();
