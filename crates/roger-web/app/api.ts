import type {
  OrchTask,
  PermissionDecisionReq,
  PermissionRequestEvent,
  ResolveDecisionBody,
  ServerEvent,
  TaskDetailResponse,
  TasksResponse,
} from "./types";

function encode(segment: string): string {
  return encodeURIComponent(segment);
}

async function checked(response: Response, what: string): Promise<Response> {
  if (response.ok) return response;
  if (response.status === 401) {
    // why: reloading prompts a revoked or unpaired phone for a new pairing code.
    location.reload();
  }
  const body = await response.text().catch(() => "");
  throw new Error(`${what} failed (${response.status}): ${body}`);
}

async function getJson<T>(path: string): Promise<T> {
  const response = await fetch(path, { credentials: "same-origin" });
  const ok = await checked(response, path);
  return (await ok.json()) as T;
}

async function postJson(path: string, body: unknown): Promise<void> {
  const response = await fetch(path, {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  await checked(response, path);
}

export async function checkSignedIn(): Promise<boolean> {
  const me = await fetch("/api/devices/me", { credentials: "same-origin" });
  if (me.ok) return true;
  const open = await fetch("/api/agents", { credentials: "same-origin" });
  return open.ok;
}

export async function getTasks(): Promise<OrchTask[]> {
  const data = await getJson<TasksResponse>("/api/orchestrator/tasks");
  return data.tasks ?? [];
}

export async function getTask(id: string): Promise<TaskDetailResponse> {
  return getJson<TaskDetailResponse>(`/api/orchestrator/tasks/${encode(id)}`);
}

export async function sendMessage(id: string, content: string): Promise<void> {
  await postJson(`/api/orchestrator/tasks/${encode(id)}/send`, { content });
}

export async function resolveDecision(id: string, body: ResolveDecisionBody): Promise<void> {
  await postJson(`/api/orchestrator/decisions/${encode(id)}/resolve`, body);
}

export async function getPermissions(): Promise<PermissionRequestEvent[]> {
  return getJson<PermissionRequestEvent[]>("/api/permissions");
}

export async function respondPermission(id: string, optionId: string | null): Promise<void> {
  const body: PermissionDecisionReq = {
    outcome: optionId !== null ? "selected" : "cancelled",
    option_id: optionId,
  };
  await postJson(`/api/permissions/${encode(id)}/respond`, body);
}

function socketUrl(): string {
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  return `${scheme}://${location.host}/api/ws`;
}

export function listenEvents(onEvent: (event: ServerEvent | null) => void): () => void {
  let stopped = false;
  let delay = 500;
  let socket: WebSocket | null = null;
  let timer: number | null = null;

  const schedule = () => {
    if (stopped) return;
    timer = window.setTimeout(connect, delay);
    delay = Math.min(delay * 2, 10_000);
  };

  const connect = () => {
    if (stopped) return;
    let opened = false;
    try {
      socket = new WebSocket(socketUrl());
    } catch {
      schedule();
      return;
    }

    socket.addEventListener("open", () => {
      opened = true;
      delay = 500;
      onEvent(null);
    });

    socket.addEventListener("message", (message) => {
      if (typeof message.data !== "string") return;
      try {
        const parsed = JSON.parse(message.data) as ServerEvent;
        onEvent(parsed);
      } catch {
        return;
      }
    });

    socket.addEventListener("close", () => {
      socket = null;
      if (!opened && !stopped) {
        void checkSignedIn()
          .then((ok) => {
            if (!ok) location.reload();
          })
          .catch(() => {});
      }
      schedule();
    });
  };

  connect();

  return () => {
    stopped = true;
    if (timer !== null) window.clearTimeout(timer);
    if (socket) socket.close();
  };
}
