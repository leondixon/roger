import { describe, expect, test } from 'bun:test';
import { renderMarkdown, splitMarkdownIntoBlocks } from '../src/lib/markdown';

describe('GFM tables in markdown', () => {
  test('renders tables with 1-hyphen separator rows', () => {
    const md = ['| Name | Role |', '| - | - |', '| Alice | Engineer |', '| Bob | Designer |'].join('\n');

    expect(renderMarkdown(md)).toBe(
      '<div class="md-table-wrap"><table>' +
        '<thead><tr><th scope="col">Name</th><th scope="col">Role</th></tr></thead>' +
        '<tbody>' +
        '<tr><td>Alice</td><td>Engineer</td></tr>' +
        '<tr><td>Bob</td><td>Designer</td></tr>' +
        '</tbody></table></div>'
    );
  });

  test('renders tables with 2-hyphen separator rows', () => {
    const md = [
      '| Col A | Col B | Col C | Col D |',
      '| -- | -- | -- | -- |',
      '| 1 | 2 | 3 | 4 |'
    ].join('\n');

    expect(renderMarkdown(md)).toBe(
      '<div class="md-table-wrap"><table>' +
        '<thead><tr>' +
        '<th scope="col">Col A</th><th scope="col">Col B</th><th scope="col">Col C</th><th scope="col">Col D</th>' +
        '</tr></thead>' +
        '<tbody><tr><td>1</td><td>2</td><td>3</td><td>4</td></tr></tbody>' +
        '</table></div>'
    );
  });

  test('preserves column alignments on short separator rows', () => {
    const md = ['| Left | Right | Center |', '| :- | -: | :-: |', '| a | b | c |'].join('\n');

    expect(renderMarkdown(md)).toBe(
      '<div class="md-table-wrap"><table>' +
        '<thead><tr>' +
        '<th scope="col">Left</th>' +
        '<th scope="col" style="text-align:right">Right</th>' +
        '<th scope="col" style="text-align:center">Center</th>' +
        '</tr></thead>' +
        '<tbody><tr>' +
        '<td>a</td>' +
        '<td style="text-align:right">b</td>' +
        '<td style="text-align:center">c</td>' +
        '</tr></tbody>' +
        '</table></div>'
    );
  });

  test('supports optional outer pipes with short separator rows', () => {
    const md = ['Name | Score', ':- | -:', 'Alice | 10'].join('\n');

    expect(renderMarkdown(md)).toBe(
      '<div class="md-table-wrap"><table>' +
        '<thead><tr><th scope="col">Name</th><th scope="col" style="text-align:right">Score</th></tr></thead>' +
        '<tbody><tr><td>Alice</td><td style="text-align:right">10</td></tr></tbody>' +
        '</table></div>'
    );
  });

  test('keeps rejecting non-separator lines lacking hyphens', () => {
    const md = ['| A | B |', '| : | : |', '| 1 | 2 |'].join('\n');
    const html = renderMarkdown(md);
    expect(html).not.toContain('<table>');
  });

  test('splits short-separator tables into their own table block', () => {
    const md = ['Intro', '| A | B |', '| -- | -- |', '| 1 | 2 |', '', 'Outro'].join('\n');
    const blocks = splitMarkdownIntoBlocks(md);
    expect(blocks.map((b) => ({ kind: b.kind, raw: b.raw }))).toEqual([
      { kind: 'paragraph', raw: 'Intro' },
      { kind: 'table', raw: '| A | B |\n| -- | -- |\n| 1 | 2 |' },
      { kind: 'paragraph', raw: 'Outro' }
    ]);
    expect(blocks[1].html).toContain('<table>');
  });
});
