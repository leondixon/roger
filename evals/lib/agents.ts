import { realpathSync } from 'node:fs';
import { mkdir, readdir, readFile, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { DATA_DIR, REPO_ROOT } from '../config';
import type { AgentSpec, AgentStatus, InvokeOptions, InvokeResult, ToolCall, Usage } from '../types';
import { exec } from './exec';
import { buildProfile } from './sandbox';
import { runsDir, runTmp, workspaceRoot } from './workspace';

export interface AgentResult extends InvokeResult {
  /** The CLI's own conversation id, whose scratch folders the run may legitimately touch. */
  conversationId: string | null;
  /** Epoch ms at which a rate limit lifts, when the CLI says. */
  resetsAt: number | null;
}

export type ParsedStream = Omit<AgentResult, 'durationMs'>;

export interface ProcessOutcome {
  stderr: string;
  code: number;
  timedOut: boolean;
}

interface ClaudeEvent {
  type?: string;
  subtype?: string;
  is_error?: boolean;
  result?: string;
  session_id?: string;
  total_cost_usd?: number;
  usage?: Record<string, number>;
  message?: { model?: string; content?: { type: string; name?: string; input?: unknown }[] };
  rate_limit_info?: { status?: string; resetsAt?: number };
}

interface AgyEvent {
  event?: string;
  conversation_id?: string;
  init?: { model?: string; conversation_id?: string };
  step_update?: {
    step_type?: string;
    step_index?: number;
    tool_name?: string;
    tool_info?: { parameters?: unknown };
  };
  result?: { status?: string; response?: string; error?: string; conversation_id?: string; usage?: Record<string, number> };
}

const RATE_LIMIT = /rate.?limit|usage limit|session limit|weekly limit|limit reached|hit your .{0,20}limit|quota|too many requests|resource.?exhausted|\b429\b/i;
const PROVIDER = /overloaded|\b(500|502|503|504|529)\b|internal server error|service unavailable|bad gateway|network|ECONN|ETIMEDOUT|ENOTFOUND|EAI_AGAIN|fetch failed|connection (error|reset|refused|closed)|authenticat|unauthori[sz]ed|\b401\b|oauth|\/login|not logged in/i;

export function classifyFailure(message: string): AgentStatus {
  if (RATE_LIMIT.test(message)) return 'rate_limited';
  if (PROVIDER.test(message)) return 'provider_error';
  return 'agent_error';
}

function events<T>(stream: string): T[] {
  return stream.split('\n').flatMap((line) => {
    if (!line.startsWith('{')) return [];
    try {
      return [JSON.parse(line) as T];
    } catch {
      // A killed CLI leaves a truncated last line.
      return [];
    }
  });
}

function outcome(
  succeeded: boolean,
  message: string,
  { timedOut }: ProcessOutcome,
  limited: boolean
): { status: AgentStatus; error: string | null } {
  if (succeeded && !timedOut) return { status: 'ok', error: null };
  if (limited) return { status: 'rate_limited', error: message || 'Rate limit reached' };
  if (timedOut) return { status: 'timeout', error: 'Timed out' };
  return { status: classifyFailure(message), error: message || 'The CLI ended without a result' };
}

export function parseClaudeStream(stream: string, run: ProcessOutcome): ParsedStream {
  const all = events<ClaudeEvent>(stream);
  const messages = all.flatMap((e) => (e.type === 'assistant' && e.message ? [e.message] : []));
  const final = all.findLast((e) => e.type === 'result');
  const rejected = all.findLast((e) => e.type === 'rate_limit_event' && e.rate_limit_info?.status === 'rejected');
  const succeeded = final?.subtype === 'success' && !final.is_error;
  const message = succeeded ? '' : [final?.result, final?.subtype, run.stderr.trim()].filter(Boolean).join('\n');
  const usage = final?.usage ?? {};
  const resetsAt = rejected?.rate_limit_info?.resetsAt;
  return {
    ...outcome(succeeded, message, run, rejected !== undefined && !succeeded),
    text: final?.result ?? '',
    usage: {
      inputTokens: (usage.input_tokens ?? 0) + (usage.cache_creation_input_tokens ?? 0),
      outputTokens: usage.output_tokens ?? 0,
      cachedTokens: usage.cache_read_input_tokens ?? 0,
      costUsd: final?.total_cost_usd ?? null
    },
    toolCalls: messages.flatMap((m) =>
      (m.content ?? []).flatMap((block) =>
        block.type === 'tool_use' ? [{ name: block.name ?? '', input: JSON.stringify(block.input ?? {}) }] : []
      )
    ),
    // `<synthetic>` marks messages the CLI writes itself, such as API errors.
    reportedModels: [...new Set(messages.flatMap((m) => (m.model && m.model !== '<synthetic>' ? [m.model] : [])))],
    conversationId: all.find((e) => e.session_id)?.session_id ?? null,
    resetsAt: resetsAt ? resetsAt * 1000 : null
  };
}

export function parseAgyStream(stream: string, run: ProcessOutcome): ParsedStream {
  const all = events<AgyEvent>(stream);
  const final = all.findLast((e) => e.event === 'result')?.result;
  const succeeded = final?.status === 'SUCCESS';
  const message = succeeded ? '' : [final?.error, run.stderr.trim()].filter(Boolean).join('\n');
  const tools = new Map<number, ToolCall>();
  for (const { step_update: step } of all) {
    if (step?.step_type !== 'tool' || step.step_index === undefined) continue;
    // Later updates for a step can omit what an earlier one carried.
    const known = tools.get(step.step_index);
    const parameters = step.tool_info?.parameters;
    tools.set(step.step_index, {
      name: step.tool_name ?? known?.name ?? '',
      input: parameters === undefined ? (known?.input ?? '{}') : JSON.stringify(parameters)
    });
  }
  const model = all.find((e) => e.event === 'init')?.init?.model;
  const usage = final?.usage ?? {};
  const conversationId = all
    .map((e) => e.conversation_id ?? e.init?.conversation_id ?? e.result?.conversation_id)
    .find(Boolean);
  return {
    ...outcome(succeeded, message, run, false),
    text: final?.response ?? '',
    usage: {
      inputTokens: usage.input_tokens ?? 0,
      outputTokens: usage.output_tokens ?? 0,
      cachedTokens: usage.cache_read_tokens ?? 0,
      costUsd: null
    },
    toolCalls: [...tools.values()],
    reportedModels: model ? [model] : [],
    conversationId: conversationId ?? null,
    resetsAt: null
  };
}

// Built-in tools that reach the user's other sessions, schedules or plugins from inside a run.
const OUTSIDE_TOOLS = [
  'ListAgents', 'SendMessage', 'RemoteTrigger', 'CronCreate', 'CronDelete', 'CronList', 'PushNotification',
  'ScheduleWakeup', 'PublishPlugin', 'SavePlugin', 'ShareOnboardingGuide', 'EnterWorktree', 'ExitWorktree'
].join(',');

function command(spec: AgentSpec, role: InvokeOptions['role'], prompt: string): { args: string[]; stdin?: string } {
  if (spec.cli === 'agy') {
    const mode = role === 'judge' ? ['--mode', 'plan'] : [];
    return {
      args: ['agy', '-p', prompt, '--model', spec.model, '--no-server', '--disable-slash-commands', '--output-format', 'stream-json', ...mode]
    };
  }
  const effort = spec.effort ? ['--effort', spec.effort] : [];
  const tools = role === 'judge' ? ['--tools', ''] : ['--permission-mode', 'acceptEdits', '--allowedTools', 'Bash', '--disallowedTools', OUTSIDE_TOOLS];
  return {
    args: [
      'claude', '-p', '--model', spec.model, ...effort, '--safe-mode', '--strict-mcp-config', '--disable-slash-commands',
      '--no-session-persistence', ...tools, '--verbose', '--output-format', 'stream-json'
    ],
    stdin: prompt
  };
}

async function existingTemp(tmp: string, root: string): Promise<string[]> {
  const list = async (dir: string, wanted: (name: string) => boolean) =>
    (await readdir(dir)).filter(wanted).map((name) => path.join(dir, name));
  const found = [
    ...(await list(tmp, (name) => name.startsWith('tmp.'))),
    // Claude's scratch folders are covered by their own rule, which leaves a run its own.
    ...(await list('/private/tmp', (name) => !/^claude-\d+$/.test(name)))
  ];
  return found.filter((entry) => root !== entry && !root.startsWith(`${entry}/`));
}

export async function writeProfile(spec: AgentSpec, cwd: string): Promise<string> {
  const run = realpathSync(cwd);
  const runs = runsDir();
  if (path.dirname(run) !== runs) throw new Error(`Agents only run inside ${runs}, not ${run}`);
  const file = path.join(DATA_DIR, 'profiles', `${path.basename(run)}.sb`);
  await mkdir(path.dirname(file), { recursive: true });
  const tmp = realpathSync(os.tmpdir());
  const root = workspaceRoot();
  await writeFile(
    file,
    buildProfile({
      cli: spec.cli,
      home: realpathSync(os.homedir()),
      tmp,
      root,
      runs,
      run,
      runTmp: runTmp(run),
      repoRoot: realpathSync(REPO_ROOT),
      existingTemp: await existingTemp(tmp, root)
    })
  );
  return file;
}

export const invokeAgent = async (options: InvokeOptions): Promise<AgentResult> => {
  const { spec, prompt, cwd, role, timeoutMs, transcriptPath, env } = options;
  const profile = await writeProfile(spec, cwd);
  const { args, stdin } = command(spec, role, prompt);
  await mkdir(path.dirname(transcriptPath), { recursive: true });
  const started = Date.now();
  const { code, output, timedOut } = await exec(['sandbox-exec', '-f', profile, ...args], {
    cwd,
    timeoutMs,
    env: { ...env, TMPDIR: runTmp(cwd) },
    stdin,
    stdoutPath: transcriptPath
  });
  const durationMs = Date.now() - started;
  if (output) await writeFile(`${transcriptPath}.stderr`, output);
  const parse = spec.cli === 'agy' ? parseAgyStream : parseClaudeStream;
  return { ...parse(await readFile(transcriptPath, 'utf8'), { stderr: output.slice(-4_000), code, timedOut }), durationMs };
};
