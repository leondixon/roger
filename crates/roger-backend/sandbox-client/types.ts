export interface Attachment {
  id: string;
  filename: string;
  original_name: string;
  mime: string;
  size: number;
  url: string;
  is_image: boolean;
  created_at: string;
}

export interface PlanEntry {
  content: string;
  status: string;
  priority?: string | null;
}

export interface ToolCallRecord {
  id: string;
  title: string;
  kind: string;
  status: string;
  input?: unknown;
  output?: unknown;
  diff?: string | null;
}

export type ContextItemKind =
  | 'linear'
  | 'slack'
  | 'diff'
  | 'quote'
  | 'side_chat'
  | 'doc_comments'
  | 'thread'
  | 'custom';

export interface AttachedContextItem {
  id: string;
  kind: ContextItemKind;
  ref_id: string;
  title: string;
  subtitle: string;
  url?: string | null;
  snippet: string;
  metadata?: unknown;
}

export interface ContextWindowUsage {
  used: number;
  size: number;
  input_tokens?: number | null;
  output_tokens?: number | null;
  cached_read_tokens?: number | null;
  cached_write_tokens?: number | null;
  thought_tokens?: number | null;
  source: 'acp' | 'claude_cli' | 'estimated' | string;
}

export type OrchTaskStatus =
  | 'queued'
  | 'running'
  | 'paused'
  | 'needs_decision'
  | 'needs_approval'
  | 'testing'
  | 'ready_to_ship'
  | 'shipping'
  | 'completed'
  | 'failed'
  | 'cancelled';

export type OrchWorkStage = 'research' | 'planning' | 'building';

export interface OrchSuggestedAction {
  id: string;
  label: string;
  description?: string | null;
  prompt: string;
  /** `run` does one simple operation straight away, without a plan. */
  kind?: 'plan' | 'research' | 'run';
  work_key?: string | null;
  project_id?: string | null;
}

export type OrchBlockerKind = 'thread' | 'linear';

export type OrchBlockerOutcome =
  | 'merged'
  | 'closed'
  | 'cancelled'
  | 'discarded'
  | 'removed'
  | 'completed'
  | 'canceled';

export interface OrchTaskBlocker {
  task_id: string;
  title: string;
  kind?: OrchBlockerKind;
  /** How the blocker ended; null while the thread still waits for it. */
  outcome: OrchBlockerOutcome | null;
  created_at: string;
  resolved_at: string | null;
  require_merge?: boolean;
  /** How a thread that must be merged ended instead; null while it can still merge. */
  ended?: 'merged' | 'closed' | 'cancelled' | 'discarded' | null;
}

export type RoutingSlot =
  | 'dispatch'
  | 'easy'
  | 'medium'
  | 'hard'
  | 'hardest'
  | '3d_build'
  | '3d_design'
  | 'chat'
  | 'chat_fast'
  | 'define';

export interface WorkTypeEntry {
  slug: string;
  slot: RoutingSlot;
  description?: string;
  builtin?: boolean;
}

export interface WorkTypeIndexOverrides {
  added?: WorkTypeEntry[];
  description_overrides?: Record<string, string>;
  slot_overrides?: Record<string, RoutingSlot>;
  dismissed_slugs?: Record<string, string>;
}

export type OrchAutonomyMode = 'off' | 'full';

export interface SetTaskAutonomyResponse {
  task: OrchTask;
  auto_resolved_decision_ids: string[];
}

export type OrchLoopMode = 'off' | 'shell_check' | 'self_check';

export interface OrchLoopConfig {
  mode: OrchLoopMode;
  max_iterations: number;
  verify_command?: string | null;
  check_criteria?: string | null;
  check_timeout_secs?: number;
  max_identical_failures?: number;
}

export type OrchLoopPhase = 'idle' | 'running' | 'checking' | 'waiting_retry' | 'stopped';

export type OrchLoopStopReason =
  | 'passed'
  | 'max_iterations'
  | 'repeated_failure'
  | 'check_timeout'
  | 'user_stopped'
  | 'cancelled'
  | 'turn_error';

export interface OrchLoopCheckResult {
  iteration: number;
  passed: boolean;
  exit_code?: number | null;
  timed_out?: boolean;
  duration_ms: number;
  output_tail: string;
  fingerprint?: string | null;
  checked_at: string;
}

export interface OrchLoopState {
  iteration: number;
  phase: OrchLoopPhase;
  stop_after_current: boolean;
  stop_reason?: OrchLoopStopReason | null;
  identical_failure_streak: number;
  last_failure_fingerprint?: string | null;
  last_check?: OrchLoopCheckResult | null;
}

export interface SetTaskLoopResponse {
  task: OrchTask;
}

export interface StopTaskLoopResponse {
  task: OrchTask;
}

export interface OrchQueuedMessage {
  id: string;
  task_id: string;
  content: string;
  attachments: Attachment[];
  created_at: string;
  updated_at: string;
}

export interface OrchTask {
  id: string;
  title: string;
  goal: string;
  status: OrchTaskStatus;
  work_stage?: OrchWorkStage;
  project_id: string | null;
  branch: string | null;
  base_branch?: string | null;
  worktree_path: string | null;
  agent_id: string;
  model: string;
  preferred_agent_id?: string | null;
  preferred_model?: string | null;
  work_type?: string | null;
  routing_slot?: RoutingSlot | string | null;
  base_routing_slot?: RoutingSlot | string | null;
  slot_escalation_reason?: string | null;
  verification_failures_on_slot?: number;
  is_writer?: boolean;
  work_key?: string | null;
  ticket_number?: number;
  latest_summary: string;
  current_activity: string | null;
  error: string | null;
  suggested_actions?: OrchSuggestedAction[];
  run_targets?: RunCommandSpec[];
  merge_queued?: boolean;
  merge_queued_strategy?: MergeStrategy | null;
  merge_in_progress?: boolean;
  merged_at?: string | null;
  acknowledged_at?: string | null;
  merge_push_error?: string | null;
  auto_resumed_at?: string | null;
  auto_resume_count?: number;
  merge_blocker?: MergeBlockerInfo | null;
  merge_check?: MergeCheck | null;
  conflict_resolution?: ConflictResolution | null;
  /** Threads this one waits for. Kept once all have ended, until its next turn starts. */
  blocked_by?: OrchTaskBlocker[];
  block_note?: string | null;
  queue_reason?: string | null;
  compute_paused_at?: string | null;
  /** The thread's job was to change code, whether or not a worktree was recorded for it. */
  changed_code?: boolean;
  parent_task_id?: string | null;
  source_task_ids?: string[];
  unfinished_subthreads?: number;
  waits_held?: boolean;
  queued_messages?: OrchQueuedMessage[];
  autonomy_mode?: OrchAutonomyMode;
  loop_config?: OrchLoopConfig | null;
  loop_state?: OrchLoopState | null;
  node_id?: string | null;
  requested_node_id?: string | null;
  remote_branch_sha?: string | null;
  node_name?: string | null;
  created_at: string;
  updated_at: string;
}

export interface OrchRoutingFeedback {
  id: string;
  task_id: string | null;
  task_title: string;
  prompt_snippet: string;
  project_id: string | null;
  project_name: string | null;
  actual_agent_id: string;
  actual_model: string;
  actual_slot: RoutingSlot | string | null;
  actual_work_type: string | null;
  expected_agent_id: string | null;
  expected_model: string | null;
  expected_slot: RoutingSlot | string | null;
  expected_work_type: string | null;
  reason: string;
  index_decision_id?: string | null;
  index_outcome?: string | null;
  created_at: string;
}

export interface CreateOrchRoutingFeedbackRequest {
  expected_slot?: RoutingSlot | string;
  expected_work_type?: string;
  expected_model?: string;
  expected_agent_id?: string;
  reason?: string;
  switch_active_thread?: boolean;
}

export interface CreateOrchRoutingFeedbackResponse {
  feedback: OrchRoutingFeedback;
  task: OrchTask;
  switched: boolean;
}

export interface OrchTaskMessage {
  id: string;
  task_id: string;
  role: 'user' | 'assistant';
  content: string;
  attachments?: Attachment[];
  thoughts: string[];
  tool_calls: ToolCallRecord[];
  created_at: string;
}

export interface RoutingPick {
  preset?: string | null;
  slot?: RoutingSlot | null;
}

export interface OrchDecisionOption {
  id: string;
  label: string;
  description: string | null;
  recommended: boolean;
  routing?: RoutingPick | null;
}

export interface OrchDecisionQuestion {
  id: string;
  prompt: string;
  section_heading?: string | null;
  options: OrchDecisionOption[];
  allow_custom?: boolean;
}

export type OrchDecisionKind = 'decision' | 'plan' | 'results';

export type OrchResultsContinueMode = 'build' | 'plan';

