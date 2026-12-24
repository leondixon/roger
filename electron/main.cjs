const electron = require('electron');
const { app, ipcMain, Notification, screen, nativeImage, nativeTheme, globalShortcut } = electron;
const path = require('path');
const fs = require('fs');
const os = require('os');
const http = require('http');
const crypto = require('crypto');
const { spawn } = require('child_process');
const { createUpdater } = require('./updater.cjs');
const { attachContextMenu } = require('./contextMenu.cjs');
const { createIdleWindowCloser } = require('./idleWindowCloser.cjs');
const { attachNavigationGuard } = require('./navigationGuard.cjs');
const devErrors = require('./devErrorReports.cjs');
const { readPerfSample } = require('./perfSample.cjs');
const {
  createTestMode,
  guardElectron,
  isolateProcess,
  prepareReadyApp,
  waitForBackend
} = require('./testMode.cjs');

let testMode;
try {
  testMode = createTestMode({ env: process.env, appData: app.getPath('appData') });
} catch (err) {
  fs.writeSync(2, `[test] refusing to start: ${err.message}\n`);
  app.exit(1);
  return;
}
const { BrowserWindow, Menu, dialog, clipboard, shell } = testMode ? guardElectron(testMode, electron) : electron;
const failTest = testMode ? isolateProcess(testMode, { app }) : null;

const APP_NAME = testMode ? testMode.appName : 'Roger';
const BACKEND_PORT = Number(process.env.ROGER_PORT || 47821);
const BACKEND_URL = `http://127.0.0.1:${BACKEND_PORT}`;
const BACKEND_ORIGIN = new URL(BACKEND_URL).origin;
const IS_DEV = process.env.ROGER_DEV === '1';
const DEV_SERVER_ORIGIN = testMode ? testMode.devServerOrigin : IS_DEV ? 'http://127.0.0.1:4000' : null;
const AUTH_TOKEN = process.env.ROGER_AUTH_TOKEN || crypto.randomBytes(32).toString('hex');
const MAX_PICK_FILE_BYTES = 25 * 1024 * 1024; // 25MB
const MAX_ARTIFACT_SAVE_BYTES = 512 * 1024 * 1024; // screen recordings outgrow attachment limits
const MAX_BACKEND_RESTARTS = 3;
const IS_UNPACKAGED_DEV = IS_DEV && !app.isPackaged;

app.setName(APP_NAME);
// Preserve existing Clankers userData directory (settings.json, window-state.json, localStorage)
app.setPath('userData', testMode ? testMode.userData : path.join(app.getPath('appData'), 'Clankers'));

function resolveAppIconPath(platform = process.platform, baseDir = __dirname) {
  if (platform === 'darwin') {
    const macIconPath = path.join(baseDir, 'icon-mac.png');
    if (fs.existsSync(macIconPath)) return macIconPath;
  }
  return path.join(baseDir, 'icon.png');
}

let cachedAppIcon;
function getAppIcon() {
  if (cachedAppIcon !== undefined) return cachedAppIcon;
  const icon = nativeImage.createFromPath(resolveAppIconPath());
  cachedAppIcon = icon && !icon.isEmpty() ? icon : null;
  return cachedAppIcon;
}

// Respect hardware_acceleration setting before app.whenReady()
function shouldDisableHardwareAcceleration() {
  try {
    const userData = app.getPath('userData');
    const candidates = [
      path.join(userData, 'settings.json'),
      path.join(userData, 'preferences.json')
    ];
    for (const filePath of candidates) {
      if (!fs.existsSync(filePath)) continue;
      const raw = fs.readFileSync(filePath, 'utf8');
      const parsed = JSON.parse(raw);
      if (parsed && (parsed.hardware_acceleration === false || parsed.hardwareAcceleration === false)) {
        return true;
      }
    }
  } catch {
    // ignore malformed or unreadable preference files
  }
  return false;
}

if (shouldDisableHardwareAcceleration()) {
  app.disableHardwareAcceleration();
}

const gotSingleInstanceLock = app.requestSingleInstanceLock();
if (!gotSingleInstanceLock) {
  if (testMode) {
    failTest('Another Roger Test is already using this sandbox');
    return;
  }
  app.quit();
}

let backendProc = null;
let mainWindow = null;
const updater = createUpdater({ disabled: Boolean(testMode) });
let quickEntryWindow = null;
let backendRestartCount = 0;
let isQuitting = false;
let isShuttingDownBackend = false;
let isReloadingBackend = false;
let devReloadInFlight = null;
let devPendingChangesDuringReload = false;
const devBackendWatchers = [];
const devChangedFileSet = new Set();
let devWatchDebounceTimer = null;
const devBackendStatus = {
  enabled: IS_DEV && !testMode,
  state: 'clean',
  changedFiles: [],
  error: null,
  lastReloadedAt: null,
};
const devBackendLog = devErrors.createLineRing({ secrets: [AUTH_TOKEN] });
const devCrashReports = IS_UNPACKAGED_DEV
  ? devErrors.createCrashReportQueue((report) => {
      void devErrors.postErrorReport(report, {
        url: `${BACKEND_URL}/api/dev/error-reports`,
        authToken: AUTH_TOKEN
      });
    })
  : null;

// npm -g installs (e.g. `claude`) live under the active nvm version, which Finder-launched apps never see.
function latestNvmBin(home) {
  const versionsDir = path.join(home, '.nvm', 'versions', 'node');
  let versions;
  try {
    versions = fs.readdirSync(versionsDir);
  } catch {
    return [];
  }
  const parse = (v) => v.replace(/^v/, '').split('.').map(Number);
  const latest = versions
    .filter((v) => /^v\d+\.\d+\.\d+$/.test(v))
    .sort((a, b) => {
      const [x, y] = [parse(a), parse(b)];
      return x[0] - y[0] || x[1] - y[1] || x[2] - y[2];
    })
    .pop();
  return latest ? [path.join(versionsDir, latest, 'bin')] : [];
}

function buildBackendEnv() {
  const home = os.homedir();
  const extraPaths = [
    '/opt/homebrew/bin',
    '/usr/local/bin',
    path.join(home, '.local', 'share', 'vite-plus', 'bin'),
    path.join(home, '.bun', 'bin'),
    path.join(home, '.volta', 'bin'),
    path.join(home, '.local', 'bin'),
    path.join(home, '.asdf', 'shims'),
    path.join(home, '.mise', 'shims'),
    path.join(home, '.antigravity', 'bin'),
    path.join(home, '.gemini', 'antigravity', 'bin'),
    path.join(home, '.local', 'share', 'fnm', 'aliases', 'default', 'bin'),
    path.join(home, 'Library', 'Application Support', 'fnm', 'aliases', 'default', 'bin'),
    ...latestNvmBin(home)
  ];
  const currentPath = process.env.PATH || '';
  const mergedPath = [...extraPaths, currentPath].filter(Boolean).join(path.delimiter);
  const env = {
    ...process.env,
    PATH: mergedPath,
    ROGER_PORT: String(BACKEND_PORT),
    ROGER_AUTH_TOKEN: AUTH_TOKEN
  };
  if (IS_UNPACKAGED_DEV) {
    env.ROGER_DEV = '1';
    env.ROGER_DEV_ROOT = path.resolve(__dirname, '..');
  } else {
    delete env.ROGER_DEV;
    delete env.ROGER_DEV_ROOT;
  }
  return env;
}

function reportDevBackendCrash(proc, code, signal, snapshotLog) {
  const backendStale = devBackendStatus.state === 'stale';
  proc.once('close', snapshotLog);
  // A grandchild holding the pipes open can delay 'close' past the restart, so snapshot before it regardless.
  setTimeout(snapshotLog, 400);
  devCrashReports.backendDown();
  devCrashReports.report(() =>
    devErrors.buildBackendCrashReport({
      code,
      signal,
      ...snapshotLog(),
      backendStale,
      secrets: [AUTH_TOKEN]
    })
  );
}

