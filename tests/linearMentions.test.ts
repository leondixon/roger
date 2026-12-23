import { describe, expect, test } from 'bun:test';
import {
  applyLinearMentionSelection,
  buildLinearContextItem,
  buildPendingLinearContextItem,
  extractLinearPreviewFromContextItem,
  filterLinearIssues,
  findRichUrlAtOffset,
  issueToPreviewData,
  matchAtTrigger,
  mergeAndRankLinearIssues,
  parseLinearIssueUrl,
  replaceLinearIssueUrlsInText,
  tokenizeComposerRichText,
  truncateMarkdownPreview,
  truncatePreviewText
} from '../src/lib/linearMentions';
import { renderMarkdown } from '../src/lib/markdown';
import type { AttachedContextItem, LinearIssue, SkillInfo } from '../src/lib/types';

const SAMPLE_ISSUES: LinearIssue[] = [
  {
    id: 'uuid-1',
    identifier: 'ENG-101',
    title: 'Fix OAuth token refresh race condition',
    description:
      'When two concurrent requests hit an expired access token, both attempt to refresh and the second fails with 401.',
    status: 'In Progress',
    priority: 'High',
    assignee: 'Leon Dixon',
    labels: ['auth', 'backend'],
    url: 'https://linear.app/acme/issue/ENG-101'
  },
  {
    id: 'uuid-2',
    identifier: 'ENG-204',
    title: 'Add keyboard navigation to command palette',
    description: 'Support ArrowUp/ArrowDown and Enter inside the modal list.',
    status: 'Todo',
    priority: 'Medium',
    assignee: { name: 'Sam Patel' },
    labels: ['ui'],
    url: 'https://linear.app/acme/issue/ENG-204'
  },
  {
    id: 'uuid-3',
    identifier: 'DES-14',
    title: 'Polish empty state illustrations',
    description: '',
    state: { name: 'In Review' },
    priority: 'No priority',
    assignee: null,
    labels: [],
    url: 'https://linear.app/acme/issue/DES-14'
  }
];

const SAMPLE_SKILLS: SkillInfo[] = [
  {
    name: 'plan',
    description: 'Plan a change before editing',
    source: 'user'
  }
];

describe('matchAtTrigger', () => {
  test('matches bare @ at start of draft, after whitespace, and after opening brackets', () => {
    expect(matchAtTrigger('@', 1)).toEqual({ query: '', start: 0, end: 1 });
    expect(matchAtTrigger('check @ENG', 10)).toEqual({ query: 'ENG', start: 6, end: 10 });
    expect(matchAtTrigger('line 1\n@101', 11)).toEqual({ query: '101', start: 7, end: 11 });
    expect(matchAtTrigger('see (@ENG', 9)).toEqual({ query: 'ENG', start: 5, end: 9 });
    expect(matchAtTrigger('ref [@', 6)).toEqual({ query: '', start: 5, end: 6 });
    expect(matchAtTrigger('{@101', 5)).toEqual({ query: '101', start: 1, end: 5 });
  });

  test('does not trigger inside emails, mid-word, or after trailing space', () => {
    expect(matchAtTrigger('user@example.com', 16)).toBeNull();
    expect(matchAtTrigger('foo@bar', 7)).toBeNull();
    expect(matchAtTrigger('@ENG-101 ', 9)).toBeNull();
    expect(matchAtTrigger('hello world', 11)).toBeNull();
  });
});

describe('filterLinearIssues', () => {
  test('returns all issues in original order when query is empty', () => {
    expect(filterLinearIssues(SAMPLE_ISSUES, '').map((i) => i.identifier)).toEqual([
      'ENG-101',
      'ENG-204',
      'DES-14'
    ]);
  });

  test('ranks identifier exact/prefix/number matches ahead of title and description matches', () => {
    expect(filterLinearIssues(SAMPLE_ISSUES, '101').map((i) => i.identifier)).toEqual(['ENG-101']);
    expect(filterLinearIssues(SAMPLE_ISSUES, 'eng-2').map((i) => i.identifier)).toEqual([
      'ENG-204'
    ]);
    expect(filterLinearIssues(SAMPLE_ISSUES, 'oauth').map((i) => i.identifier)).toEqual([
      'ENG-101'
    ]);
    expect(filterLinearIssues(SAMPLE_ISSUES, '401').map((i) => i.identifier)).toEqual(['ENG-101']);
    expect(filterLinearIssues(SAMPLE_ISSUES, 'in review').map((i) => i.identifier)).toEqual([
      'DES-14'
    ]);
  });

  test('deduplicates repeated issues across combined candidate pools', () => {
    const combined = [SAMPLE_ISSUES[0], ...SAMPLE_ISSUES];
    expect(filterLinearIssues(combined, 'eng').map((i) => i.identifier)).toEqual([
      'ENG-101',
      'ENG-204'
    ]);
    expect(filterLinearIssues(combined, '').map((i) => i.identifier)).toEqual([
      'ENG-101',
      'ENG-204',
      'DES-14'
    ]);
  });
});