export type OrchDecisionAction = 'approve' | 'revise';

export type OrchDecisionStatus = 'pending' | 'resolved' | 'dismissed';

export interface OrchDecision {
  id: string;
  task_id: string;
  kind?: OrchDecisionKind;
  title: string;
  question: string;
  summary: string;
  options: OrchDecisionOption[];
  questions?: OrchDecisionQuestion[];
  status: OrchDecisionStatus;
  outcome?: OrchDecisionAction | null;
  answer: string | null;
  created_at: string;
  resolved_at: string | null;
}

export interface OrchDecisionChatMessage {
  id: string;
  decision_id: string;
  question_id: string;
  role: 'user' | 'assistant';
  content: string;
  attachments?: Attachment[];
  thoughts: string[];
  tool_calls: ToolCallRecord[];
  created_at: string;
}

export type OrchPlanReplyStatus = 'open' | 'applied' | 'dismissed';

export interface OrchPlanQuote {
  /** The exact “…” token in the note, which may be truncated. */
  label: string;
  text: string;
  section_heading: string | null;
}

export interface OrchPlanChange {
  summary: string;
  /** An empty `before` adds text; an empty `after` removes it. */
  edits: { section_heading: string | null; before: string; after: string }[];
}

export interface OrchPlanReply {
  id: string;
  decision_id: string;
  task_id: string;
  /** A `note` is a whole-plan note held for the combined update: always applied, no assistant turn. */
  kind: 'reply' | 'note';
  title: string;
  quotes: OrchPlanQuote[];
  status: OrchPlanReplyStatus;
  working: boolean;
  error: string | null;
  proposed_change: OrchPlanChange | null;
  position: number;
  created_at: string;
  updated_at: string;
  messages: OrchDecisionChatMessage[];
}

export type OrchPlanSideChatStatus = 'open' | 'merged' | 'discarded';

export interface OrchPlanQuestionUpdate {
  op: 'add' | 'update' | 'remove';
  id?: string | null;
  prompt?: string | null;
  section_heading?: string | null;
  options?: OrchDecisionOption[] | null;
  allow_custom?: boolean | null;
}

export interface OrchPlanSideChatEdit {
  id: string;
  summary: string;
  spec_edits: { section_heading: string | null; before: string; after: string }[];
  question_updates: OrchPlanQuestionUpdate[];
  undone: boolean;
  message_id?: string | null;
  created_at: string;
}

export interface OrchPlanSideChat {
  id: string;
  decision_id: string;
  task_id: string;
  title: string;
  highlight_text: string;
  section_heading: string | null;
  status: OrchPlanSideChatStatus;
  model_override: string | null;
  draft_spec_markdown: string | null;
  draft_questions: OrchDecisionQuestion[] | null;
  edits: OrchPlanSideChatEdit[];
  conflict_note: string | null;
  position: number;
  created_at: string;
  updated_at: string;
  messages: OrchDecisionChatMessage[];
}

export type OrchSideChatQuoteKind = 'text' | 'element';

export interface OrchSideChatQuote {
  id: string;
  kind: OrchSideChatQuoteKind;
  label: string;
  text?: string | null;
  section_heading?: string | null;
  selector?: string | null;
  element_label?: string | null;
  variant_id?: string | null;
  viewport?: string | null;
  html_snippet?: string | null;
  x_pct?: number | null;
  y_pct?: number | null;
}

export type OrchArtifactSideChatStatus = 'open' | 'applied' | 'sent' | 'discarded';
export type OrchArtifactSideChatAnchorKind = 'general' | 'text' | 'element';

export interface OrchArtifactContentEdit {
  section_heading: string | null;
  before: string;
  after: string;
}

export interface OrchArtifactSideChatEdit {
  id: string;
  summary: string;
  content_edits: OrchArtifactContentEdit[];
  undone: boolean;
  message_id?: string | null;
  created_at: string;
}

export interface OrchArtifactSideChatMessage {
  id: string;
  chat_id: string;
  role: 'user' | 'assistant';
  content: string;
  attachments?: Attachment[];
  quotes?: OrchSideChatQuote[];
  thoughts?: string[];
  tool_calls?: ToolCallRecord[];
  created_at: string;
}

export interface OrchArtifactSideChat {
  id: string;
  artifact_id: string;
  task_id: string;
  title: string;
  anchor_kind: OrchArtifactSideChatAnchorKind;
  anchor: OrchSideChatQuote | null;
  status: OrchArtifactSideChatStatus;
  model_override: string | null;
  draft_content: string | null;
  edits: OrchArtifactSideChatEdit[];
  conflict_note: string | null;
  sent_to_thread_at: string | null;
  position: number;
  created_at: string;
  updated_at: string;
  messages: OrchArtifactSideChatMessage[];
}

export type OrchStandaloneChatStatus = 'open' | 'archived' | 'discarded';

export interface OrchStandaloneChatMessage {
  id: string;
  chat_id: string;
  role: 'user' | 'assistant';
  content: string;
  attachments?: Attachment[];
  thoughts?: string[];
  tool_calls?: ToolCallRecord[];
  artifact_ids?: string[];
  created_at: string;
}

export interface OrchStandaloneChat {
  id: string;
  scope: 'standalone';
  task_id: null;
  decision_id: null;
  artifact_id: null;
  project_id: string | null;
  title: string;
  status: OrchStandaloneChatStatus;
  model_override: string | null;
  context_items: AttachedContextItem[];
  position: number;
  created_at: string;
  updated_at: string;
  messages: OrchStandaloneChatMessage[];
}

export type OrchArtifactKind =
  | 'spec'
  | 'doc'
  | 'design'
  | 'mockup'
  | 'mermaid'
  | 'script'
  | 'image'
  | 'video'
  | 'diff'
  | 'review_guide'
  | 'test_results'
  | 'url';

export interface OrchArtifact {
  id: string;
  task_id: string;
  decision_id: string | null;
  kind: OrchArtifactKind;
  title: string;
  path: string | null;
  content: string | null;
  version?: number;
  updated_at?: string;
  edited_by_user?: boolean;
  metadata?: Record<string, unknown>;
  created_at: string;
}

export interface OrchArtifactRevision {
  id: string;
  artifact_id: string;
  version: number;
  author: 'agent' | 'user' | string;
  title: string;
  content: string | null;
  summary: string | null;
  created_at: string;
}

export interface OrchPlanChangePassage {
  kind: 'added' | 'removed' | 'changed';
  before: string | null;
  after: string | null;
}

export interface OrchPlanChangeSection {
  section: string;
  previous_section: string | null;
  status: 'added' | 'updated' | 'removed';
  passages: OrchPlanChangePassage[];
}

export interface SummarizeOrchPlanChangesInput {
  changes: OrchPlanChangeSection[];
  refresh?: boolean;
}

export interface OrchPlanChangePoint {
  kind: 'added' | 'changed' | 'removed';
  text: string;
}

export interface OrchPlanChangeSummary {
  headline: string;
  points: OrchPlanChangePoint[];
  omitted_sections: string[];
  model: string;
  cached: boolean;
}

export type OrchPlanChangeSummaryLoad =
  | { status: 'idle' | 'loading' | 'failed' | 'no_model' }
  | { status: 'ready'; summary: OrchPlanChangeSummary };

export type OrchAnnotationKind = 'text' | 'pin';
export type OrchAnnotationStatus = 'open' | 'sent' | 'resolved';

export interface OrchArtifactAnnotation {
  id: string;
  artifact_id: string;
  task_id: string;
  kind: OrchAnnotationKind;
  status: OrchAnnotationStatus;
  body: string;
  quote: string | null;
  heading: string | null;
  line_start: number | null;
  line_end: number | null;
  variant_id: string | null;
  x_pct: number | null;
  y_pct: number | null;
  selector: string | null;
  element_label: string | null;
  viewport: string | null;
  attachments: Attachment[];
  created_at: string;
  updated_at: string;
}

export interface UpdateOrchArtifactInput {
  title?: string;
  content?: string;
  metadata?: Record<string, unknown>;
  summary?: string;
  sync_to_file?: boolean;
}

export interface UpdateOrchArtifactResponse {
  artifact: OrchArtifact;
  file_synced: boolean;
  file_sync_error: string | null;
}

export type SandboxStatus = 'starting' | 'ready' | 'failed';

/** Disposable backend a mockup preview can connect to. */
export interface Sandbox {
  id: string;
  artifact_id: string;
  status: SandboxStatus;
  error: string | null;
  /** False when new prompts cannot get replies because Claude is not set up. */
  model_available: boolean;
  created_at: string;
}

export interface SandboxListResponse {
  supported: boolean;
  unsupported_reason: string | null;
  sandboxes: Sandbox[];
}

