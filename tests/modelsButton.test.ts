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

  test('applies built-in presets and creates, updates, and deletes custom presets', async () => {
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
      orchestration_dispatcher_agent: 'claude',
      orchestration_dispatcher_model: 'sonnet-low',
      orchestration_main_agent: 'claude',
      orchestration_main_model: 'opus-high',
      orchestration_build_agent: 'claude',
      orchestration_build_model: 'opus-orchestrator-high',
      orchestration_sub_agent: 'claude',
      orchestration_sub_model: 'sonnet-medium',
      orchestration_modeling_3d_agent: 'claude',
      orchestration_modeling_3d_model: 'opus-medium',
      orchestration_build_writers: {},
      model_presets: []
    };
    store.setupStatus = null;
    await store.refreshSetupStatus();
    store.openSetup('models');
    const modal = mount(SetupModal, { target: document.body });
    await settle();

    const presetTrigger = () =>
      document.querySelector<HTMLButtonElement>('#setup-preset-trigger')!;
    const presetPopover = () => document.querySelector<HTMLElement>('#setup-preset-popover');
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
    const openPresets = async () => {
      presetTrigger().click();
      await settle();
      return presetPopover()!;
    };
    const popoverButton = (name: string) =>
      Array.from(presetPopover()!.querySelectorAll<HTMLButtonElement>('button')).find(
        (b) => b.textContent?.trim() === name
      );

    expect(presetTrigger()).not.toBeNull();
    let popover = await openPresets();
    const optionNames = Array.from(popover.querySelectorAll('.preset-option-name')).map((el) =>
      el.textContent?.trim()
    );
    expect(optionNames).toEqual(['Claude', 'Gemini', 'Hybrid']);

    popover
      .querySelectorAll<HTMLButtonElement>('.preset-option')[2]
      .click();
    await settle();

    expect(presetTrigger().textContent?.trim()).toBe('Hybrid');
    expect(triggerText('dispatcher-model')).toBe('Gemini 4 Helium');
    expect(triggerText('main-model')).toBe('Claude Opus 5.6');
    expect(triggerText('main-effort')).toBe('Medium');
    expect(triggerText('build-model')).toBe('Orchestrator (Neon)');
    expect(triggerText('sub-model')).toBe('Gemini 4 Helium');

    await choose('dispatcher-model', 'Claude Sonnet 5.6');
    expect(presetTrigger().textContent?.trim()).toBe('Custom');

    popover = await openPresets();
    popoverButton('Create preset…')!.click();
    await settle();
    const nameInput = popover.querySelector<HTMLInputElement>('input[aria-label="Preset name"]')!;
    nameInput.value = 'My Fast Setup';
    nameInput.dispatchEvent(new Event('input', { bubbles: true }));
    await settle();
    popover.querySelector<HTMLButtonElement>('button[type="submit"]')!.click();
    await settle();

    expect(patches).toHaveLength(1);
    const createdPresets = patches[0].model_presets as Array<Record<string, any>>;
    expect(createdPresets).toHaveLength(1);
    expect(createdPresets[0]).toMatchObject({
      name: 'My Fast Setup',
      dispatcher: { agent: 'claude' },
      main: { agent: 'claude' },
      build: { agent: 'agy', model: 'gemini-pro-orchestrator-neon' },
      sub: { agent: 'agy' }
    });
    const createdId = createdPresets[0].id;
    expect(presetTrigger().textContent?.trim()).toBe('My Fast Setup');

    await choose('sub-model', 'Claude Haiku 5.5');
    expect(presetTrigger().textContent?.replace(/\s+/g, ' ').trim()).toBe('My Fast Setup modified');

    popover = await openPresets();
    popoverButton('Update "My Fast Setup"')!.click();
    await settle();

    expect(patches).toHaveLength(2);
    const updatedPresets = patches[1].model_presets as Array<Record<string, any>>;
    expect(updatedPresets).toHaveLength(1);
    expect(updatedPresets[0]).toMatchObject({
      id: createdId,
      name: 'My Fast Setup',
      sub: { agent: 'claude' }
    });
    expect(updatedPresets[0].sub.model).toMatch(/haiku/i);
    expect(presetTrigger().textContent?.trim()).toBe('My Fast Setup');

    popover = await openPresets();
    popover
      .querySelector<HTMLButtonElement>('button[aria-label="Delete preset My Fast Setup"]')!
      .click();
    await settle();
    expect(popover.textContent).toContain('Delete "My Fast Setup"?');
    popoverButton('Delete')!.click();
    await settle();

    expect(patches).toHaveLength(3);
    expect(patches[2].model_presets).toEqual([]);
    expect(presetTrigger().textContent?.trim()).toBe('Custom');

    const modalSave = Array.from(document.querySelectorAll<HTMLButtonElement>('button')).find(
      (b) => b.textContent?.trim() === 'Save' && !presetPopover()?.contains(b)
    )!;
    modalSave.click();
    await settle();

    expect(patches).toHaveLength(4);
    expect(patches[3]).toMatchObject({
      orchestration_dispatcher_agent: 'claude',
      orchestration_main_agent: 'claude',
      orchestration_build_agent: 'agy',
      orchestration_build_model: 'gemini-pro-orchestrator-neon',
      orchestration_sub_agent: 'claude'
    });
    expect(String(patches[3].orchestration_sub_model)).toMatch(/haiku/i);

    await unmount(modal);
  });
});
