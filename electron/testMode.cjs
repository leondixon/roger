'use strict';

const fs = require('fs');
const path = require('path');

const LIVE_PORT = 47821;
const MARKER_FILE = 'sandbox.json';
const DEFAULT_MIN_SIZE = { width: 780, height: 540 };
const HIDDEN_WINDOW_NOOPS = [
  'show',
  'showInactive',
  'focus',
  'restore',
  'maximize',
  'moveTop',
  'setAlwaysOnTop',
  'setVisibleOnAllWorkspaces',
  'setFullScreen',
  'setSimpleFullScreen',
  'setKiosk'
];

const logLine = (line) => fs.writeSync(2, `${line}\n`);

function statOrNull(target) {
  return fs.statSync(target, { throwIfNoEntry: false }) ?? null;
}

function selfAndAncestors(target) {
  const chain = [target];
  for (let dir = target; path.dirname(dir) !== dir; dir = path.dirname(dir)) chain.push(path.dirname(dir));
  return chain;
}

function isSameEntry(a, b) {
  return Boolean(a && b) && a.dev === b.dev && a.ino === b.ino;
}

// why: compares dev+inode rather than strings, since macOS paths are case-insensitive and may be symlinked.
function overlaps(root, liveDir) {
  const rootStat = fs.statSync(root);
  const liveStat = statOrNull(liveDir);
  const livePaths = liveStat ? [liveDir, fs.realpathSync(liveDir)] : [liveDir];
  const containsLive = livePaths.flatMap(selfAndAncestors).some((p) => isSameEntry(statOrNull(p), rootStat));
  return containsLive || selfAndAncestors(root).some((p) => isSameEntry(statOrNull(p), liveStat));
}

function resolveSandbox(value, appData) {
  if (!value) throw new Error('ROGER_TEST_ROOT is required in test mode');
  if (!path.isAbsolute(value)) throw new Error(`ROGER_TEST_ROOT must be an absolute path, got "${value}"`);
  if (!statOrNull(value)?.isDirectory()) throw new Error(`ROGER_TEST_ROOT is not an existing folder: ${value}`);
  const root = fs.realpathSync(value);
  const liveDir = path.join(appData, 'Clankers');
  if (overlaps(root, liveDir)) {
    throw new Error(`ROGER_TEST_ROOT must not be, contain or sit inside the live Roger folder ${liveDir}: ${value}`);
  }
  if (!statOrNull(path.join(root, MARKER_FILE))?.isFile()) {
    throw new Error(`ROGER_TEST_ROOT has no ${MARKER_FILE} marker: ${value}`);
  }
  const userData = path.join(root, 'profile');
  if (fs.lstatSync(userData, { throwIfNoEntry: false })?.isSymbolicLink()) {
    throw new Error(`The sandbox profile must not be a symlink: ${userData}`);
  }
  return { root, userData };
}

function parsePort(value = '') {
  const port = /^\d+$/.test(value) ? Number(value) : 0;
  if (port < 1 || port > 65535) throw new Error(`ROGER_PORT must be a port number in test mode, got "${value}"`);
  if (port === LIVE_PORT) throw new Error(`ROGER_PORT ${LIVE_PORT} belongs to the live Roger`);
  return port;
}

function parseSize(value) {
  if (!value) return null;
  const match = /^(\d+)x(\d+)$/.exec(value);
  const [width, height] = match ? [Number(match[1]), Number(match[2])] : [0, 0];
  if (![width, height].every((side) => side >= 100 && side <= 10000)) {
    throw new Error(`ROGER_TEST_SIZE must look like 1280x800 (100 to 10000 per side), got "${value}"`);
  }
  return { width, height };
}

function parseTheme(value) {
  if (!value) return null;
  if (value !== 'dark' && value !== 'light') throw new Error(`ROGER_TEST_THEME must be dark or light, got "${value}"`);
  return value;
}

function parseDevServerOrigin(value) {
  if (!value) return null;
  const match = /^http:\/\/127\.0\.0\.1:(\d+)\/?$/.exec(value);
  const port = match ? Number(match[1]) : 0;
  if (port < 1 || port > 65535 || port === LIVE_PORT) {
    throw new Error(`ROGER_DEV_SERVER_URL must be http://127.0.0.1:<port> and not the live backend, got "${value}"`);
  }
  return `http://127.0.0.1:${port}`;
}

function sizedWindowOptions(size) {
  if (!size) return {};
  return {
    ...size,
    useContentSize: true,
    enableLargerThanScreen: true,
    minWidth: Math.min(size.width, DEFAULT_MIN_SIZE.width),
    minHeight: Math.min(size.height, DEFAULT_MIN_SIZE.height)
  };
}

