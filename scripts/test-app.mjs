import crypto from 'node:crypto';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { execFile, execFileSync, spawn } from 'node:child_process';
import { createRequire } from 'node:module';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { promisify } from 'node:util';
import {
  appEnv,
  backendEnv,
  isSameProcess,
  processStartTime,
  sameOptions,
  sessionPaths,
  signalOwn,
  workbenchMountUrl
} from './test-app-lib.mjs';

const SCRIPT = fileURLToPath(import.meta.url);
const ROOT = fs.realpathSync(path.resolve(path.dirname(SCRIPT), '..'));
const BACKEND_BIN = 'roger-backend';
const RESERVED_PORTS = new Set([4000, 47821]);
const BACKEND_TIMEOUT_MS = 30_000;
const UI_TIMEOUT_MS = 60_000;
const IDLE_LIMIT_MS = 30 * 60_000;
const KILL_GRACE_MS = 2_000;
const run = promisify(execFile);

function darwinTempDir() {
  return execFileSync('/usr/bin/getconf', ['DARWIN_USER_TEMP_DIR'], { encoding: 'utf8' }).trim();
}

function paths() {
  const found = sessionPaths(darwinTempDir(), ROOT);
  fs.mkdirSync(found.base, { recursive: true, mode: 0o700 });
  fs.chmodSync(found.base, 0o700);
  return found;
}

function readSession(root) {
  try {
    return JSON.parse(fs.readFileSync(path.join(root, 'session.json'), 'utf8'));
  } catch (error) {
    if (error.code === 'ENOENT') return null;
    throw new Error(`Cannot read the test session in ${root}: ${error.message}`);
  }
}

function writeSession(root, session) {
  const file = path.join(root, 'session.json');
  fs.writeFileSync(`${file}.tmp`, JSON.stringify(session, null, 2), { mode: 0o600 });
  fs.renameSync(`${file}.tmp`, file);
}

function removeRoot(root) {
  fs.rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}

function clearDeadSession(root) {
  for (const record of readSession(root)?.children ?? []) signalOwn(record, 'SIGKILL');
  removeRoot(root);
}

function touch(root) {
  fs.writeFileSync(path.join(root, 'last-command'), String(Date.now()));
}

function tail(file, lines = 30) {
  if (!fs.existsSync(file)) return '';
  return fs.readFileSync(file, 'utf8').trimEnd().split('\n').slice(-lines).join('\n');
}

function loadChromium() {
  const dir = path.join(
    os.userInfo().homedir,
    'Library/Application Support/Clankers/playwright/node_modules/playwright-core'
  );
  if (!fs.existsSync(path.join(dir, 'package.json'))) {
    throw new Error("Playwright is not installed. Install it from Roger's Settings.");
  }
  return createRequire(import.meta.url)(dir).chromium;
}

function connect(chromium, port) {
  return chromium.connectOverCDP(`http://127.0.0.1:${port}`, { noDefaults: true, timeout: 5_000 });
}

function findPage(browser, url) {
  return browser
    .contexts()
    .flatMap((context) => context.pages())
    .find((page) => page.url().startsWith(url) && !page.url().includes('quick-entry'));
}

async function freePorts(count) {
  const servers = [];
  const ports = [];
  try {
    while (ports.length < count) {
      const server = net.createServer();
      servers.push(server);
      await new Promise((resolve, reject) => {
        server.once('error', reject);
        server.listen(0, '127.0.0.1', resolve);
      });
      const { port } = server.address();
      if (!RESERVED_PORTS.has(port)) ports.push(port);
    }
    return ports;
  } finally {
    await Promise.all(servers.map((server) => new Promise((resolve) => server.close(resolve))));
  }
}

function mainCheckout() {
  const common = execFileSync('git', ['-C', ROOT, 'rev-parse', '--path-format=absolute', '--git-common-dir'], {
    encoding: 'utf8'
  }).trim();
  return path.dirname(common);
}

function newestMtime(dir) {
  let newest = 0;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === 'target') continue;
    const file = path.join(dir, entry.name);
    newest = Math.max(newest, entry.isDirectory() ? newestMtime(file) : fs.statSync(file).mtimeMs);
  }
  return newest;
}

