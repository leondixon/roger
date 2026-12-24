// Self-hosted updater for unsigned macOS builds. Squirrel.Mac (electron-updater) refuses to
// install updates unless the app is signed with a Developer ID, so we download the release
// zip ourselves, verify it against electron-builder's latest-mac.yml, and swap the bundle
// after quitting. Files fetched by the app carry no quarantine flag, so Gatekeeper won't block it.
const { app, net, BrowserWindow, dialog } = require('electron');
const path = require('path');
const fs = require('fs');
const os = require('os');
const crypto = require('crypto');
const { spawn, execFile } = require('child_process');
const { Readable } = require('stream');
const { pipeline } = require('stream/promises');

const FIRST_CHECK_DELAY_MS = 15 * 1000;
const CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000;
const STATUS_CHANNEL = 'app-update:status';

const SWAP_SCRIPT = `#!/bin/bash
PID="$1"; TARGET="$2"; STAGED="$3"; BACKUP="$TARGET.previous"
while kill -0 "$PID" 2>/dev/null; do sleep 0.2; done
rm -rf "$BACKUP"
if mv "$TARGET" "$BACKUP" && mv "$STAGED" "$TARGET"; then
  rm -rf "$BACKUP"
elif [ -d "$BACKUP" ] && [ ! -d "$TARGET" ]; then
  mv "$BACKUP" "$TARGET"
fi
open "$TARGET"
`;

