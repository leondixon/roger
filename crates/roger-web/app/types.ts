export type OrchTaskStatus =
  | "queued"
  | "running"
  | "paused"
  | "needs_decision"
  | "needs_approval"
  | "testing"
  | "ready_to_ship"
  | "shipping"
  | "completed"
  | "failed"
  | "cancelled";

export function statusLabel(status: OrchTaskStatus): string {
  switch (status) {
    case "queued":
      return "Queued";
    case "running":
      return "Running";
    case "paused":
      return "Paused";
    case "needs_decision":
      return "Needs decision";
    case "needs_approval":
      return "Needs approval";
    case "testing":
      return "Testing";
    case "ready_to_ship":
      return "Ready to ship";
    case "shipping":
      return "Shipping";
    case "completed":
      return "Completed";
    case "failed":
      return "Failed";
    case "cancelled":
      return "Cancelled";
  }
}

export function isActiveStatus(status: OrchTaskStatus): boolean {
  return (
    status === "queued" ||
    status === "running" ||
    status === "testing" ||
    status === "shipping"
  );
}

export function isLiveStatus(status: OrchTaskStatus): boolean {
  return status === "running" || status === "testing" || status === "shipping";
}

export function needsAttentionStatus(status: OrchTaskStatus): boolean {
  return (
    status === "needs_decision" ||
    status === "needs_approval" ||
    status === "ready_to_ship" ||
    status === "failed"
  );
}

export interface ToolCallRecord {
  id: string;
  title?: string;
  kind?: string;
  status?: string;
}

export interface OrchTask {
  id: string;
  title: string;
  goal?: string;
  status: OrchTaskStatus;
  work_key?: string | null;
  latest_summary?: string;
  current_activity?: string | null;
  merged_at?: string | null;
}

export interface TasksResponse {
  tasks: OrchTask[];
}

export interface OrchTaskMessage {
  id: string;
  task_id?: string;
  role: string;
  content: string;
  tool_calls?: ToolCallRecord[];
  created_at?: string;
}

export interface OrchDecisionOption {
  id: string;
  label: string;
  description?: string | null;
  recommended?: boolean;
}

export interface OrchDecisionQuestion {
  id: string;
  prompt: string;
  section_heading?: string | null;
  options: OrchDecisionOption[];
}

export interface OrchDecision {
  id: string;
  task_id: string;
  kind?: string;
  title?: string;
  question?: string;
  summary?: string;
  options?: OrchDecisionOption[];
  questions?: OrchDecisionQuestion[];
  status: string;
}

export interface OrchArtifact {
  id: string;
  task_id: string;
  decision_id?: string | null;
  kind: string;
  title?: string;
  content?: string | null;
}

export interface TaskDetailResponse {
  task: OrchTask;
  messages: OrchTaskMessage[];
  decisions: OrchDecision[];
  artifacts: OrchArtifact[];
}

export interface ResolveDecisionBody {
  answer?: string;
  option_id?: string;
  action?: "approve" | "revise";
  resume?: boolean;
}

export interface PermissionOption {
  option_id: string;
  name: string;
  kind: string;
}

export interface PermissionRequestEvent {
  id: string;
  chat_id?: string;
  title?: string;
  kind?: string;
  options?: PermissionOption[];
}

export interface PermissionDecisionReq {
  outcome: "selected" | "cancelled";
  option_id: string | null;
}

export type OrchEvent =
  | { kind: "task_created"; task: OrchTask }
  | { kind: "task_updated"; task: OrchTask }
  | { kind: "task_progress"; task_id: string; activity: string }
  | { kind: "task_deleted"; task_id: string }
  | { kind: "task_turn_finished"; task_id: string }
  | { kind: "task_completed"; task_id: string }
  | { kind: "task_failed"; task_id: string }
  | { kind: "task_cancelled"; task_id: string }
  | { kind: "decision_requested"; decision: OrchDecision }
  | { kind: "decision_updated"; decision: OrchDecision }
  | { kind: "decision_resolved"; decision: OrchDecision }
  | { kind: "permission_requested" }
  | { kind: "permission_resolved" }
  | { kind: string };

export type ServerEvent =
  | { type: "orchestrator:event"; payload: OrchEvent }
  | { type: "permission:requested"; payload: PermissionRequestEvent }
  | { type: "permission:resolved"; payload: unknown }
  | { type: string; payload?: unknown };
