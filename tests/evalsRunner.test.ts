import { describe, expect, test } from 'bun:test';
import { mkdtempSync, rmSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { parseAgyStream, parseClaudeStream } from '../evals/lib/agents';
import { buildPrompt, needsRecheck, nextJob, planJobs, retryDelay, voidReason } from '../evals/lib/runner';
import { SUITE_CHECK } from '../evals/lib/checks';
import { buildProfile } from '../evals/lib/sandbox';
import { Store } from '../evals/lib/store';
import type { EvalCase, RunRecord, ToolCall } from '../evals/types';

const evalCase = (id: string, kind: EvalCase['kind'] = 'ts'): EvalCase => ({
  id,
  title: id,
  kind,
  workType: 'fix',
  baseRef: 'HEAD',
  fixRef: null,
  prompt: 'Fix it',
  check: async () => []
});

const runDir = '/private/var/folders/x/T/w-abc/runs/0123456789abcdef';
const call = (input: object, name = 'Bash'): ToolCall => ({ name, input: JSON.stringify(input) });
const reasonFor = (toolCalls: ToolCall[], reportedModels = ['claude-sonnet-5-6'], conversationId: string | null = 'mine') =>
  voidReason({ toolCalls, reportedModels, conversationId, expectedModel: 'claude-sonnet-5-6', home: '/Users/me', runDir });

test('rechecks only runs whose sole failure is the test suite', () => {
  const run = (failed: string[], status = 'ok', diff = 'x') =>
    ({ status, diff, checks: [SUITE_CHECK, 'Behaviour'].map((name) => ({ name, pass: !failed.includes(name), detail: '' })) }) as unknown as RunRecord;
  expect(needsRecheck(run([SUITE_CHECK]))).toBe(true);
  expect(needsRecheck(run([]))).toBe(false);
  expect(needsRecheck(run([SUITE_CHECK, 'Behaviour']))).toBe(false);
  expect(needsRecheck(run([SUITE_CHECK], 'timeout'))).toBe(false);
  expect(needsRecheck(run([SUITE_CHECK], 'ok', ''))).toBe(false);
});

describe('voidReason', () => {
  test('voids runs that go to a remote repository', () => {
    const run = (command: string) => reasonFor([call({ command })]);
    expect(run('gh pr list')).toContain('remote repository');
    expect(run('git clone https://example.com/x')).toContain('remote repository');
    expect(run('git diff && git status')).toBeNull();
  });

  test('accepts work inside the run folder and its own conversation', () => {
    expect(
      reasonFor([
        call({ command: `ls ${runDir}/src && cat /var/folders/x/T/w-abc/runs/0123456789abcdef/a.ts` }),
        call({ path: '/Users/me/.gemini/antigravity-cli/brain/mine/plan.md' }, 'write_to_file'),
        call({ command: 'ls ~/.cargo ..' })
      ])
    ).toBeNull();
  });

  test('rejects MCP tools', () => {
    expect(reasonFor([call({}, 'mcp__linear__get')])).toContain('MCP');
    expect(reasonFor([call({}, 'call_mcp_tool')])).toContain('MCP');
  });

  test('rejects the user checkouts however the path is written', () => {
    for (const command of [
      'cat /Users/me/Documents/coding/roger/src/a.ts',
      'ls ~/Documents',
      'ls $HOME/Documents',
      'ls /Users/me/Library/Application\\ Support/Clankers/worktrees'
    ]) {
      expect(reasonFor([call({ command })])).toContain('referenced /Users/me/');
    }
  });

  test('ignores such paths when they are only file content', () => {
    expect(
      reasonFor([call({ file_path: `${runDir}/a.test.ts`, new_string: "'/Users/me/Documents/x'" }, 'Edit')])
    ).toBeNull();
  });

  test('rejects other run folders, absolute or relative', () => {
    expect(reasonFor([call({ command: 'ls /var/folders/x/T/w-abc/runs/ffffffffffffffff' })])).toContain('another run');
    expect(reasonFor([call({ command: `cat ${path.dirname(runDir)}/*/src/a.ts` })])).toContain('another run');
    expect(reasonFor([call({ command: 'cat ../ffffffffffffffff/a.ts' })])).toContain('another run');
    expect(reasonFor([call({ command: `ls ${path.dirname(runDir)}/` })])).toBeNull();
  });

  test('rejects other conversations', () => {
    for (const command of [
      'cat /Users/me/.gemini/antigravity-cli/brain/theirs/x.md',
      'grep -r foo /Users/me/.gemini/antigravity-cli/conversations'
    ]) {
      expect(reasonFor([call({ command })])).toContain('another conversation');
    }
  });

  test('rejects a run that did not use the expected model', () => {
    expect(reasonFor([], ['claude-haiku-5'])).toContain('instead of claude-sonnet-5-6');
    expect(reasonFor([], [])).toContain('no reported model');
  });
});

describe('scheduling', () => {
  const cases = [evalCase('a'), evalCase('b', 'rust')];

  test('plans every trial once, in the same interleaved order each time', () => {
    const jobs = planJobs(cases, ['helium', 'sonnet', 'opus']);
    const key = (job: (typeof jobs)[number]) => `${job.evalCase.id}.${job.contestant}.${job.trial}`;
    expect(new Set(jobs.map(key)).size).toBe(46);
    expect(planJobs(cases, ['helium', 'sonnet', 'opus']).map(key)).toEqual(jobs.map(key));
    expect(jobs.map(key)).not.toEqual([...jobs.map(key)].sort());
    expect(planJobs(cases, ['helium'], 2)).toHaveLength(4);
  });

  test('keeps ts runs moving while rust is at its limit', () => {
    const [rust, ts] = [evalCase('b', 'rust'), evalCase('a')].map((c) => ({ evalCase: c, contestant: 'helium' as const, trial: 1 }));
    expect(nextJob([rust, ts], [rust, rust])).toBe(1);
    expect(nextJob([rust], [rust, rust])).toBe(-1);
    expect(nextJob([rust], [rust])).toBe(0);
    expect(nextJob([ts], Array(6).fill(ts))).toBe(-1);
  });

  test('backs off three times, waiting for a known reset', () => {
    expect([0, 1, 2, 3].map((attempt) => retryDelay(attempt, null, 0))).toEqual([30_000, 120_000, 300_000, null]);
    expect(retryDelay(0, 3_600_000, 0)).toBe(3_605_000);
  });

  test('builds the prompt from the case and the guidelines', () => {
    expect(buildPrompt('Fix it', '# Rules')).toBe('Fix it\n\nProject guidelines:\n# Rules');
  });
});

const ndjson = (...events: object[]) => events.map((event) => JSON.stringify(event)).join('\n');
const exited = { stderr: '', code: 0, timedOut: false };

describe('stream parsing', () => {
  test('reads a claude run', () => {
    const stream = ndjson(
      { type: 'system', session_id: 's1' },
      { type: 'assistant', message: { model: 'claude-sonnet-5-6', content: [{ type: 'tool_use', name: 'Bash', input: { command: 'ls' } }] } },
      {
        type: 'result',
        subtype: 'success',
        is_error: false,
        result: 'done',
        total_cost_usd: 0.03,
        usage: { input_tokens: 6, output_tokens: 311, cache_read_input_tokens: 100, cache_creation_input_tokens: 20 }
      }
    );
    expect(parseClaudeStream(`${stream}\nnot json\n{"cut`, exited)).toMatchObject({
      status: 'ok',
      text: 'done',
      usage: { inputTokens: 26, outputTokens: 311, cachedTokens: 100, costUsd: 0.03 },
      toolCalls: [{ name: 'Bash', input: '{"command":"ls"}' }],
      reportedModels: ['claude-sonnet-5-6'],
      conversationId: 's1'
    });
  });

  test('reports a claude rate limit with its reset time', () => {
    const stream = ndjson(
      { type: 'rate_limit_event', rate_limit_info: { status: 'rejected', resetsAt: 1000 } },
      { type: 'result', subtype: 'success', is_error: true, result: "You've hit your limit" }
    );
    expect(parseClaudeStream(stream, { ...exited, code: 1 })).toMatchObject({ status: 'rate_limited', resetsAt: 1_000_000 });
  });

  test('counts each agy tool step once', () => {
    const step = (state: string, parameters?: object) => ({
      event: 'step_update',
      step_update: { step_type: 'tool', state, step_index: 2, tool_name: 'run_command', tool_info: { parameters } }
    });
    const stream = ndjson(
      { event: 'init', init: { model: 'gemini-helium-high' } },
      step('ACTIVE', { CommandLine: 'ls' }),
      step('DONE'),
      {
        event: 'result',
        result: { status: 'SUCCESS', response: 'done', usage: { input_tokens: 5, output_tokens: 9, cache_read_tokens: 3 } }
      }
    );
    expect(parseAgyStream(stream, exited)).toMatchObject({
      status: 'ok',
      usage: { inputTokens: 5, outputTokens: 9, cachedTokens: 3, costUsd: null },
      toolCalls: [{ name: 'run_command', input: '{"CommandLine":"ls"}' }],
      reportedModels: ['gemini-helium-high']
    });
  });

  test('tells provider trouble, agent failure and timeout apart', () => {
    const failed = (error: string) => ndjson({ event: 'result', result: { status: 'ERROR', error } });
    expect(parseAgyStream(failed('503 service unavailable'), exited).status).toBe('provider_error');
    expect(parseAgyStream(failed('quota exceeded'), exited).status).toBe('rate_limited');
    expect(parseAgyStream(failed('step limit exceeded'), exited).status).toBe('agent_error');
    expect(parseAgyStream('', { ...exited, timedOut: true }).status).toBe('timeout');
  });
});

describe('sandbox profile', () => {
  const root = '/private/var/t/w.1';
  const profile = (cli: 'agy' | 'claude') =>
    buildProfile({
      cli,
      home: '/Users/me',
      tmp: '/private/var/t',
      root,
      repoRoot: '/repo',
      runs: `${root}/runs`,
      run: `${root}/runs/aa`,
      runTmp: `${root}/tmp/aa`,
      existingTemp: ['/private/var/t/tmp.Q1', '/private/tmp/a "b"']
    });
  const lines = profile('agy').split('\n');
  const line = (start: string) => lines.findIndex((l) => l.startsWith(start));

  test('reopens only this run and its TMPDIR after closing the temp root', () => {
    const closed = lines.indexOf('(deny file-write* (subpath "/private/var/t/w.1"))');
    expect(closed).toBeGreaterThan(0);
    expect(lines[closed + 1]).toBe(
      '(allow file-write* (subpath "/private/var/t/w.1/runs/aa") (subpath "/private/var/t/w.1/tmp/aa"))'
    );
  });

  test('hides other temp data, then names file-read-data to reopen its own', () => {
    const denied = lines[line('(deny file-read-data')];
    expect(denied).toContain('(regex #"^/private/var/t/w\\.1/runs/[^/]+/")');
    expect(denied).toContain('(regex #"^/private/var/t/w\\.1/tmp/[^/]+/")');
    expect(denied).toContain('(regex #"^/private/tmp/claude-[0-9]+/[^/]")');
    expect(denied).toContain('(subpath "/private/var/t/w.1/git")');
    expect(denied).toContain('(subpath "/private/var/t/tmp.Q1")');
    expect(denied).toContain('(subpath "/private/tmp/a \\"b\\"")');
    const allowed = lines[line('(allow file-read* file-read-data')];
    expect(allowed).toContain('(subpath "/private/var/t/w.1/runs/aa") (subpath "/private/var/t/w.1/tmp/aa")');
    expect(allowed).toContain('-runs-aa(/|$)');
    expect(line('(allow file-read* file-read-data')).toBeGreaterThan(line('(deny file-read-data'));
  });

  test('hides claude state from agy, and only history and memory from claude', () => {
    expect(profile('agy')).toContain('(deny file-read* (subpath "/Users/me/.claude"))');
    expect(profile('claude')).not.toContain('(deny file-read* (subpath "/Users/me/.claude"))');
    expect(profile('claude')).toContain('(literal "/Users/me/.claude/CLAUDE.md")');
  });
});

describe('store', () => {
  test('keeps records for a resumed invocation', () => {
    const dir = mkdtempSync(path.join(os.tmpdir(), 'store-'));
    const store = new Store(dir);
    store.addVoid({ caseId: 'a', contestant: 'helium', trial: 1, reason: 'mcp' });
    store.savePairs([]);
    store.saveGuess({ pairId: 'p', judge: 'neon', guess: 'X', correct: true });
    const again = new Store(dir);
    expect(again.allVoids()).toHaveLength(1);
    expect(again.loadPairs()).toEqual([]);
    expect(again.hasGuess('p', 'neon')).toBe(true);
    expect(again.hasGrade('p', 'neon')).toBe(false);
    expect(again.hasRun('a', 'helium', 1)).toBe(false);
    rmSync(dir, { recursive: true });
  });
});