export interface CreateOrchAnnotationInput {
  kind?: OrchAnnotationKind;
  body: string;
  quote?: string | null;
  heading?: string | null;
  line_start?: number | null;
  line_end?: number | null;
  variant_id?: string | null;
  x_pct?: number | null;
  y_pct?: number | null;
  selector?: string | null;
  element_label?: string | null;
  viewport?: string | null;
  attachments?: Attachment[];
}

export interface UpdateOrchAnnotationInput {
  body?: string;
  attachments?: Attachment[];
  status?: OrchAnnotationStatus;
}

export interface OrchEventRecord {
  id: string;
  event_type: string;
  task_id: string | null;
  payload: Record<string, unknown>;
  created_at: string;
}

export type PlanExplainerStatus = 'queued' | 'generating' | 'ready' | 'failed';

export interface PlanExplainerStatusState {
  status: PlanExplainerStatus;
  reason?: string | null;
  artifact_id?: string | null;
}

export type OrchEvent =
  | { kind: 'task_created'; task: OrchTask }
  | { kind: 'task_updated'; task: OrchTask }
  | {
      kind: 'task_progress';
      task_id: string;
      activity: string;
      tool_call: ToolCallRecord | null;
      delta_preview: string | null;
    }
  | {
      kind: 'task_turn_finished';
      task_id: string;
      title: string;
      summary: string;
      assistant_message: string;
    }
  | {
      kind: 'task_completed';
      task_id: string;
      title: string;
      summary: string;
      artifacts: OrchArtifact[];
    }
  | { kind: 'task_failed'; task_id: string; title: string; error: string }
  | { kind: 'task_cancelled'; task_id: string; title: string }
  | { kind: 'task_deleted'; task_id: string; title: string; merged: boolean }
  | {
      kind: 'decision_requested';
      decision: OrchDecision;
      task_title: string;
      artifacts: OrchArtifact[];
    }
  | { kind: 'decision_updated'; decision: OrchDecision; task_title: string }
  | { kind: 'decision_resolved'; decision: OrchDecision; task_title: string }
  | { kind: 'artifact_published'; artifact: OrchArtifact; task_title: string; by_roger?: boolean }
  | { kind: 'artifact_updated'; artifact: OrchArtifact; task_title: string; by_roger?: boolean }
  | {
      kind: 'permission_requested';
      task_id: string;
      task_title: string;
      permission: PermissionRequestEvent;
    }
  | { kind: 'permission_resolved'; task_id: string; permission_id: string; outcome: string }
  | {
      kind: 'approval_requested';
      task_id: string;
      task_title: string;
      approval: ApprovalRequestRecord;
    }
  | { kind: 'approval_resolved'; task_id: string; approval: ApprovalRequestRecord }
  | { kind: 'task_activity_summary_updated'; summary: OrchActivitySummary }
  | { kind: 'plan_reply_updated'; reply: OrchPlanReply }
  | { kind: 'plan_side_chat_updated'; side_chat: OrchPlanSideChat }
  | { kind: 'artifact_side_chat_updated'; side_chat: OrchArtifactSideChat }
  | { kind: 'standalone_chat_updated'; side_chat: OrchStandaloneChat }
  | { kind: 'mcp_setup_updated'; setup_id: string; setup: McpSetup | null }
  | { kind: 'wakeup_status'; text: string }
  | { kind: 'task_test_run_updated'; task_id: string; run: TaskTestRun | null }
  | {
      kind: 'plan_reply_progress';
      task_id: string;
      decision_id: string;
      reply_id: string;
      activity: string | null;
      /** Full text so far, not a delta. */
      preview: string;
    }
  | {
      kind: 'task_merge_completed';
      task_id: string;
      title: string;
      merge: OrchTaskMergeResult;
    }
  | {
      kind: 'plan_explainer_status';
      task_id: string;
      decision_id: string;
      scope?: 'plan' | 'review';
      status: PlanExplainerStatus;
      reason?: string | null;
      artifact_id?: string | null;
    }
  | {
      kind: 'task_merge_blocked';
      task_id: string;
      title: string;
      error: string;
      blocker: MergeBlockerInfo | null;
    }
  | {
      kind: 'routing_corrected';
      feedback: OrchRoutingFeedback;
      task: OrchTask;
      switched: boolean;
    }
  | { kind: 'model_changed'; task_id: string; change: ModelChange };

export type ModelChangeCause =
  | 'user'
  | 'routing_default'
  | 'plan_approval'
  | 'feedback'
  | 'escalation'
  | 'provider_limit'
  | 'limit_cleared';

export interface ModelChange {
  id: string;
  from_agent_id: string;
  from_model: string;
  to_agent_id: string;
  to_model: string;
  cause: ModelChangeCause;
  applied: boolean;
  created_at: string;
}

export interface SwitchTaskModelRequest {
  agent_id?: string;
  model?: string;
  when?: 'next_turn' | 'now';
  continue_last?: boolean;
}

export interface SwitchTaskModelResponse {
  task: OrchTask;
  change?: ModelChange;
}

export interface OrchLiveTaskTelemetry {
  activity: string;
  tool_calls: ToolCallRecord[];
  modified_files: string[];
  added_files?: string[];
}

export interface OrchestratorSnapshotResponse {
  chat: Chat;
  tasks: OrchTask[];
  decisions: OrchDecision[];
  artifacts: OrchArtifact[];
  pending_permissions: PermissionRequestEvent[];
  pending_approvals: ApprovalRequestRecord[];
  events: OrchEventRecord[];
  live_task_activity?: Record<string, OrchLiveTaskTelemetry>;
  plan_replies?: OrchPlanReply[];
  plan_side_chats?: OrchPlanSideChat[];
  standalone_chats?: OrchStandaloneChat[];
}

export interface RepoSubmodule {
  id: string;
  label: string;
  path: string;
  file_count: number;
}

export interface RepoAppNode {
  id: string;
  label: string;
  root_path: string;
  kind: 'app' | 'package_group' | 'infra' | 'tooling' | string;
  summary: string;
  runtime?: string | null;
  file_count: number;
  primary?: boolean;
}

export interface RepoAppEdge {
  from: string;
  to: string;
  label: string;
  kind: 'dependency' | 'data_flow' | 'config' | string;
}

export type RepoDomainLayer = 'ui' | 'api' | 'core' | 'data' | 'infra' | 'docs' | 'tools' | string;

export interface RepoDomainNode {
  id: string;
  label: string;
  layer: RepoDomainLayer;
  summary: string;
  globs: string[];
  entry_points: string[];
  submodules: RepoSubmodule[];
  contracts?: string[];
  file_count: number;
  personal_commits_30d: number;
  total_commits_30d: number;
  last_touched_at: string | null;
  app_id?: string | null;
}

export interface RepoDomainEdge {
  from: string;
  to: string;
  label: string;
  kind: 'dependency' | 'data_flow' | 'config' | string;
}

export interface ProjectRepoIndex {
  project_id: string;
  repo_name: string;
  repo_path: string;
  structural_hash: string;
  architecture_summary: string;
  domains: RepoDomainNode[];
  edges: RepoDomainEdge[];
  source: 'config' | 'ai_refined' | 'inferred' | string;
  total_files: number;
  indexed_at: string;
  indexer_version?: number;
  is_monorepo?: boolean;
  apps?: RepoAppNode[];
  app_edges?: RepoAppEdge[];
}

export type MergeStrategy =
  | 'default'
  | 'stash_and_merge'
  | 'commit_wip_and_merge'
  | 'rebase_in_thread'
  | 'retry_push'
  | 'fix_checks';

export type MergeBlockerCode =
  | 'dirty_primary'
  | 'merge_conflict'
  | 'repo_in_progress'
  | 'checkout_failed'
  | 'worktree_missing'
  | 'task_running'
  | 'remote_diverged'
  | 'resolution_incomplete'
  | 'checks_failed'
  | 'checks_unavailable';

export type MergeCheckState = 'running' | 'passed' | 'failed' | 'unavailable' | 'overridden';

export interface MergeCheck {
  state: MergeCheckState;
  head_sha: string;
  base_sha: string;
  crates: string[];
  failed_tests: string[];
  failed_total: number;
  output_tail: string;
  reason?: string | null;
  fix_attempts: number;
  started_at: string;
  finished_at?: string | null;
}

export interface MergeBlockerFile {
  path: string;
  status: string;
}

export interface MergeBlockerInfo {
  code: MergeBlockerCode;
  summary: string;
  primary_branch?: string | null;
  base_branch?: string | null;
  source_branch?: string | null;
  in_progress_op?: string | null;
  files?: MergeBlockerFile[];
  total_files?: number;
  suggested_strategies?: MergeStrategy[];
  checks?: MergeCheck | null;
}

export type AfterResolve = 'merge' | 'review';

