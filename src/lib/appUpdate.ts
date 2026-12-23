import type { AppUpdateStatus } from './types';

export interface AppUpdateDisplay {
  busy: boolean;
  isError: boolean;
  label: string;
  tooltip: string;
  ariaLabel: string;
}

/** Null hides the button: nothing to act on, or a background check failed (e.g. offline). */
export function deriveAppUpdateDisplay(s: AppUpdateStatus | null): AppUpdateDisplay | null {
  if (!s?.enabled) return null;
  const version = s.latestVersion ?? '';
  let label: string;
  let tooltip: string;
  if (s.state === 'available' && s.error) {
    label = 'Update failed';
    tooltip = `${s.error} Click to retry downloading Roger ${version}.`;
  } else if (s.state === 'available') {
    label = `Update to ${version}`;
    tooltip = `Roger ${version} is available. Click to download.`;
  } else if (s.state === 'downloading') {
    label = `Downloading ${Math.round(s.progress * 100)}%`;
    tooltip = `Downloading Roger ${version}…`;
  } else if (s.state === 'ready') {
    label = 'Restart to update';
    tooltip = `Roger ${version} is ready. Click to restart and install.`;
  } else {
    return null;
  }
  return {
    busy: s.state === 'downloading',
    isError: Boolean(s.error),
    label,
    tooltip,
    ariaLabel: `${label}. ${tooltip}`
  };
}
