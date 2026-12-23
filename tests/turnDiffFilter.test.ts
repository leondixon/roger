import { describe, expect, test } from 'bun:test';
import { filterByTurnFiles, matchesTurnFile } from '../src/lib/turnDiffFilter';

describe('matchesTurnFile', () => {
  test('matches identical relative paths after normalizing', () => {
    expect(matchesTurnFile('src/app.ts', ['./src/app.ts'])).toBe(true);
    expect(matchesTurnFile('src/app.ts', ['src\\app.ts'])).toBe(true);
  });

  test('matches absolute turn paths by suffix', () => {
    expect(matchesTurnFile('src/app.ts', ['/Users/me/repo/src/app.ts'])).toBe(true);
  });

  test('does not match a different file sharing a suffix fragment', () => {
    expect(matchesTurnFile('src/app.ts', ['/repo/src/myapp.ts'])).toBe(false);
  });

  test('bare filenames fall back to basename', () => {
    expect(matchesTurnFile('src/lib/app.ts', ['app.ts'])).toBe(true);
  });

  test('paths with directories never fall back to basename', () => {
    expect(matchesTurnFile('src/lib/index.ts', ['other/index.ts'])).toBe(false);
  });

  test('ignores empty entries', () => {
    expect(matchesTurnFile('src/app.ts', ['', '  '])).toBe(false);
  });
});

describe('filterByTurnFiles', () => {
  test('keeps items when any of their paths match', () => {
    const files = [
      { oldPath: 'a/old.ts', newPath: 'a/new.ts' },
      { oldPath: 'b.ts', newPath: 'b.ts' }
    ];
    const kept = filterByTurnFiles(files, ['/repo/a/old.ts'], (f) => [f.newPath, f.oldPath]);
    expect(kept).toEqual([files[0]]);
  });
});
