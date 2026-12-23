import { describe, expect, test } from 'bun:test';
import { renderMarkdown } from '../src/lib/markdown';
import {
  buildPlanChangePreview,
  markChangedText,
  type PlanChangePart
} from '../src/lib/orchestratorPlanChange';

const PLAN = `# Plan: Slack app

## Install

The workspace admin installs the app once. Only the **bot token** is stored, and it never expires.

Nothing else changes.

## Tokens

| Token | Who | Scope |
| --- | --- | --- |
| Bot | Admin | \`chat:write\` |
| User | Member | \`search:read\` |

## Manifest

\`\`\`yaml
settings:
  org_deploy_enabled: false
  socket_mode_enabled: false
  interactivity_enabled: false
  is_hosted: false
  function_runtime: remote
  long_description: none
  token_rotation_enabled: false
oauth_config:
  scopes:
    bot:
      - chat:write
      - channels:read
      - users:read
      - files:read
\`\`\`
`;

function edit(before: string, after: string, heading: string | null = null) {
  return { section_heading: heading, before, after };
}

function partsOf<K extends PlanChangePart['kind']>(part: PlanChangePart, kind: K) {
  expect(part.kind).toBe(kind);
  return part as Extract<PlanChangePart, { kind: K }>;
}

function onlyPart(plan: string, ...edits: ReturnType<typeof edit>[]): PlanChangePart {
  const sections = buildPlanChangePreview(plan, edits);
  expect(sections).toHaveLength(1);
  expect(sections[0].parts).toHaveLength(1);
  return sections[0].parts[0];
}

const changedLines = (part: PlanChangePart) =>
  partsOf(part, 'code').lines.filter((line) => line.type === 'add' || line.type === 'del');

describe('buildPlanChangePreview', () => {
  test('expands a mid-paragraph fragment to the whole paragraph', () => {
    const sections = buildPlanChangePreview(PLAN, [edit('installs the app once', 'installs it')]);

    expect(sections).toEqual([
      {
        heading: 'Install',
        parts: [
          {
            kind: 'prose',
            before:
              'The workspace admin installs the app once. Only the **bot token** is stored, and it never expires.',
            after:
              'The workspace admin installs it. Only the **bot token** is stored, and it never expires.'
          }
        ]
      }
    ]);
  });

  test('shows two edits to one paragraph once', () => {
    const part = onlyPart(
      PLAN,
      edit('never expires', 'expires yearly'),
      edit('installs the app once', 'installs it')
    );

    expect(partsOf(part, 'prose').after).toBe(
      'The workspace admin installs it. Only the **bot token** is stored, and it expires yearly.'
    );
  });

  test('shows a table header change as header rows', () => {
    const table = partsOf(onlyPart(PLAN, edit('| Who |', '| Owner |')), 'table');

    expect(table.header).toBeNull();
    expect(table.rows.map((row) => [row.type, row.header, row.cells.map((c) => c.changed)])).toEqual([
      ['del', true, [false, true, false]],
      ['add', true, [false, true, false]]
    ]);
  });

  test('keeps the header for a body row change and marks only the changed cell', () => {
    const table = partsOf(onlyPart(PLAN, edit('`search:read`', '`search:write`')), 'table');

    expect(table.header).toEqual(['Token', 'Who', 'Scope']);
    expect(table.rows).toEqual([
      {
        type: 'del',
        header: false,
        cells: [
          { text: 'User', changed: false },
          { text: 'Member', changed: false },
          { text: '`search:read`', changed: true }
        ]
      },
      {
        type: 'add',
        header: false,
        cells: [
          { text: 'User', changed: false },
          { text: 'Member', changed: false },
          { text: '`search:write`', changed: true }
        ]
      }
    ]);
  });

  test('shows only the removed row when a whole table row is removed', () => {
    const table = partsOf(onlyPart(PLAN, edit('| Bot | Admin | `chat:write` |', '')), 'table');

    expect(table.header).toEqual(['Token', 'Who', 'Scope']);
    expect(table.rows.map((row) => [row.type, row.cells[0].text])).toEqual([['del', 'Bot']]);
    expect(table.rows[0].cells.some((cell) => cell.changed)).toBe(false);
  });

  test('draws both tables when the column count changes', () => {
    const part = onlyPart(
      PLAN,
      edit('| Token | Who | Scope |\n| --- | --- | --- |', '| Token | Who |\n| --- | --- |')
    );

    expect(partsOf(part, 'prose').before).toContain('| Token | Who | Scope |');
    expect(partsOf(part, 'prose').after).toContain('| Token | Who |\n');
  });

  test('shows three edits in one YAML fence as one code part with context', () => {
    const code = partsOf(
      onlyPart(
        PLAN,
        edit('org_deploy_enabled: false', 'org_deploy_enabled: true'),
        edit('token_rotation_enabled: false', 'token_rotation_enabled: true'),
        edit('- files:read', '- files:write')
      ),
      'code'
    );
    const textOf = (type: string) =>
      code.lines.filter((line) => line.type === type).map((line) => line.text.trim());

    expect(code.lang).toBe('yaml');
    expect(textOf('del')).toEqual([
      'org_deploy_enabled: false',
      'token_rotation_enabled: false',
      '- files:read'
    ]);
    expect(textOf('add')).toEqual([
      'org_deploy_enabled: true',
      'token_rotation_enabled: true',
      '- files:write'
    ]);
    expect(textOf('eq')).not.toContain('is_hosted: false');
    expect(textOf('gap').length).toBeGreaterThan(0);
    expect(code.lines.some((line) => line.text.includes('```'))).toBe(false);
  });

  test('shows an indentation-only YAML change and strips shared indentation', () => {
    const part = onlyPart(PLAN, edit('      - users:read', '    - users:read'));

    expect(changedLines(part)).toEqual([
      { type: 'del', text: '  - users:read' },
      { type: 'add', text: '- users:read' }
    ]);
  });

  test('shows a change to only the fence language', () => {
    const part = onlyPart(PLAN, edit('```yaml', '```yml'));

    expect(changedLines(part)).toEqual([
      { type: 'del', text: '```yaml' },
      { type: 'add', text: '```yml' }
    ]);
  });

  test('shows the fence language when it changes along with the body', () => {
    const part = onlyPart(
      PLAN,
      edit('```yaml\nsettings:\n  org_deploy_enabled: false', '```yml\nsettings:\n  org_deploy_enabled: true')
    );

    expect(changedLines(part)).toEqual([
      { type: 'del', text: '```yaml' },
      { type: 'add', text: '```yml' },
      { type: 'del', text: '  org_deploy_enabled: false' },
      { type: 'add', text: '  org_deploy_enabled: true' }
    ]);
  });

  test('still shows an edit that is not found in the plan', () => {
    const sections = buildPlanChangePreview(PLAN, [edit('Gone text.', 'New text.', 'Rollout')]);

    expect(sections).toEqual([
      { heading: 'Rollout', parts: [{ kind: 'prose', before: 'Gone text.', after: 'New text.' }] }
    ]);
  });

  test('treats a loose YAML addition as code', () => {
    const part = onlyPart(PLAN, edit('', 'features:\n  bot_user:\n    display_name: Roger'));

    expect(partsOf(part, 'code').lines).toEqual([
      { type: 'add', text: 'features:' },
      { type: 'add', text: '  bot_user:' },
      { type: 'add', text: '    display_name: Roger' }
    ]);
  });

  test('gives loose table rows no header', () => {
    const table = partsOf(onlyPart(PLAN, edit('', '| App | Admin | none |')), 'table');

    expect(table.header).toBeNull();
    expect(table.rows.map((row) => row.type)).toEqual(['add']);
  });

  test('groups edits under the same heading once', () => {
    const sections = buildPlanChangePreview(PLAN, [
      edit('Nothing else changes.', 'Nothing else moves.', 'Install'),
      edit('', 'A new step.', '## Install'),
      edit('installs the app once', 'installs it', 'Install')
    ]);

    expect(sections.map((section) => section.heading)).toEqual(['Install']);
    expect(sections[0].parts).toHaveLength(3);
  });

  test('looks inside the named section before the rest of the plan', () => {
    const plan = '## One\n\nShared line.\n\n## Two\n\nShared line. Extra.';
    const part = onlyPart(plan, edit('Shared line.', 'Changed.', 'Two'));

    expect(partsOf(part, 'prose').after).toBe('Changed. Extra.');
  });

  test('shows a bold-only change', () => {
    const part = onlyPart(PLAN, edit('**bot token**', 'bot token'));

    expect(partsOf(part, 'prose').before).toContain('**bot token**');
    expect(partsOf(part, 'prose').after).not.toContain('**');
  });

  test('shows added-only and removed-only text on one side', () => {
    const added = onlyPart(PLAN, edit('', 'One more step.'));
    const removed = onlyPart(PLAN, edit('Nothing else changes.', ''));

    expect(added).toEqual({ kind: 'prose', before: '', after: 'One more step.' });
    expect(removed).toEqual({ kind: 'prose', before: 'Nothing else changes.', after: '' });
  });

  test('keeps the section when only spacing changes', () => {
    const sections = buildPlanChangePreview(PLAN, [
      edit('expires.\n\nNothing', 'expires.\n\n\nNothing')
    ]);

    expect(sections).toEqual([{ heading: 'Install', parts: [] }]);
  });
});

