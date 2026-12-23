import { describe, expect, test } from 'bun:test';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const {
  attachContextMenu,
  buildContextMenuTemplate,
  formatLookUpPreview
} = require('../electron/contextMenu.cjs');

function makeActions() {
  const calls: Array<[string, ...unknown[]]> = [];
  const actions = {
    replaceMisspelling: (word: string) => calls.push(['replaceMisspelling', word]),
    addWordToDictionary: (word: string) => calls.push(['addWordToDictionary', word]),
    showDefinitionForSelection: () => calls.push(['showDefinitionForSelection']),
    undo: () => calls.push(['undo']),
    redo: () => calls.push(['redo']),
    cut: () => calls.push(['cut']),
    copy: () => calls.push(['copy']),
    paste: () => calls.push(['paste']),
    pasteAndMatchStyle: () => calls.push(['pasteAndMatchStyle']),
    delete: () => calls.push(['delete']),
    selectAll: () => calls.push(['selectAll']),
    showEmojiPanel: () => calls.push(['showEmojiPanel']),
    openExternal: (url: string) => calls.push(['openExternal', url]),
    copyText: (text: string) => calls.push(['copyText', text]),
    inspectElement: (x: number, y: number) => calls.push(['inspectElement', x, y])
  };
  return { actions, calls };
}