export interface ConflictResolution {
  mode: AfterResolve;
  base_branch: string;
  files: string[];
  attempts: number;
  handed_over: boolean;
  original_summary: string;
}

export interface MergeOrchestratorTaskRequest {
  strategy?: MergeStrategy;
  after_resolve?: AfterResolve;
  wip_commit_message?: string;
  conflict_files?: string[];
  cancel?: boolean;
  ship_now?: boolean;
  override_checks?: boolean;
}

export interface AcceptOrchestratorTaskRequest {
  close_unmerged?: boolean;
}

export interface OrchTaskMergeResult {
  merged: boolean;
  noop: boolean;
  base_branch: string;
  source_branch: string;
  merge_commit: string | null;
  auto_committed: boolean;
  cleaned_worktree: boolean;
  strategy_used?: string | null;
  stashed_primary?: boolean;
  stash_restored?: boolean;
  stash_ref?: string | null;
  wip_commit?: string | null;
  warning?: string | null;
  synced_from_origin?: boolean;
  pushed_to_origin?: boolean;
  remote_name?: string | null;
  push_error?: string | null;
}

export interface OrchTaskMergeResponse {
  task: OrchTask;
  merge: OrchTaskMergeResult | null;
  queued?: boolean;
  merging?: boolean;
  cancelled?: boolean;
  rebased_in_thread?: boolean;
}

export interface OrchTaskAcceptResponse {
  task: OrchTask;
  cleaned_worktree: boolean;
}

export interface OrchTaskDetailResponse {
  task: OrchTask;
  messages: OrchTaskMessage[];
  decisions: OrchDecision[];
  artifacts: OrchArtifact[];
  model_changes: ModelChange[];
}

export interface OrchActivityStep {
  phase: string;
  summary: string;
  status: 'done' | 'in_progress' | 'blocked' | 'failed' | string;
}

export interface OrchActivitySummary {
  task_id: string;
  headline: string;
  current_focus: string | null;
  steps: OrchActivityStep[];
  source: 'helium' | 'gemini_flash' | 'claude_haiku' | 'deterministic' | string;
  model: string | null;
  cached: boolean;
  fingerprint: string;
  message_count: number;
  tool_call_count: number;
  updated_at: string;
}

export interface OrchestratorResetResponse {
  chat: Chat;
  previous_chat_id: string | null;
}

export type OrchestratorEventPayload = OrchEvent;

export interface Chat {
  id: string;
  title: string;
  model: string;
  agent_id: string;
  project_id: string | null;
  branch: string | null;
  worktree_path: string | null;
  archived?: boolean;
  /** Roger's own chat, which the launcher sends to. */
  is_orchestrator?: boolean;
  context_usage?: ContextWindowUsage | null;
  last_message_preview: string;
  last_message_at: string;
  created_at: string;
  updated_at: string;
}

export interface ChatMessage {
  id: string;
  chat_id: string;
  role: 'user' | 'assistant';
  content: string;
  model: string | null;
  attachments: Attachment[];
  thoughts: string[];
  tool_calls: ToolCallRecord[];
  plan?: PlanEntry[];
  context_items: AttachedContextItem[];
  created_at: string;
  /** True for client-side optimistic messages before backend confirmation. */
  pending?: boolean;
  /** True for internal system wakeup messages that should never render in the chat UI. */
  hidden?: boolean;
}

export interface RunCommandSpec {
  id: string;
  label: string;
  command: string;
  cwd_rel?: string | null;
  url?: string | null;
}

export type RunTargetSource = 'worker' | 'project' | 'detected';

export interface ResolvedRunTarget {
  id: string;
  label: string;
  command: string;
  cwd_rel?: string | null;
  url?: string | null;
  source: RunTargetSource;
  trusted: boolean;
}

export interface TaskTestRun {
  id: string;
  task_id: string;
  terminal_id: string;
  target_id: string;
  label: string;
  command: string;
  cwd: string;
  cwd_rel?: string | null;
  source: RunTargetSource;
  status: 'running' | 'exited' | string;
  exit_code: number | null;
  detected_url?: string | null;
  started_at: string;
  exited_at?: string | null;
}

export interface TaskRunTargetsResponse {
  task_id: string;
  cwd: string | null;
  targets: ResolvedRunTarget[];
  active_run: TaskTestRun | null;
}

export interface StartTaskTestRunRequest {
  target_id?: string | null;
  command?: string | null;
  label?: string | null;
  cwd_rel?: string | null;
  url?: string | null;
  source?: RunTargetSource | null;
  remember_for_project?: boolean;
  cols?: number;
  rows?: number;
}

export interface StartTaskTestRunResponse {
  run: TaskTestRun;
  session: TerminalSessionInfo;
  saved_project?: Project | null;
}

export interface Project {
  id: string;
  name: string;
  ticket_prefix: string;
  description: string;
  path: string;
  color: string;
  default_branch: string | null;
  default_use_worktree: boolean;
  auto_push_on_merge?: boolean;
  linear_team_keys?: string[];
  linear_project_ids?: string[];
  run_commands?: RunCommandSpec[];
  default_node_id?: string | null;
  created_at: string;
  updated_at: string;
}

export type PerformanceStripStyle = 'chips' | 'compact';

export interface ComputeSnapshot {
  cpu_pct: number;
  gpu_pct: number | null;
  gpu_memory_used_mb: number | null;
  ram_pct: number;
  ram_used_gb: number;
  ram_total_gb: number;
  active_tasks: number;
  queued_tasks: number;
  auto_paused_tasks?: number;
  max_cpu_pct: number;
  max_gpu_pct: number;
  max_ram_pct: number;
  max_concurrent_tasks: number;
  caps_enabled: boolean;
  queue_paused: boolean;
  throttled: boolean;
  throttle_reason: string | null;
  sampled_at: string;
}

export type OrchestratorCanvasMode = 'network' | 'orbit' | 'orbit25' | 'orbit25light';

export type TierId = RoutingSlot;

export interface TierChoice {
  agent: string;
  model: string;
}

export interface TierChoices {
  dispatch: TierChoice;
  easy: TierChoice;
  medium: TierChoice;
  hard: TierChoice;
  hardest: TierChoice;
  '3d_build': TierChoice;
  '3d_design': TierChoice;
  chat: TierChoice;
  chat_fast: TierChoice;
  define: TierChoice;
}

export interface ModelPreset {
  id: string;
  name: string;
  dispatch: TierChoice;
  easy: TierChoice;
  medium: TierChoice;
  hard: TierChoice;
  hardest: TierChoice;
  '3d_build': TierChoice;
  '3d_design': TierChoice;
  chat: TierChoice;
  chat_fast: TierChoice;
  define: TierChoice;
}

export type TierFallbackProfile = Partial<Record<RoutingSlot, TierChoice | null>>;

export interface ProviderLimitState {
  exhausted: boolean;
  in_credit_usage: boolean;
  reason: string | null;
  resets_at: string | null;
  detected_at: string | null;
}

export type ProviderProfileId = 'all' | 'claude_limit' | 'antigravity_limit';

export interface ProviderLimitsStatus {
  auto_switch: boolean;
  claude: ProviderLimitState;
  antigravity: ProviderLimitState;
  active_profile: ProviderProfileId;
  all_exhausted: boolean;
  effective: TierChoices;
  defaults: {
    claude_limit: TierChoices | null;
    antigravity_limit: TierChoices | null;
  };
}

export interface AppSettings {
  user_name: string;
  theme: string;
  accent: string;
  send_with_cmd_enter: boolean;
  execution_mode: string;
  antigravity_cli_path: string;
  antigravity_model: string;
  antigravity_agent: string;
  antigravity_minimal_customizations: boolean;
  antigravity_working_dir: string;
  antigravity_permission_mode: string;
  claude_cli_path: string;
  claude_model: string;
  claude_permission_mode: string;
  acp_permission_mode: string;
  claude_minimal_mode: boolean;
  linear_api_key: string;
  slack_bot_token: string;
  slack_user_token: string;
  orchestration_dispatch_agent: string;
  orchestration_dispatch_model: string;
  orchestration_easy_agent: string;
  orchestration_easy_model: string;
  orchestration_medium_agent: string;
  orchestration_medium_model: string;
  orchestration_hard_agent: string;
  orchestration_hard_model: string;
  orchestration_hardest_agent: string;
  orchestration_hardest_model: string;
  orchestration_3d_build_agent: string;
  orchestration_3d_build_model: string;
  orchestration_3d_design_agent: string;
  orchestration_3d_design_model: string;
  orchestration_chat_agent: string;
  orchestration_chat_model: string;
  orchestration_chat_fast_agent: string;
  orchestration_chat_fast_model: string;
  orchestration_define_agent: string;
  orchestration_define_model: string;
  work_type_index_overrides?: WorkTypeIndexOverrides;
  model_presets?: ModelPreset[];
  auto_switch_on_provider_limit: boolean;
  fallback_on_claude_limit: TierFallbackProfile;
  fallback_on_antigravity_limit: TierFallbackProfile;
  orchestrator_canvas_mode: OrchestratorCanvasMode;
  dev_auto_fix_errors: boolean;
  auto_resume_threads: boolean;
  auto_generate_plan_explainer_video: boolean;
  /** RFC3339 once first-run setup is done, otherwise empty. */
  onboarding_completed_at: string;
  compute_caps_enabled?: boolean;
  compute_auto_pause_enabled?: boolean;
  compute_max_cpu_pct?: number;
  compute_max_gpu_pct?: number;
  compute_max_ram_pct?: number;
  compute_max_concurrent_tasks?: number;
  compute_max_heavy_commands?: number;
  compute_sleep_idle_minutes?: number;
  compute_queue_paused?: boolean;
  performance_strip_style?: PerformanceStripStyle;
  ticket_manager_autopilot?: boolean;
  ticket_manager_move_to_started?: boolean;
}

