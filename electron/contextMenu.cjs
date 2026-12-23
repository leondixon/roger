'use strict';

function formatLookUpPreview(text, maxLength = 24) {
  const normalized = String(text || '').replace(/\s+/g, ' ').trim();
  if (!normalized) return '';
  if (normalized.length <= maxLength) return normalized;
  return `${normalized.slice(0, maxLength - 1).trimEnd()}…`;
}

function buildContextMenuTemplate(params, actions, options = {}) {
  const isMac = (options.platform || process.platform) === 'darwin';
  const isDev = Boolean(options.isDev);
  const canShowEmojiPanel = Boolean(options.canShowEmojiPanel);
  const isAllowedExternalUrl =
    typeof options.isAllowedExternalUrl === 'function' ? options.isAllowedExternalUrl : () => false;
  const hasClipboardImage =
    typeof options.hasClipboardImage === 'function' ? options.hasClipboardImage : () => false;

  const editFlags = params && typeof params.editFlags === 'object' && params.editFlags ? params.editFlags : {};
  const isEditable = Boolean(params?.isEditable);
  const isPassword = params?.inputFieldType === 'password';
  const misspelledWord = typeof params?.misspelledWord === 'string' ? params.misspelledWord.trim() : '';
  const suggestions = Array.isArray(params?.dictionarySuggestions)
    ? params.dictionarySuggestions.filter((item) => typeof item === 'string' && item.length > 0)
    : [];
  const selectionText = typeof params?.selectionText === 'string' ? params.selectionText.trim() : '';
  const linkURL = typeof params?.linkURL === 'string' ? params.linkURL.trim() : '';

  const template = [];
  const pushSeparator = () => {
    if (template.length > 0 && template[template.length - 1].type !== 'separator') {
      template.push({ type: 'separator' });
    }
  };

  if (isEditable) {
    if (misspelledWord && !isPassword) {
      if (suggestions.length > 0) {
        for (const suggestion of suggestions) {
          template.push({
            label: suggestion,
            click: () => actions.replaceMisspelling(suggestion)
          });
        }
      } else {
        template.push({
          label: isMac ? 'No Guesses Found' : 'No Spelling Suggestions',
          enabled: false
        });
      }
      pushSeparator();
      template.push({
        label: isMac ? 'Learn Spelling' : 'Add to Dictionary',
        click: () => actions.addWordToDictionary(misspelledWord)
      });
      pushSeparator();
    } else if (isMac && selectionText && !isPassword && typeof actions.showDefinitionForSelection === 'function') {
      const preview = formatLookUpPreview(selectionText);
      if (preview) {
        template.push({
          label: `Look Up “${preview}”`,
          click: () => actions.showDefinitionForSelection()
        });
        pushSeparator();
      }
    }

    const canPaste = Boolean(editFlags.canPaste) || hasClipboardImage();

    template.push(
      {
        label: 'Undo',
        enabled: Boolean(editFlags.canUndo),
        click: () => actions.undo()
      },
      {
        label: 'Redo',
        enabled: Boolean(editFlags.canRedo),
        click: () => actions.redo()
      },
      { type: 'separator' },
      {
        label: 'Cut',
        enabled: Boolean(editFlags.canCut),
        click: () => actions.cut()
      },
      {
        label: 'Copy',
        enabled: Boolean(editFlags.canCopy),
        click: () => actions.copy()
      },
      {
        label: 'Paste',
        enabled: canPaste,
        click: () => actions.paste()
      }
    );

    if (isMac && editFlags.canEditRichly && typeof actions.pasteAndMatchStyle === 'function') {
      template.push({
        label: 'Paste and Match Style',
        enabled: canPaste,
        click: () => actions.pasteAndMatchStyle()
      });
    }

    template.push(
      {
        label: 'Delete',
        enabled: Boolean(editFlags.canDelete),
        click: () => actions.delete()
      },
      { type: 'separator' },
      {
        label: 'Select All',
        enabled: Boolean(editFlags.canSelectAll),
        click: () => actions.selectAll()
      }
    );

    if (canShowEmojiPanel && typeof actions.showEmojiPanel === 'function') {
      pushSeparator();
      template.push({
        label: isMac ? 'Emoji & Symbols' : 'Emoji',
        click: () => actions.showEmojiPanel()
      });
    }
  } else {
    if (selectionText) {
      if (isMac && typeof actions.showDefinitionForSelection === 'function') {
        const preview = formatLookUpPreview(selectionText);
        if (preview) {
          template.push({
            label: `Look Up “${preview}”`,
            click: () => actions.showDefinitionForSelection()
          });
          pushSeparator();
        }
      }
      template.push({
        label: 'Copy',
        enabled: editFlags.canCopy !== false,
        click: () => actions.copy()
      });
    }

    if (linkURL && isAllowedExternalUrl(linkURL)) {
      pushSeparator();
      template.push(
        {
          label: 'Open Link in Browser',
          click: () => actions.openExternal(linkURL)
        },
        {
          label: 'Copy Link Address',
          click: () => actions.copyText(linkURL)
        }
      );
    }
  }

  if (isDev && typeof actions.inspectElement === 'function') {
    const x = Number.isFinite(params?.x) ? params.x : 0;
    const y = Number.isFinite(params?.y) ? params.y : 0;
    pushSeparator();
    template.push({
      label: 'Inspect Element',
      click: () => actions.inspectElement(x, y)
    });
  }

  return template;
}

