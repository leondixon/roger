import { api, ApiError } from './api';
import type { Sandbox } from './types';

const POLL_MS = 500;
const HEARTBEAT_MS = 60_000;
const MAX_POLL_FAILURES = 20;
const GONE_NOTICE = 'The sandbox stopped, so the preview is no longer connected.';

export interface SandboxState {
  phase: 'hidden' | 'idle' | 'starting' | 'ready' | 'failed';
  /** Sandbox the preview is connected to. `load` changes whenever the preview must reload. */
  connection: { id: string; load: number } | null;
  modelAvailable: boolean;
  error: string | null;
  notice: string | null;
}

export const HIDDEN_SANDBOX: SandboxState = {
  phase: 'hidden',
  connection: null,
  modelAvailable: true,
  error: null,
  notice: null
};

export type SandboxClient = Pick<
  typeof api,
  | 'listSandboxes'
  | 'createSandbox'
  | 'getSandbox'
  | 'resetSandbox'
  | 'heartbeatSandbox'
  | 'deleteSandbox'
>;

function isGone(err: unknown): boolean {
  return err instanceof ApiError && err.status === 404;
}

function message(err: unknown, fallback: string): string {
  return err instanceof Error && err.message ? err.message : fallback;
}

/**
 * State of the sandbox behind one artifact's preview. Use one session per artifact and `dispose`
 * it when the canvas closes; the sandbox itself keeps running until stopped or idle.
 */
export function createSandboxSession(options: {
  artifactId: string;
  onChange: (state: SandboxState) => void;
  client?: SandboxClient;
}) {
  const { artifactId, onChange, client = api } = options;
  let state = HIDDEN_SANDBOX;
  let sandboxId: string | null = null;
  let timer: ReturnType<typeof setTimeout> | null = null;
  // Bumped by every user action and lost sandbox, so late responses to older requests are ignored.
  let run = 0;
  let loads = 0;
  let disposed = false;

  const stale = (token: number) => disposed || token !== run;

  function set(patch: Partial<SandboxState>) {
    state = { ...state, ...patch };
    onChange(state);
  }

  function clearTimer() {
    if (timer) clearTimeout(timer);
    timer = null;
  }

  function schedule(task: () => Promise<void>, ms: number) {
    clearTimer();
    timer = setTimeout(() => {
      timer = null;
      void task();
    }, ms);
  }

  function nextRun(): number {
    clearTimer();
    return ++run;
  }

  function toIdle(notice: string | null = null) {
    sandboxId = null;
    set({ phase: 'idle', connection: null, error: null, notice });
  }

  function fail(error: string) {
    set({ phase: 'failed', connection: null, error, notice: null });
  }

  function lost() {
    nextRun();
    toIdle(GONE_NOTICE);
  }

  function apply(sandbox: Sandbox, token: number) {
    sandboxId = sandbox.id;
    if (sandbox.status === 'failed') {
      clearTimer();
      fail(sandbox.error || 'The sandbox could not start.');
      return;
    }
    if (sandbox.status === 'starting') {
      set({ phase: 'starting', error: null, notice: null });
      schedule(() => poll(sandbox.id, token, 0), POLL_MS);
      return;
    }
    set({
      phase: 'ready',
      connection: { id: sandbox.id, load: ++loads },
      modelAvailable: sandbox.model_available,
      error: null,
      notice: null
    });
    schedule(() => beat(sandbox.id, token), HEARTBEAT_MS);
  }

  async function poll(id: string, token: number, failures: number) {
    try {
      const sandbox = await client.getSandbox(id);
      if (!stale(token)) apply(sandbox, token);
    } catch (err) {
      if (stale(token)) return;
      if (isGone(err)) lost();
      else if (failures + 1 >= MAX_POLL_FAILURES) fail(message(err, 'Could not reach the sandbox.'));
      else schedule(() => poll(id, token, failures + 1), POLL_MS);
    }
  }

  async function beat(id: string, token: number) {
    try {
      await client.heartbeatSandbox(id);
      // A heartbeat says nothing about health, so read the status too.
      const sandbox = await client.getSandbox(id);
      if (stale(token)) return;
      if (sandbox.status !== 'ready') return apply(sandbox, token);
      set({ modelAvailable: sandbox.model_available });
    } catch (err) {
      if (stale(token)) return;
      if (isGone(err)) return lost();
    }
    schedule(() => beat(id, token), HEARTBEAT_MS);
  }

  return {
    get state() {
      return state;
    },

    /** Reconnects to a sandbox already running for this artifact. */
    async init() {
      const token = run;
      try {
        const list = await client.listSandboxes();
        if (stale(token) || !list.supported) return;
        const own = list.sandboxes.filter((s) => s.artifact_id === artifactId);
        const existing =
          own.find((s) => s.status === 'ready') ??
          own.find((s) => s.status === 'starting') ??
          own[0];
        if (!existing) return toIdle();
        apply(existing, token);
        // Reopening the canvas counts as use; don't let the idle stop win the first minute.
        if (existing.status === 'ready') {
          void client.heartbeatSandbox(existing.id).catch(() => {});
        }
      } catch {
        // A backend without sandboxes keeps the button hidden.
      }
    },

    /** Also "Try again" after a failure. */
    async start() {
      if (state.phase !== 'idle' && state.phase !== 'failed') return;
      const token = nextRun();
      const failedId = state.phase === 'failed' ? sandboxId : null;
      sandboxId = null;
      set({ phase: 'starting', connection: null, error: null, notice: null });
      try {
        if (failedId) await client.deleteSandbox(failedId).catch(() => {});
        if (stale(token)) return;
        const sandbox = await client.createSandbox(artifactId);
        if (!stale(token)) apply(sandbox, token);
      } catch (err) {
        if (!stale(token)) fail(message(err, 'The sandbox could not start.'));
      }
    },

    async reset() {
      const id = sandboxId;
      if (state.phase !== 'ready' || !id) return;
      const token = nextRun();
      set({ phase: 'starting' });
      try {
        const sandbox = await client.resetSandbox(id);
        if (!stale(token)) apply(sandbox, token);
      } catch (err) {
        if (stale(token)) return;
        if (isGone(err)) lost();
        else fail(message(err, 'The sandbox could not be reset.'));
      }
    },

    async stop() {
      const id = sandboxId;
      if (!id) return;
      const token = nextRun();
      toIdle();
      try {
        await client.deleteSandbox(id);
      } catch (err) {
        if (stale(token) || isGone(err)) return;
        set({ notice: 'Could not stop the sandbox. It stops by itself after 30 minutes.' });
      }
    },

    /** Closes a failure or a notice. */
    dismiss() {
      if (state.phase === 'failed') {
        const id = sandboxId;
        nextRun();
        toIdle();
        if (id) void client.deleteSandbox(id).catch(() => {});
      } else if (state.notice) {
        set({ notice: null });
      }
    },

    dispose() {
      disposed = true;
      clearTimer();
    }
  };
}

export type SandboxSession = ReturnType<typeof createSandboxSession>;
