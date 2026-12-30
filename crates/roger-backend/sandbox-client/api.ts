import type {
  ActiveStreamSnapshot,
  AgentStatusView,
  AgentUpdatesStatusResponse,
  AntigravityUsageResponse,
  AppSettings,
  ApprovalRequestRecord,
  AttachedContextItem,
  Attachment,
  Chat,
  ChatMessage,
  ComputeSnapshot,
  ContextWindowUsage,
  CreateOrchAnnotationInput,
  CreateOrchRoutingFeedbackRequest,
  CreateOrchRoutingFeedbackResponse,
  DiscoveredMcpServer,
  ImportMcpServersResponse,
  McpServerConfig,
  McpSignInSnapshot,
  McpSavedServer,
  McpSetup,
  CreateMcpSetupRequest,
  UpsertMcpServerRequest,
  ExternalIntegrationsStatus,
  FileViewerContent,
  ChangeGuideResponse,
  GitDiffResponse,
  IntegrationCheck,
  IntegrationsModelsResponse,
  IntegrationsStatusResponse,
  LinearAssignedIssuesResponse,
  LinearAssigneeScope,
  LinearIssueDetailResponse,
  LinearIssuesResponse,
  LinearWorkspace,
  PermissionRequestEvent,
  PlanEntry,
  Project,
  ProjectRepoIndex,
  ProviderLimitsStatus,
  RoutingSlot,
  OrchLiveTaskTelemetry,
  SetupStatus,
  SkillsResponse,
  SlackChannelsResponse,
  StatusRefItem,
  DevErrorReport,
  DevErrorReportResponse,
  TerminalBufferResponse,
  TicketBatchSpawnRequest,
  TicketBatchSpawnResponse,
  TicketWaveResponse,
  ToolCallRecord,
  UpdateAgentsResponse,
  UpdateOrchAnnotationInput,
  UpdateOrchArtifactInput,
  UpdateOrchArtifactResponse,
  UpsertAgentRequest,
  MergeBlockerInfo,
  MergeOrchestratorTaskRequest,
  SummarizeOrchPlanChangesInput,
  AcceptOrchestratorTaskRequest,
  OrchActivitySummary,
  OrchArtifact,
  OrchArtifactAnnotation,
  OrchArtifactContentResponse,
  OrchArtifactRevision,
  OrchArtifactSideChat,
  OrchArtifactSideChatAnchorKind,
  OrchArtifactSideChatEdit,
  OrchArtifactSideChatMessage,
  OrchAutonomyMode,
  OrchDecision,
  OrchDecisionChatMessage,
  OrchLoopConfig,
  OrchPlanChangeSummary,
  OrchPlanQuote,
  OrchPlanReply,
  OrchPlanSideChat,
  OrchPlanSideChatEdit,
  OrchResultsContinueMode,
  OrchRoutingFeedback,
  OrchSideChatQuote,
  OrchStandaloneChat,
  OrchStandaloneChatMessage,
  OrchStandaloneChatStatus,
  OrchTask,
  OrchTaskAcceptResponse,
  OrchTaskDetailResponse,
  OrchTaskMergeResponse,
  OrchestratorResetResponse,
  OrchestratorSnapshotResponse,
  RunArtifactTerminalResponse,
  RunCommandSpec,
  Sandbox,
  SandboxListResponse,
  SetTaskAutonomyResponse,
  SetTaskLoopResponse,
  StartTaskTestRunRequest,
  StartTaskTestRunResponse,
  StopTaskLoopResponse,
  TaskRunTargetsResponse,
  TaskTestRun,
  WorkspaceTrust,
  SlackThread,
  SlackThreadMessage,
  WorkerNodeView,
  PairWorkerRequest,
  UpdateWorkerRequest,
  SyncWorkerConfigResponse,
  SyncAllWorkersResponse,
  SwitchTaskModelRequest,
  SwitchTaskModelResponse
} from './types';

let baseUrl = 'http://127.0.0.1:47821';
let authToken = '';

export async function initApiBase(): Promise<string> {
  if (window.rogerDesktop?.getBackendUrl) {
    baseUrl = await window.rogerDesktop.getBackendUrl();
  } else if ((import.meta as any).env?.DEV && !window.rogerDesktop) {
    const workbench = (
      window as unknown as {
        __ROGER_WORKBENCH__?: { baseUrl?: string; token?: string };
      }
    ).__ROGER_WORKBENCH__;
    if (workbench?.baseUrl) {
      baseUrl = workbench.baseUrl;
    }
    if (workbench?.token) {
      authToken = workbench.token;
    }
    const rawPort = new URLSearchParams(window.location.search).get('backendPort');
    if (rawPort && /^\d{4,5}$/.test(rawPort)) {
      const port = Number(rawPort);
      if (port >= 1024 && port <= 65535) {
        baseUrl = `http://127.0.0.1:${port}`;
      }
    }
    const rawToken = new URLSearchParams(window.location.search).get('token');
    if (rawToken) {
      authToken = rawToken;
    }
  }
  if (window.rogerDesktop?.getAuthToken) {
    try {
      authToken = (await window.rogerDesktop.getAuthToken()) || '';
    } catch {
      authToken = '';
    }
  }
  return baseUrl;
}

// The mock client is told where to connect, and `initApiBase` must stay out of its bundle:
// its `import.meta` is a syntax error in a classic script.
export function setApiConnection(url: string, token: string): void {
  baseUrl = url;
  authToken = token;
}

export function getApiBase(): string {
  return baseUrl;
}

export function getAuthToken(): string {
  return authToken;
}

export function getWsUrl(): string {
  const wsBase = baseUrl.replace(/^http:\/\//i, 'ws://').replace(/^https:\/\//i, 'wss://');
  const url = `${wsBase}/api/ws`;
  if (!authToken) return url;
  return `${url}?token=${encodeURIComponent(authToken)}`;
}

export function resolveAttachmentUrl(url: string): string {
  if (url.startsWith('data:')) return url;
  const isAbsoluteHttp = url.startsWith('http://') || url.startsWith('https://');
  const full = isAbsoluteHttp ? url : `${baseUrl}${url}`;
  if (!authToken) return full;
  if (isAbsoluteHttp && !full.startsWith(`${baseUrl}/`) && full !== baseUrl) {
    return full;
  }
  if (/[?&]token=/.test(full)) return full;
  const sep = full.includes('?') ? '&' : '?';
  return `${full}${sep}token=${encodeURIComponent(authToken)}`;
}

export function resolveHtmlPreviewUrl(rawUrl: string, version?: string): string {
  const sep = rawUrl.includes('?') ? '&' : '?';
  let target = `${rawUrl}${sep}preview=1`;
  if (version) {
    target += `&_cb=${encodeURIComponent(version)}`;
  }
  return resolveAttachmentUrl(target);
}

/**
 * Derive a single-artifact HMAC-SHA256 preview token matching the backend's
 * `compute_artifact_preview_token` so mockup iframe `src` URLs never expose the
 * master backend auth token in `window.location.search`.
 */
export async function computeArtifactPreviewToken(
  token: string,
  artifactId: string
): Promise<string> {
  const enc = new TextEncoder();
  const key = await crypto.subtle.importKey(
    'raw',
    enc.encode(token),
    { name: 'HMAC', hash: 'SHA-256' },
    false,
    ['sign']
  );
  const sig = await crypto.subtle.sign(
    'HMAC',
    key,
    enc.encode(`orchestrator-artifact-preview:${artifactId}`)
  );
  return Array.from(new Uint8Array(sig), (b) => b.toString(16).padStart(2, '0')).join('');
}

export interface OrchestratorPreviewUrlOptions {
  variant?: string | null;
  nonce?: string | null;
  version?: number | null;
  mode?: 'interact' | 'annotate';
  /** Sandbox backend the preview should connect to. */
  sandbox?: string | null;
}

export async function resolveOrchestratorArtifactPreviewUrl(
  artifactId: string,
  opts?: OrchestratorPreviewUrlOptions
): Promise<string> {
  const path = `${baseUrl}/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/preview`;
  const params = new URLSearchParams();
  if (authToken) {
    const pt = await computeArtifactPreviewToken(authToken, artifactId);
    params.set('pt', pt);
  }
  if (opts?.variant) params.set('variant', opts.variant);
  if (opts?.nonce) params.set('nonce', opts.nonce);
  if (opts?.mode) params.set('mode', opts.mode);
  if (typeof opts?.version === 'number') params.set('v', String(opts.version));
  if (opts?.sandbox) params.set('sandbox', opts.sandbox);
  const qs = params.toString();
  return qs ? `${path}?${qs}` : path;
}

function buildHeaders(extra?: HeadersInit): Record<string, string> {
  const headers: Record<string, string> = {
    'Content-Type': 'application/json'
  };
  if (authToken) {
    headers['Authorization'] = `Bearer ${authToken}`;
  }
  if (extra) {
    if (extra instanceof Headers) {
      extra.forEach((v, k) => {
        headers[k] = v;
      });
    } else if (Array.isArray(extra)) {
      for (const [k, v] of extra) headers[k] = v;
    } else {
      Object.assign(headers, extra);
    }
  }
  return headers;
}

export class ApiError extends Error {
  readonly status: number;
  readonly data: Record<string, unknown> | null;

  constructor(message: string, status: number, data: Record<string, unknown> | null = null) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.data = data;
  }
}

