import type { DevBackendState, DevBackendStatus } from './types';

export interface DevBackendUpdateDisplay {
  state: Exclude<DevBackendState, 'clean'>;
  busy: boolean;
  isError: boolean;
  label: string;
  tooltip: string;
  ariaLabel: string;
}

/** Null hides the control outside Electron dev mode or when the backend matches disk. */
export function deriveDevBackendUpdateDisplay(
  s: DevBackendStatus | null
): DevBackendUpdateDisplay | null {
  if (!s?.enabled || s.state === 'clean') return null;
  const busy = s.state === 'building' || s.state === 'reloading';
  const isError = s.state === 'error';
  const files = s.changedFiles.length > 0 ? s.changedFiles.join(', ') : 'backend source';
  const label =
    s.state === 'building'
      ? 'Building backend…'
      : s.state === 'reloading'
        ? 'Reloading backend…'
        : isError
          ? 'Backend build failed'
          : 'Backend update';
  const tooltip = isError
    ? `${s.error || 'Build failed'} — Click to retry`
    : busy
      ? `${label} (active chats will resume automatically)`
      : `Changed: ${files} — Click to rebuild, reload & continue active tasks`;
  return {
    state: s.state,
    busy,
    isError,
    label,
    tooltip,
    ariaLabel: `${label}. ${tooltip}`
  };
}
