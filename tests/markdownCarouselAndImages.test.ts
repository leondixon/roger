import { describe, expect, test } from 'bun:test';
import {
  extractMarkdownHeadings,
  handleMarkdownClickEvent,
  parseCarouselSlides,
  renderMarkdown,
  splitCarouselSlides,
  splitMarkdownIntoBlocks,
  splitStreamingMarkdownBlocks
} from '../src/lib/markdown';

describe('4+ backtick fences & carousel blocks', () => {
  const sampleCarousel = [
    '## 1. Component Cards',
    '',
    '````carousel',
    '![Canonical Button variants](/Users/test/brain/screenshots/00-button.png)',
    '<!-- slide -->',
    '![PageHeader desktop & mobile](/Users/test/brain/screenshots/01-header.png)',
    '<!-- slide -->',
    '```ts',
    'const nested = "inside slide";',
    '```',
    '````'
  ].join('\n');

  test('splitCarouselSlides splits on <!-- slide --> outside nested fences', () => {
    const body = [
      '![First](/a.png)',
      '<!-- slide -->',
      '```html',
      '<!-- slide -->',
      '```',
      '<!-- slide -->',
      '![Third](/c.png)'
    ].join('\n');

    expect(splitCarouselSlides(body)).toEqual([
      '![First](/a.png)',
      '```html\n<!-- slide -->\n```',
      '![Third](/c.png)'
    ]);
  });

  test('splitMarkdownIntoBlocks parses carousel blocks with resolved local image slides', () => {
    const resolveImageUrl = (src: string) =>
      `http://127.0.0.1:47821/api/chats/c1/files/raw?path=${encodeURIComponent(src)}`;

    const blocks = splitMarkdownIntoBlocks(sampleCarousel, { resolveImageUrl });
    expect(blocks.map((b) => b.kind)).toEqual(['heading', 'carousel']);
    expect(blocks[1].lineStart).toBe(3);
    expect(blocks[1].lineEnd).toBe(11);
    expect(blocks[1].slides).toHaveLength(3);

    expect(blocks[1].slides?.[0].image).toEqual({
      src: 'http://127.0.0.1:47821/api/chats/c1/files/raw?path=%2FUsers%2Ftest%2Fbrain%2Fscreenshots%2F00-button.png',
      rawSrc: '/Users/test/brain/screenshots/00-button.png',
      alt: 'Canonical Button variants'
    });
    expect(blocks[1].slides?.[1].image?.alt).toBe('PageHeader desktop & mobile');
    expect(blocks[1].slides?.[2].image).toBeUndefined();
    expect(blocks[1].slides?.[2].html).toContain('<div class="code-block">');
    expect(blocks[1].slides?.[2].html).toContain('inside slide');
  });

  test('renderMarkdown renders 4-backtick carousel cleanly without stray backticks', () => {
    const resolveImageUrl = (src: string) => `/api/chats/c1/files/raw?path=${encodeURIComponent(src)}`;
    const html = renderMarkdown(sampleCarousel, { resolveImageUrl });

    expect(html).not.toContain('<p>`</p>');
    expect(html).not.toContain('<span class="code-lang">carousel</span>');
    expect(html).toContain('data-md-carousel="true"');
    expect(html).toContain('data-slide-count="3"');
    expect(html).toContain('class="md-img"');
    expect(html).toContain('data-md-img="true"');
    expect(html).toContain('Canonical Button variants');
    expect(html).toContain('/api/chats/c1/files/raw?path=%2FUsers%2Ftest%2Fbrain%2Fscreenshots%2F00-button.png');
    expect(html).toContain('1 / 3');
  });

  test('4-backtick non-carousel code fences keep inner 3-backtick fences intact', () => {
    const md = ['````markdown', '```ts', '# not a heading', 'const x = 1;', '```', '````'].join('\n');
    const html = renderMarkdown(md);
    expect(html).not.toContain('<p>`</p>');
    expect(html).toContain('<span class="code-lang">markdown</span>');
    expect(html).toContain('const x = 1;');
    expect(extractMarkdownHeadings(md)).toEqual([]);

    const stream = splitStreamingMarkdownBlocks(`${md}\n\nAfter`);
    expect(stream.completed).toEqual([md]);
    expect(stream.tail).toBe('After');
  });

  test('parseCarouselSlides keeps local image paths with spaces and file:// URLs', () => {
    const resolveImageUrl = (src: string) => `/raw?path=${encodeURIComponent(src)}`;
    const slides = parseCarouselSlides(
      [
        '![Space path](/Users/me/Library/Application Support/Clankers/shot (1).png)',
        '<!-- slide -->',
        '![File URL](file:///Users/me/shot%20two.png)'
      ].join('\n'),
      { resolveImageUrl }
    );
    expect(slides).toHaveLength(2);
    expect(slides[0].image?.src).toBe(
      '/raw?path=%2FUsers%2Fme%2FLibrary%2FApplication%20Support%2FClankers%2Fshot%20(1).png'
    );
    expect(slides[1].image?.src).toBe('/raw?path=%2FUsers%2Fme%2Fshot%20two.png');
  });

  test('rejects dangerous image URL schemes even when resolveImageUrl is supplied', () => {
    const resolveImageUrl = (src: string) => `/raw?path=${encodeURIComponent(src)}`;
    const html = renderMarkdown(
      '![bad](javascript:alert(1)) ![bad2](data:text/html;base64,PHNjcmlwdD4=)',
      { resolveImageUrl }
    );
    expect(html).not.toContain('<img');
  });
});

describe('GFM alert blockquotes', () => {
  test('renders > [!NOTE] and > [!WARNING] as structured md-alert callouts', () => {
    const md = [
      '> [!NOTE]',
      '> Storybook is currently crashing due to Next.js.',
      '> Rendered via `design:build` instead.',
      '',
      '> [!WARNING]',
      '> Breaking change ahead.',
      '',
      '> Plain blockquote line'
    ].join('\n');

    const html = renderMarkdown(md);
    expect(html).toContain('class="md-alert md-alert-note"');
    expect(html).toContain('<span>Note</span>');
    expect(html).toContain('<code>design:build</code>');
    expect(html).not.toContain('[!NOTE]');

    expect(html).toContain('class="md-alert md-alert-warning"');
    expect(html).toContain('<span>Warning</span>');

    expect(html).toContain('<blockquote>Plain blockquote line</blockquote>');
  });
});

describe('markdown click handlers for images', () => {
  test('handleMarkdownClickEvent delegates clicks on data-md-img images to onOpenImage', () => {
    let openedSrc = '';
    const fakeImg = {
      getAttribute: (name: string) => (name === 'src' ? '/raw?path=/shot.png' : null),
      alt: 'Proof screenshot'
    } as unknown as HTMLImageElement;

    const fakeEvent = {
      target: {
        closest: (selector: string) => (selector === 'img[data-md-img="true"]' ? fakeImg : null)
      },
      preventDefault: () => {},
      stopPropagation: () => {}
    } as unknown as MouseEvent;

    const handled = handleMarkdownClickEvent(fakeEvent, {
      onOpenImage: (el) => {
        openedSrc = el.getAttribute('src') ?? '';
      }
    });

    expect(handled).toBe(true);
    expect(openedSrc).toBe('/raw?path=/shot.png');
  });
});
