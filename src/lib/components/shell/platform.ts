const platform =
  typeof window !== 'undefined'
    ? (window.rogerDesktop?.platform ?? (/mac/i.test(navigator.platform) ? 'darwin' : 'other'))
    : 'other';

export const isMac = platform === 'darwin';
export const isWin = platform === 'win32';
export const isElectron = typeof window !== 'undefined' && Boolean(window.rogerDesktop?.isElectron);
