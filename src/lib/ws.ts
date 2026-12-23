import { getWsUrl } from './api';
import type { ServerWsEvent } from './types';

export type WsEventListener = (event: ServerWsEvent) => void;
export type WsStatusListener = (connected: boolean) => void;

export class RogerWsClient {
  private ws: WebSocket | null = null;
  private listeners = new Set<WsEventListener>();
  private statusListeners = new Set<WsStatusListener>();
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private pingTimer: ReturnType<typeof setInterval> | null = null;
  private reconnectAttempts = 0;
  private manualClose = false;
  private connected = false;

  get isConnected(): boolean {
    return this.connected;
  }

  onEvent(listener: WsEventListener): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  /** Send raw terminal keystrokes/input over the WS (`terminal:input`). */
  sendTerminalInput(id: string, data: string): boolean {
    return this.send('terminal:input', { id, data });
  }

  /** Resize a PTY terminal session over the WS (`terminal:resize`). */
  sendTerminalResize(id: string, cols: number, rows: number): boolean {
    return this.send('terminal:resize', { id, cols, rows });
  }

  onStatus(listener: WsStatusListener): () => void {
    this.statusListeners.add(listener);
    listener(this.connected);
    return () => {
      this.statusListeners.delete(listener);
    };
  }

  connect() {
    this.manualClose = false;
    if (
      this.ws &&
      (this.ws.readyState === WebSocket.OPEN || this.ws.readyState === WebSocket.CONNECTING)
    ) {
      return;
    }
    this.clearTimers();

    let url: string;
    try {
      url = getWsUrl();
    } catch {
      this.scheduleReconnect();
      return;
    }

    try {
      const socket = new WebSocket(url);
      this.ws = socket;

      socket.onopen = () => {
        this.reconnectAttempts = 0;
        this.setConnected(true);
        this.startPing();
      };

      socket.onmessage = (ev) => {
        if (typeof ev.data !== 'string') return;
        try {
          const parsed = JSON.parse(ev.data) as ServerWsEvent;
          if (!parsed || typeof parsed.type !== 'string') return;
          for (const listener of this.listeners) {
            try {
              listener(parsed);
            } catch {
              // isolate individual listener errors
            }
          }
        } catch {
          // ignore malformed WS frames
        }
      };

      socket.onerror = () => {
        // onclose handles reconnect
      };

      socket.onclose = () => {
        if (this.ws === socket) {
          this.ws = null;
        }
        this.setConnected(false);
        this.stopPing();
        if (!this.manualClose) {
          this.scheduleReconnect();
        }
      };
    } catch {
      this.scheduleReconnect();
    }
  }

  disconnect() {
    this.manualClose = true;
    this.clearTimers();
    if (this.ws) {
      try {
        this.ws.close();
      } catch {
        // ignore
      }
      this.ws = null;
    }
    this.setConnected(false);
  }

  send(type: string, payload?: unknown): boolean {
    if (!this.ws || this.ws.readyState !== WebSocket.OPEN) {
      return false;
    }
    try {
      const body = payload === undefined ? { type } : { type, payload };
      this.ws.send(JSON.stringify(body));
      return true;
    } catch {
      return false;
    }
  }

  private setConnected(val: boolean) {
    if (this.connected === val) return;
    this.connected = val;
    for (const listener of this.statusListeners) {
      try {
        listener(val);
      } catch {
        // ignore
      }
    }
  }

  private startPing() {
    this.stopPing();
    this.pingTimer = setInterval(() => {
      if (this.ws && this.ws.readyState === WebSocket.OPEN) {
        this.send('ping');
      }
    }, 25000);
  }

  private stopPing() {
    if (this.pingTimer) {
      clearInterval(this.pingTimer);
      this.pingTimer = null;
    }
  }

  private clearTimers() {
    this.stopPing();
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  private scheduleReconnect() {
    if (this.manualClose || this.reconnectTimer) return;
    const delay = Math.min(1000 * Math.pow(1.6, this.reconnectAttempts), 10000);
    this.reconnectAttempts += 1;
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      this.connect();
    }, delay);
  }
}

export const wsClient = new RogerWsClient();
