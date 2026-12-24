import { describe, expect, test } from 'bun:test';
import { resolveTextOffsetInText } from '../src/lib/quotedHighlights';

describe('resolveTextOffsetInText', () => {
  test('returns exact offsets when slice matches exactText', () => {
    const fullText = 'Alpha beta gamma delta';
    const match = resolveTextOffsetInText(fullText, {
      exactText: 'beta gamma',
      startOffset: 6,
      endOffset: 16,
      prefix: 'Alpha ',
      suffix: ' delta'
    });
    expect(match).toEqual({ start: 6, end: 16 });
  });

  test('disambiguates shifted exact match using prefix and suffix context', () => {
    const fullText = 'prefix-A target suffix-A ... prefix-B target suffix-B ... prefix-C target suffix-C';
    const match = resolveTextOffsetInText(fullText, {
      exactText: 'target',
      startOffset: 10, // stale offset pointing near occurrence A
      endOffset: 16,
      prefix: 'prefix-B ',
      suffix: ' suffix-B'
    });
    const expectedStart = fullText.indexOf('prefix-B target') + 'prefix-B '.length;
    expect(match).toEqual({ start: expectedStart, end: expectedStart + 'target'.length });
  });

  test('falls back to closest offset when multiple identical occurrences share identical context', () => {
    const fullText = 'item repeat end  item repeat end  item repeat end';
    const secondStart = fullText.indexOf('repeat', 10);
    const thirdStart = fullText.indexOf('repeat', secondStart + 1);
    const match = resolveTextOffsetInText(fullText, {
      exactText: 'repeat',
      startOffset: thirdStart + 1,
      endOffset: thirdStart + 7,
      prefix: 'item ',
      suffix: ' end'
    });
    expect(match).toEqual({ start: thirdStart, end: thirdStart + 'repeat'.length });
  });

  test('picks first occurrence when no prefix/suffix or startOffset is provided', () => {
    const fullText = 'foo bar foo bar';
    const match = resolveTextOffsetInText(fullText, {
      exactText: 'foo',
      startOffset: null,
      endOffset: null,
      prefix: '',
      suffix: ''
    });
    expect(match).toEqual({ start: 0, end: 3 });
  });

  test('matches across normalized whitespace changes and maps back to original indices', () => {
    const fullText = 'Intro paragraph.\n\nFirst   line\n  second\tline   tail.';
    const match = resolveTextOffsetInText(fullText, {
      exactText: 'First line second line',
      startOffset: 0,
      endOffset: 22,
      prefix: 'Intro paragraph. ',
      suffix: ' tail.'
    });
    expect(match).not.toBeNull();
    expect(fullText.slice(match!.start, match!.end)).toBe('First   line\n  second\tline');
  });

  test('uses prefix and suffix context in normalized whitespace fallback', () => {
    const fullText = 'One: foo   bar! Two: foo\n\tbar?';
    const match = resolveTextOffsetInText(fullText, {
      exactText: 'foo bar',
      startOffset: null,
      endOffset: null,
      prefix: 'Two: ',
      suffix: '?'
    });
    expect(match).not.toBeNull();
    expect(fullText.slice(match!.start, match!.end)).toBe('foo\n\tbar');
  });

  test('returns null when no exact or normalized match exists', () => {
    const match = resolveTextOffsetInText('Completely different text', {
      exactText: 'missing phrase',
      startOffset: 0,
      endOffset: 14,
      prefix: '',
      suffix: ''
    });
    expect(match).toBeNull();
  });
});
