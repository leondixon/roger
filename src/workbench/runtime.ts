import { addApiCallListener, api, type ApiCall } from '../lib/api';
import { store } from '../lib/stores/app.svelte';
import { linearPaneStore } from '../lib/stores/linearPane.svelte';
import { orchestratorStore } from '../lib/stores/orchestrator.svelte';
import { slackThreadsStore } from '../lib/stores/slackThreads.svelte';
import type {
  OrchArtifact,
  OrchTask,
  OrchTaskStatus,
  Project,
  ServerWsEvent
} from '../lib/types';
import { wsClient } from '../lib/ws';
import type {
  SandboxContext,
  SandboxDecisionMatch,
  SandboxReviewMatch,
  WorkbenchLogEntry,
  WorkbenchNeed
} from './types';

export const MAX_LOG_ENTRIES = 200;

export interface WorkbenchRuntimeSnapshot {
  ready: boolean;
  revision: number;
  wsConnected: boolean;
  reseeding: boolean;
  logs: WorkbenchLogEntry[];
}

function summarizeWsEvent(event: ServerWsEvent): string {
  if (event.type === 'orchestrator:event') {
    const payload = event.payload as { kind?: string; task_id?: string; task?: { id?: string } };
    const kind = payload?.kind ?? 'event';
    const taskId = payload?.task_id ?? payload?.task?.id;
    return taskId ? `orchestrator:${kind} (${taskId.slice(0, 8)})` : `orchestrator:${kind}`;
  }
  return event.type;
}

export class WorkbenchRuntime {
  private readyFlag = false;
  private revisionCount = 0;
  private wsConnectedFlag = wsClient.isConnected;
  private reseedingFlag = false;
  private logSeq = 0;
  private logEntries: WorkbenchLogEntry[] = [];
  private storeInitialized = false;
  private storeInitPromise: Promise<void> | null = null;
  private loadedNeeds = new Set<WorkbenchNeed>();
  private changeListeners = new Set<(snapshot: WorkbenchRuntimeSnapshot) => void>();
  private unsubscribers: Array<() => void> = [];

  readonly sandbox: SandboxContext;

  constructor() {
    const self = this;
    this.sandbox = {
      store,
      orchestrator: orchestratorStore,
      linear: linearPaneStore,
      slack: slackThreadsStore,
      api,
      ws: wsClient,
      get ready() {
        return self.readyFlag;
      },
      get revision() {
        return self.revisionCount;
      },
      project(): Project | undefined {
        return store.projects[0];
      },
      tasks(): OrchTask[] {
        return orchestratorStore.tasks;
      },
      taskByStatus(status: OrchTaskStatus): OrchTask | undefined {
        return orchestratorStore.tasks.find((t) => t.status === status);
      },
      taskByTitle(substr: string): OrchTask | undefined {
        const needle = substr.toLowerCase();
        return orchestratorStore.tasks.find((t) => t.title.toLowerCase().includes(needle));
      },
      decisionByKind(kind: 'plan' | 'decision'): SandboxDecisionMatch | undefined {
        for (const decision of orchestratorStore.decisions) {
          if (decision.status !== 'pending') continue;
          const matches =
            kind === 'plan'
              ? decision.kind === 'plan'
              : (decision.kind ?? 'decision') !== 'plan';
          if (!matches) continue;
          const task = orchestratorStore.tasks.find((t) => t.id === decision.task_id);
          if (!task) continue;
          return {
            decision,
            task,
            artifacts: self.artifactsFor(decision.task_id)
          };
        }
        return undefined;
      },
      reviewTask(): SandboxReviewMatch | undefined {
        const readyTasks = orchestratorStore.tasks.filter((t) => t.status === 'ready_to_ship');
        const task =
          readyTasks.find((t) => t.title.toLowerCase().includes('discount')) ??
          readyTasks.find((t) => Boolean(t.worktree_path)) ??
          readyTasks[0];
        if (!task) return undefined;
        return {
          task,
          artifacts: self.artifactsFor(task.id)
        };
      },
      artifactsFor(taskId: string): OrchArtifact[] {
        return self.artifactsFor(taskId);
      },
      logAction(name: string, detail?: unknown): void {
        self.appendLog({
          kind: 'action',
          summary: name,
          detail
        });
      },
      reseed(): Promise<void> {
        return self.reseed();
      }
    };

    this.unsubscribers.push(
      addApiCallListener((call: ApiCall) => {
        this.appendLog({
          kind: 'api',
          summary: `${call.method} ${call.path}`,
          status: call.status,
          durationMs: call.durationMs,
          detail: call.message ? { message: call.message } : undefined
        });
      }),
      wsClient.onEvent((event: ServerWsEvent) => {
        this.appendLog({
          kind: 'ws',
          summary: summarizeWsEvent(event),
          detail: event.payload
        });
      }),
      wsClient.onStatus((connected: boolean) => {
        this.wsConnectedFlag = connected;
        this.emit();
      })
    );
  }

