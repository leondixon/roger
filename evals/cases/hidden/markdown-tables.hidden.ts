import { expect, test } from 'bun:test';
import { renderMarkdown } from '../src/lib/markdown';

const render = (separator: string) =>
  renderMarkdown(['| Name | Role |', separator, '| Alice | Engineer |'].join('\n'));

function expectTable(html: string) {
  expect(html).toContain('<table');
  expect(html).toMatch(/<th[^>]*>Name<\/th>/);
  expect(html).toMatch(/<th[^>]*>Role<\/th>/);
  expect(html).toMatch(/<td[^>]*>Alice<\/td>/);
  expect(html).toMatch(/<td[^>]*>Engineer<\/td>/);
  expect(html).not.toMatch(/<td[^>]*>:?-+:?<\/td>/);
}

test('One-hyphen separators render as a table', () => {
  expectTable(render('| - | - |'));
});

test('Two-hyphen separators render as a table', () => {
  expectTable(render('| -- | -- |'));
});

test('Short separators with alignment colons render as a table and keep the alignment', () => {
  for (const separator of ['| :- | -: | :-: |', '| :-- | --: | :--: |']) {
    const html = renderMarkdown(['| Left | Right | Middle |', separator, '| a | b | c |'].join('\n'));
    expect(html).toContain('<table');
    expect(html).toMatch(/<th[^>]*>Left<\/th>/);
    expect(html).toMatch(/<th[^>]*text-align:\s*right[^>]*>Right<\/th>/);
    expect(html).toMatch(/<th[^>]*text-align:\s*center[^>]*>Middle<\/th>/);
  }
});

test('Three or more hyphens still render as a table', () => {
  expectTable(render('| --- | --- |'));
  expectTable(render('|------|------|'));
});

test('Ordinary text containing a dash or a pipe stays a paragraph', () => {
  for (const text of [
    'Use a pipe | to chain commands - it is handy.',
    'Pick tea | coffee\nthen add milk - or not.',
    'Version 1 - 2 is out.'
  ]) {
    const html = renderMarkdown(text);
    expect(html).toContain('<p');
    expect(html).not.toContain('<table');
  }
});
