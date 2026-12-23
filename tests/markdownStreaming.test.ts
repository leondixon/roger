import { beforeEach, describe, expect, test } from 'bun:test';
import {
  clearMarkdownCache,
  getMarkdownCacheSize,
  renderMarkdown,
  splitStreamingMarkdownBlocks
} from '../src/lib/markdown';

beforeEach(() => {
  clearMarkdownCache();
});

describe('renderMarkdown cache option', () => {
  test('skips cache when { cache: false } and avoids polluting or evicting cached entries', () => {
    const cachedHtml = renderMarkdown('**Hello cached**');
    expect(cachedHtml).toContain('<strong>Hello cached</strong>');
    expect(getMarkdownCacheSize()).toBe(1);

    // Stream 600 prefixes with { cache: false } — cache size must stay 1
    for (let i = 1; i <= 600; i++) {
      const html = renderMarkdown(`Streaming token ${i}`, { cache: false });
      expect(html).toContain(`Streaming token ${i}`);
    }
    expect(getMarkdownCacheSize()).toBe(1);

    // Default (cache: true) caches normally
    renderMarkdown('Another finished message');
    expect(getMarkdownCacheSize()).toBe(2);
  });
});

describe('splitStreamingMarkdownBlocks', () => {
  test('handles empty input, single paragraph, and trailing single newline without premature split', () => {
    expect(splitStreamingMarkdownBlocks('')).toEqual({ completed: [], tail: '' });
    expect(splitStreamingMarkdownBlocks('Hello world')).toEqual({
      completed: [],
      tail: 'Hello world'
    });
    expect(splitStreamingMarkdownBlocks('Hello world\n')).toEqual({
      completed: [],
      tail: 'Hello world\n'
    });
    expect(splitStreamingMarkdownBlocks('Hello world\n\n')).toEqual({
      completed: ['Hello world'],
      tail: ''
    });
  });

  test('splits paragraphs at blank lines while keeping trailing open paragraph in tail', () => {
    expect(splitStreamingMarkdownBlocks('Para 1\n\nPara 2\n\nPara 3')).toEqual({
      completed: ['Para 1', 'Para 2'],
      tail: 'Para 3'
    });
  });

  test('keeps open fenced code blocks (including internal blank lines) in tail and renders via closeOpenFence', () => {
    const input = 'Intro paragraph\n\n```ts\nconst a = 1;\n\nconst b = 2;';
    const { completed, tail } = splitStreamingMarkdownBlocks(input);

    expect(completed).toEqual(['Intro paragraph']);
    expect(tail).toBe('```ts\nconst a = 1;\n\nconst b = 2;');

    const tailHtml = renderMarkdown(tail, { cache: false });
    expect(tailHtml).toContain('<div class="code-block">');
    expect(tailHtml).toContain('const a = 1;');
    expect(tailHtml).toContain('const b = 2;');
  });

  test('seals closed code fences as completed blocks once followed by a newline or subsequent content', () => {
    const withAfter = 'Intro\n\n```ts\nconst x = 1;\n```\nAfter';
    expect(splitStreamingMarkdownBlocks(withAfter)).toEqual({
      completed: ['Intro', '```ts\nconst x = 1;\n```'],
      tail: 'After'
    });

    const withNewline = 'Intro\n```ts\nconst x = 1;\n```\n';
    expect(splitStreamingMarkdownBlocks(withNewline)).toEqual({
      completed: ['Intro', '```ts\nconst x = 1;\n```'],
      tail: ''
    });

    // Opening fence directly after paragraph flushes the paragraph immediately
    const openRightAfter = 'Here is code:\n```js\nconsole.log(1);';
    expect(splitStreamingMarkdownBlocks(openRightAfter)).toEqual({
      completed: ['Here is code:'],
      tail: '```js\nconsole.log(1);'
    });
  });

  test('keeps loose lists together until a non-list block begins', () => {
    const stillStreamingList = '# Steps\n\n1. First\n\n2. Second\n\n';
    expect(splitStreamingMarkdownBlocks(stillStreamingList)).toEqual({
      completed: ['# Steps'],
      tail: '1. First\n\n2. Second\n\n'
    });

    const finishedList = '# Steps\n\n1. First\n\n2. Second\n\nDone!';
    const result = splitStreamingMarkdownBlocks(finishedList);
    expect(result).toEqual({
      completed: ['# Steps', '1. First\n\n2. Second'],
      tail: 'Done!'
    });

    const listHtml = renderMarkdown(result.completed[1]);
    expect(listHtml).toBe('<ol><li>First</li><li>Second</li></ol>');
  });

  test('preserves completed block stability across incremental streaming tokens', () => {
    const full = 'First block.\n\n```ts\nconst a = 1;\n```\n\nFinal words here.';
    let previousCompleted: string[] = [];

    for (let i = 1; i <= full.length; i++) {
      const { completed } = splitStreamingMarkdownBlocks(full.slice(0, i));
      // Once a block enters `completed`, it must never mutate on subsequent tokens
      for (let idx = 0; idx < previousCompleted.length; idx++) {
        expect(completed[idx]).toBe(previousCompleted[idx]);
      }
      previousCompleted = completed;
    }
    expect(previousCompleted).toEqual(['First block.', '```ts\nconst a = 1;\n```']);
  });
});