function watchDevRendererCrash(win, view = null) {
  if (!devCrashReports) return;
  win.webContents.on('render-process-gone', (_event, { reason, exitCode }) => {
    if (isQuitting || reason === 'clean-exit' || reason === 'killed') return;
    const backendStale = devBackendStatus.state === 'stale';
    const backendLog = devBackendLog.lines();
    devCrashReports.report(() =>
      devErrors.buildWindowCrashReport({
        reason,
        exitCode,
        view,
        backendLog,
        backendStale,
        secrets: [AUTH_TOKEN]
      })
    );
  });
}

function findBackendBinary() {
  const root = path.resolve(__dirname, '..');
  const debugBin = path.join(root, 'backend', 'target', 'debug', 'roger-backend');
  const releaseBin = path.join(root, 'backend', 'target', 'release', 'roger-backend');
  const candidates = IS_DEV
    ? [debugBin, releaseBin]
    : [
        process.resourcesPath ? path.join(process.resourcesPath, 'bin', 'roger-backend') : null,
        releaseBin,
        debugBin
      ].filter(Boolean);
  for (const c of candidates) {
    if (fs.existsSync(c)) return c;
  }
  return null;
}

function checkHealth() {
  return new Promise((resolve) => {
    const req = http.get(`${BACKEND_URL}/api/health`, (res) => {
      resolve(res.statusCode === 200);
      res.resume();
    });
    req.on('error', () => resolve(false));
    req.setTimeout(250, () => {
      req.destroy();
      resolve(false);
    });
  });
}

async function ensureBackend() {
  if (testMode) return waitForBackend(checkHealth, BACKEND_URL);
  if (await checkHealth()) return;
  const bin = findBackendBinary();
  if (!bin) {
    throw new Error('Rust backend binary not found. Run `npm run build:rust` first.');
  }
  try {
    fs.chmodSync(bin, 0o755);
  } catch {
    // ignore chmod errors on read-only mounts
  }
  const proc = spawn(bin, [], {
    env: buildBackendEnv(),
    stdio: ['ignore', 'pipe', 'pipe']
  });
  backendProc = proc;
  proc.stdout.on('data', (d) => process.stdout.write(`[rust] ${d}`));
  proc.stderr.on('data', (d) => process.stderr.write(`[rust] ${d}`));
  const snapshotLog = IS_UNPACKAGED_DEV
    ? devErrors.captureProcessOutput(proc, devBackendLog, [AUTH_TOKEN])
    : null;

  proc.on('exit', (code, signal) => {
    if (backendProc === proc) {
      backendProc = null;
    }
    if (isQuitting || isReloadingBackend) return;

    console.error(`[rust] backend exited unexpectedly (code=${code}, signal=${signal})`);
    if (snapshotLog) reportDevBackendCrash(proc, code, signal, snapshotLog);
    if (backendRestartCount < MAX_BACKEND_RESTARTS) {
      backendRestartCount += 1;
      console.warn(`[rust] restarting backend (attempt ${backendRestartCount}/${MAX_BACKEND_RESTARTS})...`);
      setTimeout(() => {
        if (isQuitting) return;
        ensureBackend()
          .then(() => devCrashReports?.backendUp())
          .catch((err) => {
            console.error('[rust] backend auto-restart failed:', err);
            if (devCrashReports?.heldCount()) {
              console.warn('[dev-errors] crash report not sent: the backend restart failed');
            }
          });
      }, 500);
    } else {
      console.error(`[rust] backend exceeded max restarts (${MAX_BACKEND_RESTARTS}); not restarting.`);
      if (devCrashReports) {
        console.warn('[dev-errors] crash report cannot be sent: the backend is not coming back');
      }
    }
  });

  const pollDelays = [20, 30, 40, 50, 75, 100];
  const deadline = Date.now() + 9000;
  for (let i = 0; Date.now() < deadline; i++) {
    if (proc.exitCode !== null || proc.signalCode !== null) {
      throw new Error(`Rust backend exited prematurely (code=${proc.exitCode}, signal=${proc.signalCode})`);
    }
    if (await checkHealth()) return;
    const delay = pollDelays[Math.min(i, pollDelays.length - 1)];
    await new Promise((r) => setTimeout(r, delay));
  }
  throw new Error('Timed out waiting for Rust backend to start');
}

function getDevBackendStatusSnapshot() {
  return {
    ...devBackendStatus,
    changedFiles: [...devBackendStatus.changedFiles]
  };
}

function broadcastDevBackendStatus() {
  const snapshot = getDevBackendStatusSnapshot();
  for (const win of BrowserWindow.getAllWindows()) {
    if (!win.isDestroyed()) {
      win.webContents.send('dev-backend:status', snapshot);
    }
  }
}

function isWatchedBackendFile(filename) {
  if (!filename || typeof filename !== 'string') return false;
  const normalized = filename.replace(/\\/g, '/');
  if (normalized.startsWith('target/') || normalized.includes('/target/')) return false;
  if (normalized.endsWith('~') || normalized.endsWith('.swp') || normalized.endsWith('.tmp')) {
    return false;
  }
  return (
    normalized.endsWith('.rs') ||
    normalized === 'Cargo.toml' ||
    normalized === 'Cargo.lock' ||
    normalized.endsWith('/Cargo.toml') ||
    normalized.endsWith('/Cargo.lock')
  );
}

function noteDevBackendFileChange(filename) {
  if (!isWatchedBackendFile(filename)) return;
  const cleanName = path.basename(filename);
  if (devBackendStatus.state === 'building' || devBackendStatus.state === 'reloading') {
    devPendingChangesDuringReload = true;
    devChangedFileSet.add(cleanName);
    return;
  }
  devChangedFileSet.add(cleanName);
  if (devWatchDebounceTimer) clearTimeout(devWatchDebounceTimer);
  devWatchDebounceTimer = setTimeout(() => {
    devWatchDebounceTimer = null;
    if (devBackendStatus.state === 'building' || devBackendStatus.state === 'reloading') {
      devPendingChangesDuringReload = true;
      return;
    }
    devBackendStatus.state = 'stale';
    devBackendStatus.error = null;
    devBackendStatus.changedFiles = [...devChangedFileSet].slice(0, 8);
    broadcastDevBackendStatus();
  }, 250);
}

function startDevBackendWatcher() {
  if (!IS_DEV || app.isPackaged || testMode) return;
  const root = path.resolve(__dirname, '..');
  const backendSrc = path.join(root, 'backend', 'src');
  const backendDir = path.join(root, 'backend');

  try {
    if (fs.existsSync(backendSrc)) {
      const watcher = fs.watch(backendSrc, { recursive: true }, (_eventType, filename) => {
        if (filename) noteDevBackendFileChange(filename.toString());
      });
      watcher.on('error', (err) => {
        console.warn('[dev-reload] backend/src watcher error:', err?.message || err);
      });
      devBackendWatchers.push(watcher);
    }
  } catch (err) {
    console.warn('[dev-reload] failed to watch backend/src:', err?.message || err);
  }

  try {
    if (fs.existsSync(backendDir)) {
      const watcher = fs.watch(backendDir, (_eventType, filename) => {
        if (filename) {
          const name = filename.toString();
          if (name === 'Cargo.toml' || name === 'Cargo.lock') {
            noteDevBackendFileChange(name);
          }
        }
      });
      watcher.on('error', (err) => {
        console.warn('[dev-reload] backend/ watcher error:', err?.message || err);
      });
      devBackendWatchers.push(watcher);
    }
  } catch (err) {
    console.warn('[dev-reload] failed to watch backend/:', err?.message || err);
  }
}

function stopDevBackendWatchers() {
  if (devWatchDebounceTimer) {
    clearTimeout(devWatchDebounceTimer);
    devWatchDebounceTimer = null;
  }
  while (devBackendWatchers.length > 0) {
    const w = devBackendWatchers.pop();
    try {
      w.close();
    } catch {
      // ignore
    }
  }
}

