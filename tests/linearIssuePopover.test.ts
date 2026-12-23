import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test } from 'bun:test';
import type { LinearAssignedIssue, LinearIssue } from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'linear-pane-'));
let fixture: typeof import('./fixtures/linearPane');

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/linearPane.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  fixture = await import(join(outdir, 'linearPane.js'));
}, 60_000);

afterAll(async () => {
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

const issue: LinearAssignedIssue = {
  id: 'issue-1',
  identifier: 'ABC-1',
  title: 'Fix the thing',
  url: 'https://linear.app/x/issue/ABC-1',
  updated_at: '2026-12-23T12:00:00Z',
  priority: 0,
  priority_label: 'No priority',
  state: { name: 'In Progress', type: 'started', color: '#fff', position: 1 },
  team_key: 'ABC',
  assignee: null,
  project: null
};

function query(selector: string): HTMLElement {
  const el = document.querySelector<HTMLElement>(selector);
  if (!el) throw new Error(`${selector} is not rendered`);
  return el;
}

describe('Linear issue popover', () => {
  let started: LinearIssue[];
  let launcher: HTMLInputElement;
  let pane: ReturnType<typeof fixture.mount>;
  let errors: string[];
  // A throwing listener never reaches the caller of focus(), only the window.
  const recordError = (e: ErrorEvent) => errors.push(e.message);

  beforeEach(() => {
    const { api, linearPaneStore, LinearIssuesPane, mount, flushSync } = fixture;
    api.getLinearIssue = () => new Promise(() => {});
    linearPaneStore.issues = [issue];
    linearPaneStore.loadedAt = Date.now();
    started = [];
    errors = [];
    window.addEventListener('error', recordError);
    launcher = document.body.appendChild(document.createElement('input'));
    pane = mount(LinearIssuesPane, {
      target: document.body,
      props: {
        open: true,
        overlay: false,
        lifted: false,
        nowMs: Date.now(),
        cardTaskIds: {},
        onOpenThread: () => {},
        onStart: (i: LinearIssue) => {
          started.push(i);
          launcher.focus();
        },
        onOpenSettings: () => {}
      }
    });
    flushSync();
    query('.lin-row-main').click();
    flushSync();
  });

  afterEach(async () => {
    await fixture.unmount(pane);
    launcher.remove();
    window.removeEventListener('error', recordError);
  });

  // Focus leaves the popover while it is closing but still mounted.
  test('hands focus to the launcher on Start', () => {
    query('.linear-popover').focus();
    query('.linear-popover .pop-actions button:last-child').click();
    fixture.flushSync();

    expect(errors).toEqual([]);
    expect(started.map((i) => i.identifier)).toEqual(['ABC-1']);
    expect(document.activeElement).toBe(launcher);
    expect(document.querySelector('.linear-popover')).toBeNull();
  });

  test('hands focus back to the row on Escape', () => {
    query('.linear-popover').focus();
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    fixture.flushSync();

    expect(errors).toEqual([]);
    expect(document.activeElement).toBe(query('.lin-row-main'));
    expect(document.querySelector('.linear-popover')).toBeNull();
  });
});

describe('Linear assignee filter', () => {
  let pane: ReturnType<typeof fixture.mount>;
  let requested: string[];
  let replies: LinearAssignedIssue[][];

  const settle = async () => {
    await Promise.resolve();
    fixture.flushSync();
  };
  const choose = async (label: string) => {
    query('[aria-label^="Filter Linear issues"]').click();
    fixture.flushSync();
    const row = [...document.querySelectorAll<HTMLElement>('[role="menuitemradio"]')].find(
      (el) => el.textContent?.trim() === label
    );
    if (!row) throw new Error(`${label} is not offered`);
    row.click();
    await settle();
  };
  const rowText = () =>
    [...document.querySelectorAll('.lin-row-main')].map((el) => el.textContent ?? '');

  beforeEach(async () => {
    const { api, linearPaneStore, LinearIssuesPane, mount } = fixture;
    requested = [];
    replies = [
      [
        { ...issue, assignee: { id: 'user-2', name: 'Sam Example' } },
        { ...issue, id: 'issue-2', identifier: 'ABC-2' }
      ],
      [issue]
    ];
    api.listAssignedLinearIssues = async (assignee) => {
      requested.push(assignee);
      return { issues: replies.shift() ?? [], truncated: assignee === 'all' };
    };
    linearPaneStore.issues = [issue];
    linearPaneStore.loadedAt = Date.now();
    pane = mount(LinearIssuesPane, {
      target: document.body,
      props: {
        open: true,
        overlay: false,
        lifted: false,
        nowMs: Date.now(),
        cardTaskIds: {},
        onOpenThread: () => {},
        onStart: () => {},
        onOpenSettings: () => {}
      }
    });
    await settle();
  });

  afterEach(async () => {
    await fixture.unmount(pane);
    window.localStorage.clear();
  });

  test('lists everyone on "All issues", remembers the choice and switches back', async () => {
    expect(rowText().join()).not.toContain('Unassigned');

    await choose('All issues');

    expect(requested).toEqual(['all']);
    expect(rowText()[0]).toContain('Sam Example');
    expect(rowText()[1]).toContain('Unassigned');
    expect(query('.lin-truncated').textContent).toContain('2 most recently updated');
    expect(JSON.parse(window.localStorage.getItem('roger.linearPane') ?? '{}').assignee).toBe(
      'all'
    );

    await choose('Assigned to me');

    expect(requested).toEqual(['all', 'me']);
    expect(rowText()).toHaveLength(1);
    expect(rowText()[0]).not.toContain('Unassigned');
    expect(document.querySelector('.lin-truncated')).toBeNull();
  });
});
