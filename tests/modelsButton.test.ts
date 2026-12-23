import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import type { SetupStatus } from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'models-button-'));
let app: typeof import('./fixtures/modelsButton');

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/modelsButton.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  globalThis.fetch = (async () => Response.json({ error: 'offline' }, { status: 503 })) as any;
  app = await import(join(outdir, 'modelsButton.js'));
}, 60_000);

afterAll(async () => {
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

const status: SetupStatus = {
  ready: true,
  homebrew: true,
  tools: [],
  engines: [
    {
      id: 'claude',
      name: 'Claude Code',
      builtin: true,
      state: 'ready',
      detail: '',
      version: null,
      action_tool_id: null,
      install: null,
      can_sign_in: false,
      installing: false,
      last_error: null,
      models: [],
      default_model: 'sonnet',
      orchestrator_model: null
    }
  ]
};

const gemini: SetupStatus['engines'][number] = {
  ...status.engines[0],
  id: 'agy',
  name: 'Gemini',
  default_model: 'gemini-neon-high',
  orchestrator_model: 'gemini-pro-orchestrator-neon',
  models: [
    ['gemini-neon-high', 'Gemini 4 Neon (High)'],
    ['gemini-helium-low', 'Gemini 4 Helium (Low)'],
    ['gemini-helium-high', 'Gemini 4 Helium (High)']
  ].map(([id, name]) => ({ id, name, provider: 'antigravity' }))
};

async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    app.flushSync();
  }
}

const button = (name: string) =>
  Array.from(document.querySelectorAll('button')).find((b) => b.textContent?.trim() === name);

describe('Models button', () => {
  test('sits next to Settings and opens the existing model picker', async () => {
    const { api, store, mount, unmount, OrchestratorView, SetupModal } = app;
    api.getSetupStatus = async () => status;
    store.ready = true;

    const view = mount(OrchestratorView, {
      target: document.body,
      props: { anchorToasts: () => {} } as any
    });
    await settle();

    const models = document.querySelector<HTMLButtonElement>('button[aria-label="Models"]')!;
    expect(models.previousElementSibling?.getAttribute('aria-label')).toBe('Settings');
    expect(models.className).toBe(models.previousElementSibling!.className);
    models.click();
    expect(store.setupOpen).toBe(true);
    expect(store.settingsOpen).toBe(false);

    const modal = mount(SetupModal, { target: document.body });
    await settle();
    expect(document.body.textContent).toContain('Choose your models');
    expect(document.querySelector('#setup-dispatcher-model-trigger')).not.toBeNull();
    expect(button('Save')).toBeDefined();

    store.setupOpen = false;
    await settle();
    store.openSetup();
    await settle();
    expect(document.body.textContent).toContain('Connect your AI engines');
    expect(document.querySelector('#setup-dispatcher-model-trigger')).toBeNull();

    store.setupOpen = false;
    await unmount(modal);

    const cluster = document.querySelector('.orch-bottom-left')!;
    expect(cluster.classList.contains('lifted')).toBe(false);
    store.devBackendStatus = {
      enabled: true,
      state: 'stale',
      changedFiles: [],
      error: null,
      lastReloadedAt: null
    };
    await settle();
    expect(cluster.classList.contains('lifted')).toBe(true);
    await unmount(view);
  });

  test('saves the lead and writer picked for Build', async () => {
    const { api, store, mount, unmount, SetupModal } = app;
    const patches: Record<string, unknown>[] = [];
    api.getSetupStatus = async () => ({ ...status, engines: [...status.engines, gemini] });
    api.patchSettings = async (patch) => {
      patches.push(patch);
      return { ...store.settings, ...patch };
    };
    store.setupStatus = null;
    await store.refreshSetupStatus();
    store.openSetup('models');
    const modal = mount(SetupModal, { target: document.body });
    await settle();

    const choose = async (menu: string, option: string) => {
      document.querySelector<HTMLButtonElement>(`#setup-${menu}-trigger`)!.click();
      await settle();
      Array.from(document.querySelectorAll<HTMLElement>(`#setup-${menu}-list [role="option"]`))
        .find((el) => el.querySelector('.menu-option-name')!.textContent === option)!
        .click();
      await settle();
    };
    await choose('build-model', 'Gemini 4 Neon');
    await choose('build-writer-model', 'Gemini 4 Helium');
    await choose('build-writer-effort', 'Low');
    expect(document.body.textContent).toContain('Neon leads approved plans and Helium writes the code.');

    button('Save')!.click();
    await settle();
    expect(patches[0]).toMatchObject({
      orchestration_build_agent: 'agy',
      orchestration_build_model: 'orchestrator:gemini-neon-high+gemini-helium-low',
      orchestration_build_writers: {
        'claude:opus': 'sonnet-high',
        'agy:neon': 'gemini-helium-low'
      }
    });
    await unmount(modal);
  });

  test('unlocks Orchestrator (Neon) writer picker and remembers each orchestrator choice', async () => {
    const { api, store, mount, unmount, SetupModal } = app;
    const patches: Record<string, unknown>[] = [];
    api.getSetupStatus = async () => ({ ...status, engines: [...status.engines, gemini] });
    api.patchSettings = async (patch) => {
      patches.push(patch);
      store.settings = { ...store.settings, ...patch };
      return store.settings;
    };
    store.settings = {
      ...store.settings,
      orchestration_build_agent: 'claude',
      orchestration_build_model: 'opus-orchestrator-high',
      orchestration_build_writers: {}
    };
    store.setupStatus = null;
    await store.refreshSetupStatus();
    store.openSetup('models');
    const modal = mount(SetupModal, { target: document.body });
    await settle();

    const triggerText = (menu: string) =>
      document.querySelector<HTMLButtonElement>(`#setup-${menu}-trigger`)?.textContent?.trim();
    const choose = async (menu: string, option: string) => {
      document.querySelector<HTMLButtonElement>(`#setup-${menu}-trigger`)!.click();
      await settle();
      Array.from(document.querySelectorAll<HTMLElement>(`#setup-${menu}-list [role="option"]`))
        .find((el) => el.querySelector('.menu-option-name')!.textContent === option)!
        .click();
      await settle();
    };

    await choose('build-writer-model', 'Claude Haiku 5.5');
    await choose('build-writer-effort', 'Low');

    await choose('build-model', 'Orchestrator (Neon)');
    const writerTrigger = document.querySelector<HTMLButtonElement>('#setup-build-writer-model-trigger')!;
    expect(writerTrigger.disabled).toBe(false);
    expect(triggerText('build-writer-model')).toBe('Helium (built in)');

    await choose('build-writer-model', 'Claude Sonnet 5.6');
    expect(triggerText('build-model')).toBe('Gemini 4 Neon');
    expect(triggerText('build-writer-model')).toBe('Claude Sonnet 5.6');

    await choose('build-model', 'Claude Opus 5.6');
    expect(triggerText('build-writer-model')).toBe('Claude Haiku 5.5');
    expect(triggerText('build-writer-effort')).toBe('Low');

    await choose('build-model', 'Orchestrator (Neon)');
    expect(triggerText('build-model')).toBe('Gemini 4 Neon');
    expect(triggerText('build-writer-model')).toBe('Claude Sonnet 5.6');

    button('Save')!.click();
    await settle();
    expect(patches[0]).toMatchObject({
      orchestration_build_agent: 'agy',
      orchestration_build_model: 'orchestrator:gemini-neon-high+sonnet-high',
      orchestration_build_writers: {
        'claude:opus': 'haiku-low',
        'agy:neon': 'sonnet-high'
      }
    });
    await unmount(modal);
  });
});
