/**
 * Injected into a mockup preview that is connected to a sandbox, before the mock's own scripts.
 * Bundled on its own as a classic script for an opaque-origin frame, where storage and cookies throw.
 */
import { api, setApiConnection } from './api';
import { wsClient } from './ws';

declare global {
  interface Window {
    __ROGER_SANDBOX__?: { baseUrl: string; token: string };
    roger?: { api: typeof api; ws: typeof wsClient; ready: Promise<void> };
  }
}

const sandbox = window.__ROGER_SANDBOX__;
if (sandbox) {
  setApiConnection(sandbox.baseUrl, sandbox.token);
  wsClient.connect();
  window.roger = { api, ws: wsClient, ready: Promise.resolve() };
}
