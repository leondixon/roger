import { api } from '../api';
import { wsClient } from '../ws';
import type { TerminalSessionInfo } from '../types';

type OutputListener = (chunk: Uint8Array) => void;

function decodeBase64Bytes(b64: string): Uint8Array {
  const binary = atob(b64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

class TerminalStore {
  sessions = $state<TerminalSessionInfo[]>([]);

  private outputListeners = new Map<string, Set<OutputListener>>();
  private wsBound = false;

  constructor() {
    this.bindWs();
  }

  private bindWs() {
    if (this.wsBound) return;
    this.wsBound = true;
    wsClient.onEvent((event) => {
      if (event.type === 'terminal:output') {
        const listeners = this.outputListeners.get(event.payload.id);
        if (!listeners || listeners.size === 0) return;
        let bytes: Uint8Array;
        try {
          bytes = decodeBase64Bytes(event.payload.data_b64);
        } catch {
          return;
        }
        for (const fn of listeners) {
          try {
            fn(bytes);
          } catch {
            // isolate listener errors
          }
        }
      } else if (event.type === 'terminal:exit') {
        const { id, exit_code } = event.payload;
        this.sessions = this.sessions.map((s) =>
          s.id === id ? { ...s, status: 'exited', exit_code } : s
        );
      }
    });
  }

  subscribeOutput(sessionId: string, listener: OutputListener): () => void {
    this.bindWs();
    let set = this.outputListeners.get(sessionId);
    if (!set) {
      set = new Set();
      this.outputListeners.set(sessionId, set);
    }
    set.add(listener);
    return () => {
      const current = this.outputListeners.get(sessionId);
      if (!current) return;
      current.delete(listener);
      if (current.size === 0) {
        this.outputListeners.delete(sessionId);
      }
    };
  }

  getSession(id: string | null): TerminalSessionInfo | null {
    if (!id) return null;
    return this.sessions.find((s) => s.id === id) ?? null;
  }

  /** Registers a PTY session for a script artifact. */
  registerSession(info: TerminalSessionInfo): void {
    this.bindWs();
    this.sessions = [...this.sessions.filter((s) => s.id !== info.id), info];
  }

  sendInput(sessionId: string, data: string): void {
    if (!wsClient.sendTerminalInput(sessionId, data)) {
      void api.writeTerminalInput(sessionId, data).catch(() => {});
    }
  }

  resize(sessionId: string, cols: number, rows: number): void {
    const c = Math.max(10, Math.min(500, Math.floor(cols)));
    const r = Math.max(2, Math.min(200, Math.floor(rows)));
    if (!wsClient.sendTerminalResize(sessionId, c, r)) {
      void api.resizeTerminal(sessionId, c, r).catch(() => {});
    }
  }

  async closeSession(sessionId: string): Promise<void> {
    this.sessions = this.sessions.filter((s) => s.id !== sessionId);
    try {
      await api.deleteTerminal(sessionId);
    } catch {
      // session may already be gone
    }
  }
}

export const terminalStore = new TerminalStore();
