export const SHORTCUTS_STORAGE_KEY = 'roger.shortcuts.v1';

export type ShortcutCommandId =
  | 'new-chat'
  | 'search'
  | 'settings'
  | 'toggle-panel'
  | 'toggle-linear-pane'
  | 'toggle-theme'
  | 'toggle-performance'
  | 'stop-generation';

export interface ShortcutAction {
  type: 'command';
  command: ShortcutCommandId;
}

export interface ShortcutBinding {
  id: string;
  /** Canonical Electron-style accelerator, e.g. `CommandOrControl+Shift+T`. */
  keys: string;
  action: ShortcutAction;
  enabled: boolean;
}

export interface BuiltinShortcutInfo {
  id: string;
  label: string;
  description: string;
  keys: string;
  command: ShortcutCommandId;
}

export interface ShortcutCommandOption {
  id: ShortcutCommandId;
  label: string;
  description: string;
}

export const SHORTCUT_COMMAND_OPTIONS: ShortcutCommandOption[] = [
  { id: 'new-chat', label: 'New request', description: 'Jump to the launcher to ask Roger for something.' },
  { id: 'search', label: 'Search & commands', description: 'Search threads and run commands.' },
  { id: 'toggle-panel', label: 'Toggle threads', description: 'Show or hide the threads panel.' },
  { id: 'toggle-linear-pane', label: 'Toggle Linear issues', description: 'Show or hide the Linear panel.' },
  { id: 'toggle-theme', label: 'Toggle theme', description: 'Switch between light and dark appearance.' },
  { id: 'toggle-performance', label: 'Toggle performance readout', description: 'Show or hide frame rate, CPU and memory.' },
  { id: 'stop-generation', label: 'Stop Roger’s reply', description: 'Interrupt what Roger is answering now.' },
  { id: 'settings', label: 'Open Settings', description: 'Open the Settings dialog.' }
];

export const BUILTIN_SHORTCUTS: BuiltinShortcutInfo[] = [
  { id: 'builtin-new-chat', label: 'New request', description: 'Jump to the launcher', keys: 'CommandOrControl+N', command: 'new-chat' },
  { id: 'builtin-search', label: 'Search & commands', description: 'Search threads and run commands', keys: 'CommandOrControl+K', command: 'search' },
  { id: 'builtin-panel', label: 'Toggle threads', description: 'Show or hide the threads panel', keys: 'CommandOrControl+\\', command: 'toggle-panel' },
  { id: 'builtin-linear', label: 'Toggle Linear issues', description: 'Show or hide the Linear panel', keys: 'CommandOrControl+Shift+\\', command: 'toggle-linear-pane' },
  { id: 'builtin-stop', label: 'Stop Roger’s reply', description: 'Threads keep going', keys: 'CommandOrControl+.', command: 'stop-generation' },
  { id: 'builtin-settings', label: 'Settings', description: 'Open Settings', keys: 'CommandOrControl+,', command: 'settings' }
];

const CODE_TO_KEY: Record<string, string> = {
  Space: 'Space',
  ArrowUp: 'Up',
  ArrowDown: 'Down',
  ArrowLeft: 'Left',
  ArrowRight: 'Right',
  Enter: 'Return',
  Backspace: 'Backspace',
  Delete: 'Delete',
  Comma: ',',
  Period: '.',
  Slash: '/',
  Semicolon: ';',
  Quote: "'",
  BracketLeft: '[',
  BracketRight: ']',
  Backslash: '\\',
  Minus: '-',
  Equal: '=',
  Backquote: '`'
};

const KEY_TO_CODE: Record<string, string> = Object.fromEntries(
  Object.entries(CODE_TO_KEY).map(([code, key]) => [key.toLowerCase(), code])
);

export function acceleratorKeyFromEvent(e: Pick<KeyboardEvent, 'code' | 'key'>): string | null {
  const code = e.code || '';
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit\d$/.test(code)) return code.slice(5);
  if (/^F\d{1,2}$/.test(code)) return code;
  if (CODE_TO_KEY[code]) return CODE_TO_KEY[code];

  // Fallback for synthetic KeyboardEvents that only set `key`.
  const key = e.key || '';
  if (/^[a-zA-Z]$/.test(key)) return key.toUpperCase();
  if (/^\d$/.test(key)) return key;
  if (/^F\d{1,2}$/i.test(key)) return key.toUpperCase();
  if (key === ' ') return 'Space';
  if (KEY_TO_CODE[key.toLowerCase()]) return CODE_TO_KEY[KEY_TO_CODE[key.toLowerCase()]];
  return null;
}