function extractCargoErrorSummary(stderr) {
  const lines = stderr
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter(Boolean);
  const errLine = lines.find((l) => /^error(\[E\d+\])?:/i.test(l));
  if (errLine) return errLine.slice(0, 240);
  return (lines[lines.length - 1] || 'cargo build failed').slice(0, 240);
}

function runCargoBuild() {
  const root = path.resolve(__dirname, '..');
  return new Promise((resolve, reject) => {
    const proc = spawn('cargo', ['build', '--manifest-path', 'backend/Cargo.toml'], {
      cwd: root,
      env: buildBackendEnv(),
      stdio: ['ignore', 'pipe', 'pipe']
    });
    let stderrTail = '';
    proc.stdout.on('data', (d) => process.stdout.write(`[dev-build] ${d}`));
    proc.stderr.on('data', (d) => {
      const s = d.toString();
      process.stderr.write(`[dev-build] ${s}`);
      stderrTail = (stderrTail + s).slice(-4096);
    });
    proc.on('error', (err) => reject(err));
    proc.on('exit', (code, signal) => {
      if (code === 0) {
        resolve();
      } else {
        const summary = extractCargoErrorSummary(stderrTail);
        reject(new Error(summary || `cargo build exited (code=${code}, signal=${signal})`));
      }
    });
  });
}

function requestPrepareDevReload() {
  return new Promise((resolve) => {
    const req = http.request(
      `${BACKEND_URL}/api/dev/prepare-reload`,
      {
        method: 'POST',
        headers: {
          'X-Roger-Auth': AUTH_TOKEN,
          'Content-Type': 'application/json'
        }
      },
      (res) => {
        let body = '';
        res.on('data', (chunk) => {
          body += chunk;
        });
        res.on('end', () => {
          try {
            const parsed = JSON.parse(body || '{}');
            resolve({
              pausedThreads: Array.isArray(parsed.paused_orchestrator_tasks)
                ? parsed.paused_orchestrator_tasks.length
                : 0
            });
          } catch {
            resolve({ pausedThreads: 0 });
          }
        });
      }
    );
    req.on('error', () => resolve({ pausedThreads: 0 }));
    req.setTimeout(12000, () => {
      req.destroy();
      resolve({ pausedThreads: 0 });
    });
    req.end();
  });
}

function stopRunningBackendForReload() {
  return new Promise((resolve) => {
    if (!backendProc || backendProc.exitCode !== null || backendProc.signalCode !== null) {
      backendProc = null;
      resolve();
      return;
    }
    const proc = backendProc;
    backendProc = null;
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      clearTimeout(killTimer);
      resolve();
    };
    proc.once('exit', finish);
    const killTimer = setTimeout(() => {
      if (proc.exitCode === null && proc.signalCode === null) {
        try {
          proc.kill('SIGKILL');
        } catch {
          // ignore
        }
      }
      finish();
    }, 3000);
    try {
      proc.kill('SIGTERM');
    } catch {
      finish();
    }
  });
}

async function reloadDevBackend() {
  if (!IS_DEV || app.isPackaged || testMode) {
    return {
      ok: false,
      error: 'Backend hot reload is only available in dev mode',
      status: getDevBackendStatusSnapshot()
    };
  }
  if (devReloadInFlight) {
    return devReloadInFlight;
  }

  devReloadInFlight = (async () => {
    devPendingChangesDuringReload = false;
    devBackendStatus.state = 'building';
    devBackendStatus.error = null;
    broadcastDevBackendStatus();

    try {
      await runCargoBuild();
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      devBackendStatus.state = 'error';
      devBackendStatus.error = message;
      broadcastDevBackendStatus();
      return { ok: false, error: message, status: getDevBackendStatusSnapshot() };
    }

    devBackendStatus.state = 'reloading';
    devBackendStatus.error = null;
    broadcastDevBackendStatus();

    try {
      const prepared = await requestPrepareDevReload();
      isReloadingBackend = true;
      devCrashReports?.backendDown();
      await stopRunningBackendForReload();
      backendRestartCount = 0;
      await ensureBackend();
      isReloadingBackend = false;
      devCrashReports?.backendUp();

      devBackendStatus.lastReloadedAt = Date.now();
      if (devPendingChangesDuringReload) {
        devPendingChangesDuringReload = false;
        devBackendStatus.state = 'stale';
        devBackendStatus.changedFiles = [...devChangedFileSet].slice(0, 8);
      } else {
        devChangedFileSet.clear();
        devBackendStatus.state = 'clean';
        devBackendStatus.changedFiles = [];
      }
      devBackendStatus.error = null;
      broadcastDevBackendStatus();
      return {
        ok: true,
        resumedThreads: prepared.pausedThreads,
        status: getDevBackendStatusSnapshot()
      };
    } catch (err) {
      isReloadingBackend = false;
      const message = err instanceof Error ? err.message : String(err);
      devBackendStatus.state = 'error';
      devBackendStatus.error = message;
      broadcastDevBackendStatus();
      return { ok: false, error: message, status: getDevBackendStatusSnapshot() };
    }
  })().finally(() => {
    devReloadInFlight = null;
  });

  return devReloadInFlight;
}

function getWindowStatePath() {
  return path.join(app.getPath('userData'), 'window-state.json');
}

function loadWindowState() {
  const defaults = { width: 1040, height: 760 };
  try {
    const raw = fs.readFileSync(getWindowStatePath(), 'utf8');
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object') return defaults;

    const width = Number.isFinite(parsed.width) && parsed.width >= 780 ? Math.round(parsed.width) : defaults.width;
    const height = Number.isFinite(parsed.height) && parsed.height >= 540 ? Math.round(parsed.height) : defaults.height;
    const state = { width, height, isMaximized: Boolean(parsed.isMaximized) };

    if (Number.isFinite(parsed.x) && Number.isFinite(parsed.y)) {
      const x = Math.round(parsed.x);
      const y = Math.round(parsed.y);
      const displays = screen.getAllDisplays();
      const visible = displays.some((display) => {
        const wa = display.workArea;
        return (
          x < wa.x + wa.width - 50 &&
          x + width > wa.x + 50 &&
          y < wa.y + wa.height - 50 &&
          y + height > wa.y + 50
        );
      });
      if (visible) {
        state.x = x;
        state.y = y;
      }
    }
    return state;
  } catch {
    return defaults;
  }
}

function buildWindowStatePayload(win) {
  const isMaximized = win.isMaximized();
  const bounds = isMaximized ? win.getNormalBounds() : win.getBounds();
  return JSON.stringify(
    { width: bounds.width, height: bounds.height, x: bounds.x, y: bounds.y, isMaximized },
    null,
    2
  );
}

function saveWindowState(win) {
  if (!win || win.isDestroyed()) return;
  try {
    const filePath = getWindowStatePath();
    const json = buildWindowStatePayload(win);
    fs.mkdirSync(path.dirname(filePath), { recursive: true });
    fs.writeFileSync(filePath, json, 'utf8');
  } catch {
    // ignore persistence errors
  }
}

function getAppWindows() {
  return BrowserWindow.getAllWindows().filter((w) => !w.isDestroyed() && w !== quickEntryWindow);
}

function getMainWindow() {
  if (mainWindow && !mainWindow.isDestroyed()) return mainWindow;
  mainWindow = getAppWindows()[0] || null;
  return mainWindow;
}

function sendMenuCommand(cmd) {
  const focused = BrowserWindow.getFocusedWindow();
  const win = focused && focused !== quickEntryWindow ? focused : getMainWindow();
  if (win && !win.isDestroyed()) {
    if (win.isMinimized()) win.restore();
    if (!win.isFocused()) win.focus();
    win.webContents.send('menu-command', cmd);
  } else if (cmd === 'new-chat') {
    createWindow();
  }
}