export function reusableBackend(main, worktree = ROOT) {
  const git = (cwd, ...args) => execFileSync('git', ['-C', cwd, ...args], { encoding: 'utf8' }).trim();
  const binary = path.join(main, 'backend/target/debug', BACKEND_BIN);
  if (!fs.existsSync(binary)) return null;
  const head = git(main, 'rev-parse', 'HEAD');
  const matches =
    !git(worktree, 'diff', '--name-only', head, '--', 'backend') &&
    !git(worktree, 'ls-files', '--others', '--exclude-standard', '--', 'backend') &&
    !git(main, 'status', '--porcelain', '--', 'backend');
  if (!matches) return null;
  return fs.statSync(binary).mtimeMs > newestMtime(path.join(main, 'backend')) ? binary : null;
}

function assertTestModeSupport(app) {
  const unsupported = (what) =>
    new Error(`${what} does not support --test, so launching it would open a visible window on your real profile`);
  if (!app) {
    const main = path.join(ROOT, 'electron/main.cjs');
    if (
      !fs.existsSync(path.join(ROOT, 'electron/testMode.cjs')) ||
      !fs.readFileSync(main, 'utf8').includes('testMode')
    ) {
      throw unsupported('This worktree');
    }
    return;
  }
  if (!fs.existsSync(path.join(app, 'Contents/Info.plist'))) throw new Error(`No app at ${app}`);
  const resources = path.join(app, 'Contents/Resources');
  const bundled = [path.join(resources, 'app.asar'), path.join(resources, 'app/electron/testMode.cjs')];
  if (!bundled.some((file) => fs.existsSync(file) && fs.readFileSync(file).includes('ROGER_TEST'))) {
    throw unsupported(app);
  }
}

function electronSource(main) {
  const candidates = [ROOT, main].map((dir) => path.join(dir, 'node_modules/electron/dist/Electron.app'));
  const complete = (app) =>
    ['Info.plist', 'MacOS/Electron', 'Frameworks/Electron Framework.framework'].every((part) =>
      fs.existsSync(path.join(app, 'Contents', part))
    );
  const found = candidates.find(complete);
  if (!found) throw new Error(`No complete Electron.app at ${candidates.join(' or ')}. Run bun install.`);
  return found;
}

export async function copyApp({ source, root, show, deep }) {
  const app = path.join(root, 'Roger Test.app');
  await run('/bin/cp', ['-Rc', source, app]);
  const plist = path.join(app, 'Contents/Info.plist');
  const set = (key, type, value) => run('/usr/bin/plutil', ['-replace', key, type, value, plist]);
  if (!show) await set('LSUIElement', '-bool', 'true');
  // why: a packaged app finds its helper apps by its bundle name, so that name has to stay.
  if (!deep) await set('CFBundleName', '-string', 'Roger Test');
  await set('CFBundleDisplayName', '-string', 'Roger Test');
  await set('CFBundleIdentifier', '-string', 'com.roger.desktop.test');
  await run('/usr/bin/codesign', ['--force', ...(deep ? ['--deep'] : []), '-s', '-', app]);
  const { stdout } = await run('/usr/bin/plutil', ['-extract', 'CFBundleExecutable', 'raw', plist]);
  return path.join(app, 'Contents/MacOS', stdout.trim());
}

function summary(session) {
  const idle = session.options.show
    ? ''
    : `\nIt stops by itself after ${IDLE_LIMIT_MS / 60_000} minutes without a command.`;
  const workbenchUrl = session.options.workbench && session.viteOrigin ? `${session.viteOrigin}/workbench.html` : null;
  const targetUrl = workbenchUrl ?? session.url;
  const workbenchLine = workbenchUrl ? `\nWorkbench: ${workbenchUrl}` : '';
  return `Roger Test is running${session.options.show ? '' : ' hidden'} (${targetUrl})${workbenchLine}
  bun run dev --test stories                   list workbench stories
  bun run dev --test mount <story> [variant]   mount a detached story
  bun run dev --test tree                      accessibility tree
  bun run dev --test run steps.mjs             drive it with Playwright
  bun run dev --test shot [out.png]            screenshot
  bun run dev --test stop${idle}`;
}