describe('markChangedText', () => {
  const marks = (html: string) => html.match(/<mark class="chg">/g)?.length ?? 0;

  test('marks at most one stretch on each side', () => {
    const result = markChangedText(
      '<p>one two three four five six seven eight nine ten</p>',
      '<p>one two THREE four FIVE six seven eight nine ten</p>'
    );

    expect(result.before).toBe(
      '<p>one two <mark class="chg">three four five</mark> six seven eight nine ten</p>'
    );
    expect(marks(result.after)).toBe(1);
  });

  test('marks only the added words for an insertion', () => {
    const result = markChangedText('<p>install the app</p>', '<p>install the Slack app</p>');

    expect(result.before).toBe('<p>install the app</p>');
    expect(result.after).toBe('<p>install the <mark class="chg">Slack</mark> app</p>');
  });

  test('marks nothing on a rewrite', () => {
    const before = '<p>the admin installs it once</p>';
    const after = '<p>every member connects their own account</p>';

    expect(markChangedText(before, after)).toEqual({ before, after });
  });

  test('keeps HTML valid across bold and inline code', () => {
    const { after } = markChangedText(
      renderMarkdown('Only the bot token is stored for the whole workspace today.'),
      renderMarkdown('Only your **user token** (`xoxp-`) is stored for the whole workspace today.')
    );
    const open: string[] = [];
    for (const [, closing, name] of after.matchAll(/<(\/?)([a-z]+)[^>]*>/g)) {
      if (closing) expect(open.pop()).toBe(name);
      else open.push(name);
    }

    expect(open).toEqual([]);
    expect(marks(after)).toBeGreaterThan(1);
    expect(after.replace(/<\/?mark[^>]*>/g, '')).toContain('<strong>user token</strong>');
  });
});
