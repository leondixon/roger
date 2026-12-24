import { afterEach, beforeEach, describe, expect, test } from 'bun:test';
import { EventEmitter } from 'node:events';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import os from 'node:os';
import path from 'node:path';

const require = createRequire(import.meta.url);
const {
  createTestMode,
  guardElectron,
  isolateProcess,
  prepareReadyApp,
  waitForBackend
} = require('../electron/testMode.cjs');

let base: string;
let appData: string;
let live: string;
let root: string;

beforeEach(() => {
  base = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'roger-test-mode-')));
  appData = path.join(base, 'appData');
  live = path.join(appData, 'Clankers');
  root = path.join(base, 'sandbox');
  for (const dir of [live, root]) fs.mkdirSync(dir, { recursive: true });
  mark(root);
});

afterEach(() => fs.rmSync(base, { recursive: true, force: true }));

function mark(dir: string) {
  fs.writeFileSync(path.join(dir, 'sandbox.json'), '{}');
}

function create(extra: Record<string, string | undefined> = {}) {
  const env = {
    ROGER_TEST: '1',
    ROGER_TEST_ROOT: root,
    ROGER_PORT: '50123',
    ROGER_AUTH_TOKEN: 'token',
    ...extra
  };
  return createTestMode({ env, appData });
}

describe('createTestMode', () => {
  test.each([undefined, '', '0'])('is off when ROGER_TEST is %p', (value) => {
    expect(createTestMode({ env: { ROGER_TEST: value }, appData })).toBeNull();
  });

  test('keeps the profile inside the sandbox root', () => {
    const mode = create();
    expect(mode).toMatchObject({
      appName: 'Roger Test',
      hidden: true,
      port: 50123,
      root,
      userData: path.join(root, 'profile'),
      size: null,
      windowOptions: {},
      theme: null,
      devServerOrigin: null
    });
    expect(fs.statSync(mode.userData).isDirectory()).toBe(true);
    expect(create({ ROGER_TEST_SHOW: '1' }).hidden).toBe(false);
  });

  test('refuses a missing, relative, absent or unmarked root', () => {
    expect(() => create({ ROGER_TEST_ROOT: undefined })).toThrow('required');
    expect(() => create({ ROGER_TEST_ROOT: 'sandbox' })).toThrow('absolute');
    expect(() => create({ ROGER_TEST_ROOT: path.join(base, 'nope') })).toThrow('not an existing folder');
    fs.rmSync(path.join(root, 'sandbox.json'));
    expect(() => create()).toThrow('marker');
  });

  test('refuses a root that is, contains or sits inside the live folder', () => {
    const inside = path.join(live, 'worktrees', 'sandbox');
    fs.mkdirSync(inside, { recursive: true });
    for (const dir of [live, inside, appData, base]) {
      mark(dir);
      expect(() => create({ ROGER_TEST_ROOT: dir })).toThrow('live Roger folder');
    }
    expect(fs.existsSync(path.join(live, 'profile'))).toBe(false);
  });

  test('refuses the folder that would hold the live profile before it exists', () => {
    fs.rmSync(live, { recursive: true });
    mark(appData);
    expect(() => create({ ROGER_TEST_ROOT: appData })).toThrow('live Roger folder');
    expect(create().root).toBe(root);
  });

  test('sees through symlinks and letter case to the live folder', () => {
    mark(live);
    const link = path.join(base, 'link');
    fs.symlinkSync(live, link);
    expect(() => create({ ROGER_TEST_ROOT: link })).toThrow('live Roger folder');
    const shouted = path.join(appData, 'CLANKERS');
    if (fs.existsSync(shouted)) expect(() => create({ ROGER_TEST_ROOT: shouted })).toThrow('live Roger folder');
  });

  test('refuses a profile symlinked elsewhere', () => {
    fs.symlinkSync(live, path.join(root, 'profile'));
    expect(() => create()).toThrow('must not be a symlink');
  });

  test.each([undefined, '', 'abc', '0', '70000'])('refuses the port %p', (port) => {
    expect(() => create({ ROGER_PORT: port })).toThrow('ROGER_PORT must be a port number');
  });

  test('refuses the live port and a missing token', () => {
    expect(() => create({ ROGER_PORT: '47821' })).toThrow('live Roger');
    expect(() => create({ ROGER_PORT: '047821' })).toThrow('live Roger');
    expect(() => create({ ROGER_AUTH_TOKEN: undefined })).toThrow('ROGER_AUTH_TOKEN');
  });

  test('reads the window size and theme', () => {
    const mode = create({ ROGER_TEST_SIZE: '1280x800', ROGER_TEST_THEME: 'light' });
    expect(mode.theme).toBe('light');
    expect(mode.windowOptions).toEqual({
      width: 1280,
      height: 800,
      useContentSize: true,
      enableLargerThanScreen: true,
      minWidth: 780,
      minHeight: 540
    });
    expect(create({ ROGER_TEST_SIZE: '400x300' }).windowOptions).toMatchObject({ minWidth: 400, minHeight: 300 });
  });

  test.each(['1280', '1280X800', '0x800', '1280x99999', 'x'])('refuses the size %p', (size) => {
    expect(() => create({ ROGER_TEST_SIZE: size })).toThrow('ROGER_TEST_SIZE');
  });

  test('refuses an unknown theme', () => {
    expect(() => create({ ROGER_TEST_THEME: 'blue' })).toThrow('ROGER_TEST_THEME');
  });

  test('takes a loopback dev server', () => {
    expect(create({ ROGER_DEV_SERVER_URL: 'http://127.0.0.1:5173/' }).devServerOrigin).toBe('http://127.0.0.1:5173');
  });

  test.each([
    'http://localhost:5173',
    'https://127.0.0.1:5173',
    'http://127.0.0.1',
    'http://127.0.0.1:5173/app',
    'http://127.0.0.1:5173@example.com',
    'http://127.0.0.1:47821'
  ])('refuses the dev server %p', (url) => {
    expect(() => create({ ROGER_DEV_SERVER_URL: url })).toThrow('ROGER_DEV_SERVER_URL');
  });
});

