import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { setLinearWorkspace, splitIssueKeys } from '../src/lib/linearIssueLinks';
import { renderMarkdown } from '../src/lib/markdown';

const linkedKeys = (html: string) =>
  [...html.matchAll(/class="issue-link">([^<]+)<\/a>/g)].map((m) => m[1]);

afterAll(() => setLinearWorkspace(undefined));

describe('Linear issue key links', () => {
  test('text stays plain until the workspace is known, then cached renders pick it up', () => {
    const md = 'Waits for ENG-123.';
    expect(renderMarkdown(md)).not.toContain('<a');

    setLinearWorkspace({ url_key: 'acme', team_keys: ['ENG', 'ABC'] });

    expect(renderMarkdown(md)).toContain('href="https://linear.app/acme/issue/ENG-123"');
  });

  describe('with a workspace', () => {
    beforeAll(() => setLinearWorkspace({ url_key: 'acme', team_keys: ['ENG', 'ABC'] }));

    test('links keys in prose, headings, lists, tables and emphasis', () => {
      const md = [
        '## Plan ENG-178',
        '- Reporting (ENG-125), **ABC-700** and ENG-178/ENG-149.',
        '',
        '| Issue |',
        '| --- |',
        "| @ENG-65's notes |"
      ].join('\n');

      expect(linkedKeys(renderMarkdown(md))).toEqual([
        'ENG-178',
        'ENG-125',
        'ABC-700',
        'ENG-178',
        'ENG-149',
        'ENG-65'
      ]);
    });

    test.each([
      '`ENG-1`',
      '```\nENG-1\n```',
      '[see ENG-1](https://example.com)',
      'https://linear.app/acme/issue/ENG-1/title',
      'feature/ENG-1',
      'ENG-1-add-thing',
      'docs/ENG-1.md',
      '[jump](#ENG-1)',
      'colour #ENG-1',
      'UTF-8 and SHA-256',
      'eng-1'
    ])('leaves %p alone', (md) => {
      expect(linkedKeys(renderMarkdown(md))).toEqual([]);
    });

    test('splits a plain-text title into text and links', () => {
      expect(splitIssueKeys('Plan ENG-178: after UTF-8')).toEqual([
        { text: 'Plan ', href: undefined },
        { text: 'ENG-178', href: 'https://linear.app/acme/issue/ENG-178' },
        { text: ': after UTF-8', href: undefined }
      ]);
    });
  });
});
