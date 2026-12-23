import { describe, expect, test } from 'bun:test';
import { classifyToolCall, parseWebSearchResults } from '../src/lib/toolSteps';
import { renderMarkdown } from '../src/lib/markdown';
import type { ToolCallRecord } from '../src/lib/types';

function tc(partial: Partial<ToolCallRecord>): ToolCallRecord {
  return { id: Math.random().toString(36).slice(2), title: '', kind: '', status: 'completed', ...partial };
}

describe('classifyToolCall', () => {
  test('separates web searches from page fetches', () => {
    expect(classifyToolCall(tc({ kind: 'fetch', title: '"svelte runes"', input: { query: 'svelte runes' } }))).toBe(
      'web_search'
    );
    expect(classifyToolCall(tc({ kind: 'fetch', title: 'Fetch https://svelte.dev', input: { url: 'https://svelte.dev' } }))).toBe(
      'web_fetch'
    );
    expect(classifyToolCall(tc({ kind: 'other', title: 'Searching the web' }))).toBe('web_search');
  });

  test('keeps code search, reads, edits and commands distinct', () => {
    expect(classifyToolCall(tc({ kind: 'search', input: { pattern: 'foo' } }))).toBe('search');
    expect(classifyToolCall(tc({ kind: 'read', input: { file_path: '/a.ts' } }))).toBe('read');
    expect(classifyToolCall(tc({ kind: 'edit', input: { file_path: '/a.ts' } }))).toBe('edit');
    expect(classifyToolCall(tc({ kind: 'execute', input: { command: 'ls' } }))).toBe('execute');
  });
});

describe('parseWebSearchResults', () => {
  test('parses the Links JSON block from Claude WebSearch output', () => {
    const output =
      'Web search results for query: "svelte"\n\nLinks: [{"title":"Svelte docs","url":"https://svelte.dev/docs"},{"title":"Kit","url":"https://www.kit.svelte.dev/"}]\n\nSummary text https://svelte.dev/docs';
    expect(parseWebSearchResults(output)).toEqual([
      { title: 'Svelte docs', url: 'https://svelte.dev/docs', domain: 'svelte.dev' },
      { title: 'Kit', url: 'https://www.kit.svelte.dev/', domain: 'kit.svelte.dev' }
    ]);
  });

  test('accepts structured result arrays and ignores non-http URLs', () => {
    const output = {
      results: [
        { title: 'One', url: 'https://one.example/a' },
        { title: 'Bad', url: 'javascript:alert(1)' },
        { name: 'Two', link: 'http://two.example' }
      ]
    };
    expect(parseWebSearchResults(output).map((r) => r.domain)).toEqual(['one.example', 'two.example']);
  });

  test('falls back to markdown links in plain text', () => {
    expect(parseWebSearchResults('See [Bun](https://bun.sh/docs).')).toEqual([
      { title: 'Bun', url: 'https://bun.sh/docs', domain: 'bun.sh' }
    ]);
  });
});

describe('markdown domain chips', () => {
  test('render bare URLs and citation links as grey domain chips when enabled', () => {
    const html = renderMarkdown(
      'See https://www.example.com/a?b=1 and [1](https://docs.rs/tokio) but keep [Svelte docs](https://svelte.dev/docs).',
      { domainChips: true }
    );
    expect(html).toContain(
      '<a href="https://www.example.com/a?b=1" target="_blank" rel="noopener noreferrer" data-md-link="true" class="md-domain-chip" title="https://www.example.com/a?b=1">example.com</a>'
    );
    expect(html).toContain('class="md-domain-chip" title="https://docs.rs/tokio">docs.rs</a>');
    expect(html).toContain(
      '<a href="https://svelte.dev/docs" target="_blank" rel="noopener noreferrer" data-md-link="true">Svelte docs</a>'
    );
  });

  test('stay off by default so other surfaces render plain links', () => {
    const html = renderMarkdown('Bare https://example.com/path here');
    expect(html).not.toContain('md-domain-chip');
    expect(html).toContain('>https://example.com/path</a>');
  });

  test('never chip file links or code', () => {
    const html = renderMarkdown('`https://example.com` and [a.rs](file:///repo/a.rs)', { domainChips: true });
    expect(html).not.toContain('md-domain-chip');
  });
});