describe('mergeAndRankLinearIssues', () => {
  const REMOTE_ABC_644: LinearIssue = {
    id: 'uuid-abc-644',
    identifier: 'ABC-644',
    title: 'Let visitors submit contact requests and receive confirmation',
    description: 'Visitors must be able to submit a contact request.',
    status: 'In Progress'
  };

  const REMOTE_COMMENT_MATCH: LinearIssue = {
    id: 'uuid-abc-700',
    identifier: 'ABC-700',
    title: 'Update marketing footer links',
    description: 'Footer link cleanup',
    status: 'Todo'
  };

  test('includes server-filtered issues missing from local top-50 cache and ranks exact code first', () => {
    const merged = mergeAndRankLinearIssues(
      SAMPLE_ISSUES,
      [REMOTE_COMMENT_MATCH, REMOTE_ABC_644],
      'abc-644'
    );
    expect(merged.map((i) => i.identifier)).toEqual(['ABC-644', 'ABC-700']);
  });

  test('deduplicates issues returned by both local cache and remote search, preferring remote data', () => {
    const fresherEng101: LinearIssue = {
      ...SAMPLE_ISSUES[0],
      status: 'Done'
    };
    const merged = mergeAndRankLinearIssues(SAMPLE_ISSUES, [fresherEng101], 'eng-101');
    expect(merged).toHaveLength(1);
    expect(merged[0].identifier).toBe('ENG-101');
    expect(merged[0].status).toBe('Done');
  });

  test('preserves server-matched issues (e.g. comment/stemmed hits) after direct matches while excluding unrelated local issues', () => {
    const merged = mergeAndRankLinearIssues(
      SAMPLE_ISSUES,
      [REMOTE_COMMENT_MATCH, REMOTE_ABC_644],
      'contact'
    );
    expect(merged.map((i) => i.identifier)).toEqual(['ABC-644', 'ABC-700']);
  });
});

describe('applyLinearMentionSelection', () => {
  test('replaces @query with @CODE and trailing space', () => {
    const match = matchAtTrigger('Look at @eng', 12)!;
    expect(applyLinearMentionSelection('Look at @eng', match, 'ENG-101')).toEqual({
      text: 'Look at @ENG-101 ',
      cursorPos: 17
    });
  });

  test('avoids inserting duplicate space when followed by whitespace or closing delimiters', () => {
    const draft = 'Look at @eng please';
    const match = matchAtTrigger(draft, 12)!;
    expect(applyLinearMentionSelection(draft, match, 'ENG-101')).toEqual({
      text: 'Look at @ENG-101 please',
      cursorPos: 16
    });

    const parenDraft = 'See (@eng)';
    const parenMatch = matchAtTrigger(parenDraft, 9)!;
    expect(applyLinearMentionSelection(parenDraft, parenMatch, 'ENG-101')).toEqual({
      text: 'See (@ENG-101)',
      cursorPos: 13
    });
  });
});

describe('truncatePreviewText', () => {
  test('returns empty result for blank or missing descriptions', () => {
    expect(truncatePreviewText('', 100)).toEqual({ text: '', truncated: false });
    expect(truncatePreviewText('   \n\n  ', 100)).toEqual({ text: '', truncated: false });
    expect(truncatePreviewText(undefined, 100)).toEqual({ text: '', truncated: false });
  });

  test('preserves short text and normalizes excessive blank lines', () => {
    expect(truncatePreviewText('Line 1\n\n\n\nLine 2', 100)).toEqual({
      text: 'Line 1\n\nLine 2',
      truncated: false
    });
  });

  test('truncates long descriptions cleanly at a word boundary with ellipsis', () => {
    const longDesc =
      'This is a very long Linear issue description that explains all the reproduction steps, stack traces, database queries, and edge cases in exhaustive detail so that we can verify truncation works cleanly.';
    const res = truncatePreviewText(longDesc, 80);
    expect(res.truncated).toBe(true);
    expect(res.text.endsWith('…')).toBe(true);
    expect(res.text.length).toBeLessThanOrEqual(81);
    expect(res.text).not.toContain('… ');
  });
});

