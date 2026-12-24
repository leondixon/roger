import { describe, expect, mock, test } from 'bun:test';

mock.module('electron', () => ({ app: {}, net: {}, BrowserWindow: {}, dialog: {} }));
const { isNewer, parseAppUpdateYml } = require('../electron/updater.cjs') as {
  isNewer: (latest: string, current: string) => boolean;
  parseAppUpdateYml: (text: string) => { provider?: string; owner?: string; repo?: string };
};

describe('parseAppUpdateYml', () => {
  test('reads the publish target electron-builder writes into the app', () => {
    const yml = 'owner: leondixon\nrepo: roger\nprovider: github\nupdaterCacheDirName: roger-updater\n';
    expect(parseAppUpdateYml(yml)).toEqual({ provider: 'github', owner: 'leondixon', repo: 'roger' });
  });

  test('strips quotes and leaves missing keys undefined', () => {
    expect(parseAppUpdateYml("owner: 'leondixon'\nprovider: \"github\"\n")).toEqual({
      provider: 'github',
      owner: 'leondixon',
      repo: undefined
    });
  });
});

describe('isNewer', () => {
  test('orders alphas, betas and full releases', () => {
    const ascending = [
      '0.1.0-alpha.1',
      '0.1.0-alpha.2',
      '0.1.0-alpha.10',
      '0.1.0-beta.1',
      '0.1.0',
      '0.1.1-alpha.1',
      '0.1.1',
      '0.2.0'
    ];
    for (const [i, current] of ascending.entries()) {
      for (const [j, latest] of ascending.entries()) {
        expect([latest, current, isNewer(latest, current)]).toEqual([latest, current, j > i]);
      }
    }
  });

  test('ranks a longer suffix above its prefix, and words above numbers', () => {
    expect(isNewer('0.1.0-alpha.1', '0.1.0-alpha')).toBe(true);
    expect(isNewer('0.1.0-alpha', '0.1.0-alpha.1')).toBe(false);
    expect(isNewer('0.1.0-alpha.beta', '0.1.0-alpha.1')).toBe(true);
  });

  test('accepts a leading v and rejects malformed versions', () => {
    expect(isNewer('v0.1.0-alpha.2', '0.1.0-alpha.1')).toBe(true);
    expect(isNewer('0.2', '0.1.0-alpha.1')).toBe(false);
    expect(isNewer('0.1.0', 'dev')).toBe(false);
  });
});