export function extractMergeBlocker(err: unknown): MergeBlockerInfo | null {
  if (
    err instanceof ApiError &&
    err.data &&
    typeof err.data.blocker === 'object' &&
    err.data.blocker !== null
  ) {
    const raw = err.data.blocker as Partial<MergeBlockerInfo>;
    if (typeof raw.code === 'string' && typeof raw.summary === 'string') {
      return raw as MergeBlockerInfo;
    }
  }
  return null;
}

export interface ApiCall {
  method: string;
  path: string;
  status: number | null;
  durationMs: number;
  message: string | null;
}

let apiObserver: ((call: ApiCall) => void) | null = null;
const apiListeners = new Set<(call: ApiCall) => void>();

export function observeApiCalls(observer: ((call: ApiCall) => void) | null): void {
  apiObserver = observer;
}

export function addApiCallListener(listener: (call: ApiCall) => void): () => void {
  apiListeners.add(listener);
  return () => {
    apiListeners.delete(listener);
  };
}

/** `done` is separate so the observer gets the error message parsed from the response body. */
export async function observedFetch(
  path: string,
  init: RequestInit
): Promise<{ res: Response; done: (message?: string) => void }> {
  const startedAt = performance.now();
  const notify = (status: number | null, message: string | null) => {
    const call: ApiCall = {
      method: init.method ?? 'GET',
      path,
      status,
      durationMs: Math.round(performance.now() - startedAt),
      message
    };
    apiObserver?.(call);
    for (const listener of apiListeners) {
      try {
        listener(call);
      } catch {
        // why: isolate dev/workbench observers from app requests
      }
    }
  };
  try {
    const res = await fetch(`${baseUrl}${path}`, init);
    return { res, done: (message) => notify(res.status, message ?? null) };
  } catch (e) {
    notify(null, e instanceof Error ? e.message : String(e));
    throw e;
  }
}

export async function sendDevErrorReport(report: DevErrorReport): Promise<DevErrorReportResponse> {
  const res = await fetch(`${baseUrl}/api/dev/error-reports`, {
    method: 'POST',
    headers: buildHeaders(),
    body: JSON.stringify(report)
  });
  if (!res.ok) throw new Error(`Error report rejected: ${res.status}`);
  return res.json() as Promise<DevErrorReportResponse>;
}

async function req<T>(path: string, init?: RequestInit): Promise<T> {
  const { res, done } = await observedFetch(path, {
    ...init,
    headers: buildHeaders(init?.headers)
  });
  if (!res.ok) {
    let msg = `${res.status} ${res.statusText}`;
    let data: Record<string, unknown> | null = null;
    try {
      const body = await res.json();
      if (body && typeof body === 'object') {
        data = body as Record<string, unknown>;
        if (typeof body.error === 'string' && body.error.trim()) {
          msg = body.error;
        }
      }
    } catch {
      // ignore non-JSON error body
    }
    done(msg);
    throw new ApiError(msg, res.status, data);
  }
  done();
  if (res.status === 204) return undefined as T;
  return res.json() as Promise<T>;
}

function mcpSetupPost<T>(id: string, action: string, body?: unknown): Promise<T> {
  return req<T>(`/api/mcp/setups/${encodeURIComponent(id)}/${action}`, {
    method: 'POST',
    body: body === undefined ? undefined : JSON.stringify(body)
  });
}

export interface ChatStreamHandlers<TUser = ChatMessage, TDone = ChatMessage | null> {
  onUserMessage?: (msg: TUser) => void;
  onChatUpdated?: (chat: Chat) => void;
  onDelta?: (text: string) => void;
  onThought?: (text: string) => void;
  onToolCall?: (toolCall: ToolCallRecord) => void;
  onPlan?: (entries: PlanEntry[]) => void;
  onUsage?: (usage: ContextWindowUsage) => void;
  onDone?: (msg: TDone) => void;
  onError?: (err: string) => void;
}

export interface DecisionChatStreamHandlers {
  onUserMessage?: (msg: OrchDecisionChatMessage) => void;
  onDelta?: (text: string) => void;
  onThought?: (text: string) => void;
  onToolCall?: (toolCall: ToolCallRecord) => void;
  onDone?: (msg: OrchDecisionChatMessage | null) => void;
  onError?: (err: string) => void;
}

export interface PlanSideChatStreamHandlers {
  onUserMessage?: (msg: OrchDecisionChatMessage) => void;
  onDelta?: (text: string) => void;
  onThought?: (text: string) => void;
  onToolCall?: (toolCall: ToolCallRecord) => void;
  onLiveEdit?: (edit: OrchPlanSideChatEdit, sideChat: OrchPlanSideChat) => void;
  onDone?: (msg: OrchDecisionChatMessage | null, sideChat: OrchPlanSideChat | null) => void;
  onError?: (err: string) => void;
}

export interface ArtifactSideChatStreamHandlers {
  onUserMessage?: (message: OrchArtifactSideChatMessage) => void;
  onDelta?: (text: string) => void;
  onThought?: (text: string) => void;
  onToolCall?: (toolCall: ToolCallRecord) => void;
  onLiveEdit?: (edit: OrchArtifactSideChatEdit, sideChat: OrchArtifactSideChat) => void;
  onDone?: (message: OrchArtifactSideChatMessage, sideChat: OrchArtifactSideChat) => void;
  onError?: (message: string) => void;
}

export interface StandaloneChatSeedMessage {
  role: 'user' | 'assistant';
  content: string;
  attachments?: Attachment[];
  artifact_ids?: string[];
}

export interface CreateStandaloneChatBody {
  title?: string | null;
  project_id?: string | null;
  model_override?: string | null;
  context_items?: AttachedContextItem[];
  seed_messages?: StandaloneChatSeedMessage[];
}

export interface StandaloneChatStreamHandlers {
  onUserMessage?: (message: OrchStandaloneChatMessage) => void;
  onDelta?: (text: string) => void;
  onThought?: (text: string) => void;
  onToolCall?: (toolCall: ToolCallRecord) => void;
  onDone?: (payload: {
    message: OrchStandaloneChatMessage;
    side_chat: OrchStandaloneChat;
  }) => void;
  onError?: (error: string) => void;
}

async function readSseStream<TUser = ChatMessage, TDone = ChatMessage | null>(
  url: string,
  body: unknown,
  handlers: ChatStreamHandlers<TUser, TDone>,
  signal?: AbortSignal
): Promise<void> {
  const { res, done: noteCall } = await observedFetch(url.slice(baseUrl.length), {
    method: 'POST',
    headers: buildHeaders({ Accept: 'text/event-stream' }),
    body: JSON.stringify(body),
    signal
  });

  if (!res.ok) {
    let msg = `${res.status} ${res.statusText}`;
    try {
      const data = await res.json();
      if (data?.error) msg = data.error;
    } catch {
      // ignore
    }
    noteCall(msg);
    throw new Error(msg);
  }
  noteCall();

  const reader = res.body?.getReader();
  if (!reader) throw new Error('No response body');

  const decoder = new TextDecoder();
  let buffer = '';

  const dispatchEvent = (rawBlock: string) => {
    const lines = rawBlock.split(/\r?\n/);
    let eventName = 'message';
    const dataLines: string[] = [];
    for (const line of lines) {
      if (line.startsWith('event:')) {
        eventName = line.slice(6).trim();
      } else if (line.startsWith('data:')) {
        dataLines.push(line.slice(5).trimStart());
      }
    }
    if (dataLines.length === 0) return;
    const rawData = dataLines.join('\n');
    try {
      const parsed = JSON.parse(rawData);
      if (eventName === 'user_message') {
        handlers.onUserMessage?.(parsed as TUser);
      } else if (eventName === 'chat_updated') {
        handlers.onChatUpdated?.(parsed as Chat);
      } else if (eventName === 'delta') {
        if (typeof parsed?.text === 'string') {
          handlers.onDelta?.(parsed.text);
        }
      } else if (eventName === 'thought') {
        if (typeof parsed?.text === 'string') {
          handlers.onThought?.(parsed.text);
        }
      } else if (eventName === 'tool_call') {
        if (parsed && typeof parsed === 'object') {
          handlers.onToolCall?.(parsed as ToolCallRecord);
        }
      } else if (eventName === 'plan') {
        if (Array.isArray(parsed?.entries)) {
          handlers.onPlan?.(parsed.entries as PlanEntry[]);
        }
      } else if (eventName === 'usage') {
        if (parsed && typeof parsed === 'object' && typeof parsed.size === 'number') {
          handlers.onUsage?.(parsed as ContextWindowUsage);
        }
      } else if (eventName === 'done') {
        handlers.onDone?.(parsed as TDone);
      } else if (eventName === 'error') {
        handlers.onError?.(parsed?.error || 'Stream error');
      }
    } catch {
      // ignore malformed SSE JSON
    }
  };

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    let idx: number;
    while ((idx = buffer.indexOf('\n\n')) !== -1) {
      const block = buffer.slice(0, idx);
      buffer = buffer.slice(idx + 2);
      if (block.trim()) dispatchEvent(block);
    }
  }
  if (buffer.trim()) {
    dispatchEvent(buffer);
  }
}

