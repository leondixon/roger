import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test } from 'bun:test';
import {
  accessPayload,
  connectView,
  isMcpSecretMessage,
  isSafeAuthUrl,
  looksLikeSecret,
  pinnedVersion,
  primaryAction,
  splitCommand,
  splitTarget
} from '../src/lib/mcpSetup';
import type { McpSetup, McpSetupCandidate } from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const URL_TARGET = 'https://mcp.linear.app/mcp/readonly';

function candidate(over: Partial<McpSetupCandidate> = {}): McpSetupCandidate {
  return {
    id: 'c1',
    source: 'registry',
    source_label: '',
    name: 'Linear',
    description: '',
    publisher: { kind: 'domain', name: 'linear.app' },
    transport: 'http',
    url: URL_TARGET,
    command: '',
    args: [],
    target: URL_TARGET,
    options: [],
    inputs: [],
    different_publisher: false,
    ...over
  };
}

function setup(over: Partial<McpSetup> = {}): McpSetup {
  return {
    id: 's1',
    mode: 'add',
    step: 'address',
    query: 'Linear',
    request_text: 'I want a Linear MCP',
    candidates: [candidate()],
    selected: 'c1',
    lookup_error: null,
    builtin: null,
    approved_target: null,
    auth: null,
    grant: { state: 'none' },
    test: null,
    suggested_repo: '/code/roger',
    server: null,
    sign_in_expired: false,
    confirm_remove: false,
    created_at: '2026-12-23T12:00:00Z',
    ...over
  };
}

describe('spotting a pasted key', () => {
  test.each([
    'lin_api_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6',
    'sk-proj-Ab12Cd34Ef56Gh78',
    'ghp_16C7e42F292c6912E7710c838347Ae178B4a',
    'github_pat_11ABCDEFG0123456789_abcdefgh',
    'xoxb-1234567890-ABCDEFabcdef',
    'ntn_4f9aB2c8D1e7F3a6B5c0',
    // why: split so GitHub push protection does not mistake this fake token for a real one.
    'glpat-' + 'Ab12Cd34Ef56Gh78Ij90',
    'AKIAIOSFODNN7EXAMPLE',
    'AIzaSyD-1234567890abcdefghijklmnopqrstuv',
    'Bearer abcdefgh12345678',
    'eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig',
    'key: 9f8Ab2Cd4Ef6Gh8Ij0Kl2Mn4Op6Qr8St0'
  ])('flags %s', (secret) => {
    expect(looksLikeSecret(secret)).toBe(true);
  });

  test.each([
    'I want a Linear MCP',
    'see https://mcp.linear.app/mcp/a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6',
    'the file is src/lib/components/orchestrator/McpSetupAccessStep2.svelte',
    'task otask_86435728-ba3b-4eeb-acc8-f67adc01343e',
    'revert 4541130a9c0e1b2d3f4a5b6c7d8e9f0a1b2c3d4e',
    'finish ABC-1234 on fix/reject-missing-project-folders-v2',
    'branch reject-missing-project-folders-2026-12-23',
    'run the task-management integration'
  ])('leaves %s alone', (text) => {
    expect(looksLikeSecret(text)).toBe(false);
  });

  test('only blocks messages about MCP, integrations or API keys', () => {
    const key = 'lin_api_a1B2c3D4e5F6g7H8i9J0';
    expect(isMcpSecretMessage(`add the Linear MCP with ${key}`)).toBe(true);
    expect(isMcpSecretMessage(`LINEAR_API_KEY=${key}`)).toBe(true);
    expect(isMcpSecretMessage(`rotate ${key}`)).toBe(false);
    expect(isMcpSecretMessage('I want a Linear MCP')).toBe(false);
  });
});