const REAL_CALL_NAMES = [
  'show',
  'showInactive',
  'focus',
  'restore',
  'maximize',
  'moveTop',
  'setAlwaysOnTop',
  'setVisibleOnAllWorkspaces',
  'setFullScreen'
];

function fakeElectron() {
  const calls: string[] = [];
  class BrowserWindow {
    static getAllWindows = () => ['window'];
    constructor(public options: any) {}
  }
  for (const name of REAL_CALL_NAMES) {
    (BrowserWindow.prototype as any)[name] = () => calls.push(name);
  }
  const record = (name: string) => () => calls.push(name);
  const menu = { popup: record('popup') };
  return {
    calls,
    menu,
    electron: {
      BrowserWindow,
      Menu: { buildFromTemplate: () => menu, setApplicationMenu: record('setApplicationMenu') },
      dialog: {
        showOpenDialog: record('showOpenDialog'),
        showSaveDialog: record('showSaveDialog'),
        showMessageBox: record('showMessageBox')
      },
      clipboard: { writeText: record('writeText'), writeImage: record('writeImage') },
      shell: {
        openExternal: record('openExternal'),
        openPath: record('openPath'),
        showItemInFolder: record('showItemInFolder')
      }
    }
  };
}

describe('guardElectron', () => {
  test('never shows or focuses a hidden window', () => {
    const { calls, electron } = fakeElectron();
    const { BrowserWindow } = guardElectron({ hidden: true }, electron);
    const win = new BrowserWindow({ width: 10, show: true, webPreferences: { sandbox: true } });
    for (const name of REAL_CALL_NAMES) win[name]();

    expect(calls).toEqual([]);
    expect(win.options).toEqual({
      width: 10,
      show: false,
      webPreferences: { sandbox: true, backgroundThrottling: false, disableDialogs: true }
    });
    expect(BrowserWindow.getAllWindows()).toEqual(['window']);
    expect(win.constructor.name).toBe('BrowserWindow');
  });

  test('cancels dialogs and popups while hidden', async () => {
    const { calls, menu, electron } = fakeElectron();
    const guarded = guardElectron({ hidden: true }, electron);

    expect(await guarded.dialog.showOpenDialog({})).toEqual({ canceled: true, filePaths: [] });
    expect(await guarded.dialog.showSaveDialog({}, {})).toEqual({ canceled: true, filePath: '' });
    expect((await guarded.dialog.showMessageBox({ buttons: ['OK'] })).response).toBe(0);
    expect((await guarded.dialog.showMessageBox({}, { defaultId: 0, cancelId: 1 })).response).toBe(1);

    let closed = false;
    guarded.Menu.buildFromTemplate([]).popup({ callback: () => (closed = true) });
    expect(closed).toBe(true);
    guarded.Menu.setApplicationMenu(menu);
    expect(calls).toEqual(['setApplicationMenu']);
  });

  test('keeps real windows, dialogs and menus when shown', () => {
    const { electron } = fakeElectron();
    const guarded = guardElectron({ hidden: false }, electron);
    expect(guarded.BrowserWindow).toBe(electron.BrowserWindow);
    expect(guarded.dialog).toBe(electron.dialog);
    expect(guarded.Menu).toBe(electron.Menu);
  });

  test.each([true, false])('never opens anything or touches the clipboard (hidden: %p)', async (hidden) => {
    const { calls, electron } = fakeElectron();
    const lines: string[] = [];
    const { shell, clipboard } = guardElectron({ hidden }, electron, (line: string) => lines.push(line));

    await shell.openExternal('https://example.com/');
    expect(await shell.openPath('/tmp/a')).toBe('');
    shell.showItemInFolder('/tmp/b');
    clipboard.writeText('hello');
    expect(clipboard.readText()).toBe('hello');
    clipboard.writeImage({});
    expect(clipboard.availableFormats()).toEqual(['image/png']);

    expect(calls).toEqual([]);
    expect(lines).toEqual([
      '[test] would open https://example.com/',
      '[test] would open /tmp/a',
      '[test] would open /tmp/b'
    ]);
  });
});