function showKeyboardShortcutsDialog() {
  const mod = process.platform === 'darwin' ? '⌘' : 'Ctrl+';
  const win = BrowserWindow.getFocusedWindow() || undefined;
  const detail = [
    `${mod}N — New Request`,
    `${mod}Shift+N — New Window`,
    `${mod}K — Search & Commands`,
    `${mod}, — Settings`,
    `${mod}\\ — Toggle Threads`,
    `${process.platform === 'darwin' ? '⇧⌘' : 'Ctrl+Shift+'}\\ — Toggle Linear Issues`,
    `${mod}. — Stop Roger’s Reply`
  ].join('\n');
  const opts = {
    type: 'info',
    title: `${APP_NAME} Keyboard Shortcuts`,
    message: 'Keyboard Shortcuts',
    detail,
    buttons: ['OK']
  };
  if (win) dialog.showMessageBox(win, opts);
  else dialog.showMessageBox(opts);
}

function buildApplicationMenu() {
  const isMac = process.platform === 'darwin';
  const showDevItems = IS_DEV && !app.isPackaged;
  const template = [
    ...(isMac
      ? [
          {
            label: APP_NAME,
            submenu: [
              { role: 'about' },
              ...(updater.enabled
                ? [{ label: 'Check for Updates…', click: () => void updater.checkFromMenu() }]
                : []),
              { label: 'Setup…', click: () => sendMenuCommand('setup') },
              { type: 'separator' },
              {
                label: 'Settings…',
                accelerator: 'CmdOrCtrl+,',
                click: () => sendMenuCommand('settings')
              },
              { type: 'separator' },
              { role: 'services' },
              { type: 'separator' },
              { role: 'hide' },
              { role: 'hideOthers' },
              { role: 'unhide' },
              { type: 'separator' },
              { role: 'quit' }
            ]
          }
        ]
      : []),
    {
      label: 'File',
      submenu: [
        {
          label: 'New Request',
          accelerator: 'CmdOrCtrl+N',
          click: () => sendMenuCommand('new-chat')
        },
        {
          label: 'New Window',
          accelerator: 'CmdOrCtrl+Shift+N',
          click: () => createWindow()
        },
        ...(!isMac
          ? [
              { type: 'separator' },
              {
                label: 'Settings…',
                accelerator: 'CmdOrCtrl+,',
                click: () => sendMenuCommand('settings')
              }
            ]
          : []),
        { type: 'separator' },
        isMac ? { role: 'close' } : { role: 'quit' }
      ]
    },
    {
      label: 'Edit',
      submenu: [
        { role: 'undo' },
        { role: 'redo' },
        { type: 'separator' },
        { role: 'cut' },
        { role: 'copy' },
        { role: 'paste' },
        ...(isMac
          ? [
              { role: 'pasteAndMatchStyle' },
              { role: 'delete' },
              { role: 'selectAll' }
            ]
          : [{ role: 'delete' }, { type: 'separator' }, { role: 'selectAll' }]),
        { type: 'separator' },
        {
          label: 'Search…',
          accelerator: 'CmdOrCtrl+K',
          click: () => sendMenuCommand('search')
        }
      ]
    },
    {
      label: 'View',
      submenu: [
        {
          label: 'Toggle Threads',
          accelerator: 'CmdOrCtrl+\\',
          click: () => sendMenuCommand('toggle-panel')
        },
        {
          label: 'Stop Roger’s Reply',
          accelerator: 'CmdOrCtrl+.',
          click: () => sendMenuCommand('stop-generation')
        },
        { type: 'separator' },
        ...(showDevItems
          ? [
              { role: 'reload' },
              { role: 'forceReload' },
              { role: 'toggleDevTools' },
              { type: 'separator' }
            ]
          : []),
        { role: 'resetZoom' },
        { role: 'zoomIn' },
        { role: 'zoomOut' },
        { type: 'separator' },
        { role: 'togglefullscreen' }
      ]
    },
    {
      label: 'Window',
      submenu: [
        { role: 'minimize' },
        { role: 'zoom' },
        ...(isMac
          ? [{ type: 'separator' }, { role: 'front' }, { type: 'separator' }, { role: 'window' }]
          : [{ role: 'close' }])
      ]
    },
    {
      role: 'help',
      submenu: [
        {
          label: 'Keyboard Shortcuts',
          click: () => showKeyboardShortcutsDialog()
        },
        ...(!isMac
          ? [
              { type: 'separator' },
              {
                label: `About ${APP_NAME}`,
                click: () => {
                  const win = BrowserWindow.getFocusedWindow() || undefined;
                  const opts = {
                    type: 'info',
                    title: `About ${APP_NAME}`,
                    message: APP_NAME,
                    detail: `Version ${app.getVersion()}`,
                    buttons: ['OK']
                  };
                  if (win) dialog.showMessageBox(win, opts);
                  else dialog.showMessageBox(opts);
                }
              }
            ]
          : [])
      ]
    }
  ];
  const menu = Menu.buildFromTemplate(template);
  Menu.setApplicationMenu(menu);
}

function isAllowedExternalUrl(rawUrl) {
  try {
    const parsed = new URL(rawUrl);
    return parsed.protocol === 'http:' || parsed.protocol === 'https:' || parsed.protocol === 'claude:';
  } catch {
    return false;
  }
}

function isAllowedNavigationUrl(rawUrl) {
  try {
    const parsed = new URL(rawUrl);
    if (parsed.protocol === 'file:') return true;
    if (parsed.origin === DEV_SERVER_ORIGIN) return true;
    return false;
  } catch {
    return false;
  }
}

function createWindow() {
  const existingCount = getAppWindows().length;
  const saved = loadWindowState();
  const offset = existingCount > 0 ? Math.min(existingCount * 24, 120) : 0;

  const appIcon = getAppIcon();
  const isDark = nativeTheme.shouldUseDarkColors;
  const bgColor = isDark ? '#08090a' : '#f4f5f7';
  const isMac = process.platform === 'darwin';
  const isWin = process.platform === 'win32';

  const win = new BrowserWindow({
    width: saved.width,
    height: saved.height,
    x: Number.isFinite(saved.x) ? saved.x + offset : undefined,
    y: Number.isFinite(saved.y) ? saved.y + offset : undefined,
    minWidth: 780,
    minHeight: 540,
    ...testMode?.windowOptions,
    title: APP_NAME,
    ...(appIcon ? { icon: appIcon } : {}),
    backgroundColor: bgColor,
    titleBarStyle: isMac ? 'hiddenInset' : isWin ? 'hidden' : 'default',
    ...(isMac ? { trafficLightPosition: { x: 16, y: 16 } } : {}),
    ...(isWin
      ? {
          titleBarOverlay: {
            color: bgColor,
            symbolColor: isDark ? '#eef0f2' : '#17181c',
            height: 44
          }
        }
      : {}),
    webPreferences: {
      preload: path.join(__dirname, 'preload.cjs'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      spellcheck: true
    }
  });

  attachContextMenu(win.webContents, {
    Menu,
    BrowserWindow,
    app,
    clipboard,
    shell,
    isDev: IS_DEV && !app.isPackaged,
    isAllowedExternalUrl
  });
  watchDevRendererCrash(win);

  if (saved.isMaximized && existingCount === 0 && !testMode?.size) {
    win.maximize();
  }

  if (!mainWindow || mainWindow.isDestroyed()) mainWindow = win;
  // A reload starts a fresh renderer that must re-subscribe before queued events are delivered to it.
  win.webContents.on('did-start-navigation', (details) => {
    if (details.isMainFrame && !details.isSameDocument) rendererSubscriptions.delete(win.webContents);
  });
  win.on('focus', () => {
    mainWindow = win;
    win.webContents.send('window:focus-changed', true);
  });
  win.on('blur', () => {
    if (!win.isDestroyed()) win.webContents.send('window:focus-changed', false);
  });
  win.on('closed', () => {
    if (mainWindow === win) mainWindow = getAppWindows()[0] || null;
    // A hidden quick-entry window would otherwise keep the app alive after the last real window closes.
    if ((process.platform !== 'darwin' || testMode) && getAppWindows().length === 0) destroyQuickEntryWindow();
  });

  let saveTimer = null;
  const scheduleSave = () => {
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      saveTimer = null;
      saveWindowState(win);
    }, 250);
  };
  win.on('resize', scheduleSave);
  win.on('move', scheduleSave);
  win.on('close', () => {
    if (saveTimer) {
      clearTimeout(saveTimer);
      saveTimer = null;
    }
    saveWindowState(win);
  });

  win.on('app-command', (_event, cmd) => {
    if (win.isDestroyed()) return;
    if (cmd === 'browser-backward') {
      win.webContents.send('nav-command', 'back');
    } else if (cmd === 'browser-forward') {
      win.webContents.send('nav-command', 'forward');
    }
  });

  win.on('swipe', (_event, direction) => {
    if (win.isDestroyed()) return;
    if (direction === 'left') {
      win.webContents.send('nav-command', 'back');
    } else if (direction === 'right') {
      win.webContents.send('nav-command', 'forward');
    }
  });

  if (DEV_SERVER_ORIGIN) {
    win.loadURL(`${DEV_SERVER_ORIGIN}/`);
  } else {
    win.loadFile(path.join(__dirname, '..', 'dist', 'index.html'));
  }

  win.webContents.setWindowOpenHandler(({ url }) => {
    if (isAllowedExternalUrl(url)) {
      shell.openExternal(url);
    }
    return { action: 'deny' };
  });

  win.webContents.on('will-navigate', (event, url) => {
    if (!isAllowedNavigationUrl(url)) {
      event.preventDefault();
      if (isAllowedExternalUrl(url)) {
        shell.openExternal(url);
      }
    }
  });
  attachNavigationGuard(win.webContents, BACKEND_ORIGIN);

  return win;
}

