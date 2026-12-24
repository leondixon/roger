import fs from 'fs';
import http from 'http';
import path from 'path';
import { fileURLToPath } from 'url';
import { spawn } from 'child_process';
import { parseDevArgs } from './test-app-lib.mjs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const ROOT = path.resolve(__dirname, '..');
const VITE_URL = 'http://127.0.0.1:4000/';

const spawnedChildren = [];
let shuttingDown = false;

function resolveBin(name) {
  const suffix = process.platform === 'win32' ? '.cmd' : '';
  const localBin = path.join(ROOT, 'node_modules', '.bin', `${name}${suffix}`);
  if (fs.existsSync(localBin)) {
    return { cmd: localBin, prefixArgs: [] };
  }
  return { cmd: process.platform === 'win32' ? 'npx.cmd' : 'npx', prefixArgs: [name] };
}

function checkHttp200(url) {
  return new Promise((resolve) => {
    const req = http.get(url, (res) => {
      resolve(res.statusCode === 200);
      res.resume();
    });
    req.on('error', () => resolve(false));
    req.setTimeout(500, () => {
      req.destroy();
      resolve(false);
    });
  });
}

function runCommand(cmd, args, options = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(cmd, args, {
      cwd: ROOT,
      stdio: 'inherit',
      ...options
    });
    spawnedChildren.push(child);
    child.on('error', reject);
    child.on('exit', (code, signal) => {
      const idx = spawnedChildren.indexOf(child);
      if (idx !== -1) spawnedChildren.splice(idx, 1);
      if (code === 0) {
        resolve();
      } else {
        reject(new Error(`Command "${cmd} ${args.join(' ')}" exited with code=${code} signal=${signal}`));
      }
    });
  });
}

async function ensureBackendBinary() {
  console.log('[dev] Building Rust backend (incremental)...');
  await runCommand('cargo', ['build', '--manifest-path', 'backend/Cargo.toml']);
}

async function ensureViteServer() {
  if (await checkHttp200(VITE_URL)) {
    console.log('[dev] Vite dev server already running on http://127.0.0.1:4000/');
    return null;
  }

  console.log('[dev] Starting Vite dev server on http://127.0.0.1:4000/...');
  const { cmd, prefixArgs } = resolveBin('vite');
  const viteProc = spawn(cmd, [...prefixArgs, '--port', '4000'], {
    cwd: ROOT,
    stdio: 'inherit'
  });
  spawnedChildren.push(viteProc);

  let exitedEarly = false;
  let earlyExitDetail = '';
  viteProc.once('exit', (code, signal) => {
    exitedEarly = true;
    earlyExitDetail = `code=${code} signal=${signal}`;
    const idx = spawnedChildren.indexOf(viteProc);
    if (idx !== -1) spawnedChildren.splice(idx, 1);
  });

  const deadline = Date.now() + 30000;
  while (Date.now() < deadline) {
    if (exitedEarly) {
      throw new Error(`Vite exited before becoming ready (${earlyExitDetail})`);
    }
    if (await checkHttp200(VITE_URL)) {
      return viteProc;
    }
    await new Promise((r) => setTimeout(r, 200));
  }

  throw new Error('Timed out waiting for Vite dev server on http://127.0.0.1:4000/');
}

function terminateChildren() {
  if (shuttingDown) return;
  shuttingDown = true;

  for (const child of [...spawnedChildren]) {
    if (child.exitCode !== null || child.signalCode !== null) continue;
    try {
      child.kill('SIGTERM');
    } catch {
      // ignore
    }
    const timer = setTimeout(() => {
      if (child.exitCode === null && child.signalCode === null) {
        try {
          child.kill('SIGKILL');
        } catch {
          // ignore
        }
      }
    }, 2000);
    timer.unref();
  }
}

async function main() {
  process.on('SIGINT', () => {
    terminateChildren();
    process.exit(130);
  });

  process.on('SIGTERM', () => {
    terminateChildren();
    process.exit(143);
  });

  await Promise.all([ensureBackendBinary(), ensureViteServer()]);

  console.log('[dev] Launching Electron...');
  const { cmd, prefixArgs } = resolveBin('electron');
  const electronProc = spawn(cmd, [...prefixArgs, 'electron/main.cjs'], {
    cwd: ROOT,
    stdio: 'inherit',
    env: {
      ...process.env,
      ROGER_DEV: '1'
    }
  });
  spawnedChildren.push(electronProc);

  electronProc.on('exit', (code, signal) => {
    const idx = spawnedChildren.indexOf(electronProc);
    if (idx !== -1) spawnedChildren.splice(idx, 1);
    terminateChildren();
    if (signal) {
      process.exit(1);
    }
    process.exit(code ?? 0);
  });

  electronProc.on('error', (err) => {
    console.error('[dev] Failed to launch Electron:', err);
    terminateChildren();
    process.exit(1);
  });
}

async function runTestMode(request) {
  if (request.agent) console.error('[dev] Agent session detected: running in --test mode.');
  const { runTest } = await import('./test-app.mjs');
  await runTest(request);
  process.stdout.write('', () => process.exit(0));
}

let failureLabel = '[dev]';

async function cli() {
  const request = parseDevArgs(process.argv.slice(2), process.env);
  failureLabel = request.test ? '[test]' : '[dev] Startup failed:';
  await (request.test ? runTestMode(request) : main());
}

cli().catch((err) => {
  console.error(failureLabel, err instanceof Error ? err.message : err);
  terminateChildren();
  process.stderr.write('', () => process.exit(1));
});
