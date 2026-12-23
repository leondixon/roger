import { describe, expect, test } from 'bun:test';
import { renderMarkdown } from '../src/lib/markdown';

describe('ordered lists in markdown', () => {
  test('keeps loose ordered list with nested bullets in a single <ol>', () => {
    const md = [
      '1. **Single-user vs. Multiplayer**',
      '   - First bullet',
      '   - Second bullet',
      '',
      '2. **Cloud-only execution vs. Mac-local work**',
      '   - Another bullet',
      '',
      '3. **"AI Slack spam" fatigue**',
      '   - Final bullet',
      '',
      '4. **Screen real estate**'
    ].join('\n');

    const html = renderMarkdown(md);
    const olMatches = html.match(/<ol\b[^>]*>/g) ?? [];
    expect(olMatches).toHaveLength(1);
    expect(olMatches[0]).toBe('<ol>');
    expect(html).toContain('<li><strong>Single-user vs. Multiplayer</strong><ul>');
    expect(html).toContain('</li><li><strong>Cloud-only execution vs. Mac-local work</strong><ul>');
    expect(html).toContain('</li><li><strong>&quot;AI Slack spam&quot; fatigue</strong><ul>');
    expect(html).toContain('</li><li><strong>Screen real estate</strong></li></ol>');
  });

  test('keeps loose ordered list using repeated 1. markers in a single <ol>', () => {
    const md = ['1. First option', '', '1. Second option', '', '1. Third option'].join('\n');
    const html = renderMarkdown(md);
    expect(html).toBe('<ol><li>First option</li><li>Second option</li><li>Third option</li></ol>');
  });

  test('preserves start attribute when an ordered list is interrupted by a code block', () => {
    const md = [
      '1. First step',
      '',
      '```bash',
      'echo hi',
      '```',
      '',
      '2. Second step',
      '3. Third step'
    ].join('\n');

    const html = renderMarkdown(md);
    expect(html).toContain('<ol><li>First step</li></ol>');
    expect(html).toContain('<ol start="2"><li>Second step</li><li>Third step</li></ol>');
  });

  test('preserves non-1 start numbers including 0 and nested ordered lists', () => {
    expect(renderMarkdown('0. Zero\n1. One')).toBe('<ol start="0"><li>Zero</li><li>One</li></ol>');
    expect(renderMarkdown('- Parent\n  3. Sub three\n  4. Sub four')).toBe(
      '<ul><li>Parent<ol start="3"><li>Sub three</li><li>Sub four</li></ol></li></ul>'
    );
  });

  test('switches cleanly between unordered and ordered lists across blank lines', () => {
    const md = ['- Bullet A', '', '2. Ordered two', '3. Ordered three'].join('\n');
    const html = renderMarkdown(md);
    expect(html).toBe('<ul><li>Bullet A</li></ul><ol start="2"><li>Ordered two</li><li>Ordered three</li></ol>');
  });
});
