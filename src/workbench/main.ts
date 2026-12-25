import { mount } from 'svelte';
import '../app.css';
import { initMermaidObserver } from '../lib/mermaid';
import WorkbenchApp from './WorkbenchApp.svelte';

interface WorkbenchEnvPayload {
  baseUrl?: string;
  token?: string;
}

async function hydrateWorkbenchEnv(): Promise<void> {
  if (window.rogerDesktop) return;
  try {
    const res = await fetch('/@roger-workbench-env.json', { cache: 'no-store' });
    if (!res.ok) return;
    const env = (await res.json()) as WorkbenchEnvPayload;
    if (env && typeof env.baseUrl === 'string' && env.baseUrl.length > 0) {
      (window as unknown as { __ROGER_WORKBENCH__?: WorkbenchEnvPayload }).__ROGER_WORKBENCH__ = {
        baseUrl: env.baseUrl,
        token: typeof env.token === 'string' ? env.token : ''
      };
    }
  } catch {
    return;
  }
}

async function bootstrap(): Promise<void> {
  await hydrateWorkbenchEnv();
  const target = document.getElementById('workbench');
  if (!target) return;
  mount(WorkbenchApp, { target });
  initMermaidObserver();
}

void bootstrap();