export interface ParsedAccelerator {
  mod: boolean;
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  key: string;
}

export function parseAccelerator(accel: string): ParsedAccelerator | null {
  const parts = accel
    .split('+')
    .map((p) => p.trim())
    .filter(Boolean);
  if (parts.length === 0) return null;

  let mod = false;
  let ctrl = false;
  let alt = false;
  let shift = false;
  let key = '';

  for (const part of parts) {
    const lower = part.toLowerCase();
    if (lower === 'commandorcontrol' || lower === 'cmdorctrl' || lower === 'mod' || lower === 'command' || lower === 'cmd') {
      mod = true;
    } else if (lower === 'control' || lower === 'ctrl') {
      ctrl = true;
    } else if (lower === 'alt' || lower === 'option') {
      alt = true;
    } else if (lower === 'shift') {
      shift = true;
    } else {
      key = part.length === 1 ? part.toUpperCase() : part;
    }
  }

  if (!key) return null;
  return { mod, ctrl, alt, shift, key };
}

export function normalizeAccelerator(accel: string): string {
  const parsed = parseAccelerator(accel);
  if (!parsed) return accel.trim();
  const out: string[] = [];
  if (parsed.mod) out.push('CommandOrControl');
  if (parsed.ctrl) out.push('Control');
  if (parsed.alt) out.push('Alt');
  if (parsed.shift) out.push('Shift');
  out.push(parsed.key);
  return out.join('+');
}

export function eventToAccelerator(
  e: Pick<KeyboardEvent, 'code' | 'key' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey'>,
  isMac: boolean
): { accelerator: string | null; error: string | null } {
  if (['Meta', 'Control', 'Shift', 'Alt', 'OS'].includes(e.key)) {
    return { accelerator: null, error: null };
  }
  const key = acceleratorKeyFromEvent(e);
  if (!key) {
    return { accelerator: null, error: 'That key can’t be used. Try a letter, number, or symbol.' };
  }
  const mods: string[] = [];
  if (isMac ? e.metaKey : e.ctrlKey) mods.push('CommandOrControl');
  if (isMac && e.ctrlKey) mods.push('Control');
  if (e.altKey) mods.push('Alt');
  if (e.shiftKey) mods.push('Shift');

  if (!mods.some((m) => m !== 'Shift')) {
    return {
      accelerator: null,
      error: `Include ${isMac ? '⌘, ⌃, or ⌥' : 'Ctrl or Alt'} so the shortcut doesn’t clash with typing.`
    };
  }
  return { accelerator: [...mods, key].join('+'), error: null };
}

export function matchesAccelerator(
  e: Pick<KeyboardEvent, 'code' | 'key' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey'>,
  accel: string,
  isMac: boolean
): boolean {
  const parsed = parseAccelerator(accel);
  if (!parsed) return false;

  const expectMeta = isMac ? parsed.mod : false;
  const expectCtrl = isMac ? parsed.ctrl : parsed.mod || parsed.ctrl;

  if (Boolean(e.metaKey) !== expectMeta) return false;
  if (Boolean(e.ctrlKey) !== expectCtrl) return false;
  if (Boolean(e.altKey) !== parsed.alt) return false;
  if (Boolean(e.shiftKey) !== parsed.shift) return false;

  const eventKey = acceleratorKeyFromEvent(e);
  if (!eventKey) return false;
  return eventKey.toLowerCase() === parsed.key.toLowerCase();
}

