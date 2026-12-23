export const LARGE_PASTE_CHARS = 2000;

export interface ClipboardDataLike {
  files?: ArrayLike<File> | null;
  items?: ArrayLike<{ kind: string; type?: string; getAsFile?: () => File | null }> | null;
  getData?: (format: string) => string;
}

function defaultClipboardFilename(mime: string, index: number): string {
  const lower = mime.toLowerCase();
  const suffix = index > 0 ? `-${index + 1}` : '';
  if (lower === 'image/png') return `pasted-image${suffix}.png`;
  if (lower === 'image/jpeg' || lower === 'image/jpg') return `pasted-image${suffix}.jpg`;
  if (lower === 'image/webp') return `pasted-image${suffix}.webp`;
  if (lower === 'image/gif') return `pasted-image${suffix}.gif`;
  if (lower.startsWith('image/')) return `pasted-image${suffix}.png`;
  return `pasted-file${suffix}`;
}

function normalizeClipboardFile(file: File, index: number): File {
  if (file.name && file.name.trim().length > 0) return file;
  const fallbackName = defaultClipboardFilename(file.type || '', index);
  try {
    return new File([file], fallbackName, {
      type: file.type || 'application/octet-stream',
      lastModified: file.lastModified || Date.now()
    });
  } catch {
    return file;
  }
}

/**
 * Extract pasted files/images from a ClipboardEvent's `clipboardData`.
 * Checks `clipboardData.files` first, then falls back to `clipboardData.items`
 * (which catches screenshots and copied images in Electron/Chromium when `files` is empty).
 */
export function extractClipboardFiles(clipboardData: ClipboardDataLike | null | undefined): File[] {
  if (!clipboardData) return [];

  const directFiles = clipboardData.files ? Array.from(clipboardData.files) : [];
  if (directFiles.length > 0) {
    return directFiles.map((file, idx) => normalizeClipboardFile(file, idx));
  }

  const items = clipboardData.items ? Array.from(clipboardData.items) : [];
  const extracted: File[] = [];
  for (const item of items) {
    if (item.kind !== 'file' || typeof item.getAsFile !== 'function') continue;
    const file = item.getAsFile();
    if (file) {
      extracted.push(normalizeClipboardFile(file, extracted.length));
    }
  }
  return extracted;
}

/** Convert an oversized pasted text block into a `.txt` attachment matching ChatComposer. */
export function createLargePasteFile(text: string): { file: File; lines: number } {
  const lines = text.split(/\r?\n/).length;
  const file = new File([text], `pasted-text-${lines}-lines.txt`, { type: 'text/plain' });
  return { file, lines };
}

/** True when `node` is an input, textarea, select, or inside a contenteditable host. */
export function isEditableElement(node: EventTarget | null | undefined): boolean {
  if (!node || typeof node !== 'object') return false;
  const el = node as {
    tagName?: unknown;
    isContentEditable?: unknown;
    closest?: (selector: string) => Element | null;
  };
  if (typeof el.tagName === 'string') {
    const tag = el.tagName.toUpperCase();
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true;
  }
  if (el.isContentEditable === true) return true;
  if (typeof el.closest === 'function') {
    if (el.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"]')) {
      return true;
    }
  }
  return false;
}

/**
 * True when a window/canvas-level paste fallback should intercept the event
 * (i.e. neither the event target nor the active element is an editable field).
 */
export function shouldHandleGlobalPaste(
  target: EventTarget | null | undefined,
  activeElement: Element | null | undefined
): boolean {
  return !isEditableElement(target) && !isEditableElement(activeElement);
}

export interface QuotedSnippetLike {
  snippet: string;
  subtitle?: string | null;
}

/**
 * Combine one or more quoted card snippets with a user's follow-up note into
 * a clean markdown prompt for task worker follow-ups or decision resolutions.
 */
export function formatQuotedFollowup(
  note: string,
  quotes: readonly QuotedSnippetLike[]
): string {
  const blocks: string[] = [];
  for (const q of quotes) {
    const raw = q.snippet.trim();
    if (!raw) continue;
    const quoted = raw
      .split(/\r?\n/)
      .map((line) => (line.length > 0 ? `> ${line}` : '>'))
      .join('\n');
    const source = q.subtitle?.trim();
    if (source && source.toLowerCase() !== 'quote') {
      blocks.push(`Regarding ${source}:\n${quoted}`);
    } else {
      blocks.push(quoted);
    }
  }
  const trimmedNote = note.trim();
  if (trimmedNote) {
    blocks.push(trimmedNote);
  }
  return blocks.join('\n\n');
}