// why: electron-builder drops `build` from the packaged package.json and writes the publish target to app-update.yml.
function parseAppUpdateYml(text) {
  const read = (key) => {
    const m = new RegExp(`^${key}:\\s*(.+)$`, 'm').exec(text);
    return m ? m[1].trim().replace(/^['"]|['"]$/g, '') : undefined;
  };
  return { provider: read('provider'), owner: read('owner'), repo: read('repo') };
}

function readPublishConfig() {
  const source = app.isPackaged ? 'app-update.yml' : 'package.json build.publish';
  const targets = app.isPackaged
    ? parseAppUpdateYml(fs.readFileSync(path.join(process.resourcesPath, 'app-update.yml'), 'utf8'))
    : require('../package.json').build?.publish;
  const publish = [].concat(targets ?? []).find((p) => p.provider === 'github');
  if (!publish?.owner || !publish?.repo) {
    throw new Error(`${source} needs a github provider with owner and repo`);
  }
  return publish;
}

function parseVersion(v) {
  const m = /^v?(\d+)\.(\d+)\.(\d+)(?:-(.+))?$/.exec(String(v).trim());
  if (!m) return null;
  return { parts: [Number(m[1]), Number(m[2]), Number(m[3])], prerelease: m[4] ? m[4].split('.') : [] };
}

/** SemVer precedence: numbers compare numerically and rank below words; a longer list wins a tie. */
function comparePrerelease(a, b) {
  if (!a.length || !b.length) return b.length - a.length;
  for (let i = 0; i < Math.min(a.length, b.length); i++) {
    if (a[i] === b[i]) continue;
    const aNumeric = /^\d+$/.test(a[i]);
    const bNumeric = /^\d+$/.test(b[i]);
    if (aNumeric && bNumeric) return Number(a[i]) - Number(b[i]);
    if (aNumeric !== bNumeric) return aNumeric ? -1 : 1;
    return a[i] > b[i] ? 1 : -1;
  }
  return a.length - b.length;
}

function isNewer(latest, current) {
  const a = parseVersion(latest);
  const b = parseVersion(current);
  if (!a || !b) return false;
  for (let i = 0; i < 3; i++) {
    if (a.parts[i] !== b.parts[i]) return a.parts[i] > b.parts[i];
  }
  return comparePrerelease(a.prerelease, b.prerelease) > 0;
}

/** Minimal reader for electron-builder's latest-mac.yml (version + files[].url/sha512/size). */
function parseLatestMacYml(text) {
  const unquote = (s) => s.trim().replace(/^['"]|['"]$/g, '');
  let version = null;
  const files = [];
  let current = null;
  for (const line of text.split('\n')) {
    let m;
    if ((m = /^version:\s*(.+)$/.exec(line))) version = unquote(m[1]);
    else if ((m = /^\s*-\s*url:\s*(.+)$/.exec(line))) files.push((current = { url: unquote(m[1]) }));
    else if (current && (m = /^\s+sha512:\s*(.+)$/.exec(line))) current.sha512 = unquote(m[1]);
    else if (current && (m = /^\s+size:\s*(\d+)/.exec(line))) current.size = Number(m[1]);
    else if (/^\S/.test(line)) current = null;
  }
  return { version, files };
}

function runFile(cmd, args) {
  return new Promise((resolve, reject) => {
    execFile(cmd, args, (err, _stdout, stderr) => {
      if (err) reject(new Error(`${path.basename(cmd)} failed: ${stderr || err.message}`));
      else resolve();
    });
  });
}

function currentAppBundle() {
  const bundle = path.resolve(process.execPath, '..', '..', '..');
  return bundle.endsWith('.app') ? bundle : null;
}

/** Returns a user-facing reason the running app can't replace itself, or null. */
function installBlocker() {
  const bundle = currentAppBundle();
  if (!bundle) return 'Roger is not running from an app bundle.';
  if (bundle.startsWith('/Volumes/') || bundle.includes('/AppTranslocation/')) {
    return 'Move Roger to your Applications folder, reopen it, then update.';
  }
  try {
    fs.accessSync(path.dirname(bundle), fs.constants.W_OK);
  } catch {
    return `Roger can't write to ${path.dirname(bundle)}. Move it to your Applications folder.`;
  }
  return null;
}

function createUpdater({ disabled = false } = {}) {
  const enabled =
    !disabled && process.platform === 'darwin' && (app.isPackaged || process.env.ROGER_UPDATER_ENABLED === '1');
  const publish = enabled ? readPublishConfig() : null;
  const releaseBase = publish
    ? process.env.ROGER_UPDATE_RELEASES_URL || `https://github.com/${publish.owner}/${publish.repo}/releases`
    : null;

  const status = {
    enabled,
    state: 'idle',
    currentVersion: app.getVersion(),
    latestVersion: null,
    progress: 0,
    error: null,
    releaseUrl: null,
    checkedAt: null
  };
  let asset = null;
  let stagedApp = null;
  let timer = null;

  function snapshot() {
    return { ...status };
  }

  function update(patch) {
    Object.assign(status, patch);
    const snap = snapshot();
    for (const win of BrowserWindow.getAllWindows()) {
      if (!win.isDestroyed()) win.webContents.send(STATUS_CHANNEL, snap);
    }
  }

  async function check() {
    if (!enabled) return snapshot();
    if (['checking', 'downloading', 'ready'].includes(status.state)) return snapshot();
    update({ state: 'checking', error: null });
    try {
      const res = await net.fetch(`${releaseBase}/latest/download/latest-mac.yml`, { cache: 'no-store' });
      if (!res.ok) throw new Error(`Update check failed: HTTP ${res.status}`);
      const feed = parseLatestMacYml(await res.text());
      const zip = feed.files.find((f) => f.url.endsWith('.zip') && f.url.includes(process.arch));
      if (!feed.version || !zip?.sha512) throw new Error('Update feed is missing a zip for this Mac');
      const checkedAt = Date.now();
      if (!isNewer(feed.version, status.currentVersion)) {
        update({ state: 'up-to-date', latestVersion: feed.version, checkedAt });
        return snapshot();
      }
      asset = { ...zip, version: feed.version };
      update({
        state: 'available',
        latestVersion: feed.version,
        releaseUrl: `${releaseBase}/tag/v${feed.version}`,
        checkedAt
      });
    } catch (err) {
      update({ state: 'error', error: err instanceof Error ? err.message : String(err) });
    }
    return snapshot();
  }

  async function download() {
    if (status.state !== 'available' || !asset) return snapshot();
    const blocker = installBlocker();
    if (blocker) {
      update({ state: 'error', error: blocker });
      return snapshot();
    }
    update({ state: 'downloading', progress: 0, error: null });
    try {
      const workDir = fs.mkdtempSync(path.join(os.tmpdir(), `roger-update-${asset.version}-`));
      const zipPath = path.join(workDir, asset.url);
      const res = await net.fetch(`${releaseBase}/download/v${asset.version}/${encodeURIComponent(asset.url)}`);
      if (!res.ok || !res.body) throw new Error(`Download failed: HTTP ${res.status}`);
      const total = asset.size || Number(res.headers.get('content-length')) || 0;
      const hash = crypto.createHash('sha512');
      let received = 0;
      let lastSent = 0;
      const body = Readable.fromWeb(res.body);
      body.on('data', (chunk) => {
        hash.update(chunk);
        received += chunk.length;
        const progress = total ? received / total : 0;
        if (progress - lastSent >= 0.02) {
          lastSent = progress;
          update({ progress });
        }
      });
      await pipeline(body, fs.createWriteStream(zipPath));
      if (hash.digest('base64') !== asset.sha512) {
        throw new Error('Downloaded update failed its checksum. Try again.');
      }
      const extractDir = path.join(workDir, 'app');
      await runFile('/usr/bin/ditto', ['-x', '-k', zipPath, extractDir]);
      const appName = fs.readdirSync(extractDir).find((n) => n.endsWith('.app'));
      if (!appName) throw new Error('Downloaded update did not contain an app');
      stagedApp = path.join(extractDir, appName);
      await runFile('/usr/bin/xattr', ['-dr', 'com.apple.quarantine', stagedApp]).catch(() => {});
      fs.rmSync(zipPath, { force: true });
      update({ state: 'ready', progress: 1 });
    } catch (err) {
      update({ state: 'available', progress: 0, error: err instanceof Error ? err.message : String(err) });
    }
    return snapshot();
  }

  function install() {
    if (status.state !== 'ready' || !stagedApp) throw new Error('No downloaded update to install');
    if (!app.isPackaged) throw new Error('Updates can only be installed into a packaged app');
    const blocker = installBlocker();
    if (blocker) throw new Error(blocker);
    const scriptPath = path.join(path.dirname(path.dirname(stagedApp)), 'swap.sh');
    fs.writeFileSync(scriptPath, SWAP_SCRIPT, { mode: 0o755 });
    spawn('/bin/bash', [scriptPath, String(process.pid), currentAppBundle(), stagedApp], {
      detached: true,
      stdio: 'ignore'
    }).unref();
    app.quit();
  }

  async function checkFromMenu() {
    const result = await check();
    if (result.state === 'error') {
      await dialog.showMessageBox({ type: 'error', message: "Couldn't check for updates", detail: result.error });
    } else if (result.state === 'up-to-date') {
      await dialog.showMessageBox({
        type: 'info',
        message: "You're up to date",
        detail: `Roger ${result.currentVersion} is the latest version.`
      });
    } else if (result.state === 'available') {
      const { response } = await dialog.showMessageBox({
        type: 'info',
        message: `Roger ${result.latestVersion} is available`,
        detail: `You have ${result.currentVersion}. Download it now? You'll be asked to restart when it's ready.`,
        buttons: ['Download', 'Later'],
        defaultId: 0,
        cancelId: 1
      });
      if (response === 0) void download();
    } else if (result.state === 'ready') {
      const { response } = await dialog.showMessageBox({
        type: 'info',
        message: `Roger ${result.latestVersion} is ready to install`,
        buttons: ['Restart to Update', 'Later'],
        defaultId: 0,
        cancelId: 1
      });
      if (response === 0) install();
    }
  }

  function start() {
    if (!enabled || timer) return;
    setTimeout(() => void check(), FIRST_CHECK_DELAY_MS);
    timer = setInterval(() => void check(), CHECK_INTERVAL_MS);
  }

  return { enabled, snapshot, check, download, install, checkFromMenu, start };
}

module.exports = { createUpdater, isNewer, parseAppUpdateYml };