describe('showing where a target goes', () => {
  test.each([
    [URL_TARGET, 'mcp.linear.app'],
    ['https://linear.app@evil.example/mcp', 'evil.example'],
    ['https://a@linear.app@evil.example/mcp', 'evil.example'],
    ['https://evil.example\\@linear.app/mcp', 'evil.example'],
    ['http://[::1]:8080/mcp', '[::1]']
  ])('bolds the real host of %s', (url, host) => {
    const parts = splitTarget(url);
    expect(parts.host).toBe(host);
    expect(parts.before + parts.host + parts.after).toBe(url);
  });

  test('keeps a command line whole and marks the program and package', () => {
    const target = "npx -y '@acme/notes-mcp@1.4.2'  --root /tmp";
    const parts = splitCommand(target);
    expect(parts.map((p) => p.text).join('')).toBe(target);
    expect(parts.filter((p) => p.strong).map((p) => p.text)).toEqual([
      'npx',
      "'@acme/notes-mcp@1.4.2'"
    ]);
    expect(pinnedVersion(['-y', '@acme/notes-mcp@1.4.2'])).toBe('1.4.2');
    expect(pinnedVersion(['-y', '@acme/notes-mcp@latest'])).toBeNull();
  });

  test('only opens https sign-in pages, or http on this Mac', () => {
    expect(isSafeAuthUrl('https://linear.app/oauth')).toBe(true);
    expect(isSafeAuthUrl('http://127.0.0.1:9000/oauth')).toBe(true);
    expect(isSafeAuthUrl('http://linear.app/oauth')).toBe(false);
    expect(isSafeAuthUrl('javascript:alert(1)')).toBe(false);
  });
});

describe('what the card does next', () => {
  test('allows an address or a command', () => {
    expect(primaryAction(setup())?.label).toBe('Allow this address');
    const command = candidate({ transport: 'stdio', url: '', target: 'npx x' });
    expect(primaryAction(setup({ candidates: [command] }))?.label).toBe('Allow this command');
    expect(primaryAction(setup(), { customText: ' ' })).toEqual({
      id: 'custom',
      label: 'Use this',
      disabled: true
    });
  });

  test('connects according to what the server asked for', () => {
    const step = (over: Partial<McpSetup>) => setup({ step: 'connect', ...over });
    expect(connectView(step({}))).toBe('contacting');
    expect(connectView(step({ auth: 'sign_in' }))).toBe('form');
    expect(connectView(step({ auth: 'sign_in', grant: { state: 'waiting' } }))).toBe('waiting');
    expect(connectView(step({ auth: 'sign_in', test: { state: 'running' } }))).toBe('testing');
    expect(primaryAction(step({ auth: 'sign_in' }))?.id).toBe('sign_in');
    expect(primaryAction(step({ auth: 'key' }))).toMatchObject({ id: 'values', disabled: true });
    expect(
      primaryAction(step({ auth: 'key' }), { values: { Authorization: 'x' } })
    ).toMatchObject({ id: 'values', disabled: false });
  });

  test('offers a sign-in on a saved server that has none', () => {
    const saved = setup({ mode: 'edit', step: 'connect' });
    expect(connectView(saved)).toBe('form');
    expect(primaryAction(saved)?.id).toBe('sign_in');
    expect(primaryAction(saved, { method: 'key' })?.id).toBe('values');
  });

  test('says it is contacting until the server has answered', () => {
    for (const mode of ['add', 'edit'] as const) {
      const running = setup({ mode, step: 'connect', test: { state: 'running' } });
      expect(connectView(running)).toBe('contacting');
      expect(connectView({ ...running, auth: 'sign_in' })).toBe('testing');
    }
    const command = candidate({ transport: 'stdio', url: '', target: 'npx x' });
    expect(
      connectView(setup({ step: 'connect', candidates: [command], test: { state: 'running' } }))
    ).toBe('testing');
  });

  test('asks for a sign-in again when the saved one stopped working', () => {
    const expired = setup({ mode: 'edit', step: 'manage', sign_in_expired: true });
    expect(primaryAction(expired)?.id).toBe('sign_in');
  });

  test('sends empty lists for every repo and agent', () => {
    const agentIds = ['claude', 'agy'];
    expect(
      accessPayload({ allRepos: true, repos: ['/a'], agents: agentIds }, agentIds)
    ).toEqual({ agents: [], repos: [] });
    expect(
      accessPayload({ allRepos: false, repos: ['/a'], agents: ['agy'] }, agentIds)
    ).toEqual({ agents: ['agy'], repos: ['/a'] });
  });
});

