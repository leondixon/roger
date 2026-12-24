import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import type { AppSettings, ProviderLimitsStatus, SetupEngine } from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'orchestration-card-'));
let app: typeof import('./fixtures/orchestrationCard');

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/orchestrationCard.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  globalThis.fetch = (async () => Response.json({ error: 'offline' }, { status: 503 })) as any;
  app = await import(join(outdir, 'orchestrationCard.js'));
}, 60_000);

afterAll(async () => {
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

function engine(id: string, models: [string, string][]): SetupEngine {
  return {
    id,
    name: id === 'claude' ? 'Claude Code' : 'Gemini',
    builtin: true,
    state: 'ready',
    detail: '',
    version: null,
    action_tool_id: null,
    install: null,
    can_sign_in: false,
    installing: false,
    last_error: null,
    models: models.map(([modelId, name]) => ({ id: modelId, name, provider: id })),
    default_model: models[0][0],
    orchestrator_model: null
  };
}

const engines = [
  engine('claude', [
    ['opus', 'Claude Opus 5.6'],
    ['sonnet', 'Claude Sonnet 5.6']
  ]),
  engine('agy', [
    ['gemini-neon-high', 'Gemini 4 Neon (High)'],
    ['gemini-neon-low', 'Gemini 4 Neon (Low)'],
    ['gemini-helium-high', 'Gemini 4 Helium (High)'],
    ['gemini-helium-low', 'Gemini 4 Helium (Low)']
  ])
];

const neon = { agent: 'agy', model: 'gemini-neon-high' };
const idle = {
  exhausted: false,
  in_credit_usage: false,
  reason: null,
  resets_at: null,
  detected_at: null
};

const limited: ProviderLimitsStatus = {
  auto_switch: true,
  claude: { ...idle, exhausted: true, in_credit_usage: true },
  antigravity: idle,
  active_profile: 'claude_limit',
  all_exhausted: false,
  effective: {
    dispatcher: neon,
    main: neon,
    build: neon,
    sub: neon,
    chat: neon,
    modeling_3d: neon
  },
  defaults: {
    claude_limit: {
      dispatcher: neon,
      main: neon,
      build: neon,
      sub: neon,
      chat: neon,
      modeling_3d: neon
    },
    antigravity_limit: null
  }
};

async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    app.flushSync();
  }
}

const buttons = () => Array.from(document.querySelectorAll('button'));
const button = (name: string) => buttons().find((b) => b.textContent?.trim() === name);

describe('Orchestration card', () => {
  test('edits and resets a fallback profile while it is active', async () => {
    const { api, store, mount, unmount, SettingsSearch, ProvidersSettingsSection } = app;
    const patches: Partial<AppSettings>[] = [];
    let saved = { ...store.settings };
    api.getSetupStatus = async () => ({ ready: true, homebrew: true, tools: [], engines });
    api.getProviderLimits = async () => limited;
    api.patchSettings = async (patch) => {
      patches.push(patch);
      saved = { ...saved, ...patch };
      return saved;
    };
    store.settingsTab = 'providers';

    const view = mount(ProvidersSettingsSection, {
      target: document.body,
      props: { search: new SettingsSearch(), onOpen: () => {} }
    });
    await settle();

    expect(document.body.textContent).toContain(
      'Active now: using “If Claude runs out” models. Claude is on credits.'
    );
    expect(button('Check now')).toBeDefined();
    const tabs = Array.from(
      document.querySelectorAll<HTMLButtonElement>(
        'section[aria-labelledby="orch-settings-card-title"] [role="radio"]'
      )
    );
    expect(tabs.map((t) => t.textContent?.trim())).toEqual([
      'All available',
      'If Claude runs out',
      'If Antigravity runs out'
    ]);
    expect(tabs[0].getAttribute('aria-checked')).toBe('true');
    expect(tabs[1].getAttribute('aria-label')).toBe('If Claude runs out, active now');
    expect(document.querySelector('#orch-main-model-trigger')).not.toBeNull();

    tabs[1].click();
    await settle();
    expect(document.body.textContent).toContain('Smart defaults');
    expect(document.querySelector('#orch-main-model-trigger')).toBeNull();

    document.querySelector<HTMLButtonElement>('#orch-claude-limit-dispatcher-model-trigger')!.click();
    await settle();
    const options = Array.from(document.querySelectorAll<HTMLElement>('[role="option"]'));
    expect(options.some((o) => o.textContent?.includes('Claude'))).toBe(false);
    options.find((o) => o.textContent?.includes('Helium'))!.click();
    await settle();
    expect(patches).toEqual([
      { fallback_on_claude_limit: { dispatcher: { agent: 'agy', model: 'gemini-helium-high' } } }
    ]);
    expect(document.body.textContent).toContain('Customized');

    button('Reset to smart defaults')!.click();
    await settle();
    expect(patches.at(-1)).toEqual({ fallback_on_claude_limit: {} });
    expect(document.body.textContent).toContain('Smart defaults');

    tabs[2].click();
    await settle();
    expect(document.body.textContent).toContain(
      'No other engine is ready. Connect one to choose fallback models.'
    );
    await unmount(view);
  });
});
