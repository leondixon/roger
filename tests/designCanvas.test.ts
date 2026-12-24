import { describe, expect, test } from 'bun:test';
import {
  collectAnnotationFiles,
  compileDesignBundleToHtml,
  detectScriptLanguage,
  formatAnnotationsForThreadPrompt,
  isDesignArtifactKind,
  isEditableDocumentKind,
  parseDesignContent
} from '../src/lib/designCanvas';
import type { OrchArtifactAnnotation } from '../src/lib/types';

describe('parseDesignContent', () => {
  test('returns single_html for standard HTML mockups', () => {
    const res = parseDesignContent('<!doctype html><html><body><h1>Hello</h1></body></html>');
    expect(res.format).toBe('single_html');
    expect(res.variants).toEqual([]);
  });

  test('extracts declarative <template data-variant> prototypes', () => {
    const html = `
      <!doctype html><html><body>
      <template data-variant="Option A · Compact" data-variant-description="Dense cards"><div>A</div></template>
      <template data-variant="Option B · Split" data-variant-id="split-view"><div>B</div></template>
      </body></html>
    `;
    const res = parseDesignContent(html);
    expect(res.format).toBe('template_variants');
    expect(res.variants).toEqual([
      { id: 'option-a-compact', label: 'Option A · Compact', description: 'Dense cards' },
      { id: 'split-view', label: 'Option B · Split', description: undefined }
    ]);
  });

  test('parses JSON variant bundles', () => {
    const json = JSON.stringify({
      title: 'Flow',
      variants: [
        { id: 'v1', label: 'Step 1', html: '<div>One</div>', css: '.a{color:red}' },
        { label: 'Step 2', html: '<div>Two</div>' }
      ]
    });
    const res = parseDesignContent(json);
    expect(res.format).toBe('json_bundle');
    expect(res.variants.length).toBe(2);
    expect(res.variants[0]).toEqual({
      id: 'v1',
      label: 'Step 1',
      description: undefined,
      html: '<div>One</div>',
      css: '.a{color:red}'
    });
    expect(res.variants[1].id).toBe('step-2');
    expect(res.variants[1].label).toBe('Step 2');
  });

  test('compileDesignBundleToHtml compiles valid JSON bundles and returns null otherwise', () => {
    expect(compileDesignBundleToHtml('<div>plain html</div>')).toBeNull();
    expect(compileDesignBundleToHtml('{bad json')).toBeNull();
    const compiled = compileDesignBundleToHtml(
      JSON.stringify({
        title: 'Pricing "Flow"',
        css: '.btn{padding:8px}',
        variants: [
          { id: 'opt-a', label: 'Option A', html: '<button class="btn">Buy</button>', css: '.btn{color:#fff}' },
          { label: 'Option B', html: '<section>Alt</section>' }
        ]
      })
    );
    expect(compiled).not.toBeNull();
    expect(compiled!).toContain('id="roger-variant-mount"');
    expect(compiled!).toContain('data-variant="Option A"');
    expect(compiled!).toContain('data-variant-id="opt-a"');
    expect(compiled!).toContain('data-variant="Option B"');
    expect(compiled!).toContain('data-variant-id="option-b"');
    expect(compiled!).toContain('<style>.btn{color:#fff}</style><button class="btn">Buy</button>');
  });
});

describe('kind helpers & script language detection', () => {
  test('classifies design and editable document kinds accurately', () => {
    expect(isDesignArtifactKind('design')).toBe(true);
    expect(isDesignArtifactKind('mockup')).toBe(true);
    expect(isDesignArtifactKind('spec')).toBe(false);

    expect(isEditableDocumentKind('spec')).toBe(true);
    expect(isEditableDocumentKind('doc')).toBe(true);
    expect(isEditableDocumentKind('mermaid')).toBe(true);
    expect(isEditableDocumentKind('script')).toBe(true);
    expect(isEditableDocumentKind('image')).toBe(false);
  });

  test('detects script language from metadata, path, title, or shebang', () => {
    expect(
      detectScriptLanguage({ path: null, title: 'run', metadata: { language: 'SQL' }, content: null })
    ).toBe('sql');
    expect(
      detectScriptLanguage({ path: 'scripts/deploy.sh', title: 'Deploy', metadata: {}, content: null })
    ).toBe('bash');
    expect(
      detectScriptLanguage({
        path: null,
        title: 'helper',
        metadata: {},
        content: '#!/usr/bin/env python3\nprint("ok")'
      })
    ).toBe('python');
  });
});