export const api = {
  // Chats
  listActiveStreams: () => req<ActiveStreamSnapshot[]>('/api/streams'),
  readChatFile: (chatId: string, path: string) =>
    req<FileViewerContent>(
      `/api/chats/${chatId}/files/read?path=${encodeURIComponent(path)}`
    ),
  getChatFileRawUrl: (chatId: string, path: string, download = false, from?: string) => {
    const base = `/api/chats/${encodeURIComponent(chatId)}/files/raw?path=${encodeURIComponent(path)}${
      download ? '&download=1' : ''
    }${from ? `&from=${encodeURIComponent(from)}` : ''}`;
    return resolveAttachmentUrl(base);
  },

  // Messages
  listMessages: (chatId: string) => req<ChatMessage[]>(`/api/chats/${chatId}/messages`),
  stopChat: (chatId: string) =>
    req<{ stopped: boolean }>(`/api/chats/${chatId}/stop`, { method: 'POST' }),

  streamMessage: (
    chatId: string,
    body: {
      content: string;
      model?: string;
      agent_id?: string;
      attachments?: Attachment[];
      context_items?: AttachedContextItem[];
      requested_node_id?: string | null;
    },
    handlers: ChatStreamHandlers,
    signal?: AbortSignal
  ) => readSseStream(`${baseUrl}/api/chats/${chatId}/messages/stream`, body, handlers, signal),

  // Agents Registry
  listAgents: () => req<AgentStatusView[]>('/api/agents'),
  getAgentUpdates: (refresh = false) =>
    req<AgentUpdatesStatusResponse>(`/api/agents/updates?refresh=${refresh ? 'true' : 'false'}`),
  updateAgents: (agentIds?: string[]) =>
    req<UpdateAgentsResponse>('/api/agents/updates', {
      method: 'POST',
      body: JSON.stringify(agentIds && agentIds.length > 0 ? { agent_ids: agentIds } : {})
    }),
  createAgent: (body: UpsertAgentRequest) =>
    req<AgentStatusView>('/api/agents', { method: 'POST', body: JSON.stringify(body) }),
  updateAgent: (id: string, body: UpsertAgentRequest) =>
    req<AgentStatusView>(`/api/agents/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body)
    }),
  deleteAgent: (id: string) =>
    req<{ deleted: boolean }>(`/api/agents/${encodeURIComponent(id)}`, {
      method: 'DELETE'
    }),

  // MCP setup cards
  listMcpSetups: () => req<McpSetup[]>('/api/mcp/setups'),
  createMcpSetup: (body: CreateMcpSetupRequest) =>
    req<McpSetup>('/api/mcp/setups', { method: 'POST', body: JSON.stringify(body) }),
  selectMcpSetupCandidate: (id: string, body: { candidate_id: string; option_id?: string }) =>
    mcpSetupPost<McpSetup>(id, 'select', body),
  setMcpSetupCustom: (id: string, body: { url: string } | { command_line: string }) =>
    mcpSetupPost<McpSetup>(id, 'custom', body),
  approveMcpSetup: (id: string, target: string) => mcpSetupPost<McpSetup>(id, 'approve', { target }),
  connectMcpSetupOAuth: (id: string) =>
    mcpSetupPost<{ auth_url: string; setup: McpSetup }>(id, 'connect/oauth'),
  connectMcpSetupValues: (id: string, values: Record<string, string>) =>
    mcpSetupPost<McpSetup>(id, 'connect/values', { values }),
  testMcpSetup: (id: string) => mcpSetupPost<McpSetup>(id, 'test'),
  finishMcpSetup: (id: string, body: { agents: string[]; repos: string[]; allow_failed?: boolean }) =>
    mcpSetupPost<McpSavedServer>(id, 'finish', body),
  backMcpSetup: (id: string, step: 'address' | 'connect') => mcpSetupPost<McpSetup>(id, 'back', { step }),
  setMcpSetupAccess: (id: string, body: { agents: string[]; repos: string[] }) =>
    mcpSetupPost<McpSetup>(id, 'access', body),
  signOutMcpSetup: (id: string) => mcpSetupPost<McpSetup>(id, 'sign-out'),
  removeMcpSetup: (id: string) => mcpSetupPost<{ removed: boolean }>(id, 'remove'),
  dismissMcpSetup: (id: string) => mcpSetupPost<{ dismissed: boolean }>(id, 'dismiss'),

  // MCP Servers Registry
  listMcpServers: () => req<McpServerConfig[]>('/api/mcp'),
  createMcpServer: (body: UpsertMcpServerRequest) =>
    req<McpServerConfig>('/api/mcp', { method: 'POST', body: JSON.stringify(body) }),
  updateMcpServer: (id: string, body: Partial<UpsertMcpServerRequest>) =>
    req<McpServerConfig>(`/api/mcp/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body)
    }),
  deleteMcpServer: (id: string) =>
    req<{ deleted: boolean }>(`/api/mcp/${encodeURIComponent(id)}`, {
      method: 'DELETE'
    }),
  importMcpServers: (payload: unknown) =>
    req<ImportMcpServersResponse>('/api/mcp/import', {
      method: 'POST',
      body: JSON.stringify(payload)
    }),
  discoverMcpServers: () => req<DiscoveredMcpServer[]>('/api/mcp/discover'),
  checkWorkspaceTrust: (target: { chatId: string | null; projectId: string | null }) => {
    const params = new URLSearchParams();
    if (target.chatId) params.set('chat_id', target.chatId);
    if (target.projectId) params.set('project_id', target.projectId);
    return req<WorkspaceTrust>(`/api/workspace-trust/check?${params}`);
  },
  getMcpSignIns: () => req<McpSignInSnapshot>('/api/mcp/sign-in'),
  checkMcpSignIns: (body: { chat_id?: string | null; project_id?: string | null }) =>
    req<McpSignInSnapshot>('/api/mcp/sign-in/check', { method: 'POST', body: JSON.stringify(body) }),
  startMcpSignIn: (server: string) =>
    req<{ url: string }>('/api/mcp/sign-in/start', { method: 'POST', body: JSON.stringify({ server }) }),
  skipMcpSignIn: (server: string) =>
    req<McpSignInSnapshot>('/api/mcp/sign-in/skip', { method: 'POST', body: JSON.stringify({ server }) }),
  listWorkspaceTrust: () => req<WorkspaceTrust[]>('/api/workspace-trust'),
  /** `trusted: null` forgets the decision so the user is asked again. */
  setWorkspaceTrust: (root: string, trusted: boolean | null) =>
    req<WorkspaceTrust[]>('/api/workspace-trust', {
      method: 'PUT',
      body: JSON.stringify({ root, trusted })
    }),

  // Permissions (ACP request_permission)
  listPermissions: () => req<PermissionRequestEvent[]>('/api/permissions'),
  respondPermission: (
    id: string,
    body: { outcome: 'selected' | 'cancelled'; option_id?: string }
  ) =>
    req<{ resolved: boolean }>(`/api/permissions/${encodeURIComponent(id)}/respond`, {
      method: 'POST',
      body: JSON.stringify(body)
    }),

  // Approvals (Linear / Slack mutation gate)
  listApprovals: () => req<ApprovalRequestRecord[]>('/api/approvals'),
  respondApproval: (
    id: string,
    body: {
      decision: 'approve' | 'reject';
      edited_payload?: any;
      reason?: string;
      attachments?: Attachment[];
    }
  ) =>
    req<ApprovalRequestRecord>(`/api/approvals/${encodeURIComponent(id)}/respond`, {
      method: 'POST',
      body: JSON.stringify(body)
    }),

  // Attachments
  uploadAttachment: (body: { name: string; mime: string; base64: string }) =>
    req<Attachment>('/api/attachments', { method: 'POST', body: JSON.stringify(body) }),
  uploadAttachmentRaw: (file: File) =>
    req<Attachment>(
      `/api/attachments/raw?name=${encodeURIComponent(file.name || 'attachment')}&mime=${encodeURIComponent(file.type || 'application/octet-stream')}`,
      {
        method: 'POST',
        headers: { 'Content-Type': 'application/octet-stream' },
        body: file
      }
    ),
  deleteAttachment: (filename: string) =>
    req<{ deleted: boolean }>(`/api/attachments/${encodeURIComponent(filename)}`, {
      method: 'DELETE'
    }),

  // Projects
  listProjects: () => req<Project[]>('/api/projects'),
  createProject: (body: {
    name: string;
    ticket_prefix?: string;
    description?: string;
    path?: string | null;
    color?: string;
    default_use_worktree?: boolean;
    auto_push_on_merge?: boolean;
    linear_team_keys?: string[];
    run_commands?: RunCommandSpec[];
  }) => req<Project>('/api/projects', { method: 'POST', body: JSON.stringify(body) }),
  updateProject: (
    id: string,
    body: {
      name?: string;
      ticket_prefix?: string;
      description?: string;
      path?: string;
      color?: string;
      default_branch?: string;
      default_use_worktree?: boolean;
      auto_push_on_merge?: boolean;
      linear_team_keys?: string[];
      run_commands?: RunCommandSpec[];
    }
  ) => req<Project>(`/api/projects/${id}`, { method: 'PATCH', body: JSON.stringify(body) }),
  deleteProject: (id: string) =>
    req<{ deleted: boolean }>(`/api/projects/${id}`, { method: 'DELETE' }),
  listProjectRepoIndexes: () =>
    req<{ indexes: ProjectRepoIndex[] }>('/api/projects/repo-indexes'),
  getProjectRepoIndex: (projectId: string) =>
    req<ProjectRepoIndex>(`/api/projects/${encodeURIComponent(projectId)}/repo-index`),
  reindexProjectRepo: (projectId: string) =>
    req<ProjectRepoIndex>(`/api/projects/${encodeURIComponent(projectId)}/repo-index`, {
      method: 'POST'
    }),
  refineProjectRepo: (projectId: string) =>
    req<ProjectRepoIndex>(`/api/projects/${encodeURIComponent(projectId)}/repo-index/refine`, {
      method: 'POST'
    }),
  reindexAllProjectRepos: () =>
    req<{ indexes: ProjectRepoIndex[] }>('/api/projects/repo-indexes/reindex', {
      method: 'POST'
    }),

  // Settings
  getSettings: () => req<AppSettings>('/api/settings'),
  patchSettings: (body: Partial<AppSettings>) =>
    req<AppSettings>('/api/settings', { method: 'PATCH', body: JSON.stringify(body) }),
  getProviderLimits: () => req<ProviderLimitsStatus>('/api/provider-limits'),
  checkProviderLimits: () =>
    req<ProviderLimitsStatus>('/api/provider-limits/check', { method: 'POST' }),
  listSkills: (params?: { chatId?: string | null; projectId?: string | null; agentId?: string | null }) => {
    const qs = new URLSearchParams();
    if (params?.chatId) qs.set('chat_id', params.chatId);
    if (params?.projectId) qs.set('project_id', params.projectId);
    if (params?.agentId) qs.set('agent_id', params.agentId);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return req<SkillsResponse>(`/api/skills${suffix}`);
  },

  // Integrations
  getIntegrationsStatus: () => req<IntegrationsStatusResponse>('/api/integrations/status'),
  getIntegrationsModels: (refresh = false) =>
    req<IntegrationsModelsResponse>(`/api/integrations/models?refresh=${refresh ? 'true' : 'false'}`),
  testIntegration: (integration: 'antigravity' | 'claude_code') =>
    req<IntegrationCheck>('/api/integrations/test', {
      method: 'POST',
      body: JSON.stringify({ integration })
    }),
  getAntigravityUsage: (refresh = false) =>
    req<AntigravityUsageResponse>(
      `/api/integrations/antigravity/usage?refresh=${refresh ? 'true' : 'false'}`
    ),
  getClaudeUsage: (refresh = false) =>
    req<AntigravityUsageResponse>(
      `/api/integrations/claude/usage?refresh=${refresh ? 'true' : 'false'}`
    ),

  // External Integrations (Linear, Slack, Browser)
  getExternalStatus: () => req<ExternalIntegrationsStatus>('/api/integrations/external/status'),
  listLinearIssues: (params?: { q?: string; status?: string }) => {
    const qs = new URLSearchParams();
    if (params?.q) qs.set('q', params.q);
    if (params?.status) qs.set('status', params.status);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return req<LinearIssuesResponse>(`/api/integrations/linear/issues${suffix}`);
  },
  getLinearWorkspace: () => req<LinearWorkspace>('/api/integrations/linear/workspace'),
  getStatusRefs: (refs: readonly string[]) =>
    req<{ items: StatusRefItem[] }>(
      `/api/orchestrator/status?refs=${refs.map(encodeURIComponent).join(',')}`
    ),
  listSlackThreads: () => req<{ threads: SlackThread[] }>('/api/orchestrator/slack-threads'),

  watchSlackThread: (url: string) =>
    req<{ thread: SlackThread }>('/api/orchestrator/slack-threads', {
      method: 'POST',
      body: JSON.stringify({ url })
    }),

  getSlackThreadMessages: (id: string) =>
    req<{ thread: SlackThread; messages: SlackThreadMessage[] }>(
      `/api/orchestrator/slack-threads/${encodeURIComponent(id)}/messages`
    ),

  refreshSlackThread: (id: string) =>
    req<{ thread: SlackThread }>(
      `/api/orchestrator/slack-threads/${encodeURIComponent(id)}/refresh`,
      { method: 'POST' }
    ),

  sendSlackThreadMessage: (id: string, text: string) =>
    req<{ thread: SlackThread; message: SlackThreadMessage }>(
      `/api/orchestrator/slack-threads/${encodeURIComponent(id)}/messages`,
      { method: 'POST', body: JSON.stringify({ text }) }
    ),

  markSlackThreadRead: (id: string, ts: string) =>
    req<{ thread: SlackThread }>(
      `/api/orchestrator/slack-threads/${encodeURIComponent(id)}/read`,
      { method: 'POST', body: JSON.stringify({ ts }) }
    ),

  markSlackThreadAdded: (id: string, ts: string) =>
    req<{ thread: SlackThread }>(
      `/api/orchestrator/slack-threads/${encodeURIComponent(id)}/added`,
      { method: 'POST', body: JSON.stringify({ ts }) }
    ),

  stopWatchingSlackThread: (id: string) =>
    req<{ ok: boolean }>(`/api/orchestrator/slack-threads/${encodeURIComponent(id)}`, {
      method: 'DELETE'
    }),

  listAssignedLinearIssues: (assignee: LinearAssigneeScope) =>
    req<LinearAssignedIssuesResponse>(`/api/integrations/linear/assigned?assignee=${assignee}`),

  getLinearIssue: (id: string) =>
    req<LinearIssueDetailResponse>(`/api/integrations/linear/issues/${encodeURIComponent(id)}`),
  listSlackChannels: () => req<SlackChannelsResponse>('/api/integrations/slack/channels'),
  getSetupStatus: (refresh = false) =>
    req<SetupStatus>(`/api/setup/status${refresh ? '?refresh=true' : ''}`),
  installSetupTool: (id: string) =>
    req<SetupStatus>(`/api/setup/${encodeURIComponent(id)}/install`, { method: 'POST' }),
  signInSetupTool: (id: string) =>
    req<{ ok: boolean }>(`/api/setup/${encodeURIComponent(id)}/sign-in`, { method: 'POST' }),
  installPlaywright: () =>
    req<ExternalIntegrationsStatus>('/api/integrations/browser/install', {
      method: 'POST'
    }),
  getTerminalBuffer: (id: string) =>
    req<TerminalBufferResponse>(`/api/terminals/${encodeURIComponent(id)}/buffer`),
  writeTerminalInput: (id: string, data: string) =>
    req<{ ok: boolean }>(`/api/terminals/${encodeURIComponent(id)}/input`, {
      method: 'POST',
      body: JSON.stringify({ data })
    }),
  resizeTerminal: (id: string, cols: number, rows: number) =>
    req<{ ok: boolean }>(`/api/terminals/${encodeURIComponent(id)}/resize`, {
      method: 'POST',
      body: JSON.stringify({ cols, rows })
    }),
  deleteTerminal: (id: string) =>
    req<{ ok: boolean }>(`/api/terminals/${encodeURIComponent(id)}`, {
      method: 'DELETE'
    }),

  // Orchestrator (isolated, event-driven task orchestration)
  getOrchestrator: () => req<OrchestratorSnapshotResponse>('/api/orchestrator'),
  getOrchestratorRepoActivity: () =>
    req<{ task_activity: Record<string, OrchLiveTaskTelemetry> }>(
      '/api/orchestrator/repo-activity'
    ),
  resetOrchestrator: () =>
    req<OrchestratorResetResponse>('/api/orchestrator/reset', { method: 'POST' }),
  listOrchestratorTasks: () => req<{ tasks: OrchTask[] }>('/api/orchestrator/tasks'),
  getOrchestratorTask: (id: string) =>
    req<OrchTaskDetailResponse>(`/api/orchestrator/tasks/${encodeURIComponent(id)}`),
  setOrchestratorTaskAutonomy: (id: string, autonomy_mode: OrchAutonomyMode) =>
    req<SetTaskAutonomyResponse>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/autonomy`, {
      method: 'POST',
      body: JSON.stringify({ autonomy_mode })
    }),
  setOrchestratorTaskLoop: (id: string, config: OrchLoopConfig | null) =>
    req<SetTaskLoopResponse>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/loop`, {
      method: 'POST',
      body: JSON.stringify({ config })
    }),
  stopOrchestratorTaskLoop: (id: string, graceful: boolean) =>
    req<StopTaskLoopResponse>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/loop/stop`, {
      method: 'POST',
      body: JSON.stringify({ graceful })
    }),
  cancelOrchestratorTask: (id: string) =>
    req<OrchTask>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/cancel`, { method: 'POST' }),
  stopOrchestratorTask: (id: string) =>
    req<OrchTask>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/stop`, { method: 'POST' }),
  resumeOrchestratorTask: (id: string, prompt?: string) =>
    req<OrchTask>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/resume`, {
      method: 'POST',
      body: prompt && prompt.trim() ? JSON.stringify({ prompt: prompt.trim() }) : undefined
    }),
  blockOrchestratorTask: (id: string, blockerTaskIds: string[], note?: string) =>
    req<OrchTask>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/blockers`, {
      method: 'POST',
      body: JSON.stringify({ blocker_task_ids: blockerTaskIds, note: note?.trim() || undefined })
    }),
  unblockOrchestratorTask: (taskId: string, blockerIds?: string[]) =>
    req<OrchTask>(`/api/orchestrator/tasks/${encodeURIComponent(taskId)}/unblock`, {
      method: 'POST',
      body: JSON.stringify(blockerIds ? { blocker_task_ids: blockerIds } : {})
    }),
  sendOrchestratorTaskMessage: (id: string, content: string, attachments?: Attachment[]) =>
    req<OrchTask>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/send`, {
      method: 'POST',
      body: JSON.stringify(
        attachments && attachments.length > 0 ? { content, attachments } : { content }
      )
    }),
  updateOrchestratorQueuedMessage: (
    taskId: string,
    messageId: string,
    content: string,
    attachments?: Attachment[]
  ) =>
    req<OrchTask>(
      `/api/orchestrator/tasks/${encodeURIComponent(taskId)}/queued-messages/${encodeURIComponent(messageId)}`,
      {
        method: 'PATCH',
        body: JSON.stringify({ content, attachments })
      }
    ),
  deleteOrchestratorQueuedMessage: (taskId: string, messageId: string) =>
    req<OrchTask>(
      `/api/orchestrator/tasks/${encodeURIComponent(taskId)}/queued-messages/${encodeURIComponent(messageId)}`,
      {
        method: 'DELETE'
      }
    ),
  drainOrchestratorQueuedMessages: (taskId: string) =>
    req<OrchTask>(
      `/api/orchestrator/tasks/${encodeURIComponent(taskId)}/queued-messages/drain`,
      {
        method: 'POST'
      }
    ),
  spawnOrchestratorFollowupTask: (
    id: string,
    body: {
      title?: string;
      prompt: string;
      action_id?: string;
      sibling_titles?: string[];
      start_in_plan_mode?: boolean;
      project_id?: string | null;
      source_task_ids?: string[];
      work_type?: string;
      routing_slot?: RoutingSlot;
      model?: string;
      attachments?: Attachment[];
    }
  ) =>
    req<OrchTask>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/spawn-followup`, {
      method: 'POST',
      body: JSON.stringify(body)
    }),
  mergeOrchestratorTask: (id: string, options?: MergeOrchestratorTaskRequest) =>
    req<OrchTaskMergeResponse>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/merge`, {
      method: 'POST',
      body: options ? JSON.stringify(options) : undefined
    }),
  checkOrchestratorTaskMerge: (id: string, recheck = false) =>
    req<{ task: OrchTask }>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/merge-check`, {
      method: 'POST',
      body: JSON.stringify({ recheck })
    }),
  acceptOrchestratorTask: (id: string, options?: AcceptOrchestratorTaskRequest) =>
    req<OrchTaskAcceptResponse>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/accept`, {
      method: 'POST',
      body: options ? JSON.stringify(options) : undefined
    }),
  cancelQueuedOrchestratorTaskMerge: (id: string) =>
    req<OrchTaskMergeResponse>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/merge`, {
      method: 'DELETE'
    }),
  deleteOrchestratorTask: (id: string) =>
    req<{ deleted: boolean; id: string; deleted_ids: string[]; cleaned_worktree?: boolean }>(
      `/api/orchestrator/tasks/${encodeURIComponent(id)}`,
      {
        method: 'DELETE'
      }
    ),
  getOrchestratorTaskDiff: (id: string) =>
    req<GitDiffResponse>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/diff`),
  readOrchestratorTaskFile: (id: string, path: string) =>
    req<{ path: string; display_path: string; content: string | null; truncated?: boolean }>(
      `/api/orchestrator/tasks/${encodeURIComponent(id)}/file?path=${encodeURIComponent(path)}`
    ),
  listSandboxes: () => req<SandboxListResponse>('/api/sandboxes'),
  createSandbox: (artifactId: string) =>
    req<Sandbox>('/api/sandboxes', {
      method: 'POST',
      body: JSON.stringify({ artifact_id: artifactId })
    }),
  getSandbox: (id: string) => req<Sandbox>(`/api/sandboxes/${encodeURIComponent(id)}`),
  resetSandbox: (id: string) =>
    req<Sandbox>(`/api/sandboxes/${encodeURIComponent(id)}/reset`, { method: 'POST' }),
  heartbeatSandbox: (id: string) =>
    req<void>(`/api/sandboxes/${encodeURIComponent(id)}/heartbeat`, { method: 'POST' }),
  deleteSandbox: (id: string) =>
    req<void>(`/api/sandboxes/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  orchestratorArtifactMediaUrl: (artifactId: string) =>
    resolveAttachmentUrl(`/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/media`),
  orchestratorArtifactStillUrl: (artifactId: string) =>
    resolveAttachmentUrl(`/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/still`),
  orchestratorArtifactPreviewUrl: (
    artifactId: string,
    opts?: OrchestratorPreviewUrlOptions
  ) => resolveOrchestratorArtifactPreviewUrl(artifactId, opts),
  getOrchestratorArtifactContent: (artifactId: string) =>
    req<OrchArtifactContentResponse>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/content`
    ),
  runOrchestratorArtifactInTerminal: (
    artifactId: string,
    opts?: { cwd?: string | null; cols?: number; rows?: number; skip_helium?: boolean }
  ) =>
    req<RunArtifactTerminalResponse>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/run-terminal`,
      {
        method: 'POST',
        body: JSON.stringify(opts ?? {})
      }
    ),
  getOrchestratorArtifact: (artifactId: string) =>
    req<OrchArtifact>(`/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}`),
  updateOrchestratorArtifact: (artifactId: string, input: UpdateOrchArtifactInput) =>
    req<UpdateOrchArtifactResponse>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}`,
      {
        method: 'PATCH',
        body: JSON.stringify(input)
      }
    ),
  listOrchestratorArtifactRevisions: async (
    artifactId: string
  ): Promise<OrchArtifactRevision[]> => {
    const res = await req<{ revisions: OrchArtifactRevision[] }>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/revisions`
    );
    return res.revisions ?? [];
  },
  restoreOrchestratorArtifactRevision: (artifactId: string, version: number) =>
    req<OrchArtifact>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/revisions/${version}/restore`,
      { method: 'POST' }
    ),
  summarizeOrchestratorPlanChanges: (artifactId: string, input: SummarizeOrchPlanChangesInput) =>
    req<OrchPlanChangeSummary>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/change-summary`,
      {
        method: 'POST',
        body: JSON.stringify({ refresh: input.refresh ?? false, changes: input.changes })
      }
    ),
  listOrchestratorArtifactAnnotations: async (
    artifactId: string
  ): Promise<OrchArtifactAnnotation[]> => {
    const res = await req<{ annotations: OrchArtifactAnnotation[] }>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/annotations`
    );
    return res.annotations ?? [];
  },
  createOrchestratorArtifactAnnotation: (
    artifactId: string,
    input: CreateOrchAnnotationInput
  ) =>
    req<OrchArtifactAnnotation>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/annotations`,
      {
        method: 'POST',
        body: JSON.stringify(input)
      }
    ),
  updateOrchestratorAnnotation: (
    annotationId: string,
    input: UpdateOrchAnnotationInput
  ) =>
    req<OrchArtifactAnnotation>(
      `/api/orchestrator/annotations/${encodeURIComponent(annotationId)}`,
      {
        method: 'PATCH',
        body: JSON.stringify(input)
      }
    ),
  deleteOrchestratorAnnotation: async (annotationId: string): Promise<void> => {
    await req<{ deleted: boolean }>(
      `/api/orchestrator/annotations/${encodeURIComponent(annotationId)}`,
      { method: 'DELETE' }
    );
  },
  markOrchestratorArtifactAnnotationsSent: async (
    artifactId: string,
    ids?: string[]
  ): Promise<OrchArtifactAnnotation[]> => {
    const res = await req<{ annotations: OrchArtifactAnnotation[] }>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/annotations/mark-sent`,
      {
        method: 'POST',
        body: JSON.stringify(ids ? { ids } : {})
      }
    );
    return res.annotations ?? [];
  },
  getOrchestratorTaskGuide: (id: string) =>
    req<ChangeGuideResponse>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/guide`),
  generateOrchestratorTaskGuide: (id: string) =>
    req<ChangeGuideResponse>(
      `/api/orchestrator/tasks/${encodeURIComponent(id)}/guide/generate`,
      { method: 'POST' }
    ),
  getOrchestratorTaskActivitySummary: (id: string, opts?: { refresh?: boolean }) => {
    const suffix = opts?.refresh ? '?refresh=true' : '';
    return req<OrchActivitySummary>(
      `/api/orchestrator/tasks/${encodeURIComponent(id)}/activity-summary${suffix}`
    );
  },
  resolveOrchestratorDecision: (
    id: string,
    answer: string,
    options?: {
      option_id?: string;
      action?: 'approve' | 'revise';
      resume?: boolean;
      attachments?: Attachment[];
      model?: string;
      agent_id?: string;
    }
  ) =>
    req<OrchDecision>(`/api/orchestrator/decisions/${encodeURIComponent(id)}/resolve`, {
      method: 'POST',
      body: JSON.stringify({ answer, ...options })
    }),
  continueWithResults: (
    id: string,
    body: {
      picked_ids: string[];
      note: string;
      attachments: Attachment[];
      mode?: OrchResultsContinueMode;
    }
  ) =>
    req<OrchDecision>(`/api/orchestrator/decisions/${encodeURIComponent(id)}/continue`, {
      method: 'POST',
      body: JSON.stringify(body)
    }),
  showOrchestratorResults: (id: string) =>
    req<OrchTask>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/show-results`, {
      method: 'POST'
    }),
  dismissOrchestratorDecision: (id: string) =>
    req<OrchDecision>(`/api/orchestrator/decisions/${encodeURIComponent(id)}/dismiss`, {
      method: 'POST'
    }),
  retryPlanExplainer: (decisionId: string) =>
    req<{ ok: boolean; status: string }>(
      `/api/orchestrator/decisions/${encodeURIComponent(decisionId)}/explainer/retry`,
      { method: 'POST' }
    ),
  generateTaskExplainer: (taskId: string) =>
    req<{ ok: boolean; status: string }>(
      `/api/orchestrator/tasks/${encodeURIComponent(taskId)}/explainer/generate`,
      { method: 'POST' }
    ),
  listOrchestratorDecisionChat: (id: string, questionId?: string) => {
    const suffix =
      questionId !== undefined ? `?question_id=${encodeURIComponent(questionId)}` : '';
    return req<{ decision_id: string; messages: OrchDecisionChatMessage[] }>(
      `/api/orchestrator/decisions/${encodeURIComponent(id)}/chat${suffix}`
    );
  },
  clearOrchestratorDecisionChat: (id: string, questionId?: string) => {
    const suffix =
      questionId !== undefined ? `?question_id=${encodeURIComponent(questionId)}` : '';
    return req<{ cleared: boolean; deleted: number }>(
      `/api/orchestrator/decisions/${encodeURIComponent(id)}/chat${suffix}`,
      { method: 'DELETE' }
    );
  },
  streamOrchestratorDecisionChat: (
    id: string,
    body: {
      question_id?: string;
      content: string;
      attachments?: Attachment[];
      current_option_id?: string | null;
      current_note?: string | null;
      anchored_section_heading?: string | null;
      anchored_section_body?: string | null;
    },
    handlers: DecisionChatStreamHandlers,
    signal?: AbortSignal
  ) =>
    readSseStream<OrchDecisionChatMessage, OrchDecisionChatMessage | null>(
      `${baseUrl}/api/orchestrator/decisions/${encodeURIComponent(id)}/chat`,
      body,
      handlers,
      signal
    ),
  createOrchestratorPlanReplies: (
    decisionId: string,
    body: {
      content: string;
      quotes: OrchPlanQuote[];
      attachments?: Attachment[];
      /** Makes exactly one reply under this title, with the content verbatim. */
      title?: string;
    }
  ) =>
    req<{ replies: OrchPlanReply[] }>(
      `/api/orchestrator/decisions/${encodeURIComponent(decisionId)}/replies`,
      { method: 'POST', body: JSON.stringify(body) }
    ),
  addOrchestratorPlanNote: (
    decisionId: string,
    body: { content: string; attachments?: Attachment[] }
  ) =>
    req<{ reply: OrchPlanReply }>(
      `/api/orchestrator/decisions/${encodeURIComponent(decisionId)}/replies/note`,
      { method: 'POST', body: JSON.stringify(body) }
    ),
  sendOrchestratorPlanReplyMessage: (
    replyId: string,
    body: { content: string; attachments?: Attachment[] }
  ) =>
    req<{ reply: OrchPlanReply }>(
      `/api/orchestrator/plan-replies/${encodeURIComponent(replyId)}/messages`,
      { method: 'POST', body: JSON.stringify(body) }
    ),
  retryOrchestratorPlanReply: (replyId: string) =>
    req<{ reply: OrchPlanReply }>(
      `/api/orchestrator/plan-replies/${encodeURIComponent(replyId)}/retry`,
      { method: 'POST' }
    ),
  applyOrchestratorPlanReply: (replyId: string) =>
    req<{ reply: OrchPlanReply; update_started: boolean }>(
      `/api/orchestrator/plan-replies/${encodeURIComponent(replyId)}/apply`,
      { method: 'POST' }
    ),
  dismissOrchestratorPlanReply: (replyId: string) =>
    req<{ reply: OrchPlanReply; update_started: boolean }>(
      `/api/orchestrator/plan-replies/${encodeURIComponent(replyId)}/dismiss`,
      { method: 'POST' }
    ),
  listOrchestratorPlanSideChats: (decisionId: string) =>
    req<{ side_chats: OrchPlanSideChat[] }>(
      `/api/orchestrator/decisions/${encodeURIComponent(decisionId)}/side-chats`
    ),
  createOrchestratorPlanSideChat: (
    decisionId: string,
    body: { highlight_text: string; section_heading?: string | null; title?: string | null }
  ) =>
    req<{ side_chat: OrchPlanSideChat }>(
      `/api/orchestrator/decisions/${encodeURIComponent(decisionId)}/side-chats`,
      { method: 'POST', body: JSON.stringify(body) }
    ),
  updateOrchestratorPlanSideChat: (
    decisionId: string,
    chatId: string,
    body: { model_override: string | null }
  ) =>
    req<{ side_chat: OrchPlanSideChat }>(
      `/api/orchestrator/decisions/${encodeURIComponent(decisionId)}/side-chats/${encodeURIComponent(chatId)}`,
      { method: 'PATCH', body: JSON.stringify(body) }
    ),
  streamOrchestratorPlanSideChat: async (
    decisionId: string,
    chatId: string,
    body: { content: string; attachments: Attachment[]; model_override?: string | null },
    handlers: PlanSideChatStreamHandlers,
    signal?: AbortSignal
  ): Promise<void> => {
    const path = `/api/orchestrator/decisions/${encodeURIComponent(decisionId)}/side-chats/${encodeURIComponent(chatId)}/stream`;
    const { res, done: noteCall } = await observedFetch(path, {
      method: 'POST',
      headers: buildHeaders({ Accept: 'text/event-stream' }),
      body: JSON.stringify(body),
      signal
    });
    if (!res.ok) {
      let msg = `${res.status} ${res.statusText}`;
      try {
        const data = await res.json();
        if (data?.error) msg = data.error;
      } catch {}
      noteCall(msg);
      throw new Error(msg);
    }
    noteCall();
    const reader = res.body?.getReader();
    if (!reader) throw new Error('No response body');
    const decoder = new TextDecoder();
    let buffer = '';
    const dispatchEvent = (rawBlock: string) => {
      const lines = rawBlock.split(/\r?\n/);
      let eventName = 'message';
      const dataLines: string[] = [];
      for (const line of lines) {
        if (line.startsWith('event:')) {
          eventName = line.slice(6).trim();
        } else if (line.startsWith('data:')) {
          dataLines.push(line.slice(5).trimStart());
        }
      }
      if (dataLines.length === 0) return;
      try {
        const parsed = JSON.parse(dataLines.join('\n'));
        if (eventName === 'user_message') {
          const msg = parsed?.message ?? parsed;
          if (msg && typeof msg === 'object') {
            handlers.onUserMessage?.(msg as OrchDecisionChatMessage);
          }
        } else if (eventName === 'delta') {
          if (typeof parsed?.text === 'string') {
            handlers.onDelta?.(parsed.text);
          }
        } else if (eventName === 'thought') {
          if (typeof parsed?.text === 'string') {
            handlers.onThought?.(parsed.text);
          }
        } else if (eventName === 'tool_call') {
          const tc = parsed?.tool_call ?? parsed;
          if (tc && typeof tc === 'object') {
            handlers.onToolCall?.(tc as ToolCallRecord);
          }
        } else if (eventName === 'live_edit') {
          if (parsed?.edit && parsed?.side_chat) {
            handlers.onLiveEdit?.(
              parsed.edit as OrchPlanSideChatEdit,
              parsed.side_chat as OrchPlanSideChat
            );
          }
        } else if (eventName === 'done') {
          handlers.onDone?.(
            (parsed?.message as OrchDecisionChatMessage | undefined) ?? null,
            (parsed?.side_chat as OrchPlanSideChat | undefined) ?? null
          );
        } else if (eventName === 'error') {
          handlers.onError?.(parsed?.error || 'Stream error');
        }
      } catch {}
    };
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });
      let idx: number;
      while ((idx = buffer.indexOf('\n\n')) !== -1) {
        const block = buffer.slice(0, idx);
        buffer = buffer.slice(idx + 2);
        if (block.trim()) dispatchEvent(block);
      }
    }
    if (buffer.trim()) {
      dispatchEvent(buffer);
    }
  },
  undoOrchestratorPlanSideChatEdit: (
    decisionId: string,
    chatId: string,
    editId: string,
    body?: { undone?: boolean }
  ) =>
    req<{ side_chat: OrchPlanSideChat }>(
      `/api/orchestrator/decisions/${encodeURIComponent(decisionId)}/side-chats/${encodeURIComponent(chatId)}/edits/${encodeURIComponent(editId)}/undo`,
      { method: 'POST', body: JSON.stringify(body ?? {}) }
    ),
  mergeOrchestratorPlanSideChat: (decisionId: string, chatId: string) =>
    req<{
      side_chat: OrchPlanSideChat;
      artifact: OrchArtifact | null;
      decision: OrchDecision;
      rebased_side_chats: OrchPlanSideChat[];
    }>(
      `/api/orchestrator/decisions/${encodeURIComponent(decisionId)}/side-chats/${encodeURIComponent(chatId)}/merge`,
      { method: 'POST' }
    ),
  discardOrchestratorPlanSideChat: (decisionId: string, chatId: string) =>
    req<{ side_chat: OrchPlanSideChat }>(
      `/api/orchestrator/decisions/${encodeURIComponent(decisionId)}/side-chats/${encodeURIComponent(chatId)}/discard`,
      { method: 'POST' }
    ),
  listOrchestratorArtifactSideChats: (artifactId: string) =>
    req<{ side_chats: OrchArtifactSideChat[] }>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/side-chats`
    ),
  createOrchestratorArtifactSideChat: (
    artifactId: string,
    body?: {
      title?: string | null;
      anchor_kind?: OrchArtifactSideChatAnchorKind | null;
      anchor?: OrchSideChatQuote | null;
    }
  ) =>
    req<{ side_chat: OrchArtifactSideChat }>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/side-chats`,
      { method: 'POST', body: JSON.stringify(body ?? {}) }
    ),
  updateOrchestratorArtifactSideChat: (
    artifactId: string,
    chatId: string,
    body: { model_override: string | null }
  ) =>
    req<{ side_chat: OrchArtifactSideChat }>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/side-chats/${encodeURIComponent(chatId)}`,
      { method: 'PATCH', body: JSON.stringify(body) }
    ),
  streamOrchestratorArtifactSideChat: async (
    artifactId: string,
    chatId: string,
    body: {
      content: string;
      attachments?: Attachment[];
      quotes?: OrchSideChatQuote[];
      model_override?: string | null;
    },
    handlers: ArtifactSideChatStreamHandlers,
    signal?: AbortSignal
  ): Promise<void> => {
    const path = `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/side-chats/${encodeURIComponent(chatId)}/stream`;
    const { res, done: noteCall } = await observedFetch(path, {
      method: 'POST',
      headers: buildHeaders({ Accept: 'text/event-stream' }),
      body: JSON.stringify(body),
      signal
    });
    if (!res.ok) {
      let msg = `${res.status} ${res.statusText}`;
      try {
        const data = await res.json();
        if (data?.error) msg = data.error;
      } catch {}
      noteCall(msg);
      throw new Error(msg);
    }
    noteCall();
    const reader = res.body?.getReader();
    if (!reader) throw new Error('No response body');
    const decoder = new TextDecoder();
    let buffer = '';
    const dispatchEvent = (rawBlock: string) => {
      const lines = rawBlock.split(/\r?\n/);
      let eventName = 'message';
      const dataLines: string[] = [];
      for (const line of lines) {
        if (line.startsWith('event:')) {
          eventName = line.slice(6).trim();
        } else if (line.startsWith('data:')) {
          dataLines.push(line.slice(5).trimStart());
        }
      }
      if (dataLines.length === 0) return;
      try {
        const parsed = JSON.parse(dataLines.join('\n'));
        if (eventName === 'user_message') {
          const msg = parsed?.message ?? parsed;
          if (msg && typeof msg === 'object') {
            handlers.onUserMessage?.(msg as OrchArtifactSideChatMessage);
          }
        } else if (eventName === 'delta') {
          if (typeof parsed?.text === 'string') {
            handlers.onDelta?.(parsed.text);
          }
        } else if (eventName === 'thought') {
          if (typeof parsed?.text === 'string') {
            handlers.onThought?.(parsed.text);
          }
        } else if (eventName === 'tool_call') {
          const tc = parsed?.tool_call ?? parsed;
          if (tc && typeof tc === 'object') {
            handlers.onToolCall?.(tc as ToolCallRecord);
          }
        } else if (eventName === 'live_edit') {
          if (parsed?.edit && parsed?.side_chat) {
            handlers.onLiveEdit?.(
              parsed.edit as OrchArtifactSideChatEdit,
              parsed.side_chat as OrchArtifactSideChat
            );
          }
        } else if (eventName === 'done') {
          if (parsed?.message && parsed?.side_chat) {
            handlers.onDone?.(
              parsed.message as OrchArtifactSideChatMessage,
              parsed.side_chat as OrchArtifactSideChat
            );
          }
        } else if (eventName === 'error') {
          handlers.onError?.(parsed?.error || 'Stream error');
        }
      } catch {}
    };
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });
      let idx: number;
      while ((idx = buffer.indexOf('\n\n')) !== -1) {
        const block = buffer.slice(0, idx);
        buffer = buffer.slice(idx + 2);
        if (block.trim()) dispatchEvent(block);
      }
    }
    if (buffer.trim()) {
      dispatchEvent(buffer);
    }
  },
  undoOrchestratorArtifactSideChatEdit: (
    artifactId: string,
    chatId: string,
    editId: string,
    body?: { undone?: boolean }
  ) =>
    req<{ side_chat: OrchArtifactSideChat }>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/side-chats/${encodeURIComponent(chatId)}/edits/${encodeURIComponent(editId)}/undo`,
      { method: 'POST', body: JSON.stringify(body ?? {}) }
    ),
  applyOrchestratorArtifactSideChat: (artifactId: string, chatId: string) =>
    req<{
      artifact: OrchArtifact;
      side_chat: OrchArtifactSideChat;
      rebased_side_chats: OrchArtifactSideChat[];
      file_synced: boolean;
      file_sync_error: string | null;
    }>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/side-chats/${encodeURIComponent(chatId)}/apply`,
      { method: 'POST' }
    ),
  sendOrchestratorArtifactSideChatToThread: (
    artifactId: string,
    chatId: string,
    body?: { note?: string | null }
  ) =>
    req<{
      side_chat: OrchArtifactSideChat;
      prompt: string;
      task_id: string;
    }>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/side-chats/${encodeURIComponent(chatId)}/send-to-thread`,
      { method: 'POST', body: JSON.stringify(body ?? {}) }
    ),
  discardOrchestratorArtifactSideChat: (artifactId: string, chatId: string) =>
    req<{ side_chat: OrchArtifactSideChat }>(
      `/api/orchestrator/artifacts/${encodeURIComponent(artifactId)}/side-chats/${encodeURIComponent(chatId)}/discard`,
      { method: 'POST' }
    ),
  listOrchestratorStandaloneChats: () =>
    req<{ side_chats: OrchStandaloneChat[] }>('/api/orchestrator/side-chats'),
  createOrchestratorStandaloneChat: (body?: CreateStandaloneChatBody) =>
    req<{ side_chat: OrchStandaloneChat }>('/api/orchestrator/side-chats', {
      method: 'POST',
      body: JSON.stringify(body ?? {})
    }),
  updateOrchestratorStandaloneChat: (
    chatId: string,
    body: {
      title?: string;
      project_id?: string | null;
      model_override?: string | null;
      status?: OrchStandaloneChatStatus;
    }
  ) =>
    req<{ side_chat: OrchStandaloneChat }>(
      `/api/orchestrator/side-chats/${encodeURIComponent(chatId)}`,
      { method: 'PATCH', body: JSON.stringify(body) }
    ),
  streamOrchestratorStandaloneChat: (
    chatId: string,
    body: { content: string; attachments?: Attachment[]; model_override?: string | null },
    handlers: StandaloneChatStreamHandlers,
    signal?: AbortSignal
  ): Promise<void> =>
    readSseStream<
      OrchStandaloneChatMessage | { message?: OrchStandaloneChatMessage },
      { message: OrchStandaloneChatMessage; side_chat: OrchStandaloneChat }
    >(
      `${baseUrl}/api/orchestrator/side-chats/${encodeURIComponent(chatId)}/stream`,
      body,
      {
        onUserMessage: (raw) => {
          const msg =
            raw && typeof raw === 'object' && 'message' in raw && raw.message
              ? raw.message
              : (raw as OrchStandaloneChatMessage);
          if (msg && typeof msg === 'object') {
            handlers.onUserMessage?.(msg);
          }
        },
        onDelta: handlers.onDelta,
        onThought: handlers.onThought,
        onToolCall: (raw) => {
          const maybeWrapped = raw as unknown as { tool_call?: ToolCallRecord };
          const tc = maybeWrapped?.tool_call ?? raw;
          if (tc && typeof tc === 'object') {
            handlers.onToolCall?.(tc);
          }
        },
        onDone: (payload) => {
          if (payload?.message && payload?.side_chat) {
            handlers.onDone?.(payload);
          }
        },
        onError: handlers.onError
      },
      signal
    ),
  discardOrchestratorStandaloneChat: (chatId: string) =>
    req<{ side_chat: OrchStandaloneChat }>(
      `/api/orchestrator/side-chats/${encodeURIComponent(chatId)}/discard`,
      { method: 'POST' }
    ),
  submitOrchestratorRoutingFeedback: (id: string, body: CreateOrchRoutingFeedbackRequest) =>
    req<CreateOrchRoutingFeedbackResponse>(
      `/api/orchestrator/tasks/${encodeURIComponent(id)}/routing-feedback`,
      {
        method: 'POST',
        body: JSON.stringify(body)
      }
    ),
  switchOrchestratorTaskModel: (id: string, body: SwitchTaskModelRequest) =>
    req<SwitchTaskModelResponse>(`/api/orchestrator/tasks/${encodeURIComponent(id)}/model`, {
      method: 'POST',
      body: JSON.stringify(body)
    }),
  listOrchestratorRoutingFeedback: () =>
    req<{ items: OrchRoutingFeedback[] }>('/api/orchestrator/routing-feedback'),
  deleteOrchestratorRoutingFeedback: (id: string) =>
    req<{ deleted: boolean; id: string }>(
      `/api/orchestrator/routing-feedback/${encodeURIComponent(id)}`,
      { method: 'DELETE' }
    ),
  clearOrchestratorRoutingFeedback: () =>
    req<{ cleared: boolean; deleted: number }>('/api/orchestrator/routing-feedback', {
      method: 'DELETE'
    }),
  getComputeSnapshot: () => req<ComputeSnapshot>('/api/system/compute'),
  getTicketWaves: (params?: { assignee?: LinearAssigneeScope; force?: boolean }) => {
    const qs = new URLSearchParams();
    if (params?.assignee) qs.set('assignee', params.assignee);
    if (params?.force) qs.set('force', 'true');
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return req<TicketWaveResponse>(`/api/orchestrator/tickets/waves${suffix}`);
  },
  spawnTicketBatch: (body: TicketBatchSpawnRequest) =>
    req<TicketBatchSpawnResponse>('/api/orchestrator/tickets/spawn', {
      method: 'POST',
      body: JSON.stringify(body)
    }),
  startQueuedTaskNow: (taskId: string) =>
    req<OrchTask>(`/api/orchestrator/tasks/${encodeURIComponent(taskId)}/start-now`, {
      method: 'POST'
    }),
  getOrchestratorTaskRunTargets: (taskId: string) =>
    req<TaskRunTargetsResponse>(
      `/api/orchestrator/tasks/${encodeURIComponent(taskId)}/run-targets`
    ),
  getOrchestratorTaskTestRun: (taskId: string) =>
    req<{ run: TaskTestRun | null }>(
      `/api/orchestrator/tasks/${encodeURIComponent(taskId)}/run-test`
    ),
  startOrchestratorTaskTestRun: (taskId: string, body: StartTaskTestRunRequest = {}) =>
    req<StartTaskTestRunResponse>(
      `/api/orchestrator/tasks/${encodeURIComponent(taskId)}/run-test`,
      { method: 'POST', body: JSON.stringify(body) }
    ),
  stopOrchestratorTaskTestRun: (taskId: string, runId?: string) =>
    req<{ stopped: boolean }>(
      runId
        ? `/api/orchestrator/tasks/${encodeURIComponent(taskId)}/run-test/${encodeURIComponent(runId)}`
        : `/api/orchestrator/tasks/${encodeURIComponent(taskId)}/run-test`,
      { method: 'DELETE' }
    ),
  listWorkers: () => req<{ workers: WorkerNodeView[] }>('/api/workers'),
  pairWorker: (body: PairWorkerRequest) =>
    req<WorkerNodeView>('/api/workers/pair', {
      method: 'POST',
      body: JSON.stringify(body)
    }),
  updateWorker: (id: string, body: UpdateWorkerRequest) =>
    req<WorkerNodeView>(`/api/workers/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body)
    }),
  deleteWorker: (id: string) =>
    req<{ deleted: boolean; id: string }>(`/api/workers/${encodeURIComponent(id)}`, {
      method: 'DELETE'
    }),
  drainWorker: (id: string) =>
    req<WorkerNodeView>(`/api/workers/${encodeURIComponent(id)}/drain`, {
      method: 'POST'
    }),
  testWorker: (id: string) =>
    req<WorkerNodeView>(`/api/workers/${encodeURIComponent(id)}/test`, {
      method: 'POST'
    }),
  syncWorkerConfig: (id: string, body?: { include_mcp_secrets?: boolean }) =>
    req<SyncWorkerConfigResponse>(`/api/workers/${encodeURIComponent(id)}/sync-config`, {
      method: 'POST',
      body: JSON.stringify(body ?? {})
    }),
  syncAllWorkersConfig: (body?: { include_mcp_secrets?: boolean }) =>
    req<SyncAllWorkersResponse>('/api/workers/sync-all', {
      method: 'POST',
      body: JSON.stringify(body ?? {})
    }),
  reseedSandbox: () =>
    req<{ ok: boolean; seeded_at: string }>('/api/sandbox/reseed', {
      method: 'POST'
    })
};
