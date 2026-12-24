import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, afterEach, beforeAll, describe, expect, test } from 'bun:test';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'plan-document-'));
let app: typeof import('./fixtures/planDocument');
let instance: Record<string, any> | null = null;

const THREE_SECTIONS = [
  '## Alpha',
  'Alpha body.',
  '',
  '## Beta',
  'Beta body.',
  '',
  '## Gamma',
  'Gamma body.'
].join('\n');

const THREE_SECTIONS_PREV = [
  '## Alpha',
  'Old alpha body.',
  '',
  '## Beta',
  'Old beta body.',
  '',
  '## Gamma',
  'Old gamma body.'
].join('\n');

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/planDocument.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  app = await import(join(outdir, 'planDocument.js'));
}, 60_000);

afterEach(async () => {
  if (instance) {
    await app.unmount(instance);
    instance = null;
  }
  document.body.innerHTML = '';
});

afterAll(async () => {
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

async function settle() {
  for (let i = 0; i < 4; i++) {
    await new Promise((resolve) => setTimeout(resolve, 10));
    app.flushSync();
  }
}

describe('OrchestratorPlanDocument pager navigation', () => {
  test('does not throw when nextNavSection becomes null before pager teardown commits', async () => {
    instance = app.mount(app.PlanDocumentHarness, { target: document.body });
    app.flushSync();

    expect(document.querySelector('.pager-counter')?.textContent?.trim()).toBe('1 / 3');
    expect(document.querySelector('.pager-btn.next')?.textContent?.trim()).toContain('Beta');

    expect(() => {
      instance!.triggerNullNavCommit('plan-sec-beta', '## Beta\nBeta body.');
      app.flushSync();
    }).not.toThrow();

    await settle();
    expect(document.querySelector('.plan-doc-root')).toBeNull();
  });

  test('does not throw when prevNavSection becomes null before pager teardown commits', async () => {
    instance = app.mount(app.PlanDocumentHarness, { target: document.body });
    app.flushSync();

    const tabs = [...document.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
    tabs[2].click();
    app.flushSync();
    expect(document.querySelector('.pager-counter')?.textContent?.trim()).toBe('3 / 3');
    expect(document.querySelector('.pager-btn.prev')?.textContent?.trim()).toBe('Beta');

    expect(() => {
      instance!.triggerNullNavCommit('plan-sec-beta', '## Beta\nBeta body.');
      app.flushSync();
    }).not.toThrow();

    await settle();
    expect(document.querySelector('.plan-doc-root')).toBeNull();
  });

  test('does not throw in compare mode when adjacent nav sections become null during teardown', async () => {
    instance = app.mount(app.PlanDocumentHarness, { target: document.body });
    app.flushSync();

    instance.configure({
      decisionId: 'odec_cmp',
      revisionVersion: 2,
      previousMarkdown: THREE_SECTIONS_PREV,
      currentMarkdown: THREE_SECTIONS,
      initialComparing: true
    });
    app.flushSync();

    expect(document.querySelector('.compare-grid')).not.toBeNull();
    expect(document.querySelector('.pager-counter')?.textContent?.trim()).toBe('1 / 3');

    expect(() => {
      instance!.triggerNullNavCommit('plan-sec-beta', '## Beta\nBeta body.');
      app.flushSync();
    }).not.toThrow();

    await settle();
    expect(document.querySelector('.plan-doc-root')).toBeNull();
  });

  test('navigates across all sectioned plan tabs and updates pager labels cleanly', async () => {
    instance = app.mount(app.PlanDocumentHarness, { target: document.body });
    app.flushSync();

    const prevBtn = () => document.querySelector<HTMLButtonElement>('.pager-btn.prev')!;
    const nextBtn = () => document.querySelector<HTMLButtonElement>('.pager-btn.next')!;
    const counter = () => document.querySelector('.pager-counter')?.textContent?.trim();
    const heading = () => document.querySelector('.sec-title')?.textContent?.trim();

    expect(counter()).toBe('1 / 3');
    expect(heading()).toBe('Alpha');
    expect(prevBtn().disabled).toBe(true);
    expect(prevBtn().textContent?.trim()).toBe('Previous');
    expect(nextBtn().textContent?.trim()).toContain('Beta');

    nextBtn().click();
    app.flushSync();
    expect(counter()).toBe('2 / 3');
    expect(heading()).toBe('Beta');
    expect(prevBtn().disabled).toBe(false);
    expect(prevBtn().textContent?.trim()).toBe('Alpha');
    expect(nextBtn().textContent?.trim()).toContain('Gamma');

    nextBtn().click();
    app.flushSync();
    expect(counter()).toBe('3 / 3');
    expect(heading()).toBe('Gamma');
    expect(nextBtn().disabled).toBe(true);
    expect(nextBtn().textContent?.trim()).toBe('Next');

    prevBtn().click();
    app.flushSync();
    prevBtn().click();
    app.flushSync();
    expect(counter()).toBe('1 / 3');
    expect(heading()).toBe('Alpha');
    expect(prevBtn().disabled).toBe(true);
    expect(prevBtn().textContent?.trim()).toBe('Previous');
  });
});
