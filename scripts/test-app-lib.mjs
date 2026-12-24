import crypto from 'node:crypto';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

export const USAGE = `Usage:
  bun run dev
  bun run dev --test [--show] [--dark|--light] [--size 1440x900] [--app path/to/Roger.app]
  bun run dev --test tree
  bun run dev --test run steps.mjs
  bun run dev --test shot [out.png]
  bun run dev --test stop`;

const ARGUMENT_COUNTS = { start: [0, 0], tree: [0, 0], run: [1, 1], shot: [0, 1], stop: [0, 0] };
const SYSTEM_PATH = '/usr/bin:/bin:/usr/sbin:/sbin';

function usageError(message) {
  return new Error(`${message}\n\n${USAGE}`);
}

export function parseSize(value) {
  const match = /^([1-9]\d{2,3})x([1-9]\d{2,3})$/.exec(value ?? '');
  const [width, height] = match ? [Number(match[1]), Number(match[2])] : [0, 0];
  if (width < 320 || height < 240 || width > 7680 || height > 4320) {
    throw usageError(`--size expects WIDTHxHEIGHT between 320x240 and 7680x4320, got "${value ?? ''}"`);
  }
  return `${width}x${height}`;
}

export function parseDevArgs(argv, env) {
  const flagged = argv.includes('--test');
  const agent = !flagged && Boolean(env.ROGER_SESSION_TOKEN);
  const args = argv.filter((arg) => arg !== '--test');
  if (!flagged && !agent) {
    if (args.length) throw usageError(`Unknown argument "${args[0]}" (test options need --test)`);
    return { test: false };
  }

  const options = { show: false, theme: null, size: null, app: null };
  const positionals = [];
  let optionUsed = null;
  for (let index = 0; index < args.length; index++) {
    const arg = args[index];
    if (!arg.startsWith('-')) {
      positionals.push(arg);
      continue;
    }
    const [flag, ...inline] = arg.split('=');
    const takeValue = () => {
      const value = inline.length ? inline.join('=') : args[++index];
      if (!value || value.startsWith('--')) throw usageError(`${flag} needs a value`);
      return value;
    };
    if (arg === '--show') {
      options.show = true;
    } else if (arg === '--dark' || arg === '--light') {
      const theme = arg.slice(2);
      if (options.theme && options.theme !== theme) throw usageError('Use only one of --dark and --light');
      options.theme = theme;
    } else if (flag === '--size') {
      options.size = parseSize(takeValue());
    } else if (flag === '--app') {
      options.app = path.resolve(takeValue());
    } else {
      throw usageError(`Unknown argument "${arg}"`);
    }
    optionUsed = flag;
  }

  const [command = 'start', ...rest] = positionals;
  if (!Object.hasOwn(ARGUMENT_COUNTS, command) || positionals[0] === 'start') {
    throw usageError(`Unknown command "${command}"`);
  }
  const [min, max] = ARGUMENT_COUNTS[command];
  if (rest.length < min) throw usageError(`"${command}" needs a script path`);
  if (rest.length > max) throw usageError(`Unexpected argument "${rest[max]}" for "${command}"`);
  if (command !== 'start' && optionUsed) throw usageError(`${optionUsed} only applies when starting`);
  return { test: true, agent, command, target: rest[0] ?? null, options };
}

export function sameOptions(a, b) {
  return ['show', 'theme', 'size', 'app'].every((key) => a?.[key] === b?.[key]);
}

export function sessionHash(worktreeRealPath) {
  return crypto.createHash('sha256').update(worktreeRealPath).digest('hex').slice(0, 12);
}

export function sessionPaths(tempDir, worktreeRealPath) {
  const base = path.join(tempDir, 'roger-test');
  const hash = sessionHash(worktreeRealPath);
  return { base, hash, root: path.join(base, hash), shots: path.join(base, 'shots') };
}

function commonEnv(parentEnv, nodeDir) {
  return {
    PATH: `${SYSTEM_PATH}:${nodeDir}`,
    USER: parentEnv.USER ?? 'roger',
    LANG: parentEnv.LANG ?? 'en_US.UTF-8'
  };
}

export function backendEnv({ parentEnv, nodeDir, root, port, token, viteOrigin }) {
  return {
    ...commonEnv(parentEnv, nodeDir),
    HOME: path.join(root, 'home'),
    TMPDIR: path.join(root, 'tmp'),
    ROGER_SANDBOX: '1',
    ROGER_PORT: String(port),
    ROGER_AUTH_TOKEN: token,
    ROGER_DATA_DIR: path.join(root, 'data'),
    ROGER_DISABLE_PREWARM: '1',
    ROGER_ACTIVITY_SUMMARY_DISABLE_BACKGROUND: '1',
    ...(viteOrigin ? { ROGER_CORS_ORIGINS: viteOrigin } : {})
  };
}

export function appEnv({ parentEnv, nodeDir, home, tempDir, root, port, token, viteOrigin, options }) {
  return {
    ...commonEnv(parentEnv, nodeDir),
    HOME: home,
    TMPDIR: tempDir,
    ROGER_TEST: '1',
    ROGER_TEST_ROOT: root,
    ROGER_PORT: String(port),
    ROGER_AUTH_TOKEN: token,
    ...(options.show ? { ROGER_TEST_SHOW: '1' } : {}),
    ...(options.size ? { ROGER_TEST_SIZE: options.size } : {}),
    ...(options.theme ? { ROGER_TEST_THEME: options.theme } : {}),
    ...(viteOrigin ? { ROGER_DEV: '1', ROGER_DEV_SERVER_URL: viteOrigin } : {})
  };
}

export function processStartTime(pid) {
  try {
    return (
      execFileSync('/bin/ps', ['-o', 'lstart=', '-p', String(pid)], {
        encoding: 'utf8',
        env: { LC_ALL: 'C', TZ: 'UTC' },
        stdio: ['ignore', 'pipe', 'ignore']
      }).trim() || null
    );
  } catch (error) {
    if (error.status === 1) return null;
    throw error;
  }
}

export function isSameProcess(record, startTime = processStartTime) {
  return Boolean(record?.pid && record.started) && startTime(record.pid) === record.started;
}

export function signalOwn(record, signal, { startTime = processStartTime, kill = process.kill.bind(process) } = {}) {
  if (!isSameProcess(record, startTime)) return false;
  kill(record.pid, signal);
  return true;
}