export interface SkillInfo {
  name: string;
  description: string;
  argument_hint?: string | null;
  source: 'acp' | 'project' | 'user' | string;
  path?: string | null;
}

export interface SkillsResponse {
  skills: SkillInfo[];
  workspace_dir: string | null;
}

export interface IntegrationCheck {
  id: string;
  name: string;
  available: boolean;
  active_transport: string;
  version: string | null;
  detail: string;
  binary_path: string | null;
}

export interface IntegrationsStatusResponse {
  antigravity: IntegrationCheck;
  claude_code: IntegrationCheck;
}

export interface ProviderModelOption {
  id: string;
  name: string;
  provider: string;
  is_default?: boolean;
}

export interface ProviderPermissionModeOption {
  id: string;
  name: string;
  description?: string;
}

export interface ProviderModelsGroup {
  provider: string;
  available: boolean;
  source: string;
  current_model_id: string | null;
  models: ProviderModelOption[];
  permission_modes?: ProviderPermissionModeOption[];
  error: string | null;
}

export interface IntegrationsModelsResponse {
  antigravity: ProviderModelsGroup;
  claude_code: ProviderModelsGroup;
  fetched_at: string;
}

export interface AntigravityQuotaBucket {
  id: string;
  name: string;
  window: string;
  remaining_fraction: number;
  remaining_pct: number;
  used_pct: number;
  reset_time: string | null;
  description: string | null;
}

export interface AntigravityQuotaGroup {
  name: string;
  description: string | null;
  buckets: AntigravityQuotaBucket[];
}

export interface AntigravityUsageResponse {
  available: boolean;
  description: string | null;
  groups: AntigravityQuotaGroup[];
  fetched_at: string;
  error: string | null;
}

export interface AgentStatusView {
  id: string;
  name: string;
  description: string;
  transport: string;
  command: string;
  args: string[];
  env: Record<string, string>;
  default_model: string;
  enabled: boolean;
  builtin: boolean;
  available: boolean;
  resolved_command: string | null;
}

export interface UpsertAgentRequest {
  id: string;
  name: string;
  description?: string;
  transport?: string;
  command: string;
  args?: string[];
  env?: Record<string, string>;
  default_model?: string;
  enabled?: boolean;
}

export type McpTransport = 'stdio' | 'http' | 'sse';

export interface McpServerConfig {
  id: string;
  name: string;
  description: string;
  transport: McpTransport;
  command: string;
  args: string[];
  env: Record<string, string>;
  url: string;
  headers: Record<string, string>;
  enabled: boolean;
  /** Agent ids that get this server; empty or absent means all. */
  agents?: string[];
  /** Absolute repo roots that get this server, worktrees included; empty or absent means all. */
  repos?: string[];
  /** Header names whose values are in the secret store. */
  secret_headers?: string[];
  /** Environment variable names whose values are in the secret store. */
  secret_env?: string[];
  /** Roger signs in to this server and adds the token itself. */
  oauth?: boolean;
  added_at?: string | null;
}

export interface UpsertMcpServerRequest {
  id: string;
  name?: string;
  description?: string;
  transport?: McpTransport;
  command?: string;
  args?: string[];
  env?: Record<string, string>;
  url?: string;
  headers?: Record<string, string>;
  enabled?: boolean;
  agents?: string[];
  repos?: string[];
  oauth?: boolean;
}

export interface DiscoveredMcpServer {
  source: string;
  source_label: string;
  config: McpServerConfig;
  already_configured: boolean;
}

export type McpSignInStatus = 'needs_sign_in' | 'signing_in' | 'signed_in' | 'expired';

export interface McpSignInServer {
  server: string;
  status: McpSignInStatus;
  url: string;
}

export interface McpSignInSnapshot {
  /** The workspace whose servers were checked; `null` when no check is running. */
  workspace_dir: string | null;
  servers: McpSignInServer[];
}

export interface WorkspaceTrust {
  /** Main checkout of the repo; worktrees and local clones share its decision. */
  root: string;
  /** `null` until the user has been asked. */
  trusted: boolean | null;
  /** MCP servers the workspace declares; empty in the trusted-workspaces list. */
  servers: string[];
}

export interface ImportMcpServersResponse {
  count: number;
  imported: McpServerConfig[];
  servers: McpServerConfig[];
}

// MCP setup cards: mirrors `backend/src/mcp/setup/types.rs`. Nothing here holds a key or token.

export type McpSetupMode = 'add' | 'edit';

export type McpSetupStep = 'lookup' | 'address' | 'connect' | 'access' | 'manage';

export type McpCandidateSource = 'local' | 'registry' | 'typed' | 'saved';

export interface McpPublisher {
  kind: 'domain' | 'github';
  name: string;
}

export interface McpSetupInput {
  name: string;
  kind: 'header' | 'env';
  secret: boolean;
  required: boolean;
  description: string;
  prefix: string;
}

export interface McpAddressOption {
  /** `read_only` | `full` */
  id: string;
  url: string;
}

export interface McpSetupCandidate {
  id: string;
  source: McpCandidateSource;
  source_label: string;
  name: string;
  description: string;
  publisher: McpPublisher | null;
  transport: McpTransport;
  url: string;
  command: string;
  args: string[];
  /** The exact text the user allows: the URL, or the shell-quoted command line. */
  target: string;
  options: McpAddressOption[];
  inputs: McpSetupInput[];
  different_publisher: boolean;
}

export type McpAuthNeed = 'none' | 'sign_in' | 'key';

export type McpGrantStatus =
  | { state: 'none' }
  | { state: 'waiting' }
  | { state: 'signed_in' }
  | { state: 'failed'; message: string };

export interface McpToolInfo {
  name: string;
  description: string;
}

export type McpConnectErrorKind =
  | 'unreachable'
  | 'sign_in_required'
  | 'refused'
  | 'command_not_found'
  | 'timed_out'
  | 'not_mcp'
  | 'failed';

export interface McpConnectError {
  kind: McpConnectErrorKind;
  message: string;
}

export type McpSetupTest =
  | { state: 'running' }
  | { state: 'passed'; tools: McpToolInfo[] }
  | { state: 'failed'; error: McpConnectError };

export interface McpSavedServer {
  id: string;
  name: string;
  target: string;
  transport: McpTransport;
  enabled: boolean;
  agents: string[];
  repos: string[];
  auth: 'oauth' | 'key' | 'none';
  added_at: string | null;
}

export interface McpSetup {
  id: string;
  mode: McpSetupMode;
  step: McpSetupStep;
  query: string;
  request_text: string | null;
  candidates: McpSetupCandidate[];
  selected: string | null;
  lookup_error: string | null;
  /** `linear` | `slack` when Roger already has tools for this service. */
  builtin: string | null;
  approved_target: string | null;
  auth: McpAuthNeed | null;
  grant: McpGrantStatus;
  test: McpSetupTest | null;
  suggested_repo: string | null;
  server: McpSavedServer | null;
  sign_in_expired: boolean;
  confirm_remove: boolean;
  created_at: string;
}

export interface CreateMcpSetupRequest {
  query: string;
  mode?: McpSetupMode;
  server_id?: string;
  confirm_remove?: boolean;
}

export interface AgentComponentUpdate {
  name: string;
  installed_version: string | null;
  latest_version: string | null;
  update_available: boolean;
}

export interface AgentUpdateInfo {
  id: string;
  name: string;
  brand: 'claude' | 'gemini' | string;
  attached: boolean;
  installed_version: string | null;
  latest_version: string | null;
  update_available: boolean;
  components: AgentComponentUpdate[];
  error?: string;
}

export interface AgentUpdatesStatusResponse {
  agents: AgentUpdateInfo[];
  checked_at: string;
  cached: boolean;
}

