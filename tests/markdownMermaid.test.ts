import { describe, expect, test } from 'bun:test';
import {
  closeOpenFence,
  handleMarkdownClickEvent,
  renderMarkdown,
  splitMarkdownIntoBlocks,
  splitStreamingMarkdownBlocks
} from '../src/lib/markdown';

interface FakeEl {
  hidden: boolean;
  textContent: string;
  dataset: Record<string, string>;
  attrs: Map<string, string>;
  classes: Set<string>;
  classList: {
    contains: (cls: string) => boolean;
    add: (cls: string) => void;
    remove: (cls: string) => void;
    toggle: (cls: string, force?: boolean) => boolean;
  };
  getAttribute: (name: string) => string | null;
  setAttribute: (name: string, value: string) => void;
  closest: (selector: string) => FakeEl | null;
  querySelector: (selector: string) => FakeEl | null;
}

function makeFakeEl(opts?: {
  classes?: string[];
  hidden?: boolean;
  textContent?: string;
  attrs?: Record<string, string>;
  dataset?: Record<string, string>;
  children?: Record<string, FakeEl>;
  ancestors?: Record<string, FakeEl>;
}): FakeEl {
  const classes = new Set(opts?.classes ?? []);
  const attrs = new Map(Object.entries(opts?.attrs ?? {}));
  const dataset = { ...(opts?.dataset ?? {}) };
  const el: FakeEl = {
    hidden: opts?.hidden ?? false,
    textContent: opts?.textContent ?? '',
    dataset,
    attrs,
    classes,
    classList: {
      contains: (cls) => classes.has(cls),
      add: (cls) => {
        classes.add(cls);
      },
      remove: (cls) => {
        classes.delete(cls);
      },
      toggle: (cls, force) => {
        const next = force ?? !classes.has(cls);
        if (next) classes.add(cls);
        else classes.delete(cls);
        return next;
      }
    },
    getAttribute: (name) => attrs.get(name) ?? null,
    setAttribute: (name, value) => {
      attrs.set(name, value);
    },
    closest: (selector) => opts?.ancestors?.[selector] ?? null,
    querySelector: (selector) => opts?.children?.[selector] ?? null
  };
  return el;
}

function makeClickEvent(target: FakeEl): MouseEvent {
  return {
    target,
    preventDefault: () => {},
    stopPropagation: () => {}
  } as unknown as MouseEvent;
}