describe('truncateMarkdownPreview and mini-view markdown formatting', () => {
  test('preserves short markdown headings, emphasis, lists, and links intact', () => {
    const md = '## Why\n\nKeep **dashboards** usable and _retry_ failed `imports`.\n\n- Keep cards visible\n- See [docs](https://example.com/docs)';
    const res = truncateMarkdownPreview(md, 500);
    expect(res).toEqual({ text: md, truncated: false });

    const html = renderMarkdown(res.text);
    expect(html).toContain('<h2 id="why">Why</h2>');
    expect(html).toContain('<strong>dashboards</strong>');
    expect(html).toContain('<em>retry</em>');
    expect(html).toContain('<code>imports</code>');
    expect(html).toContain('<ul><li>Keep cards visible</li>');
    expect(html).toContain('href="https://example.com/docs"');
  });

  test('does not corrupt snake_case or __dunder__ identifiers when rendering underscore italics', () => {
    const html = renderMarkdown('Check `code_var`, snake_case_name, __init__, and _emphasized phrase_.');
    expect(html).toContain('snake_case_name');
    expect(html).toContain('__init__');
    expect(html).toContain('<em>emphasized phrase</em>');
  });

  test('truncates long markdown on a line boundary and closes open fenced code blocks', () => {
    const md = [
      '## Repro',
      '',
      '```ts',
      'const firstLine = "hello";',
      'const secondLine = "world";',
      'const thirdLine = "should be cut off";',
      '```',
      '',
      'Trailing paragraph.'
    ].join('\n');

    const res = truncateMarkdownPreview(md, 65);
    expect(res.truncated).toBe(true);
    expect(res.text).toContain('```ts');
    expect(res.text).toMatch(/```\n\n…$/);

    const html = renderMarkdown(res.text);
    expect(html).toContain('<h2 id="repro">Repro</h2>');
    expect(html).toContain('<div class="code-block">');
    expect(html).toContain('<p>…</p>');
  });
});

describe('buildLinearContextItem and extractLinearPreviewFromContextItem', () => {
  test('round-trips structured metadata for preview cards', () => {
    const ctx = buildLinearContextItem(SAMPLE_ISSUES[0]);
    expect(ctx.id).toBe('linear:ENG-101');
    expect(ctx.kind).toBe('linear');
    expect(ctx.ref_id).toBe('ENG-101');
    expect(ctx.title).toBe('ENG-101 Fix OAuth token refresh race condition');

    const preview = extractLinearPreviewFromContextItem(ctx);
    expect(preview).toEqual({
      code: 'ENG-101',
      title: 'Fix OAuth token refresh race condition',
      description:
        'When two concurrent requests hit an expired access token, both attempt to refresh and the second fails with 401.',
      status: 'In Progress',
      priority: 'High',
      assignee: 'Leon Dixon',
      labels: ['auth', 'backend'],
      url: 'https://linear.app/acme/issue/ENG-101'
    });
  });

  test('falls back cleanly when extracting preview from older persisted context items without description metadata', () => {
    const legacyItem: AttachedContextItem = {
      id: 'linear:ENG-99',
      kind: 'linear',
      ref_id: 'ENG-99',
      title: 'ENG-99 Legacy persisted ticket',
      subtitle: 'Todo',
      url: 'https://linear.app/acme/issue/ENG-99',
      snippet: 'ENG-99: Legacy persisted ticket\n\nStatus: Todo\n\nInvestigate memory spike on startup.\n\nRecent comments:\nAlex: Repro confirmed.',
      metadata: { status: 'Todo', priority: 'Low', assignee: 'Alex' }
    };
    const preview = extractLinearPreviewFromContextItem(legacyItem);
    expect(preview.code).toBe('ENG-99');
    expect(preview.title).toBe('Legacy persisted ticket');
    expect(preview.description).toBe('Investigate memory spike on startup.');
    expect(preview.status).toBe('Todo');
    expect(preview.assignee).toBe('Alex');
  });

  test('omits "No priority" noise in issueToPreviewData', () => {
    const preview = issueToPreviewData(SAMPLE_ISSUES[2]);
    expect(preview.priority).toBe('');
    expect(preview.status).toBe('In Review');
  });
});

describe('tokenizeComposerRichText', () => {
  test('highlights both /skills and @Linear mentions alongside punctuation', () => {
    const previews = new Map([['ENG-101', issueToPreviewData(SAMPLE_ISSUES[0])]]);
    const segments = tokenizeComposerRichText(
      '/plan investigate @ENG-101, then ignore user@ENG-101.com and @UNKNOWN',
      SAMPLE_SKILLS,
      previews
    );
    expect(segments).toEqual([
      { text: '/plan', skill: SAMPLE_SKILLS[0] },
      { text: ' investigate ' },
      { text: '@ENG-101', linear: previews.get('ENG-101') },
      { text: ', then ignore user@ENG-101.com and @UNKNOWN' }
    ]);
  });

  test('matches Linear issue identifiers case-insensitively and inside brackets', () => {
    const previews = new Map([['ENG-204', issueToPreviewData(SAMPLE_ISSUES[1])]]);
    const segments = tokenizeComposerRichText('See @eng-204 and (@ENG-204).', [], previews);
    expect(segments).toEqual([
      { text: 'See ' },
      { text: '@eng-204', linear: previews.get('ENG-204') },
      { text: ' and (' },
      { text: '@ENG-204', linear: previews.get('ENG-204') },
      { text: ').' }
    ]);
  });

  test('tokenizes inline curly quotes without misparsing skills or mentions inside them', () => {
    const previews = new Map([['ENG-101', issueToPreviewData(SAMPLE_ISSUES[0])]]);
    const segments = tokenizeComposerRichText(
      '“Run /plan on @ENG-101…” agree, check @ENG-101\n“Second quote” /plan it',
      SAMPLE_SKILLS,
      previews
    );
    expect(segments).toEqual([
      { text: '“Run /plan on @ENG-101…”', quote: 'Run /plan on @ENG-101…' },
      { text: ' agree, check ' },
      { text: '@ENG-101', linear: previews.get('ENG-101') },
      { text: '\n' },
      { text: '“Second quote”', quote: 'Second quote' },
      { text: ' ' },
      { text: '/plan', skill: SAMPLE_SKILLS[0] },
      { text: ' it' }
    ]);
  });

  test('tokenizes inline curly quotes even when no skills or Linear previews are loaded', () => {
    const segments = tokenizeComposerRichText('“Truncated passage…” Correct', [], new Map());
    expect(segments).toEqual([
      { text: '“Truncated passage…”', quote: 'Truncated passage…' },
      { text: ' Correct' }
    ]);
  });

  test('tokenizes http(s) links cleanly alongside punctuation, skills, and Linear mentions', () => {
    const previews = new Map([['ENG-101', issueToPreviewData(SAMPLE_ISSUES[0])]]);
    const segments = tokenizeComposerRichText(
      'Check https://example.com/docs?tab=1, (https://en.wikipedia.org/wiki/Foo_(bar)), and @ENG-101 with /plan.',
      SAMPLE_SKILLS,
      previews
    );
    expect(segments).toEqual([
      { text: 'Check ' },
      { text: 'https://example.com/docs?tab=1', link: 'https://example.com/docs?tab=1' },
      { text: ', (' },
      {
        text: 'https://en.wikipedia.org/wiki/Foo_(bar)',
        link: 'https://en.wikipedia.org/wiki/Foo_(bar)'
      },
      { text: '), and ' },
      { text: '@ENG-101', linear: previews.get('ENG-101') },
      { text: ' with ' },
      { text: '/plan', skill: SAMPLE_SKILLS[0] },
      { text: '.' }
    ]);
  });

  test('does not misparse /skills or @mentions inside URLs and works with empty skills/previews', () => {
    const segments = tokenizeComposerRichText(
      'See https://example.com/@ENG-101/plan now',
      SAMPLE_SKILLS,
      new Map([['ENG-101', issueToPreviewData(SAMPLE_ISSUES[0])]])
    );
    expect(segments).toEqual([
      { text: 'See ' },
      { text: 'https://example.com/@ENG-101/plan', link: 'https://example.com/@ENG-101/plan' },
      { text: ' now' }
    ]);

    const plainLinkOnly = tokenizeComposerRichText('https://example.com', [], new Map());
    expect(plainLinkOnly).toEqual([{ text: 'https://example.com', link: 'https://example.com/' }]);
  });
});

describe('parseLinearIssueUrl and replaceLinearIssueUrlsInText', () => {
  test('parses workspace, slugged, query/hash, and short Linear issue URLs', () => {
    expect(parseLinearIssueUrl('https://linear.app/acme/issue/ABC-893')).toEqual({
      code: 'ABC-893',
      url: 'https://linear.app/acme/issue/ABC-893'
    });
    expect(
      parseLinearIssueUrl('https://linear.app/acme/issue/abc-893/some-slug-title#comment-123')
    ).toEqual({
      code: 'ABC-893',
      url: 'https://linear.app/acme/issue/abc-893/some-slug-title#comment-123'
    });
    expect(parseLinearIssueUrl('https://linear.app/issue/ENG-42?view=full')).toEqual({
      code: 'ENG-42',
      url: 'https://linear.app/issue/ENG-42?view=full'
    });
  });

  test('ignores non-issue Linear URLs and external URLs', () => {
    expect(parseLinearIssueUrl('https://linear.app/acme/project/roadmap-abc')).toBeNull();
    expect(parseLinearIssueUrl('https://linear.app/acme/team/ABC/active')).toBeNull();
    expect(parseLinearIssueUrl('https://github.com/org/repo/issues/123')).toBeNull();
    expect(parseLinearIssueUrl('not a url')).toBeNull();
  });

  test('replaces standalone and embedded Linear URLs while preserving punctuation and non-Linear links', () => {
    const standalone = replaceLinearIssueUrlsInText('https://linear.app/acme/issue/ABC-893');
    expect(standalone).toEqual({
      text: '@ABC-893',
      matches: [{ code: 'ABC-893', url: 'https://linear.app/acme/issue/ABC-893' }],
      isStandaloneUrl: true
    });

    const embedded = replaceLinearIssueUrlsInText(
      'Look at (https://linear.app/acme/issue/ABC-893/fix-bug) and https://example.com/docs and https://linear.app/acme/issue/abc-893.'
    );
    expect(embedded).toEqual({
      text: 'Look at (@ABC-893) and https://example.com/docs and @ABC-893.',
      matches: [{ code: 'ABC-893', url: 'https://linear.app/acme/issue/ABC-893/fix-bug' }],
      isStandaloneUrl: false
    });
  });

  test('builds pending Linear context items with loading and fallback subtitles', () => {
    const loadingItem = buildPendingLinearContextItem(
      'abc-893',
      'https://linear.app/acme/issue/ABC-893',
      true
    );
    expect(loadingItem.id).toBe('linear:ABC-893');
    expect(loadingItem.title).toBe('ABC-893');
    expect(loadingItem.subtitle).toBe('Loading…');
    expect(loadingItem.url).toBe('https://linear.app/acme/issue/ABC-893');

    const fallbackItem = buildPendingLinearContextItem(
      'ABC-893',
      'https://linear.app/acme/issue/ABC-893',
      false
    );
    expect(fallbackItem.subtitle).toBe('Linear issue');
  });
});

describe('findRichUrlAtOffset', () => {
  test('resolves URLs for both plain links and Linear mentions at character offsets', () => {
    const previews = new Map([['ENG-101', issueToPreviewData(SAMPLE_ISSUES[0])]]);
    const text = 'See https://example.com/a and @ENG-101 please';
    const segments = tokenizeComposerRichText(text, [], previews);

    expect(findRichUrlAtOffset(segments, 0)).toBeNull();
    expect(findRichUrlAtOffset(segments, 4)).toBe('https://example.com/a');
    expect(findRichUrlAtOffset(segments, 12)).toBe('https://example.com/a');
    expect(findRichUrlAtOffset(segments, 27)).toBeNull();
    expect(findRichUrlAtOffset(segments, 31)).toBe('https://linear.app/acme/issue/ENG-101');
    expect(findRichUrlAtOffset(segments, text.length)).toBeNull();
  });
});
