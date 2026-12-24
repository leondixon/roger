import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, beforeEach, describe, expect, test } from 'bun:test';
import type { DevErrorReport, OrchArtifact } from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'editable-doc-mermaid-'));
let app: typeof import('./fixtures/editableDocument');
const sentReports: DevErrorReport[] = [];
const captureCalls: unknown[] = [];

const mermaidArtifact: OrchArtifact = {
  id: 'oart_mermaid_1',
  task_id: 'task_1',
  decision_id: null,
  kind: 'mermaid',
  title: 'Background Plan Explainer Pipeline',
  path: null,
  content: 'flowchart TD\n  A --> B',
  version: 1,
  created_at: '2026-12-24T09:00:00Z'
};

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/editableDocument.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
    if (url.includes('/api/dev/error-reports') && typeof init?.body === 'string') {
      sentReports.push(JSON.parse(init.body) as DevErrorReport);
      return Response.json({ outcome: 'started', signature: 'sig', occurrences: 1, task_id: 't1' });
    }
    return Response.json({ error: 'offline' }, { status: 503 });
  }) as typeof fetch;

  (window as any).rogerDesktop = {
    getDevBackendStatus: async () => ({ enabled: true, state: 'clean' }),
    getDevBackendLog: async () => [],
    captureDevScreenshot: async (rect: unknown) => {
      captureCalls.push(rect);
      return null;
    }
  };
  app = await import(join(outdir, 'editableDocument.js'));
  app.installErrorReporter();
  await new Promise((resolve) => setTimeout(resolve, 20));
}, 60_000);

afterAll(async () => {
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

beforeEach(() => {
  sentReports.length = 0;
  captureCalls.length = 0;
  document.body.innerHTML = '';
});

async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    app.flushSync();
  }
}

describe('EditableDocumentView mermaid initial draft sync', () => {
  test('does not report Empty diagram definition when mounting a valid mermaid artifact', async () => {
    const host = document.createElement('div');
    host.setAttribute('data-autofix-artifact', mermaidArtifact.id);
    host.setAttribute('data-autofix-artifact-kind', mermaidArtifact.kind);
    document.body.appendChild(host);

    const view = app.mount(app.EditableDocumentView, {
      target: host,
      props: {
        artifact: mermaidArtifact,
        rawContent: 'flowchart TD\n  A --> B'
      }
    });

    try {
      await settle();
      await new Promise((resolve) => setTimeout(resolve, 1150));
      const emptyReports = sentReports.filter((r) => r.message === 'Empty diagram definition.');
      expect(emptyReports).toEqual([]);
      expect(captureCalls).toEqual([]);
    } finally {
      await app.unmount(view);
    }
  });

  test('renders markdown stored in a mermaid artifact without mounting MermaidCanvas', async () => {
    const markdownInMermaid: OrchArtifact = {
      ...mermaidArtifact,
      id: 'oart_mermaid_md_1',
      content: '# Pipeline Notes\n\nSome prose.'
    };
    const view = app.mount(app.EditableDocumentView, {
      target: document.body,
      props: {
        artifact: markdownInMermaid,
        rawContent: '# Pipeline Notes\n\nSome prose.'
      }
    });

    try {
      await settle();
      expect(document.querySelector('.mermaid-canvas')).toBeNull();
      expect(captureCalls).toEqual([]);
    } finally {
      await app.unmount(view);
    }
  });

  test('still reports genuinely empty mermaid artifacts', async () => {
    const emptyMermaid: OrchArtifact = {
      ...mermaidArtifact,
      id: 'oart_mermaid_empty_1',
      content: ''
    };
    const host = document.createElement('div');
    host.setAttribute('data-autofix-artifact', emptyMermaid.id);
    host.setAttribute('data-autofix-artifact-kind', emptyMermaid.kind);
    document.body.appendChild(host);

    const view = app.mount(app.EditableDocumentView, {
      target: host,
      props: {
        artifact: emptyMermaid,
        rawContent: ''
      }
    });

    try {
      await settle();
      expect(document.querySelector('[data-mermaid-error]')?.textContent).toContain(
        'Empty diagram definition.'
      );
      await new Promise((resolve) => setTimeout(resolve, 1150));
      expect(sentReports.some((r) => r.source === 'mermaid' && r.message === 'Empty diagram definition.')).toBe(
        true
      );
    } finally {
      await app.unmount(view);
    }
  });

  test('preserves unsaved edits across same-version artifact refreshes and resyncs on version bump', async () => {
    const view = app.mount(app.EditableDocumentHarness, {
      target: document.body,
      props: {
        initialArtifact: mermaidArtifact,
        initialContent: 'flowchart TD\n  A --> B'
      }
    });

    try {
      await settle();
      const sourceTab = Array.from(document.querySelectorAll('button[role="tab"]')).find(
        (btn) => btn.textContent?.trim() === 'Source'
      ) as HTMLButtonElement | undefined;
      expect(sourceTab).toBeDefined();
      sourceTab?.click();
      await settle();

      const textarea = document.querySelector('textarea') as HTMLTextAreaElement | null;
      expect(textarea).not.toBeNull();
      expect(textarea?.value).toBe('flowchart TD\n  A --> B');

      if (textarea) {
        textarea.value = 'flowchart TD\n  A --> C';
        textarea.dispatchEvent(new Event('input', { bubbles: true }));
      }
      await settle();
      expect(textarea?.value).toBe('flowchart TD\n  A --> C');

      view.update({ ...mermaidArtifact }, 'flowchart TD\n  A --> B');
      await settle();
      expect(textarea?.value).toBe('flowchart TD\n  A --> C');

      view.update({ ...mermaidArtifact, version: 2 }, 'flowchart TD\n  A --> D');
      await settle();
      expect(textarea?.value).toBe('flowchart TD\n  A --> D');
    } finally {
      await app.unmount(view);
    }
  });
});