const outdir = mkdtempSync(join(tmpdir(), 'mcp-setup-'));
let ui: typeof import('./fixtures/mcpSetupDeck');

describe('MCP setup card in the deck', () => {
  let harness: ReturnType<typeof ui.mount> | null = null;
  let approved: [string, string][];

  beforeAll(async () => {
    const bundle = await Bun.build({
      entrypoints: [join(import.meta.dir, 'fixtures/mcpSetupDeck.ts')],
      outdir,
      target: 'browser',
      conditions: ['browser'],
      plugins: [svelteClient]
    });
    if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
    GlobalRegistrator.register();
    ui = await import(join(outdir, 'mcpSetupDeck.js'));
  }, 60_000);

  afterAll(async () => {
    if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
    rmSync(outdir, { recursive: true, force: true });
  });

  beforeEach(() => {
    const { api, store, orchestratorStore } = ui;
    approved = [];
    api.approveMcpSetup = async (id, target) => {
      approved.push([id, target]);
      return setup({ id, step: 'connect', approved_target: target });
    };
    orchestratorStore.mcpSetups = [];
    orchestratorStore.replyCards = [];
    orchestratorStore.decisions = [];
    orchestratorStore.pendingReplyTurns = [];
    orchestratorStore.activeCardKey = null;
    store.projects = [
      { id: 'p1', name: 'roger', path: '/code/roger' },
      { id: 'p2', name: 'vision-web', path: '/code/vision-web' }
    ] as typeof store.projects;
    store.agents = [
      { id: 'claude', name: 'Claude', enabled: true },
      { id: 'agy', name: 'Antigravity', enabled: true }
    ] as typeof store.agents;
  });

  afterEach(async () => {
    if (harness) await ui.unmount(harness);
    harness = null;
    document.body.innerHTML = '';
  });

  function show(card: McpSetup) {
    ui.orchestratorStore.mcpSetups = [card];
    harness = ui.mount(ui.Harness, { target: document.body });
    ui.flushSync();
  }

  function query<T extends HTMLElement = HTMLElement>(selector: string): T {
    const el = document.querySelector<T>(selector);
    if (!el) throw new Error(`${selector} is not rendered`);
    return el;
  }

  function button(label: string): HTMLButtonElement {
    const el = [...document.querySelectorAll('button')].find(
      (b) => b.textContent?.trim() === label
    );
    if (!el) throw new Error(`no "${label}" button`);
    return el;
  }

  async function settle() {
    await Bun.sleep(0);
    ui.flushSync();
  }

  function type(input: HTMLInputElement, value: string) {
    input.value = value;
    input.dispatchEvent(new Event('input', { bubbles: true }));
    ui.flushSync();
  }

  function pressEnter(target: HTMLElement) {
    target.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
  }

  test('allows exactly the address it shows', async () => {
    show(setup());
    const shown = query('.addr code').textContent!;
    button('Allow this address').click();
    await settle();

    expect(shown).toBe(URL_TARGET);
    expect(approved).toEqual([['s1', shown]]);
  });

  test('allows exactly the command it shows', async () => {
    const target = "npx -y @acme/notes-mcp@1.4.2 --label 'two  words'";
    show(
      setup({
        candidates: [
          candidate({ transport: 'stdio', url: '', command: 'npx', args: [], target })
        ]
      })
    );
    const shown = query('.addr code').textContent!;
    button('Allow this command').click();
    await settle();

    expect(shown).toBe(target);
    expect(approved).toEqual([['s1', target]]);
  });

  test('has no shortcut for allowing', async () => {
    show(setup());
    for (const init of [{ metaKey: true }, { ctrlKey: true }]) {
      window.dispatchEvent(new KeyboardEvent('keydown', { key: '1', bubbles: true, ...init }));
    }
    pressEnter(document.body);
    await settle();

    expect(approved).toEqual([]);
  });

  test('does not allow on Enter in the address field', async () => {
    const sent: unknown[] = [];
    ui.api.setMcpSetupCustom = async (_, body) => {
      sent.push(body);
      return setup();
    };
    show(setup());
    button('Use another address').click();
    await settle();
    const input = query<HTMLInputElement>('input.field');
    type(input, 'npx my-server');
    pressEnter(input);
    input.form!.requestSubmit();
    await settle();

    expect(sent).toEqual([{ command_line: 'npx my-server' }]);
    expect(approved).toEqual([]);
  });

  test('clears a key once it is sent and keeps it out of the store', async () => {
    const key = 'lin_api_a1B2c3D4e5F6g7H8i9J0';
    const sent: Record<string, string>[] = [];
    let release = () => {};
    ui.api.connectMcpSetupValues = async (_, values) => {
      sent.push(values);
      await new Promise<void>((resolve) => (release = resolve));
      return setup({ step: 'connect', auth: 'key' });
    };
    show(setup({ step: 'connect', auth: 'key' }));
    const input = query<HTMLInputElement>('input[type="password"]');
    expect(input.getAttribute('autocomplete')).toBe('off');
    type(input, key);
    button('Connect').click();
    ui.flushSync();

    expect(sent).toEqual([{ Authorization: key }]);
    expect(input.value).toBe('');
    release();
    await settle();
    expect(JSON.stringify(ui.orchestratorStore.mcpSetups)).not.toContain(key);
    expect(JSON.stringify({ ...localStorage })).not.toContain(key);
  });

  test('sends an empty repo list for All repos', async () => {
    const finished: unknown[] = [];
    ui.api.finishMcpSetup = async (_, body) => {
      finished.push(body);
      return {} as never;
    };
    ui.api.listMcpServers = async () => [];
    show(setup({ step: 'access', test: { state: 'passed', tools: [] } }));
    const boxes = () => [...document.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')];
    expect(boxes().map((b) => b.checked)).toEqual([true, false, false, true, true]);
    boxes()[2].click();
    ui.flushSync();
    expect(boxes().slice(0, 2).map((b) => b.disabled)).toEqual([true, true]);
    button('Add Linear').click();
    await settle();

    expect(finished).toEqual([{ agents: [], repos: [] }]);
    expect(ui.orchestratorStore.mcpSetups).toEqual([]);
  });

  test('puts a new card after replies and shows it, then drops it', () => {
    const { orchestratorStore } = ui;
    orchestratorStore.replyCards = [
      { id: 'r1', turns: [{ promptText: 'hi' }], attachedThreads: [] } as never
    ];
    orchestratorStore.decisions = [
      { id: 'd1', task_id: 't1', title: 'Pick one', status: 'pending' } as never
    ];
    orchestratorStore.activeCardKey = 'decision:d1';

    orchestratorStore.handleEvent({ kind: 'mcp_setup_updated', setup_id: 's1', setup: setup() });
    expect(orchestratorStore.deckCards.map((c) => c.kind)).toEqual([
      'reply',
      'mcp_setup',
      'decision'
    ]);
    expect(orchestratorStore.activeCardKey).toBe('mcp_setup:s1');

    orchestratorStore.activeCardKey = 'decision:d1';
    orchestratorStore.handleEvent({ kind: 'mcp_setup_updated', setup_id: 's1', setup: setup() });
    expect(orchestratorStore.activeCardKey).toBe('decision:d1');

    orchestratorStore.handleEvent({ kind: 'mcp_setup_updated', setup_id: 's1', setup: null });
    expect(orchestratorStore.mcpSetups).toEqual([]);
  });

  test('lets you choose access after adding anyway', async () => {
    const finished: unknown[] = [];
    ui.api.finishMcpSetup = async (_, body) => {
      finished.push(body);
      return {} as never;
    };
    ui.api.listMcpServers = async () => [];
    show(
      setup({
        step: 'connect',
        auth: 'none',
        test: { state: 'failed', error: { kind: 'unreachable', message: '' } }
      })
    );
    button('Add anyway').click();
    await settle();
    button('Add Linear').click();
    await settle();

    expect(finished).toEqual([{ agents: [], repos: ['/code/roger'], allow_failed: true }]);
  });

  test('shows the sign-in choice, not a spinner, on a saved server with no sign-in', () => {
    show(setup({ mode: 'edit', step: 'connect' }));

    expect(document.body.textContent).toContain('Use an API key');
    expect(document.body.textContent).not.toContain('Contacting');
    expect(document.body.textContent).not.toContain('answered');
    expect(button('Sign in to Linear').disabled).toBe(false);
  });

  test('names the host while first contacting it', () => {
    show(setup({ step: 'connect', test: { state: 'running' } }));

    expect(query('.card-body .working').textContent).toContain('Contacting mcp.linear.app…');
  });

  test('cannot save a saved server that failed its test', () => {
    show(
      setup({
        mode: 'edit',
        step: 'connect',
        auth: 'none',
        test: { state: 'failed', error: { kind: 'unreachable', message: '' } }
      })
    );
    const labels = [...document.querySelectorAll('.card-foot button')].map((b) =>
      b.textContent?.trim()
    );

    expect(labels).toEqual(['Not now', 'Try again']);
  });

  test("keeps the card in front when Roger's reply arrives after opening it", () => {
    const { orchestratorStore } = ui;
    const turnId = orchestratorStore.beginLauncherTurn({
      promptText: 'Why does this thread want a Linear MCP?',
      attachedThreads: [{ id: 'thread:t1', kind: 'thread', ref_id: 't1', title: 'x' } as never]
    });
    orchestratorStore.bindReplyTurn(turnId, 'q1');
    orchestratorStore.handleEvent({ kind: 'mcp_setup_updated', setup_id: 's1', setup: setup() });
    const outcome = orchestratorStore.reconcilePendingReply(turnId, [
      { id: 'q1', role: 'user', content: 'Why?' } as never,
      {
        id: 'm1',
        chat_id: 'c',
        role: 'assistant',
        content: 'I opened a card for it.',
        model: null,
        attachments: [],
        thoughts: [],
        tool_calls: [],
        context_items: [],
        created_at: new Date().toISOString()
      }
    ]);

    expect(outcome).toBe('created');
    expect(orchestratorStore.activeCardKey).toBe('mcp_setup:s1');
  });

  test('leaves you in a card you are typing in', () => {
    const { orchestratorStore } = ui;
    orchestratorStore.activeCardKey = 'decision:d1';
    document.body.innerHTML = '<div class="deck-shell"><textarea></textarea></div>';
    query('textarea').focus();

    orchestratorStore.handleEvent({
      kind: 'mcp_setup_updated',
      setup_id: 's2',
      setup: setup({ id: 's2' })
    });
    expect(orchestratorStore.activeCardKey).toBe('decision:d1');
  });

  test('loads open cards without switching to them', async () => {
    ui.api.listMcpSetups = async () => [setup()];
    await ui.orchestratorStore.loadMcpSetups();

    expect(ui.orchestratorStore.mcpSetups.map((s) => s.id)).toEqual(['s1']);
    expect(ui.orchestratorStore.activeCardKey).toBeNull();
  });

  test('keeps newer state from an event over a slower response', async () => {
    const { orchestratorStore } = ui;
    orchestratorStore.mcpSetups = [setup()];
    await orchestratorStore.mcpAction('s1', async () => {
      orchestratorStore.handleEvent({
        kind: 'mcp_setup_updated',
        setup_id: 's1',
        setup: setup({ step: 'access' })
      });
      return setup({ step: 'connect' });
    });

    expect(orchestratorStore.mcpSetups[0].step).toBe('access');
  });

  test('holds back a message with an API key and keeps the draft', async () => {
    let sent = 0;
    ui.store.sendOrchestratorPrompt = async () => {
      sent += 1;
      return true;
    };
    harness = ui.mount(ui.Launcher, { target: document.body });
    ui.flushSync();
    const input = query<HTMLTextAreaElement>('textarea');
    const draft = 'Linear MCP, key lin_api_a1B2c3D4e5F6g7H8i9J0';
    input.value = draft;
    input.dispatchEvent(new Event('input', { bubbles: true }));
    ui.flushSync();
    query<HTMLFormElement>('form').requestSubmit();
    await settle();

    expect(sent).toBe(0);
    expect(input.value).toBe(draft);
    expect(query('[role="alert"]').textContent).toContain('That looks like an API key');
  });
});
