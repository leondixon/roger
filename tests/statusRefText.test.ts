import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { setLinearWorkspace, splitIssueKeys, splitStatusRefs } from '../src/lib/linearIssueLinks';
import { extractMarkdownHeadings, renderMarkdown, stripStatusRefs } from '../src/lib/markdown';
import { formatReviewOutcome, parseOutcomeInlineRuns } from '../src/lib/orchestratorReviewMeta';

const ID = 'otask_0f8a1c2e-1234-4abc-9def-0123456789ab';
const placeholder = (ref: string, name: string) =>
  `<span class="status-ref" data-status-ref="${ref}">${name}</span>`;

beforeAll(() => setLinearWorkspace({ url_key: 'acme', team_keys: ['ENG'] }));
afterAll(() => setLinearWorkspace(undefined));

describe('status refs in Markdown', () => {
  test('a status link becomes an inert placeholder holding the name', () => {
    const html = renderMarkdown(`See [Orbit mock A](status:${ID}) and [the bug](status:ENG-12).`);

    expect(html).toContain(placeholder(ID, 'Orbit mock A'));
    expect(html).toContain(placeholder('ENG-12', 'the bug'));
    expect(html).not.toContain('<a');
    expect(html).not.toContain('status:');
  });

  test('a bare thread id is its own fallback name', () => {
    expect(renderMarkdown(`Waits for ${ID}.`)).toContain(`${placeholder(ID, ID)}.`);
  });

  test('a bare issue key keeps its anchor inside the placeholder', () => {
    expect(renderMarkdown('Fixes ENG-12')).toContain(
      '<span class="status-ref" data-status-ref="ENG-12"><a href="https://linear.app/acme/issue/ENG-12" target="_blank" rel="noopener noreferrer" data-md-link="true" class="issue-link">ENG-12</a></span>'
    );
  });

  test.each(['status:nope', 'status:', 'status:javascript:alert(1)', 'status:otask_a b'])(
    'an invalid target (%s) leaves only the name',
    (dest) => {
      const html = renderMarkdown(`See [Orbit](${dest}) now.`);
      expect(html).toContain('See Orbit');
      expect(html).not.toContain('<a');
      expect(html).not.toContain('data-status-ref');
    }
  );

  test('code, URLs and paths are left alone', () => {
    const html = renderMarkdown(
      [
        `\`${ID}\` and \`[x](status:${ID})\``,
        '```',
        `[x](status:${ID}) ${ID}`,
        '```',
        `https://example.com/threads/${ID} src/${ID}/a.ts ${ID}.md`
      ].join('\n')
    );
    expect(html).not.toContain('data-status-ref');
  });

  test('tables, lists, headings and emphasis see only the name', () => {
    const link = `[Orbit](status:${ID})`;
    const md = [`## Ship ${link}`, `- **${link}** next`, '', '| Thread |', '| --- |', `| ${link} |`];
    const html = renderMarkdown(md.join('\n'));

    expect(html.split(placeholder(ID, 'Orbit')).length - 1).toBe(3);
    expect(html).toContain('id="ship-orbit"');
    expect(extractMarkdownHeadings(md.join('\n'))[0].text).toBe('Ship Orbit');
  });

  test('a hostile name or ref cannot inject markup', () => {
    const html = renderMarkdown(
      `[<img src=x onerror=alert(1)>"](status:${ID}) [x](status:otask_"onload=alert(1))`
    );
    expect(html).not.toContain('<img');
    expect(html).not.toContain('"onload');
  });
});

describe('status refs in plain text', () => {
  test('stripStatusRefs keeps only the names', () => {
    expect(stripStatusRefs(`[A](status:${ID}), [b [c]](status:ENG-1) [d](https://x.test)`)).toBe(
      'A, b [c] [d](https://x.test)'
    );
    expect(splitIssueKeys(`Done [Orbit](status:${ID})`).map((s) => s.text).join('')).toBe(
      'Done Orbit'
    );
  });

  test('names escaped by status_get read as the real title everywhere', () => {
    const link = `[Fix \\[mock\\] a\\] in C:\\\\tmp](status:${ID})`;
    const name = 'Fix [mock] a] in C:\\tmp';

    expect(stripStatusRefs(`See ${link}.`)).toBe(`See ${name}.`);
    expect(splitStatusRefs(link)).toEqual([{ text: name, ref: ID }]);
    expect(renderMarkdown(link)).toContain(placeholder(ID, name));
  });

  test('splitStatusRefs separates what gets a chip', () => {
    expect(splitStatusRefs(`Wait for [Orbit](status:${ID}), ENG-2 and ${ID} [x](status:bad)`)).toEqual([
      { text: 'Wait for ', ref: undefined },
      { text: 'Orbit', ref: ID },
      { text: ', ', ref: undefined },
      { text: 'ENG-2', ref: 'ENG-2' },
      { text: ' and ', ref: undefined },
      { text: ID, ref: ID },
      { text: ' ', ref: undefined },
      { text: 'x', ref: undefined }
    ]);
  });

  test('Review Card runs keep the whole link, while plain outputs show the name', () => {
    const link = '[Fix_the_thing. Now](status:otask_a__b__c)';
    expect(parseOutcomeInlineRuns(`Merged **${link}** and [docs](https://x.test)`)).toEqual([
      { text: 'Merged ' },
      { text: link, bold: true },
      { text: ' and docs' }
    ]);

    const outcome = formatReviewOutcome(`- Unblocked ${link}.`);
    expect(outcome.bullets).toEqual(['Unblocked Fix_the_thing. Now.']);
    expect(outcome.bulletRuns[0].map((r) => r.text).join('')).toContain(link);
  });

  test('neither sentence splitting nor a length cap cuts through a link', () => {
    const link = '[Orbit mock. Second pass](status:ENG-7)';
    const sentences = formatReviewOutcome(`First done. ${link} is building. Third too.`);
    expect(sentences.bullets).toEqual([
      'First done.',
      'Orbit mock. Second pass is building.',
      'Third too.'
    ]);

    const capped = formatReviewOutcome(`- ${'word '.repeat(7)}${link} and more`, null, {
      maxBulletChars: 40
    });
    const text = capped.bulletRuns[0].map((r) => r.text).join('');
    expect(capped.truncated).toBe(true);
    expect(text).not.toContain('](status');
  });
});