ipcMain.handle('get-backend-url', () => BACKEND_URL);

ipcMain.handle('get-auth-token', () => AUTH_TOKEN);

ipcMain.handle('window:is-focused', (event) => Boolean(BrowserWindow.fromWebContents(event.sender)?.isFocused()));

ipcMain.handle('perf:sample', (event) => readPerfSample(app, event.sender));

ipcMain.handle('dev-backend:get-status', () => getDevBackendStatusSnapshot());

ipcMain.handle('dev-backend:reload', () => reloadDevBackend());

ipcMain.handle('dev-errors:get-backend-log', () => (IS_UNPACKAGED_DEV ? devBackendLog.lines() : []));

ipcMain.handle('dev-errors:capture-screenshot', async (event, rect) => {
  const win = BrowserWindow.fromWebContents(event.sender);
  if (!IS_UNPACKAGED_DEV || !win || win.isDestroyed()) return null;
  try {
    let area = null;
    if (rect != null) {
      const [width, height] = win.getContentSize();
      area = devErrors.clampCaptureRect(rect, { width, height }, event.sender.getZoomFactor());
      if (!area) return null;
    }
    const image = await (area ? win.webContents.capturePage(area) : win.webContents.capturePage());
    return image.isEmpty() ? null : image.toPNG().toString('base64');
  } catch (err) {
    console.warn('[dev-errors] screenshot failed:', err?.message || err);
    return null;
  }
});

ipcMain.handle('open-external', (_event, url) => {
  const raw = String(url || '').trim();
  if (!isAllowedExternalUrl(raw)) return false;
  shell.openExternal(raw);
  return true;
});

ipcMain.handle('copy-text', (_event, text) => {
  clipboard.writeText(String(text || ''));
  return true;
});

const ARTIFACT_DOWNLOAD_PATH = /^\/api\/orchestrator\/artifacts\/[A-Za-z0-9_-]+\/download$/;

function resolveLocalAttachmentUrl(rawUrl) {
  if (typeof rawUrl !== 'string') return null;
  const trimmed = rawUrl.trim();
  if (!trimmed || trimmed.includes('\\') || trimmed.startsWith('//')) return null;

  let parsed;
  try {
    if (trimmed.startsWith('/')) {
      parsed = new URL(trimmed, BACKEND_URL);
    } else {
      parsed = new URL(trimmed);
    }
  } catch {
    return null;
  }

  if (parsed.origin !== BACKEND_ORIGIN) return null;

  const chatFileMatch = parsed.pathname.match(/^\/api\/chats\/([^/]+)\/files\/raw$/);
  if (chatFileMatch) {
    const chatId = chatFileMatch[1];
    const filePath = parsed.searchParams.get('path');
    if (!chatId || !filePath || filePath.includes('\0')) return null;
    const cleanUrl = new URL(`/api/chats/${encodeURIComponent(chatId)}/files/raw`, BACKEND_URL);
    cleanUrl.searchParams.set('path', filePath);
    return cleanUrl;
  }

  if (ARTIFACT_DOWNLOAD_PATH.test(parsed.pathname)) {
    return new URL(parsed.pathname, BACKEND_URL);
  }

  if (!parsed.pathname.startsWith('/api/attachments/')) return null;
  const relName = parsed.pathname.slice('/api/attachments/'.length);
  if (!relName || relName.includes('/')) return null;
  let decodedName;
  try {
    decodedName = decodeURIComponent(relName);
  } catch {
    return null;
  }
  if (
    !decodedName ||
    decodedName.length > 200 ||
    decodedName.startsWith('.') ||
    decodedName.includes('..') ||
    decodedName.includes('/') ||
    decodedName.includes('\\')
  ) {
    return null;
  }

  return new URL(`/api/attachments/${encodeURIComponent(decodedName)}`, BACKEND_URL);
}

function sanitizeSaveFilename(filename, fallback = 'attachment') {
  const raw = typeof filename === 'string' ? filename : '';
  const base = path.basename(raw.replace(/\\/g, '/'));
  const cleaned = base.replace(/[\x00-\x1f\x7f]/g, '').replace(/^\.+/, '').trim();
  return cleaned || fallback;
}

function fetchLocalBackendBuffer(targetUrl, maxBytes = MAX_PICK_FILE_BYTES) {
  return new Promise((resolve, reject) => {
    let settled = false;
    const finish = (err, val) => {
      if (settled) return;
      settled = true;
      if (err) reject(err);
      else resolve(val);
    };

    const headers = {};
    if (AUTH_TOKEN) {
      headers['Authorization'] = `Bearer ${AUTH_TOKEN}`;
    }

    const req = http.request(
      {
        hostname: targetUrl.hostname,
        port: targetUrl.port,
        path: `${targetUrl.pathname}${targetUrl.search}`,
        method: 'GET',
        headers
      },
      (res) => {
        if (!res.statusCode || res.statusCode < 200 || res.statusCode >= 300) {
          res.resume();
          finish(new Error(`Failed to fetch attachment (HTTP ${res.statusCode || 500})`));
          return;
        }
        const chunks = [];
        let totalBytes = 0;
        res.on('data', (chunk) => {
          totalBytes += chunk.length;
          if (totalBytes > maxBytes) {
            req.destroy();
            finish(new Error('Attachment exceeds maximum allowed size'));
            return;
          }
          chunks.push(chunk);
        });
        res.on('error', (err) => finish(err));
        res.on('end', () => finish(null, Buffer.concat(chunks)));
      }
    );

    req.setTimeout(15000, () => {
      req.destroy();
      finish(new Error('Timed out fetching attachment from local backend'));
    });
    req.on('error', (err) => finish(err));
    req.end();
  });
}

ipcMain.handle('save-attachment', async (event, opts) => {
  try {
    const url = opts && typeof opts === 'object' ? opts.url : undefined;
    const filename = opts && typeof opts === 'object' ? opts.filename : undefined;
    const targetUrl = resolveLocalAttachmentUrl(url);
    if (!targetUrl) {
      return { saved: false, error: 'Invalid or disallowed attachment URL' };
    }

    const maxBytes = ARTIFACT_DOWNLOAD_PATH.test(targetUrl.pathname)
      ? MAX_ARTIFACT_SAVE_BYTES
      : MAX_PICK_FILE_BYTES;
    const buffer = await fetchLocalBackendBuffer(targetUrl, maxBytes);
    const fallbackName = path.basename(targetUrl.pathname) || 'attachment';
    const safeName = sanitizeSaveFilename(filename, fallbackName);
    const defaultPath = path.join(app.getPath('downloads'), safeName);

    const win = BrowserWindow.fromWebContents(event.sender) || BrowserWindow.getFocusedWindow() || undefined;
    const dialogOpts = { defaultPath };
    const res = win
      ? await dialog.showSaveDialog(win, dialogOpts)
      : await dialog.showSaveDialog(dialogOpts);
    if (res.canceled || !res.filePath) {
      return { saved: false, canceled: true };
    }

    await fs.promises.writeFile(res.filePath, buffer);
    return { saved: true, path: res.filePath };
  } catch (err) {
    return {
      saved: false,
      error: err instanceof Error ? err.message : String(err)
    };
  }
});

