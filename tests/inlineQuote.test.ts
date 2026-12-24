import { describe, expect, test } from 'bun:test';
import {
  computeSelectionPopoverPosition,
  deleteInlineQuoteOnBackspace,
  formatInlineQuote,
  insertInlineQuote
} from '../src/lib/inlineQuote';

describe('sideChat helpers', () => {

  test('computeSelectionPopoverPosition places toolbar above when space allows and flips below near top', () => {
    const container = { top: 0, left: 0, right: 800, bottom: 600, width: 800, height: 600 };
    const popover = { width: 176, height: 36 };

    const above = computeSelectionPopoverPosition(
      { top: 200, left: 300, right: 500, bottom: 224, width: 200, height: 24 },
      container,
      popover
    );
    expect(above.placement).toBe('above');
    expect(above.top).toBe(200 - 36 - 8);
    expect(above.left).toBe(400 - 88);

    const below = computeSelectionPopoverPosition(
      { top: 20, left: 10, right: 90, bottom: 44, width: 80, height: 24 },
      container,
      popover
    );
    expect(below.placement).toBe('below');
    expect(below.top).toBe(44 + 8);
    expect(below.left).toBe(8);
  });
});

describe('inline composer quoting', () => {
  test('formatInlineQuote collapses whitespace, sanitizes curly quotes, and truncates on word boundaries', () => {
    expect(formatInlineQuote('  Validate\n  single-user loop  ')).toBe('“Validate single-user loop”');
    expect(formatInlineQuote('   ')).toBe('');
    expect(formatInlineQuote('Uses “smart” quotes inside')).toBe('“Uses "smart" quotes inside”');

    const longPassage =
      'Option A (Recommended for writing on the same line) — Inline quoted text: inserts "<quoted text>" at the cursor';
    const formatted = formatInlineQuote(longPassage, 60);
    expect(formatted).toBe('“Option A (Recommended for writing on the same line)…”');
    expect(formatted.length).toBeLessThanOrEqual(62); // maxLen + 2 wrapping quotes
  });

  test('insertInlineQuote places quote inline so user can write next to it across multiple lines', () => {
    const first = insertInlineQuote('', 'Validate single-user loop first');
    expect(first).toEqual({
      text: '“Validate single-user loop first” ',
      cursorPos: '“Validate single-user loop first” '.length,
      inserted: true
    });

    // User types a comment next to quote 1, adds a newline, and inserts quote 2
    const afterFirstReply = `${first.text}Yes, let's do this.\n`;
    const second = insertInlineQuote(
      afterFirstReply,
      'Chat A attached context should not carry over into a New Chat',
      afterFirstReply.length,
      afterFirstReply.length
    );
    expect(second.inserted).toBe(true);
    expect(second.text).toBe(
      '“Validate single-user loop first” Yes, let\'s do this.\n“Chat A attached context should not carry over into a New…” '
    );
    expect(second.cursorPos).toBe(second.text.length);
  });

  test('insertInlineQuote handles mid-text spacing before spaces and newlines cleanly', () => {
    // Inserting right after a word before a newline adds leading and trailing space on the same line
    const beforeNewline = insertInlineQuote('Note\nSecond line', 'Key phrase', 4, 4);
    expect(beforeNewline.text).toBe('Note “Key phrase” \nSecond line');
    expect(beforeNewline.cursorPos).toBe('Note “Key phrase” '.length);

    // Inserting before an existing space avoids doubling spaces and moves caret past that space
    const beforeSpace = insertInlineQuote('See  later', 'Key phrase', 4, 4);
    expect(beforeSpace.text).toBe('See “Key phrase” later');
    expect(beforeSpace.cursorPos).toBe('See “Key phrase” '.length);

    // Empty quote is a no-op
    expect(insertInlineQuote('hello', '   ', 2, 2)).toEqual({
      text: 'hello',
      cursorPos: 2,
      inserted: false
    });

    const replacing = insertInlineQuote('Update THIS part soon', 'footer spacing', 7, 11);
    expect(replacing).toEqual({
      text: 'Update “footer spacing” part soon',
      cursorPos: 'Update “footer spacing” '.length,
      inserted: true
    });
  });

  test('deleteInlineQuoteOnBackspace removes a single quote with or without trailing space', () => {
    const withSpace = '“foo” ';
    expect(deleteInlineQuoteOnBackspace(withSpace, withSpace.length, withSpace.length)).toEqual({
      text: '',
      cursorPos: 0,
      deleted: true
    });

    const withoutSpace = '“foo”';
    expect(
      deleteInlineQuoteOnBackspace(withoutSpace, withoutSpace.length, withoutSpace.length)
    ).toEqual({
      text: '',
      cursorPos: 0,
      deleted: true
    });
  });

  test('deleteInlineQuoteOnBackspace removes consecutive quotes one by one', () => {
    const initial = '“first” “second” ';
    const afterFirst = deleteInlineQuoteOnBackspace(initial, initial.length, initial.length);
    expect(afterFirst).toEqual({
      text: '“first” ',
      cursorPos: '“first” '.length,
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

  test('deleteInlineQuoteOnBackspace avoids leftover double or leading spaces', () => {
    const midAtTrailing = 'hello “foo” world';
    expect(deleteInlineQuoteOnBackspace(midAtTrailing, 12, 12)).toEqual({
      text: 'hello world',
      cursorPos: 6,
      deleted: true
    });

    const midAtClose = 'hello “foo” world';
    expect(deleteInlineQuoteOnBackspace(midAtClose, 11, 11)).toEqual({
      text: 'hello world',
      cursorPos: 6,
      deleted: true
    });

    const startBeforeProse = '“foo” world';
    expect(deleteInlineQuoteOnBackspace(startBeforeProse, 5, 5)).toEqual({
      text: 'world',
      cursorPos: 0,
      deleted: true
    });

    const afterNewline = 'line 1\n“foo” next';
    expect(deleteInlineQuoteOnBackspace(afterNewline, 12, 12)).toEqual({
      text: 'line 1\nnext',
      cursorPos: 7,
      deleted: true
    });
  });

  test('deleteInlineQuoteOnBackspace deletes the entire quote when caret is strictly inside it', () => {
    const draft = 'hello “foo” world';
    expect(deleteInlineQuoteOnBackspace(draft, 9, 9)).toEqual({
      text: 'hello world',
      cursorPos: 6,
      deleted: true
    });
  });

  test('deleteInlineQuoteOnBackspace ignores extra spaces, before-quote carets, and non-collapsed selections', () => {
    const twoSpaces = '“foo”  ';
    expect(deleteInlineQuoteOnBackspace(twoSpaces, twoSpaces.length, twoSpaces.length)).toEqual({
      text: twoSpaces,
      cursorPos: twoSpaces.length,
      deleted: false
    });

    const beforeQuote = 'foo “bar”';
    expect(deleteInlineQuoteOnBackspace(beforeQuote, 4, 4)).toEqual({
      text: beforeQuote,
      cursorPos: 4,
      deleted: false
    });

    const selected = '“foo” ';
    expect(deleteInlineQuoteOnBackspace(selected, 2, 5)).toEqual({
      text: selected,
      cursorPos: 2,
      deleted: false
    });

    expect(deleteInlineQuoteOnBackspace('', 0, 0)).toEqual({
      text: '',
      cursorPos: 0,
      deleted: false
    });
    expect(deleteInlineQuoteOnBackspace('“foo”', 0, 0)).toEqual({
      text: '“foo”',
      cursorPos: 0,
      deleted: false
    });
  });
});
