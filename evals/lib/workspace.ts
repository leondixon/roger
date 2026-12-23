import { randomBytes } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { cp, mkdir, rename, rm, symlink, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { DATA_DIR, REPO_ROOT } from '../config';
import type { CheckContext, EvalCase } from '../types';
import { exec, mustExec } from './exec';

// git reads ~/.config/git/ignore even without a global config.
function noGlobalIgnore(): Record<string, string> {
  return { GIT_CONFIG_COUNT: '1', GIT_CONFIG_KEY_0: 'core.excludesFile', GIT_CONFIG_VALUE_0: '/dev/null' };
}

export const RUN_ENV: Record<string, string> = {
  CARGO_BUILD_JOBS: '4',
  CARGO_NET_OFFLINE: 'true',
  // The global git config can live in a folder runs cannot read, which makes every git command fail.
  GIT_CONFIG_GLOBAL: '/dev/null',
  ...noGlobalIgnore()
};

const CHECK_TIMEOUT_MS = 10 * 60_000;
const WARM_TIMEOUT_MS = 20 * 60_000;
const COMMIT_DATE = '2026-01-01T00:00:00Z';
const ROOT_RECORD = path.join(DATA_DIR, 'workspace-root');
// The backend compiles this file in with `include_str!`; the rest of `.agents` stays out of runs.
const COMPILED_IN = '.agents/skills/clank/SKILL.md';

// The user's git config (mnemonic prefixes, signing, hooks) must not shape run repos or diffs.
const GIT_ENV = { GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_NOSYSTEM: '1', ...noGlobalIgnore() };

let root: string | undefined;
let nodeModules: Promise<string> | undefined;
const warmTargets = new Map<string, Promise<string>>();

const git = (cwd: string, args: string[], env: Record<string, string> = {}) =>
  mustExec(['git', ...args], { cwd, env: { ...GIT_ENV, ...env } });

export function workspaceRoot(): string {
  if (root) return root;
  if (existsSync(ROOT_RECORD)) {
    const recorded = readFileSync(ROOT_RECORD, 'utf8').trim();
    if (existsSync(recorded)) root = recorded;
  }
  if (!root) {
    // Neutral name: the path is visible to contestants and judges.
    root = mkdtempSync(path.join(realpathSync(os.tmpdir()), 'w-'));
    mkdirSync(DATA_DIR, { recursive: true });
    writeFileSync(ROOT_RECORD, `${root}\n`);
  }
  for (const name of ['runs', 'tmp', 'deps', 'rust', 'git']) mkdirSync(path.join(root, name), { recursive: true });
  return root;
}

export const runsDir = (): string => path.join(workspaceRoot(), 'runs');

const newId = () => randomBytes(8).toString('hex');

/** The TMPDIR private to a run folder; the shared one is visible to everything else on the machine. */
export const runTmp = (run: string): string => path.join(workspaceRoot(), 'tmp', path.basename(run));

export const runEnv = (run: string): Record<string, string> => ({ ...RUN_ENV, TMPDIR: runTmp(run) });

export async function emptyRun(): Promise<string> {
  const dir = path.join(runsDir(), newId());
  await mkdir(dir);
  await mkdir(runTmp(dir));
  return dir;
}

async function commitHash(ref: string): Promise<string> {
  return (await git(REPO_ROOT, ['rev-parse', '--verify', `${ref}^{commit}`])).trim();
}

/** AGENTS.md at the base commit, or an empty string for commits that predate it. */
export async function projectGuidelines(baseRef: string): Promise<string> {
  const commit = await commitHash(baseRef);
  if (!(await git(REPO_ROOT, ['ls-tree', commit, '--', 'AGENTS.md'])).trim()) return '';
  return git(REPO_ROOT, ['show', `${commit}:AGENTS.md`]);
}

async function extract(commit: string, dir: string, paths: string[]): Promise<void> {
  const tar = path.join(workspaceRoot(), `${newId()}.tar`);
  await git(REPO_ROOT, ['archive', '-o', tar, commit, '--', ...paths]);
  await mustExec(['tar', '-xf', tar, '-C', dir]);
  await rm(tar);
}

async function exportSources(commit: string, dir: string, kind: EvalCase['kind']): Promise<void> {
  await extract(commit, dir, ['.', ':!AGENTS.md', ':!.agents']);
  if (kind === 'rust' && (await git(REPO_ROOT, ['ls-tree', commit, '--', COMPILED_IN])).trim()) {
    await extract(commit, dir, [COMPILED_IN]);
  }
}

// `cp -c` clones blocks on APFS, so large dependency trees are near free.
const clone = (from: string, to: string) => mustExec(['cp', '-Rc', from, to]);

async function cloneNodeModules(): Promise<string> {
  const target = path.join(workspaceRoot(), 'deps', 'node_modules');
  if (existsSync(target)) return target;
  const list = await git(REPO_ROOT, ['worktree', 'list', '--porcelain']);
  const main = list.split('\n')[0].replace(/^worktree /, '');
  const source = path.join(main, 'node_modules');
  if (!existsSync(source)) throw new Error(`No dependencies to clone: ${source} is missing. Run \`bun install\` in ${main}.`);
  const partial = `${target}.partial`;
  await rm(partial, { recursive: true, force: true });
  await clone(source, partial);
  await rename(partial, target);
  return target;
}

async function buildWarmTarget(commit: string): Promise<string> {
  const dir = path.join(workspaceRoot(), 'rust', commit);
  const target = path.join(dir, 'backend', 'target');
  const ready = path.join(dir, '.ready');
  if (existsSync(ready)) return target;
  await rm(dir, { recursive: true, force: true });
  await mkdir(dir);
  await exportSources(commit, dir, 'rust');
  console.log(`Building the warm Rust target for ${commit.slice(0, 8)}`);
  await mustExec(['cargo', 'test', '--offline', '--no-run', '--manifest-path', 'backend/Cargo.toml'], {
    cwd: dir,
    env: RUN_ENV,
    timeoutMs: WARM_TIMEOUT_MS
  });
  await writeFile(ready, '');
  return target;
}

function memo(map: Map<string, Promise<string>>, key: string, make: () => Promise<string>): Promise<string> {
  const found = map.get(key) ?? make();
  map.set(key, found);
  return found;
}

/** A fresh one-commit repo of the case's base, in an opaquely named folder under `runs/`. */
export async function prepareRun({ baseRef, kind }: Pick<EvalCase, 'baseRef' | 'kind'>): Promise<string> {
  const commit = await commitHash(baseRef);
  nodeModules ??= cloneNodeModules();
  const modules = await nodeModules;
  const warm = kind === 'rust' ? await memo(warmTargets, commit, () => buildWarmTarget(commit)) : null;

  const dir = await emptyRun();
  await exportSources(commit, dir, kind);
  await git(dir, ['init', '-q', '-b', 'main']);
  await mkdir(path.join(dir, '.git', 'info'), { recursive: true });
  await writeFile(path.join(dir, '.git', 'info', 'exclude'), 'node_modules\nbackend/target\n');
  await git(dir, ['add', '-A']);
  await git(dir, ['-c', 'user.name=dev', '-c', 'user.email=dev@example.com', 'commit', '-q', '-m', 'initial'], {
    GIT_AUTHOR_DATE: COMMIT_DATE,
    GIT_COMMITTER_DATE: COMMIT_DATE
  });
  // The diff is taken from this copy, so commits or config changes inside the run cannot affect it.
  await cp(path.join(dir, '.git'), harnessGitDir(dir), { recursive: true });
  await symlink(modules, path.join(dir, 'node_modules'));
  if (warm) await clone(warm, path.join(dir, 'backend', 'target'));
  return dir;
}

const harnessGitDir = (dir: string) => path.join(workspaceRoot(), 'git', path.basename(dir));

export async function captureDiff(dir: string): Promise<string> {
  const repo = [
    `--git-dir=${harnessGitDir(dir)}`,
    `--work-tree=${dir}`,
    '-c', 'diff.noprefix=false',
    '-c', 'diff.mnemonicPrefix=false'
  ];
  await git(dir, [...repo, 'add', '-A']);
  // HEAD here is still the base commit, so this is base..index even if the agent committed.
  return git(dir, [...repo, 'diff', '--cached', '-U15', '--no-color', '--no-ext-diff', '--no-renames']);
}

export async function removeRun(dir: string): Promise<void> {
  const real = realpathSync(dir);
  if (path.dirname(real) !== realpathSync(runsDir())) throw new Error(`Refusing to remove ${dir}: not a run folder`);
  await rm(real, { recursive: true, force: true });
  await rm(harnessGitDir(real), { recursive: true, force: true });
  await rm(runTmp(real), { recursive: true, force: true });
}

/** The run folder `cwd` is in, if it is in one. */
function enclosingRun(cwd: string): string | undefined {
  const [id] = path.relative(runsDir(), realpathSync(cwd)).split(path.sep);
  return id && id !== '..' ? path.join(runsDir(), id) : undefined;
}

/** `CheckContext['exec']` that runs in `dir` unless told otherwise. */
export function checkExec(dir?: string): CheckContext['exec'] {
  return (cmd, options = {}) => {
    const cwd = options.cwd ?? dir;
    const run = dir ?? (cwd === undefined ? undefined : enclosingRun(cwd));
    return exec(cmd, {
      cwd,
      timeoutMs: options.timeoutMs ?? CHECK_TIMEOUT_MS,
      env: { ...(run === undefined ? RUN_ENV : runEnv(run)), ...options.env }
    });
  };
}