ipcMain.handle('show-item-in-folder', (_event, filePath) => {
  if (typeof filePath === 'string' && filePath.trim()) {
    shell.showItemInFolder(filePath);
  }
});

ipcMain.handle('open-path', async (_event, filePath) => {
  if (typeof filePath !== 'string' || !filePath.trim()) {
    return { opened: false, error: 'Missing file path' };
  }
  const err = await shell.openPath(filePath);
  return err ? { opened: false, error: err } : { opened: true };
});

ipcMain.handle('copy-image-from-url', async (_event, url) => {
  try {
    const targetUrl = resolveLocalAttachmentUrl(url);
    if (!targetUrl) {
      return { copied: false, error: 'Invalid or disallowed image URL' };
    }

    const buffer = await fetchLocalBackendBuffer(targetUrl);
    const img = nativeImage.createFromBuffer(buffer);
    if (img.isEmpty()) {
      return { copied: false, error: 'Unsupported or invalid image data' };
    }
    clipboard.writeImage(img);
    return { copied: true };
  } catch (err) {
    return {
      copied: false,
      error: err instanceof Error ? err.message : String(err)
    };
  }
});

// The renderer binds these listeners only after async init (backend URL lookup etc.), which can finish well after
// did-finish-load. Queue events per webContents until preload reports the subscription, so cold-start clicks and
// quick-entry submits are not dropped.
const QUEUED_RENDERER_CHANNELS = new Set(['notification:open-chat', 'quick-entry:submit']);
const MAX_QUEUED_RENDERER_EVENTS = 20;
const rendererSubscriptions = new WeakMap();
const queuedRendererEvents = new WeakMap();

function sendToRenderer(win, channel, payload) {
  const wc = win.webContents;
  if (rendererSubscriptions.get(wc)?.has(channel)) {
    wc.send(channel, payload);
    return;
  }
  const queue = queuedRendererEvents.get(wc) || [];
  queue.push({ channel, payload });
  queuedRendererEvents.set(wc, queue.slice(-MAX_QUEUED_RENDERER_EVENTS));
}

ipcMain.on('renderer:subscribed', (event, channel) => {
  if (!QUEUED_RENDERER_CHANNELS.has(channel)) return;
  const wc = event.sender;
  const subs = rendererSubscriptions.get(wc) || new Set();
  subs.add(channel);
  rendererSubscriptions.set(wc, subs);
  const queue = queuedRendererEvents.get(wc);
  if (!queue) return;
  const remaining = [];
  for (const item of queue) {
    if (item.channel === channel) wc.send(channel, item.payload);
    else remaining.push(item);
  }
  queuedRendererEvents.set(wc, remaining);
});

function focusMainWindow() {
  const existing = getMainWindow();
  const win = existing || createWindow();
  if (win.isMinimized()) win.restore();
  if (process.platform === 'darwin') app.focus({ steal: true });
  if (!win.isVisible()) win.show();
  win.focus();
  return win;
}

function isMainWindowFocused() {
  const win = getMainWindow();
  return Boolean(win && win.isVisible() && win.isFocused());
}

// Electron drops click handlers if the Notification object is garbage-collected while still on screen.
const activeNotifications = new Set();

ipcMain.handle('notify', (_event, opts) => {
  const { title, body, chatId } = opts && typeof opts === 'object' ? opts : {};
  if (testMode) return { shown: false, reason: 'test' };
  if (!Notification.isSupported()) return { shown: false, reason: 'unsupported' };
  if (isMainWindowFocused()) return { shown: false, reason: 'focused' };

  const targetChatId = typeof chatId === 'string' && chatId.trim() ? chatId.trim() : null;
  const notification = new Notification({
    title: String(title || APP_NAME),
    body: String(body || '')
  });
  activeNotifications.add(notification);
  const release = () => activeNotifications.delete(notification);
  notification.on('close', release);
  notification.on('failed', release);
  notification.on('click', () => {
    release();
    const win = focusMainWindow();
    if (targetChatId) sendToRenderer(win, 'notification:open-chat', { chatId: targetChatId });
  });
  notification.show();
  return { shown: true };
});

// Includes a transparent 20px gutter on every side so the card's CSS shadow is not clipped by the window edge.
const QUICK_ENTRY_WIDTH = 600;
const QUICK_ENTRY_HEIGHT = 172;
const QUICK_ENTRY_MAX_TEXT = 100_000;
const QUICK_ENTRY_DEFAULT_SHORTCUT = 'CommandOrControl+Shift+Space';

let quickEntryConfig = null;
let registeredQuickEntryShortcut = null;
let quickEntryShortcutError = null;
let quickEntryReturnFocus = false;
// Tracks intent separately from isVisible(): the window is invisible while its first load is still pending.
let quickEntryWantVisible = false;
let quickEntryContextMenuOpen = false;
const quickEntryIdleCloser = createIdleWindowCloser({
  getWindow: () => quickEntryWindow,
  isBusy: () => quickEntryWantVisible || quickEntryContextMenuOpen
});

function getQuickEntryConfigPath() {
  return path.join(app.getPath('userData'), 'quick-entry-config.json');
}

function defaultQuickEntryConfig() {
  return { enabled: process.platform === 'darwin', shortcut: QUICK_ENTRY_DEFAULT_SHORTCUT };
}

function normalizeShortcut(value) {
  if (typeof value !== 'string') return null;
  const trimmed = value.trim();
  if (!trimmed || trimmed.length > 100) return null;
  return trimmed;
}

function loadQuickEntryConfig() {
  const defaults = defaultQuickEntryConfig();
  let raw;
  try {
    raw = fs.readFileSync(getQuickEntryConfigPath(), 'utf8');
  } catch {
    return defaults;
  }
  try {
    const parsed = JSON.parse(raw);
    return {
      enabled: typeof parsed?.enabled === 'boolean' ? parsed.enabled : defaults.enabled,
      shortcut: normalizeShortcut(parsed?.shortcut) || defaults.shortcut
    };
  } catch (err) {
    console.warn('[quick-entry] ignoring malformed quick-entry-config.json:', err);
    return defaults;
  }
}

function saveQuickEntryConfig(cfg) {
  const filePath = getQuickEntryConfigPath();
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, JSON.stringify(cfg, null, 2), 'utf8');
}

function getQuickEntryStatus() {
  const cfg = quickEntryConfig || loadQuickEntryConfig();
  return {
    enabled: cfg.enabled,
    shortcut: cfg.shortcut,
    registered: registeredQuickEntryShortcut !== null,
    error: quickEntryShortcutError,
    platform: process.platform
  };
}

function unregisterQuickEntryShortcut() {
  if (!registeredQuickEntryShortcut) return;
  globalShortcut.unregister(registeredQuickEntryShortcut);
  registeredQuickEntryShortcut = null;
}

function applyQuickEntryShortcut() {
  unregisterQuickEntryShortcut();
  quickEntryShortcutError = null;
  const cfg = quickEntryConfig;
  if (!cfg || !cfg.enabled || testMode) return;
  let ok = false;
  try {
    ok = globalShortcut.register(cfg.shortcut, toggleQuickEntry);
  } catch (err) {
    // register() throws on malformed accelerators; surface it instead of crashing startup.
    quickEntryShortcutError = `Invalid shortcut "${cfg.shortcut}": ${err instanceof Error ? err.message : String(err)}`;
    console.warn(`[quick-entry] ${quickEntryShortcutError}`);
    return;
  }
  if (!ok) {
    // Another app holds the shortcut, or the platform (e.g. Wayland) refuses global hotkeys.
    quickEntryShortcutError = `Shortcut "${cfg.shortcut}" is unavailable (in use by another app or unsupported on this system).`;
    console.warn(`[quick-entry] ${quickEntryShortcutError}`);
    return;
  }
  registeredQuickEntryShortcut = cfg.shortcut;
}

