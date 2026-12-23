import { describe, expect, test } from 'bun:test';
import { isMarkdownDocument } from '../src/lib/mermaid';

describe('isMarkdownDocument', () => {
  test.each([
    ['a heading and table', '# Event Reference\n\n| Owner | Name |\n|---|---|\n| a | b |'],
    ['prose before the first heading', 'Grounded in `main`.\n\n## Events\n\n- one'],
    ['a fenced diagram', '```mermaid\nflowchart TD\n  A --> B\n```'],
    ['frontmatter before a heading', '---\ntitle: Notes\n---\n# Notes']
  ])('detects a Markdown document with %s', (_name, source) => {
    expect(isMarkdownDocument(source)).toBe(true);
  });

  test.each([
    ['a valid diagram', 'flowchart TD\n  A --> B'],
    ['a broken diagram', 'flowchart TD\n  A -->'],
    ['a mistyped header', 'flowchrt TD\n  A --> B'],
    ['comments and init directives', '%% note\n%%{init: {\n  "theme": "base"\n}}%%\nsequenceDiagram\n  A->>B: hi'],
    ['frontmatter', '---\ntitle: Flow\n---\nflowchart LR\n  A --> B'],
    ['a Markdown string label', 'flowchart TD\n  A["`\n# Heading\n`"]'],
    ['nothing', '  ']
  ])('leaves %s for the Mermaid renderer', (_name, source) => {
    expect(isMarkdownDocument(source)).toBe(false);
  });
});
