import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test } from 'bun:test';
import type { Project } from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'launcher-pill-'));
let fixture: typeof import('./fixtures/launcherPill');

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/launcherPill.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  fixture = await import(join(outdir, 'launcherPill.js'));
}, 60_000);

afterAll(async () => {
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

const project = (id: string, name: string) =>
  ({
    id,
    name,
    ticket_prefix: id.toUpperCase(),
    color: '#1884fc',
    default_use_worktree: true
  }) as Project;

function query<T extends HTMLElement = HTMLElement>(selector: string): T {
  const el = document.querySelector<T>(selector);
  if (!el) throw new Error(`${selector} is not rendered`);
  return el;
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe('Launcher "Add project…"', () => {
  let pill: ReturnType<typeof fixture.mount>;
  let modal: ReturnType<typeof fixture.mount> | null;

  const chip = () => query<HTMLButtonElement>('.repo-chip');
  const menuItems = () =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('.repo-popover [role^="menuitem"]'));

  function press(key: string) {
    document.activeElement!.dispatchEvent(
      new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })
    );
    fixture.flushSync();
  }

  async function openMenu() {
    chip().click();
    fixture.flushSync();
    await settle();
  }

  async function openAddProject() {
    await openMenu();
    press('End');
    (document.activeElement as HTMLButtonElement).click();
    fixture.flushSync();
    modal = fixture.mount(fixture.ProjectModal, { target: document.body });
    fixture.flushSync();
    await settle();
  }

  async function submitProject(name: string) {
    const input = query<HTMLInputElement>('#proj-name');
    input.value = name;
    input.dispatchEvent(new Event('input', { bubbles: true }));
    fixture.flushSync();
    query<HTMLFormElement>('#project-form').requestSubmit();
    await settle();
    fixture.flushSync();
  }

  beforeEach(() => {
    const { store, LauncherPill, mount, flushSync } = fixture;
    store.projects = [project('p1', 'agents')];
    store.projectModalOpen = false;
    store.toasts = [];
    modal = null;
    pill = mount(LauncherPill, { target: document.body, props: {} });
    flushSync();
  });

  afterEach(async () => {
    if (modal) await fixture.unmount(modal);
    await fixture.unmount(pill);
    document.body.innerHTML = '';
  });

  test('is the last menu item, after a separator, and reachable from the keyboard', async () => {
    await openMenu();
    expect(document.activeElement).toBe(menuItems()[0]);

    press('ArrowUp');
    expect(document.activeElement?.textContent?.trim()).toBe('Add project…');
    expect(document.activeElement).toBe(menuItems().at(-1)!);
    expect(document.activeElement?.previousElementSibling?.getAttribute('role')).toBe('separator');

    press('ArrowDown');
    expect(document.activeElement).toBe(menuItems()[0]);

    press('Escape');
    expect(document.querySelector('.repo-popover')).toBeNull();
    expect(document.activeElement).toBe(chip());
  });

  test('selects the project created through the add-project modal', async () => {
    fixture.api.createProject = async (body) => ({
      ...project('p2', body.name),
      ticket_prefix: body.ticket_prefix ?? 'P2'
    });
    await openAddProject();
    await submitProject('zebra');

    expect(fixture.store.projectModalOpen).toBe(false);
    expect(chip().textContent?.trim()).toBe('zebra');
    await openMenu();
    expect(document.activeElement?.textContent?.replace(/\s+/g, ' ').trim()).toBe('zebra ZEBRA');
  });

  test('changes nothing when the modal is cancelled', async () => {
    await openAddProject();
    press('Escape');

    expect(fixture.store.projectModalOpen).toBe(false);
    expect(fixture.store.projects.map((p) => p.id)).toEqual(['p1']);
    expect(chip().textContent?.trim()).toBe('Auto');
  });

  test('shows a creation error and keeps the selection', async () => {
    fixture.api.createProject = async () => {
      throw new Error('Folder does not exist');
    };
    await openAddProject();
    await submitProject('zebra');

    expect(fixture.store.toasts.map((t) => [t.variant, t.message])).toEqual([
      ['error', 'Folder does not exist']
    ]);
    expect(fixture.store.projectModalOpen).toBe(true);
    expect(chip().textContent?.trim()).toBe('Auto');
  });
});
