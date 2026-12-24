import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, test } from 'bun:test';
import { tokenizeComposerRichText } from '../src/lib/linearMentions';
import {
  deleteInlineQuoteOnBackspace,
  formatInlineQuote,
  insertInlineQuote
} from '../src/lib/inlineQuote';

const REPO_ROOT = join(import.meta.dir, '..');

function readComponent(relPath: string): string {
  return readFileSync(join(REPO_ROOT, relPath), 'utf8');
}

describe('Orchestrator inline quoting ergonomics', () => {
  test('inserts a quoted passage inline into an empty card composer with trailing space and caret at end', () => {
    const applied = insertInlineQuote('', 'Harness constraint: Under ADR-04 workers run isolated');
    expect(applied.inserted).toBe(true);
    expect(applied.text).toBe('“Harness constraint: Under ADR-04 workers run isolated” ');
    expect(applied.cursorPos).toBe(applied.text.length);
  });

  test('inserts at a mid-text cursor position and replaces an active selection range', () => {
    const atCursor = insertInlineQuote('Please check before shipping.', 'retry policy', 13, 13);
    expect(atCursor.inserted).toBe(true);
    expect(atCursor.text).toBe('Please check “retry policy” before shipping.');
    expect(atCursor.cursorPos).toBe('Please check “retry policy” '.length);

    const replacing = insertInlineQuote('Update THIS part soon', 'footer spacing', 7, 11);
    expect(replacing.inserted).toBe(true);
    expect(replacing.text).toBe('Update “footer spacing” part soon');
    expect(replacing.cursorPos).toBe('Update “footer spacing” '.length);
  });

  test('supports multiple quotes in one message inline and across newlines', () => {
    const first = insertInlineQuote('', 'First finding from plan');
    const typed = `${first.text}Keep this.`;
    const second = insertInlineQuote(typed, 'Second finding on next line', typed.length, typed.length);
    expect(second.text).toBe('“First finding from plan” Keep this. “Second finding on next line” ');
    expect(second.cursorPos).toBe(second.text.length);

    const withNewline = `${first.text}Keep this.\n`;
    const third = insertInlineQuote(
      withNewline,
      'Remove detached chip tray',
      withNewline.length,
      withNewline.length
    );
    expect(third.text).toBe('“First finding from plan” Keep this.\n“Remove detached chip tray” ');
    expect(third.cursorPos).toBe(third.text.length);
  });

  test('atomically deletes inline quotes on Backspace at trailing space, closing quote, inside quote, and consecutively', () => {
    const single = '“Harness constraint” ';
    expect(deleteInlineQuoteOnBackspace(single, single.length, single.length)).toEqual({
      text: '',
      cursorPos: 0,
      deleted: true
    });

    const noTrail = '“Harness constraint”';
    expect(deleteInlineQuoteOnBackspace(noTrail, noTrail.length, noTrail.length)).toEqual({
      text: '',
      cursorPos: 0,
      deleted: true
    });

    const inside = 'Fix “Harness constraint” now';
    expect(deleteInlineQuoteOnBackspace(inside, 10, 10)).toEqual({
      text: 'Fix now',
      cursorPos: 4,
      deleted: true
    });

    const consecutive = '“One” “Two” ';
    const afterFirst = deleteInlineQuoteOnBackspace(consecutive, consecutive.length, consecutive.length);
    expect(afterFirst).toEqual({
      text: '“One” ',
      cursorPos: '“One” '.length,
      deleted: true
    });
    const afterSecond = deleteInlineQuoteOnBackspace(
      afterFirst.text,
      afterFirst.cursorPos,
      afterFirst.cursorPos
    );
    expect(afterSecond).toEqual({
      text: '',
      cursorPos: 0,
      deleted: true
    });
  });

  test('tokenizes inlined quotes into quote segments without disturbing surrounding prose', () => {
    const q1 = formatInlineQuote('First quoted detail');
    const q2 = formatInlineQuote('Second quoted detail');
    const draft = `${q1} Tighten spacing.\n${q2} This can be removed`;
    const segments = tokenizeComposerRichText(draft, [], new Map());

    expect(segments.filter((seg) => Boolean(seg.quote)).map((seg) => seg.text)).toEqual([q1, q2]);
    expect(segments.map((seg) => seg.text).join('')).toBe(draft);
    expect(segments.some((seg) => seg.text.includes('Tighten spacing.'))).toBe(true);
    expect(segments.some((seg) => seg.text.includes('This can be removed'))).toBe(true);
  });
});