async function supervise({ root }, options, foreground) {
  const session = {
    pid: process.pid,
    started: processStartTime(process.pid),
    startedAt: new Date().toISOString(),
    options,
    ready: false,
    children: []
  };
  const children = new Set();
  let vite = null;
  let idleTimer = null;
  let stopping = false;

  const save = () => writeSession(root, session);

  const signalGroup = (child, signal) => {
    try {
      process.kill(-child.pid, signal);
    } catch (error) {
      if (error.code !== 'ESRCH' && error.code !== 'EPERM') throw error;
    }
  };

  const hasExited = (child) => child.exitCode !== null || child.signalCode !== null;

  const stopChild = async (child) => {
    if (!child.pid || hasExited(child)) return;
    const exited = new Promise((resolve) => child.once('exit', resolve));
    signalGroup(child, 'SIGTERM');
    await Promise.race([exited, sleep(KILL_GRACE_MS)]);
    signalGroup(child, 'SIGKILL');
  };

  const closeVite = async () => {
    const server = vite;
    vite = null;
    await Promise.race([server?.close(), sleep(KILL_GRACE_MS)]);
  };

  const shutdown = async (code, error) => {
    if (stopping) return;
    stopping = true;
    clearInterval(idleTimer);
    if (error) console.error(`[test] ${error}`);
    try {
      await Promise.all([...children].map(stopChild));
      await closeVite();
    } finally {
      const clientIsWaiting = error && !foreground && !session.ready;
      if (!clientIsWaiting) removeRoot(root);
      else if (fs.existsSync(root)) writeSession(root, { ...session, error });
      process.exit(code);
    }
  };

  const launch = async (name, command, args, spawnOptions) => {
    if (stopping) throw new Error('Stopping');
    const child = spawn(command, args, { cwd: ROOT, detached: true, ...spawnOptions });
    children.add(child);
    child.stdin?.on('error', (error) => console.error(`[test] ${name} stdin: ${error.message}`));
    await new Promise((resolve, reject) => {
      child.once('spawn', resolve);
      child.once('error', (error) => reject(new Error(`Cannot run ${command}: ${error.message}`)));
    });
    session.children.push({ name, pid: child.pid, started: processStartTime(child.pid) });
    save();
    return child;
  };

  const build = async (command, args) => {
    const child = await launch(command, command, args, { stdio: ['ignore', 'inherit', 'inherit'] });
    const code = await new Promise((resolve) => child.once('exit', resolve));
    if (code !== 0) throw new Error(`"${command} ${args.join(' ')}" failed (exit ${code})`);
    children.delete(child);
    session.children = session.children.filter((record) => record.pid !== child.pid);
    save();
  };

  const startService = async (name, command, args, env) => {
    const logFile = path.join(root, `${name}.log`);
    const log = fs.openSync(logFile, 'w', 0o600);
    const child = await launch(name, command, args, { cwd: root, env, stdio: ['pipe', log, log] });
    fs.closeSync(log);
    const describeExit = () => `${name} exited (${child.signalCode ?? child.exitCode})\n${tail(logFile)}`;
    child.once('exit', (code) => {
      if (!session.ready) return;
      const quit = name === 'app' && code === 0;
      void shutdown(quit ? 0 : 1, quit ? null : describeExit());
    });
    return {
      child,
      logFile,
      assertAlive: () => {
        if (hasExited(child)) throw new Error(describeExit());
      }
    };
  };

  for (const [signal, code] of [['SIGINT', 130], ['SIGTERM', 143], ['SIGHUP', 129]]) {
    process.on(signal, () => void shutdown(code));
  }
  process.on('exit', () => {
    for (const child of children) if (child.pid && !hasExited(child)) signalGroup(child, 'SIGKILL');
  });
  process.on('uncaughtException', (error) => void shutdown(1, error.stack ?? error.message));
  for (const stream of [process.stdout, process.stderr]) stream.on('error', () => void shutdown(1));

  const startVite = async (port, backendPort, token) => {
    process.env.ROGER_WORKBENCH_BACKEND_URL = `http://127.0.0.1:${backendPort}`;
    process.env.ROGER_WORKBENCH_AUTH_TOKEN = token;
    const before = [process.listeners('SIGTERM'), process.stdin.listeners('end')];
    const { createServer } = await import('vite');
    const server = await createServer({
      root: ROOT,
      cacheDir: path.join(root, 'vite-cache'),
      clearScreen: false,
      logLevel: 'warn',
      server: {
        host: '127.0.0.1',
        port,
        strictPort: true,
        proxy: { '/api': { target: `http://127.0.0.1:${backendPort}` } }
      }
    });
    vite = server;
    // why: vite's own SIGTERM and stdin-end handlers call process.exit before children are cleaned up
    for (const listener of process.listeners('SIGTERM')) {
      if (!before[0].includes(listener)) process.off('SIGTERM', listener);
    }
    for (const listener of process.stdin.listeners('end')) {
      if (!before[1].includes(listener)) process.stdin.off('end', listener);
    }
    await server.listen();
  };

  const startBackend = async (port, token, viteOrigin) => {
    const env = backendEnv({
      parentEnv: process.env,
      nodeDir: path.dirname(process.execPath),
      root,
      port,
      token,
      viteOrigin
    });
    const backend = await startService('backend', path.join(root, 'bin', BACKEND_BIN), [], env);
    const deadline = Date.now() + BACKEND_TIMEOUT_MS;
    while (Date.now() < deadline) {
      backend.assertAlive();
      const healthy = await fetch(`http://127.0.0.1:${port}/api/health`, { signal: AbortSignal.timeout(1_000) }).then(
        (response) => response.ok,
        () => false
      );
      if (healthy && fs.existsSync(path.join(root, 'data/seeded'))) return backend;
      await sleep(100);
    }
    throw new Error(`backend was not ready after ${BACKEND_TIMEOUT_MS / 1000}s\n${tail(backend.logFile)}`);
  };

  const startServers = async (token) => {
    for (let attempt = 0; ; attempt++) {
      const [vitePort, port] = await freePorts(2);
      const viteOrigin = options.app ? null : `http://127.0.0.1:${vitePort}`;
      try {
        if (viteOrigin) await startVite(vitePort, port, token);
        return { port, viteOrigin, backend: await startBackend(port, token, viteOrigin) };
      } catch (error) {
        if (attempt > 0 || !/already in use|AddrInUse/i.test(error.message)) throw error;
        await Promise.all([...children].map(stopChild));
        await closeVite();
      }
    }
  };

  const waitForUi = async (chromium, cdpPort, url, services, workbenchUrl) => {
    const deadline = Date.now() + UI_TIMEOUT_MS;
    let lastError = new Error(`no page at ${url}`);
    while (Date.now() < deadline) {
      for (const service of services) service.assertAlive();
      try {
        const browser = await connect(chromium, cdpPort);
        try {
          const page = findPage(browser, url);
          if (page) {
            if (workbenchUrl) {
              if (!page.url().startsWith(workbenchUrl)) {
                await page.goto(workbenchUrl, { waitUntil: 'domcontentloaded' });
              }
              await page
                .locator('#workbench-stage[data-workbench-ready="true"], #workbench-stage[data-workbench-error]')
                .first()
                .waitFor({ timeout: 10_000 });
              const mountError = await page
                .locator('#workbench-stage')
                .getAttribute('data-workbench-error')
                .catch(() => null);
              if (mountError) throw new Error(mountError);
              return;
            }
            await page.locator('button:visible').first().waitFor({ timeout: 5_000 });
            return;
          }
        } finally {
          await browser.close();
        }
      } catch (error) {
        lastError = error;
      }
      await sleep(300);
    }
    const app = services.at(-1);
    throw new Error(`Roger Test showed no UI after ${UI_TIMEOUT_MS / 1000}s: ${lastError.message}\n${tail(app.logFile)}`);
  };

  try {
    save();
    touch(root);
    const main = mainCheckout();
    if (!options.app) {
      assertTestModeSupport(null);
      if (!fs.existsSync(path.join(ROOT, 'node_modules'))) await build('bun', ['install', '--frozen-lockfile']);
    } else {
      assertTestModeSupport(options.app);
    }
    const source = options.app ?? electronSource(main);
    const chromium = loadChromium();

    let binary = options.app
      ? path.join(options.app, 'Contents/Resources/bin', BACKEND_BIN)
      : reusableBackend(main);
    if (!binary) {
      const target = path.join(ROOT, 'backend/target');
      await build('cargo', ['build', '--manifest-path', 'backend/Cargo.toml', '--bin', BACKEND_BIN, '--target-dir', target]);
      binary = path.join(target, 'debug', BACKEND_BIN);
    }
    for (const dir of ['bin', 'data', 'home', 'tmp']) fs.mkdirSync(path.join(root, dir), { mode: 0o700 });
    fs.copyFileSync(binary, path.join(root, 'bin', BACKEND_BIN));
    fs.chmodSync(path.join(root, 'bin', BACKEND_BIN), 0o700);
    fs.writeFileSync(path.join(root, 'sandbox.json'), '{}', { mode: 0o600 });

    const token = crypto.randomBytes(32).toString('hex');
    const { port, viteOrigin, backend } = await startServers(token);

    if (options.theme) {
      const response = await fetch(`http://127.0.0.1:${port}/api/settings`, {
        method: 'PATCH',
        headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' },
        body: JSON.stringify({ theme: options.theme === 'dark' ? 'Dark' : 'Light' }),
        signal: AbortSignal.timeout(5_000)
      });
      if (!response.ok) throw new Error(`Could not set the ${options.theme} theme (HTTP ${response.status})`);
    }

    const executable = await copyApp({ source, root, show: options.show, deep: Boolean(options.app) });
    const [cdpPort] = await freePorts(1);
    const url = viteOrigin ? `${viteOrigin}/` : 'file://';
    const app = await startService(
      'app',
      executable,
      [
        `--remote-debugging-port=${cdpPort}`,
        '--remote-debugging-address=127.0.0.1',
        '--force-color-profile=srgb',
        ...(options.app ? [] : [ROOT])
      ],
      appEnv({
        parentEnv: process.env,
        nodeDir: path.dirname(process.execPath),
        home: os.userInfo().homedir,
        tempDir: darwinTempDir(),
        root,
        port,
        token,
        viteOrigin,
        options
      })
    );
    const workbenchUrl = options.workbench && viteOrigin ? `${viteOrigin}/workbench.html` : null;
    await waitForUi(chromium, cdpPort, url, [backend, app], workbenchUrl);

    Object.assign(session, { ready: true, url, viteOrigin, cdpPort, port });
    save();
    touch(root);
    if (!options.show) {
      idleTimer = setInterval(() => {
        const idle = Date.now() - fs.statSync(path.join(root, 'last-command')).mtimeMs;
        if (idle > IDLE_LIMIT_MS) void shutdown(0);
      }, 30_000);
    }
    if (foreground) console.log(`${summary(session)}\n\nPress Ctrl-C to stop.`);
  } catch (error) {
    await shutdown(1, error.message);
  }
  await new Promise(() => {});
}

