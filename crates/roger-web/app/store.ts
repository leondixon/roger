import * as api from "./api";
import type { OrchEvent, OrchTask, PermissionRequestEvent, ServerEvent } from "./types";

export type StoreListener = () => void;

export function routeFromHash(): string | null {
  const hash = location.hash;
  if (!hash.startsWith("#/t/")) return null;
  try {
    const id = decodeURIComponent(hash.slice(4));
    return id.length > 0 ? id : null;
  } catch {
    return null;
  }
}

export function openThread(id: string | null): void {
  location.hash = id ? `#/t/${encodeURIComponent(id)}` : "#/";
}

export class Store {
  tasks: OrchTask[] = [];
  loaded = false;
  error: string | null = null;
  permissions: PermissionRequestEvent[] = [];
  activity = new Map<string, string>();
  changedId = "";
  changedSeq = 0;
  route: string | null = routeFromHash();

  private listeners = new Set<StoreListener>();

  subscribe(listener: StoreListener): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  private emit(): void {
    for (const listener of this.listeners) {
      listener();
    }
  }

  start(): () => void {
    const onHash = () => {
      const next = routeFromHash();
      if (next !== this.route) {
        this.route = next;
        this.emit();
      }
    };
    window.addEventListener("hashchange", onHash);
    void this.refreshTasks();
    void this.refreshPermissions();
    const stopSocket = api.listenEvents((event) => this.onEvent(event));
    return () => {
      window.removeEventListener("hashchange", onHash);
      stopSocket();
    };
  }

  async refreshTasks(): Promise<void> {
    try {
      this.tasks = await api.getTasks();
      this.error = null;
    } catch (err) {
      this.error = err instanceof Error ? err.message : String(err);
    }
    this.loaded = true;
    this.emit();
  }

  async refreshPermissions(): Promise<void> {
    try {
      this.permissions = await api.getPermissions();
      this.emit();
    } catch {
      return;
    }
  }

  touch(taskId: string): void {
    this.changedId = taskId;
    this.changedSeq += 1;
    this.emit();
  }

  private upsert(task: OrchTask): void {
    const index = this.tasks.findIndex((t) => t.id === task.id);
    if (index >= 0) {
      this.tasks[index] = task;
    } else {
      this.tasks.unshift(task);
    }
    this.touch(task.id);
  }

  private applyOrchEvent(event: OrchEvent): void {
    switch (event.kind) {
      case "task_created":
      case "task_updated":
        if ("task" in event) this.upsert(event.task);
        break;
      case "task_progress":
        if ("task_id" in event && "activity" in event && event.activity) {
          this.activity.set(event.task_id, event.activity);
          this.emit();
        }
        break;
      case "task_deleted":
        if ("task_id" in event) {
          this.tasks = this.tasks.filter((t) => t.id !== event.task_id);
          this.emit();
        }
        break;
      case "task_turn_finished":
      case "task_completed":
      case "task_failed":
      case "task_cancelled":
        if ("task_id" in event) {
          this.activity.delete(event.task_id);
          this.touch(event.task_id);
          void this.refreshTasks();
        }
        break;
      case "decision_requested":
      case "decision_updated":
      case "decision_resolved":
        if ("decision" in event) {
          this.touch(event.decision.task_id);
          void this.refreshTasks();
        }
        break;
      case "permission_requested":
      case "permission_resolved":
        void this.refreshPermissions();
        break;
      default:
        break;
    }
  }

  private onEvent(event: ServerEvent | null): void {
    if (event === null) {
      void this.refreshTasks();
      void this.refreshPermissions();
      if (this.route) {
        this.touch(this.route);
      }
      return;
    }
    if (event.type === "orchestrator:event" && event.payload) {
      this.applyOrchEvent(event.payload as OrchEvent);
    } else if (event.type === "permission:requested" || event.type === "permission:resolved") {
      void this.refreshPermissions();
    }
  }
}
