import { describe, expect, test } from 'bun:test';
import { deriveDevBackendUpdateDisplay } from '../src/lib/devBackendUpdate';
import type { DevBackendStatus } from '../src/lib/types';

function makeStatus(overrides: Partial<DevBackendStatus> = {}): DevBackendStatus {
  return {
    enabled: true,
    state: 'clean',
    changedFiles: [],
    error: null,
    lastReloadedAt: null,
    ...overrides
  };
}

describe('deriveDevBackendUpdateDisplay', () => {
  test('returns null when missing, disabled, or clean', () => {
    expect(deriveDevBackendUpdateDisplay(null)).toBeNull();
    expect(deriveDevBackendUpdateDisplay(makeStatus({ enabled: false, state: 'stale' }))).toBeNull();
    expect(deriveDevBackendUpdateDisplay(makeStatus({ enabled: true, state: 'clean' }))).toBeNull();
  });

  test('formats stale state with changed files list and fallback label', () => {
    const withFiles = deriveDevBackendUpdateDisplay(
      makeStatus({ state: 'stale', changedFiles: ['src/main.rs', 'Cargo.toml'] })
    );
    expect(withFiles).toEqual({
      state: 'stale',
      busy: false,
      isError: false,
      label: 'Backend update',
      tooltip: 'Changed: src/main.rs, Cargo.toml — Click to rebuild, reload & continue active tasks',
      ariaLabel:
        'Backend update. Changed: src/main.rs, Cargo.toml — Click to rebuild, reload & continue active tasks'
    });

    const withoutFiles = deriveDevBackendUpdateDisplay(makeStatus({ state: 'stale' }));
    expect(withoutFiles?.tooltip).toBe(
      'Changed: backend source — Click to rebuild, reload & continue active tasks'
    );
  });

  test('marks building and reloading states as busy', () => {
    const building = deriveDevBackendUpdateDisplay(makeStatus({ state: 'building' }));
    expect(building).toMatchObject({
      state: 'building',
      busy: true,
      isError: false,
      label: 'Building backend…',
      tooltip: 'Building backend… (active chats will resume automatically)'
    });

    const reloading = deriveDevBackendUpdateDisplay(makeStatus({ state: 'reloading' }));
    expect(reloading).toMatchObject({
      state: 'reloading',
      busy: true,
      isError: false,
      label: 'Reloading backend…',
      tooltip: 'Reloading backend… (active chats will resume automatically)'
    });
  });

  test('formats error state with error detail and retry fallback', () => {
    const withError = deriveDevBackendUpdateDisplay(
      makeStatus({ state: 'error', error: 'cargo exited with code 101' })
    );
    expect(withError).toMatchObject({
      state: 'error',
      busy: false,
      isError: true,
      label: 'Backend build failed',
      tooltip: 'cargo exited with code 101 — Click to retry'
    });

    const withoutError = deriveDevBackendUpdateDisplay(makeStatus({ state: 'error', error: null }));
    expect(withoutError?.tooltip).toBe('Build failed — Click to retry');
  });
});