async function waitUntilReady(root, child) {
  for (;;) {
    const exited = child && (child.exitCode !== null || child.signalCode !== null);
    const session = readSession(root);
    if (session?.ready) return session;
    if (session?.error || exited || !isSameProcess(session)) {
      const reason = session?.error ?? (session ? 'The supervisor exited' : 'It was stopped before it was ready');
      const log = tail(path.join(root, 'supervisor.log'), 40);
      removeRoot(root);
      throw new Error(`Roger Test failed to start: ${reason}${log ? `\n\n--- supervisor log ---\n${log}` : ''}`);
    }
    await sleep(200);
  }
}

async function start(options) {
  const found = paths();
  const { root } = found;
  const existing = readSession(root);
  if (!existing?.error && isSameProcess(existing)) {
    const session = existing.ready ? existing : await waitUntilReady(root);
    console.log(
      sameOptions(session.options, options)
        ? summary(session)
        : `${summary(session)}\n\nIt was started with different options. Run "bun run dev --test stop" first to change them.`
    );
    return;
  }
  clearDeadSession(root);

  const foreground = Boolean(process.stdin.isTTY && process.stdout.isTTY);
  const claim = { pid: process.pid, started: processStartTime(process.pid), options, ready: false };
  fs.mkdirSync(root, { mode: 0o700 });
  writeSession(root, claim);
  if (foreground) return supervise(found, options, true);

  const log = fs.openSync(path.join(root, 'supervisor.log'), 'w', 0o600);
  const child = spawn(process.execPath, [SCRIPT, '__supervise', JSON.stringify(options)], {
    cwd: ROOT,
    detached: true,
    stdio: ['ignore', log, log]
  });
  fs.closeSync(log);
  child.unref();
  console.log('Starting Roger Test...');
  console.log(summary(await waitUntilReady(root, child)));
}