export interface AgentUpdateOutcome {
  id: string;
  name: string;
  brand: 'claude' | 'gemini' | string;
  success: boolean;
  previous_version: string | null;
  new_version: string | null;
  detail: string;
}

export interface UpdateAgentsResponse {
  outcomes: AgentUpdateOutcome[];
  status: AgentUpdatesStatusResponse;
}

export interface PermissionOption {
  option_id: string;
  name: string;
  kind: string;
}

export interface PermissionRequestEvent {
  id: string;
  chat_id: string;
  agent_id: string;
  tool_call_id: string;
  title: string;
  kind: string;
  options: PermissionOption[];
  created_at: string;
}

export interface PermissionResolvedEvent {
  id: string;
  chat_id: string;
  outcome: string;
  option_id: string | null;
}

export interface ApprovalRequestRecord {
  id: string;
  chat_id: string | null;
  source: 'linear' | 'slack';
  action: string;
  summary: string;
  payload: Record<string, any>;
  status: 'pending' | 'approved' | 'rejected' | 'timed_out';
  reason?: string | null;
  created_at: string;
  resolved_at?: string | null;
}

export interface GitDiffFile {
  path: string;
  status: string;
  additions: number;
  deletions: number;
  truncated?: boolean;
}

export interface GitDiffResponse {
  available: boolean;
  repo_root: string | null;
  branch: string | null;
  files: GitDiffFile[];
  raw_diff: string;
  truncated: boolean;
  summary: string;
  error: string | null;
  commits_ahead?: number;
}

export type ChangeGuideScope = 'auto' | 'branch' | 'uncommitted';
export type ReviewTier = 'must_review' | 'skim' | 'low_priority';
export type RiskLevel = 'low' | 'typical' | 'high' | 'very_high';
export type ReversibilityLevel = 'two_way' | 'costly' | 'one_way';
export type FileCategory =
  | 'implementation'
  | 'schema_migration'
  | 'api_contract'
  | 'security_auth'
  | 'infra_config'
  | 'ui'
  | 'test'
  | 'documentation'
  | 'lockfile'
  | 'generated'
  | 'formatting'
  | 'rename'
  | 'asset';

export interface ChangeGuideStats {
  reviewable_additions: number;
  reviewable_deletions: number;
  total_additions: number;
  total_deletions: number;
  must_review_files: number;
  skim_files: number;
  low_priority_files: number;
}

export interface ChangeGuideFile {
  path: string;
  status: string;
  tier: ReviewTier;
  category: FileCategory;
  risk: RiskLevel;
  reversibility: ReversibilityLevel;
  additions: number;
  deletions: number;
  reason: string;
  signals: string[];
  default_collapsed: boolean;
}

export interface ChangeGuideChapter {
  id: string;
  index: number;
  title: string;
  tier: ReviewTier;
  risk: RiskLevel;
  reversibility: ReversibilityLevel;
  narrative: string;
  why_review: string;
  intent_mismatch: string | null;
  files: ChangeGuideFile[];
}

export interface ChangeGuideLowPriority {
  summary: string;
  files: ChangeGuideFile[];
}

export type ReviewLevel = 'low' | 'medium' | 'high' | 'critical';
export type HunkVerdict = 'review' | 'skim' | 'mechanical' | 'unranked';
export type RankingState = 'ranked' | 'pending' | 'failed' | 'rules_only' | 'not_generated';

export interface ReviewHunk {
  key: string;
  path: string;
  old_start: number;
  new_start: number;
  additions: number;
  deletions: number;
  level: ReviewLevel;
  verdict: HunkVerdict;
  area: string;
  reason: string | null;
  /** Set when the hunk is shown because of a rule AI is not allowed to collapse. */
  rule: string | null;
  off_task: string | null;
  patch: string;
}

export interface ReviewStory {
  id: string;
  title: string;
  summary: string;
  level: ReviewLevel;
  hunk_keys: string[];
}

export interface HunkReview {
  state: RankingState;
  error: string | null;
  guide_found: boolean;
  guide_warnings: string[];
  hunks: ReviewHunk[];
  stories: ReviewStory[];
}

export interface ChangeGuideResponse {
  available: boolean;
  error: string | null;
  source: 'deterministic' | 'ai';
  scope: 'branch' | 'uncommitted';
  requested_scope: ChangeGuideScope;
  branch: string | null;
  base_ref: string | null;
  diff_fingerprint: string;
  generated_at: string;
  title: string;
  summary: string;
  overall_risk: RiskLevel;
  overall_reversibility: ReversibilityLevel;
  stats: ChangeGuideStats;
  changed_files: GitDiffFile[];
  chapters: ChangeGuideChapter[];
  low_priority: ChangeGuideLowPriority;
  reviewed_files: string[];
  raw_diff: string;
  truncated: boolean;
  review: HunkReview;
}

export interface BrowserScreenshot {
  id: string;
  chat_id: string | null;
  page_url: string;
  title: string;
  filename: string;
  path: string;
  url: string;
  created_at: string;
}

export interface ExternalIntegrationsStatus {
  linear: { configured: boolean };
  slack: {
    configured: boolean;
    token_kind: SlackTokenKind | null;
    account: SlackAccount | null;
    /** Set when a token is saved but Slack refused it or could not be reached. */
    error: string | null;
  };
  browser: {
    playwright_available: boolean;
    installing?: boolean;
    binary_path?: string;
    last_error?: string;
  };
}

export interface LinearComment {
  id: string;
  author?: string;
  user?: string;
  body: string;
  created_at?: string;
  createdAt?: string;
}

export interface LinearIssue {
  id: string;
  identifier?: string;
  title: string;
  description?: string;
  status?: string;
  state?: string | { name?: string };
  priority?: string | number;
  priority_label?: string;
  assignee?: string | { name?: string } | null;
  team?: string;
  labels?: string[];
  url?: string | null;
  updated_at?: string;
  created_at?: string;
  comments?: LinearComment[];
  status_type?: string;
  status_color?: string;
  relations?: LinearIssueRelation[];
}

export interface LinearIssuesResponse {
  issues: LinearIssue[];
}

export interface LinearIssueDetailResponse {
  issue: LinearIssue;
}

export type StatusRefTone = 'live' | 'warn' | 'done' | 'fail' | 'muted';

/** One answer from `GET /api/orchestrator/status`. */
export interface StatusRefItem {
  ref: string;
  kind: 'thread' | 'linear';
  found: 'live' | 'discarded' | 'unknown' | 'unavailable';
  title: string | null;
  label: string;
  tone: StatusRefTone;
  detail: string | null;
  updated_at: string | null;
  link: string | null;
  issue: LinearIssue | null;
}

/** Enough of the Linear workspace to turn issue keys in text into links. */
export interface LinearWorkspace {
  url_key: string;
  team_keys: string[];
}

/** Workflow state as returned by `GET /api/integrations/linear/assigned`. */
export interface LinearAssignedState {
  name: string;
  /** Linear state category, e.g. `started`, `unstarted`, `triage`, `backlog`. */
  type: string;
  position: number;
  color: string;
}

export interface LinearIssueRef {
  id: string;
  name: string;
}

export interface LinearIssueProject extends LinearIssueRef {
  initiatives: LinearIssueRef[];
}

/** Whose open issues the Linear pane lists. */
export type LinearAssigneeScope = 'me' | 'all';

export interface LinearIssueRelation {
  id: string;
  relation_type: string;
  issue_id: string;
  issue_identifier: string;
  issue_title: string;
  issue_state_name: string;
  issue_state_type: string;
  inverse: boolean;
}

export interface LinearIssueParentRef {
  id: string;
  identifier: string;
  title: string;
  state_name: string;
  state_type: string;
}

export interface LinearAssignedIssue {
  id: string;
  identifier: string;
  title: string;
  url: string;
  updated_at: string;
  /** 0 = none, 1 urgent, 2 high, 3 medium, 4 low. */
  priority: number;
  priority_label: string;
  state: LinearAssignedState;
  team_key: string;
  assignee: LinearIssueRef | null;
  project: LinearIssueProject | null;
  labels?: string[];
  relations?: LinearIssueRelation[];
  parent?: LinearIssueParentRef | null;
  children?: LinearIssueParentRef[];
}

export type TicketReadiness = 'ready' | 'staged' | 'blocked_in_linear' | 'held';

export interface TicketWaveCandidate {
  identifier: string;
  id: string;
  title: string;
  url: string;
  priority: number;
  priority_label: string;
  state_name: string;
  state_type: string;
  team_key: string;
  project_name: string | null;
  target_project_id: string | null;
  target_project_name: string | null;
  wave: number;
  readiness: TicketReadiness;
  unblock_count: number;
  blocked_by_keys: string[];
  blocks_keys: string[];
  related_keys: string[];
  related_cluster_id: string | null;
  cycle_warning: boolean;
  active_thread_ids: string[];
  updated_at: string;
}