describe('formatAnnotationsForThreadPrompt', () => {
  test('groups spatial pins by variant and includes inline doc comments and artifact_id', () => {
    const anns: OrchArtifactAnnotation[] = [
      {
        id: 'ann_1',
        artifact_id: 'oart_123',
        task_id: 'otask_1',
        kind: 'pin',
        status: 'open',
        body: 'Make this CTA amber.',
        quote: null,
        heading: null,
        line_start: null,
        line_end: null,
        variant_id: 'opt-a',
        x_pct: 74.4,
        y_pct: 80.1,
        selector: '#cta-primary',
        element_label: 'Primary CTA',
        viewport: 'desktop',
        attachments: [],
        created_at: '2026-12-21T00:00:00Z',
        updated_at: '2026-12-21T00:00:00Z'
      },
      {
        id: 'ann_2',
        artifact_id: 'oart_123',
        task_id: 'otask_1',
        kind: 'text',
        status: 'open',
        body: 'Clarify error copy.',
        quote: 'Something went wrong.',
        heading: 'Error Handling',
        line_start: 12,
        line_end: 14,
        variant_id: null,
        x_pct: null,
        y_pct: null,
        selector: null,
        element_label: null,
        viewport: null,
        attachments: [],
        created_at: '2026-12-21T00:00:01Z',
        updated_at: '2026-12-21T00:00:01Z'
      }
    ];

    const prompt = formatAnnotationsForThreadPrompt({
      artifact: {
        id: 'oart_123',
        kind: 'design',
        title: 'Billing Flow',
        version: 2,
        edited_by_user: true
      },
      annotations: anns,
      includeUserEdits: true,
      userEditSummary: 'Updated headline copy'
    });

    expect(prompt).toContain('oart_123');
    expect(prompt).toContain('v2');
    expect(prompt).toContain('Updated headline copy');
    expect(prompt).toContain('Spatial pins (opt-a)');
    expect(prompt).toContain('Primary CTA · `#cta-primary` · (74%, 80%) · desktop');
    expect(prompt).toContain('Make this CTA amber.');
    expect(prompt).toContain('Inline document comments');
    expect(prompt).toContain('§ Error Handling · L12-14');
    expect(prompt).toContain('> Something went wrong.');
    expect(prompt).toContain('task_publish_artifact');
  });
});

describe('annotation files', () => {
  const file = (id: string) => ({
    id,
    filename: `${id}.png`,
    original_name: 'shot.png',
    mime: 'image/png',
    size: 12,
    url: `/api/attachments/${id}.png`,
    is_image: true,
    created_at: '2026-12-21T00:00:00Z'
  });

  const comment = (
    patch: Pick<OrchArtifactAnnotation, 'id' | 'kind' | 'body' | 'attachments'>
  ): OrchArtifactAnnotation => ({
    artifact_id: 'oart_1',
    task_id: 'otask_1',
    status: 'open',
    quote: null,
    heading: null,
    line_start: null,
    line_end: null,
    variant_id: null,
    x_pct: null,
    y_pct: null,
    selector: null,
    element_label: null,
    viewport: null,
    created_at: '2026-12-21T00:00:00Z',
    updated_at: '2026-12-21T00:00:00Z',
    ...patch
  });

  const comments = [
    comment({ id: 'ann_1', kind: 'pin', body: '', attachments: [file('a'), file('b')] }),
    comment({ id: 'ann_2', kind: 'text', body: 'Like this', attachments: [file('b')] })
  ];

  test('lists the files under each comment and reads sensibly without text', () => {
    const prompt = formatAnnotationsForThreadPrompt({
      artifact: { id: 'oart_1', kind: 'design', title: 'Flow', version: 1, edited_by_user: false },
      annotations: comments
    });

    expect(prompt).toContain(
      '1. **Canvas area** — See attached files\n   Files: shot.png (a.png), shot.png (b.png)'
    );
    expect(prompt).toContain('2. Like this\n   Files: shot.png (b.png)');
  });

  test('collects each comment file once', () => {
    expect(collectAnnotationFiles(comments).map((f) => f.id)).toEqual(['a', 'b']);
  });
});
