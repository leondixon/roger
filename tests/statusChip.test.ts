import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, setSystemTime, test } from 'bun:test';
import type { LinearIssue, OrchArtifact, OrchDecision, OrchTask, StatusRefItem } from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'status-refs-'));
let fx: typeof import('./fixtures/statusRefs');

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/statusRefs.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  fx = await import(join(outdir, 'statusRefs.js'));
  fx.setLinearWorkspace({ url_key: 'acme', team_keys: ['ENG'] });
}, 60_000);

afterAll(async () => {
  fx?.setLinearWorkspace(undefined);
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

const ID = 'otask_0f8a1c2e-1234-4abc-9def-0123456789ab';
const START = Date.parse('2026-12-23T12:00:00Z');

let now = START;
let requests: string[][];
let answers: Record<string, Partial<StatusRefItem>>;
let failing: boolean;
let intervals: Map<number, () => void>;
let hidden: boolean;
let mounted: Record<string, unknown>[];
let realSetInterval: typeof setInterval;
let realClearInterval: typeof clearInterval;

beforeEach(() => {
  requests = [];
  answers = {};
  failing = false;
  hidden = false;
  mounted = [];
  intervals = new Map();
  let nextInterval = 0;
  realSetInterval = globalThis.setInterval;
  realClearInterval = globalThis.clearInterval;
  globalThis.setInterval = ((run: () => void) => {
    intervals.set(++nextInterval, run);
    return nextInterval;
  }) as unknown as typeof setInterval;
  globalThis.clearInterval = ((id: number) => intervals.delete(id)) as unknown as typeof clearInterval;
  Object.defineProperty(document, 'hidden', { configurable: true, get: () => hidden });
  now += 3_600_000;
  setSystemTime(now);

  fx.api.getStatusRefs = async (refs) => {
    requests.push([...refs]);
    if (failing) throw new Error('offline');
    return {
      items: refs.map((ref) => ({
        ref,
        kind: ref.startsWith('otask_') ? 'thread' : 'linear',
        found: 'live',
        title: null,
        label: 'In Progress',
        tone: 'live',
        detail: null,
        updated_at: null,
        link: null,
        issue: null,
        ...answers[ref]
      })) as StatusRefItem[]
    };
  };
  fx.statusRefStore.items = {};
  fx.orchestratorStore.tasks = [];
  fx.orchestratorStore.decisions = [];
  fx.orchestratorStore.artifacts = [];
  fx.orchestratorStore.loaded = true;
  fx.orchestratorStore.modalTarget = null;
  fx.store.workspaceView = 'orchestrator';
  fx.store.toasts = [];
});

afterEach(async () => {
  for (const component of mounted) await fx.unmount(component);
  document.body.innerHTML = '';
  globalThis.setInterval = realSetInterval;
  globalThis.clearInterval = realClearInterval;
  setSystemTime();
});

/** Lets effects, the store's microtask batch, its request and mutation observers all run. */
async function settle() {
  for (let i = 0; i < 3; i++) {
    fx.flushSync();
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
  fx.flushSync();
}

async function render(component: unknown, props: Record<string, unknown>) {
  const target = document.body.appendChild(document.createElement('div'));
  const instance = fx.mount(component as never, { target, props: props as never });
  mounted.push(instance as Record<string, unknown>);
  await settle();
  return { target, instance };
}

async function remove(instance: unknown) {
  mounted = mounted.filter((other) => other !== instance);
  await fx.unmount(instance as never);
  await settle();
}

function thread(patch: Partial<OrchTask> = {}): OrchTask {
  return {
    id: ID,
    title: 'Orbit mock A',
    status: 'running',
    work_stage: 'building',
    created_at: '2026-12-23T11:00:00Z',
    updated_at: '2026-12-23T11:00:00Z',
    ...patch
  } as OrchTask;
}

const status = (root: ParentNode) =>
  root.querySelector('[data-status]')?.getAttribute('data-status') ?? null;

const ticketIcon = (root: ParentNode) =>
  root.querySelector('.ticket-status-icon')?.getAttribute('data-ticket-status') ?? null;

async function tick(elapsed: number) {
  setSystemTime(now + elapsed);
  for (const run of intervals.values()) run();
  await settle();
}

async function returnToWindow(elapsed: number) {
  setSystemTime(now + elapsed);
  document.dispatchEvent(new Event('visibilitychange'));
  window.dispatchEvent(new Event('focus'));
  await settle();
}

const issue = (patch: Partial<LinearIssue>): LinearIssue => ({ id: 'lin', title: 'Bug', ...patch });

const unavailable: Partial<StatusRefItem> = {
  found: 'unavailable',
  label: 'Status unavailable',
  tone: 'muted'
};

describe('a thread chip', () => {
  test('shows the live status outside its text, and follows the thread', async () => {
    fx.orchestratorStore.tasks = [thread()];
    const { target } = await render(fx.StatusChip, { refId: ID, label: 'old name' });

    const button = target.querySelector('button')!;
    expect(button.getAttribute('aria-label')).toBe('Orbit mock A, status: Building');
    expect(button.getAttribute('data-status')).toBe('Building');
    expect(target.textContent).toBe('Orbit mock A');

    fx.orchestratorStore.tasks = [thread({ title: 'Orbit mock B', status: 'needs_decision' })];
    await settle();

    expect(status(target)).toBe('Needs decision');
    expect(target.textContent).toBe('Orbit mock B');
    expect(target.querySelector('button')!.classList.contains('sc-flash')).toBe(true);
    expect(requests).toEqual([]);
    expect(intervals.size).toBe(0);
  });

  test('clicking opens the thread, unless its inspector is already open', async () => {
    fx.orchestratorStore.tasks = [thread()];
    const opened: unknown[] = [];
    const real = fx.orchestratorStore.openTaskInspector;
    fx.orchestratorStore.openTaskInspector = (...args) => void opened.push(args);
    let bubbled = 0;
    const { target } = await render(fx.StatusChip, { refId: ID, label: 'x' });
    const count = () => bubbled++;
    document.body.addEventListener('click', count);

    target.querySelector('button')!.click();
    expect(opened).toEqual([[ID, 'activity']]);

    fx.orchestratorStore.modalTarget = { kind: 'diff', taskId: ID };
    target.querySelector('button')!.click();
    expect(opened).toHaveLength(1);

    fx.orchestratorStore.modalTarget = { kind: 'activity', taskId: 'otask_other' };
    target.querySelector('button')!.click();
    expect(opened).toHaveLength(2);
    expect(bubbled).toBe(0);
    document.body.removeEventListener('click', count);
    fx.orchestratorStore.openTaskInspector = real;
  });

  test('a deleted thread is looked up once and reads as deleted', async () => {
    fx.orchestratorStore.tasks = [thread()];
    const { target } = await render(fx.StatusChip, { refId: ID, label: 'Orbit' });
    answers[ID] = { found: 'discarded', title: 'Orbit mock A', label: 'Deleted', tone: 'muted' };

    fx.statusRefStore.forgetThread(ID);
    fx.orchestratorStore.tasks = [];
    await settle();

    expect(requests).toEqual([[ID]]);
    expect(status(target)).toBe('Deleted');
    expect(target.querySelector('.sc-gone')).not.toBeNull();
    expect(target.querySelector('button, a, [tabindex]')).toBeNull();

    fx.orchestratorStore.tasks = [thread({ status: 'queued' })];
    await settle();
    expect(status(target)).toBe('Queued');
  });

  test('nothing is looked up as missing before the threads have loaded', async () => {
    fx.orchestratorStore.loaded = false;
    const { target } = await render(fx.StatusChip, { refId: 'otask_early', label: 'Early' });

    expect(requests).toEqual([]);
    expect(status(target)).toBeNull();
    expect(target.textContent).toBe('Early');

    answers.otask_early = { found: 'unknown', label: 'Not found', tone: 'muted' };
    fx.orchestratorStore.loaded = true;
    await settle();
    expect(requests).toEqual([['otask_early']]);
    expect(status(target)).toBe('Not found');
  });

  test('a non-interactive chip has nothing to focus', async () => {
    fx.orchestratorStore.tasks = [thread()];
    const { target } = await render(fx.StatusChip, { refId: ID, label: 'x', interactive: false });

    expect(status(target)).toBe('Building');
    expect(target.querySelector('button, a, [tabindex]')).toBeNull();
  });
});

describe('Linear statuses', () => {
  test('one request covers everything mounted, refreshing only while something shows it', async () => {
    const first = await render(fx.StatusChip, { refId: 'ENG-1', label: 'ENG-1' });
    const target = document.body.appendChild(document.createElement('div'));
    const others = ['ENG-2', 'ENG-2'].map((refId) =>
      fx.mount(fx.StatusChip, { target, props: { refId, label: refId } })
    );
    await settle();
    expect(requests).toEqual([['ENG-1'], ['ENG-2']]);
    expect(intervals.size).toBe(1);

    requests = [];
    setSystemTime(now + fx.STATUS_REFRESH_MS);
    for (const run of intervals.values()) run();
    await settle();
    expect(requests).toEqual([['ENG-1', 'ENG-2']]);

    await remove(first.instance);
    await fx.unmount(others[0]);
    expect(intervals.size).toBe(1);
    await fx.unmount(others[1]);
    expect(intervals.size).toBe(0);
  });

  test('pauses while the window is hidden and refreshes a stale answer on return', async () => {
    await render(fx.StatusChip, { refId: 'ENG-3', label: 'ENG-3' });
    requests = [];

    hidden = true;
    document.dispatchEvent(new Event('visibilitychange'));
    expect(intervals.size).toBe(0);

    hidden = false;
    document.dispatchEvent(new Event('visibilitychange'));
    await settle();
    expect(requests).toEqual([]);
    expect(intervals.size).toBe(1);

    hidden = true;
    document.dispatchEvent(new Event('visibilitychange'));
    setSystemTime(now + fx.STATUS_REFRESH_MS);
    hidden = false;
    document.dispatchEvent(new Event('visibilitychange'));
    await settle();
    expect(requests).toEqual([['ENG-3']]);
  });

  test('a failed refresh keeps the last status, quietly and without retrying', async () => {
    const { target } = await render(fx.StatusChip, { refId: 'ENG-4', label: 'ENG-4' });
    expect(status(target)).toBe('In progress');

    failing = true;
    requests = [];
    for (const run of intervals.values()) run();
    await settle();

    expect(requests).toEqual([['ENG-4']]);
    expect(status(target)).toBe('In progress');
    expect(fx.store.toasts).toEqual([]);
  });

  test('is an ordinary issue link until, and unless, a status is available', async () => {
    answers['ENG-5'] = {
      found: 'unavailable',
      label: 'Status unavailable',
      tone: 'muted',
      link: '[ENG-5](status:ENG-5)'
    };
    const { target } = await render(fx.StatusChip, { refId: 'ENG-5', label: 'the bug' });

    const link = target.querySelector('a')!;
    expect(link.href).toBe('https://linear.app/acme/issue/ENG-5');
    expect(link.classList.contains('issue-link')).toBe(true);
    expect(link.dataset.mdLink).toBe('true');
    expect(status(target)).toBeNull();
    expect(target.textContent).toBe('the bug');
  });

  test('a live issue shows Roger\'s status and icon, whatever Linear calls it', async () => {
    const cases: [string, string, string | undefined, string, string, string | null][] = [
      ['ENG-10', 'In Progress', 'started', 'In progress', 'in_progress', null],
      ['ENG-11', 'Ready for QA', 'started', 'In review', 'in_review', 'Ready for QA'],
      ['ENG-12', 'Duplicate', 'duplicate', 'Cancelled', 'cancelled', 'Duplicate'],
      ['ENG-13', 'Canceled', undefined, 'Cancelled', 'cancelled', null]
    ];
    for (const [ref, label, status_type, shown, icon, original] of cases) {
      answers[ref] = { label, issue: issue({ status: label, status_type, status_color: '#123456' }) };
      const { target } = await render(fx.StatusChip, { refId: ref, label: ref });
      expect(status(target)).toBe(shown);
      expect(ticketIcon(target)).toBe(icon);
      expect(target.textContent).toBe(ref);
      expect(target.innerHTML).not.toContain('#123456');
      const spoken = original ? `${ref}, status: ${shown} (${original})` : `${ref}, status: ${shown}`;
      expect(target.querySelector('a')!.getAttribute('aria-label')).toBe(spoken);
    }

    const plain = await render(fx.StatusChip, {
      refId: 'ENG-11',
      label: 'ENG-11',
      interactive: false
    });
    expect(ticketIcon(plain.target)).toBe('in_review');
    expect(plain.target.querySelector('span[title="Ready for QA"]')).not.toBeNull();
  });

  test('an unrecognised state keeps its own name and a grey dot', async () => {
    answers['ENG-22'] = { label: 'Parked', issue: issue({ status_type: 'constructor' }) };
    const { target } = await render(fx.StatusChip, { refId: 'ENG-22', label: 'ENG-22' });

    expect(status(target)).toBe('Parked');
    expect(ticketIcon(target)).toBeNull();
    expect(target.querySelector('a')!.getAttribute('data-tone')).toBe('muted');
  });

  test('threads and unknown issues have no ticket icon', async () => {
    fx.orchestratorStore.tasks = [thread()];
    answers['ENG-14'] = { found: 'unknown', label: 'Unknown issue', tone: 'muted' };
    const threadChip = await render(fx.StatusChip, { refId: ID, label: 'x' });
    const unknown = await render(fx.StatusChip, { refId: 'ENG-14', label: 'ENG-14' });

    expect(ticketIcon(threadChip.target)).toBeNull();
    expect(ticketIcon(unknown.target)).toBeNull();
  });

  test('the hover card shows the same status, with the original name beside it', async () => {
    const preview = {
      code: 'ENG-1',
      title: 'Bug',
      description: '',
      status: 'Ready for QA',
      statusType: 'started',
      priority: '',
      assignee: '',
      labels: [],
      url: null
    };
    const custom = await render(fx.LinearIssuePreviewCard, { preview });
    expect(ticketIcon(custom.target)).toBe('in_review');
    expect(custom.target.querySelector('.ticket-status-pill')!.textContent?.trim()).toBe('In review');
    expect(custom.target.querySelector('.lip-original')!.textContent).toBe('Ready for QA');

    const plain = await render(fx.LinearIssuePreviewCard, {
      preview: { ...preview, status: 'In Review', statusType: undefined }
    });
    expect(ticketIcon(plain.target)).toBe('in_review');
    expect(plain.target.querySelector('.lip-original')).toBeNull();
  });

  test('returning to the window refreshes once, after a short gap', async () => {
    await render(fx.StatusChip, { refId: 'ENG-15', label: 'ENG-15' });
    requests = [];

    await returnToWindow(fx.STATUS_RETURN_MS - 1);
    expect(requests).toEqual([]);

    await returnToWindow(fx.STATUS_RETURN_MS);
    expect(requests).toEqual([['ENG-15']]);

    hidden = true;
    setSystemTime(now + 3 * fx.STATUS_RETURN_MS);
    window.dispatchEvent(new Event('focus'));
    await settle();
    expect(requests).toEqual([['ENG-15']]);
  });

  for (const [ref, failure] of [
    ['ENG-16', 'a thrown request'],
    ['ENG-17', 'an unavailable answer']
  ]) {
    test(`${failure} pauses every Linear request, but not threads`, async () => {
      failing = ref === 'ENG-16';
      if (!failing) answers[ref] = unavailable;
      await render(fx.StatusChip, { refId: ref, label: ref });
      failing = false;
      delete answers[ref];
      requests = [];

      await tick(fx.STATUS_REFRESH_MS);
      await returnToWindow(2 * fx.STATUS_REFRESH_MS);
      await render(fx.StatusChip, { refId: `${ref}0`, label: ref });
      expect(requests).toEqual([]);

      await render(fx.StatusChip, { refId: `otask_${ref}`, label: 'x' });
      expect(requests).toEqual([[`otask_${ref}`]]);
      requests = [];

      await tick(fx.STATUS_RETRY_MS);
      expect(requests).toEqual([[ref, `${ref}0`]]);
    });
  }

  test('a failed thread lookup leaves Linear running', async () => {
    failing = true;
    await render(fx.StatusChip, { refId: 'otask_offline', label: 'x' });
    failing = false;
    requests = [];

    await render(fx.StatusChip, { refId: 'ENG-18', label: 'ENG-18' });
    expect(requests).toEqual([['ENG-18']]);
  });

  for (const [ref, failure] of [
    ['ENG-19', 'thrown requests'],
    ['ENG-20', 'unavailable answers']
  ]) {
    test(`through ${failure} the last status holds for five minutes, then a plain link`, async () => {
      const { target } = await render(fx.StatusChip, { refId: ref, label: ref });
      failing = ref === 'ENG-19';
      if (!failing) answers[ref] = unavailable;

      await tick(fx.STATUS_EXPIRY_MS - 1);
      expect(status(target)).toBe('In progress');

      await tick(fx.STATUS_EXPIRY_MS + fx.STATUS_RETRY_MS);
      expect(status(target)).toBeNull();
      expect(target.querySelector('a')!.href).toBe(`https://linear.app/acme/issue/${ref}`);

      failing = false;
      answers[ref] = { label: 'Done', tone: 'done' };
      await tick(fx.STATUS_EXPIRY_MS + 2 * fx.STATUS_RETRY_MS);
      expect(status(target)).toBe('Done');
    });
  }

  test('stops listening once nothing is watched', async () => {
    const { instance } = await render(fx.StatusChip, { refId: 'ENG-21', label: 'ENG-21' });
    const removed: string[] = [];
    const targets = [window, document] as EventTarget[];
    const real = targets.map((target) => target.removeEventListener);
    targets.forEach((target, i) => {
      target.removeEventListener = (type, ...rest) => {
        removed.push(type);
        real[i].call(target, type, ...rest);
      };
    });

    await remove(instance);
    targets.forEach((target, i) => (target.removeEventListener = real[i]));

    expect(removed).toContain('focus');
    expect(removed).toContain('visibilitychange');
  });
});

describe('chips in rendered Markdown', () => {
  function container(markdown: string) {
    const el = document.body.appendChild(document.createElement('div'));
    el.innerHTML = fx.renderMarkdown(markdown);
    return el;
  }

  test('follow the HTML as it is replaced, without doubling or leaking', async () => {
    fx.orchestratorStore.tasks = [thread()];
    const el = container(`Waits for [Orbit](status:${ID}) and ENG-6.`);
    const release = fx.statusChips(() => null)(el);
    await settle();

    expect(el.querySelectorAll('[data-status]')).toHaveLength(2);
    expect(el.textContent?.trim()).toBe('Waits for Orbit mock A and ENG-6.');
    expect(el.querySelector('a a, a button')).toBeNull();
    const chip = el.querySelector('button');
    let delegated = 0;
    el.addEventListener('click', () => delegated++);
    const opened: unknown[] = [];
    const real = fx.orchestratorStore.openTaskInspector;
    fx.orchestratorStore.openTaskInspector = (...args) => void opened.push(args);
    chip!.click();
    expect([opened.length, delegated]).toEqual([1, 0]);
    fx.orchestratorStore.openTaskInspector = real;

    el.insertAdjacentHTML('beforeend', fx.renderMarkdown('tail ENG-7'));
    await settle();
    expect(el.querySelectorAll('[data-status]')).toHaveLength(3);
    expect(el.querySelector('button')).toBe(chip);
    expect(intervals.size).toBe(1);

    el.innerHTML = fx.renderMarkdown('No refs now.');
    await settle();
    expect(el.querySelectorAll('[data-status]')).toHaveLength(0);
    expect(intervals.size).toBe(0);
    release();
  });

  test('release puts the placeholders back', async () => {
    const el = container('See ENG-8');
    const before = el.querySelector('.status-ref')!.innerHTML;
    const release = fx.statusChips(() => null)(el);
    const second = fx.statusChips(() => null)(el);
    await settle();
    expect(el.querySelectorAll('a')).toHaveLength(1);

    release();
    second();
    await settle();
    expect(el.querySelector('.status-ref')!.innerHTML).toBe(before);
    expect(intervals.size).toBe(0);
  });
});

describe('plain card text', () => {
  test('shows names by default and chips on request', async () => {
    fx.orchestratorStore.tasks = [thread()];
    const text = `Wait for [Orbit](status:${ID})?`;

    const plain = await render(fx.IssueLinkedText, { text: `${text} ${ID}` });
    expect(plain.target.textContent).toBe('Wait for Orbit? Orbit mock A');
    expect(status(plain.target)).toBeNull();

    const live = await render(fx.IssueLinkedText, { text, status: true });
    expect(live.target.textContent).toBe('Wait for Orbit mock A?');
    expect(status(live.target)).toBe('Building');
  });

  test('a Decision Card chips its question, and an option with a chip still selects', async () => {
    fx.api.listOrchestratorDecisionChat = async () => ({ messages: [] });
    const link = `[Orbit](status:${ID})`;
    fx.orchestratorStore.tasks = [thread()];
    fx.orchestratorStore.decisions = [
      {
        id: 'd1',
        task_id: ID,
        kind: 'decision',
        title: 'Order',
        summary: '',
        question: `Ship before ${link}?`,
        options: [{ id: 'wait', label: `Wait for ${link}`, description: `Until ${link} merges` }],
        status: 'pending',
        created_at: '2026-12-23T12:00:00Z'
      } as OrchDecision
    ];
    const { target } = await render(fx.Harness, {});

    expect(target.querySelector('.card-question button[data-status="Building"]')).not.toBeNull();
    const option = target.querySelector<HTMLElement>('[role="radio"]')!;
    expect(option.querySelectorAll('[data-status="Building"]')).toHaveLength(2);
    expect(option.querySelector('button, a, [tabindex]')).toBeNull();
    expect(target.innerHTML).not.toContain('](status:');

    option.querySelector<HTMLElement>('[data-status]')!.click();
    await settle();
    expect(option.getAttribute('aria-checked')).toBe('true');
  });
});

function artifact(patch: Partial<OrchArtifact> = {}): OrchArtifact {
  return {
    id: 'oart_board',
    task_id: ID,
    decision_id: null,
    kind: 'mockup',
    title: 'Proposed refund events',
    path: null,
    content: null,
    metadata: { ref: 'board' },
    created_at: '2026-12-23T11:00:00Z',
    ...patch
  };
}

const OTHER = 'otask_other';
const links = (root: ParentNode) => [...root.querySelectorAll<HTMLElement>('.artifact-link')];

function clicked(link: HTMLElement, activate = () => link.click()) {
  fx.orchestratorStore.modalTarget = null;
  activate();
  return (fx.orchestratorStore.modalTarget as { artifactId?: string } | null)?.artifactId;
}

describe('artifact links', () => {
  const message = (content: string, fileThreadId = ID) =>
    render(fx.MessageMarkdown, { content, fileThreadId, messageId: 'm' });

  test('open the newest artifact with that ref in this thread, and show only the words', async () => {
    fx.orchestratorStore.artifacts = [
      artifact({ id: 'oart_old', title: 'Old board' }),
      artifact({ id: 'oart_new', title: 'New board', created_at: '2026-12-23T11:30:00Z' }),
      artifact({ id: 'oart_elsewhere', task_id: OTHER, created_at: '2026-12-23T11:59:00Z' })
    ];
    const { target } = await message('Step 5 on [the **events** board](artifact:board) now works.');

    const [link] = links(target);
    expect(link.getAttribute('role')).toBe('button');
    expect(link.tabIndex).toBe(0);
    expect(link.title).toBe('Open New board');
    expect(link.textContent).toBe('the events board');
    expect(link.querySelector('svg')).not.toBeNull();
    expect(target.textContent?.trim()).toBe('Step 5 on the events board now works.');
    expect(target.innerHTML).not.toContain('artifact:');
    expect(clicked(link)).toBe('oart_new');
    const press = (key: string) => () => link.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));
    expect(clicked(link, press('Enter'))).toBe('oart_new');
    expect(clicked(link, press(' '))).toBe('oart_new');
    expect(clicked(link, press('Tab'))).toBeUndefined();
  });

  test('a ref waits as plain text for its artifact, and another thread does not supply it', async () => {
    fx.orchestratorStore.artifacts = [artifact({ task_id: OTHER })];
    const { target } = await message('See [the board](artifact:board).');
    expect(links(target)).toHaveLength(0);
    expect(target.textContent?.trim()).toBe('See the board.');

    fx.orchestratorStore.artifacts = [...fx.orchestratorStore.artifacts, artifact({ id: 'oart_late' })];
    await settle();
    const [link] = links(target);
    expect(clicked(link)).toBe('oart_late');
    expect(target.textContent?.trim()).toBe('See the board.');

    fx.orchestratorStore.artifacts = [
      ...fx.orchestratorStore.artifacts,
      artifact({ id: 'oart_unrelated', metadata: { ref: 'spec' } })
    ];
    await settle();
    expect(links(target)[0]).toBe(link);
  });

  test('a full id works from any thread, and without one', async () => {
    fx.orchestratorStore.artifacts = [artifact({ task_id: OTHER, metadata: {} })];
    const { target } = await render(fx.MessageMarkdown, {
      content: '[the board](artifact:oart_board), [a ref](artifact:board)',
      messageId: 'm'
    });

    expect(links(target).map((link) => link.textContent)).toEqual(['the board']);
    expect(clicked(links(target)[0])).toBe('oart_board');
  });

  test('are not controls inside another control, or in code', async () => {
    fx.orchestratorStore.artifacts = [artifact()];
    const el = document.body.appendChild(document.createElement('div'));
    el.innerHTML = `<details><summary>${fx.renderMarkdown('[in summary](artifact:board)')}</summary></details>${fx.renderMarkdown('`[in code](artifact:board)`')}`;
    const release = fx.statusChips(() => ID)(el);
    await settle();

    expect(links(el)).toHaveLength(0);
    expect(el.querySelector('summary')!.textContent).toBe('in summary');
    expect(el.querySelector('code')!.textContent).toBe('[in code](artifact:board)');
    release();
  });

  test('keep a changed-text highlight, and release puts the placeholder back', async () => {
    fx.orchestratorStore.artifacts = [artifact()];
    const el = document.body.appendChild(document.createElement('div'));
    el.innerHTML = fx.markChangedText(
      fx.renderMarkdown('Follow [the old board](artifact:board) for every refund.'),
      fx.renderMarkdown('Follow [the new board](artifact:board) for every refund.')
    ).after;
    const before = el.querySelector('.artifact-ref')!.innerHTML;
    expect(before).toContain('<mark class="chg">');

    const release = fx.statusChips(() => ID)(el);
    await settle();
    const host = el.querySelector('.artifact-ref')!;
    expect(links(host)[0].textContent).toBe('the new board');
    expect(host.classList.contains('status-ref-changed')).toBe(true);

    release();
    await settle();
    expect(host.innerHTML).toBe(before);
  });

  test('a Decision Card links its question and shows plain words in an option', async () => {
    fx.api.listOrchestratorDecisionChat = async () => ({ messages: [] });
    const link = '[the board](artifact:board)';
    fx.orchestratorStore.tasks = [thread()];
    fx.orchestratorStore.artifacts = [artifact()];
    fx.orchestratorStore.decisions = [
      {
        id: 'd1',
        task_id: ID,
        kind: 'decision',
        title: 'Order',
        summary: `Read ${link} first.`,
        question: `Follow ${link}?`,
        options: [{ id: 'yes', label: `Match ${link}`, description: `As ${link} shows` }],
        status: 'pending',
        created_at: '2026-12-23T12:00:00Z'
      } as OrchDecision
    ];
    const { target } = await render(fx.Harness, {});

    expect(links(target.querySelector('.card-question')!)).toHaveLength(1);
    expect(links(target)).toHaveLength(2);
    const option = target.querySelector<HTMLElement>('[role="radio"]')!;
    expect(option.querySelector('button, a, [tabindex]')).toBeNull();
    expect(option.textContent).toContain('Match the board');
    expect(option.textContent).toContain('As the board shows');
    expect(target.innerHTML).not.toContain('](artifact:');
  });

  test('a plan document links through the Decision Card', async () => {
    fx.api.listOrchestratorDecisionChat = async () => ({ messages: [] });
    fx.orchestratorStore.tasks = [thread()];
    fx.orchestratorStore.artifacts = [
      artifact(),
      artifact({
        id: 'oart_plan',
        decision_id: 'd2',
        kind: 'spec',
        title: 'Plan',
        metadata: {},
        content: '## Approach\n\nBuild what [the board](artifact:board) shows.'
      })
    ];
    fx.orchestratorStore.decisions = [
      {
        id: 'd2',
        task_id: ID,
        kind: 'plan',
        title: 'Refunds',
        summary: '',
        question: '',
        options: [],
        status: 'pending',
        created_at: '2026-12-23T12:00:00Z'
      } as unknown as OrchDecision
    ];
    const { target } = await render(fx.Harness, {});

    const [link] = links(target.querySelector('[data-plan-section]')!);
    expect(clicked(link)).toBe('oart_board');
  });

  test('a Review Card links its body, including a bold run and a table', async () => {
    fx.orchestratorStore.artifacts = [artifact()];
    const summary = [
      'Checked against [the board](artifact:board).',
      '',
      '- **[Bold board](artifact:board)** matches',
      '',
      '| Source |',
      '| --- |',
      '| [table board](artifact:board) |'
    ].join('\n');
    fx.orchestratorStore.tasks = [thread({ status: 'completed', latest_summary: summary })];
    const { target } = await render(fx.ReviewCard, { task: fx.orchestratorStore.tasks[0] });

    expect(links(target).map((link) => link.textContent)).toEqual([
      'the board',
      'Bold board',
      'table board'
    ]);
  });

  test('a Reply Card links by id', async () => {
    fx.orchestratorStore.artifacts = [artifact()];
    const { target } = await render(fx.ReplyCard, {
      replyCard: {
        id: 'r1',
        turns: [{ id: 't1', promptText: '', replyContent: 'Open [the board](artifact:oart_board).' }],
        attachedThreads: [],
        latestMessageId: null,
        model: null,
        createdAt: '2026-12-23T12:00:00Z'
      }
    });

    expect(clicked(links(target)[0])).toBe('oart_board');
  });
});
