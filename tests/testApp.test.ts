import { describe, expect, test } from 'bun:test';
import path from 'node:path';
import {
  appEnv,
  backendEnv,
  isSameProcess,
  parseDevArgs,
  parseSize,
  processStartTime,
  sameOptions,
  sessionPaths,
  signalOwn
} from '../scripts/test-app-lib.mjs';

const agentEnv = { ROGER_SESSION_TOKEN: 'agent' };
const defaults = { show: false, theme: null, size: null, app: null };

describe('dev arguments', () => {
  test('a human with no arguments gets the normal dev run', () => {
    expect(parseDevArgs([], {})).toEqual({ test: false });
    expect(parseDevArgs([], { ROGER_SESSION_TOKEN: '' })).toEqual({ test: false });
  });

  test('an agent session is switched to test mode', () => {
    expect(parseDevArgs([], agentEnv)).toEqual({
      test: true,
      agent: true,
      command: 'start',
      target: null,
      options: defaults
    });
    expect(parseDevArgs(['--test'], agentEnv)).toMatchObject({ test: true, agent: false });
    expect(parseDevArgs(['tree'], agentEnv)).toMatchObject({ command: 'tree' });
  });

  test('reads start options and commands', () => {
    expect(parseDevArgs(['--test', '--show', '--dark', '--size', '1440x900', '--app=/a/Roger.app'], {})).toMatchObject({
      command: 'start',
      options: { show: true, theme: 'dark', size: '1440x900', app: '/a/Roger.app' }
    });
    expect(parseDevArgs(['--test', 'run', 'steps.mjs'], {})).toMatchObject({ command: 'run', target: 'steps.mjs' });
    expect(parseDevArgs(['--test', 'shot'], {})).toMatchObject({ command: 'shot', target: null });
    expect(parseDevArgs(['--test', 'stop'], {})).toMatchObject({ command: 'stop' });
  });

  test.each([
    [['--show']],
    [['shot']],
    [['--test', 'launch']],
    [['--test', 'start']],
    [['--test', 'run']],
    [['--test', 'tree', 'extra']],
    [['--test', 'shot', '--show']],
    [['--test', '--dark', '--light']],
    [['--test', '--size']],
    [['--test', '--app', '--show']],
    [['--test', '--headless']]
  ])('rejects %p with usage', (argv) => {
    expect(() => parseDevArgs(argv, {})).toThrow('Usage:');
  });

  test('validates sizes', () => {
    expect(parseSize('1440x900')).toBe('1440x900');
    for (const bad of ['1440', '1440X900', '100x900', '1440x100', '99999x900', '0900x900', '']) {
      expect(() => parseSize(bad)).toThrow('--size');
    }
  });

  test('spots changed start options', () => {
    expect(sameOptions(defaults, { ...defaults })).toBe(true);
    expect(sameOptions(defaults, { ...defaults, theme: 'dark' })).toBe(false);
  });
});

describe('session folder', () => {
  test('is stable per worktree and keeps shots outside the removed root', () => {
    const first = sessionPaths('/tmp/x', '/work/one');
    expect(sessionPaths('/tmp/x', '/work/one')).toEqual(first);
    expect(sessionPaths('/tmp/x', '/work/two').root).not.toBe(first.root);
    expect(first.root).toBe(path.join('/tmp/x/roger-test', first.hash));
    expect(first.hash).toMatch(/^[0-9a-f]{12}$/);
    expect(first.shots.startsWith(first.root)).toBe(false);
  });
});

describe('child environments', () => {
  const parentEnv = {
    USER: 'me',
    LANG: 'en_GB.UTF-8',
    HOME: '/Users/me',
    PATH: '/opt/custom',
    ROGER_SESSION_TOKEN: 'parent-session',
    ROGER_API_URL: 'http://127.0.0.1:47821',
    ROGER_PORT: '47821',
    ROGER_DEV_ROOT: '/work/one'
  };
  const shared = {
    parentEnv,
    nodeDir: '/node/bin',
    root: '/tmp/root',
    port: 5555,
    token: 'test-token',
    viteOrigin: 'http://127.0.0.1:6666'
  };
  const leaked = ['ROGER_SESSION_TOKEN', 'ROGER_API_URL', 'ROGER_DEV_ROOT'];

  test('the backend sees only the sandbox', () => {
    const env: Record<string, string> = backendEnv(shared);
    for (const key of leaked) expect(env[key]).toBeUndefined();
    expect(env).toMatchObject({
      ROGER_SANDBOX: '1',
      ROGER_PORT: '5555',
      HOME: '/tmp/root/home',
      TMPDIR: '/tmp/root/tmp',
      ROGER_DATA_DIR: '/tmp/root/data',
      PATH: '/usr/bin:/bin:/usr/sbin:/sbin:/node/bin'
    });
  });

  test('the app gets the test contract and nothing from the parent Roger', () => {
    const inputs = { ...shared, home: '/Users/me', tempDir: '/tmp/x/', options: defaults };
    const env: Record<string, string> = appEnv(inputs);
    for (const key of leaked) expect(env[key]).toBeUndefined();
    expect(env).toMatchObject({
      ROGER_TEST: '1',
      ROGER_TEST_ROOT: '/tmp/root',
      ROGER_PORT: '5555',
      ROGER_DEV: '1',
      ROGER_DEV_SERVER_URL: 'http://127.0.0.1:6666'
    });
    expect(env.ROGER_TEST_SHOW).toBeUndefined();

    const packaged: Record<string, string> = appEnv({
      ...inputs,
      viteOrigin: null,
      options: { show: true, theme: 'light', size: '800x600', app: '/a/Roger.app' }
    });
    expect(packaged.ROGER_DEV).toBeUndefined();
    expect(packaged.ROGER_DEV_SERVER_URL).toBeUndefined();
    expect(packaged).toMatchObject({ ROGER_TEST_SHOW: '1', ROGER_TEST_THEME: 'light', ROGER_TEST_SIZE: '800x600' });
  });
});

describe('signalling recorded processes', () => {
  test('refuses a reused pid with a different start time', () => {
    const sent: unknown[] = [];
    const deps = { startTime: () => 'now', kill: (...args: unknown[]) => sent.push(args) };
    expect(signalOwn({ pid: 123, started: 'earlier' }, 'SIGKILL', deps)).toBe(false);
    expect(signalOwn(null, 'SIGKILL', deps)).toBe(false);
    expect(signalOwn({ pid: 123 }, 'SIGKILL', deps)).toBe(false);
    expect(sent).toEqual([]);
    expect(signalOwn({ pid: 123, started: 'now' }, 'SIGTERM', deps)).toBe(true);
    expect(sent).toEqual([[123, 'SIGTERM']]);
  });

  test('reads a real start time and nothing for a missing process', () => {
    const started = processStartTime(process.pid);
    expect(isSameProcess({ pid: process.pid, started })).toBe(true);
    expect(processStartTime(2 ** 22)).toBeNull();
  });
});
