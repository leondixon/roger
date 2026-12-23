import { createHash, randomBytes } from 'node:crypto';
import { copyFile, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';
import type { CheckContext, CheckResult, ExecResult } from '../types';

export const LINT_CHECK = 'UI style lint passes';
export const TYPE_CHECK = 'Type check passes with no errors or warnings';
export const SUITE_CHECK = "The project's test suite passes";
export const RUST_MODULE_CHECK = 'Tests for the affected backend area pass';

/** Checks that must already pass before any change; everything else measures the requested behaviour. */
export const GENERIC_CHECKS = new Set([LINT_CHECK, TYPE_CHECK, SUITE_CHECK, RUST_MODULE_CHECK]);

const DETAIL_CHARS = 2000;
const TS_TIMEOUT_MS = 5 * 60_000;
const CARGO_TIMEOUT_MS = 10 * 60_000;
// Bun hides passing tests from agent shells, which would leave them uncounted.
const BUN_ENV = { CLAUDECODE: '0', AGENT: '0' };

export function result(name: string, pass: boolean, detail = ''): CheckResult {
  return { name, pass, detail: detail.slice(-DETAIL_CHARS) };
}

function succeeded(run: ExecResult): boolean {
  return run.code === 0 && !run.timedOut;
}

function outputOf(run: ExecResult): string {
  return run.timedOut ? `${run.output}\nTimed out` : run.output;
}

export async function fileSha256(ctx: CheckContext, file: string): Promise<string | null> {
  const target = Bun.file(path.join(ctx.dir, file));
  if (!(await target.exists())) return null;
  return createHash('sha256').update(await target.text()).digest('hex');
}

export async function lintCheck(ctx: CheckContext): Promise<CheckResult> {
  const run = await ctx.exec(['node', 'scripts/lint-ui.mjs'], { cwd: ctx.dir, timeoutMs: TS_TIMEOUT_MS });
  return result(LINT_CHECK, succeeded(run), outputOf(run));
}

export async function typeCheck(ctx: CheckContext): Promise<CheckResult> {
  const run = await ctx.exec(
    ['node_modules/.bin/svelte-check', '--tsconfig', './tsconfig.json', '--fail-on-warnings'],
    { cwd: ctx.dir, timeoutMs: TS_TIMEOUT_MS }
  );
  return result(TYPE_CHECK, succeeded(run), outputOf(run));
}

export function bunTest(ctx: CheckContext, target: string): Promise<ExecResult> {
  return ctx.exec(['bun', 'test', target], { cwd: ctx.dir, timeoutMs: TS_TIMEOUT_MS, env: BUN_ENV });
}

export function passedTestCount(output: string): number {
  return [...output.matchAll(/^\(pass\) /gm)].length;
}

export async function suiteCheck(ctx: CheckContext): Promise<CheckResult> {
  const run = await bunTest(ctx, 'tests');
  return result(SUITE_CHECK, succeeded(run) && passedTestCount(run.output) > 0, outputOf(run));
}

export function tsProjectChecks(ctx: CheckContext): Promise<CheckResult[]> {
  return Promise.all([lintCheck(ctx), typeCheck(ctx), suiteCheck(ctx)]);
}

/** One result per test; the output preceding a `(fail)` line is that test's error. */
function parseBunResults(output: string): CheckResult[] {
  const results = new Map<string, CheckResult>();
  let from = 0;
  for (const match of output.matchAll(/^\((pass|fail)\) (.+?)(?: \[[\d.]+m?s\])?$/gm)) {
    const [line, status, name] = match;
    const pass = status === 'pass';
    if (!results.has(name)) results.set(name, result(name, pass, pass ? '' : output.slice(from, match.index)));
    from = match.index + line.length;
  }
  return [...results.values()];
}

export async function hiddenBunTest(ctx: CheckContext, hiddenFile: string): Promise<CheckResult[]> {
  const relative = `tests/check-${randomBytes(6).toString('hex')}.test.ts`;
  const target = path.join(ctx.dir, relative);
  await mkdir(path.dirname(target), { recursive: true });
  await copyFile(hiddenFile, target);
  const run = await bunTest(ctx, `./${relative}`);
  await rm(target);

  const results = parseBunResults(run.output);
  if (results.length === 0) {
    return [result('The requested behaviour can be exercised', false, outputOf(run))];
  }
  if (!succeeded(run) && results.every((r) => r.pass)) {
    results.push(result('The behaviour checks run to completion', false, outputOf(run)));
  }
  return results;
}

function cargoTest(ctx: CheckContext, filter: string): Promise<ExecResult> {
  return ctx.exec(
    ['cargo', 'test', '--offline', '--manifest-path', 'backend/Cargo.toml', '--bin', 'clankers-backend', filter],
    { cwd: ctx.dir, timeoutMs: CARGO_TIMEOUT_MS }
  );
}

function sentence(testPath: string): string {
  const words = testPath.slice(testPath.lastIndexOf(':') + 1).replaceAll('_', ' ');
  return words.charAt(0).toUpperCase() + words.slice(1);
}

function failureSection(output: string, testPath: string): string {
  const start = output.indexOf(`---- ${testPath} stdout ----`);
  return start < 0 ? output.slice(-DETAIL_CHARS) : output.slice(start, start + DETAIL_CHARS);
}

export async function hiddenRustTest(
  ctx: CheckContext,
  targetFile: string,
  hiddenFile: string,
  filter: string
): Promise<CheckResult[]> {
  const target = path.join(ctx.dir, targetFile);
  const original = await readFile(target, 'utf8');
  await writeFile(target, `${original}\n${await readFile(hiddenFile, 'utf8')}`);
  const run = await cargoTest(ctx, filter);
  // Restored so a compile error here cannot also break the run's own module tests.
  await writeFile(target, original);

  const results = [...run.output.matchAll(/^test (\S+) \.\.\. (ok|FAILED)/gm)].map(([, testPath, status]) =>
    result(sentence(testPath), status === 'ok', status === 'ok' ? '' : failureSection(run.output, testPath))
  );
  if (results.length === 0) {
    return [result('The project builds and the requested behaviour can be exercised', false, outputOf(run))];
  }
  if (!succeeded(run) && results.every((r) => r.pass)) {
    results.push(result('The behaviour checks run to completion', false, outputOf(run)));
  }
  return results;
}

export async function rustModuleCheck(ctx: CheckContext, filter: string): Promise<CheckResult> {
  const run = await cargoTest(ctx, filter);
  const passed = Number(run.output.match(/^test result: ok\. (\d+) passed/m)?.[1] ?? 0);
  return result(RUST_MODULE_CHECK, succeeded(run) && passed > 0, outputOf(run));
}