async function stop() {
  const { root } = paths();
  const session = readSession(root);
  const signalled = signalOwn(session, 'SIGTERM');
  if (signalled) {
    const deadline = Date.now() + 15_000;
    while (Date.now() < deadline && isSameProcess(session)) await sleep(100);
    signalOwn(session, 'SIGKILL');
  }
  if (fs.existsSync(root)) clearDeadSession(root);
  console.log(signalled ? 'Stopped Roger Test.' : 'No test session is running.');
}

async function withPage(use) {
  const found = paths();
  const session = readSession(found.root);
  if (!session?.ready || !isSameProcess(session)) {
    throw new Error('No test session is running. Start one with "bun run dev --test".');
  }
  touch(found.root);
  const browser = await connect(loadChromium(), session.cdpPort);
  try {
    const page = findPage(browser, session.url);
    if (!page) throw new Error('Roger Test has no open window. Run "bun run dev --test stop" and start it again.');
    const context = page.context();
    const cdp = await context.newCDPSession(page);
    await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true });
    return await use({ page, context, session }, found);
  } finally {
    await browser.close();
    if (fs.existsSync(found.root)) touch(found.root);
  }
}

function findStoryIds(dir, baseDir = dir) {
  if (!fs.existsSync(dir)) return [];
  const ids = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      ids.push(...findStoryIds(full, baseDir));
    } else if (entry.name.endsWith('.workbench.svelte')) {
      const rel = path.relative(baseDir, full).split(path.sep).join('/');
      ids.push(rel.slice(0, -'.workbench.svelte'.length));
    }
  }
  return ids;
}