function attachContextMenu(webContents, options = {}) {
  const {
    Menu,
    BrowserWindow,
    app,
    clipboard,
    shell,
    isDev = false,
    isAllowedExternalUrl = () => false,
    onWillShow,
    onDidClose
  } = options;

  const handler = (_event, params) => {
    if (!webContents || webContents.isDestroyed()) return;

    const safeRun = (fn) => {
      if (!webContents || webContents.isDestroyed()) return;
      fn();
    };

    const actions = {
      replaceMisspelling: (word) => safeRun(() => webContents.replaceMisspelling(word)),
      addWordToDictionary: (word) => safeRun(() => webContents.session.addWordToSpellCheckerDictionary(word)),
      showDefinitionForSelection: () => safeRun(() => webContents.showDefinitionForSelection()),
      undo: () => safeRun(() => webContents.undo()),
      redo: () => safeRun(() => webContents.redo()),
      cut: () => safeRun(() => webContents.cut()),
      copy: () => safeRun(() => webContents.copy()),
      paste: () => safeRun(() => webContents.paste()),
      pasteAndMatchStyle: () => safeRun(() => webContents.pasteAndMatchStyle()),
      delete: () => safeRun(() => webContents.delete()),
      selectAll: () => safeRun(() => webContents.selectAll()),
      showEmojiPanel: () => {
        if (app && typeof app.showEmojiPanel === 'function') {
          app.showEmojiPanel();
        }
      },
      openExternal: (url) => {
        if (shell && isAllowedExternalUrl(url)) shell.openExternal(url);
      },
      copyText: (text) => {
        if (clipboard) clipboard.writeText(String(text || ''));
      },
      inspectElement: (x, y) => safeRun(() => webContents.inspectElement(x, y))
    };

    const template = buildContextMenuTemplate(params, actions, {
      platform: process.platform,
      isDev,
      canShowEmojiPanel: Boolean(app && typeof app.isEmojiPanelSupported === 'function' && app.isEmojiPanelSupported()),
      isAllowedExternalUrl,
      hasClipboardImage: () => {
        try {
          return Boolean(
            clipboard &&
              typeof clipboard.availableFormats === 'function' &&
              clipboard.availableFormats().some((fmt) => fmt.startsWith('image/'))
          );
        } catch {
          return false;
        }
      }
    });

    if (template.length === 0) return;

    const ownerContents = webContents.hostWebContents || webContents;
    const win =
      (BrowserWindow && ownerContents && !ownerContents.isDestroyed()
        ? BrowserWindow.fromWebContents(ownerContents)
        : null) || undefined;

    if (typeof onWillShow === 'function') onWillShow();

    const menu = Menu.buildFromTemplate(template);
    menu.popup({
      window: win,
      callback: () => {
        if (typeof onDidClose === 'function') onDidClose();
      }
    });
  };

  webContents.on('context-menu', handler);
  return () => {
    if (!webContents.isDestroyed()) {
      webContents.removeListener('context-menu', handler);
    }
  };
}

module.exports = {
  formatLookUpPreview,
  buildContextMenuTemplate,
  attachContextMenu
};