function fakeApp() {
  const calls: unknown[][] = [];
  const record =
    (name: string) =>
    (...args: unknown[]) =>
      calls.push([name, ...args]);
  const app = {
    quit: record('quit'),
    exit: record('exit'),
    focus: record('focus'),
    hide: record('hide'),
    setActivationPolicy: record('setActivationPolicy'),
    commandLine: { appendSwitch: record('appendSwitch') }
  };
  const proc = Object.assign(new EventEmitter(), {
    stdin: Object.assign(new EventEmitter(), { resume: record('resume') })
  });
  return { calls, app, proc };
}

describe('isolateProcess', () => {
  test('quits when the launcher closes stdin and exits 1 on a crash', () => {
    const { calls, app, proc } = fakeApp();
    const lines: string[] = [];
    isolateProcess({ hidden: true }, { app, proc, log: (line: string) => lines.push(line) });
    proc.stdin.emit('end');
    proc.emit('uncaughtException', new Error('boom'));

    expect(calls).toContainEqual(['quit']);
    expect(calls).toContainEqual(['exit', 1]);
    expect(lines[0]).toContain('boom');
  });

  test('cannot take focus while hidden', () => {
    const { calls, app, proc } = fakeApp();
    isolateProcess({ hidden: true }, { app, proc });
    app.focus({ steal: true });
    app.hide();
    expect(calls.map(([name]) => name)).toEqual(['resume', 'appendSwitch', 'setActivationPolicy']);
  });

  test('stays a normal app when shown', () => {
    const { calls, app, proc } = fakeApp();
    isolateProcess({ hidden: false }, { app, proc });
    app.focus();
    expect(calls.map(([name]) => name)).toEqual(['resume', 'appendSwitch', 'focus']);
  });
});

describe('prepareReadyApp', () => {
  function prepare(mode: { hidden: boolean; theme: string | null }) {
    const { app } = fakeApp();
    const nativeTheme = { themeSource: 'system' };
    const session = Object.assign(new EventEmitter(), {
      setPermissionRequestHandler(handler: Function) {
        this.handler = handler;
      },
      handler: undefined as Function | undefined
    });
    prepareReadyApp(mode, { app, nativeTheme, session });
    return { nativeTheme, session };
  }

  test('applies the theme, denies permissions and blocks save panels', () => {
    const { nativeTheme, session } = prepare({ hidden: true, theme: 'dark' });
    expect(nativeTheme.themeSource).toBe('dark');
    let granted: boolean | undefined;
    session.handler?.(null, 'clipboard-sanitized-write', (value: boolean) => (granted = value));
    expect(granted).toBe(false);
    let prevented = false;
    session.emit('will-download', { preventDefault: () => (prevented = true) });
    expect(prevented).toBe(true);
  });

  test('leaves the theme and downloads alone when shown without one', () => {
    const { nativeTheme, session } = prepare({ hidden: false, theme: null });
    expect(nativeTheme.themeSource).toBe('system');
    expect(session.listenerCount('will-download')).toBe(0);
  });
});

describe('waitForBackend', () => {
  test('polls until the backend answers', async () => {
    let attempts = 0;
    await waitForBackend(async () => ++attempts === 3, 'http://127.0.0.1:50123', { intervalMs: 1 });
    expect(attempts).toBe(3);
  });

  test('times out without starting one', async () => {
    const wait = waitForBackend(async () => false, 'http://127.0.0.1:50123', { timeoutMs: 5, intervalMs: 1 });
    await expect(wait).rejects.toThrow('No backend answered at http://127.0.0.1:50123');
  });
});