function createTestMode({ env, appData }) {
  if (env.ROGER_TEST !== '1') return null;
  const port = parsePort(env.ROGER_PORT);
  if (!env.ROGER_AUTH_TOKEN) throw new Error('ROGER_AUTH_TOKEN is required in test mode');
  const size = parseSize(env.ROGER_TEST_SIZE);
  const config = {
    appName: 'Roger Test',
    hidden: env.ROGER_TEST_SHOW !== '1',
    port,
    size,
    windowOptions: sizedWindowOptions(size),
    theme: parseTheme(env.ROGER_TEST_THEME),
    devServerOrigin: parseDevServerOrigin(env.ROGER_DEV_SERVER_URL),
    ...resolveSandbox(env.ROGER_TEST_ROOT, appData)
  };
  fs.mkdirSync(config.userData, { recursive: true });
  return config;
}

function hiddenWindowClass(Base) {
  // why: Electron's getAllWindows() only returns windows whose constructor is named BrowserWindow.
  const Hidden = class BrowserWindow extends Base {
    constructor(options = {}) {
      super({
        ...options,
        show: false,
        webPreferences: { ...options.webPreferences, backgroundThrottling: false, disableDialogs: true }
      });
    }
  };
  for (const name of HIDDEN_WINDOW_NOOPS) Hidden.prototype[name] = () => {};
  return Hidden;
}

function memoryClipboard() {
  let text = '';
  let image = null;
  return {
    writeText: (value) => {
      text = String(value);
      image = null;
    },
    writeImage: (value) => {
      image = value;
      text = '';
    },
    readText: () => text,
    availableFormats: () => (image ? ['image/png'] : text ? ['text/plain'] : [])
  };
}

function loggingShell(log) {
  const note = (target) => log(`[test] would open ${target}`);
  return {
    openExternal: async (url) => {
      note(url);
    },
    openPath: async (target) => {
      note(target);
      return '';
    },
    showItemInFolder: (target) => {
      note(target);
    }
  };
}

function cancellingDialog() {
  return {
    showOpenDialog: async () => ({ canceled: true, filePaths: [] }),
    showSaveDialog: async () => ({ canceled: true, filePath: '' }),
    showMessageBox: async (...args) => {
      const { cancelId, defaultId } = args.at(-1);
      return { response: cancelId ?? defaultId ?? 0, checkboxChecked: false };
    }
  };
}

function popuplessMenu(Menu) {
  return {
    buildFromTemplate: (template) => {
      const menu = Menu.buildFromTemplate(template);
      menu.popup = ({ callback } = {}) => callback?.();
      return menu;
    },
    setApplicationMenu: (menu) => Menu.setApplicationMenu(menu)
  };
}

function guardElectron({ hidden }, { BrowserWindow, Menu, dialog, clipboard, shell }, log = logLine) {
  return {
    BrowserWindow: hidden ? hiddenWindowClass(BrowserWindow) : BrowserWindow,
    Menu: hidden ? popuplessMenu(Menu) : Menu,
    dialog: hidden ? cancellingDialog() : dialog,
    clipboard: memoryClipboard(),
    shell: loggingShell(log)
  };
}

function isolateProcess({ hidden }, { app, proc = process, log = logLine }) {
  const fail = (err) => {
    try {
      log(`[test] fatal: ${err?.stack || err}`);
    } finally {
      app.exit(1);
    }
  };
  proc.on('uncaughtException', fail);
  for (const event of ['end', 'close', 'error']) proc.stdin.on(event, () => app.quit());
  proc.stdin.resume();
  // why: an ad-hoc signed copy of the app can otherwise raise a macOS Keychain prompt.
  app.commandLine.appendSwitch('use-mock-keychain');
  if (hidden) {
    app.setActivationPolicy?.('accessory');
    app.focus = () => {};
    app.hide = () => {};
  }
  return fail;
}

function prepareReadyApp({ hidden, theme }, { app, nativeTheme, session }) {
  // why: repeated once ready, as Electron's own launch can reset the policy set before it.
  if (hidden) app.setActivationPolicy?.('accessory');
  if (theme) nativeTheme.themeSource = theme;
  session.setPermissionRequestHandler((_contents, _permission, done) => done(false));
  // why: a download without a handler opens a native save panel.
  if (hidden) session.on('will-download', (event) => event.preventDefault());
}

async function waitForBackend(checkHealth, url, { timeoutMs = 9000, intervalMs = 100 } = {}) {
  const deadline = Date.now() + timeoutMs;
  while (!(await checkHealth())) {
    if (Date.now() >= deadline) {
      throw new Error(`No backend answered at ${url} within ${timeoutMs}ms; test mode never starts one itself.`);
    }
    await new Promise((resolve) => setTimeout(resolve, intervalMs));
  }
}

module.exports = {
  createTestMode,
  guardElectron,
  isolateProcess,
  prepareReadyApp,
  waitForBackend
};