  getSnapshot(): WorkbenchRuntimeSnapshot {
    return {
      ready: this.readyFlag,
      revision: this.revisionCount,
      wsConnected: this.wsConnectedFlag,
      reseeding: this.reseedingFlag,
      logs: this.logEntries
    };
  }

  onChange(listener: (snapshot: WorkbenchRuntimeSnapshot) => void): () => void {
    this.changeListeners.add(listener);
    listener(this.getSnapshot());
    return () => {
      this.changeListeners.delete(listener);
    };
  }

  artifactsFor(taskId: string): OrchArtifact[] {
    return orchestratorStore.artifacts.filter((a) => a.task_id === taskId);
  }

  private async ensureStoreInit(): Promise<void> {
    if (this.storeInitialized) return;
    if (!this.storeInitPromise) {
      this.storeInitPromise = (async () => {
        await store.init();
        this.storeInitialized = true;
        this.loadedNeeds.add('store');
      })().finally(() => {
        this.storeInitPromise = null;
      });
    }
    await this.storeInitPromise;
  }

  async ensureNeeds(needs: readonly WorkbenchNeed[] = []): Promise<void> {
    if (needs.length === 0) {
      this.readyFlag = true;
      this.emit();
      return;
    }

    await this.ensureStoreInit();

    const tasks: Promise<unknown>[] = [];
    if (needs.includes('orchestrator')) {
      this.loadedNeeds.add('orchestrator');
      tasks.push(orchestratorStore.refresh());
    }
    if (needs.includes('linear')) {
      this.loadedNeeds.add('linear');
      tasks.push(linearPaneStore.refresh({ force: true }));
    }
    if (needs.includes('slack')) {
      this.loadedNeeds.add('slack');
      tasks.push(slackThreadsStore.load());
    }

    if (tasks.length > 0) {
      await Promise.all(tasks);
    }

    this.readyFlag = true;
    this.emit();
  }

  resetTransientUiState(): void {
    store.projectModalOpen = false;
    store.editingProject = null;
    store.settingsOpen = false;
    store.searchOpen = false;
    store.closeLightbox();
    orchestratorStore.modalTarget = null;
    orchestratorStore.threadsDrawerOpen = false;
    orchestratorStore.artifactsListOpen = false;
    orchestratorStore.activeCardKey = null;
    orchestratorStore.blockedCardTaskId = null;
    orchestratorStore.selectedTaskId = null;
    linearPaneStore.drawerOpen = false;
    slackThreadsStore.drawerOpen = false;
  }

  async reseed(): Promise<void> {
    if (this.reseedingFlag) return;
    this.reseedingFlag = true;
    this.emit();

    try {
      await this.ensureStoreInit();
      await api.reseedSandbox();

      const [projects, settings] = await Promise.all([api.listProjects(), api.getSettings()]);
      store.projects = projects;
      store.settings = { ...store.settings, ...settings };

      const refreshes: Promise<unknown>[] = [
        store.refreshPermissions(),
        orchestratorStore.refresh()
      ];
      if (this.loadedNeeds.has('linear')) {
        refreshes.push(linearPaneStore.refresh({ force: true }));
      }
      if (this.loadedNeeds.has('slack')) {
        refreshes.push(slackThreadsStore.load());
      }
      await Promise.all(refreshes);

      this.resetTransientUiState();
      this.revisionCount += 1;
      this.readyFlag = true;
      this.appendLog({
        kind: 'system',
        summary: 'Sandbox reseeded'
      });
    } catch (e: unknown) {
      const message = e instanceof Error ? e.message : 'Failed to reseed sandbox';
      this.appendLog({
        kind: 'system',
        summary: 'Sandbox reseed failed',
        detail: { message }
      });
      throw e;
    } finally {
      this.reseedingFlag = false;
      this.emit();
    }
  }

  clearLogs(): void {
    this.logEntries = [];
    this.emit();
  }

  dispose(): void {
    for (const unsub of this.unsubscribers) {
      unsub();
    }
    this.unsubscribers = [];
    this.changeListeners.clear();
  }

  private appendLog(entry: Omit<WorkbenchLogEntry, 'id' | 'ts'>): void {
    const next: WorkbenchLogEntry = {
      id: ++this.logSeq,
      ts: Date.now(),
      ...entry
    };
    const combined = [next, ...this.logEntries];
    this.logEntries =
      combined.length > MAX_LOG_ENTRIES ? combined.slice(0, MAX_LOG_ENTRIES) : combined;
    this.emit();
  }

  private emit(): void {
    const snap = this.getSnapshot();
    for (const listener of this.changeListeners) {
      listener(snap);
    }
  }
}