export function formatAccelerator(accel: string, isMac: boolean): string {
  const parts = accel
    .split('+')
    .map((p) => p.trim())
    .filter(Boolean);
  const map: Record<string, string> = isMac
    ? {
        commandorcontrol: '⌘',
        cmdorctrl: '⌘',
        mod: '⌘',
        command: '⌘',
        cmd: '⌘',
        control: '⌃',
        ctrl: '⌃',
        alt: '⌥',
        option: '⌥',
        shift: '⇧',
        space: 'Space',
        return: '↵',
        backspace: '⌫',
        delete: '⌦',
        up: '↑',
        down: '↓',
        left: '←',
        right: '→'
      }
    : {
        commandorcontrol: 'Ctrl',
        cmdorctrl: 'Ctrl',
        mod: 'Ctrl',
        command: 'Ctrl',
        cmd: 'Ctrl',
        control: 'Ctrl',
        ctrl: 'Ctrl',
        alt: 'Alt',
        option: 'Alt',
        shift: 'Shift',
        super: 'Win',
        space: 'Space',
        return: 'Enter'
      };
  const out = parts.map((p) => map[p.toLowerCase()] ?? p);
  return isMac ? out.join('') : out.join('+');
}

export function describeShortcutAction(action: ShortcutAction): string {
  return SHORTCUT_COMMAND_OPTIONS.find((c) => c.id === action.command)?.label ?? action.command;
}

const VALID_COMMANDS = new Set<string>(SHORTCUT_COMMAND_OPTIONS.map((c) => c.id));

function isValidAction(raw: unknown): raw is ShortcutAction {
  if (!raw || typeof raw !== 'object') return false;
  const { type, command } = raw as Record<string, unknown>;
  return type === 'command' && typeof command === 'string' && VALID_COMMANDS.has(command);
}

/** Shortcuts saved for actions that no longer exist are dropped. */
export function sanitizeShortcuts(raw: unknown): ShortcutBinding[] {
  if (!Array.isArray(raw)) return [];
  const seenIds = new Set<string>();
  const out: ShortcutBinding[] = [];

  for (const item of raw) {
    if (!item || typeof item !== 'object') continue;
    const obj = item as Record<string, unknown>;
    const id = typeof obj.id === 'string' && obj.id.trim() ? obj.id.trim() : `shortcut-${out.length + 1}`;
    if (seenIds.has(id)) continue;
    const keys = typeof obj.keys === 'string' ? normalizeAccelerator(obj.keys) : '';
    if (!keys || !parseAccelerator(keys)) continue;
    if (!isValidAction(obj.action)) continue;
    const enabled = typeof obj.enabled === 'boolean' ? obj.enabled : true;

    seenIds.add(id);
    out.push({
      id,
      keys,
      action: { type: 'command', command: obj.action.command },
      enabled
    });
  }
  return out;
}

export function loadShortcuts(storage: Pick<Storage, 'getItem'> | null | undefined): ShortcutBinding[] {
  if (!storage) return [];
  try {
    const raw = storage.getItem(SHORTCUTS_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (Array.isArray(parsed)) return sanitizeShortcuts(parsed);
    if (parsed && typeof parsed === 'object' && Array.isArray((parsed as { bindings?: unknown }).bindings)) {
      return sanitizeShortcuts((parsed as { bindings: unknown }).bindings);
    }
    return [];
  } catch {
    return [];
  }
}

export function saveShortcuts(
  storage: Pick<Storage, 'setItem'> | null | undefined,
  bindings: ShortcutBinding[]
): void {
  if (!storage) return;
  try {
    storage.setItem(SHORTCUTS_STORAGE_KEY, JSON.stringify({ version: 1, bindings }));
  } catch {
    // ignore quota / privacy errors
  }
}

export function findShortcutConflict(
  keys: string,
  bindings: ShortcutBinding[],
  excludeId?: string
): { kind: 'custom'; binding: ShortcutBinding } | { kind: 'builtin'; builtin: BuiltinShortcutInfo } | null {
  const norm = normalizeAccelerator(keys).toLowerCase();
  for (const b of bindings) {
    if (excludeId && b.id === excludeId) continue;
    if (!b.enabled) continue;
    if (normalizeAccelerator(b.keys).toLowerCase() === norm) return { kind: 'custom', binding: b };
  }
  const builtin = BUILTIN_SHORTCUTS.find((b) => normalizeAccelerator(b.keys).toLowerCase() === norm);
  if (builtin) return { kind: 'builtin', builtin };
  return null;
}