function positionQuickEntryWindow(win) {
  const display = screen.getDisplayNearestPoint(screen.getCursorScreenPoint());
  const wa = display.workArea;
  const x = Math.round(wa.x + (wa.width - QUICK_ENTRY_WIDTH) / 2);
  // Upper third, Spotlight-style, so it does not cover the middle of whatever the user is doing.
  const y = Math.round(wa.y + wa.height * 0.28 - QUICK_ENTRY_HEIGHT / 2);
  win.setBounds({ x, y, width: QUICK_ENTRY_WIDTH, height: QUICK_ENTRY_HEIGHT });
}

function createQuickEntryWindow() {
  const isMac = process.platform === 'darwin';
  const win = new BrowserWindow({
    width: QUICK_ENTRY_WIDTH,
    height: QUICK_ENTRY_HEIGHT,
    show: false,
    frame: false,
    resizable: false,
    movable: true,
    minimizable: false,
    maximizable: false,
    fullscreenable: false,
    skipTaskbar: true,
    alwaysOnTop: true,
    transparent: true,
    hasShadow: false,
    backgroundColor: '#00000000',
    title: `${APP_NAME} Quick Entry`,
    webPreferences: {
      preload: path.join(__dirname, 'preload.cjs'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      spellcheck: true
    }
  });
  win.setAlwaysOnTop(true, 'floating');
  if (isMac) win.setVisibleOnAllWorkspaces(true, { visibleOnFullScreen: true });

  quickEntryContextMenuOpen = false;
  attachContextMenu(win.webContents, {
    Menu,
    BrowserWindow,
    app,
    clipboard,
    shell,
    isDev: IS_DEV && !app.isPackaged,
    isAllowedExternalUrl,
    onWillShow: () => {
      quickEntryContextMenuOpen = true;
    },
    onDidClose: () => {
      quickEntryContextMenuOpen = false;
    }
  });

  // Focus has already moved elsewhere on blur, so just get out of the way without re-hiding the app.
  win.on('blur', () => {
    if (quickEntryContextMenuOpen) return;
    hideQuickEntry({ restoreFocus: false });
  });
  win.on('closed', () => {
    if (quickEntryWindow !== win) return;
    quickEntryWindow = null;
    quickEntryIdleCloser.cancel();
  });
  win.webContents.on('did-finish-load', () => {
    if (quickEntryWantVisible) revealQuickEntry(win);
  });

  win.webContents.setWindowOpenHandler(({ url }) => {
    if (isAllowedExternalUrl(url)) shell.openExternal(url);
    return { action: 'deny' };
  });
  win.webContents.on('will-navigate', (event, url) => {
    if (!isAllowedNavigationUrl(url)) event.preventDefault();
  });

  if (DEV_SERVER_ORIGIN) {
    win.loadURL(`${DEV_SERVER_ORIGIN}/quick-entry.html`);
  } else {
    win.loadFile(path.join(__dirname, '..', 'dist', 'quick-entry.html'));
  }
  return win;
}

function destroyQuickEntryWindow() {
  quickEntryWantVisible = false;
  quickEntryIdleCloser.cancel();
  if (quickEntryWindow && !quickEntryWindow.isDestroyed()) quickEntryWindow.destroy();
  quickEntryWindow = null;
}

function revealQuickEntry(win) {
  if (win.isDestroyed()) return;
  // Activate the app first: activating after focusing can hand key focus to mainWindow and fire our blur-to-hide.
  if (process.platform === 'darwin') app.focus({ steal: true });
  win.show();
  win.focus();
  win.webContents.send('quick-entry:shown');
}

function showQuickEntry() {
  if (quickEntryWantVisible) return;
  quickEntryWantVisible = true;
  quickEntryIdleCloser.cancel();
  if (!quickEntryWindow || quickEntryWindow.isDestroyed()) quickEntryWindow = createQuickEntryWindow();
  const win = quickEntryWindow;
  const focused = BrowserWindow.getFocusedWindow();
  quickEntryReturnFocus = Boolean(focused && focused !== win);
  positionQuickEntryWindow(win);
  if (!win.webContents.isLoading()) revealQuickEntry(win);
}

function hideQuickEntry({ restoreFocus }) {
  quickEntryWantVisible = false;
  const win = quickEntryWindow;
  if (!win || win.isDestroyed()) return;
  // why: scheduled before the visibility check to cover a hide that arrives before a new window has finished loading and been revealed.
  quickEntryIdleCloser.schedule();
  if (!win.isVisible()) return;
  win.hide();
  // On macOS, hand focus back to whichever app was frontmost before the shortcut, unless Roger itself was.
  if (restoreFocus && process.platform === 'darwin' && !quickEntryReturnFocus) app.hide();
}

function toggleQuickEntry() {
  if (quickEntryWantVisible) {
    hideQuickEntry({ restoreFocus: true });
    return;
  }
  showQuickEntry();
}

ipcMain.handle('quick-entry:get-config', () => getQuickEntryStatus());

ipcMain.handle('quick-entry:set-config', (_event, cfg) => {
  if (!cfg || typeof cfg !== 'object') throw new Error('quick-entry:set-config expects an object');
  const current = quickEntryConfig || loadQuickEntryConfig();
  const next = { ...current };
  if ('enabled' in cfg) {
    if (typeof cfg.enabled !== 'boolean') throw new Error('quick-entry config "enabled" must be a boolean');
    next.enabled = cfg.enabled;
  }
  if ('shortcut' in cfg) {
    const shortcut = normalizeShortcut(cfg.shortcut);
    if (!shortcut) throw new Error('quick-entry config "shortcut" must be a non-empty accelerator string');
    next.shortcut = shortcut;
  }
  saveQuickEntryConfig(next);
  quickEntryConfig = next;
  if (app.isReady()) applyQuickEntryShortcut();
  return getQuickEntryStatus();
});

ipcMain.handle('quick-entry:toggle', () => {
  toggleQuickEntry();
  return true;
});

ipcMain.handle('quick-entry:close', () => {
  hideQuickEntry({ restoreFocus: true });
  return true;
});

ipcMain.handle('quick-entry:submit', (event, payload) => {
  if (!quickEntryWindow || event.sender !== quickEntryWindow.webContents) {
    throw new Error('quick-entry:submit is only accepted from the quick-entry window');
  }
  const text = typeof payload?.text === 'string' ? payload.text.trim() : '';
  if (!text) throw new Error('quick-entry:submit requires non-empty text');
  if (text.length > QUICK_ENTRY_MAX_TEXT) throw new Error(`quick-entry:submit text exceeds ${QUICK_ENTRY_MAX_TEXT} characters`);

  hideQuickEntry({ restoreFocus: false });
  const win = focusMainWindow();
  sendToRenderer(win, 'quick-entry:submit', { text });
  return true;
});

const MIME_BY_EXT = {
  png: 'image/png',
  jpg: 'image/jpeg',
  jpeg: 'image/jpeg',
  gif: 'image/gif',
  webp: 'image/webp',
  svg: 'image/svg+xml',
  pdf: 'application/pdf',
  txt: 'text/plain',
  md: 'text/markdown',
  json: 'application/json',
  csv: 'text/csv',
  ts: 'text/typescript',
  js: 'text/javascript',
  rs: 'text/x-rust',
  py: 'text/x-python',
  go: 'text/x-go',
  html: 'text/html',
  css: 'text/css',
  yaml: 'text/yaml',
  yml: 'text/yaml',
  toml: 'text/toml',
  xml: 'application/xml',
  log: 'text/plain',
  sh: 'text/x-shellscript',
  zip: 'application/zip'
};

const PICKED_FILE_TTL_MS = 5 * 60 * 1000;
const pickedFileAllowlist = new Map();

function prunePickedFileAllowlist() {
  const now = Date.now();
  for (const [token, entry] of pickedFileAllowlist.entries()) {
    if (entry.expiresAt <= now) {
      pickedFileAllowlist.delete(token);
    }
  }
}

function resolveMimeForPath(fp) {
  const ext = path.extname(fp).slice(1).toLowerCase();
  return MIME_BY_EXT[ext] || 'application/octet-stream';
}

function uploadLocalFileToBackend(filePath, name, mime, size) {
  return new Promise((resolve, reject) => {
    let settled = false;
    const finish = (err, val) => {
      if (settled) return;
      settled = true;
      if (err) reject(err);
      else resolve(val);
    };

    const target = new URL(
      `/api/attachments/raw?name=${encodeURIComponent(name)}&mime=${encodeURIComponent(mime)}`,
      BACKEND_URL
    );

    const headers = {
      'Content-Type': 'application/octet-stream',
      'Content-Length': String(size)
    };
    if (AUTH_TOKEN) {
      headers['Authorization'] = `Bearer ${AUTH_TOKEN}`;
    }

    const req = http.request(
      {
        hostname: target.hostname,
        port: target.port,
        path: `${target.pathname}${target.search}`,
        method: 'POST',
        headers
      },
      (res) => {
        const chunks = [];
        res.on('data', (chunk) => chunks.push(chunk));
        res.on('error', (err) => finish(err));
        res.on('end', () => {
          const rawBody = Buffer.concat(chunks).toString('utf8');
          if (res.statusCode && res.statusCode >= 200 && res.statusCode < 300) {
            try {
              finish(null, JSON.parse(rawBody));
            } catch (err) {
              finish(new Error(`Invalid upload response: ${err.message}`));
            }
          } else {
            let msg = `Upload failed (${res.statusCode || 500})`;
            try {
              const parsed = JSON.parse(rawBody);
              if (parsed?.error) msg = parsed.error;
            } catch {
              // ignore non-JSON error body
            }
            finish(new Error(msg));
          }
        });
      }
    );

    req.on('error', (err) => finish(err));

    const stream = fs.createReadStream(filePath);
    stream.on('error', (err) => {
      req.destroy();
      finish(err);
    });
    stream.pipe(req);
  });
}

ipcMain.handle('pick-file-refs', async () => {
  prunePickedFileAllowlist();
  const res = await dialog.showOpenDialog({
    properties: ['openFile', 'multiSelections']
  });
  if (res.canceled || !res.filePaths.length) return [];

  const refs = await Promise.all(
    res.filePaths.map(async (fp) => {
      const stat = await fs.promises.stat(fp);
      const name = path.basename(fp);
      if (stat.size > MAX_PICK_FILE_BYTES) {
        throw new Error(`File "${name}" exceeds the 25MB size limit.`);
      }
      const mime = resolveMimeForPath(fp);
      const token = crypto.randomUUID();
      pickedFileAllowlist.set(token, {
        filePath: fp,
        name,
        mime,
        size: stat.size,
        expiresAt: Date.now() + PICKED_FILE_TTL_MS
      });
      return {
        token,
        name,
        mime,
        size: stat.size,
        isImage: mime.startsWith('image/')
      };
    })
  );
  return refs;
});

ipcMain.handle('upload-picked-file', async (_event, token) => {
  const key = String(token || '');
  const entry = pickedFileAllowlist.get(key);
  pickedFileAllowlist.delete(key);
  if (!entry || entry.expiresAt <= Date.now()) {
    throw new Error('Selected file reference expired or invalid.');
  }
  return uploadLocalFileToBackend(entry.filePath, entry.name, entry.mime, entry.size);
});

ipcMain.handle('pick-files', async () => {
  const res = await dialog.showOpenDialog({
    properties: ['openFile', 'multiSelections']
  });
  if (res.canceled || !res.filePaths.length) return [];
  return Promise.all(
    res.filePaths.map(async (fp) => {
      const stat = await fs.promises.stat(fp);
      if (stat.size > MAX_PICK_FILE_BYTES) {
        throw new Error(`File "${path.basename(fp)}" exceeds the 25MB size limit.`);
      }
      const buf = await fs.promises.readFile(fp);
      return {
        name: path.basename(fp),
        mime: resolveMimeForPath(fp),
        size: buf.length,
        base64: buf.toString('base64')
      };
    })
  );
});

ipcMain.handle('pick-directory', async () => {
  const res = await dialog.showOpenDialog({
    properties: ['openDirectory', 'createDirectory']
  });
  if (res.canceled || !res.filePaths.length) return null;
  return res.filePaths[0];
});

ipcMain.handle('app-update:get-status', () => updater.snapshot());
ipcMain.handle('app-update:check', () => updater.check());
ipcMain.handle('app-update:download', () => updater.download());
ipcMain.handle('app-update:install', () => updater.install());

if (gotSingleInstanceLock) {
  app.on('second-instance', () => {
    if (testMode?.hidden) return;
    const windows = getAppWindows();
    if (windows.length > 0) {
      const win = windows[0];
      if (win.isMinimized()) win.restore();
      win.focus();
    } else {
      createWindow();
    }
  });

  const startup = app.whenReady().then(async () => {
    if (testMode) prepareReadyApp(testMode, { app, nativeTheme, session: electron.session.defaultSession });
    if (process.platform === 'darwin' && app.dock && !app.isPackaged && !testMode?.hidden) {
      const appIcon = getAppIcon();
      if (appIcon) {
        app.dock.setIcon(appIcon);
      }
    }
    buildApplicationMenu();
    nativeTheme.on('updated', () => {
      const dark = nativeTheme.shouldUseDarkColors;
      const nextBg = dark ? '#08090a' : '#f4f5f7';
      for (const win of getAppWindows()) {
        win.setBackgroundColor(nextBg);
        if (process.platform === 'win32' && typeof win.setTitleBarOverlay === 'function') {
          win.setTitleBarOverlay({
            color: nextBg,
            symbolColor: dark ? '#eef0f2' : '#17181c',
            height: 44
          });
        }
      }
    });
    quickEntryConfig = loadQuickEntryConfig();
    applyQuickEntryShortcut();
    try {
      await ensureBackend();
      startDevBackendWatcher();
      createWindow();
      updater.start();
    } catch (err) {
      if (testMode) throw err;
      const message = err instanceof Error ? err.message : String(err);
      console.error('Failed to start Roger:', err);
      dialog.showErrorBox('Roger Startup Error', `Failed to start the Roger backend:\n\n${message}`);
      app.quit();
    }

    app.on('activate', () => {
      if (!testMode?.hidden && getAppWindows().length === 0) createWindow();
    });
  });
  if (testMode) startup.catch(failTest);
}

app.on('before-quit', (event) => {
  isQuitting = true;
  if (!backendProc || backendProc.exitCode !== null || backendProc.signalCode !== null) {
    backendProc = null;
    return;
  }
  if (isShuttingDownBackend) {
    event.preventDefault();
    return;
  }

  event.preventDefault();
  isShuttingDownBackend = true;
  const proc = backendProc;
  backendProc = null;

  let finished = false;
  const finishQuit = () => {
    if (finished) return;
    finished = true;
    clearTimeout(killTimer);
    app.quit();
  };

  proc.once('exit', finishQuit);

  const killTimer = setTimeout(() => {
    if (proc.exitCode === null && proc.signalCode === null) {
      try {
        proc.kill('SIGKILL');
      } catch {
        // ignore if already exited
      }
    }
    finishQuit();
  }, 2000);

  try {
    proc.kill('SIGTERM');
  } catch {
    finishQuit();
  }
});

app.on('will-quit', () => {
  stopDevBackendWatchers();
  quickEntryIdleCloser.cancel();
  globalShortcut.unregisterAll();
});

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin' || testMode) {
    app.quit();
  }
});