function stories() {
  const ids = findStoryIds(path.join(ROOT, 'src/lib/components')).sort();
  if (!ids.length) {
    console.log('No workbench stories found under src/lib/components/.');
    return;
  }
  console.log(ids.join('\n'));
}

function mount({ target: story, variant, options }) {
  return withPage(async ({ page, session }) => {
    if (!session.viteOrigin) {
      throw new Error('mount requires a dev --test session with Vite (not --app packaged mode).');
    }
    const targetUrl = workbenchMountUrl(session.viteOrigin, {
      story,
      variant,
      theme: options.theme,
      accent: options.accent,
      width: options.width,
      chrome: options.chrome
    });
    await page.goto(targetUrl, { waitUntil: 'domcontentloaded' });
    await page.waitForFunction(
      ({ expectedStory, expectedVariant }) => {
        const stage = document.querySelector('#workbench-stage');
        if (!stage) return false;
        if (stage.getAttribute('data-workbench-error')) return true;
        if (stage.getAttribute('data-workbench-ready') !== 'true') return false;
        const mounted = (stage.getAttribute('data-workbench-story') || '').toLowerCase();
        const needle = expectedStory.toLowerCase();
        const storyMatches =
          mounted === needle || mounted.endsWith(`/${needle}`) || mounted.includes(needle);
        if (!storyMatches) return false;
        if (expectedVariant && stage.getAttribute('data-workbench-variant') !== expectedVariant) {
          return false;
        }
        return true;
      },
      { expectedStory: story, expectedVariant: variant },
      { timeout: 20_000 }
    );
    const mountError = await page.locator('#workbench-stage').getAttribute('data-workbench-error');
    if (mountError) throw new Error(mountError);
    const label = variant ? `${story} (${variant})` : story;
    console.log(`Mounted ${label} at ${targetUrl}`);
  });
}

async function isIsolatedStage(page) {
  const isolated = await page.evaluate(() => document.documentElement.dataset.workbenchIsolated === 'true');
  if (!isolated) return false;
  return page.locator('#workbench-stage').isVisible();
}

function tree() {
  return withPage(async ({ page }) => {
    const target = (await isIsolatedStage(page)) ? '#workbench-stage' : 'body';
    console.log(await page.locator(target).ariaSnapshot());
  });
}

async function runSteps(script) {
  const file = path.resolve(script);
  if (!fs.existsSync(file)) throw new Error(`Script not found: ${file}`);
  const steps = (await import(pathToFileURL(file).href)).default;
  if (typeof steps !== 'function') throw new Error(`${file} must default-export async ({ page, context }) => {}`);
  await withPage(async (handles) => {
    const result = await steps(handles);
    if (result !== undefined) console.log(typeof result === 'string' ? result : JSON.stringify(result, null, 2));
  });
}

function shot(out) {
  return withPage(async ({ page }, { hash, shots }) => {
    const stamp = new Date().toISOString().replace(/[:.]/g, '-');
    const file = out ? path.resolve(out) : path.join(shots, `${hash}-${stamp}.png`);
    if (await isIsolatedStage(page)) {
      await page.locator('#workbench-stage').screenshot({ path: file, type: 'png' });
    } else {
      await page.screenshot({ path: file, type: 'png' });
    }
    console.log(file);
  });
}

export async function runTest({ command, target, variant, options }) {
  if (command === 'stories') return stories();
  if (process.platform !== 'darwin') throw new Error('bun run dev --test only works on macOS');
  if (command === 'start') return start(options);
  if (command === 'stop') return stop();
  if (command === 'mount') return mount({ target, variant, options });
  if (command === 'tree') return tree();
  if (command === 'run') return runSteps(target);
  return shot(target);
}

if (process.argv[1] === SCRIPT && process.argv[2] === '__supervise') {
  await supervise(paths(), JSON.parse(process.argv[3]), false);
}
