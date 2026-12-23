import { spawn, spawnSync } from 'node:child_process';
import { closeSync, openSync } from 'node:fs';
import type { ExecResult } from '../types';

export interface ExecOptions {
  cwd?: string;
  timeoutMs?: number;
  env?: Record<string, string>;
  stdin?: string;
  /** Sends stdout to this file; `output` then holds stderr only. */
  stdoutPath?: string;
}

// The parent env can carry API keys and agent session variables that must not reach a run.
const ENV_ALLOWLIST = ['HOME', 'PATH', 'TMPDIR', 'USER', 'LANG', 'SHELL'];
const MAX_OUTPUT_CHARS = 8_000_000;
const PIPE_DRAIN_MS = 2_000;

const live = new Set<number>();

export function allowedEnv(extra: Record<string, string> = {}): Record<string, string> {
  const env: Record<string, string> = { TERM: 'dumb' };
  for (const key of ENV_ALLOWLIST) {
    const value = process.env[key];
    if (value !== undefined) env[key] = value;
  }
  return { ...env, ...extra };
}

function signal(pid: number): void {
  try {
    process.kill(pid, 'SIGKILL');
  } catch (error) {
    const code = error instanceof Error && 'code' in error ? error.code : undefined;
    // Already gone; macOS answers EPERM for a group that only holds zombies.
    if (code !== 'ESRCH' && code !== 'EPERM') throw error;
  }
}

// Agent CLIs start shell commands in their own process groups, so the leader's group is not enough.
function descendants(root: number): number[] {
  const table = spawnSync('ps', ['-A', '-o', 'pid=,ppid='], { encoding: 'utf8' }).stdout;
  const children = new Map<number, number[]>();
  for (const line of table.trim().split('\n')) {
    const [pid, parent] = line.trim().split(/\s+/).map(Number);
    children.set(parent, [...(children.get(parent) ?? []), pid]);
  }
  const found = [...(children.get(root) ?? [])];
  for (let i = 0; i < found.length; i++) found.push(...(children.get(found[i]) ?? []));
  return found;
}

function killTree(pid: number): void {
  const rest = descendants(pid);
  signal(-pid);
  rest.forEach(signal);
}

export function killAll(): void {
  live.forEach(killTree);
}

export function exec(cmd: string[], options: ExecOptions = {}): Promise<ExecResult> {
  return new Promise((resolve, reject) => {
    const file = options.stdoutPath === undefined ? null : openSync(options.stdoutPath, 'w');
    const child = spawn(cmd[0], cmd.slice(1), {
      cwd: options.cwd,
      env: allowedEnv(options.env),
      detached: true,
      stdio: [options.stdin === undefined ? 'ignore' : 'pipe', file ?? 'pipe', 'pipe']
    });
    if (file !== null) closeSync(file);

    let output = '';
    const collect = (chunk: string) => {
      output = (output + chunk).slice(-MAX_OUTPUT_CHARS);
    };
    child.stdout?.setEncoding('utf8').on('data', collect);
    child.stderr?.setEncoding('utf8').on('data', collect);
    // A child that exits without reading its input breaks the pipe; its exit code reports the failure.
    child.stdin?.on('error', () => {});
    child.stdin?.end(options.stdin);

    let timedOut = false;
    let drain: ReturnType<typeof setTimeout> | undefined;
    const timer = options.timeoutMs === undefined ? undefined : setTimeout(() => {
      timedOut = true;
      killTree(child.pid!);
    }, options.timeoutMs);
    if (child.pid !== undefined) live.add(child.pid);

    child.on('error', (error) => {
      clearTimeout(timer);
      reject(new Error(`Could not start ${cmd[0]}: ${error.message}`, { cause: error }));
    });
    child.on('exit', () => {
      // Background processes left behind would keep the pipes open and outlive the run.
      signal(-child.pid!);
      drain = setTimeout(() => {
        child.stdout?.destroy();
        child.stderr?.destroy();
      }, PIPE_DRAIN_MS);
    });
    child.on('close', (code) => {
      clearTimeout(timer);
      clearTimeout(drain);
      if (child.pid === undefined) return;
      live.delete(child.pid);
      resolve({ code: code ?? 1, output, timedOut });
    });
  });
}

export async function mustExec(cmd: string[], options: ExecOptions = {}): Promise<string> {
  const result = await exec(cmd, options);
  if (result.code !== 0 || result.timedOut) {
    const how = result.timedOut ? 'timed out' : `exited ${result.code}`;
    throw new Error(`${cmd.join(' ')} ${how}: ${result.output.slice(-4_000)}`);
  }
  return result.output;
}