describe('Orchestrator composer components inline quote wiring', () => {
  const composers = [
    'src/lib/components/orchestrator/OrchestratorFollowupInput.svelte',
    'src/lib/components/orchestrator/OrchestratorDecisionCard.svelte',
    'src/lib/components/orchestrator/OrchestratorLauncherPill.svelte'
  ];

  for (const relPath of composers) {
    test(`${relPath} uses inline quoting instead of detached quote context chips`, () => {
      const source = readComponent(relPath);
      expect(source).not.toContain('buildQuoteContextItem');
      expect(source).not.toContain('formatQuotedFollowup');
      expect(source).toContain('insertInlineQuote');
      expect(source).toContain('deleteInlineQuoteOnBackspace');
      expect(source).toContain('tokenizeComposerRichText');
    });
  }
});

describe('Thread Inspector pill composer wiring', () => {
  test('OrchestratorInspector uses pill variant inside a centered 680px dock under the content column', () => {
    const source = readComponent('src/lib/components/orchestrator/OrchestratorInspector.svelte');
    expect(source).toContain('class="insp-content-col"');
    expect(source).toContain('variant="pill"');
    expect(source).toContain("sendLabel={currentTask.status === 'running' ? 'Queue follow-up' : 'Send follow-up'}");

    const contentColIdx = source.indexOf('class="insp-content-col"');
    const bodyIdx = source.indexOf('class="insp-body"');
    const steerIdx = source.indexOf('class="insp-steer-wrap"');
    expect(contentColIdx).toBeGreaterThan(-1);
    expect(bodyIdx).toBeGreaterThan(contentColIdx);
    expect(steerIdx).toBeGreaterThan(bodyIdx);

    const steerWrapCss = source.match(/\.insp-steer-wrap\s*\{[^}]*\}/)?.[0] ?? '';
    expect(steerWrapCss).toContain('background: var(--bg-chat)');
    expect(steerWrapCss).not.toContain('border-top');
    expect(steerWrapCss).not.toContain('--bg-sidebar');

    const steerInnerCss = source.match(/\.insp-steer-inner\s*\{[^}]*\}/)?.[0] ?? '';
    expect(steerInnerCss).toContain('max-width: 680px');
  });

  test('OrchestratorFollowupInput implements pill variant with capsule styling while preserving flat/default variants', () => {
    const source = readComponent(
      'src/lib/components/orchestrator/OrchestratorFollowupInput.svelte'
    );
    expect(source).toContain("variant?: 'default' | 'flat' | 'pill'");
    expect(source).toContain('class:flat={isFlat}');
    expect(source).toContain('class:pill={isPill}');
    expect(source).toContain('class:has-tray={hasTray}');
    expect(source).toContain('border-radius: 24px');
    expect(source).toContain('border-radius: 18px');
    expect(source).toContain('.steer-box.flat');
  });

  test('launcher and card composers all use the shared SendButton', () => {
    for (const path of [
      'src/lib/components/orchestrator/OrchestratorLauncherPill.svelte',
      'src/lib/components/orchestrator/OrchestratorFollowupInput.svelte'
    ]) {
      const source = readComponent(path);
      expect(source).toContain('<SendButton');
      expect(source).not.toContain('<ArrowUp');
      expect(source).not.toContain('<Send ');
    }
  });
});