export interface TicketWaveResponse {
  configured: boolean;
  autopilot: boolean;
  fetched_at: string | null;
  truncated: boolean;
  candidates: TicketWaveCandidate[];
  error: string | null;
}

export interface TicketBatchSpawnItem {
  identifier: string;
  project_id?: string | null;
  kind?: 'plan' | 'research' | 'run';
  allow_multiple?: boolean;
}

export interface TicketBatchSpawnRequest {
  items: TicketBatchSpawnItem[];
  serialize_related?: boolean;
}

export interface TicketBatchSpawnedTask {
  identifier: string;
  task: OrchTask;
  blocked_by_keys: string[];
  queued_for_compute: boolean;
}

export interface TicketBatchSpawnResponse {
  spawned: TicketBatchSpawnedTask[];
  skipped: { identifier: string; reason: string }[];
}

export interface LinearAssignedIssuesResponse {
  issues: LinearAssignedIssue[];
  truncated: boolean;
}

export type LinearAssignedErrorCode = 'not_configured' | 'auth' | 'rate_limited' | 'upstream';

export type SlackTokenKind = 'user' | 'bot';

export interface SlackAccount {
  user: string;
  team: string;
}

export type SlackConversationKind = 'channel' | 'private_channel' | 'dm' | 'group_dm';

export interface SlackChannel {
  id: string;
  /** Never carries a leading # or @. */
  name: string;
  topic?: string;
  member_count?: number;
  kind: SlackConversationKind;
  /** The other person in a DM. */
  user_id?: string;
}

export interface SlackChannelsResponse {
  channels: SlackChannel[];
}

export interface SlackMessage {
  ts: string;
  channel: string;
  thread_ts?: string | null;
  /** Raw Slack ID; show `author` instead. */
  user?: string;
  author?: string;
  is_app?: boolean;
  text: string;
  reply_count?: number;
  created_at?: string;
}

export type SlackThreadKind = SlackConversationKind | 'unknown';

/** A watched conversation. `*_ts` fields are Slack ts strings, `*_at` are RFC3339. */
export interface SlackThread {
  id: string;
  channel_id: string;
  /** Never carries a leading #. */
  channel_label: string;
  channel_kind: SlackThreadKind;
  thread_ts: string;
  task_id: string | null;
  work_key: string | null;
  subject: string;
  permalink: string | null;
  last_read_ts: string | null;
  last_added_ts: string | null;
  /** Newest message by someone else. */
  last_reply_at: string | null;
  unread_count: number;
  created_at: string;
  updated_at: string;
}

export interface SlackThreadMessage extends SlackMessage {
  is_self: boolean;
  has_files: boolean;
}

export interface ActiveStreamSnapshot {
  chat_id: string;
  content: string;
  thoughts: string[];
  tool_calls: ToolCallRecord[];
  plan: PlanEntry[];
  context_usage?: ContextWindowUsage | null;
  started_at_ms: number;
}

export type ServerWsEvent =
  | { type: 'chat:user_message'; payload: ChatMessage }
  | { type: 'chat:updated'; payload: Chat }
  | { type: 'chat:stream_snapshot'; payload: ActiveStreamSnapshot }
  | { type: 'chat:delta'; payload: { chat_id: string; text: string } }
  | { type: 'chat:thought'; payload: { chat_id: string; text: string } }
  | { type: 'chat:tool_call'; payload: { chat_id: string; tool_call: ToolCallRecord } }
  | { type: 'chat:plan'; payload: { chat_id: string; entries: PlanEntry[] } }
  | { type: 'chat:usage'; payload: { chat_id: string; usage: ContextWindowUsage } }
  | { type: 'chat:diff'; payload: { chat_id: string; diff: GitDiffResponse } }
  | { type: 'chat:done'; payload: { chat_id: string; message: ChatMessage | null } }
  | { type: 'chat:error'; payload: { chat_id: string; error: string } }
  | { type: 'permission:requested'; payload: PermissionRequestEvent }
  | { type: 'permission:resolved'; payload: PermissionResolvedEvent }
  | { type: 'approval:requested'; payload: ApprovalRequestRecord }
  | { type: 'approval:resolved'; payload: ApprovalRequestRecord }
  | { type: 'browser:screenshot'; payload: BrowserScreenshot }
  | {
      type: 'skills:updated';
      payload: { agent_id: string; workspace_dir: string; skills: SkillInfo[] };
    }
  | { type: 'usage:claude_updated'; payload: AntigravityUsageResponse }
  | { type: 'provider_limits:updated'; payload: ProviderLimitsStatus }
  | { type: 'settings:updated'; payload: AppSettings }
  | { type: 'terminal:output'; payload: { id: string; data_b64: string } }
  | { type: 'terminal:exit'; payload: { id: string; exit_code: number | null } }
  | { type: 'repo_index:updated'; payload: ProjectRepoIndex }
  | { type: 'slack_thread:updated'; payload: SlackThread }
  | { type: 'system:compute_updated'; payload: ComputeSnapshot }
  | { type: 'workers:updated'; payload: WorkerNodeView[] }
  | { type: 'orchestrator:event'; payload: OrchestratorEventPayload };

export interface PickedFile {
  name: string;
  mime: string;
  size: number;
  base64: string;
}

export interface PickedFileRef {
  token: string;
  name: string;
  mime: string;
  size: number;
  isImage: boolean;
}

export type MenuCommand =
  | 'new-chat'
  | 'settings'
  | 'search'
  | 'toggle-panel'
  | 'stop-generation'
  | 'setup';

declare global {
  interface Window {
    rogerDesktop?: {
      isElectron: boolean;
      getBackendUrl: () => Promise<string>;
      getAuthToken?: () => Promise<string>;
      openExternal: (url: string) => Promise<void>;
      pickFiles: () => Promise<PickedFile[]>;
      pickFileRefs?: () => Promise<PickedFileRef[]>;
      uploadPickedFile?: (token: string) => Promise<Attachment>;
      pickDirectory: () => Promise<string | null>;
      copyText: (text: string) => Promise<void>;
      onMenuCommand?: (callback: (command: MenuCommand) => void) => () => void;
      onNavCommand?: (callback: (direction: 'back' | 'forward') => void) => () => void;
      onWindowFocusChange?: (callback: (focused: boolean) => void) => () => void;
      saveAttachment?: (opts: {
        url: string;
        filename?: string;
      }) => Promise<{ saved: boolean; path?: string; canceled?: boolean; error?: string }>;
      showItemInFolder?: (filePath: string) => Promise<void>;
      openPath?: (filePath: string) => Promise<{ opened: boolean; error?: string }>;
      copyImageFromUrl?: (url: string) => Promise<{ copied: boolean; error?: string }>;
      getPerfSample?: () => Promise<PerfSample>;
      getDevBackendStatus?: () => Promise<DevBackendStatus>;
      reloadDevBackend?: () => Promise<DevBackendReloadResult>;
      onDevBackendStatus?: (callback: (status: DevBackendStatus) => void) => () => void;
      getDevBackendLog?: () => Promise<string[]>;
      captureDevScreenshot?: (rect?: DevScreenshotRect) => Promise<string | null>;
      getAppUpdateStatus?: () => Promise<AppUpdateStatus>;
      checkForAppUpdate?: () => Promise<AppUpdateStatus>;
      downloadAppUpdate?: () => Promise<AppUpdateStatus>;
      installAppUpdate?: () => Promise<void>;
      onAppUpdateStatus?: (callback: (status: AppUpdateStatus) => void) => () => void;
      platform: string;
    } & ElectronNotificationBridge &
      ElectronQuickEntryBridge;
  }
}

export interface PerfProcessUsage {
  pid: number;
  cpuSeconds: number;
  memoryMb: number;
}

export interface PerfSample {
  atMs: number;
  renderer: PerfProcessUsage | null;
  gpu: PerfProcessUsage | null;
  software: string[];
}

export type AppUpdateState =
  | 'idle'
  | 'checking'
  | 'up-to-date'
  | 'available'
  | 'downloading'
  | 'ready'
  | 'error';

export interface AppUpdateStatus {
  enabled: boolean;
  state: AppUpdateState;
  currentVersion: string;
  latestVersion: string | null;
  /** 0–1 while downloading. */
  progress: number;
  error: string | null;
  releaseUrl: string | null;
  checkedAt: number | null;
}

export type SetupGroup = 'required' | 'optional';

export type SetupInstallAction =
  | { kind: 'auto'; label: string }
  | { kind: 'link'; label: string; url: string };