describe('electron context menu', () => {
  test('formats Look Up previews cleanly', () => {
    expect(formatLookUpPreview('  hello   world  ')).toBe('hello world');
    expect(formatLookUpPreview('a'.repeat(30), 10)).toBe('aaaaaaaaa…');
    expect(formatLookUpPreview('   ')).toBe('');
  });

  test('shows spelling suggestions, Learn Spelling, and edit actions for typos on macOS', () => {
    const { actions, calls } = makeActions();
    const template = buildContextMenuTemplate(
      {
        isEditable: true,
        inputFieldType: 'plainText',
        misspelledWord: 'helo',
        dictionarySuggestions: ['hello', 'held', 'help'],
        editFlags: {
          canUndo: true,
          canRedo: false,
          canCut: true,
          canCopy: true,
          canPaste: true,
          canDelete: true,
          canSelectAll: true
        }
      },
      actions,
      { platform: 'darwin', canShowEmojiPanel: true }
    );

    const labels = template.map((item: any) => item.label || '---');
    expect(labels).toEqual([
      'hello',
      'held',
      'help',
      '---',
      'Learn Spelling',
      '---',
      'Undo',
      'Redo',
      '---',
      'Cut',
      'Copy',
      'Paste',
      'Delete',
      '---',
      'Select All',
      '---',
      'Emoji & Symbols'
    ]);

    template.find((item: any) => item.label === 'hello').click();
    template.find((item: any) => item.label === 'Learn Spelling').click();
    template.find((item: any) => item.label === 'Undo').click();
    template.find((item: any) => item.label === 'Paste').click();
    template.find((item: any) => item.label === 'Select All').click();
    template.find((item: any) => item.label === 'Emoji & Symbols').click();

    expect(template.find((item: any) => item.label === 'Undo').enabled).toBe(true);
    expect(template.find((item: any) => item.label === 'Redo').enabled).toBe(false);
    expect(calls).toEqual([
      ['replaceMisspelling', 'hello'],
      ['addWordToDictionary', 'helo'],
      ['undo'],
      ['paste'],
      ['selectAll'],
      ['showEmojiPanel']
    ]);
  });

  test('shows disabled placeholder when a misspelled word has no suggestions', () => {
    const { actions } = makeActions();
    const macTemplate = buildContextMenuTemplate(
      {
        isEditable: true,
        misspelledWord: 'zxqvbnm',
        dictionarySuggestions: [],
        editFlags: {}
      },
      actions,
      { platform: 'darwin' }
    );
    expect(macTemplate[0]).toMatchObject({ label: 'No Guesses Found', enabled: false });
    expect(macTemplate.some((item: any) => item.label === 'Learn Spelling')).toBe(true);

    const winTemplate = buildContextMenuTemplate(
      {
        isEditable: true,
        misspelledWord: 'zxqvbnm',
        dictionarySuggestions: [],
        editFlags: {}
      },
      actions,
      { platform: 'win32' }
    );
    expect(winTemplate[0]).toMatchObject({ label: 'No Spelling Suggestions', enabled: false });
    expect(winTemplate.some((item: any) => item.label === 'Add to Dictionary')).toBe(true);
  });

  test('suppresses spelling suggestions and Look Up in password fields', () => {
    const { actions } = makeActions();
    const template = buildContextMenuTemplate(
      {
        isEditable: true,
        inputFieldType: 'password',
        misspelledWord: 'secrt',
        dictionarySuggestions: ['secret'],
        selectionText: 'secrt',
        editFlags: { canPaste: true, canSelectAll: true }
      },
      actions,
      { platform: 'darwin' }
    );

    expect(template.some((item: any) => item.label === 'secret')).toBe(false);
    expect(template.some((item: any) => item.label === 'Learn Spelling')).toBe(false);
    expect(template.some((item: any) => String(item.label || '').startsWith('Look Up'))).toBe(false);
    expect(template.find((item: any) => item.label === 'Paste').enabled).toBe(true);
  });

  test('enables Paste in editable fields when clipboard contains an image', () => {
    const { actions } = makeActions();
    const template = buildContextMenuTemplate(
      {
        isEditable: true,
        editFlags: { canPaste: false }
      },
      actions,
      { platform: 'darwin', hasClipboardImage: () => true }
    );

    expect(template.find((item: any) => item.label === 'Paste').enabled).toBe(true);
  });

  test('shows Look Up on macOS for selected text in editable and non-editable areas', () => {
    const { actions, calls } = makeActions();
    const editableTemplate = buildContextMenuTemplate(
      {
        isEditable: true,
        selectionText: 'serendipity',
        editFlags: { canCopy: true, canCut: true }
      },
      actions,
      { platform: 'darwin' }
    );
    expect(editableTemplate[0].label).toBe('Look Up “serendipity”');
    editableTemplate[0].click();

    const readOnlyTemplate = buildContextMenuTemplate(
      {
        isEditable: false,
        selectionText: 'quoted text',
        editFlags: { canCopy: true }
      },
      actions,
      { platform: 'darwin' }
    );
    expect(readOnlyTemplate.map((item: any) => item.label || '---')).toEqual([
      'Look Up “quoted text”',
      '---',
      'Copy'
    ]);
    readOnlyTemplate.find((item: any) => item.label === 'Copy').click();

    expect(calls).toEqual([['showDefinitionForSelection'], ['copy']]);
  });

  test('supports external links and suppresses empty non-editable menus outside dev', () => {
    const { actions, calls } = makeActions();
    const empty = buildContextMenuTemplate({ isEditable: false }, actions, { isDev: false });
    expect(empty).toEqual([]);

    const linkTemplate = buildContextMenuTemplate(
      {
        isEditable: false,
        linkURL: 'https://example.com/docs',
        x: 42,
        y: 84
      },
      actions,
      {
        isDev: true,
        isAllowedExternalUrl: (url: string) => url.startsWith('https://')
      }
    );
    expect(linkTemplate.map((item: any) => item.label || '---')).toEqual([
      'Open Link in Browser',
      'Copy Link Address',
      '---',
      'Inspect Element'
    ]);
    linkTemplate[0].click();
    linkTemplate[1].click();
    linkTemplate[3].click();
    expect(calls).toEqual([
      ['openExternal', 'https://example.com/docs'],
      ['copyText', 'https://example.com/docs'],
      ['inspectElement', 42, 84]
    ]);
  });

  test('attachContextMenu pops up menu and invokes lifecycle callbacks', () => {
    const listeners = new Map<string, (...args: any[]) => void>();
    const replaced: string[] = [];
    const learned: string[] = [];
    const events: string[] = [];
    let builtTemplate: any[] = [];

    const fakeWebContents = {
      isDestroyed: () => false,
      on: (event: string, fn: (...args: any[]) => void) => listeners.set(event, fn),
      removeListener: (event: string) => listeners.delete(event),
      replaceMisspelling: (word: string) => replaced.push(word),
      session: {
        addWordToSpellCheckerDictionary: (word: string) => learned.push(word)
      }
    };

    const fakeMenu = {
      buildFromTemplate: (tpl: any[]) => {
        builtTemplate = tpl;
        return {
          popup: ({ callback }: { callback?: () => void }) => {
            events.push('popup');
            callback?.();
          }
        };
      }
    };

    const detach = attachContextMenu(fakeWebContents, {
      Menu: fakeMenu,
      BrowserWindow: { fromWebContents: () => ({ id: 1 }) },
      app: { isEmojiPanelSupported: () => false },
      onWillShow: () => events.push('willShow'),
      onDidClose: () => events.push('didClose')
    });

    listeners.get('context-menu')?.({}, {
      isEditable: true,
      misspelledWord: 'teh',
      dictionarySuggestions: ['the'],
      editFlags: { canCut: true, canCopy: true, canPaste: true, canSelectAll: true }
    });

    expect(events).toEqual(['willShow', 'popup', 'didClose']);
    builtTemplate.find((item) => item.label === 'the').click();
    builtTemplate.find((item) => item.label === 'Learn Spelling' || item.label === 'Add to Dictionary').click();
    expect(replaced).toEqual(['the']);
    expect(learned).toEqual(['teh']);

    detach();
    expect(listeners.size).toBe(0);
  });
});
