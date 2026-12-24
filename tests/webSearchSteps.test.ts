import { describe, expect, test } from 'bun:test';
import { renderMarkdown } from '../src/lib/markdown';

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