export interface SetupTool {
  id: string;
  name: string;
  purpose: string;
  group: SetupGroup;
  installed: boolean;
  ready: boolean;
  version: string | null;
  detail: string;
  install: SetupInstallAction | null;
  can_sign_in: boolean;
  installing: boolean;
  last_error: string | null;
}

export type SetupEngineState =
  | 'ready'
  | 'not_installed'
  | 'needs_sign_in'
  | 'needs_runtime'
  | 'error';

export interface SetupEngine {
  /** Agent id used in settings: `claude`, `agy`, or an added agent's id. */
  id: string;
  name: string;
  builtin: boolean;
  state: SetupEngineState;
  detail: string;
  version: string | null;
  /** Id for the setup install / sign-in endpoints; null for added agents. */
  action_tool_id: string | null;
  install: SetupInstallAction | null;
  can_sign_in: boolean;
  installing: boolean;
  last_error: string | null;
  /** Live models; empty unless ready. */
  models: ProviderModelOption[];
  default_model: string;
  orchestrator_model: string | null;
}

export interface SetupStatus {
  /** Git is ready and at least one engine is. */
  ready: boolean;
  homebrew: boolean;
  tools: SetupTool[];
  engines: SetupEngine[];
}

export type DevBackendState = 'clean' | 'stale' | 'building' | 'reloading' | 'error';

export interface DevBackendStatus {
  enabled: boolean;
  state: DevBackendState;
  changedFiles: string[];
  error: string | null;
  lastReloadedAt: number | null;
}

export interface DevBackendReloadResult {
  ok: boolean;
  error?: string;
  resumedThreads?: number;
  status: DevBackendStatus;
}

export type DevErrorSource =
  | 'js'
  | 'promise'
  | 'api'
  | 'media'
  | 'mermaid'
  | 'toast'
  | 'alert'
  | 'backend_crash'
  | 'window_crash';

export interface DevScreenshotRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface DevErrorApiCall {
  method: string;
  path: string;
  status: number | null;
  duration_ms: number;
}

export interface DevErrorConsoleLine {
  level: 'error' | 'warn';
  message: string;
}

export interface DevErrorReport {
  source: DevErrorSource;
  message: string;
  stack: string | null;
  component: string | null;
  view: string | null;
  url: string | null;
  status: number | null;
  task_id: string | null;
  artifact_id: string | null;
  artifact_kind: string | null;
  artifact_path: string | null;
  displayed_as: string[];
  api_calls: DevErrorApiCall[];
  console: DevErrorConsoleLine[];
  backend_log: string[];
  backend_stale: boolean;
  screenshot_png_base64: string | null;
}

export interface DevErrorReportResponse {
  outcome:
    | 'started'
    | 'repeat'
    | 'cooldown'
    | 'muted'
    | 'gave_up'
    | 'limited'
    | 'disabled'
    | 'ignored'
    | 'no_project';
  signature: string;
  occurrences: number;
  task_id: string | null;
}

export interface OsNotificationPayload {
  title: string;
  body: string;
  chatId?: string | null;
}

export interface OsNotificationResult {
  shown: boolean;
  reason?: string;
}

export interface ElectronNotificationBridge {
  notify?: (
    titleOrOpts: string | OsNotificationPayload,
    body?: string,
    chatId?: string | null
  ) => Promise<OsNotificationResult>;
  onNotificationOpenChat?: (callback: (payload: { chatId: string }) => void) => () => void;
}

export interface QuickEntryConfig {
  enabled: boolean;
  shortcut: string;
}

/** What the main process reports back: config plus whether the global shortcut registered. */
export interface QuickEntryStatus extends QuickEntryConfig {
  registered: boolean;
  error: string | null;
  platform: string;
}

export interface QuickEntrySubmitPayload {
  text: string;
}

export interface ElectronQuickEntryBridge {
  getQuickEntryConfig?: () => Promise<QuickEntryStatus>;
  setQuickEntryConfig?: (cfg: Partial<QuickEntryConfig>) => Promise<QuickEntryStatus>;
  toggleQuickEntry?: () => Promise<boolean>;
  submitQuickEntry?: (payload: QuickEntrySubmitPayload) => Promise<boolean>;
  closeQuickEntry?: () => Promise<boolean>;
  onQuickEntrySubmit?: (callback: (payload: QuickEntrySubmitPayload) => void) => () => void;
  onQuickEntryShown?: (callback: () => void) => () => void;
}

/** #16 */
export type ApprovalScope = 'session' | 'always';
export type PermissionOptionTier = 'once' | 'session' | 'always' | 'deny';

export interface SavedApprovalRule {
  id: string;
  projectId: string;
  projectName: string;
  toolKey: string;
  label: string;
  scope: ApprovalScope;
  createdAt: string;
}

export type FileViewerKind =
  | 'markdown'
  | 'code'
  | 'text'
  | 'json'
  | 'csv'
  | 'image'
  | 'svg'
  | 'html'
  | 'pdf'
  | 'video'
  | 'audio'
  | 'font'
  | 'binary';

export interface FileViewerContent {
  path: string;
  resolved_path: string;
  display_path: string;
  name: string;
  extension: string | null;
  mime: string;
  viewer_kind: FileViewerKind;
  content: string | null;
  raw_url: string;
  modified_at: string | null;
  byte_size: number;
  line_count: number;
  content_hash: string | null;
  is_markdown: boolean;
  supports_comments: boolean;
  truncated: boolean;
  outside_workspace: boolean;
}

export interface TerminalSessionInfo {
  id: string;
  chat_id: string | null;
  cwd: string;
  command: string | null;
  status: 'running' | 'exited' | string;
  exit_code: number | null;
  created_at: string;
}

export interface TerminalBufferResponse {
  id: string;
  data_b64: string;
  status: 'running' | 'exited' | string;
  exit_code: number | null;
}

export interface OrchArtifactContentResponse {
  path: string;
  display_path: string;
  content: string | null;
  truncated?: boolean;
  disk_path?: string | null;
}

export interface RunArtifactTerminalResponse {
  session: TerminalSessionInfo;
  cwd_source: 'helium' | 'workspace' | 'explicit' | 'home' | string;
  interpreter: string;
  script_name: string;
}

export type WorkerNodeStatus = 'online' | 'degraded' | 'draining' | 'offline';

export interface WorkerAgentCapability {
  id: string;
  available: boolean;
  version?: string | null;
  logged_in: boolean;
  problem?: AgentProblem | null;
}

export interface AgentProblem {
  kind: 'not_installed' | 'node_missing' | 'failed_to_run' | 'signed_out' | 'unknown';
  detail: string;
}

export interface WorkerCapabilities {
  agents: WorkerAgentCapability[];
  max_concurrent_tasks: number;
  max_heavy_commands: number;
  cached_project_ids: string[];
  supports_browser_capture: boolean;
  worker_version?: string | null;
  hostname?: string | null;
  os?: string | null;
  arch?: string | null;
}

export interface WorkerTelemetry {
  cpu_pct: number;
  gpu_pct?: number | null;
  ram_pct: number;
  ram_total_gb: number;
  cpu_cores: number;
  throttled_metrics: string[];
  active_slots: number;
  max_slots: number;
  active_task_ids: string[];
}

export interface WorkerNodeView {
  id: string;
  name: string;
  tailscale_url: string;
  enabled: boolean;
  auto_sync_configs: boolean;
  routing_priority: number;
  max_slots_override?: number | null;
  status: WorkerNodeStatus;
  capabilities: WorkerCapabilities;
  telemetry: WorkerTelemetry;
  synced_config_hash?: string | null;
  synced_config_at?: string | null;
  hub_config_hash?: string | null;
  config_in_sync: boolean;
  last_seen_at?: string | null;
  last_error?: string | null;
  created_at: string;
  updated_at: string;
}

export interface WorkerConfigSyncResult {
  config_hash: string;
  synced_at: string;
  mcp_server_count: number;
  secret_count: number;
  agent_count: number;
}

export interface PairWorkerRequest {
  name: string;
  tailscale_url: string;
  pairing_token: string;
  auto_sync_configs?: boolean;
  routing_priority?: number;
  max_slots_override?: number | null;
}

export interface UpdateWorkerRequest {
  name?: string;
  enabled?: boolean;
  auto_sync_configs?: boolean;
  routing_priority?: number;
  max_slots_override?: number | null;
  pairing_token?: string;
}

export interface SyncWorkerConfigResponse {
  node: WorkerNodeView;
  result: WorkerConfigSyncResult;
}

export interface SyncAllWorkersResponse {
  results: Array<{
    node_id: string;
    ok: boolean;
    result?: WorkerConfigSyncResult;
    error?: string;
  }>;
  workers: WorkerNodeView[];
}

export type SettingsTab =
  | 'general'
  | 'shortcuts'
  | 'approvals'
  | 'agents'
  | 'mcp'
  | 'providers'
  | 'workers'
  | 'integrations';
