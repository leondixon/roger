import { expect, test } from 'bun:test';
import { diffPlanDocuments } from '../src/lib/orchestratorPlanDiff';

const diff = (before: string[], after: string[]) =>
  diffPlanDocuments(['## Scope', ...before].join('\n'), ['## Scope', ...after].join('\n'));

function expectUnchanged(before: string[], after: string[]) {
  const outcome = diff(before, after);
  expect(outcome.sections.map((s) => s.status)).toEqual(['unchanged']);
  expect(outcome.hasDiff).toBe(false);
}

function expectChanged(before: string[], after: string[]) {
  const outcome = diff(before, after);
  expect(outcome.sections.map((s) => s.status)).toEqual(['updated']);
  expect(outcome.hasDiff).toBe(true);
}

const table = (header: string, divider: string, row: string) => [header, divider, row];
const fence = (line: string) => ['```ts', line, '```'];

test('Different table divider widths are not shown as a change', () => {
  expectUnchanged(
    table('| Key | Value |', '|---|---|', '| mode | on |'),
    table('| Key | Value |', '|--------|------------|', '| mode | on |')
  );
});

test('Different table cell padding is not shown as a change', () => {
  expectUnchanged(
    table('| Key | Value |', '|---|---|', '| mode | on |'),
    table('|Key|Value|', '|---|---|', '|mode    |on|')
  );
});

test('Switching between * and - bullets is not shown as a change', () => {
  expectUnchanged(['* First item', '* Second item'], ['- First item', '- Second item']);
  expectUnchanged(['- First item', '- Second item'], ['* First item', '* Second item']);
});

test('Switching between 1) and 1. numbering is not shown as a change', () => {
  expectUnchanged(['1) Build it', '2) Ship it'], ['1. Build it', '2. Ship it']);
});

test('Adding bold is not shown as a change', () => {
  expectUnchanged(
    ['Ship the coming-soon page.', '', '- Keep the old route'],
    ['Ship the **coming-soon** page.', '', '- Keep the **old route**']
  );
});

test('Removing bold is not shown as a change', () => {
  expectUnchanged(
    ['Ship the **coming-soon** page.', '', '- **Owner:** design'],
    ['Ship the coming-soon page.', '', '- Owner: design']
  );
});

test('A reworded sentence still shows as a change', () => {
  expectChanged(['Ship the page on Monday.'], ['Ship the page on Friday.']);
});

test('An edited list item still shows as a change', () => {
  expectChanged(['* Email the team', '* Ship it'], ['- Email the customers', '- Ship it']);
});

test('An edited table cell still shows as a change', () => {
  expectChanged(
    table('| Key | Value |', '|---|---|', '| mode | on |'),
    table('| Key | Value |', '| --- | --- |', '| mode | off |')
  );
});

test('A code edit inside a code block still shows as a change', () => {
  expectChanged(fence('const area = side ** 2;'), fence('const area = side * 2;'));
});

test('A changed bullet marker inside a code block still shows as a change', () => {
  expectChanged(fence('* item'), fence('- item'));
});
