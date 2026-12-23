export const PLAIN_VIEW_STORAGE_KEY = 'roger.plainView';

export function loadPlainView(): boolean {
  return localStorage.getItem(PLAIN_VIEW_STORAGE_KEY) === 'true';
}

export function savePlainView(isPlain: boolean): void {
  localStorage.setItem(PLAIN_VIEW_STORAGE_KEY, String(isPlain));
}
