import { describe, expect, test } from 'bun:test';
import {
  createLargePasteFile,
  extractClipboardFiles,
  formatQuotedFollowup,
  isEditableElement,
  LARGE_PASTE_CHARS,
  shouldHandleGlobalPaste
} from '../src/lib/clipboardPaste';

describe('clipboardPaste helpers', () => {
  test('extracts files directly from clipboardData.files', () => {
    const img = new File(['png-bytes'], 'screenshot.png', { type: 'image/png' });
    const files = extractClipboardFiles({
      files: [img],
      items: [{ kind: 'file', type: 'image/png', getAsFile: () => img }]
    });
    expect(files).toHaveLength(1);
    expect(files[0].name).toBe('screenshot.png');
    expect(files[0].type).toBe('image/png');
  });

  test('falls back to clipboardData.items when files list is empty (macOS/Electron screenshot paste)', () => {
    const rawImg = new File(['png-bytes'], '', { type: 'image/png' });
    const files = extractClipboardFiles({
      files: [],
      items: [
        { kind: 'string', type: 'text/plain', getAsFile: () => null },
        { kind: 'file', type: 'image/png', getAsFile: () => rawImg }
      ]
    });
    expect(files).toHaveLength(1);
    expect(files[0].name).toBe('pasted-image.png');
    expect(files[0].type).toBe('image/png');
  });

  test('returns empty array when clipboard has only text or is null', () => {
    expect(extractClipboardFiles(null)).toEqual([]);
    expect(
      extractClipboardFiles({
        files: [],
        items: [{ kind: 'string', type: 'text/plain' }]
      })
    ).toEqual([]);
  });

  test('converts oversized paste text into a .txt attachment file', () => {
    const text = Array.from({ length: 120 }, (_, i) => `line ${i + 1}: ${'x'.repeat(20)}`).join('\n');
    expect(text.length).toBeGreaterThan(LARGE_PASTE_CHARS);
    const { file, lines } = createLargePasteFile(text);
    expect(lines).toBe(120);
    expect(file.name).toBe('pasted-text-120-lines.txt');
    expect(file.type.startsWith('text/plain')).toBe(true);
  });

  test('detects editable elements and blocks global paste fallback when focused inside them', () => {
    const textarea = { tagName: 'TEXTAREA', isContentEditable: false };
    const input = { tagName: 'INPUT', isContentEditable: false };
    const contentEditable = { tagName: 'DIV', isContentEditable: true };
    const cardDiv = { tagName: 'DIV', isContentEditable: false, closest: () => null };

    expect(isEditableElement(textarea)).toBe(true);
    expect(isEditableElement(input)).toBe(true);
    expect(isEditableElement(contentEditable)).toBe(true);
    expect(isEditableElement(cardDiv)).toBe(false);

    expect(shouldHandleGlobalPaste(cardDiv as unknown as EventTarget, null)).toBe(true);
    expect(
      shouldHandleGlobalPaste(cardDiv as unknown as EventTarget, textarea as unknown as Element)
    ).toBe(false);
    expect(shouldHandleGlobalPaste(input as unknown as EventTarget, null)).toBe(false);
  });

  test('formats quoted card snippets with follow-up note as clean markdown blockquotes', () => {
    const result = formatQuotedFollowup('Make the spacing tighter here.', [
      { snippet: 'Line one\nLine two', subtitle: 'Pick layout' },
      { snippet: 'Second quote', subtitle: 'Quote' }
    ]);
    expect(result).toBe(
      'Regarding Pick layout:\n> Line one\n> Line two\n\n> Second quote\n\nMake the spacing tighter here.'
    );
  });

  test('handles note-only and quote-only followups cleanly', () => {
    expect(formatQuotedFollowup('  Just a note  ', [])).toBe('Just a note');
    expect(formatQuotedFollowup('', [{ snippet: 'Quoted text', subtitle: 'Spec' }])).toBe(
      'Regarding Spec:\n> Quoted text'
    );
  });
});