function decodeHtmlAttr(val: string): string {
  return val
    .replace(/&#10;/g, '\n')
    .replace(/&#39;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&gt;/g, '>')
    .replace(/&lt;/g, '<')
    .replace(/&amp;/g, '&');
}

describe('mermaid fenced code blocks', () => {
  const flowchartSource = [
    'flowchart LR',
    '  UI["Desktop App"] <-->|JSON-RPC| API["Rust Backend"]',
    '  API <-->|SQL| DB[("SQLite: clankers.db")]'
  ].join('\n');

  test('renders closed flowchart LR into .md-mermaid with source attr, Code toggle, and Copy button', () => {
    const md = `\`\`\`mermaid\n${flowchartSource}\n\`\`\``;
    const html = renderMarkdown(md, { cache: false });

    expect(html).toContain('<div class="md-mermaid" data-md-mermaid="true"');
    expect(html).not.toContain('class="code-block"');
    expect(html).toContain('<span class="code-lang">mermaid</span>');
    expect(html).toContain('data-mermaid-toggle="true"');
    expect(html).toContain('aria-pressed="false"');
    expect(html).toContain('aria-label="Show mermaid source"');
    expect(html).toContain('>Code</button>');
    expect(html).toContain('class="code-copy-btn"');
    expect(html).toContain('aria-label="Copy mermaid source"');
    expect(html).toContain('data-mermaid-stage="true"');
    expect(html).toContain('Rendering diagram…');
    expect(html).toContain('data-mermaid-error="true" role="alert" hidden');
    expect(html).toContain('data-mermaid-code="true" hidden tabindex="0"');

    const sourceMatch = html.match(/data-mermaid-source="([^"]*)"/);
    expect(sourceMatch).not.toBeNull();
    expect(decodeHtmlAttr(sourceMatch![1])).toBe(flowchartSource);

    const copyMatch = html.match(/data-code="([^"]*)"/);
    expect(copyMatch).not.toBeNull();
    expect(decodeHtmlAttr(copyMatch![1])).toBe(flowchartSource);

    // Case-insensitive language tag
    const upperHtml = renderMarkdown('```MERMAID\ngraph TD\n  A --> B\n```', { cache: false });
    expect(upperHtml).toContain('data-md-mermaid="true"');
  });

  test('renders unclosed streaming mermaid fence as visible source without stage or toggle', () => {
    const partial = '```mermaid\nflowchart LR\n  A["Client"] -->';
    const html = renderMarkdown(partial, { cache: false });

    expect(html).toContain('<div class="md-mermaid is-streaming" data-md-mermaid="streaming">');
    expect(html).toContain('Streaming…');
    expect(html).toContain('class="code-copy-btn"');
    expect(html).toContain('data-mermaid-code="true" tabindex="0"');
    expect(html).not.toContain('data-mermaid-code="true" hidden');
    expect(html).not.toContain('data-mermaid-stage="true"');
    expect(html).not.toContain('data-mermaid-toggle="true"');
    expect(html).toContain('flowchart LR\n  A[&quot;Client&quot;] --&gt;');

    // Trailing newline before closing fence matches closeOpenFence (no phantom blank line)
    const partialWithNl = '```mermaid\nflowchart LR\n  A --> B\n';
    expect(closeOpenFence(partialWithNl)).toBe('```mermaid\nflowchart LR\n  A --> B\n```');
    const htmlWithNl = renderMarkdown(partialWithNl, { cache: false });
    const copyMatch = htmlWithNl.match(/data-code="([^"]*)"/);
    expect(copyMatch).not.toBeNull();
    expect(decodeHtmlAttr(copyMatch![1])).toBe('flowchart LR\n  A --> B');

    // Closed fence switches to data-md-mermaid="true"
    const closedHtml = renderMarkdown('```mermaid\nflowchart LR\n  A --> B\n```', { cache: false });
    expect(closedHtml).toContain('data-md-mermaid="true"');
    expect(closedHtml).not.toContain('data-md-mermaid="streaming"');
  });

  test('splitStreamingMarkdownBlocks keeps open mermaid fence in tail and seals closed block', () => {
    const streaming = `Intro text\n\n\`\`\`mermaid\nflowchart LR\n  A --> B\n\n  B --> C`;
    const openSplit = splitStreamingMarkdownBlocks(streaming);
    expect(openSplit.completed).toEqual(['Intro text']);
    expect(openSplit.tail).toBe('```mermaid\nflowchart LR\n  A --> B\n\n  B --> C');
    expect(renderMarkdown(openSplit.tail, { cache: false })).toContain('data-md-mermaid="streaming"');

    const closed = `${streaming}\n\`\`\`\n\nSummary below.`;
    const closedSplit = splitStreamingMarkdownBlocks(closed);
    expect(closedSplit.completed).toEqual([
      'Intro text',
      '```mermaid\nflowchart LR\n  A --> B\n\n  B --> C\n```'
    ]);
    expect(closedSplit.tail).toBe('Summary below.');
    expect(renderMarkdown(closedSplit.completed[1], { cache: false })).toContain(
      'data-md-mermaid="true"'
    );
  });

  test('splitMarkdownIntoBlocks produces accurate line ranges and mermaid HTML', () => {
    const doc = [
      '# Architecture',
      '',
      '```mermaid',
      flowchartSource,
      '```',
      '',
      'Notes after diagram.'
    ].join('\n');

    const blocks = splitMarkdownIntoBlocks(doc);
    expect(blocks.map((b) => b.kind)).toEqual(['heading', 'code', 'paragraph']);
    expect(blocks[1].lineStart).toBe(3);
    expect(blocks[1].lineEnd).toBe(7);
    expect(blocks[1].heading).toBe('Architecture');
    expect(blocks[1].html).toContain('data-md-mermaid="true"');
    expect(blocks[1].html).not.toContain('class="code-block"');
  });

  test('handleMarkdownClickEvent toggles Code/Diagram and copies raw mermaid source', () => {
    const stageEl = makeFakeEl({ hidden: false });
    const codeEl = makeFakeEl({ hidden: true });
    const container = makeFakeEl({
      classes: ['md-mermaid'],
      children: {
        '[data-mermaid-stage="true"]': stageEl,
        '[data-mermaid-code="true"]': codeEl
      }
    });
    const toggleBtn = makeFakeEl({
      textContent: 'Code',
      attrs: { 'aria-pressed': 'false', 'aria-label': 'Show mermaid source' }
    });
    toggleBtn.closest = (selector) => {
      if (selector === 'button[data-mermaid-toggle="true"]') return toggleBtn;
      if (selector === '.md-mermaid') return container;
      return null;
    };

    // Switch to Code view
    expect(handleMarkdownClickEvent(makeClickEvent(toggleBtn), {})).toBe(true);
    expect(container.classList.contains('is-source')).toBe(true);
    expect(stageEl.hidden).toBe(true);
    expect(codeEl.hidden).toBe(false);
    expect(toggleBtn.getAttribute('aria-pressed')).toBe('true');
    expect(toggleBtn.getAttribute('aria-label')).toBe('Show mermaid diagram');
    expect(toggleBtn.textContent).toBe('Diagram');

    // Switch back to Diagram view
    expect(handleMarkdownClickEvent(makeClickEvent(toggleBtn), {})).toBe(true);
    expect(container.classList.contains('is-source')).toBe(false);
    expect(stageEl.hidden).toBe(false);
    expect(codeEl.hidden).toBe(true);
    expect(toggleBtn.getAttribute('aria-pressed')).toBe('false');
    expect(toggleBtn.getAttribute('aria-label')).toBe('Show mermaid source');
    expect(toggleBtn.textContent).toBe('Code');

    // Copy button passes raw mermaid source to onCopyCode
    let copied = '';
    const copyBtn = makeFakeEl({
      dataset: { code: flowchartSource }
    });
    copyBtn.closest = (selector) => (selector === '.code-copy-btn' ? copyBtn : null);
    expect(
      handleMarkdownClickEvent(makeClickEvent(copyBtn), {
        onCopyCode: (code) => {
          copied = code;
          return true;
        }
      })
    ).toBe(true);
    expect(copied).toBe(flowchartSource);
  });

  test('escapes malicious HTML and attribute payloads inside mermaid source', () => {
    const payload = [
      'flowchart LR',
      '  A["<script>alert(1)</script>"] --> B["\\"><img src=x onerror=alert(\'xss\')>"]',
      '  B --> C[("a & b")]'
    ].join('\n');

    const closedHtml = renderMarkdown(`\`\`\`mermaid\n${payload}\n\`\`\``, { cache: false });
    expect(closedHtml).not.toContain('<script>');
    expect(closedHtml).not.toContain('<img ');
    expect(closedHtml).toContain('&lt;script&gt;alert(1)&lt;/script&gt;');
    expect(closedHtml).toContain('&lt;img src=x onerror=alert(&#39;xss&#39;)&gt;');
    const attrMatch = closedHtml.match(/data-mermaid-source="([^"]*)"/);
    expect(attrMatch).not.toBeNull();
    expect(decodeHtmlAttr(attrMatch![1])).toBe(payload);

    const streamingHtml = renderMarkdown(`\`\`\`mermaid\n${payload}`, { cache: false });
    expect(streamingHtml).not.toContain('<script>');
    expect(streamingHtml).not.toContain('<img ');
    expect(streamingHtml).toContain('&lt;script&gt;alert(1)&lt;/script&gt;');
  });
});
