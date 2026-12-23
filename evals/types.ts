export type ContestantId = 'helium' | 'sonnet' | 'opus';
export type JudgeId = 'neon' | 'opus';
export type AgentCli = 'agy' | 'claude';

export interface AgentSpec {
  cli: AgentCli;
  model: string;
  effort?: string;
}

export interface Usage {
  inputTokens: number;
  outputTokens: number;
  cachedTokens: number;
  /** List price reported by the CLI; null where it reports tokens only (`agy`). */
  costUsd: number | null;
}

export interface ToolCall {
  name: string;
  /** Raw JSON of the tool parameters, used to detect reads outside the run folder. */
  input: string;
}

export type AgentStatus = 'ok' | 'timeout' | 'agent_error' | 'provider_error' | 'rate_limited';

export interface InvokeOptions {
  spec: AgentSpec;
  prompt: string;
  cwd: string;
  /** `code` may edit and run commands; `judge` must answer from the prompt alone. */
  role: 'code' | 'judge';
  timeoutMs: number;
  transcriptPath: string;
  /** Extra environment on top of the harness's fixed allowlist. */
  env?: Record<string, string>;
}

export interface InvokeResult {
  status: AgentStatus;
  text: string;
  error: string | null;
  durationMs: number;
  usage: Usage;
  toolCalls: ToolCall[];
  /** Model the CLI says it actually ran. */
  reportedModels: string[];
}

export type InvokeAgent = (options: InvokeOptions) => Promise<InvokeResult>;

export interface ExecResult {
  code: number;
  output: string;
  timedOut: boolean;
}

export interface CheckContext {
  dir: string;
  exec: (cmd: string[], options?: { cwd?: string; timeoutMs?: number; env?: Record<string, string> }) => Promise<ExecResult>;
}

export interface CheckResult {
  /** Shown to judges, so it must describe behaviour and never name a model or path. */
  name: string;
  pass: boolean;
  /** Kept in local records only; never shown to judges. */
  detail: string;
}

export interface EvalCase {
  id: string;
  title: string;
  kind: 'ts' | 'rust';
  workType: string;
  /** Commit the run starts from. */
  baseRef: string;
  /** Commit holding the real fix, used only to validate the checks. */
  fixRef: string | null;
  prompt: string;
  /** Runs in the finished run folder after the diff has been captured. */
  check: (ctx: CheckContext) => Promise<CheckResult[]>;
}

export interface RunRecord {
  /** Opaque random id; also the run folder name. */
  runId: string;
  caseId: string;
  contestant: ContestantId;
  trial: number;
  status: AgentStatus;
  /** Set when every check passed on a non-empty diff from a run that finished. */
  passed: boolean;
  /** The test suite failed while other runs were going, then passed every time on its own. */
  passedOnRecheck?: true;
  diff: string;
  checks: CheckResult[];
  durationMs: number;
  usage: Usage;
  reportedModels: string[];
  toolCallCount: number;
  finishedAt: string;
}

export interface VoidRecord {
  caseId: string;
  contestant: ContestantId;
  trial: number;
  reason: string;
}

export interface PairSide {
  runId: string;
  contestant: ContestantId;
}

/** Private key for a grading: which contestant was shown as X and Y. */
export interface PairPlan {
  pairId: string;
  caseId: string;
  /** `main` is Helium vs Sonnet; `baseline` puts an Opus run against one of them. */
  group: 'main' | 'baseline';
  x: PairSide;
  y: PairSide;
}

export interface SideScores {
  correctness: number;
  edgeCases: number;
  minimality: number;
  codebaseFit: number;
  overall: number;
}

export interface Verdict {
  x: SideScores;
  y: SideScores;
  preferred: 'X' | 'Y' | 'tie';
  reason: string;
}

export interface GradeRecord {
  pairId: string;
  judge: JudgeId;
  verdict: Verdict;
  durationMs: number;
  usage: Usage;
}

export interface GuessRecord {
  pairId: string;
  judge: JudgeId;
  /** Which side the judge believes the Gemini-family model wrote. */
  guess: 'X' | 'Y' | 'unsure';
  correct: boolean | null;
}
